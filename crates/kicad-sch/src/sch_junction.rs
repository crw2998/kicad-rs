//! `SCH_JUNCTION` (`eeschema/sch_junction.h`, `eeschema/sch_junction.cpp`).

use kicad_eda::{Color4d, COLOR4D_UNSPECIFIED};
use kicad_math::vector2d::Vector2I;

use crate::layer_ids::SchLayerId;
use crate::sch_item::SchItemCommon;

/// `DEFAULT_JUNCTION_DIAM` (`default_values.h:63`) — mils.
pub const DEFAULT_JUNCTION_DIAM: i32 = 36;

/// `SCH_JUNCTION`.
#[derive(Debug, Clone, PartialEq)]
pub struct SchJunction {
    /// Flattened `SCH_ITEM` state (layer `LAYER_JUNCTION` or
    /// `LAYER_BUS_JUNCTION`).
    pub common: SchItemCommon,
    /// `m_pos`.
    pub pos: Vector2I,
    /// `m_diameter` — 0 means "use the schematic default".
    pub diameter: i32,
    /// `m_color` (ctor default UNSPECIFIED).
    pub color: Color4d,
}

impl Default for SchJunction {
    fn default() -> Self {
        SchJunction::new(Vector2I::new(0, 0), 0, SchLayerId::Junction)
    }
}

impl SchJunction {
    /// `SCH_JUNCTION::SCH_JUNCTION( const VECTOR2I& aPosition = …, int
    /// aDiameter = 0, SCH_LAYER_ID aLayer = LAYER_JUNCTION )`
    /// (`sch_junction.cpp:47`).
    pub fn new(pos: Vector2I, diameter: i32, layer: SchLayerId) -> Self {
        SchJunction {
            common: SchItemCommon::new(layer),
            pos,
            diameter,
            color: COLOR4D_UNSPECIFIED,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junction_defaults() {
        // sch_junction.cpp:47-56
        let j = SchJunction::default();
        assert_eq!(j.common.layer, SchLayerId::Junction);
        assert_eq!(j.diameter, 0);
        assert_eq!(j.color, COLOR4D_UNSPECIFIED);
    }
}
