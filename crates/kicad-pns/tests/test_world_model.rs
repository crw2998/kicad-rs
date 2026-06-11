//! Targeted unit tests for the NODE world model: joint linking, branch
//! overlay semantics, AssembleLine, FindLinesBetweenJoints and the hull
//! builders (hand-computed expectations; the hull geometry mirrors
//! `pcbnew/router/pns_utils.cpp`).

mod common;

use common::{make_segment, make_via, make_world};
use kicad_math::{ShapeArc, ShapeSegment, Vector2I};
use kicad_pns::pns_node::{CollisionSearchOptions, Obstacles, QueryHead};
use kicad_pns::pns_utils::{octagonal_hull, segment_hull};
use kicad_pns::{Arc, ItemData, ItemHandle, LayerRange, NetHandle, SetEntry};

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

const NET1: u64 = 1;

// ---------------------------------------------------------------------------
// Joint linking across Add/Remove
// ---------------------------------------------------------------------------

#[test]
fn joint_linking_add_remove() {
    let (mut world, _) = make_world();
    let root = world.root();

    let s1 = world
        .add_segment(root, make_segment(v(0, 0), v(1000, 0), 100, 0, NET1), false)
        .unwrap();
    let s2 = world
        .add_segment(root, make_segment(v(1000, 0), v(2000, 0), 100, 0, NET1), false)
        .unwrap();

    // middle joint links both segments and is a trivial line corner
    {
        let jt = world.find_joint(root, v(1000, 0), 0, Some(NetHandle(NET1))).expect("mid joint");
        assert_eq!(jt.link_list(), vec![s1, s2]);
        assert!(jt.is_line_corner(false, world.arena()));
    }

    // end joints have one link each
    assert_eq!(
        world.find_joint(root, v(0, 0), 0, Some(NetHandle(NET1))).unwrap().link_list(),
        vec![s1]
    );
    assert_eq!(
        world.find_joint(root, v(2000, 0), 0, Some(NetHandle(NET1))).unwrap().link_list(),
        vec![s2]
    );

    // joints are net-keyed: nothing on another net
    assert!(world.find_joint(root, v(1000, 0), 0, Some(NetHandle(99))).is_none());

    // remove s1: middle joint keeps only s2; the (0,0) joint dangles
    // (JOINT::Unlink resets the layers to -1, making it unfindable)
    world.remove_item(root, s1);

    let jt = world.find_joint(root, v(1000, 0), 0, Some(NetHandle(NET1))).expect("mid joint");
    assert_eq!(jt.link_list(), vec![s2]);
    assert!(!jt.is_line_corner(false, world.arena()));

    assert!(world.find_joint(root, v(0, 0), 0, Some(NetHandle(NET1))).is_none());
}

#[test]
fn joint_merge_via_spans_layers() {
    let (mut world, _) = make_world();
    let root = world.root();

    // segments on layers 0 and 2 meeting at the same point
    let s1 = world
        .add_segment(root, make_segment(v(0, 0), v(1000, 0), 100, 0, NET1), false)
        .unwrap();
    let s2 = world
        .add_segment(root, make_segment(v(1000, 0), v(2000, 1000), 100, 2, NET1), false)
        .unwrap();

    // before the via: two independent joints at the same position
    assert_eq!(
        world.find_joint(root, v(1000, 0), 0, Some(NetHandle(NET1))).unwrap().link_list(),
        vec![s1]
    );
    assert_eq!(
        world.find_joint(root, v(1000, 0), 2, Some(NetHandle(NET1))).unwrap().link_list(),
        vec![s2]
    );

    // a via merges them into one multi-layer joint
    let via = world.add_via(root, make_via(v(1000, 0), NET1));

    let jt = world.find_joint(root, v(1000, 0), 0, Some(NetHandle(NET1))).unwrap();
    assert_eq!(jt.layers(), LayerRange::new(0, 2));
    let mut links = jt.link_list();
    links.sort();
    let mut expected = vec![s1, s2, via];
    expected.sort();
    assert_eq!(links, expected);

    // Removing the via re-runs NODE::rebuildJoint. NOTE(kicad parity): the
    // final unlinkJoint() call for the via touches the joint with the via's
    // full layer span, re-merging the per-layer joints, so the segments stay
    // bound in one multilayer joint (bug-for-bug with the C++).
    world.remove_item(root, via);

    let jt0 = world.find_joint(root, v(1000, 0), 0, Some(NetHandle(NET1))).unwrap();
    assert_eq!(jt0.link_list(), vec![s1, s2]);
    assert_eq!(jt0.layers(), LayerRange::new(0, 2));
}

// ---------------------------------------------------------------------------
// Branch overlay semantics
// ---------------------------------------------------------------------------

#[test]
fn branch_overlay_remove_masks_root_item() {
    let (mut world, _) = make_world();
    let root = world.root();

    let s1 = world
        .add_segment(root, make_segment(v(0, 0), v(1000, 0), 100, 0, NET1), false)
        .unwrap();

    let branch = world.branch(root);

    // the branch sees the joint via root fallback
    assert_eq!(
        world.find_joint(branch, v(0, 0), 0, Some(NetHandle(NET1))).unwrap().link_list(),
        vec![s1]
    );

    world.remove_item(branch, s1);

    // branch: item overridden, joints masked
    assert!(world.overrides(branch, s1));
    assert!(world.find_joint(branch, v(0, 0), 0, Some(NetHandle(NET1))).is_none());
    assert!(world.find_joint(branch, v(1000, 0), 0, Some(NetHandle(NET1))).is_none());

    // root: untouched
    assert!(world.arena().contains(s1));
    assert_eq!(
        world.find_joint(root, v(0, 0), 0, Some(NetHandle(NET1))).unwrap().link_list(),
        vec![s1]
    );

    let (removed, added) = world.get_updated_items(branch);
    assert_eq!(removed, vec![s1]);
    assert!(added.is_empty());

    // KillChildren restores: branch is gone, root unchanged
    world.kill_children(root);
    assert!(!world.node_exists(branch));
    assert!(world.arena().contains(s1));
    assert_eq!(world.index_items(root), vec![s1]);
}

#[test]
fn branch_isolation_collision_queries() {
    let (mut world, resolver) = make_world();
    let root = world.root();
    resolver.default_clearance.set(1000000);

    let v1 = world.add_raw(root, ItemData::Via(make_via(v(0, 0), 1)));
    let v2 = world.add_raw(root, ItemData::Via(make_via(v(0, 500000), 2)));

    // root: v1 collides with v2 (gap 450um < 1mm; the hole pairs stay clear)
    let mut obstacles = Obstacles::new();
    world.query_colliding(root, &QueryHead::Item(v1), &mut obstacles, &Default::default());
    assert_eq!(obstacles.len(), 1);
    assert_eq!(obstacles.iter().next().unwrap().item, ItemHandle::World(v2));

    // branch with v2 removed: child sees parent items minus overrides
    let branch = world.branch(root);
    world.remove_item(branch, v2);

    let mut obstacles = Obstacles::new();
    world.query_colliding(branch, &QueryHead::Item(v1), &mut obstacles, &Default::default());
    assert_eq!(obstacles.len(), 0);

    // a new via added in the branch is only visible there
    let v3 = world.add_raw(branch, ItemData::Via(make_via(v(500000, 0), 3)));

    let mut obstacles = Obstacles::new();
    world.query_colliding(branch, &QueryHead::Item(v1), &mut obstacles, &Default::default());
    assert_eq!(obstacles.len(), 1);
    assert_eq!(obstacles.iter().next().unwrap().item, ItemHandle::World(v3));

    let mut obstacles = Obstacles::new();
    world.query_colliding(root, &QueryHead::Item(v1), &mut obstacles, &Default::default());
    assert_eq!(obstacles.len(), 1);
    assert_eq!(obstacles.iter().next().unwrap().item, ItemHandle::World(v2));

    world.kill_children(root);
    assert!(!world.arena().contains(v3));
    assert!(world.arena().contains(v2));
}

#[test]
fn commit_applies_branch_to_root() {
    let (mut world, _) = make_world();
    let root = world.root();

    let s1 = world
        .add_segment(root, make_segment(v(0, 0), v(1000, 0), 100, 0, NET1), false)
        .unwrap();

    let branch = world.branch(root);
    world.remove_item(branch, s1);
    let s2 = world
        .add_segment(branch, make_segment(v(5000, 0), v(6000, 0), 100, 0, NET1), false)
        .unwrap();

    world.commit(root, branch);

    // s1 removed (and garbage-collected), s2 now root-owned
    assert!(!world.arena().contains(s1));
    assert_eq!(world.index_items(root), vec![s2]);
    assert!(!world.node_exists(branch));

    let jt = world.find_joint(root, v(5000, 0), 0, Some(NetHandle(NET1))).unwrap();
    assert_eq!(jt.link_list(), vec![s2]);
    assert!(world.find_joint(root, v(0, 0), 0, Some(NetHandle(NET1))).is_none());
}

#[test]
fn nested_branch_copies_state() {
    let (mut world, _) = make_world();
    let root = world.root();

    let s1 = world
        .add_segment(root, make_segment(v(0, 0), v(1000, 0), 100, 0, NET1), false)
        .unwrap();

    let b1 = world.branch(root);
    let s2 = world
        .add_segment(b1, make_segment(v(1000, 0), v(2000, 0), 100, 0, NET1), false)
        .unwrap();

    // grandchild of root: clones b1's index/joints/overrides
    let b2 = world.branch(b1);
    assert_eq!(world.index_items(b2), vec![s2]);
    let jt = world.find_joint(b2, v(1000, 0), 0, Some(NetHandle(NET1))).unwrap();
    let mut links = jt.link_list();
    links.sort();
    assert_eq!(links, vec![s1, s2]);

    world.kill_children(root);
}

// ---------------------------------------------------------------------------
// AssembleLine
// ---------------------------------------------------------------------------

#[test]
fn assemble_line_multi_segment() {
    let (mut world, _) = make_world();
    let root = world.root();

    let s1 = world
        .add_segment(root, make_segment(v(0, 0), v(1000, 0), 100, 0, NET1), false)
        .unwrap();
    let s2 = world
        .add_segment(root, make_segment(v(1000, 0), v(2000, 0), 100, 0, NET1), false)
        .unwrap();
    let s3 = world
        .add_segment(root, make_segment(v(2000, 0), v(2000, 1000), 100, 0, NET1), false)
        .unwrap();

    let mut origin = -1;
    let line = world.assemble_line(root, s2, Some(&mut origin), false, false, true);

    assert_eq!(line.point_count(), 4);
    assert_eq!(line.cpoint(0), v(0, 0));
    assert_eq!(line.cpoint(1), v(1000, 0));
    assert_eq!(line.cpoint(2), v(2000, 0));
    assert_eq!(line.cpoint(3), v(2000, 1000));
    assert_eq!(line.links(), &[s1, s2, s3]);

    // origin segment index of s2 within the assembled line
    assert_eq!(origin, 1);

    // assembling from the first segment gives the same geometry
    let line2 = world.assemble_line(root, s1, None, false, false, true);
    assert_eq!(line2.cline().cpoints(), line.cline().cpoints());
}

#[test]
fn assemble_line_with_arc() {
    let (mut world, _) = make_world();
    let root = world.root();

    let s1 = world
        .add_segment(root, make_segment(v(0, 0), v(1000000, 0), 100, 0, NET1), false)
        .unwrap();

    // 90-degree arc from (1000000,0) to (2000000,1000000) centred at
    // (1000000,1000000), radius 1mm
    let arc_shape = ShapeArc::from_three_points(
        v(1000000, 0),
        v(1707107, 292893), // mid point of the arc
        v(2000000, 1000000),
        100,
    );
    let mut arc = Arc::new(arc_shape, Some(NetHandle(NET1)));
    arc.base.layers = LayerRange::single(0);
    let a1 = world.add_arc(root, arc, false).unwrap();

    let s2 = world
        .add_segment(
            root,
            make_segment(v(2000000, 1000000), v(3000000, 1000000), 100, 0, NET1),
            false,
        )
        .unwrap();

    let line = world.assemble_line(root, s1, None, false, false, true);

    assert_eq!(line.links(), &[s1, a1, s2]);
    assert_eq!(line.arc_count(), 1);
    assert_eq!(line.cpoint(0), v(0, 0));
    assert_eq!(line.clast_point(), v(3000000, 1000000));

    // determinism: assembling from the arc yields the same geometry
    let line2 = world.assemble_line(root, a1, None, false, false, true);
    assert_eq!(line2.cline().cpoints(), line.cline().cpoints());
    assert_eq!(line2.arc_count(), 1);
}

#[test]
fn assemble_line_loop_guard() {
    let (mut world, _) = make_world();
    let root = world.root();

    // a closed square loop of segments
    let pts = [v(0, 0), v(1000, 0), v(1000, 1000), v(0, 1000), v(0, 0)];
    let mut ids = Vec::new();
    for w in pts.windows(2) {
        ids.push(
            world
                .add_segment(root, make_segment(w[0], w[1], 100, 0, NET1), false)
                .unwrap(),
        );
    }

    // must terminate (guard hit) and contain all four segments
    let line = world.assemble_line(root, ids[0], None, false, false, true);
    assert_eq!(line.link_count(), 4);
    assert_eq!(line.segment_count(), 4);
    assert_eq!(line.cpoint(0), line.clast_point());
}

#[test]
fn assemble_line_stops_at_junction() {
    let (mut world, _) = make_world();
    let root = world.root();

    // T-junction at (1000,0)
    let s1 = world
        .add_segment(root, make_segment(v(0, 0), v(1000, 0), 100, 0, NET1), false)
        .unwrap();
    let _s2 = world
        .add_segment(root, make_segment(v(1000, 0), v(2000, 0), 100, 0, NET1), false)
        .unwrap();
    let _s3 = world
        .add_segment(root, make_segment(v(1000, 0), v(1000, 1000), 100, 0, NET1), false)
        .unwrap();

    let line = world.assemble_line(root, s1, None, false, false, true);
    assert_eq!(line.links(), &[s1]);
    assert_eq!(line.point_count(), 2);
}

#[test]
fn find_lines_between_joints() {
    let (mut world, _) = make_world();
    let root = world.root();

    let s1 = world
        .add_segment(root, make_segment(v(0, 0), v(1000, 0), 100, 0, NET1), false)
        .unwrap();
    let _s2 = world
        .add_segment(root, make_segment(v(1000, 0), v(2000, 0), 100, 0, NET1), false)
        .unwrap();

    let ja = world
        .find_joint(root, v(0, 0), 0, Some(NetHandle(NET1)))
        .unwrap()
        .clone_joint();
    let jb = world
        .find_joint(root, v(2000, 0), 0, Some(NetHandle(NET1)))
        .unwrap()
        .clone_joint();

    let lines = world.find_lines_between_joints(root, &ja, &jb);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].point_count(), 3);
    assert_eq!(lines[0].cpoint(0), v(0, 0));
    assert_eq!(lines[0].clast_point(), v(2000, 0));

    let _ = s1;
}

// ---------------------------------------------------------------------------
// HitTest / redundancy
// ---------------------------------------------------------------------------

#[test]
fn hit_test_finds_items_at_point() {
    let (mut world, _) = make_world();
    let root = world.root();

    let s1 = world
        .add_segment(root, make_segment(v(0, 0), v(1000, 0), 100, 0, NET1), false)
        .unwrap();
    let via = world.add_via(root, make_via(v(500000, 500000), NET1));

    let hits = world.hit_test(root, v(500, 0));
    let ids: Vec<_> = hits.ids().collect();
    assert!(ids.contains(&s1));
    assert!(!ids.contains(&via));

    let hits = world.hit_test(root, v(500000, 500000));
    let ids: Vec<_> = hits.ids().collect();
    assert!(ids.contains(&via));

    // SetEntry sanity
    for e in hits.items() {
        assert!(matches!(e, SetEntry::Item(_)));
    }
}

#[test]
fn redundant_segment_rejected() {
    let (mut world, _) = make_world();
    let root = world.root();

    let s1 = world
        .add_segment(root, make_segment(v(0, 0), v(1000, 0), 100, 0, NET1), false)
        .unwrap();

    // same geometry: rejected
    assert!(world
        .add_segment(root, make_segment(v(0, 0), v(1000, 0), 100, 0, NET1), false)
        .is_none());
    // reversed: also redundant
    assert!(world
        .add_segment(root, make_segment(v(1000, 0), v(0, 0), 100, 0, NET1), false)
        .is_none());
    // allowed when aAllowRedundant
    assert!(world
        .add_segment(root, make_segment(v(0, 0), v(1000, 0), 100, 0, NET1), true)
        .is_some());
    // zero-length: rejected
    assert!(world
        .add_segment(root, make_segment(v(0, 0), v(0, 0), 100, 0, NET1), true)
        .is_none());

    let _ = s1;
}

// ---------------------------------------------------------------------------
// Hulls (hand-computed octagons, geometry per pns_utils.cpp)
// ---------------------------------------------------------------------------

fn chain_points(c: &kicad_math::ShapeLineChain) -> Vec<(i32, i32)> {
    (0..c.point_count()).map(|i| (c.cpoint(i).x, c.cpoint(i).y)).collect()
}

#[test]
fn octagonal_hull_no_chamfer_is_inflated_rect() {
    let hull = octagonal_hull(v(0, 0), v(100, 100), 10, 0);
    assert!(hull.is_closed());
    assert_eq!(chain_points(&hull), vec![(-10, -10), (110, -10), (110, 110), (-10, 110)]);
}

#[test]
fn octagonal_hull_with_chamfer() {
    let hull = octagonal_hull(v(0, 0), v(100, 100), 10, 20);
    assert_eq!(
        chain_points(&hull),
        vec![
            (-10, 10),
            (10, -10),
            (90, -10),
            (110, 10),
            (110, 90),
            (90, 110),
            (10, 110),
            (-10, 90),
        ]
    );
}

#[test]
fn via_hull_octagon_matches_hand_computation() {
    // VIA::Hull: width = diameter, cl = clearance + walkaroundThickness/2,
    // chamfer = (2*cl + width) * (1 - 1/sqrt(2)), built over the bounding
    // square of the via.
    let via = make_via(v(0, 0), 1);
    let hull = via.hull(100000, 0, 0);

    let width = 50000; // diameter
    let cl = 100000;
    let chamfer = ((2 * cl + width) as f64 * (1.0 - std::f64::consts::FRAC_1_SQRT_2)) as i32;
    assert_eq!(chamfer, 73223);

    let p0 = -width / 2 - cl; // -125000
    let p1 = width / 2 + cl; // 125000

    assert_eq!(
        chain_points(&hull),
        vec![
            (p0, p0 + chamfer),
            (p0 + chamfer, p0),
            (p1 - chamfer, p0),
            (p1, p0 + chamfer),
            (p1, p1 - chamfer),
            (p1 - chamfer, p1),
            (p0 + chamfer, p1),
            (p0, p1 - chamfer),
        ]
    );
}

#[test]
fn segment_hull_zero_length_is_octagon() {
    // SegmentHull degenerates to an octagonal hull for zero-length segments.
    let seg = ShapeSegment::new(v(0, 0), v(0, 0), 200000);
    let hull = segment_hull(&seg, 100000, 0);

    // d = w/2 + cl = 200000; xx2 = KiROUND(2 * (1 - 1/sqrt(2)) * d) = 117157
    // octagon over the bounding square (-100000,-100000)..(100000,100000)
    // inflated by cl = 100000, chamfer = KiROUND(2*(1-1/sqrt(2))*d) = 117157
    assert_eq!(
        chain_points(&hull),
        vec![
            (-200000, -82843),
            (-82843, -200000),
            (82843, -200000),
            (200000, -82843),
            (200000, 82843),
            (82843, 200000),
            (-82843, 200000),
            (-200000, 82843),
        ]
    );
}

#[test]
fn segment_hull_horizontal_segment() {
    // Hand-computed from SegmentHull: d = w/2 + cl, x = 2/(1+sqrt(2))*d,
    // dr = KiROUND(d), xr2 = KiROUND(x/2).
    let seg = ShapeSegment::new(v(0, 0), v(10000, 0), 1000);
    let hull = segment_hull(&seg, 100, 0);

    // d = 600, x = 497.06, dr = 600, xr2 = 249 (KiROUND(248.53))
    let pts = chain_points(&hull);
    assert_eq!(pts.len(), 8);

    let expected = [
        (10249, 600),
        (10600, 249),
        (10600, -249),
        (10249, -600),
        (-249, -600),
        (-600, -249),
        (-600, 249),
        (-249, 600),
    ];

    // The hull may be emitted in either rotation direction depending on the
    // clockwise fix-up; both contain the same point set.
    let mut a = pts.clone();
    let mut b = expected.to_vec();
    a.sort();
    b.sort();
    assert_eq!(a, b);

    // every original endpoint is strictly inside the hull
    assert!(hull.point_inside_chain(v(0, 0), 0, false));
    assert!(hull.point_inside_chain(v(10000, 0), 0, false));
}

#[test]
fn segment_hull_diagonal_inside() {
    let seg = ShapeSegment::new(v(0, 0), v(5000, 5000), 1000);
    let hull = segment_hull(&seg, 200, 0);
    assert!(hull.is_closed());
    assert_eq!(hull.point_count(), 8);
    assert!(hull.point_inside_chain(v(2500, 2500), 0, false));
    // clearance respected: a point further than d from the line is outside
    assert!(!hull.point_inside_chain(v(5000, 0), 0, false));
}

// ---------------------------------------------------------------------------
// NearestObstacle / ClipToNearestObstacle
// ---------------------------------------------------------------------------

#[test]
fn nearest_obstacle_and_clip() {
    let (mut world, resolver) = make_world();
    let root = world.root();
    resolver.default_clearance.set(100000);

    // an obstacle via in the middle of a long horizontal route
    let via = world.add_raw(root, ItemData::Via(make_via(v(5000000, 0), 2)));

    let mut line = kicad_pns::Line::new();
    line.set_width(100000);
    line.base.layers = LayerRange::single(0);
    line.base.net = Some(NetHandle(1));
    let mut chain = kicad_math::ShapeLineChain::new();
    chain.append(v(0, 0));
    chain.append(v(10000000, 0));
    line.set_shape(chain);

    let via_hole = world.hole_of_item(via).unwrap();
    let obs = world
        .nearest_obstacle(root, &line, &CollisionSearchOptions::default())
        .expect("must hit the via");
    // The hole's hull (hole-to-copper clearance 210um) is larger than the
    // via copper hull (electrical clearance 100um), so its hull is hit first.
    assert_eq!(obs.item, ItemHandle::World(via_hole));
    // hull entry point is before the via, at via_x - (clearance + d/2 + w/2)
    // (modulo the octagon chamfer); definitely between 4.5mm and 5mm
    assert!(obs.ip_first.x > 4000000 && obs.ip_first.x < 5000000);

    let clipped = world.clip_line_to_nearest_obstacle(root, &line);
    assert!(clipped.point_count() >= 2);
    assert!(clipped.clast_point().x <= obs.ip_first.x);
}

// ---------------------------------------------------------------------------
// DIRECTION_45 (ported from kimath; sanity vs hand-derived C++ behaviour)
// ---------------------------------------------------------------------------

#[test]
fn direction45_basics() {
    use kicad_pns::{CornerMode, Direction, Direction45};

    let east = Direction45::from_vector(v(100, 0), false);
    assert_eq!(east.direction(), Direction::E);
    let ne = Direction45::from_vector(v(100, -100), false);
    assert_eq!(ne.direction(), Direction::NE);

    assert_eq!(east.right().direction(), Direction::SE);
    assert_eq!(east.left().direction(), Direction::NE);
    assert_eq!(east.opposite().direction(), Direction::W);
    assert!(east.is_obtuse(&ne));
    assert!(!east.is_diagonal());
    assert!(ne.is_diagonal());

    // BuildInitialTrace, MITERED_45, w > h: straight-first goes through
    // (w-h, 0); diagonal-first through (h, h).
    let trace =
        Direction45::default().build_initial_trace(v(0, 0), v(3000, 1000), false, CornerMode::Mitered45);
    let pts: Vec<_> = trace.cpoints().to_vec();
    assert_eq!(pts, vec![v(0, 0), v(2000, 0), v(3000, 1000)]);

    let trace =
        Direction45::default().build_initial_trace(v(0, 0), v(3000, 1000), true, CornerMode::Mitered45);
    let pts: Vec<_> = trace.cpoints().to_vec();
    assert_eq!(pts, vec![v(0, 0), v(1000, 1000), v(3000, 1000)]);

    // MITERED_90: straight-first elbow
    let trace =
        Direction45::default().build_initial_trace(v(0, 0), v(3000, 1000), false, CornerMode::Mitered90);
    let pts: Vec<_> = trace.cpoints().to_vec();
    assert_eq!(pts, vec![v(0, 0), v(3000, 0), v(3000, 1000)]);

    // single-segment shortcut
    let trace =
        Direction45::default().build_initial_trace(v(0, 0), v(1000, 1000), false, CornerMode::Mitered45);
    assert_eq!(trace.point_count(), 2);
}
