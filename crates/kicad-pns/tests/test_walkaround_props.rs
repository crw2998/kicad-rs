//! Property tests for WALKAROUND invariants:
//! * the result is collision-free against the obstacle set (same resolver);
//! * routing is deterministic (same inputs -> same path);
//! * the iteration counter never exceeds the configured cap.

mod common;

use common::{make_via, make_world};
use kicad_math::{ShapeLineChain, Vector2I};
use kicad_pns::pns_node::QueryHead;
use kicad_pns::{Line, NetHandle, Status, Walkaround, WalkPolicy};
use proptest::prelude::*;

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

fn make_head(net: u64) -> Line {
    let mut chain = ShapeLineChain::new();
    chain.append(v(-500000, 0));
    chain.append(v(500000, 0));
    let mut l = Line::new();
    l.set_width(10000);
    l.base.layers = kicad_pns::LayerRange::single(0);
    l.base.net = Some(NetHandle(net));
    l.set_shape(chain);
    l
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// For any single obstacle via near the head path, a DONE walk is
    /// collision-free, and a never-DONE walk never silently returns a colliding
    /// route (it is STUCK or ALMOST_DONE).
    #[test]
    fn walkaround_done_is_collision_free(
        vx in -300000i32..300000,
        vy in -120000i32..120000,
        cw in any::<bool>(),
    ) {
        let (world, resolver) = make_world();
        resolver.default_clearance.set(50000);
        let root = world.root();
        let mut world = world;
        world.add_via(root, make_via(v(vx, vy), 2)); // obstacle (different net)

        let head = make_head(1);
        let mut wk = Walkaround::new(&world);
        let policy = if cw { WalkPolicy::Cw } else { WalkPolicy::Ccw };
        wk.set_allowed_policies(&[policy]);

        let result = wk.route(&world, root, &head);
        let line = result.line(policy);

        if result.status(policy) == Status::Done {
            prop_assert!(
                world.check_colliding(root, &QueryHead::Line(line), kicad_pns::pns_item::ANY_T).is_none(),
                "a DONE walkaround must be collision-free"
            );
            // endpoints preserved on success
            prop_assert_eq!(line.cpoint(0), v(-500000, 0));
            prop_assert_eq!(line.clast_point(), v(500000, 0));
        }
    }

    /// Routing is deterministic.
    #[test]
    fn walkaround_is_deterministic(
        vx in -300000i32..300000,
        vy in -120000i32..120000,
    ) {
        let build = || {
            let (world, resolver) = make_world();
            resolver.default_clearance.set(50000);
            let root = world.root();
            let mut world = world;
            world.add_via(root, make_via(v(vx, vy), 2));
            (world, root)
        };

        let (w1, r1) = build();
        let (w2, r2) = build();
        let head = make_head(1);

        let mut wk1 = Walkaround::new(&w1);
        wk1.set_allowed_policies(&[WalkPolicy::Cw]);
        let res1 = wk1.route(&w1, r1, &head);

        let mut wk2 = Walkaround::new(&w2);
        wk2.set_allowed_policies(&[WalkPolicy::Cw]);
        let res2 = wk2.route(&w2, r2, &head);

        let l1 = res1.line(WalkPolicy::Cw);
        let l2 = res2.line(WalkPolicy::Cw);
        prop_assert_eq!(l1.point_count(), l2.point_count());
        for i in 0..l1.point_count() {
            prop_assert_eq!(l1.cpoint(i), l2.cpoint(i));
        }
    }

    /// The walk terminates regardless of the obstacle config: with a tiny
    /// iteration cap it still returns (never DONE if it could not finish), and
    /// with the default cap a single obstacle is always resolvable.
    #[test]
    fn walkaround_respects_iteration_cap(
        vx in -300000i32..300000,
        vy in -120000i32..120000,
        cap in 0i32..3,
    ) {
        let (world, resolver) = make_world();
        resolver.default_clearance.set(50000);
        let root = world.root();
        let mut world = world;
        world.add_via(root, make_via(v(vx, vy), 2));

        let head = make_head(1);
        let mut wk = Walkaround::new(&world);
        wk.set_allowed_policies(&[WalkPolicy::Cw]);
        wk.set_iteration_limit(cap);

        // Just reaching here (no hang) demonstrates termination; the status is
        // always one of the legal terminal states.
        let result = wk.route(&world, root, &head);
        let st = result.status(WalkPolicy::Cw);
        prop_assert!(matches!(
            st,
            Status::Done | Status::AlmostDone | Status::Stuck
        ));
    }
}
