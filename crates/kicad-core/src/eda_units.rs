//! Port of the non-UI parts of `include/eda_units.h` + `common/eda_units.cpp`
//! (`EDA_UNITS`, `EDA_DATA_TYPE`, and the pure unit-conversion helpers).
//!
//! Deliberately omitted: the wx-based formatting/parsing helpers
//! (`StringFromValue`, `MessageTextFromValue`, `DoubleValueFromString`,
//! `FetchUnitsFromString`, `GetText`/`GetLabel`, `FormatAngle`, ...).

use crate::base_units::EdaIuScale;
use crate::math_util::kiround;

/// Port of `enum class EDA_DATA_TYPE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EdaDataType {
    #[default]
    Distance = 0,
    Area = 1,
    Volume = 2,
    Unitless = 3,
    Time = 4,
    LengthDelay = 5,
}

/// Port of `enum class EDA_UNITS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EdaUnits {
    /// C++ `INCH` ("do not use IN: it conflicts with a Windows header").
    Inch = 0,
    Mm = 1,
    Unscaled = 2,
    Degrees = 3,
    Percent = 4,
    Mils = 5,
    Um = 6,
    Cm = 7,
    /// Femtoseconds.
    Fs = 8,
    /// Picoseconds.
    Ps = 9,
    PsPerInch = 10,
    PsPerCm = 11,
    PsPerMm = 12,
}

/// C++ `EDA_UNIT_UTILS::IsImperialUnit()`.
pub fn is_imperial_unit(unit: EdaUnits) -> bool {
    matches!(unit, EdaUnits::Inch | EdaUnits::Mils)
}

/// C++ `EDA_UNIT_UTILS::IsMetricUnit()`.
pub fn is_metric_unit(unit: EdaUnits) -> bool {
    matches!(unit, EdaUnits::Um | EdaUnits::Mm | EdaUnits::Cm)
}

/// C++ `EDA_UNIT_UTILS::Mm2mils()`: convert mm to mils.
pub fn mm_to_mils(val: f64) -> i32 {
    kiround(val * 1000.0 / 25.4)
}

/// C++ `EDA_UNIT_UTILS::Mils2mm()`: convert mils to mm.
///
/// NOTE(kicad parity): like the C++, this returns an *integer* number of
/// millimeters (KiROUND), so e.g. 1 mil -> 0 mm.
pub fn mils_to_mm(val: f64) -> i32 {
    kiround(val * 25.4 / 1000.0)
}

/// C++ `EDA_UNIT_UTILS::Mils2IU()`.
pub const fn mils_to_iu(iu_scale: &EdaIuScale, mils: i32) -> i32 {
    let x = mils as f64 * iu_scale.iu_per_mils;
    (if x < 0.0 { x - 0.5 } else { x + 0.5 }) as i32
}

/// C++ `EDA_UNIT_UTILS::GetScaleForInternalUnitType()`: the divisor used when
/// scaling internal units for file output for the given data type.
pub fn get_scale_for_internal_unit_type(iu_scale: &EdaIuScale, data_type: EdaDataType) -> f64 {
    match data_type {
        EdaDataType::Time => iu_scale.iu_per_ps,
        EdaDataType::LengthDelay => iu_scale.iu_per_ps_per_mm,
        EdaDataType::Unitless => 1.0,
        _ => iu_scale.iu_per_mm,
    }
}

/// C++ `EDA_UNIT_UTILS::UI::ToUserUnit()`: convert a value in internal units
/// to the user unit `unit`.
pub fn to_user_unit(iu_scale: &EdaIuScale, unit: EdaUnits, value: f64) -> f64 {
    match unit {
        EdaUnits::Um => value / iu_scale.iu_per_mm * 1000.0,
        EdaUnits::Mm => value / iu_scale.iu_per_mm,
        EdaUnits::Cm => value / iu_scale.iu_per_mm / 10.0,
        EdaUnits::Mils => value / iu_scale.iu_per_mils,
        EdaUnits::Inch => value / iu_scale.iu_per_mils / 1000.0,
        EdaUnits::Degrees => value,
        EdaUnits::Fs => value / iu_scale.iu_per_ps * 1000.0,
        EdaUnits::Ps => value / iu_scale.iu_per_ps,
        EdaUnits::PsPerInch => value / iu_scale.iu_per_ps_per_mm * 25.4,
        EdaUnits::PsPerCm => value / iu_scale.iu_per_ps_per_mm * 10.0,
        EdaUnits::PsPerMm => value / iu_scale.iu_per_ps_per_mm,
        _ => value,
    }
}

/// C++ `EDA_UNIT_UTILS::UI::FromUserUnit()`: convert a value in user units to
/// internal units (as a double; the caller rounds).
pub fn from_user_unit(iu_scale: &EdaIuScale, unit: EdaUnits, value: f64) -> f64 {
    match unit {
        EdaUnits::Um => (value / 1000.0) * iu_scale.iu_per_mm,
        EdaUnits::Mm => value * iu_scale.iu_per_mm,
        EdaUnits::Cm => value * 10.0 * iu_scale.iu_per_mm,
        EdaUnits::Mils => value * iu_scale.iu_per_mils,
        EdaUnits::Inch => value * iu_scale.iu_per_mils * 1000.0,
        EdaUnits::Fs => (value / 1000.0) * iu_scale.iu_per_ps,
        EdaUnits::Ps => value * iu_scale.iu_per_ps,
        EdaUnits::PsPerInch => (value / 25.4) * iu_scale.iu_per_ps_per_mm,
        EdaUnits::PsPerCm => (value / 10.0) * iu_scale.iu_per_ps_per_mm,
        EdaUnits::PsPerMm => value * iu_scale.iu_per_ps_per_mm,
        EdaUnits::Degrees | EdaUnits::Unscaled | EdaUnits::Percent => value,
    }
}

#[cfg(test)]
mod tests {
    // No pure-conversion C++ QA suite exists (test_format_units.cpp covers
    // the omitted wx formatting layer); these check the C++ switch tables.
    use super::*;
    use crate::base_units::{PCB_IU_SCALE, SCH_IU_SCALE, UNITY_SCALE};

    #[test]
    fn imperial_metric_classification() {
        assert!(is_imperial_unit(EdaUnits::Inch));
        assert!(is_imperial_unit(EdaUnits::Mils));
        assert!(!is_imperial_unit(EdaUnits::Mm));
        assert!(!is_imperial_unit(EdaUnits::Degrees));

        assert!(is_metric_unit(EdaUnits::Mm));
        assert!(is_metric_unit(EdaUnits::Um));
        assert!(is_metric_unit(EdaUnits::Cm));
        assert!(!is_metric_unit(EdaUnits::Inch));
        assert!(!is_metric_unit(EdaUnits::Percent));
    }

    #[test]
    fn mm_mils_scalar_conversions() {
        assert_eq!(mm_to_mils(25.4), 1000);
        assert_eq!(mm_to_mils(1.0), 39); // 39.37 rounds to 39
        assert_eq!(mils_to_mm(1000.0), 25);
        assert_eq!(mils_to_mm(-1000.0), -25);
        assert_eq!(mils_to_mm(1.0), 0); // integer mm result, per the C++
    }

    #[test]
    fn mils_to_iu_matches_scale_method() {
        assert_eq!(mils_to_iu(&PCB_IU_SCALE, 10), PCB_IU_SCALE.mils_to_iu(10));
        assert_eq!(mils_to_iu(&PCB_IU_SCALE, 10), 254_000);
        assert_eq!(mils_to_iu(&SCH_IU_SCALE, 50), 12_700);
        assert_eq!(mils_to_iu(&PCB_IU_SCALE, -10), -254_000);
    }

    #[test]
    fn to_user_unit_table() {
        let s = &PCB_IU_SCALE;
        assert_eq!(to_user_unit(s, EdaUnits::Mm, 1_000_000.0), 1.0);
        assert_eq!(to_user_unit(s, EdaUnits::Um, 1_000_000.0), 1000.0);
        assert_eq!(to_user_unit(s, EdaUnits::Cm, 1_000_000.0), 0.1);
        assert_eq!(to_user_unit(s, EdaUnits::Mils, 25_400.0), 1.0);
        assert_eq!(to_user_unit(s, EdaUnits::Inch, 25_400_000.0), 1.0);
        assert_eq!(to_user_unit(s, EdaUnits::Degrees, 90.0), 90.0);
        assert_eq!(to_user_unit(s, EdaUnits::Unscaled, 42.0), 42.0);
        assert_eq!(to_user_unit(s, EdaUnits::Ps, 1e6), 1.0);
        assert_eq!(to_user_unit(s, EdaUnits::Fs, 1e6), 1000.0);
        assert_eq!(to_user_unit(s, EdaUnits::PsPerMm, 1e6), 1.0);
        assert_eq!(to_user_unit(s, EdaUnits::PsPerCm, 1e6), 10.0);
        assert_eq!(to_user_unit(s, EdaUnits::PsPerInch, 1e6), 25.4);
    }

    #[test]
    fn from_user_unit_table() {
        let s = &PCB_IU_SCALE;
        assert_eq!(from_user_unit(s, EdaUnits::Mm, 1.0), 1_000_000.0);
        assert_eq!(from_user_unit(s, EdaUnits::Um, 1000.0), 1_000_000.0);
        assert_eq!(from_user_unit(s, EdaUnits::Cm, 0.1), 1_000_000.0);
        assert_eq!(from_user_unit(s, EdaUnits::Mils, 1.0), 25_400.0);
        assert_eq!(from_user_unit(s, EdaUnits::Inch, 1.0), 25_400_000.0);
        assert_eq!(from_user_unit(s, EdaUnits::Degrees, 90.0), 90.0);
        assert_eq!(from_user_unit(s, EdaUnits::Percent, 50.0), 50.0);
        assert_eq!(from_user_unit(s, EdaUnits::Ps, 1.0), 1e6);
        assert_eq!(from_user_unit(s, EdaUnits::Fs, 1000.0), 1e6);
        assert_eq!(from_user_unit(s, EdaUnits::PsPerMm, 1.0), 1e6);
        assert_eq!(from_user_unit(s, EdaUnits::PsPerCm, 10.0), 1e6);
        assert_eq!(from_user_unit(s, EdaUnits::PsPerInch, 25.4), 1e6);
    }

    #[test]
    fn user_unit_round_trip() {
        let s = &SCH_IU_SCALE;
        for unit in [EdaUnits::Mm, EdaUnits::Mils, EdaUnits::Inch, EdaUnits::Um] {
            let v = 123_456.0;
            let user = to_user_unit(s, unit, v);
            let back = from_user_unit(s, unit, user);
            assert!((back - v).abs() < 1e-6, "{unit:?}: {back} != {v}");
        }
    }

    #[test]
    fn internal_unit_type_scale() {
        let s = &PCB_IU_SCALE;
        assert_eq!(
            get_scale_for_internal_unit_type(s, EdaDataType::Distance),
            1e6
        );
        assert_eq!(get_scale_for_internal_unit_type(s, EdaDataType::Area), 1e6);
        assert_eq!(get_scale_for_internal_unit_type(s, EdaDataType::Time), 1e6);
        assert_eq!(
            get_scale_for_internal_unit_type(s, EdaDataType::LengthDelay),
            1e6
        );
        assert_eq!(
            get_scale_for_internal_unit_type(s, EdaDataType::Unitless),
            1.0
        );
        assert_eq!(
            get_scale_for_internal_unit_type(&UNITY_SCALE, EdaDataType::Distance),
            1.0
        );
    }
}
