//! `PCB_TEXTBOX` (`pcbnew/pcb_textbox.h`, `pcb_textbox.cpp`).
//!
//! A `PCB_SHAPE` (always `SHAPE_T::RECTANGLE`) that also carries `EDA_TEXT`
//! plus border/margin state.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_core::kiround;
use kicad_eda::eda_shape::ShapeT;
use kicad_eda::eda_text::EdaText;
use kicad_font::text_attributes::{GrTextHAlign, GrTextVAlign};

use crate::pcb_shape::PcbShape;

/// `PCB_TEXTBOX` (`pcb_textbox.h:40`).
#[derive(Debug, Clone)]
pub struct PcbTextbox {
    /// `PCB_SHAPE` base (rectangle).
    pub shape: PcbShape,
    /// `EDA_TEXT` base.
    pub text: EdaText,
    /// `m_borderEnabled` (ctor true).
    pub border_enabled: bool,
    /// `m_marginLeft` / `m_marginTop` / `m_marginRight` / `m_marginBottom`
    /// (ctor: all = `GetLegacyTextMargin()`).
    pub margin_left: i32,
    pub margin_top: i32,
    pub margin_right: i32,
    pub margin_bottom: i32,
    /// The `(render_cache ...)` block (outline-font textboxes only).
    pub render_cache: Option<crate::pcb_text::TextRenderCache>,
}

impl Default for PcbTextbox {
    fn default() -> Self {
        PcbTextbox::new()
    }
}

impl PcbTextbox {
    /// `PCB_TEXTBOX( BOARD_ITEM* )` (`pcb_textbox.cpp:46`): rectangle shape,
    /// border on, H align left / V align center, multiline, margins =
    /// legacy text margin.
    pub fn new() -> Self {
        let shape = PcbShape::new(ShapeT::Rectangle);
        let mut text = EdaText::new(&PCB_IU_SCALE);
        text.attrs.halign = GrTextHAlign::Left;
        text.attrs.valign = GrTextVAlign::Center;
        text.attrs.multiline = true;

        let mut tb = PcbTextbox {
            shape,
            text,
            border_enabled: true,
            margin_left: 0,
            margin_top: 0,
            margin_right: 0,
            margin_bottom: 0,
            render_cache: None,
        };
        let margin = tb.legacy_text_margin();
        tb.margin_left = margin;
        tb.margin_top = margin;
        tb.margin_right = margin;
        tb.margin_bottom = margin;
        tb
    }

    /// `PCB_TEXTBOX::GetLegacyTextMargin` (`pcb_textbox.cpp:193`).
    pub fn legacy_text_margin(&self) -> i32 {
        kiround(self.shape.shape.stroke.width as f64 / 2.0)
            + kiround(self.text.attrs.size.y as f64 * 0.75)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `pcb_textbox.cpp:46` ctor defaults.
    #[test]
    fn defaults_match_cpp() {
        let tb = PcbTextbox::default();
        assert_eq!(tb.shape.shape.shape, ShapeT::Rectangle);
        assert!(tb.border_enabled);
        assert_eq!(tb.text.attrs.halign, GrTextHAlign::Left);
        assert_eq!(tb.text.attrs.valign, GrTextVAlign::Center);
        assert!(tb.text.attrs.multiline);
        // margin = KiROUND(100000/2) + KiROUND(1270000*0.75) = 50000 + 952500
        assert_eq!(tb.margin_left, 1_002_500);
        assert_eq!(tb.margin_top, 1_002_500);
        assert_eq!(tb.margin_right, 1_002_500);
        assert_eq!(tb.margin_bottom, 1_002_500);
    }
}
