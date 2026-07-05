//! `PCB_TEXT` (`pcbnew/pcb_text.h`, `pcb_text.cpp`).
//!
//! Data model: `BOARD_ITEM` + `EDA_TEXT`. The knockout cache, text-variable
//! resolution and rendering are not ported.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_eda::eda_text::EdaText;
use kicad_math::eda_angle::EdaAngle;
use kicad_math::Vector2I;

use crate::board_item::BoardItemCommon;
use crate::layer_ids::PcbLayerId;

/// `EDA_TEXT`'s render cache as parsed from a `(render_cache ...)` block
/// (`m_render_cache_text` / `m_render_cache_angle` / `m_render_cache`,
/// eda_text.h). The C++ stores `OUTLINE_GLYPH`s (SHAPE_POLY_SETs); the
/// model keeps the raw closed point chains — one entry per `(polygon ...)`,
/// whose first chain is the outline and the rest are holes
/// (`PCB_IO_KICAD_SEXPR_PARSER::parseRenderCache`). `m_render_cache_offset`
/// is always `(0, 0)` in the file format and is not stored.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRenderCache {
    /// `m_render_cache_text` — the resolved (shown) text the cache was
    /// generated for.
    pub text: String,
    /// `m_render_cache_angle` — the draw rotation at generation time.
    pub angle: EdaAngle,
    /// The glyph polygons: `glyphs[i]` = the point chains of the i-th
    /// `(polygon ...)` (closed; no arcs occur in render caches).
    pub glyphs: Vec<Vec<Vec<Vector2I>>>,
}

/// `PCB_TEXT` (`pcb_text.h:43`).
#[derive(Debug, Clone, PartialEq)]
pub struct PcbText {
    pub item: BoardItemCommon,
    /// `EDA_TEXT` base.
    pub text: EdaText,
    /// The `(render_cache ...)` block (outline-font texts only; `None`
    /// when the file carries none).
    pub render_cache: Option<TextRenderCache>,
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
            render_cache: None,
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
            render_cache: None,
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
