//! `PCB_SHAPE` (`pcbnew/pcb_shape.h`, `pcb_shape.cpp`).
//!
//! Data model: `BOARD_CONNECTED_ITEM` + `EDA_SHAPE` + solder-mask state.
//! Hit-testing, plotting, hatching knockouts and the similarity metric are
//! not ported.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_eda::eda_shape::{EdaShape, FillT, ShapeT};

use crate::board_item::{BoardConnectedItem, BoardItemCommon};

/// `DEFAULT_LINE_WIDTH` mm (`include/board_design_settings.h:45`).
pub const DEFAULT_LINE_WIDTH_MM: f64 = 0.10;

/// `PCB_SHAPE` (`pcb_shape.h:38`).
#[derive(Debug, Clone)]
pub struct PcbShape {
    pub item: BoardItemCommon,
    /// PCB_SHAPE is a `BOARD_CONNECTED_ITEM` (graphics can join copper nets).
    pub connected: BoardConnectedItem,
    /// `EDA_SHAPE` base.
    pub shape: EdaShape,
    /// `m_hasSolderMask` (ctor sets false, `pcb_shape.cpp:53`).
    pub has_solder_mask: bool,
    /// `m_solderMaskMargin` (`std::optional<int>`).
    pub solder_mask_margin: Option<i32>,
}

impl Default for PcbShape {
    fn default() -> Self {
        PcbShape::new(ShapeT::Segment)
    }
}

impl PcbShape {
    /// `PCB_SHAPE( BOARD_ITEM*, SHAPE_T = SHAPE_T::SEGMENT )`
    /// (`pcb_shape.cpp:48`): line width `pcbIUScale.mmToIU(
    /// DEFAULT_LINE_WIDTH )`, `FILL_T::NO_FILL`.
    pub fn new(shape_type: ShapeT) -> Self {
        PcbShape {
            item: BoardItemCommon::default(),
            connected: BoardConnectedItem::default(),
            shape: EdaShape::new(
                shape_type,
                PCB_IU_SCALE.mm_to_iu(DEFAULT_LINE_WIDTH_MM),
                FillT::NoFill,
            ),
            has_solder_mask: false,
            solder_mask_margin: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layer_ids::PcbLayerId;

    /// Ctor defaults: `pcb_shape.cpp:48` + `eda_shape.cpp:57`.
    #[test]
    fn defaults_match_cpp() {
        let s = PcbShape::default();
        assert_eq!(s.shape.shape, ShapeT::Segment);
        assert_eq!(s.shape.stroke.width, 100_000); // 0.10mm at 1e6 IU/mm
        assert_eq!(s.shape.fill, FillT::NoFill);
        assert_eq!(s.item.layer, PcbLayerId::FCu);
        assert!(!s.has_solder_mask);
        assert_eq!(s.solder_mask_margin, None);
        assert_eq!(s.connected.net_code, 0);
    }
}
