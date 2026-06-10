//! `PCB_DIMENSION_BASE` + `PCB_DIM_ALIGNED` / `ORTHOGONAL` / `RADIAL` /
//! `LEADER` / `CENTER` (`pcbnew/pcb_dimension.h`, `pcb_dimension.cpp`).
//!
//! Data model only; geometry updates (`updateGeometry`/`updateText`) and the
//! measurement text formatting are not ported.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_core::eda_units::EdaUnits;
use kicad_math::eda_angle::EdaAngle;
use kicad_math::vector2d::Vector2I;

use crate::layer_ids::PcbLayerId;
use crate::pcb_text::PcbText;

/// `DIM_UNITS_FORMAT` (`pcb_dimension.h:37`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum DimUnitsFormat {
    /// 1234.0
    NoSuffix = 0,
    /// 1234.0 mm
    #[default]
    BareSuffix = 1,
    /// 1234.0 (mm)
    ParenSuffix = 2,
}

/// `DIM_PRECISION` (`pcb_dimension.h:46`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum DimPrecision {
    X = 0,
    XX = 1,
    XXx = 2,
    XXxx = 3,
    #[default]
    XXxxx = 4,
    XXxxxx = 5,
    /// 0.00 / 0 / 0.0 (unit-dependent)
    VVv = 6,
    VVvv = 7,
    VVvvv = 8,
    VVvvvv = 9,
}

/// `DIM_TEXT_POSITION` (`pcb_dimension.h:61`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum DimTextPosition {
    #[default]
    Outside = 0,
    Inline = 1,
    Manual = 2,
}

/// `DIM_UNITS_MODE` (`pcb_dimension.h:71`) — units selection in the file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum DimUnitsMode {
    #[default]
    Inch = 0,
    Mils = 1,
    Mm = 2,
    Automatic = 3,
}

/// `DIM_ARROW_DIRECTION` (`pcb_dimension.h:82`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DimArrowDirection {
    /// `>-----<`
    Inward,
    /// `<----->`
    #[default]
    Outward,
}

/// `DIM_TEXT_BORDER` (`pcb_dimension.h:91`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DimTextBorder {
    #[default]
    None,
    Rectangle,
    Circle,
    Roundrect,
}

/// `PCB_DIM_ORTHOGONAL::DIR` (`pcb_dimension.h:517`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum OrthogonalDir {
    #[default]
    Horizontal,
    Vertical,
}

/// `s_arrowAngle` (`pcb_dimension.cpp:54`): 27.5°.
pub fn arrow_angle() -> EdaAngle {
    EdaAngle::from_degrees(27.5)
}

/// `PCB_DIMENSION_BASE` (`pcb_dimension.h:111`) — a `PCB_TEXT` plus the
/// dimension state shared by all dimension types.
#[derive(Debug, Clone, PartialEq)]
pub struct PcbDimensionBase {
    /// `PCB_TEXT` base (the measurement label).
    pub text: PcbText,
    /// `m_overrideTextEnabled`.
    pub override_text_enabled: bool,
    /// `m_valueString` — displayed value when overridden.
    pub value_string: String,
    /// `m_prefix`.
    pub prefix: String,
    /// `m_suffix`.
    pub suffix: String,
    /// `m_units`.
    pub units: EdaUnits,
    /// `m_autoUnits`.
    pub auto_units: bool,
    /// `m_unitsFormat`.
    pub units_format: DimUnitsFormat,
    /// `m_arrowDirection`.
    pub arrow_direction: DimArrowDirection,
    /// `m_precision`.
    pub precision: DimPrecision,
    /// `m_suppressZeroes`.
    pub suppress_zeroes: bool,
    /// `m_lineThickness`.
    pub line_thickness: i32,
    /// `m_arrowLength`.
    pub arrow_length: i32,
    /// `m_extensionOffset`.
    pub extension_offset: i32,
    /// `m_textPosition`.
    pub text_position: DimTextPosition,
    /// `m_keepTextAligned`.
    pub keep_text_aligned: bool,
    /// `m_measuredValue` (computed).
    pub measured_value: i32,
    /// `m_start`.
    pub start: Vector2I,
    /// `m_end`.
    pub end: Vector2I,
}

impl Default for PcbDimensionBase {
    /// `PCB_DIMENSION_BASE::PCB_DIMENSION_BASE` (`pcb_dimension.cpp:152`):
    /// layer Dwgs_User, INCH units, BARE_SUFFIX, OUTWARD arrows, precision
    /// X_XXXX, line 0.2 mm, arrow 50 mils, text outside & aligned.
    fn default() -> Self {
        let mut text = PcbText::new_board_text();
        text.item.layer = PcbLayerId::DwgsUser;

        PcbDimensionBase {
            text,
            override_text_enabled: false,
            value_string: String::new(),
            prefix: String::new(),
            suffix: String::new(),
            units: EdaUnits::Inch,
            auto_units: false,
            units_format: DimUnitsFormat::BareSuffix,
            arrow_direction: DimArrowDirection::Outward,
            precision: DimPrecision::XXxxx,
            suppress_zeroes: false,
            line_thickness: PCB_IU_SCALE.mm_to_iu(0.2),
            arrow_length: PCB_IU_SCALE.mils_to_iu(50),
            extension_offset: 0,
            text_position: DimTextPosition::Outside,
            keep_text_aligned: true,
            measured_value: 0,
            start: Vector2I::new(0, 0),
            end: Vector2I::new(0, 0),
        }
    }
}

/// `PCB_DIM_ALIGNED` (`pcb_dimension.h:415`).
#[derive(Debug, Clone, PartialEq)]
pub struct PcbDimAligned {
    pub dim: PcbDimensionBase,
    /// `m_crossBarStart` / `m_crossBarEnd` (computed).
    pub crossbar_start: Vector2I,
    pub crossbar_end: Vector2I,
    /// `m_height` — perpendicular distance from features to crossbar (ctor 0).
    pub height: i32,
    /// `m_extensionHeight` — length of extension lines past the crossbar.
    pub extension_height: i32,
}

impl Default for PcbDimAligned {
    /// `PCB_DIM_ALIGNED::PCB_DIM_ALIGNED` (`pcb_dimension.cpp:848`):
    /// `m_extensionHeight = arrowLength * sin(27.5°)`.
    fn default() -> Self {
        let dim = PcbDimensionBase::default();
        let extension_height =
            (dim.arrow_length as f64 * arrow_angle().as_radians().sin()) as i32;
        PcbDimAligned {
            dim,
            crossbar_start: Vector2I::new(0, 0),
            crossbar_end: Vector2I::new(0, 0),
            height: 0,
            extension_height,
        }
    }
}

/// `PCB_DIM_ORTHOGONAL` (`pcb_dimension.h:510`).
#[derive(Debug, Clone, PartialEq)]
pub struct PcbDimOrthogonal {
    pub aligned: PcbDimAligned,
    /// `m_orientation` (ctor HORIZONTAL).
    pub orientation: OrthogonalDir,
}

impl Default for PcbDimOrthogonal {
    /// `pcb_dimension.cpp:1081`.
    fn default() -> Self {
        PcbDimOrthogonal {
            aligned: PcbDimAligned::default(),
            orientation: OrthogonalDir::Horizontal,
        }
    }
}

/// `PCB_DIM_RADIAL` (`pcb_dimension.h:574`).
#[derive(Debug, Clone, PartialEq)]
pub struct PcbDimRadial {
    pub dim: PcbDimensionBase,
    /// `m_leaderLength` (ctor `arrowLength * 3`).
    pub leader_length: i32,
}

impl Default for PcbDimRadial {
    /// `pcb_dimension.cpp:1551`: NO_SUFFIX, prefix "R ", text aligned.
    fn default() -> Self {
        let dim = PcbDimensionBase {
            units_format: DimUnitsFormat::NoSuffix,
            override_text_enabled: false,
            keep_text_aligned: true,
            prefix: "R ".to_owned(),
            ..PcbDimensionBase::default()
        };
        let leader_length = dim.arrow_length * 3;
        PcbDimRadial { dim, leader_length }
    }
}

/// `PCB_DIM_LEADER` (`pcb_dimension.h:644`).
#[derive(Debug, Clone, PartialEq)]
pub struct PcbDimLeader {
    pub dim: PcbDimensionBase,
    /// `m_textBorder` (ctor NONE).
    pub text_border: DimTextBorder,
}

impl Default for PcbDimLeader {
    /// `pcb_dimension.cpp:1355`: NO_SUFFIX, override enabled with the
    /// (localized in C++) "Leader" text, not kept aligned.
    fn default() -> Self {
        PcbDimLeader {
            dim: PcbDimensionBase {
                units_format: DimUnitsFormat::NoSuffix,
                override_text_enabled: true,
                keep_text_aligned: false,
                value_string: "Leader".to_owned(),
                ..PcbDimensionBase::default()
            },
            text_border: DimTextBorder::None,
        }
    }
}

/// `PCB_DIM_CENTER` (`pcb_dimension.h:697`).
#[derive(Debug, Clone, PartialEq)]
pub struct PcbDimCenter {
    pub dim: PcbDimensionBase,
}

impl Default for PcbDimCenter {
    /// `pcb_dimension.cpp:1712`: NO_SUFFIX, override enabled.
    fn default() -> Self {
        PcbDimCenter {
            dim: PcbDimensionBase {
                units_format: DimUnitsFormat::NoSuffix,
                override_text_enabled: true,
                ..PcbDimensionBase::default()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `pcb_dimension.cpp:152` base ctor defaults.
    #[test]
    fn base_defaults_match_cpp() {
        let d = PcbDimensionBase::default();
        assert_eq!(d.text.item.layer, PcbLayerId::DwgsUser);
        assert_eq!(d.units, EdaUnits::Inch);
        assert!(!d.auto_units);
        assert_eq!(d.units_format, DimUnitsFormat::BareSuffix);
        assert_eq!(d.arrow_direction, DimArrowDirection::Outward);
        assert_eq!(d.precision, DimPrecision::XXxxx);
        assert!(!d.suppress_zeroes);
        assert_eq!(d.line_thickness, 200_000); // 0.2mm
        assert_eq!(d.arrow_length, 1_270_000); // 50 mils
        assert_eq!(d.extension_offset, 0);
        assert_eq!(d.text_position, DimTextPosition::Outside);
        assert!(d.keep_text_aligned);
        assert!(!d.override_text_enabled);
    }

    /// Concrete ctor overrides (`pcb_dimension.cpp:848/1081/1355/1551/1712`).
    #[test]
    fn concrete_defaults_match_cpp() {
        let a = PcbDimAligned::default();
        // 1270000 * sin(27.5 deg) = 586456.86... -> truncation to 586456
        assert_eq!(
            a.extension_height,
            (1_270_000.0 * (27.5f64).to_radians().sin()) as i32
        );
        assert_eq!(a.height, 0);

        let o = PcbDimOrthogonal::default();
        assert_eq!(o.orientation, OrthogonalDir::Horizontal);

        let r = PcbDimRadial::default();
        assert_eq!(r.dim.units_format, DimUnitsFormat::NoSuffix);
        assert_eq!(r.dim.prefix, "R ");
        assert_eq!(r.leader_length, 3_810_000);

        let l = PcbDimLeader::default();
        assert!(l.dim.override_text_enabled);
        assert!(!l.dim.keep_text_aligned);
        assert_eq!(l.text_border, DimTextBorder::None);

        let c = PcbDimCenter::default();
        assert!(c.dim.override_text_enabled);
        assert_eq!(c.dim.units_format, DimUnitsFormat::NoSuffix);
    }
}
