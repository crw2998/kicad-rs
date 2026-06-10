//! `SCH_TEXTBOX` (`eeschema/sch_textbox.h`, `eeschema/sch_textbox.cpp`).

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_core::kiround;
use kicad_eda::eda_shape::{FillT, ShapeT};
use kicad_eda::{EdaText, GrTextHAlign, GrTextVAlign};

use crate::layer_ids::SchLayerId;
use crate::sch_shape::SchShape;

/// `SCH_TEXTBOX` — a text in a box; inherits both `SCH_SHAPE` (always a
/// RECTANGLE) and `EDA_TEXT`.
#[derive(Debug, Clone)]
pub struct SchTextBox {
    /// Flattened `SCH_SHAPE` state (shape is always `RECTANGLE`).
    pub shape: SchShape,
    /// Flattened `EDA_TEXT` state.
    pub text: EdaText,
    /// `m_excludedFromSim` (ctor default false, `sch_textbox.cpp:63`).
    pub excluded_from_sim: bool,
    /// `m_marginLeft` (ctor default `GetLegacyTextMargin()`).
    pub margin_left: i32,
    /// `m_marginTop`.
    pub margin_top: i32,
    /// `m_marginRight`.
    pub margin_right: i32,
    /// `m_marginBottom`.
    pub margin_bottom: i32,
}

impl Default for SchTextBox {
    /// `SCH_TEXTBOX( SCH_LAYER_ID aLayer = LAYER_NOTES, int aLineWidth = 0,
    /// FILL_T aFillType = NO_FILL, … )` (`sch_textbox.h:38`).
    fn default() -> Self {
        SchTextBox::new(SchLayerId::Notes, 0, FillT::NoFill, "")
    }
}

impl SchTextBox {
    /// `SCH_TEXTBOX::SCH_TEXTBOX( SCH_LAYER_ID, int, FILL_T, const
    /// wxString&, KICAD_T )` (`sch_textbox.cpp:52`): rectangle shape, text
    /// left/top justified, multiline allowed, margins from
    /// `GetLegacyTextMargin()`.
    pub fn new(layer: SchLayerId, line_width: i32, fill: FillT, text: &str) -> Self {
        let shape = SchShape::new(ShapeT::Rectangle, layer, line_width, fill);

        let mut eda_text = EdaText::new(&SCH_IU_SCALE);
        eda_text.text = text.to_owned();
        eda_text.attrs.halign = GrTextHAlign::Left;
        eda_text.attrs.valign = GrTextVAlign::Top;
        eda_text.attrs.multiline = true;

        let mut textbox = SchTextBox {
            shape,
            text: eda_text,
            excluded_from_sim: false,
            margin_left: 0,
            margin_top: 0,
            margin_right: 0,
            margin_bottom: 0,
        };

        let margin = textbox.legacy_text_margin();
        textbox.margin_left = margin;
        textbox.margin_top = margin;
        textbox.margin_right = margin;
        textbox.margin_bottom = margin;
        textbox
    }

    /// `SCH_TEXTBOX::GetLegacyTextMargin()` (`sch_textbox.cpp:226`).
    pub fn legacy_text_margin(&self) -> i32 {
        if self.shape.common.layer == SchLayerId::Device {
            kiround(self.text.attrs.size.y as f64 * 0.8)
        } else {
            kiround(self.shape.shape.stroke.width as f64 / 2.0)
                + kiround(self.text.attrs.size.y as f64 * 0.75)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_textbox_state() {
        // sch_textbox.cpp:52-70
        let tb = SchTextBox::default();
        assert_eq!(tb.shape.common.layer, SchLayerId::Notes);
        assert_eq!(tb.shape.shape.shape, ShapeT::Rectangle);
        assert_eq!(tb.text.attrs.halign, GrTextHAlign::Left);
        assert_eq!(tb.text.attrs.valign, GrTextVAlign::Top);
        assert!(tb.text.attrs.multiline);
        assert!(!tb.excluded_from_sim);

        // legacy margin for LAYER_NOTES, width 0, text height 50 mils:
        // KiROUND(0/2) + KiROUND(12700 * 0.75) = 9525
        let expected = kiround(SCH_IU_SCALE.mils_to_iu(50) as f64 * 0.75);
        assert_eq!(tb.margin_left, expected);
        assert_eq!(tb.margin_top, expected);
        assert_eq!(tb.margin_right, expected);
        assert_eq!(tb.margin_bottom, expected);
    }

    #[test]
    fn device_layer_margin() {
        // sch_textbox.cpp:226: LAYER_DEVICE → text height * 0.8
        let tb = SchTextBox::new(SchLayerId::Device, 0, FillT::NoFill, "");
        let expected = kiround(SCH_IU_SCALE.mils_to_iu(50) as f64 * 0.8);
        assert_eq!(tb.margin_left, expected);
    }
}
