//! Port of `drc_test_provider_via_diameter.cpp`.
//!
//! Via diameter test: checks via outer diameter against the `VIA_DIAMETER`
//! constraint. Emits `DRCE_VIA_DIAMETER`. Vias are evaluated with
//! `UNDEFINED_LAYER` (not yet padstack-per-layer in the C++).

use crate::drc_item::{DrcCode, DrcItem as DrcViolation};
use crate::drc_rule::DrcConstraintType;
use crate::item::{DrcItem, KicadT};
use crate::test_provider::{DrcTestContext, DrcTestProvider};

use super::{format_msg_distance, severity_is_ignore};
use kicad_pcb::layer_ids::PcbLayerId;

/// Input snapshot for one via (`PCB_VIA_T`).
#[derive(Debug, Clone)]
pub struct ViaInput {
    pub item: DrcItem,
    pub uuid: String,
    /// `GetWidth( ALL_LAYERS )` outer diameter, IU.
    pub width: i32,
}

/// `DRC_TEST_PROVIDER_VIA_DIAMETER`.
pub struct ViaDiameterProvider {
    vias: Vec<ViaInput>,
}

impl ViaDiameterProvider {
    pub fn new(vias: Vec<ViaInput>) -> Self {
        ViaDiameterProvider { vias }
    }
}

impl DrcTestProvider for ViaDiameterProvider {
    fn name(&self) -> &str {
        "diameter"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        // NOTE(kicad parity): `DRC_TEST_PROVIDER_VIA_DIAMETER::Run`'s
        // `HasRulesForConstraintType( VIA_DIAMETER_CONSTRAINT )` early-out.
        // Without such a rule `EvalRules` returns a null constraint (no
        // min/max), so the loop could not report anything anyway.
        if !ctx.engine.has_rules_for_constraint_type(DrcConstraintType::ViaDiameter) {
            return true;
        }

        for via in &self.vias {
            check_via_diameter(ctx, via);
        }
        true
    }
}

fn check_via_diameter(ctx: &mut DrcTestContext, via: &ViaInput) {
    if via.item.effective_type() != Some(KicadT::Via) {
        return;
    }

    // UNDEFINED_LAYER: vias are not (yet) layer-specific here.
    let constraint = ctx.engine.eval_rules(
        DrcConstraintType::ViaDiameter,
        Some(&via.item),
        None,
        PcbLayerId::UndefinedLayer,
    );

    if severity_is_ignore(constraint.severity()) {
        return;
    }

    let actual = via.width;
    let value = constraint.value();
    let mut fail_min = false;
    let mut fail_max = false;
    let mut constraint_diameter = 0;

    if value.has_min() && actual < value.min() {
        fail_min = true;
        constraint_diameter = value.min();
    }
    if value.has_max() && actual > value.max() {
        fail_max = true;
        constraint_diameter = value.max();
    }

    if !fail_min && !fail_max {
        return;
    }

    let mut drc = DrcViolation::create(DrcCode::ViaDiameter);

    if fail_min {
        let name = if constraint.implicit_min {
            "board setup constraints".to_string()
        } else {
            constraint.name()
        };
        drc.error_message = format_msg_distance(
            "({} min diameter {}; actual {})",
            &name,
            constraint_diameter,
            actual,
        );
    } else {
        drc.error_message = format_msg_distance(
            "({} max diameter {}; actual {})",
            &constraint.name(),
            constraint_diameter,
            actual,
        );
    }

    drc.set_items(vec![via.uuid.clone()]);
    super::set_violating_rule(&mut drc, &constraint);

    ctx.report_violation(drc);
}
