//! `pads_unit_converter.cpp` / `.h` (`common/io/pads/`).
//!
//! Converts PADS file-format units (MILS / METRIC / INCHES, plus the internal
//! BASIC database units) to KiCad internal units (nanometers).

/// `PADS_UNIT_TYPE` (`pads_unit_converter.h:31`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadsUnitType {
    /// Thousandths of an inch (1 mil = 0.001 inch).
    Mils,
    /// Millimeters.
    Metric,
    /// Inches.
    Inches,
}

/// `PADS_UNIT_CONVERTER` (`pads_unit_converter.h:46`).
#[derive(Debug, Clone)]
pub struct PadsUnitConverter {
    unit_type: PadsUnitType,
    scale_factor: f64,
    basic_units_mode: bool,
    basic_units_scale: f64,
    unit_override_stack: Vec<PadsUnitType>,
}

impl PadsUnitConverter {
    // Conversion constants (`pads_unit_converter.h:184`).
    pub const MILS_TO_NM: f64 = 25400.0;
    pub const MM_TO_NM: f64 = 1_000_000.0;
    pub const INCHES_TO_NM: f64 = 25_400_000.0;
    pub const BASIC_TO_NM: f64 = Self::MILS_TO_NM / 38100.0;

    /// `PADS_UNIT_CONVERTER::PADS_UNIT_CONVERTER` (`pads_unit_converter.cpp:24`).
    pub fn new() -> Self {
        PadsUnitConverter {
            unit_type: PadsUnitType::Mils,
            scale_factor: Self::MILS_TO_NM,
            basic_units_mode: false,
            basic_units_scale: Self::BASIC_TO_NM,
            unit_override_stack: Vec::new(),
        }
    }

    pub fn set_base_units(&mut self, unit_type: PadsUnitType) {
        self.unit_type = unit_type;
        self.update_scale_factor();
    }

    pub fn unit_type(&self) -> PadsUnitType {
        self.unit_type
    }

    pub fn set_basic_units_mode(&mut self, enabled: bool) {
        self.basic_units_mode = enabled;
        self.update_scale_factor();
    }

    pub fn is_basic_units_mode(&self) -> bool {
        self.basic_units_mode
    }

    pub fn set_basic_units_scale(&mut self, scale: f64) {
        self.basic_units_scale = scale;

        if self.basic_units_mode {
            self.update_scale_factor();
        }
    }

    pub fn basic_units_scale(&self) -> f64 {
        self.basic_units_scale
    }

    /// `ParseFileHeader` (`pads_unit_converter.cpp:56`). Note the precedence:
    /// BASIC is checked first, so a "BASIC" substring wins over a unit name.
    pub fn parse_file_header(&mut self, header: &str) -> bool {
        if header.contains("BASIC") || header.contains("basic") {
            self.set_basic_units_mode(true);
            return true;
        }

        if header.contains("MILS") || header.contains("mils") {
            self.set_basic_units_mode(false);
            self.set_base_units(PadsUnitType::Mils);
            return true;
        }

        if header.contains("METRIC") || header.contains("metric") {
            self.set_basic_units_mode(false);
            self.set_base_units(PadsUnitType::Metric);
            return true;
        }

        if header.contains("INCHES") || header.contains("inches") {
            self.set_basic_units_mode(false);
            self.set_base_units(PadsUnitType::Inches);
            return true;
        }

        false
    }

    /// `ParseUnitCode` (`pads_unit_converter.cpp:95`).
    pub fn parse_unit_code(unit_code: &str) -> Option<PadsUnitType> {
        if unit_code.is_empty() {
            return None;
        }

        match unit_code {
            "M" | "m" | "D" | "d" | "MILS" | "mils" | "MIL" | "mil" => Some(PadsUnitType::Mils),
            "MM" | "mm" | "METRIC" | "metric" => Some(PadsUnitType::Metric),
            "I" | "i" | "INCHES" | "inches" | "INCH" | "inch" => Some(PadsUnitType::Inches),
            // "N"/"n" mean "no override"; everything else is invalid -> None.
            _ => None,
        }
    }

    /// `PushUnitOverride` (`pads_unit_converter.cpp:129`).
    pub fn push_unit_override(&mut self, unit_code: &str) -> bool {
        match Self::parse_unit_code(unit_code) {
            Some(t) => {
                self.unit_override_stack.push(t);
                self.update_scale_factor();
                true
            }
            None => false,
        }
    }

    /// `PopUnitOverride` (`pads_unit_converter.cpp:142`).
    pub fn pop_unit_override(&mut self) {
        if self.unit_override_stack.pop().is_some() {
            self.update_scale_factor();
        }
    }

    pub fn has_unit_override(&self) -> bool {
        !self.unit_override_stack.is_empty()
    }

    pub fn override_depth(&self) -> usize {
        self.unit_override_stack.len()
    }

    /// `updateScaleFactor` (`pads_unit_converter.cpp:152`).
    fn update_scale_factor(&mut self) {
        if self.basic_units_mode {
            self.scale_factor = self.basic_units_scale;
            return;
        }

        let effective = self
            .unit_override_stack
            .last()
            .copied()
            .unwrap_or(self.unit_type);

        self.scale_factor = match effective {
            PadsUnitType::Mils => Self::MILS_TO_NM,
            PadsUnitType::Metric => Self::MM_TO_NM,
            PadsUnitType::Inches => Self::INCHES_TO_NM,
        };
    }

    /// `ToNanometers` (`pads_unit_converter.cpp:182`).
    pub fn to_nanometers(&self, value: f64) -> i64 {
        (value * self.scale_factor).round() as i64
    }

    /// `ToNanometersSize` (`pads_unit_converter.cpp:188`).
    pub fn to_nanometers_size(&self, value: f64) -> i64 {
        (value * self.scale_factor).round() as i64
    }
}

impl Default for PadsUnitConverter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ported from qa/tests/common/io/pads/test_pads_unit_converter.cpp.

    #[test]
    fn defaults_to_mils() {
        let c = PadsUnitConverter::new();
        assert_eq!(c.unit_type(), PadsUnitType::Mils);
    }

    #[test]
    fn mils_conversion() {
        let mut c = PadsUnitConverter::new();
        c.set_base_units(PadsUnitType::Mils);
        assert_eq!(c.to_nanometers(1000.0), 25_400_000);
        assert_eq!(c.to_nanometers(1.0), 25400);
        assert_eq!(c.to_nanometers(100.0), 2_540_000);
        assert_eq!(c.to_nanometers_size(1000.0), 25_400_000);
    }

    #[test]
    fn metric_conversion() {
        let mut c = PadsUnitConverter::new();
        c.set_base_units(PadsUnitType::Metric);
        assert_eq!(c.to_nanometers(1.0), 1_000_000);
        assert_eq!(c.to_nanometers(25.4), 25_400_000);
        assert_eq!(c.to_nanometers(0.1), 100_000);
        assert_eq!(c.to_nanometers_size(1.0), 1_000_000);
    }

    #[test]
    fn inches_conversion() {
        let mut c = PadsUnitConverter::new();
        c.set_base_units(PadsUnitType::Inches);
        assert_eq!(c.to_nanometers(1.0), 25_400_000);
        assert_eq!(c.to_nanometers(0.001), 25400);
        assert_eq!(c.to_nanometers(0.1), 2_540_000);
        assert_eq!(c.to_nanometers_size(1.0), 25_400_000);
    }

    #[test]
    fn unit_type_getter() {
        let mut c = PadsUnitConverter::new();
        c.set_base_units(PadsUnitType::Mils);
        assert_eq!(c.unit_type(), PadsUnitType::Mils);
        c.set_base_units(PadsUnitType::Metric);
        assert_eq!(c.unit_type(), PadsUnitType::Metric);
        c.set_base_units(PadsUnitType::Inches);
        assert_eq!(c.unit_type(), PadsUnitType::Inches);
    }

    #[test]
    fn zero_conversion() {
        let mut c = PadsUnitConverter::new();
        for t in [PadsUnitType::Mils, PadsUnitType::Metric, PadsUnitType::Inches] {
            c.set_base_units(t);
            assert_eq!(c.to_nanometers(0.0), 0);
        }
    }

    #[test]
    fn negative_conversion() {
        let mut c = PadsUnitConverter::new();
        c.set_base_units(PadsUnitType::Mils);
        assert_eq!(c.to_nanometers(-1000.0), -25_400_000);
        assert_eq!(c.to_nanometers_size(-100.0), -2_540_000);
    }

    #[test]
    fn constants_are_correct() {
        assert_eq!(PadsUnitConverter::MILS_TO_NM, 25400.0);
        assert_eq!(PadsUnitConverter::MM_TO_NM, 1_000_000.0);
        assert_eq!(PadsUnitConverter::INCHES_TO_NM, 25_400_000.0);
        assert!((PadsUnitConverter::BASIC_TO_NM - PadsUnitConverter::MILS_TO_NM / 38100.0).abs() < 1e-10);
        assert_eq!(
            1000.0 * PadsUnitConverter::MILS_TO_NM,
            1.0 * PadsUnitConverter::INCHES_TO_NM
        );
        assert_eq!(
            25.4 * PadsUnitConverter::MM_TO_NM,
            1.0 * PadsUnitConverter::INCHES_TO_NM
        );
        assert!(
            (38100.0 * PadsUnitConverter::BASIC_TO_NM - PadsUnitConverter::MILS_TO_NM).abs() < 1e-3
        );
    }

    #[test]
    fn basic_units_mode() {
        let mut c = PadsUnitConverter::new();
        assert!(!c.is_basic_units_mode());
        c.set_basic_units_mode(true);
        assert!(c.is_basic_units_mode());
        assert_eq!(c.to_nanometers(38100.0), 25400);
        assert_eq!(c.to_nanometers(1.0), 1);
        assert_eq!(c.to_nanometers(3.0), 2);
        c.set_basic_units_mode(false);
        assert!(!c.is_basic_units_mode());
        assert_eq!(c.to_nanometers(1.0), 25400);
    }

    #[test]
    fn basic_units_custom_scale() {
        let mut c = PadsUnitConverter::new();
        c.set_basic_units_mode(true);
        assert_eq!(c.basic_units_scale(), PadsUnitConverter::BASIC_TO_NM);
        c.set_basic_units_scale(5.0);
        assert_eq!(c.basic_units_scale(), 5.0);
        assert_eq!(c.to_nanometers(1000.0), 5000);
    }

    #[test]
    fn parse_file_header_basic() {
        let mut c = PadsUnitConverter::new();
        assert!(c.parse_file_header("!PADS-POWERPCB-V9.0-BASIC!"));
        assert!(c.is_basic_units_mode());
        c.set_basic_units_mode(false);
        assert!(c.parse_file_header("!PADS-POWERPCB-V9.0-basic!"));
        assert!(c.is_basic_units_mode());
    }

    #[test]
    fn parse_file_header_units() {
        let mut c = PadsUnitConverter::new();
        assert!(c.parse_file_header("!PADS-POWERPCB-V9.5-MILS!"));
        assert!(!c.is_basic_units_mode());
        assert_eq!(c.unit_type(), PadsUnitType::Mils);

        let mut c = PadsUnitConverter::new();
        assert!(c.parse_file_header("!PADS-POWERPCB-V9.5-METRIC!"));
        assert_eq!(c.unit_type(), PadsUnitType::Metric);

        let mut c = PadsUnitConverter::new();
        assert!(c.parse_file_header("!PADS-POWERPCB-V9.5-INCHES!"));
        assert_eq!(c.unit_type(), PadsUnitType::Inches);

        let mut c = PadsUnitConverter::new();
        assert!(!c.parse_file_header("!UNKNOWN-FORMAT!"));
    }

    #[test]
    fn basic_mode_overrides_base_units() {
        let mut c = PadsUnitConverter::new();
        c.set_base_units(PadsUnitType::Metric);
        assert_eq!(c.to_nanometers(1.0), 1_000_000);
        c.set_basic_units_mode(true);
        assert_eq!(c.to_nanometers(1.0), 1);
        c.set_basic_units_mode(false);
        assert_eq!(c.to_nanometers(1.0), 1_000_000);
    }

    #[test]
    fn parse_unit_code_mils() {
        assert_eq!(PadsUnitConverter::parse_unit_code("M"), Some(PadsUnitType::Mils));
        assert_eq!(PadsUnitConverter::parse_unit_code("m"), Some(PadsUnitType::Mils));
        assert_eq!(PadsUnitConverter::parse_unit_code("D"), Some(PadsUnitType::Mils));
        assert_eq!(PadsUnitConverter::parse_unit_code("MILS"), Some(PadsUnitType::Mils));
    }

    #[test]
    fn parse_unit_code_metric() {
        assert_eq!(PadsUnitConverter::parse_unit_code("MM"), Some(PadsUnitType::Metric));
        assert_eq!(PadsUnitConverter::parse_unit_code("mm"), Some(PadsUnitType::Metric));
        assert_eq!(PadsUnitConverter::parse_unit_code("METRIC"), Some(PadsUnitType::Metric));
    }

    #[test]
    fn parse_unit_code_inches() {
        assert_eq!(PadsUnitConverter::parse_unit_code("I"), Some(PadsUnitType::Inches));
        assert_eq!(PadsUnitConverter::parse_unit_code("i"), Some(PadsUnitType::Inches));
        assert_eq!(PadsUnitConverter::parse_unit_code("INCHES"), Some(PadsUnitType::Inches));
    }

    #[test]
    fn parse_unit_code_no_override() {
        assert_eq!(PadsUnitConverter::parse_unit_code("N"), None);
        assert_eq!(PadsUnitConverter::parse_unit_code(""), None);
        assert_eq!(PadsUnitConverter::parse_unit_code("X"), None);
        assert_eq!(PadsUnitConverter::parse_unit_code("UNKNOWN"), None);
    }

    #[test]
    fn push_pop_unit_override() {
        let mut c = PadsUnitConverter::new();
        c.set_base_units(PadsUnitType::Mils);
        assert!(!c.has_unit_override());
        assert_eq!(c.override_depth(), 0);
        assert_eq!(c.to_nanometers(1.0), 25400);

        assert!(c.push_unit_override("MM"));
        assert!(c.has_unit_override());
        assert_eq!(c.override_depth(), 1);
        assert_eq!(c.to_nanometers(1.0), 1_000_000);

        assert!(c.push_unit_override("I"));
        assert_eq!(c.override_depth(), 2);
        assert_eq!(c.to_nanometers(1.0), 25_400_000);

        c.pop_unit_override();
        assert_eq!(c.override_depth(), 1);
        assert_eq!(c.to_nanometers(1.0), 1_000_000);

        c.pop_unit_override();
        assert!(!c.has_unit_override());
        assert_eq!(c.override_depth(), 0);
        assert_eq!(c.to_nanometers(1.0), 25400);
    }

    #[test]
    fn push_invalid_unit_code() {
        let mut c = PadsUnitConverter::new();
        assert!(!c.push_unit_override("X"));
        assert!(!c.has_unit_override());
        assert!(!c.push_unit_override("N"));
        assert!(!c.has_unit_override());
        assert!(!c.push_unit_override(""));
        assert!(!c.has_unit_override());
    }

    #[test]
    fn pop_empty_stack() {
        let mut c = PadsUnitConverter::new();
        assert!(!c.has_unit_override());
        c.pop_unit_override();
        assert!(!c.has_unit_override());
        assert_eq!(c.to_nanometers(1.0), 25400);
    }

    #[test]
    fn override_does_not_affect_basic_mode() {
        let mut c = PadsUnitConverter::new();
        c.set_basic_units_mode(true);
        assert_eq!(c.to_nanometers(38100.0), 25400);
        assert!(c.push_unit_override("MM"));
        assert!(c.has_unit_override());
        assert_eq!(c.to_nanometers(38100.0), 25400);
        c.set_basic_units_mode(false);
        assert_eq!(c.to_nanometers(1.0), 1_000_000);
        c.pop_unit_override();
        assert_eq!(c.to_nanometers(1.0), 25400);
    }
}
