//! Text drawing through the GAL: `KIFONT::FONT::Draw` (common/font/font.cpp)
//! + `PCB_PAINTER::strokeText` (pcb_painter.cpp).
//!
//! kicad-font owns layout (`get_line_positions`, `draw_markup`); this module
//! adds the GAL coupling: emit the laid-out glyphs with `Gal::draw_glyphs`.
//! Only the stroke font exists in this workspace (outline fonts unported),
//! so `FONT::GetFont` always resolves to newstroke.

use kicad_font::font::{text_style, Font, TextStyleFlags, KICAD_FONT_NAME};
use kicad_font::glyph::OutlineGlyph;
use kicad_font::{FontMetrics, Glyph, StrokeFont, TextAttributes};
use kicad_gal::Gal;
use kicad_math::eda_angle::EdaAngle;
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::util::kiround_i32 as kiround;
use kicad_math::Vector2I;
use kicad_pcb::pcb_text::TextRenderCache;

/// The process-wide stroke font (`FONT::GetFont( wxEmptyString, ... )`).
pub fn stroke_font() -> &'static StrokeFont {
    thread_local! {
        static FONT: &'static StrokeFont = Box::leak(Box::new(
            StrokeFont::load_font("").expect("embedded newstroke font is always loadable"),
        ));
    }
    FONT.with(|f| *f)
}

/// `FONT::Draw( KIGFX::GAL*, const wxString&, const VECTOR2I&, const
/// VECTOR2I& aCursor, const TEXT_ATTRIBUTES&, const METRICS& )` — 9.0.2
/// font.cpp:250 (no cursor offset in the painter's calls).
pub fn font_draw(
    gal: &mut dyn Gal,
    font: &dyn Font,
    text: &str,
    position: Vector2I,
    attrs: &TextAttributes,
    metrics: &FontMetrics,
) {
    if text.is_empty() {
        return;
    }

    let line_positions = font.get_line_positions(text, position, attrs, metrics);

    gal.set_line_width(attrs.stroke_width as f32);

    let mut text_style: TextStyleFlags = 0;

    if attrs.italic {
        text_style |= text_style::ITALIC;
    }

    if attrs.underlined {
        text_style |= text_style::UNDERLINE;
    }

    for (i, line) in line_positions.lines.iter().enumerate() {
        // FONT::drawSingleLineText → drawMarkup + GAL::DrawGlyphs.
        let mut glyphs: Vec<Glyph> = Vec::new();

        font.draw_markup(
            None,
            Some(&mut glyphs),
            line,
            line_positions.positions[i],
            attrs.size,
            attrs.angle,
            attrs.mirrored,
            position,
            text_style,
            metrics,
        );

        // Stroke glyphs only — outline fonts are unported, so the error
        // path is unreachable; ignore deliberately.
        let _ = gal.draw_glyphs(&glyphs);
    }
}

/// The `PCB_PAINTER::draw( PCB_TEXT/PCB_TEXTBOX )` render-cache gate:
/// `font->IsOutline()` (the face resolves to an outline font —
/// `FONT::GetFont` returns the stroke font only for an empty name or one
/// starting with "KiCad Font", font.cpp) and `EDA_TEXT::GetRenderCache(
/// font, resolvedText )` validity (`m_render_cache_text` == the shown
/// text, `m_render_cache_angle` == the draw rotation, offset always
/// `(0,0)` — eda_text.cpp). On a hit the C++ returns the *file-loaded*
/// glyphs; on a miss it regenerates them through FreeType, which has no
/// port — the caller falls back to stroke text (unreachable for
/// KiCad-written files, whose caches match by construction).
pub fn render_cache_glyphs(
    cache: Option<&TextRenderCache>,
    face: &str,
    resolved_text: &str,
    draw_rotation: EdaAngle,
) -> Option<Vec<Glyph>> {
    if face.is_empty() || face.starts_with(KICAD_FONT_NAME) {
        return None; // stroke font — cache never applies
    }

    let cache = cache?;

    if cache.text != resolved_text || cache.angle != draw_rotation {
        return None;
    }

    let mut glyphs: Vec<Glyph> = Vec::with_capacity(cache.glyphs.len());

    for chains in &cache.glyphs {
        // parseRenderCache: first chain = outline, the rest = holes, all
        // closed (AddRenderCacheGlyph → OUTLINE_GLYPH( SHAPE_POLY_SET )).
        let mut poly = ShapePolySet::new();
        for (i, chain) in chains.iter().enumerate() {
            let lc = ShapeLineChain::from_points(chain, true);
            if i == 0 {
                poly.add_outline(&lc);
            } else {
                poly.add_hole(&lc, -1);
            }
        }
        glyphs.push(Glyph::Outline(Box::new(OutlineGlyph::new(poly))));
    }

    Some(glyphs)
}

/// `PCB_PAINTER::strokeText` (pcb_painter.cpp:2137, 9.0.2).
pub fn stroke_text(
    gal: &mut dyn Gal,
    text: &str,
    position: Vector2I,
    attrs: &TextAttributes,
    metrics: &FontMetrics,
) {
    let font = stroke_font();

    gal.set_is_fill(font.is_outline());
    gal.set_is_stroke(font.is_stroke());

    let mut pos = position;
    let mut fudge = Vector2I::new(kiround(0.16 * f64::from(attrs.stroke_width)), 0);

    kicad_math::trigo::rotate_point(&mut fudge, attrs.angle);

    use kicad_font::text_attributes::GrTextHAlign;

    if (attrs.halign == GrTextHAlign::Left && !attrs.mirrored)
        || (attrs.halign == GrTextHAlign::Right && attrs.mirrored)
    {
        pos -= fudge;
    } else if (attrs.halign == GrTextHAlign::Right && !attrs.mirrored)
        || (attrs.halign == GrTextHAlign::Left && attrs.mirrored)
    {
        pos += fudge;
    }

    font_draw(gal, font, text, pos, attrs, metrics);
}
