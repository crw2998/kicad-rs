//! The CPU-side recorder — all `OPENGL_GAL` primitive decomposition, with **no
//! GL** (so it is fully unit-testable). Holds the four per-target
//! [`VertexManager`]s, the [`GalState`], the group table, and the bitmap font.
//! [`crate::GlowGal`] wraps a [`Recorder`] + the GL renderer.

use kicad_font::Glyph;
use kicad_math::{EdaAngle, ShapeLineChain, ShapePolySet, Vector2D, Vector2I};
use kicad_settings::color4d::Color4d;
use std::collections::HashMap;

use kicad_gal::gal_display_options::GalDisplayOptions;
use kicad_gal::{GalState, RenderTarget};

use crate::font::BitmapFont;
use crate::vertex::shader_mode as sm;
use crate::vertex_manager::VertexManager;

/// `SEG_PER_CIRCLE_COUNT` (`opengl_gal.h`).
pub const SEG_PER_CIRCLE_COUNT: f64 = 64.0;

/// `OPENGL_GAL::calcAngleStep` — `min(1e6/r, 2π/64)`.
pub fn calc_angle_step(radius: f64) -> f64 {
    (1.0e6 / radius).min(2.0 * std::f64::consts::PI / SEG_PER_CIRCLE_COUNT)
}

#[inline]
fn target_index(t: RenderTarget) -> usize {
    match t {
        RenderTarget::Cached => 0,
        RenderTarget::Noncached => 1,
        RenderTarget::Overlay => 2,
        RenderTarget::Temp => 3,
    }
}

pub struct Recorder {
    pub state: GalState,
    /// [cached, noncached, overlay, temp].
    pub managers: [VertexManager; 4],
    pub current_target: RenderTarget,

    // group bookkeeping (mirrors OPENGL_GAL::m_groups)
    groups: HashMap<i32, u32>,
    group_counter: i32,
    is_grouping: bool,

    pub font: BitmapFont,
}

impl Recorder {
    pub fn new(options: GalDisplayOptions) -> Self {
        Recorder {
            state: GalState::new(options),
            managers: [
                VertexManager::new(true),  // cached
                VertexManager::new(false), // noncached
                VertexManager::new(false), // overlay
                VertexManager::new(false), // temp
            ],
            current_target: RenderTarget::Cached,
            groups: HashMap::new(),
            group_counter: 0,
            is_grouping: false,
            font: BitmapFont::builtin(),
        }
    }

    #[inline]
    fn cur(&mut self) -> &mut VertexManager {
        &mut self.managers[target_index(self.current_target)]
    }
    /// Set the current manager's color. A method (not `self.cur().color(...)`)
    /// so `self.set_color(self.state.fill_color)` is allowed by two-phase borrow.
    #[inline]
    fn set_color(&mut self, c: Color4d) {
        self.cur().color(c);
    }
    #[inline]
    fn depth(&self) -> f32 {
        self.state.layer_depth as f32
    }

    pub fn set_target(&mut self, t: RenderTarget) {
        self.current_target = t;
    }
    pub fn get_target(&self) -> RenderTarget {
        self.current_target
    }

    // ------------------------------------------------------------------
    // Transform stack (Save/Restore/Translate/Rotate/Scale map to the manager)
    // ------------------------------------------------------------------

    pub fn save(&mut self) {
        self.cur().push_matrix();
    }
    pub fn restore(&mut self) {
        self.cur().pop_matrix();
    }
    pub fn translate(&mut self, v: Vector2D) {
        self.cur().translate(v.x as f32, v.y as f32, 0.0);
    }
    pub fn rotate(&mut self, angle: f64) {
        self.cur().rotate(angle as f32, 0.0, 0.0, 1.0);
    }
    pub fn scale(&mut self, s: Vector2D) {
        self.cur().scale(s.x as f32, s.y as f32, 1.0);
    }
    pub fn transform(&mut self, m: &kicad_gal::Matrix3x3D) {
        let mat = crate::math::Mat4::from_affine2d(m);
        self.cur().apply_matrix(mat);
    }

    // ------------------------------------------------------------------
    // Lines / segments
    // ------------------------------------------------------------------

    /// `drawLineQuad(start, end)` — 6 vertices (2 triangles), SHADER_LINE_A..F.
    fn line_quad(&mut self, start: Vector2D, end: Vector2D, width: f32) {
        let depth = self.depth();
        let m = self.cur();
        // vs = transformed direction (w=0 multiply), translation-free.
        let (dsx, dsy) = m.transform_dir(start.x as f32, start.y as f32);
        let (dex, dey) = m.transform_dir(end.x as f32, end.y as f32);
        let vsx = dex - dsx;
        let vsy = dey - dsy;
        let modes = [sm::LINE_A, sm::LINE_B, sm::LINE_C, sm::LINE_D, sm::LINE_E, sm::LINE_F];
        // vertex positions: A,B @ start; C,D,E @ end; F @ start
        let at_start = [true, true, false, false, false, true];
        for i in 0..6 {
            m.shader(modes[i], width, vsx, vsy);
            let p = if at_start[i] { start } else { end };
            m.vertex(p.x as f32, p.y as f32, depth);
        }
    }

    pub fn draw_line(&mut self, start: Vector2D, end: Vector2D) {
        self.set_color(self.state.stroke_color);
        self.line_quad(start, end, self.state.line_width);
    }

    pub fn draw_segment(&mut self, start: Vector2D, end: Vector2D, width: f64) {
        if start.x == end.x && start.y == end.y {
            self.draw_circle(start, width / 2.0);
            return;
        }
        if self.state.is_fill_enabled || width == 1.0 {
            self.state.line_width = width as f32;
            self.set_color(self.state.fill_color);
            self.line_quad(start, end, width as f32);
        } else {
            // Hollow (outlined) track: 2 thin edges + 2 stroked semicircle caps.
            self.state.line_width = 1.0;
            let stroke = self.state.stroke_color;
            self.cur().color(stroke);
            let seg = end - start;
            let len = (seg.x * seg.x + seg.y * seg.y).sqrt();
            let angle = seg.y.atan2(seg.x);
            self.save();
            self.translate(start);
            self.rotate(angle);
            let hw = width / 2.0;
            self.line_quad(Vector2D::new(0.0, hw), Vector2D::new(len, hw), 1.0);
            self.line_quad(Vector2D::new(0.0, -hw), Vector2D::new(len, -hw), 1.0);
            self.stroked_semi_circle(Vector2D::new(0.0, 0.0), hw, std::f64::consts::FRAC_PI_2);
            self.stroked_semi_circle(Vector2D::new(len, 0.0), hw, -std::f64::consts::FRAC_PI_2);
            self.restore();
        }
    }

    pub fn draw_segment_chain(&mut self, points: &[Vector2D], width: f64) {
        for w in points.windows(2) {
            self.draw_segment(w[0], w[1], width);
        }
    }

    pub fn draw_segment_chain_shape(&mut self, chain: &ShapeLineChain, width: f64) {
        let n = chain.point_count();
        let count = if chain.is_closed() { n } else { n - 1 };
        for i in 0..count {
            let a = chain.cpoint(i);
            let b = chain.cpoint((i + 1) % n);
            self.draw_segment(
                Vector2D::new(a.x as f64, a.y as f64),
                Vector2D::new(b.x as f64, b.y as f64),
                width,
            );
        }
    }

    // ------------------------------------------------------------------
    // Circles / hole wall
    // ------------------------------------------------------------------

    pub fn draw_circle(&mut self, center: Vector2D, radius: f64) {
        let depth = self.depth();
        let r = radius as f32;
        if self.state.is_fill_enabled {
            let fill = self.state.fill_color;
            let m = self.cur();
            m.color(fill);
            for idx in 1..=3u8 {
                m.shader(sm::FILLED_CIRCLE, idx as f32, r, 0.0);
                m.vertex(center.x as f32, center.y as f32, depth);
            }
        }
        if self.state.is_stroke_enabled {
            let stroke = self.state.stroke_color;
            let lw = self.state.line_width;
            let m = self.cur();
            m.color(stroke);
            for idx in 1..=3u8 {
                m.shader(sm::STROKED_CIRCLE, idx as f32, r, lw);
                m.vertex(center.x as f32, center.y as f32, depth);
            }
        }
    }

    /// `drawStrokedSemiCircle` — 3 vertices (indices 4,5,6), rotated by `angle`.
    fn stroked_semi_circle(&mut self, center: Vector2D, radius: f64, angle: f64) {
        let depth = self.depth();
        let stroke = self.state.stroke_color;
        let lw = self.state.line_width;
        self.save();
        self.translate(center);
        self.rotate(angle);
        let m = self.cur();
        m.color(stroke);
        for idx in 4..=6u8 {
            m.shader(sm::STROKED_CIRCLE, idx as f32, radius as f32, lw);
            m.vertex(0.0, 0.0, depth);
        }
        self.restore();
    }

    pub fn draw_hole_wall(&mut self, center: Vector2D, hole_radius: f64, wall_width: f64) {
        if !self.state.is_fill_enabled {
            return;
        }
        let depth = self.depth();
        let fill = self.state.fill_color;
        let m = self.cur();
        m.color(fill);
        for idx in 1..=3u8 {
            m.shader(sm::HOLE_WALL, idx as f32, hole_radius as f32, wall_width as f32);
            m.vertex(center.x as f32, center.y as f32, depth);
        }
    }

    // ------------------------------------------------------------------
    // Arcs
    // ------------------------------------------------------------------

    pub fn draw_arc(&mut self, center: Vector2D, radius: f64, start_angle: EdaAngle, angle: EdaAngle) {
        let mut start = start_angle.as_radians();
        let mut end = start + angle.as_radians();
        if start > end {
            std::mem::swap(&mut start, &mut end);
        }
        let inc = calc_angle_step(radius);
        let depth = self.depth();
        self.save();
        self.translate(center);

        if self.state.is_fill_enabled {
            let fill = self.state.fill_color;
            let m = self.cur();
            m.color(fill);
            m.shader(sm::NONE, 0.0, 0.0, 0.0);
            let mut a = start;
            while a + inc < end {
                m.vertex(0.0, 0.0, depth);
                m.vertex((a.cos() * radius) as f32, (a.sin() * radius) as f32, depth);
                a += inc;
                m.vertex((a.cos() * radius) as f32, (a.sin() * radius) as f32, depth);
            }
            // final wedge to the exact end
            m.vertex(0.0, 0.0, depth);
            m.vertex((a.cos() * radius) as f32, (a.sin() * radius) as f32, depth);
            m.vertex((end.cos() * radius) as f32, (end.sin() * radius) as f32, depth);
        }
        if self.state.is_stroke_enabled {
            self.set_color(self.state.stroke_color);
            let lw = self.state.line_width;
            let mut a = start;
            let mut prev = Vector2D::new(a.cos() * radius, a.sin() * radius);
            while a + inc < end {
                a += inc;
                let p = Vector2D::new(a.cos() * radius, a.sin() * radius);
                self.line_quad(prev, p, lw);
                prev = p;
            }
            let last = Vector2D::new(end.cos() * radius, end.sin() * radius);
            self.line_quad(prev, last, lw);
        }
        self.restore();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_arc_segment(
        &mut self,
        center: Vector2D,
        radius: f64,
        start_angle: EdaAngle,
        angle: EdaAngle,
        width: f64,
        max_error: f64,
    ) {
        if radius <= 0.0 {
            self.draw_circle(center, width / 2.0);
            return;
        }
        // seg count: max(SEG_PER_CIRCLE_COUNT, GetArcToSegmentCount(r, err, 360)).
        let seg360 = (SEG_PER_CIRCLE_COUNT as i32).max(kicad_math::geometry_utils::get_arc_to_segment_count(
            radius as i32,
            max_error as i32,
            kicad_math::eda_angle::FULL_CIRCLE,
        ));
        let full = 2.0 * std::f64::consts::PI;
        let inc0 = full / seg360 as f64;
        let sweep = angle.as_radians();
        let mut seg_count = (sweep.abs() / inc0).round() as i32;
        if seg_count % 2 != 0 {
            seg_count += 1; // round up to even
        }
        if seg_count == 0 {
            let s = start_angle.as_radians();
            let e = s + sweep;
            self.draw_segment(
                center + Vector2D::new(radius * s.cos(), radius * s.sin()),
                center + Vector2D::new(radius * e.cos(), radius * e.sin()),
                width,
            );
            return;
        }
        let inc = sweep / seg_count as f64;
        // Filled thick arc == stroked centreline of fat quads (the common case).
        let start = start_angle.as_radians();
        self.state.line_width = width as f32;
        self.save();
        self.translate(center);
        self.set_color(self.state.fill_color);
        let mut prev = Vector2D::new(start.cos() * radius, start.sin() * radius);
        for i in 1..=seg_count {
            let a = start + inc * i as f64;
            let p = Vector2D::new(a.cos() * radius, a.sin() * radius);
            self.line_quad(prev, p, width as f32);
            prev = p;
        }
        self.restore();
    }

    pub fn draw_ellipse(&mut self, center: Vector2D, major: f64, minor: f64, rotation: EdaAngle) {
        self.draw_ellipse_arc(
            center,
            major,
            minor,
            rotation,
            EdaAngle::from_radians(0.0),
            EdaAngle::from_radians(2.0 * std::f64::consts::PI),
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_ellipse_arc(
        &mut self,
        center: Vector2D,
        major: f64,
        minor: f64,
        rotation: EdaAngle,
        start_angle: EdaAngle,
        end_angle: EdaAngle,
    ) {
        let inc = calc_angle_step(major.max(minor));
        let rot = rotation.as_radians();
        let (rc, rs) = (rot.cos(), rot.sin());
        let eval = |t: f64| -> Vector2D {
            let x = major * t.cos();
            let y = minor * t.sin();
            Vector2D::new(x * rc - y * rs, x * rs + y * rc)
        };
        let start = start_angle.as_radians();
        let end = end_angle.as_radians();
        let depth = self.depth();
        self.save();
        self.translate(center);
        if self.state.is_fill_enabled {
            let fill = self.state.fill_color;
            let m = self.cur();
            m.color(fill);
            m.shader(sm::NONE, 0.0, 0.0, 0.0);
            let mut a = start;
            while a + inc < end {
                let p0 = eval(a);
                let p1 = eval(a + inc);
                m.vertex(0.0, 0.0, depth);
                m.vertex(p0.x as f32, p0.y as f32, depth);
                m.vertex(p1.x as f32, p1.y as f32, depth);
                a += inc;
            }
        }
        if self.state.is_stroke_enabled {
            self.set_color(self.state.stroke_color);
            let lw = self.state.line_width;
            let mut a = start;
            let mut prev = eval(a);
            while a + inc < end {
                a += inc;
                let p = eval(a);
                self.line_quad(prev, p, lw);
                prev = p;
            }
            let last = eval(end);
            self.line_quad(prev, last, lw);
        }
        self.restore();
    }

    // ------------------------------------------------------------------
    // Polygons / polylines / rectangle / curve
    // ------------------------------------------------------------------

    pub fn draw_polyline(&mut self, points: &[Vector2D]) {
        if points.is_empty() {
            return;
        }
        self.set_color(self.state.stroke_color);
        if points.len() == 1 {
            self.line_quad(points[0], points[0], self.state.line_width);
            return;
        }
        let lw = self.state.line_width;
        for w in points.windows(2) {
            self.line_quad(w[0], w[1], lw);
        }
    }

    pub fn draw_polyline_chain(&mut self, chain: &ShapeLineChain) {
        let pts: Vec<Vector2D> = (0..chain.point_count())
            .map(|i| {
                let p = chain.cpoint(i);
                Vector2D::new(p.x as f64, p.y as f64)
            })
            .collect();
        self.draw_polyline(&pts);
    }

    pub fn draw_polylines(&mut self, lists: &[Vec<Vector2D>]) {
        for l in lists {
            self.draw_polyline(l);
        }
    }

    /// `DrawPolygon(SHAPE_POLY_SET)` — fill via the cached triangulation
    /// (`drawTriangulatedPolyset`), stroke via outline polylines.
    ///
    /// Zone pours arrive **fractured** (each outline is a highly non-convex
    /// simple polygon whose knockouts/holes are stitched into the boundary via
    /// zero-width slits) and usually **without** a cached triangulation. A fan
    /// from vertex 0 is only valid for convex polygons, so it overfilled every
    /// concave slit — the whole pour rendered solid. Instead, when the incoming
    /// triangulation is stale we triangulate a clone (earcut, hole/concavity
    /// aware), exactly as `OPENGL_GAL::DrawPolygon` triangulates before
    /// `drawTriangulatedPolyset`. (browser-validated: interf_u GND pour.)
    pub fn draw_polygon(&mut self, poly_set: &ShapePolySet, _stroke_triangulation: bool) {
        let depth = self.depth();
        if self.state.is_fill_enabled {
            if poly_set.is_triangulation_up_to_date() {
                self.fill_triangulated(poly_set, depth);
            } else {
                let mut ps = poly_set.clone();
                ps.cache_triangulation(false);
                if ps.is_triangulation_up_to_date() {
                    self.fill_triangulated(&ps, depth);
                } else {
                    // Degenerate polyset (triangulation failed): fan the
                    // outlines as a last resort (convex-only correctness).
                    for i in 0..poly_set.outline_count() {
                        self.fill_outline_fan(poly_set.outline(i));
                    }
                }
            }
        }
        if self.state.is_stroke_enabled {
            for i in 0..poly_set.outline_count() {
                self.draw_polygon_chain(poly_set.outline(i));
            }
        }
    }

    /// Emit the triangles of an already-triangulated polyset (holes/concavity
    /// respected by the earcut triangulation).
    fn fill_triangulated(&mut self, poly_set: &ShapePolySet, depth: f32) {
        let fill = self.state.fill_color;
        let m = self.cur();
        m.color(fill);
        m.shader(sm::NONE, 0.0, 0.0, 0.0);
        for j in 0..poly_set.triangulated_poly_count() {
            let tp = poly_set.triangulated_polygon(j);
            for t in 0..tp.get_triangle_count() {
                let (a, b, c) = tp.get_triangle(t);
                m.vertex(a.x as f32, a.y as f32, depth);
                m.vertex(b.x as f32, b.y as f32, depth);
                m.vertex(c.x as f32, c.y as f32, depth);
            }
        }
    }

    /// Simple fan triangulation of a convex outline (degenerate last resort).
    fn fill_outline_fan(&mut self, chain: &ShapeLineChain) {
        let n = chain.point_count();
        if n < 3 {
            return;
        }
        let depth = self.depth();
        let fill = self.state.fill_color;
        let m = self.cur();
        m.color(fill);
        m.shader(sm::NONE, 0.0, 0.0, 0.0);
        let p0 = chain.cpoint(0);
        for i in 1..n - 1 {
            let a = chain.cpoint(i);
            let b = chain.cpoint(i + 1);
            m.vertex(p0.x as f32, p0.y as f32, depth);
            m.vertex(a.x as f32, a.y as f32, depth);
            m.vertex(b.x as f32, b.y as f32, depth);
        }
    }

    pub fn draw_polygon_pointlist(&mut self, points: &[Vector2D]) {
        // Fill via a triangle fan; stroke via a closed polyline.
        if self.state.is_fill_enabled && points.len() >= 3 {
            let depth = self.depth();
            let fill = self.state.fill_color;
            let m = self.cur();
            m.color(fill);
            m.shader(sm::NONE, 0.0, 0.0, 0.0);
            for i in 1..points.len() - 1 {
                m.vertex(points[0].x as f32, points[0].y as f32, depth);
                m.vertex(points[i].x as f32, points[i].y as f32, depth);
                m.vertex(points[i + 1].x as f32, points[i + 1].y as f32, depth);
            }
        }
        if self.state.is_stroke_enabled && points.len() >= 2 {
            let mut closed = points.to_vec();
            closed.push(points[0]);
            self.draw_polyline(&closed);
        }
    }

    pub fn draw_polygon_chain(&mut self, chain: &ShapeLineChain) {
        let n = chain.point_count();
        let mut pts: Vec<Vector2D> = (0..n)
            .map(|i| {
                let p = chain.cpoint(i);
                Vector2D::new(p.x as f64, p.y as f64)
            })
            .collect();
        if n > 0 {
            pts.push(pts[0]); // close
        }
        self.draw_polyline(&pts);
    }

    pub fn draw_rectangle(&mut self, start: Vector2D, end: Vector2D) {
        let depth = self.depth();
        if self.state.is_fill_enabled {
            let fill = self.state.fill_color;
            let m = self.cur();
            m.color(fill);
            m.shader(sm::NONE, 0.0, 0.0, 0.0);
            // 2 triangles: (start, (end.x,start.y), end) and (start, end, (start.x,end.y))
            let corners = [
                start,
                Vector2D::new(end.x, start.y),
                end,
                start,
                end,
                Vector2D::new(start.x, end.y),
            ];
            for c in corners {
                m.vertex(c.x as f32, c.y as f32, depth);
            }
        }
        if self.state.is_stroke_enabled {
            let pts = [
                start,
                Vector2D::new(end.x, start.y),
                end,
                Vector2D::new(start.x, end.y),
                start,
            ];
            self.draw_polyline(&pts);
        }
    }

    pub fn draw_curve(
        &mut self,
        start: Vector2D,
        control_a: Vector2D,
        control_b: Vector2D,
        end: Vector2D,
        _filter_value: f64,
    ) {
        // Fixed cubic subdivision (BEZIER_POLY stand-in); documented approximation.
        const N: usize = 32;
        let mut pts = Vec::with_capacity(N + 1);
        for i in 0..=N {
            let t = i as f64 / N as f64;
            let u = 1.0 - t;
            let b0 = u * u * u;
            let b1 = 3.0 * u * u * t;
            let b2 = 3.0 * u * t * t;
            let b3 = t * t * t;
            pts.push(Vector2D::new(
                b0 * start.x + b1 * control_a.x + b2 * control_b.x + b3 * end.x,
                b0 * start.y + b1 * control_a.y + b2 * control_b.y + b3 * end.y,
            ));
        }
        self.draw_polyline(&pts);
    }

    // ------------------------------------------------------------------
    // Glyphs / bitmap text
    // ------------------------------------------------------------------

    pub fn draw_glyph(&mut self, glyph: &Glyph, _nth: usize, _total: usize) {
        match glyph {
            Glyph::Stroke(g) => {
                let strokes: Vec<Vec<Vector2D>> = g.strokes().to_vec();
                self.draw_polylines(&strokes);
            }
            Glyph::Outline(g) => {
                // Triangulated outline fill (SHADER_NONE), like DrawGlyph outline.
                let depth = self.depth();
                let fill = self.state.fill_color;
                let mut ps = g.poly.clone();
                if !ps.is_triangulation_up_to_date() {
                    ps.cache_triangulation(false);
                }
                let m = self.cur();
                m.color(fill);
                m.shader(sm::NONE, 0.0, 0.0, 0.0);
                for j in 0..ps.triangulated_poly_count() {
                    let tp = ps.triangulated_polygon(j);
                    for t in 0..tp.get_triangle_count() {
                        let (a, b, c) = tp.get_triangle(t);
                        m.vertex(a.x as f32, a.y as f32, depth);
                        m.vertex(b.x as f32, b.y as f32, depth);
                        m.vertex(c.x as f32, c.y as f32, depth);
                    }
                }
            }
        }
    }

    /// `BitmapText` MSDF path (`opengl_gal.cpp:1882-2048` + `drawBitmapChar`).
    /// Plain-text subset (no `~{}` overbars / superscripts — those fall back to
    /// the stroke font in C++; documented in COVERAGE.md).
    pub fn bitmap_text(&mut self, text: &str, position: Vector2I, angle: EdaAngle) {
        if text.is_empty() {
            return;
        }
        let (text_w, text_h, common_offset) = self.compute_bitmap_text_size(text);
        let _ = text_w;
        let glyph_h = self.state.attributes.size.y as f64;
        if text_h <= 0.0 {
            return;
        }
        let scale = 1.4 * glyph_h / text_h;
        let flip_x = self.state.global_flip_x;
        let flip_y = self.state.attributes.mirrored ^ self.state.global_flip_y;

        self.save();
        self.set_color(self.state.stroke_color);
        self.translate(Vector2D::new(position.x as f64, position.y as f64));
        self.rotate(-angle.as_radians());
        self.scale(Vector2D::new(
            scale * if flip_x { -1.0 } else { 1.0 },
            scale * if flip_y { -1.0 } else { 1.0 },
        ));
        self.translate(Vector2D::new(0.0, -common_offset));

        for ch in text.chars() {
            self.draw_bitmap_char(ch);
        }
        self.restore();
    }

    /// `computeBitmapTextSize` → (width, height, commonOffset).
    fn compute_bitmap_text_size(&self, text: &str) -> (f64, f64, f64) {
        let default = *self.font.lookup('(' as u32).unwrap_or(self.font.fallback());
        let max_y = self.font.info.max_y as f64;
        let char_height = max_y - default.miny as f64;
        let mut width = 0.0f64;
        let mut min_common = max_y - default.maxy as f64;
        for ch in text.chars() {
            let g = self.font.lookup(ch as u32).unwrap_or(&default);
            width += g.advance as f64;
            let off = max_y - g.maxy as f64;
            if off < min_common {
                min_common = off;
            }
        }
        let mut h = char_height.max(0.0);
        h -= min_common;
        (width, h, min_common)
    }

    /// `drawBitmapChar` — 6 textured vertices (SHADER_FONT), advances the pen.
    fn draw_bitmap_char(&mut self, ch: char) {
        let depth = self.depth();
        let info = self.font.info;
        let tex_x = info.atlas_width as f32;
        let tex_y = info.atlas_height as f32;
        let smooth = info.smooth_pixels as f32;

        if ch == ' ' {
            let adv = self
                .font
                .lookup('x' as u32)
                .map(|g| g.advance * 0.74)
                .unwrap_or(0.0);
            self.cur().translate(adv, 0.0, 0.0);
            return;
        }

        let glyph = match self.font.lookup(ch as u32) {
            Some(g) => *g,
            None => *self.font.fallback(),
        };

        let gx = glyph.atlas_x as f32 + smooth;
        let gy = glyph.atlas_y as f32 + smooth;
        let w = glyph.atlas_w as f32 - smooth * 2.0;
        let h = glyph.atlas_h as f32 - smooth * 2.0;
        let xoff = glyph.minx;
        let round_adjust = (glyph.maxy - glyph.miny) - (glyph.atlas_h as f32 - smooth * 2.0);
        let top_adjust = info.max_y - glyph.maxy;
        let yoff = round_adjust + top_adjust;

        let m = self.cur();
        m.translate(xoff, yoff, 0.0);
        // texcoords go in shader params (p1=u, p2=v); V flipped.
        let uv = [
            (gx / tex_x, (gy + h) / tex_y, -0.0f32, -0.0f32),
            ((gx + w) / tex_x, (gy + h) / tex_y, w, -0.0),
            (gx / tex_x, gy / tex_y, -0.0, h),
            ((gx + w) / tex_x, (gy + h) / tex_y, w, -0.0),
            (gx / tex_x, gy / tex_y, -0.0, h),
            ((gx + w) / tex_x, gy / tex_y, w, h),
        ];
        for (u, v, px, py) in uv {
            m.shader(sm::FONT, u, v, 0.0);
            m.vertex(px, py, depth);
        }
        m.translate(-xoff + glyph.advance, -yoff, 0.0);
    }

    // ------------------------------------------------------------------
    // Groups (cached container display lists)
    // ------------------------------------------------------------------

    fn new_group_number(&mut self) -> i32 {
        loop {
            let n = self.group_counter;
            self.group_counter = self.group_counter.wrapping_add(1);
            if n >= 0 && !self.groups.contains_key(&n) {
                return n;
            }
        }
    }

    pub fn begin_group(&mut self) -> i32 {
        let n = self.new_group_number();
        self.groups.insert(n, n as u32);
        self.managers[0].set_item(n as u32);
        self.is_grouping = true;
        n
    }
    pub fn end_group(&mut self) {
        self.managers[0].finish_item();
        self.is_grouping = false;
    }
    pub fn change_group_color(&mut self, group: i32, color: Color4d) {
        if let Some(&id) = self.groups.get(&group) {
            self.managers[0].change_item_color(id, color);
        }
    }
    pub fn change_group_depth(&mut self, group: i32, depth: i32) {
        if let Some(&id) = self.groups.get(&group) {
            self.managers[0].change_item_depth(id, depth as f32);
        }
    }
    pub fn delete_group(&mut self, group: i32) {
        if let Some(id) = self.groups.remove(&group) {
            self.managers[0].delete_item(id);
        }
    }
    /// Group id → cached item id (for the GPU draw of `DrawGroup`).
    pub fn group_item(&self, group: i32) -> Option<u32> {
        self.groups.get(&group).copied()
    }
    pub fn clear_cache(&mut self) {
        self.groups.clear();
        self.managers[0].clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec() -> Recorder {
        Recorder::new(GalDisplayOptions::default())
    }

    #[test]
    fn calc_angle_step_matches_cpp() {
        // small radius -> clamped to 2pi/64; large radius -> 1e6/r
        let big = calc_angle_step(1.0e9);
        assert!((big - 1.0e6 / 1.0e9).abs() < 1e-12);
        let small = calc_angle_step(1.0);
        assert!((small - 2.0 * std::f64::consts::PI / 64.0).abs() < 1e-12);
    }

    #[test]
    fn line_emits_6_vertices_with_modes() {
        let mut r = rec();
        r.set_target(RenderTarget::Noncached);
        r.state.stroke_color = Color4d::new(1.0, 1.0, 1.0, 1.0);
        r.state.line_width = 3.0;
        r.draw_line(Vector2D::new(0.0, 0.0), Vector2D::new(10.0, 0.0));
        let s = r.managers[1].upload_slice();
        assert_eq!(s.len(), 6);
        let modes: Vec<f32> = s.iter().map(|v| v.shader[0]).collect();
        assert_eq!(modes, vec![sm::LINE_A, sm::LINE_B, sm::LINE_C, sm::LINE_D, sm::LINE_E, sm::LINE_F]);
        // vs = (10,0); line_width in shader[1]
        for v in s {
            assert_eq!(v.shader[1], 3.0);
            assert_eq!(v.shader[2], 10.0);
            assert_eq!(v.shader[3], 0.0);
        }
        // A,B at start; C,D,E at end; F at start
        assert_eq!(s[0].x, 0.0);
        assert_eq!(s[2].x, 10.0);
        assert_eq!(s[5].x, 0.0);
    }

    #[test]
    fn filled_circle_3_verts_shader_args() {
        let mut r = rec();
        r.set_target(RenderTarget::Noncached);
        r.state.is_fill_enabled = true;
        r.state.is_stroke_enabled = false;
        r.state.fill_color = Color4d::new(1.0, 0.0, 0.0, 1.0);
        r.draw_circle(Vector2D::new(5.0, 5.0), 7.0);
        let s = r.managers[1].upload_slice();
        assert_eq!(s.len(), 3);
        for (i, v) in s.iter().enumerate() {
            assert_eq!(v.shader[0], sm::FILLED_CIRCLE);
            assert_eq!(v.shader[1], (i + 1) as f32); // vertex index 1,2,3
            assert_eq!(v.shader[2], 7.0); // radius
            assert_eq!((v.x, v.y), (5.0, 5.0));
        }
    }

    #[test]
    fn hole_wall_shader_args() {
        let mut r = rec();
        r.set_target(RenderTarget::Noncached);
        r.state.is_fill_enabled = true;
        r.draw_hole_wall(Vector2D::new(0.0, 0.0), 4.0, 1.5);
        let s = r.managers[1].upload_slice();
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].shader[0], sm::HOLE_WALL);
        assert_eq!(s[0].shader[2], 4.0);
        assert_eq!(s[0].shader[3], 1.5);
    }

    #[test]
    fn rectangle_fill_is_two_triangles() {
        let mut r = rec();
        r.set_target(RenderTarget::Noncached);
        r.state.is_fill_enabled = true;
        r.state.is_stroke_enabled = false;
        r.draw_rectangle(Vector2D::new(0.0, 0.0), Vector2D::new(2.0, 3.0));
        let s = r.managers[1].upload_slice();
        assert_eq!(s.len(), 6);
        for v in s {
            assert_eq!(v.shader[0], sm::NONE);
        }
    }

    #[test]
    fn arc_fill_emits_triangle_fan() {
        let mut r = rec();
        r.set_target(RenderTarget::Noncached);
        r.state.is_fill_enabled = true;
        r.state.is_stroke_enabled = false;
        r.draw_arc(
            Vector2D::new(0.0, 0.0),
            1000.0,
            EdaAngle::from_radians(0.0),
            EdaAngle::from_radians(std::f64::consts::PI),
        );
        let s = r.managers[1].upload_slice();
        assert!(s.len() >= 3 && s.len().is_multiple_of(3), "fan is whole triangles, got {}", s.len());
        assert_eq!(s[0].shader[0], sm::NONE);
    }

    #[test]
    fn group_lifecycle_and_draw() {
        let mut r = rec();
        r.set_target(RenderTarget::Cached);
        let g = r.begin_group();
        r.state.is_fill_enabled = true;
        r.state.is_stroke_enabled = false;
        r.draw_circle(Vector2D::new(0.0, 0.0), 1.0);
        r.end_group();
        let id = r.group_item(g).unwrap();
        let range = r.managers[0].item_range(id).unwrap();
        assert_eq!(range.size, 3);
        // recolor rewrites the stored verts
        r.change_group_color(g, Color4d::new(0.0, 1.0, 0.0, 1.0));
        assert_eq!(r.managers[0].upload_slice()[range.offset as usize].g, 255);
        r.delete_group(g);
        assert!(r.group_item(g).is_none());
    }

    #[test]
    fn bitmap_text_emits_font_quads() {
        let mut r = rec();
        r.set_target(RenderTarget::Noncached);
        r.state.attributes.size = Vector2I::new(1000, 1000);
        r.bitmap_text("AB", Vector2I::new(0, 0), EdaAngle::from_radians(0.0));
        let s = r.managers[1].upload_slice();
        // 2 chars * 6 verts
        assert_eq!(s.len(), 12);
        assert_eq!(s[0].shader[0], sm::FONT);
    }
}
