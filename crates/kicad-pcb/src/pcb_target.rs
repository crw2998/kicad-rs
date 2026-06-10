//! `PCB_TARGET` (`pcbnew/pcb_target.h`, `pcb_target.cpp`).

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_math::vector2d::Vector2I;

use crate::board_item::BoardItemCommon;
use crate::layer_ids::PcbLayerId;

/// `DEFAULT_COPPER_LINE_WIDTH` mm (`board_design_settings.h:42`).
pub const DEFAULT_COPPER_LINE_WIDTH_MM: f64 = 0.2;

/// `PCB_TARGET` (`pcb_target.h:35`) — a mire/alignment target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PcbTarget {
    pub item: BoardItemCommon,
    /// `m_shape`: 0 = X shape, 1 = + shape.
    pub shape: i32,
    /// `m_size`.
    pub size: i32,
    /// `m_lineWidth`.
    pub line_width: i32,
    /// `m_pos`.
    pub pos: Vector2I,
}

impl Default for PcbTarget {
    /// `PCB_TARGET::PCB_TARGET( BOARD_ITEM* )` (`pcb_target.cpp:38`):
    /// shape 0, 5 mm size, 0.2 mm width, layer Edge_Cuts.
    fn default() -> Self {
        PcbTarget {
            item: BoardItemCommon::new(PcbLayerId::EdgeCuts),
            shape: 0,
            size: PCB_IU_SCALE.mm_to_iu(5.0),
            line_width: PCB_IU_SCALE.mm_to_iu(DEFAULT_COPPER_LINE_WIDTH_MM),
            pos: Vector2I::new(0, 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `pcb_target.cpp:38` ctor defaults.
    #[test]
    fn defaults_match_cpp() {
        let t = PcbTarget::default();
        assert_eq!(t.shape, 0);
        assert_eq!(t.size, 5_000_000);
        assert_eq!(t.line_width, 200_000);
        assert_eq!(t.item.layer, PcbLayerId::EdgeCuts);
    }
}
