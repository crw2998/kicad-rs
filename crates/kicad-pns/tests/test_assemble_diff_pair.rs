//! Integration test for `TOPOLOGY::AssembleDiffPair` (port of
//! `pns_topology.cpp`). Builds a hand-made world with two coupled nets (P/N)
//! running as parallel same-layer same-width tracks, and a rule resolver that
//! couples them, then checks the assembled pair's gap/width/lines.

use std::rc::Rc;

use kicad_math::{Seg, Vector2I};
use kicad_pns::pns_node::{Constraint, ConstraintType, RuleResolver, World};
use kicad_pns::{ItemView, LayerRange, NetHandle, Segment, Topology};

const NET_P: u64 = 1;
const NET_N: u64 = 2;

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

/// Resolver that declares NET_P and NET_N a coupled diff pair.
struct DpResolver;

impl RuleResolver for DpResolver {
    fn clearance(&self, _a: &ItemView, _b: Option<&ItemView>, _eps: bool) -> i32 {
        100_000
    }

    fn query_constraint(
        &self,
        _t: ConstraintType,
        _a: &ItemView,
        _b: Option<&ItemView>,
        _layer: i32,
        _constraint: &mut Constraint,
    ) -> bool {
        false
    }

    fn dp_coupled_net(&self, net: Option<NetHandle>) -> Option<NetHandle> {
        match net {
            Some(NetHandle(NET_P)) => Some(NetHandle(NET_N)),
            Some(NetHandle(NET_N)) => Some(NetHandle(NET_P)),
            _ => None,
        }
    }

    fn dp_net_polarity(&self, net: Option<NetHandle>) -> i32 {
        match net {
            Some(NetHandle(NET_P)) => 1,
            Some(NetHandle(NET_N)) => -1,
            _ => 0,
        }
    }
}

fn make_segment(a: Vector2I, b: Vector2I, width: i32, net: u64) -> Segment {
    let mut s = Segment::new(Seg::new(a, b), Some(NetHandle(net)));
    s.set_width(width);
    s.base.layers = LayerRange::single(0);
    s
}

#[test]
fn assemble_diff_pair_parallel_tracks() {
    let mut world = World::new();
    world.set_max_clearance(world.root(), 10_000_000);
    world.set_rule_resolver(Rc::new(DpResolver));
    let root = world.root();

    let width = 100_000;
    // center-to-center separation 250_000 -> gap = 250_000 - width = 150_000.
    let p_id = world
        .add_segment(root, make_segment(v(0, 0), v(2_000_000, 0), width, NET_P), false)
        .unwrap();
    world
        .add_segment(
            root,
            make_segment(v(0, 250_000), v(2_000_000, 250_000), width, NET_N),
            false,
        )
        .unwrap();

    let topo = Topology::new(&world, root);
    let pair = topo.assemble_diff_pair(p_id).expect("diff pair assembled");

    assert_eq!(pair.width, width);
    // gap = center distance (250000) - width (100000) = 150000.
    assert_eq!(pair.gap, 150_000, "computed pair gap");

    // The P line keeps positive-net polarity (no swap, polarity > 0 for ref).
    assert_eq!(pair.p.base.net, Some(NetHandle(NET_P)));
    assert_eq!(pair.n.base.net, Some(NetHandle(NET_N)));

    // Both assembled lines span the full 2mm length.
    assert_eq!(pair.p.cline().length(), 2_000_000);
    assert_eq!(pair.n.cline().length(), 2_000_000);
}

#[test]
fn assemble_diff_pair_polarity_swap() {
    // Start from the N net: DpNetPolarity(N) < 0 -> lp/ln are swapped so that
    // pair.p ends up being the positive net (NET_P).
    let mut world = World::new();
    world.set_max_clearance(world.root(), 10_000_000);
    world.set_rule_resolver(Rc::new(DpResolver));
    let root = world.root();

    let width = 100_000;
    world
        .add_segment(root, make_segment(v(0, 0), v(2_000_000, 0), width, NET_P), false)
        .unwrap();
    let n_id = world
        .add_segment(
            root,
            make_segment(v(0, 250_000), v(2_000_000, 250_000), width, NET_N),
            false,
        )
        .unwrap();

    let topo = Topology::new(&world, root);
    let pair = topo.assemble_diff_pair(n_id).expect("diff pair assembled");

    // After the polarity swap, pair.p is the positive net.
    assert_eq!(pair.p.base.net, Some(NetHandle(NET_P)));
    assert_eq!(pair.n.base.net, Some(NetHandle(NET_N)));
    assert_eq!(pair.gap, 150_000);
}

#[test]
fn assemble_diff_pair_no_coupled_net_fails() {
    // A single track with no coupled net -> None.
    let mut world = World::new();
    world.set_max_clearance(world.root(), 10_000_000);
    world.set_rule_resolver(Rc::new(DpResolver));
    let root = world.root();

    // Net 99 has no coupling rule.
    let id = world
        .add_segment(root, make_segment(v(0, 0), v(2_000_000, 0), 100_000, 99), false)
        .unwrap();

    let topo = Topology::new(&world, root);
    assert!(topo.assemble_diff_pair(id).is_none());
}
