//! `ZONE_SETTINGS` and the zone enums (`pcbnew/zone_settings.h`,
//! `zone_settings.cpp`, `pcbnew/teardrop/teardrop_types.h`).

use std::collections::BTreeMap;

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_math::eda_angle::{EdaAngle, ANGLE_0};
use kicad_math::vector2d::Vector2I;

use crate::layer_ids::PcbLayerId;
use crate::lset::Lset;
use crate::zones::ZoneConnection;

/// `ZONE_THERMAL_RELIEF_GAP_MM` (`zones.h:32`).
pub const ZONE_THERMAL_RELIEF_GAP_MM: f64 = 0.5;
/// `ZONE_THERMAL_RELIEF_COPPER_WIDTH_MM` (`zones.h:33`).
pub const ZONE_THERMAL_RELIEF_COPPER_WIDTH_MM: f64 = 0.5;
/// `ZONE_THICKNESS_MM` (`zones.h:34`).
pub const ZONE_THICKNESS_MM: f64 = 0.25;
/// `ZONE_CLEARANCE_MM` (`zones.h:36`).
pub const ZONE_CLEARANCE_MM: f64 = 0.5;
/// `ZONE_BORDER_HATCH_DIST_MM` (`zones.h:38`).
pub const ZONE_BORDER_HATCH_DIST_MM: f64 = 0.5;

/// `ZONE_FILL_MODE` (`zone_settings.h:44`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum ZoneFillMode {
    #[default]
    Polygons = 0,
    HatchPattern = 1,
    CopperThieving = 2,
}

/// `THIEVING_PATTERN` (`zone_settings.h:52`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum ThievingPattern {
    #[default]
    Dots = 0,
    Squares = 1,
    Hatch = 2,
}

/// `ZONE_LAYER_PROPERTIES` (`zone_settings.h:59`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ZoneLayerProperties {
    pub hatching_offset: Option<Vector2I>,
}

/// `THIEVING_SETTINGS` (`zone_settings.h:74`).
#[derive(Debug, Clone, PartialEq)]
pub struct ThievingSettings {
    pub pattern: ThievingPattern,
    /// Diameter (dots) or side length (squares).
    pub element_size: i32,
    /// Edge-to-edge spacing between adjacent stamps.
    pub gap: i32,
    /// Line width for crosshatch only.
    pub line_width: i32,
    /// Offset alternating rows by half the stride.
    pub stagger: bool,
    pub orientation: EdaAngle,
}

impl Default for ThievingSettings {
    /// In-class defaults (`zone_settings.h:74`): all zeros, DOTS pattern.
    /// (`ZONE_SETTINGS`' ctor then sets its own defaults — see
    /// [`ZoneSettings::default`].)
    fn default() -> Self {
        ThievingSettings {
            pattern: ThievingPattern::Dots,
            element_size: 0,
            gap: 0,
            line_width: 0,
            stagger: false,
            orientation: ANGLE_0,
        }
    }
}

/// `ZONE_BORDER_DISPLAY_STYLE` (`zone_settings.h:97`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum ZoneBorderDisplayStyle {
    NoHatch = 0,
    DiagonalFull = 1,
    #[default]
    DiagonalEdge = 2,
    /// Disable outline drawing for very special cases.
    InvisibleBorder = 3,
}

/// `ISLAND_REMOVAL_MODE` (`zone_settings.h:106`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum IslandRemovalMode {
    #[default]
    Always = 0,
    Never = 1,
    Area = 2,
}

/// `PLACEMENT_SOURCE_T` (`zone_settings.h:113`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum PlacementSourceT {
    #[default]
    Sheetname = 0,
    ComponentClass = 1,
    GroupPlacement = 2,
    DesignBlock = 3,
}

/// `TEARDROP_TYPE` (`teardrop/teardrop_types.h:31`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum TeardropType {
    /// Not a teardrop: just a standard zone.
    #[default]
    TdNone = 0,
    TdUnspecified = 1,
    /// A teardrop on a via or pad.
    TdViapad = 2,
    /// A teardrop on a track end.
    TdTrackend = 3,
}

/// `ZONE_SETTINGS` smoothing constants (`zone_settings.h:131`).
pub const SMOOTHING_UNDEFINED: i32 = -1;
pub const SMOOTHING_NONE: i32 = 0;
pub const SMOOTHING_CHAMFER: i32 = 1;
pub const SMOOTHING_FILLET: i32 = 2;

/// `ZONE_SETTINGS` (`zone_settings.h:126`).
#[derive(Debug, Clone, PartialEq)]
pub struct ZoneSettings {
    /// `m_ZonePriority`.
    pub zone_priority: u32,
    /// `m_FillMode`.
    pub fill_mode: ZoneFillMode,
    /// `m_ZoneClearance`.
    pub zone_clearance: i32,
    /// `m_ZoneMinThickness`.
    pub zone_min_thickness: i32,
    /// `m_HatchThickness`.
    pub hatch_thickness: i32,
    /// `m_HatchGap`.
    pub hatch_gap: i32,
    /// `m_HatchOrientation`.
    pub hatch_orientation: EdaAngle,
    /// `m_HatchSmoothingLevel`: 0 = none, 1 = fillet, >= 2 = arc.
    pub hatch_smoothing_level: i32,
    /// `m_HatchSmoothingValue` — chamfer/fillet size as ratio of hole size.
    pub hatch_smoothing_value: f64,
    /// `m_HatchHoleMinArea`.
    pub hatch_hole_min_area: f64,
    /// `m_HatchBorderAlgorithm`: 0 = use min zone thickness, 1 = hatch width.
    pub hatch_border_algorithm: i32,
    /// `m_ThievingSettings`.
    pub thieving_settings: ThievingSettings,
    /// `m_Netcode`.
    pub netcode: i32,
    /// `m_Name`.
    pub name: String,
    /// `m_Layers`.
    pub layers: Lset,
    /// `m_ZoneBorderDisplayStyle`.
    pub zone_border_display_style: ZoneBorderDisplayStyle,
    /// `m_BorderHatchPitch`.
    pub border_hatch_pitch: i32,
    /// `m_ThermalReliefGap`.
    pub thermal_relief_gap: i32,
    /// `m_ThermalReliefSpokeWidth`.
    pub thermal_relief_spoke_width: i32,
    /// `m_Locked`.
    pub locked: bool,
    /// `m_TeardropType`.
    pub teardrop_type: TeardropType,
    /// `m_LayerProperties`.
    pub layer_properties: BTreeMap<PcbLayerId, ZoneLayerProperties>,
    /// `m_cornerSmoothingType`.
    pub corner_smoothing_type: i32,
    /// `m_cornerRadius`.
    pub corner_radius: u32,
    /// `m_padConnection`.
    pub pad_connection: ZoneConnection,
    /// `m_isRuleArea`.
    pub is_rule_area: bool,
    /// `m_placementAreaEnabled`.
    pub placement_area_enabled: bool,
    /// `m_placementAreaSourceType`.
    pub placement_area_source_type: PlacementSourceT,
    /// `m_placementAreaSource`.
    pub placement_area_source: String,
    /// `m_keepoutDoNotAllowZoneFills`.
    pub do_not_allow_zone_fills: bool,
    /// `m_keepoutDoNotAllowVias`.
    pub do_not_allow_vias: bool,
    /// `m_keepoutDoNotAllowTracks`.
    pub do_not_allow_tracks: bool,
    /// `m_keepoutDoNotAllowPads`.
    pub do_not_allow_pads: bool,
    /// `m_keepoutDoNotAllowFootprints`.
    pub do_not_allow_footprints: bool,
    /// `m_removeIslands`.
    pub island_removal_mode: IslandRemovalMode,
    /// `m_minIslandArea`.
    pub min_island_area: i64,
}

impl Default for ZoneSettings {
    /// `ZONE_SETTINGS::ZONE_SETTINGS` (`zone_settings.cpp:43`).
    fn default() -> Self {
        let zone_min_thickness = PCB_IU_SCALE.mm_to_iu(ZONE_THICKNESS_MM);

        ZoneSettings {
            zone_priority: 0,
            fill_mode: ZoneFillMode::Polygons,
            zone_clearance: PCB_IU_SCALE.mm_to_iu(ZONE_CLEARANCE_MM),
            zone_min_thickness,
            hatch_thickness: std::cmp::max(zone_min_thickness * 4, PCB_IU_SCALE.mm_to_iu(1.0)),
            hatch_gap: std::cmp::max(zone_min_thickness * 6, PCB_IU_SCALE.mm_to_iu(1.5)),
            hatch_orientation: ANGLE_0,
            hatch_smoothing_level: 0,
            hatch_smoothing_value: 0.1,
            hatch_hole_min_area: 0.15,
            hatch_border_algorithm: 1,
            thieving_settings: ThievingSettings {
                pattern: ThievingPattern::Dots,
                element_size: PCB_IU_SCALE.mm_to_iu(0.5),
                gap: PCB_IU_SCALE.mm_to_iu(1.0),
                line_width: std::cmp::max(zone_min_thickness, PCB_IU_SCALE.mm_to_iu(0.3)),
                stagger: false,
                orientation: ANGLE_0,
            },
            netcode: 0,
            name: String::new(),
            layers: Lset::from_layers(&[PcbLayerId::FCu]),
            zone_border_display_style: ZoneBorderDisplayStyle::DiagonalEdge,
            border_hatch_pitch: PCB_IU_SCALE.mm_to_iu(ZONE_BORDER_HATCH_DIST_MM),
            thermal_relief_gap: PCB_IU_SCALE.mm_to_iu(ZONE_THERMAL_RELIEF_GAP_MM),
            thermal_relief_spoke_width: PCB_IU_SCALE.mm_to_iu(ZONE_THERMAL_RELIEF_COPPER_WIDTH_MM),
            locked: false,
            teardrop_type: TeardropType::TdNone,
            layer_properties: BTreeMap::new(),
            corner_smoothing_type: SMOOTHING_NONE,
            corner_radius: 0,
            pad_connection: ZoneConnection::Thermal,
            is_rule_area: false,
            placement_area_enabled: false,
            placement_area_source_type: PlacementSourceT::Sheetname,
            placement_area_source: String::new(),
            do_not_allow_zone_fills: false,
            do_not_allow_vias: true,
            do_not_allow_tracks: true,
            do_not_allow_pads: true,
            do_not_allow_footprints: false,
            island_removal_mode: IslandRemovalMode::Always,
            // 10 * IU_PER_MM^2 = 10 mm² in IU²
            min_island_area: (10.0 * PCB_IU_SCALE.iu_per_mm * PCB_IU_SCALE.iu_per_mm) as i64,
        }
    }
}

impl ZoneSettings {
    /// `HasKeepoutParametersSet` (`zone_settings.h:265`).
    pub fn has_keepout_parameters_set(&self) -> bool {
        self.do_not_allow_tracks
            || self.do_not_allow_vias
            || self.do_not_allow_pads
            || self.do_not_allow_footprints
            || self.do_not_allow_zone_fills
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `zone_settings.cpp:43` ctor defaults.
    #[test]
    fn defaults_match_cpp() {
        let s = ZoneSettings::default();
        assert_eq!(s.zone_priority, 0);
        assert_eq!(s.fill_mode, ZoneFillMode::Polygons);
        assert_eq!(s.zone_clearance, 500_000); // 0.5mm
        assert_eq!(s.zone_min_thickness, 250_000); // 0.25mm
        assert_eq!(s.hatch_thickness, 1_000_000); // max(0.25*4, 1.0)mm
        assert_eq!(s.hatch_gap, 1_500_000); // max(0.25*6, 1.5)mm
        assert_eq!(s.hatch_smoothing_level, 0);
        assert_eq!(s.hatch_smoothing_value, 0.1);
        assert_eq!(s.hatch_hole_min_area, 0.15);
        assert_eq!(s.hatch_border_algorithm, 1);
        assert_eq!(s.thieving_settings.element_size, 500_000);
        assert_eq!(s.thieving_settings.gap, 1_000_000);
        assert_eq!(s.thieving_settings.line_width, 300_000);
        assert_eq!(s.netcode, 0);
        assert!(s.layers.test(PcbLayerId::FCu) && s.layers.count() == 1);
        assert_eq!(
            s.zone_border_display_style,
            ZoneBorderDisplayStyle::DiagonalEdge
        );
        assert_eq!(s.border_hatch_pitch, 500_000);
        assert_eq!(s.thermal_relief_gap, 500_000);
        assert_eq!(s.thermal_relief_spoke_width, 500_000);
        assert_eq!(s.pad_connection, ZoneConnection::Thermal);
        assert_eq!(s.corner_smoothing_type, SMOOTHING_NONE);
        assert_eq!(s.corner_radius, 0);
        assert_eq!(s.island_removal_mode, IslandRemovalMode::Always);
        assert_eq!(s.min_island_area, 10_000_000_000_000); // 10 mm²
        assert!(!s.is_rule_area);
        assert!(!s.do_not_allow_zone_fills && !s.do_not_allow_footprints);
        assert!(s.do_not_allow_vias && s.do_not_allow_tracks && s.do_not_allow_pads);
        assert_eq!(s.teardrop_type, TeardropType::TdNone);
        assert!(s.has_keepout_parameters_set());
    }
}
