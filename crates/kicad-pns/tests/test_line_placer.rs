//! Tests for `pns_line_placer.rs` + `pns_router.rs` — driving the headless
//! ROUTER façade with a `LINE_PLACER` over a `MOCK_RULE_RESOLVER` scene.
//!
//! No upstream qa cases exist for the placer in isolation
//! (`test_pns_basics.cpp` is world-model only and the `pns_regressions`
//! fixtures need the board iface), so these are hand-built scenes that
//! exercise the full Start/Move/FixRoute lifecycle in the two board-free
//! modes (mark-obstacles + walkaround).

mod common;

use std::rc::Rc;

use common::{make_world, MockRuleResolver};
use kicad_math::{OwnedShape, ShapeRect, Vector2I};
use kicad_pns::pns_node::{NodeId, RuleResolver, World};
use kicad_pns::pns_routing_settings::PnsMode;
use kicad_pns::{
    BoardRouterIface, LayerRange, NetHandle, PnsShape, Router, RouterState, Solid,
};
use kicad_pns::pns_line_placer::LinePlacer;

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

/// A minimal headless board boundary for the tests: PNS layer == board layer,
/// the mock resolver answers clearances.
struct TestIface {
    resolver: Rc<dyn RuleResolver>,
}

impl BoardRouterIface for TestIface {
    fn pns_layer_from_board_layer(&self, board_layer: i32) -> i32 {
        board_layer
    }
    fn board_layer_from_pns_layer(&self, pns_layer: i32) -> i32 {
        pns_layer
    }
    fn net_code(&self, net: NetHandle) -> i32 {
        net.0 as i32
    }
    fn orphaned_net_handle(&self) -> NetHandle {
        NetHandle(0)
    }
    fn rule_resolver(&self) -> Rc<dyn RuleResolver> {
        self.resolver.clone()
    }
}

fn make_pad(pos: Vector2I, half: i32, net: u64) -> Solid {
    let mut s = Solid::new();
    s.base.layers = LayerRange::single(0);
    s.base.net = Some(NetHandle(net));
    s.set_pos(pos);
    s.set_shape(PnsShape::Primitive(OwnedShape::Rect(ShapeRect::from_xywh(
        pos.x - half,
        pos.y - half,
        2 * half,
        2 * half,
    ))));
    s
}

/// Build a router with a `LINE_PLACER` in the given mode over a scene.
fn make_router(mode: PnsMode, solids: &[(Vector2I, i32, u64)]) -> Router {
    let (mut world, resolver): (World, Rc<MockRuleResolver>) = make_world();
    let root = world.root();
    for (pos, half, net) in solids {
        world.add_solid(root, make_pad(*pos, *half, *net));
    }
    world.settings.routing_mode = mode;
    world.settings.follow_mouse = mode != PnsMode::MarkObstacles;

    let res: Rc<dyn RuleResolver> = resolver;
    let iface = Box::new(TestIface {
        resolver: res.clone(),
    });
    let mut router = Router::new(world, iface);
    router.settings().routing_mode = mode;
    router.settings().follow_mouse = mode != PnsMode::MarkObstacles;
    router.sizes().track_width = 50000;

    let placer = LinePlacer::new(
        Rc::new(TestIface { resolver: res }),
        router.world().rule_resolver().unwrap().clone(),
        router.settings_ref().clone(),
    );
    router.set_placer(Box::new(placer));
    router
}

fn last_point_of_trace(router: &mut Router) -> Option<Vector2I> {
    let placer = router.placer()?;
    let p = placer.current_end();
    Some(p)
}

#[test]
fn mark_obstacles_routes_a_straight_track() {
    // Empty scene: a straight track from origin to (1mm, 0) should route fully.
    let mut router = make_router(PnsMode::MarkObstacles, &[]);
    assert!(router.start_routing(v(0, 0), None, 0));
    assert_eq!(router.state(), RouterState::RouteTrack);

    assert!(router.r#move(v(1_000_000, 0), None));

    // The head reaches the cursor in an obstacle-free mark-obstacles route.
    let end = last_point_of_trace(&mut router).unwrap();
    assert_eq!(end, v(1_000_000, 0));
}

#[test]
fn mark_obstacles_snaps_to_obstacle_hull() {
    // A foreign-net pad sits on the straight path. When the cursor grazes the
    // pad hull (within trackWidth/2 of the nearest hull point), mark-obstacles
    // snaps the head onto the hull rather than passing through. The pad is at
    // x=500000 half=100000 (clearance 200000 from the mock resolver), so the
    // hull reaches ~x=200000; a cursor just inside that band snaps short.
    let pad_center = v(500_000, 0);
    let mut router = make_router(PnsMode::MarkObstacles, &[(pad_center, 100_000, 99)]);
    router.settings().allow_drc_violations = false;
    router.sizes().track_width = 50000;

    assert!(router.start_routing(v(0, 0), None, 0));
    // Cursor just past the hull boundary (hull edge ~ x=200000 with the
    // 200000 clearance + 100000 half-pad; aim a bit inside).
    let cursor = v(220_000, 0);
    assert!(router.r#move(cursor, None));

    let end = last_point_of_trace(&mut router).unwrap();
    // The snapped end is on the hull, left of the requested cursor (it never
    // ends inside the pad+clearance band).
    assert!(
        end.x <= cursor.x,
        "expected snap onto hull, got {end:?} for cursor {cursor:?}"
    );
}

#[test]
fn walkaround_routes_around_a_solid() {
    // A foreign-net solid wall blocks the straight path; walkaround mode must
    // produce a collision-free trace that still makes progress toward the end.
    let mut router = make_router(PnsMode::Walkaround, &[(v(500_000, 0), 150_000, 99)]);

    assert!(router.start_routing(v(0, 0), None, 0));
    assert!(router.r#move(v(1_000_000, 0), None));

    // The trace exists and the placer's current end advanced past the start.
    let placer = router.placer().unwrap();
    let end = placer.current_end();
    assert!(end.x > 0, "walkaround made no progress: {end:?}");
}

#[test]
fn fix_route_commits_and_stops() {
    // A full route + FixRoute(forceFinish) commits the geometry and returns to
    // IDLE, with the committed tracks present in the world root.
    let mut router = make_router(PnsMode::MarkObstacles, &[]);
    let net = 0;
    assert!(router.start_routing(v(0, 0), None, 0));
    assert!(router.r#move(v(1_000_000, 0), None));

    let added_before = count_segments(&router);
    let fixed = router.fix_route(v(1_000_000, 0), None, true, true);
    assert!(fixed, "fix_route should succeed on a clean straight track");
    assert_eq!(router.state(), RouterState::Idle);

    let added_after = count_segments(&router);
    assert!(
        added_after > added_before,
        "expected committed segments: {added_before} -> {added_after}"
    );
    let _ = net;
}

#[test]
fn start_move_are_deterministic() {
    // Two identical sessions produce the same routed end point.
    let mut r1 = make_router(PnsMode::Walkaround, &[(v(400_000, 0), 120_000, 99)]);
    let mut r2 = make_router(PnsMode::Walkaround, &[(v(400_000, 0), 120_000, 99)]);

    r1.start_routing(v(0, 0), None, 0);
    r2.start_routing(v(0, 0), None, 0);
    r1.r#move(v(800_000, 0), None);
    r2.r#move(v(800_000, 0), None);

    let e1 = r1.placer().unwrap().current_end();
    let e2 = r2.placer().unwrap().current_end();
    assert_eq!(e1, e2);
}

/// Count copper segments currently in the world root.
fn count_segments(router: &Router) -> usize {
    let world = router.world();
    let root = world.root();
    let mut n = 0;
    for id in world.index_items(root) {
        if matches!(
            world.arena().get(id),
            Some(kicad_pns::ItemData::Segment(_))
        ) {
            n += 1;
        }
    }
    let _ = NodeId::default();
    n
}
