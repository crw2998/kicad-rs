//! `PS_PLOTTER` — port of `common/plotters/PS_plotter.cpp`.

use std::fmt::Write as _;

use kicad_core::kiround;
use kicad_font::font::Font;
use kicad_font::text_attributes::{GrTextHAlign, GrTextVAlign, TextAttributes};
use kicad_font::FontMetrics;
use kicad_math::{
    Box2I, EdaAngle, ShapeLineChain, ShapePolySet, ShapeRect, Vector2D, Vector2I, Vector2L, ANGLE_0,
};

use crate::format::{ctime_now, fmt_g, fmt_g_prec};
use crate::plotter::{base_plot_text, base_text, Plotter, PlotterState};
use crate::pslike;
use crate::types::{
    Color4D, FillType, LineStyle, PlotData, PlotFormat, PlotTextMode, DO_NOT_SET_LINE_WIDTH,
    USE_DEFAULT_LINE_WIDTH,
};

/// `PS_PLOTTER` (`plotters_pslike.h:144`).
pub struct PsPlotter {
    st: PlotterState,
    out: String,
    /// `plotScaleAdjX/Y`: fine user scale adjust.
    pub plot_scale_adj_x: f64,
    pub plot_scale_adj_y: f64,
    /// `m_textMode`.
    text_mode: PlotTextMode,
    finished: bool,
}

impl Default for PsPlotter {
    fn default() -> Self {
        Self::new()
    }
}

impl PsPlotter {
    pub fn new() -> Self {
        PsPlotter {
            st: PlotterState::default(),
            out: String::new(),
            plot_scale_adj_x: 1.0,
            plot_scale_adj_y: 1.0,
            // The phantom plot in postscript is an hack and reportedly
            // crashes Adobe's own postscript interpreter!
            text_mode: PlotTextMode::Stroke,
            finished: false,
        }
    }

    pub fn get_default_file_extension() -> &'static str {
        "ps"
    }

    /// `SetScaleAdjust`.
    pub fn set_scale_adjust(&mut self, scale_x: f64, scale_y: f64) {
        self.plot_scale_adj_x = scale_x;
        self.plot_scale_adj_y = scale_y;
    }

    pub fn output(&self) -> &[u8] {
        self.out.as_bytes()
    }

    pub fn into_output(self) -> Vec<u8> {
        self.out.into_bytes()
    }

    /// `PS_PLOTTER::emitSetRGBColor` (`PS_plotter.cpp:401`).
    fn emit_set_rgb_color(&mut self, mut r: f64, mut g: f64, mut b: f64, a: f64) {
        // Postscript treats all colors as opaque; blend alpha against white.
        if a < 1.0 {
            r = (r * a) + (1.0 - a);
            g = (g * a) + (1.0 - a);
            b = (b * a) + (1.0 - a);
        }

        let _ = writeln!(
            self.out,
            "{} {} {} setrgbcolor",
            fmt_g_prec(r, 3),
            fmt_g_prec(g, 3),
            fmt_g_prec(b, 3)
        );
    }
}

impl Plotter for PsPlotter {
    fn state(&self) -> &PlotterState {
        &self.st
    }

    fn state_mut(&mut self) -> &mut PlotterState {
        &mut self.st
    }

    fn as_plotter_mut(&mut self) -> &mut dyn Plotter {
        self
    }

    fn plotter_type(&self) -> PlotFormat {
        PlotFormat::Post
    }

    fn set_text_mode(&mut self, mode: PlotTextMode) {
        if mode != PlotTextMode::Default {
            self.text_mode = mode;
        }
    }

    /// `PS_PLOTTER::SetViewport` (`PS_plotter.cpp:286`).
    fn set_viewport(&mut self, offset: Vector2I, ius_per_decimil: f64, scale: f64, mirror: bool) {
        self.st.plot_mirror = mirror;
        self.st.plot_offset = offset;
        self.st.plot_scale = scale;
        self.st.ius_per_decimil = ius_per_decimil;
        self.st.iu_per_device_unit = 1.0 / ius_per_decimil;

        // Compute the paper size in IUs
        let size_mils = self.st.page_info.get_size_mils();
        self.st.paper_size = Vector2I::new(
            (size_mils.x * 10.0 * ius_per_decimil) as i32,
            (size_mils.y * 10.0 * ius_per_decimil) as i32,
        );
    }

    /// `PS_PLOTTER::SetCurrentLineWidth` (`PS_plotter.cpp:381`).
    fn set_current_line_width(&mut self, a_width: i32, _data: Option<&PlotData>) {
        let width = if a_width == DO_NOT_SET_LINE_WIDTH {
            return;
        } else if a_width == USE_DEFAULT_LINE_WIDTH {
            self.st.render_settings.default_pen_width
        } else if a_width == 0 {
            1
        } else {
            a_width
        };

        if width != self.get_current_line_width() {
            let _ = writeln!(
                self.out,
                "{} setlinewidth",
                fmt_g(self.st.user_to_device_size(width as f64))
            );
        }

        self.st.current_pen_width = width;
    }

    fn set_color(&mut self, color: Color4D) {
        let (r, g, b, a) =
            pslike::pslike_color_args(color, self.st.color_mode, self.st.negative_mode);
        self.emit_set_rgb_color(r, g, b, a);
    }

    /// `PS_PLOTTER::SetDash` (`PS_plotter.cpp:421`).
    fn set_dash(&mut self, line_width: i32, line_style: LineStyle) {
        match line_style {
            LineStyle::Dash => {
                let _ = writeln!(
                    self.out,
                    "[{} {}] 0 setdash",
                    self.get_dash_mark_len_iu(line_width) as i32,
                    self.get_dash_gap_len_iu(line_width) as i32
                );
            }
            LineStyle::Dot => {
                let _ = writeln!(
                    self.out,
                    "[{} {}] 0 setdash",
                    self.get_dot_mark_len_iu(line_width) as i32,
                    self.get_dash_gap_len_iu(line_width) as i32
                );
            }
            LineStyle::DashDot => {
                let _ = writeln!(
                    self.out,
                    "[{} {} {} {}] 0 setdash",
                    self.get_dash_mark_len_iu(line_width) as i32,
                    self.get_dash_gap_len_iu(line_width) as i32,
                    self.get_dot_mark_len_iu(line_width) as i32,
                    self.get_dash_gap_len_iu(line_width) as i32
                );
            }
            LineStyle::DashDotDot => {
                let _ = writeln!(
                    self.out,
                    "[{} {} {} {} {} {}] 0 setdash",
                    self.get_dash_mark_len_iu(line_width) as i32,
                    self.get_dash_gap_len_iu(line_width) as i32,
                    self.get_dot_mark_len_iu(line_width) as i32,
                    self.get_dash_gap_len_iu(line_width) as i32,
                    self.get_dot_mark_len_iu(line_width) as i32,
                    self.get_dash_gap_len_iu(line_width) as i32
                );
            }
            _ => {
                let _ = writeln!(self.out, "solidline");
            }
        }
    }

    /// `PS_PLOTTER::Rect` (`PS_plotter.cpp:461`).
    fn rect(&mut self, p1: Vector2I, p2: Vector2I, fill: FillType, width: i32, corner_radius: i32) {
        self.set_current_line_width(width, None);

        if fill == FillType::NoFill && self.get_current_line_width() <= 0 {
            return;
        }

        if corner_radius > 0 {
            let mut box2 = Box2I::new(p1, Vector2L::new((p2.x - p1.x) as i64, (p2.y - p1.y) as i64));
            box2.normalize();
            let mut rect = ShapeRect::from_box(&box2);
            rect.set_radius(corner_radius);
            let outline = rect.outline();
            self.plot_poly_chain(&outline, fill, width, None);
            return;
        }

        let p1_dev = self.st.user_to_device_coordinates(p1);
        let p2_dev = self.st.user_to_device_coordinates(p2);

        let _ = writeln!(
            self.out,
            "{} {} {} {} rect{}",
            fmt_g(p1_dev.x),
            fmt_g(p1_dev.y),
            fmt_g(p2_dev.x - p1_dev.x),
            fmt_g(p2_dev.y - p1_dev.y),
            pslike::get_fill_id(fill)
        );
    }

    /// `PS_PLOTTER::Circle` (`PS_plotter.cpp:491`).
    fn circle(&mut self, pos: Vector2I, diametre: i32, fill: FillType, width: i32) {
        self.set_current_line_width(width, None);

        if fill == FillType::NoFill && self.get_current_line_width() <= 0 {
            return;
        }

        let pos_dev = self.st.user_to_device_coordinates(pos);
        let radius = self.st.user_to_device_size(diametre as f64 / 2.0);

        let _ = writeln!(
            self.out,
            "{} {} {} cir{}",
            fmt_g(pos_dev.x),
            fmt_g(pos_dev.y),
            fmt_g(radius),
            pslike::get_fill_id(fill)
        );
    }

    /// `PS_PLOTTER::Arc` (`PS_plotter.cpp:510`).
    fn arc(
        &mut self,
        center: Vector2D,
        a_start_angle: EdaAngle,
        angle: EdaAngle,
        radius: f64,
        fill: FillType,
        width: i32,
    ) {
        let center_i = Vector2I::new(kiround(center.x), kiround(center.y));
        let center_device = self.st.user_to_device_coordinates(center_i);
        let radius_device = self.st.user_to_device_size(radius);

        let end_a = a_start_angle + angle;
        let start =
            center + Vector2D::new(radius * a_start_angle.cos(), radius * a_start_angle.sin());
        let end = center + Vector2D::new(radius * end_a.cos(), radius * end_a.sin());

        let start_i = Vector2I::new(kiround(start.x), kiround(start.y));
        let end_i = Vector2I::new(kiround(end.x), kiround(end.y));

        let start_device = self.st.user_to_device_coordinates(start_i);
        let end_device = self.st.user_to_device_coordinates(end_i);
        let mut start_angle = EdaAngle::from_vector2d(start_device - center_device);
        let mut end_angle = EdaAngle::from_vector2d(end_device - center_device);

        // userToDeviceCoordinates gets our start/ends out of order
        if !self.st.plot_mirror ^ (angle < ANGLE_0) {
            std::mem::swap(&mut start_angle, &mut end_angle);
        }

        self.set_current_line_width(width, None);

        let _ = writeln!(
            self.out,
            "{} {} {} {} {} arc{}",
            fmt_g(center_device.x),
            fmt_g(center_device.y),
            fmt_g(radius_device),
            fmt_g(start_angle.as_degrees()),
            fmt_g(end_angle.as_degrees()),
            pslike::get_fill_id(fill)
        );
    }

    /// `PS_PLOTTER::PlotPoly` (`PS_plotter.cpp:546`).
    fn plot_poly(
        &mut self,
        corner_list: &[Vector2I],
        fill: FillType,
        width: i32,
        _data: Option<&PlotData>,
    ) {
        self.set_current_line_width(width, None);

        if fill == FillType::NoFill && self.get_current_line_width() <= 0 {
            return;
        }

        if corner_list.len() <= 1 {
            return;
        }

        let pos = self.st.user_to_device_coordinates(corner_list[0]);
        let _ = writeln!(self.out, "newpath");
        let _ = writeln!(self.out, "{} {} moveto", fmt_g(pos.x), fmt_g(pos.y));

        for corner in &corner_list[1..] {
            let pos = self.st.user_to_device_coordinates(*corner);
            let _ = writeln!(self.out, "{} {} lineto", fmt_g(pos.x), fmt_g(pos.y));
        }

        // Close/(fill) the path
        let _ = writeln!(self.out, "poly{}", pslike::get_fill_id(fill));
    }

    /// `PS_PLOTTER::PlotPoly( const SHAPE_LINE_CHAIN&, ... )`
    /// (`PS_plotter.cpp:571`).
    fn plot_poly_chain(
        &mut self,
        corner_list: &ShapeLineChain,
        fill: FillType,
        width: i32,
        data: Option<&PlotData>,
    ) {
        let mut corners: Vec<Vector2I> = Vec::with_capacity(corner_list.point_count() as usize);

        for ii in 0..corner_list.point_count() {
            corners.push(corner_list.cpoint(ii));
        }

        if corner_list.is_closed() && !corners.is_empty() && corners.first() != corners.last() {
            corners.push(corner_list.cpoint(0));
        }

        self.plot_poly(&corners, fill, width, data);
    }

    /// `PS_PLOTTER::PenTo` (`PS_plotter.cpp:695`).
    fn pen_to(&mut self, pos: Vector2I, plume: u8) {
        if plume == b'Z' {
            if self.st.pen_state != b'Z' {
                let _ = writeln!(self.out, "stroke");
                self.st.pen_state = b'Z';
                self.st.pen_lastpos = Vector2I::new(-1, -1);
            }

            return;
        }

        if self.st.pen_state == b'Z' {
            let _ = writeln!(self.out, "newpath");
        }

        if self.st.pen_state != plume || pos != self.st.pen_lastpos {
            let pos_dev = self.st.user_to_device_coordinates(pos);
            let _ = writeln!(
                self.out,
                "{} {} {}to",
                fmt_g(pos_dev.x),
                fmt_g(pos_dev.y),
                if plume == b'D' { "line" } else { "move" }
            );
        }

        self.st.pen_state = plume;
        self.st.pen_lastpos = pos;
    }

    /// `PS_PLOTTER::StartPlot` (`PS_plotter.cpp:731`).
    fn start_plot(&mut self, page_number: &str) -> bool {
        self.finished = false;
        self.out.clear();

        const PS_MACRO: &str = "%%BeginProlog\n\
/line { newpath moveto lineto stroke } bind def\n\
/cir0 { newpath 0 360 arc stroke } bind def\n\
/cir1 { newpath 0 360 arc gsave fill grestore stroke } bind def\n\
/cir2 { newpath 0 360 arc gsave fill grestore stroke } bind def\n\
/arc0 { newpath arc stroke } bind def\n\
/arc1 { newpath 4 index 4 index moveto arc closepath gsave fill\n\
    grestore stroke } bind def\n\
/arc2 { newpath 4 index 4 index moveto arc closepath gsave fill\n\
    grestore stroke } bind def\n\
/poly0 { stroke } bind def\n\
/poly1 { closepath gsave fill grestore stroke } bind def\n\
/poly2 { closepath gsave fill grestore stroke } bind def\n\
/rect0 { rectstroke } bind def\n\
/rect1 { rectfill } bind def\n\
/rect2 { rectfill } bind def\n\
/linemode0 { 0 setlinecap 0 setlinejoin 0 setlinewidth } bind def\n\
/linemode1 { 1 setlinecap 1 setlinejoin } bind def\n\
/dashedline { [200] 100 setdash } bind def\n\
/solidline { [] 0 setdash } bind def\n\
/phantomshow { moveto\n\
    /KicadFont findfont 0.000001 scalefont setfont\n\
    show } bind def\n\
/textshow { gsave\n\
    findfont exch scalefont setfont concat 1 scale 0 0 moveto show\n\
    } bind def\n\
/reencodefont {\n\
  findfont dup length dict begin\n\
  { 1 index /FID ne\n\
    { def }\n\
    { pop pop } ifelse\n\
  } forall\n\
  /Encoding ISOLatin1Encoding def\n\
  currentdict\n\
  end } bind def\n\
/KicadFont /Helvetica reencodefont definefont pop\n\
/KicadFont-Bold /Helvetica-Bold reencodefont definefont pop\n\
/KicadFont-Oblique /Helvetica-Oblique reencodefont definefont pop\n\
/KicadFont-BoldOblique /Helvetica-BoldOblique reencodefont definefont pop\n\
%%EndProlog\n";

        let _ = writeln!(self.out, "%!PS-Adobe-3.0"); // Print header

        let _ = writeln!(self.out, "%%Creator: {}", self.st.creator);

        // ctime-style date provides its own trailing newline
        let _ = write!(self.out, "%%CreationDate: {}", ctime_now());
        let _ = writeln!(
            self.out,
            "%%Title: {}",
            pslike::encode_string_for_plotter(&self.st.title)
        );
        let _ = writeln!(self.out, "%%Pages: 1");
        let _ = writeln!(self.out, "%%PageOrder: Ascend");

        // Print boundary box in 1/72 pixels per inch, box is in mils
        const BIGPTS_PER_MIL: f64 = 0.072;

        let size_mils = self.st.page_info.get_size_mils();
        let ps_paper_size = if self.st.page_info.is_portrait() {
            size_mils
        } else {
            Vector2D::new(self.st.page_info.get_height_mils(), self.st.page_info.get_width_mils())
        };

        let _ = writeln!(
            self.out,
            "%%BoundingBox: 0 0 {} {}",
            (ps_paper_size.x * BIGPTS_PER_MIL).ceil() as i32,
            (ps_paper_size.y * BIGPTS_PER_MIL).ceil() as i32
        );

        let mut page_type = self.st.page_info.get_type_as_string().to_owned();

        if self.st.page_info.is_custom() {
            page_type = "Custom".to_owned();
        }

        let _ = writeln!(
            self.out,
            "%%DocumentMedia: {} {} {} 0 () ()",
            page_type,
            kiround(ps_paper_size.x * BIGPTS_PER_MIL),
            kiround(ps_paper_size.y * BIGPTS_PER_MIL)
        );

        if self.st.page_info.is_portrait() {
            let _ = writeln!(self.out, "%%Orientation: Portrait");
        } else {
            let _ = writeln!(self.out, "%%Orientation: Landscape");
        }

        let _ = writeln!(self.out, "%%EndComments");

        let _ = write!(self.out, "{}", PS_MACRO);

        let page_num = pslike::encode_string_for_plotter(page_number);

        let _ = writeln!(self.out, "%%Page: {} 1", page_num);

        let _ = writeln!(
            self.out,
            "%%BeginPageSetup\ngsave\n0.0072 0.0072 scale\nlinemode1"
        );

        // Rototranslate the coordinate to achieve the landscape layout
        if !self.st.page_info.is_portrait() {
            let _ = writeln!(self.out, "{} 0 translate 90 rotate", 10.0 * ps_paper_size.x);
        }

        // Apply the user fine scale adjustments
        if self.plot_scale_adj_x != 1.0 || self.plot_scale_adj_y != 1.0 {
            let _ = writeln!(
                self.out,
                "{} {} scale",
                fmt_g(self.plot_scale_adj_x),
                fmt_g(self.plot_scale_adj_y)
            );
        }

        // Set default line width
        let default_pen = self.st.render_settings.default_pen_width;
        let _ = writeln!(
            self.out,
            "{} setlinewidth",
            fmt_g(self.st.user_to_device_size(default_pen as f64))
        );
        let _ = writeln!(self.out, "%%EndPageSetup");

        true
    }

    /// `PS_PLOTTER::EndPlot` (`PS_plotter.cpp:881`).
    fn end_plot(&mut self) -> bool {
        let _ = write!(self.out, "showpage\ngrestore\n%%EOF\n");
        self.finished = true;
        true
    }

    /// `PS_PLOTTER::Text` (`PS_plotter.cpp:895`).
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
        width: i32,
        italic: bool,
        bold: bool,
        multiline_allowed: bool,
        font: Option<&dyn Font>,
        font_metrics: &FontMetrics,
        data: Option<&PlotData>,
    ) {
        self.set_current_line_width(width, None);
        self.set_color(color);

        // Draw the hidden postscript text (if requested)
        if self.text_mode == PlotTextMode::Phantom {
            let ps_text = pslike::encode_string_for_plotter(text);
            let pos_dev = self.st.user_to_device_coordinates(pos);
            let _ = writeln!(
                self.out,
                "{} {} {} phantomshow",
                ps_text,
                fmt_g(pos_dev.x),
                fmt_g(pos_dev.y)
            );
        }

        let pen = self.get_current_line_width();
        base_text(
            self,
            pos,
            color,
            text,
            orient,
            size,
            h_justify,
            v_justify,
            pen,
            italic,
            bold,
            multiline_allowed,
            font,
            font_metrics,
            data,
        );
    }

    /// `PS_PLOTTER::PlotText` (`PS_plotter.cpp:926`).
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
        self.set_current_line_width(attributes.stroke_width, None);
        self.set_color(color);

        // Draw the hidden postscript text (if requested)
        if self.text_mode == PlotTextMode::Phantom {
            let ps_text = pslike::encode_string_for_plotter(text);
            let pos_dev = self.st.user_to_device_coordinates(pos);
            let _ = writeln!(
                self.out,
                "{} {} {} phantomshow",
                ps_text,
                fmt_g(pos_dev.x),
                fmt_g(pos_dev.y)
            );
        }

        base_plot_text(self, pos, color, text, attributes, font, font_metrics, data);
    }

    // Pad routines are handled with lower level primitives (PSLIKE).

    fn flash_pad_circle(&mut self, pad_pos: Vector2I, diameter: i32, _data: Option<&PlotData>) {
        pslike::flash_pad_circle(self, pad_pos, diameter);
    }

    fn flash_pad_oval(
        &mut self,
        pad_pos: Vector2I,
        size: Vector2I,
        pad_orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        pslike::flash_pad_oval(self, pad_pos, size, pad_orient, data);
    }

    fn flash_pad_rect(
        &mut self,
        pad_pos: Vector2I,
        size: Vector2I,
        pad_orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        pslike::flash_pad_rect(self, pad_pos, size, pad_orient, data);
    }

    fn flash_pad_round_rect(
        &mut self,
        pad_pos: Vector2I,
        size: Vector2I,
        corner_radius: i32,
        orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        pslike::flash_pad_round_rect(self, pad_pos, size, corner_radius, orient, data);
    }

    fn flash_pad_custom(
        &mut self,
        _pad_pos: Vector2I,
        _size: Vector2I,
        _pad_orient: EdaAngle,
        polygons: &ShapePolySet,
        data: Option<&PlotData>,
    ) {
        pslike::flash_pad_custom(self, polygons, data);
    }

    fn flash_pad_trapez(
        &mut self,
        pad_pos: Vector2I,
        corners: &[Vector2I; 4],
        pad_orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        pslike::flash_pad_trapez(self, pad_pos, corners, pad_orient, data);
    }

    fn flash_regular_polygon(
        &mut self,
        _shape_pos: Vector2I,
        _diameter: i32,
        _corner_count: i32,
        _orient: EdaAngle,
        _data: Option<&PlotData>,
    ) {
        // `PSLIKE_PLOTTER::FlashRegularPolygon`: do nothing (wxASSERT(0))
    }
}
