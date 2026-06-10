//! Ported from `qa/tests/common/test_markup_parser.cpp` (suite MarkupParser).

use kicad_math::eda_angle::ANGLE_0;
use kicad_math::vector2d::Vector2I;

use kicad_font::font::Font;
use kicad_font::markup_parser::{MarkupNode, MarkupParser};
use kicad_font::stroke_font::StrokeFont;

fn node_to_string(node: &MarkupNode, out: &mut String) {
    out.push_str(" {");

    if node.is_overbar() {
        out.push_str("OVER");
    }
    if node.is_subscript() {
        out.push_str("SUB");
    }
    if node.is_superscript() {
        out.push_str("SUP");
    }

    if node.has_content() {
        out.push('\'');
        out.push_str(node.string());
        out.push('\'');
    }

    for c in &node.children {
        node_to_string(c, out);
    }

    out.push_str("} ");
}

/// `BOOST_AUTO_TEST_CASE( Parse )`
#[test]
fn parse() {
    let cases: Vec<(&str, &str)> = vec![
        ("A normal string", " { {'A normal string'} } "),
        ("_{A subscript String}", " { {SUB {'A subscript String'} } } "),
        ("^{A superscript String}", " { {SUP {'A superscript String'} } } "),
        ("~{An overbar String}", " { {OVER {'An overbar String'} } } "),
        ("~{An incomplete markup", " { {'~{An incomplete markup'} } "),
        ("A string ~{overbar}", " { {'A string '}  {OVER {'overbar'} } } "),
        ("A string ~{incomplete markup", " { {'A string ~{incomplete markup'} } "),
        (
            "A string ~{overbar} ~{incomplete markup",
            " { {'A string '}  {OVER {'overbar'} }  {' ~{incomplete markup'} } ",
        ),
        (
            "A string ~{incomplete markup ~{overbar}",
            " { {'A string ~{incomplete markup '}  {OVER {'overbar'} } } ",
        ),
    ];

    for (input, expected) in cases {
        let root = MarkupParser::new(input).parse();

        let mut result = String::new();
        node_to_string(&root, &mut result);

        assert_eq!(result, expected, "input: {input:?}");
    }
}

/// `BOOST_AUTO_TEST_CASE( OverbarMultipleSpacesWidth )`
///
/// Verify that LinebreakText preserves multiple spaces inside overbar markup
/// and that the overbar word receives a nonzero width so line-wrapping
/// accounts for it. Regression test for
/// https://gitlab.com/kicad/code/kicad/-/issues/22913
#[test]
fn overbar_multiple_spaces_width() {
    let font = StrokeFont::load_font("").expect("default font");

    let glyph_size = Vector2I::new(1000, 1000);
    let zero = Vector2I::new(0, 0);

    // Measure the width of a single space for reference
    let space_width = font
        .get_text_as_glyphs(None, None, " ", glyph_size, zero, ANGLE_0, false, zero, 0)
        .x;

    assert!(space_width > 0);

    // Measure the width of 5 spaces
    let five_space_width = font
        .get_text_as_glyphs(None, None, "     ", glyph_size, zero, ANGLE_0, false, zero, 0)
        .x;

    assert!(five_space_width > space_width);

    // Verify that LinebreakText preserves overbar with multiple spaces
    let wide_column = 100000;

    let cases: Vec<(&str, &str)> = vec![
        ("~{     }", "~{     }"),
        ("A ~{     }", "A ~{     }"),
        ("A ~{  B  }", "A ~{  B  }"),
        ("~{     } end", "~{     } end"),
        ("/~{     }", "/~{     }"),
        ("_{     }", "_{     }"),
        ("^{     }", "^{     }"),
    ];

    for (input, expected) in cases {
        let mut text = input.to_string();
        font.linebreak_text(&mut text, wide_column, glyph_size, 0, false, false);
        assert_eq!(text, expected, "input: {input:?}");
    }
}

/// Extra (not in the C++ suite): edge cases pinned to PEGTL semantics.
#[test]
fn parse_edge_cases() {
    let cases: Vec<(&str, &str)> = vec![
        // Empty braces: the markup rule matches, but parse_tree's
        // discard_empty drops the childless node.
        ("~{}", " {} "),
        ("A~{}B", " { {'A'}  {'B'} } "),
        // Nested markup
        ("~{A_{B}}", " { {OVER {'A'}  {SUB {'B'} } } } "),
        // Escape sequence: literal braces survive inside markup content
        ("~{A{micro}B}", " { {OVER {'A{micro}B'} } } "),
        // URLs
        (
            "see http://kicad.org now",
            " { {'see '}  {'http://kicad.org'}  {' now'} } ",
        ),
        ("https://x", " { {'https://x'} } "),
        // An URL with no body is plain text
        ("http:// ", " { {'http:// '} } "),
    ];

    for (input, expected) in cases {
        let root = MarkupParser::new(input).parse();
        let mut result = String::new();
        node_to_string(&root, &mut result);
        assert_eq!(result, expected, "input: {input:?}");
    }
}
