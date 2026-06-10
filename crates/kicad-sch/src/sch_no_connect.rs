//! `SCH_NO_CONNECT` (`eeschema/sch_no_connect.h`,
//! `eeschema/sch_no_connect.cpp`).

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_math::vector2d::Vector2I;

use crate::layer_ids::SchLayerId;
use crate::sch_item::SchItemCommon;

/// `DEFAULT_NOCONNECT_SIZE` (`default_values.h:60`) — mils.
pub const DEFAULT_NOCONNECT_SIZE: i32 = 48;

/// `SCH_NO_CONNECT`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchNoConnect {
    /// Flattened `SCH_ITEM` state (layer `LAYER_NOCONNECT`).
    pub common: SchItemCommon,
    /// `m_pos`.
    pub pos: Vector2I,
    /// `m_size` (ctor default 48 mils; not serialized).
    pub size: i32,
}

impl Default for SchNoConnect {
    fn default() -> Self {
        SchNoConnect::new(Vector2I::new(0, 0))
    }
}

impl SchNoConnect {
    /// `SCH_NO_CONNECT::SCH_NO_CONNECT( const VECTOR2I& )`
    /// (`sch_no_connect.cpp:45`).
    pub fn new(pos: Vector2I) -> Self {
        SchNoConnect {
            common: SchItemCommon::new(SchLayerId::NoConnect),
            pos,
            size: SCH_IU_SCALE.mils_to_iu(DEFAULT_NOCONNECT_SIZE),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_connect_defaults() {
        // sch_no_connect.cpp:45-52
        let nc = SchNoConnect::default();
        assert_eq!(nc.common.layer, SchLayerId::NoConnect);
        assert_eq!(nc.size, SCH_IU_SCALE.mils_to_iu(48));
    }
}
