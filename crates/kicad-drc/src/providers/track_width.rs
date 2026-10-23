//! Port of `drc_test_provider_track_width.cpp`.
//!
//! Track width test: checks the width of tracks and arcs against the
//! `TRACK_WIDTH` constraint. Emits `DRCE_TRACK_WIDTH`.

use kicad_pcb::layer_ids::PcbLayerId;

use crate::drc_item::{DrcCode, DrcItem as DrcViolation};
use crate::drc_rule::DrcConstraintType;
use crate::item::{DrcItem, KicadT};
use crate::test_provider::{DrcTestContext, DrcTestProvider};

use super::{format_msg_distance, severity_is_ignore};

/// Input snapshot for one track/arc (`PCB_TRACE_T` / `PCB_ARC_T`).
#[derive(Debug, Clone)]
pub struct TrackInput {
    /// The engine item used for constraint resolution.
    pub item: DrcItem,
    /// `m_Uuid` of the track (for the marker's affected-item list).
    pub uuid: String,
    /// Track layer.
    pub layer: PcbLayerId,
    /// `GetWidth()` in IU.
    pub width: i32,
}

/// `DRC_TEST_PROVIDER_TRACK_WIDTH`.
pub struct TrackWidthProvider {
    tracks: Vec<TrackInput>,
}

impl TrackWidthProvider {
    pub fn new(tracks: Vec<TrackInput>) -> Self {
        TrackWidthProvider { tracks }
    }
}

impl DrcTestProvider for TrackWidthProvider {
    fn name(&self) -> &str {
        "width"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        // NOTE(kicad parity): `DRC_TEST_PROVIDER_TRACK_WIDTH::Run`'s
        // `HasRulesForConstraintType( TRACK_WIDTH_CONSTRAINT )` early-out. Without
        // such a rule `EvalRules` returns a null constraint (no min/max), so the
        // loop could not report anything anyway; the board-setup implicit rule
        // always carries one, so on real boards the loop runs.
        if !ctx.engine.has_rules_for_constraint_type(DrcConstraintType::TrackWidth) {
            return true;
        }

        for track in &self.tracks {
            check_track_width(ctx, track);
        }
        true
    }
}

fn check_track_width(ctx: &mut DrcTestContext, track: &TrackInput) {
    // Only PCB_TRACE_T / PCB_ARC_T are tested (the C++ `else { return true; }`).
    match track.item.effective_type() {
        Some(KicadT::Trace) | Some(KicadT::Arc) => {}
        _ => return,
    }

    let constraint =
        ctx.engine
            .eval_rules(DrcConstraintType::TrackWidth, Some(&track.item), None, track.layer);

    if severity_is_ignore(constraint.severity()) {
        return;
    }

    let actual = track.width;
    let value = constraint.value();

    let mut fail_min = false;
    let mut fail_max = false;
    let mut constraint_width = 0;

    if value.has_min() && actual < value.min() {
        fail_min = true;
        constraint_width = value.min();
    }
    if value.has_max() && actual > value.max() {
        fail_max = true;
        constraint_width = value.max();
    }

    if !fail_min && !fail_max {
        return;
    }

    let mut drc = DrcViolation::create(DrcCode::TrackWidth);

    if fail_min {
        let name = if constraint.implicit_min {
            "board setup constraints".to_string()
        } else {
            constraint.name()
        };
        drc.error_message =
            format_msg_distance("({} min width {}; actual {})", &name, constraint_width, actual);
    } else {
        drc.error_message = format_msg_distance(
            "({} max width {}; actual {})",
            &constraint.name(),
            constraint_width,
            actual,
        );
    }

    drc.set_items(vec![track.uuid.clone()]);
    super::set_violating_rule(&mut drc, &constraint);

    ctx.report_violation(drc);
}
