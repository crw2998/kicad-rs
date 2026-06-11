//! Property tests for the OPTIMIZER (`pns_optimizer.cpp`):
//! * optimizing twice equals optimizing once (idempotence);
//! * the optimizer never increases the corner count beyond the input;
//! * an input that did not collide is never made to collide by optimization;
//! * endpoints are always preserved.

mod common;

use common::{make_world, MockRuleResolver};
use kicad_math::{ShapeLineChain, Vector2I};
use kicad_pns::pns_node::{NodeId, QueryHead, World};
use kicad_pns::pns_optimizer::{Optimizer, MERGE_COLINEAR, MERGE_OBTUSE, MERGE_SEGMENTS};
use kicad_pns::{Line, NetHandle};
use proptest::prelude::*;
use std::rc::Rc;

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

fn empty_world() -> (World, NodeId, Rc<MockRuleResolver>) {
    let (world, resolver) = make_world();
    let root = world.root();
    (world, root, resolver)
}

/// Build a random 45-degree-legal line by taking unit steps in one of the 8
/// cardinal/diagonal directions on a coarse grid, so it is always a valid
/// DIRECTION_45 chain (the optimizer only operates on such lines).
fn line_strategy() -> impl Strategy<Value = Vec<(i32, i32)>> {
    prop::collection::vec(0u8..8, 2..10).prop_map(|steps| {
        let mut pts = vec![(0i32, 0i32)];
        let (mut x, mut y) = (0i32, 0i32);
        let step = 100000;
        for s in steps {
            let (dx, dy) = match s {
                0 => (1, 0),
                1 => (1, 1),
                2 => (0, 1),
                3 => (-1, 1),
                4 => (-1, 0),
                5 => (-1, -1),
                6 => (0, -1),
                _ => (1, -1),
            };
            x += dx * step;
            y += dy * step;
            pts.push((x, y));
        }
        pts
    })
}

fn make_line(points: &[(i32, i32)]) -> Line {
    let mut chain = ShapeLineChain::new();
    for (x, y) in points {
        chain.append(v(*x, *y));
    }
    let mut l = Line::new();
    l.set_width(10000);
    l.base.layers = kicad_pns::LayerRange::single(0);
    l.base.net = Some(NetHandle(1));
    l.set_shape(chain);
    l
}

fn point_vec(line: &Line) -> Vec<(i32, i32)> {
    (0..line.point_count())
        .map(|i| (line.cpoint(i).x, line.cpoint(i).y))
        .collect()
}

const EFFORT: i32 = MERGE_SEGMENTS | MERGE_OBTUSE | MERGE_COLINEAR;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    #[test]
    fn optimize_never_increases_corner_count_and_preserves_endpoints(pts in line_strategy()) {
        let (mut world, root, _r) = empty_world();
        let line = make_line(&pts);

        let pre_corners = line.count_corners(-1);
        let a = line.cpoint(0);
        let b = line.clast_point();

        let mut opt = Optimizer::new(&mut world, root);
        opt.set_effort_level(EFFORT);
        let (_changed, result) = opt.optimize(&line, None);

        prop_assert!(result.count_corners(-1) <= pre_corners,
            "corner count must not increase: {} -> {}", pre_corners, result.count_corners(-1));
        prop_assert_eq!(result.cpoint(0), a);
        prop_assert_eq!(result.clast_point(), b);
    }

    #[test]
    fn optimize_is_idempotent(pts in line_strategy()) {
        let (mut world, root, _r) = empty_world();
        let line = make_line(&pts);

        let once = {
            let mut opt = Optimizer::new(&mut world, root);
            opt.set_effort_level(EFFORT);
            opt.optimize(&line, None).1
        };
        let twice = {
            let mut opt = Optimizer::new(&mut world, root);
            opt.set_effort_level(EFFORT);
            opt.optimize(&once, None).1
        };

        prop_assert_eq!(point_vec(&once), point_vec(&twice),
            "optimizing twice must equal optimizing once");
    }

    #[test]
    fn optimize_no_new_collisions(pts in line_strategy()) {
        // With no obstacles in the world, nothing collides before; nothing may
        // collide after either.
        let (mut world, root, _r) = empty_world();
        let line = make_line(&pts);

        let collided_before = world
            .check_colliding(root, &QueryHead::Line(&line), kicad_pns::pns_item::ANY_T)
            .is_some();
        prop_assume!(!collided_before);

        let mut opt = Optimizer::new(&mut world, root);
        opt.set_effort_level(EFFORT);
        let (_changed, result) = opt.optimize(&line, None);

        let collided_after = world
            .check_colliding(root, &QueryHead::Line(&result), kicad_pns::pns_item::ANY_T)
            .is_some();
        prop_assert!(!collided_after, "optimizer must not introduce collisions");
    }
}
