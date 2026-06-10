//! Port of the unit-resolver classes from `pcbnew/pcbexpr_evaluator.cpp`
//! (`PCBEXPR_UNIT_RESOLVER`, `PCBEXPR_UNITLESS_RESOLVER`).
//!
//! These are the concrete [`UnitResolver`]s used by the DRC expression
//! evaluator; they are also used by this crate's tests as the "mm/mil"
//! resolver.

use crate::eda_units::{double_value_from_string_units, EdaUnits, PCB_IU_SCALE};
use crate::libeval_compiler::UnitResolver;

/// `wxAtof()` equivalent: parse the longest valid leading double, 0.0 if
/// none (strtod semantics for the plain decimal strings libeval produces).
fn wx_atof(s: &str) -> f64 {
    let t = s.trim_start();
    let mut end = 0usize;
    let bytes: Vec<char> = t.chars().collect();
    let mut i = 0usize;

    // [+-]? digits [. digits] [eE [+-]? digits]
    if i < bytes.len() && (bytes[i] == '+' || bytes[i] == '-') {
        i += 1;
    }

    let int_start = i;

    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }

    let have_int = i > int_start;

    if have_int {
        end = i;
    }

    if i < bytes.len() && bytes[i] == '.' {
        i += 1;
        let frac_start = i;

        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }

        if have_int || i > frac_start {
            end = i;
        }
    }

    if end > 0 && i < bytes.len() && (bytes[i] == 'e' || bytes[i] == 'E') {
        let mut j = i + 1;

        if j < bytes.len() && (bytes[j] == '+' || bytes[j] == '-') {
            j += 1;
        }

        let exp_start = j;

        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }

        if j > exp_start {
            end = j;
        }
    }

    bytes[..end].iter().collect::<String>().parse::<f64>().unwrap_or(0.0)
}

/// `PCBEXPR_UNIT_RESOLVER`: mil/mm/in/deg/fs/ps with the pcbnew IU scale
/// (1 IU = 1 nm, so `1mm` → 1e6).
#[derive(Debug, Default, Clone, Copy)]
pub struct PcbUnitResolver;

impl UnitResolver for PcbUnitResolver {
    fn supported_units(&self) -> Vec<String> {
        ["mil", "mm", "in", "deg", "fs", "ps"].map(str::to_string).to_vec()
    }

    fn supported_units_types(&self) -> Vec<EdaUnits> {
        vec![
            EdaUnits::Mils,
            EdaUnits::Mm,
            EdaUnits::Inch,
            EdaUnits::Degrees,
            EdaUnits::Fs,
            EdaUnits::Ps,
        ]
    }

    fn supported_units_message(&self) -> String {
        "must be mm, in, mil, deg, fs, or ps".to_string()
    }

    fn convert(&self, text: &str, unit_id: usize) -> f64 {
        match unit_id {
            0 => double_value_from_string_units(&PCB_IU_SCALE, EdaUnits::Mils, text),
            1 => double_value_from_string_units(&PCB_IU_SCALE, EdaUnits::Mm, text),
            2 => double_value_from_string_units(&PCB_IU_SCALE, EdaUnits::Inch, text),
            3 => wx_atof(text),
            4 => double_value_from_string_units(&PCB_IU_SCALE, EdaUnits::Fs, text),
            5 => double_value_from_string_units(&PCB_IU_SCALE, EdaUnits::Ps, text),
            _ => wx_atof(text),
        }
    }
}

/// `PCBEXPR_UNITLESS_RESOLVER`: no unit suffixes accepted, plain `wxAtof`
/// conversion.
///
/// NOTE(kicad parity): in the C++ this class inherits
/// `GetSupportedUnitsMessage()` from `PCBEXPR_UNIT_RESOLVER`, so its message
/// is the same (non-empty) string; ported as-is.
#[derive(Debug, Default, Clone, Copy)]
pub struct PcbUnitlessResolver;

impl UnitResolver for PcbUnitlessResolver {
    fn supported_units_message(&self) -> String {
        PcbUnitResolver.supported_units_message()
    }

    fn convert(&self, text: &str, _unit_id: usize) -> f64 {
        wx_atof(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atof_prefix() {
        assert_eq!(wx_atof("10"), 10.0);
        assert_eq!(wx_atof("1.5"), 1.5);
        assert_eq!(wx_atof("-2.5e2"), -250.0);
        assert_eq!(wx_atof("3abc"), 3.0);
        assert_eq!(wx_atof("abc"), 0.0);
        assert_eq!(wx_atof(""), 0.0);
        assert_eq!(wx_atof(".5"), 0.5);
        assert_eq!(wx_atof("1."), 1.0);
        assert_eq!(wx_atof("1e"), 1.0);
    }

    #[test]
    fn pcb_units() {
        let r = PcbUnitResolver;
        assert_eq!(r.convert("10", 1), 10e6); // mm
        assert_eq!(r.convert("10", 0), 254000.0); // mil
        assert_eq!(r.convert("1", 2), 25.4e6); // in
        assert_eq!(r.convert("45", 3), 45.0); // deg
    }
}
