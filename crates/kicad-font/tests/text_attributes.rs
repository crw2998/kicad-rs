//! Ported from `qa/tests/common/test_text_attributes.cpp` (suite
//! TextAttributes, case Compare).
//!
//! Deviations from the C++ test: the `std::hash` checks are skipped (no
//! ported hasher) and the `m_Color` steps are skipped (colors are not ported
//! in this crate). `m_Font` is exercised through `font_name`, which is what
//! the C++ `Compare` uses.

use kicad_font::font::KICAD_FONT_NAME;
use kicad_font::text_attributes::{GrTextHAlign, GrTextVAlign, TextAttributes};
use kicad_math::eda_angle::EdaAngle;

#[test]
fn compare() {
    let mut a = TextAttributes::default();
    let mut b = TextAttributes::default();

    assert_eq!(a, b);

    // a.m_Font = KIFONT::FONT::GetFont() — the default font is the KiCad
    // stroke font, whose name is "KiCad Font".
    a.font_name = KICAD_FONT_NAME.to_string();
    assert!(a > b);

    a.font_name = String::new();
    b.font_name = KICAD_FONT_NAME.to_string();
    assert!(a < b);

    b.font_name = String::new();
    a.halign = GrTextHAlign::Right;
    assert!(a > b);

    a.halign = GrTextHAlign::Center;
    b.halign = GrTextHAlign::Right;
    assert!(a < b);

    b.halign = GrTextHAlign::Center;
    a.valign = GrTextVAlign::Bottom;
    assert!(a > b);

    a.valign = GrTextVAlign::Center;
    b.valign = GrTextVAlign::Bottom;
    assert!(a < b);

    b.valign = GrTextVAlign::Center;
    a.angle = EdaAngle::from_degrees(90.0);
    assert!(a > b);

    a.angle = EdaAngle::from_degrees(0.0);
    b.angle = EdaAngle::from_degrees(90.0);
    assert!(a < b);

    b.angle = EdaAngle::from_degrees(0.0);
    a.stroke_width = 1;
    assert!(a > b);

    a.stroke_width = 0;
    b.stroke_width = 1;
    assert!(a < b);

    b.stroke_width = 0;
    a.italic = true;
    assert!(a > b);

    a.italic = false;
    b.italic = true;
    assert!(a < b);

    b.italic = false;
    a.bold = true;
    assert!(a > b);

    a.bold = false;
    b.bold = true;
    assert!(a < b);

    b.bold = false;
    a.underlined = true;
    assert!(a > b);

    a.underlined = false;
    b.underlined = true;
    assert!(a < b);

    b.underlined = false;
    a.mirrored = true;
    assert!(a > b);

    a.mirrored = false;
    b.mirrored = true;
    assert!(a < b);

    b.mirrored = false;
    b.multiline = false;
    assert!(a > b);

    b.multiline = true;
    a.multiline = false;
    assert!(a < b);

    a.multiline = true;
    a.size.x = 1;
    assert!(a > b);

    a.size.x = 0;
    b.size.x = 1;
    assert!(a < b);

    b.size.x = 0;
    a.keep_upright = true;
    assert!(a > b);

    a.keep_upright = false;
    b.keep_upright = true;
    assert!(a < b);

    b.keep_upright = false;
    assert_eq!(a, b);
}
