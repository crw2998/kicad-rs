//! `SCH_ITEM` base-class data (`eeschema/sch_item.h`).
//!
//! The C++ models schematic items as a class hierarchy rooted in `EDA_ITEM` →
//! `SCH_ITEM` → concrete items.  Following the convention established by
//! `kicad-pcb::board_item`, the Rust port flattens the shared state into a
//! [`SchItemCommon`] struct embedded by value in each concrete item.
//!
//! Connectivity state (`m_connected_items`, `m_connection_map`,
//! `m_rule_areas_cache`, …) is runtime-only and deliberately not ported.

use kicad_core::kiid::Kiid;

use crate::layer_ids::SchLayerId;

/// `BODY_STYLE` (`sch_item.h:58`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum BodyStyle {
    Base = 1,
    Demorgan = 2,
}

/// `AUTOPLACE_ALGO` (`sch_item.h:68`) — status of field autoplacement.
/// Serialized as the `fields_autoplaced` boolean token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AutoplaceAlgo {
    #[default]
    None,
    Auto,
    Manual,
}

/// Shared `EDA_ITEM` + `SCH_ITEM` state
/// (`SCH_ITEM::SCH_ITEM( EDA_ITEM*, KICAD_T, int aUnit = 0, int aBodyStyle =
/// 0 )`, `sch_item.cpp`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchItemCommon {
    /// `EDA_ITEM::m_Uuid`.
    pub uuid: Kiid,
    /// `SCH_ITEM::m_layer`.
    pub layer: SchLayerId,
    /// `SCH_ITEM::m_unit` — 0 if common to all units (ctor default 0).
    pub unit: i32,
    /// `SCH_ITEM::m_bodyStyle` — 0 if common to all body styles (ctor
    /// default 0).
    pub body_style: i32,
    /// `SCH_ITEM::m_private` — only shown in the Symbol Editor (ctor default
    /// false).
    pub private: bool,
    /// `SCH_ITEM::m_fieldsAutoplaced` (ctor default `AUTOPLACE_NONE`).
    pub fields_autoplaced: AutoplaceAlgo,
    /// `SCH_ITEM::m_isLocked` (ctor default false; serialized `(locked yes)`
    /// since version 20260326).
    pub is_locked: bool,
}

impl SchItemCommon {
    /// `SCH_ITEM( EDA_ITEM* aParent, KICAD_T aType, int aUnit, int
    /// aBodyStyle )` with a fresh UUID.
    pub fn new(layer: SchLayerId) -> Self {
        SchItemCommon {
            uuid: Kiid::new(),
            layer,
            unit: 0,
            body_style: 0,
            private: false,
            fields_autoplaced: AutoplaceAlgo::None,
            is_locked: false,
        }
    }

    /// Like [`new`](Self::new) but with explicit unit / body style (the
    /// 4-argument C++ ctor).
    pub fn with_unit(layer: SchLayerId, unit: i32, body_style: i32) -> Self {
        SchItemCommon {
            unit,
            body_style,
            ..SchItemCommon::new(layer)
        }
    }
}
