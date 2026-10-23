//! Port of `drc_test_provider_track_segment_length.cpp`.
//!
//! Track segment length test: checks the length of each track/arc against the
//! `TRACK_SEGMENT_LENGTH` constraint. Emits `DRCE_TRACK_SEGMENT_LENGTH`.

use kicad_pcb::layer_ids::PcbLayerId;

use crate::drc_item::{DrcCode, DrcItem as DrcViolation};
use crate::drc_rule::DrcConstraintType;
use crate::item::{DrcItem, KicadT};
use crate::test_provider::{DrcTestContext, DrcTestProvider};

use super::{format_msg_distance, severity_is_ignore};

/// Input snapshot for one track/arc segment.
#[derive(Debug, Clone)]
pub struct SegmentInput {
    pub item: DrcItem,
    pub uuid: String,
    pub layer: PcbLayerId,
    /// `GetLength()` in IU (arc length for arcs, straight length for traces).
    pub length: i32,
}

/// `DRC_TEST_PROVIDER_TRACK_SEGMENT_LENGTH`.
pub struct TrackSegmentLengthProvider {
    segments: Vec<SegmentInput>,
}

impl TrackSegmentLengthProvider {
    pub fn new(segments: Vec<SegmentInput>) -> Self {
        TrackSegmentLengthProvider { segments }
    }
}

impl DrcTestProvider for TrackSegmentLengthProvider {
    fn name(&self) -> &str {
        "segment_length"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        // NOTE(kicad parity): `DRC_TEST_PROVIDER_TRACK_SEGMENT_LENGTH::Run`'s
        // `HasRulesForConstraintType( TRACK_SEGMENT_LENGTH_CONSTRAINT )`
        // early-out ("No track segment length constraints found. Tests not
        // run."). Without such a rule `EvalRules` returns a null constraint, so
        // the loop could not report anything anyway.
        if !ctx.engine.has_rules_for_constraint_type(DrcConstraintType::TrackSegmentLength) {
            return true;
        }

        for seg in &self.segments {
            check_segment_length(ctx, seg);
        }
        true
    }
}

fn check_segment_length(ctx: &mut DrcTestContext, seg: &SegmentInput) {
    match seg.item.effective_type() {
        Some(KicadT::Trace) | Some(KicadT::Arc) => {}
        _ => return,
    }

    let constraint = ctx.engine.eval_rules(
        DrcConstraintType::TrackSegmentLength,
        Some(&seg.item),
        None,
        seg.layer,
    );

    if severity_is_ignore(constraint.severity()) {
        return;
    }

    let actual = seg.length;
    let value = constraint.value();
    let mut fail_min = false;
    let mut fail_max = false;
    let mut constraint_length = 0;

    if value.has_min() && actual < value.min() {
        fail_min = true;
        constraint_length = value.min();
    }
    if value.has_max() && actual > value.max() {
        fail_max = true;
        constraint_length = value.max();
    }

    if !fail_min && !fail_max {
        return;
    }

    let mut drc = DrcViolation::create(DrcCode::TrackSegmentLength);

    if fail_min {
        let name = if constraint.implicit_min {
            "board setup constraints".to_string()
        } else {
            constraint.name()
        };
        drc.error_message = format_msg_distance(
            "({} min length {}; actual {})",
            &name,
            constraint_length,
            actual,
        );
    } else {
        drc.error_message = format_msg_distance(
            "({} max length {}; actual {})",
            &constraint.name(),
            constraint_length,
            actual,
        );
    }

    drc.set_items(vec![seg.uuid.clone()]);
    super::set_violating_rule(&mut drc, &constraint);

    ctx.report_violation(drc);
}
