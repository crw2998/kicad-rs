//! CPU raster backend — port of `CAIRO_GAL_BASE` / `CAIRO_GAL`
//! (`common/gal/cairo/cairo_gal.cpp`, `include/gal/cairo/cairo_gal.h`) on
//! `tiny-skia`.
//!
//! One premultiplied-RGBA8 pixmap per Cairo surface: a *screen* pixmap (the
//! `m_bitmapBuffer` the wx window blits) plus three compositor buffers
//! (main / overlay / temp, created in that order like
//! `CAIRO_GAL::setCompositor`, cairo_gal.cpp:1734-1747). `end_drawing`
//! over-blends main then overlay onto the screen and blits the cursor,
//! matching `CAIRO_GAL::EndDrawing` (cairo_gal.cpp:1518-1568).
//!
//! Deviations from the C++ (each documented in COVERAGE.md):
//! - Groups are recorded as *world-space* GAL commands and replayed through
//!   the normal draw paths. The C++ VM stores device-space cairo paths — but
//!   its recorder is broken in current master (`flushPath()` consumes the
//!   path before `storePath()` copies it, so the stored paths are empty),
//!   and pcbnew never uses groups on the Cairo canvas anyway
//!   (`pcb_draw_panel_gal.cpp:675` maps every layer to `TARGET_NONCACHED`
//!   for non-OpenGL backends). We port the *intended* display-list
//!   semantics, which is also what the OpenGL GAL implements and what the
//!   M3 WebGL2 backend will need.
//! - The compositor is always valid (no deferred `setCompositor()`), so
//!   `set_target` before the first `begin_drawing` works instead of being
//!   silently ignored.

pub mod cairo_matrix;
pub mod compositor;
mod cairo_stroke;
mod mono_fill;
pub mod path;
mod tor_fill;

use std::collections::BTreeMap;

use kicad_font::Glyph;
use kicad_math::trigo::rotate_point_d;
use kicad_math::{EdaAngle, ShapeLineChain, ShapePolySet, Vector2D, Vector2I};
use kicad_settings::color4d::Color4d;
use tiny_skia::{
    BlendMode, FillRule, LineCap, LineJoin, Paint, Pixmap, PremultipliedColorU8, Shader, Stroke,
    Transform,
};

use crate::cursor::cursor_blit;
use crate::definitions::RenderTarget;
use crate::gal::{Gal, GalError};
use crate::gal_display_options::GalDisplayOptions;
use crate::matrix3x3::Matrix3x3D;
use crate::state::GalState;

use cairo_matrix::CairoMatrix;
use compositor::Compositor;
use path::DevicePath;

/// The pixel-convention knobs T1 parity depends on. Defaults are the exact
/// Cairo-GAL behavior; the M1 painter agent tunes these against real
/// captures.
#[derive(Debug, Clone, PartialEq)]
pub struct PixelConventions {
    /// Snap device-space path coordinates to the pixel grid before building
    /// paths (`CAIRO_GAL_BASE::roundp`, cairo_gal.cpp:186-198). Odd-width
    /// strokes snap to pixel centers (`floor(x+0.5)+0.5`), even-width ones to
    /// pixel edges (`floor(x+0.5)`).
    pub snap_to_pixel_grid: bool,
    /// The half-pixel offset added for odd line widths / radii — the
    /// "+0.5" in `roundp` (cairo samples pixel centers at x+0.5).
    pub odd_width_center_offset: f64,
    /// Minimum stroke width in device pixels. `syncLineWidth`
    /// (cairo_gal.cpp:215-236) clamps `w <= 1.0` to exactly 1.0 *and*
    /// switches caps/joins to butt/miter for such hairlines.
    pub min_line_width_px: f64,
    /// Arc-to-Bézier flattening tolerance in device pixels; cairo's default
    /// gstate tolerance is 0.1 and the GAL never changes it
    /// (`cairo-arc.c::_arc_segments_needed`; the GAL contexts keep an
    /// identity CTM so tolerance is in device units). Cubic Béziers
    /// (`draw_curve`) are handed to the rasterizer whole, as in cairo.
    pub arc_tolerance_px: f64,
    /// Stroke miter limit; cairo's default is 10.0 (tiny-skia's is 4.0, so
    /// this must be set explicitly).
    pub miter_limit: f64,
}

impl Default for PixelConventions {
    fn default() -> Self {
        PixelConventions {
            snap_to_pixel_grid: true,
            odd_width_center_offset: 0.5,
            min_line_width_px: 1.0,
            arc_tolerance_px: 0.1,
            miter_limit: 10.0,
        }
    }
}

/// Which surface `m_currentContext` points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SurfaceSel {
    /// The screen surface (`m_context`) — current between `initSurface` and
    /// the compositor's first `SetBuffer`.
    Screen,
    /// The compositor's currently selected buffer.
    Buffer,
}

/// Recorded group command (`CAIRO_GAL_BASE::GROUP_ELEMENT`, but with
/// world-space primitives instead of baked device paths — see module docs).
#[derive(Debug, Clone)]
enum GroupCommand {
    /// `CMD_SET_FILL`
    SetFill(bool),
    /// `CMD_SET_STROKE`
    SetStroke(bool),
    /// `CMD_SET_FILLCOLOR`
    SetFillColor(Color4d),
    /// `CMD_SET_STROKECOLOR`
    SetStrokeColor(Color4d),
    /// `CMD_SET_LINE_WIDTH`
    SetLineWidth(f32),
    /// `CMD_ROTATE`
    Rotate(f64),
    /// `CMD_TRANSLATE`
    Translate(Vector2D),
    /// `CMD_SCALE`
    Scale(Vector2D),
    /// `CMD_SAVE`
    Save,
    /// `CMD_RESTORE`
    Restore,
    /// `CMD_STROKE_PATH` / `CMD_FILL_PATH` equivalent: a primitive replayed
    /// through the regular draw path.
    Primitive(Primitive),
}

#[derive(Debug, Clone)]
enum Primitive {
    Line { start: Vector2D, end: Vector2D },
    Segment { start: Vector2D, end: Vector2D, width: f64 },
    Circle { center: Vector2D, radius: f64 },
    Arc { center: Vector2D, radius: f64, start_angle: EdaAngle, angle: EdaAngle },
    ArcSegment {
        center: Vector2D,
        radius: f64,
        start_angle: EdaAngle,
        angle: EdaAngle,
        width: f64,
    },
    Ellipse { center: Vector2D, major: f64, minor: f64, rotation: EdaAngle },
    EllipseArc {
        center: Vector2D,
        major: f64,
        minor: f64,
        rotation: EdaAngle,
        start_angle: EdaAngle,
        end_angle: EdaAngle,
    },
    Rectangle { start: Vector2D, end: Vector2D },
    /// Any polyline/polygon path (`drawPoly` in the C++ handles both).
    Poly(Vec<Vector2D>),
    Curve { start: Vector2D, a: Vector2D, b: Vector2D, end: Vector2D },
}

/// The CPU raster GAL (`CAIRO_GAL` minus the wx plumbing).
pub struct RasterGal {
    state: GalState,
    /// The documented pixel-convention knobs (public: the painter/parity rig
    /// tunes them).
    pub conventions: PixelConventions,

    screen: Pixmap,
    compositor: Compositor,
    main_buffer: u32,
    overlay_buffer: u32,
    temp_buffer: u32,
    current_target: RenderTarget,
    surface_sel: SurfaceSel,
    /// `SetNegativeDrawMode`: `CAIRO_OPERATOR_CLEAR` vs `_OVER`.
    blend: BlendMode,

    /// `m_lineWidthInPixels`
    line_width_in_pixels: f64,
    /// `m_lineWidthIsOdd`
    line_width_is_odd: bool,
    stroke_cap: LineCap,
    stroke_join: LineJoin,

    /// `m_cairoWorldScreenMatrix`
    cairo_world_screen_matrix: CairoMatrix,
    /// `m_currentXform`
    current_xform: CairoMatrix,
    /// `m_currentWorld2Screen`
    current_world2screen: CairoMatrix,
    /// `m_xformStack`
    xform_stack: Vec<CairoMatrix>,

    /// `m_isGrouping`
    is_grouping: bool,
    /// `m_groups`
    groups: BTreeMap<i32, Vec<GroupCommand>>,
    /// `m_groupCounter`
    group_counter: i32,
    /// `m_currentGroup`
    current_group: i32,

    /// Diagnostic draw trace (`KICAD_GAL_TRACE=1`), for parity debugging.
    trace: bool,
}

/// Cairo solid pattern → pixman 8-bit premultiplied source:
/// `_cairo_color_compute_shorts` (`floor(c·a·65535 + 0.5)`) narrowed by
/// pixman's `>> 8` (truncation, `pixman_color_to_pixel`). NOTE the low-byte
/// truncation: `round(c·a·255)` disagrees on some near-zero channels.
fn cairo_solid_source(color: Color4d) -> (u32, u32, u32, u32) {
    #[inline]
    fn chan(v: f64) -> u32 {
        (((v * 65535.0 + 0.5).floor().clamp(0.0, 65535.0) as u32) >> 8).min(255)
    }
    (
        chan(color.r * color.a),
        chan(color.g * color.a),
        chan(color.b * color.a),
        chan(color.a),
    )
}

fn ts_color(c: Color4d) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba(
        c.r.clamp(0.0, 1.0) as f32,
        c.g.clamp(0.0, 1.0) as f32,
        c.b.clamp(0.0, 1.0) as f32,
        c.a.clamp(0.0, 1.0) as f32,
    )
    .unwrap_or(tiny_skia::Color::BLACK)
}

impl RasterGal {
    /// Create a raster GAL with the given canvas size.
    ///
    /// Mirrors `GAL::GAL` + `CAIRO_GAL_BASE::CAIRO_GAL_BASE` +
    /// `CAIRO_GAL::CAIRO_GAL` (incl. `setCompositor`), and applies the given
    /// display options once (in real KiCad the config load triggers the
    /// first `OnGalDisplayOptionsChanged` right after construction).
    pub fn new(width: u32, height: u32, options: &GalDisplayOptions) -> Result<Self, GalError> {
        let mut state = GalState::new(options.clone());
        state.screen_size = Vector2I::new(width as i32, height as i32);

        // CAIRO_GAL_BASE ctor: grid color settings are different in Cairo
        // and OpenGL (cairo_gal.cpp:70-72). COLOR4D( BLUE ) = (0, 0, 132/255).
        state.grid_color = Color4d::new(0.1, 0.1, 0.1, 0.8);
        state.axes_color = Color4d::new(0.0, 0.0, 132.0 / 255.0, 1.0);
        state.line_width = 1.0;

        let screen = Pixmap::new(width, height)
            .ok_or(GalError::SurfaceCreation { width, height })?;

        let mut compositor = Compositor::new(width, height)?;
        compositor.set_antialiasing_mode(options.antialiasing_mode);
        let main_buffer = compositor.create_buffer()?;
        let overlay_buffer = compositor.create_buffer()?;
        let temp_buffer = compositor.create_buffer()?;

        let mut gal = RasterGal {
            state,
            conventions: PixelConventions::default(),
            screen,
            compositor,
            main_buffer,
            overlay_buffer,
            temp_buffer,
            current_target: RenderTarget::Noncached,
            surface_sel: SurfaceSel::Screen,
            blend: BlendMode::SourceOver,
            line_width_in_pixels: 1.0,
            line_width_is_odd: true,
            stroke_cap: LineCap::Butt,
            stroke_join: LineJoin::Miter,
            cairo_world_screen_matrix: CairoMatrix::identity(),
            current_xform: CairoMatrix::identity(),
            current_world2screen: CairoMatrix::identity(),
            xform_stack: Vec::new(),
            is_grouping: false,
            groups: BTreeMap::new(),
            group_counter: 0,
            current_group: 0,
            trace: std::env::var_os("KICAD_GAL_TRACE").is_some(),
        };

        // First options notification (updates grid style etc. from options).
        gal.state.updated_gal_display_options();
        Ok(gal)
    }

    /// The final composited frame (valid after [`Gal::end_drawing`]).
    pub fn screen_pixmap(&self) -> &Pixmap {
        &self.screen
    }

    /// Encode the composited frame as a PNG (test/tool helper).
    pub fn encode_png(&self) -> Result<Vec<u8>, GalError> {
        self.screen
            .encode_png()
            .map_err(|e| GalError::PngEncode(e.to_string()))
    }

    /// Write the composited frame to a PNG file (test/tool helper).
    pub fn save_png(&self, path: &std::path::Path) -> Result<(), GalError> {
        let data = self.encode_png()?;
        std::fs::write(path, data).map_err(|e| GalError::PngEncode(e.to_string()))
    }

    // ------------------------------------------------------------------
    // Coordinate transforms (CAIRO_GAL_BASE::xform and friends)
    // ------------------------------------------------------------------

    /// `updateWorldScreenMatrix()` (cairo_gal.cpp:108-111).
    fn update_world_screen_matrix(&mut self) {
        self.current_world2screen =
            CairoMatrix::multiply(&self.current_xform, &self.cairo_world_screen_matrix);
    }

    /// `xform( double x, double y )` (cairo_gal.cpp:114-121).
    fn xform_xy(&self, x: f64, y: f64) -> Vector2D {
        let m = &self.current_world2screen;
        Vector2D::new(m.xx * x + m.xy * y + m.x0, m.yx * x + m.yy * y + m.y0)
    }

    /// `xform( const VECTOR2D& )`.
    fn xform_p(&self, p: Vector2D) -> Vector2D {
        self.xform_xy(p.x, p.y)
    }

    /// `xform( double x )` — scale-only transform (cairo_gal.cpp:178-183).
    fn xform_scalar(&self, x: f64) -> f64 {
        let dx = self.current_world2screen.xx * x;
        let dy = self.current_world2screen.yx * x;
        (dx * dx + dy * dy).sqrt()
    }

    /// `angle_xform( double )` (cairo_gal.cpp:130-141).
    fn angle_xform(&self, angle: f64) -> f64 {
        // Calculate rotation angle due to the rotation transform and if
        // flipped on X axis.
        let m = &self.current_world2screen;
        let mut world_rotation = -m.xy.atan2(m.xx);

        // When flipped on X axis, the rotation angle is M_PI - initial angle.
        if self.state.global_flip_x {
            world_rotation = core::f64::consts::PI - world_rotation;
        }

        // Rust's `%` on f64 is fmod (result keeps the dividend's sign).
        (angle + world_rotation) % (2.0 * core::f64::consts::PI)
    }

    /// `arc_angles_xform_and_normalize` (cairo_gal.cpp:144-175).
    fn arc_angles_xform_and_normalize(&self, start_angle: &mut f64, end_angle: &mut f64) {
        // 360 deg arcs have a specific calculation.
        let is_360deg_arc = (*end_angle - *start_angle).abs() >= 2.0 * core::f64::consts::PI;
        let mut start = *start_angle;
        let mut end = *end_angle;

        // When the view is flipped, the coordinates are flipped by the matrix
        // transform, but arc angles need to be "flipped": M_PI - angle.
        if self.state.global_flip_x {
            start = core::f64::consts::PI - start;
            end = core::f64::consts::PI - end;
        }

        // Normalize arc angles (GAL::normalize — plain swap).
        if start > end {
            core::mem::swap(&mut start, &mut end);
        }

        // Now rotate the arc according to the rotation transform matrix.
        // If aStartAngle == aEndAngle + 2n*pi the transform gives equal
        // angles, so force a full circle.
        *start_angle = self.angle_xform(start);

        if is_360deg_arc {
            *end_angle = *start_angle + 2.0 * core::f64::consts::PI;
        } else {
            *end_angle = self.angle_xform(end);
        }
    }

    /// The free `roundp( double )` (cairo_gal.cpp:186-189) — always snaps to
    /// a pixel center.
    fn roundp_scalar(&self, x: f64) -> f64 {
        if !self.conventions.snap_to_pixel_grid {
            return x;
        }
        (x + 0.5).floor() + self.conventions.odd_width_center_offset
    }

    /// `CAIRO_GAL_BASE::roundp( const VECTOR2D& )` (cairo_gal.cpp:192-198).
    fn roundp_v(&self, v: Vector2D) -> Vector2D {
        if !self.conventions.snap_to_pixel_grid {
            return v;
        }
        if self.line_width_is_odd {
            Vector2D::new(
                (v.x + 0.5).floor() + self.conventions.odd_width_center_offset,
                (v.y + 0.5).floor() + self.conventions.odd_width_center_offset,
            )
        } else {
            Vector2D::new((v.x + 0.5).floor(), (v.y + 0.5).floor())
        }
    }

    /// `syncLineWidth( bool, double )` (cairo_gal.cpp:215-236).
    fn sync_line_width(&mut self, force_width: bool, width: f64) {
        let unclamped = self.xform_scalar(if force_width {
            width
        } else {
            f64::from(self.state.line_width)
        });
        let mut w = (unclamped + 0.5).floor();

        if w <= self.conventions.min_line_width_px {
            w = self.conventions.min_line_width_px;
            self.stroke_join = LineJoin::Miter;
            self.stroke_cap = LineCap::Butt;
            self.line_width_is_odd = true;
        } else {
            self.stroke_join = LineJoin::Round;
            self.stroke_cap = LineCap::Round;
            self.line_width_is_odd = (w as i64) % 2 == 1;
        }

        self.line_width_in_pixels = w;

        if self.trace {
            eprintln!(
                "GALTRACE sync force={} width={} state_w={} unclamped={:.4} w={} odd={} depth={}",
                force_width, width, self.state.line_width, unclamped, w,
                self.line_width_is_odd, self.state.layer_depth
            );
        }
    }

    // ------------------------------------------------------------------
    // Painting plumbing
    // ------------------------------------------------------------------

    fn current_surface_mut(&mut self) -> &mut Pixmap {
        match self.surface_sel {
            SurfaceSel::Screen => &mut self.screen,
            SurfaceSel::Buffer => self.compositor.current_pixmap_mut(),
        }
    }

    fn fill_device_path(&mut self, path: &tiny_skia::Path, color: Color4d) {
        // Cairo-exact fills (see mono_fill / tor_fill): geometry rasterized
        // by the ported cairo scan converters (ANTIALIAS_NONE -> mono,
        // ANTIALIAS_GOOD -> tor analytic coverage), colors composited with
        // pixman's integer OVER.
        if self.blend == BlendMode::SourceOver {
            if !self.compositor.antialias() {
                self.fill_path_exact_mono(path, color);
            } else {
                self.fill_path_exact_tor(path, color);
            }
            return;
        }

        let paint = Paint {
            shader: Shader::SolidColor(ts_color(color)),
            blend_mode: self.blend,
            anti_alias: self.compositor.antialias(),
            force_hq_pipeline: false,
        };
        self.current_surface_mut()
            .fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
    }

    fn stroke_device_path(&mut self, path: &tiny_skia::Path, color: Color4d, width: f64) {
        // Cairo-exact strokes: flatten the path with the cairo tolerance,
        // build the stroke outline with the ported cairo polygon stroker
        // (pen-based round caps/joins, cairo miter logic), then rasterize
        // with the ported cairo scan converter for the current AA mode
        // (ANTIALIAS_NONE -> mono, ANTIALIAS_GOOD -> tor).
        if self.blend == BlendMode::SourceOver {
            let tolerance = self.conventions.arc_tolerance_px;

            // Feed the path structure (lines + cubics) to the cairo stroker:
            // curves stroke via spline faces, not flattened joins.
            let fx = |v: f32| mono_fill::fixed_from_f64(f64::from(v));
            let mut ops: Vec<cairo_stroke::PathOp> = Vec::new();
            let mut last: Option<(f32, f32)> = None;
            for seg in path.segments() {
                use tiny_skia::PathSegment;
                match seg {
                    PathSegment::MoveTo(p) => {
                        ops.push(cairo_stroke::PathOp::MoveTo(cairo_stroke::Point {
                            x: fx(p.x),
                            y: fx(p.y),
                        }));
                        last = Some((p.x, p.y));
                    }
                    PathSegment::LineTo(p) => {
                        ops.push(cairo_stroke::PathOp::LineTo(cairo_stroke::Point {
                            x: fx(p.x),
                            y: fx(p.y),
                        }));
                        last = Some((p.x, p.y));
                    }
                    PathSegment::QuadTo(c, p) => {
                        // Elevate to cubic (cairo paths only carry cubics).
                        let (sx, sy) = last.unwrap_or((c.x, c.y));
                        let c1 = (
                            f64::from(sx) + 2.0 / 3.0 * f64::from(c.x - sx),
                            f64::from(sy) + 2.0 / 3.0 * f64::from(c.y - sy),
                        );
                        let c2 = (
                            f64::from(p.x) + 2.0 / 3.0 * f64::from(c.x - p.x),
                            f64::from(p.y) + 2.0 / 3.0 * f64::from(c.y - p.y),
                        );
                        ops.push(cairo_stroke::PathOp::CurveTo(
                            cairo_stroke::Point {
                                x: mono_fill::fixed_from_f64(c1.0),
                                y: mono_fill::fixed_from_f64(c1.1),
                            },
                            cairo_stroke::Point {
                                x: mono_fill::fixed_from_f64(c2.0),
                                y: mono_fill::fixed_from_f64(c2.1),
                            },
                            cairo_stroke::Point { x: fx(p.x), y: fx(p.y) },
                        ));
                        last = Some((p.x, p.y));
                    }
                    PathSegment::CubicTo(c1, c2, p) => {
                        ops.push(cairo_stroke::PathOp::CurveTo(
                            cairo_stroke::Point { x: fx(c1.x), y: fx(c1.y) },
                            cairo_stroke::Point { x: fx(c2.x), y: fx(c2.y) },
                            cairo_stroke::Point { x: fx(p.x), y: fx(p.y) },
                        ));
                        last = Some((p.x, p.y));
                    }
                    PathSegment::Close => ops.push(cairo_stroke::PathOp::Close),
                }
            }

            let style = cairo_stroke::StrokeStyle {
                line_width: width,
                cap: if self.stroke_cap == LineCap::Round {
                    cairo_stroke::Cap::Round
                } else {
                    cairo_stroke::Cap::Butt
                },
                join: if self.stroke_join == LineJoin::Round {
                    cairo_stroke::Join::Round
                } else {
                    cairo_stroke::Join::Miter
                },
                miter_limit: self.conventions.miter_limit,
            };

            let outline = cairo_stroke::stroke_path(&ops, style, tolerance);

            let fixed_contours: Vec<(Vec<(mono_fill::Fixed, mono_fill::Fixed)>, i32)> = outline
                .into_iter()
                .map(|(c, dir)| (c.into_iter().map(|p| (p.x, p.y)).collect(), dir))
                .collect();

            let surface = self.current_surface_mut();
            let clip = (surface.width() as i32, surface.height() as i32);
            if !self.compositor.antialias() {
                let spans = mono_fill::fill_edges_mono(&fixed_contours, clip);
                self.composite_spans_exact(&spans, color);
            } else {
                let rows = tor_fill::fill_edges_tor(&fixed_contours, clip);
                self.composite_coverage_rows(&rows, color);
            }
            return;
        }

        let paint = Paint {
            shader: Shader::SolidColor(ts_color(color)),
            blend_mode: self.blend,
            anti_alias: self.compositor.antialias(),
            force_hq_pipeline: false,
        };
        let stroke = Stroke {
            width: width as f32,
            miter_limit: self.conventions.miter_limit as f32,
            line_cap: self.stroke_cap,
            line_join: self.stroke_join,
            dash: None,
        };
        self.current_surface_mut()
            .stroke_path(path, &paint, &stroke, Transform::identity(), None);
    }

    /// Cairo-exact AA-off fill: mono-scan-converter spans + pixman OVER.
    fn fill_path_exact_mono(&mut self, path: &tiny_skia::Path, color: Color4d) {
        if color.a <= 0.0 {
            return;
        }

        let tolerance = self.conventions.arc_tolerance_px;
        let surface = self.current_surface_mut();
        let (sw, sh) = (surface.width() as i32, surface.height() as i32);

        let spans = mono_fill::fill_path_mono(path, tolerance, (sw, sh));
        self.composite_spans_exact(&spans, color);
    }

    /// Cairo-exact AA-on fill: tor analytic coverage + pixman `IN`+`OVER`.
    fn fill_path_exact_tor(&mut self, path: &tiny_skia::Path, color: Color4d) {
        if color.a <= 0.0 {
            return;
        }

        let tolerance = self.conventions.arc_tolerance_px;
        let surface = self.current_surface_mut();
        let (sw, sh) = (surface.width() as i32, surface.height() as i32);

        // Cairo implicitly closes open subpaths when filling
        // (`_cairo_path_fixed_fill_to_polygon`).
        let contours: Vec<(Vec<(mono_fill::Fixed, mono_fill::Fixed)>, i32)> =
            mono_fill::path_to_contours_open(path, tolerance)
                .into_iter()
                .map(|(mut pts, _closed)| {
                    if let (Some(&first), Some(&last)) = (pts.first(), pts.last()) {
                        if first != last {
                            pts.push(first);
                        }
                    }
                    (pts, 1)
                })
                .collect();

        let rows = tor_fill::fill_edges_tor(&contours, (sw, sh));
        self.composite_coverage_rows(&rows, color);
    }

    /// pixman coverage compositing of tor rows: the cairo image-surface
    /// span renderer for solid sources. Opaque OVER reduces to the LERP
    /// fast path (`_fill_xrgb32_lerp_opaque_spans`); translucent OVER is
    /// pixman `in_over` (`_inplace_spans` -> `pixman_image_composite32`
    /// with an a8 mask): s' = MUL(s, cov), d = s' + MUL(d, ~s'.a) — all in
    /// pixman's rounding 8-bit multiply.
    fn composite_coverage_rows(&mut self, rows: &[tor_fill::CoverageRow], color: Color4d) {
        #[inline]
        fn mul8(a: u32, b: u32) -> u32 {
            let t = a * b + 0x80;
            (t + (t >> 8)) >> 8
        }

        if rows.is_empty() || color.a <= 0.0 {
            return;
        }

        let (sr, sg, sb, sa) = cairo_solid_source(color);

        let surface = self.current_surface_mut();
        let stride = surface.width() as usize * 4;
        let data = surface.data_mut();

        for row in rows {
            for k in 0..row.spans.len().saturating_sub(1) {
                let (x0, cov) = row.spans[k];
                let x1 = row.spans[k + 1].0;
                if cov == 0 || x1 <= x0 {
                    continue;
                }
                let cov = u32::from(cov);

                // IN: source multiplied by coverage (all four channels).
                let (mr, mg, mb, ma) = if cov == 255 {
                    (sr, sg, sb, sa)
                } else {
                    (mul8(sr, cov), mul8(sg, cov), mul8(sb, cov), mul8(sa, cov))
                };
                let inv = 255 - ma;

                for y in row.y..row.y + row.height {
                    let base = y as usize * stride;
                    if ma == 255 {
                        for x in x0..x1 {
                            let o = base + x as usize * 4;
                            data[o] = mr as u8;
                            data[o + 1] = mg as u8;
                            data[o + 2] = mb as u8;
                            data[o + 3] = 255;
                        }
                    } else {
                        for x in x0..x1 {
                            let o = base + x as usize * 4;
                            let dr = u32::from(data[o]);
                            let dg = u32::from(data[o + 1]);
                            let db = u32::from(data[o + 2]);
                            let da = u32::from(data[o + 3]);
                            data[o] = (mr + mul8(dr, inv)).min(255) as u8;
                            data[o + 1] = (mg + mul8(dg, inv)).min(255) as u8;
                            data[o + 2] = (mb + mul8(db, inv)).min(255) as u8;
                            data[o + 3] = (ma + mul8(da, inv)).min(255) as u8;
                        }
                    }
                }
            }
        }
    }

    /// pixman OVER (or SOURCE for opaque colors) of mono spans.
    fn composite_spans_exact(&mut self, spans: &[mono_fill::Span], color: Color4d) {
        #[inline]
        fn div_un8(a: u32, b: u32) -> u32 {
            let t = a * b + 0x80;
            (t + (t >> 8)) >> 8
        }

        if spans.is_empty() || color.a <= 0.0 {
            return;
        }

        let (sr, sg, sb, sa) = cairo_solid_source(color);
        let inv_sa = 255 - sa;

        let surface = self.current_surface_mut();
        let stride = surface.width() as usize * 4;
        let data = surface.data_mut();

        for span in spans {
            let row = span.y as usize * stride;

            if sa == 255 {
                for x in span.x1..span.x2 {
                    let o = row + x as usize * 4;
                    data[o] = sr as u8;
                    data[o + 1] = sg as u8;
                    data[o + 2] = sb as u8;
                    data[o + 3] = 255;
                }
            } else {
                for x in span.x1..span.x2 {
                    let o = row + x as usize * 4;
                    let dr = u32::from(data[o]);
                    let dg = u32::from(data[o + 1]);
                    let db = u32::from(data[o + 2]);
                    let da = u32::from(data[o + 3]);
                    data[o] = (sr + div_un8(dr, inv_sa)).min(255) as u8;
                    data[o + 1] = (sg + div_un8(dg, inv_sa)).min(255) as u8;
                    data[o + 2] = (sb + div_un8(db, inv_sa)).min(255) as u8;
                    data[o + 3] = (sa + div_un8(da, inv_sa)).min(255) as u8;
                }
            }
        }
    }

    /// `flushPath()` (cairo_gal.cpp:1199-1224): fill first (winding rule),
    /// then stroke with `m_lineWidthInPixels`.
    fn flush_path(&mut self, dp: DevicePath) {
        let Some(path) = dp.finish() else { return };

        if self.state.is_fill_enabled {
            let color = self.state.fill_color;
            self.fill_device_path(&path, color);
        }

        if self.state.is_stroke_enabled {
            let color = self.state.stroke_color;
            let width = self.line_width_in_pixels;
            self.stroke_device_path(&path, color, width);
        }
    }

    fn identity_ctm() -> CairoMatrix {
        CairoMatrix::identity()
    }

    // ------------------------------------------------------------------
    // Group recording helpers
    // ------------------------------------------------------------------

    fn record(&mut self, command: GroupCommand) {
        if let Some(group) = self.groups.get_mut(&self.current_group) {
            group.push(command);
        }
    }

    /// `getNewGroupNumber()` (cairo_gal.cpp:1416-1425).
    fn get_new_group_number(&mut self) -> i32 {
        while self.groups.contains_key(&self.group_counter) {
            self.group_counter += 1;
        }
        let number = self.group_counter;
        self.group_counter += 1;
        number
    }

    fn execute_primitive(&mut self, primitive: &Primitive) {
        match primitive {
            Primitive::Line { start, end } => self.draw_line_impl(*start, *end),
            Primitive::Segment { start, end, width } => {
                self.draw_segment_impl(*start, *end, *width)
            }
            Primitive::Circle { center, radius } => self.draw_circle_impl(*center, *radius),
            Primitive::Arc { center, radius, start_angle, angle } => {
                self.draw_arc_impl(*center, *radius, *start_angle, *angle)
            }
            Primitive::ArcSegment { center, radius, start_angle, angle, width } => {
                self.draw_arc_segment_impl(*center, *radius, *start_angle, *angle, *width)
            }
            Primitive::Ellipse { center, major, minor, rotation } => {
                self.draw_ellipse_impl(*center, *major, *minor, *rotation)
            }
            Primitive::EllipseArc { center, major, minor, rotation, start_angle, end_angle } => {
                self.draw_ellipse_arc_impl(*center, *major, *minor, *rotation, *start_angle, *end_angle)
            }
            Primitive::Rectangle { start, end } => self.draw_rectangle_impl(*start, *end),
            Primitive::Poly(points) => self.draw_poly_impl(points),
            Primitive::Curve { start, a, b, end } => self.draw_curve_impl(*start, *a, *b, *end),
        }
    }

    // ------------------------------------------------------------------
    // Primitive implementations (the non-grouped draw paths)
    // ------------------------------------------------------------------

    /// `DrawLine` (cairo_gal.cpp:201-212).
    fn draw_line_impl(&mut self, start: Vector2D, end: Vector2D) {
        self.sync_line_width(false, 0.0);

        let p0 = self.roundp_v(self.xform_p(start));
        let p1 = self.roundp_v(self.xform_p(end));

        let mut dp = DevicePath::new();
        dp.move_to(p0.x, p0.y);
        dp.line_to(p1.x, p1.y);
        self.flush_path(dp);
    }

    /// `DrawSegment` (cairo_gal.cpp:258-323).
    fn draw_segment_impl(&mut self, start: Vector2D, end: Vector2D, width: f64) {
        if self.trace {
            eprintln!(
                "GALTRACE segment world=({},{})-({},{}) w={} depth={}",
                start.x, start.y, end.x, end.y, width, self.state.layer_depth
            );
        }
        if self.state.is_fill_enabled {
            // A filled segment is a round-capped stroke of `width`, painted
            // with the FILL color (cairo strokes the line directly).
            self.sync_line_width(true, width);

            let p0 = self.roundp_v(self.xform_p(start));
            let p1 = self.roundp_v(self.xform_p(end));

            let mut dp = DevicePath::new();
            dp.move_to(p0.x, p0.y);
            dp.line_to(p1.x, p1.y);
            if let Some(path) = dp.finish() {
                let color = self.state.fill_color;
                let w = self.line_width_in_pixels;
                self.stroke_device_path(&path, color, w);
            }
        } else {
            // Outline mode for tracks.
            let width = width / 2.0;
            // C++ calls the virtual SetLineWidth( 1.0 ) (not grouping here).
            self.state.line_width = 1.0;
            self.sync_line_width(false, 0.0);

            let start_end_vector = end - start;
            let line_angle = start_end_vector.y.atan2(start_end_vector.x);

            let sa = (line_angle + core::f64::consts::FRAC_PI_2).sin();
            let ca = (line_angle + core::f64::consts::FRAC_PI_2).cos();

            let pa0 = self.xform_p(start + Vector2D::new(width * ca, width * sa));
            let pa1 = self.xform_p(start - Vector2D::new(width * ca, width * sa));
            let pb0 = self.xform_p(end + Vector2D::new(width * ca, width * sa));
            let pb1 = self.xform_p(end - Vector2D::new(width * ca, width * sa));

            let mut dp = DevicePath::new();
            dp.move_to(pa0.x, pa0.y);
            dp.line_to(pb0.x, pb0.y);
            dp.move_to(pa1.x, pa1.y);
            dp.line_to(pb1.x, pb1.y);
            self.flush_path(dp);

            // Segment angle and arc centers recomputed in the transformed
            // (normal/mirrored) frame for the rounded ends.
            let center_a = self.xform_p(start);
            let center_b = self.xform_p(end);
            let start_end_vector = center_b - center_a;
            let line_angle = start_end_vector.y.atan2(start_end_vector.x);
            let radius = (pa0 - center_a).euclidean_norm();

            let tol = self.conventions.arc_tolerance_px;
            let id = Self::identity_ctm();
            let mut dp = DevicePath::new();

            // Rounded end point of the segment.
            let arc_start_angle = line_angle - core::f64::consts::FRAC_PI_2;
            dp.arc(&id, center_b.x, center_b.y, radius, arc_start_angle,
                   arc_start_angle + core::f64::consts::PI, tol);

            // Rounded start point of the segment. NOTE(kicad parity): cairo's
            // second arc line_to's from the end of the first cap, retracing
            // the pa0->pb0 edge; harmless with 1px stroke, ported as-is.
            let arc_start_angle = line_angle + core::f64::consts::FRAC_PI_2;
            dp.arc(&id, center_a.x, center_a.y, radius, arc_start_angle,
                   arc_start_angle + core::f64::consts::PI, tol);

            self.flush_path(dp);
        }
    }

    /// `DrawCircle` (cairo_gal.cpp:332-345).
    fn draw_circle_impl(&mut self, center: Vector2D, radius: f64) {
        self.sync_line_width(false, 0.0);

        let c = self.roundp_v(self.xform_p(center));
        let r = self.roundp_scalar(self.xform_scalar(radius));

        if self.trace {
            eprintln!(
                "GALTRACE circle world=({},{}) r={} dev=({},{}) rdev={} odd={} fill={} stroke={} depth={}",
                center.x, center.y, radius, c.x, c.y, r, self.line_width_is_odd,
                self.state.is_fill_enabled, self.state.is_stroke_enabled,
                self.state.layer_depth
            );
        }

        // NOTE(kicad parity): the C++ sets the context line width to
        // min(2r, m_lineWidthInPixels) here, but flushPath() resets it to
        // m_lineWidthInPixels before stroking — the clamp is dead code.
        let tol = self.conventions.arc_tolerance_px;
        let id = Self::identity_ctm();
        let mut dp = DevicePath::new();
        dp.new_sub_path();
        dp.arc(&id, c.x, c.y, r, 0.0, 2.0 * core::f64::consts::PI, tol);
        dp.close();
        self.flush_path(dp);
    }

    /// `DrawArc` (cairo_gal.cpp:348-389).
    fn draw_arc_impl(&mut self, center: Vector2D, radius: f64, start_angle: EdaAngle, angle: EdaAngle) {
        self.sync_line_width(false, 0.0);

        let mut start = start_angle.as_radians();
        let mut end = start + angle.as_radians();

        // Calculate start/end angles according to the rotation transform
        // matrix and normalize.
        self.arc_angles_xform_and_normalize(&mut start, &mut end);

        let r = self.xform_scalar(radius);

        // Adjust center and radius slightly to better match the rounding of
        // endpoints.
        let mid = self.roundp_v(self.xform_p(center));

        let mut start_point_s = Vector2D::new(r, 0.0);
        let mut end_point_s = Vector2D::new(r, 0.0);
        rotate_point_d(&mut start_point_s, -EdaAngle::from_radians(start));
        rotate_point_d(&mut end_point_s, -EdaAngle::from_radians(end));

        let ref_start = self.roundp_v(self.xform_p(center) + start_point_s);
        let ref_end = self.roundp_v(self.xform_p(center) + end_point_s);

        let r = ((ref_start - mid).euclidean_norm() + (ref_end - mid).euclidean_norm()) / 2.0;

        let tol = self.conventions.arc_tolerance_px;
        let id = Self::identity_ctm();
        let mut dp = DevicePath::new();
        dp.new_sub_path();

        if self.state.is_fill_enabled {
            dp.move_to(mid.x, mid.y);
        }

        dp.arc(&id, mid.x, mid.y, r, start, end, tol);

        if self.state.is_fill_enabled {
            dp.close();
        }

        self.flush_path(dp);
    }

    /// `DrawArcSegment` (cairo_gal.cpp:392-449). `max_error` is unused
    /// (cairo draws true arcs).
    fn draw_arc_segment_impl(
        &mut self,
        center: Vector2D,
        radius: f64,
        start_angle: EdaAngle,
        angle: EdaAngle,
        width: f64,
    ) {
        if self.state.is_fill_enabled {
            // NOTE(kicad parity): the C++ mutates m_lineWidth and leaves it
            // mutated, and leaves fill=true/stroke=false afterwards.
            self.state.line_width = width as f32;
            self.state.is_stroke_enabled = true;
            self.state.is_fill_enabled = false;
            self.draw_arc_impl(center, radius, start_angle, angle);
            self.state.is_fill_enabled = true;
            self.state.is_stroke_enabled = false;
            return;
        }

        self.sync_line_width(false, 0.0);

        let mut start = start_angle.as_radians();
        let mut end = start + angle.as_radians();
        self.arc_angles_xform_and_normalize(&mut start, &mut end);

        let r = self.xform_scalar(radius);

        let mid = self.xform_p(center);
        let width = self.xform_scalar(width / 2.0);
        let mut start_point_s = Vector2D::new(r, 0.0);
        let mut end_point_s = Vector2D::new(r, 0.0);
        rotate_point_d(&mut start_point_s, -EdaAngle::from_radians(start));
        rotate_point_d(&mut end_point_s, -EdaAngle::from_radians(end));

        let tol = self.conventions.arc_tolerance_px;
        let id = Self::identity_ctm();
        let mut dp = DevicePath::new();

        // (The C++ translates the context to `mid`; equivalent to offsetting
        // the centers.)
        dp.new_sub_path();
        dp.arc(&id, mid.x, mid.y, r - width, start, end, tol);

        dp.new_sub_path();
        dp.arc(&id, mid.x, mid.y, r + width, start, end, tol);

        dp.new_sub_path();
        dp.arc_negative(&id, mid.x + start_point_s.x, mid.y + start_point_s.y, width, start,
                        start + core::f64::consts::PI, tol);

        dp.new_sub_path();
        dp.arc(&id, mid.x + end_point_s.x, mid.y + end_point_s.y, width, end,
               end + core::f64::consts::PI, tol);

        self.flush_path(dp);
    }

    /// `DrawEllipse` (cairo_gal.cpp:452-479).
    fn draw_ellipse_impl(&mut self, center: Vector2D, major: f64, minor: f64, rotation: EdaAngle) {
        self.sync_line_width(false, 0.0);

        let c = self.roundp_v(self.xform_p(center));
        let a = self.roundp_scalar(self.xform_scalar(major));
        let b = self.roundp_scalar(self.xform_scalar(minor));
        let rot = self.angle_xform(rotation.as_radians());

        // NOTE(kicad parity): the min(2*min(a,b), lineWidth) clamp is dead
        // code (flushPath resets the width), as in DrawCircle.

        // cairo_translate/rotate/scale on an identity CTM.
        let mut ctm = CairoMatrix::identity();
        ctm.translate(c.x, c.y);
        ctm.rotate(rot);
        ctm.scale(a, b);

        let tol = self.conventions.arc_tolerance_px;
        let mut dp = DevicePath::new();
        dp.new_sub_path();
        dp.arc(&ctm, 0.0, 0.0, 1.0, 0.0, 2.0 * core::f64::consts::PI, tol);
        dp.close();
        self.flush_path(dp);
    }

    /// `DrawEllipseArc` (cairo_gal.cpp:482-521).
    fn draw_ellipse_arc_impl(
        &mut self,
        center: Vector2D,
        major: f64,
        minor: f64,
        rotation: EdaAngle,
        start_angle: EdaAngle,
        end_angle: EdaAngle,
    ) {
        self.sync_line_width(false, 0.0);

        let c = self.roundp_v(self.xform_p(center));
        let a = self.roundp_scalar(self.xform_scalar(major));
        let b = self.roundp_scalar(self.xform_scalar(minor));
        let rot = self.angle_xform(rotation.as_radians());

        let mut start = start_angle.as_radians();
        let mut end = end_angle.as_radians();
        self.arc_angles_xform_and_normalize(&mut start, &mut end);

        let mut ctm = CairoMatrix::identity();
        ctm.translate(c.x, c.y);
        ctm.rotate(rot);
        ctm.scale(a, b);

        let tol = self.conventions.arc_tolerance_px;
        let mut dp = DevicePath::new();
        dp.new_sub_path();

        // For filled arcs, draw as a pie slice.
        if self.state.is_fill_enabled {
            let (mx, my) = ctm.transform_point(0.0, 0.0);
            dp.move_to(mx, my);
        }

        dp.arc(&ctm, 0.0, 0.0, 1.0, start, end, tol);

        if self.state.is_fill_enabled {
            dp.close();
        }

        self.flush_path(dp);
    }

    /// `DrawRectangle` (cairo_gal.cpp:524-543).
    fn draw_rectangle_impl(&mut self, start: Vector2D, end: Vector2D) {
        self.sync_line_width(false, 0.0);

        let p0 = self.roundp_v(self.xform_p(start));
        let p1 = self.roundp_v(self.xform_p(Vector2D::new(end.x, start.y)));
        let p2 = self.roundp_v(self.xform_p(end));
        let p3 = self.roundp_v(self.xform_p(Vector2D::new(start.x, end.y)));

        // The path is composed from 4 segments.
        let mut dp = DevicePath::new();
        dp.move_to(p0.x, p0.y);
        dp.line_to(p1.x, p1.y);
        dp.line_to(p2.x, p2.y);
        dp.line_to(p3.x, p3.y);
        dp.close();
        self.flush_path(dp);
    }

    /// `drawPoly` (all four overloads share this, cairo_gal.cpp:1311-1413).
    fn draw_poly_impl(&mut self, points: &[Vector2D]) {
        if points.len() <= 1 {
            return;
        }

        if self.trace {
            eprintln!(
                "GALTRACE poly n={} first=({},{}) depth={}",
                points.len(), points[0].x, points[0].y, self.state.layer_depth
            );
        }

        self.sync_line_width(false, 0.0);

        let p = self.roundp_v(self.xform_p(points[0]));
        let mut dp = DevicePath::new();
        dp.move_to(p.x, p.y);

        for pt in &points[1..] {
            let p2 = self.roundp_v(self.xform_p(*pt));
            dp.line_to(p2.x, p2.y);
        }

        self.flush_path(dp);
    }

    /// `DrawCurve` (cairo_gal.cpp:559-578). The filter value is unused
    /// because cairo supports true cubic Béziers.
    fn draw_curve_impl(&mut self, start: Vector2D, a: Vector2D, b: Vector2D, end: Vector2D) {
        self.sync_line_width(false, 0.0);

        let sp = self.roundp_v(self.xform_p(start));
        let cpa = self.roundp_v(self.xform_p(a));
        let cpb = self.roundp_v(self.xform_p(b));
        let ep = self.roundp_v(self.xform_p(end));

        let mut dp = DevicePath::new();
        dp.move_to(sp.x, sp.y);
        dp.curve_to(cpa.x, cpa.y, cpb.x, cpb.y, ep.x, ep.y);
        dp.line_to(ep.x, ep.y);
        self.flush_path(dp);
    }

    /// `drawPoly( const SHAPE_LINE_CHAIN& )` (cairo_gal.cpp:1388-1413):
    /// expands the chain (with the closing point for closed chains).
    fn chain_points(chain: &ShapeLineChain) -> Vec<Vector2D> {
        let mut num_points = chain.point_count();

        if chain.is_closed() {
            num_points += 1;
        }

        (0..num_points)
            .map(|i| {
                let p = chain.cpoint(i);
                Vector2D::new(f64::from(p.x), f64::from(p.y))
            })
            .collect()
    }

    fn blit_cursor(&mut self) {
        let Some(blit) = cursor_blit(&self.state) else { return };
        let Some(pixel) =
            PremultipliedColorU8::from_rgba(blit.color.0, blit.color.1, blit.color.2, 255)
        else {
            return;
        };

        let width = self.screen.width() as i32;
        let height = self.screen.height() as i32;

        for ((x0, y0), (x1, y1)) in blit.lines {
            // wxDC::DrawLine draws every point except the final one; the
            // cursor lines are horizontal, vertical, or 45° diagonals, so a
            // uniform step walk is exact.
            let dx = x1 - x0;
            let dy = y1 - y0;
            let steps = dx.abs().max(dy.abs());
            if steps == 0 {
                continue;
            }
            let sx = dx.signum();
            let sy = dy.signum();
            for i in 0..steps {
                let x = x0 + i * sx;
                let y = y0 + i * sy;
                if x >= 0 && x < width && y >= 0 && y < height {
                    self.screen.pixels_mut()[(y * width + x) as usize] = pixel;
                }
            }
        }
    }
}

impl Gal for RasterGal {
    fn state(&self) -> &GalState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut GalState {
        &mut self.state
    }

    /// The raster backend mirrors the Cairo GAL's drawing semantics.
    fn is_cairo_engine(&self) -> bool {
        true
    }

    // ---------------
    // Drawing methods
    // ---------------

    fn draw_line(&mut self, start: Vector2D, end: Vector2D) {
        if self.is_grouping {
            self.record(GroupCommand::Primitive(Primitive::Line { start, end }));
            return;
        }
        self.draw_line_impl(start, end);
    }

    fn draw_segment(&mut self, start: Vector2D, end: Vector2D, width: f64) {
        if self.is_grouping {
            self.record(GroupCommand::Primitive(Primitive::Segment { start, end, width }));
            return;
        }
        self.draw_segment_impl(start, end, width);
    }

    /// `DrawSegmentChain( const std::vector<VECTOR2D>&, double )`
    /// (cairo_gal.cpp:239-243).
    fn draw_segment_chain(&mut self, points: &[Vector2D], width: f64) {
        for i in 0..points.len().saturating_sub(1) {
            self.draw_segment(points[i], points[i + 1], width);
        }
    }

    /// `DrawSegmentChain( const SHAPE_LINE_CHAIN&, double )`
    /// (cairo_gal.cpp:246-255).
    fn draw_segment_chain_shape(&mut self, chain: &ShapeLineChain, width: f64) {
        let mut num_points = chain.point_count();

        if chain.is_closed() {
            num_points += 1;
        }

        let mut i = 0;
        while i + 1 < num_points {
            let a = chain.cpoint(i);
            let b = chain.cpoint(i + 1);
            self.draw_segment(
                Vector2D::new(f64::from(a.x), f64::from(a.y)),
                Vector2D::new(f64::from(b.x), f64::from(b.y)),
                width,
            );
            i += 1;
        }
    }

    fn draw_polyline(&mut self, points: &[Vector2D]) {
        if self.is_grouping {
            self.record(GroupCommand::Primitive(Primitive::Poly(points.to_vec())));
            return;
        }
        self.draw_poly_impl(points);
    }

    fn draw_polyline_chain(&mut self, chain: &ShapeLineChain) {
        if chain.point_count() <= 1 {
            return;
        }
        let points = Self::chain_points(chain);
        self.draw_polyline(&points);
    }

    fn draw_polylines(&mut self, point_lists: &[Vec<Vector2D>]) {
        for points in point_lists {
            self.draw_polyline(points);
        }
    }

    fn draw_circle(&mut self, center: Vector2D, radius: f64) {
        if self.is_grouping {
            self.record(GroupCommand::Primitive(Primitive::Circle { center, radius }));
            return;
        }
        self.draw_circle_impl(center, radius);
    }

    /// `DrawHoleWall` (cairo_gal.cpp:326-329).
    fn draw_hole_wall(&mut self, center: Vector2D, hole_radius: f64, wall_width: f64) {
        self.draw_circle(center, hole_radius + wall_width);
    }

    fn draw_arc(&mut self, center: Vector2D, radius: f64, start_angle: EdaAngle, angle: EdaAngle) {
        if self.is_grouping {
            self.record(GroupCommand::Primitive(Primitive::Arc {
                center,
                radius,
                start_angle,
                angle,
            }));
            return;
        }
        self.draw_arc_impl(center, radius, start_angle, angle);
    }

    fn draw_arc_segment(
        &mut self,
        center: Vector2D,
        radius: f64,
        start_angle: EdaAngle,
        angle: EdaAngle,
        width: f64,
        _max_error: f64,
    ) {
        if self.is_grouping {
            self.record(GroupCommand::Primitive(Primitive::ArcSegment {
                center,
                radius,
                start_angle,
                angle,
                width,
            }));
            return;
        }
        self.draw_arc_segment_impl(center, radius, start_angle, angle, width);
    }

    fn draw_ellipse(
        &mut self,
        center: Vector2D,
        major_radius: f64,
        minor_radius: f64,
        rotation: EdaAngle,
    ) {
        if self.is_grouping {
            self.record(GroupCommand::Primitive(Primitive::Ellipse {
                center,
                major: major_radius,
                minor: minor_radius,
                rotation,
            }));
            return;
        }
        self.draw_ellipse_impl(center, major_radius, minor_radius, rotation);
    }

    fn draw_ellipse_arc(
        &mut self,
        center: Vector2D,
        major_radius: f64,
        minor_radius: f64,
        rotation: EdaAngle,
        start_angle: EdaAngle,
        end_angle: EdaAngle,
    ) {
        if self.is_grouping {
            self.record(GroupCommand::Primitive(Primitive::EllipseArc {
                center,
                major: major_radius,
                minor: minor_radius,
                rotation,
                start_angle,
                end_angle,
            }));
            return;
        }
        self.draw_ellipse_arc_impl(center, major_radius, minor_radius, rotation, start_angle, end_angle);
    }

    fn draw_rectangle(&mut self, start: Vector2D, end: Vector2D) {
        if self.is_grouping {
            self.record(GroupCommand::Primitive(Primitive::Rectangle { start, end }));
            return;
        }
        self.draw_rectangle_impl(start, end);
    }

    fn draw_polygon_pointlist(&mut self, points: &[Vector2D]) {
        // `DrawPolygon( const std::deque<VECTOR2D>& )` → drawPoly.
        self.draw_polyline(points);
    }

    fn draw_polygon(&mut self, poly_set: &ShapePolySet, _stroke_triangulation: bool) {
        // NOTE(kicad parity): outlines only — holes are ignored
        // (cairo_gal.cpp:546-550).
        for i in 0..poly_set.outline_count() {
            self.draw_polygon_chain(poly_set.outline(i));
        }
    }

    fn draw_polygon_chain(&mut self, chain: &ShapeLineChain) {
        self.draw_polyline_chain(chain);
    }

    fn draw_curve(
        &mut self,
        start: Vector2D,
        control_a: Vector2D,
        control_b: Vector2D,
        end: Vector2D,
        _filter_value: f64,
    ) {
        if self.is_grouping {
            self.record(GroupCommand::Primitive(Primitive::Curve {
                start,
                a: control_a,
                b: control_b,
                end,
            }));
            return;
        }
        self.draw_curve_impl(start, control_a, control_b, end);
    }

    /// `DrawGlyph` (cairo_gal.cpp:1952-2004).
    fn draw_glyph(&mut self, glyph: &Glyph, nth: usize, total: usize) -> Result<(), GalError> {
        match glyph {
            Glyph::Stroke(stroke_glyph) => {
                for point_list in stroke_glyph.strokes() {
                    if self.is_grouping {
                        self.record(GroupCommand::Primitive(Primitive::Poly(point_list.clone())));
                    } else {
                        self.draw_poly_impl(point_list);
                    }
                }
                Ok(())
            }
            Glyph::Outline(outline) => {
                // cairo_gal.cpp:1961-2004: the glyph's cached triangulation
                // is drawn triangle-by-triangle as filled paths (a "stopgap"
                // per the C++ comment). NOTE(kicad parity): the triangle set
                // comes from SHAPE_POLY_SET::CacheTriangulation, whose Rust
                // port tessellates with `i_triangle` — same covered area,
                // different triangle interiors than the C++ tessellator
                // (only visible as AA seams inside glyphs).
                if nth == 0 {
                    // The C++ closes/flushes any pending path (ours draws
                    // immediately, so there is none) and switches to fill.
                    self.set_is_fill(true);
                    self.set_is_stroke(false);
                }

                let mut poly = outline.poly.clone();
                poly.cache_triangulation(false);

                for i in 0..poly.triangulated_poly_count() {
                    let tp = poly.triangulated_polygon(i);
                    for t in 0..tp.get_triangle_count() {
                        let (a, b, c) = tp.get_triangle(t);
                        let tri = [
                            Vector2D::new(f64::from(a.x), f64::from(a.y)),
                            Vector2D::new(f64::from(b.x), f64::from(b.y)),
                            Vector2D::new(f64::from(c.x), f64::from(c.y)),
                        ];

                        if self.is_grouping {
                            // Closed chains repeat the first point (the
                            // drawPoly convention).
                            let mut pts = tri.to_vec();
                            pts.push(tri[0]);
                            self.record(GroupCommand::Primitive(Primitive::Poly(pts)));
                            continue;
                        }

                        self.sync_line_width(false, 0.0);
                        let p0 = self.roundp_v(self.xform_p(tri[0]));
                        let p1 = self.roundp_v(self.xform_p(tri[1]));
                        let p2 = self.roundp_v(self.xform_p(tri[2]));

                        let mut dp = DevicePath::new();
                        dp.move_to(p0.x, p0.y);
                        dp.line_to(p1.x, p1.y);
                        dp.line_to(p2.x, p2.y);
                        dp.close();
                        // The C++ sets CAIRO_FILL_RULE_EVEN_ODD; for a
                        // single triangle even-odd and winding agree.
                        self.flush_path(dp);
                    }
                }

                if nth + 1 == total {
                    self.set_is_fill(false);
                    self.set_is_stroke(true);
                }
                Ok(())
            }
        }
    }

    // --------------
    // Screen methods
    // --------------

    /// `CAIRO_GAL::ResizeScreen` (cairo_gal.cpp:1579-1593): recreates the
    /// screen bitmap and the compositor buffers.
    fn resize_screen(&mut self, width: i32, height: i32) {
        if width <= 0 || height <= 0 {
            return;
        }
        self.state.screen_size = Vector2I::new(width, height);

        let (w, h) = (width as u32, height as u32);
        if let Some(pixmap) = Pixmap::new(w, h) {
            self.screen = pixmap;
        }
        if self.compositor.resize(w, h).is_ok() {
            self.main_buffer = self.compositor.create_buffer().unwrap_or(1);
            self.overlay_buffer = self.compositor.create_buffer().unwrap_or(2);
            self.temp_buffer = self.compositor.create_buffer().unwrap_or(3);
        }
        self.surface_sel = SurfaceSel::Screen;
    }

    /// `ClearScreen` (cairo_gal.cpp:673-681): paints the clear color with
    /// `CAIRO_OPERATOR_SOURCE` over the whole current surface.
    fn clear_screen(&mut self) {
        let color = ts_color(self.state.clear_color);
        self.current_surface_mut().fill(color);
    }

    // -----------------
    // Attribute setting
    // -----------------

    /// `SetIsFill` (cairo_gal.cpp:684-696).
    fn set_is_fill(&mut self, is_fill_enabled: bool) {
        self.state.is_fill_enabled = is_fill_enabled;
        if self.is_grouping {
            self.record(GroupCommand::SetFill(is_fill_enabled));
        }
    }

    /// `SetIsStroke` (cairo_gal.cpp:699-711).
    fn set_is_stroke(&mut self, is_stroke_enabled: bool) {
        self.state.is_stroke_enabled = is_stroke_enabled;
        if self.is_grouping {
            self.record(GroupCommand::SetStroke(is_stroke_enabled));
        }
    }

    /// `SetStrokeColor` (cairo_gal.cpp:714-729).
    fn set_stroke_color(&mut self, color: Color4d) {
        self.state.stroke_color = color;
        if self.is_grouping {
            self.record(GroupCommand::SetStrokeColor(color));
        }
    }

    /// `SetFillColor` (cairo_gal.cpp:732-747).
    fn set_fill_color(&mut self, color: Color4d) {
        self.state.fill_color = color;
        if self.is_grouping {
            self.record(GroupCommand::SetFillColor(color));
        }
    }

    /// `SetLineWidth` (cairo_gal.cpp:750-766).
    fn set_line_width(&mut self, line_width: f32) {
        if self.trace {
            eprintln!("GALTRACE set_line_width {line_width}");
        }
        self.state.line_width = line_width;
        if self.is_grouping {
            self.record(GroupCommand::SetLineWidth(line_width));
        }
    }

    // --------------
    // Transformation
    // --------------

    /// `Transform` (cairo_gal.cpp:776-788).
    /// NOTE(kicad parity): unlike Rotate/Translate/Scale, Transform is *not*
    /// recorded into groups and is *appended* after the current transform.
    fn transform(&mut self, transformation: &Matrix3x3D) {
        let m = &transformation.m;
        let cairo_transformation =
            CairoMatrix::new(m[0][0], m[1][0], m[0][1], m[1][1], m[0][2], m[1][2]);
        self.current_xform = CairoMatrix::multiply(&self.current_xform, &cairo_transformation);
        self.update_world_screen_matrix();
    }

    /// `Rotate` (cairo_gal.cpp:791-807).
    fn rotate(&mut self, angle: f64) {
        if self.is_grouping {
            self.record(GroupCommand::Rotate(angle));
        } else {
            self.current_xform.rotate(angle);
            self.update_world_screen_matrix();
        }
    }

    /// `Translate` (cairo_gal.cpp:810-827).
    fn translate(&mut self, translation: Vector2D) {
        if self.is_grouping {
            self.record(GroupCommand::Translate(translation));
        } else {
            self.current_xform.translate(translation.x, translation.y);
            self.update_world_screen_matrix();
        }
    }

    /// `Scale` (cairo_gal.cpp:830-847).
    fn scale(&mut self, scale: Vector2D) {
        if self.is_grouping {
            self.record(GroupCommand::Scale(scale));
        } else {
            self.current_xform.scale(scale.x, scale.y);
            self.update_world_screen_matrix();
        }
    }

    /// `Save` (cairo_gal.cpp:850-865).
    fn save(&mut self) {
        if self.is_grouping {
            self.record(GroupCommand::Save);
        } else {
            self.xform_stack.push(self.current_xform);
            self.update_world_screen_matrix();
        }
    }

    /// `Restore` (cairo_gal.cpp:868-887).
    fn restore(&mut self) {
        if self.is_grouping {
            self.record(GroupCommand::Restore);
        } else if let Some(xform) = self.xform_stack.pop() {
            self.current_xform = xform;
            self.update_world_screen_matrix();
        }
    }

    // -------------
    // Group methods
    // -------------

    /// `BeginGroup` (cairo_gal.cpp:890-903).
    fn begin_group(&mut self) -> i32 {
        let group_number = self.get_new_group_number();
        self.groups.insert(group_number, Vec::new());
        self.current_group = group_number;
        self.is_grouping = true;
        group_number
    }

    /// `EndGroup` (cairo_gal.cpp:906-910).
    fn end_group(&mut self) {
        self.is_grouping = false;
    }

    /// `DrawGroup` (cairo_gal.cpp:913-1003) — replays the recorded command
    /// list ("a small Virtual Machine"). State mutations leak out of the
    /// replay exactly as in the C++.
    fn draw_group(&mut self, group_number: i32) {
        let commands = match self.groups.get(&group_number) {
            Some(commands) => commands.clone(),
            None => return,
        };

        for command in &commands {
            match command {
                GroupCommand::SetFill(enabled) => self.state.is_fill_enabled = *enabled,
                GroupCommand::SetStroke(enabled) => self.state.is_stroke_enabled = *enabled,
                GroupCommand::SetFillColor(color) => self.state.fill_color = *color,
                GroupCommand::SetStrokeColor(color) => self.state.stroke_color = *color,
                GroupCommand::SetLineWidth(width) => self.state.line_width = *width,
                GroupCommand::Rotate(angle) => {
                    self.current_xform.rotate(*angle);
                    self.update_world_screen_matrix();
                }
                GroupCommand::Translate(t) => {
                    self.current_xform.translate(t.x, t.y);
                    self.update_world_screen_matrix();
                }
                GroupCommand::Scale(s) => {
                    self.current_xform.scale(s.x, s.y);
                    self.update_world_screen_matrix();
                }
                GroupCommand::Save => {
                    self.xform_stack.push(self.current_xform);
                }
                GroupCommand::Restore => {
                    if let Some(xform) = self.xform_stack.pop() {
                        self.current_xform = xform;
                        self.update_world_screen_matrix();
                    }
                }
                GroupCommand::Primitive(primitive) => self.execute_primitive(primitive),
            }
        }
    }

    /// `ChangeGroupColor` (cairo_gal.cpp:1006-1020) — rewrites every color
    /// command (both fill and stroke) in the group.
    fn change_group_color(&mut self, group_number: i32, new_color: Color4d) {
        if let Some(group) = self.groups.get_mut(&group_number) {
            for command in group.iter_mut() {
                match command {
                    GroupCommand::SetFillColor(color) | GroupCommand::SetStrokeColor(color) => {
                        *color = new_color;
                    }
                    _ => {}
                }
            }
        }
    }

    /// `ChangeGroupDepth` (cairo_gal.cpp:1023-1027) — no-op: depth depends
    /// only on drawing order in Cairo.
    fn change_group_depth(&mut self, _group_number: i32, _depth: i32) {}

    /// `DeleteGroup` (cairo_gal.cpp:1030-1045).
    fn delete_group(&mut self, group_number: i32) {
        self.groups.remove(&group_number);
    }

    /// `ClearCache` (cairo_gal.cpp:1048-1052).
    fn clear_cache(&mut self) {
        self.groups.clear();
    }

    // ---------------------------
    // Buffer manipulation methods
    // ---------------------------

    /// `CAIRO_GAL::SetTarget` (cairo_gal.cpp:1621-1642). Cached and
    /// noncached items render to the same (main) buffer.
    fn set_target(&mut self, target: RenderTarget) {
        match target {
            RenderTarget::Cached | RenderTarget::Noncached => {
                self.compositor.set_buffer(self.main_buffer)
            }
            RenderTarget::Overlay => self.compositor.set_buffer(self.overlay_buffer),
            RenderTarget::Temp => self.compositor.set_buffer(self.temp_buffer),
        }
        self.surface_sel = SurfaceSel::Buffer;
        self.current_target = target;
    }

    /// `CAIRO_GAL::GetTarget` (cairo_gal.cpp:1645-1648).
    fn get_target(&self) -> RenderTarget {
        self.current_target
    }

    /// `CAIRO_GAL::ClearTarget` (cairo_gal.cpp:1651-1670).
    fn clear_target(&mut self, target: RenderTarget) {
        // Save the current state.
        let current_buffer = self.compositor.get_buffer();

        match target {
            RenderTarget::Cached | RenderTarget::Noncached => {
                self.compositor.set_buffer(self.main_buffer)
            }
            RenderTarget::Overlay => self.compositor.set_buffer(self.overlay_buffer),
            RenderTarget::Temp => self.compositor.set_buffer(self.temp_buffer),
        }

        self.compositor.clear_buffer();

        // Restore the previous state.
        self.compositor.set_buffer(current_buffer);
        self.surface_sel = SurfaceSel::Buffer;
    }

    /// `SetNegativeDrawMode` (cairo_gal.cpp:1055-1058).
    fn set_negative_draw_mode(&mut self, set: bool) {
        self.blend = if set { BlendMode::Clear } else { BlendMode::SourceOver };
    }

    /// `CAIRO_GAL::StartDiffLayer` (cairo_gal.cpp:1061-1065).
    fn start_diff_layer(&mut self) {
        self.set_target(RenderTarget::Temp);
        self.clear_target(RenderTarget::Temp);
    }

    /// `CAIRO_GAL::EndDiffLayer` (cairo_gal.cpp:1068-1071).
    fn end_diff_layer(&mut self) {
        self.compositor
            .draw_buffer_onto(self.temp_buffer, self.main_buffer, BlendMode::Difference);
    }

    /// `CAIRO_GAL::StartNegativesLayer` (cairo_gal.cpp:1074-1078).
    fn start_negatives_layer(&mut self) {
        self.set_target(RenderTarget::Temp);
        self.clear_target(RenderTarget::Temp);
    }

    /// `CAIRO_GAL::EndNegativesLayer` (cairo_gal.cpp:1081-1084).
    fn end_negatives_layer(&mut self) {
        self.compositor
            .draw_buffer_onto(self.temp_buffer, self.main_buffer, BlendMode::SourceOver);
    }

    // -------------
    // Grid backend hooks
    // -------------

    /// `drawAxes` (cairo_gal.cpp:1130-1145) — strokes with the axes color
    /// regardless of stroke enable.
    fn draw_grid_axes(&mut self, start: Vector2D, end: Vector2D) {
        self.sync_line_width(false, 0.0);

        let p0 = self.roundp_v(self.xform_p(start));
        let p1 = self.roundp_v(self.xform_p(end));
        // Axis origin = (0, 0) world coordinate.
        let org = self.roundp_v(self.xform_xy(0.0, 0.0));

        let mut dp = DevicePath::new();
        dp.move_to(p0.x, org.y);
        dp.line_to(p1.x, org.y);
        dp.move_to(org.x, p0.y);
        dp.line_to(org.x, p1.y);

        if let Some(path) = dp.finish() {
            let color = self.state.axes_color;
            let width = self.line_width_in_pixels;
            self.stroke_device_path(&path, color, width);
        }
    }

    /// `drawGridLine` (cairo_gal.cpp:1148-1159).
    fn draw_grid_line(&mut self, start: Vector2D, end: Vector2D) {
        self.sync_line_width(false, 0.0);
        let p0 = self.roundp_v(self.xform_p(start));
        let p1 = self.roundp_v(self.xform_p(end));

        let mut dp = DevicePath::new();
        dp.move_to(p0.x, p0.y);
        dp.line_to(p1.x, p1.y);

        if let Some(path) = dp.finish() {
            let color = self.state.grid_color;
            let width = self.line_width_in_pixels;
            self.stroke_device_path(&path, color, width);
        }
    }

    /// `drawGridCross` (cairo_gal.cpp:1162-1180).
    fn draw_grid_cross(&mut self, point: Vector2D) {
        self.sync_line_width(false, 0.0);
        let size = 2.0 * self.line_width_in_pixels + 0.5;

        let center = self.roundp_v(self.xform_p(point));
        let p0 = center - Vector2D::new(size, 0.0);
        let p1 = center + Vector2D::new(size, 0.0);
        let p2 = center - Vector2D::new(0.0, size);
        let p3 = center + Vector2D::new(0.0, size);

        let mut dp = DevicePath::new();
        dp.move_to(p0.x, p0.y);
        dp.line_to(p1.x, p1.y);
        dp.move_to(p2.x, p2.y);
        dp.line_to(p3.x, p3.y);

        if let Some(path) = dp.finish() {
            let color = self.state.grid_color;
            let width = self.line_width_in_pixels;
            self.stroke_device_path(&path, color, width);
        }
    }

    /// `drawGridPoint` (cairo_gal.cpp:1183-1196) — a filled, pixel-aligned
    /// rectangle in the grid color (no syncLineWidth; relies on the odd
    /// rounding forced by the DOTS branch).
    fn draw_grid_point(&mut self, point: Vector2D, width: f64, height: f64) {
        let p = self.roundp_v(self.xform_p(point));

        let sw = width.max(1.0);
        let sh = height.max(1.0);

        let x = p.x - (sw / 2.0).floor() - 0.5;
        let y = p.y - (sh / 2.0).floor() - 0.5;

        let mut dp = DevicePath::new();
        dp.move_to(x, y);
        dp.line_to(x + sw, y);
        dp.line_to(x + sw, y + sh);
        dp.line_to(x, y + sh);
        dp.close();

        if let Some(path) = dp.finish() {
            let color = self.state.grid_color;
            self.fill_device_path(&path, color);
        }
    }

    /// The DOTS/CROSS branch forces odd-width (pixel center) rounding
    /// (`m_lineWidthIsOdd = true`, cairo_gal.cpp:1922).
    fn grid_begin_dots(&mut self) {
        self.line_width_is_odd = true;
    }

    // ----------------
    // Drawing context
    // ----------------

    /// `CAIRO_GAL::BeginDrawing` + `CAIRO_GAL_BASE::resetContext`
    /// (cairo_gal.cpp:1504-1515, 1098-1127).
    fn begin_drawing(&mut self) {
        // initSurface(): the screen surface becomes the current context.
        self.surface_sel = SurfaceSel::Screen;

        // resetContext():
        self.clear_screen();

        self.state.compute_world_screen_matrix();

        let m = &self.state.world_screen_matrix.m;
        self.cairo_world_screen_matrix =
            CairoMatrix::new(m[0][0], m[1][0], m[0][1], m[1][1], m[0][2], m[1][2]);

        self.current_xform = CairoMatrix::identity();
        self.update_world_screen_matrix();

        // resetContext() ends with `m_lineWidth = 0`.
        self.state.line_width = 0.0;

        // Compositor: SetMainContext + SetBuffer(mainBuffer).
        self.compositor.set_buffer(self.main_buffer);
        self.surface_sel = SurfaceSel::Buffer;
    }

    /// `CAIRO_GAL::EndDrawing` (cairo_gal.cpp:1518-1568): merge the buffers
    /// on the screen (main, then overlay), then blit the cursor.
    fn end_drawing(&mut self) {
        self.flush();

        self.compositor.draw_buffer_to_screen(&mut self.screen, self.main_buffer);
        self.compositor.draw_buffer_to_screen(&mut self.screen, self.overlay_buffer);

        self.blit_cursor();
    }

    /// `CAIRO_GAL::updatedGalDisplayOptions` (cairo_gal.cpp:1776-1797).
    fn update_display_options(&mut self, options: &GalDisplayOptions) -> bool {
        self.state.options = options.clone();
        let mut refresh = false;

        if options.antialiasing_mode != self.compositor.antialiasing_mode() {
            self.compositor.set_antialiasing_mode(options.antialiasing_mode);
            // The C++ invalidates the compositor and recreates the buffers
            // at the next BeginDrawing; we recreate them eagerly.
            self.main_buffer = self.compositor.create_buffer().unwrap_or(1);
            self.overlay_buffer = self.compositor.create_buffer().unwrap_or(2);
            self.temp_buffer = self.compositor.create_buffer().unwrap_or(3);
            self.surface_sel = SurfaceSel::Screen;
            refresh = true;
        }

        if self.state.updated_gal_display_options() {
            refresh = true;
        }

        refresh
    }
}
