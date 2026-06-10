//! Golden regression tests for the DRC-relevant text metrics.
//!
//! The expected integers were derived independently (tools/derive_goldens.py)
//! by hand-tracing the C++ arithmetic:
//! - `STROKE_FONT::GetTextAsGlyphs`  common/font/stroke_font.cpp:202-291
//!   (TAB_WIDTH/INTER_CHAR/SUPER_SUB_SIZE_MULTIPLIER/SUPER_HEIGHT_OFFSET/
//!   SUB_HEIGHT_OFFSET at :208-212, cursor math at :230-281, bbox at :283-288)
//! - free `drawMarkup`               common/font/font.cpp:280-389
//! - `FONT::StringBoundaryLimits`    common/font/font.cpp:451-478
//!   (stroke inflate `KiROUND(aThickness * 1.5)` at :470)
//! - `FONT::getLinePositions`        common/font/font.cpp:181-247
//!   (interline at :190, 1.17 height fudge at :203, stroke-width fudges
//!   /1.52 and *0.052 at :214-215, alignment offsets at :218-243)
//! - `STROKE_FONT::GetInterline`     common/font/stroke_font.cpp:194-199
//!   (METRICS::m_InterlinePitch 1.68 * LEGACY_FACTOR 0.9583)

use kicad_math::vector2d::Vector2I;

use kicad_font::font::Font;
use kicad_font::font_metrics::FontMetrics;
use kicad_font::stroke_font::StrokeFont;
use kicad_font::text_attributes::{GrTextHAlign, GrTextVAlign, TextAttributes};

fn font() -> StrokeFont {
    StrokeFont::load_font("").expect("default font")
}

#[test]
fn string_boundary_limits_goldens() {
    let font = font();
    let metrics = FontMetrics::default();
    let size = Vector2I::new(1000, 1000);

    // (text, thickness, bold, italic) -> (width, height)
    type BoundaryCase = (&'static str, i32, bool, bool, (i32, i32));
    let cases: Vec<BoundaryCase> = vec![
        // 'H'+'e'+'l'+'l'+'o' advances: 1048+857+524+524+905 = 3858,
        // minus KiROUND(0.2*1000) inter-char = 3658; height = |0 - 1000|.
        ("Hello", 0, false, false, (3658, 1000)),
        // Same box inflated by KiROUND(200*1.5) = 300 on all sides.
        ("Hello", 200, false, false, (4258, 1600)),
        // Italic tilt affects glyph shapes only, not the cursor-based bbox.
        ("Hello", 0, false, true, (3658, 1000)),
        // Bold affects only the (caller-supplied) pen thickness:
        // inflate by KiROUND(250*1.5) = 375.
        ("Hello", 250, true, false, (4408, 1750)),
        // Subscript run at 0.8 size, cursor.y +(int)(800*0.15) = +120;
        // sub bbox end y = (int)(120-800) = -680 merges inside V's box.
        ("V_{REF}", 0, false, false, (2907, 1000)),
        // Superscript: cursor.y -(int)(800*0.35) = -280; bbox end y =
        // -280-800 = -1080.
        ("e^{ipi}", 0, false, false, (2183, 1080)),
        // The overbar bar itself is glyph-only; bbox comes from "OVER".
        ("~{OVER}", 0, false, false, (3610, 1000)),
        // space advance = KiROUND(1000 * 16/21) = 762.
        ("x y", 0, false, false, (2134, 1000)),
        // Tab: char_count -> 3, new_cursor = (int)(3000 + 1000*16/21) = 3761.
        ("A\tB", 0, false, false, (4561, 1000)),
    ];

    for (text, thickness, bold, italic, expected) in cases {
        let result = font.string_boundary_limits(text, size, thickness, bold, italic, &metrics);
        assert_eq!(
            (result.x, result.y),
            expected,
            "string_boundary_limits({text:?}, t={thickness}, b={bold}, i={italic})"
        );
    }
}

#[test]
fn interline_golden() {
    let font = font();
    let metrics = FontMetrics::default();

    // 1000 * 1.68 * 0.9583 = 1609.944
    assert_eq!(font.get_interline(1000.0, &metrics), 1609.944);
}

#[test]
fn get_line_positions_goldens() {
    let font = font();
    let metrics = FontMetrics::default();

    let mut attrs = TextAttributes {
        size: Vector2I::new(1000, 1000),
        stroke_width: 120,
        ..Default::default()
    };

    let text = "AB\nCD\nEF";
    let position = Vector2I::new(10000, 20000);

    // Derived: interline = (int)(1609.944 * 1.0) = 1609;
    // height = (int)(1000*1.17) + 2*1609 = 1170 + 3218 = 4388;
    // offset.x = (int)(120/1.52) = 78; offset.y = (int)(1000 - 120*0.052) = 993.
    // Line extents (x): "AB" 857+1000 = 1857; "CD" 1000+1000 = 2000;
    //                   "EF" 905+857 = 1762. Extents y always 0.
    type AlignCase = (GrTextHAlign, GrTextVAlign, [(i32, i32); 3]);
    let expectations: Vec<AlignCase> = vec![
        (GrTextHAlign::Left, GrTextVAlign::Top, [(10078, 20993), (10078, 22602), (10078, 24211)]),
        (GrTextHAlign::Left, GrTextVAlign::Center, [(10078, 18799), (10078, 20408), (10078, 22017)]),
        (GrTextHAlign::Left, GrTextVAlign::Bottom, [(10078, 16605), (10078, 18214), (10078, 19823)]),
        (GrTextHAlign::Center, GrTextVAlign::Top, [(9072, 20993), (9000, 22602), (9119, 24211)]),
        (GrTextHAlign::Center, GrTextVAlign::Center, [(9072, 18799), (9000, 20408), (9119, 22017)]),
        (GrTextHAlign::Center, GrTextVAlign::Bottom, [(9072, 16605), (9000, 18214), (9119, 19823)]),
        (GrTextHAlign::Right, GrTextVAlign::Top, [(8065, 20993), (7922, 22602), (8160, 24211)]),
        (GrTextHAlign::Right, GrTextVAlign::Center, [(8065, 18799), (7922, 20408), (8160, 22017)]),
        (GrTextHAlign::Right, GrTextVAlign::Bottom, [(8065, 16605), (7922, 18214), (8160, 19823)]),
    ];

    for (halign, valign, expected_positions) in expectations {
        attrs.halign = halign;
        attrs.valign = valign;

        let result = font.get_line_positions(text, position, &attrs, &metrics);

        assert_eq!(result.lines, vec!["AB", "CD", "EF"]);
        assert_eq!(
            result.extents,
            vec![Vector2I::new(1857, 0), Vector2I::new(2000, 0), Vector2I::new(1762, 0)],
            "extents for h={halign:?} v={valign:?}"
        );

        let got: Vec<(i32, i32)> = result.positions.iter().map(|p| (p.x, p.y)).collect();
        assert_eq!(got, expected_positions.to_vec(), "positions for h={halign:?} v={valign:?}");
    }
}

/// Pen-size helpers from `common/gr_text.cpp:37-78`.
#[test]
fn pen_size_goldens() {
    use kicad_font::gr_text::*;

    assert_eq!(get_pen_size_for_bold(1000), 200); // 1000/5
    assert_eq!(get_pen_size_for_demi_bold(1000), 167); // KiROUND(1000/6)
    assert_eq!(get_pen_size_for_normal(1000), 125); // 1000/8
    assert_eq!(get_pen_size_for_bold_size(Vector2I::new(1500, 1000)), 200);

    assert_eq!(clamp_text_pen_size(400, 1000, false), 250); // 25% cap
    assert_eq!(clamp_text_pen_size(400, 1000, true), 180); // 18% cap
    assert_eq!(clamp_text_pen_size(100, 1000, false), 100);
    assert_eq!(clamp_text_pen_size_v(400, Vector2I::new(-1000, 2000), false), 250);

    // InferBold: bold pen for 1000 is 200, normal 125; midpoint 162.5.
    let mut attrs = TextAttributes {
        size: Vector2I::new(1000, 1000),
        stroke_width: 170,
        ..Default::default()
    };
    infer_bold(&mut attrs);
    assert!(attrs.bold);

    attrs.stroke_width = 150;
    infer_bold(&mut attrs);
    assert!(!attrs.bold);

    // GetKnockoutTextMargin (include/gr_text.h:95)
    assert_eq!(get_knockout_text_margin(Vector2I::new(1000, 1000), 100), 111); // 1000/9
    assert_eq!(get_knockout_text_margin(Vector2I::new(1000, 900), 300), 150); // 300/2
}
