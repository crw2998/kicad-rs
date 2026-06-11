//! Port of `drc_test_provider_hole_size.cpp`.
//!
//! Drilled hole size test: scans PTH/NPTH pads and vias for min/max drill.
//! Emits `DRCE_DRILL_OUT_OF_RANGE` (pads + non-micro vias) and
//! `DRCE_MICROVIA_DRILL_OUT_OF_RANGE` (micro vias). Holes are evaluated with
//! `UNDEFINED_LAYER`.

use kicad_pcb::layer_ids::PcbLayerId;

use crate::drc_item::{DrcCode, DrcItem as DrcViolation};
use crate::drc_rule::DrcConstraintType;
use crate::item::{DrcItem, ViaKind};
use crate::test_provider::{DrcTestContext, DrcTestProvider};

use super::{format_msg_distance, severity_is_ignore};

/// A pad with a drill (`PAD::GetDrillSize()`), IU.
#[derive(Debug, Clone)]
pub struct PadHoleInput {
    pub item: DrcItem,
    pub uuid: String,
    pub drill_x: i32,
    pub drill_y: i32,
}

/// A via with a drill (`PCB_VIA::GetDrillValue()`), IU.
#[derive(Debug, Clone)]
pub struct ViaHoleInput {
    pub item: DrcItem,
    pub uuid: String,
    pub drill: i32,
    /// Micro vias report under `MICROVIA_DRILL_OUT_OF_RANGE`.
    pub via_kind: ViaKind,
}

/// `DRC_TEST_PROVIDER_HOLE_SIZE`.
pub struct HoleSizeProvider {
    pads: Vec<PadHoleInput>,
    vias: Vec<ViaHoleInput>,
}

impl HoleSizeProvider {
    pub fn new(pads: Vec<PadHoleInput>, vias: Vec<ViaHoleInput>) -> Self {
        HoleSizeProvider { pads, vias }
    }
}

impl DrcTestProvider for HoleSizeProvider {
    fn name(&self) -> &str {
        "hole_size"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        for pad in &self.pads {
            check_pad_hole(ctx, pad);
        }
        for via in &self.vias {
            check_via_hole(ctx, via);
        }
        true
    }
}

fn check_pad_hole(ctx: &mut DrcTestContext, pad: &PadHoleInput) {
    let hole_minor = pad.drill_x.min(pad.drill_y);
    let hole_major = pad.drill_x.max(pad.drill_y);

    if hole_minor == 0 {
        return;
    }

    let constraint = ctx.engine.eval_rules(
        DrcConstraintType::HoleSize,
        Some(&pad.item),
        None,
        PcbLayerId::UndefinedLayer,
    );

    if severity_is_ignore(constraint.severity()) {
        return;
    }

    let value = constraint.value();
    let mut fail_min = false;
    let mut fail_max = false;
    let mut constraint_value = 0;

    // NOTE(kicad parity): the C++ tests max first, then min; if both fail the
    // min branch wins the reported value/detail (it runs last).
    if value.has_max() && hole_major > value.max() {
        fail_max = true;
        constraint_value = value.max();
    }
    if value.has_min() && hole_minor < value.min() {
        fail_min = true;
        constraint_value = value.min();
    }

    if !fail_min && !fail_max {
        return;
    }

    let mut drc = DrcViolation::create(DrcCode::DrillOutOfRange);

    if fail_min {
        // pad path: implicit-rule parent → "board setup constraints".
        let name = if constraint.parent_rule.is_some() && constraint.parent_rule_implicit {
            "board setup constraints".to_string()
        } else {
            constraint.name()
        };
        drc.error_message =
            format_msg_distance("({} min hole {}; actual {})", &name, constraint_value, hole_minor);
    } else {
        drc.error_message = format_msg_distance(
            "({} max hole {}; actual {})",
            &constraint.name(),
            constraint_value,
            hole_major,
        );
    }

    drc.set_items(vec![pad.uuid.clone()]);
    super::set_violating_rule(&mut drc, &constraint);
    ctx.report_violation(drc);
}

fn check_via_hole(ctx: &mut DrcTestContext, via: &ViaHoleInput) {
    let error_code = if via.via_kind == ViaKind::Micro {
        DrcCode::MicroviaDrillOutOfRange
    } else {
        DrcCode::DrillOutOfRange
    };

    let constraint = ctx.engine.eval_rules(
        DrcConstraintType::HoleSize,
        Some(&via.item),
        None,
        PcbLayerId::UndefinedLayer,
    );

    if severity_is_ignore(constraint.severity()) {
        return;
    }

    let drill = via.drill;
    let value = constraint.value();
    let mut fail_min = false;
    let mut fail_max = false;
    let mut constraint_value = 0;

    if value.has_min() && drill < value.min() {
        fail_min = true;
        constraint_value = value.min();
    }
    if value.has_max() && drill > value.max() {
        fail_max = true;
        constraint_value = value.max();
    }

    if !fail_min && !fail_max {
        return;
    }

    let mut drc = DrcViolation::create(error_code);

    if fail_min {
        let name = if constraint.implicit_min {
            "board setup constraints".to_string()
        } else {
            constraint.name()
        };
        drc.error_message =
            format_msg_distance("({} min hole {}; actual {})", &name, constraint_value, drill);
    } else {
        drc.error_message = format_msg_distance(
            "({} max hole {}; actual {})",
            &constraint.name(),
            constraint_value,
            drill,
        );
    }

    drc.set_items(vec![via.uuid.clone()]);
    super::set_violating_rule(&mut drc, &constraint);
    ctx.report_violation(drc);
}
