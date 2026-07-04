//! Zoom-to-fit math against hand-computed expectations
//! (`COMMON_TOOLS::doZoomFit( ZOOM_FIT_ALL )`, common/tool/common_tools.cpp:322-409).
//!
//! The canvas is 1286×1045 — the parity rig's canvas crop size — and the
//! GAL runs pcbnew units: worldScale(zoom=1) = DPI(91) · (1e-9/0.0254 inch
//! per IU) · 1.0.

mod common;

use approx::assert_relative_eq;
use common::make_pcbnew_view;
use kicad_math::{Box2I, Vector2I};
use kicad_view::zoom_fit_screen;

const W: u32 = 1286;
const H: u32 = 1045;

/// worldScale at zoom 1.0 for pcbnew defaults (kicad-gal `GalState::new`).
fn world_scale_at_unit_zoom() -> f64 {
    91.0 * (1e-9 / 0.0254) * 1.0
}

fn bbox(x: i32, y: i32, w: i32, h: i32) -> Box2I {
    Box2I::from_pos_size(Vector2I::new(x, y), Vector2I::new(w, h))
}

#[test]
fn zoom_fit_width_limited_board() {
    // 100 mm × 80 mm board at (100 mm, 50 mm): width is the binding axis.
    let (mut view, _gal, _painter) = make_pcbnew_view(W, H);
    let extents = bbox(100_000_000, 50_000_000, 100_000_000, 80_000_000);

    zoom_fit_screen(&mut view, &extents, &Box2I::default());

    // Hand computation, independently of the implementation:
    //   ssize = clientSize / worldScale(zoom=1)
    //   scale = 1 / max( vx/ssx, vy/ssy ) / 1.04       (H = 1045 ≥ 768)
    let ws = world_scale_at_unit_zoom();
    let ssx = f64::from(W) / ws;
    let ssy = f64::from(H) / ws;
    let vx = 100_000_000.0;
    let vy = 80_000_000.0;
    assert!(vx / ssx > vy / ssy, "test premise: width-limited");
    let expected = (1.0 / (vx / ssx)) / 1.04;

    assert_relative_eq!(view.get_scale(), expected, max_relative = 1e-12);

    // Center = BOX2I::Centre() (integer division), converted to double.
    assert_eq!(view.get_center().x, 150_000_000.0);
    assert_eq!(view.get_center().y, 90_000_000.0);

    // The fitted board must be fully inside the viewport with the 4% margin.
    let vp = view.get_viewport();
    assert!(vp.get_width() >= vx && vp.get_height() >= vy);
    assert_relative_eq!(vp.get_width(), vx * 1.04, max_relative = 1e-9);
}

#[test]
fn zoom_fit_height_limited_board() {
    // 40 mm × 200 mm board: height is the binding axis.
    let (mut view, _gal, _painter) = make_pcbnew_view(W, H);
    let extents = bbox(-20_000_000, -100_000_000, 40_000_000, 200_000_000);

    zoom_fit_screen(&mut view, &extents, &Box2I::default());

    let ws = world_scale_at_unit_zoom();
    let ssx = f64::from(W) / ws;
    let ssy = f64::from(H) / ws;
    let vx = 40_000_000.0;
    let vy = 200_000_000.0;
    assert!(vy / ssy > vx / ssx, "test premise: height-limited");
    let expected = (1.0 / (vy / ssy)) / 1.04;

    assert_relative_eq!(view.get_scale(), expected, max_relative = 1e-12);
    assert_eq!(view.get_center().x, 0.0);
    assert_eq!(view.get_center().y, 0.0);

    let vp = view.get_viewport();
    assert_relative_eq!(vp.get_height(), vy * 1.04, max_relative = 1e-9);
}

#[test]
fn zoom_fit_small_canvas_uses_ten_percent_margin() {
    // Client height < 768 px switches margin_scale_factor to 1.10
    // (common_tools.cpp:385-386).
    let (mut view, _gal, _painter) = make_pcbnew_view(800, 600);
    let extents = bbox(0, 0, 100_000_000, 80_000_000);

    zoom_fit_screen(&mut view, &extents, &Box2I::default());

    let ws = world_scale_at_unit_zoom();
    let ssx = 800.0 / ws;
    let ssy = 600.0 / ws;
    let binding = f64::max(100_000_000.0 / ssx, 80_000_000.0 / ssy);
    let expected = (1.0 / binding) / 1.10;

    assert_relative_eq!(view.get_scale(), expected, max_relative = 1e-12);
}

#[test]
fn zoom_fit_empty_extents_fall_back_to_default_bbox() {
    // Empty document extents → canvas->GetDefaultViewBBox() (the drawing
    // sheet), common_tools.cpp:365-366.
    let (mut view, _gal, _painter) = make_pcbnew_view(W, H);
    let default_box = bbox(0, 0, 297_000_000, 210_000_000); // A4 sheet

    zoom_fit_screen(&mut view, &Box2I::default(), &default_box);

    let ws = world_scale_at_unit_zoom();
    let ssx = f64::from(W) / ws;
    let ssy = f64::from(H) / ws;
    let binding = f64::max(297_000_000.0 / ssx, 210_000_000.0 / ssy);
    let expected = (1.0 / binding) / 1.04;

    assert_relative_eq!(view.get_scale(), expected, max_relative = 1e-12);
    assert_eq!(view.get_center().x, 148_500_000.0);
    assert_eq!(view.get_center().y, 105_000_000.0);
}

#[test]
fn zoom_fit_degenerate_input_centers_origin() {
    // Both boxes empty → scale is not finite → SetCenter( 0, 0 ), scale
    // stays at the probe value 1.0 (common_tools.cpp:372-379).
    let (mut view, _gal, _painter) = make_pcbnew_view(W, H);

    zoom_fit_screen(&mut view, &Box2I::default(), &Box2I::default());

    assert_eq!(view.get_scale(), 1.0);
    assert_eq!(view.get_center(), kicad_math::Vector2D::new(0.0, 0.0));
}

#[test]
fn zoom_fit_centre_uses_integer_division() {
    // BOX2I::Centre() is integer math: origin + size/2 truncates.
    let (mut view, _gal, _painter) = make_pcbnew_view(W, H);
    let extents = bbox(1, 1, 5, 5); // centre = (1 + 2, 1 + 2) = (3, 3)

    zoom_fit_screen(&mut view, &extents, &Box2I::default());

    assert_eq!(view.get_center().x, 3.0);
    assert_eq!(view.get_center().y, 3.0);
}
