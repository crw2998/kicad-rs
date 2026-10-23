//! Wave-2 DRC test providers (manufacturing group).
//!
//! Port of the per-check geometry providers under `pcbnew/drc/`. Each C++
//! `DRC_TEST_PROVIDER` subclass becomes a module here implementing
//! [`crate::test_provider::DrcTestProvider`]. The providers consume owned
//! *input snapshots* (built from the `kicad-pcb` board model by a host /
//! `board_adapter`) and query the [`crate::engine::DrcEngine`] for effective
//! constraints via `eval_rules`, exactly mirroring the C++
//! `m_drcEngine->EvalRules(...)` calls.
//!
//! ## Providers in this group
//! | Module | C++ source | DRCE codes |
//! |---|---|---|
//! | [`track_width`] | `drc_test_provider_track_width.cpp` | `TRACK_WIDTH` |
//! | [`via_diameter`] | `drc_test_provider_via_diameter.cpp` | `VIA_DIAMETER` |
//! | [`track_segment_length`] | `drc_test_provider_track_segment_length.cpp` | `TRACK_SEGMENT_LENGTH` |
//! | [`track_angle`] | `drc_test_provider_track_angle.cpp` | `TRACK_ANGLE` |
//! | [`hole_size`] | `drc_test_provider_hole_size.cpp` | `DRILL_OUT_OF_RANGE`, `MICROVIA_DRILL_OUT_OF_RANGE` |
//! | [`annular_width`] | `drc_test_provider_annular_width.cpp` | `ANNULAR_WIDTH` |
//! | [`text_dims`] | `drc_test_provider_text_dims.cpp` | `TEXT_HEIGHT`, `TEXT_THICKNESS` |
//! | [`text_mirroring`] | `drc_test_provider_text_mirroring.cpp` | `MIRRORED_TEXT_ON_FRONT_LAYER`, `NONMIRRORED_TEXT_ON_BACK_LAYER` |
//! | [`footprint_checks`] | `drc_test_provider_footprint_checks.cpp` | `FOOTPRINT_TYPE_MISMATCH`, `PAD_TH_WITH_NO_HOLE`, `PADSTACK`, `SHORTING_ITEMS`, `FOOTPRINT` |
//! | [`misc`] | `drc_test_provider_misc.cpp` | `DISABLED_LAYER_ITEM`, `INVALID_OUTLINE`, `UNRESOLVED_VARIABLE`, `ASSERTION_FAILURE`, `GENERIC_WARNING`, `GENERIC_ERROR`, `MISSING_TUNING_PROFILE` |
//! | [`silk_clearance`] | `drc_test_provider_silk_clearance.cpp` | `SILK_CLEARANCE`, `SILK_MASK_CLEARANCE` |
//! | [`courtyard_clearance`] | `drc_test_provider_courtyard_clearance.cpp` | `OVERLAPPING_FOOTPRINTS`, `MISSING_COURTYARD`, `MALFORMED_COURTYARD`, `PTH_IN_COURTYARD`, `NPTH_IN_COURTYARD` |
//! | [`connection_width`] | `drc_test_provider_connection_width.cpp` | `CONNECTION_WIDTH` |

pub mod annular_width;
pub mod connection_width;
pub mod courtyard_clearance;
pub mod footprint_checks;
pub mod hole_size;
pub mod misc;
pub mod silk_clearance;
pub mod text_dims;
pub mod text_mirroring;
pub mod track_angle;
pub mod track_segment_length;
pub mod track_width;
pub mod via_diameter;
// connectivity group + parity providers (this agent):
pub mod connectivity;
pub mod diff_pair_coupling;
pub mod library_parity;
pub mod matched_length;
pub mod schematic_parity;
pub mod zone_connections;
// clearance group (this agent):
pub mod clearance_common;
pub mod copper_clearance;
pub mod fill_index;
pub mod hole_to_hole;
pub mod disallow;
pub mod edge_clearance;
pub mod physical_clearance;
pub mod sliver_checker;
pub mod solder_mask;
pub mod creepage;

use kicad_core::base_units::PCB_IU_SCALE;

use crate::drc_rule::Severity;

/// Port of `EDA_UNIT_UTILS::UI::MessageTextFromValue` for the **pcbnew** scale
/// and **mm** user unit (the unit DRC violation messages are formatted in).
///
/// For pcbnew (`IU_PER_MM != SCH_IU_PER_MM`) the mm format is `"%.4f"` with no
/// short-form trailing trim, then the `" mm"` unit label. Scientific fallback
/// (`%.3e`) applies when the `%.4f` render shows only zeros for a non-zero
/// value (`common/eda_units.cpp:417`).
pub fn message_text_from_value(value_iu: i32) -> String {
    let mm = value_iu as f64 / PCB_IU_SCALE.iu_per_mm;
    let mut text = format!("{mm:.4}");

    if mm != 0.0 && !text.bytes().any(|c| (b'1'..=b'9').contains(&c)) {
        text = format!("{mm:.3e}");
    }

    text.push_str(" mm");
    text
}

/// `StringFromValue` for the pcbnew scale, mm, without unit label: `"%.10f"`
/// with trailing zeros stripped (`common/eda_units.cpp` default branch). Used
/// as `formatMsg`'s higher-precision fallback.
fn string_from_value(value_iu: i32) -> String {
    let mm = value_iu as f64 / PCB_IU_SCALE.iu_per_mm;
    let mut text = format!("{mm:.10}");
    remove_trailing_zeros(&mut text);

    if mm != 0.0 && (text == "0" || text == "-0") {
        text = format!("{mm:.10}");
        remove_trailing_zeros(&mut text);
    }

    text.push_str(" mm");
    text
}

fn remove_trailing_zeros(text: &mut String) {
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
}

/// `MessageTextFromValue( EDA_ANGLE )`: `"%.1f°"` (`common/eda_units.cpp:407`).
/// Angle values are passed in degrees.
pub fn message_text_from_angle(degrees: f64) -> String {
    format!("{degrees:.1}\u{b0}")
}

/// `StringFromValue( EDA_ANGLE, true )`: `"%.4f°"` with trailing zeros
/// stripped, used as the precise fallback for angles.
fn string_from_angle(degrees: f64) -> String {
    let mut text = format!("{degrees:.4}");
    remove_trailing_zeros(&mut text);
    text.push('\u{b0}');
    text
}

/// Port of `DRC_TEST_PROVIDER::formatMsg( fmt, source, constraint, actual )`
/// for distance values (`drc_test_provider.cpp:388`).
///
/// The format string carries three `{}` placeholders for *(source, constraint,
/// actual)*. If the two value strings render equal, both are re-rendered with
/// the higher-precision `StringFromValue`.
pub fn format_msg_distance(fmt: &str, source: &str, constraint_iu: i32, actual_iu: i32) -> String {
    let mut constraint_str = message_text_from_value(constraint_iu);
    let mut actual_str = message_text_from_value(actual_iu);

    if constraint_str == actual_str {
        constraint_str = string_from_value(constraint_iu);
        actual_str = string_from_value(actual_iu);
    }

    apply_three(fmt, source, &constraint_str, &actual_str)
}

/// `formatMsg` for angle values (`drc_test_provider.cpp:404`). Angles in
/// degrees.
pub fn format_msg_angle(fmt: &str, source: &str, constraint_deg: f64, actual_deg: f64) -> String {
    let mut constraint_str = message_text_from_angle(constraint_deg);
    let mut actual_str = message_text_from_angle(actual_deg);

    if constraint_str == actual_str {
        constraint_str = string_from_angle(constraint_deg);
        actual_str = string_from_angle(actual_deg);
    }

    apply_three(fmt, source, &constraint_str, &actual_str)
}

/// Substitute the three `{}` placeholders left-to-right.
fn apply_three(fmt: &str, a: &str, b: &str, c: &str) -> String {
    let mut out = String::with_capacity(fmt.len() + a.len() + b.len() + c.len());
    let mut args = [a, b, c].into_iter();
    let mut chars = fmt.char_indices().peekable();

    while let Some((_, ch)) = chars.next() {
        if ch == '{' {
            if let Some((_, '}')) = chars.peek() {
                chars.next();
                out.push_str(args.next().unwrap_or(""));
                continue;
            }
        }
        out.push(ch);
    }

    out
}

/// Whether a resolved-constraint severity means "skip this item" (the C++
/// `constraint.GetSeverity() != RPT_SEVERITY_IGNORE` gate).
pub fn severity_is_ignore(severity: Severity) -> bool {
    severity == Severity::Ignore
}

/// `drcItem->SetViolatingRule( constraint.GetParentRule() )`: copy the
/// resolved constraint's parent-rule name onto the violation (or leave it as a
/// local override when the constraint has no parent rule).
pub fn set_violating_rule(drc: &mut crate::drc_item::DrcItem, constraint: &crate::drc_rule::DrcConstraint) {
    if constraint.parent_rule.is_some() {
        drc.set_violating_rule(constraint.parent_rule_name.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Values checked against the C++ pcbnew MessageTextFromValue (mm, %.4f).
    #[test]
    fn mm_message_text() {
        assert_eq!(message_text_from_value(120_000), "0.1200 mm");
        assert_eq!(message_text_from_value(101_400), "0.1014 mm");
        assert_eq!(message_text_from_value(1_000_000), "1.0000 mm");
        assert_eq!(message_text_from_value(0), "0.0000 mm");
    }

    #[test]
    fn angle_message_text() {
        assert_eq!(message_text_from_angle(90.0), "90.0\u{b0}");
        assert_eq!(message_text_from_angle(44.95), "45.0\u{b0}");
    }

    #[test]
    fn format_msg_substitution() {
        let s = format_msg_distance(
            "({} min width {}; actual {})",
            "board setup constraints",
            150_000,
            100_000,
        );
        assert_eq!(s, "(board setup constraints min width 0.1500 mm; actual 0.1000 mm)");
    }

    // When the message-text strings collide, fall back to StringFromValue.
    #[test]
    fn format_msg_precise_fallback() {
        // 0.12001 vs 0.12000 mm both render "0.1200 mm" at %.4f -> fall back.
        let s = format_msg_distance("({} a {}; b {})", "r", 120_010, 120_000);
        assert!(s.contains("0.12001 mm"), "{s}");
        assert!(s.contains("0.12 mm"), "{s}");
    }
}
