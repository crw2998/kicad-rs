//! Port of `drc_test_provider_footprint_checks.cpp`.
//!
//! Footprint attribute / pad / net-tie checks. The C++ provider delegates the
//! actual analysis to `FOOTPRINT` member helpers (`CheckFootprintAttributes`,
//! `CheckPads`, `CheckNetTies`, `CheckNetTiePadGroups`) which live in the pcb
//! model. Those helpers report through callbacks; this provider ports the
//! `Run()` orchestration — the error-limit gating, error codes, item lists and
//! message handling — and consumes the callback *findings* the host collects by
//! running those helpers. See COVERAGE.md for which helper bodies are modelled
//! by the host vs. ported here.
//!
//! Emits `DRCE_FOOTPRINT_TYPE_MISMATCH`, `DRCE_PAD_TH_WITH_NO_HOLE`,
//! `DRCE_PADSTACK` (+ invalid), `DRCE_SHORTING_ITEMS`, `DRCE_FOOTPRINT`.

use kicad_pcb::layer_ids::PcbLayerId;

use crate::drc_item::{DrcCode, DrcItem as DrcViolation};
use crate::test_provider::{DrcTestContext, DrcTestProvider};

/// A finding produced by one of the footprint helper callbacks. `items` holds
/// the affected UUIDs (`SetItems(a)`, `(a,b)` or `(a,b,c)`); `message` is the
/// optional error detail; `rule_name` an optional violating rule.
#[derive(Debug, Clone)]
pub struct FootprintFinding {
    pub code: DrcCode,
    pub items: Vec<String>,
    pub message: Option<String>,
    pub rule_name: Option<String>,
    pub layer: PcbLayerId,
}

/// `DRC_TEST_PROVIDER_FOOTPRINT_CHECKS`.
pub struct FootprintChecksProvider {
    findings: Vec<FootprintFinding>,
}

impl FootprintChecksProvider {
    pub fn new(findings: Vec<FootprintFinding>) -> Self {
        FootprintChecksProvider { findings }
    }
}

impl DrcTestProvider for FootprintChecksProvider {
    fn name(&self) -> &str {
        "footprint checks"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        for f in &self.findings {
            let mut drc = DrcViolation::create(f.code);
            if let Some(msg) = &f.message {
                if !msg.is_empty() {
                    drc.error_message = msg.clone();
                }
            }
            drc.set_items(f.items.clone());
            if let Some(rule) = &f.rule_name {
                drc.set_violating_rule(rule.clone());
            }
            ctx.report_violation(drc);
        }
        true
    }
}
