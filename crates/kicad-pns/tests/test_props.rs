//! Property tests for the NODE overlay-world invariants:
//! * a branch that adds+removes then commits equals direct mutation;
//! * an abandoned branch leaves the parent untouched;
//! * AssembleLine is deterministic regardless of the starting link;
//! * the joint map stays consistent under random add/remove sequences.

mod common;

use std::collections::BTreeSet;

use common::{make_segment, make_world};
use kicad_math::Vector2I;
use kicad_pns::pns_node::{NodeId, World};
use kicad_pns::{ItemData, ItemId, NetHandle};
use proptest::prelude::*;

const NET1: u64 = 1;

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

/// A segment spec on a coarse grid (1mm pitch).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct SegSpec {
    a: (i32, i32),
    b: (i32, i32),
}

impl SegSpec {
    fn canonical(&self) -> SegSpec {
        if self.a <= self.b {
            *self
        } else {
            SegSpec { a: self.b, b: self.a }
        }
    }
}

fn seg_spec_strategy() -> impl Strategy<Value = SegSpec> {
    ((0..5i32, 0..5i32), (0..5i32, 0..5i32))
        .prop_filter("non-degenerate", |(a, b)| a != b)
        .prop_map(|(a, b)| SegSpec { a, b })
}

#[derive(Clone, Debug)]
enum Op {
    Add(SegSpec),
    /// Remove the n-th currently present item (modulo count).
    Remove(usize),
}

fn op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => seg_spec_strategy().prop_map(Op::Add),
        1 => (0usize..16).prop_map(Op::Remove),
    ]
}

fn add_spec(world: &mut World, node: NodeId, spec: SegSpec) -> Option<ItemId> {
    let seg = make_segment(
        v(spec.a.0 * 1_000_000, spec.a.1 * 1_000_000),
        v(spec.b.0 * 1_000_000, spec.b.1 * 1_000_000),
        100_000,
        0,
        NET1,
    );
    world.add_segment(node, seg, false)
}

/// Items visible in a node: local index plus (for branches) the root items
/// that have not been overridden.
fn visible_items(world: &World, node: NodeId) -> Vec<ItemId> {
    let mut present: Vec<ItemId> = world.index_items(node);
    if !world.is_root(node) {
        for id in world.index_items(world.root()) {
            if !world.overrides(node, id) && !present.contains(&id) {
                present.push(id);
            }
        }
    }
    present.sort();
    present
}

fn apply_ops(world: &mut World, node: NodeId, ops: &[Op]) {
    let mut present: Vec<ItemId> = visible_items(world, node);

    for op in ops {
        match op {
            Op::Add(spec) => {
                if let Some(id) = add_spec(world, node, *spec) {
                    present.push(id);
                }
            }
            Op::Remove(n) => {
                if present.is_empty() {
                    continue;
                }
                let idx = n % present.len();
                let id = present.remove(idx);
                if world.arena().contains(id) {
                    world.remove_item(node, id);
                }
            }
        }
    }
}

/// Geometry signature of a node's visible items (root items minus overrides
/// plus local items, but for root nodes simply the index).
fn signature(world: &World, node: NodeId) -> BTreeSet<SegSpec> {
    let mut sig = BTreeSet::new();

    for id in world.index_items(node) {
        if let ItemData::Segment(s) = world.arena().item(id) {
            sig.insert(
                SegSpec {
                    a: (s.seg().a.x / 1_000_000, s.seg().a.y / 1_000_000),
                    b: (s.seg().b.x / 1_000_000, s.seg().b.y / 1_000_000),
                }
                .canonical(),
            );
        }
    }

    sig
}

/// Joint signature: (pos, layer span, sorted endpoint geometries of links).
fn joint_signature(world: &World, node: NodeId) -> BTreeSet<(i32, i32, Vec<SegSpec>)> {
    let mut sig = BTreeSet::new();

    let bbox = kicad_math::Box2I::by_corners(v(-100_000_000, -100_000_000), v(100_000_000, 100_000_000));
    for joint in world.query_joints(node, &bbox, kicad_pns::LayerRange::all(), -1) {
        let mut links: Vec<SegSpec> = Vec::new();
        for id in joint.link_list() {
            if let ItemData::Segment(s) = world.arena().item(id) {
                links.push(
                    SegSpec {
                        a: (s.seg().a.x / 1_000_000, s.seg().a.y / 1_000_000),
                        b: (s.seg().b.x / 1_000_000, s.seg().b.y / 1_000_000),
                    }
                    .canonical(),
                );
            }
        }
        if links.is_empty() {
            continue; // dangling joints are kept by the C++ too
        }
        links.sort();
        sig.insert((joint.pos().x, joint.pos().y, links));
    }

    sig
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, ..ProptestConfig::default() })]

    /// A branch that adds+removes then commits equals direct mutation.
    #[test]
    fn branch_commit_equals_direct_mutation(
        initial in proptest::collection::vec(seg_spec_strategy(), 0..6),
        ops in proptest::collection::vec(op_strategy(), 0..12),
    ) {
        // World A: direct mutation on the root.
        let (mut wa, _ra) = make_world();
        let root_a = wa.root();
        for spec in &initial {
            add_spec(&mut wa, root_a, *spec);
        }
        apply_ops(&mut wa, root_a, &ops);

        // World B: same initial state, ops applied on a branch, then commit.
        let (mut wb, _rb) = make_world();
        let root_b = wb.root();
        for spec in &initial {
            add_spec(&mut wb, root_b, *spec);
        }
        let branch = wb.branch(root_b);
        apply_ops(&mut wb, branch, &ops);
        wb.commit(root_b, branch);

        prop_assert_eq!(signature(&wa, root_a), signature(&wb, root_b));
        prop_assert_eq!(joint_signature(&wa, root_a), joint_signature(&wb, root_b));
        prop_assert!(!wb.node_exists(branch));
    }

    /// An abandoned branch leaves the parent untouched.
    #[test]
    fn abandoned_branch_leaves_parent_untouched(
        initial in proptest::collection::vec(seg_spec_strategy(), 0..6),
        ops in proptest::collection::vec(op_strategy(), 0..12),
    ) {
        let (mut world, _r) = make_world();
        let root = world.root();
        for spec in &initial {
            add_spec(&mut world, root, *spec);
        }

        let sig_before = signature(&world, root);
        let joints_before = joint_signature(&world, root);
        let items_before = world.index_items(root);

        let branch = world.branch(root);
        apply_ops(&mut world, branch, &ops);
        world.kill_children(root);

        prop_assert!(!world.node_exists(branch));
        prop_assert_eq!(sig_before, signature(&world, root));
        prop_assert_eq!(joints_before, joint_signature(&world, root));
        prop_assert_eq!(&items_before, &world.index_items(root));

        // no dangling arena entries for root items
        for id in items_before {
            prop_assert!(world.arena().contains(id));
        }
    }

    /// AssembleLine is deterministic: assembling a path from any of its
    /// links yields the same geometry (possibly reversed).
    #[test]
    fn assemble_line_determinism(
        steps in proptest::collection::vec((0..4usize, 1..3i32), 1..8),
    ) {
        // build a self-avoiding-ish path on the grid
        let mut pts = vec![(0i32, 0i32)];
        for (dir, len) in steps {
            let (x, y) = *pts.last().unwrap();
            let p = match dir {
                0 => (x + len, y),
                1 => (x, y + len),
                2 => (x + len, y + len),
                _ => (x + len, y - len),
            };
            pts.push(p);
        }
        pts.dedup();
        prop_assume!(pts.len() >= 2);
        // require unique vertices so the path has no loops
        let unique: BTreeSet<_> = pts.iter().collect();
        prop_assume!(unique.len() == pts.len());

        let (mut world, _r) = make_world();
        let root = world.root();

        let mut ids = Vec::new();
        for w in pts.windows(2) {
            let id = add_spec(&mut world, root, SegSpec { a: w[0], b: w[1] });
            prop_assume!(id.is_some());
            ids.push(id.unwrap());
        }

        let reference = world.assemble_line(root, ids[0], None, false, false, true);
        let ref_pts: Vec<_> = reference.cline().cpoints().to_vec();
        let mut ref_rev = ref_pts.clone();
        ref_rev.reverse();

        for id in &ids {
            let line = world.assemble_line(root, *id, None, false, false, true);
            let got: Vec<_> = line.cline().cpoints().to_vec();
            prop_assert!(got == ref_pts || got == ref_rev);
            prop_assert_eq!(line.link_count() as usize, ids.len());
        }
    }

    /// Joint-map consistency after random add/remove sequences: every linked
    /// item's endpoints have a joint listing it, and every joint's links are
    /// live index items anchored at the joint.
    #[test]
    fn joint_map_consistency(
        initial in proptest::collection::vec(seg_spec_strategy(), 0..8),
        ops in proptest::collection::vec(op_strategy(), 0..16),
    ) {
        let (mut world, _r) = make_world();
        let root = world.root();
        for spec in &initial {
            add_spec(&mut world, root, *spec);
        }
        apply_ops(&mut world, root, &ops);

        let index_items: BTreeSet<ItemId> = world.index_items(root).into_iter().collect();

        // direction 1: every segment endpoint has a joint listing the item
        for id in &index_items {
            let ItemData::Segment(s) = world.arena().item(*id) else { continue };
            for anchor in [s.seg().a, s.seg().b] {
                let joint = world.find_joint(root, anchor, 0, Some(NetHandle(NET1)));
                prop_assert!(joint.is_some(), "missing joint at {:?}", anchor);
                prop_assert!(
                    joint.unwrap().link_list().contains(id),
                    "joint at {:?} does not link item {:?}",
                    anchor,
                    id
                );
            }
        }

        // direction 2: every joint link is a live index item anchored there
        let bbox = kicad_math::Box2I::by_corners(
            v(-100_000_000, -100_000_000),
            v(100_000_000, 100_000_000),
        );
        for joint in world.query_joints(root, &bbox, kicad_pns::LayerRange::all(), -1) {
            for id in joint.link_list() {
                prop_assert!(index_items.contains(&id), "joint links dead item {:?}", id);
                let ItemData::Segment(s) = world.arena().item(id) else { continue };
                prop_assert!(
                    s.seg().a == joint.pos() || s.seg().b == joint.pos(),
                    "linked item {:?} not anchored at joint {:?}",
                    id,
                    joint.pos()
                );
            }
        }
    }
}
