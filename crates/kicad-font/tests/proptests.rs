//! Property tests:
//! 1. the markup parser never panics on arbitrary strings (and yields a root);
//! 2. plain-text layout produces monotonically advancing x positions.

use proptest::prelude::*;

use kicad_math::box2::Box2I;
use kicad_math::eda_angle::ANGLE_0;
use kicad_math::vector2d::Vector2I;

use kicad_font::font::Font;
use kicad_font::markup_parser::MarkupParser;
use kicad_font::stroke_font::StrokeFont;

proptest! {
    /// MARKUP_PARSER::Parse is total on (valid UTF-8) strings.
    #[test]
    fn markup_parser_never_panics(input in "\\PC*") {
        let root = MarkupParser::new(&input).parse();
        prop_assert!(root.is_root());
    }

    /// Markup-ish strings (the operators appear far more often than in fully
    /// random input) also never panic, and leaf content never exceeds the
    /// input length.
    #[test]
    fn markup_parser_never_panics_markupish(
        input in "[ab \\^_~{}]{0,40}"
    ) {
        let root = MarkupParser::new(&input).parse();
        prop_assert!(root.is_root());

        fn content_len(node: &kicad_font::markup_parser::MarkupNode) -> usize {
            node.content.as_deref().map_or(0, str::len)
                + node.children.iter().map(content_len).sum::<usize>()
        }

        prop_assert!(content_len(&root) <= input.len());
    }

    /// Laying out printable-ASCII text (no tabs) advances the cursor
    /// strictly monotonically, glyph by glyph.
    #[test]
    fn layout_x_positions_advance(text in "[ -~]{1,40}") {
        let font = StrokeFont::load_font("").expect("default font");
        let size = Vector2I::new(1000, 1000);
        let zero = Vector2I::new(0, 0);

        let mut cursor = Vector2I::new(0, 0);
        let mut prev_x = cursor.x;

        for c in text.chars() {
            let mut buf = [0u8; 4];
            let s: &str = c.encode_utf8(&mut buf);

            cursor = font.get_text_as_glyphs(
                None, None, s, size, cursor, ANGLE_0, false, zero, 0,
            );

            prop_assert!(cursor.x > prev_x, "char {c:?} did not advance");
            prev_x = cursor.x;
        }

        // The whole-string layout must land on the same cursor.
        let whole = font.get_text_as_glyphs(
            None, None, &text, size, zero, ANGLE_0, false, zero, 0,
        );
        prop_assert_eq!(whole.x, cursor.x);
    }

    /// The bounding box width equals the cursor advance minus the inter-char
    /// allowance, for any printable text.
    #[test]
    fn bbox_tracks_cursor(text in "[ -~]{1,40}") {
        let font = StrokeFont::load_font("").expect("default font");
        let size = Vector2I::new(1000, 1000);
        let zero = Vector2I::new(0, 0);

        let mut bbox = Box2I::default();
        let end = font.get_text_as_glyphs(
            Some(&mut bbox), None, &text, size, zero, ANGLE_0, false, zero, 0,
        );

        // INTER_CHAR = 0.2 (stroke_font.cpp:209): KiROUND(1000 * 0.2) = 200
        prop_assert_eq!(bbox.get_end().x, end.x - 200);
        prop_assert_eq!(bbox.get_height(), 1000);
    }
}
