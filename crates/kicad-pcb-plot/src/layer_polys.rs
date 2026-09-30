//! Layer-to-polygon helpers used by the solder-mask min-width pipeline and
//! the DXF outline mode:
//!
//! * `GenerateLayerPoly` (`pcbnew/plot_board_layers.cpp:992`)
//! * `FOOTPRINT::TransformPadsToPolySet` / `TransformFPShapesToPolySet`
//!   (`pcbnew/footprint.cpp`)
//! * `ZONE::TransformSolidAreasShapesToPolygon` (`pcbnew/zone.cpp`)
//! * `BOARD::ConvertBrdLayerToPolygonalContours` (`pcbnew/board.cpp`)

use kicad_math::shape_poly_set::{CornerStrategy, ShapePolySet};
use kicad_math::Vector2I;
use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::footprint::{Footprint, FootprintGraphicItem};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::pad::Pad;
use kicad_pcb::padstack::PadShape;
use kicad_pcb::pcb_text::PcbText;
use kicad_pcb::zone::Zone;
use kicad_zone_filler::convert_shapes::ErrorLoc;
use kicad_zone_filler::item_transforms::{
    arc_transform_shape_to_polygon, dimension_transform_shape_to_polygon, pad_transform_shape_to_polygon,
    shape_transform_shape_to_polygon, table_transform_shape_to_polygon, target_transform_shape_to_polygon,
    text_transform_text_to_polyset, textbox_transform_shape_to_polygon, track_transform_shape_to_polygon,
    via_transform_shape_to_polygon,
};

use crate::item_helpers::{
    pad_flash_layer, pad_solder_mask_expansion, pad_solder_paste_margin, track_is_on_layer,
    track_solder_mask_expansion, via_is_on_layer, via_solder_mask_expansion, FlashItem,
};
use crate::text_resolver::shown_text_on_layer;

/// Resolve text variables into a cloned `PcbText` so the polygon transforms
/// render the shown text.
fn resolved_text(board: &Board, footprint: Option<&Footprint>, text: &PcbText) -> PcbText {
    let mut copy = text.clone();
    copy.text.text = shown_text_on_layer(board, footprint, &text.text.text, text.item.layer);
    copy
}

/// `FOOTPRINT::TransformPadsToPolySet` (`footprint.cpp`).
#[allow(clippy::too_many_arguments)]
pub fn transform_pads_to_poly_set(
    board: &Board,
    footprint: &Footprint,
    fp_idx: usize,
    buffer: &mut ShapePolySet,
    layer: PcbLayerId,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
) {
    let process_pad = |pad: &Pad, buffer: &mut ShapePolySet| {
        let mut clearance_v = Vector2I::new(clearance, clearance);

        match layer {
            PcbLayerId::FMask | PcbLayerId::BMask => {
                let m = pad_solder_mask_expansion(board, footprint, pad, layer);
                clearance_v.x += m;
                clearance_v.y += m;
            }
            PcbLayerId::FPaste | PcbLayerId::BPaste => {
                clearance_v += pad_solder_paste_margin(board, footprint, pad, layer);
            }
            _ => {}
        }

        // Differing x:y clearances are faked with a resized pad (see the
        // C++ comment); custom pads always use clearance.x.
        if (clearance_v.x < 0 || clearance_v.x != clearance_v.y)
            && pad.padstack.shape(layer) != PadShape::Custom
        {
            let size = pad.padstack.size(layer);
            let dummy_size = size + clearance_v + clearance_v;

            if dummy_size.x <= 0 || dummy_size.y <= 0 {
                return;
            }

            let mut dummy = pad.clone();
            let effective = dummy.padstack.effective_layer_for(layer);
            dummy.padstack.copper_layer_mut(effective).shape.size = dummy_size;

            pad_transform_shape_to_polygon(&dummy, layer, buffer, 0, max_error, error_loc);
        } else {
            pad_transform_shape_to_polygon(pad, layer, buffer, clearance_v.x, max_error, error_loc);
        }
    };

    for (pad_idx, pad) in footprint.pads.iter().enumerate() {
        if !pad_flash_layer(pad, layer, FlashItem::Pad(fp_idx, pad_idx), None) {
            continue;
        }

        process_pad(pad, buffer);
    }
}

/// `FOOTPRINT::TransformFPShapesToPolySet` (`footprint.cpp`) with
/// `aIncludeText = aIncludeShapes = true, aIncludePrivateItems = false`.
pub fn transform_fp_shapes_to_poly_set(
    board: &Board,
    footprint: &Footprint,
    buffer: &mut ShapePolySet,
    layer: PcbLayerId,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
) {
    for item in &footprint.drawings {
        let item_layer = crate::brditems_plotter::footprint_graphic_layer(item);

        if footprint.private_layers.test(item_layer) {
            continue;
        }

        match item {
            FootprintGraphicItem::Text(text) => {
                if item_layer == layer {
                    let copy = resolved_text(board, Some(footprint), text);
                    text_transform_text_to_polyset(&copy, clearance, max_error, error_loc, buffer);
                }
            }
            FootprintGraphicItem::Shape(shape) => {
                if item_layer == layer {
                    shape_transform_shape_to_polygon(shape, layer, buffer, clearance, max_error, error_loc, false);
                }
            }
            FootprintGraphicItem::Textbox(tb) if item_layer == layer => {
                textbox_transform_shape_to_polygon(tb, layer, buffer, clearance, max_error, error_loc, false);
            }
            _ => {}
        }
    }

    // Plot the fields (reference / value are PCB_FIELDs in m_fields; the
    // C++ TransformFPShapesToPolySet only walks the graphical items, the
    // fields are added by the GenerateLayerPoly caller).
}

/// `ZONE::TransformSolidAreasShapesToPolygon` (`zone.cpp`).
pub fn zone_transform_solid_areas(zone: &Zone, layer: PcbLayerId, buffer: &mut ShapePolySet) {
    if let Some(fill) = zone.filled_polys_list.get(&layer) {
        if !fill.is_empty() {
            buffer.append_set(fill);
        }
    }
}

/// `GenerateLayerPoly` (`plot_board_layers.cpp:992`).
///
/// NOTE(kicad parity): the C++ runs under `DISABLE_ARC_RADIUS_CORRECTION`;
/// the Rust convert-shapes always apply the (error-outside) radius
/// correction, which only matters when `solder_mask_min_width != 0`.
#[allow(clippy::too_many_arguments)]
pub fn generate_layer_poly(
    result: &mut ShapePolySet,
    board: &Board,
    layer: PcbLayerId,
    plot_fp_text: bool,
    plot_references: bool,
    plot_values: bool,
) {
    let max_error = board.design_settings.max_error;
    let mut inflate = 0;

    if layer == PcbLayerId::FMask || layer == PcbLayerId::BMask {
        // We remove 1nm as we expand both sides of the shapes
        inflate = board.design_settings.solder_mask_min_width / 2 - 1;
    }

    // Will contain the exact shapes of all items on solder mask
    let mut exact_polys = ShapePolySet::new();

    {
        // Plot footprint pads and graphics
        for (fp_idx, footprint) in board.footprints.iter().enumerate() {
            if inflate != 0 {
                transform_pads_to_poly_set(
                    board,
                    footprint,
                    fp_idx,
                    &mut exact_polys,
                    layer,
                    0,
                    max_error,
                    ErrorLoc::Outside,
                );
            }

            transform_pads_to_poly_set(
                board, footprint, fp_idx, result, layer, inflate, max_error, ErrorLoc::Outside,
            );

            let handle_fp_text = |text: &PcbText,
                                      result: &mut ShapePolySet,
                                      exact_polys: &mut ShapePolySet| {
                if !plot_fp_text {
                    return;
                }

                if text.text.text == "${REFERENCE}" && !plot_references {
                    return;
                }

                if text.text.text == "${VALUE}" && !plot_values {
                    return;
                }

                let copy = resolved_text(board, Some(footprint), text);

                if inflate != 0 {
                    text_transform_text_to_polyset(&copy, 0, max_error, ErrorLoc::Outside, exact_polys);
                }

                text_transform_text_to_polyset(&copy, inflate, max_error, ErrorLoc::Outside, result);
            };

            for field in &footprint.fields {
                if field.is_reference() && !plot_references {
                    continue;
                }

                if field.is_value() && !plot_values {
                    continue;
                }

                if field.text.text.visible && field.text.item.layer == layer {
                    handle_fp_text(&field.text, result, &mut exact_polys);
                }
            }

            for item in &footprint.drawings {
                let item_layer = crate::brditems_plotter::footprint_graphic_layer(item);

                if item_layer != layer {
                    continue;
                }

                match item {
                    FootprintGraphicItem::Text(text) => {
                        handle_fp_text(text, result, &mut exact_polys);
                    }
                    FootprintGraphicItem::Shape(shape) => {
                        if inflate != 0 {
                            shape_transform_shape_to_polygon(
                                shape,
                                layer,
                                &mut exact_polys,
                                0,
                                max_error,
                                ErrorLoc::Outside,
                                false,
                            );
                        }

                        shape_transform_shape_to_polygon(shape, layer, result, inflate, max_error, ErrorLoc::Outside, false);
                    }
                    FootprintGraphicItem::Textbox(tb) => {
                        if inflate != 0 {
                            textbox_transform_shape_to_polygon(
                                tb,
                                layer,
                                &mut exact_polys,
                                0,
                                max_error,
                                ErrorLoc::Outside,
                                false,
                            );
                        }

                        textbox_transform_shape_to_polygon(tb, layer, result, inflate, max_error, ErrorLoc::Outside, false);
                    }
                    _ => {}
                }
            }
        }

        // Plot untented vias and tracks
        for item in &board.tracks {
            match item {
                TrackItem::Via(via) => {
                    if !via_is_on_layer(board, via, layer) {
                        continue;
                    }

                    let clearance = via_solder_mask_expansion(board);

                    if inflate != 0 {
                        via_transform_shape_to_polygon(
                            via,
                            layer,
                            &mut exact_polys,
                            clearance,
                            max_error,
                            ErrorLoc::Outside,
                        );
                    }

                    via_transform_shape_to_polygon(
                        via,
                        layer,
                        result,
                        clearance + inflate,
                        max_error,
                        ErrorLoc::Outside,
                    );
                }
                TrackItem::Track(track) => {
                    if !track_is_on_layer(track, layer) {
                        continue;
                    }

                    let clearance = track_solder_mask_expansion(board, track);

                    if inflate != 0 {
                        track_transform_shape_to_polygon(
                            track,
                            &mut exact_polys,
                            clearance,
                            max_error,
                            ErrorLoc::Outside,
                        );
                    }

                    track_transform_shape_to_polygon(
                        track,
                        result,
                        clearance + inflate,
                        max_error,
                        ErrorLoc::Outside,
                    );
                }
                TrackItem::Arc(arc) => {
                    if !track_is_on_layer(&arc.track, layer) {
                        continue;
                    }

                    let clearance = track_solder_mask_expansion(board, &arc.track);

                    if inflate != 0 {
                        arc_transform_shape_to_polygon(
                            arc,
                            &mut exact_polys,
                            clearance,
                            max_error,
                            ErrorLoc::Outside,
                        );
                    }

                    arc_transform_shape_to_polygon(
                        arc,
                        result,
                        clearance + inflate,
                        max_error,
                        ErrorLoc::Outside,
                    );
                }
            }
        }

        for item in &board.drawings {
            if board_drawing_layer(item) != Some(layer) {
                continue;
            }

            match item {
                BoardDrawingItem::Text(text) => {
                    let copy = resolved_text(board, None, text);

                    if inflate != 0 {
                        text_transform_text_to_polyset(&copy, 0, max_error, ErrorLoc::Outside, &mut exact_polys);
                    }

                    text_transform_text_to_polyset(&copy, inflate, max_error, ErrorLoc::Outside, result);
                }
                other => {
                    if inflate != 0 {
                        board_item_transform_shape(board, other, layer, &mut exact_polys, 0, max_error);
                    }

                    board_item_transform_shape(board, other, layer, result, inflate, max_error);
                }
            }
        }

        // Add filled zone areas.
        for zone in &board.zones {
            if zone.is_rule_area {
                continue;
            }

            if !zone.layer_set.test(layer) {
                continue;
            }

            let Some(fill_data) = zone.filled_polys_list.get(&layer) else {
                continue;
            };

            let mut area = fill_data.clone();

            if inflate != 0 {
                exact_polys.append_set(&area);
            }

            area.inflate(inflate, CornerStrategy::ChamferAllCorners, max_error, false);
            result.append_set(&area);
        }
    }

    // Merge all polygons
    result.simplify();

    if inflate != 0 {
        result.inflate(-inflate, CornerStrategy::ChamferAllCorners, max_error, false);
        // Add back in the exact polys.
        result.boolean_add(&exact_polys);
    }
}

/// `BOARD_ITEM::GetLayer` for board drawings (single-layer items).
pub fn board_drawing_layer(item: &BoardDrawingItem) -> Option<PcbLayerId> {
    Some(match item {
        BoardDrawingItem::Shape(s) => s.item.layer,
        BoardDrawingItem::Text(t) => t.item.layer,
        BoardDrawingItem::Textbox(tb) => tb.shape.item.layer,
        BoardDrawingItem::Table(t) => t.item.layer,
        BoardDrawingItem::DimAligned(d) => d.dim.text.item.layer,
        BoardDrawingItem::DimOrthogonal(d) => d.aligned.dim.text.item.layer,
        BoardDrawingItem::DimRadial(d) => d.dim.text.item.layer,
        BoardDrawingItem::DimLeader(d) => d.dim.text.item.layer,
        BoardDrawingItem::DimCenter(d) => d.dim.text.item.layer,
        BoardDrawingItem::Target(t) => t.item.layer,
        BoardDrawingItem::ReferenceImage(r) => r.item.layer,
        BoardDrawingItem::Barcode(b) => b.item.layer,
        BoardDrawingItem::Point(p) => p.item.layer,
    })
}

/// `BOARD_ITEM::TransformShapeToPolygon` dispatch for board drawings (the
/// non-text arm of `GenerateLayerPoly` / `ConvertBrdLayerToPolygonalContours`).
fn board_item_transform_shape(
    board: &Board,
    item: &BoardDrawingItem,
    layer: PcbLayerId,
    buffer: &mut ShapePolySet,
    clearance: i32,
    max_error: i32,
) {
    let error_loc = ErrorLoc::Outside;

    match item {
        BoardDrawingItem::Shape(shape) => {
            shape_transform_shape_to_polygon(shape, layer, buffer, clearance, max_error, error_loc, false);
        }
        BoardDrawingItem::Textbox(tb) => {
            textbox_transform_shape_to_polygon(tb, layer, buffer, clearance, max_error, error_loc, false);
        }
        BoardDrawingItem::Table(table) => {
            table_transform_shape_to_polygon(table, layer, buffer, clearance, max_error, error_loc, false);
        }
        BoardDrawingItem::Target(target) => {
            target_transform_shape_to_polygon(target, layer, buffer, clearance, max_error, error_loc, false);
        }
        BoardDrawingItem::DimAligned(_)
        | BoardDrawingItem::DimOrthogonal(_)
        | BoardDrawingItem::DimRadial(_)
        | BoardDrawingItem::DimLeader(_)
        | BoardDrawingItem::DimCenter(_) => {
            dimension_transform_shape_to_polygon(item, layer, buffer, clearance, max_error, error_loc);
        }
        BoardDrawingItem::Text(text) => {
            let copy = resolved_text(board, None, text);
            text_transform_text_to_polyset(&copy, clearance, max_error, error_loc, buffer);
        }
        _ => {
            let _ = layer;
        }
    }
}

/// `BOARD::ConvertBrdLayerToPolygonalContours` (`board.cpp`).
pub fn convert_brd_layer_to_polygonal_contours(
    board: &Board,
    layer: PcbLayerId,
    outlines: &mut ShapePolySet,
) {
    let max_error = board.design_settings.max_error;

    // convert tracks and vias
    for item in &board.tracks {
        match item {
            TrackItem::Via(via) => {
                if via_is_on_layer(board, via, layer) {
                    via_transform_shape_to_polygon(via, layer, outlines, 0, max_error, ErrorLoc::Inside);
                }
            }
            TrackItem::Track(track) => {
                if track_is_on_layer(track, layer) {
                    track_transform_shape_to_polygon(track, outlines, 0, max_error, ErrorLoc::Inside);
                }
            }
            TrackItem::Arc(arc) => {
                if track_is_on_layer(&arc.track, layer) {
                    arc_transform_shape_to_polygon(arc, outlines, 0, max_error, ErrorLoc::Inside);
                }
            }
        }
    }

    // convert pads and other copper items in footprints
    for (fp_idx, footprint) in board.footprints.iter().enumerate() {
        transform_pads_to_poly_set(board, footprint, fp_idx, outlines, layer, 0, max_error, ErrorLoc::Inside);

        // TransformFPShapesToPolySet( include text, include shapes, no private items )
        for item in &footprint.drawings {
            let item_layer = crate::brditems_plotter::footprint_graphic_layer(item);

            if footprint.private_layers.test(item_layer) || item_layer != layer {
                continue;
            }

            match item {
                FootprintGraphicItem::Text(text) => {
                    let copy = resolved_text(board, Some(footprint), text);
                    text_transform_text_to_polyset(&copy, 0, max_error, ErrorLoc::Inside, outlines);
                }
                FootprintGraphicItem::Shape(shape) => {
                    shape_transform_shape_to_polygon(shape, layer, outlines, 0, max_error, ErrorLoc::Inside, false);
                }
                FootprintGraphicItem::Textbox(tb) => {
                    textbox_transform_shape_to_polygon(tb, layer, outlines, 0, max_error, ErrorLoc::Inside, false);
                }
                _ => {}
            }
        }

        // Fields (reference/value/etc.) are graphical text in C++'s
        // TransformFPShapesToPolySet (it iterates GetFields() too).
        for field in &footprint.fields {
            if field.text.text.visible && field.text.item.layer == layer {
                let copy = resolved_text(board, Some(footprint), &field.text);
                text_transform_text_to_polyset(&copy, 0, max_error, ErrorLoc::Inside, outlines);
            }
        }

        for zone in &footprint.zones {
            if zone.layer_set.test(layer) {
                zone_transform_solid_areas(zone, layer, outlines);
            }
        }
    }

    // convert copper zones
    for zone in &board.zones {
        if zone.layer_set.test(layer) {
            zone_transform_solid_areas(zone, layer, outlines);
        }
    }

    // convert graphic items on copper layers
    for item in &board.drawings {
        if board_drawing_layer(item) != Some(layer) {
            continue;
        }

        match item {
            BoardDrawingItem::Shape(shape) => {
                shape_transform_shape_to_polygon(shape, layer, outlines, 0, max_error, ErrorLoc::Inside, false);
            }
            BoardDrawingItem::Text(text) => {
                let copy = resolved_text(board, None, text);
                text_transform_text_to_polyset(&copy, 0, max_error, ErrorLoc::Inside, outlines);
            }
            BoardDrawingItem::Textbox(tb) => {
                // border + text
                textbox_transform_shape_to_polygon(tb, layer, outlines, 0, max_error, ErrorLoc::Inside, false);
            }
            BoardDrawingItem::Table(table) => {
                table_transform_shape_to_polygon(table, layer, outlines, 0, max_error, ErrorLoc::Inside, false);
            }
            BoardDrawingItem::DimAligned(_)
            | BoardDrawingItem::DimOrthogonal(_)
            | BoardDrawingItem::DimRadial(_)
            | BoardDrawingItem::DimLeader(_)
            | BoardDrawingItem::DimCenter(_) => {
                dimension_transform_shape_to_polygon(item, layer, outlines, 0, max_error, ErrorLoc::Inside);
            }
            _ => {}
        }
    }
}
