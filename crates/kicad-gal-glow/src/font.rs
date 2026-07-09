//! MSDF bitmap font — port of `gl_resources.{h,cpp}` + `bitmap_font_desc.c`.
//!
//! The atlas (`FONT_IMAGE_TYPE`) is the RGB MSDF texture; `FONT_INFO_TYPE`
//! holds the global metrics (`smooth_pixels`, `min_y`, `max_y`); each glyph
//! (`FONT_GLYPH_TYPE`) holds its atlas cell + em-space bounds + advance.
//! `lookup_glyph` reproduces `LookupGlyph`'s span binary search.

use crate::assets;

/// `FONT_INFO_TYPE` (`font_information = { 1, -8.16f, 39.84f }`).
#[derive(Debug, Clone, Copy)]
pub struct FontInfo {
    pub smooth_pixels: u32,
    pub min_y: f32,
    pub max_y: f32,
    pub atlas_width: u32,
    pub atlas_height: u32,
}

/// `FONT_GLYPH_TYPE` — one glyph record.
#[derive(Debug, Clone, Copy)]
pub struct Glyph {
    pub atlas_x: u32,
    pub atlas_y: u32,
    pub atlas_w: u32,
    pub atlas_h: u32,
    pub minx: f32,
    pub maxx: f32,
    pub miny: f32,
    pub maxy: f32,
    pub advance: f32,
}

/// `FONT_SPAN_TYPE` — codepoint range → glyph index base.
#[derive(Debug, Clone, Copy)]
struct Span {
    start: u32,
    end: u32,
    cumulative: u32,
}

/// The parsed built-in bitmap font.
pub struct BitmapFont {
    pub info: FontInfo,
    spans: Vec<Span>,
    glyphs: Vec<Glyph>,
}

fn rd_u32(b: &[u8], off: &mut usize) -> u32 {
    let v = u32::from_le_bytes(b[*off..*off + 4].try_into().unwrap());
    *off += 4;
    v
}
fn rd_f32(b: &[u8], off: &mut usize) -> f32 {
    let v = f32::from_le_bytes(b[*off..*off + 4].try_into().unwrap());
    *off += 4;
    v
}

impl BitmapFont {
    /// Parse the embedded `font_glyphs.bin`.
    pub fn builtin() -> BitmapFont {
        Self::parse(assets::FONT_GLYPHS).expect("embedded font_glyphs.bin is valid")
    }

    fn parse(b: &[u8]) -> Option<BitmapFont> {
        let mut off = 0usize;
        let magic = rd_u32(b, &mut off);
        if magic != 0x544E4647 {
            return None;
        }
        let _version = rd_u32(b, &mut off);
        let smooth_pixels = rd_u32(b, &mut off);
        let min_y = rd_f32(b, &mut off);
        let max_y = rd_f32(b, &mut off);
        let atlas_width = rd_u32(b, &mut off);
        let atlas_height = rd_u32(b, &mut off);
        let n_spans = rd_u32(b, &mut off) as usize;
        let n_glyphs = rd_u32(b, &mut off) as usize;

        let mut spans = Vec::with_capacity(n_spans);
        for _ in 0..n_spans {
            spans.push(Span {
                start: rd_u32(b, &mut off),
                end: rd_u32(b, &mut off),
                cumulative: rd_u32(b, &mut off),
            });
        }
        let mut glyphs = Vec::with_capacity(n_glyphs);
        for _ in 0..n_glyphs {
            glyphs.push(Glyph {
                atlas_x: rd_u32(b, &mut off),
                atlas_y: rd_u32(b, &mut off),
                atlas_w: rd_u32(b, &mut off),
                atlas_h: rd_u32(b, &mut off),
                minx: rd_f32(b, &mut off),
                maxx: rd_f32(b, &mut off),
                miny: rd_f32(b, &mut off),
                maxy: rd_f32(b, &mut off),
                advance: rd_f32(b, &mut off),
            });
        }
        Some(BitmapFont {
            info: FontInfo {
                smooth_pixels,
                min_y,
                max_y,
                atlas_width,
                atlas_height,
            },
            spans,
            glyphs,
        })
    }

    /// `LookupGlyph(codepoint)` — binary search over spans then index into the
    /// glyph table (`gl_resources.cpp:37-60`). `None` for uncovered codepoints.
    pub fn lookup(&self, codepoint: u32) -> Option<&Glyph> {
        // upper_bound: first span whose `end` > codepoint.
        // spans are sorted ascending; use partition_point.
        let i = self.spans.partition_point(|s| s.end <= codepoint);
        if i < self.spans.len() {
            let span = &self.spans[i];
            if span.start <= codepoint {
                let index = (codepoint - span.start + span.cumulative) as usize;
                return self.glyphs.get(index);
            }
        }
        None
    }

    /// Glyph used as a fallback (`'?'`), matching `drawBitmapChar`.
    pub fn fallback(&self) -> &Glyph {
        self.lookup('?' as u32).expect("'?' present in atlas")
    }

    pub fn glyph_count(&self) -> usize {
        self.glyphs.len()
    }
    pub fn span_count(&self) -> usize {
        self.spans.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_builtin() {
        let f = BitmapFont::builtin();
        // From gen-glow-assets.py: 89 spans, 1217 glyphs.
        assert_eq!(f.span_count(), 89);
        assert_eq!(f.glyph_count(), 1217);
        // font_information = { 1, -8.16f, 39.84f }
        assert_eq!(f.info.smooth_pixels, 1);
        assert!((f.info.min_y - (-8.16)).abs() < 1e-3);
        assert!((f.info.max_y - 39.84).abs() < 1e-3);
        assert_eq!(f.info.atlas_width, 1024);
        assert_eq!(f.info.atlas_height, 1024);
    }

    #[test]
    fn first_glyph_is_codepoint_33() {
        // First span is { 33, 127, 0 } — codepoint 33 ('!') maps to glyph 0,
        // whose record (bitmap_font_desc.c:101) is
        // { 129, 991, 9, 33, 8.6880f, 15.1200f, -0.5760f, 29.7120f, 24.0000f }.
        let f = BitmapFont::builtin();
        let g = f.lookup(33).expect("codepoint 33 present");
        assert_eq!((g.atlas_x, g.atlas_y, g.atlas_w, g.atlas_h), (129, 991, 9, 33));
        assert!((g.minx - 8.6880).abs() < 1e-3);
        assert!((g.maxx - 15.1200).abs() < 1e-3);
        assert!((g.miny - (-0.5760)).abs() < 1e-3);
        assert!((g.maxy - 29.7120).abs() < 1e-3);
        assert!((g.advance - 24.0).abs() < 1e-3);
    }

    #[test]
    fn ascii_letters_resolve_and_advance() {
        let f = BitmapFont::builtin();
        for c in ['A', 'a', 'z', '0', '(', '_', '?'] {
            let g = f.lookup(c as u32);
            assert!(g.is_some(), "codepoint {c} should resolve");
            assert!(g.unwrap().advance > 0.0);
        }
        // below the first span (space=32) is not in the atlas
        assert!(f.lookup(32).is_none());
    }

    #[test]
    fn atlas_bytes_present() {
        assert_eq!(assets::FONT_ATLAS.len(), 1024 * 1024 * 3);
    }
}
