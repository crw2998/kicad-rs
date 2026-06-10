//! `SVG_PLOTTER` — port of `common/plotters/SVG_plotter.cpp`.

use std::fmt::Write as _;

use kicad_core::kiround;
use kicad_font::font::Font;
use kicad_font::text_attributes::{GrTextHAlign, GrTextVAlign, TextAttributes};
use kicad_font::FontMetrics;
use kicad_math::trigo::rotate_point_d;
use kicad_math::{
    Box2I, EdaAngle, ShapePolySet, Vector2D, Vector2I, Vector2L, ANGLE_0, ANGLE_180,
};

use crate::format::{fmt_f, iso8601_datetime};
use crate::plotter::{base_text, default_stroke_font, gr_text_width, Plotter, PlotterState};
use crate::pslike;
use crate::types::{
    Color4D, FillType, LineStyle, PlotData, PlotFormat, PlotTextMode, DO_NOT_SET_LINE_WIDTH,
    USE_DEFAULT_LINE_WIDTH,
};

/// `XmlEsc` (`SVG_plotter.cpp:113`): translate `<` to `&lt;` and so on.
pub fn xml_esc(s: &str, is_attribute: bool) -> String {
    let mut escaped = String::with_capacity(s.len());

    for c in s.chars() {
        match c {
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '&' => escaped.push_str("&amp;"),
            '\r' => escaped.push_str("&#xD;"),
            _ => {
                if is_attribute {
                    match c {
                        '"' => escaped.push_str("&quot;"),
                        '\t' => escaped.push_str("&#x9;"),
                        '\n' => escaped.push_str("&#xA;"),
                        _ => escaped.push(c),
                    }
                } else {
                    escaped.push(c);
                }
            }
        }
    }

    escaped
}

/// `SVG_PLOTTER` (`plotters_pslike.h:624`).
pub struct SvgPlotter {
    st: PlotterState,
    out: String,
    text_mode: PlotTextMode,

    /// True if the current contour must be filled (`m_fillMode`).
    fill_mode: FillType,
    /// Current pen rgb color (`m_pen_rgb_color`).
    pen_rgb_color: u32,
    /// Same as pen color, used to fill some contours.
    brush_rgb_color: u32,
    brush_alpha: f64,
    /// True if a pen/brush parameter changed (`m_graphics_changed`).
    graphics_changed: bool,
    /// Plot line style (`m_dashed`).
    dashed: LineStyle,
    /// How fine the step size is (`m_precision`).
    precision: usize,
}

impl Default for SvgPlotter {
    fn default() -> Self {
        Self::new()
    }
}

impl SvgPlotter {
    /// `SVG_PLOTTER::SVG_PLOTTER` (`SVG_plotter.cpp:166`).
    pub fn new() -> Self {
        SvgPlotter {
            st: PlotterState::default(),
            out: String::new(),
            text_mode: PlotTextMode::Stroke,
            fill_mode: FillType::NoFill,
            pen_rgb_color: 0,
            brush_rgb_color: 0,
            brush_alpha: 1.0,
            graphics_changed: true,
            dashed: LineStyle::Solid,
            precision: 4, // default: 4 digits in mantissa.
        }
    }

    pub fn get_default_file_extension() -> &'static str {
        "svg"
    }

    pub fn output(&self) -> &[u8] {
        self.out.as_bytes()
    }

    pub fn into_output(self) -> Vec<u8> {
        self.out.into_bytes()
    }

    /// `SVG_PLOTTER::setFillMode` (`SVG_plotter.cpp:210`).
    fn set_fill_mode(&mut self, fill: FillType) {
        if self.fill_mode != fill {
            self.graphics_changed = true;
            self.fill_mode = fill;
        }
    }

    /// `SVG_PLOTTER::setSVGPlotStyle` (`SVG_plotter.cpp:220`).
    fn set_svg_plot_style(&mut self, line_width: i32, is_group: bool, extra_style: &str) {
        if is_group {
            let _ = write!(self.out, "</g>\n<g ");
        }

        let _ = write!(self.out, "style=\"");

        if self.fill_mode == FillType::NoFill {
            let _ = write!(self.out, "fill:none; ");
        } else {
            // output the background fill color
            let _ = write!(self.out, "fill:#{:06X}; ", self.brush_rgb_color);

            match self.fill_mode {
                FillType::FilledShape
                | FillType::FilledWithBgBodycolor
                | FillType::FilledWithColor => {
                    let _ = write!(
                        self.out,
                        "fill-opacity:{:.*}; ",
                        self.precision, self.brush_alpha
                    );
                }
                _ => {}
            }
        }

        let pen_w = self.st.user_to_device_size(line_width as f64);

        if pen_w <= 0.0 {
            let _ = write!(self.out, "stroke:none;");
        } else {
            // Note: stroke-width uses 4 digits in mantissa to avoid Inkscape
            // issues with widths < 100nm.
            let _ = write!(
                self.out,
                "\nstroke:#{:06X}; stroke-width:{:.*}; stroke-opacity:1; \n",
                self.pen_rgb_color, self.precision, pen_w
            );
            let _ = write!(self.out, "stroke-linecap:round; stroke-linejoin:round;");

            // set any extra attributes for non-solid lines
            match self.dashed {
                LineStyle::Dash => {
                    let _ = write!(
                        self.out,
                        "stroke-dasharray:{:.*},{:.*};",
                        self.precision,
                        self.get_dash_mark_len_iu(line_width),
                        self.precision,
                        self.get_dash_gap_len_iu(line_width)
                    );
                }
                LineStyle::Dot => {
                    let _ = write!(
                        self.out,
                        "stroke-dasharray:{},{};",
                        fmt_f(self.get_dot_mark_len_iu(line_width)),
                        fmt_f(self.get_dash_gap_len_iu(line_width))
                    );
                }
                LineStyle::DashDot => {
                    let _ = write!(
                        self.out,
                        "stroke-dasharray:{},{},{},{};",
                        fmt_f(self.get_dash_mark_len_iu(line_width)),
                        fmt_f(self.get_dash_gap_len_iu(line_width)),
                        fmt_f(self.get_dot_mark_len_iu(line_width)),
                        fmt_f(self.get_dash_gap_len_iu(line_width))
                    );
                }
                LineStyle::DashDotDot => {
                    let _ = write!(
                        self.out,
                        "stroke-dasharray:{},{},{},{},{},{};",
                        fmt_f(self.get_dash_mark_len_iu(line_width)),
                        fmt_f(self.get_dash_gap_len_iu(line_width)),
                        fmt_f(self.get_dot_mark_len_iu(line_width)),
                        fmt_f(self.get_dash_gap_len_iu(line_width)),
                        fmt_f(self.get_dot_mark_len_iu(line_width)),
                        fmt_f(self.get_dash_gap_len_iu(line_width))
                    );
                }
                _ => {}
            }
        }

        if !extra_style.is_empty() {
            let _ = write!(self.out, "{}", extra_style);
        }

        let _ = write!(self.out, "\"");

        if is_group {
            let _ = write!(self.out, ">");
            self.graphics_changed = false;
        }

        let _ = writeln!(self.out);
    }

    /// `SVG_PLOTTER::StartLayer` (`SVG_plotter.cpp:346`).
    pub fn start_layer(&mut self, layer_name: &str) {
        // Close any pending graphics context group
        if self.graphics_changed {
            let width = self.get_current_line_width();
            self.set_svg_plot_style(width, true, "");
        }

        let _ = writeln!(
            self.out,
            "<g id=\"{}\" inkscape:label=\"{}\" inkscape:groupmode=\"layer\">",
            layer_name, layer_name
        );
    }

    /// `SVG_PLOTTER::EndLayer` (`SVG_plotter.cpp:358`).
    pub fn end_layer(&mut self) {
        let _ = writeln!(self.out, "</g>");
        let _ = writeln!(self.out, "</g>");
        self.graphics_changed = true; // Force new graphics context on next draw
    }

    /// `SVG_PLOTTER::emitSetRGBColor` (`SVG_plotter.cpp:368`).
    fn emit_set_rgb_color(&mut self, r: f64, g: f64, b: f64, a: f64) {
        let red = (255.0 * r) as u32;
        let green = (255.0 * g) as u32;
        let blue = (255.0 * b) as u32;
        let rgb_color = (red << 16) | (green << 8) | blue;

        if self.pen_rgb_color != rgb_color || self.brush_alpha != a {
            self.graphics_changed = true;
            self.pen_rgb_color = rgb_color;

            // Currently, use the same color for brush and pen
            self.brush_rgb_color = rgb_color;
            self.brush_alpha = a;
        }
    }
}

impl Plotter for SvgPlotter {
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
        PlotFormat::Svg
    }

    fn set_text_mode(&mut self, mode: PlotTextMode) {
        if mode != PlotTextMode::Default {
            self.text_mode = mode;
        }
    }

    /// `SVG_PLOTTER::SetViewport` (`SVG_plotter.cpp:180`).
    fn set_viewport(&mut self, offset: Vector2I, ius_per_decimil: f64, scale: f64, mirror: bool) {
        self.st.plot_mirror = mirror;
        self.st.yaxis_reversed = true; // unlike other plotters, SVG has Y axis reversed
        self.st.plot_offset = offset;
        self.st.plot_scale = scale;
        self.st.ius_per_decimil = ius_per_decimil;

        // Compute the paper size in IUs. for historical reasons the page size is in mils
        let size_mils = self.st.page_info.get_size_mils();
        self.st.paper_size = Vector2I::new(
            (size_mils.x * 10.0 * ius_per_decimil) as i32,
            (size_mils.y * 10.0 * ius_per_decimil) as i32,
        );

        // gives now a default value to iuPerDeviceUnit
        let ius_per_mm = ius_per_decimil / 2.54 * 1000.0;
        self.st.iu_per_device_unit = 1.0 / ius_per_mm;

        self.set_svg_coordinates_format(4);
    }

    /// `SVG_PLOTTER::SetSvgCoordinatesFormat` (`SVG_plotter.cpp:202`).
    fn set_svg_coordinates_format(&mut self, precision: u32) {
        // Only number of digits in mantissa are adjustable; units always mm.
        self.precision = precision as usize;
    }

    /// `SVG_PLOTTER::SetCurrentLineWidth` (`SVG_plotter.cpp:315`).
    fn set_current_line_width(&mut self, a_width: i32, _data: Option<&PlotData>) {
        let width = if a_width == DO_NOT_SET_LINE_WIDTH {
            return;
        } else if a_width == USE_DEFAULT_LINE_WIDTH {
            self.st.render_settings.default_pen_width
        } else {
            a_width
        };

        // Note: aWidth == 0 is fine: used for filled shapes with no outline thickness

        if width != self.st.current_pen_width {
            self.graphics_changed = true;
            self.st.current_pen_width = width;
        }
    }

    fn set_color(&mut self, color: Color4D) {
        let (r, g, b, a) =
            pslike::pslike_color_args(color, self.st.color_mode, self.st.negative_mode);
        self.emit_set_rgb_color(r, g, b, a);
    }

    /// `SVG_PLOTTER::SetDash` (`SVG_plotter.cpp:387`).
    fn set_dash(&mut self, _line_width: i32, line_style: LineStyle) {
        if self.dashed != line_style {
            self.graphics_changed = true;
            self.dashed = line_style;
        }
    }

    /// `SVG_PLOTTER::StartBlock` / `EndBlock` (`SVG_plotter.cpp:333`).
    fn start_block(&mut self, _data: Option<&PlotData>) {}
    fn end_block(&mut self, _data: Option<&PlotData>) {}

    /// `SVG_PLOTTER::Rect` (`SVG_plotter.cpp:397`).
    fn rect(&mut self, p1: Vector2I, p2: Vector2I, fill: FillType, width: i32, corner_radius: i32) {
        let mut rect = Box2I::new(p1, Vector2L::new((p2.x - p1.x) as i64, (p2.y - p1.y) as i64));
        rect.normalize();

        let org_dev = self.st.user_to_device_coordinates(rect.get_origin());
        let end_dev = self.st.user_to_device_coordinates(rect.get_end());
        let size_dev = end_dev - org_dev;

        // Ensure size of rect in device coordinates is > 0: Inkscape has
        // problems with negative or null values for width and/or height.
        let (org, size) = {
            let mut origin = org_dev;
            let mut size = size_dev;

            if size.x < 0.0 {
                origin.x += size.x;
                size.x = -size.x;
            }

            if size.y < 0.0 {
                origin.y += size.y;
                size.y = -size.y;
            }

            (origin, size)
        };

        self.set_fill_mode(fill);
        self.set_current_line_width(width, None);

        if self.graphics_changed {
            let pen = self.get_current_line_width();
            self.set_svg_plot_style(pen, true, "");
        }

        // Rectangles having a 0 size value for height or width are just not
        // drawn on Inkscape, so use a line when that happens.
        if size.x == 0.0 || size.y == 0.0 {
            let _ = writeln!(
                self.out,
                "<line x1=\"{:.*}\" y1=\"{:.*}\" x2=\"{:.*}\" y2=\"{:.*}\" />",
                self.precision,
                org.x,
                self.precision,
                org.y,
                self.precision,
                org.x + size.x,
                self.precision,
                org.y + size.y
            );
        } else {
            let _ = writeln!(
                self.out,
                "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" />",
                fmt_f(org.x),
                fmt_f(org.y),
                fmt_f(size.x),
                fmt_f(size.y),
                fmt_f(self.st.user_to_device_size(corner_radius as f64))
            );
        }
    }

    /// `SVG_PLOTTER::Circle` (`SVG_plotter.cpp:443`).
    fn circle(&mut self, pos: Vector2I, diametre: i32, fill: FillType, width: i32) {
        let pos_dev = self.st.user_to_device_coordinates(pos);
        let mut radius = self.st.user_to_device_size(diametre as f64 / 2.0);

        self.set_fill_mode(fill);
        self.set_current_line_width(width, None);

        if self.graphics_changed {
            let pen = self.get_current_line_width();
            self.set_svg_plot_style(pen, true, "");
        }

        // If diameter is less than width, switch to filled mode
        if fill == FillType::NoFill && diametre < self.get_current_line_width() {
            self.set_fill_mode(FillType::FilledShape);
            let width = self.get_current_line_width();
            self.set_current_line_width(0, None);

            radius =
                self.st.user_to_device_size(diametre as f64 / 2.0 + width as f64 / 2.0);
        }

        let _ = writeln!(
            self.out,
            "<circle cx=\"{:.*}\" cy=\"{:.*}\" r=\"{:.*}\" /> ",
            self.precision, pos_dev.x, self.precision, pos_dev.y, self.precision, radius
        );
    }

    /// `SVG_PLOTTER::Arc` (`SVG_plotter.cpp:472`).
    fn arc(
        &mut self,
        center: Vector2D,
        a_start_angle: EdaAngle,
        a_angle: EdaAngle,
        radius: f64,
        fill: FillType,
        width: i32,
    ) {
        if radius <= 0.0 {
            let center_i = Vector2I::new(kiround(center.x), kiround(center.y));
            self.circle(center_i, width, FillType::FilledShape, 0);
            return;
        }

        let mut start_angle = -a_start_angle;
        let mut end_angle = start_angle - a_angle;

        if end_angle < start_angle {
            std::mem::swap(&mut start_angle, &mut end_angle);
        }

        // Calculate start point.
        let center_i = Vector2I::new(kiround(center.x), kiround(center.y));
        let centre_device = self.st.user_to_device_coordinates(center_i);
        let radius_device = self.st.user_to_device_size(radius);

        if self.st.plot_mirror {
            if self.st.mirror_is_horizontal {
                std::mem::swap(&mut start_angle, &mut end_angle);
                start_angle = ANGLE_180 - start_angle;
                end_angle = ANGLE_180 - end_angle;
            } else {
                start_angle = -start_angle;
                end_angle = -end_angle;
            }
        }

        let mut start = Vector2D::new(radius_device, 0.0);
        rotate_point_d(&mut start, start_angle);
        let mut end = Vector2D::new(radius_device, 0.0);
        rotate_point_d(&mut end, end_angle);
        start += centre_device;
        end += centre_device;

        let mut theta1 = start_angle.as_radians();

        if theta1 < 0.0 {
            theta1 += std::f64::consts::PI * 2.0;
        }

        let mut theta2 = end_angle.as_radians();

        if theta2 < 0.0 {
            theta2 += std::f64::consts::PI * 2.0;
        }

        if theta2 < theta1 {
            theta2 += std::f64::consts::PI * 2.0;
        }

        // flag for large or small arc. 0 means less than 180 degrees
        let flg_arc = i32::from((theta2 - theta1).abs() > std::f64::consts::PI);

        let flg_sweep = 0; // flag for sweep always 0

        if fill != FillType::NoFill {
            // Filled arcs (in Eeschema) consist of the pie wedge and a
            // stroke only on the arc; drawn in two steps.
            self.set_fill_mode(fill);
            self.set_current_line_width(0, None);

            if self.graphics_changed {
                let pen = self.get_current_line_width();
                self.set_svg_plot_style(pen, true, "");
            }

            let _ = writeln!(
                self.out,
                "<path d=\"M{:.*} {:.*} A{:.*} {:.*} 0.0 {} {} {:.*} {:.*} L {:.*} {:.*} Z\" />",
                self.precision,
                start.x,
                self.precision,
                start.y,
                self.precision,
                radius_device,
                self.precision,
                radius_device,
                flg_arc,
                flg_sweep,
                self.precision,
                end.x,
                self.precision,
                end.y,
                self.precision,
                centre_device.x,
                self.precision,
                centre_device.y
            );
        }

        self.set_fill_mode(FillType::NoFill);
        self.set_current_line_width(width, None);

        if self.graphics_changed {
            let pen = self.get_current_line_width();
            self.set_svg_plot_style(pen, true, "");
        }

        let _ = writeln!(
            self.out,
            "<path d=\"M{:.*} {:.*} A{:.*} {:.*} 0.0 {} {} {:.*} {:.*}\" />",
            self.precision,
            start.x,
            self.precision,
            start.y,
            self.precision,
            radius_device,
            self.precision,
            radius_device,
            flg_arc,
            flg_sweep,
            self.precision,
            end.x,
            self.precision,
            end.y
        );
    }

    /// `SVG_PLOTTER::BezierCurve` (`SVG_plotter.cpp:589`).
    fn bezier_curve(
        &mut self,
        start: Vector2I,
        control1: Vector2I,
        control2: Vector2I,
        end: Vector2I,
        _tolerance: i32,
        line_thickness: i32,
    ) {
        self.set_fill_mode(FillType::NoFill);
        self.set_current_line_width(line_thickness, None);

        if self.graphics_changed {
            let pen = self.get_current_line_width();
            self.set_svg_plot_style(pen, true, "");
        }

        let start_d = self.st.user_to_device_coordinates(start);
        let ctrl1 = self.st.user_to_device_coordinates(control1);
        let ctrl2 = self.st.user_to_device_coordinates(control2);
        let end_d = self.st.user_to_device_coordinates(end);

        // Generate a cubic curve: start point and 3 other control points.
        let _ = writeln!(
            self.out,
            "<path d=\"M{:.*},{:.*} C{:.*},{:.*} {:.*},{:.*} {:.*},{:.*}\" />",
            self.precision,
            start_d.x,
            self.precision,
            start_d.y,
            self.precision,
            ctrl1.x,
            self.precision,
            ctrl1.y,
            self.precision,
            ctrl2.x,
            self.precision,
            ctrl2.y,
            self.precision,
            end_d.x,
            self.precision,
            end_d.y
        );
    }

    /// `SVG_PLOTTER::PlotPoly` (`SVG_plotter.cpp:622`).
    fn plot_poly(
        &mut self,
        corner_list: &[Vector2I],
        fill: FillType,
        width: i32,
        _data: Option<&PlotData>,
    ) {
        if corner_list.len() <= 1 {
            return;
        }

        self.set_fill_mode(fill);
        self.set_current_line_width(width, None);
        let _ = write!(self.out, "<path ");

        match fill {
            FillType::NoFill | FillType::Hatch | FillType::ReverseHatch | FillType::CrossHatch => {
                self.set_svg_plot_style(width, false, "fill:none");
            }
            FillType::FilledWithBgBodycolor
            | FillType::FilledShape
            | FillType::FilledWithColor => {
                self.set_svg_plot_style(width, false, "fill-rule:evenodd;");
            }
        }

        let pos = self.st.user_to_device_coordinates(corner_list[0]);
        let _ = writeln!(
            self.out,
            "d=\"M {:.*},{:.*}",
            self.precision, pos.x, self.precision, pos.y
        );

        for corner in corner_list.iter().take(corner_list.len() - 1).skip(1) {
            let pos = self.st.user_to_device_coordinates(*corner);
            let _ = writeln!(self.out, "{:.*},{:.*}", self.precision, pos.x, self.precision, pos.y);
        }

        // If the corner list ends where it begins, then close the poly
        if corner_list.first() == corner_list.last() {
            let _ = writeln!(self.out, "Z\" /> ");
        } else {
            let pos = self.st.user_to_device_coordinates(corner_list[corner_list.len() - 1]);
            let _ = write!(
                self.out,
                "{:.*},{:.*}\n\" /> \n",
                self.precision, pos.x, self.precision, pos.y
            );
        }
    }

    /// `SVG_PLOTTER::PenTo` (`SVG_plotter.cpp:730`).
    fn pen_to(&mut self, pos: Vector2I, plume: u8) {
        if plume == b'Z' {
            if self.st.pen_state != b'Z' {
                let _ = writeln!(self.out, "\" />");
                self.st.pen_state = b'Z';
                self.st.pen_lastpos = Vector2I::new(-1, -1);
            }

            return;
        }

        if self.st.pen_state == b'Z' {
            // here plume = 'D' or 'U'
            let pos_dev = self.st.user_to_device_coordinates(pos);

            // Ensure we do not use a fill mode when moving the pen
            if self.fill_mode != FillType::NoFill {
                self.set_fill_mode(FillType::NoFill);
            }

            if self.graphics_changed {
                let pen = self.get_current_line_width();
                self.set_svg_plot_style(pen, true, "");
            }

            let _ = writeln!(
                self.out,
                "<path d=\"M{:.*} {:.*}",
                self.precision, pos_dev.x, self.precision, pos_dev.y
            );
        } else if self.st.pen_state != plume || pos != self.st.pen_lastpos {
            if self.graphics_changed {
                let pen = self.get_current_line_width();
                self.set_svg_plot_style(pen, true, "");
            }

            let pos_dev = self.st.user_to_device_coordinates(pos);

            let _ = writeln!(
                self.out,
                "L{:.*} {:.*}",
                self.precision, pos_dev.x, self.precision, pos_dev.y
            );
        }

        self.st.pen_state = plume;
        self.st.pen_lastpos = pos;
    }

    /// `SVG_PLOTTER::StartPlot` (`SVG_plotter.cpp:778`).
    fn start_plot(&mut self, _page_number: &str) -> bool {
        self.out.clear();

        const HEADER: &str = "<?xml version=\"1.0\" standalone=\"no\"?>\n \
<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \n \
\"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\"> \n\
<svg\n  xmlns:svg=\"http://www.w3.org/2000/svg\"\n  xmlns=\"http://www.w3.org/2000/svg\"\n  \
xmlns:xlink=\"http://www.w3.org/1999/xlink\"\n  \
xmlns:inkscape=\"http://www.inkscape.org/namespaces/inkscape\"\n  version=\"1.1\"\n";

        let _ = write!(self.out, "{}", HEADER);

        // Write viewport pos and size
        let origin = Vector2D::new(0.0, 0.0); // TODO set to actual value
        let _ = writeln!(
            self.out,
            "  width=\"{:.*}mm\" height=\"{:.*}mm\" viewBox=\"{:.*} {:.*} {:.*} {:.*}\">",
            self.precision,
            self.st.paper_size.x as f64 / self.st.ius_per_decimil * 2.54 / 1000.0,
            self.precision,
            self.st.paper_size.y as f64 / self.st.ius_per_decimil * 2.54 / 1000.0,
            self.precision,
            origin.x,
            self.precision,
            origin.y,
            self.precision,
            self.st.paper_size.x as f64 * self.st.iu_per_device_unit,
            self.precision,
            self.st.paper_size.y as f64 * self.st.iu_per_device_unit
        );

        // Write title
        let date = iso8601_datetime('T');
        let file_name = self
            .st
            .filename
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("")
            .to_owned();

        let _ = writeln!(
            self.out,
            "<title>SVG Image created as {} date {} </title>",
            xml_esc(&file_name, false),
            date
        );

        // End of header
        let _ = writeln!(
            self.out,
            "  <desc>Image generated by {} </desc>",
            xml_esc(&self.st.creator, false)
        );

        // output the pen and brush color (RVB values in hex) and opacity
        let opacity = 1.0; // 0.0 (transparent) to 1.0 (solid)
        let _ = writeln!(
            self.out,
            "<g style=\"fill:#{:06X}; fill-opacity:{:.*};stroke:#{:06X}; stroke-opacity:{:.*};",
            self.brush_rgb_color,
            self.precision,
            self.brush_alpha,
            self.pen_rgb_color,
            self.precision,
            opacity
        );

        // output the pen cap and line joint
        let _ = writeln!(self.out, "stroke-linecap:round; stroke-linejoin:round;\"");
        let _ = writeln!(self.out, " transform=\"translate(0 0) scale(1 1)\">");
        true
    }

    /// `SVG_PLOTTER::EndPlot` (`SVG_plotter.cpp:835`).
    fn end_plot(&mut self) -> bool {
        let _ = write!(self.out, "</g> \n</svg>\n");
        true
    }

    /// `SVG_PLOTTER::Text` (`SVG_plotter.cpp:845`).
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
        _data: Option<&PlotData>,
    ) {
        self.set_fill_mode(FillType::NoFill);
        self.set_color(color);
        self.set_current_line_width(width, None);

        if self.graphics_changed {
            let pen = self.get_current_line_width();
            self.set_svg_plot_style(pen, true, "");
        }

        let mut text_pos = pos;

        let hjust = match h_justify {
            GrTextHAlign::Center => "middle",
            GrTextHAlign::Right => "end",
            _ => "start",
        };

        match v_justify {
            GrTextVAlign::Center => text_pos.y += size.y / 2,
            GrTextVAlign::Top => text_pos.y += size.y,
            _ => {}
        }

        let the_font: &dyn Font = font.unwrap_or_else(|| default_stroke_font() as &dyn Font);

        // aSize.x or aSize.y is < 0 for mirrored texts; the actual text size
        // value is the absolute value.
        let pen = self.get_current_line_width();
        let text_size = Vector2I::new(
            gr_text_width(text, the_font, size, pen, bold, italic, font_metrics).abs(),
            (size.x * 4 / 3).abs(), // Hershey font height to em size conversion
        );

        let anchor_pos_dev = self.st.user_to_device_coordinates(pos);
        let text_pos_dev = self.st.user_to_device_coordinates(text_pos);
        let sz_dev = self.st.user_to_device_size_v(text_size);

        // Output the text as a hidden string (opacity = 0).
        {
            if !orient.is_zero() {
                let _ = writeln!(
                    self.out,
                    "<g transform=\"rotate({} {:.*} {:.*})\">",
                    fmt_f(if self.st.plot_mirror {
                        orient.as_degrees()
                    } else {
                        -orient.as_degrees()
                    }),
                    self.precision,
                    anchor_pos_dev.x,
                    self.precision,
                    anchor_pos_dev.y
                );
            }

            let _ = writeln!(
                self.out,
                "<text x=\"{:.*}\" y=\"{:.*}\"",
                self.precision, text_pos_dev.x, self.precision, text_pos_dev.y
            );

            // If the text is mirrored, also mirror the hidden text to match
            if self.st.plot_mirror != (size.x < 0) {
                let _ = writeln!(
                    self.out,
                    "transform=\"scale(-1 1) translate({} 0)\"",
                    fmt_f(-2.0 * text_pos_dev.x)
                );
            }

            let _ = writeln!(
                self.out,
                "textLength=\"{:.*}\" font-size=\"{:.*}\" lengthAdjust=\"spacingAndGlyphs\"\n\
text-anchor=\"{}\" opacity=\"0\" stroke-opacity=\"0\">{}</text>",
                self.precision,
                sz_dev.x,
                self.precision,
                sz_dev.y,
                hjust,
                xml_esc(text, false)
            );

            if !orient.is_zero() {
                let _ = writeln!(self.out, "</g>");
            }
        }

        // Output the text again as graphics with a <desc> tag
        {
            let _ = writeln!(
                self.out,
                "<g class=\"stroked-text\"><desc>{}</desc>",
                xml_esc(text, false)
            );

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
                None,
            );

            let _ = write!(self.out, "</g>");
        }
    }

    /// `SVG_PLOTTER::PlotText` (`SVG_plotter.cpp:957`).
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
        let mut size = attributes.size;

        if attributes.mirrored {
            size.x = -size.x;
        }

        self.text(
            pos,
            color,
            text,
            attributes.angle,
            size,
            attributes.halign,
            attributes.valign,
            attributes.stroke_width,
            attributes.italic,
            attributes.bold,
            attributes.multiline,
            font,
            font_metrics,
            data,
        );
    }

    // PSLIKE pad flashes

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

// `ANGLE_0` is used by the arc mirror logic via comparisons in the C++; keep
// the import used.
#[allow(unused)]
const _: EdaAngle = ANGLE_0;
