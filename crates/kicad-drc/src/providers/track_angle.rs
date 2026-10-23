//! Port of `drc_test_provider_track_angle.cpp`.
//!
//! Track angle test: checks the angle between two connected straight track
//! segments against the `TRACK_ANGLE` constraint. Emits `DRCE_TRACK_ANGLE`.
//!
//! The connectivity (which tracks touch a given track) is supplied by the host
//! (`connectivity->GetConnectedTracks`), since `kicad-connectivity` owns that
//! cache; this provider ports the geometric angle computation and the
//! pad-at-junction skip exactly.

use kicad_math::eda_angle::EdaAngle;
use kicad_math::seg::Seg;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::layer_ids::PcbLayerId;

use crate::drc_item::{DrcCode, DrcItem as DrcViolation};
use crate::drc_rule::DrcConstraintType;
use crate::item::{DrcItem, KicadT};
use crate::test_provider::{DrcTestContext, DrcTestProvider};

use super::{format_msg_angle, severity_is_ignore};

/// One straight track segment (`PCB_TRACE_T`).
#[derive(Debug, Clone)]
pub struct AngleTrackInput {
    pub item: DrcItem,
    pub uuid: String,
    pub layer: PcbLayerId,
    pub start: Vector2I,
    pub end: Vector2I,
    /// Indices into the provider's track list of the tracks connected to this
    /// one (`connectivity->GetConnectedTracks(item)`).
    pub connected: Vec<usize>,
}

/// `DRC_TEST_PROVIDER_TRACK_ANGLE`. `pad_at` answers "is there a pad at this
/// point on this layer" (`board->GetPad(p, {layer})`).
pub struct TrackAngleProvider {
    tracks: Vec<AngleTrackInput>,
    pad_at: Box<dyn Fn(Vector2I, PcbLayerId) -> bool>,
}

impl TrackAngleProvider {
    pub fn new(
        tracks: Vec<AngleTrackInput>,
        pad_at: Box<dyn Fn(Vector2I, PcbLayerId) -> bool>,
    ) -> Self {
        TrackAngleProvider { tracks, pad_at }
    }

    /// Convenience constructor with no pads.
    pub fn without_pads(tracks: Vec<AngleTrackInput>) -> Self {
        TrackAngleProvider::new(tracks, Box::new(|_, _| false))
    }
}

impl DrcTestProvider for TrackAngleProvider {
    fn name(&self) -> &str {
        "angle"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        // NOTE(kicad parity): `DRC_TEST_PROVIDER_TRACK_ANGLE::Run` returns before
        // any geometry when no rule carries a TRACK_ANGLE constraint ("No track
        // angle constraints found. Tests not run."). Without one, `EvalRules`
        // returns a constraint with neither min nor max, so the loop below could
        // never report anything either. (The preceding `IsErrorLimitExceeded(
        // DRCE_TRACK_ANGLE )` early-out is applied when the bare sink is folded
        // into the run state; nothing else emits this code.)
        if !ctx.engine.has_rules_for_constraint_type(DrcConstraintType::TrackAngle) {
            return true;
        }

        for track in &self.tracks {
            // Only PCB_TRACE_T (straight segments).
            if track.item.effective_type() != Some(KicadT::Trace) {
                continue;
            }

            self.check_track_angle(ctx, track);
        }
        true
    }
}

impl TrackAngleProvider {
    fn check_track_angle(&self, ctx: &mut DrcTestContext, track: &AngleTrackInput) {
        let segment = Seg::new(track.start, track.end);

        for &other_idx in &track.connected {
            let Some(other) = self.tracks.get(other_idx) else {
                continue;
            };

            if other.item.effective_type() != Some(KicadT::Trace) {
                continue;
            }

            let other_segment = Seg::new(other.start, other.end);

            let Some(p0) = segment.intersect(&other_segment, false, false) else {
                continue;
            };

            if (self.pad_at)(p0, track.layer) {
                continue;
            }

            let constraint = ctx.engine.eval_rules(
                DrcConstraintType::TrackAngle,
                Some(&track.item),
                Some(&other.item),
                track.layer,
            );

            // Direction unit vectors (Resize(1) in the C++; we use f64 here to
            // mirror VECTOR2D).
            let mut direction = resize_unit(track.end - track.start);
            let mut other_direction = resize_unit(other.end - other.start);
            let mut angle_below_90 = false;

            if segment.b == p0 {
                direction = (-direction.0, -direction.1);
            } else if segment.a != p0 {
                angle_below_90 = true;
            }

            if other_segment.b == p0 {
                other_direction = (-other_direction.0, -other_direction.1);
            } else if other_segment.a != p0 {
                angle_below_90 = true;
            }

            let dot = direction.0 * other_direction.0 + direction.1 * other_direction.1;
            let mut actual = EdaAngle::arccos(dot);

            if angle_below_90 && actual.as_degrees() > 90.0 {
                actual = EdaAngle::from_degrees(actual.as_degrees() - 90.0);
            }

            if severity_is_ignore(constraint.severity()) {
                continue;
            }

            let value = constraint.value();
            let actual_deg = actual.as_degrees();
            let mut fail_min = false;
            let mut fail_max = false;
            let mut constraint_angle = 0.0_f64;

            if value.has_min() && actual_deg < value.min() as f64 {
                fail_min = true;
                constraint_angle = value.min() as f64;
            }
            if value.has_max() && actual_deg > value.max() as f64 {
                fail_max = true;
                constraint_angle = value.max() as f64;
            }

            if !fail_min && !fail_max {
                continue;
            }

            let mut drc = DrcViolation::create(DrcCode::TrackAngle);
            if fail_min {
                drc.error_message = format_msg_angle(
                    "({} min angle {}; actual {})",
                    &constraint.name(),
                    constraint_angle,
                    actual_deg,
                );
            } else {
                drc.error_message = format_msg_angle(
                    "({} max angle {}; actual {})",
                    &constraint.name(),
                    constraint_angle,
                    actual_deg,
                );
            }

            drc.set_items(vec![track.uuid.clone(), other.uuid.clone()]);
            super::set_violating_rule(&mut drc, &constraint);
            ctx.report_violation(drc);
        }
    }
}

/// `VECTOR2D( v ).Resize( 1 )` — unit vector in f64.
fn resize_unit(v: Vector2I) -> (f64, f64) {
    let len = ((v.x as f64) * (v.x as f64) + (v.y as f64) * (v.y as f64)).sqrt();
    if len == 0.0 {
        (0.0, 0.0)
    } else {
        (v.x as f64 / len, v.y as f64 / len)
    }
}
