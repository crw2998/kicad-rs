//! Core VIEW behavior tests (hand-built; KiCad has no C++ unit tests for
//! `common/view/`): layer z-order + top-layer promotion, draw priority,
//! LOD gating, dirty-target propagation, required layers, item
//! visibility/hide semantics and R-tree indexing through the VIEW API.

mod common;

use std::rc::Rc;

use common::{RectItem, make_unit_view, rect, render_frame, take_log};
use kicad_gal::RenderTarget;
use kicad_view::view::{TOP_LAYER_MODIFIER, VIEW_MAX_LAYERS};
use kicad_view::view_item::{LOD_HIDE, LOD_SHOW, ViewItem, update_flags};

const W: u32 = 128;
const H: u32 = 128;

fn noncached(view: &mut kicad_view::View, layers: &[i32]) {
    for l in layers {
        view.set_layer_target(*l, RenderTarget::Noncached);
    }
}

// ---------------------------------------------------------------------
// Layer z-order
// ---------------------------------------------------------------------

#[test]
fn constants_match_cpp() {
    assert_eq!(VIEW_MAX_LAYERS, 2048);
    assert_eq!(TOP_LAYER_MODIFIER, -2048);
}

#[test]
fn draw_order_is_descending_rendering_order() {
    // Default renderingOrder == layer id; the ordered pass draws the largest
    // order first (bottom) and the smallest last (top).
    let (mut view, gal, painter) = make_unit_view(W, H, false);
    noncached(&mut view, &[10, 20]);

    let a = RectItem::new(1, rect(10, 10, 40, 40), &[10]);
    let b = RectItem::new(2, rect(20, 20, 40, 40), &[20]);
    view.add(a);
    view.add(b);

    render_frame(&mut view, &gal);
    let log = take_log(&painter);
    assert_eq!(log, vec![(2, 20), (1, 10)], "layer 20 must be drawn before layer 10");
}

#[test]
fn sort_layers_descending_and_stable_ties() {
    let (mut view, _gal, _painter) = make_unit_view(W, H, false);

    view.set_layer_order(7, 100, false);
    view.set_layer_order(9, 100, false);
    view.set_layer_order(3, 50, false);
    view.sort_ordered_layers();

    let mut ids = vec![3, 9, 7];
    view.sort_layers(&mut ids);
    // Descending by order; the 100s keep their given order (stable sort).
    assert_eq!(ids, vec![9, 7, 3]);
}

#[test]
fn registration_tie_draw_order_is_ascending_layer_id() {
    // Two layers with the same renderingOrder: our stable sort keeps the
    // map-iteration (ascending id) order, so layer 7 draws before layer 9.
    let (mut view, gal, painter) = make_unit_view(W, H, false);
    noncached(&mut view, &[7, 9]);

    view.set_layer_order(7, 100, false);
    view.set_layer_order(9, 100, false);
    view.sort_ordered_layers();

    view.add(RectItem::new(1, rect(0, 0, 10, 10), &[9]));
    view.add(RectItem::new(2, rect(0, 0, 10, 10), &[7]));

    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![(2, 7), (1, 9)]);
}

#[test]
fn top_layer_promotion() {
    let (mut view, gal, painter) = make_unit_view(W, H, false);
    noncached(&mut view, &[10, 20]);

    view.add(RectItem::new(1, rect(0, 0, 10, 10), &[10]));
    view.add(RectItem::new(2, rect(0, 0, 10, 10), &[20]));

    // Default: 20 drawn first (bottom).
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![(2, 20), (1, 10)]);

    // Promote layer 20 on top: order 20 + (-2048) < 10, so 20 draws last.
    view.set_top_layer(20, true);
    assert_eq!(view.get_layer_order(20), 20 + TOP_LAYER_MODIFIER);
    assert_eq!(view.get_top_layer(), 20);
    view.update_all_layers_order();

    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![(1, 10), (2, 20)]);

    // Disable the modifier: original order comes back.
    view.enable_top_layer(false);
    assert_eq!(view.get_layer_order(20), 20);
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![(2, 20), (1, 10)]);

    // Re-enable, then clear the top-layer set.
    view.enable_top_layer(true);
    assert_eq!(view.get_layer_order(20), 20 + TOP_LAYER_MODIFIER);
    view.clear_top_layers();
    assert_eq!(view.get_layer_order(20), 20);
    assert_eq!(view.get_top_layer(), 0);
}

// ---------------------------------------------------------------------
// Draw priority
// ---------------------------------------------------------------------

#[test]
fn draw_priority_orders_items_within_a_layer() {
    let (mut view, gal, painter) = make_unit_view(W, H, false);
    noncached(&mut view, &[10]);
    view.use_draw_priority(true);

    // Insert out of priority order.
    let c = RectItem::new(3, rect(0, 0, 30, 30), &[10]);
    let a = RectItem::new(1, rect(0, 0, 30, 30), &[10]);
    let b = RectItem::new(2, rect(0, 0, 30, 30), &[10]);
    view.add_with_priority(c, 2);
    view.add_with_priority(a, 0);
    view.add_with_priority(b, 1);

    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![(1, 10), (2, 10), (3, 10)]);

    // ReverseDrawOrder flips it.
    view.reverse_draw_order(true);
    view.mark_dirty();
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![(3, 10), (2, 10), (1, 10)]);
}

#[test]
fn sequential_priorities_follow_add_order() {
    let (mut view, gal, painter) = make_unit_view(W, H, false);
    noncached(&mut view, &[10]);
    view.use_draw_priority(true);

    view.add(RectItem::new(5, rect(0, 0, 30, 30), &[10]));
    view.add(RectItem::new(6, rect(0, 0, 30, 30), &[10]));
    view.add(RectItem::new(7, rect(0, 0, 30, 30), &[10]));

    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![(5, 10), (6, 10), (7, 10)]);
}

// ---------------------------------------------------------------------
// LOD gating
// ---------------------------------------------------------------------

#[test]
fn lod_gates_items_at_scale_thresholds() {
    let (mut view, gal, painter) = make_unit_view(W, H, false);
    noncached(&mut view, &[10]);

    // Covers the whole canvas so zooming in never culls it by rect.
    let item = RectItem::new(1, rect(0, 0, W as i32, H as i32), &[10]);
    item.lod.set(2.0); // Shown only when view scale > 2.0 (strict <).
    view.add(item.clone());

    // scale 1.0 < LOD 2.0: hidden.
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![]);

    // scale 4.0 > LOD 2.0: drawn (itemLOD < m_scale).
    view.set_scale(4.0);
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![(1, 10)]);

    // LOD exactly equal to the scale: NOT drawn (strict less-than).
    item.lod.set(4.0);
    view.mark_dirty();
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![]);

    // LOD_HIDE never draws, LOD_SHOW always draws.
    item.lod.set(LOD_HIDE);
    view.mark_dirty();
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![]);

    item.lod.set(LOD_SHOW);
    view.mark_dirty();
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![(1, 10)]);
}

#[test]
fn lod_scale_for_threshold_matches_cpp() {
    let (view, _gal, painter) = make_unit_view(W, H, false);

    // threshold/what, e.g. what=1000 IU at threshold=100 IU → 0.1.
    assert_eq!(kicad_view::lod_scale_for_threshold(&view, 1000, 100), 0.1);
    // what == 0 → LOD_HIDE.
    assert_eq!(kicad_view::lod_scale_for_threshold(&view, 0, 100), LOD_HIDE);
    // Printing → LOD_SHOW regardless.
    painter.borrow_mut().settings.is_printing = true;
    assert_eq!(kicad_view::lod_scale_for_threshold(&view, 1000, 100), LOD_SHOW);
}

// ---------------------------------------------------------------------
// Dirty-target propagation
// ---------------------------------------------------------------------

#[test]
fn dirty_target_propagation() {
    let (mut view, gal, painter) = make_unit_view(W, H, false);
    noncached(&mut view, &[10]);
    view.set_layer_target(20, RenderTarget::Overlay);

    // Enough ballast that one GEOMETRY update stays under the 5% bulk-
    // rebuild threshold of UpdateItems (view.cpp:1604-1609).
    let a = RectItem::new(1, rect(0, 0, 30, 30), &[10]);
    let ha = view.add(a.clone());
    for i in 0..30 {
        view.add(RectItem::new(100 + i, rect(i as i32, 0, 5, 5), &[10]));
    }
    view.add(RectItem::new(2, rect(0, 0, 30, 30), &[20]));

    render_frame(&mut view, &gal);
    take_log(&painter);
    assert!(!view.is_dirty(), "redraw must end clean");

    // A GEOMETRY update below the bulk threshold marks only the item's
    // layer target dirty.
    a.bbox.set(rect(5, 5, 30, 30));
    view.update_with_flags(ha, update_flags::GEOMETRY);
    assert!(view.has_pending_item_updates());
    view.update_items();
    assert!(view.is_target_dirty(RenderTarget::Noncached));
    assert!(!view.is_target_dirty(RenderTarget::Overlay));

    // Above the threshold, the bulk R-tree rebuild marks every layer that
    // holds items — the OVERLAY layer included.
    view.mark_clean();
    for handle in view.handles() {
        view.update_with_flags(handle, update_flags::GEOMETRY);
    }
    view.update_items();
    assert!(view.is_target_dirty(RenderTarget::Noncached));
    assert!(view.is_target_dirty(RenderTarget::Overlay));

    // Layer visibility change marks that layer's target dirty.
    view.mark_clean();
    view.set_layer_visible(20, false);
    assert!(view.is_target_dirty(RenderTarget::Overlay));
    assert!(!view.is_target_dirty(RenderTarget::Noncached));
    // Setting it to the same value is a no-op.
    view.mark_clean();
    view.set_layer_visible(20, false);
    assert!(!view.is_dirty());
    view.set_layer_visible(20, true);
}

#[test]
fn only_dirty_targets_are_redrawn() {
    let (mut view, gal, painter) = make_unit_view(W, H, false);
    noncached(&mut view, &[10]);
    view.set_layer_target(20, RenderTarget::Overlay);

    view.add(RectItem::new(1, rect(0, 0, 30, 30), &[10]));
    view.add(RectItem::new(2, rect(0, 0, 30, 30), &[20]));

    render_frame(&mut view, &gal);
    take_log(&painter);

    // Mark only the OVERLAY target dirty: the NONCACHED layer is skipped.
    view.mark_target_dirty(RenderTarget::Overlay);
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![(2, 20)]);

    // Marking NONCACHED dirty redraws everything: ClearTargets() re-marks
    // all targets when CACHED/NONCACHED content changed (view.cpp:1249-1257).
    view.mark_target_dirty(RenderTarget::Noncached);
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![(2, 20), (1, 10)]);
}

// ---------------------------------------------------------------------
// Required layers
// ---------------------------------------------------------------------

#[test]
fn required_layers_gate_rendering() {
    let (mut view, gal, painter) = make_unit_view(W, H, false);
    noncached(&mut view, &[10, 11, 12]);

    view.add(RectItem::new(1, rect(0, 0, 30, 30), &[10]));
    view.set_required(10, 11, true);

    // Required layer visible: drawn.
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![(1, 10)]);

    // Required layer hidden: layer 10 not drawn even though visible itself.
    view.set_layer_visible(11, false);
    view.mark_dirty();
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![]);

    // Recursive requirement: 10 needs 11, 11 needs 12; hiding 12 hides 10.
    view.set_layer_visible(11, true);
    view.set_required(11, 12, true);
    view.set_layer_visible(12, false);
    view.mark_dirty();
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![]);

    view.set_layer_visible(12, true);
    view.mark_dirty();
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![(1, 10)]);
}

#[test]
fn set_required_removal_erases_layer_zero_bug() {
    // NOTE(kicad parity): VIEW::SetRequired( a, b, false ) erases the *bool*
    // (layer id 0), not aRequiredId — view.cpp:487. Ported bug-for-bug.
    let (mut view, gal, painter) = make_unit_view(W, H, false);
    noncached(&mut view, &[10, 11]);

    view.add(RectItem::new(1, rect(0, 0, 30, 30), &[10]));
    view.set_required(10, 11, true);
    view.set_required(10, 11, false); // does NOT remove 11 from the set
    view.set_layer_visible(11, false);

    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![], "the bogus erase must leave 11 required");
}

// ---------------------------------------------------------------------
// Item visibility / hide flags
// ---------------------------------------------------------------------

#[test]
fn item_visibility_flags() {
    let (mut view, gal, painter) = make_unit_view(W, H, false);
    noncached(&mut view, &[10]);

    let item = RectItem::new(1, rect(0, 0, 30, 30), &[10]);
    let handle = view.add(item);

    assert!(view.is_visible(handle));
    assert!(view.has_item(handle));

    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![(1, 10)]);

    // SetVisible(false): isRenderable() == false.
    view.set_visible(handle, false);
    view.mark_dirty();
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![]);
    assert!(!view.is_visible(handle));

    // Hide() on an invisible item is a no-op (C++ early-returns).
    view.hide(handle, true, true);
    assert!(!view.is_hidden_on_overlay(handle));

    // Hidden items are not renderable either (flags must equal VISIBLE).
    view.set_visible(handle, true);
    view.hide(handle, true, false);
    view.mark_dirty();
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![]);

    // Un-hide clears HIDDEN and OVERLAY_HIDDEN.
    view.hide(handle, false, false);
    view.mark_dirty();
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![(1, 10)]);

    // hide(…, aHideOverlay = true) sets the overlay flag.
    view.hide(handle, true, true);
    assert!(view.is_hidden_on_overlay(handle));
    view.hide(handle, false, false);
    assert!(!view.is_hidden_on_overlay(handle));
}

// ---------------------------------------------------------------------
// R-tree indexing through the VIEW API
// ---------------------------------------------------------------------

#[test]
fn rtree_add_remove_update_query() {
    let (mut view, _gal, _painter) = make_unit_view(W, H, false);
    noncached(&mut view, &[10]);
    // The ctor-registered preview group has a maximum bbox and would hit
    // every query (exactly like C++); drop it for exact-result assertions.
    view.clear();

    let a = RectItem::new(1, rect(0, 0, 10, 10), &[10]);
    let b = RectItem::new(2, rect(50, 50, 10, 10), &[10]);
    let ha = view.add(a.clone());
    let hb = view.add(b);

    // Query around item A only.
    let hits = view.query(&rect(0, 0, 20, 20));
    assert_eq!(hits, vec![(ha, 10)]);

    // Touching counts as a hit (touch-or-within semantics).
    let hits = view.query(&rect(10, 10, 5, 5));
    assert_eq!(hits, vec![(ha, 10)]);

    // Query covering both; hidden layers are skipped.
    let hits = view.query(&rect(0, 0, 100, 100));
    assert_eq!(hits.len(), 2);
    view.set_layer_visible(10, false);
    assert_eq!(view.query(&rect(0, 0, 100, 100)).len(), 0);
    view.set_layer_visible(10, true);

    // displayOnly layers are skipped by queries.
    view.set_layer_display_only(10, true);
    assert_eq!(view.query(&rect(0, 0, 100, 100)).len(), 0);
    view.set_layer_display_only(10, false);

    // GEOMETRY update re-indexes the moved item.
    a.bbox.set(rect(100, 100, 10, 10));
    view.update_with_flags(ha, update_flags::GEOMETRY);
    view.update_items();
    assert_eq!(view.query(&rect(0, 0, 20, 20)), vec![]);
    assert_eq!(view.query(&rect(95, 95, 20, 20)), vec![(ha, 10)]);

    // LAYERS update moves the item to another layer's tree.
    a.layers.replace(vec![11]);
    view.set_layer_target(11, RenderTarget::Noncached);
    view.update_with_flags(ha, update_flags::LAYERS);
    view.update_items();
    assert_eq!(view.query(&rect(95, 95, 20, 20)), vec![(ha, 11)]);

    // Remove takes the item out of every tree; the handle goes stale.
    view.remove(ha);
    assert!(!view.has_item(ha));
    assert_eq!(view.query(&rect(95, 95, 20, 20)), vec![]);
    assert_eq!(view.query(&rect(0, 0, 200, 200)), vec![(hb, 10)]);
}

#[test]
fn query_returns_top_of_stack_first() {
    let (mut view, _gal, _painter) = make_unit_view(W, H, false);
    noncached(&mut view, &[10, 20]);
    view.clear(); // drop the max-bbox preview group (see above)

    let ha = view.add(RectItem::new(1, rect(0, 0, 10, 10), &[10]));
    let hb = view.add(RectItem::new(2, rect(0, 0, 10, 10), &[20]));

    // Draw order is 20 then 10, so layer 10 is on top and returned first.
    let hits = view.query(&rect(0, 0, 5, 5));
    assert_eq!(hits, vec![(ha, 10), (hb, 20)]);
}

#[test]
fn items_with_no_valid_layers_never_render() {
    let (mut view, gal, painter) = make_unit_view(W, H, false);
    view.clear(); // the preview group would otherwise take the pending flag

    // C++ Add() returns before m_allItems registration when the filtered
    // layer list is empty.
    let item = RectItem::new(1, rect(0, 0, 10, 10), &[-3, VIEW_MAX_LAYERS + 5]);
    let handle = view.add(item);

    assert!(view.has_item(handle));
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![]);

    // UpdateAllItems must not touch it (it is not in m_allItems).
    view.update_all_items(update_flags::ALL);
    assert!(!view.has_pending_item_updates());
}

#[test]
fn add_batch_matches_add() {
    let (mut view, gal, painter) = make_unit_view(W, H, false);
    noncached(&mut view, &[10]);
    view.clear(); // drop the max-bbox preview group for the exact query below
    view.use_draw_priority(true);

    let items: Vec<Rc<dyn ViewItem>> = vec![
        RectItem::new(1, rect(0, 0, 10, 10), &[10]),
        RectItem::new(2, rect(20, 0, 10, 10), &[10]),
        RectItem::new(3, rect(40, 0, 10, 10), &[10]),
    ];
    let handles = view.add_batch(items);
    assert_eq!(handles.len(), 3);

    render_frame(&mut view, &gal);
    // Sequential draw priorities assigned in batch order.
    assert_eq!(take_log(&painter), vec![(1, 10), (2, 10), (3, 10)]);
    assert_eq!(view.query(&rect(0, 0, 60, 20)).len(), 3);
}

#[test]
fn clear_empties_the_view() {
    let (mut view, gal, painter) = make_unit_view(W, H, false);
    noncached(&mut view, &[10]);

    let h = view.add(RectItem::new(1, rect(0, 0, 10, 10), &[10]));
    view.clear();

    assert!(!view.has_item(h));
    assert_eq!(view.query(&rect(0, 0, 100, 100)), vec![]);

    view.init_preview();
    render_frame(&mut view, &gal);
    assert_eq!(take_log(&painter), vec![]);
}
