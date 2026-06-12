//! Port of `pcbnew/plot_board_layers.cpp` (master): the per-layer plot
//! functions (`PlotBoardLayers`, `PlotOneBoardLayer`, `PlotStandardLayer`,
//! `PlotLayerOutlines`, the solder-mask min-width pipeline) and the plotter
//! construction (`initializePlotter`, `StartPlotBoard`).

use kicad_core::kiround;
use kicad_eda::eda_shape::{FillT, ShapeT};
use kicad_math::shape_poly_set::{CornerStrategy, ShapePolySet};
use kicad_math::trigo::rotate_point_about;
use kicad_math::{Box2I, Vector2I};
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pad::Pad;
use kicad_pcb::padstack::{PadAttrib, PadShape, ALL_LAYERS};
use kicad_pcb::pcb_plot_params::{
    DrillMarks, DxfUnits as PcbDxfUnits, PcbPlotParams,
    PlotFormat as PcbPlotFormat,
};
use kicad_pcb::pcb_shape::PcbShape;
use kicad_plot::gbr_metadata::{GbrApertureAttrib, GbrMetadata, GBR_NETINFO_NET};
use kicad_plot::page_info::{PageInfo, PageSizeType};
use kicad_plot::types::{Color4D, FillType, PlotFormat};
use kicad_plot::{DxfPlotter, DxfUnits, GerberPlotter, PdfPlotter, Plotter, PsPlotter, SvgPlotter};
use kicad_zone_filler::convert_shapes::ErrorLoc;
use kicad_zone_filler::item_transforms::pad_transform_shape_to_polygon;

use crate::any_plotter::{plot_data_for, AnyPlotter};
use crate::brditems_plotter::{arc_geom, dxf_mode, mm_to_iu, plot_text_mode, BrdItemsPlotter, SMALL_DRILL_MARK_SIZE_MM};
use crate::color_settings::{gal, ColorSettings, COLOR4D_BLACK, COLOR4D_LIGHTGRAY, COLOR4D_UNSPECIFIED, COLOR4D_WHITE};
use crate::item_helpers::{
    pad_flash_layer_set, pad_is_on_copper_layer, pad_set_round_rect_corner_radius,
    pad_solder_mask_expansion, pad_solder_paste_margin, track_layer_set,
    track_solder_mask_expansion, via_drill_value, via_flash_layer_set, via_layer_set, FlashItem,
};
use crate::layer_polys::{convert_brd_layer_to_polygonal_contours, generate_layer_poly};
use crate::pcbplot::add_gerber_x2_attribute;
use crate::text_resolver::{expand_text_vars, title_block_resolve};

/// `PlotLayer` (`plot_board_layers.cpp:55`).
pub fn plot_layer(
    board: &Board,
    plotter: &mut AnyPlotter,
    layer_mask: Lset,
    plot_opts: &PcbPlotParams,
    colors: &ColorSettings,
) {
    // PlotLayerOutlines() is designed only for DXF plotters.
    if plot_opts.format == PcbPlotFormat::Dxf && plot_opts.dxf_polygon_mode {
        plot_layer_outlines(board, plotter, layer_mask, plot_opts, colors);
    } else {
        plot_standard_layer(board, plotter, layer_mask, plot_opts, colors);
    }
}

/// `PlotPolySet` (`plot_board_layers.cpp:66`).
fn plot_poly_set(
    board: &Board,
    plotter: &mut AnyPlotter,
    plot_opts: &PcbPlotParams,
    colors: &ColorSettings,
    poly_set: &mut ShapePolySet,
    layer: PcbLayerId,
) {
    let mut itemplotter = BrdItemsPlotter::new(plotter, board, plot_opts, colors);
    itemplotter.set_layer_set(Lset::from_layers(&[layer]));

    // Use a zone-like plot: min thickness 0, no net.
    poly_set.fracture(true);
    itemplotter.plot_zone(layer.is_copper(), "", layer, poly_set);
}

/// `PlotSolderMaskLayer` (`plot_board_layers.cpp:94`).
fn plot_solder_mask_layer(
    board: &Board,
    plotter: &mut AnyPlotter,
    layer_mask: Lset,
    plot_opts: &PcbPlotParams,
    colors: &ColorSettings,
) {
    if board.design_settings.solder_mask_min_width == 0 {
        plot_layer(board, plotter, layer_mask, plot_opts, colors);
        return;
    }

    let layer = if layer_mask.test(PcbLayerId::BMask) {
        PcbLayerId::BMask
    } else {
        PcbLayerId::FMask
    };

    let mut solder_mask = ShapePolySet::new();
    generate_layer_poly(
        &mut solder_mask,
        board,
        layer,
        plot_opts.plot_fp_text,
        plot_opts.plot_reference,
        plot_opts.plot_value,
    );

    plot_poly_set(board, plotter, plot_opts, colors, &mut solder_mask, layer);
}

/// `PlotClippedSilkLayer` (`plot_board_layers.cpp:113`).
fn plot_clipped_silk_layer(
    board: &Board,
    plotter: &mut AnyPlotter,
    layer_mask: Lset,
    plot_opts: &PcbPlotParams,
    colors: &ColorSettings,
) {
    let (silk_layer, mask_layer) = if layer_mask.test(PcbLayerId::FSilkS) {
        (PcbLayerId::FSilkS, PcbLayerId::FMask)
    } else {
        (PcbLayerId::BSilkS, PcbLayerId::BMask)
    };

    let mut silkscreen = ShapePolySet::new();
    let mut solder_mask = ShapePolySet::new();

    generate_layer_poly(
        &mut silkscreen,
        board,
        silk_layer,
        plot_opts.plot_fp_text,
        plot_opts.plot_reference,
        plot_opts.plot_value,
    );
    generate_layer_poly(
        &mut solder_mask,
        board,
        mask_layer,
        plot_opts.plot_fp_text,
        plot_opts.plot_reference,
        plot_opts.plot_value,
    );

    silkscreen.boolean_subtract(&solder_mask);
    plot_poly_set(board, plotter, plot_opts, colors, &mut silkscreen, silk_layer);
}

/// `PlotBoardLayers` (`plot_board_layers.cpp:130`).
pub fn plot_board_layers(
    board: &Board,
    plotter: &mut AnyPlotter,
    layers: &[PcbLayerId],
    plot_options: &PcbPlotParams,
    colors: &ColorSettings,
) {
    if layers.is_empty() {
        return;
    }

    for layer in layers {
        plot_one_board_layer(board, plotter, *layer, plot_options, colors, *layer == layers[0]);
    }

    // Drill marks are plotted in white to knockout the pad; this must
    // happen after all other layers are plotted.
    if plot_options.drill_marks != DrillMarks::NoDrillShape {
        let mut itemplotter = BrdItemsPlotter::new(plotter, board, plot_options, colors);
        itemplotter.set_layer_set(Lset::from_layers(layers));
        itemplotter.plot_drill_marks();
    }
}

/// `PlotInteractiveLayer` (`plot_board_layers.cpp:151`): PDF hyperlink
/// menus / bookmarks for footprints.
pub fn plot_interactive_layer(board: &Board, plotter: &mut AnyPlotter, plot_opt: &PcbPlotParams) {
    for fp in &board.footprints {
        if fp.item.layer == PcbLayerId::FCu && !plot_opt.pdf_front_fp_property_popups {
            continue;
        }

        if fp.item.layer == PcbLayerId::BCu && !plot_opt.pdf_back_fp_property_popups {
            continue;
        }

        let mut properties: Vec<String> = Vec::new();

        properties.push(format!("!Reference designator = {}", fp.reference()));
        properties.push(format!("!Value = {}", fp.value()));
        properties.push(format!("!Footprint = {}", fp.fpid.item_name));

        for field in &fp.fields {
            if field.is_reference() || field.is_value() {
                continue;
            }

            if field.text.text.text.is_empty() {
                continue;
            }

            properties.push(format!(
                "!{} = {}",
                crate::text_resolver::unescape_string(&field.name),
                field.text.text.text
            ));
        }

        let offset = -plotter.state().plot_offset;

        // Use a footprint bbox without texts to create the hyperlink area
        let mut bbox = footprint_bounding_box(board, fp, false);
        bbox.offset(offset);
        let urls = properties;
        plotter.hyperlink_menu(&bbox, &urls);

        // Use a footprint bbox with visible texts only for the bookmark
        let mut bbox = footprint_bounding_box(board, fp, true);
        bbox.offset(offset);
        let infl_x = bbox.get_width() as i32 / 2;
        let infl_y = bbox.get_height() as i32 / 2;
        bbox.inflate_xy(infl_x, infl_y);
        plotter.bookmark(&bbox, fp.reference(), "Footprints");
    }
}

/// `PlotOneBoardLayer` (`plot_board_layers.cpp:218`).
pub fn plot_one_board_layer(
    board: &Board,
    plotter: &mut AnyPlotter,
    layer: PcbLayerId,
    plot_opt: &PcbPlotParams,
    colors: &ColorSettings,
    is_primary_layer: bool,
) {
    let mut plot_opt = plot_opt.clone();

    // Set a default color and the text mode for this layer
    plotter.set_color(COLOR4D_BLACK);
    plotter.set_text_mode(plot_text_mode(plot_opt.text_mode));

    let layer_mask = Lset::from_layers(&[layer]);

    if layer.is_copper() {
        // Skip NPTH pads on copper layers (only if hole size == pad size)
        if plot_opt.format == PcbPlotFormat::Dxf {
            plot_opt.dxf_polygon_mode = true;
        } else {
            plot_opt.skip_npth_pads = true;
        }

        plot_layer(board, plotter, layer_mask, &plot_opt, colors);
    } else {
        match layer {
            PcbLayerId::BMask | PcbLayerId::FMask => {
                // Use outline mode for DXF
                plot_opt.dxf_polygon_mode = true;
                plot_solder_mask_layer(board, plotter, layer_mask, &plot_opt, colors);
            }
            PcbLayerId::BAdhes | PcbLayerId::FAdhes | PcbLayerId::BPaste | PcbLayerId::FPaste => {
                plot_opt.drill_marks = DrillMarks::NoDrillShape;
                plot_opt.dxf_polygon_mode = true;
                plot_layer(board, plotter, layer_mask, &plot_opt, colors);
            }
            PcbLayerId::FSilkS | PcbLayerId::BSilkS if plot_opt.subtract_mask_from_silk => {
                {
                    if plotter.plotter_type() == PlotFormat::Gerber && is_primary_layer {
                        // Positive/negative mask plotting preserving
                        // aperture usage.
                        plot_standard_layer(board, plotter, layer_mask, &plot_opt, colors);

                        // Create the mask to subtract via negative polarity
                        plotter.set_layer_polarity(false);

                        plot_opt.drill_marks = DrillMarks::NoDrillShape;

                        let mask_layer = if layer == PcbLayerId::FSilkS {
                            Lset::from_layers(&[PcbLayerId::FMask])
                        } else {
                            Lset::from_layers(&[PcbLayerId::BMask])
                        };
                        plot_solder_mask_layer(board, plotter, mask_layer, &plot_opt, colors);

                        plotter.set_layer_polarity(true);
                    } else {
                        plot_clipped_silk_layer(board, plotter, layer_mask, &plot_opt, colors);
                    }
                }
            }
            _ => {
                plot_layer(board, plotter, layer_mask, &plot_opt, colors);
            }
        }
    }
}

/// Set the per-layer pad size on a cloned pad (`PAD::SetSize`).
fn pad_set_size(pad: &mut Pad, layer: PcbLayerId, size: Vector2I) {
    let effective = pad.padstack.effective_layer_for(layer);
    pad.padstack.copper_layer_mut(effective).shape.size = size;
}

fn pad_set_shape(pad: &mut Pad, layer: PcbLayerId, shape: PadShape) {
    let effective = pad.padstack.effective_layer_for(layer);
    pad.padstack.copper_layer_mut(effective).shape.shape = shape;
}

fn pad_set_anchor_shape(pad: &mut Pad, layer: PcbLayerId, shape: PadShape) {
    let effective = pad.padstack.effective_layer_for(layer);
    pad.padstack.copper_layer_mut(effective).shape.anchor_shape = shape;
}

fn pad_set_offset(pad: &mut Pad, layer: PcbLayerId, offset: Vector2I) {
    let effective = pad.padstack.effective_layer_for(layer);
    pad.padstack.copper_layer_mut(effective).shape.offset = offset;
}

/// `PAD::DeletePrimitivesList` + `AddPrimitivePoly( layer, poly, 0, true )`.
fn pad_set_primitive_poly(pad: &mut Pad, layer: PcbLayerId, poly: &ShapePolySet) {
    let effective = pad.padstack.effective_layer_for(layer);
    let props = pad.padstack.copper_layer_mut(effective);
    props.custom_shapes.clear();

    let mut prim = PcbShape::new(ShapeT::Poly);
    prim.shape.poly = poly.clone();
    prim.shape.fill = FillT::FilledShape;
    prim.shape.stroke.width = 0;
    props.custom_shapes.push(prim);
}

/// `PlotStandardLayer` (`plot_board_layers.cpp:328`).
pub fn plot_standard_layer(
    board: &Board,
    plotter: &mut AnyPlotter,
    layer_mask: Lset,
    plot_opt: &PcbPlotParams,
    colors: &ColorSettings,
) {
    let max_error = board.design_settings.max_error;

    let mut itemplotter = BrdItemsPlotter::new(plotter, board, plot_opt, colors);
    itemplotter.set_layer_set(layer_mask);

    let on_copper_layer = !(Lset::all_cu() & layer_mask).is_empty();
    let on_solder_mask_layer =
        !(Lset::from_layers(&[PcbLayerId::FMask, PcbLayerId::BMask]) & layer_mask).is_empty();
    let on_solder_paste_layer =
        !(Lset::from_layers(&[PcbLayerId::FPaste, PcbLayerId::BPaste]) & layer_mask).is_empty();
    let on_front_fab = layer_mask.test(PcbLayerId::FFab);
    let on_back_fab = layer_mask.test(PcbLayerId::BFab);
    let sketch_pads = (on_front_fab || on_back_fab) && plot_opt.sketch_pads_on_fab_layers;

    // Plot edge layer and graphic items
    for item in &board.drawings {
        itemplotter.plot_board_graphic_item(item);
    }

    // Draw footprint texts
    for footprint in &board.footprints {
        itemplotter.plot_footprint_text_items(footprint);
    }

    // Draw footprint other graphic items
    for footprint in &board.footprints {
        itemplotter.plot_footprint_graphic_items(footprint);
    }

    // Plot footprint pads
    for (fp_idx, footprint) in board.footprints.iter().enumerate() {
        let dnp = footprint.is_dnp();

        itemplotter.plotter.start_block(None);

        for (pad_idx, pad) in footprint.pads.iter().enumerate() {
            let mut do_sketch_pads = false;
            let flash_item = FlashItem::Pad(fp_idx, pad_idx);

            if (pad.padstack.layer_set & layer_mask).is_empty() {
                if sketch_pads
                    && ((on_front_fab && pad.padstack.layer_set.test(PcbLayerId::FCu))
                        || (on_back_fab && pad.padstack.layer_set.test(PcbLayerId::BCu)))
                {
                    do_sketch_pads = true;
                } else {
                    continue;
                }
            }

            if on_copper_layer && !pad_is_on_copper_layer(pad) {
                continue;
            }

            // pads not connected to copper are optionally not drawn
            if on_copper_layer && !pad_flash_layer_set(pad, &layer_mask, flash_item, None) {
                continue;
            }

            let mut color = COLOR4D_BLACK;

            // If we're plotting a single layer, use that layer's color.
            if layer_mask.count() == 1 {
                color = colors.color(layer_mask.iter().next().map(|l| l as i32).unwrap_or(0));
            } else {
                if (pad.padstack.layer_set & layer_mask).test(PcbLayerId::BCu) {
                    color = colors.color_for_layer(PcbLayerId::BCu);
                }

                if (pad.padstack.layer_set & layer_mask).test(PcbLayerId::FCu) {
                    color = legacy_mix(color, colors.color_for_layer(PcbLayerId::FCu));
                }

                if sketch_pads && layer_mask.test(PcbLayerId::FFab) {
                    color = colors.color_for_layer(PcbLayerId::FFab);
                } else if sketch_pads && layer_mask.test(PcbLayerId::BFab) {
                    color = colors.color_for_layer(PcbLayerId::BFab);
                }
            }

            if sketch_pads
                && ((on_front_fab && pad.padstack.layer_set.test(PcbLayerId::FCu))
                    || (on_back_fab && pad.padstack.layer_set.test(PcbLayerId::BCu)))
                && plot_opt.plot_pad_numbers
            {
                itemplotter.plot_pad_number(pad, color);
            }

            for layer in layer_mask.seq_stackup_for_plotting() {
                // plotPadLayer( aLayer ) lambda
                let mut margin = Vector2I::new(0, 0);
                let mut width_adj = 0;

                if on_copper_layer {
                    width_adj = itemplotter.fine_width_adj();
                }

                if on_solder_mask_layer {
                    let m = pad_solder_mask_expansion(board, footprint, pad, layer);
                    margin.x = m;
                    margin.y = m;
                }

                if on_solder_paste_layer {
                    margin = pad_solder_paste_margin(board, footprint, pad, layer);
                }

                let mask_clearance = margin.x;
                let same_xy_clearance = margin.x == margin.y;

                let pad_plots_size =
                    pad.padstack.size(layer) + margin * 2 + Vector2I::new(width_adj, width_adj);

                let pad_shape = pad.padstack.shape(layer);
                let pad_size = pad.padstack.size(layer);
                let pad_delta = pad.padstack.copper_layer(layer).shape.trapezoid_delta_size;
                let _ = pad_delta;

                // Don't draw a 0 sized pad.
                if pad_shape != PadShape::Custom && (pad_plots_size.x <= 0 || pad_plots_size.y <= 0)
                {
                    continue;
                }

                match pad_shape {
                    PadShape::Circle | PadShape::Oval => {
                        let mut work_pad = pad.clone();
                        pad_set_size(&mut work_pad, layer, pad_plots_size);

                        if plot_opt.skip_npth_pads
                            && plot_opt.drill_marks == DrillMarks::NoDrillShape
                            && work_pad.padstack.size(layer) == work_pad.padstack.drill.size
                            && work_pad.attribute == PadAttrib::Npth
                        {
                            continue;
                        }

                        itemplotter.plot_pad(footprint, &work_pad, layer, color, do_sketch_pads);
                    }
                    PadShape::Rectangle => {
                        let mut work_pad = pad.clone();
                        pad_set_size(&mut work_pad, layer, pad_plots_size);

                        if mask_clearance > 0 {
                            pad_set_shape(&mut work_pad, layer, PadShape::Roundrect);
                            pad_set_round_rect_corner_radius(&mut work_pad, layer, mask_clearance);
                        }

                        itemplotter.plot_pad(footprint, &work_pad, layer, color, do_sketch_pads);
                    }
                    PadShape::Trapezoid => {
                        if mask_clearance == 0 {
                            itemplotter.plot_pad(footprint, pad, layer, color, do_sketch_pads);
                        } else {
                            let mut dummy = pad.clone();
                            pad_set_anchor_shape(&mut dummy, layer, PadShape::Circle);
                            pad_set_shape(&mut dummy, layer, PadShape::Custom);

                            let mut outline = ShapePolySet::new();
                            outline.new_outline();
                            let dx = pad_size.x / 2;
                            let dy = pad_size.y / 2;
                            let ddx = pad_delta.x / 2;
                            let ddy = pad_delta.y / 2;

                            outline.append(Vector2I::new(-dx - ddy, dy + ddx));
                            outline.append(Vector2I::new(dx + ddy, dy - ddx));
                            outline.append(Vector2I::new(dx - ddy, -dy + ddx));
                            outline.append(Vector2I::new(-dx + ddy, -dy - ddx));

                            outline.inflate_with_linked_holes(
                                mask_clearance,
                                CornerStrategy::RoundAllCorners,
                                max_error,
                            );
                            pad_set_primitive_poly(&mut dummy, layer, &outline);

                            // Clamp the anchor size
                            pad_set_size(&mut dummy, layer, Vector2I::new(0, 0));

                            itemplotter.plot_pad(footprint, &dummy, layer, color, do_sketch_pads);
                        }
                    }
                    PadShape::Roundrect => {
                        let mut work_pad = pad.clone();

                        // NOTE(kicad parity): master grows the corner radius
                        // by the clearance (Minkowski, issue 24327); 9.0.2
                        // kept the radius ratio — diffs whitelisted.
                        if same_xy_clearance {
                            let original_radius =
                                crate::item_helpers::pad_round_rect_corner_radius(pad, layer);
                            let new_radius = (original_radius + mask_clearance).max(0);
                            pad_set_size(&mut work_pad, layer, pad_plots_size);
                            pad_set_round_rect_corner_radius(&mut work_pad, layer, new_radius);
                        } else {
                            let radius_ratio = pad
                                .padstack
                                .copper_layer(layer)
                                .shape
                                .round_rect_radius_ratio;
                            pad_set_size(&mut work_pad, layer, pad_plots_size);
                            let effective = work_pad.padstack.effective_layer_for(layer);
                            work_pad
                                .padstack
                                .copper_layer_mut(effective)
                                .shape
                                .round_rect_radius_ratio = radius_ratio;
                        }

                        itemplotter.plot_pad(footprint, &work_pad, layer, color, do_sketch_pads);
                    }
                    PadShape::ChamferedRect => {
                        if mask_clearance <= 0 {
                            let mut work_pad = pad.clone();
                            pad_set_size(&mut work_pad, layer, pad_plots_size);
                            itemplotter.plot_pad(footprint, &work_pad, layer, color, do_sketch_pads);
                        } else {
                            let mut dummy = pad.clone();
                            dummy.pos = Vector2I::new(0, 0);
                            pad_set_offset(&mut dummy, layer, Vector2I::new(0, 0));

                            if !same_xy_clearance {
                                pad_set_size(&mut dummy, layer, pad_plots_size);
                            }

                            dummy.padstack.orientation = kicad_math::ANGLE_0;
                            let mut outline = ShapePolySet::new();
                            pad_transform_shape_to_polygon(
                                &dummy,
                                layer,
                                &mut outline,
                                0,
                                max_error,
                                ErrorLoc::Inside,
                            );

                            if same_xy_clearance {
                                outline.inflate_with_linked_holes(
                                    mask_clearance,
                                    CornerStrategy::RoundAllCorners,
                                    max_error,
                                );
                            }

                            pad_set_anchor_shape(&mut dummy, layer, PadShape::Circle);
                            pad_set_shape(&mut dummy, layer, PadShape::Custom);
                            pad_set_primitive_poly(&mut dummy, layer, &outline);

                            pad_set_size(&mut dummy, layer, Vector2I::new(0, 0));
                            dummy.pos = pad.pos;
                            pad_set_offset(
                                &mut dummy,
                                layer,
                                pad.padstack.copper_layer(layer).shape.offset,
                            );
                            dummy.padstack.orientation = pad.padstack.orientation;

                            itemplotter.plot_pad(footprint, &dummy, layer, color, do_sketch_pads);
                        }
                    }
                    PadShape::Custom => {
                        let mut dummy = pad.clone();

                        let mut shape_poly = ShapePolySet::new();
                        crate::item_helpers::pad_merge_primitives_as_polygon(
                            pad,
                            layer,
                            &mut shape_poly,
                            ErrorLoc::Inside,
                            max_error,
                        );

                        shape_poly.inflate_with_linked_holes(
                            mask_clearance,
                            CornerStrategy::RoundAllCorners,
                            max_error,
                        );
                        pad_set_primitive_poly(&mut dummy, layer, &shape_poly);

                        if mask_clearance < 0 {
                            pad_set_size(
                                &mut dummy,
                                layer,
                                Vector2I::new(pad_plots_size.x.max(0), pad_plots_size.y.max(0)),
                            );
                        }

                        itemplotter.plot_pad(footprint, &dummy, layer, color, do_sketch_pads);
                    }
                }
            }
        }

        if dnp
            && !itemplotter.opts.hide_dnp_fps_on_fab_layers
            && itemplotter.opts.crossout_dnp_fps_on_fab_layers
            && ((on_front_fab && footprint.item.layer == PcbLayerId::FCu)
                || (on_back_fab && footprint.item.layer == PcbLayerId::BCu))
        {
            let courtyard = footprint_courtyard(board, footprint, footprint.item.layer);
            let center = footprint.pos;
            let orient = footprint.orientation;

            let local_rect: Box2I = if courtyard.is_empty() {
                // NOTE(kicad parity): GetEffectiveShape() fallback is
                // approximated by the rotated bounding box of the
                // footprint's items.
                let mut poly = footprint_outline_poly(board, footprint);
                poly.rotate(-orient, center);
                poly.bbox(0)
            } else {
                let mut temp = courtyard.clone();
                temp.rotate(-orient, center);
                temp.bbox(0)
            };

            let mut corner1 = Vector2I::new(local_rect.get_left(), local_rect.get_top());
            let mut corner2 = Vector2I::new(local_rect.get_right(), local_rect.get_top());
            let mut corner3 = Vector2I::new(local_rect.get_right(), local_rect.get_bottom());
            let mut corner4 = Vector2I::new(local_rect.get_left(), local_rect.get_bottom());

            rotate_point_about(&mut corner1, center, orient);
            rotate_point_about(&mut corner2, center, orient);
            rotate_point_about(&mut corner3, center, orient);
            rotate_point_about(&mut corner4, center, orient);

            // LAYER_CLASS_FAB line thickness
            let width = board.design_settings.line_thickness[layer_class_fab()];

            let dnp_color = colors.color(gal::LAYER_DNP_MARKER);

            if dnp_color != COLOR4D_UNSPECIFIED {
                itemplotter.plotter.set_color(dnp_color);
            } else {
                itemplotter.plotter.set_color(colors.color_for_layer(if on_front_fab {
                    PcbLayerId::FFab
                } else {
                    PcbLayerId::BFab
                }));
            }

            itemplotter.plotter.thick_segment(corner1, corner3, width, None);
            itemplotter.plotter.thick_segment(corner2, corner4, width, None);
        }

        itemplotter.plotter.end_block(None);
    }

    // Plot vias on copper layers, and if not tented on mask layers
    let mut gbr_metadata = GbrMetadata::new();

    if on_copper_layer {
        gbr_metadata.set_aperture_attrib(GbrApertureAttrib::ViaPad);
        gbr_metadata.set_net_attrib_type(GBR_NETINFO_NET);
    }

    itemplotter.plotter.start_block(None);

    for (track_idx, item) in board.tracks.iter().enumerate() {
        let TrackItem::Via(via) = item else { continue };

        // vias are not plotted if not on selected layer
        let via_mask_layer = via_layer_set(board, via);

        if (via_mask_layer & layer_mask).is_empty() {
            continue;
        }

        let mut via_margin = 0;
        let mut width_adj = 0;

        if on_solder_mask_layer {
            via_margin = board.design_settings.solder_mask_expansion;
        }

        if !(layer_mask & Lset::all_cu()).is_empty() {
            width_adj = itemplotter.fine_width_adj();
        }

        // Vias not connected to copper are optionally not drawn
        if on_copper_layer
            && !via_flash_layer_set(board, via, &layer_mask, FlashItem::Via(track_idx), None)
        {
            continue;
        }

        let mut diameter = 0;

        for layer in layer_mask.iter() {
            diameter = diameter.max(via.padstack.size(layer).x);
        }

        diameter += 2 * via_margin + width_adj;

        // Don't draw a null size item
        if diameter <= 0 {
            continue;
        }

        let netname = board
            .net_info
            .net_by_code(via.track.connected.net_code)
            .map(|n| n.net_name.clone())
            .unwrap_or_default();

        gbr_metadata.netlist_metadata.not_in_net = netname.is_empty();
        gbr_metadata.set_net_name(&netname);

        let mut color = if layer_mask.count() == 1 {
            colors.color(layer_mask.iter().next().map(|l| l as i32).unwrap_or(0))
        } else {
            colors.color(gal::layer_vias_plus(via.via_type as i32))
        };

        if color == COLOR4D_UNSPECIFIED || color == COLOR4D_WHITE {
            color = COLOR4D_LIGHTGRAY;
        }

        itemplotter.plotter.set_color(color);
        let pd = plot_data_for(
            itemplotter.plotter.plotter_type(),
            &gbr_metadata,
            dxf_mode(plot_opt),
        );
        itemplotter
            .plotter
            .flash_pad_circle(via.track.start, diameter, pd.as_ref());
    }

    itemplotter.plotter.end_block(None);
    itemplotter.plotter.start_block(None);

    if on_copper_layer {
        gbr_metadata.set_aperture_attrib(GbrApertureAttrib::Conductor);
        gbr_metadata.set_net_attrib_type(GBR_NETINFO_NET);
    } else {
        gbr_metadata.set_aperture_attrib(GbrApertureAttrib::None);
        gbr_metadata.set_net_attrib_type(kicad_plot::gbr_metadata::GBR_NETINFO_UNSPECIFIED);
    }

    // Plot tracks (not vias)
    for item in &board.tracks {
        let (track, arc) = match item {
            TrackItem::Via(_) => continue,
            TrackItem::Track(t) => (t, None),
            TrackItem::Arc(a) => (&a.track, Some(a)),
        };

        if (layer_mask & track_layer_set(track)).is_empty() {
            continue;
        }

        let netname = board
            .net_info
            .net_by_code(track.connected.net_code)
            .map(|n| n.net_name.clone())
            .unwrap_or_default();

        gbr_metadata.netlist_metadata.not_in_net = netname.is_empty();
        gbr_metadata.set_net_name(&netname);

        let mut margin = 0;

        if on_solder_mask_layer {
            margin = track_solder_mask_expansion(board, track);
        }

        let width = track.width + 2 * margin + itemplotter.fine_width_adj();

        let color = itemplotter.get_color(track.item.layer as i32);
        itemplotter.plotter.set_color(color);

        let pd = plot_data_for(
            itemplotter.plotter.plotter_type(),
            &gbr_metadata,
            dxf_mode(plot_opt),
        );

        if let Some(arc) = arc {
            // Too small arcs cannot be really handled
            if !arc_geom::is_degenerated(arc, 10) {
                itemplotter.plotter.thick_arc(
                    arc_geom::center(arc),
                    arc_geom::arc_angle_start(arc),
                    arc_geom::angle(arc),
                    arc_geom::radius(arc),
                    width,
                    pd.as_ref(),
                );
            } else {
                itemplotter
                    .plotter
                    .thick_segment(track.start, track.end, width, pd.as_ref());
            }
        } else {
            itemplotter
                .plotter
                .thick_segment(track.start, track.end, width, pd.as_ref());
        }
    }

    itemplotter.plotter.end_block(None);

    // Plot filled areas
    itemplotter.plotter.start_block(None);

    for zone in &board.zones {
        if zone.is_rule_area {
            continue;
        }

        for layer in zone.layer_set.iter() {
            if !layer_mask.test(layer) {
                continue;
            }

            let mut main_area = zone
                .filled_polys_list
                .get(&layer)
                .map(|p| p.clone_drop_triangulation())
                .unwrap_or_default();
            let mut islands = ShapePolySet::new();

            let island_set = zone.insulated_islands.get(&layer);

            for i in (0..main_area.outline_count()).rev() {
                if island_set.map(|s| s.contains(&i)).unwrap_or(false) {
                    let outline = main_area.polygon(i)[0].clone();
                    islands.add_outline(&outline);
                    main_area.delete_polygon(i);
                }
            }

            let netname = board
                .net_info
                .net_by_code(zone.connected.net_code)
                .map(|n| n.net_name.clone())
                .unwrap_or_default();

            itemplotter.plot_zone(zone.is_on_copper_layer(), &netname, layer, &main_area);

            if !islands.is_empty() {
                // dummy zone with no net
                itemplotter.plot_zone(zone.is_on_copper_layer(), "", layer, &islands);
            }
        }
    }

    itemplotter.plotter.end_block(None);
}

/// `LAYER_CLASS_FAB` index into `m_LineThickness`.
fn layer_class_fab() -> usize {
    // board_design_settings.h: LAYER_CLASS_SILK=0, COPPER=1, EDGES=2,
    // COURTYARD=3, FAB=4, OTHERS=5
    4
}

/// `COLOR4D::LegacyMix` (`gal/color4d.cpp`).
fn legacy_mix(a: Color4D, b: Color4D) -> Color4D {
    Color4D {
        r: (a.r + b.r).min(1.0),
        g: (a.g + b.g).min(1.0),
        b: (a.b + b.b).min(1.0),
        a: 1.0,
    }
}

/// `FOOTPRINT::GetCourtyard` (`footprint.cpp BuildCourtyardCaches`).
fn footprint_courtyard(board: &Board, footprint: &kicad_pcb::footprint::Footprint, side: PcbLayerId) -> ShapePolySet {
    use kicad_pcb::footprint::FootprintGraphicItem;
    let layer = if side == PcbLayerId::BCu || side == PcbLayerId::BCrtYd {
        PcbLayerId::BCrtYd
    } else {
        PcbLayerId::FCrtYd
    };

    let shapes: Vec<&PcbShape> = footprint
        .drawings
        .iter()
        .filter_map(|item| match item {
            FootprintGraphicItem::Shape(s) if s.item.layer == layer => Some(s),
            _ => None,
        })
        .collect();

    let mut poly = ShapePolySet::new();

    if shapes.is_empty() {
        return poly;
    }

    let max_error = mm_to_iu(0.005);
    let chaining_epsilon = mm_to_iu(0.02);

    if kicad_zone_filler::board_outline::convert_outline_to_polygon(
        &shapes,
        &mut poly,
        max_error,
        chaining_epsilon,
        true,
        false,
    ) {
        poly.inflate(-max_error, CornerStrategy::ChamferAcuteCorners, max_error, false);
    } else {
        poly.remove_all_contours();
    }

    let _ = board;
    poly
}

/// Approximate footprint outline polygon (pads + graphics) used for the
/// DNP-crossout fallback and the interactive layer bounding boxes.
fn footprint_outline_poly(board: &Board, footprint: &kicad_pcb::footprint::Footprint) -> ShapePolySet {
    use kicad_pcb::footprint::FootprintGraphicItem;
    use kicad_zone_filler::item_transforms::{shape_bounding_box, text_bounding_box, textbox_bounding_box};

    let mut poly = ShapePolySet::new();
    let max_error = board.design_settings.max_error;

    for pad in &footprint.pads {
        for layer in pad.padstack.unique_layers() {
            pad_transform_shape_to_polygon(pad, layer, &mut poly, 0, max_error, ErrorLoc::Inside);
        }
    }

    let mut add_box = |b: Box2I| {
        if b.get_width() <= 0 && b.get_height() <= 0 {
            return;
        }
        poly.new_outline();
        poly.append(b.get_origin());
        poly.append(Vector2I::new(b.get_right(), b.get_top()));
        poly.append(Vector2I::new(b.get_right(), b.get_bottom()));
        poly.append(Vector2I::new(b.get_left(), b.get_bottom()));
    };

    for item in &footprint.drawings {
        match item {
            FootprintGraphicItem::Shape(s) => add_box(shape_bounding_box(s)),
            FootprintGraphicItem::Text(t) => add_box(text_bounding_box(t)),
            FootprintGraphicItem::Textbox(tb) => add_box(textbox_bounding_box(tb)),
            _ => {}
        }
    }

    poly
}

/// Footprint bounding box (approximation of `FOOTPRINT::GetBoundingBox`)
/// for the interactive (PDF) layer.
fn footprint_bounding_box(board: &Board, footprint: &kicad_pcb::footprint::Footprint, include_text: bool) -> Box2I {
    use kicad_zone_filler::item_transforms::text_bounding_box;

    let mut bbox = footprint_outline_poly(board, footprint).bbox(0);

    if include_text {
        for field in &footprint.fields {
            if field.text.text.visible {
                bbox.merge(&text_bounding_box(&field.text));
            }
        }
    }

    bbox
}

/// `PlotLayerOutlines` (`plot_board_layers.cpp:906`) — DXF polygon mode.
pub fn plot_layer_outlines(
    board: &Board,
    plotter: &mut AnyPlotter,
    layer_mask: Lset,
    plot_opt: &PcbPlotParams,
    colors: &ColorSettings,
) {
    let mut itemplotter = BrdItemsPlotter::new(plotter, board, plot_opt, colors);
    itemplotter.set_layer_set(layer_mask);

    let small_drill = mm_to_iu(SMALL_DRILL_MARK_SIZE_MM);

    let mut outlines = ShapePolySet::new();

    let stackup = layer_mask.seq_stackup_for_plotting();

    for layer in layer_mask.seq(&stackup) {
        outlines.remove_all_contours();
        convert_brd_layer_to_polygonal_contours(board, layer, &mut outlines);

        outlines.simplify();

        // Plot outlines
        for ii in 0..outlines.outline_count() {
            for kk in 0..=outlines.hole_count(ii) {
                let path = if kk == 0 {
                    outlines.outline(ii).clone()
                } else {
                    outlines.hole(ii, kk - 1).clone()
                };

                itemplotter.plotter.plot_poly_chain(
                    &path,
                    FillType::NoFill,
                    kicad_plot::types::USE_DEFAULT_LINE_WIDTH,
                    None,
                );
            }
        }

        // Plot pad holes
        if plot_opt.drill_marks != DrillMarks::NoDrillShape {
            for footprint in &board.footprints {
                for pad in &footprint.pads {
                    if pad.has_hole() {
                        if pad.padstack.drill.size.x == pad.padstack.drill.size.y {
                            let mut drill = pad.padstack.drill.size.x;

                            if plot_opt.drill_marks == DrillMarks::SmallDrillShape {
                                drill = small_drill.min(drill);
                            }

                            itemplotter.plotter.thick_circle(
                                crate::item_helpers::pad_shape_pos(pad, layer),
                                drill,
                                kicad_plot::types::USE_DEFAULT_LINE_WIDTH,
                                None,
                            );
                        } else {
                            // Note: small drill marks have no significance
                            // when applied to slots
                            itemplotter.plotter.thick_oval(
                                crate::item_helpers::pad_shape_pos(pad, layer),
                                pad.padstack.size(layer),
                                pad.padstack.orientation,
                                kicad_plot::types::USE_DEFAULT_LINE_WIDTH,
                                None,
                            );
                        }
                    }
                }
            }
        }

        // Plot vias holes
        for item in &board.tracks {
            if let TrackItem::Via(via) = item {
                if via_layer_set(board, via).test(layer) {
                    itemplotter.plotter.circle(
                        via.track.start,
                        via_drill_value(board, via),
                        FillType::NoFill,
                        kicad_plot::types::USE_DEFAULT_LINE_WIDTH,
                    );
                }
            }
        }
    }
}

/// `initializePlotter` (`plot_board_layers.cpp:1163`).
pub fn initialize_plotter(plotter: &mut AnyPlotter, board: &Board, plot_opts: &PcbPlotParams) {
    const IU_PER_MILS: f64 = 25400.0;

    let page_a4 = PageInfo::new(PageSizeType::A4, false);
    let page_info = &board.page_settings;
    let page_size_iu = Vector2I::new(
        page_info.get_width_iu(IU_PER_MILS),
        page_info.get_height_iu(IU_PER_MILS),
    );

    let sheet_info;
    let paper_size_iu;
    let paperscale;
    let autocenter;

    if plot_opts.a4_output {
        sheet_info = page_a4.clone();
        paper_size_iu = Vector2I::new(
            page_a4.get_width_iu(IU_PER_MILS),
            page_a4.get_height_iu(IU_PER_MILS),
        );
        paperscale = paper_size_iu.x as f64 / page_size_iu.x as f64;
        autocenter = true;
    } else {
        sheet_info = page_info.clone();
        paper_size_iu = page_size_iu;
        paperscale = 1.0;

        // Need autocentering only if scale is not 1:1
        autocenter = plot_opts.scale != 1.0 || plot_opts.auto_scale;
    }

    let bbox = compute_board_bounding_box(board);
    let board_center = bbox.get_center();
    let board_size = Vector2I::new(bbox.get_width() as i32, bbox.get_height() as i32);

    let compound_scale = if plot_opts.auto_scale && board_size.x > 0 && board_size.y > 0 {
        let xscale = (paper_size_iu.x as f64 * 0.8) / board_size.x as f64;
        let yscale = (paper_size_iu.y as f64 * 0.8) / board_size.y as f64;
        xscale.min(yscale) * paperscale
    } else {
        plot_opts.scale * paperscale
    };

    let mut offset = Vector2I::new(0, 0);

    if autocenter {
        offset.x = kiround(board_center.x as f64 - (paper_size_iu.x as f64 / 2.0) / compound_scale);
        offset.y = kiround(board_center.y as f64 - (paper_size_iu.y as f64 / 2.0) / compound_scale);
    } else if plot_opts.use_aux_origin {
        offset = board.design_settings.aux_origin;
    }

    plotter.state_mut().page_info = sheet_info;

    plotter.set_viewport(offset, IU_PER_MILS / 10.0, compound_scale, plot_opts.mirror);

    // Has meaning only for gerber plotter. Must be called after SetViewport
    plotter.set_gerber_coordinates_format(plot_opts.gerber_precision, false);

    // Has meaning only for SVG plotter
    plotter.set_svg_coordinates_format(plot_opts.svg_precision);

    plotter.state_mut().creator = "PCBNEW".to_owned();
    plotter.state_mut().color_mode = !plot_opts.black_and_white;
    plotter.set_text_mode(plot_text_mode(plot_opts.text_mode));
}

/// `BOARD::ComputeBoundingBox( false, false )` approximation: union of item
/// bounding boxes (used for autoscale / negative plots / SVG fit only).
pub fn compute_board_bounding_box(board: &Board) -> Box2I {
    use kicad_pcb::board::BoardDrawingItem;
    use kicad_zone_filler::item_transforms::{
        shape_bounding_box, table_bounding_box, target_bounding_box, text_bounding_box,
        textbox_bounding_box,
    };

    let mut bbox: Option<Box2I> = None;
    let mut merge = |b: Box2I| {
        bbox = Some(match bbox.take() {
            None => b,
            Some(mut acc) => {
                acc.merge(&b);
                acc
            }
        });
    };

    for item in &board.drawings {
        match item {
            BoardDrawingItem::Shape(s) => merge(shape_bounding_box(s)),
            BoardDrawingItem::Text(t) => merge(text_bounding_box(t)),
            BoardDrawingItem::Textbox(tb) => merge(textbox_bounding_box(tb)),
            BoardDrawingItem::Table(t) => merge(table_bounding_box(t)),
            BoardDrawingItem::Target(t) => merge(target_bounding_box(t)),
            _ => {}
        }
    }

    for footprint in &board.footprints {
        let b = footprint_bounding_box(board, footprint, true);
        if b.get_width() > 0 || b.get_height() > 0 {
            merge(b);
        }
    }

    for item in &board.tracks {
        let (start, end, width) = match item {
            TrackItem::Track(t) => (t.start, t.end, t.width),
            TrackItem::Arc(a) => (a.track.start, a.track.end, a.track.width),
            TrackItem::Via(v) => {
                let w = v.padstack.size(ALL_LAYERS).x;
                (v.track.start, v.track.start, w)
            }
        };

        let mut b = Box2I::default();
        b.set_origin(start);
        b.set_end(end);
        b.normalize();
        b.inflate(width / 2);
        merge(b);
    }

    for zone in &board.zones {
        for fill in zone.filled_polys_list.values() {
            if !fill.is_empty() {
                merge(fill.bbox(0));
            }
        }
        if zone.poly.outline_count() > 0 {
            merge(zone.poly.bbox(0));
        }
    }

    bbox.unwrap_or_default()
}

/// `FillNegativeKnockout` (`plot_board_layers.cpp:1249`).
fn fill_negative_knockout(plotter: &mut AnyPlotter, bbox: &Box2I) {
    let margin = 5 * mm_to_iu(1.0); // 5 mm margin
    plotter.state_mut().negative_mode = true;
    plotter.set_color(COLOR4D_WHITE);

    let mut area = *bbox;
    area.inflate(margin);
    plotter.rect(
        area.get_origin(),
        area.get_end(),
        FillType::FilledShape,
        0,
        0,
    );
    plotter.set_color(COLOR4D_BLACK);
}

/// `plotPdfBackground` (`plot_board_layers.cpp:1262`).
fn plot_pdf_background(board: &Board, plot_opts: &PcbPlotParams, plotter: &mut AnyPlotter) {
    const IU_PER_MILS: f64 = 25400.0;
    let page_info = plotter.state().page_info.clone();
    let plot_offset = plotter.state().plot_offset;
    let page_size_iu = Vector2I::new(
        page_info.get_width_iu(IU_PER_MILS),
        page_info.get_height_iu(IU_PER_MILS),
    );

    let bg = plot_opts.pdf_background_color;
    let bg_color = Color4D::new(bg.r, bg.g, bg.b, bg.a);

    if plotter.state().color_mode && bg_color != COLOR4D_UNSPECIFIED {
        plotter.set_color(bg_color);

        let end = plot_offset + page_size_iu;
        plotter.rect(plot_offset, end, FillType::FilledShape, 1, 0);
    }

    let _ = board;
}

/// Layer name + sheet info passed to `StartPlotBoard`.
#[derive(Debug, Clone, Default)]
pub struct PlotSheetInfo {
    pub layer_name: String,
    pub sheet_name: String,
    pub sheet_path: String,
    pub page_name: String,
    pub page_number: String,
    pub page_count: i32,
}

/// `StartPlotBoard` (`plot_board_layers.cpp:1288`).
///
/// Creates and initializes the plotter; the caller is responsible for
/// plotting layers and calling `end_plot`.  `generator_version` feeds the
/// Gerber X2 `TF.GenerationSoftware` attribute.
#[allow(clippy::too_many_arguments)]
pub fn start_plot_board(
    board: &Board,
    plot_opts: &PcbPlotParams,
    layer: PcbLayerId,
    full_file_name: &str,
    sheet_info: &PlotSheetInfo,
    _colors: &ColorSettings,
    generator_version: &str,
) -> Option<AnyPlotter> {
    let mut plotter = match plot_opts.format {
        PcbPlotFormat::Dxf => {
            let mut p = DxfPlotter::new();
            p.set_units(match plot_opts.dxf_units {
                PcbDxfUnits::Mm => DxfUnits::Mm,
                PcbDxfUnits::Inch => DxfUnits::Inch,
            });
            AnyPlotter::Dxf(p)
        }
        PcbPlotFormat::Post => {
            let mut p = PsPlotter::new();
            p.set_scale_adjust(plot_opts.fine_scale_adjust_x, plot_opts.fine_scale_adjust_y);
            AnyPlotter::Ps(p)
        }
        PcbPlotFormat::Pdf => AnyPlotter::Pdf(PdfPlotter::new()),
        PcbPlotFormat::Gerber => AnyPlotter::Gerber(GerberPlotter::new()),
        PcbPlotFormat::Svg => AnyPlotter::Svg(SvgPlotter::new()),
        PcbPlotFormat::Png => {
            // `StartPlotBoard` PNG branch (`plot_board_layers.cpp:1346`):
            // pixel size from the page size at the requested DPI.
            const IU_PER_MILS: f64 = 25400.0;
            let mut p = kicad_plot::PngPlotter::new();
            let page_info = &board.page_settings;
            let size_iu = Vector2I::new(
                page_info.get_width_iu(IU_PER_MILS),
                page_info.get_height_iu(IU_PER_MILS),
            );
            let dpi = plot_opts.png_dpi;
            let iu_per_inch = IU_PER_MILS * 1000.0;
            p.set_pixel_size(
                kiround(size_iu.x as f64 * dpi as f64 / iu_per_inch),
                kiround(size_iu.y as f64 * dpi as f64 / iu_per_inch),
            );
            p.set_resolution(dpi);
            p.set_antialias(plot_opts.png_antialias);
            AnyPlotter::Png(p)
        }
        _ => return None,
    };

    // RENDER_SETTINGS setup
    {
        let st = plotter.state_mut();
        st.render_settings.default_pen_width = mm_to_iu(0.0212); // Hairline at 1200 dpi
        st.render_settings.dash_length_ratio = plot_opts.dashed_line_dash_ratio;
        st.render_settings.gap_length_ratio = plot_opts.dashed_line_gap_ratio;
        st.layers_to_export = board
            .enabled_layers()
            .iter()
            .map(|l| (l as i32, board.layer_name(l)))
            .collect();
    }

    // page layout is not mirrored, so temporarily change mirror option for
    // the page layout
    let mut init_opts = plot_opts.clone();

    if init_opts.plot_drawing_sheet {
        if init_opts.mirror {
            init_opts.mirror = false;
        }
        if init_opts.scale != 1.0 {
            init_opts.scale = 1.0;
        }
        if init_opts.auto_scale {
            init_opts.auto_scale = false;
        }
    }

    initialize_plotter(&mut plotter, board, &init_opts);

    plotter.open_file(full_file_name);
    plotter.clear_header_lines_list();

    // For the Gerber "file function" attribute, set the layer number
    if plotter.plotter_type() == PlotFormat::Gerber {
        let use_x2_mode = plot_opts.use_gerber_x2_format;

        if let Some(gbr) = plotter.gerber_mut() {
            gbr.disable_apert_macros(plot_opts.gerber_disable_apert_macros);
            gbr.use_x2_format(use_x2_mode);
            gbr.use_x2_net_attributes(plot_opts.include_gerber_netlist_info);
        }

        // Attributes can be added using X2 format or as comment (X1 format)
        add_gerber_x2_attribute(&mut plotter, board, layer, !use_x2_mode, generator_version);
    }

    plotter.state_mut().layer = layer as i32;

    let start_plot_success = if let Some(pdf) = plotter.pdf_mut() {
        pdf.start_plot(&sheet_info.page_number)
    } else {
        plotter.start_plot(&sheet_info.page_number)
    };

    if !start_plot_success {
        return None;
    }

    if plot_opts.format == PcbPlotFormat::Pdf {
        plot_pdf_background(board, plot_opts, &mut plotter);
    }

    // Plot the frame reference if requested
    if plot_opts.plot_drawing_sheet {
        // NOTE(kicad parity): PlotDrawingSheet (drawing-sheet / title block
        // rendering) is not ported — kicad-wks has no DS painter yet.  The
        // viewport is still re-initialized like the C++ does.
        if plot_opts.mirror || plot_opts.scale != 1.0 || plot_opts.auto_scale {
            initialize_plotter(&mut plotter, board, plot_opts);
        }
    }

    // When plotting a negative board: draw a black rectangle (background
    // for plot board in white)
    if plot_opts.negative {
        let bbox = compute_board_bounding_box(board);
        fill_negative_knockout(&mut plotter, &bbox);
    }

    // Pieces of PCB_PLOTTER::Plot applied right after StartPlotBoard:
    // title is set for PDF metadata.
    let title = expand_text_vars(
        &board.title_block.title,
        &|token: &str, _d: i32| title_block_resolve(board, token),
        0,
    );
    plotter.state_mut().title = title;

    if plot_opts.pdf_metadata {
        if let Some(author) = resolve_board_var(board, "AUTHOR") {
            plotter.state_mut().author = author;
        }

        if let Some(subject) = resolve_board_var(board, "SUBJECT") {
            plotter.state_mut().subject = subject;
        }
    }

    let _ = sheet_info;

    Some(plotter)
}

fn resolve_board_var(board: &Board, token: &str) -> Option<String> {
    crate::text_resolver::board_resolve_text_var(board, token, 0)
}
