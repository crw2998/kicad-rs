//! Exact bounding-box ports (9.0.2) — these feed the zoom-to-fit viewport,
//! so `BOARD::ComputeBoundingBox` and every per-item `GetBoundingBox` it
//! merges must match real pcbnew bit-for-bit (a bbox error moves every
//! pixel of the render).
//!
//! Simple item bboxes (shape/text/textbox/table/target/dimension/zone) are
//! reused from `kicad_zone_filler::item_transforms` (already exact ports);
//! this module adds the pad/track/via/footprint/board levels.

use kicad_math::box2::box2i_safe;
use kicad_math::{Box2D, Box2I, Vector2D, Vector2I};
use kicad_pcb::board::{BoardDrawingItem, TrackItem};
use kicad_pcb::footprint::{Footprint, FootprintGraphicItem};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pad::Pad;
use kicad_pcb::padstack::PadDrillShape;
use kicad_pcb::pcb_track::{PcbArc, PcbTrack, PcbVia};
use kicad_pcb::zone::Zone;
use kicad_zone_filler::item_transforms::{
    dim_aligned_bounding_box, dim_center_bounding_box, dim_leader_bounding_box,
    dim_orthogonal_bounding_box, dim_radial_bounding_box, shape_bounding_box,
    table_bounding_box, target_bounding_box, text_bounding_box, textbox_bounding_box,
};

use crate::gal_layers::{LAYER_FP_REFERENCES, LAYER_FP_TEXT, LAYER_FP_VALUES};
use crate::items::{mm_to_iu, BoardCtx, PcbItem, ResolvedItem};

use kicad_pcb::board::Board;
use kicad_pcb::pcb_text::PcbText;

/// `PCB_TEXT::GetBoundingBox` with text variables *resolved*
/// (`GetShownText`): the layout width of `${REFERENCE}` is the width of the
/// substituted text, not the raw token — this feeds the zoom-fit bbox.
pub fn text_bounding_box_resolved(
    board: &Board,
    fp: Option<&Footprint>,
    text: &PcbText,
    is_footprint_text: bool,
) -> Box2I {
    let shown = kicad_pcb_plot::text_resolver::shown_text(board, fp, &text.text.text);
    let angle = kicad_pcb_plot::brditems_plotter::text_draw_rotation(text, is_footprint_text);
    let mut rect =
        kicad_pcb_plot::dimension_shapes::eda_text_get_text_box(&text.text, Some(&shown));

    if text.item.is_knockout {
        let margin = kicad_font::gr_text::get_knockout_text_margin(
            text.text.attrs.size,
            text.text.get_effective_text_pen_width(0),
        );
        rect.inflate(margin);
    }

    if !angle.is_zero() {
        rect = rect.get_bounding_box_rotated(text.text.pos, angle);
    }

    rect
}

/// `PAD::GetBoundingBox()` = `BuildEffectiveShapes()`'s
/// `m_effectiveBoundingBox`: the union of the per-unique-layer effective
/// shape bboxes plus the effective hole-shape bbox (pad.cpp:598-643).
pub fn pad_bounding_box(pad: &Pad) -> Box2I {
    let mut bbox: Option<Box2I> = None;

    let mut merge = |b: Box2I| match bbox.as_mut() {
        None => bbox = Some(b),
        Some(acc) => {
            acc.merge(&b);
        }
    };

    for layer in pad.padstack.unique_layers() {
        for shape in crate::pad_shapes::pad_effective_shapes(pad, layer, kicad_math::ARC_HIGH_DEF / 2) {
            merge(owned_shape_bbox(&shape));
        }
    }

    merge(pad_hole_bbox(pad));

    bbox.unwrap_or_default()
}

fn owned_shape_bbox(shape: &kicad_math::shape_collisions::OwnedShape) -> Box2I {
    use kicad_math::shape_collisions::OwnedShape;
    match shape {
        // SHAPE_CIRCLE::BBox( aClearance = 0 ).
        OwnedShape::Circle(s) => {
            let c = s.get_center();
            let r = s.get_radius();
            Box2I::from_pos_size(
                Vector2I::new(c.x - r, c.y - r),
                Vector2I::new(2 * r, 2 * r),
            )
        }
        OwnedShape::Rect(s) => s.bbox(0),
        OwnedShape::Segment(s) => s.bbox(0),
        OwnedShape::Arc(s) => s.bbox(0),
        OwnedShape::LineChain(s) => s.bbox(0),
        OwnedShape::Simple(s) => s.vertices().bbox(0),
    }
}

/// The `m_effectiveHoleShape` bbox (pad.cpp:621-639).
fn pad_hole_bbox(pad: &Pad) -> Box2I {
    let half_size = Vector2I::new(pad.padstack.drill.size.x / 2, pad.padstack.drill.size.y / 2);
    let half_width;
    let mut half_len = Vector2I::new(0, 0);

    if pad.padstack.drill.shape == PadDrillShape::Circle {
        half_width = half_size.x;
    } else {
        half_width = half_size.x.min(half_size.y);
        half_len = Vector2I::new(half_size.x - half_width, half_size.y - half_width);
    }

    kicad_math::trigo::rotate_point(&mut half_len, pad.padstack.orientation);

    let seg = kicad_math::shape_segment::ShapeSegment::new(
        pad.pos - half_len,
        pad.pos + half_len,
        half_width * 2,
    );
    seg.bbox(0)
}

/// `BOX2ISafe( VECTOR2I pos, VECTOR2L size )` — clamp a [pos, pos+size)
/// rectangle into i32 space.
fn box2i_safe_ps(xmin: i64, ymin: i64, w: i64, h: i64) -> Box2I {
    let d = Box2D::new(
        Vector2D::new(xmin as f64, ymin as f64),
        Vector2D::new(w as f64, h as f64),
    );
    box2i_safe(&d)
}

/// `PCB_TRACK::GetBoundingBox()` (pcb_track.cpp) — segment variant.
pub fn track_bounding_box(track: &PcbTrack) -> Box2I {
    let radius = i64::from((track.width + 1) / 2);

    let xmax = i64::from(track.start.x.max(track.end.x)) + radius;
    let ymax = i64::from(track.start.y.max(track.end.y)) + radius;
    let xmin = i64::from(track.start.x.min(track.end.x)) - radius;
    let ymin = i64::from(track.start.y.min(track.end.y)) - radius;

    // return a rectangle which is [pos,dim) in nature. therefore the +1
    box2i_safe_ps(xmin, ymin, xmax - xmin + 1, ymax - ymin + 1)
}

/// `PCB_TRACK::GetBoundingBox()` — arc variant (effective SHAPE_ARC bbox +
/// end-radius inflation).
pub fn arc_bounding_box(arc: &PcbArc) -> Box2I {
    let radius = (arc.track.width + 1) / 2;

    let eff = kicad_connectivity::effective_shape::arc_effective_shape(arc);
    let mut b: Option<Box2I> = None;
    for s in eff.shapes() {
        let sb = owned_shape_bbox(s);
        match b.as_mut() {
            None => b = Some(sb),
            Some(acc) => {
                acc.merge(&sb);
            }
        }
    }
    let b = b.unwrap_or_default();

    // NOTE(kicad parity): SHAPE_ARC::BBox() already includes the arc width;
    // the C++ then adds the end radius again on each side plus the [pos,dim)
    // +1 — ported as-is.
    let xmin = i64::from(b.get_left()) - i64::from(radius);
    let xmax = i64::from(b.get_right()) + i64::from(radius);
    let ymin = i64::from(b.get_top()) - i64::from(radius);
    let ymax = i64::from(b.get_bottom()) + i64::from(radius);

    box2i_safe_ps(xmin, ymin, xmax - xmin + 1, ymax - ymin + 1)
}

/// `PCB_VIA::GetBoundingBox()` (pcb_track.cpp).
pub fn via_bounding_box(via: &PcbVia) -> Box2I {
    let mut width = 0;
    for layer in via.padstack.unique_layers() {
        width = width.max(via.width(layer));
    }

    let radius = i64::from((width + 1) / 2);

    let xmax = i64::from(via.track.start.x) + radius;
    let ymax = i64::from(via.track.start.y) + radius;
    let xmin = i64::from(via.track.start.x) - radius;
    let ymin = i64::from(via.track.start.y) - radius;

    box2i_safe_ps(xmin, ymin, xmax - xmin + 1, ymax - ymin + 1)
}

/// `ZONE::GetBoundingBox()` = the outline polygon bbox (zone.cpp).
pub fn zone_bounding_box(zone: &Zone) -> Box2I {
    zone.poly.bbox(0)
}

/// A drawing item's `GetBoundingBox()`.
pub fn drawing_bounding_box(board: &Board, item: &BoardDrawingItem) -> Option<Box2I> {
    Some(match item {
        BoardDrawingItem::Shape(s) => shape_bounding_box(s),
        BoardDrawingItem::Text(t) => text_bounding_box_resolved(board, None, t, false),
        BoardDrawingItem::Textbox(tb) => textbox_bounding_box(tb),
        BoardDrawingItem::Table(t) => table_bounding_box(t),
        BoardDrawingItem::Target(t) => target_bounding_box(t),
        BoardDrawingItem::DimAligned(d) => dim_aligned_bounding_box(d),
        BoardDrawingItem::DimOrthogonal(d) => dim_orthogonal_bounding_box(d),
        BoardDrawingItem::DimRadial(d) => dim_radial_bounding_box(d),
        BoardDrawingItem::DimLeader(d) => dim_leader_bounding_box(d),
        BoardDrawingItem::DimCenter(d) => dim_center_bounding_box(d),
        BoardDrawingItem::ReferenceImage(_)
        | BoardDrawingItem::Barcode(_)
        | BoardDrawingItem::Point(_) => return None,
    })
}

/// A footprint graphic item's `GetBoundingBox()`.
fn fp_drawing_bounding_box(
    board: &Board,
    fp: &Footprint,
    item: &FootprintGraphicItem,
) -> Option<Box2I> {
    Some(match item {
        FootprintGraphicItem::Shape(s) => shape_bounding_box(s),
        FootprintGraphicItem::Text(t) => text_bounding_box_resolved(board, Some(fp), t, true),
        FootprintGraphicItem::Textbox(tb) => textbox_bounding_box(tb),
        FootprintGraphicItem::Table(t) => table_bounding_box(t),
        FootprintGraphicItem::DimAligned(d) => dim_aligned_bounding_box(d),
        FootprintGraphicItem::DimOrthogonal(d) => dim_orthogonal_bounding_box(d),
        FootprintGraphicItem::DimRadial(d) => dim_radial_bounding_box(d),
        FootprintGraphicItem::DimLeader(d) => dim_leader_bounding_box(d),
        FootprintGraphicItem::DimCenter(d) => dim_center_bounding_box(d),
        FootprintGraphicItem::ReferenceImage(_)
        | FootprintGraphicItem::Barcode(_)
        | FootprintGraphicItem::Point(_) => return None,
    })
}

/// The layer of a board drawing item (for the ComputeBoundingBox filters).
fn drawing_layer_set(item: &BoardDrawingItem) -> Lset {
    match item {
        BoardDrawingItem::Shape(s) => kicad_pcb_plot::brditems_plotter::pcb_shape_layer_set(s),
        BoardDrawingItem::Text(t) => Lset::from_layers(&[t.item.layer]),
        BoardDrawingItem::Textbox(tb) => Lset::from_layers(&[tb.shape.item.layer]),
        BoardDrawingItem::Table(t) => Lset::from_layers(&[t.item.layer]),
        BoardDrawingItem::Target(t) => Lset::from_layers(&[t.item.layer]),
        BoardDrawingItem::DimAligned(d) => Lset::from_layers(&[d.dim.text.item.layer]),
        BoardDrawingItem::DimOrthogonal(d) => Lset::from_layers(&[d.aligned.dim.text.item.layer]),
        BoardDrawingItem::DimRadial(d) => Lset::from_layers(&[d.dim.text.item.layer]),
        BoardDrawingItem::DimLeader(d) => Lset::from_layers(&[d.dim.text.item.layer]),
        BoardDrawingItem::DimCenter(d) => Lset::from_layers(&[d.dim.text.item.layer]),
        BoardDrawingItem::ReferenceImage(r) => Lset::from_layers(&[r.item.layer]),
        BoardDrawingItem::Barcode(_) | BoardDrawingItem::Point(_) => Lset::new(),
    }
}

/// `FOOTPRINT::GetBoundingBox( bool aIncludeText )` (footprint.cpp, 9.0.2),
/// evaluated against the render visibility state (the cache timestamps are
/// irrelevant for a single-frame render).
pub fn footprint_bounding_box(ctx: &BoardCtx, fp: &Footprint, include_text: bool) -> Box2I {
    footprint_bounding_box_vis(ctx, fp, include_text, false)
}

/// `FOOTPRINT::GetBoundingBox` with an "everything visible" override for
/// the zoom-fit path (see [`document_extents`]).
pub fn footprint_bounding_box_vis(
    ctx: &BoardCtx,
    fp: &Footprint,
    include_text: bool,
    assume_all_visible: bool,
) -> Box2I {
    let mut texts: Vec<&kicad_pcb::pcb_text::PcbText> = Vec::new();

    let mut bbox = Box2I::from_pos_size(fp.pos, Vector2I::new(0, 0));
    bbox.inflate(mm_to_iu(0.25)); // Give a min size to the bbox

    let footprint_side = footprint_get_side(fp);

    for item in &fp.drawings {
        if let FootprintGraphicItem::Text(t) = item {
            if fp.private_layers.test(t.item.layer) {
                continue;
            }
            texts.push(t);
            continue;
        }

        // Private layers are skipped outside the footprint editor.
        let layer = kicad_pcb_plot::brditems_plotter::footprint_graphic_layer(item);
        if fp.private_layers.test(layer) {
            continue;
        }

        if let FootprintGraphicItem::ReferenceImage(_) = item {
            continue;
        }

        // If not including text then drop annotations as well — unless it's
        // an unsided footprint.
        if !include_text && footprint_side != PcbLayerId::UndefinedLayer {
            if matches!(
                item,
                FootprintGraphicItem::DimAligned(_)
                    | FootprintGraphicItem::DimOrthogonal(_)
                    | FootprintGraphicItem::DimRadial(_)
                    | FootprintGraphicItem::DimLeader(_)
                    | FootprintGraphicItem::DimCenter(_)
            ) {
                continue;
            }

            if matches!(
                layer,
                PcbLayerId::CmtsUser
                    | PcbLayerId::DwgsUser
                    | PcbLayerId::Eco1User
                    | PcbLayerId::Eco2User
            ) {
                continue;
            }
        }

        if let Some(b) = fp_drawing_bounding_box(&ctx.board, fp, item) {
            bbox.merge(&b);
        }
    }

    for field in &fp.fields {
        if !field.is_reference() && !field.is_value() {
            texts.push(&field.text);
        }
    }

    for pad in &fp.pads {
        bbox.merge(&pad_bounding_box(pad));
    }

    for zone in &fp.zones {
        bbox.merge(&zone_bounding_box(zone));
    }

    let no_draw_items = fp.drawings.is_empty() && fp.pads.is_empty() && fp.zones.is_empty();

    if include_text || no_draw_items {
        for text in texts {
            if fp.private_layers.test(text.item.layer) {
                continue;
            }
            // PCB_FIELD visibility: fields collected above are non-ref/value
            // fields; their IsVisible flag gates inclusion.
            if !text.text.visible {
                continue;
            }
            bbox.merge(&text_bounding_box_resolved(&ctx.board, Some(fp), text, true));
        }

        let value_field = fp.value_field();
        let reference_field = fp.reference_field();

        let elem_text = assume_all_visible || ctx.is_element_visible(LAYER_FP_TEXT);

        if let Some(value) = value_field {
            let layer_visible = (assume_all_visible
                || (ctx.is_layer_visible(value.text.item.layer)
                    && ctx.is_element_visible(LAYER_FP_VALUES)))
                && elem_text;

            if (value.text.text.visible && layer_visible) || no_draw_items {
                bbox.merge(&text_bounding_box_resolved(&ctx.board, Some(fp), &value.text, true));
            }
        }

        if let Some(reference) = reference_field {
            let layer_visible = (assume_all_visible
                || (ctx.is_layer_visible(reference.text.item.layer)
                    && ctx.is_element_visible(LAYER_FP_REFERENCES)))
                && elem_text;

            if (reference.text.text.visible && layer_visible) || no_draw_items {
                bbox.merge(&text_bounding_box_resolved(
                    &ctx.board,
                    Some(fp),
                    &reference.text,
                    true,
                ));
            }
        }
    }

    bbox
}

/// `FOOTPRINT::GetSide()` (footprint.cpp, 9.0.2) — the footprint's layer
/// when any child sits on a side-specific layer, else UNDEFINED_LAYER.
fn footprint_get_side(fp: &Footprint) -> PcbLayerId {
    let side_mask = Lset::side_specific_mask();

    for pad in &fp.pads {
        if !(side_mask & pad.padstack.layer_set).is_empty() {
            return fp.item.layer;
        }
    }

    for item in &fp.drawings {
        let layer = kicad_pcb_plot::brditems_plotter::footprint_graphic_layer(item);
        if side_mask.test(layer) {
            return fp.item.layer;
        }
    }

    for zone in &fp.zones {
        if !(side_mask & zone.layer_set).is_empty() {
            return fp.item.layer;
        }
    }

    PcbLayerId::UndefinedLayer
}

/// `BOARD::ComputeBoundingBox( bool aBoardEdgesOnly )` (board.cpp, 9.0.2).
pub fn compute_bounding_box(ctx: &BoardCtx, board_edges_only: bool) -> Box2I {
    compute_bounding_box_vis(ctx, board_edges_only, false)
}

/// `BOARD::ComputeBoundingBox` with the option to evaluate against the
/// board-load visibility state (all enabled layers visible).
pub fn compute_bounding_box_vis(
    ctx: &BoardCtx,
    board_edges_only: bool,
    assume_all_visible: bool,
) -> Box2I {
    let board = &ctx.board;
    let mut visible = if assume_all_visible {
        kicad_pcb::lset::Lset::all_layers_mask()
    } else {
        ctx.visible_layers
    };

    if board_edges_only {
        visible.set(PcbLayerId::EdgeCuts);
    }

    // BOX2I() is *uninitialized* (m_init = false); the first Merge adopts
    // the merged rect. kicad-math's `Box2I::default()` has the same
    // semantics.
    let mut bbox = Box2I::default();

    for item in &board.drawings {
        if board_edges_only {
            let is_edge_shape = matches!(item, BoardDrawingItem::Shape(s)
                    if s.item.layer == PcbLayerId::EdgeCuts);
            if !is_edge_shape {
                continue;
            }
        }

        if (drawing_layer_set(item) & visible).is_empty() {
            continue;
        }

        if let Some(b) = drawing_bounding_box(board, item) {
            bbox.merge(&b);
        }
    }

    for fp in &board.footprints {
        if board_edges_only {
            for item in &fp.drawings {
                if let FootprintGraphicItem::Shape(s) = item {
                    if s.item.layer == PcbLayerId::EdgeCuts {
                        bbox.merge(&shape_bounding_box(s));
                    }
                }
            }
        } else {
            // BOARD_ITEM::GetLayerSet default: just the footprint's layer.
            if visible.test(fp.item.layer) {
                bbox.merge(&footprint_bounding_box_vis(ctx, fp, true, assume_all_visible));
            }
        }
    }

    if !board_edges_only {
        for item in &board.tracks {
            let (layer_set, b) = match item {
                TrackItem::Track(t) => (kicad_pcb_plot::item_helpers::track_layer_set(t), track_bounding_box(t)),
                TrackItem::Arc(a) => (
                    kicad_pcb_plot::item_helpers::track_layer_set(&a.track),
                    arc_bounding_box(a),
                ),
                TrackItem::Via(v) => (
                    kicad_pcb_plot::item_helpers::via_layer_set(board, v),
                    via_bounding_box(v),
                ),
            };
            if !(layer_set & visible).is_empty() {
                bbox.merge(&b);
            }
        }

        for zone in &board.zones {
            if !(zone.layer_set & visible).is_empty() {
                bbox.merge(&zone_bounding_box(zone));
            }
        }
    }

    bbox
}

/// `PCB_BASE_FRAME::GetDocumentExtents( false )` (pcb_base_frame.cpp:624):
/// board-edges bbox when Edge_Cuts is visible, else the full-board bbox;
/// an empty result falls back to the page (handled by the caller through
/// the default-view bbox).
/// NOTE(kicad parity, empirically verified against the rig captures): the
/// on-open "Zoom Auto" runs while the board still reports its *load-time*
/// visibility (all enabled layers visible) — the `.kicad_prl` visible-layer
/// state reaches `BOARD::IsLayerVisible` only after the appearance panel
/// syncs, which happens after `Zoom_Automatique`. A board with Edge_Cuts
/// enabled therefore always fits to the board-edges bbox, even in the
/// single-layer capture scenarios.
pub fn document_extents(ctx: &BoardCtx) -> Box2I {
    if ctx.is_layer_visible(PcbLayerId::EdgeCuts) {
        compute_bounding_box(ctx, true)
    } else {
        compute_bounding_box(ctx, false)
    }
}

/// `VIEW_ITEM::ViewBBox()` per item type — exact 9.0.2 ports. These feed
/// the per-layer R-tree insertion, whose structure decides the in-layer
/// draw order, so the values must match real pcbnew bit-for-bit.
///
/// C++ evaluation context: items are re-inserted from scratch after
/// `onBoardLoaded` runs `InitEngine` + `UpdateAllItems( ALL )` (the
/// `VIEW::UpdateItems` `ratio > 0.3` rebuild, view.cpp), so every box is
/// computed with the *compiled* DRC engine — `BoardCtx` precomputes
/// `biggest_clearance` / `max_clearance` accordingly.
pub fn view_bbox(item: &PcbItem) -> Box2I {
    let ctx = &item.ctx;

    match item.resolve() {
        // PCB_TRACK::ViewBBox (pcb_track.cpp:2150, 9.0.2; shared by
        // PCB_ARC and PCB_VIA): GetBoundingBox +
        // Inflate( 2 * GetBiggestClearanceValue() ) — the GetWidth()
        // fallback only fires with no BOARD, which cannot happen here.
        ResolvedItem::Track(t) => {
            let mut b = track_bounding_box(t);
            b.inflate(2 * ctx.biggest_clearance);
            b
        }
        ResolvedItem::TrackArc(a) => {
            let mut b = arc_bounding_box(a);
            b.inflate(2 * ctx.biggest_clearance);
            b
        }
        ResolvedItem::Via(v) => {
            let mut b = via_bounding_box(v);
            b.inflate(2 * ctx.biggest_clearance);
            b
        }
        // PAD::ViewBBox (pad.cpp:2482, 9.0.2): GetBoundingBox grown by the
        // worst per-unique-layer solder mask / paste margins plus (when
        // clearance rings are displayed) BOARD::GetMaxClearanceValue().
        ResolvedItem::Pad(p) => {
            let fp = item
                .parent_footprint()
                .expect("pads always live in a footprint");

            let mut solder_mask_margin: i32 = 0;
            let mut solder_paste_margin = Vector2I::new(0, 0);

            for layer in p.padstack.unique_layers() {
                solder_mask_margin = solder_mask_margin.max(
                    kicad_pcb_plot::item_helpers::pad_solder_mask_expansion(
                        &ctx.board, fp, p, layer,
                    )
                    .max(0),
                );
                let layer_margin = kicad_pcb_plot::item_helpers::pad_solder_paste_margin(
                    &ctx.board, fp, p, layer,
                );
                solder_paste_margin.x = solder_paste_margin.x.max(layer_margin.x);
                solder_paste_margin.y = solder_paste_margin.y.max(layer_margin.y);
            }

            let bbox = pad_bounding_box(p);

            let clearance = if ctx.pad_clearance_display.get() {
                ctx.max_clearance
            } else {
                0
            };

            let x_margin = solder_mask_margin.max(solder_paste_margin.x) + clearance;
            let y_margin = solder_mask_margin.max(solder_paste_margin.y) + clearance;

            Box2I::from_pos_size(
                Vector2I::new(bbox.get_x() - x_margin, bbox.get_y() - y_margin),
                Vector2I::new(
                    bbox.get_width() as i32 + 2 * x_margin,
                    bbox.get_height() as i32 + 2 * y_margin,
                ),
            )
        }
        // PCB_SHAPE::ViewBBox (pcb_shape.cpp:834, 9.0.2):
        // EDA_ITEM::ViewBBox (= GetBoundingBox) + Inflate( GetWidth() ).
        ResolvedItem::Shape(s) => {
            let mut b = shape_bounding_box(s);
            b.inflate(s.shape.stroke.width);
            b
        }
        // PCB_TEXT::ViewBBox (pcb_text.cpp:226, 9.0.2) = GetBoundingBox.
        ResolvedItem::Text(t) => text_bounding_box_resolved(
            &ctx.board,
            item.parent_footprint(),
            t,
            item.parent_footprint().is_some(),
        ),
        ResolvedItem::Field(f) => text_bounding_box_resolved(
            &ctx.board,
            item.parent_footprint(),
            &f.text,
            item.parent_footprint().is_some(),
        ),
        // PCB_TEXTBOX / PCB_TABLE / PCB_TARGET have no ViewBBox override:
        // EDA_ITEM::ViewBBox (eda_item.cpp:374) = GetBoundingBox.
        ResolvedItem::Textbox(tb) => textbox_bounding_box(tb),
        ResolvedItem::Table(t) => table_bounding_box(t),
        ResolvedItem::Target(t) => target_bounding_box(t),
        // ZONE: no override either — GetBoundingBox, un-inflated.
        ResolvedItem::Zone(z) => zone_bounding_box(z),
        // FOOTPRINT::ViewBBox (footprint.cpp:2896, 9.0.2):
        // GetBoundingBox( true ) + Inflate( GetMaxClearanceValue() ).
        ResolvedItem::Footprint(f) => {
            let mut b = footprint_bounding_box(ctx, f, true);
            b.inflate(ctx.max_clearance);
            b
        }
        // PCB_DIMENSION_BASE::ViewBBox (pcb_dimension.cpp:808, 9.0.2):
        // GetBoundingBox merged with PCB_TEXT::ViewBBox (the text bbox).
        ResolvedItem::DimAligned(d) => dim_view_bbox(dim_aligned_bounding_box(d), &d.dim.text),
        ResolvedItem::DimOrthogonal(d) => {
            dim_view_bbox(dim_orthogonal_bounding_box(d), &d.aligned.dim.text)
        }
        ResolvedItem::DimRadial(d) => dim_view_bbox(dim_radial_bounding_box(d), &d.dim.text),
        ResolvedItem::DimLeader(d) => dim_view_bbox(dim_leader_bounding_box(d), &d.dim.text),
        // PCB_DIM_CENTER::ViewBBox (pcb_dimension.cpp:1814, 9.0.2)
        // overrides back to the plain GetBoundingBox — no text merge.
        ResolvedItem::DimCenter(d) => dim_center_bounding_box(d),
        // PCB_GROUP: no override — GetBoundingBox (pcb_group.cpp:263,
        // 9.0.2): merge of the member boxes into a default-initialized
        // BOX2I (which pins the {0,0} origin into the result — C++
        // behavior kept), + 0.25 mm.
        ResolvedItem::Group(g) => {
            let mut b = Box2I::default();
            for member in &g.members {
                b.merge(&member_bounding_box(ctx, member));
            }
            b.inflate(mm_to_iu(0.25));
            b
        }
        ResolvedItem::Unsupported => Box2I::default(),
    }
}

fn dim_view_bbox(mut b: Box2I, text: &kicad_pcb::pcb_text::PcbText) -> Box2I {
    b.merge(&text_bounding_box(text));
    b
}

/// `PCB_GROUP::GetBoundingBox` member resolution: the C++ holds direct
/// item pointers; here the member KIIDs are looked up across the board
/// containers. Footprint members use `GetBoundingBox( true )`, everything
/// else its plain `GetBoundingBox` (pcb_group.cpp:263, 9.0.2). Unresolved
/// members contribute nothing (a stale KIID cannot exist in a loaded
/// board).
fn member_bounding_box(ctx: &BoardCtx, member: &kicad_core::kiid::Kiid) -> Box2I {
    let board = &ctx.board;

    for fp in &board.footprints {
        if fp.item.uuid == *member {
            return footprint_bounding_box(ctx, fp, true);
        }
    }

    for item in &board.tracks {
        match item {
            TrackItem::Track(t) => {
                if t.item.uuid == *member {
                    return track_bounding_box(t);
                }
            }
            TrackItem::Arc(a) => {
                if a.track.item.uuid == *member {
                    return arc_bounding_box(a);
                }
            }
            TrackItem::Via(v) => {
                if v.track.item.uuid == *member {
                    return via_bounding_box(v);
                }
            }
        }
    }

    for zone in &board.zones {
        if zone.item.uuid == *member {
            return zone_bounding_box(zone);
        }
    }

    for drawing in &board.drawings {
        if let Some(b) = drawing_member_bounding_box(board, drawing, member) {
            return b;
        }
    }

    for group in &board.groups {
        if group.item.uuid == *member {
            // Nested group: recurse exactly like the C++ virtual call.
            let mut b = Box2I::default();
            for m in &group.members {
                b.merge(&member_bounding_box(ctx, m));
            }
            b.inflate(mm_to_iu(0.25));
            return b;
        }
    }

    Box2I::default()
}

fn drawing_member_bounding_box(
    board: &Board,
    drawing: &BoardDrawingItem,
    member: &kicad_core::kiid::Kiid,
) -> Option<Box2I> {
    match drawing {
        BoardDrawingItem::Shape(s) => {
            (s.item.uuid == *member).then(|| shape_bounding_box(s))
        }
        BoardDrawingItem::Text(t) => (t.item.uuid == *member)
            .then(|| text_bounding_box_resolved(board, None, t, false)),
        BoardDrawingItem::Textbox(tb) => {
            (tb.shape.item.uuid == *member).then(|| textbox_bounding_box(tb))
        }
        BoardDrawingItem::Table(t) => {
            (t.item.uuid == *member).then(|| table_bounding_box(t))
        }
        BoardDrawingItem::DimAligned(d) => {
            (d.dim.text.item.uuid == *member).then(|| dim_aligned_bounding_box(d))
        }
        BoardDrawingItem::DimOrthogonal(d) => {
            (d.aligned.dim.text.item.uuid == *member).then(|| dim_orthogonal_bounding_box(d))
        }
        BoardDrawingItem::DimRadial(d) => {
            (d.dim.text.item.uuid == *member).then(|| dim_radial_bounding_box(d))
        }
        BoardDrawingItem::DimLeader(d) => {
            (d.dim.text.item.uuid == *member).then(|| dim_leader_bounding_box(d))
        }
        BoardDrawingItem::DimCenter(d) => {
            (d.dim.text.item.uuid == *member).then(|| dim_center_bounding_box(d))
        }
        BoardDrawingItem::Target(t) => {
            (t.item.uuid == *member).then(|| target_bounding_box(t))
        }
        _ => None,
    }
}
