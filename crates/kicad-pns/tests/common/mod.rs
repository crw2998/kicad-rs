//! Shared test fixtures: a port of `MOCK_RULE_RESOLVER` from
//! `qa/tests/pcbnew/test_pns_basics.cpp` (lines 82-314).
//!
//! Not all helpers are used by every test binary including this module.
#![allow(dead_code)]

use std::cell::Cell;
use std::rc::Rc;

use kicad_math::{Seg, Vector2I};
use kicad_pns::pns_node::{Constraint, ConstraintType, RuleResolver, World};
use kicad_pns::{ItemData, ItemView, Kind, LayerRange, NetHandle, Segment, Via, ViaType};

pub struct MockRuleResolver {
    pub default_clearance: Cell<i32>,
    pub default_hole2hole: Cell<i32>,
    pub default_hole2copper: Cell<i32>,
    /// 0 means "rule does not match this pair"
    pub default_physical_clearance: Cell<i32>,
    /// 0 means "rule does not match this pair"
    pub default_physical_hole_clearance: Cell<i32>,
    pub has_user_physical_rules: Cell<bool>,
    pub clearance_epsilon: i32,
}

impl Default for MockRuleResolver {
    fn default() -> Self {
        MockRuleResolver {
            default_clearance: Cell::new(200000),
            default_hole2hole: Cell::new(220000),
            default_hole2copper: Cell::new(210000),
            default_physical_clearance: Cell::new(0),
            default_physical_hole_clearance: Cell::new(0),
            has_user_physical_rules: Cell::new(false),
            clearance_epsilon: 10,
        }
    }
}

fn is_hole(item: &ItemView) -> bool {
    item.kind() == Kind::Hole
}

impl RuleResolver for MockRuleResolver {
    // Port of MOCK_RULE_RESOLVER::Clearance (test_pns_basics.cpp:91-173).
    fn clearance(&self, a: &ItemView, b: Option<&ItemView>, _use_clearance_epsilon: bool) -> i32 {
        let mut constraint = Constraint::default();
        let mut rv = 0;

        let layers = match b {
            None => a.layers(),
            Some(b) => a.layers().intersection(&b.layers()),
        };

        // Normalize layer range (no -1 magic numbers)
        let layers = layers.intersection(&LayerRange::new(0, 62));

        // electrical clearances are net-aware; physical clearances are
        // net-blind
        let same_net = match b {
            Some(b) => a.net().is_some() && a.net() == b.net(),
            None => false,
        };
        let free_pad = match b {
            Some(b) => a.is_free_pad() || b.is_free_pad(),
            None => false,
        };

        for layer in layers.start()..=layers.end() {
            if !same_net && !free_pad {
                let hole_a = is_hole(a);
                let hole_b = b.map(is_hole).unwrap_or(false);

                if hole_a && hole_b {
                    if self.query_constraint(ConstraintType::HoleToHole, a, b, layer, &mut constraint)
                        && constraint.value.min() > rv
                    {
                        rv = constraint.value.min();
                    }
                } else if hole_a || hole_b {
                    if self.query_constraint(
                        ConstraintType::HoleClearance,
                        a,
                        b,
                        layer,
                        &mut constraint,
                    ) && constraint.value.min() > rv
                    {
                        rv = constraint.value.min();
                    }
                } else {
                    // isCopper( aA ) && ( !aB || isCopper( aB ) ) — no board
                    // parents in these tests, so always copper.
                    if self.query_constraint(ConstraintType::Clearance, a, b, layer, &mut constraint)
                        && constraint.value.min() > rv
                    {
                        rv = constraint.value.min();
                    }
                }
            }

            if (is_hole(a) || b.map(is_hole).unwrap_or(false))
                && self.query_constraint(
                    ConstraintType::PhysicalHoleClearance,
                    a,
                    b,
                    layer,
                    &mut constraint,
                )
                && constraint.value.min() > rv
            {
                rv = constraint.value.min();
            }

            if self.query_constraint(ConstraintType::PhysicalClearance, a, b, layer, &mut constraint)
                && constraint.value.min() > rv
            {
                rv = constraint.value.min();
            }
        }

        if (same_net || free_pad) && rv == 0 {
            rv = -1;
        }

        rv
    }

    fn has_user_defined_physical_constraint(&self) -> bool {
        self.has_user_physical_rules.get()
    }

    fn query_constraint(
        &self,
        constraint_type: ConstraintType,
        _a: &ItemView,
        _b: Option<&ItemView>,
        _layer: i32,
        constraint: &mut Constraint,
    ) -> bool {
        let cl = match constraint_type {
            ConstraintType::Clearance => self.default_clearance.get(),
            ConstraintType::HoleToHole => self.default_hole2hole.get(),
            ConstraintType::HoleClearance => self.default_hole2copper.get(),
            ConstraintType::PhysicalClearance => {
                if self.default_physical_clearance.get() == 0 {
                    return false;
                }
                self.default_physical_clearance.get()
            }
            ConstraintType::PhysicalHoleClearance => {
                if self.default_physical_hole_clearance.get() == 0 {
                    return false;
                }
                self.default_physical_hole_clearance.get()
            }
            _ => return false,
        };

        constraint.constraint_type = constraint_type;
        constraint.value.set_min(cl);
        true
    }

    fn clearance_epsilon(&self) -> i32 {
        self.clearance_epsilon
    }

    fn is_net_tie_exclusion(
        &self,
        _item: &ItemView,
        _collision_pos: Vector2I,
        _colliding_item: &ItemView,
    ) -> bool {
        false
    }
}

/// `PNS_TEST_FIXTURE`-style world setup.
pub fn make_world() -> (World, Rc<MockRuleResolver>) {
    let mut world = World::new();
    let resolver = Rc::new(MockRuleResolver::default());
    world.set_max_clearance(world.root(), 10000000);
    world.set_rule_resolver(resolver.clone());
    (world, resolver)
}

/// `makeVia` from the C++ test (test_pns_basics.cpp:865-870).
pub fn make_via(pos: Vector2I, net: u64) -> Via {
    Via::new(pos, LayerRange::new(0, 2), 50000, 10000, Some(NetHandle(net)), ViaType::Through)
}

/// Convenience: a segment on a single layer.
pub fn make_segment(a: Vector2I, b: Vector2I, width: i32, layer: i32, net: u64) -> Segment {
    let mut s = Segment::new(Seg::new(a, b), Some(NetHandle(net)));
    s.set_width(width);
    s.base.layers = LayerRange::single(layer);
    s
}

pub fn seg_data(a: (i32, i32), b: (i32, i32), width: i32, layer: i32, net: u64) -> ItemData {
    ItemData::Segment(make_segment(
        Vector2I::new(a.0, a.1),
        Vector2I::new(b.0, b.1),
        width,
        layer,
        net,
    ))
}
