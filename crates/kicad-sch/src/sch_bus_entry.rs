//! `SCH_BUS_ENTRY_BASE` / `SCH_BUS_WIRE_ENTRY` / `SCH_BUS_BUS_ENTRY`
//! (`eeschema/sch_bus_entry.h`, `eeschema/sch_bus_entry.cpp`).

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_eda::StrokeParams;
use kicad_math::vector2d::Vector2I;

use crate::layer_ids::SchLayerId;
use crate::sch_item::SchItemCommon;

/// `DEFAULT_SCH_ENTRY_SIZE` (`default_values.h:66`) — mils.
pub const DEFAULT_SCH_ENTRY_SIZE: i32 = 100;

/// Which concrete bus-entry class this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusEntryKind {
    /// `SCH_BUS_WIRE_ENTRY` — wire-to-bus entry (layer `LAYER_WIRE`).
    WireToBus,
    /// `SCH_BUS_BUS_ENTRY` — bus-to-bus entry (layer `LAYER_BUS`).
    BusToBus,
}

/// `SCH_BUS_ENTRY_BASE` and subclasses.
#[derive(Debug, Clone, PartialEq)]
pub struct SchBusEntry {
    /// Flattened `SCH_ITEM` state.
    pub common: SchItemCommon,
    pub kind: BusEntryKind,
    /// `m_pos`.
    pub pos: Vector2I,
    /// `m_size` (ctor default 100x100 mils; y negated when `aFlipY`).
    pub size: Vector2I,
    /// `m_stroke` (ctor: width 0, style DEFAULT, color UNSPECIFIED,
    /// `sch_bus_entry.cpp:58`).
    pub stroke: StrokeParams,
}

impl SchBusEntry {
    /// `SCH_BUS_ENTRY_BASE::SCH_BUS_ENTRY_BASE( KICAD_T, const VECTOR2I&,
    /// bool aFlipY )` (`sch_bus_entry.cpp:51`) +
    /// `SCH_BUS_WIRE_ENTRY` (`:73`) / `SCH_BUS_BUS_ENTRY` (`:106`) layer
    /// setup.
    pub fn new(kind: BusEntryKind, pos: Vector2I, flip_y: bool) -> Self {
        let entry_size = SCH_IU_SCALE.mils_to_iu(DEFAULT_SCH_ENTRY_SIZE);
        let mut size = Vector2I::new(entry_size, entry_size);

        if flip_y {
            size.y = -size.y;
        }

        let layer = match kind {
            BusEntryKind::WireToBus => SchLayerId::Wire,
            BusEntryKind::BusToBus => SchLayerId::Bus,
        };

        SchBusEntry {
            common: SchItemCommon::new(layer),
            kind,
            pos,
            size,
            stroke: StrokeParams::default(),
        }
    }

    /// `SCH_BUS_ENTRY_BASE::GetEnd()` — `m_pos + m_size`.
    pub fn end(&self) -> Vector2I {
        Vector2I::new(self.pos.x + self.size.x, self.pos.y + self.size.y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bus_entry_defaults() {
        // sch_bus_entry.cpp:51-70
        let e = SchBusEntry::new(BusEntryKind::WireToBus, Vector2I::new(0, 0), false);
        let mils100 = SCH_IU_SCALE.mils_to_iu(100);
        assert_eq!(e.size, Vector2I::new(mils100, mils100));
        assert_eq!(e.common.layer, SchLayerId::Wire);
        assert_eq!(e.stroke.width, 0);

        let e = SchBusEntry::new(BusEntryKind::BusToBus, Vector2I::new(0, 0), true);
        assert_eq!(e.size, Vector2I::new(mils100, -mils100));
        assert_eq!(e.common.layer, SchLayerId::Bus);
        assert_eq!(e.end(), Vector2I::new(mils100, -mils100));
    }
}
