//! Scenario + property tests for the WALKAROUND router head
//! (`pns_walkaround.cpp`) and topology assembly (`pns_topology.cpp`).
//!
//! There are no walkaround/topology unit cases in
//! `qa/tests/pcbnew/test_pns_basics.cpp` (it only exercises the world model),
//! so these scenarios are hand-built against the world model with
//! `MOCK_RULE_RESOLVER`, with expected geometry derived from the hull builders
//! (see `via_hull_octagon_matches_hand_computation` in test_world_model.rs).

mod common;

use common::{make_via, make_world, MockRuleResolver};
use kicad_math::{ShapeLineChain, Vector2I};
use kicad_pns::pns_node::{NodeId, World};
use kicad_pns::{Line, NetHandle, Status, Walkaround, WalkPolicy};
use std::rc::Rc;

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

/// Build a 2-point horizontal line on layer 0, given net, from a to b.
fn make_line(a: Vector2I, b: Vector2I, width: i32, net: u64) -> Line {
    let mut chain = ShapeLineChain::new();
    chain.append(a);
    chain.append(b);
    let mut l = Line::new();
    l.set_width(width);
    l.base.layers = kicad_pns::LayerRange::single(0);
    l.base.net = Some(NetHandle(net));
    l.set_shape(chain);
    l
}

/// Disable the mock resolver clearance so the obstacle hull is the bare via
/// octagon (clearance defaults are large otherwise); we set a known clearance.
fn world_with_clearance(clearance: i32) -> (World, NodeId, Rc<MockRuleResolver>) {
    let (world, resolver) = make_world();
    resolver.default_clearance.set(clearance);
    let root = world.root();
    (world, root, resolver)
}

#[test]
fn walkaround_single_via_cw_is_collision_free_and_follows_hull() {
    // A horizontal trace on net 1 aimed straight through a via on net 2 (a
    // different net, so it is an obstacle). The CW walk should route the line
    // below the via, never colliding, while preserving both endpoints.
    let (mut world, root, _r) = world_with_clearance(50000);

    // Via centred at the origin, net 2 (obstacle for net-1 head).
    world.add_via(root, make_via(v(0, 0), 2));

    // Head: net 1, from (-500000,0) to (500000,0), width 10000.
    let head = make_line(v(-500000, 0), v(500000, 0), 10000, 1);

    let mut wk = Walkaround::new(&world);
    wk.set_allowed_policies(&[WalkPolicy::Cw]);
    let result = wk.route(&world, root, &head);

    let line = result.line(WalkPolicy::Cw);
    assert_eq!(result.status(WalkPolicy::Cw), Status::Done, "CW walk should finish");

    // endpoints preserved
    assert_eq!(line.cpoint(0), v(-500000, 0));
    assert_eq!(line.clast_point(), v(500000, 0));

    // The walked line is collision-free against the world.
    assert!(
        world
            .check_colliding(root, &kicad_pns::pns_node::QueryHead::Line(line), kicad_pns::pns_item::ANY_T)
            .is_none(),
        "CW walkaround result must not collide"
    );

    // It detoured (longer than the straight 1,000,000 line) ...
    assert!(line.cline().length() > 1_000_000, "walk must be longer than the straight line");

    // Exact hull-following geometry (deterministic 45-degree walk around the
    // via octagon; CW routes above the centre line in PNS screen coords).
    let pts: Vec<(i32, i32)> = (0..line.point_count())
        .map(|i| (line.cpoint(i).x, line.cpoint(i).y))
        .collect();
    assert_eq!(
        pts,
        vec![
            (-500000, 0),
            (-220000, 0),
            (-220000, -91127),
            (-91127, -220000),
            (91127, -220000),
            (220000, -91127),
            (220000, 0),
            (500000, 0),
        ]
    );
}

#[test]
fn walkaround_single_via_ccw_mirrors_cw() {
    let (mut world, root, _r) = world_with_clearance(50000);
    world.add_via(root, make_via(v(0, 0), 2));
    let head = make_line(v(-500000, 0), v(500000, 0), 10000, 1);

    let mut wk = Walkaround::new(&world);
    wk.set_allowed_policies(&[WalkPolicy::Ccw]);
    let result = wk.route(&world, root, &head);

    let line = result.line(WalkPolicy::Ccw);
    assert_eq!(result.status(WalkPolicy::Ccw), Status::Done);
    assert_eq!(line.cpoint(0), v(-500000, 0));
    assert_eq!(line.clast_point(), v(500000, 0));
    assert!(
        world
            .check_colliding(root, &kicad_pns::pns_node::QueryHead::Line(line), kicad_pns::pns_item::ANY_T)
            .is_none()
    );
    // CCW is the exact mirror of CW across the centre line.
    let pts: Vec<(i32, i32)> = (0..line.point_count())
        .map(|i| (line.cpoint(i).x, line.cpoint(i).y))
        .collect();
    assert_eq!(
        pts,
        vec![
            (-500000, 0),
            (-220000, 0),
            (-220000, 91127),
            (-91127, 220000),
            (91127, 220000),
            (220000, 91127),
            (220000, 0),
            (500000, 0),
        ]
    );
}

#[test]
fn walkaround_shortest_picks_collision_free_route() {
    let (mut world, root, _r) = world_with_clearance(50000);
    world.add_via(root, make_via(v(0, 0), 2));
    let head = make_line(v(-500000, 0), v(500000, 0), 10000, 1);

    let mut wk = Walkaround::new(&world);
    wk.set_allowed_policies(&[WalkPolicy::Shortest]);
    wk.set_pick_shortest_path(true);
    let result = wk.route(&world, root, &head);

    let line = result.line(WalkPolicy::Shortest);
    assert_eq!(result.status(WalkPolicy::Shortest), Status::Done);
    assert!(
        world
            .check_colliding(root, &kicad_pns::pns_node::QueryHead::Line(line), kicad_pns::pns_item::ANY_T)
            .is_none(),
        "shortest path must be collision-free"
    );
    // By symmetry CW and CCW are the same length, so C++ keeps CW (the tie
    // breaks to path_cw). It must be one of the two single-detour lengths.
    assert!(line.cline().length() > 1_000_000);
}

#[test]
fn walkaround_stuck_when_start_enclosed() {
    // Surround the start point with vias so the head's first vertex is inside
    // an obstacle hull: every walk must report STUCK (Line::Walkaround bails
    // when the first point is inside the hull, and the start-point policy fixup
    // marks it STUCK).
    let (mut world, root, _r) = world_with_clearance(50000);

    // A ring of vias tight around the start point (-? we put start at origin).
    for (dx, dy) in [(60000, 0), (-60000, 0), (0, 60000), (0, -60000)] {
        world.add_via(root, make_via(v(dx, dy), 2));
    }

    // Head starts at the origin (enclosed) and goes right.
    let head = make_line(v(0, 0), v(500000, 0), 10000, 1);

    let mut wk = Walkaround::new(&world);
    wk.set_allowed_policies(&[WalkPolicy::Cw]);
    let result = wk.route(&world, root, &head);

    assert_eq!(
        result.status(WalkPolicy::Cw),
        Status::Stuck,
        "an enclosed start must end STUCK"
    );
}

#[test]
fn walkaround_respects_iteration_limit() {
    // With a 0 iteration limit the loop body never runs; the post-walk fixup
    // turns ST_IN_PROGRESS into ST_ALMOST_DONE (and the start/end checks may
    // further refine it), so the router terminates deterministically rather
    // than spinning.
    let (mut world, root, _r) = world_with_clearance(50000);
    world.add_via(root, make_via(v(0, 0), 2));
    let head = make_line(v(-500000, 0), v(500000, 0), 10000, 1);

    let mut wk = Walkaround::new(&world);
    wk.set_allowed_policies(&[WalkPolicy::Cw]);
    wk.set_iteration_limit(0);
    let result = wk.route(&world, root, &head);

    // Did not finish the route (still passes straight through the obstacle), so
    // it is not DONE; it terminated without hanging.
    assert_ne!(result.status(WalkPolicy::Cw), Status::Done);
}

#[test]
fn walkaround_no_obstacle_is_done_unchanged() {
    // No obstacle on the head's net path -> the very first singleStep finds no
    // obstacle and marks the policy DONE with the line unchanged.
    let (mut world, root, _r) = world_with_clearance(50000);
    // A same-net via is not an obstacle (clearance is -1 for same net).
    world.add_via(root, make_via(v(0, 0), 1));
    let head = make_line(v(-500000, 0), v(500000, 0), 10000, 1);

    let mut wk = Walkaround::new(&world);
    wk.set_allowed_policies(&[WalkPolicy::Cw]);
    let result = wk.route(&world, root, &head);

    let line = result.line(WalkPolicy::Cw);
    assert_eq!(result.status(WalkPolicy::Cw), Status::Done);
    assert_eq!(line.point_count(), 2, "unchanged straight line");
    assert_eq!(line.cpoint(0), v(-500000, 0));
    assert_eq!(line.clast_point(), v(500000, 0));
}

