//! Port of the world-model test cases from
//! `qa/tests/pcbnew/test_pns_basics.cpp` (cited per test).

mod common;

use common::{make_via, make_world};
use kicad_math::{OwnedShape, Seg, ShapeCircle, Vector2I};
use kicad_pns::pns_node::{CollisionSearchOptions, Obstacles, QueryHead};
use kicad_pns::{
    ItemData, ItemHandle, LayerRange, NetHandle, PnsShape, Segment, Solid, Via,
    pns_item::MK_LOCKED,
    pns_via::PadDrillPostMachining,
};

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

/// `PNSHoleCollisions` (test_pns_basics.cpp:377-454)
#[test]
fn pns_hole_collisions() {
    let (mut world, resolver) = make_world();
    let root = world.root();

    let v1 = world.add_raw(root, ItemData::Via(make_via(v(0, 1000000), 1)));
    let v2 = world.add_raw(root, ItemData::Via(make_via(v(0, 2000000), 2)));

    let v1_hole = world.hole_of_item(v1).expect("v1 hole");
    let v2_hole = world.hole_of_item(v2).expect("v2 hole");

    // via to via, no violations
    {
        let mut obstacles = Obstacles::new();
        let count = world.query_colliding(
            root,
            &QueryHead::Item(v1),
            &mut obstacles,
            &CollisionSearchOptions::default(),
        );
        assert_eq!(obstacles.len(), 0);
        assert_eq!(count, 0);
    }

    // via to via, forced copper to copper violation
    {
        let mut obstacles = Obstacles::new();
        resolver.default_clearance.set(1000000);
        world.query_colliding(
            root,
            &QueryHead::Item(v1),
            &mut obstacles,
            &CollisionSearchOptions::default(),
        );

        assert_eq!(obstacles.len(), 1);
        let first = obstacles.iter().next().unwrap();

        assert_eq!(first.head, ItemHandle::World(v1));
        assert_eq!(first.item, ItemHandle::World(v2));
        assert_eq!(first.clearance, resolver.default_clearance.get());
    }

    // via to via, forced hole to hole violation
    {
        let mut obstacles = Obstacles::new();
        resolver.default_clearance.set(200000);
        resolver.default_hole2hole.set(1000000);

        world.query_colliding(
            root,
            &QueryHead::Item(v1),
            &mut obstacles,
            &CollisionSearchOptions::default(),
        );

        assert_eq!(obstacles.len(), 1);
        let first = obstacles.iter().next().unwrap();

        assert_eq!(first.head, ItemHandle::World(v1_hole));
        assert_eq!(first.item, ItemHandle::World(v2_hole));
        assert_eq!(first.clearance, resolver.default_hole2hole.get());
    }

    // via to via, forced copper to hole violation
    {
        let mut obstacles = Obstacles::new();
        resolver.default_hole2hole.set(220000);
        resolver.default_hole2copper.set(1000000);

        world.query_colliding(
            root,
            &QueryHead::Item(v1),
            &mut obstacles,
            &CollisionSearchOptions::default(),
        );

        assert_eq!(obstacles.len(), 2);
        let first = obstacles.iter().next().unwrap();

        // There is no guarantee on what order the two collisions will be in...
        assert!(
            (first.head == ItemHandle::World(v1) && first.item == ItemHandle::World(v2_hole))
                || (first.head == ItemHandle::World(v1_hole)
                    && first.item == ItemHandle::World(v2))
        );

        assert_eq!(first.clearance, resolver.default_hole2copper.get());
    }
}

/// `PNSViaBackdrillRetention` (test_pns_basics.cpp:457-492)
#[test]
fn pns_via_backdrill_retention() {
    let mut via = make_via(v(1000, 2000), 0);
    via.base.net = None;
    via.set_hole_layers(LayerRange::new(0, 3)); // F_Cu..In2_Cu
    via.primary_post_machining = Some(PadDrillPostMachining::Countersink);
    via.secondary_drill = Some(12000);
    via.secondary_hole_layers = Some(LayerRange::new(0, 1)); // F_Cu..In1_Cu
    via.secondary_post_machining = Some(PadDrillPostMachining::NotPostMachined);

    let check_via = |candidate: &Via| {
        assert_eq!(candidate.hole_layers().start(), via.hole_layers().start());
        assert_eq!(candidate.hole_layers().end(), via.hole_layers().end());
        assert_eq!(candidate.primary_post_machining, Some(PadDrillPostMachining::Countersink));
        assert_eq!(candidate.secondary_drill, via.secondary_drill);
        assert_eq!(
            candidate.secondary_hole_layers.map(|l| (l.start(), l.end())),
            via.secondary_hole_layers.map(|l| (l.start(), l.end()))
        );
        assert_eq!(candidate.secondary_post_machining, via.secondary_post_machining);
    };

    let via_copy = via.copy();
    let via_clone = via.clone_item();

    check_via(&via_copy);
    check_via(&via_clone);
}

/// `PNSLayerRangeSwapBehavior` (test_pns_basics.cpp:555-579)
#[test]
fn pns_layer_range_swap_behavior() {
    // On a 2-layer board the code would calculate PNS_LAYER_RANGE(1, 0);
    // since start > end, the constructor swaps them to (0, 1).
    let inner_layers_range_2_layer = LayerRange::new(1, 0);

    assert_eq!(inner_layers_range_2_layer.start(), 0);
    assert_eq!(inner_layers_range_2_layer.end(), 1);
    assert!(inner_layers_range_2_layer.overlaps_layer(0)); // F_Cu
    assert!(inner_layers_range_2_layer.overlaps_layer(1)); // B_Cu

    let inner_layers_range_4_layer = LayerRange::new(1, 2);

    assert_eq!(inner_layers_range_4_layer.start(), 1);
    assert_eq!(inner_layers_range_4_layer.end(), 2);
    assert!(!inner_layers_range_4_layer.overlaps_layer(0));
    assert!(inner_layers_range_4_layer.overlaps_layer(1));
    assert!(inner_layers_range_4_layer.overlaps_layer(2));
    assert!(!inner_layers_range_4_layer.overlaps_layer(3));
}

/// `PNSSegmentSplitPreservesLockedState` (test_pns_basics.cpp:589-623)
#[test]
fn pns_segment_split_preserves_locked_state() {
    let (mut world, _resolver) = make_world();
    let root = world.root();

    let net = Some(NetHandle(1));

    let seg_start = v(0, 0);
    let seg_end = v(10000000, 0);
    let split_pt = v(5000000, 0);

    let mut locked_seg = Segment::new(Seg::new(seg_start, seg_end), net);
    locked_seg.set_width(250000);
    locked_seg.base.layers = LayerRange::single(0);
    locked_seg.base.marker = MK_LOCKED; // Mark( PNS::MK_LOCKED )

    assert!(locked_seg.base.marker & MK_LOCKED != 0);

    let id = world.add_raw(root, ItemData::Segment(locked_seg));

    // Clone the locked segment and set up two halves
    let (mut clone1, mut clone2) = match world.arena().item(id) {
        ItemData::Segment(s) => (s.clone_item(), s.clone_item()),
        _ => unreachable!(),
    };

    clone1.set_ends(seg_start, split_pt);
    clone2.set_ends(split_pt, seg_end);

    assert!(
        clone1.base.marker & MK_LOCKED != 0,
        "first half of split locked segment must retain locked state"
    );
    assert!(
        clone2.base.marker & MK_LOCKED != 0,
        "second half of split locked segment must retain locked state"
    );

    let orig_width = match world.arena().item(id) {
        ItemData::Segment(s) => s.width(),
        _ => unreachable!(),
    };
    assert_eq!(clone1.width(), orig_width);
    assert_eq!(clone2.width(), orig_width);
}

fn make_circle_solid(pos: Vector2I, radius: i32, net: Option<NetHandle>) -> Solid {
    let mut solid = Solid::new();
    solid.set_shape(PnsShape::Primitive(OwnedShape::Circle(ShapeCircle::new(pos, radius))));
    solid.pos = pos;
    solid.base.layers = LayerRange::single(0);
    solid.base.net = net;
    solid
}

/// `PNSCollideSimpleNullShapeGuard` (test_pns_basics.cpp:748-787)
#[test]
fn pns_collide_simple_null_shape_guard() {
    let (mut world, _resolver) = make_world();
    let root = world.root();

    let solid1 =
        world.add_raw(root, ItemData::Solid(make_circle_solid(v(0, 0), 500000, Some(NetHandle(1)))));
    let _solid2 = world
        .add_raw(root, ItemData::Solid(make_circle_solid(v(100000, 0), 500000, Some(NetHandle(2)))));

    // Verify collision works normally with valid shapes
    let mut obstacles = Obstacles::new();
    let count = world.query_colliding(
        root,
        &QueryHead::Item(solid1),
        &mut obstacles,
        &CollisionSearchOptions::default(),
    );
    assert!(count > 0);

    // Exercise the null-shape guard in collideSimple directly.
    let mut null_shape_solid = Solid::new();
    null_shape_solid.pos = v(0, 0);
    null_shape_solid.base.layers = LayerRange::single(0);
    null_shape_solid.base.net = Some(NetHandle(2));

    let collided = world.collide(
        root,
        &QueryHead::Item(solid1),
        &QueryHead::Solid(&null_shape_solid),
        0,
    );
    assert!(!collided);
}

// ---------------------------------------------------------------------------
// Regression tests for issues #18658 / #24132 (test_pns_basics.cpp:859-1097):
// physical clearance rules for same-net / free-pad pairs.
// ---------------------------------------------------------------------------

fn make_pad(pos: Vector2I, net: u64, free_pad: bool) -> Solid {
    // makePad (test_pns_basics.cpp:872-881)
    let mut s = make_circle_solid(pos, 250000, Some(NetHandle(net)));
    s.base.is_free_pad = free_pad;
    s
}

/// `PNSCrossNetViaViaElectricalClearanceBaseline` (lines 886-903)
#[test]
fn pns_cross_net_via_via_electrical_clearance_baseline() {
    let (mut world, resolver) = make_world();
    let root = world.root();

    let v1 = world.add_raw(root, ItemData::Via(make_via(v(0, 0), 1)));
    let _v2 = world.add_raw(root, ItemData::Via(make_via(v(0, 100000), 2)));

    resolver.default_clearance.set(1000000);

    let mut obstacles = Obstacles::new();
    world.query_colliding(
        root,
        &QueryHead::Item(v1),
        &mut obstacles,
        &CollisionSearchOptions::default(),
    );

    assert!(!obstacles.is_empty());
}

/// `PNSSameNetNoPhysicalRulesFastPathNoCollision` (lines 907-925)
#[test]
fn pns_same_net_no_physical_rules_fast_path_no_collision() {
    let (mut world, resolver) = make_world();
    let root = world.root();

    world.add_raw(root, ItemData::Via(make_via(v(0, 0), 1)));
    let v1 = world.add_raw(root, ItemData::Via(make_via(v(0, 100000), 1)));

    resolver.has_user_physical_rules.set(false);
    resolver.default_clearance.set(1000000);

    let mut obstacles = Obstacles::new();
    world.query_colliding(
        root,
        &QueryHead::Item(v1),
        &mut obstacles,
        &CollisionSearchOptions::default(),
    );

    assert_eq!(obstacles.len(), 0);
}

/// `PNSSameNetWithPhysicalRuleCollides` (lines 930-950)
#[test]
fn pns_same_net_with_physical_rule_collides() {
    let (mut world, resolver) = make_world();
    let root = world.root();

    world.add_raw(root, ItemData::Via(make_via(v(0, 0), 1)));
    let v1 = world.add_raw(root, ItemData::Via(make_via(v(0, 100000), 1)));

    resolver.has_user_physical_rules.set(true);
    resolver.default_physical_clearance.set(1000000);

    let mut obstacles = Obstacles::new();
    world.query_colliding(
        root,
        &QueryHead::Item(v1),
        &mut obstacles,
        &CollisionSearchOptions::default(),
    );

    assert!(!obstacles.is_empty());
    assert_eq!(obstacles.iter().next().unwrap().clearance, 1000000);
}

/// `PNSFreePadNoPhysicalRulesFastPath` (lines 954-972)
#[test]
fn pns_free_pad_no_physical_rules_fast_path() {
    let (mut world, resolver) = make_world();
    let root = world.root();

    world.add_raw(root, ItemData::Solid(make_pad(v(0, 0), 1, true)));
    let via = world.add_raw(root, ItemData::Via(make_via(v(0, 100000), 2)));

    resolver.has_user_physical_rules.set(false);
    resolver.default_clearance.set(1000000);

    let mut obstacles = Obstacles::new();
    world.query_colliding(
        root,
        &QueryHead::Item(via),
        &mut obstacles,
        &CollisionSearchOptions::default(),
    );

    assert_eq!(obstacles.len(), 0);
}

/// `PNSFreePadSafetyNet` (lines 978-997)
#[test]
fn pns_free_pad_safety_net() {
    let (mut world, resolver) = make_world();
    let root = world.root();

    world.add_raw(root, ItemData::Solid(make_pad(v(0, 0), 1, true)));
    let via = world.add_raw(root, ItemData::Via(make_via(v(0, 100000), 2)));

    resolver.has_user_physical_rules.set(true);
    resolver.default_physical_clearance.set(0); // rule does not match
    resolver.default_clearance.set(1000000); // would collide if !sameNet block runs

    let mut obstacles = Obstacles::new();
    world.query_colliding(
        root,
        &QueryHead::Item(via),
        &mut obstacles,
        &CollisionSearchOptions::default(),
    );

    assert_eq!(obstacles.len(), 0);
}

/// `PNSFreePadPhysicalRuleEnforced` (lines 1001-1019)
#[test]
fn pns_free_pad_physical_rule_enforced() {
    let (mut world, resolver) = make_world();
    let root = world.root();

    world.add_raw(root, ItemData::Solid(make_pad(v(0, 0), 1, true)));
    let via = world.add_raw(root, ItemData::Via(make_via(v(0, 100000), 2)));

    resolver.has_user_physical_rules.set(true);
    resolver.default_physical_clearance.set(1000000);

    let mut obstacles = Obstacles::new();
    world.query_colliding(
        root,
        &QueryHead::Item(via),
        &mut obstacles,
        &CollisionSearchOptions::default(),
    );

    assert!(!obstacles.is_empty());
}

/// `PNSSameNetPhysicalHoleClearance` (lines 1024-1043)
#[test]
fn pns_same_net_physical_hole_clearance() {
    let (mut world, resolver) = make_world();
    let root = world.root();

    world.add_raw(root, ItemData::Solid(make_pad(v(0, 0), 1, false)));
    let via = world.add_raw(root, ItemData::Via(make_via(v(0, 100000), 1)));

    resolver.has_user_physical_rules.set(true);
    resolver.default_physical_hole_clearance.set(1000000);

    let mut obstacles = Obstacles::new();
    world.query_colliding(
        root,
        &QueryHead::Item(via),
        &mut obstacles,
        &CollisionSearchOptions::default(),
    );

    assert!(!obstacles.is_empty());
}

/// `PNSSameNetSafetyNetOnOverlap` (lines 1046-1064)
#[test]
fn pns_same_net_safety_net_on_overlap() {
    let (mut world, resolver) = make_world();
    let root = world.root();

    world.add_raw(root, ItemData::Via(make_via(v(0, 0), 1)));
    let v1 = world.add_raw(root, ItemData::Via(make_via(v(0, 30000), 1))); // overlaps

    resolver.has_user_physical_rules.set(true);
    resolver.default_physical_clearance.set(0);

    let mut obstacles = Obstacles::new();
    world.query_colliding(
        root,
        &QueryHead::Item(v1),
        &mut obstacles,
        &CollisionSearchOptions::default(),
    );

    assert_eq!(obstacles.len(), 0);
}

/// `PNSBothPhysicalConstraintsMaxWins` (lines 1069-1097)
#[test]
fn pns_both_physical_constraints_max_wins() {
    let (mut world, resolver) = make_world();
    let root = world.root();

    world.add_raw(root, ItemData::Solid(make_pad(v(0, 0), 1, false)));
    let via = world.add_raw(root, ItemData::Via(make_via(v(0, 100000), 1)));

    resolver.has_user_physical_rules.set(true);
    resolver.default_physical_clearance.set(100000);
    resolver.default_physical_hole_clearance.set(2000000);

    let mut obstacles = Obstacles::new();
    world.query_colliding(
        root,
        &QueryHead::Item(via),
        &mut obstacles,
        &CollisionSearchOptions::default(),
    );

    assert!(!obstacles.is_empty());

    // Look across all entries rather than relying on set ordering.
    let max_clearance = obstacles.iter().map(|o| o.clearance).max().unwrap();
    assert_eq!(max_clearance, 2000000);
}
