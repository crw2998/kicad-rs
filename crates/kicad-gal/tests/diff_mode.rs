//! Port of `qa/tests/common/test_gal_xor_mode.cpp` — verifies that the
//! difference blend used by `EndDiffLayer` (`CAIRO_OPERATOR_DIFFERENCE`)
//! computes |src - dst| per channel, driven through the GAL diff-layer API
//! (`StartDiffLayer`/`EndDiffLayer`, cairo_gal.cpp:1061-1071).

use kicad_gal::{Color4d, Gal, GalDisplayOptions, RasterGal, RenderTarget};
use kicad_math::Vector2D;

fn diff_of(dst: Color4d, src: Color4d) -> (u8, u8, u8) {
    let mut gal = RasterGal::new(64, 64, &GalDisplayOptions::default()).unwrap();
    gal.set_world_unit_length(1.0);
    gal.set_screen_dpi(1.0);
    gal.set_zoom_factor(1.0);
    gal.set_look_at_point(Vector2D::new(32.0, 32.0));
    gal.set_clear_color(Color4d::new(0.0, 0.0, 0.0, 1.0));

    gal.begin_drawing();
    gal.set_is_fill(true);
    gal.set_is_stroke(false);

    // Destination content in the main buffer.
    gal.set_target(RenderTarget::Noncached);
    gal.set_fill_color(dst);
    gal.draw_rectangle(Vector2D::new(-1.0, -1.0), Vector2D::new(65.0, 65.0));

    // Source content in the temp buffer, difference-blended onto main.
    gal.start_diff_layer();
    gal.set_fill_color(src);
    gal.draw_rectangle(Vector2D::new(-1.0, -1.0), Vector2D::new(65.0, 65.0));
    gal.end_diff_layer();

    gal.set_target(RenderTarget::Noncached);
    gal.end_drawing();

    let pixmap = gal.screen_pixmap();
    let p = pixmap.pixels()[32 * pixmap.width() as usize + 32];
    (p.red(), p.green(), p.blue())
}

fn approx(actual: (u8, u8, u8), expected: (u8, u8, u8)) -> bool {
    // colorsApproxEqual tolerance 0.02 => ~5/255.
    let d = |a: u8, b: u8| (i16::from(a) - i16::from(b)).abs() <= 5;
    d(actual.0, expected.0) && d(actual.1, expected.1) && d(actual.2, expected.2)
}

/// `CairoDifferenceIdenticalColors`: |red - red| = black.
#[test]
fn difference_identical_colors_cancel_to_black() {
    let red = Color4d::new(1.0, 0.0, 0.0, 1.0);
    let result = diff_of(red, red);
    assert!(approx(result, (0, 0, 0)), "got {result:?}");
}

/// `CairoDifferenceDifferentColors`: |green - red| = yellow.
#[test]
fn difference_of_red_and_green_is_yellow() {
    let red = Color4d::new(1.0, 0.0, 0.0, 1.0);
    let green = Color4d::new(0.0, 1.0, 0.0, 1.0);
    let result = diff_of(red, green);
    assert!(approx(result, (255, 255, 0)), "got {result:?}");
}

/// `CairoDifferenceNonOverlapping`: |blue - black| = blue.
#[test]
fn difference_on_empty_shows_source() {
    let black = Color4d::new(0.0, 0.0, 0.0, 1.0);
    let blue = Color4d::new(0.0, 0.0, 1.0, 1.0);
    let result = diff_of(black, blue);
    assert!(approx(result, (0, 0, 255)), "got {result:?}");
}
