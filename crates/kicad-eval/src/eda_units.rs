//! Minimal port of the unit machinery libeval depends on.
//!
//! Sources:
//! - `include/base_units.h` (`EDA_IU_SCALE`, `pcbIUScale`)
//! - `common/eda_units.cpp` (`DoubleValueFromString`, `FromUserUnit` and the
//!   `*_TO_IU` conversion macros)

use std::f64::consts::PI;

/// Port of the `EDA_UNITS` enum (include/eda_units.h), restricted to the
/// variants reachable from the expression evaluator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EdaUnits {
    Inch,
    Mils,
    Um,
    Mm,
    Cm,
    #[default]
    Unscaled,
    Degrees,
    Percent,
    Fs,
    Ps,
    PsPerInch,
    PsPerCm,
    PsPerMm,
}

/// Port of `EDA_IU_SCALE` (include/base_units.h).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdaIuScale {
    pub iu_per_mm: f64,
    pub iu_per_mils: f64,
    /// Internal time units are attoseconds.
    pub iu_per_ps: f64,
    /// Internal delay units are attoseconds/mm.
    pub iu_per_ps_per_mm: f64,
}

impl EdaIuScale {
    pub const fn new(iu_per_mm: f64) -> Self {
        EdaIuScale {
            iu_per_mm,
            iu_per_mils: iu_per_mm * 0.0254,
            iu_per_ps: 1e6,
            iu_per_ps_per_mm: 1e6,
        }
    }
}

/// `pcbIUScale`: Pcbnew internal unit is 1 nanometer.
pub const PCB_IU_SCALE: EdaIuScale = EdaIuScale::new(1e6);

/// Port of `EDA_UNIT_UTILS::UI::FromUserUnit` (common/eda_units.cpp).
pub fn from_user_unit(scale: &EdaIuScale, units: EdaUnits, value: f64) -> f64 {
    match units {
        EdaUnits::Um => value / 1000.0 * scale.iu_per_mm,
        EdaUnits::Mm => value * scale.iu_per_mm,
        EdaUnits::Cm => value * 10.0 * scale.iu_per_mm,
        EdaUnits::Mils => value * scale.iu_per_mils,
        EdaUnits::Inch => value * scale.iu_per_mils * 1000.0,
        EdaUnits::Fs => value / 1000.0 * scale.iu_per_ps,
        EdaUnits::Ps => value * scale.iu_per_ps,
        EdaUnits::PsPerInch => value / 25.4 * scale.iu_per_ps_per_mm,
        EdaUnits::PsPerCm => value / 10.0 * scale.iu_per_ps_per_mm,
        EdaUnits::PsPerMm => value * scale.iu_per_ps_per_mm,
        EdaUnits::Degrees | EdaUnits::Unscaled | EdaUnits::Percent => value,
    }
}

/// Splits `text` (already trimmed, separators normalised to `.`) into its
/// leading numeric part and the remainder, mirroring the C++ "find the end of
/// the numeric part" scan.
fn split_numeric(text: &str) -> (String, String) {
    let buf: String = text
        .trim()
        .chars()
        .map(|c| if c == ',' { '.' } else { c })
        .collect();

    let brk = buf
        .char_indices()
        .find(|&(_, c)| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+'))
        .map(|(i, _)| i)
        .unwrap_or(buf.len());

    (buf[..brk].to_string(), buf[brk..].to_string())
}

/// Port of the unit-less `EDA_UNIT_UTILS::UI::DoubleValueFromString`
/// (common/eda_units.cpp). The locale decimal separator is fixed to `.`.
///
/// NOTE(kicad parity): mirrors `wxString::ToDouble` semantics — if the
/// numeric prefix does not parse in full, the result is 0.0.
pub fn double_value_from_string(text: &str) -> f64 {
    let (numeric, _) = split_numeric(text);
    numeric.parse::<f64>().unwrap_or(0.0)
}

/// Port of `EDA_UNIT_UTILS::UI::DoubleValueFromString( aIuScale, aUnits,
/// aTextValue )` with the default `EDA_DATA_TYPE::DISTANCE` (a single
/// `FromUserUnit` application), including the optional in-string unit
/// designator override.
pub fn double_value_from_string_units(scale: &EdaIuScale, units: EdaUnits, text: &str) -> f64 {
    let (numeric, rest) = split_numeric(text);
    let mut dtmp = numeric.parse::<f64>().unwrap_or(0.0);
    let mut units = units;

    // Check the optional unit designator (2 ch significant).
    let unit: String = rest.trim_start().chars().take(2).collect::<String>().to_lowercase();

    match units {
        EdaUnits::Um | EdaUnits::Mm | EdaUnits::Cm | EdaUnits::Mils | EdaUnits::Inch => {
            // Check for um, μm (MICRO SIGN) and µm (GREEK SMALL LETTER MU).
            if unit == "um" || unit == "\u{00B5}m" || unit == "\u{03BC}m" {
                units = EdaUnits::Um;
            } else if unit == "mm" {
                units = EdaUnits::Mm;
            } else if unit == "cm" {
                units = EdaUnits::Cm;
            } else if unit == "mi" || unit == "th" {
                units = EdaUnits::Mils;
            } else if unit == "in" || unit == "\"" {
                units = EdaUnits::Inch;
            } else if unit == "oz" {
                // 1 oz = 1.37 mils
                units = EdaUnits::Mils;
                dtmp *= 1.37;
            }
        }
        EdaUnits::Degrees => {
            if unit == "ra" {
                // Radians
                // NOTE(kicad parity): the C++ multiplies by `180.0f / M_PI`
                // (a float constant); we keep full double precision here.
                dtmp *= 180.0 / PI;
            }
        }
        EdaUnits::Fs | EdaUnits::Ps | EdaUnits::PsPerInch | EdaUnits::PsPerCm | EdaUnits::PsPerMm => {
            let time_unit: String =
                rest.trim_start().chars().take(5).collect::<String>().to_lowercase();

            // NOTE(kicad parity): the first check is an `if`, not `else if`,
            // exactly as in the C++.
            if time_unit == "fs" {
                units = EdaUnits::Fs;
            }
            if time_unit == "ps" {
                units = EdaUnits::Ps;
            } else if time_unit == "ps/in" {
                units = EdaUnits::PsPerInch;
            } else if time_unit == "ps/cm" {
                units = EdaUnits::PsPerCm;
            } else if time_unit == "ps/mm" {
                units = EdaUnits::PsPerMm;
            }
        }
        EdaUnits::Unscaled | EdaUnits::Percent => {}
    }

    from_user_unit(scale, units, dtmp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_double_from_string() {
        assert_eq!(double_value_from_string("1"), 1.0);
        assert_eq!(double_value_from_string("1.5"), 1.5);
        assert_eq!(double_value_from_string("1,5"), 1.5);
        assert_eq!(double_value_from_string("  2.25  "), 2.25);
        assert_eq!(double_value_from_string(""), 0.0);
        assert_eq!(double_value_from_string("abc"), 0.0);
        // Mirrors wxString::ToDouble failing on a malformed numeric part.
        assert_eq!(double_value_from_string("1.2.3"), 0.0);
        assert_eq!(double_value_from_string("10 mm"), 10.0);
    }

    #[test]
    fn units_conversion() {
        assert_eq!(double_value_from_string_units(&PCB_IU_SCALE, EdaUnits::Mm, "10"), 10e6);
        assert_eq!(double_value_from_string_units(&PCB_IU_SCALE, EdaUnits::Mils, "10"), 254000.0);
        assert_eq!(double_value_from_string_units(&PCB_IU_SCALE, EdaUnits::Inch, "1"), 25.4e6);
        // In-string designator overrides the requested unit.
        assert_eq!(double_value_from_string_units(&PCB_IU_SCALE, EdaUnits::Mm, "1in"), 25.4e6);
        assert_eq!(double_value_from_string_units(&PCB_IU_SCALE, EdaUnits::Degrees, "45"), 45.0);
    }
}
