//! `BOARD_ITEM` shared state (`include/board_item.h`) and
//! `BOARD_CONNECTED_ITEM` (`pcbnew/board_connected_item.h`).
//!
//! The C++ models items as a class hierarchy rooted in `EDA_ITEM` →
//! `BOARD_ITEM` → (`BOARD_CONNECTED_ITEM` →) concrete items. The Rust port
//! flattens this into a [`BoardItemCommon`] struct embedded by value in each
//! concrete item (field names map 1:1 to the C++ members), plus
//! [`BoardConnectedItem`] for the net-aware items.

use kicad_core::kiid::Kiid;

use crate::layer_ids::PcbLayerId;

/// Shared `EDA_ITEM` + `BOARD_ITEM` state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardItemCommon {
    /// `EDA_ITEM::m_Uuid`.
    pub uuid: Kiid,
    /// `BOARD_ITEM::m_layer` (ctor default `F_Cu`, `board_item.h:86`).
    pub layer: PcbLayerId,
    /// `BOARD_ITEM::m_isKnockout` (ctor default false).
    pub is_knockout: bool,
    /// `BOARD_ITEM::m_isLocked` (ctor default false).
    pub is_locked: bool,
    /// `EDA_ITEM::m_group` membership, stored as the owning group's UUID
    /// (the C++ keeps an `EDA_GROUP*`; the file format resolves membership
    /// through the group's member list, so this is redundant data the board
    /// reconstructs after load).
    pub group: Option<Kiid>,
}

impl Default for BoardItemCommon {
    /// `BOARD_ITEM( BOARD_ITEM* aParent, KICAD_T idtype, PCB_LAYER_ID aLayer
    /// = F_Cu )` (`board_item.h:86`).
    fn default() -> Self {
        BoardItemCommon::new(PcbLayerId::FCu)
    }
}

impl BoardItemCommon {
    pub fn new(layer: PcbLayerId) -> Self {
        BoardItemCommon {
            uuid: Kiid::new(),
            layer,
            is_knockout: false,
            is_locked: false,
            group: None,
        }
    }
}

/// `BOARD_CONNECTED_ITEM` (`pcbnew/board_connected_item.h`) — net membership
/// plus the teardrop parameters every connected item carries.
///
/// The C++ stores a `NETINFO_ITEM*`; the data model stores the net code and
/// resolves through `BOARD::m_NetInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardConnectedItem {
    /// `m_netinfo` → net code (`NETINFO_LIST::UNCONNECTED` when unset;
    /// the ctor initializes to the orphaned item, whose code is also 0).
    pub net_code: i32,
    /// `m_localRatsnestVisible` ctor default true (not serialized).
    pub local_ratsnest_visible: bool,
    /// `m_teardropParams` — per-item teardrop overrides.
    pub teardrop_params: crate::teardrop_parameters::TeardropParameters,
}

impl Default for BoardConnectedItem {
    /// `BOARD_CONNECTED_ITEM( BOARD_ITEM*, KICAD_T )`
    /// (`board_connected_item.cpp:35`): `m_netinfo =
    /// NETINFO_LIST::OrphanedItem()` (code 0), ratsnest visible.
    fn default() -> Self {
        BoardConnectedItem {
            net_code: crate::netinfo::UNCONNECTED,
            local_ratsnest_visible: true,
            teardrop_params: Default::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_cpp() {
        // board_item.h:86 ctor defaults
        let c = BoardItemCommon::default();
        assert_eq!(c.layer, PcbLayerId::FCu);
        assert!(!c.is_knockout);
        assert!(!c.is_locked);
        assert!(c.group.is_none());

        // board_connected_item.cpp:35
        let c = BoardConnectedItem::default();
        assert_eq!(c.net_code, 0);
        assert!(c.local_ratsnest_visible);
    }
}
