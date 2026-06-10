//! `PCB_TRACK`, `PCB_ARC`, `PCB_VIA` (`pcbnew/pcb_track.h`,
//! `pcb_track.cpp`) and the supporting enums from `pcb_track_types.h`.
//!
//! Data model only; geometry/DRC/painting helpers are not ported.

use std::collections::BTreeMap;

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_math::vector2d::Vector2I;

use crate::board_item::{BoardConnectedItem, BoardItemCommon};
use crate::layer_ids::PcbLayerId;
use crate::padstack::{PadShape, Padstack, UnconnectedLayerMode, ALL_LAYERS};

/// `VIATYPE` (`pcb_track_types.h:40`). Values synchronized to GAL_LAYER_ID.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum ViaType {
    /// Always a through hole via.
    Through = 4,
    /// Can be on internal layers.
    Buried = 3,
    /// Can be on internal layers.
    Blind = 2,
    /// Connects an external layer to the near neighbor internal layer.
    Microvia = 1,
    #[default]
    NotDefined = 0,
}

/// `TENTING_MODE` (`pcb_track_types.h:50`) — UI/IO view of the padstack's
/// optional `has_solder_mask` override.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum TentingMode {
    #[default]
    FromBoard = 0,
    Tented = 1,
    NotTented = 2,
}

/// `COVERING_MODE` (`pcb_track_types.h:57`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum CoveringMode {
    #[default]
    FromBoard = 0,
    Covered = 1,
    NotCovered = 2,
}

/// `PLUGGING_MODE` (`pcb_track_types.h:64`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PluggingMode {
    #[default]
    FromBoard = 0,
    Plugged = 1,
    NotPlugged = 2,
}

/// `CAPPING_MODE` (`pcb_track_types.h:71`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum CappingMode {
    #[default]
    FromBoard = 0,
    Capped = 1,
    NotCapped = 2,
}

/// `FILLING_MODE` (`pcb_track_types.h:78`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum FillingMode {
    #[default]
    FromBoard = 0,
    Filled = 1,
    NotFilled = 2,
}

/// `ZONE_LAYER_OVERRIDE` (`include/board_item.h:71`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ZoneLayerOverride {
    #[default]
    None,
    ForceFlashed,
    ForceNoZoneConnection,
}

/// `UNDEFINED_DRILL_DIAMETER` (`pcb_track_types.h:85`).
pub const UNDEFINED_DRILL_DIAMETER: i32 = -1;

/// `PCB_TRACK` (`pcb_track.h:60`).
#[derive(Debug, Clone, PartialEq)]
pub struct PcbTrack {
    pub item: BoardItemCommon,
    pub connected: BoardConnectedItem,
    /// `m_Start`.
    pub start: Vector2I,
    /// `m_End`.
    pub end: Vector2I,
    /// `m_width` — thickness of track (or arc); no longer the width of a via.
    pub width: i32,
    /// `m_hasSolderMask` (ctor false).
    pub has_solder_mask: bool,
    /// `m_solderMaskMargin`.
    pub solder_mask_margin: Option<i32>,
}

impl Default for PcbTrack {
    /// `PCB_TRACK::PCB_TRACK` (`pcb_track.cpp:65`): width = 0.2 mm,
    /// no solder mask.
    fn default() -> Self {
        PcbTrack {
            item: BoardItemCommon::default(),
            connected: BoardConnectedItem::default(),
            start: Vector2I::new(0, 0),
            end: Vector2I::new(0, 0),
            width: PCB_IU_SCALE.mm_to_iu(0.2),
            has_solder_mask: false,
            solder_mask_margin: None,
        }
    }
}

/// `PCB_ARC` (`pcb_track.h:260`) — a PCB_TRACK plus the arc midpoint.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PcbArc {
    pub track: PcbTrack,
    /// `m_Mid` — arc mid point, halfway between start and end.
    pub mid: Vector2I,
}

/// `PCB_VIA` (`pcb_track.h:358`).
#[derive(Debug, Clone)]
pub struct PcbVia {
    pub track: PcbTrack,
    /// `m_viaType`.
    pub via_type: ViaType,
    /// `m_padStack` — geometry incl. drill, via diameter (`Size().x`) and
    /// the start/end layer span (`Drill().start/end`).
    pub padstack: Padstack,
    /// `m_isFree` — "free" vias don't get their nets auto-updated.
    pub is_free: bool,
    /// `m_zoneLayerOverrides` — per-copper-layer zone connection overrides
    /// (computed during zone filling; not serialized).
    pub zone_layer_overrides: BTreeMap<PcbLayerId, ZoneLayerOverride>,
}

impl Default for PcbVia {
    /// `PCB_VIA::PCB_VIA( BOARD_ITEM* )` (`pcb_track.cpp:108`): THROUGH
    /// type, drill F_Cu→B_Cu with undefined (-1) diameter, KEEP_ALL
    /// unconnected-layer mode, empty padstack layer set, CIRCLE shape,
    /// not free.
    fn default() -> Self {
        let mut padstack = Padstack::new();
        padstack.drill.start = Some(PcbLayerId::FCu);
        padstack.drill.end = Some(PcbLayerId::BCu);
        // SetDrillDefault() (`pcb_track.h:770`)
        padstack.drill.size = Vector2I::new(UNDEFINED_DRILL_DIAMETER, UNDEFINED_DRILL_DIAMETER);
        padstack.unconnected_layer_mode = UnconnectedLayerMode::KeepAll;
        // "Padstack layerset is not used for vias right now"
        padstack.layer_set.reset_all();
        // "For now, vias are always circles"
        padstack.copper_layer_mut(ALL_LAYERS).shape.shape = PadShape::Circle;

        PcbVia {
            track: PcbTrack::default(),
            via_type: ViaType::Through,
            padstack,
            is_free: false,
            zone_layer_overrides: BTreeMap::new(),
        }
    }
}

impl PcbVia {
    /// `PCB_VIA::LayerPair` / `TopLayer` / `BottomLayer`: the via span is the
    /// padstack drill start/end (`F_Cu`/`B_Cu` for through vias).
    pub fn layer_pair(&self) -> (Option<PcbLayerId>, Option<PcbLayerId>) {
        (self.padstack.drill.start, self.padstack.drill.end)
    }

    /// `GetWidth()` for vias: the padstack size on the given layer
    /// (`pcb_track.cpp` `PCB_VIA::GetWidth( PCB_LAYER_ID )`).
    pub fn width(&self, layer: PcbLayerId) -> i32 {
        self.padstack.size(layer).x
    }

    /// `GetDrillValue` (`pcb_track.cpp:694`) without the netclass fallback:
    /// returns `None` when the specific value is unset (<= 0) and the
    /// netclass default applies.
    pub fn drill_value(&self) -> Option<i32> {
        if self.padstack.drill.size.x > 0 {
            Some(self.padstack.drill.size.x)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::padstack::PadDrillShape;

    /// `pcb_track.cpp:65` ctor defaults.
    #[test]
    fn track_defaults_match_cpp() {
        let t = PcbTrack::default();
        assert_eq!(t.width, 200_000); // 0.2mm
        assert!(!t.has_solder_mask);
        assert_eq!(t.solder_mask_margin, None);
        assert_eq!(t.connected.net_code, 0);
        assert_eq!(t.item.layer, PcbLayerId::FCu);
    }

    /// `pcb_track.cpp:108` PCB_VIA ctor defaults.
    #[test]
    fn via_defaults_match_cpp() {
        let v = PcbVia::default();
        assert_eq!(v.via_type, ViaType::Through);
        assert_eq!(v.layer_pair(), (Some(PcbLayerId::FCu), Some(PcbLayerId::BCu)));
        assert_eq!(
            v.padstack.drill.size,
            Vector2I::new(UNDEFINED_DRILL_DIAMETER, UNDEFINED_DRILL_DIAMETER)
        );
        assert_eq!(v.drill_value(), None);
        assert_eq!(v.padstack.drill.shape, PadDrillShape::Circle);
        assert_eq!(
            v.padstack.unconnected_layer_mode,
            UnconnectedLayerMode::KeepAll
        );
        assert!(v.padstack.layer_set.is_empty());
        assert_eq!(v.padstack.shape(ALL_LAYERS), PadShape::Circle);
        assert!(!v.is_free);
    }

    /// VIATYPE integer values are pinned to GAL_LAYER_ID
    /// (`pcb_track_types.h:40`).
    #[test]
    fn via_type_values() {
        assert_eq!(ViaType::Through as i32, 4);
        assert_eq!(ViaType::Buried as i32, 3);
        assert_eq!(ViaType::Blind as i32, 2);
        assert_eq!(ViaType::Microvia as i32, 1);
        assert_eq!(ViaType::NotDefined as i32, 0);
    }
}
