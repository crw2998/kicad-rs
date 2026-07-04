//! Mini-render smoke test: fake `ViewItem`s painting rectangles through a
//! fake `Painter` into the real `RasterGal`, asserting draw order across
//! layers and render targets by inspecting pixels.

mod common;

use std::rc::Rc;

use common::{RectItem, make_unit_view, pixel, rect, render_frame, take_log};
use kicad_gal::RenderTarget;
use kicad_math::Vector2D;
use kicad_settings::color4d::Color4d;
use kicad_view::view_item::ViewItem;

const W: u32 = 128;
const H: u32 = 128;

const RED: Color4d = Color4d { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
const GREEN: Color4d = Color4d { r: 0.0, g: 1.0, b: 0.0, a: 1.0 };
const BLUE: Color4d = Color4d { r: 0.0, g: 0.0, b: 1.0, a: 1.0 };

#[test]
fn layer_order_decides_pixels() {
    let (mut view, gal, _painter) = make_unit_view(W, H, true);
    // Cairo-style canvas: every layer NONCACHED (pcb_draw_panel_gal.cpp:675).
    view.set_layer_target(10, RenderTarget::Noncached);
    view.set_layer_target(20, RenderTarget::Noncached);

    let red = RectItem::new(1, rect(30, 30, 60, 60), &[10]);
    red.color.set(RED);
    let blue = RectItem::new(2, rect(40, 40, 60, 60), &[20]);
    blue.color.set(BLUE);
    view.add(red);
    view.add(blue);

    render_frame(&mut view, &gal);

    // Layer 20 (order 20) draws first, layer 10 (order 10) on top → the
    // overlap is red.
    assert_eq!(pixel(&gal, 64, 64), [255, 0, 0, 255]);
    // Blue-only area.
    assert_eq!(pixel(&gal, 95, 95), [0, 0, 255, 255]);
    // Background.
    assert_eq!(pixel(&gal, 5, 5), [0, 0, 0, 255]);

    // Push layer 10 below layer 20 and re-render: overlap turns blue.
    view.set_layer_order(10, 30, true);
    render_frame(&mut view, &gal);
    assert_eq!(pixel(&gal, 64, 64), [0, 0, 255, 255]);
}

#[test]
fn overlay_target_composites_on_top() {
    let (mut view, gal, _painter) = make_unit_view(W, H, true);
    view.set_layer_target(10, RenderTarget::Noncached);
    // Overlay layer *below* in layer order — the OVERLAY buffer still
    // composites over the main buffer in GAL::EndDrawing.
    view.set_layer_target(30, RenderTarget::Overlay);

    let red = RectItem::new(1, rect(30, 30, 60, 60), &[10]);
    red.color.set(RED);
    let green = RectItem::new(2, rect(50, 50, 20, 20), &[30]);
    green.color.set(GREEN);
    view.add(red);
    view.add(green);

    render_frame(&mut view, &gal);

    assert_eq!(pixel(&gal, 60, 60), [0, 255, 0, 255], "overlay wins the overlap");
    assert_eq!(pixel(&gal, 35, 35), [255, 0, 0, 255], "main target visible elsewhere");
}

#[test]
fn draw_priority_decides_pixels_within_a_layer() {
    let (mut view, gal, _painter) = make_unit_view(W, H, true);
    view.set_layer_target(10, RenderTarget::Noncached);
    view.use_draw_priority(true);

    let red = RectItem::new(1, rect(30, 30, 60, 60), &[10]);
    red.color.set(RED);
    let blue = RectItem::new(2, rect(30, 30, 60, 60), &[10]);
    blue.color.set(BLUE);

    // Higher priority draws later → on top.
    view.add_with_priority(red, 1);
    view.add_with_priority(blue, 0);

    render_frame(&mut view, &gal);
    assert_eq!(pixel(&gal, 64, 64), [255, 0, 0, 255]);

    view.reverse_draw_order(true);
    view.mark_dirty();
    render_frame(&mut view, &gal);
    assert_eq!(pixel(&gal, 64, 64), [0, 0, 255, 255]);
}

#[test]
fn hidden_layer_and_item_leave_background() {
    let (mut view, gal, _painter) = make_unit_view(W, H, true);
    view.set_layer_target(10, RenderTarget::Noncached);

    let red = RectItem::new(1, rect(30, 30, 60, 60), &[10]);
    red.color.set(RED);
    let handle = view.add(red);

    render_frame(&mut view, &gal);
    assert_eq!(pixel(&gal, 64, 64), [255, 0, 0, 255]);

    view.set_layer_visible(10, false);
    view.mark_dirty();
    render_frame(&mut view, &gal);
    assert_eq!(pixel(&gal, 64, 64), [0, 0, 0, 255]);

    view.set_layer_visible(10, true);
    view.hide(handle, true, false);
    view.mark_dirty();
    render_frame(&mut view, &gal);
    assert_eq!(pixel(&gal, 64, 64), [0, 0, 0, 255]);
}

#[test]
fn view_overlay_draws_recorded_commands() {
    let (mut view, gal, _painter) = make_unit_view(W, H, true);
    // LAYER_GP_OVERLAY = 286 → put it on the OVERLAY target like pcbnew.
    view.set_layer_target(kicad_view::layer_ids::LAYER_GP_OVERLAY, RenderTarget::Overlay);

    let (overlay, _handle) = view.make_overlay();
    overlay.set_is_fill(true);
    overlay.set_is_stroke(false);
    overlay.set_fill_color(GREEN);
    overlay.rectangle(Vector2D::new(20.0, 20.0), Vector2D::new(50.0, 50.0));

    render_frame(&mut view, &gal);
    assert_eq!(pixel(&gal, 30, 30), [0, 255, 0, 255]);
    assert_eq!(pixel(&gal, 80, 80), [0, 0, 0, 255]);

    // Clearing the overlay and updating removes the drawing.
    overlay.clear();
    view.mark_dirty();
    render_frame(&mut view, &gal);
    assert_eq!(pixel(&gal, 30, 30), [0, 0, 0, 255]);
}

#[test]
fn view_group_draws_children_with_layer_visibility_remap() {
    let (mut view, gal, painter) = make_unit_view(W, H, true);
    view.set_layer_target(kicad_view::layer_ids::LAYER_SELECT_OVERLAY, RenderTarget::Overlay);

    // A child on layer 10 drawn through the group (selection-style).
    let red = RectItem::new(7, rect(30, 30, 60, 60), &[10]);
    red.color.set(RED);

    let group = view.preview_group().expect("ctor preview group");
    group.add(red.clone() as Rc<dyn ViewItem>);
    let group_item: Rc<dyn ViewItem> = group;
    let group_handle = view.handle_for(&group_item).expect("preview is registered");
    view.update(group_handle);

    render_frame(&mut view, &gal);
    assert_eq!(pixel(&gal, 64, 64), [255, 0, 0, 255]);
    assert!(take_log(&painter).contains(&(7, 10)));

    // A hidden layer hides the child inside the group, too.
    view.set_layer_visible(10, false);
    view.mark_dirty();
    render_frame(&mut view, &gal);
    assert_eq!(pixel(&gal, 64, 64), [0, 0, 0, 255]);
}
