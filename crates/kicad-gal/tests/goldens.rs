//! Primitive golden-PNG tests (128x128, AA off — the T1 configuration).
//!
//! Regenerate with `tests/regen-goldens.sh` (sets `REGEN_GOLDENS=1`).
//! Comparison is exact: the scalar tiny-skia pipeline is deterministic and
//! all goldens are fully opaque so the PNG round-trip is lossless.

use kicad_font::font::Font;
use kicad_font::StrokeFont;
use kicad_gal::{Color4d, Gal, GalDisplayOptions, GridStyle, RasterGal};
use kicad_math::eda_angle::{EdaAngle, EdaAngleUnit};
use kicad_math::{ShapeLineChain, ShapePolySet, Vector2D, Vector2I};

const SIZE: u32 = 128;

fn deg(d: f64) -> EdaAngle {
    EdaAngle::new(d, EdaAngleUnit::Degrees)
}

/// A 128x128 raster GAL with world units == device pixels and the world
/// origin at the top-left screen corner (look-at = screen center).
fn unit_gal() -> RasterGal {
    let mut gal = RasterGal::new(SIZE, SIZE, &GalDisplayOptions::default()).unwrap();
    gal.set_world_unit_length(1.0);
    gal.set_screen_dpi(1.0);
    gal.set_zoom_factor(1.0);
    gal.set_look_at_point(Vector2D::new(64.0, 64.0));
    gal.set_clear_color(Color4d::new(0.0, 0.0, 0.0, 1.0));
    gal
}

fn assert_golden(gal: &RasterGal, name: &str) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens");
    let path = dir.join(format!("{name}.png"));

    if std::env::var_os("REGEN_GOLDENS").is_some() {
        std::fs::create_dir_all(&dir).unwrap();
        gal.save_png(&path).unwrap();
        return;
    }

    let golden = tiny_skia::Pixmap::load_png(&path)
        .unwrap_or_else(|_| panic!("missing golden {name}.png — run tests/regen-goldens.sh"));
    let actual = gal.screen_pixmap();
    assert_eq!(golden.width(), actual.width());
    assert_eq!(golden.height(), actual.height());

    if golden.data() != actual.data() {
        let mismatches = golden
            .pixels()
            .iter()
            .zip(actual.pixels().iter())
            .filter(|(a, b)| a != b)
            .count();
        let out = std::env::temp_dir().join(format!("kicad-gal-{name}-actual.png"));
        let _ = gal.save_png(&out);
        panic!("golden {name}.png mismatch: {mismatches} differing pixels (actual saved to {out:?})");
    }
}

#[test]
fn golden_segment_stadium() {
    let mut gal = unit_gal();
    gal.begin_drawing();

    // Filled stadium (round caps come from the width stroke).
    gal.set_is_fill(true);
    gal.set_is_stroke(false);
    gal.set_fill_color(Color4d::new(0.8, 0.2, 0.2, 1.0));
    gal.draw_segment(Vector2D::new(28.0, 36.0), Vector2D::new(100.0, 74.0), 14.0);

    // Outline mode (fill off): two edges + arc caps at 1px.
    gal.set_is_fill(false);
    gal.set_is_stroke(true);
    gal.set_stroke_color(Color4d::new(0.2, 0.9, 0.4, 1.0));
    gal.draw_segment(Vector2D::new(24.0, 104.0), Vector2D::new(104.0, 96.0), 12.0);

    gal.end_drawing();
    assert_golden(&gal, "segment_stadium");
}

#[test]
fn golden_circle_filled_stroked() {
    let mut gal = unit_gal();
    gal.begin_drawing();

    gal.set_is_fill(true);
    gal.set_is_stroke(false);
    gal.set_fill_color(Color4d::new(0.9, 0.3, 0.1, 1.0));
    gal.draw_circle(Vector2D::new(40.0, 64.0), 21.0);

    gal.set_is_fill(false);
    gal.set_is_stroke(true);
    gal.set_stroke_color(Color4d::new(0.3, 0.6, 1.0, 1.0));
    gal.set_line_width(3.0);
    gal.draw_circle(Vector2D::new(92.0, 64.0), 21.0);

    gal.end_drawing();
    assert_golden(&gal, "circle_filled_stroked");
}

#[test]
fn golden_arcs() {
    let mut gal = unit_gal();
    gal.begin_drawing();

    // Filled arc = pie piece; 30..120 degrees.
    gal.set_is_fill(true);
    gal.set_is_stroke(false);
    gal.set_fill_color(Color4d::new(0.9, 0.8, 0.2, 1.0));
    gal.draw_arc(Vector2D::new(36.0, 36.0), 25.0, deg(30.0), deg(90.0));

    // Pie piece > 180 degrees.
    gal.draw_arc(Vector2D::new(96.0, 36.0), 25.0, deg(10.0), deg(270.0));

    // Thick stroked arc (fill off), crossing the -x axis.
    gal.set_is_fill(false);
    gal.set_is_stroke(true);
    gal.set_stroke_color(Color4d::new(0.2, 0.8, 0.9, 1.0));
    gal.set_line_width(6.0);
    gal.draw_arc(Vector2D::new(36.0, 96.0), 24.0, deg(135.0), deg(120.0));

    // DrawArcSegment with fill off: the outline (inner/outer arcs + caps).
    gal.set_line_width(1.0);
    gal.set_stroke_color(Color4d::new(0.9, 0.4, 0.9, 1.0));
    gal.draw_arc_segment(Vector2D::new(96.0, 96.0), 20.0, deg(200.0), deg(140.0), 9.0, 0.01);

    gal.end_drawing();
    assert_golden(&gal, "arcs");
}

#[test]
fn golden_arcs_flipped() {
    // Same arcs with the X-flip enabled: exercises the M_PI - angle
    // flip handling in arc_angles_xform_and_normalize.
    let mut gal = unit_gal();
    gal.set_flip(true, false);
    gal.begin_drawing();

    gal.set_is_fill(true);
    gal.set_is_stroke(false);
    gal.set_fill_color(Color4d::new(0.9, 0.8, 0.2, 1.0));
    gal.draw_arc(Vector2D::new(36.0, 36.0), 25.0, deg(30.0), deg(90.0));

    gal.set_is_fill(false);
    gal.set_is_stroke(true);
    gal.set_stroke_color(Color4d::new(0.2, 0.8, 0.9, 1.0));
    gal.set_line_width(6.0);
    gal.draw_arc(Vector2D::new(36.0, 96.0), 24.0, deg(135.0), deg(120.0));

    gal.end_drawing();
    assert_golden(&gal, "arcs_flipped");
}

#[test]
fn golden_arc_segment_thick() {
    // DrawArcSegment with fill ON = thick stroked arc (the DrawArc-with-
    // fill-off delegation branch).
    let mut gal = unit_gal();
    gal.begin_drawing();

    gal.set_is_fill(true);
    gal.set_is_stroke(false);
    gal.set_fill_color(Color4d::new(0.7, 0.7, 0.7, 1.0));
    gal.set_stroke_color(Color4d::new(0.7, 0.7, 0.7, 1.0));
    gal.draw_arc_segment(Vector2D::new(64.0, 64.0), 40.0, deg(-45.0), deg(200.0), 11.0, 0.01);

    gal.end_drawing();
    assert_golden(&gal, "arc_segment_thick");
}

#[test]
fn golden_polygon_with_hole() {
    let mut gal = unit_gal();
    gal.begin_drawing();

    let mut poly = ShapePolySet::new();
    let outline = ShapeLineChain::from_points(
        &[
            Vector2I::new(16, 16),
            Vector2I::new(88, 16),
            Vector2I::new(88, 88),
            Vector2I::new(16, 88),
        ],
        true,
    );
    let hole = ShapeLineChain::from_points(
        &[
            Vector2I::new(40, 40),
            Vector2I::new(64, 40),
            Vector2I::new(64, 64),
            Vector2I::new(40, 64),
        ],
        true,
    );
    let idx = poly.add_outline(&outline);
    poly.add_hole(&hole, idx);

    // Second outline: a triangle.
    let tri = ShapeLineChain::from_points(
        &[
            Vector2I::new(100, 100),
            Vector2I::new(120, 118),
            Vector2I::new(96, 122),
        ],
        true,
    );
    poly.add_outline(&tri);

    gal.set_is_fill(true);
    gal.set_is_stroke(false);
    gal.set_fill_color(Color4d::new(0.3, 0.5, 0.9, 1.0));
    gal.draw_polygon(&poly, false);

    gal.end_drawing();

    // NOTE(kicad parity): the Cairo GAL ignores poly-set holes
    // (cairo_gal.cpp:546-550) — the hole interior must be FILLED.
    let pixmap = gal.screen_pixmap();
    let w = pixmap.width() as usize;
    let hole_center = pixmap.pixels()[52 * w + 52];
    assert!(hole_center.blue() > 150, "hole should be filled (Cairo parity)");

    assert_golden(&gal, "polygon_with_hole");
}

#[test]
fn golden_polyline_roundcap() {
    let mut gal = unit_gal();
    gal.begin_drawing();

    gal.set_is_fill(false);
    gal.set_is_stroke(true);
    gal.set_stroke_color(Color4d::new(1.0, 0.7, 0.2, 1.0));
    gal.set_line_width(9.0);
    gal.draw_polyline(&[
        Vector2D::new(16.0, 104.0),
        Vector2D::new(48.0, 24.0),
        Vector2D::new(80.0, 104.0),
        Vector2D::new(112.0, 40.0),
    ]);

    // A cubic Bezier at 3px for curve coverage.
    gal.set_line_width(3.0);
    gal.set_stroke_color(Color4d::new(0.4, 1.0, 0.8, 1.0));
    gal.draw_curve(
        Vector2D::new(8.0, 16.0),
        Vector2D::new(48.0, -8.0),
        Vector2D::new(80.0, 40.0),
        Vector2D::new(120.0, 12.0),
        0.0,
    );

    gal.end_drawing();
    assert_golden(&gal, "polyline_roundcap");
}

#[test]
fn golden_grid_lines() {
    let mut gal = unit_gal();
    gal.state_mut().grid_style = GridStyle::Lines;
    gal.state_mut().grid_visibility = true;
    gal.state_mut().grid_color = Color4d::new(0.4, 0.4, 0.4, 0.8);
    gal.set_coarse_grid(4);
    gal.state_mut().set_grid_size(Vector2D::new(16.0, 16.0));
    gal.state_mut().set_grid_origin(Vector2D::new(0.0, 0.0));

    gal.begin_drawing();
    gal.draw_grid();
    gal.end_drawing();
    assert_golden(&gal, "grid_lines");
}

#[test]
fn golden_grid_dots() {
    let mut gal = unit_gal();
    gal.state_mut().grid_style = GridStyle::Dots;
    gal.state_mut().grid_visibility = true;
    gal.state_mut().grid_color = Color4d::new(0.7, 0.7, 0.7, 1.0);
    gal.state_mut().grid_line_width = 1.0;
    gal.set_coarse_grid(4);
    gal.state_mut().set_grid_size(Vector2D::new(16.0, 16.0));
    gal.state_mut().set_grid_origin(Vector2D::new(8.0, 8.0));

    gal.begin_drawing();
    gal.draw_grid();
    gal.end_drawing();
    assert_golden(&gal, "grid_dots");
}

#[test]
fn golden_grid_small_cross() {
    let mut gal = unit_gal();
    gal.state_mut().grid_style = GridStyle::SmallCross;
    gal.state_mut().grid_visibility = true;
    gal.state_mut().grid_color = Color4d::new(0.6, 0.6, 0.6, 1.0);
    gal.set_coarse_grid(4);
    gal.state_mut().set_grid_size(Vector2D::new(32.0, 32.0));
    gal.state_mut().set_grid_origin(Vector2D::new(0.0, 0.0));

    gal.begin_drawing();
    gal.draw_grid();
    gal.end_drawing();
    assert_golden(&gal, "grid_small_cross");
}

#[test]
fn golden_glyphs() {
    let mut gal = unit_gal();
    gal.begin_drawing();

    let font = StrokeFont::load_font("").unwrap();
    let mut glyphs = Vec::new();
    font.get_text_as_glyphs(
        None,
        Some(&mut glyphs),
        "Ab1",
        Vector2I::new(40, 40),
        Vector2I::new(12, 76),
        kicad_math::eda_angle::ANGLE_0,
        false,
        Vector2I::new(12, 76),
        0,
    );

    gal.set_is_fill(false);
    gal.set_is_stroke(true);
    gal.set_stroke_color(Color4d::new(1.0, 1.0, 1.0, 1.0));
    gal.set_line_width(5.0);
    gal.draw_glyphs(&glyphs).unwrap();

    gal.end_drawing();
    assert_golden(&gal, "glyphs");
}

/// Outline glyphs draw their cached triangulation as filled paths
/// (cairo_gal.cpp:1961-2004) and restore fill=off/stroke=on afterwards.
/// Structural assertions instead of a golden: the triangle set comes from
/// the Rust tessellator (i_triangle), which covers the same area as the
/// C++ tessellation without matching it triangle-for-triangle.
#[test]
fn outline_glyph_fills_polygon_and_restores_state() {
    use kicad_font::{Glyph, OutlineGlyph};

    let mut gal = unit_gal();
    gal.begin_drawing();

    gal.set_is_fill(false);
    gal.set_is_stroke(true);
    gal.set_stroke_color(Color4d::new(1.0, 1.0, 1.0, 1.0));
    gal.set_fill_color(Color4d::new(1.0, 1.0, 1.0, 1.0));
    gal.set_line_width(1.0);

    // A 40x40 square with a 16x16 hole (like a glyph counter).
    let mut poly = ShapePolySet::new();
    let mut outline = ShapeLineChain::new();
    for p in [(30, 30), (70, 30), (70, 70), (30, 70)] {
        outline.append(Vector2I::new(p.0, p.1));
    }
    outline.set_closed(true);
    poly.add_outline(&outline);
    let mut hole = ShapeLineChain::new();
    for p in [(42, 42), (58, 42), (58, 58), (42, 58)] {
        hole.append(Vector2I::new(p.0, p.1));
    }
    hole.set_closed(true);
    poly.add_hole(&hole, -1);

    let glyphs = [Glyph::Outline(Box::new(OutlineGlyph::new(poly)))];
    gal.draw_glyphs(&glyphs).unwrap();

    gal.end_drawing();

    let pm = gal.screen_pixmap();
    let px = |x: u32, y: u32| pm.pixel(x, y).unwrap();
    // Ring is filled...
    assert_eq!(px(35, 50).red(), 255, "ring must be filled");
    assert_eq!(px(50, 35).red(), 255, "ring must be filled");
    // ...the hole and the outside are not.
    assert_eq!(px(50, 50).red(), 0, "hole must stay empty");
    assert_eq!(px(20, 20).red(), 0, "outside must stay empty");
    // State restored: fill off, stroke on (cairo_gal.cpp:1997-2002).
    assert!(!gal.state().is_fill_enabled);
    assert!(gal.state().is_stroke_enabled);
}

#[test]
fn golden_rectangle_and_cursor() {
    let mut gal = unit_gal();
    gal.state_mut().force_display_cursor = true;
    gal.set_cursor_color(Color4d::new(1.0, 1.0, 1.0, 1.0));
    gal.draw_cursor(Vector2D::new(96.0, 96.0));

    gal.begin_drawing();

    gal.set_is_fill(true);
    gal.set_is_stroke(true);
    gal.set_fill_color(Color4d::new(0.2, 0.3, 0.5, 1.0));
    gal.set_stroke_color(Color4d::new(0.9, 0.9, 0.2, 1.0));
    gal.set_line_width(2.0);
    gal.draw_rectangle(Vector2D::new(20.0, 24.0), Vector2D::new(84.0, 72.0));

    gal.end_drawing();
    assert_golden(&gal, "rectangle_and_cursor");
}
