//! Scenario tests for the SHOVE engine (`pns_shove.cpp`) and
//! `VIA::PushoutForce` (`pns_via.cpp`).
//!
//! There are no shove unit cases in `qa/tests/pcbnew/test_pns_basics.cpp`
//! (it only exercises the world model) and no shove regression data under
//! `qa/` or `tools/`, so these scenarios are hand-built against the world
//! model with `MOCK_RULE_RESOLVER`. Expected geometry is hand-derived from
//! the hull builders (`SEGMENT::Hull` / `PNS::SegmentHull`) — see the
//! comments at each test.

mod common;

use common::{make_segment, make_via, make_world, MockRuleResolver};
use kicad_math::{ShapeCircle, ShapeLineChain, Vector2I};
use kicad_pns::pns_node::{NodeId, World};
use kicad_pns::pns_item::ANY_T;
use kicad_pns::{
    ItemData, ItemId, LayerRange, Line, NetHandle, PnsShape, QueryHead, Shove, ShoveStatus,
    Solid,
};
use kicad_math::OwnedShape;
use std::rc::Rc;

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

/// A 2-point line on layer 0.
fn make_line(a: Vector2I, b: Vector2I, width: i32, net: u64) -> Line {
    let mut chain = ShapeLineChain::new();
    chain.append(a);
    chain.append(b);
    let mut l = Line::new();
    l.set_width(width);
    l.base.layers = LayerRange::single(0);
    l.base.net = Some(NetHandle(net));
    l.set_shape(chain);
    l
}

fn world_with_clearance(clearance: i32) -> (World, NodeId, Rc<MockRuleResolver>) {
    let (world, resolver) = make_world();
    resolver.default_clearance.set(clearance);
    let root = world.root();
    (world, root, resolver)
}

/// All items visible in a node (branch items + non-overridden root items).
fn visible_items(world: &World, node: NodeId) -> Vec<ItemId> {
    let mut items = world.index_items(node);
    if node != world.root() {
        for id in world.index_items(world.root()) {
            if !world.overrides(node, id) {
                items.push(id);
            }
        }
    }
    items
}

/// Assert that no item in the node collides with anything else at the
/// resolver's clearances.
fn assert_no_collisions(world: &World, node: NodeId) {
    for id in visible_items(world, node) {
        let obs = world.check_colliding(node, &QueryHead::Item(id), ANY_T);
        assert!(
            obs.is_none(),
            "item {:?} ({:?}) still collides: {:?}",
            id,
            world.arena().item(id).kind(),
            obs
        );
    }
}

/// Assemble the line containing the segment link found at `joint_pos` for
/// `net` on layer 0 and return its vertex list.
fn assembled_points(world: &World, node: NodeId, joint_pos: Vector2I, net: u64) -> Vec<Vector2I> {
    let jt = world
        .find_joint(node, joint_pos, 0, Some(NetHandle(net)))
        .unwrap_or_else(|| panic!("no joint at {:?} for net {}", joint_pos, net));
    let link = jt
        .link_list()
        .into_iter()
        .find(|id| {
            matches!(
                world.arena().item(*id),
                ItemData::Segment(_) | ItemData::Arc(_)
            )
        })
        .expect("joint has a linked segment");
    let line = world.assemble_line(node, link, None, false, false, true);
    (0..line.point_count()).map(|i| line.cpoint(i)).collect()
}

// ---------------------------------------------------------------------------
// 1. Single colliding segment is pushed to exactly the hull-offset position.
// ---------------------------------------------------------------------------

/// Head (net 1): horizontal segment (-2e6,0)→(2e6,0), width 100000.
/// Obstacle B (net 2): horizontal (-4e6,200000)→(4e6,200000), width 100000.
/// Clearance 200000.
///
/// `SEGMENT::Hull( clearance, obstacleWidth )` of the head segment
/// (pns_utils::segment_hull):
///   cl = 200000 + 100000/2 = 250000;  d = 50000 + 250000 = 300000
///   x  = 2/(1+sqrt(2)) * d = 248528.137; dr = 300000; xr2 = 124264
/// giving the octagon with top edge y=300000 between x=±2124264 and 45°
/// chamfers down to y=124264 at x=±2300000.  B (at y=200000) enters/exits
/// the chamfers at x = ±(2300000 - (200000-124264)) = ±2224264, so the
/// walked line is exactly:
///   (-4e6,2e5) (-2224264,2e5) (-2124264,3e5) (2124264,3e5)
///   (2224264,2e5) (4e6,2e5)
#[test]
fn shove_single_segment_to_hull_offset() {
    let (mut world, root, _r) = world_with_clearance(200000);

    world.add_raw(
        root,
        ItemData::Segment(make_segment(v(-4_000_000, 200_000), v(4_000_000, 200_000), 100_000, 0, 2)),
    );

    let head = make_line(v(-2_000_000, 0), v(2_000_000, 0), 100_000, 1);

    let mut shove = Shove::new(root);
    shove.add_heads_line(&world, &head, kicad_pns::SHP_SHOVE);
    let st = shove.run(&mut world);

    assert_eq!(st, ShoveStatus::Ok);

    let node = shove.current_node();
    assert_ne!(node, root);

    let pts = assembled_points(&world, node, v(-4_000_000, 200_000), 2);

    let expected = vec![
        v(-4_000_000, 200_000),
        v(-2_224_264, 200_000),
        v(-2_124_264, 300_000),
        v(2_124_264, 300_000),
        v(2_224_264, 200_000),
        v(4_000_000, 200_000),
    ];

    assert_eq!(pts, expected, "shoved line should follow the head hull exactly");

    // The shoved line gets rank = head rank (100000) - 1.
    let jt = world.find_joint(node, v(-4_000_000, 200_000), 0, Some(NetHandle(2))).unwrap();
    for id in jt.link_list() {
        if matches!(world.arena().item(id), ItemData::Segment(_)) {
            assert_eq!(world.arena().item(id).base().rank, 99_999);
        }
    }

    // The root is untouched.
    let root_pts = assembled_points(&world, root, v(-4_000_000, 200_000), 2);
    assert_eq!(root_pts, vec![v(-4_000_000, 200_000), v(4_000_000, 200_000)]);

    // Heads: the head line itself was not modified.
    assert!(!shove.heads_modified(-1));

    assert_no_collisions(&world, node);
}

// ---------------------------------------------------------------------------
// 2. Chained shove: the head pushes B, B pushes C.
// ---------------------------------------------------------------------------

#[test]
fn shove_chained_propagation() {
    let (mut world, root, _r) = world_with_clearance(200000);

    // B (net 2) at y=200000, C (net 3) at y=450000: B and C are mutually
    // clear (gap 250000 < 300000? no: required between B and C is
    // 200000 + 50000 + 50000 = 300000 > 250000 — make it 510000 so the
    // initial scene is collision-free) — C only collides after B is shoved.
    world.add_raw(
        root,
        ItemData::Segment(make_segment(v(-4_000_000, 200_000), v(4_000_000, 200_000), 100_000, 0, 2)),
    );
    world.add_raw(
        root,
        ItemData::Segment(make_segment(v(-4_000_000, 510_000), v(4_000_000, 510_000), 100_000, 0, 3)),
    );

    // initial scene must be legal
    assert_no_collisions(&world, root);

    let head = make_line(v(-2_000_000, 0), v(2_000_000, 0), 100_000, 1);

    let mut shove = Shove::new(root);
    shove.add_heads_line(&world, &head, kicad_pns::SHP_SHOVE);
    let st = shove.run(&mut world);

    assert_eq!(st, ShoveStatus::Ok);

    let node = shove.current_node();

    // B was pushed to the head hull (apex at y=300000, see previous test) and
    // C was pushed away from B's new shape in turn (apex y = 300000 + 300000).
    let b_pts = assembled_points(&world, node, v(-4_000_000, 200_000), 2);
    assert_eq!(b_pts.first(), Some(&v(-4_000_000, 200_000)));
    assert_eq!(b_pts.last(), Some(&v(4_000_000, 200_000)));
    assert_eq!(b_pts.iter().map(|p| p.y).max(), Some(300_000));

    let c_pts = assembled_points(&world, node, v(-4_000_000, 510_000), 3);
    assert_eq!(c_pts.first(), Some(&v(-4_000_000, 510_000)));
    assert_eq!(c_pts.last(), Some(&v(4_000_000, 510_000)));
    assert_eq!(c_pts.iter().map(|p| p.y).max(), Some(600_000));

    // Ranks: B = head-1, C = B-1.
    let b_rank = {
        let jt = world.find_joint(node, v(-4_000_000, 200_000), 0, Some(NetHandle(2))).unwrap();
        jt.link_list()
            .into_iter()
            .filter(|id| matches!(world.arena().item(*id), ItemData::Segment(_)))
            .map(|id| world.arena().item(id).base().rank)
            .min()
            .unwrap()
    };
    let c_rank = {
        let jt = world.find_joint(node, v(-4_000_000, 510_000), 0, Some(NetHandle(3))).unwrap();
        jt.link_list()
            .into_iter()
            .filter(|id| matches!(world.arena().item(*id), ItemData::Segment(_)))
            .map(|id| world.arena().item(id).base().rank)
            .min()
            .unwrap()
    };
    assert_eq!(b_rank, 99_999);
    assert_eq!(c_rank, 99_998);

    assert_no_collisions(&world, node);
}

// ---------------------------------------------------------------------------
// 3. VIA::PushoutForce — hand-computed MTV.
// ---------------------------------------------------------------------------

/// Via (net 2, dia 50000, drill 10000) at (100000, 0); obstacle segment
/// (net 1, width 100000) vertical at x=300000.
///
/// Required centre-to-centreline separation (copper): clearance 200000 +
/// segment width/2 (50000) + via radius (25000) = 275000.  Current distance
/// is 200000, so the accumulated force is exactly (-75000, 0).
#[test]
fn via_pushout_force_matches_hand_computed_mtv() {
    let (mut world, root, _r) = world_with_clearance(200000);

    world.add_raw(
        root,
        ItemData::Segment(make_segment(v(300_000, -2_000_000), v(300_000, 2_000_000), 100_000, 0, 1)),
    );

    let via = make_via(v(100_000, 0), 2);

    let mut force = v(0, 0);
    let ok = via.pushout_force(&world, root, v(-1, 0), &mut force, ANY_T, 40);

    assert!(ok, "pushout must succeed");
    assert_eq!(force, v(-75_000, 0), "hand-computed MTV");

    // The via moved by the force no longer collides; 2nm less does.
    let mut moved = via.clone_item();
    moved.set_pos(via.pos() + force);
    assert!(world.check_colliding(root, &QueryHead::Via(&moved), ANY_T).is_none());

    let mut nearly = via.clone_item();
    nearly.set_pos(via.pos() + force + v(2, 0));
    assert!(world.check_colliding(root, &QueryHead::Via(&nearly), ANY_T).is_some());
}

/// A via squeezed between two obstacle walls too close together: the force
/// propagation oscillates and gives up (`iter == aMaxIterations`).
#[test]
fn via_pushout_force_fails_when_enclosed() {
    let (mut world, root, _r) = world_with_clearance(200000);

    world.add_raw(
        root,
        ItemData::Segment(make_segment(v(150_000, -2_000_000), v(150_000, 2_000_000), 100_000, 0, 1)),
    );
    world.add_raw(
        root,
        ItemData::Segment(make_segment(v(-150_000, -2_000_000), v(-150_000, 2_000_000), 100_000, 0, 3)),
    );

    let via = make_via(v(0, 0), 2);
    let mut force = v(0, 0);
    let ok = via.pushout_force(&world, root, v(0, -1), &mut force, ANY_T, 10);

    assert!(!ok, "no legal position between the walls");
}

// ---------------------------------------------------------------------------
// 4. pushOrShoveVia: the via is relocated and its connected segment follows.
// ---------------------------------------------------------------------------

/// Head (net 1): vertical at x=-200000.  Via (net 2) at (0,0) with a
/// connected segment to (2e6, 0).
///
/// MTV: `SHOVE::getClearance(line, via)` takes the max of the copper
/// clearance (200000) and the hole-to-copper clearance (210000) because the
/// via has a hole, so the required separation is 210000 + head width/2
/// (50000) + via radius (25000) = 285000; the via sits at 200000, so it is
/// pushed to exactly (85000, 0) and the fan-out segment is dragged with it.
#[test]
fn shove_via_with_fanout_segment() {
    let (mut world, root, _r) = world_with_clearance(200000);

    let via_id = world.add_via(root, make_via(v(0, 0), 2));
    world.add_raw(
        root,
        ItemData::Segment(make_segment(v(0, 0), v(2_000_000, 0), 50_000, 0, 2)),
    );

    let head = make_line(v(-200_000, -2_000_000), v(-200_000, 2_000_000), 100_000, 1);

    let mut shove = Shove::new(root);
    shove.add_heads_line(&world, &head, kicad_pns::SHP_SHOVE);
    let st = shove.run(&mut world);

    assert_eq!(st, ShoveStatus::Ok);

    let node = shove.current_node();

    // The original via is overridden in the branch; the new one is at
    // (75000, 0).
    assert!(world.overrides(node, via_id));

    let handle = kicad_pns::ViaHandle {
        valid: true,
        pos: v(85_000, 0),
        layers: LayerRange::new(0, 2),
        net: Some(NetHandle(2)),
    };
    let moved = world.find_via_by_handle(node, &handle);
    assert!(moved.is_some(), "via must be at exactly (85000, 0)");

    // Via rank: pushed with aNextRank = head rank - 1.
    assert_eq!(world.arena().item(moved.unwrap()).base().rank, 99_999);

    // The fan-out segment follows the via: assembled from the far joint, it
    // now ends at the new via position.
    let pts = assembled_points(&world, node, v(2_000_000, 0), 2);
    assert_eq!(pts, vec![v(2_000_000, 0), v(85_000, 0)]);

    assert_no_collisions(&world, node);
}

/// A lone (stitching) via with no fan-out: pushOrShoveVia takes the proxy
/// tmp-line path.
#[test]
fn shove_lone_stitching_via() {
    let (mut world, root, _r) = world_with_clearance(200000);

    world.add_via(root, make_via(v(0, 0), 2));

    let head = make_line(v(-200_000, -2_000_000), v(-200_000, 2_000_000), 100_000, 1);

    let mut shove = Shove::new(root);
    shove.add_heads_line(&world, &head, kicad_pns::SHP_SHOVE);
    let st = shove.run(&mut world);

    assert_eq!(st, ShoveStatus::Ok);

    let node = shove.current_node();
    // Same hole-aware clearance as in shove_via_with_fanout_segment.
    let handle = kicad_pns::ViaHandle {
        valid: true,
        pos: v(85_000, 0),
        layers: LayerRange::new(0, 2),
        net: Some(NetHandle(2)),
    };
    assert!(world.find_via_by_handle(node, &handle).is_some());
    assert_no_collisions(&world, node);
}

// ---------------------------------------------------------------------------
// 5. ShoveDraggingVia (AddHeads(via)+Run wrapper).
// ---------------------------------------------------------------------------

#[test]
fn shove_dragging_via_moves_via_and_fanout() {
    let (mut world, root, _r) = world_with_clearance(200000);

    let via = make_via(v(0, 0), 2);
    let old_handle = via.make_handle();
    world.add_via(root, via);
    world.add_raw(
        root,
        ItemData::Segment(make_segment(v(0, 0), v(2_000_000, 0), 50_000, 0, 2)),
    );

    let mut shove = Shove::new(root);
    let (st, new_via) = shove.shove_dragging_via(&mut world, old_handle, v(-500_000, -250_000));

    assert_eq!(st, ShoveStatus::Ok);
    assert!(new_via.valid);
    assert_eq!(new_via.pos, v(-500_000, -250_000));
    assert!(shove.heads_modified(-1));

    let node = shove.current_node();
    assert!(world.find_via_by_handle(node, &new_via).is_some());

    // The fan-out segment was dragged along: it now ends at the via.
    let pts = assembled_points(&world, node, v(2_000_000, 0), 2);
    assert_eq!(pts.first(), Some(&v(2_000_000, 0)));
    assert_eq!(pts.last(), Some(&v(-500_000, -250_000)));

    assert_no_collisions(&world, node);
}

// ---------------------------------------------------------------------------
// 6. Springback: pop restores prior geometry exactly.
// ---------------------------------------------------------------------------

#[test]
fn springback_restores_geometry_when_head_moves_away() {
    let (mut world, root, _r) = world_with_clearance(200000);

    world.add_raw(
        root,
        ItemData::Segment(make_segment(v(-4_000_000, 200_000), v(4_000_000, 200_000), 100_000, 0, 2)),
    );

    let mut shove = Shove::new(root);

    // The placer locks the starting node at the bottom of the springback
    // stack (LINE_PLACER calls AddLockedSpringbackNode); reduceSpringback
    // pops only while the stack holds more than one frame.
    shove.add_locked_springback_node(root);

    // Run 1: colliding head shoves B.
    let head1 = make_line(v(-2_000_000, 0), v(2_000_000, 0), 100_000, 1);
    shove.add_heads_line(&world, &head1, kicad_pns::SHP_SHOVE);
    assert_eq!(shove.run(&mut world), ShoveStatus::Ok);

    let node1 = shove.current_node();
    let shoved_pts = assembled_points(&world, node1, v(-4_000_000, 200_000), 2);
    assert!(shoved_pts.len() > 2, "B was shoved");

    // Run 2: the head moved far away — the springback stack pops node1 and B
    // springs back to its original straight shape.
    let head2 = make_line(v(-2_000_000, -5_000_000), v(2_000_000, -5_000_000), 100_000, 1);
    shove.clear_heads();
    shove.add_heads_line(&world, &head2, kicad_pns::SHP_SHOVE);
    assert_eq!(shove.run(&mut world), ShoveStatus::Ok);

    let node2 = shove.current_node();
    assert!(!world.node_exists(node1), "popped springback node is destroyed");

    let restored = assembled_points(&world, node2, v(-4_000_000, 200_000), 2);
    assert_eq!(
        restored,
        vec![v(-4_000_000, 200_000), v(4_000_000, 200_000)],
        "popped springback must restore the original geometry exactly"
    );

    assert_no_collisions(&world, node2);
}

// ---------------------------------------------------------------------------
// 7. Failure outcomes (STUCK): restore-on-failure leaves the root untouched.
// ---------------------------------------------------------------------------

/// The head ends in the middle of a large solid: the walkaround fallback can
/// never finish (`ST_DONE`), so the shove reports SH_INCOMPLETE and restores.
#[test]
fn shove_stuck_on_enclosing_solid_restores_root() {
    let (mut world, root, _r) = world_with_clearance(200000);

    let mut solid = Solid::new();
    solid.base.layers = LayerRange::single(0);
    solid.base.net = Some(NetHandle(2));
    solid.pos = v(0, 0);
    solid.set_shape(PnsShape::Primitive(OwnedShape::Circle(ShapeCircle::new(
        v(0, 0),
        500_000,
    ))));
    world.add_solid(root, solid);

    let head = make_line(v(-3_000_000, 0), v(0, 0), 100_000, 1);

    let mut shove = Shove::new(root);
    shove.add_heads_line(&world, &head, kicad_pns::SHP_SHOVE);
    let st = shove.run(&mut world);

    assert_eq!(st, ShoveStatus::Incomplete);

    // Restore-on-failure: the working branch was destroyed and the current
    // node is back at the pre-shove parent (the root).
    assert_eq!(shove.current_node(), root);

    // Root contents: just the solid (+ nothing from the failed head).
    let items = world.index_items(root);
    assert_eq!(items.len(), 1);
    assert!(matches!(world.arena().item(items[0]), ItemData::Solid(_)));
}

/// Iteration-cap exhaustion: with a zero iteration budget even a resolvable
/// scene reports SH_INCOMPLETE (mirrors the C++ main loop) and restores.
#[test]
fn shove_iteration_cap_exhaustion_restores() {
    let (mut world, root, _r) = world_with_clearance(200000);
    world.settings.shove_iteration_limit = 0;

    world.add_raw(
        root,
        ItemData::Segment(make_segment(v(-4_000_000, 200_000), v(4_000_000, 200_000), 100_000, 0, 2)),
    );

    let head = make_line(v(-2_000_000, 0), v(2_000_000, 0), 100_000, 1);

    let mut shove = Shove::new(root);
    shove.add_heads_line(&world, &head, kicad_pns::SHP_SHOVE);
    let st = shove.run(&mut world);

    assert_eq!(st, ShoveStatus::Incomplete);
    assert_eq!(shove.current_node(), root);

    // B is untouched in the root.
    let pts = assembled_points(&world, root, v(-4_000_000, 200_000), 2);
    assert_eq!(pts, vec![v(-4_000_000, 200_000), v(4_000_000, 200_000)]);
}

// ---------------------------------------------------------------------------
// 8. Springback stack management API.
// ---------------------------------------------------------------------------

#[test]
fn springback_lock_and_rewind() {
    let (mut world, root, _r) = world_with_clearance(200000);

    world.add_raw(
        root,
        ItemData::Segment(make_segment(v(-4_000_000, 200_000), v(4_000_000, 200_000), 100_000, 0, 2)),
    );

    let mut shove = Shove::new(root);

    let head1 = make_line(v(-2_000_000, 0), v(2_000_000, 0), 100_000, 1);
    shove.add_heads_line(&world, &head1, kicad_pns::SHP_SHOVE);
    assert_eq!(shove.run(&mut world), ShoveStatus::Ok);

    let node1 = shove.current_node();

    // Lock node1's frame... (AddLockedSpringbackNode is for externally
    // created nodes; here we exercise Unlock/RewindTo on the shove's own
    // frame.)
    assert!(shove.rewind_springback_to(&mut world, node1));
    assert_eq!(shove.current_node(), root);
    assert!(world.node_exists(node1), "rewind kills children, not the node itself");

    // Rewinding to an unknown node fails.
    assert!(!shove.rewind_springback_to(&mut world, node1));
}
