//! `PCB_TEXT` (`pcbnew/pcb_text.h`, `pcb_text.cpp`).
//!
//! Data model: `BOARD_ITEM` + `EDA_TEXT`. The knockout cache, text-variable
//! resolution and rendering are not ported.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_eda::eda_text::EdaText;

use crate::board_item::BoardItemCommon;
use crate::layer_ids::PcbLayerId;

/// `PCB_TEXT` (`pcb_text.h:43`).
#[derive(Debug, Clone, PartialEq)]
pub struct PcbText {
    pub item: BoardItemCommon,
    /// `EDA_TEXT` base.
    pub text: EdaText,
}

impl Default for PcbText {
    fn default() -> Self {
        PcbText::new_board_text()
    }
}

impl PcbText {
    /// `PCB_TEXT( BOARD_ITEM* parent )` (`pcb_text.cpp:47`):
    /// multiline allowed; layer = F_Cu (BOARD_ITEM default).
    pub fn new_board_text() -> Self {
        let mut text = EdaText::new(&PCB_IU_SCALE);
        text.attrs.multiline = true;
        PcbText {
            item: BoardItemCommon::default(),
            text,
        }
    }

    /// `PCB_TEXT( FOOTPRINT* aParent )` (`pcb_text.cpp:55`): keep-upright
    /// set, layer F_SilkS (or B_SilkS for back-side parents); text effects
    /// stay at defaults because they are optional in the file format.
    pub fn new_footprint_text(parent_on_back: bool) -> Self {
        let mut text = EdaText::new(&PCB_IU_SCALE);
        text.attrs.keep_upright = true;
        PcbText {
            item: BoardItemCommon::new(if parent_on_back {
                PcbLayerId::BSilkS
            } else {
                PcbLayerId::FSilkS
            }),
            text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `pcb_text.cpp:47` / `pcb_text.cpp:55` ctor defaults.
    #[test]
    fn defaults_match_cpp() {
        let t = PcbText::new_board_text();
        assert!(t.text.attrs.multiline);
        assert!(!t.text.attrs.keep_upright);
        assert_eq!(t.item.layer, PcbLayerId::FCu);
        assert_eq!(t.text.attrs.size.x, 1_270_000); // 50 mils

        let t = PcbText::new_footprint_text(false);
        assert!(t.text.attrs.keep_upright);
        assert_eq!(t.item.layer, PcbLayerId::FSilkS);
        let t = PcbText::new_footprint_text(true);
        assert_eq!(t.item.layer, PcbLayerId::BSilkS);
    }
}
