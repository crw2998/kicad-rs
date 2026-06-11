//! Tests for `pns_dragger.rs` — the `DRAGGER` ([`DragAlgo`]) driven through the
//! `Router` façade over a `MOCK_RULE_RESOLVER` scene. No upstream
//! placer/dragger-only qa cases exist (`test_pns_basics.cpp` is world-model
//! only); these are hand-built scenes exercising the Start/Drag/FixRoute
//! lifecycle in mark-obstacles and shove modes.

mod common;

use std::rc::Rc;

use common::{make_world, MockRuleResolver};
use kicad_math::{Seg, Vector2I};
use kicad_pns::pns_node::{RuleResolver, World};
use kicad_pns::pns_routing_settings::PnsMode;
use kicad_pns::{
    drag_mode, BoardRouterIface, Dragger, ItemSet, LayerRange, NetHandle, Router, RouterState,
    Segment,
};

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

struct TestIface {
    resolver: Rc<dyn RuleResolver>,
}
impl BoardRouterIface for TestIface {
    fn pns_layer_from_board_layer(&self, l: i32) -> i32 {
        l
    }
    fn board_layer_from_pns_layer(&self, l: i32) -> i32 {
        l
    }
    fn net_code(&self, net: NetHandle) -> i32 {
        net.0 as i32
    }
    fn rule_resolver(&self) -> Rc<dyn RuleResolver> {
        self.resolver.clone()
    }
}

/// Build a world with a 3-segment horizontal track on net `net`, return the
/// (router, the middle segment's item id).
fn scene(mode: PnsMode) -> (Router, kicad_pns::ItemId) {
    let (mut world, resolver): (World, Rc<MockRuleResolver>) = make_world();
    let root = world.root();

    // horizontal track: (0,0)-(1M,0)-(2M,0)-(3M,0), width 250000, net 1.
    let net = Some(NetHandle(1));
    let pts = [v(0, 0), v(1_000_000, 0), v(2_000_000, 0), v(3_000_000, 0)];
    let mut mid_id = None;
    for w in pts.windows(2) {
        let mut s = Segment::new(Seg::new(w[0], w[1]), net);
        s.set_width(250_000);
        s.base.layers = LayerRange::single(0);
        let id = world.add_segment(root, s, true).unwrap();
        if w[0] == v(1_000_000, 0) {
            mid_id = Some(id);
        }
    }
    world.settings.routing_mode = mode;

    let res: Rc<dyn RuleResolver> = resolver;
    let iface = Box::new(TestIface { resolver: res.clone() });
    let mut router = Router::new(world, iface);
    router.settings().routing_mode = mode;
    router.set_dragger(Box::new(Dragger::new(mode)));
    (router, mid_id.unwrap())
}

#[test]
fn drag_segment_mark_obstacles_moves_track() {
    let (mut router, seg_id) = scene(PnsMode::MarkObstacles);

    let mut prims = ItemSet::new();
    prims.add(seg_id);

    // start dragging the middle segment from its midpoint.
    assert!(router.start_dragging(v(1_500_000, 0), &prims, drag_mode::SEGMENT));
    assert_eq!(router.state(), RouterState::DragSegment);

    // drag it down to y = 500000.
    assert!(router.r#move(v(1_500_000, 500_000), None));

    // the dragger's current node should differ from the root and carry the
    // moved geometry.
    let root = router.world().root();
    let dragger = router.dragger().unwrap();
    let node = dragger.current_node();
    assert_ne!(node, root, "dragger should branch a new node");
}

#[test]
fn drag_segment_shove_runs_without_panic() {
    // A second track sits below; dragging the first into it must shove, not
    // panic, and keep the session live.
    let (mut world, resolver): (World, Rc<MockRuleResolver>) = make_world();
    let root = world.root();
    let net1 = Some(NetHandle(1));
    let net2 = Some(NetHandle(2));

    let mut top = Segment::new(Seg::new(v(0, 0), v(3_000_000, 0)), net1);
    top.set_width(250_000);
    top.base.layers = LayerRange::single(0);
    let top_id = world.add_segment(root, top, true).unwrap();

    let mut bot = Segment::new(Seg::new(v(0, 1_000_000), v(3_000_000, 1_000_000)), net2);
    bot.set_width(250_000);
    bot.base.layers = LayerRange::single(0);
    world.add_segment(root, bot, true).unwrap();

    world.settings.routing_mode = PnsMode::Shove;
    let res: Rc<dyn RuleResolver> = resolver;
    let mut router = Router::new(world, Box::new(TestIface { resolver: res }));
    router.settings().routing_mode = PnsMode::Shove;
    router.set_dragger(Box::new(Dragger::new(PnsMode::Shove)));

    let mut prims = ItemSet::new();
    prims.add(top_id);
    assert!(router.start_dragging(v(1_500_000, 0), &prims, drag_mode::SEGMENT));
    // drag the top track toward the bottom one.
    let _ = router.r#move(v(1_500_000, 800_000), None);
    // The drag session is still alive; no panic.
    assert_eq!(router.state(), RouterState::DragSegment);
}
