//! Transform-math unit tests with hand-computed cases: zoom/flip/look-at
//! round-trips and world<->screen inverses, mirroring
//! `GAL::ComputeWorldScreenMatrix` (graphics_abstraction_layer.cpp:200-227)
//! and the Cairo local-transform pipeline.

use kicad_gal::{Gal, GalDisplayOptions, GalState, Matrix3x3D, RasterGal};
use kicad_math::{Vector2D, Vector2I};

fn close(a: Vector2D, b: Vector2D, eps: f64) -> bool {
    (a.x - b.x).abs() <= eps && (a.y - b.y).abs() <= eps
}

/// A GalState with world units == device pixels (dpi * unit * zoom == 1).
fn unit_state(width: i32, height: i32) -> GalState {
    let mut state = GalState::new(GalDisplayOptions::default());
    state.screen_size = Vector2I::new(width, height);
    state.world_unit_length = 1.0;
    state.screen_dpi = 1.0;
    state.zoom_factor = 1.0;
    state
}

#[test]
fn world_screen_zoom_and_lookat() {
    // worldScale = dpi * unitLength * zoom = 1 * 1 * 2 = 2.
    let mut state = unit_state(801, 601);
    state.zoom_factor = 2.0;
    state.look_at_point = Vector2D::new(100.0, 50.0);
    state.compute_world_screen_matrix();

    // Integer division: translation = (400, 300).
    assert_eq!(state.world_scale, 2.0);
    assert_eq!(
        state.to_screen(Vector2D::new(100.0, 50.0)),
        Vector2D::new(400.0, 300.0)
    );
    // 10 world units right => 20 px right.
    assert_eq!(
        state.to_screen(Vector2D::new(110.0, 50.0)),
        Vector2D::new(420.0, 300.0)
    );
    // y grows downward (no flip): +5 world y => +10 px y.
    assert_eq!(
        state.to_screen(Vector2D::new(100.0, 55.0)),
        Vector2D::new(400.0, 310.0)
    );
}

#[test]
fn world_screen_flip_x() {
    let mut state = unit_state(800, 600);
    state.zoom_factor = 2.0;
    state.look_at_point = Vector2D::new(100.0, 50.0);
    state.global_flip_x = true;
    state.compute_world_screen_matrix();

    // Flip X mirrors around the look-at point.
    assert_eq!(
        state.to_screen(Vector2D::new(110.0, 50.0)),
        Vector2D::new(380.0, 300.0)
    );
    assert_eq!(
        state.to_screen(Vector2D::new(100.0, 55.0)),
        Vector2D::new(400.0, 310.0)
    );
}

#[test]
fn world_screen_rotation() {
    let mut state = unit_state(800, 600);
    state.zoom_factor = 2.0;
    state.look_at_point = Vector2D::new(100.0, 50.0);
    state.rotation = core::f64::consts::FRAC_PI_2;
    state.compute_world_screen_matrix();

    // world (110, 50): rel (10, 0), scaled (20, 0), rotated by +pi/2 with
    // SetRotation's convention ((x,y) -> (-y, x)) => (0, 20), + (400, 300).
    let p = state.to_screen(Vector2D::new(110.0, 50.0));
    assert!(close(p, Vector2D::new(400.0, 320.0), 1e-9), "{p:?}");
}

#[test]
fn world_screen_inverse_round_trip() {
    let mut state = unit_state(1024, 768);
    state.zoom_factor = 3.7;
    state.rotation = 0.35;
    state.global_flip_x = true;
    state.look_at_point = Vector2D::new(-1234.5, 987.6);
    state.compute_world_screen_matrix();

    for p in [
        Vector2D::new(0.0, 0.0),
        Vector2D::new(-55.5, 44.25),
        Vector2D::new(1e6, -3e5),
    ] {
        let round = state.to_world(state.to_screen(p));
        assert!(close(round, p, 1e-6), "{p:?} -> {round:?}");
    }
}

#[test]
fn visible_world_extents_matches_screen_corners() {
    let mut state = unit_state(800, 600);
    state.zoom_factor = 2.0;
    state.look_at_point = Vector2D::new(100.0, 50.0);
    state.compute_world_screen_matrix();

    let ext = state.visible_world_extents();
    let origin = state.to_world(Vector2D::new(0.0, 0.0));
    assert!(
        close(ext.get_origin(), origin, 1e-9),
        "{:?} vs {origin:?}",
        ext.get_origin()
    );
    assert!((ext.get_size().x - 400.0).abs() < 1e-9);
    assert!((ext.get_size().y - 300.0).abs() < 1e-9);
}

#[test]
fn grid_point_snapping() {
    let mut state = unit_state(100, 100);
    state.set_grid_size(Vector2D::new(25.0, 25.0));
    state.set_grid_origin(Vector2D::new(10.0, 10.0));

    // Offset = origin % size = (10, 10).
    assert_eq!(state.grid_offset, Vector2D::new(10.0, 10.0));
    let snapped = state.get_grid_point(Vector2D::new(21.0, 49.0));
    assert_eq!(snapped, Vector2D::new(10.0, 60.0));

    // Zero grid: point passes through (grid_size is clamped to >= 1, so use
    // a fresh state without set_grid_size()).
    let state2 = unit_state(100, 100);
    let p = Vector2D::new(3.25, -8.5);
    assert_eq!(state2.get_grid_point(p), p);
}

#[test]
fn raster_local_transform_pipeline() {
    // The Cairo xform pipeline: local transforms compose *before* the
    // world-screen matrix, and Save/Restore stack them.
    let mut gal = RasterGal::new(128, 128, &GalDisplayOptions::default()).unwrap();
    gal.set_world_unit_length(1.0);
    gal.set_screen_dpi(1.0);
    gal.set_zoom_factor(1.0);
    gal.set_look_at_point(Vector2D::new(64.0, 64.0));
    gal.begin_drawing();

    // With the identity view, world == device.
    assert_eq!(gal.to_screen(Vector2D::new(10.0, 20.0)), Vector2D::new(10.0, 20.0));

    gal.save();
    gal.translate(Vector2D::new(5.0, 0.0));
    gal.scale(Vector2D::new(2.0, 2.0));
    // Local pipeline: p -> translate(scale(p)). ToScreen ignores local
    // transforms (they only affect drawing), so exercise it by drawing a
    // 1px line and checking where it lands.
    gal.set_is_stroke(true);
    gal.set_is_fill(false);
    gal.set_stroke_color(kicad_gal::Color4d::new(1.0, 0.0, 0.0, 1.0));
    gal.set_line_width(1.0);
    // World (10, 10)-(10, 12) => scaled (20, 20)-(20, 24) => +5 => device
    // x=25, y in 20..24.
    gal.draw_line(Vector2D::new(10.0, 10.0), Vector2D::new(10.0, 12.0));
    gal.restore();
    gal.end_drawing();

    let pixmap = gal.screen_pixmap();
    let w = pixmap.width() as usize;
    let px = |x: usize, y: usize| pixmap.pixels()[y * w + x];
    assert!(px(25, 22).red() > 200, "transformed line missing");
    assert_eq!(px(15, 11).red(), 0, "line drawn at untransformed position");
}

#[test]
fn transform_matrix3x3_matches_component_mapping() {
    // GAL::Transform takes a MATRIX3x3D; the Cairo GAL maps it as
    // xx=m[0][0], yx=m[1][0], xy=m[0][1], yy=m[1][1], x0=m[0][2], y0=m[1][2].
    let mut gal = RasterGal::new(64, 64, &GalDisplayOptions::default()).unwrap();
    gal.set_world_unit_length(1.0);
    gal.set_screen_dpi(1.0);
    gal.set_zoom_factor(1.0);
    gal.set_look_at_point(Vector2D::new(32.0, 32.0));
    gal.begin_drawing();

    let mut m = Matrix3x3D::identity();
    m.set_translation(Vector2D::new(7.0, 3.0));
    gal.transform(&m);

    gal.set_is_stroke(true);
    gal.set_stroke_color(kicad_gal::Color4d::new(0.0, 1.0, 0.0, 1.0));
    gal.set_line_width(1.0);
    gal.draw_line(Vector2D::new(10.0, 10.0), Vector2D::new(10.0, 14.0));
    gal.end_drawing();

    let pixmap = gal.screen_pixmap();
    let w = pixmap.width() as usize;
    let px = |x: usize, y: usize| pixmap.pixels()[y * w + x];
    assert!(px(17, 14).green() > 200, "translated line missing");
}
