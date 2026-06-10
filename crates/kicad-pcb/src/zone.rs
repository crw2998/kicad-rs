//! `ZONE` (`pcbnew/zone.h`, `zone.cpp`).
//!
//! Data model only. Filling, hatching computation, connectivity and DRC are
//! not ported. Legacy `(fill_segments ...)` data is converted by the parser
//! (as in C++) and has no storage here.

use std::collections::{BTreeMap, BTreeSet};

use kicad_math::eda_angle::EdaAngle;
use kicad_math::ShapePolySet;

use crate::board_item::{BoardConnectedItem, BoardItemCommon};
use crate::layer_ids::PcbLayerId;
use crate::lset::Lset;
use crate::zone_settings::{
    IslandRemovalMode, PlacementSourceT, TeardropType, ThievingSettings, ZoneBorderDisplayStyle,
    ZoneFillMode, ZoneLayerProperties, ZoneSettings,
};
use crate::zones::ZoneConnection;

/// `ZONE` (`zone.h:49`).
#[derive(Debug, Clone)]
pub struct Zone {
    pub item: BoardItemCommon,
    pub connected: BoardConnectedItem,
    /// `m_Poly` — outline of the zone (with arc-capable outlines).
    pub poly: ShapePolySet,
    /// `m_cornerSmoothingType`.
    pub corner_smoothing_type: i32,
    /// `m_cornerRadius`.
    pub corner_radius: u32,
    /// `m_zoneName`.
    pub zone_name: String,
    /// `m_layerSet`.
    pub layer_set: Lset,
    /// `m_layerProperties`.
    pub layer_properties: BTreeMap<PcbLayerId, ZoneLayerProperties>,
    /// `m_priority` — higher priority fills first.
    pub priority: u32,
    /// `m_isRuleArea` (keepout).
    pub is_rule_area: bool,
    /// `m_placementAreaEnabled`.
    pub placement_area_enabled: bool,
    /// `m_placementAreaSourceType`.
    pub placement_area_source_type: PlacementSourceT,
    /// `m_placementAreaSource`.
    pub placement_area_source: String,
    /// `m_teardropType`.
    pub teardrop_type: TeardropType,
    /// `m_doNotAllowZoneFills` (rule areas only).
    pub do_not_allow_zone_fills: bool,
    /// `m_doNotAllowVias`.
    pub do_not_allow_vias: bool,
    /// `m_doNotAllowTracks`.
    pub do_not_allow_tracks: bool,
    /// `m_doNotAllowPads`.
    pub do_not_allow_pads: bool,
    /// `m_doNotAllowFootprints`.
    pub do_not_allow_footprints: bool,
    /// `m_PadConnection`.
    pub pad_connection: ZoneConnection,
    /// `m_ZoneClearance`.
    pub zone_clearance: i32,
    /// `m_ZoneMinThickness`.
    pub zone_min_thickness: i32,
    /// `m_fillVersion` (5 = legacy segment-based, 6 = polygon fill).
    pub fill_version: i32,
    /// `m_islandRemovalMode`.
    pub island_removal_mode: IslandRemovalMode,
    /// `m_minIslandArea` (used when mode == Area).
    pub min_island_area: i64,
    /// `m_isFilled` — true when the zone was filled.
    pub is_filled: bool,
    /// `m_needRefill` (not serialized).
    pub need_refill: bool,
    /// `m_thermalReliefGap`.
    pub thermal_relief_gap: i32,
    /// `m_thermalReliefSpokeWidth`.
    pub thermal_relief_spoke_width: i32,
    /// `m_fillMode`.
    pub fill_mode: ZoneFillMode,
    /// `m_hatchThickness`.
    pub hatch_thickness: i32,
    /// `m_hatchGap`.
    pub hatch_gap: i32,
    /// `m_hatchOrientation`.
    pub hatch_orientation: EdaAngle,
    /// `m_hatchSmoothingLevel`.
    pub hatch_smoothing_level: i32,
    /// `m_hatchSmoothingValue`.
    pub hatch_smoothing_value: f64,
    /// `m_hatchHoleMinArea`.
    pub hatch_hole_min_area: f64,
    /// `m_hatchBorderAlgorithm`.
    pub hatch_border_algorithm: i32,
    /// `m_thievingSettings`.
    pub thieving_settings: ThievingSettings,
    /// `m_FilledPolysList` — filled polygons per layer (arc-capable).
    pub filled_polys_list: BTreeMap<PcbLayerId, ShapePolySet>,
    /// `m_fillFlags` — layers already filled (not serialized).
    pub fill_flags: Lset,
    /// `m_borderStyle`.
    pub border_style: ZoneBorderDisplayStyle,
    /// `m_borderHatchPitch`.
    pub border_hatch_pitch: i32,
    /// `m_insulatedIslands` — per-layer island indices (not serialized).
    pub insulated_islands: BTreeMap<PcbLayerId, BTreeSet<i32>>,
}

impl Default for Zone {
    /// `ZONE::ZONE( BOARD_ITEM_CONTAINER* )` (`zone.cpp:50`) with a nullptr
    /// board: most parameters come from `ZONE_SETTINGS().ExportSetting(
    /// *this, false )`, fill version 5, empty layer set, priority 0.
    fn default() -> Self {
        let s = ZoneSettings::default();

        Zone {
            item: BoardItemCommon::default(),
            connected: BoardConnectedItem::default(),
            poly: ShapePolySet::default(),
            corner_smoothing_type: s.corner_smoothing_type,
            corner_radius: s.corner_radius,
            zone_name: String::new(),
            // NOTE(kicad parity): ExportSetting( false ) does NOT copy
            // m_Layers, so a fresh ZONE has an empty layer set (the
            // BOARD_ITEM layer stays F_Cu).
            layer_set: Lset::new(),
            layer_properties: BTreeMap::new(),
            priority: 0,
            is_rule_area: false,
            placement_area_enabled: false,
            placement_area_source_type: PlacementSourceT::Sheetname,
            placement_area_source: String::new(),
            teardrop_type: TeardropType::TdNone,
            do_not_allow_zone_fills: s.do_not_allow_zone_fills,
            do_not_allow_vias: s.do_not_allow_vias,
            do_not_allow_tracks: s.do_not_allow_tracks,
            do_not_allow_pads: s.do_not_allow_pads,
            do_not_allow_footprints: s.do_not_allow_footprints,
            pad_connection: s.pad_connection,
            zone_clearance: s.zone_clearance,
            zone_min_thickness: s.zone_min_thickness,
            // "set the old way to build filled polygon areas (< 6.0.x)"
            fill_version: 5,
            island_removal_mode: s.island_removal_mode,
            min_island_area: s.min_island_area,
            is_filled: false,
            need_refill: false,
            thermal_relief_gap: s.thermal_relief_gap,
            thermal_relief_spoke_width: s.thermal_relief_spoke_width,
            fill_mode: s.fill_mode,
            hatch_thickness: s.hatch_thickness,
            hatch_gap: s.hatch_gap,
            hatch_orientation: s.hatch_orientation,
            hatch_smoothing_level: s.hatch_smoothing_level,
            hatch_smoothing_value: s.hatch_smoothing_value,
            hatch_hole_min_area: s.hatch_hole_min_area,
            hatch_border_algorithm: s.hatch_border_algorithm,
            thieving_settings: s.thieving_settings,
            filled_polys_list: BTreeMap::new(),
            fill_flags: Lset::new(),
            border_style: ZoneBorderDisplayStyle::DiagonalEdge,
            border_hatch_pitch: s.border_hatch_pitch,
            insulated_islands: BTreeMap::new(),
        }
    }
}

impl Zone {
    /// `ZONE::IsTeardropArea` (`zone.h`).
    pub fn is_teardrop_area(&self) -> bool {
        self.teardrop_type != TeardropType::TdNone
    }

    /// `ZONE::IsOnCopperLayer` (`zone.cpp`): any copper layer in the set.
    pub fn is_on_copper_layer(&self) -> bool {
        !(self.layer_set & Lset::all_cu()).is_empty()
    }

    /// `ZONE::GetDefaultHatchPitch` (`zone.cpp`): 0.5 mm.
    pub fn default_hatch_pitch() -> i32 {
        kicad_core::base_units::PCB_IU_SCALE
            .mm_to_iu(crate::zone_settings::ZONE_BORDER_HATCH_DIST_MM)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `zone.cpp:50` ctor defaults (through `ZONE_SETTINGS::ExportSetting`).
    #[test]
    fn defaults_match_cpp() {
        let z = Zone::default();
        assert_eq!(z.priority, 0);
        assert!(!z.is_rule_area);
        assert_eq!(z.teardrop_type, TeardropType::TdNone);
        assert!(!z.is_teardrop_area());
        assert_eq!(z.pad_connection, ZoneConnection::Thermal);
        assert_eq!(z.zone_clearance, 500_000);
        assert_eq!(z.zone_min_thickness, 250_000);
        assert_eq!(z.fill_version, 5);
        assert_eq!(z.island_removal_mode, IslandRemovalMode::Always);
        assert_eq!(z.min_island_area, 10_000_000_000_000);
        assert!(!z.is_filled);
        assert_eq!(z.thermal_relief_gap, 500_000);
        assert_eq!(z.thermal_relief_spoke_width, 500_000);
        assert_eq!(z.fill_mode, ZoneFillMode::Polygons);
        assert_eq!(z.hatch_thickness, 1_000_000);
        assert_eq!(z.hatch_gap, 1_500_000);
        assert_eq!(z.hatch_smoothing_level, 0);
        assert_eq!(z.hatch_smoothing_value, 0.1);
        assert_eq!(z.border_style, ZoneBorderDisplayStyle::DiagonalEdge);
        assert_eq!(z.border_hatch_pitch, 500_000);
        assert!(z.layer_set.is_empty());
        assert!(!z.is_on_copper_layer());
        // keepout flags from ZONE_SETTINGS defaults
        assert!(z.do_not_allow_vias && z.do_not_allow_tracks && z.do_not_allow_pads);
        assert!(!z.do_not_allow_zone_fills && !z.do_not_allow_footprints);
    }
}
