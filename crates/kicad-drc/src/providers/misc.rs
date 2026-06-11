//! Port of `drc_test_provider_misc.cpp`.
//!
//! Miscellaneous board-level checks. This provider ports the two checks that
//! are pure item/layer/text logic — **disabled-layer items**
//! (`DRCE_DISABLED_LAYER_ITEM`) and **text-variable** checks
//! (`DRCE_UNRESOLVED_VARIABLE` / `DRCE_GENERIC_WARNING` /
//! `DRCE_GENERIC_ERROR`) — directly. The checks that need board
//! polygonisation, assertion evaluation or project files
//! (`testOutline` → `DRCE_INVALID_OUTLINE`, `testAssertions` →
//! `DRCE_ASSERTION_FAILURE`, `testMissingTuningProfiles` →
//! `DRCE_MISSING_TUNING_PROFILE`) are driven by host-supplied *findings*
//! (the C++ runs `BuildBoardPolygonOutlines` / `engine->ProcessAssertions` /
//! project `NET_SETTINGS`, none of which the Rust pcb model carries yet). See
//! COVERAGE.md.

use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;

use crate::drc_item::{DrcCode, DrcItem as DrcViolation};
use crate::item::{DrcItem, KicadT, PadKind};
use crate::test_provider::{DrcTestContext, DrcTestProvider};

/// Input snapshot for one board item considered by the disabled-layer test.
#[derive(Debug, Clone)]
pub struct DisabledLayerItemInput {
    pub item: DrcItem,
    pub uuid: String,
    /// The item's single principal layer (`GetLayer()`), for pads / general.
    pub layer: Option<PcbLayerId>,
    /// For vias: the (top, bottom) layer pair.
    pub via_layer_pair: Option<(PcbLayerId, PcbLayerId)>,
    /// The item's full layer set (`GetLayerSet()`), used for non-pad/via/zone
    /// items.
    pub layer_set: Lset,
    /// Resolved layer-name strings keyed by the layer that may be reported.
    pub layer_name: fn(PcbLayerId) -> String,
}

/// A text-variable / DRC_WARNING / DRC_ERROR finding from `testTextVars`.
#[derive(Debug, Clone)]
pub struct TextVarFinding {
    pub code: DrcCode,
    pub items: Vec<String>,
    /// `SetErrorMessage` text for generic warning/error; `None` for unresolved.
    pub message: Option<String>,
    pub layer: PcbLayerId,
}

/// A host-supplied finding for outline / assertion / tuning-profile checks.
#[derive(Debug, Clone)]
pub struct MiscFinding {
    pub code: DrcCode,
    pub items: Vec<String>,
    pub message: Option<String>,
    pub rule_name: Option<String>,
}

/// `DRC_TEST_PROVIDER_MISC`.
pub struct MiscProvider {
    disabled_layer_items: Vec<DisabledLayerItemInput>,
    /// `enabled_layers` ∩ copper, complemented → the disabled copper layers.
    disabled_copper_layers: Lset,
    text_var_findings: Vec<TextVarFinding>,
    other_findings: Vec<MiscFinding>,
}

impl MiscProvider {
    /// `enabled_layers` is `board->GetEnabledLayers()`; the disabled set is
    /// `~enabled & AllCuMask` (per `testDisabledLayers`).
    pub fn new(
        disabled_layer_items: Vec<DisabledLayerItemInput>,
        enabled_layers: Lset,
        text_var_findings: Vec<TextVarFinding>,
        other_findings: Vec<MiscFinding>,
    ) -> Self {
        // disabledLayers = ~enabled & AllCuMask (testDisabledLayers).
        let all_cu = Lset::all_cu();
        let mut disabled_copper_layers = Lset::new();
        for layer in all_cu.iter() {
            if !enabled_layers.test(layer) {
                disabled_copper_layers.set(layer);
            }
        }
        MiscProvider {
            disabled_layer_items,
            disabled_copper_layers,
            text_var_findings,
            other_findings,
        }
    }
}

impl DrcTestProvider for MiscProvider {
    fn name(&self) -> &str {
        "miscellaneous"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        // testOutline / testMissingTuningProfiles host findings first
        // (ordering is not observable in the violation multiset).
        for f in &self.other_findings {
            let mut drc = DrcViolation::create(f.code);
            if let Some(msg) = &f.message {
                drc.error_message = msg.clone();
            }
            drc.set_items(f.items.clone());
            if let Some(rule) = &f.rule_name {
                drc.set_violating_rule(rule.clone());
            }
            ctx.report_violation(drc);
        }

        self.test_disabled_layers(ctx);

        for f in &self.text_var_findings {
            let mut drc = DrcViolation::create(f.code);
            if let Some(msg) = &f.message {
                drc.error_message = msg.clone();
            }
            drc.set_items(f.items.clone());
            ctx.report_violation(drc);
        }

        true
    }
}

impl MiscProvider {
    fn test_disabled_layers(&self, ctx: &mut DrcTestContext) {
        for input in &self.disabled_layer_items {
            let mut bad_layer: Option<PcbLayerId> = None;

            match input.item.effective_type() {
                Some(KicadT::Pad) => {
                    // SMD/CONN pads pierce only their principal layer; PTH/NPTH
                    // pierce all physical layers (skip).
                    if matches!(input.item.pad_kind, Some(PadKind::Smd) | Some(PadKind::Conn)) {
                        if let Some(layer) = input.layer {
                            if self.disabled_copper_layers.test(layer) {
                                bad_layer = input.layer;
                            }
                        }
                    }
                }
                Some(KicadT::Via) => {
                    if let Some((top, bottom)) = input.via_layer_pair {
                        if self.disabled_copper_layers.test(top) {
                            bad_layer = Some(top);
                        } else if self.disabled_copper_layers.test(bottom) {
                            bad_layer = Some(bottom);
                        }
                    }
                }
                Some(KicadT::Zone) => {
                    // Footprint zones get top/bottom/inner; skipped in the C++.
                }
                _ => {
                    let bad = self.disabled_copper_layers & input.layer_set;
                    let first = bad.iter().next();
                    if let Some(first) = first {
                        bad_layer = Some(first);
                    }
                }
            }

            if let Some(layer) = bad_layer {
                let mut drc = DrcViolation::create(DrcCode::DisabledLayerItem);
                drc.error_message = format!("(layer {})", (input.layer_name)(layer));
                drc.set_items(vec![input.uuid.clone()]);
                ctx.report_violation(drc);
            }
        }
    }
}
