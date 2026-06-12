//! A concrete-plotter dispatch enum.
//!
//! The C++ plot code holds a `PLOTTER*` and `static_cast`s it to
//! `GERBER_PLOTTER*` / `PDF_PLOTTER*` for format-specific calls.  This port
//! wraps the five kicad-plot backends in an enum that implements the
//! [`Plotter`] trait by delegation (so concrete-type method overrides are
//! preserved) and exposes the format-specific entry points.

use kicad_font::{Font, FontMetrics, GrTextHAlign, GrTextVAlign, TextAttributes};
use kicad_math::{Box2I, EdaAngle, ShapeLineChain, ShapePolySet, Vector2D, Vector2I};
use kicad_plot::gbr_metadata::GbrMetadata;
use kicad_plot::types::{Color4D, FillType, LineStyle, PlotData, PlotFormat, PlotTextMode};
use kicad_plot::{
    DxfPlotter, GerberPlotter, PdfPlotter, PngPlotter, Plotter, PlotterState, PsPlotter,
    SvgPlotter,
};

/// One of the six plot backends.
#[allow(clippy::large_enum_variant)]
pub enum AnyPlotter {
    Gerber(GerberPlotter),
    Svg(SvgPlotter),
    Ps(PsPlotter),
    Pdf(PdfPlotter),
    Dxf(DxfPlotter),
    Png(PngPlotter),
}

macro_rules! delegate {
    ($self:ident, $p:ident => $e:expr) => {
        match $self {
            AnyPlotter::Gerber($p) => $e,
            AnyPlotter::Svg($p) => $e,
            AnyPlotter::Ps($p) => $e,
            AnyPlotter::Pdf($p) => $e,
            AnyPlotter::Dxf($p) => $e,
            AnyPlotter::Png($p) => $e,
        }
    };
}

impl AnyPlotter {
    /// The finalized output bytes (call after `end_plot`).
    pub fn output(&self) -> &[u8] {
        delegate!(self, p => p.output())
    }

    pub fn into_output(self) -> Vec<u8> {
        match self {
            AnyPlotter::Gerber(p) => p.into_output(),
            AnyPlotter::Svg(p) => p.into_output(),
            AnyPlotter::Ps(p) => p.into_output(),
            AnyPlotter::Pdf(p) => p.into_output(),
            AnyPlotter::Dxf(p) => p.into_output(),
            AnyPlotter::Png(p) => p.into_output(),
        }
    }

    pub fn gerber_mut(&mut self) -> Option<&mut GerberPlotter> {
        match self {
            AnyPlotter::Gerber(p) => Some(p),
            _ => None,
        }
    }

    pub fn pdf_mut(&mut self) -> Option<&mut PdfPlotter> {
        match self {
            AnyPlotter::Pdf(p) => Some(p),
            _ => None,
        }
    }

    /// `AddLineToHeader` (`plotter.h`): append to `m_headerExtraLines`.
    pub fn add_line_to_header(&mut self, line: String) {
        self.state_mut().header_extra_lines.push(line);
    }

    /// `ClearHeaderLinesList`.
    pub fn clear_header_lines_list(&mut self) {
        self.state_mut().header_extra_lines.clear();
    }
}

impl Plotter for AnyPlotter {
    fn state(&self) -> &PlotterState {
        delegate!(self, p => p.state())
    }

    fn state_mut(&mut self) -> &mut PlotterState {
        delegate!(self, p => p.state_mut())
    }

    fn plotter_type(&self) -> PlotFormat {
        delegate!(self, p => p.plotter_type())
    }

    fn start_plot(&mut self, page_number: &str) -> bool {
        delegate!(self, p => p.start_plot(page_number))
    }

    fn end_plot(&mut self) -> bool {
        delegate!(self, p => p.end_plot())
    }

    fn set_current_line_width(&mut self, width: i32, data: Option<&PlotData>) {
        delegate!(self, p => p.set_current_line_width(width, data))
    }

    fn set_color(&mut self, color: Color4D) {
        delegate!(self, p => p.set_color(color))
    }

    fn set_dash(&mut self, line_width: i32, line_style: LineStyle) {
        delegate!(self, p => p.set_dash(line_width, line_style))
    }

    fn set_viewport(&mut self, offset: Vector2I, ius_per_decimil: f64, scale: f64, mirror: bool) {
        delegate!(self, p => p.set_viewport(offset, ius_per_decimil, scale, mirror))
    }

    fn open_file(&mut self, full_filename: &str) -> bool {
        delegate!(self, p => p.open_file(full_filename))
    }

    fn rect(&mut self, p1: Vector2I, p2: Vector2I, fill: FillType, width: i32, corner_radius: i32) {
        delegate!(self, p => p.rect(p1, p2, fill, width, corner_radius))
    }

    fn circle(&mut self, pos: Vector2I, diametre: i32, fill: FillType, width: i32) {
        delegate!(self, p => p.circle(pos, diametre, fill, width))
    }

    fn arc_3pt(&mut self, start: Vector2D, mid: Vector2D, end: Vector2D, fill: FillType, width: i32) {
        delegate!(self, p => p.arc_3pt(start, mid, end, fill, width))
    }

    fn arc(
        &mut self,
        center: Vector2D,
        start_angle: EdaAngle,
        angle: EdaAngle,
        radius: f64,
        fill: FillType,
        width: i32,
    ) {
        delegate!(self, p => p.arc(center, start_angle, angle, radius, fill, width))
    }

    fn bezier_curve(
        &mut self,
        start: Vector2I,
        control1: Vector2I,
        control2: Vector2I,
        end: Vector2I,
        tolerance: i32,
        line_thickness: i32,
    ) {
        delegate!(self, p => p.bezier_curve(start, control1, control2, end, tolerance, line_thickness))
    }

    fn pen_to(&mut self, pos: Vector2I, plume: u8) {
        delegate!(self, p => p.pen_to(pos, plume))
    }

    fn plot_poly(&mut self, corner_list: &[Vector2I], fill: FillType, width: i32, data: Option<&PlotData>) {
        delegate!(self, p => p.plot_poly(corner_list, fill, width, data))
    }

    fn plot_poly_chain(
        &mut self,
        line_chain: &ShapeLineChain,
        fill: FillType,
        width: i32,
        data: Option<&PlotData>,
    ) {
        delegate!(self, p => p.plot_poly_chain(line_chain, fill, width, data))
    }

    fn thick_segment(&mut self, start: Vector2I, end: Vector2I, width: i32, data: Option<&PlotData>) {
        delegate!(self, p => p.thick_segment(start, end, width, data))
    }

    fn thick_arc(
        &mut self,
        centre: Vector2D,
        start_angle: EdaAngle,
        angle: EdaAngle,
        radius: f64,
        width: i32,
        data: Option<&PlotData>,
    ) {
        delegate!(self, p => p.thick_arc(centre, start_angle, angle, radius, width, data))
    }

    fn thick_rect(&mut self, p1: Vector2I, p2: Vector2I, width: i32, data: Option<&PlotData>) {
        delegate!(self, p => p.thick_rect(p1, p2, width, data))
    }

    fn thick_circle(&mut self, pos: Vector2I, diametre: i32, width: i32, data: Option<&PlotData>) {
        delegate!(self, p => p.thick_circle(pos, diametre, width, data))
    }

    fn filled_circle(&mut self, pos: Vector2I, diametre: i32, data: Option<&PlotData>) {
        delegate!(self, p => p.filled_circle(pos, diametre, data))
    }

    fn thick_poly(&mut self, poly: &ShapePolySet, width: i32, data: Option<&PlotData>) {
        delegate!(self, p => p.thick_poly(poly, width, data))
    }

    fn thick_oval(
        &mut self,
        pos: Vector2I,
        size: Vector2I,
        orient: EdaAngle,
        width: i32,
        data: Option<&PlotData>,
    ) {
        delegate!(self, p => p.thick_oval(pos, size, orient, width, data))
    }

    fn flash_pad_circle(&mut self, pad_pos: Vector2I, diameter: i32, data: Option<&PlotData>) {
        delegate!(self, p => p.flash_pad_circle(pad_pos, diameter, data))
    }

    fn flash_pad_oval(&mut self, pad_pos: Vector2I, size: Vector2I, pad_orient: EdaAngle, data: Option<&PlotData>) {
        delegate!(self, p => p.flash_pad_oval(pad_pos, size, pad_orient, data))
    }

    fn flash_pad_rect(&mut self, pad_pos: Vector2I, size: Vector2I, pad_orient: EdaAngle, data: Option<&PlotData>) {
        delegate!(self, p => p.flash_pad_rect(pad_pos, size, pad_orient, data))
    }

    fn flash_pad_round_rect(
        &mut self,
        pad_pos: Vector2I,
        size: Vector2I,
        corner_radius: i32,
        orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        delegate!(self, p => p.flash_pad_round_rect(pad_pos, size, corner_radius, orient, data))
    }

    fn flash_pad_custom(
        &mut self,
        pad_pos: Vector2I,
        size: Vector2I,
        pad_orient: EdaAngle,
        polygons: &ShapePolySet,
        data: Option<&PlotData>,
    ) {
        delegate!(self, p => p.flash_pad_custom(pad_pos, size, pad_orient, polygons, data))
    }

    fn flash_pad_trapez(
        &mut self,
        pad_pos: Vector2I,
        corners: &[Vector2I; 4],
        pad_orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        delegate!(self, p => p.flash_pad_trapez(pad_pos, corners, pad_orient, data))
    }

    fn flash_regular_polygon(
        &mut self,
        shape_pos: Vector2I,
        diameter: i32,
        corner_count: i32,
        orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        delegate!(self, p => p.flash_regular_polygon(shape_pos, diameter, corner_count, orient, data))
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        pos: Vector2I,
        color: Color4D,
        text: &str,
        orient: EdaAngle,
        size: Vector2I,
        h_justify: GrTextHAlign,
        v_justify: GrTextVAlign,
        pen_width: i32,
        italic: bool,
        bold: bool,
        multiline_allowed: bool,
        font: Option<&dyn Font>,
        font_metrics: &FontMetrics,
        data: Option<&PlotData>,
    ) {
        delegate!(self, p => p.text(
            pos, color, text, orient, size, h_justify, v_justify, pen_width, italic, bold,
            multiline_allowed, font, font_metrics, data
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn plot_text(
        &mut self,
        pos: Vector2I,
        color: Color4D,
        text: &str,
        attributes: &TextAttributes,
        font: Option<&dyn Font>,
        font_metrics: &FontMetrics,
        data: Option<&PlotData>,
    ) {
        delegate!(self, p => p.plot_text(pos, color, text, attributes, font, font_metrics, data))
    }

    fn as_plotter_mut(&mut self) -> &mut dyn Plotter {
        self
    }

    fn hyperlink_box(&mut self, bbox: &Box2I, destination_url: &str) {
        delegate!(self, p => p.hyperlink_box(bbox, destination_url))
    }

    fn hyperlink_menu(&mut self, bbox: &Box2I, dest_urls: &[String]) {
        delegate!(self, p => p.hyperlink_menu(bbox, dest_urls))
    }

    fn bookmark(&mut self, bbox: &Box2I, name: &str, group_name: &str) {
        delegate!(self, p => p.bookmark(bbox, name, group_name))
    }

    fn set_layer_polarity(&mut self, positive: bool) {
        delegate!(self, p => p.set_layer_polarity(positive))
    }

    fn set_text_mode(&mut self, mode: PlotTextMode) {
        delegate!(self, p => p.set_text_mode(mode))
    }

    fn set_gerber_coordinates_format(&mut self, resolution: i32, use_inches: bool) {
        delegate!(self, p => p.set_gerber_coordinates_format(resolution, use_inches))
    }

    fn set_svg_coordinates_format(&mut self, precision: u32) {
        delegate!(self, p => p.set_svg_coordinates_format(precision))
    }

    fn start_block(&mut self, data: Option<&PlotData>) {
        delegate!(self, p => p.start_block(data))
    }

    fn end_block(&mut self, data: Option<&PlotData>) {
        delegate!(self, p => p.end_block(data))
    }
}

/// The `void* aData` the C++ passes to plot primitives: `GBR_METADATA*` for
/// Gerber, the plot params (DXF outline mode) for DXF, null otherwise
/// (`plot_brditems_plotter.cpp:737` `getMetadata()` macro).
pub fn plot_data_for<'a>(
    plotter_type: PlotFormat,
    gbr_metadata: &'a GbrMetadata,
    dxf_mode: kicad_plot::types::DxfOutlineMode,
) -> Option<PlotData<'a>> {
    match plotter_type {
        PlotFormat::Gerber => Some(PlotData::Gerber(gbr_metadata)),
        PlotFormat::Dxf => Some(PlotData::Dxf(dxf_mode)),
        _ => None,
    }
}
