//! Port of `drc_test_provider_courtyard_clearance.cpp`.
//!
//! Courtyard checks: missing / malformed courtyards, courtyard-courtyard
//! overlap (front-front and back-back), and PTH/NPTH-hole-in-courtyard.
//! Emits `DRCE_MISSING_COURTYARD`, `DRCE_MALFORMED_COURTYARD`,
//! `DRCE_OVERLAPPING_FOOTPRINTS`, `DRCE_PTH_IN_COURTYARD`,
//! `DRCE_NPTH_IN_COURTYARD`.
//!
//! Courtyard polygon construction (`FOOTPRINT::BuildCourtyardCaches`) and the
//! poly-vs-poly / hole-vs-poly collision queries are board-model / geometry
//! operations owned by the host (`board_adapter`). This provider ports the
//! `Run()` orchestration faithfully: the per-footprint missing/malformed
//! branching, the deterministic UUID-sorted pairwise overlap loop, the
//! `EvalRules` resolution with the `clearance >= 0` / severity gate, the
//! message format (suppressed when `clearance == 0`), and the PTH/NPTH
//! front-then-back selection. Collision *results* (does it collide, and the
//! measured `actual`) are supplied by the host since the underlying
//! poly-vs-poly primitive is not exposed by `kicad-math` yet. See COVERAGE.md.

use kicad_pcb::layer_ids::PcbLayerId;

use crate::drc_item::{DrcCode, DrcItem as DrcViolation};
use crate::drc_rule::DrcConstraintType;
use crate::item::DrcItem;
use crate::test_provider::{DrcTestContext, DrcTestProvider};

use super::{format_msg_distance, severity_is_ignore};

/// Per-footprint courtyard state (`BuildCourtyardCaches` results).
#[derive(Debug, Clone)]
pub struct FootprintCourtyard {
    pub item: DrcItem,
    pub uuid: String,
    /// `m_Uuid` ordering key (the C++ sorts footprints by UUID).
    pub front_outline_count: i32,
    pub back_outline_count: i32,
    /// `GetFlags() & MALFORMED_COURTYARDS`.
    pub malformed: bool,
    /// `AllowMissingCourtyard()`.
    pub allow_missing: bool,
    /// Per-malformed-error details from the `OUTLINE_ERROR_HANDLER` rebuild.
    pub malformed_errors: Vec<String>,
}

impl FootprintCourtyard {
    fn has_courtyard(&self) -> bool {
        self.front_outline_count > 0 || self.back_outline_count > 0
    }
}

/// A host-computed courtyard-overlap result for one (fpA, fpB, side) triple.
#[derive(Debug, Clone)]
pub struct OverlapResult {
    /// Index of fpA in the sorted footprint list.
    pub fp_a: usize,
    /// Index of fpB (> fp_a).
    pub fp_b: usize,
    /// `F_Cu` (front) or `B_Cu` (back) — the EvalRules layer.
    pub copper_layer: PcbLayerId,
    /// Whether the two courtyards collide at the resolved clearance.
    pub collides: bool,
    /// Measured distance from `Collide`.
    pub actual: i32,
}

/// A host-computed PTH/NPTH-hole-in-courtyard result.
#[derive(Debug, Clone)]
pub struct HoleInCourtyardResult {
    pub pad_uuid: String,
    pub footprint_uuid: String,
    /// `DRCE_PTH_IN_COURTYARD` or `DRCE_NPTH_IN_COURTYARD`.
    pub code: DrcCode,
    /// `F_CrtYd` or `B_CrtYd` for the marker.
    pub layer: PcbLayerId,
}

/// `DRC_TEST_PROVIDER_COURTYARD_CLEARANCE`.
pub struct CourtyardClearanceProvider {
    /// Footprints, **sorted by UUID** (the host sorts to match the C++).
    footprints: Vec<FootprintCourtyard>,
    overlaps: Vec<OverlapResult>,
    holes: Vec<HoleInCourtyardResult>,
}

impl CourtyardClearanceProvider {
    pub fn new(
        footprints: Vec<FootprintCourtyard>,
        overlaps: Vec<OverlapResult>,
        holes: Vec<HoleInCourtyardResult>,
    ) -> Self {
        CourtyardClearanceProvider { footprints, overlaps, holes }
    }
}

impl DrcTestProvider for CourtyardClearanceProvider {
    fn name(&self) -> &str {
        "courtyard_clearance"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        self.test_definitions(ctx);
        self.test_overlaps(ctx);
        self.test_holes(ctx);
        true
    }
}

impl CourtyardClearanceProvider {
    /// `testFootprintCourtyardDefinitions`.
    fn test_definitions(&self, ctx: &mut DrcTestContext) {
        for fp in &self.footprints {
            if fp.malformed {
                for msg in &fp.malformed_errors {
                    let mut drc = DrcViolation::create(DrcCode::MalformedCourtyard);
                    drc.error_message = msg.clone();
                    drc.set_items(vec![fp.uuid.clone()]);
                    ctx.report_violation(drc);
                }
            } else if !fp.has_courtyard() {
                if fp.allow_missing {
                    continue;
                }
                let mut drc = DrcViolation::create(DrcCode::MissingCourtyard);
                drc.set_items(vec![fp.uuid.clone()]);
                ctx.report_violation(drc);
            }
        }
    }

    /// `testCourtyardClearances` overlap loop (front-front + back-back).
    fn test_overlaps(&self, ctx: &mut DrcTestContext) {
        for ov in &self.overlaps {
            if !ov.collides {
                continue;
            }
            let (Some(fp_a), Some(fp_b)) =
                (self.footprints.get(ov.fp_a), self.footprints.get(ov.fp_b))
            else {
                continue;
            };

            let constraint = ctx.engine.eval_rules(
                DrcConstraintType::CourtyardClearance,
                Some(&fp_a.item),
                Some(&fp_b.item),
                ov.copper_layer,
            );

            if severity_is_ignore(constraint.severity()) {
                continue;
            }

            let clearance = constraint.value().min();
            if clearance < 0 {
                continue;
            }

            let mut drc = DrcViolation::create(DrcCode::OverlappingFootprints);
            if clearance > 0 {
                drc.error_message = format_msg_distance(
                    "({} clearance {}; actual {})",
                    &constraint.name(),
                    clearance,
                    ov.actual,
                );
            }
            drc.set_items(vec![fp_a.uuid.clone(), fp_b.uuid.clone()]);
            super::set_violating_rule(&mut drc, &constraint);
            ctx.report_violation(drc);
        }
    }

    /// PTH/NPTH-in-courtyard.
    fn test_holes(&self, ctx: &mut DrcTestContext) {
        for hole in &self.holes {
            let mut drc = DrcViolation::create(hole.code);
            drc.set_items(vec![hole.pad_uuid.clone(), hole.footprint_uuid.clone()]);
            ctx.report_violation(drc);
        }
    }
}
