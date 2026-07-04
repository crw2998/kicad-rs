//! (c) Group record/replay equivalence: direct drawing must be
//! pixel-identical to `begin_group` + draws + `end_group` + `draw_group`.
//! (d) Render-target compositing order: main under overlay, temp excluded.

use kicad_gal::{Color4d, Gal, GalDisplayOptions, RasterGal, RenderTarget};
use kicad_math::eda_angle::{EdaAngle, EdaAngleUnit};
use kicad_math::Vector2D;

fn deg(d: f64) -> EdaAngle {
    EdaAngle::new(d, EdaAngleUnit::Degrees)
}

fn unit_gal() -> RasterGal {
    let mut gal = RasterGal::new(128, 128, &GalDisplayOptions::default()).unwrap();
    gal.set_world_unit_length(1.0);
    gal.set_screen_dpi(1.0);
    gal.set_zoom_factor(1.0);
    gal.set_look_at_point(Vector2D::new(64.0, 64.0));
    gal.set_clear_color(Color4d::new(0.0, 0.0, 0.0, 1.0));
    gal
}

/// A scene exercising state changes, transforms, and several primitives.
///
/// Like real painters (and like the C++ group VM, whose replay uses
/// replay-time state for anything not recorded), the scene is
/// *self-contained*: every attribute a primitive depends on is set inside
/// the scene before use.
fn draw_scene<G: Gal>(gal: &mut G) {
    gal.set_line_width(1.0);
    gal.set_is_fill(true);
    gal.set_is_stroke(false);
    gal.set_fill_color(Color4d::new(0.8, 0.2, 0.2, 1.0));
    gal.draw_circle(Vector2D::new(40.0, 40.0), 18.0);

    gal.set_is_fill(false);
    gal.set_is_stroke(true);
    gal.set_stroke_color(Color4d::new(0.2, 0.9, 0.3, 1.0));
    gal.set_line_width(5.0);
    gal.draw_polyline(&[
        Vector2D::new(16.0, 100.0),
        Vector2D::new(60.0, 70.0),
        Vector2D::new(110.0, 110.0),
    ]);

    gal.save();
    gal.translate(Vector2D::new(30.0, 0.0));
    gal.set_stroke_color(Color4d::new(0.4, 0.5, 1.0, 1.0));
    gal.set_line_width(4.0);
    gal.draw_arc(Vector2D::new(50.0, 40.0), 20.0, deg(20.0), deg(220.0));
    gal.restore();

    gal.set_is_fill(true);
    gal.set_fill_color(Color4d::new(0.9, 0.8, 0.1, 1.0));
    gal.draw_segment(Vector2D::new(20.0, 20.0), Vector2D::new(110.0, 55.0), 7.0);
}

#[test]
fn group_replay_is_pixel_identical_to_direct() {
    // Direct.
    let mut direct = unit_gal();
    direct.begin_drawing();
    draw_scene(&mut direct);
    direct.end_drawing();
    let direct_frame = direct.screen_pixmap().data().to_vec();

    // Recorded + replayed.
    let mut grouped = unit_gal();
    grouped.begin_drawing();
    let group = grouped.begin_group();
    draw_scene(&mut grouped);
    grouped.end_group();
    // Recording must not have painted anything.
    grouped.draw_group(group);
    grouped.end_drawing();

    assert_eq!(
        grouped.screen_pixmap().data(),
        direct_frame.as_slice(),
        "group replay differs from direct drawing"
    );
}

#[test]
fn group_recording_does_not_draw() {
    let mut gal = unit_gal();
    gal.begin_drawing();
    let _group = gal.begin_group();
    draw_scene(&mut gal);
    gal.end_group();
    gal.end_drawing();

    // Frame must be pure clear color.
    let clear = gal.screen_pixmap().pixels()[0];
    assert!(gal.screen_pixmap().pixels().iter().all(|p| *p == clear));
}

#[test]
fn change_group_color_rewrites_colors() {
    let mut gal = unit_gal();
    gal.begin_drawing();

    let group = gal.begin_group();
    gal.set_is_fill(true);
    gal.set_is_stroke(false);
    gal.set_fill_color(Color4d::new(1.0, 0.0, 0.0, 1.0));
    gal.draw_circle(Vector2D::new(64.0, 64.0), 20.0);
    gal.end_group();

    gal.change_group_color(group, Color4d::new(0.0, 1.0, 0.0, 1.0));
    gal.draw_group(group);
    gal.end_drawing();

    let w = gal.screen_pixmap().width() as usize;
    let center = gal.screen_pixmap().pixels()[64 * w + 64];
    assert_eq!(center.red(), 0);
    assert_eq!(center.green(), 255);
}

#[test]
fn delete_and_clear_groups() {
    let mut gal = unit_gal();
    gal.begin_drawing();

    let group = gal.begin_group();
    gal.set_is_fill(true);
    gal.set_fill_color(Color4d::new(1.0, 0.0, 0.0, 1.0));
    gal.draw_circle(Vector2D::new(64.0, 64.0), 20.0);
    gal.end_group();

    gal.delete_group(group);
    gal.draw_group(group); // must be a no-op
    gal.end_drawing();

    let clear = gal.screen_pixmap().pixels()[0];
    assert!(gal.screen_pixmap().pixels().iter().all(|p| *p == clear));

    // Group numbers are not reused within a session until freed:
    let g1 = gal.begin_group();
    gal.end_group();
    let g2 = gal.begin_group();
    gal.end_group();
    assert_ne!(g1, g2);
    gal.clear_cache();
}

#[test]
fn target_compositing_order() {
    let mut gal = unit_gal();
    gal.set_clear_color(Color4d::new(0.0, 0.0, 0.0, 1.0));
    gal.begin_drawing();

    gal.set_is_fill(true);
    gal.set_is_stroke(false);

    // Main buffer (Noncached and Cached share it): opaque red.
    gal.set_target(RenderTarget::Noncached);
    assert_eq!(gal.get_target(), RenderTarget::Noncached);
    gal.set_fill_color(Color4d::new(1.0, 0.0, 0.0, 1.0));
    gal.draw_rectangle(Vector2D::new(16.0, 16.0), Vector2D::new(80.0, 80.0));

    // Overlay: half-transparent green, overlapping.
    gal.set_target(RenderTarget::Overlay);
    gal.set_fill_color(Color4d::new(0.0, 1.0, 0.0, 0.5));
    gal.draw_rectangle(Vector2D::new(48.0, 48.0), Vector2D::new(112.0, 112.0));

    // Temp: blue — must NOT reach the screen (only End{Diff,Negatives}Layer
    // merges it).
    gal.set_target(RenderTarget::Temp);
    gal.set_fill_color(Color4d::new(0.0, 0.0, 1.0, 1.0));
    gal.draw_rectangle(Vector2D::new(0.0, 0.0), Vector2D::new(127.0, 127.0));

    gal.end_drawing();

    let pixmap = gal.screen_pixmap();
    let w = pixmap.width() as usize;
    let px = |x: usize, y: usize| pixmap.pixels()[y * w + x];

    // Main only.
    let p = px(30, 30);
    assert_eq!((p.red(), p.green(), p.blue()), (255, 0, 0));

    // Overlay over main: 0.5 green over red.
    let p = px(64, 64);
    assert!(p.red() >= 126 && p.red() <= 129, "red {}", p.red());
    assert!(p.green() >= 126 && p.green() <= 129, "green {}", p.green());
    assert_eq!(p.blue(), 0);

    // Overlay over clear color.
    let p = px(100, 100);
    assert_eq!(p.red(), 0);
    assert!(p.green() >= 126 && p.green() <= 129);

    // Outside everything: clear color — proves temp never composited.
    let p = px(4, 120);
    assert_eq!((p.red(), p.green(), p.blue()), (0, 0, 0));

    // Cached aliases the main buffer.
    gal.set_target(RenderTarget::Cached);
    assert_eq!(gal.get_target(), RenderTarget::Cached);
    assert!(gal.has_target(RenderTarget::Temp));
}

#[test]
fn clear_target_clears_only_that_buffer() {
    let mut gal = unit_gal();
    gal.begin_drawing();
    gal.set_is_fill(true);
    gal.set_is_stroke(false);

    gal.set_target(RenderTarget::Noncached);
    gal.set_fill_color(Color4d::new(1.0, 0.0, 0.0, 1.0));
    gal.draw_rectangle(Vector2D::new(16.0, 16.0), Vector2D::new(64.0, 64.0));

    gal.set_target(RenderTarget::Overlay);
    gal.set_fill_color(Color4d::new(0.0, 1.0, 0.0, 1.0));
    gal.draw_rectangle(Vector2D::new(64.0, 64.0), Vector2D::new(112.0, 112.0));

    gal.clear_target(RenderTarget::Overlay);
    gal.end_drawing();

    let pixmap = gal.screen_pixmap();
    let w = pixmap.width() as usize;
    let px = |x: usize, y: usize| pixmap.pixels()[y * w + x];
    assert_eq!(px(30, 30).red(), 255, "main buffer must survive");
    assert_eq!(px(100, 100).green(), 0, "overlay must be cleared");
}
