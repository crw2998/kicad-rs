//! Property tests for the SHOVE engine (`pns_shove.cpp`):
//!
//! * after any successful `Run()`, no collisions remain among the items of
//!   the resulting node at their resolved clearances (same resolver);
//! * springback push/pop is an exact inverse on the world state;
//! * shoving is deterministic;
//! * a failed shove restores the pre-shove world exactly.

mod common;

use common::{make_segment, make_world, MockRuleResolver};
use kicad_math::{ShapeLineChain, Vector2I};
use kicad_pns::pns_item::ANY_T;
use kicad_pns::pns_node::{NodeId, World};
use kicad_pns::{ItemData, ItemId, LayerRange, Line, NetHandle, QueryHead, Shove, ShoveStatus};
use proptest::prelude::*;
use std::rc::Rc;

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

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

fn collision_free(world: &World, node: NodeId) -> bool {
    visible_items(world, node)
        .into_iter()
        .all(|id| world.check_colliding(node, &QueryHead::Item(id), ANY_T).is_none())
}

/// Sorted multiset of segment geometries visible in a node — a comparable
/// "world state" signature.
fn geometry_signature(world: &World, node: NodeId) -> Vec<(i32, i32, i32, i32, u64)> {
    let mut sig: Vec<(i32, i32, i32, i32, u64)> = visible_items(world, node)
        .into_iter()
        .filter_map(|id| match world.arena().item(id) {
            ItemData::Segment(s) => {
                let net = s.base.net.map(|n| n.0).unwrap_or(0);
                Some((s.seg().a.x, s.seg().a.y, s.seg().b.x, s.seg().b.y, net))
            }
            _ => None,
        })
        .collect();
    sig.sort_unstable();
    sig
}

/// Build the scene: a fixed head and `offsets.len()` long horizontal
/// obstacle segments at the given y offsets (one net each).
fn build_scene(offsets: &[i32], widths: &[i32]) -> (World, Rc<MockRuleResolver>) {
    let (mut world, resolver) = make_world();
    resolver.default_clearance.set(200000);
    let root = world.root();

    for (i, (y, w)) in offsets.iter().zip(widths.iter()).enumerate() {
        world.add_raw(
            root,
            ItemData::Segment(make_segment(
                v(-4_000_000, *y),
                v(4_000_000, *y),
                *w,
                0,
                (i + 2) as u64,
            )),
        );
    }

    (world, resolver)
}

fn head_line() -> Line {
    make_line(v(-2_000_000, 0), v(2_000_000, 0), 100_000, 1)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// After a successful ShoveLines run no collisions remain among the
    /// items of the resulting node, the obstacle endpoints are preserved,
    /// and a failed run restores the pre-shove state exactly.
    ///
    /// NOTE(kicad parity): odd obstacle widths make the C++ shove unstable —
    /// `SegmentHull` floors `width / 2` while `SHAPE_SEGMENT::Collide` ceils
    /// it (`( width + 1 ) / 2`), so the hull is half a unit too tight and a
    /// successfully shoved line can re-register as colliding. We ported that
    /// bug-for-bug; widths here are kept even so a clean SH_OK outcome is
    /// well-defined (`shove_result_is_collision_free_or_restored` accepts
    /// both outcomes and uses arbitrary widths).
    #[test]
    fn shove_result_is_collision_free_or_restored(
        y1 in 150_000i32..280_000,
        gap in 320_000i32..600_000,
        w1 in 60_000i32..120_000,
        w2 in 60_000i32..120_000,
    ) {
        // stacked obstacles above the head; the second is initially clear of
        // the first (gap >= clearance + w1/2 + w2/2 always holds for these
        // ranges: 320000 >= 200000 + 60000 + 60000).
        let offsets = [y1, y1 + gap];
        let widths = [w1, w2];
        let (mut world, _r) = build_scene(&offsets, &widths);
        let root = world.root();

        prop_assert!(collision_free(&world, root), "scene must start legal");
        let before = geometry_signature(&world, root);

        let mut shove = Shove::new(root);
        shove.add_heads_line(&world, &head_line(), kicad_pns::SHP_SHOVE);
        let st = shove.run(&mut world);

        if st == ShoveStatus::Ok {
            let node = shove.current_node();
            prop_assert!(collision_free(&world, node),
                "successful shove must leave a collision-free world");

            // obstacle endpoints never move
            for (i, y) in offsets.iter().enumerate() {
                let jt = world.find_joint(node, v(-4_000_000, *y), 0,
                    Some(NetHandle((i + 2) as u64)));
                prop_assert!(jt.is_some(), "obstacle start joint preserved");
                let jt = world.find_joint(node, v(4_000_000, *y), 0,
                    Some(NetHandle((i + 2) as u64)));
                prop_assert!(jt.is_some(), "obstacle end joint preserved");
            }
        } else {
            // restore-on-failure: back at the parent with original geometry
            prop_assert_eq!(shove.current_node(), root);
            prop_assert_eq!(geometry_signature(&world, root), before.clone());
        }

        // the root is never modified by a shove
        prop_assert_eq!(geometry_signature(&world, root), before);
    }

    /// Springback push/pop is an exact inverse: shove with a colliding head,
    /// then run again with a far-away head — the popped node restores the
    /// original geometry exactly.
    #[test]
    fn springback_push_pop_is_exact_inverse(
        y1 in 150_000i32..280_000,
        half_w1 in 30_000i32..60_000,
    ) {
        let w1 = half_w1 * 2; // even widths only — see the parity note above
        let offsets = [y1];
        let widths = [w1];
        let (mut world, _r) = build_scene(&offsets, &widths);
        let root = world.root();
        let before = geometry_signature(&world, root);

        let mut shove = Shove::new(root);
        shove.add_locked_springback_node(root);

        shove.add_heads_line(&world, &head_line(), kicad_pns::SHP_SHOVE);
        let st1 = shove.run(&mut world);
        prop_assert_eq!(st1, ShoveStatus::Ok);
        let node1 = shove.current_node();

        // head far away: springback pops node1
        let far_head = make_line(v(-2_000_000, -8_000_000), v(2_000_000, -8_000_000), 100_000, 1);
        shove.clear_heads();
        shove.add_heads_line(&world, &far_head, kicad_pns::SHP_SHOVE);
        let st2 = shove.run(&mut world);
        prop_assert_eq!(st2, ShoveStatus::Ok);

        prop_assert!(!world.node_exists(node1), "springback frame destroyed");
        let node2 = shove.current_node();
        prop_assert_eq!(geometry_signature(&world, node2), before.clone());
        prop_assert_eq!(geometry_signature(&world, root), before);
    }

    /// Shoving is deterministic: two identical runs on identical worlds
    /// produce identical world states.
    #[test]
    fn shove_is_deterministic(
        y1 in 150_000i32..280_000,
        gap in 320_000i32..600_000,
        w1 in 60_000i32..120_000,
    ) {
        let run = || {
            let offsets = [y1, y1 + gap];
            let widths = [w1, 100_000];
            let (mut world, _r) = build_scene(&offsets, &widths);
            let root = world.root();
            let mut shove = Shove::new(root);
            shove.add_heads_line(&world, &head_line(), kicad_pns::SHP_SHOVE);
            let st = shove.run(&mut world);
            let node = shove.current_node();
            (st, geometry_signature(&world, node))
        };

        let (st_a, sig_a) = run();
        let (st_b, sig_b) = run();

        prop_assert_eq!(st_a, st_b);
        prop_assert_eq!(sig_a, sig_b);
    }
}
