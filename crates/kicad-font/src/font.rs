//! Ported from `include/font/font.h` and `common/font/font.cpp`
//! (`KIFONT::FONT` base class and the static text-layout machinery).
//!
//! Omitted: everything that needs a `KIGFX::GAL` (`Draw`, `drawSingleLineText`
//! rendering path), the font cache (`GetFont`/`s_fontMap`, needs
//! `OUTLINE_FONT`), and the markup parse-tree LRU cache (a pure performance
//! optimization).

use kicad_math::box2::Box2I;
use kicad_math::eda_angle::{EdaAngle, ANGLE_0};
use kicad_math::vector2d::{Vector2D, Vector2I};

use crate::font_metrics::FontMetrics;
use crate::glyph::{Glyph, StrokeGlyph};
use crate::markup_parser::{MarkupNode, MarkupParser};
use crate::text_attributes::{GrTextHAlign, GrTextVAlign, TextAttributes};

/// `TEXT_STYLE` flag bits (font.h:45-53).
pub mod text_style {
    pub const BOLD: u32 = 1;
    pub const ITALIC: u32 = 1 << 1;
    pub const SUBSCRIPT: u32 = 1 << 2;
    pub const SUPERSCRIPT: u32 = 1 << 3;
    pub const OVERBAR: u32 = 1 << 4;
    pub const UNDERLINE: u32 = 1 << 5;
}

/// `TEXT_STYLE_FLAGS`
pub type TextStyleFlags = u32;

/// Tilt factor for italic style (the scaling factor on dY relative coordinates
/// to give a tilted shape) — font.h:62.
pub const ITALIC_TILT: f64 = 1.0 / 8.0;

/// The "official" name of the KiCad stroke font (font/kicad_font_name.h).
pub const KICAD_FONT_NAME: &str = "KiCad Font";

/// `IsBold( TEXT_STYLE_FLAGS )`
pub fn is_bold(flags: TextStyleFlags) -> bool {
    flags & text_style::BOLD != 0
}

/// `IsItalic( TEXT_STYLE_FLAGS )`
pub fn is_italic(flags: TextStyleFlags) -> bool {
    flags & text_style::ITALIC != 0
}

/// `IsSuperscript( TEXT_STYLE_FLAGS )`
pub fn is_superscript(flags: TextStyleFlags) -> bool {
    flags & text_style::SUPERSCRIPT != 0
}

/// `IsSubscript( TEXT_STYLE_FLAGS )`
pub fn is_subscript(flags: TextStyleFlags) -> bool {
    flags & text_style::SUBSCRIPT != 0
}

/// `wxStringSplit( aText, aStrings, '\n' )` — `common/string_utils.cpp:1402`.
///
/// Splits on the given char; a trailing empty fragment is *not* returned.
pub fn wx_string_split(text: &str, splitter: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut tmp = String::new();

    for c in text.chars() {
        if c == splitter {
            out.push(std::mem::take(&mut tmp));
        } else {
            tmp.push(c);
        }
    }

    if !tmp.is_empty() {
        out.push(tmp);
    }

    out
}

/// `FONT::IsStroke( const wxString& )` — true for the KiCad stroke font name.
///
/// NOTE(kicad parity): the C++ also accepts the translated string
/// `_( "Default Font" )`; we only match the untranslated form.
pub fn is_stroke_font_name(font_name: &str) -> bool {
    font_name == "Default Font" || font_name == KICAD_FONT_NAME
}

/// Result of [`Font::get_line_positions`].
pub struct LinePositions {
    /// `aTextLines` — the text split into lines.
    pub lines: Vec<String>,
    /// `aPositions` — the draw position of each line.
    pub positions: Vec<Vector2I>,
    /// `aExtents` — the bounding-box extent of each line.
    pub extents: Vec<Vector2I>,
}

/// `KIFONT::FONT` — abstract base for stroke and (future) outline fonts.
///
/// The pure-virtual C++ interface maps to required methods; the static
/// layout machinery of `font.cpp` maps to provided methods.
pub trait Font {
    /// `FONT::GetName`
    fn name(&self) -> &str;

    /// `FONT::IsStroke()`
    fn is_stroke(&self) -> bool {
        false
    }

    /// `FONT::IsOutline()`
    fn is_outline(&self) -> bool {
        false
    }

    /// `FONT::IsBold()`
    fn is_bold(&self) -> bool {
        false
    }

    /// `FONT::IsItalic()`
    fn is_italic(&self) -> bool {
        false
    }

    /// `FONT::GetInterline` — distance between baselines of two lines of text.
    fn get_interline(&self, glyph_height: f64, metrics: &FontMetrics) -> f64;

    /// `FONT::GetTextAsGlyphs` — convert a text run to an array of `GLYPH`s.
    ///
    /// Returns the text cursor position after this text.
    #[allow(clippy::too_many_arguments)]
    fn get_text_as_glyphs(
        &self,
        bbox: Option<&mut Box2I>,
        glyphs: Option<&mut Vec<Glyph>>,
        text: &str,
        size: Vector2I,
        position: Vector2I,
        angle: EdaAngle,
        mirror: bool,
        origin: Vector2I,
        text_style: TextStyleFlags,
    ) -> Vector2I;

    /// `FONT::linesCount`
    fn lines_count(&self, text: &str) -> usize {
        if text.is_empty() {
            0
        } else {
            // aText.end() - 1 skips a newline potentially at the end
            let chars: Vec<char> = text.chars().collect();
            chars[..chars.len() - 1].iter().filter(|&&c| c == '\n').count() + 1
        }
    }

    /// `FONT::getLinePositions` (`common/font/font.cpp:181`) — multiline
    /// layout: line splitting, interline spacing, and alignment offsets.
    fn get_line_positions(
        &self,
        text: &str,
        position: Vector2I,
        attrs: &TextAttributes,
        metrics: &FontMetrics,
    ) -> LinePositions {
        let lines = wx_string_split(text, '\n');
        let line_count = lines.len();

        let mut positions = Vec::with_capacity(line_count);
        let mut extents = Vec::with_capacity(line_count);

        // int interline = GetInterline(...) * aAttrs.m_LineSpacing;  (truncates)
        let interline =
            (self.get_interline(attrs.size.y as f64, metrics) * attrs.line_spacing) as i32;
        let mut height: i32 = 0;

        for (i, line) in lines.iter().enumerate() {
            let pos = Vector2I::new(position.x, position.y + i as i32 * interline);
            let end = self.bounding_box_single_line(None, line, pos, attrs.size, attrs.italic, metrics);
            let bbox = end - pos;

            extents.push(bbox);

            if i == 0 {
                // 1.17 is a fudge to match 6.0 positioning (int += double truncates)
                height = (height as f64 + attrs.size.y as f64 * 1.17) as i32;
            } else {
                height += interline;
            }
        }

        let mut offset = Vector2I::new(0, 0);
        offset.y += attrs.size.y;

        if self.is_stroke() {
            // Fudge factors to match 6.0 positioning (int +=/-= double truncates)
            offset.x = (offset.x as f64 + attrs.stroke_width as f64 / 1.52) as i32;
            offset.y = (offset.y as f64 - attrs.stroke_width as f64 * 0.052) as i32;
        }

        match attrs.valign {
            GrTextVAlign::Top => {}
            GrTextVAlign::Center => offset.y -= height / 2,
            GrTextVAlign::Bottom => offset.y -= height,
            GrTextVAlign::Indeterminate => {} // wxFAIL in C++, then no offset
        }

        for (i, line_size) in extents.iter().enumerate() {
            let mut line_offset = offset;

            line_offset.y += i as i32 * interline;

            match attrs.halign {
                GrTextHAlign::Left => {}
                GrTextHAlign::Center => line_offset.x = -line_size.x / 2,
                GrTextHAlign::Right => line_offset.x = -(line_size.x + offset.x),
                GrTextHAlign::Indeterminate => {} // wxFAIL in C++, then no offset
            }

            positions.push(position + line_offset);
        }

        LinePositions { lines, positions, extents }
    }

    /// `FONT::drawMarkup` (`common/font/font.cpp:392`, free helper at `:280`)
    /// — parse `text` as markup and lay out every node.
    ///
    /// Returns the position of the cursor for drawing the next substring.
    #[allow(clippy::too_many_arguments)]
    fn draw_markup(
        &self,
        bounding_box: Option<&mut Box2I>,
        glyphs: Option<&mut Vec<Glyph>>,
        text: &str,
        position: Vector2I,
        size: Vector2I,
        angle: EdaAngle,
        mirror: bool,
        origin: Vector2I,
        text_style: TextStyleFlags,
        metrics: &FontMetrics,
    ) -> Vector2I {
        let root = MarkupParser::new(text).parse();

        draw_markup_node(
            bounding_box,
            glyphs,
            &root,
            position,
            self,
            size,
            angle,
            mirror,
            origin,
            text_style,
            metrics,
        )
    }

    /// `FONT::boundingBoxSingleLine` (`common/font/font.cpp:481`).
    fn bounding_box_single_line(
        &self,
        bbox: Option<&mut Box2I>,
        text: &str,
        position: Vector2I,
        size: Vector2I,
        italic: bool,
        metrics: &FontMetrics,
    ) -> Vector2I {
        let mut style: TextStyleFlags = 0;

        if italic {
            style |= text_style::ITALIC;
        }

        self.draw_markup(
            bbox,
            None,
            text,
            position,
            size,
            ANGLE_0,
            false,
            Vector2I::new(0, 0),
            style,
            metrics,
        )
    }

    /// `FONT::StringBoundaryLimits` (`common/font/font.cpp:451`) — the
    /// bounding-box size of all shapes of a (single-line, possibly marked-up)
    /// text.
    fn string_boundary_limits(
        &self,
        text: &str,
        size: Vector2I,
        thickness: i32,
        bold: bool,
        italic: bool,
        metrics: &FontMetrics,
    ) -> Vector2I {
        let mut bounding_box = Box2I::default();
        let mut style: TextStyleFlags = 0;

        if bold {
            style |= text_style::BOLD;
        }

        if italic {
            style |= text_style::ITALIC;
        }

        self.draw_markup(
            Some(&mut bounding_box),
            None,
            text,
            Vector2I::new(0, 0),
            size,
            ANGLE_0,
            false,
            Vector2I::new(0, 0),
            style,
            metrics,
        );

        if self.is_stroke() {
            // Inflate by a bit more than thickness/2 to catch diacriticals,
            // descenders, etc.
            bounding_box.inflate(kicad_math::util::kiround_i32(thickness as f64 * 1.5));
        }

        let sz = bounding_box.get_size();
        Vector2I::new(sz.x as i32, sz.y as i32)
    }

    /// `FONT::wordbreakMarkup` (`common/font/font.cpp:599`, free helper at
    /// `:503`) — break marked-up text into "words" with their widths.
    fn wordbreak_markup(
        &self,
        text: &str,
        size: Vector2I,
        text_style: TextStyleFlags,
    ) -> Vec<(String, i32)> {
        let root = MarkupParser::new(text).parse();
        let mut words = Vec::new();

        wordbreak_markup_node(&mut words, &root, self, size, text_style, false);

        words
    }

    /// `FONT::LinebreakText` (`common/font/font.cpp:609`) — insert `\n`
    /// characters so no line is wider than `column_width`.
    fn linebreak_text(
        &self,
        text: &mut String,
        column_width: i32,
        size: Vector2I,
        thickness: i32,
        bold: bool,
        italic: bool,
    ) {
        let mut style: TextStyleFlags = 0;

        if bold {
            style |= text_style::BOLD;
        }

        if italic {
            style |= text_style::ITALIC;
        }

        let space_width = self
            .get_text_as_glyphs(
                None,
                None,
                " ",
                size,
                Vector2I::new(0, 0),
                ANGLE_0,
                false,
                Vector2I::new(0, 0),
                style,
            )
            .x;

        let text_lines = wx_string_split(text, '\n');

        text.clear();

        for (ii, line) in text_lines.iter().enumerate() {
            let markup = self.wordbreak_markup(line, size, style);
            let mut words: Vec<(String, i32)> = Vec::new();

            for (run, run_width) in markup {
                match words.last_mut() {
                    Some(last) if !last.0.ends_with(' ') => {
                        last.0 += &run;
                        last.1 += run_width;
                    }
                    _ => words.push((run, run_width)),
                }
            }

            let mut bury_mode = false;
            let mut line_width: i32 = 0;
            let mut pending_spaces = String::new();

            for (word, word_width) in &words {
                let mut pending_space_width = pending_spaces.chars().count() as i32 * space_width;
                let overflow =
                    line_width + pending_space_width + word_width > column_width - thickness;

                if overflow && !pending_spaces.is_empty() {
                    text.push('\n');
                    line_width = 0;
                    pending_spaces.clear();
                    pending_space_width = 0;
                    bury_mode = true;
                }

                if word == " " {
                    pending_spaces.push_str(word);
                } else {
                    if bury_mode {
                        bury_mode = false;
                    } else {
                        text.push_str(&pending_spaces);
                        line_width += pending_space_width;
                    }

                    if word.ends_with(' ') {
                        text.push_str(&word[..word.len() - 1]);
                        pending_spaces = " ".to_string();
                    } else {
                        text.push_str(word);
                        pending_spaces.clear();
                    }

                    line_width += word_width;
                }
            }

            // Add the newlines back onto the string
            if ii != text_lines.len() - 1 {
                text.push('\n');
            }
        }
    }
}

/// Free-function `drawMarkup` (`common/font/font.cpp:280`).
///
/// Recursive layout of one markup node: propagates sub/superscript style,
/// merges bounding boxes and emits overbar/underline bar glyphs.
#[allow(clippy::too_many_arguments)]
fn draw_markup_node<F: Font + ?Sized>(
    mut bounding_box: Option<&mut Box2I>,
    mut glyphs: Option<&mut Vec<Glyph>>,
    node: &MarkupNode,
    position: Vector2I,
    font: &F,
    size: Vector2I,
    angle: EdaAngle,
    mirror: bool,
    origin: Vector2I,
    text_style: TextStyleFlags,
    metrics: &FontMetrics,
) -> Vector2I {
    let mut next_position = position;
    let mut draw_underline = false;
    let mut draw_overbar = false;

    let mut style = text_style;

    if !node.is_root() {
        if node.is_subscript() {
            style |= text_style::SUBSCRIPT;
        } else if node.is_superscript() {
            style |= text_style::SUPERSCRIPT;
        }

        if node.is_overbar() {
            draw_overbar = true;
        }

        if text_style & text_style::UNDERLINE != 0 {
            draw_underline = true;
        }

        if node.has_content() {
            let mut bbox = Box2I::default();

            next_position = font.get_text_as_glyphs(
                Some(&mut bbox),
                glyphs.as_deref_mut(),
                node.string(),
                size,
                next_position,
                angle,
                mirror,
                origin,
                style,
            );

            if let Some(bounding_box) = bounding_box.as_deref_mut() {
                bounding_box.merge(&bbox);
            }
        }
    }

    for child in &node.children {
        next_position = draw_markup_node(
            bounding_box.as_deref_mut(),
            glyphs.as_deref_mut(),
            child,
            next_position,
            font,
            size,
            angle,
            mirror,
            origin,
            style,
            metrics,
        );
    }

    if draw_underline {
        // Shorten the bar a little so its rounded ends don't make it over-long
        let bar_trim = size.x as f64 * 0.1;
        let bar_offset = metrics.get_underline_vertical_position(size.y as f64);

        let bar_start = Vector2D::new(position.x as f64 + bar_trim, position.y as f64 - bar_offset);
        let bar_end =
            Vector2D::new(next_position.x as f64 - bar_trim, next_position.y as f64 - bar_offset);

        if let Some(glyphs) = glyphs.as_deref_mut() {
            let mut bar_glyph = StrokeGlyph::new();

            bar_glyph.add_point(bar_start);
            bar_glyph.add_point(bar_end);
            bar_glyph.finalize();

            glyphs.push(Glyph::Stroke(bar_glyph.transform(
                Vector2D::new(1.0, 1.0),
                Vector2I::new(0, 0),
                0.0,
                angle,
                mirror,
                origin,
            )));
        }
    }

    if draw_overbar {
        // Shorten the bar a little so its rounded ends don't make it over-long
        let bar_trim = size.x as f64 * 0.1;
        let bar_offset = metrics.get_overbar_vertical_position(size.y as f64);

        let bar_start = Vector2D::new(position.x as f64 + bar_trim, position.y as f64 - bar_offset);
        let bar_end =
            Vector2D::new(next_position.x as f64 - bar_trim, next_position.y as f64 - bar_offset);

        if let Some(glyphs) = glyphs {
            let mut bar_glyph = StrokeGlyph::new();

            bar_glyph.add_point(bar_start);
            bar_glyph.add_point(bar_end);
            bar_glyph.finalize();

            glyphs.push(Glyph::Stroke(bar_glyph.transform(
                Vector2D::new(1.0, 1.0),
                Vector2I::new(0, 0),
                0.0,
                angle,
                mirror,
                origin,
            )));
        }
    }

    next_position
}

/// `wxStringTokenizer( text, " ", wxTOKEN_RET_DELIMS )` — tokens are returned
/// with their trailing delimiter; empty tokens between consecutive delimiters
/// become bare delimiter tokens; a trailing empty token is dropped.
fn tokenize_ret_delims(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();

    for c in text.chars() {
        current.push(c);

        if c == ' ' {
            tokens.push(std::mem::take(&mut current));
        }
    }

    if !current.is_empty() {
        tokens.push(current);
    }

    tokens
}

/// `wxString::Trim()` — strip trailing whitespace.
fn wx_trim_right(s: &str) -> &str {
    s.trim_end_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c'])
}

/// Free-function `wordbreakMarkup` (`common/font/font.cpp:503`).
///
/// A "word" is EITHER a run of marked-up text (subscript, superscript or
/// overbar) OR a run of non-marked-up text separated by spaces.
fn wordbreak_markup_node<F: Font + ?Sized>(
    words: &mut Vec<(String, i32)>,
    node: &MarkupNode,
    font: &F,
    size: Vector2I,
    text_style: TextStyleFlags,
    inside_markup: bool,
) {
    let mut style = text_style;

    if !node.is_root() {
        let mut escape_char = '\0';

        if node.is_subscript() {
            escape_char = '_';
            style = text_style::SUBSCRIPT;
        } else if node.is_superscript() {
            escape_char = '^';
            style = text_style::SUPERSCRIPT;
        }

        if node.is_overbar() {
            escape_char = '~';
            style |= text_style::OVERBAR;
        }

        if escape_char != '\0' {
            let mut word = format!("{escape_char}{{");
            let mut width: i32 = 0;

            if node.has_content() {
                let next = font.get_text_as_glyphs(
                    None,
                    None,
                    node.string(),
                    size,
                    Vector2I::new(0, 0),
                    ANGLE_0,
                    false,
                    Vector2I::new(0, 0),
                    style,
                );
                word += node.string();
                width += next.x;
            }

            let mut child_words: Vec<(String, i32)> = Vec::new();

            for child in &node.children {
                wordbreak_markup_node(&mut child_words, child, font, size, style, true);
            }

            for (child_word, child_width) in child_words {
                word += &child_word;
                width += child_width;
            }

            word += "}";
            words.push((word, width));
            return;
        } else if inside_markup {
            // Inside a markup node, preserve the content verbatim (no
            // tokenization); wxStringTokenizer collapses consecutive spaces,
            // which corrupts content like ~{     } where spaces are
            // intentional.
            let content = node.string();
            let w = font
                .get_text_as_glyphs(
                    None,
                    None,
                    content,
                    size,
                    Vector2I::new(0, 0),
                    ANGLE_0,
                    false,
                    Vector2I::new(0, 0),
                    style,
                )
                .x;

            words.push((content.to_string(), w));
        } else {
            let text_run = node.string();

            for word in tokenize_ret_delims(text_run) {
                let chars = wx_trim_right(&word);
                let measured = if chars.is_empty() { word.as_str() } else { chars };

                let w = font
                    .get_text_as_glyphs(
                        None,
                        None,
                        measured,
                        size,
                        Vector2I::new(0, 0),
                        ANGLE_0,
                        false,
                        Vector2I::new(0, 0),
                        style,
                    )
                    .x;

                words.push((word.clone(), w));
            }
        }
    }

    for child in &node.children {
        wordbreak_markup_node(words, child, font, size, style, inside_markup);
    }
}
