//! Viewport / scale / center math: round-trips, clamps and boundary
//! handling (`VIEW::SetScale/SetCenter/SetViewport/GetViewport/ToWorld/
//! ToScreen`, view.cpp:538-724).

mod common;

use approx::assert_relative_eq;
use common::make_pcbnew_view;
use kicad_gal::Gal;
use kicad_math::{Box2D, Vector2D};

const W: u32 = 1286;
const H: u32 = 1045;

#[test]
fn to_world_to_screen_round_trip() {
    let (mut view, _gal, _painter) = make_pcbnew_view(W, H);
    view.set_scale(2.5);
    view.set_center(Vector2D::new(75_000_000.0, 40_000_000.0));

    let p = Vector2D::new(123.0, 456.0);
    let w = view.to_world(p, true);
    let back = view.to_screen(w, true);
    assert_relative_eq!(back.x, p.x, max_relative = 1e-9);
    assert_relative_eq!(back.y, p.y, max_relative = 1e-9);

    // Size conversions are reciprocal (ToWorld(double) takes |.|).
    let s = 37.5;
    assert_relative_eq!(
        view.to_screen_size(view.to_world_size(s)),
        s,
        max_relative = 1e-9
    );
}

#[test]
fn set_scale_clamps_to_limits() {
    let (mut view, _gal, _painter) = make_pcbnew_view(W, H);

    // Defaults from the VIEW ctor: min 0.2, max 50000.
    view.set_scale(0.0001);
    assert_eq!(view.get_scale(), 0.2);

    view.set_scale(1e9);
    assert_eq!(view.get_scale(), 50000.0);

    view.set_scale(3.25);
    assert_eq!(view.get_scale(), 3.25);

    // Custom limits.
    view.set_scale_limits(100.0, 1.0);
    view.set_scale(0.5);
    assert_eq!(view.get_scale(), 1.0);
    view.set_scale(500.0);
    assert_eq!(view.get_scale(), 100.0);
}

#[test]
fn set_scale_preserves_anchor() {
    let (mut view, _gal, _painter) = make_pcbnew_view(W, H);
    view.set_scale(1.0);
    view.set_center(Vector2D::new(50_000_000.0, 50_000_000.0));

    // The anchor point must stay at the same screen position after zooming.
    let anchor = Vector2D::new(20_000_000.0, 30_000_000.0);
    let screen_before = view.to_screen(anchor, true);

    view.set_scale_anchored(2.0, anchor);

    let screen_after = view.to_screen(anchor, true);
    assert_relative_eq!(screen_after.x, screen_before.x, max_relative = 1e-9);
    assert_relative_eq!(screen_after.y, screen_before.y, max_relative = 1e-9);
    assert_eq!(view.get_scale(), 2.0);
}

#[test]
fn set_center_clamps_to_boundary() {
    let (mut view, _gal, _painter) = make_pcbnew_view(W, H);

    let mut boundary = Box2D::default();
    boundary.set_origin(Vector2D::new(-100.0, -200.0));
    boundary.set_size(200.0, 400.0);
    view.set_boundary(boundary);

    // Inside: unchanged.
    view.set_center(Vector2D::new(10.0, 20.0));
    assert_eq!(view.get_center(), Vector2D::new(10.0, 20.0));

    // Outside on +x and -y: clamped per axis.
    view.set_center(Vector2D::new(500.0, -500.0));
    assert_eq!(view.get_center(), Vector2D::new(100.0, -200.0));

    // Outside on -x and +y.
    view.set_center(Vector2D::new(-500.0, 500.0));
    assert_eq!(view.get_center(), Vector2D::new(-100.0, 200.0));
}

#[test]
fn viewport_round_trip() {
    let (mut view, _gal, _painter) = make_pcbnew_view(W, H);
    view.set_scale(1.0);

    // A viewport with the exact canvas aspect ratio round-trips.
    let aspect = f64::from(W) / f64::from(H);
    let height = 60_000_000.0;
    let mut requested = Box2D::default();
    requested.set_origin(Vector2D::new(10_000_000.0, 20_000_000.0));
    requested.set_size(height * aspect, height);

    view.set_viewport(&requested);
    let got = view.get_viewport();

    // NOTE(kicad parity): the world-screen matrix translation is
    // `screenSize / 2` with *integer* division ("deliberately dividing
    // integers to avoid fractional pixel offsets",
    // graphics_abstraction_layer.cpp:205-208). With the odd canvas height
    // (1045) the viewport centre sits half a pixel below the requested
    // centre; the even width round-trips exactly.
    let half_pixel_y = 0.5 * got.get_height() / f64::from(H);
    assert_relative_eq!(got.centre().x, requested.centre().x, max_relative = 1e-9);
    assert_relative_eq!(
        got.centre().y,
        requested.centre().y + half_pixel_y,
        max_relative = 1e-9
    );
    assert_relative_eq!(got.get_width(), requested.get_width(), max_relative = 1e-9);
    assert_relative_eq!(got.get_height(), requested.get_height(), max_relative = 1e-9);

    // A viewport wider than the canvas aspect: width fits exactly, height
    // is padded (zoom = 1 / max(vx/ssx, vy/ssy)).
    let mut wide = Box2D::default();
    wide.set_origin(Vector2D::new(0.0, 0.0));
    wide.set_size(100_000_000.0, 10_000_000.0);

    view.set_viewport(&wide);
    let got = view.get_viewport();
    assert_relative_eq!(got.get_width(), wide.get_width(), max_relative = 1e-9);
    assert!(got.get_height() > wide.get_height());
    let half_pixel_y = 0.5 * got.get_height() / f64::from(H);
    assert_relative_eq!(got.centre().x, wide.centre().x, max_relative = 1e-9);
    assert_relative_eq!(
        got.centre().y,
        wide.centre().y + half_pixel_y,
        max_relative = 1e-9
    );
}

#[test]
fn mirror_flags() {
    let (mut view, gal, _painter) = make_pcbnew_view(W, H);

    assert!(!view.is_mirrored_x());
    assert!(!view.is_mirrored_y());

    view.mark_clean();
    view.set_mirror(true, false);
    assert!(view.is_mirrored_x());
    assert!(view.is_dirty(), "SetMirror must mark the view dirty");
    assert!(gal.borrow().is_flipped_x());

    view.set_mirror(false, false);
    assert!(!gal.borrow().is_flipped_x());
}
