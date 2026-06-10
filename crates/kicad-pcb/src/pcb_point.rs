//! `PCB_POINT` (`pcbnew/pcb_point.h`, `pcb_point.cpp`) — a construction
//! point marker.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_math::vector2d::Vector2I;

use crate::board_item::BoardItemCommon;

/// `DEFAULT_PT_SIZE_MM` (`pcb_point.cpp:43`).
pub const DEFAULT_PT_SIZE_MM: f64 = 1.0;

/// `PCB_POINT` (`pcb_point.h`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PcbPoint {
    pub item: BoardItemCommon,
    /// `m_pos`.
    pub pos: Vector2I,
    /// `m_size` (ctor 1 mm).
    pub size: i32,
}

impl Default for PcbPoint {
    /// `PCB_POINT::PCB_POINT( BOARD_ITEM* )` (`pcb_point.cpp:46`).
    fn default() -> Self {
        PcbPoint {
            item: BoardItemCommon::default(),
            pos: Vector2I::new(0, 0),
            size: PCB_IU_SCALE.mm_to_iu(DEFAULT_PT_SIZE_MM),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_cpp() {
        let p = PcbPoint::default();
        assert_eq!(p.size, 1_000_000);
        assert_eq!(p.pos, Vector2I::new(0, 0));
    }
}
