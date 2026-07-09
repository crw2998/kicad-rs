//! Item bounding boxes for the align/distribute/rotate-centre math, reusing the
//! gui-parity-verified `FOOTPRINT::GetBoundingBox` / per-item `GetBoundingBox`
//! ports in `kicad-pcb-painter::bbox`.
//!
//! `BoardCtx::new` runs a full DRC-engine + connectivity precompute (for the
//! *display* clearance rings), which `GetBoundingBox` does not use, so we
//! construct a `BoardCtx` directly from its public fields to skip that cost.
//! Footprint text-visibility gating is bypassed with `assume_all_visible`
//! (matching the pristine-config default where refs/values are visible).

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use kicad_math::box2::Box2I;
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::footprint::Footprint;
use kicad_pcb_painter::bbox as pbbox;
use kicad_pcb_painter::BoardCtx;

use crate::item::BoardItemValue;

/// Build a lightweight [`BoardCtx`] over a clone of `board` (bbox needs no
/// clearances/connectivity).
pub fn build_ctx(board: &Board) -> Rc<BoardCtx> {
    let enabled = board.enabled_layers();
    Rc::new(BoardCtx {
        board: board.clone(),
        visible_layers: enabled,
        enabled_layers: enabled,
        visible_elements: BTreeSet::new(),
        max_error: board.design_settings.max_error,
        connected_on_layer: BTreeMap::new(),
        pad_clearance: BTreeMap::new(),
        locked_shadow_margin: 0,
        biggest_clearance: 0,
        max_clearance: 0,
        pad_clearance_display: Cell::new(false),
    })
}

/// `FOOTPRINT::GetBoundingBox( aIncludeText )`.
pub fn footprint_bbox(ctx: &BoardCtx, fp: &Footprint, include_text: bool) -> Box2I {
    pbbox::footprint_bounding_box_vis(ctx, fp, include_text, true)
}

fn track_item_bbox(t: &TrackItem) -> Box2I {
    match t {
        TrackItem::Track(s) => pbbox::track_bounding_box(s),
        TrackItem::Arc(a) => pbbox::arc_bounding_box(a),
        TrackItem::Via(v) => pbbox::via_bounding_box(v),
    }
}

/// `BOARD_ITEM::GetBoundingBox()` for align/distribute: footprints use the
/// text-excluded box (align_distribute_tool.cpp `getBoundingBox`), everything
/// else its own default box.
pub fn align_bbox(ctx: &BoardCtx, board: &Board, v: &BoardItemValue) -> Box2I {
    match v {
        BoardItemValue::Footprint(f) => footprint_bbox(ctx, f, false),
        BoardItemValue::Track(t) => track_item_bbox(t),
        BoardItemValue::Zone(z) => pbbox::zone_bounding_box(z),
        BoardItemValue::Drawing(d) => pbbox::drawing_bounding_box(board, d).unwrap_or_default(),
    }
}

/// `BOARD_ITEM::GetBoundingBox()` default (footprint text-included) — the box
/// `SELECTION::GetCenter()` merges for the rotate/mirror pivot.
pub fn default_bbox(ctx: &BoardCtx, board: &Board, v: &BoardItemValue) -> Box2I {
    match v {
        BoardItemValue::Footprint(f) => footprint_bbox(ctx, f, true),
        other => align_bbox(ctx, board, other),
    }
}
