//! `EDA_UNIT_UTILS::FormatInternalUnits` (`common/eda_units.cpp:194`) — the
//! number formatting used by every s-expression writer for coordinates and
//! distances.
//!
//! The `%.10g`-style helper is a copy of `kicad-plot/src/format.rs::fmt_g_prec`
//! (printf semantics) because kicad-eda must not depend on kicad-plot.

use kicad_core::base_units::EdaIuScale;
use kicad_core::eda_units::{get_scale_for_internal_unit_type, EdaDataType};

/// printf `%.<prec>g` (= fmt `{:.<prec>g}`): copy of
/// `kicad-plot/src/format.rs` `fmt_g_prec`.
fn fmt_g_prec(v: f64, prec: usize) -> String {
    let p = prec.max(1);

    if v == 0.0 {
        return if v.is_sign_negative() { "-0".to_owned() } else { "0".to_owned() };
    }

    if v.is_nan() {
        return "nan".to_owned();
    }

    if v.is_infinite() {
        return if v < 0.0 { "-inf".to_owned() } else { "inf".to_owned() };
    }

    // Determine the decimal exponent after rounding to `p` significant digits.
    let sci = format!("{:.*e}", p - 1, v);
    let (mantissa, exp_str) = sci.split_once('e').unwrap_or((sci.as_str(), "0"));
    let x: i32 = exp_str.parse().unwrap_or(0);

    if x < -4 || x >= p as i32 {
        let mut m = mantissa.to_owned();

        if m.contains('.') {
            while m.ends_with('0') {
                m.pop();
            }

            if m.ends_with('.') {
                m.pop();
            }
        }

        format!("{}e{}{:02}", m, if x < 0 { '-' } else { '+' }, x.abs())
    } else {
        let decimals = (p as i32 - 1 - x).max(0) as usize;
        let mut s = format!("{:.*}", decimals, v);

        if s.contains('.') {
            while s.ends_with('0') {
                s.pop();
            }

            if s.ends_with('.') {
                s.pop();
            }
        }

        s
    }
}

/// `EDA_UNIT_UTILS::FormatInternalUnits( aIuScale, aValue, aDataType )`
/// (`common/eda_units.cpp:194`).
pub fn format_internal_units_typed(
    iu_scale: &EdaIuScale,
    value: i32,
    data_type: EdaDataType,
) -> String {
    let eng_units = value as f64 / get_scale_for_internal_unit_type(iu_scale, data_type);

    if eng_units != 0.0 && eng_units.abs() <= 0.0001 {
        // fmt::format( "{:.10f}" ) then strip trailing zeros / bare point.
        let mut buf = format!("{eng_units:.10}");

        while buf.ends_with('0') {
            buf.pop();
        }

        if buf.ends_with('.') {
            buf.pop();
        }

        buf
    } else {
        // fmt::format( "{:.10g}" )
        fmt_g_prec(eng_units, 10)
    }
}

/// `EDA_UNIT_UTILS::FormatInternalUnits( aIuScale, aValue )` with the default
/// `EDA_DATA_TYPE::DISTANCE`.
pub fn format_internal_units(iu_scale: &EdaIuScale, value: i32) -> String {
    format_internal_units_typed(iu_scale, value, EdaDataType::Distance)
}

/// `EDA_UNIT_UTILS::FormatAngle( const EDA_ANGLE& )`
/// (`common/eda_units.cpp:186`): `fmt::format( "{:.10g}", AsDegrees() )`.
pub fn format_angle(angle: kicad_math::eda_angle::EdaAngle) -> String {
    fmt_g_prec(angle.as_degrees(), 10)
}

/// Plain printf `%.10g` / fmt `{:.10g}` (used by e.g. the `(generated ...)`
/// writer for numeric properties, `pcb_io_kicad_sexpr.cpp:2693`).
pub fn format_g10(value: f64) -> String {
    fmt_g_prec(value, 10)
}

/// Plain printf `%g` / fmt `{:g}` with explicit precision (the default
/// printf precision is 6, e.g. the reference-image `(scale {:g})` token).
pub fn format_g(value: f64, precision: usize) -> String {
    fmt_g_prec(value, precision)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_core::base_units::{PCB_IU_SCALE, SCH_IU_SCALE};

    /// Values checked against C++ `EDA_UNIT_UTILS::FormatInternalUnits` with
    /// pcbnew scale (1e6 IU/mm): integers print bare, fractions trimmed.
    #[test]
    fn pcb_scale() {
        assert_eq!(format_internal_units(&PCB_IU_SCALE, 0), "0");
        assert_eq!(format_internal_units(&PCB_IU_SCALE, 1_000_000), "1");
        assert_eq!(format_internal_units(&PCB_IU_SCALE, 1_270_000), "1.27");
        assert_eq!(format_internal_units(&PCB_IU_SCALE, -1_270_000), "-1.27");
        assert_eq!(format_internal_units(&PCB_IU_SCALE, 152_400_000), "152.4");
        // 0.0001 mm boundary goes through the {:.10f} branch
        assert_eq!(format_internal_units(&PCB_IU_SCALE, 100), "0.0001");
        assert_eq!(format_internal_units(&PCB_IU_SCALE, 1), "0.000001");
        // just above the threshold: %.10g
        assert_eq!(format_internal_units(&PCB_IU_SCALE, 101), "0.000101");
        // 10 significant digits limit
        assert_eq!(format_internal_units(&PCB_IU_SCALE, 123_456_789), "123.456789");
    }

    #[test]
    fn sch_scale() {
        assert_eq!(format_internal_units(&SCH_IU_SCALE, 12_700), "1.27");
    }

    proptest::proptest! {
        /// The formatted mm value parses back to the original IU within the
        /// 10-significant-digit precision of the format (the parser relies
        /// on this round-trip).
        #[test]
        fn prop_round_trips_through_parse(v in -2_000_000_000i32..=2_000_000_000i32) {
            let s = format_internal_units(&PCB_IU_SCALE, v);
            let parsed: f64 = s.parse().expect("formatted value must parse");
            let back = (parsed * PCB_IU_SCALE.iu_per_mm).round() as i64;
            // 10 significant digits cover all i32 inputs exactly
            proptest::prop_assert_eq!(back, v as i64, "{} -> {}", v, s);
        }
    }
}
