//! Ported from `qa/tests/common/test_kicad_stroke_font.cpp` (suite
//! KicadStrokeFont), plus decode sanity checks against an independent
//! decoder.

use kicad_math::box2::Box2I;
use kicad_math::eda_angle::ANGLE_0;
use kicad_math::vector2d::Vector2I;

use kicad_font::font::Font;
use kicad_font::glyph::Glyph;
use kicad_font::newstroke;
use kicad_font::stroke_font::StrokeFont;

/// `BOOST_AUTO_TEST_CASE( TabCheck )` — test the tab spacing.
#[test]
fn tab_check() {
    let font = StrokeFont::load_font("").expect("default font");

    let cases: Vec<(&str, &str)> = vec![
        (
            "v34_STM23G491\t\tController STM32\t(column 3)",
            "v34_LPC1758\t\t\tController NXP\t\t(column 3)",
        ),
        (
            "1\td9c1892a\t\t\tMOLEX\t\t\t1053071202\t\t\t\t\t12\t\tCONNECTOR",
            "REF\tPART NUMBER\t\t\tMANUFACTURER\tMANUFACTURER PART NUMBER\tQTY\t\tCONNECTOR",
        ),
        (
            "5\tC-000208\t\t\tMCMASTER/CARR\t8054T13 BLUE\t\t\t\t3960MM\tCONNECTOR",
            "REF\tPART NUMBER\t\t\tMANUFACTURER\tMANUFACTURER PART NUMBER\tQTY\t\tCONNECTOR",
        ),
        ("0\t\t\t\tlinvA\t\t\tL", "3\t\t\t\tlloadA\t\t\tL"),
        ("6\t\t\t\tVpccA\t\t\tL", "14\t\t\t\t--\t\t\t\tL"),
    ];

    for (text1, text2) in cases {
        let mut glyphs: Vec<Glyph> = Vec::new();
        let mut bbox = Box2I::default();

        let output1 = font.get_text_as_glyphs(
            Some(&mut bbox),
            Some(&mut glyphs),
            text1,
            Vector2I::new(1000, 1000),
            Vector2I::new(0, 0),
            ANGLE_0,
            false,
            Vector2I::new(0, 0),
            0,
        );
        let output2 = font.get_text_as_glyphs(
            Some(&mut bbox),
            Some(&mut glyphs),
            text2,
            Vector2I::new(1000, 1000),
            Vector2I::new(0, 0),
            ANGLE_0,
            false,
            Vector2I::new(0, 0),
            0,
        );

        assert_eq!(
            output1.x, output2.x,
            "Incorrect tab size for {text1:?} and {text2:?}"
        );
    }
}

/// Decode sanity: glyph count matches the C++ `newstroke_font_bufsize`.
#[test]
fn glyph_count_matches_cpp() {
    let font = StrokeFont::load_font("").expect("default font");
    assert_eq!(font.glyph_count(), 65487);
    assert_eq!(font.glyph_count(), newstroke::NEWSTROKE_FONT_BUFSIZE);
}

/// A tiny *independent* decoder for the 'R'-offset format, deliberately
/// written differently from the library code path (chars instead of bytes,
/// stroke splitting via string search instead of a pen state machine).
fn independent_decode(def: &str) -> (Vec<Vec<(f64, f64)>>, f64) {
    const SCALE: f64 = 1.0 / 21.0;

    let chars: Vec<char> = def.chars().collect();
    let start_x = (chars[0] as i32 - 'R' as i32) as f64 * SCALE;
    let end_x = (chars[1] as i32 - 'R' as i32) as f64 * SCALE;
    let width = end_x - start_x;

    // Split the remaining pair stream on the " R" (pen up) marker.
    let mut strokes: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut current: Vec<(f64, f64)> = Vec::new();

    for pair in chars[2..].chunks(2) {
        if pair[0] == ' ' && pair[1] == 'R' {
            if !current.is_empty() {
                strokes.push(std::mem::take(&mut current));
            }
        } else {
            let x = (pair[0] as i32 - 'R' as i32) as f64 * SCALE - start_x;
            let y = (pair[1] as i32 - 'R' as i32 - 8) as f64 * SCALE;
            current.push((x, y));
        }
    }

    if !current.is_empty() {
        strokes.push(current);
    }

    (strokes, width)
}

/// Spot-check glyphs 'A', '0', '~' (and '?') against the independent decoder.
#[test]
fn spot_check_glyph_decode() {
    let font = StrokeFont::load_font("").expect("default font");
    let defs: Vec<&str> = newstroke::glyph_defs().collect();

    for c in ['A', '0', '~', '?'] {
        let index = (c as usize) - 0x20;
        let glyph = font.glyph(index).expect("glyph exists");
        let (expected_strokes, expected_width) = independent_decode(defs[index]);

        assert_eq!(glyph.strokes().len(), expected_strokes.len(), "glyph {c:?}");

        let mut min_y: f64 = 0.0;
        let mut max_y: f64 = 0.0;

        for (stroke, expected) in glyph.strokes().iter().zip(&expected_strokes) {
            assert_eq!(stroke.len(), expected.len(), "glyph {c:?}");

            for (p, &(ex, ey)) in stroke.iter().zip(expected) {
                assert_eq!(p.x, ex, "glyph {c:?}");
                assert_eq!(p.y, ey, "glyph {c:?}");
                min_y = min_y.min(ey);
                max_y = max_y.max(ey);
            }
        }

        // Bounding box: x from advance width, y from strokes
        // (buildGlyphBoundingBox, stroke_font.cpp:81-96). BOX2D stores
        // origin + size, so GetEnd() is `min + (max - min)`, which can
        // differ from `max` in the last ulp — mirror that arithmetic.
        let bbox = font.glyph_bounding_box(index);
        assert_eq!(bbox.get_origin().x, 0.0);
        assert_eq!(bbox.get_origin().y, min_y);
        assert_eq!(bbox.get_end().x, expected_width);
        assert_eq!(bbox.get_end().y, min_y + (max_y - min_y));
    }

    // 'A' ("I[MUWU RK[RFY[") has exactly 2 strokes in newstroke:
    // the crossbar and the two legs drawn as one polyline.
    let a = font.glyph(('A' as usize) - 0x20).unwrap();
    assert_eq!(a.strokes().len(), 2);
}

/// Space glyph ("JZ") has no strokes and width 16/21.
#[test]
fn space_glyph() {
    let font = StrokeFont::load_font("").expect("default font");
    let space = font.glyph(0).unwrap();

    assert!(space.strokes().is_empty());
    assert_eq!(font.glyph_bounding_box(0).get_width(), 16.0 / 21.0);
}

/// Unknown stroke font names are not loadable (`STROKE_FONT::LoadFont`).
#[test]
fn load_font_unknown_name() {
    assert!(StrokeFont::load_font("Comic Sans").is_none());
}
