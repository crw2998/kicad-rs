//! `SCH_TEXT` (`eeschema/sch_text.h`, `eeschema/sch_text.cpp`).

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_eda::EdaText;
use kicad_math::vector2d::Vector2I;

use crate::layer_ids::SchLayerId;
use crate::sch_item::SchItemCommon;

/// `SCH_TEXT` — free text on the schematic (or private text inside a
/// library symbol when the layer is `LAYER_DEVICE`).
#[derive(Debug, Clone, PartialEq)]
pub struct SchText {
    /// Flattened `SCH_ITEM` state.
    pub common: SchItemCommon,
    /// Flattened `EDA_TEXT` state.
    pub text: EdaText,
    /// `m_excludedFromSim` (ctor default false, `sch_text.cpp:68`).
    pub excluded_from_sim: bool,
}

impl Default for SchText {
    fn default() -> Self {
        SchText::new(Vector2I::new(0, 0), "", SchLayerId::Notes)
    }
}

impl SchText {
    /// `SCH_TEXT::SCH_TEXT( const VECTOR2I&, const wxString&, SCH_LAYER_ID
    /// aLayer = LAYER_NOTES, KICAD_T aType = SCH_TEXT_T )`
    /// (`sch_text.cpp:59`): multiline allowed, not excluded from sim.
    pub fn new(pos: Vector2I, text: &str, layer: SchLayerId) -> Self {
        let mut eda_text = EdaText::new(&SCH_IU_SCALE);
        eda_text.text = text.to_owned();
        eda_text.pos = pos;
        eda_text.attrs.multiline = true;

        SchText {
            common: SchItemCommon::new(layer),
            text: eda_text,
            excluded_from_sim: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_text_state() {
        // sch_text.cpp:59-69
        let t = SchText::default();
        assert_eq!(t.common.layer, SchLayerId::Notes);
        assert!(t.text.attrs.multiline);
        assert!(!t.excluded_from_sim);
        // EDA_TEXT default size: 50 mils square.
        assert_eq!(t.text.attrs.size.x, SCH_IU_SCALE.mils_to_iu(50));
    }
}
