//! `PLOTTER` base engine — port of `include/plotters/plotter.h` and
//! `common/plotters/plotter.cpp`.
//!
//! The C++ abstract base class maps to the [`Plotter`] trait: pure-virtual
//! methods are required methods, the virtual methods with shared
//! implementations are provided methods, and the protected data members live
//! in [`PlotterState`] (accessible through `state()` / `state_mut()`).

use std::sync::OnceLock;

use kicad_core::kiround;
use kicad_font::font::{text_style, Font, TextStyleFlags};
use kicad_font::glyph::Glyph;
use kicad_font::gr_text::get_pen_size_for_bold;
use kicad_font::stroke_font::StrokeFont;
use kicad_font::text_attributes::{GrTextHAlign, GrTextVAlign, TextAttributes};
use kicad_font::FontMetrics;
use kicad_math::trigo::{calc_arc_center_d, rotate_point};
use kicad_math::{
    Box2I, EdaAngle, ShapeLineChain, ShapePolySet, Vector2D, Vector2I, ANGLE_0, ANGLE_90,
    ANGLE_180,
};

use crate::page_info::PageInfo;
use crate::types::{
    Color4D, FillType, LineStyle, PlotData, PlotFormat, PlotTextMode, RenderSettings,
    DO_NOT_SET_LINE_WIDTH, USE_DEFAULT_LINE_WIDTH,
};

/// Shared (protected, in C++) plotter state — `plotter.h:687`.
#[derive(Debug, Clone)]
pub struct PlotterState {
    /// Plot scale - chosen by the user.
    pub plot_scale: f64,
    /// Caller scale: how many IUs in a decimil.
    pub ius_per_decimil: f64,
    /// Device scale (from IUs to plotter device units).
    pub iu_per_device_unit: f64,
    /// Plot offset (in IUs).
    pub plot_offset: Vector2I,
    /// Plot mirror option.
    pub plot_mirror: bool,
    /// True to mirror horizontally (else vertically).
    pub mirror_is_horizontal: bool,
    /// True if the Y axis is top to bottom (SVG).
    pub yaxis_reversed: bool,
    /// True to plot in color, otherwise black & white.
    pub color_mode: bool,
    /// True to generate a negative image.
    pub negative_mode: bool,
    pub current_pen_width: i32,
    /// Current pen state: 'U', 'D' or 'Z'.
    pub pen_state: u8,
    /// Last pen position; -1,-1 when pen is at rest.
    pub pen_lastpos: Vector2I,
    pub creator: String,
    pub filename: String,
    pub title: String,
    pub author: String,
    pub subject: String,
    pub page_info: PageInfo,
    /// Paper size in IU.
    pub paper_size: Vector2I,
    /// Extra header lines (`m_headerExtraLines`).
    pub header_extra_lines: Vec<String>,
    pub render_settings: RenderSettings,
    /// Current layer id (`m_layer`); plain integer stand-in for PCB_LAYER_ID.
    pub layer: i32,
    /// `m_layersToExport`.
    pub layers_to_export: Vec<(i32, String)>,
}

impl Default for PlotterState {
    /// `PLOTTER::PLOTTER` (`plotter.cpp:48`).
    fn default() -> Self {
        PlotterState {
            plot_scale: 1.0,
            ius_per_decimil: 1.0,
            iu_per_device_unit: 1.0,
            plot_offset: Vector2I::new(0, 0),
            plot_mirror: false,
            mirror_is_horizontal: true,
            yaxis_reversed: false,
            color_mode: false,
            negative_mode: false,
            current_pen_width: -1, // To-be-set marker
            pen_state: b'Z',       // End-of-path idle
            pen_lastpos: Vector2I::new(0, 0),
            creator: String::new(),
            filename: String::new(),
            title: String::new(),
            author: String::new(),
            subject: String::new(),
            page_info: PageInfo::default(),
            paper_size: Vector2I::new(0, 0),
            header_extra_lines: Vec::new(),
            render_settings: RenderSettings::default(),
            layer: -1, // UNDEFINED_LAYER
            layers_to_export: Vec::new(),
        }
    }
}

impl PlotterState {
    /// `PLOTTER::userToDeviceCoordinates` (`plotter.cpp:93`).
    pub fn user_to_device_coordinates(&self, coordinate: Vector2I) -> Vector2D {
        let pos = coordinate - self.plot_offset;

        let mut x = pos.x as f64 * self.plot_scale;
        let mut y = self.paper_size.y as f64 - pos.y as f64 * self.plot_scale;

        if self.plot_mirror {
            if self.mirror_is_horizontal {
                x = self.paper_size.x as f64 - pos.x as f64 * self.plot_scale;
            } else {
                y = pos.y as f64 * self.plot_scale;
            }
        }

        if self.yaxis_reversed {
            y = self.paper_size.y as f64 - y;
        }

        x *= self.iu_per_device_unit;
        y *= self.iu_per_device_unit;

        Vector2D::new(x, y)
    }

    /// `PLOTTER::userToDeviceSize( const VECTOR2I& )` (`plotter.cpp:118`).
    pub fn user_to_device_size_v(&self, size: Vector2I) -> Vector2D {
        Vector2D::new(
            size.x as f64 * self.plot_scale * self.iu_per_device_unit,
            size.y as f64 * self.plot_scale * self.iu_per_device_unit,
        )
    }

    /// `PLOTTER::userToDeviceSize( double )` (`plotter.cpp:125`).
    pub fn user_to_device_size(&self, size: f64) -> f64 {
        size * self.plot_scale * self.iu_per_device_unit
    }
}

/// The default stroke font used when the caller does not pass one
/// (`KIFONT::FONT::GetFont` with an empty name).
pub fn default_stroke_font() -> &'static StrokeFont {
    static FONT: OnceLock<StrokeFont> = OnceLock::new();
    FONT.get_or_init(|| {
        // load_font("") always succeeds (it loads the embedded newstroke
        // font); this is not reachable from untrusted input.
        #[allow(clippy::expect_used)]
        StrokeFont::load_font("").expect("embedded newstroke font is always loadable")
    })
}

/// `PLOTTER::MARKER_COUNT`: shape count for `marker()`.
pub const MARKER_COUNT: usize = 58;

/// Base plotter engine trait. General rule: all the interface with the
/// caller is done in IU, the IU size is specified with `set_viewport`.
pub trait Plotter {
    fn state(&self) -> &PlotterState;
    fn state_mut(&mut self) -> &mut PlotterState;

    /// `GetPlotterType`.
    fn plotter_type(&self) -> PlotFormat;

    /// `StartPlot`.
    fn start_plot(&mut self, page_number: &str) -> bool;

    /// `EndPlot`.
    fn end_plot(&mut self) -> bool;

    /// `SetCurrentLineWidth`; width is specified in IUs.
    fn set_current_line_width(&mut self, width: i32, data: Option<&PlotData>);

    /// `GetCurrentLineWidth`.
    fn get_current_line_width(&self) -> i32 {
        self.state().current_pen_width
    }

    /// `SetColor`.
    fn set_color(&mut self, color: Color4D);

    /// `SetDash`.
    fn set_dash(&mut self, line_width: i32, line_style: LineStyle);

    /// `SetViewport`: plot offset and scaling for the current plot.
    fn set_viewport(&mut self, offset: Vector2I, ius_per_decimil: f64, scale: f64, mirror: bool);

    /// `OpenFile` — record the output file name.  This port keeps the output
    /// in memory, so no file is created; the name is used in headers.
    fn open_file(&mut self, full_filename: &str) -> bool {
        self.state_mut().filename = full_filename.to_owned();
        true
    }

    /// `GetIUsPerDecimil`.
    fn get_ius_per_decimil(&self) -> f64 {
        self.state().ius_per_decimil
    }

    /// `GetPlotterArcLowDef` (`plotter.h:274`).
    fn get_plotter_arc_low_def(&self) -> i32 {
        (self.state().ius_per_decimil * 8.0) as i32
    }

    /// `GetPlotterArcHighDef` (`plotter.h:275`).
    fn get_plotter_arc_high_def(&self) -> i32 {
        (self.state().ius_per_decimil * 2.0) as i32
    }

    // ------------------------------------------------------------------
    // Low level primitives
    // ------------------------------------------------------------------

    /// `Rect`.
    fn rect(&mut self, p1: Vector2I, p2: Vector2I, fill: FillType, width: i32, corner_radius: i32);

    /// `Circle`.
    fn circle(&mut self, pos: Vector2I, diametre: i32, fill: FillType, width: i32);

    /// `Arc( const VECTOR2D& aStart, aMid, aEnd, ... )` (`plotter.cpp:152`).
    fn arc_3pt(&mut self, start: Vector2D, mid: Vector2D, end: Vector2D, fill: FillType, width: i32) {
        let center = calc_arc_center_d(start, mid, end);

        let start_angle = EdaAngle::from_vector2d(start - center);
        let end_angle = EdaAngle::from_vector2d(end - center);

        // < 0: left, 0 : on the line, > 0 : right
        let det = (end - start).cross(mid - start);

        let cw = det <= 0.0;
        let mut angle = end_angle - start_angle;

        if cw {
            angle = angle.normalize();
        } else {
            angle = angle.normalize_negative();
        }

        let radius = (start - center).euclidean_norm();
        self.arc(center, start_angle, angle, radius, fill, width);
    }

    /// `Arc( const VECTOR2D& aCenter, ... )` (`plotter.cpp:176`).
    fn arc(
        &mut self,
        center: Vector2D,
        start_angle: EdaAngle,
        angle: EdaAngle,
        radius: f64,
        fill: FillType,
        width: i32,
    ) {
        self.poly_arc(center, start_angle, angle, radius, fill, width);
    }

    /// `PLOTTER::polyArc` (`plotter.cpp:183`): arc rendered as a polyline.
    fn poly_arc(
        &mut self,
        center: Vector2D,
        start_angle: EdaAngle,
        angle: EdaAngle,
        radius: f64,
        fill: FillType,
        width: i32,
    ) {
        base_poly_arc(self.as_plotter_mut(), center, start_angle, angle, radius, fill, width);
    }

    /// `PLOTTER::BezierCurve` (`plotter.cpp:232`): generic fallback, the
    /// curve is rendered as a polyline.
    ///
    /// NOTE(kicad parity): the C++ uses `BEZIER_POLY::GetPoly` for the
    /// flattening; this port uses a recursive de Casteljau subdivision with
    /// the same tolerance, so vertex placement can differ slightly.
    fn bezier_curve(
        &mut self,
        start: Vector2I,
        control1: Vector2I,
        control2: Vector2I,
        end: Vector2I,
        tolerance: i32,
        line_thickness: i32,
    ) {
        let mut approx: Vec<Vector2I> = Vec::new();
        flatten_cubic_bezier(
            Vector2D::new(start.x as f64, start.y as f64),
            Vector2D::new(control1.x as f64, control1.y as f64),
            Vector2D::new(control2.x as f64, control2.y as f64),
            Vector2D::new(end.x as f64, end.y as f64),
            tolerance.max(1) as f64,
            0,
            &mut approx,
        );

        self.set_current_line_width(line_thickness, None);
        self.move_to(start);

        for pt in approx {
            self.line_to(pt);
        }

        self.finish_to(end);
    }

    /// `PenTo`: moveto/lineto primitive.  `plume` is 'U' (move, pen up),
    /// 'D' (line, pen down) or 'Z' (finish/flush).
    fn pen_to(&mut self, pos: Vector2I, plume: u8);

    fn move_to(&mut self, pos: Vector2I) {
        self.pen_to(pos, b'U');
    }

    fn line_to(&mut self, pos: Vector2I) {
        self.pen_to(pos, b'D');
    }

    fn finish_to(&mut self, pos: Vector2I) {
        self.pen_to(pos, b'D');
        self.pen_to(pos, b'Z');
    }

    fn pen_finish(&mut self) {
        // The point is not important with Z motion
        self.pen_to(Vector2I::new(0, 0), b'Z');
    }

    /// `PlotPoly( const std::vector<VECTOR2I>&, ... )`.
    fn plot_poly(
        &mut self,
        corner_list: &[Vector2I],
        fill: FillType,
        width: i32,
        data: Option<&PlotData>,
    );

    /// `PlotPoly( const SHAPE_LINE_CHAIN&, ... )` (`plotter.cpp:631`).
    fn plot_poly_chain(
        &mut self,
        line_chain: &ShapeLineChain,
        fill: FillType,
        width: i32,
        data: Option<&PlotData>,
    ) {
        base_plot_poly_chain(self.as_plotter_mut(), line_chain, fill, width, data);
    }

    // ------------------------------------------------------------------
    // Higher level primitives -- can be drawn as line, sketch or 'filled'
    // ------------------------------------------------------------------

    /// `PLOTTER::ThickSegment` (`plotter.cpp:540`).
    fn thick_segment(&mut self, start: Vector2I, end: Vector2I, width: i32, data: Option<&PlotData>) {
        base_thick_segment(self.as_plotter_mut(), start, end, width, data);
    }

    /// `PLOTTER::ThickArc` (`plotter.cpp:575`).
    fn thick_arc(
        &mut self,
        centre: Vector2D,
        start_angle: EdaAngle,
        angle: EdaAngle,
        radius: f64,
        width: i32,
        data: Option<&PlotData>,
    ) {
        base_thick_arc(self.as_plotter_mut(), centre, start_angle, angle, radius, width, data);
    }

    /// `PLOTTER::ThickRect` (`plotter.cpp:607`).
    fn thick_rect(&mut self, p1: Vector2I, p2: Vector2I, width: i32, data: Option<&PlotData>) {
        base_thick_rect(self.as_plotter_mut(), p1, p2, width, data);
    }

    /// `PLOTTER::ThickCircle` (`plotter.cpp:613`).
    fn thick_circle(&mut self, pos: Vector2I, diametre: i32, width: i32, data: Option<&PlotData>) {
        base_thick_circle(self.as_plotter_mut(), pos, diametre, width, data);
    }

    /// `PLOTTER::FilledCircle` (`plotter.cpp:619`).
    fn filled_circle(&mut self, pos: Vector2I, diametre: i32, _data: Option<&PlotData>) {
        self.circle(pos, diametre, FillType::FilledShape, 0);
    }

    /// `PLOTTER::ThickPoly` (`plotter.cpp:625`).
    fn thick_poly(&mut self, poly: &ShapePolySet, width: i32, data: Option<&PlotData>) {
        base_thick_poly(self.as_plotter_mut(), poly, width, data);
    }

    /// `PLOTTER::ThickOval` (`plotter.cpp:487`).
    fn thick_oval(
        &mut self,
        pos: Vector2I,
        a_size: Vector2I,
        a_orient: EdaAngle,
        width: i32,
        data: Option<&PlotData>,
    ) {
        self.set_current_line_width(width, data);

        let mut orient = a_orient;
        let mut size = a_size;

        if size.x > size.y {
            std::mem::swap(&mut size.x, &mut size.y);
            orient += ANGLE_90;
        }

        let deltaxy = size.y - size.x; // distance between centers of the oval
        let radius = size.x / 2;

        // Build a vertical oval shape giving the start and end points of arcs
        // and edges, and the middle point of arcs
        let half_height = deltaxy / 2;
        let mut corners = [
            Vector2I::new(-radius, -half_height),
            Vector2I::new(-radius, half_height),
            Vector2I::new(0, half_height),
            Vector2I::new(radius, half_height),
            Vector2I::new(radius, -half_height),
            Vector2I::new(0, -half_height),
        ];

        // Rotate and move to the actual position
        for corner in corners.iter_mut() {
            rotate_point(corner, orient);
            *corner += pos;
        }

        // Gen shape (2 lines and 2 180 deg arcs):
        self.move_to(corners[0]);
        self.finish_to(corners[1]);

        self.arc(
            Vector2D::new(corners[2].x as f64, corners[2].y as f64),
            -orient,
            ANGLE_180,
            radius as f64,
            FillType::NoFill,
            width,
        );

        self.move_to(corners[3]);
        self.finish_to(corners[4]);

        self.arc(
            Vector2D::new(corners[5].x as f64, corners[5].y as f64),
            -orient,
            -ANGLE_180,
            radius as f64,
            FillType::NoFill,
            width,
        );
    }

    // ------------------------------------------------------------------
    // Flash primitives
    // ------------------------------------------------------------------

    /// `FlashPadCircle`.
    fn flash_pad_circle(&mut self, pad_pos: Vector2I, diameter: i32, data: Option<&PlotData>);

    /// `FlashPadOval`.
    fn flash_pad_oval(
        &mut self,
        pad_pos: Vector2I,
        size: Vector2I,
        pad_orient: EdaAngle,
        data: Option<&PlotData>,
    );

    /// `FlashPadRect`.
    fn flash_pad_rect(
        &mut self,
        pad_pos: Vector2I,
        size: Vector2I,
        pad_orient: EdaAngle,
        data: Option<&PlotData>,
    );

    /// `FlashPadRoundRect`.
    fn flash_pad_round_rect(
        &mut self,
        pad_pos: Vector2I,
        size: Vector2I,
        corner_radius: i32,
        orient: EdaAngle,
        data: Option<&PlotData>,
    );

    /// `FlashPadCustom`.
    fn flash_pad_custom(
        &mut self,
        pad_pos: Vector2I,
        size: Vector2I,
        pad_orient: EdaAngle,
        polygons: &ShapePolySet,
        data: Option<&PlotData>,
    );

    /// `FlashPadTrapez` — `corners` are the 4 corners relative to the pad
    /// position, at orientation 0.
    fn flash_pad_trapez(
        &mut self,
        pad_pos: Vector2I,
        corners: &[Vector2I; 4],
        pad_orient: EdaAngle,
        data: Option<&PlotData>,
    );

    /// `FlashRegularPolygon`.
    fn flash_regular_polygon(
        &mut self,
        shape_pos: Vector2I,
        diameter: i32,
        corner_count: i32,
        orient: EdaAngle,
        data: Option<&PlotData>,
    );

    // ------------------------------------------------------------------
    // Text
    // ------------------------------------------------------------------

    /// `PLOTTER::Text` (`plotter.cpp:646`).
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
        base_text(
            self.as_plotter_mut(),
            pos,
            color,
            text,
            orient,
            size,
            h_justify,
            v_justify,
            pen_width,
            italic,
            bold,
            multiline_allowed,
            font,
            font_metrics,
            data,
        );
    }

    /// `PLOTTER::PlotText` (`plotter.cpp:716`).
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
        base_plot_text(self.as_plotter_mut(), pos, color, text, attributes, font, font_metrics, data);
    }

    /// Trait-object upcast helper used by provided methods that call free
    /// functions taking `&mut dyn Plotter`.
    fn as_plotter_mut(&mut self) -> &mut dyn Plotter;

    // ------------------------------------------------------------------
    // Hyperlinks / bookmarks / blocks — NOPs for most plotters
    // ------------------------------------------------------------------

    /// `HyperlinkBox`.
    fn hyperlink_box(&mut self, _box: &Box2I, _destination_url: &str) {}

    /// `HyperlinkMenu`.
    fn hyperlink_menu(&mut self, _box: &Box2I, _dest_urls: &[String]) {}

    /// `Bookmark`.
    fn bookmark(&mut self, _box: &Box2I, _name: &str, _group_name: &str) {}

    /// `SetLayerPolarity`.
    fn set_layer_polarity(&mut self, _positive: bool) {}

    /// `SetTextMode`.
    fn set_text_mode(&mut self, _mode: PlotTextMode) {}

    /// `SetGerberCoordinatesFormat`.
    fn set_gerber_coordinates_format(&mut self, _resolution: i32, _use_inches: bool) {}

    /// `SetSvgCoordinatesFormat`.
    fn set_svg_coordinates_format(&mut self, _precision: u32) {}

    /// `StartBlock`.
    fn start_block(&mut self, _data: Option<&PlotData>) {}

    /// `EndBlock`.
    fn end_block(&mut self, _data: Option<&PlotData>) {}

    // ------------------------------------------------------------------
    // Dash sizing (uses RENDER_SETTINGS)
    // ------------------------------------------------------------------

    /// `GetDotMarkLenIU` (`plotter.cpp:134`).
    fn get_dot_mark_len_iu(&self, line_width: i32) -> f64 {
        let st = self.state();
        st.user_to_device_size(st.render_settings.get_dot_length(line_width))
    }

    /// `GetDashMarkLenIU` (`plotter.cpp:140`).
    fn get_dash_mark_len_iu(&self, line_width: i32) -> f64 {
        let st = self.state();
        st.user_to_device_size(st.render_settings.get_dash_length(line_width))
    }

    /// `GetDashGapLenIU` (`plotter.cpp:146`).
    fn get_dash_gap_len_iu(&self, line_width: i32) -> f64 {
        let st = self.state();
        st.user_to_device_size(st.render_settings.get_gap_length(line_width))
    }

    // ------------------------------------------------------------------
    // Markers (used for the drill map)
    // ------------------------------------------------------------------

    /// `PLOTTER::Marker` (`plotter.cpp:365`).
    fn marker(&mut self, position: Vector2I, diametre: i32, shape_id: u32) {
        let radius = diametre / 2;

        // Bit order:  O Square Lozenge - | \ /  (octal constants in the C++)
        const MARKER_PATTERNS: [u8; MARKER_COUNT] = [
            0o003, 0o100, 0o014, 0o040, 0o020, // simple shapes
            0o103, 0o017, 0o043, 0o023, 0o114, 0o140, 0o120, 0o054, 0o034, 0o060,
            0o117, 0o143, 0o123, 0o057, 0o037, 0o063, 0o154, 0o134, 0o074,
            0o174, 0o163, 0o157, 0o137, 0o077,
            0o177,
            0o110, 0o104, 0o101, 0o050, 0o044, 0o041, 0o030, 0o024, 0o021, 0o150,
            0o144, 0o141, 0o130, 0o124, 0o121, 0o070, 0o064, 0o061, 0o170, 0o164,
            0o161,
            0o102, 0o042, 0o022, 0o142, 0o122, 0o062, 0o162,
        ];

        if shape_id as usize >= MARKER_COUNT {
            // Fallback shape
            self.marker_circle(position, radius);
        } else {
            // Decode the pattern and draw the corresponding parts
            let pat = MARKER_PATTERNS[shape_id as usize];

            if pat & 0o001 != 0 {
                self.marker_slash(position, radius);
            }
            if pat & 0o002 != 0 {
                self.marker_back_slash(position, radius);
            }
            if pat & 0o004 != 0 {
                self.marker_v_bar(position, radius);
            }
            if pat & 0o010 != 0 {
                self.marker_h_bar(position, radius);
            }
            if pat & 0o020 != 0 {
                self.marker_lozenge(position, radius);
            }
            if pat & 0o040 != 0 {
                self.marker_square(position, radius);
            }
            if pat & 0o100 != 0 {
                self.marker_circle(position, radius);
            }
        }
    }

    /// `PLOTTER::markerSquare` (`plotter.cpp:276`).
    fn marker_square(&mut self, position: Vector2I, radius: i32) {
        // NOTE(kicad parity): the C++ divides by the literal 1.4142.
        #[allow(clippy::approx_constant)]
        const SQRT2_APPROX: f64 = 1.4142;
        let r = kiround(radius as f64 / SQRT2_APPROX);
        let corner_list = [
            Vector2I::new(position.x + r, position.y + r),
            Vector2I::new(position.x + r, position.y - r),
            Vector2I::new(position.x - r, position.y - r),
            Vector2I::new(position.x - r, position.y + r),
            Vector2I::new(position.x + r, position.y + r),
        ];

        let width = self.get_current_line_width();
        self.plot_poly(&corner_list, FillType::NoFill, width, None);
    }

    /// `PLOTTER::markerCircle` (`plotter.cpp:304`).
    fn marker_circle(&mut self, position: Vector2I, radius: i32) {
        let width = self.get_current_line_width();
        self.circle(position, radius * 2, FillType::NoFill, width);
    }

    /// `PLOTTER::markerLozenge` (`plotter.cpp:310`).
    fn marker_lozenge(&mut self, position: Vector2I, radius: i32) {
        let corner_list = [
            Vector2I::new(position.x, position.y + radius),
            Vector2I::new(position.x + radius, position.y),
            Vector2I::new(position.x, position.y - radius),
            Vector2I::new(position.x - radius, position.y),
            Vector2I::new(position.x, position.y + radius),
        ];

        let width = self.get_current_line_width();
        self.plot_poly(&corner_list, FillType::NoFill, width, None);
    }

    /// `PLOTTER::markerHBar` (`plotter.cpp:337`).
    fn marker_h_bar(&mut self, pos: Vector2I, radius: i32) {
        self.move_to(Vector2I::new(pos.x - radius, pos.y));
        self.finish_to(Vector2I::new(pos.x + radius, pos.y));
    }

    /// `PLOTTER::markerSlash` (`plotter.cpp:344`).
    fn marker_slash(&mut self, pos: Vector2I, radius: i32) {
        self.move_to(Vector2I::new(pos.x - radius, pos.y - radius));
        self.finish_to(Vector2I::new(pos.x + radius, pos.y + radius));
    }

    /// `PLOTTER::markerBackSlash` (`plotter.cpp:351`).
    fn marker_back_slash(&mut self, pos: Vector2I, radius: i32) {
        self.move_to(Vector2I::new(pos.x + radius, pos.y - radius));
        self.finish_to(Vector2I::new(pos.x - radius, pos.y + radius));
    }

    /// `PLOTTER::markerVBar` (`plotter.cpp:358`).
    fn marker_v_bar(&mut self, pos: Vector2I, radius: i32) {
        self.move_to(Vector2I::new(pos.x, pos.y - radius));
        self.finish_to(Vector2I::new(pos.x, pos.y + radius));
    }
}

/// `PLOTTER::ThickSegment` (`plotter.cpp:540`) — base implementation, also
/// called by overriding plotters.
pub fn base_thick_segment(
    plotter: &mut dyn Plotter,
    start: Vector2I,
    end: Vector2I,
    width: i32,
    data: Option<&PlotData>,
) {
    if start == end {
        // The width parameter doubles as a sentinel. DO_NOT_SET_LINE_WIDTH
        // means the caller already configured the pen so we use the live pen
        // width as the diameter.  USE_DEFAULT_LINE_WIDTH must be resolved
        // through set_current_line_width.
        let mut diameter = width;

        if width == USE_DEFAULT_LINE_WIDTH {
            plotter.set_current_line_width(width, data);
            diameter = plotter.get_current_line_width();
        } else if width == DO_NOT_SET_LINE_WIDTH {
            diameter = plotter.get_current_line_width();
        }

        if diameter < 0 {
            // wxCHECK2_MSG: unresolved line width sentinel
            return;
        }

        plotter.circle(start, diameter, FillType::FilledShape, 0);
    } else {
        plotter.set_current_line_width(width, None);
        plotter.move_to(start);
        plotter.finish_to(end);
    }
}

/// `PLOTTER::ThickArc` (`plotter.cpp:575`) — base implementation.
pub fn base_thick_arc(
    plotter: &mut dyn Plotter,
    centre: Vector2D,
    start_angle: EdaAngle,
    angle: EdaAngle,
    radius: f64,
    width: i32,
    _data: Option<&PlotData>,
) {
    plotter.arc(centre, start_angle, angle, radius, FillType::NoFill, width);
}

/// `PLOTTER::ThickRect` (`plotter.cpp:607`) — base implementation.
pub fn base_thick_rect(
    plotter: &mut dyn Plotter,
    p1: Vector2I,
    p2: Vector2I,
    width: i32,
    _data: Option<&PlotData>,
) {
    plotter.rect(p1, p2, FillType::NoFill, width, 0);
}

/// `PLOTTER::ThickCircle` (`plotter.cpp:613`) — base implementation.
pub fn base_thick_circle(
    plotter: &mut dyn Plotter,
    pos: Vector2I,
    diametre: i32,
    width: i32,
    _data: Option<&PlotData>,
) {
    plotter.circle(pos, diametre, FillType::NoFill, width);
}

/// `PLOTTER::ThickPoly` (`plotter.cpp:625`) — base implementation.
pub fn base_thick_poly(
    plotter: &mut dyn Plotter,
    poly: &ShapePolySet,
    width: i32,
    data: Option<&PlotData>,
) {
    let outline = poly.outline(0).clone();
    plotter.plot_poly_chain(&outline, FillType::NoFill, width, data);
}

/// `PLOTTER::PlotPoly( const SHAPE_LINE_CHAIN&, ... )` (`plotter.cpp:631`)
/// — base implementation.
pub fn base_plot_poly_chain(
    plotter: &mut dyn Plotter,
    line_chain: &ShapeLineChain,
    fill: FillType,
    width: i32,
    data: Option<&PlotData>,
) {
    let mut corner_list: Vec<Vector2I> = Vec::with_capacity(line_chain.point_count() as usize);

    for ii in 0..line_chain.point_count() {
        corner_list.push(line_chain.cpoint(ii));
    }

    if line_chain.is_closed() && !corner_list.is_empty() && corner_list.first() != corner_list.last()
    {
        corner_list.push(line_chain.cpoint(0));
    }

    plotter.plot_poly(&corner_list, fill, width, data);
}

/// `PLOTTER::polyArc` (`plotter.cpp:183`) — base implementation.
pub fn base_poly_arc(
    plotter: &mut dyn Plotter,
    center: Vector2D,
    a_start_angle: EdaAngle,
    a_angle: EdaAngle,
    radius: f64,
    fill: FillType,
    width: i32,
) {
    let mut start_angle = a_start_angle;
    let mut end_angle = start_angle + a_angle;
    let delta = EdaAngle::from_degrees(5.0); // increment to draw arc
    let sign = 1.0;

    if a_angle < ANGLE_0 {
        std::mem::swap(&mut start_angle, &mut end_angle);
    }

    plotter.set_current_line_width(width, None);

    let start = Vector2I::new(
        kiround(center.x + radius * start_angle.cos()),
        kiround(center.y + sign * radius * start_angle.sin()),
    );

    if fill != FillType::NoFill {
        plotter.move_to(Vector2I::new(kiround(center.x), kiround(center.y)));
        plotter.line_to(start);
    } else {
        plotter.move_to(start);
    }

    let mut ii = start_angle + delta;

    while ii < end_angle {
        let end = Vector2I::new(
            kiround(center.x + radius * ii.cos()),
            kiround(center.y + sign * radius * ii.sin()),
        );
        plotter.line_to(end);
        ii += delta;
    }

    let end = Vector2I::new(
        kiround(center.x + radius * end_angle.cos()),
        kiround(center.y + sign * radius * end_angle.sin()),
    );

    if fill != FillType::NoFill {
        plotter.line_to(end);
        plotter.finish_to(Vector2I::new(kiround(center.x), kiround(center.y)));
    } else {
        plotter.finish_to(end);
    }
}

/// `PLOTTER::Text` (`plotter.cpp:646`) — base implementation.
///
/// NOTE(kicad parity): the C++ runs the text through `EXPRESSION_EVALUATOR`
/// when it contains `@{`; this port plots the text as given.
#[allow(clippy::too_many_arguments)]
pub fn base_text(
    plotter: &mut dyn Plotter,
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
    _multiline_allowed: bool,
    font: Option<&dyn Font>,
    font_metrics: &FontMetrics,
    data: Option<&PlotData>,
) {
    plotter.set_color(color);

    let mut pen_width = pen_width;

    if pen_width == 0 && bold {
        // Use default values if aPenWidth == 0
        pen_width = get_pen_size_for_bold(size.x.min(size.y));
    }

    if pen_width < 0 {
        pen_width = -pen_width;
    }

    let mut attributes = TextAttributes {
        angle: orient,
        stroke_width: pen_width,
        italic,
        bold,
        halign: h_justify,
        valign: v_justify,
        size,
        ..TextAttributes::default()
    };

    // if size.x is < 0, the text is mirrored (we have no other param to know
    // a text is mirrored)
    if attributes.size.x < 0 {
        attributes.size.x = -attributes.size.x;
        attributes.mirrored = true;
    }

    let font: &dyn Font = font.unwrap_or_else(|| default_stroke_font() as &dyn Font);

    draw_text_with_font(plotter, font, text, pos, &attributes, font_metrics, data, true);
}

/// `PLOTTER::PlotText` (`plotter.cpp:716`) — base implementation.
#[allow(clippy::too_many_arguments)]
pub fn base_plot_text(
    plotter: &mut dyn Plotter,
    pos: Vector2I,
    color: Color4D,
    text: &str,
    attributes: &TextAttributes,
    font: Option<&dyn Font>,
    font_metrics: &FontMetrics,
    data: Option<&PlotData>,
) {
    let mut attributes = attributes.clone();
    let mut pen_width = attributes.stroke_width;

    plotter.set_color(color);
    plotter.set_current_line_width(pen_width, data);

    if pen_width == 0 && attributes.bold {
        // Use default values if aPenWidth == 0
        pen_width = get_pen_size_for_bold(attributes.size.x.min(attributes.size.y));
    }

    if pen_width < 0 {
        pen_width = -pen_width;
    }

    attributes.stroke_width = pen_width;

    let font: &dyn Font = font.unwrap_or_else(|| default_stroke_font() as &dyn Font);

    draw_text_with_font(plotter, font, text, pos, &attributes, font_metrics, data, false);
}

/// Recursive adaptive flattening of a cubic bezier (stand-in for
/// `BEZIER_POLY::GetPoly`).  Appends intermediate points only (not the
/// endpoints).
fn flatten_cubic_bezier(
    p0: Vector2D,
    p1: Vector2D,
    p2: Vector2D,
    p3: Vector2D,
    tolerance: f64,
    depth: u32,
    out: &mut Vec<Vector2I>,
) {
    // Flatness test: max distance of control points from the chord.
    let d1 = point_line_distance(p1, p0, p3);
    let d2 = point_line_distance(p2, p0, p3);

    if depth >= 16 || d1.max(d2) <= tolerance {
        return;
    }

    // de Casteljau split at t = 0.5
    let p01 = (p0 + p1) * 0.5;
    let p12 = (p1 + p2) * 0.5;
    let p23 = (p2 + p3) * 0.5;
    let p012 = (p01 + p12) * 0.5;
    let p123 = (p12 + p23) * 0.5;
    let mid = (p012 + p123) * 0.5;

    flatten_cubic_bezier(p0, p01, p012, mid, tolerance, depth + 1, out);
    out.push(Vector2I::new(kiround(mid.x), kiround(mid.y)));
    flatten_cubic_bezier(mid, p123, p23, p3, tolerance, depth + 1, out);
}

/// `VECTOR2I( VECTOR2D )` casting constructor: truncation with clamping
/// (`vector2d.h:88`).
fn vector2d_to_i_cast(p: Vector2D) -> Vector2I {
    let min = i32::MIN as f64;
    let max = i32::MAX as f64;
    Vector2I::new(p.x.clamp(min, max) as i32, p.y.clamp(min, max) as i32)
}

fn point_line_distance(p: Vector2D, a: Vector2D, b: Vector2D) -> f64 {
    let ab = b - a;
    let len = ab.euclidean_norm();

    if len < 1e-9 {
        return (p - a).euclidean_norm();
    }

    ((p - a).cross(ab) / len).abs()
}

/// `KIFONT::FONT::Draw` + `CALLBACK_GAL::DrawGlyph` equivalent
/// (`common/font/font.cpp:250`, `common/callback_gal.cpp:33`): lay out the
/// (possibly multi-line, marked-up) text and emit the glyphs through the
/// plotter pen / polygon API.
///
/// `set_width_per_stroke` mirrors the difference between `PLOTTER::Text`
/// (stroke callback calls `SetCurrentLineWidth(aPenWidth)`) and
/// `PLOTTER::PlotText` (width set once by the caller).
#[allow(clippy::too_many_arguments)]
pub fn draw_text_with_font(
    plotter: &mut dyn Plotter,
    font: &dyn Font,
    text: &str,
    position: Vector2I,
    attrs: &TextAttributes,
    metrics: &FontMetrics,
    data: Option<&PlotData>,
    set_width_per_stroke: bool,
) {
    if text.is_empty() {
        return;
    }

    let line_positions = font.get_line_positions(text, position, attrs, metrics);

    let mut text_style: TextStyleFlags = 0;

    if attrs.italic {
        text_style |= text_style::ITALIC;
    }

    if attrs.underlined {
        text_style |= text_style::UNDERLINE;
    }

    let pen_width = attrs.stroke_width;

    for (i, line) in line_positions.lines.iter().enumerate() {
        let mut glyphs: Vec<Glyph> = Vec::new();

        font.draw_markup(
            None,
            Some(&mut glyphs),
            line,
            line_positions.positions[i],
            attrs.size,
            attrs.angle,
            attrs.mirrored,
            position,
            text_style,
            metrics,
        );

        for glyph in &glyphs {
            match glyph {
                Glyph::Stroke(stroke) => {
                    for point_list in stroke.strokes() {
                        for w in point_list.windows(2) {
                            if set_width_per_stroke {
                                plotter.set_current_line_width(pen_width, data);
                            }

                            // NOTE(kicad parity): the C++ stroke callback
                            // receives VECTOR2I built from the glyph's
                            // VECTOR2D points via the VECTOR2 casting
                            // constructor, which truncates (vector2d.h:88),
                            // not KiROUND.
                            plotter.move_to(vector2d_to_i_cast(w[0]));
                            plotter.line_to(vector2d_to_i_cast(w[1]));
                            plotter.pen_finish();
                        }
                    }
                }
                Glyph::Outline(outline) => {
                    let mut poly = outline.poly.clone();

                    if poly.outline_count() > 0 && poly.hole_count(0) > 0 {
                        poly.fracture(false);
                    }

                    for ii in 0..poly.outline_count() {
                        let chain = poly.outline(ii).clone();
                        plotter.plot_poly_chain(&chain, FillType::FilledShape, 0, data);
                    }
                }
            }
        }
    }
}

/// `GRTextWidth` (`common/gr_text.cpp`): width of a single-line text.
pub fn gr_text_width(
    text: &str,
    font: &dyn Font,
    size: Vector2I,
    thickness: i32,
    bold: bool,
    italic: bool,
    metrics: &FontMetrics,
) -> i32 {
    font.string_boundary_limits(text, size, thickness, bold, italic, metrics).x
}

/// `GetDefaultPlotExtension` (`common/plotters/common_plot_functions.cpp`).
pub fn get_default_plot_extension(format: PlotFormat) -> &'static str {
    match format {
        PlotFormat::Dxf => "dxf",
        PlotFormat::Post => "ps",
        PlotFormat::Pdf => "pdf",
        PlotFormat::Hpgl => "", // wxFAIL in the C++ (HPGL had "plt" historically)
        PlotFormat::Gerber => "gbr",
        PlotFormat::Svg => "svg",
        PlotFormat::Png => "png",
    }
}
