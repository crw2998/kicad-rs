//! Ported from `include/font/stroke_font.h` and `common/font/stroke_font.cpp`.

use std::sync::OnceLock;

use kicad_math::box2::{Box2D, Box2I};
use kicad_math::eda_angle::EdaAngle;
use kicad_math::util::kiround_i32;
use kicad_math::vector2d::{Vector2D, Vector2I};

use crate::font::{text_style, Font, TextStyleFlags, ITALIC_TILT, KICAD_FONT_NAME};
use crate::font_metrics::FontMetrics;
use crate::glyph::{Glyph, StrokeGlyph};
use crate::newstroke;

/// Scale factor for a glyph (`stroke_font.cpp:45`).
pub const STROKE_FONT_SCALE: f64 = 1.0 / 21.0;

/// Offset (in stroke font units) to move the origin to the baseline
/// (`stroke_font.cpp:48`).
pub const FONT_OFFSET: i32 = -8;

/// `STROKE_FONT::GetInterline`'s adjustment to match legacy spacing
/// (`stroke_font.cpp:196`).
const LEGACY_FACTOR: f64 = 0.9583;

struct LoadedGlyphs {
    glyphs: Vec<StrokeGlyph>,
    bounding_boxes: Vec<Box2D>,
    max_glyph_width: f64,
}

/// `g_defaultFontGlyphs` / `g_defaultFontGlyphBoundingBoxes` — the newstroke
/// data is decoded once and shared (the C++ guards this with a mutex; here a
/// `OnceLock`).
static DEFAULT_FONT: OnceLock<LoadedGlyphs> = OnceLock::new();

/// `KIFONT::STROKE_FONT` — a font composed of polylines.
pub struct StrokeFont {
    glyphs: &'static [StrokeGlyph],
    bounding_boxes: &'static [Box2D],
    max_glyph_width: f64,
    font_name: &'static str,
}

impl StrokeFont {
    /// `STROKE_FONT::LoadFont` — an empty name loads the standard KiCad
    /// stroke font; other stroke fonts are not supported.
    pub fn load_font(font_name: &str) -> Option<StrokeFont> {
        if font_name.is_empty() {
            Some(Self::load_new_stroke_font())
        } else {
            None
        }
    }

    /// `STROKE_FONT::loadNewStrokeFont` (`stroke_font.cpp:99`) — decode the
    /// 'R'-offset (Hershey derived) newstroke data.
    fn load_new_stroke_font() -> StrokeFont {
        let loaded = DEFAULT_FONT.get_or_init(|| {
            let mut glyphs = Vec::with_capacity(newstroke::NEWSTROKE_FONT_BUFSIZE);
            let mut bounding_boxes = Vec::with_capacity(newstroke::NEWSTROKE_FONT_BUFSIZE);
            let mut max_glyph_width: f64 = 0.0;

            for def in newstroke::glyph_defs() {
                let (glyph, glyph_width) = decode_glyph(def.as_bytes());

                bounding_boxes.push(glyph.bounding_box());
                max_glyph_width = max_glyph_width.max(glyph_width);
                glyphs.push(glyph);
            }

            LoadedGlyphs { glyphs, bounding_boxes, max_glyph_width }
        });

        StrokeFont {
            glyphs: &loaded.glyphs,
            bounding_boxes: &loaded.bounding_boxes,
            max_glyph_width: loaded.max_glyph_width,
            font_name: KICAD_FONT_NAME,
        }
    }

    /// `STROKE_FONT::GetGlyphCount`
    pub fn glyph_count(&self) -> usize {
        self.glyphs.len()
    }

    /// `STROKE_FONT::GetGlyph`
    pub fn glyph(&self, index: usize) -> Option<&StrokeGlyph> {
        self.glyphs.get(index)
    }

    /// `STROKE_FONT::GetGlyphBoundingBox`
    pub fn glyph_bounding_box(&self, index: usize) -> Box2D {
        self.bounding_boxes.get(index).copied().unwrap_or_default()
    }

    /// `m_maxGlyphWidth`
    pub fn max_glyph_width(&self) -> f64 {
        self.max_glyph_width
    }
}

/// Decode one glyph definition; returns the glyph and its advance width
/// (in stroke-font units, i.e. multiples of the glyph size).
fn decode_glyph(def: &[u8]) -> (StrokeGlyph, f64) {
    let mut glyph = StrokeGlyph::new();

    let mut glyph_start_x = 0.0;
    let mut glyph_width = 0.0;

    let mut i = 0;

    while i < def.len() && def[i] != 0 {
        // NOTE(kicad parity): the C++ reads coordinate pairs blindly; for an
        // odd-length string the second byte would be the NUL terminator.
        let c0 = def[i] as i8 as i32;
        let c1 = if i + 1 < def.len() { def[i + 1] as i8 as i32 } else { 0 };

        if i < 2 {
            // The first two values contain the width of the char
            glyph_start_x = (c0 - 'R' as i32) as f64 * STROKE_FONT_SCALE;
            let glyph_end_x = (c1 - 'R' as i32) as f64 * STROKE_FONT_SCALE;
            glyph_width = glyph_end_x - glyph_start_x;
        } else if c0 == ' ' as i32 && c1 == 'R' as i32 {
            glyph.raise_pen();
        } else {
            // In stroke font, coordinate values are coded as <value> + 'R'
            // where <value> is an ASCII char; the offset must be subtracted.
            //  * stroke coordinates are stored in reduced form (-1.0 to +1.0)
            //    and the actual size is stroke coordinate * glyph size
            //  * a few shapes have a height slightly bigger than 1.0
            //    (like '{' '[')
            let x = (c0 - 'R' as i32) as f64 * STROKE_FONT_SCALE - glyph_start_x;

            // FONT_OFFSET is here for historical reasons, due to the way the
            // stroke font was built. It allows shape coordinates like
            // W M ... to be >= 0. Only shapes like j y have coordinates < 0.
            let y = (c1 - 'R' as i32 + FONT_OFFSET) as f64 * STROKE_FONT_SCALE;

            glyph.add_point(Vector2D::new(x, y));
        }

        i += 2;
    }

    glyph.finalize();

    // buildGlyphBoundingBox (`stroke_font.cpp:81`): x extent comes from the
    // glyph advance width, y extent from the strokes.
    let mut min = Vector2D::new(0.0, 0.0);
    let mut max = Vector2D::new(glyph_width, 0.0);

    for point_list in glyph.strokes() {
        for point in point_list {
            min.y = min.y.min(point.y);
            max.y = max.y.max(point.y);
        }
    }

    glyph.set_bounding_box(Box2D::new(min, max - min));

    (glyph, glyph_width)
}

impl Font for StrokeFont {
    fn name(&self) -> &str {
        self.font_name
    }

    fn is_stroke(&self) -> bool {
        true
    }

    /// `STROKE_FONT::GetInterline` (`stroke_font.cpp:194`).
    fn get_interline(&self, glyph_height: f64, metrics: &FontMetrics) -> f64 {
        metrics.get_interline(glyph_height) * LEGACY_FACTOR
    }

    /// `STROKE_FONT::GetTextAsGlyphs` (`stroke_font.cpp:202`).
    fn get_text_as_glyphs(
        &self,
        bbox: Option<&mut Box2I>,
        mut glyphs: Option<&mut Vec<Glyph>>,
        text: &str,
        size: Vector2I,
        position: Vector2I,
        angle: EdaAngle,
        mirror: bool,
        origin: Vector2I,
        text_style: TextStyleFlags,
    ) -> Vector2I {
        const TAB_WIDTH: i32 = 4;
        const INTER_CHAR: f64 = 0.2;
        const SUPER_SUB_SIZE_MULTIPLIER: f64 = 0.8;
        const SUPER_HEIGHT_OFFSET: f64 = 0.35;
        const SUB_HEIGHT_OFFSET: f64 = 0.15;

        let mut cursor = position;
        let mut glyph_size = Vector2D::new(size.x as f64, size.y as f64);
        let tilt = if text_style & text_style::ITALIC != 0 { ITALIC_TILT } else { 0.0 };
        // First char is space
        let space_width = self.bounding_boxes[0].get_width();
        let mut char_count: i32 = 0;

        if text_style & text_style::SUBSCRIPT != 0 || text_style & text_style::SUPERSCRIPT != 0 {
            glyph_size = glyph_size * SUPER_SUB_SIZE_MULTIPLIER;

            // NOTE(kicad parity): `cursor.y += <double>` truncates toward zero.
            if text_style & text_style::SUBSCRIPT != 0 {
                cursor.y = (cursor.y as f64 + glyph_size.y * SUB_HEIGHT_OFFSET) as i32;
            } else {
                cursor.y = (cursor.y as f64 - glyph_size.y * SUPER_HEIGHT_OFFSET) as i32;
            }
        }

        for mut c in text.chars() {
            if c == '\t' {
                // Handle tabs as locked to the next 4th column (in base-widths).
                char_count = (char_count / TAB_WIDTH + 1) * TAB_WIDTH - 1;

                // int new_cursor = aPosition.x + aSize.x * char_count
                //                + aSize.x * space_width;       (truncates)
                let mut new_cursor = (position.x as f64
                    + (size.x * char_count) as f64
                    + size.x as f64 * space_width) as i32;

                while new_cursor <= cursor.x {
                    char_count += TAB_WIDTH;
                    new_cursor += size.x * TAB_WIDTH;
                }

                cursor.x = new_cursor;
            } else if c == ' ' {
                // 'space' character - draw nothing, advance cursor position
                cursor.x += kiround_i32(glyph_size.x * space_width);
            } else {
                // dd is the index into bounding boxes table
                let mut dd = c as i32 - ' ' as i32;

                // Filtering non existing glyphs and non printable chars
                if dd < 0 || dd >= self.bounding_boxes.len() as i32 {
                    c = '?';
                    dd = c as i32 - ' ' as i32;
                }

                let source = &self.glyphs[dd as usize];

                if let Some(glyphs) = glyphs.as_deref_mut() {
                    glyphs.push(Glyph::Stroke(source.transform(
                        glyph_size, cursor, tilt, angle, mirror, origin,
                    )));
                }

                let mut glyph_extents = source.bounding_box().get_end();

                glyph_extents.x *= glyph_size.x;
                glyph_extents.y *= glyph_size.y;

                cursor.x += kiround_i32(glyph_extents.x);
            }

            char_count += 1;
        }

        if let Some(bbox) = bbox {
            bbox.set_origin(position);
            // NOTE(kicad parity): `cursor.y - glyphSize.y` (double) truncates
            // toward zero when passed to BOX2I::SetEnd.
            bbox.set_end(Vector2I::new(
                cursor.x - kiround_i32(glyph_size.x * INTER_CHAR),
                (cursor.y as f64 - glyph_size.y) as i32,
            ));
            bbox.normalize();
        }

        Vector2I::new(cursor.x, position.y)
    }
}
