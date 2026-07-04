//! `BRDITEMS_PLOTTER` — port of `pcbnew/plot_brditems_plotter.cpp` (master).
//!
//! Per-item plot methods (pads, footprint text/graphics, shapes, zones,
//! dimensions, targets, tables, drill marks) including the Gerber X2
//! aperture/net attributes (`GBR_METADATA`).

use kicad_core::kiround;
use kicad_eda::eda_shape::{FillT, ShapeT};
use kicad_eda::eda_text::EdaText;
use kicad_eda::stroke_params::LineStyle as PcbLineStyle;
use kicad_font::{FontMetrics, GrTextVAlign, TextAttributes};
use kicad_math::geometry_utils::clip_line;
use kicad_math::seg::Seg;
use kicad_math::shape_arc::ShapeArc;
use kicad_math::shape_collisions::OwnedShape;
use kicad_math::shape_poly_set::{CornerStrategy, ShapePolySet};
use kicad_math::shape_rect::ShapeRect;
use kicad_math::trigo::{calc_arc_center_d, rotate_point, rotate_point_about};
use kicad_math::{Box2I, EdaAngle, Vector2D, Vector2I, ANGLE_0, ANGLE_90, ANGLE_180, ANGLE_360};
use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::footprint::{Footprint, FootprintGraphicItem};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pad::Pad;
use kicad_pcb::padstack::{PadAttrib, PadDrillShape, PadProp, PadShape, ALL_LAYERS};
use kicad_pcb::pcb_dimension::PcbDimensionBase;
use kicad_pcb::pcb_plot_params::{
    DrillMarks, DxfOutlineMode as PcbDxfMode, PcbPlotParams, PlotFormat as PcbPlotFormat,
    PlotTextMode as PcbPlotTextMode,
};
use kicad_pcb::pcb_shape::PcbShape;
use kicad_pcb::pcb_table::PcbTable;
use kicad_pcb::pcb_target::PcbTarget;
use kicad_pcb::pcb_text::PcbText;
use kicad_pcb::pcb_textbox::PcbTextbox;
use kicad_plot::gbr_metadata::{GbrApertureAttrib, GbrMetadata, GBR_NETINFO_ALL, GBR_NETINFO_CMP, GBR_NETINFO_NET};
use kicad_plot::types::{
    Color4D, DxfOutlineMode, FillType, PlotData, PlotFormat, PlotTextMode,
};
use kicad_plot::Plotter;
use kicad_zone_filler::convert_shapes::ErrorLoc;
use kicad_zone_filler::item_transforms::{
    pad_effective_polygon, pad_transform_shape_to_polygon, text_transform_text_to_polyset,
};

use crate::any_plotter::{plot_data_for, AnyPlotter};
use crate::color_settings::{ColorSettings, COLOR4D_BLACK, COLOR4D_LIGHTGRAY, COLOR4D_WHITE};
use crate::dimension_shapes::{
    dim_aligned_shapes, dim_center_shapes, dim_leader_shapes, dim_orthogonal_shapes,
    dim_radial_shapes, DimShape,
};
use crate::item_helpers::{pad_shape_pos, via_drill_value, via_layer_set};
use crate::text_resolver::{shown_text, unescape_string};

/// `ADVANCED_CFG::m_SmallDrillMarkSize` default (mm) — `advanced_config.cpp`.
pub const SMALL_DRILL_MARK_SIZE_MM: f64 = 0.35;

/// `PCB_IU_SCALE.mmToIU`.
pub fn mm_to_iu(mm: f64) -> i32 {
    kicad_core::base_units::PCB_IU_SCALE.mm_to_iu(mm)
}

/// Convert pcb-side DXF outline mode to the plot-side enum.
pub fn dxf_mode(opts: &PcbPlotParams) -> DxfOutlineMode {
    match opts.dxf_plot_mode {
        PcbDxfMode::Sketch => DxfOutlineMode::Sketch,
        PcbDxfMode::Filled => DxfOutlineMode::Filled,
    }
}

/// `PCB_PLOT_PARAMS::GetTextMode` → plot-side enum.
pub fn plot_text_mode(mode: PcbPlotTextMode) -> PlotTextMode {
    match mode {
        PcbPlotTextMode::Stroke => PlotTextMode::Stroke,
        PcbPlotTextMode::Native => PlotTextMode::Native,
        PcbPlotTextMode::Phantom => PlotTextMode::Phantom,
        PcbPlotTextMode::Default => PlotTextMode::Default,
    }
}

/// `PrintableCharCount` (`common/string_utils.cpp`).
pub fn printable_char_count(s: &str) -> i32 {
    let chars: Vec<char> = s.chars().collect();
    let mut char_count = 0;
    let mut overbar_depth = -1i32;
    let mut super_sub_depth = -1i32;
    let mut brace_nesting = 0i32;
    let mut i = 0usize;

    while i < chars.len() {
        let ch = chars[i];

        if ch == '\t' {
            i += 1;
            continue;
        } else if (ch == '^' || ch == '_') && super_sub_depth == -1 {
            if i + 1 < chars.len() && chars[i + 1] == '{' {
                i += 2;
                super_sub_depth = brace_nesting;
                brace_nesting += 1;
                continue;
            }
        } else if ch == '~' && overbar_depth == -1 {
            if i + 1 < chars.len() && chars[i + 1] == '{' {
                i += 2;
                overbar_depth = brace_nesting;
                brace_nesting += 1;
                continue;
            }
        } else if ch == '{' {
            brace_nesting += 1;
        } else if ch == '}' {
            if brace_nesting > 0 {
                brace_nesting -= 1;
            }

            if brace_nesting == super_sub_depth {
                super_sub_depth = -1;
                i += 1;
                continue;
            }

            if brace_nesting == overbar_depth {
                overbar_depth = -1;
                i += 1;
                continue;
            }
        }

        char_count += 1;
        i += 1;
    }

    char_count
}

/// A text item to plot (`EDA_TEXT` view): the pieces of
/// `BRDITEMS_PLOTTER::PlotText`'s `const EDA_TEXT*` parameter that the port
/// needs, with the shown (variable-resolved) text precomputed.
pub struct TextItemRef<'t> {
    pub eda: &'t EdaText,
    pub shown: String,
    pub draw_rotation: EdaAngle,
    /// `GetDrawPos()`.
    pub draw_pos: Vector2I,
    /// Source item for `TransformTextToPolySet` (knockout / strikeout).
    pub poly_source: Option<&'t PcbText>,
}

/// `PCB_TEXT::GetDrawRotation` (`pcb_text.cpp:204`).
pub fn text_draw_rotation(text: &PcbText, is_footprint_text: bool) -> EdaAngle {
    let mut rotation = text.text.attrs.angle;

    if is_footprint_text && text.text.attrs.keep_upright {
        while rotation > ANGLE_90 {
            rotation -= ANGLE_180;
        }

        while rotation <= -ANGLE_90 {
            rotation += ANGLE_180;
        }
    } else {
        rotation = rotation.normalize();
    }

    rotation
}

/// `BRDITEMS_PLOTTER` (`pcbnew/pcbplot.h:64`).
pub struct BrdItemsPlotter<'a> {
    pub plotter: &'a mut AnyPlotter,
    pub board: &'a Board,
    /// The C++ class *is a* `PCB_PLOT_PARAMS` copy.
    pub opts: PcbPlotParams,
    pub colors: &'a ColorSettings,
    pub layer_mask: Lset,
}

impl<'a> BrdItemsPlotter<'a> {
    pub fn new(
        plotter: &'a mut AnyPlotter,
        board: &'a Board,
        opts: &PcbPlotParams,
        colors: &'a ColorSettings,
    ) -> Self {
        BrdItemsPlotter {
            plotter,
            board,
            opts: opts.clone(),
            colors,
            layer_mask: Lset::new(),
        }
    }

    pub fn set_layer_set(&mut self, layer_mask: Lset) {
        self.layer_mask = layer_mask;
    }

    /// `getFineWidthAdj` (`pcbplot.h:78`).
    pub fn fine_width_adj(&self) -> i32 {
        if self.opts.format == PcbPlotFormat::Post {
            kiround(self.opts.width_adjust)
        } else {
            0
        }
    }

    /// `GetSketchPadLineWidth`.
    pub fn sketch_pad_line_width(&self) -> i32 {
        self.opts.sketch_pad_line_width
    }

    /// `BRDITEMS_PLOTTER::getColor` (`plot_brditems_plotter.cpp:69`).
    pub fn get_color(&self, layer: i32) -> Color4D {
        let color = self.colors.color(layer);

        // A hack to avoid plotting a white item in white color on white paper
        if color == COLOR4D_WHITE {
            return COLOR4D_LIGHTGRAY;
        }

        color
    }

    fn hide_dnp_items(&self, layer: PcbLayerId) -> bool {
        self.opts.hide_dnp_fps_on_fab_layers
            && (layer == PcbLayerId::FFab || layer == PcbLayerId::BFab)
    }

    fn crossout_dnp_items(&self, layer: PcbLayerId) -> bool {
        self.opts.crossout_dnp_fps_on_fab_layers
            && (layer == PcbLayerId::FFab || layer == PcbLayerId::BFab)
    }

    fn netname(&self, net_code: i32) -> String {
        self.board
            .net_info
            .net_by_code(net_code)
            .map(|n| n.net_name.clone())
            .unwrap_or_default()
    }

    fn plot_data<'m>(&self, metadata: &'m GbrMetadata) -> Option<PlotData<'m>> {
        plot_data_for(self.plotter_type_const(), metadata, dxf_mode(&self.opts))
    }

    fn plotter_type_const(&self) -> PlotFormat {
        self.plotter.plotter_type()
    }

    /// `BRDITEMS_PLOTTER::PlotPadNumber` (`plot_brditems_plotter.cpp:81`).
    pub fn plot_pad_number(&mut self, pad: &Pad, color: Color4D) {
        let pad_number = unescape_string(&pad.number);

        if pad_number.is_empty() {
            return;
        }

        let pad_bbox = pad_bounding_box(pad);
        let mut position = pad_bbox.get_center();
        let mut padsize = Vector2I::new(pad_bbox.get_width() as i32, pad_bbox.get_height() as i32);

        if pad.padstack.shape(ALL_LAYERS) == PadShape::Custom {
            // See if we have a number box
            for primitive in &pad.padstack.copper_layer(ALL_LAYERS).custom_shapes {
                if primitive.shape.proxy_item && primitive.shape.shape == ShapeT::Rectangle {
                    let mid = primitive.shape.start + primitive.shape.end;
                    let mut pos = Vector2I::new(mid.x / 2, mid.y / 2);
                    rotate_point(&mut pos, pad.padstack.orientation);
                    pos += pad_shape_pos(pad, ALL_LAYERS);
                    position = pos;

                    padsize.x = (primitive.shape.end.x - primitive.shape.start.x).abs();
                    padsize.y = (primitive.shape.end.y - primitive.shape.start.y).abs();

                    break;
                }
            }
        }

        if pad.padstack.shape(ALL_LAYERS) != PadShape::Custom {
            // Don't allow a 45° rotation to bloat a pad's bounding box unnecessarily
            let size = pad.padstack.size(ALL_LAYERS);
            let limit = kiround(size.x.min(size.y) as f64 * 1.1);

            if padsize.x > limit && padsize.y > limit {
                padsize.x = limit;
                padsize.y = limit;
            }
        }

        let mut text_attrs = TextAttributes {
            mirrored: self.plotter.state().plot_mirror,
            ..TextAttributes::default()
        };

        if (padsize.x as f64) < (padsize.y as f64 * 0.95) {
            text_attrs.angle = ANGLE_90;
            std::mem::swap(&mut padsize.x, &mut padsize.y);
        }

        // approximate the size of the pad number text
        let mut tsize = kiround(padsize.x as f64 / printable_char_count(&pad_number).max(3) as f64);
        tsize = tsize.min(padsize.y);

        // enforce a max size
        tsize = tsize.min(mm_to_iu(5.0));

        text_attrs.size = Vector2I::new(tsize, tsize);

        // use a somewhat spindly font to go with the outlined pads
        text_attrs.stroke_width = kiround(tsize as f64 / 12.0);

        self.plotter.plot_text(
            position,
            color,
            &pad_number,
            &text_attrs,
            None,
            FontMetrics::default_metrics(),
            None,
        );
    }

    /// `BRDITEMS_PLOTTER::PlotPad` (`plot_brditems_plotter.cpp:152`).
    pub fn plot_pad(
        &mut self,
        footprint: &Footprint,
        pad: &Pad,
        layer: PcbLayerId,
        color: Color4D,
        sketch_mode: bool,
    ) {
        let shape_pos = pad_shape_pos(pad, layer);
        let mut metadata = GbrMetadata::new();

        let plot_on_copper_layer = !(self.layer_mask & Lset::all_cu()).is_empty();
        let plot_on_external_copper_layer = !(self.layer_mask & Lset::external_cu_mask()).is_empty();

        metadata.set_cmp_reference(footprint.reference());

        if plot_on_copper_layer {
            metadata.set_net_attrib_type(GBR_NETINFO_ALL);
            metadata.set_copper(true);
            metadata.set_aperture_attrib(GbrApertureAttrib::Conductor);

            let use_utf8 = false;
            let use_quoting = false;
            metadata.set_pad_name(&pad.number, use_utf8, use_quoting);

            if !pad.number.is_empty() {
                metadata.set_pad_pin_function(&pad.pin_function, use_utf8, use_quoting);
            }

            metadata.set_net_name(&self.netname(pad.connected.net_code));

            if pad.attribute == PadAttrib::Npth || pad.number.is_empty() {
                metadata.netlist_metadata.not_in_net = true;
            }

            if !plot_on_external_copper_layer {
                metadata.set_net_attrib_type(GBR_NETINFO_NET | GBR_NETINFO_CMP);
            }

            match pad.attribute {
                PadAttrib::Npth => {
                    metadata.set_aperture_attrib(GbrApertureAttrib::WasherPad);
                }
                PadAttrib::Pth => {
                    metadata.set_aperture_attrib(GbrApertureAttrib::ComponentPad);
                }
                PadAttrib::Conn => {
                    if plot_on_external_copper_layer {
                        metadata.set_aperture_attrib(GbrApertureAttrib::ConnectorPad);
                    }
                }
                PadAttrib::Smd => {
                    if plot_on_external_copper_layer {
                        metadata.set_aperture_attrib(GbrApertureAttrib::SmdPadCuDef);
                    }
                }
            }

            match pad.property {
                PadProp::Bga => {
                    if plot_on_external_copper_layer {
                        metadata.set_aperture_attrib(GbrApertureAttrib::BgaPadCuDef);
                    }
                }
                PadProp::FiducialGlbl => {
                    metadata.set_aperture_attrib(GbrApertureAttrib::FiducialGlbl);
                }
                PadProp::FiducialLocal => {
                    metadata.set_aperture_attrib(GbrApertureAttrib::FiducialLocal);
                }
                PadProp::Testpoint => {
                    if plot_on_external_copper_layer {
                        metadata.set_aperture_attrib(GbrApertureAttrib::TestPoint);
                    }
                }
                PadProp::Heatsink => {
                    metadata.set_aperture_attrib(GbrApertureAttrib::HeatsinkPad);
                }
                PadProp::Castellated => {
                    metadata.set_aperture_attrib(GbrApertureAttrib::CastellatedPad);
                }
                _ => {}
            }

            // Ensure NPTH pads have *always* the WasherPad attribute
            if pad.attribute == PadAttrib::Npth {
                metadata.set_aperture_attrib(GbrApertureAttrib::WasherPad);
            }
        } else {
            metadata.set_net_attrib_type(GBR_NETINFO_CMP);
        }

        // Set plot color (change WHITE to LIGHTGRAY)
        self.plotter
            .set_color(if color != COLOR4D_WHITE { color } else { COLOR4D_LIGHTGRAY });

        if sketch_mode {
            let width = self.sketch_pad_line_width();

            match pad.padstack.shape(layer) {
                PadShape::Circle => {
                    self.plotter
                        .thick_circle(shape_pos, pad.padstack.size(layer).x, width, None);
                }
                PadShape::Oval => {
                    self.plotter.thick_oval(
                        shape_pos,
                        pad.padstack.size(layer),
                        pad.padstack.orientation,
                        width,
                        None,
                    );
                }
                _ => {
                    let mut outline = ShapePolySet::new();
                    let max_error = self.plotter.get_plotter_arc_high_def();
                    pad_transform_shape_to_polygon(
                        pad,
                        layer,
                        &mut outline,
                        0,
                        max_error,
                        ErrorLoc::Inside,
                    );
                    self.plotter.thick_poly(&outline, width, None);
                }
            }

            return;
        }

        let pd = self.plot_data(&metadata);

        match pad.padstack.shape(layer) {
            PadShape::Circle => {
                self.plotter
                    .flash_pad_circle(shape_pos, pad.padstack.size(layer).x, pd.as_ref());
            }
            PadShape::Oval => {
                self.plotter.flash_pad_oval(
                    shape_pos,
                    pad.padstack.size(layer),
                    pad.padstack.orientation,
                    pd.as_ref(),
                );
            }
            PadShape::Rectangle => {
                self.plotter.flash_pad_rect(
                    shape_pos,
                    pad.padstack.size(layer),
                    pad.padstack.orientation,
                    pd.as_ref(),
                );
            }
            PadShape::Roundrect => {
                self.plotter.flash_pad_round_rect(
                    shape_pos,
                    pad.padstack.size(layer),
                    crate::item_helpers::pad_round_rect_corner_radius(pad, layer),
                    pad.padstack.orientation,
                    pd.as_ref(),
                );
            }
            PadShape::Trapezoid => {
                // Order is lower left, lower right, upper right, upper left.
                let size = pad.padstack.size(layer);
                let half_size = Vector2I::new(size.x / 2, size.y / 2);
                let delta = pad.padstack.copper_layer(layer).shape.trapezoid_delta_size;
                let trap_delta = Vector2I::new(delta.x / 2, delta.y / 2);

                let coord = [
                    Vector2I::new(-half_size.x - trap_delta.y, half_size.y + trap_delta.x),
                    Vector2I::new(half_size.x + trap_delta.y, half_size.y - trap_delta.x),
                    Vector2I::new(half_size.x - trap_delta.y, -half_size.y + trap_delta.x),
                    Vector2I::new(-half_size.x + trap_delta.y, -half_size.y - trap_delta.x),
                ];

                self.plotter
                    .flash_pad_trapez(shape_pos, &coord, pad.padstack.orientation, pd.as_ref());
            }
            PadShape::ChamferedRect if self.plotter_type_const() == PlotFormat::Gerber => {
                let size = pad.padstack.size(layer);
                let radius = crate::item_helpers::pad_round_rect_corner_radius(pad, layer);
                let props = &pad.padstack.copper_layer(layer).shape;
                let chamfer_ratio = props.chamfered_rect_ratio;
                let chamfer_positions = props.chamfered_rect_positions;
                let orientation = pad.padstack.orientation;

                if let Some(gerber) = self.plotter.gerber_mut() {
                    gerber.flash_pad_chamfer_round_rect(
                        shape_pos,
                        size,
                        radius,
                        chamfer_ratio,
                        chamfer_positions,
                        orientation,
                        pd.as_ref(),
                    );
                }
            }
            _ => {
                // CHAMFERED_RECT (non-gerber) and CUSTOM
                let polygons = pad_effective_polygon(
                    pad,
                    layer,
                    ErrorLoc::Inside,
                    self.board.design_settings.max_error,
                );

                if polygons.outline_count() > 0 {
                    self.plotter.flash_pad_custom(
                        shape_pos,
                        pad.padstack.size(layer),
                        pad.padstack.orientation,
                        &polygons,
                        pd.as_ref(),
                    );
                }
            }
        }
    }

    /// `BRDITEMS_PLOTTER::PlotFootprintTextItems`
    /// (`plot_brditems_plotter.cpp:391`).
    pub fn plot_footprint_text_items(&mut self, footprint: &Footprint) {
        if !self.opts.plot_fp_text {
            return;
        }

        let dnp = footprint.is_dnp();

        // Reference and value have special controls for forcing their plotting
        if let Some(reference) = footprint.reference_field() {
            let ref_layer = reference.text.item.layer;

            if self.opts.plot_reference
                && self.layer_mask.test(ref_layer)
                && reference.text.text.visible
                && !(dnp && self.hide_dnp_items(ref_layer))
            {
                let strikeout = dnp && self.crossout_dnp_items(ref_layer);
                self.plot_fp_text_item(footprint, &reference.text, ref_layer, strikeout);
            }
        }

        if let Some(value) = footprint.value_field() {
            let value_layer = value.text.item.layer;

            if self.opts.plot_value
                && self.layer_mask.test(value_layer)
                && value.text.text.visible
                && !(dnp && self.hide_dnp_items(value_layer))
            {
                self.plot_fp_text_item(footprint, &value.text, value_layer, false);
            }
        }

        // Skip the reference and value texts that are handled specially
        let mut texts: Vec<&PcbText> = Vec::new();

        for field in &footprint.fields {
            if field.is_reference() || field.is_value() {
                continue;
            }

            if field.text.text.visible {
                texts.push(&field.text);
            }
        }

        for item in &footprint.drawings {
            if let FootprintGraphicItem::Text(text_item) = item {
                texts.push(text_item);
            }
        }

        for text in texts {
            let text_layer = text.item.layer;
            let mut strikeout = false;

            if text_layer == PcbLayerId::EdgeCuts {
                continue;
            }

            if dnp && self.hide_dnp_items(text_layer) {
                continue;
            }

            if !self.layer_mask.test(text_layer) || footprint.private_layers.test(text_layer) {
                continue;
            }

            if text.text.text == "${REFERENCE}" {
                if !self.opts.plot_reference {
                    continue;
                }

                strikeout = dnp && self.crossout_dnp_items(text_layer);
            }

            if text.text.text == "${VALUE}" && !self.opts.plot_value {
                continue;
            }

            self.plot_fp_text_item(footprint, text, text_layer, strikeout);
        }
    }

    fn plot_fp_text_item(
        &mut self,
        footprint: &Footprint,
        text: &PcbText,
        layer: PcbLayerId,
        strikeout: bool,
    ) {
        let shown = shown_text(self.board, Some(footprint), &text.text.text);
        let item = TextItemRef {
            eda: &text.text,
            shown,
            draw_rotation: text_draw_rotation(text, true),
            draw_pos: text.text.pos,
            poly_source: Some(text),
        };

        self.plot_text(&item, layer, text.item.is_knockout, strikeout);
    }

    /// `BRDITEMS_PLOTTER::PlotBoardGraphicItem`
    /// (`plot_brditems_plotter.cpp:476`).
    pub fn plot_board_graphic_item(&mut self, item: &BoardDrawingItem) {
        match item {
            BoardDrawingItem::Shape(shape) => {
                self.plot_shape(shape, None);
            }
            BoardDrawingItem::Text(text) => {
                let shown = shown_text(self.board, None, &text.text.text);
                let item = TextItemRef {
                    eda: &text.text,
                    shown,
                    draw_rotation: text_draw_rotation(text, false),
                    draw_pos: text.text.pos,
                    poly_source: Some(text),
                };
                self.plot_text(&item, text.item.layer, text.item.is_knockout, false);
            }
            BoardDrawingItem::Textbox(textbox) => {
                self.plotter.set_text_mode(PlotTextMode::Stroke);

                self.plot_textbox(textbox, None);

                self.plotter.set_text_mode(plot_text_mode(self.opts.text_mode));
            }
            BoardDrawingItem::Table(table) => {
                self.plotter.set_text_mode(PlotTextMode::Stroke);
                self.plot_table(table, None);
                self.plotter.set_text_mode(plot_text_mode(self.opts.text_mode));
            }
            BoardDrawingItem::DimAligned(d) => {
                self.plotter.set_text_mode(PlotTextMode::Stroke);
                self.plot_dimension(&d.dim, &dim_aligned_shapes(d));
                self.plotter.set_text_mode(plot_text_mode(self.opts.text_mode));
            }
            BoardDrawingItem::DimOrthogonal(d) => {
                self.plotter.set_text_mode(PlotTextMode::Stroke);
                self.plot_dimension(&d.aligned.dim, &dim_orthogonal_shapes(d));
                self.plotter.set_text_mode(plot_text_mode(self.opts.text_mode));
            }
            BoardDrawingItem::DimRadial(d) => {
                self.plotter.set_text_mode(PlotTextMode::Stroke);
                self.plot_dimension(&d.dim, &dim_radial_shapes(d));
                self.plotter.set_text_mode(plot_text_mode(self.opts.text_mode));
            }
            BoardDrawingItem::DimLeader(d) => {
                self.plotter.set_text_mode(PlotTextMode::Stroke);
                self.plot_dimension(&d.dim, &dim_leader_shapes(d));
                self.plotter.set_text_mode(plot_text_mode(self.opts.text_mode));
            }
            BoardDrawingItem::DimCenter(d) => {
                self.plotter.set_text_mode(PlotTextMode::Stroke);
                self.plot_dimension(&d.dim, &dim_center_shapes(d));
                self.plotter.set_text_mode(plot_text_mode(self.opts.text_mode));
            }
            BoardDrawingItem::Target(target) => {
                self.plot_pcb_target(target);
            }
            // PCB_BARCODE / reference images / points: not plotted (see
            // COVERAGE.md; barcodes are master-only and have no geometry
            // port yet, reference images are never plotted in C++ either).
            _ => {}
        }
    }

    fn plot_textbox(&mut self, textbox: &PcbTextbox, footprint: Option<&Footprint>) {
        let shown = textbox_shown_text(self.board, footprint, textbox);
        let item = TextItemRef {
            eda: &textbox.text,
            shown,
            draw_rotation: textbox.text.attrs.angle,
            draw_pos: textbox_draw_pos(textbox, false),
            poly_source: None,
        };

        self.plot_text(&item, textbox.shape.item.layer, textbox.shape.item.is_knockout, false);

        if textbox.border_enabled {
            self.plot_shape(&textbox.shape, footprint);
        }
    }

    fn plot_table(&mut self, table: &PcbTable, footprint: Option<&Footprint>) {
        for cell in &table.cells {
            let shown = textbox_shown_text(self.board, footprint, &cell.textbox);
            let item = TextItemRef {
                eda: &cell.textbox.text,
                shown,
                draw_rotation: cell.textbox.text.attrs.angle,
                draw_pos: textbox_draw_pos(&cell.textbox, false),
                poly_source: None,
            };
            self.plot_text(
                &item,
                cell.textbox.shape.item.layer,
                cell.textbox.shape.item.is_knockout,
                false,
            );
        }

        self.plot_table_borders(table, footprint);
    }

    /// `BRDITEMS_PLOTTER::PlotDimension` (`plot_brditems_plotter.cpp:546`),
    /// with the precomputed `GetShapes()` list.
    pub fn plot_dimension(&mut self, dim: &PcbDimensionBase, shapes: &[DimShape]) {
        if !self.layer_mask.test(dim.text.item.layer) {
            return;
        }

        let color = self.colors.color_for_layer(dim.text.item.layer);

        // Set plot color (change WHITE to LIGHTGRAY)
        self.plotter
            .set_color(if color != COLOR4D_WHITE { color } else { COLOR4D_LIGHTGRAY });

        let shown = shown_text(self.board, None, &dim.text.text.text);
        let item = TextItemRef {
            eda: &dim.text.text,
            shown,
            draw_rotation: text_draw_rotation(&dim.text, false),
            draw_pos: dim.text.text.pos,
            poly_source: Some(&dim.text),
        };
        self.plot_text(&item, dim.text.item.layer, false, false);

        let mut temp_item = PcbShape::new(ShapeT::Segment);
        temp_item.shape.stroke.width = dim.line_thickness;
        temp_item.shape.stroke.line_style = PcbLineStyle::Solid;
        temp_item.item.layer = dim.text.item.layer;

        for shape in shapes {
            match shape {
                DimShape::Segment(seg) => {
                    temp_item.shape.shape = ShapeT::Segment;
                    temp_item.shape.start = seg.a;
                    temp_item.shape.end = seg.b;
                    self.plot_shape(&temp_item, None);
                }
                DimShape::Circle(center, radius) => {
                    temp_item.shape.shape = ShapeT::Circle;
                    temp_item.shape.fill = FillT::NoFill;
                    temp_item.shape.start = *center;
                    temp_item.shape.end = Vector2I::new(center.x + radius, center.y);
                    self.plot_shape(&temp_item, None);
                }
            }
        }
    }

    /// `BRDITEMS_PLOTTER::PlotPcbTarget` (`plot_brditems_plotter.cpp:601`).
    pub fn plot_pcb_target(&mut self, mire: &PcbTarget) {
        if !self.layer_mask.test(mire.item.layer) {
            return;
        }

        let color = self.get_color(mire.item.layer as i32);
        self.plotter.set_color(color);

        let mut temp_item = PcbShape::new(ShapeT::Circle);
        temp_item.shape.fill = FillT::NoFill;
        temp_item.shape.stroke.width = mire.line_width;
        temp_item.shape.stroke.line_style = PcbLineStyle::Solid;
        temp_item.item.layer = mire.item.layer;
        temp_item.shape.start = mire.pos;

        let mut radius = mire.size / 3;

        if mire.shape != 0 {
            // shape X
            radius = mire.size / 2;
        }

        // Draw the circle
        temp_item.shape.end = Vector2I::new(temp_item.shape.start.x + radius, temp_item.shape.start.y);
        self.plot_shape(&temp_item, None);

        temp_item.shape.shape = ShapeT::Segment;

        let radius = mire.size / 2;
        let (dx1, dy1, dx2, dy2) = if mire.shape != 0 {
            // Shape X
            (radius, radius, radius, -radius)
        } else {
            (radius, 0, 0, radius)
        };

        let mire_pos = mire.pos;

        // Draw the X or + shape:
        temp_item.shape.start = Vector2I::new(mire_pos.x - dx1, mire_pos.y - dy1);
        temp_item.shape.end = Vector2I::new(mire_pos.x + dx1, mire_pos.y + dy1);
        self.plot_shape(&temp_item, None);

        temp_item.shape.start = Vector2I::new(mire_pos.x - dx2, mire_pos.y - dy2);
        temp_item.shape.end = Vector2I::new(mire_pos.x + dx2, mire_pos.y + dy2);
        self.plot_shape(&temp_item, None);
    }

    /// `BRDITEMS_PLOTTER::PlotFootprintGraphicItems`
    /// (`plot_brditems_plotter.cpp:655`).
    pub fn plot_footprint_graphic_items(&mut self, footprint: &Footprint) {
        let dnp = footprint.is_dnp();

        for item in &footprint.drawings {
            let item_layer = footprint_graphic_layer(item);

            if footprint.private_layers.test(item_layer) {
                continue;
            }

            if dnp && self.hide_dnp_items(item_layer) {
                continue;
            }

            if !(self.layer_mask & footprint_graphic_layer_set(item)).is_empty() {
                match item {
                    FootprintGraphicItem::Shape(shape) => {
                        self.plot_shape(shape, Some(footprint));
                    }
                    FootprintGraphicItem::Textbox(textbox) => {
                        self.plotter.set_text_mode(PlotTextMode::Stroke);
                        self.plot_textbox(textbox, Some(footprint));
                        self.plotter.set_text_mode(plot_text_mode(self.opts.text_mode));
                    }
                    FootprintGraphicItem::Table(table) => {
                        self.plotter.set_text_mode(PlotTextMode::Stroke);
                        self.plot_table(table, Some(footprint));
                        self.plotter.set_text_mode(plot_text_mode(self.opts.text_mode));
                    }
                    FootprintGraphicItem::DimAligned(d) => {
                        self.plot_dimension(&d.dim, &dim_aligned_shapes(d));
                    }
                    FootprintGraphicItem::DimOrthogonal(d) => {
                        self.plot_dimension(&d.aligned.dim, &dim_orthogonal_shapes(d));
                    }
                    FootprintGraphicItem::DimRadial(d) => {
                        self.plot_dimension(&d.dim, &dim_radial_shapes(d));
                    }
                    FootprintGraphicItem::DimLeader(d) => {
                        self.plot_dimension(&d.dim, &dim_leader_shapes(d));
                    }
                    FootprintGraphicItem::DimCenter(d) => {
                        self.plot_dimension(&d.dim, &dim_center_shapes(d));
                    }
                    // PCB_TEXT_T: plotted in PlotFootprintTextItems().
                    // PCB_REFERENCE_IMAGE_T: not plotted at all.
                    _ => {}
                }
            }
        }
    }

    /// `BRDITEMS_PLOTTER::PlotText` (`plot_brditems_plotter.cpp:742`).
    pub fn plot_text(
        &mut self,
        item: &TextItemRef<'_>,
        layer: PcbLayerId,
        is_knockout: bool,
        strikeout: bool,
    ) {
        let max_error = self.board.design_settings.max_error;
        let shown_text = item.shown.clone();

        if shown_text.is_empty() {
            return;
        }

        if !self.layer_mask.test(layer) {
            return;
        }

        let mut gbr_metadata = GbrMetadata::new();

        if layer.is_copper() {
            gbr_metadata.set_aperture_attrib(GbrApertureAttrib::NonConductor);
        }

        let color = self.get_color(layer as i32);
        self.plotter.set_color(color);

        let pos = item.eda.pos;

        let mut attrs = item.eda.attrs.clone();
        attrs.stroke_width = item.eda.get_effective_text_pen_width(0);
        attrs.angle = item.draw_rotation;
        attrs.multiline = false;

        self.plotter.set_current_line_width(attrs.stroke_width, None);

        if is_knockout {
            let Some(source) = item.poly_source else {
                // NOTE(kicad parity): knockout textboxes are not supported
                // (no TransformTextToPolySet port for PCB_TEXTBOX).
                return;
            };

            let mut text_copy = source.clone();
            text_copy.text.text = shown_text.clone();
            text_copy.item.is_knockout = true;

            let mut final_poly = ShapePolySet::new();
            text_transform_text_to_polyset(&text_copy, 0, max_error, ErrorLoc::Inside, &mut final_poly);
            final_poly.fracture(true);

            let pd = self.plot_data(&gbr_metadata);

            for ii in 0..final_poly.outline_count() {
                let outline = final_poly.outline(ii).clone();
                self.plotter
                    .plot_poly_chain(&outline, FillType::FilledShape, 0, pd.as_ref());
            }
        } else if attrs.multiline || shown_text.contains('\n') {
            // NOTE: the C++ checks aText->IsMultilineAllowed(); attrs were
            // forced to single-line above, so test the source attribute.
            let multiline_allowed = item.eda.attrs.multiline;

            if multiline_allowed {
                let strings_list = kicad_font::font::wx_string_split(&shown_text, '\n');
                let positions = eda_text_line_positions(item, strings_list.len() as i32);

                let pd = self.plot_data(&gbr_metadata);

                for (ii, txt) in strings_list.iter().enumerate() {
                    self.plotter.plot_text(
                        positions[ii],
                        color,
                        txt,
                        &attrs,
                        None,
                        FontMetrics::default_metrics(),
                        pd.as_ref(),
                    );
                }

                if strikeout && strings_list.len() == 1 {
                    self.strikeout_text(item, &attrs, &gbr_metadata);
                }
            } else {
                let pd = self.plot_data(&gbr_metadata);
                self.plotter.plot_text(
                    pos,
                    color,
                    &shown_text,
                    &attrs,
                    None,
                    FontMetrics::default_metrics(),
                    pd.as_ref(),
                );

                if strikeout {
                    self.strikeout_text(item, &attrs, &gbr_metadata);
                }
            }
        } else if item.eda.attrs.multiline {
            // Single-line content in a multiline-allowed text: same as the
            // multiline branch with one line.
            let positions = eda_text_line_positions(item, 1);
            let pd = self.plot_data(&gbr_metadata);

            self.plotter.plot_text(
                positions[0],
                color,
                &shown_text,
                &attrs,
                None,
                FontMetrics::default_metrics(),
                pd.as_ref(),
            );

            if strikeout {
                self.strikeout_text(item, &attrs, &gbr_metadata);
            }
        } else {
            let pd = self.plot_data(&gbr_metadata);
            self.plotter.plot_text(
                pos,
                color,
                &shown_text,
                &attrs,
                None,
                FontMetrics::default_metrics(),
                pd.as_ref(),
            );

            if strikeout {
                self.strikeout_text(item, &attrs, &gbr_metadata);
            }
        }
    }

    /// The `strikeoutText` lambda in `BRDITEMS_PLOTTER::PlotText`.
    fn strikeout_text(&mut self, item: &TextItemRef<'_>, attrs: &TextAttributes, gbr: &GbrMetadata) {
        let Some(source) = item.poly_source else { return };

        let mut text_copy = source.clone();
        text_copy.text.text = item.shown.clone();
        // ARC_LOW_DEF = 0.02 mm
        let arc_low_def = mm_to_iu(0.02);

        let mut text_poly = ShapePolySet::new();
        text_transform_text_to_polyset(&text_copy, 0, arc_low_def, ErrorLoc::Inside, &mut text_poly);
        text_poly.rotate(-item.draw_rotation, item.draw_pos);

        let rect = text_poly.bbox(0);
        let mut start = Vector2I::new(
            rect.get_left() - attrs.stroke_width,
            (rect.get_top() + rect.get_bottom()) / 2,
        );
        let mut end = Vector2I::new(
            rect.get_right() + attrs.stroke_width,
            (rect.get_top() + rect.get_bottom()) / 2,
        );

        rotate_point_about(&mut start, item.draw_pos, item.draw_rotation);
        rotate_point_about(&mut end, item.draw_pos, item.draw_rotation);

        let pd = self.plot_data(gbr);
        self.plotter.thick_segment(start, end, attrs.stroke_width, pd.as_ref());
    }

    /// `BRDITEMS_PLOTTER::PlotZone` (`plot_brditems_plotter.cpp:855`).
    pub fn plot_zone(
        &mut self,
        zone_is_on_copper: bool,
        zone_netname: &str,
        layer: PcbLayerId,
        polys_list: &ShapePolySet,
    ) {
        if polys_list.is_empty() {
            return;
        }

        let mut gbr_metadata = GbrMetadata::new();

        if zone_is_on_copper {
            gbr_metadata.set_net_name(zone_netname);
            gbr_metadata.set_copper(true);

            if zone_netname.is_empty() {
                gbr_metadata.set_aperture_attrib(GbrApertureAttrib::NonConductor);
            } else {
                gbr_metadata.set_aperture_attrib(GbrApertureAttrib::Conductor);
                gbr_metadata.set_net_attrib_type(GBR_NETINFO_NET);
            }
        }

        let color = self.get_color(layer as i32);
        self.plotter.set_color(color);

        self.plotter.start_block(None); // Clean current object attributes

        for idx in 0..polys_list.outline_count() {
            let outline = polys_list.outline(idx).clone();

            // Plot the current filled area (as region for Gerber plotter)
            if self.plotter_type_const() == PlotFormat::Gerber {
                if let Some(gerber) = self.plotter.gerber_mut() {
                    gerber.plot_gerber_region_chain(&outline, Some(&gbr_metadata));
                }
            } else if self.plotter_type_const() == PlotFormat::Dxf {
                if dxf_mode(&self.opts) == DxfOutlineMode::Filled {
                    let pd = self.plot_data(&gbr_metadata);
                    self.plotter
                        .plot_poly_chain(&outline, FillType::FilledShape, 0, pd.as_ref());
                }
            } else {
                let pd = self.plot_data(&gbr_metadata);
                self.plotter
                    .plot_poly_chain(&outline, FillType::FilledShape, 0, pd.as_ref());
            }
        }

        self.plotter.end_block(None); // Clear object attributes
    }

    /// `BRDITEMS_PLOTTER::PlotShape` (`plot_brditems_plotter.cpp:913`).
    pub fn plot_shape(&mut self, shape: &PcbShape, parent_fp: Option<&Footprint>) {
        if (self.layer_mask & pcb_shape_layer_set(shape)).is_empty() {
            return;
        }

        let es = &shape.shape;
        let mut thickness = es.stroke.width;
        let mut margin = thickness; // unclamped thickness (can be negative)
        let line_style = es.stroke.line_style;
        let on_solder_mask_layer =
            !(Lset::from_layers(&[PcbLayerId::FMask, PcbLayerId::BMask]) & self.layer_mask)
                .is_empty();
        let on_copper_layer = !(Lset::all_cu() & self.layer_mask).is_empty();
        let mut is_solid_fill = es.fill == FillT::FilledShape || es.fill == FillT::FilledWithBgBodycolor;
        let mut is_hatched_fill = matches!(
            es.fill,
            FillT::Hatch | FillT::ReverseHatch | FillT::CrossHatch
        );

        if on_solder_mask_layer
            && shape.has_solder_mask
            && shape.item.layer.is_external_copper()
        {
            margin += 2 * pcb_shape_solder_mask_expansion(self.board, shape);
            thickness = margin.max(0);

            if is_hatched_fill {
                is_solid_fill = true;
                is_hatched_fill = false;
            }
        }

        let color = self.get_color(shape.item.layer as i32);
        self.plotter.set_color(color);

        let mut gbr_metadata = GbrMetadata::new();
        let parent_dnp = parent_fp.map(|f| f.is_dnp()).unwrap_or(false);

        if let Some(fp) = parent_fp {
            gbr_metadata.set_cmp_reference(fp.reference());
            gbr_metadata.set_net_attrib_type(GBR_NETINFO_CMP);
        }

        if parent_fp.is_some() && parent_dnp && self.opts.sketch_dnp_fps_on_fab_layers
            && (shape.item.layer == PcbLayerId::FFab || shape.item.layer == PcbLayerId::BFab)
        {
            thickness = self.sketch_pad_line_width();
            is_solid_fill = false;
            is_hatched_fill = false;
        }

        if shape.item.layer == PcbLayerId::EdgeCuts {
            gbr_metadata.set_aperture_attrib(GbrApertureAttrib::EdgeCut);
        } else if on_copper_layer {
            if parent_fp.is_some() {
                gbr_metadata.set_aperture_attrib(GbrApertureAttrib::EtchedCmp);
                gbr_metadata.set_copper(true);
            } else if shape.connected.net_code > 0 {
                gbr_metadata.set_copper(true);
                gbr_metadata.set_aperture_attrib(GbrApertureAttrib::Conductor);
                gbr_metadata.set_net_attrib_type(GBR_NETINFO_NET);
                gbr_metadata.set_net_name(&self.netname(shape.connected.net_code));
            } else {
                gbr_metadata.set_aperture_attrib(GbrApertureAttrib::NonConductor);
            }
        }

        let max_error = self.board.design_settings.max_error;

        if matches!(line_style, PcbLineStyle::Default | PcbLineStyle::Solid) {
            match es.shape {
                ShapeT::Segment => {
                    let pd = self.plot_data(&gbr_metadata);
                    self.plotter.thick_segment(es.start, es.end, thickness, pd.as_ref());
                }
                ShapeT::Circle => {
                    if is_solid_fill {
                        let mut diameter = es.get_radius() * 2 + thickness;

                        if margin < 0 {
                            diameter += margin;
                            diameter = diameter.max(0);
                        }

                        let pd = self.plot_data(&gbr_metadata);
                        self.plotter.filled_circle(es.start, diameter, pd.as_ref());
                    } else {
                        let pd = self.plot_data(&gbr_metadata);
                        self.plotter
                            .thick_circle(es.start, es.get_radius() * 2, thickness, pd.as_ref());
                    }
                }
                ShapeT::Arc => {
                    // when startAngle == endAngle ThickArc() can't tell a
                    // full circle from a null arc
                    if es.get_arc_angle().as_degrees().abs() == 360.0 {
                        let pd = self.plot_data(&gbr_metadata);
                        self.plotter.thick_circle(
                            es.get_center(),
                            es.get_radius() * 2,
                            thickness,
                            pd.as_ref(),
                        );
                    } else {
                        // PLOTTER::ThickArc( const EDA_SHAPE& ) overload.
                        let (start_angle, _end_angle) = es.calc_arc_angles();
                        let center = es.get_center();
                        let pd = self.plot_data(&gbr_metadata);
                        self.plotter.thick_arc(
                            Vector2D::new(center.x as f64, center.y as f64),
                            start_angle,
                            es.get_arc_angle(),
                            es.get_radius() as f64,
                            thickness,
                            pd.as_ref(),
                        );
                    }
                }
                ShapeT::Bezier => {
                    self.plotter
                        .bezier_curve(es.start, es.bezier_c1, es.bezier_c2, es.end, 0, thickness);
                }
                ShapeT::Poly => {
                    if is_poly_shape_valid(es) {
                        if self.plotter_type_const() == PlotFormat::Dxf
                            && dxf_mode(&self.opts) == DxfOutlineMode::Sketch
                        {
                            let pd = self.plot_data(&gbr_metadata);
                            self.plotter.thick_poly(&es.poly, thickness, pd.as_ref());
                        } else {
                            {
                                let pd = self.plot_data(&gbr_metadata);
                                self.plotter.set_current_line_width(thickness, pd.as_ref());
                            }

                            let orig_poly = transformed_poly(es, parent_fp);

                            // Stroke the unfractured outline (issue #24143).
                            if thickness > 0 {
                                for jj in 0..orig_poly.outline_count() {
                                    let chain = orig_poly.outline(jj).clone();
                                    let pd = self.plot_data(&gbr_metadata);
                                    self.plotter.plot_poly_chain(
                                        &chain,
                                        FillType::NoFill,
                                        thickness,
                                        pd.as_ref(),
                                    );
                                }
                            }

                            if is_solid_fill {
                                // Fracture before plotting the fill.
                                let mut tmp_poly = orig_poly.clone_drop_triangulation();
                                tmp_poly.fracture(true);

                                if margin < 0 {
                                    tmp_poly.inflate(
                                        margin / 2,
                                        CornerStrategy::RoundAllCorners,
                                        max_error,
                                        false,
                                    );
                                }

                                for jj in 0..tmp_poly.outline_count() {
                                    let mut poly = tmp_poly.outline(jj).clone();
                                    poly.set_closed(true);

                                    if self.plotter_type_const() == PlotFormat::Gerber {
                                        if let Some(gerber) = self.plotter.gerber_mut() {
                                            gerber.plot_poly_as_region(
                                                &poly,
                                                FillType::FilledShape,
                                                0,
                                                Some(&gbr_metadata),
                                            );
                                        }
                                    } else {
                                        let pd = self.plot_data(&gbr_metadata);
                                        self.plotter.plot_poly_chain(
                                            &poly,
                                            FillType::FilledShape,
                                            0,
                                            pd.as_ref(),
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
                ShapeT::Rectangle => {
                    let mut radius = es.corner_radius;

                    if radius == 0
                        && self.plotter_type_const() == PlotFormat::Dxf
                        && dxf_mode(&self.opts) == DxfOutlineMode::Sketch
                    {
                        let pts = rect_corners(es.start, es.end);
                        let pd = self.plot_data(&gbr_metadata);
                        self.plotter.thick_rect(pts[0], pts[2], thickness, pd.as_ref());
                    } else {
                        // NOTE(kicad parity): master builds a normalized
                        // BOX2I + SHAPE_RECT outline (vertex order always
                        // top-left, clockwise); kicad-cli 9.0.2 plots the
                        // raw GetRectCorners() order.  Use the raw corner
                        // order for byte parity with 9.0.2 when no rounding
                        // or shrinking applies (identical geometry).
                        let poly = if radius == 0 && margin >= 0 {
                            let pts = rect_corners(es.start, es.end);
                            let mut chain = kicad_math::shape_line_chain::ShapeLineChain::new();
                            for p in pts {
                                chain.append(p);
                            }
                            chain.set_closed(true);
                            ShapePolySet::from_outline(&chain)
                        } else {
                            let mut bx = Box2I::default();
                            bx.set_origin(es.start);
                            bx.set_size(
                                (es.end.x - es.start.x) as i64,
                                (es.end.y - es.start.y) as i64,
                            );
                            bx.normalize();

                            if margin < 0 {
                                bx.inflate(margin);
                                radius += margin;
                            }

                            let mut rect = ShapeRect::from_box(&bx);
                            rect.set_radius(radius);

                            let outline = rect.outline();
                            ShapePolySet::from_outline(&outline)
                        };

                        let fill_mode =
                            if is_solid_fill { FillType::FilledShape } else { FillType::NoFill };

                        if poly.outline_count() > 0 {
                            if self.plotter_type_const() == PlotFormat::Gerber {
                                let chain = poly.outline(0).clone();
                                if let Some(gerber) = self.plotter.gerber_mut() {
                                    gerber.plot_poly_as_region(
                                        &chain,
                                        fill_mode,
                                        thickness,
                                        Some(&gbr_metadata),
                                    );
                                }
                            } else {
                                let chain = poly.outline(0).clone();
                                let pd = self.plot_data(&gbr_metadata);
                                self.plotter
                                    .plot_poly_chain(&chain, fill_mode, thickness, pd.as_ref());
                            }
                        }
                    }
                }
                _ => {
                    // ELLIPSE / ELLIPSE_ARC: master-only shapes, not in the
                    // 9.0 file format — see COVERAGE.md.
                }
            }
        } else {
            // Dashed/dotted strokes: MakeEffectiveShapes + STROKE_PARAMS::Stroke.
            let shapes = make_effective_shapes(es);

            for s in &shapes {
                let style = line_style;
                let width = es.stroke.width;
                stroke_owned_shape(
                    s,
                    style,
                    width,
                    self.opts.dashed_line_dash_ratio,
                    self.opts.dashed_line_gap_ratio,
                    &mut |a, b| {
                        let pd = self.plot_data(&gbr_metadata);
                        self.plotter.thick_segment(a, b, thickness, pd.as_ref());
                    },
                );
            }
        }

        if is_hatched_fill {
            // NOTE(kicad parity): EDA_SHAPE::GetHatching() (hatched fills)
            // is not ported; hatched-fill shapes plot their outline only.
            // Hatch fills do not exist in 9.0-format boards.
        }
    }

    /// `BRDITEMS_PLOTTER::PlotTableBorders` (`plot_brditems_plotter.cpp:1239`).
    pub fn plot_table_borders(&mut self, table: &PcbTable, parent_fp: Option<&Footprint>) {
        if !self.layer_mask.test(table.item.layer) {
            return;
        }

        let mut gbr_metadata = GbrMetadata::new();

        if let Some(fp) = parent_fp {
            gbr_metadata.set_cmp_reference(fp.reference());
            gbr_metadata.set_net_attrib_type(GBR_NETINFO_CMP);
        }

        let strokes = table_border_strokes(table);

        for (pt_a, pt_b, line_width, line_style) in strokes {
            if matches!(line_style, PcbLineStyle::Default | PcbLineStyle::Solid) {
                let pd = self.plot_data(&gbr_metadata);
                self.plotter.thick_segment(pt_a, pt_b, line_width, pd.as_ref());
            } else {
                let seg = OwnedShape::Segment(kicad_math::shape_segment::ShapeSegment::new(
                    pt_a, pt_b, line_width,
                ));
                stroke_owned_shape(
                    &seg,
                    line_style,
                    line_width,
                    self.opts.dashed_line_dash_ratio,
                    self.opts.dashed_line_gap_ratio,
                    &mut |a, b| {
                        let pd = self.plot_data(&gbr_metadata);
                        self.plotter.thick_segment(a, b, line_width, pd.as_ref());
                    },
                );
            }
        }
    }

    /// `BRDITEMS_PLOTTER::plotOneDrillMark`
    /// (`plot_brditems_plotter.cpp:1276`).
    fn plot_one_drill_mark(
        &mut self,
        drill_shape: PadDrillShape,
        drill_pos: Vector2I,
        drill_size: Vector2I,
        pad_size: Vector2I,
        orientation: EdaAngle,
        small_drill: i32,
    ) {
        let mut drill_size = drill_size;

        // Small drill marks have no significance when applied to slots
        if small_drill != 0 && drill_shape == PadDrillShape::Circle {
            drill_size.x = small_drill.min(drill_size.x);
        }

        // Round holes only have x diameter, slots have both
        drill_size.x -= self.fine_width_adj();
        drill_size.x = drill_size.x.clamp(1, (pad_size.x - 1).max(1));

        if drill_shape == PadDrillShape::Oblong {
            drill_size.y -= self.fine_width_adj();
            drill_size.y = drill_size.y.clamp(1, (pad_size.y - 1).max(1));

            self.plotter.flash_pad_oval(drill_pos, drill_size, orientation, None);
        } else {
            self.plotter.flash_pad_circle(drill_pos, drill_size.x, None);
        }
    }

    /// `BRDITEMS_PLOTTER::PlotDrillMarks` (`plot_brditems_plotter.cpp:1304`).
    pub fn plot_drill_marks(&mut self) {
        let mut small_drill = 0;

        if self.opts.drill_marks == DrillMarks::SmallDrillShape {
            small_drill = mm_to_iu(SMALL_DRILL_MARK_SIZE_MM);
        }

        let dxf_sketch = self.plotter_type_const() == PlotFormat::Dxf
            && dxf_mode(&self.opts) == DxfOutlineMode::Sketch;

        if !dxf_sketch {
            self.plotter.set_color(COLOR4D_WHITE);
        }

        for track in &self.board.tracks {
            if let TrackItem::Via(via) = track {
                // Via are not always on all layers
                if (via_layer_set(self.board, via) & self.layer_mask).is_empty() {
                    continue;
                }

                self.plot_one_drill_mark(
                    PadDrillShape::Circle,
                    via.track.start,
                    Vector2I::new(via_drill_value(self.board, via), 0),
                    Vector2I::new(via.padstack.size(ALL_LAYERS).x, 0),
                    ANGLE_0,
                    small_drill,
                );
            }
        }

        for footprint in &self.board.footprints {
            for pad in &footprint.pads {
                if pad.padstack.drill.size.x == 0 {
                    continue;
                }

                if (pad.padstack.layer_set & self.layer_mask).is_empty() {
                    continue;
                }

                if !dxf_sketch {
                    // Drill mark is in black unless we can knock it out of
                    // something else
                    let mut color = COLOR4D_BLACK;

                    for layer in self.layer_mask.iter() {
                        if !pad.padstack.layer_set.test(layer) {
                            continue;
                        }

                        let pad_size = pad.padstack.size(layer);

                        if pad_size.x > pad.padstack.drill.size.x
                            || pad_size.y > pad.padstack.drill.size.y
                        {
                            color = COLOR4D_WHITE;
                            break;
                        }
                    }

                    self.plotter.set_color(color);
                }

                self.plot_one_drill_mark(
                    pad.padstack.drill.shape,
                    pad.pos,
                    pad.padstack.drill.size,
                    pad.padstack.size(ALL_LAYERS),
                    pad.padstack.orientation,
                    small_drill,
                );
            }
        }

        if !dxf_sketch {
            self.plotter.set_color(COLOR4D_BLACK);
        }
    }
}

/// `PCB_SHAPE::GetLayerSet` (`pcb_shape.cpp`).
pub fn pcb_shape_layer_set(shape: &PcbShape) -> Lset {
    let mut layermask = Lset::from_layers(&[shape.item.layer]);

    if shape.has_solder_mask {
        if layermask.test(PcbLayerId::FCu) {
            layermask.set(PcbLayerId::FMask);
        }

        if layermask.test(PcbLayerId::BCu) {
            layermask.set(PcbLayerId::BMask);
        }
    }

    layermask
}

/// `PCB_SHAPE::GetSolderMaskExpansion` (`pcb_shape.cpp`); the DRC-rule
/// branch is not ported.
pub fn pcb_shape_solder_mask_expansion(board: &Board, shape: &PcbShape) -> i32 {
    let mut margin = shape
        .solder_mask_margin
        .unwrap_or(board.design_settings.solder_mask_expansion);

    let is_solid_fill = shape.shape.fill == FillT::FilledShape
        || shape.shape.fill == FillT::FilledWithBgBodycolor;

    // Ensure the resulting mask opening has a non-negative size
    if margin < 0 && !is_solid_fill {
        margin = margin.max(-shape.shape.stroke.width / 2);
    }

    margin
}

/// `EDA_SHAPE::IsPolyShapeValid`.
fn is_poly_shape_valid(es: &kicad_eda::eda_shape::EdaShape) -> bool {
    es.poly.outline_count() > 0 && es.poly.outline(0).point_count() > 2
}

/// Footprint shapes store their polygon in absolute board coordinates in
/// the kicad-pcb model (the parser rotates/moves them), like the C++ after
/// `SetDrawCoord`; this hook exists in case that changes.
fn transformed_poly(es: &kicad_eda::eda_shape::EdaShape, _fp: Option<&Footprint>) -> ShapePolySet {
    es.poly.clone()
}

/// `EDA_SHAPE::GetRectCorners`.
fn rect_corners(start: Vector2I, end: Vector2I) -> [Vector2I; 4] {
    [
        start,
        Vector2I::new(end.x, start.y),
        end,
        Vector2I::new(start.x, end.y),
    ]
}

/// `PAD::GetBoundingBox` approximation: union of the effective-shape boxes
/// (used only for pad-number sizing in sketch mode).
fn pad_bounding_box(pad: &Pad) -> Box2I {
    let mut poly = ShapePolySet::new();
    pad_transform_shape_to_polygon(pad, ALL_LAYERS, &mut poly, 0, mm_to_iu(0.005), ErrorLoc::Inside);
    poly.bbox(0)
}

/// `EDA_TEXT::GetLinePositions` (`common/eda_text.cpp`).
fn eda_text_line_positions(item: &TextItemRef<'_>, line_count: i32) -> Vec<Vector2I> {
    let mut pos = item.draw_pos;
    let metrics = FontMetrics::default_metrics();

    let font = kicad_plot::plotter::default_stroke_font();
    let interline = kiround(kicad_font::Font::get_interline(
        font,
        item.eda.attrs.size.y as f64,
        metrics,
    ));
    let mut offset = Vector2I::new(0, interline);

    if line_count > 1 {
        match item.eda.attrs.valign {
            GrTextVAlign::Top => {}
            GrTextVAlign::Center => pos.y -= (line_count - 1) * offset.y / 2,
            GrTextVAlign::Bottom => pos.y -= (line_count - 1) * offset.y,
            GrTextVAlign::Indeterminate => {}
        }
    }

    rotate_point_about(&mut pos, item.draw_pos, item.draw_rotation);
    rotate_point(&mut offset, item.draw_rotation);

    let mut positions = Vec::with_capacity(line_count as usize);

    for _ in 0..line_count {
        positions.push(pos);
        pos += offset;
    }

    positions
}

/// `PCB_TABLE::DrawBorders` callback data: (start, end, width, style).
/// Port of `pcb_table.cpp PCB_TABLE::DrawBorders`.
// NOTE: pub for kicad-pcb-painter (PCB_PAINTER::draw( PCB_TABLE* ) walks
// the same border strokes); additive visibility change only.
pub fn table_border_strokes(
    table: &PcbTable,
) -> Vec<(Vector2I, Vector2I, i32, PcbLineStyle)> {
    // NOTE(kicad parity): a faithful DrawBorders needs the table row/column
    // geometry; the kicad-pcb model stores cells with their textbox shapes.
    // We derive the borders from the cell rectangles: external border from
    // the table bounding box, separators from cell edges.
    let mut out = Vec::new();

    let border_width = table.border_stroke.width;
    let border_style = table.border_stroke.line_style;
    let sep_width = table.separators_stroke.width;
    let sep_style = table.separators_stroke.line_style;

    let mut bbox: Option<Box2I> = None;

    for cell in &table.cells {
        let mut b = Box2I::default();
        b.set_origin(cell.textbox.shape.shape.start);
        b.set_end(cell.textbox.shape.shape.end);
        b.normalize();
        bbox = Some(match bbox {
            None => b,
            Some(mut acc) => {
                acc.merge(&b);
                acc
            }
        });
    }

    let Some(bbox) = bbox else { return out };

    if table.stroke_rows {
        for cell in &table.cells {
            let mut b = Box2I::default();
            b.set_origin(cell.textbox.shape.shape.start);
            b.set_end(cell.textbox.shape.shape.end);
            b.normalize();

            if b.get_bottom() < bbox.get_bottom() {
                out.push((
                    Vector2I::new(b.get_left(), b.get_bottom()),
                    Vector2I::new(b.get_right(), b.get_bottom()),
                    sep_width,
                    sep_style,
                ));
            }
        }
    }

    if table.stroke_columns {
        for cell in &table.cells {
            let mut b = Box2I::default();
            b.set_origin(cell.textbox.shape.shape.start);
            b.set_end(cell.textbox.shape.shape.end);
            b.normalize();

            if b.get_right() < bbox.get_right() {
                out.push((
                    Vector2I::new(b.get_right(), b.get_top()),
                    Vector2I::new(b.get_right(), b.get_bottom()),
                    sep_width,
                    sep_style,
                ));
            }
        }
    }

    if table.stroke_external {
        let tl = Vector2I::new(bbox.get_left(), bbox.get_top());
        let tr = Vector2I::new(bbox.get_right(), bbox.get_top());
        let bl = Vector2I::new(bbox.get_left(), bbox.get_bottom());
        let br = Vector2I::new(bbox.get_right(), bbox.get_bottom());
        out.push((tl, tr, border_width, border_style));
        out.push((tr, br, border_width, border_style));
        out.push((br, bl, border_width, border_style));
        out.push((bl, tl, border_width, border_style));
    }

    out
}

/// `PCB_SHAPE::MakeEffectiveShapes( true )` subset for stroke dashing.
fn make_effective_shapes(es: &kicad_eda::eda_shape::EdaShape) -> Vec<OwnedShape> {
    let mut out = Vec::new();

    match es.shape {
        ShapeT::Segment => out.push(OwnedShape::Segment(
            kicad_math::shape_segment::ShapeSegment::new(es.start, es.end, es.stroke.width.max(0)),
        )),
        ShapeT::Rectangle => {
            let pts = rect_corners(es.start, es.end);
            for i in 0..4 {
                out.push(OwnedShape::Segment(kicad_math::shape_segment::ShapeSegment::new(
                    pts[i],
                    pts[(i + 1) % 4],
                    es.stroke.width.max(0),
                )));
            }
        }
        ShapeT::Circle => {
            // A dashed circle: stroke as a 360° arc.
            let center = es.get_center();
            let r = es.get_radius();
            let start = Vector2I::new(center.x + r, center.y);
            let mid = Vector2I::new(center.x - r, center.y);
            out.push(OwnedShape::Arc(ShapeArc::from_three_points(
                start,
                mid,
                start,
                es.stroke.width.max(0),
            )));
        }
        ShapeT::Arc => {
            out.push(OwnedShape::Arc(ShapeArc::from_three_points(
                es.start,
                es.get_arc_mid(),
                es.end,
                es.stroke.width.max(0),
            )));
        }
        ShapeT::Poly if es.poly.outline_count() > 0 => {
            let chain = es.poly.outline(0);
            let n = chain.segment_count();
            for i in 0..n {
                let seg = chain.csegment(i);
                out.push(OwnedShape::Segment(kicad_math::shape_segment::ShapeSegment::new(
                    seg.a,
                    seg.b,
                    es.stroke.width.max(0),
                )));
            }
        }
        _ => {}
    }

    out
}

/// `STROKE_PARAMS::Stroke` (`common/stroke_params.cpp`) for segments and
/// arcs (the only shapes `MakeEffectiveShapes` produces here).
pub fn stroke_owned_shape(
    shape: &OwnedShape,
    line_style: PcbLineStyle,
    width: i32,
    dash_ratio: f64,
    gap_ratio: f64,
    stroker: &mut dyn FnMut(Vector2I, Vector2I),
) {
    // RENDER_SETTINGS::GetDashLength / GetDotLength / GetGapLength with the
    // active correction = 1.0 branch (`common/render_settings.cpp`).
    let dash_len = (dash_ratio - 1.0).max(1.0) * width as f64;
    // (1.0 - correction) with the active correction = 1.0 branch
    #[allow(clippy::eq_op)]
    let dot_len = (1.0 - 1.0_f64).max(0.2) * width as f64;
    let gap_len = (gap_ratio + 1.0).max(1.0) * width as f64;

    let mut strokes = [width as f64; 6];
    let wrap_around;

    match line_style {
        PcbLineStyle::Dash => {
            strokes[0] = dash_len;
            strokes[1] = gap_len;
            wrap_around = 2;
        }
        PcbLineStyle::Dot => {
            strokes[0] = dot_len;
            strokes[1] = gap_len;
            wrap_around = 2;
        }
        PcbLineStyle::DashDot => {
            strokes[0] = dash_len;
            strokes[1] = gap_len;
            strokes[2] = dot_len;
            strokes[3] = gap_len;
            wrap_around = 4;
        }
        PcbLineStyle::DashDotDot => {
            strokes[0] = dash_len;
            strokes[1] = gap_len;
            strokes[2] = dot_len;
            strokes[3] = gap_len;
            strokes[4] = dot_len;
            strokes[5] = gap_len;
            wrap_around = 6;
        }
        _ => return,
    }

    match shape {
        OwnedShape::Segment(line) => {
            let seg: Seg = *line.get_seg();
            let mut start = Vector2D::new(seg.a.x as f64, seg.a.y as f64);
            let end = Vector2D::new(seg.b.x as f64, seg.b.y as f64);

            let mut clip = Box2I::default();
            clip.set_origin(seg.a);
            clip.set_size(
                kiround(end.x - start.x) as i64,
                kiround(end.y - start.y) as i64,
            );
            clip.normalize();

            let theta = (end.y - start.y).atan2(end.x - start.x);

            for i in 0..10000usize {
                let next = Vector2D::new(
                    start.x + strokes[i % wrap_around] * theta.cos(),
                    start.y + strokes[i % wrap_around] * theta.sin(),
                );

                let a = Vector2I::new(kiround(start.x), kiround(start.y));
                let b = Vector2I::new(kiround(next.x), kiround(next.y));

                // ClipLine clips a/b in place; the clipped points are drawn.
                let (mut ax, mut ay, mut bx, mut by) = (a.x, a.y, b.x, b.y);

                if clip_line(&clip, &mut ax, &mut ay, &mut bx, &mut by) {
                    break;
                } else if i % 2 == 0 {
                    stroker(Vector2I::new(ax, ay), Vector2I::new(bx, by));
                }

                start = next;
            }
        }
        OwnedShape::Arc(arc) => {
            let r = arc.get_radius();
            let circumference = 2.0 * std::f64::consts::PI * r;
            let center = arc.get_center();
            let start_radial = Vector2D::new(
                (arc.get_p0().x - center.x) as f64,
                (arc.get_p0().y - center.y) as f64,
            );
            let mut start_angle = EdaAngle::from_vector2d(start_radial);
            let end_radial = Vector2D::new(
                (arc.get_p1().x - center.x) as f64,
                (arc.get_p1().y - center.y) as f64,
            );
            let mut arc_end_angle = EdaAngle::from_vector2d(end_radial);

            if arc_end_angle == start_angle {
                arc_end_angle = start_angle + ANGLE_360; // ring, not null
            }

            if start_angle > arc_end_angle {
                if arc_end_angle < ANGLE_0 {
                    arc_end_angle = arc_end_angle.normalize();
                } else {
                    start_angle = start_angle.normalize() - ANGLE_360;
                }
            }

            let angle_increment = EdaAngle::from_degrees(0.5);

            let mut i = 0usize;
            while i < 10000 && start_angle < arc_end_angle {
                let theta = ANGLE_360 * (strokes[i % wrap_around] / circumference);
                let mut end_angle = start_angle + theta;

                if end_angle > arc_end_angle {
                    end_angle = arc_end_angle;
                }

                if i.is_multiple_of(2) {
                    if ((line_style == PcbLineStyle::DashDot
                        || line_style == PcbLineStyle::DashDotDot)
                        && i.is_multiple_of(wrap_around))
                        || line_style == PcbLineStyle::Dash
                    {
                        let mut current_angle = start_angle;

                        while current_angle < end_angle {
                            let mut next_angle = current_angle + angle_increment;

                            if next_angle > end_angle {
                                next_angle = end_angle;
                            }

                            let a = Vector2I::new(
                                center.x + kiround(r * current_angle.cos()),
                                center.y + kiround(r * current_angle.sin()),
                            );
                            let b = Vector2I::new(
                                center.x + kiround(r * next_angle.cos()),
                                center.y + kiround(r * next_angle.sin()),
                            );

                            stroker(a, b);
                            current_angle += angle_increment;
                        }
                    } else {
                        let a = Vector2I::new(
                            center.x + kiround(r * start_angle.cos()),
                            center.y + kiround(r * start_angle.sin()),
                        );
                        let b = Vector2I::new(
                            center.x + kiround(r * end_angle.cos()),
                            center.y + kiround(r * end_angle.sin()),
                        );

                        stroker(a, b);
                    }
                }

                start_angle = end_angle;
                i += 1;
            }
        }
        _ => {}
    }
}

/// `BOARD_ITEM::GetLayer` for footprint graphic items.
pub fn footprint_graphic_layer(item: &FootprintGraphicItem) -> PcbLayerId {
    match item {
        FootprintGraphicItem::Shape(s) => s.item.layer,
        FootprintGraphicItem::Text(t) => t.item.layer,
        FootprintGraphicItem::Textbox(tb) => tb.shape.item.layer,
        FootprintGraphicItem::Table(t) => t.item.layer,
        FootprintGraphicItem::DimAligned(d) => d.dim.text.item.layer,
        FootprintGraphicItem::DimOrthogonal(d) => d.aligned.dim.text.item.layer,
        FootprintGraphicItem::DimRadial(d) => d.dim.text.item.layer,
        FootprintGraphicItem::DimLeader(d) => d.dim.text.item.layer,
        FootprintGraphicItem::DimCenter(d) => d.dim.text.item.layer,
        FootprintGraphicItem::ReferenceImage(r) => r.item.layer,
        FootprintGraphicItem::Barcode(b) => b.item.layer,
        FootprintGraphicItem::Point(p) => p.item.layer,
    }
}

/// `BOARD_ITEM::GetLayerSet` for footprint graphic items (PCB_SHAPE has the
/// solder-mask expansion layers).
pub fn footprint_graphic_layer_set(item: &FootprintGraphicItem) -> Lset {
    match item {
        FootprintGraphicItem::Shape(s) => pcb_shape_layer_set(s),
        other => Lset::from_layers(&[footprint_graphic_layer(other)]),
    }
}

/// `PCB_ARC` accessors used by `PlotStandardLayer` (`pcb_track.cpp`).
pub mod arc_geom {
    use super::*;
    use kicad_pcb::pcb_track::PcbArc;

    /// `PCB_ARC::GetCenter` — `CalcArcCenter( VECTOR2D )`.
    pub fn center(arc: &PcbArc) -> Vector2D {
        calc_arc_center_d(
            Vector2D::new(arc.track.start.x as f64, arc.track.start.y as f64),
            Vector2D::new(arc.mid.x as f64, arc.mid.y as f64),
            Vector2D::new(arc.track.end.x as f64, arc.track.end.y as f64),
        )
    }

    /// `PCB_ARC::GetRadius`.
    pub fn radius(arc: &PcbArc) -> f64 {
        let c = center(arc);
        let d = (c - Vector2D::new(arc.track.start.x as f64, arc.track.start.y as f64))
            .euclidean_norm();
        d.min(i32::MAX as f64 / 2.0)
    }

    /// `PCB_ARC::GetArcAngleStart`.
    pub fn arc_angle_start(arc: &PcbArc) -> EdaAngle {
        let c = center(arc);
        let v = Vector2D::new(arc.track.start.x as f64 - c.x, arc.track.start.y as f64 - c.y);
        EdaAngle::from_vector2d(v).normalize()
    }

    /// `PCB_ARC::GetAngle`.
    pub fn angle(arc: &PcbArc) -> EdaAngle {
        let c = center(arc);
        let to = |p: Vector2I| Vector2D::new(p.x as f64 - c.x, p.y as f64 - c.y);
        let angle1 = EdaAngle::from_vector2d(to(arc.mid)) - EdaAngle::from_vector2d(to(arc.track.start));
        let angle2 = EdaAngle::from_vector2d(to(arc.track.end)) - EdaAngle::from_vector2d(to(arc.mid));

        angle1.normalize180() + angle2.normalize180()
    }

    /// `PCB_ARC::IsDegenerated( aThreshold )`.
    pub fn is_degenerated(arc: &PcbArc, threshold: i32) -> bool {
        if radius(arc) >= i32::MAX as f64 / 2.0 {
            return true;
        }

        let mid_start = (arc.mid - arc.track.start).euclidean_norm();
        let mid_end = (arc.mid - arc.track.end).euclidean_norm();

        mid_start < threshold && mid_end < threshold
    }
}


/// `EDA_SHAPE::GetCornersInSequence( angle )` (`eda_shape.cpp:2026`),
/// cardinal-angle branch (non-cardinal text boxes use the poly fallback).
pub fn corners_in_sequence(es: &kicad_eda::eda_shape::EdaShape, angle: EdaAngle) -> [Vector2I; 4] {
    let angle = angle.normalize();

    let mut bbox = Box2I::default();
    bbox.set_origin(es.start);
    bbox.set_end(es.end);

    if es.shape == ShapeT::Poly && es.poly.outline_count() > 0 {
        bbox = es.poly.bbox(0);
    }

    // EDA_SHAPE::getBoundingBox inflates by the stroke half-width.
    bbox.inflate(es.stroke.width / 2);

    bbox.normalize();

    let tl = Vector2I::new(bbox.get_left(), bbox.get_top());
    let tr = Vector2I::new(bbox.get_right(), bbox.get_top());
    let br = Vector2I::new(bbox.get_right(), bbox.get_bottom());
    let bl = Vector2I::new(bbox.get_left(), bbox.get_bottom());

    let deg = angle.as_degrees();

    if deg == 90.0 {
        [bl, tl, tr, br]
    } else if deg == 180.0 {
        [br, bl, tl, tr]
    } else if deg == 270.0 {
        [tr, br, bl, tl]
    } else {
        [tl, tr, br, bl]
    }
}

/// `PCB_TEXTBOX::GetDrawPos( aIsFlipped )` (`pcb_textbox.cpp:313`).
pub fn textbox_draw_pos(tb: &PcbTextbox, is_flipped: bool) -> Vector2I {
    use kicad_font::GrTextHAlign;

    let draw_angle = tb.text.attrs.angle;
    let corners = corners_in_sequence(&tb.shape.shape, draw_angle);
    let mut horizontal = tb.text.attrs.halign;
    let vertical = tb.text.attrs.valign;

    let mid_top = (corners[0] + corners[1]) / 2.0;
    let mid_bottom = (corners[3] + corners[2]) / 2.0;
    let mid_left = (corners[0] + corners[3]) / 2.0;
    let mid_right = (corners[1] + corners[2]) / 2.0;
    let center = (corners[0] + corners[1] + corners[2] + corners[3]) / 4.0;

    if tb.text.attrs.mirrored != is_flipped {
        horizontal = match horizontal {
            GrTextHAlign::Left => GrTextHAlign::Right,
            GrTextHAlign::Right => GrTextHAlign::Left,
            other => other,
        };
    }

    use kicad_font::GrTextVAlign;

    let text_anchor = match (horizontal, vertical) {
        (GrTextHAlign::Left, GrTextVAlign::Top) => corners[0],
        (GrTextHAlign::Center, GrTextVAlign::Top) => mid_top,
        (GrTextHAlign::Right, GrTextVAlign::Top) => corners[1],
        (GrTextHAlign::Left, GrTextVAlign::Center) => mid_left,
        (GrTextHAlign::Center, GrTextVAlign::Center) => center,
        (GrTextHAlign::Right, GrTextVAlign::Center) => mid_right,
        (GrTextHAlign::Left, GrTextVAlign::Bottom) => corners[3],
        (GrTextHAlign::Center, GrTextVAlign::Bottom) => mid_bottom,
        (GrTextHAlign::Right, GrTextVAlign::Bottom) => corners[2],
        _ => center,
    };

    let mut offset = Vector2I::new(0, 0);

    match horizontal {
        GrTextHAlign::Left => offset.x = tb.margin_left,
        GrTextHAlign::Right => offset.x = -tb.margin_right,
        _ => {}
    }

    match vertical {
        GrTextVAlign::Top => offset.y = tb.margin_top,
        GrTextVAlign::Bottom => offset.y = -tb.margin_bottom,
        _ => {}
    }

    rotate_point(&mut offset, draw_angle);
    text_anchor + offset
}

/// `PCB_TEXTBOX::GetShownText` (`pcb_textbox.cpp`): variable resolution
/// plus `FONT::LinebreakText` wrapping to the column width.
pub fn textbox_shown_text(
    board: &Board,
    footprint: Option<&Footprint>,
    tb: &PcbTextbox,
) -> String {
    let mut text = shown_text(board, footprint, &tb.text.text);

    let draw_angle = tb.text.attrs.angle;
    let corners = corners_in_sequence(&tb.shape.shape, draw_angle);
    let mut col_width = (corners[1] - corners[0]).euclidean_norm();

    if tb.text.attrs.angle.is_horizontal() {
        col_width -= tb.margin_left + tb.margin_right;
    } else {
        col_width -= tb.margin_top + tb.margin_bottom;
    }

    let font = kicad_plot::plotter::default_stroke_font();
    kicad_font::Font::linebreak_text(
        font,
        &mut text,
        col_width,
        tb.text.attrs.size,
        tb.text.get_effective_text_pen_width(0),
        tb.text.attrs.bold,
        tb.text.attrs.italic,
    );

    text
}
