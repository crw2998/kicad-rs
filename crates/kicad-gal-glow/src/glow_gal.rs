//! [`GlowGal`] — the WebGL2 backend: a [`Recorder`] (CPU primitive recording) +
//! the GL renderer (programs, per-target [`GpuManager`]s, [`Compositor`]).
//! Implements [`kicad_gal::Gal`].
//!
//! Frame model (ports `OPENGL_GAL::Begin/EndDrawing`): drawing calls record into
//! the per-target vertex managers (CPU); `end_drawing` uploads + draws them into
//! the compositor buffers, then composites main→overlay→screen through the AA
//! presentor. **The GL half is browser-validated-only** (no GL context here).

use std::rc::Rc;

use glow::HasContext;
use kicad_font::Glyph;
use kicad_gal::Matrix3x3D;
use kicad_math::{EdaAngle, ShapeLineChain, ShapePolySet, Vector2D, Vector2I};
use kicad_settings::color4d::Color4d;

use kicad_gal::{Gal, GalDisplayOptions, GalError, GalState, RenderTarget};

use crate::antialiasing::AaMode;
use crate::GlowError;
use crate::assets;
use crate::compositor::Compositor;
use crate::gpu::{AttribLocations, GpuManager, Program};
use crate::math::Mat4;
use crate::recorder::Recorder;
use crate::shaders;

struct Uniforms {
    mvp: Option<glow::UniformLocation>,
    world_pixel_size: Option<glow::UniformLocation>,
    screen_pixel_size: Option<glow::UniformLocation>,
    pixel_size_multiplier: Option<glow::UniformLocation>,
    min_line_pixel_width: Option<glow::UniformLocation>,
    antialiasing_offset: Option<glow::UniformLocation>,
    font_texture: Option<glow::UniformLocation>,
    font_texture_width: Option<glow::UniformLocation>,
}

/// The WebGL2/OpenGL GAL backend.
pub struct GlowGal {
    gl: Rc<glow::Context>,
    recorder: Recorder,

    program: Program,
    attribs: AttribLocations,
    uniforms: Uniforms,
    vao: glow::VertexArray,
    /// per-target GPU managers [cached, noncached, overlay, temp].
    gpu: [GpuManager; 4],
    compositor: Compositor,
    font_tex: glow::Texture,
    aa: AaMode,

    /// cached items to draw this frame (recorded by `draw_group`).
    cached_draw_order: Vec<u32>,
    /// diff-mode: whether we are currently drawing into the temp buffer.
    in_diff: bool,
}

impl GlowGal {
    /// See `API.md` §1. Creates all GL objects eagerly; the context must be
    /// current + WebGL2-capable.
    pub fn new(
        gl: Rc<glow::Context>,
        width: i32,
        height: i32,
        options: &GalDisplayOptions,
    ) -> Result<GlowGal, GlowError> {
        let aa = AaMode::from_option(options.antialiasing_mode);

        let program =
            Program::new(&gl, shaders::KICAD_VERT, shaders::KICAD_FRAG).map_err(GlowError::Shader)?;
        let attribs = AttribLocations::query(&gl, &program);
        let uniforms = Uniforms {
            mvp: program.uniform(&gl, shaders::U_MVP_MATRIX),
            world_pixel_size: program.uniform(&gl, shaders::U_WORLD_PIXEL_SIZE),
            screen_pixel_size: program.uniform(&gl, shaders::U_SCREEN_PIXEL_SIZE),
            pixel_size_multiplier: program.uniform(&gl, shaders::U_PIXEL_SIZE_MULTIPLIER),
            min_line_pixel_width: program.uniform(&gl, shaders::U_MIN_LINE_PIXEL_WIDTH),
            antialiasing_offset: program.uniform(&gl, shaders::U_ANTIALIASING_OFFSET),
            font_texture: program.uniform(&gl, shaders::U_FONT_TEXTURE),
            font_texture_width: program.uniform(&gl, shaders::U_FONT_TEXTURE_WIDTH),
        };

        let (vao, gpu, font_tex) = unsafe {
            let vao = gl.create_vertex_array().map_err(GlowError::GlCreate)?;
            let gpu = [
                GpuManager::new(&gl).map_err(GlowError::GlCreate)?,
                GpuManager::new(&gl).map_err(GlowError::GlCreate)?,
                GpuManager::new(&gl).map_err(GlowError::GlCreate)?,
                GpuManager::new(&gl).map_err(GlowError::GlCreate)?,
            ];

            // Upload the MSDF font atlas to texture unit 2.
            let font_tex = gl.create_texture().map_err(GlowError::GlCreate)?;
            gl.active_texture(glow::TEXTURE0 + shaders::FONT_TEXTURE_UNIT);
            gl.bind_texture(glow::TEXTURE_2D, Some(font_tex));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGB8 as i32,
                assets::FONT_ATLAS_WIDTH as i32,
                assets::FONT_ATLAS_HEIGHT as i32,
                0,
                glow::RGB,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(assets::FONT_ATLAS)),
            );
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.active_texture(glow::TEXTURE0);
            (vao, gpu, font_tex)
        };

        let compositor = Compositor::new(&gl, width, height, aa).map_err(GlowError::GlCreate)?;

        let mut recorder = Recorder::new(options.clone());
        recorder.state.screen_size = Vector2I::new(width, height);

        Ok(GlowGal {
            gl,
            recorder,
            program,
            attribs,
            uniforms,
            vao,
            gpu,
            compositor,
            font_tex,
            aa,
            cached_draw_order: Vec::new(),
            in_diff: false,
        })
    }

    /// Convenience constructor for wasm embedders (`API.md §2`): build the
    /// backend directly from a canvas/OffscreenCanvas `WebGl2RenderingContext`
    /// (wraps `glow::Context::from_webgl2_context`). Keeps `glow` internal to
    /// this crate — the embedder only deals in `web_sys` + `GalDisplayOptions`.
    #[cfg(target_arch = "wasm32")]
    pub fn from_webgl2_context(
        context: web_sys::WebGl2RenderingContext,
        width: i32,
        height: i32,
        options: &GalDisplayOptions,
    ) -> Result<GlowGal, GlowError> {
        let gl = glow::Context::from_webgl2_context(context);
        GlowGal::new(Rc::new(gl), width, height, options)
    }

    /// See `API.md` §4.
    pub fn resize(&mut self, width: i32, height: i32) {
        self.recorder.state.screen_size = Vector2I::new(width, height);
        let _ = self.compositor.resize(&self.gl, width, height);
    }

    pub fn screen_size(&self) -> (i32, i32) {
        let s = self.recorder.state.screen_size;
        (s.x, s.y)
    }

    /// See `API.md` §5 — RGBA8, top-row-first.
    pub fn read_pixels(&self) -> Vec<u8> {
        let (w, h) = self.screen_size();
        let (w, h) = (w.max(0) as usize, h.max(0) as usize);
        let mut buf = vec![0u8; w * h * 4];
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            self.gl.read_pixels(
                0,
                0,
                w as i32,
                h as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut buf)),
            );
        }
        // GL returns bottom-row-first; flip to image (top-first) order.
        let row = w * 4;
        let mut out = vec![0u8; buf.len()];
        for y in 0..h {
            let src = (h - 1 - y) * row;
            let dst = y * row;
            out[dst..dst + row].copy_from_slice(&buf[src..src + row]);
        }
        out
    }

    /// Compute + upload the per-frame uniforms (`opengl_gal.cpp:707-718`).
    fn set_frame_uniforms(&mut self) {
        let gl = &self.gl;
        self.program.use_program(gl);

        // MVP = ortho(projection) * modelview(worldScreen).
        let ws = self.recorder.state.world_screen_matrix;
        let modelview = Mat4::from_world_screen(&ws);
        let dr = self.recorder.state.depth_range;
        let screen = self.recorder.state.screen_size;
        let ortho = Mat4::ortho(
            0.0,
            f64::from(screen.x),
            f64::from(screen.y),
            0.0,
            -dr.x,
            -dr.y,
        );
        let mvp = ortho * modelview;

        // worldPixelSize = min(|screenWorld scale|) / scaleFactor.
        let sw = self.recorder.state.screen_world_matrix.get_scale();
        let sf = self.recorder.state.options.scale_factor;
        let world_pixel = sw.x.abs().min(sw.y.abs()) / sf;
        let screen_px = (
            (2.0 / (f64::from(screen.x) * sf)) as f32,
            (2.0 / (f64::from(screen.y) * sf)) as f32,
        );
        let mult = self.aa.supersampling_factor();
        let (ox, oy) = self.aa.rendering_offset();
        let aa_off = ((ox * screen_px.0 as f64) as f32, (oy * screen_px.1 as f64) as f32);

        unsafe {
            if let Some(l) = &self.uniforms.mvp {
                gl.uniform_matrix_4_f32_slice(Some(l), false, mvp.as_slice());
            }
            if let Some(l) = &self.uniforms.world_pixel_size {
                gl.uniform_1_f32(Some(l), world_pixel as f32);
            }
            if let Some(l) = &self.uniforms.screen_pixel_size {
                gl.uniform_2_f32(Some(l), screen_px.0, screen_px.1);
            }
            if let Some(l) = &self.uniforms.pixel_size_multiplier {
                gl.uniform_1_f32(Some(l), mult as f32);
            }
            if let Some(l) = &self.uniforms.antialiasing_offset {
                gl.uniform_2_f32(Some(l), aa_off.0, aa_off.1);
            }
            if let Some(l) = &self.uniforms.min_line_pixel_width {
                gl.uniform_1_f32(Some(l), self.recorder.state.min_line_width);
            }
            if let Some(l) = &self.uniforms.font_texture {
                gl.uniform_1_i32(Some(l), shaders::FONT_TEXTURE_UNIT as i32);
            }
            if let Some(l) = &self.uniforms.font_texture_width {
                gl.uniform_1_i32(Some(l), assets::FONT_ATLAS_WIDTH as i32);
            }
        }
    }

    fn buffer_for(&self, target: RenderTarget) -> u32 {
        match target {
            RenderTarget::Cached | RenderTarget::Noncached => self.compositor.main,
            RenderTarget::Overlay => self.compositor.overlay,
            RenderTarget::Temp => self.compositor.temp,
        }
    }
}

impl Gal for GlowGal {
    fn state(&self) -> &GalState {
        &self.recorder.state
    }
    fn state_mut(&mut self) -> &mut GalState {
        &mut self.recorder.state
    }
    fn is_opengl_engine(&self) -> bool {
        true
    }

    // --- drawing (delegate to the recorder) ---
    fn draw_line(&mut self, start: Vector2D, end: Vector2D) {
        self.recorder.draw_line(start, end);
    }
    fn draw_segment(&mut self, start: Vector2D, end: Vector2D, width: f64) {
        self.recorder.draw_segment(start, end, width);
    }
    fn draw_segment_chain(&mut self, points: &[Vector2D], width: f64) {
        self.recorder.draw_segment_chain(points, width);
    }
    fn draw_segment_chain_shape(&mut self, chain: &ShapeLineChain, width: f64) {
        self.recorder.draw_segment_chain_shape(chain, width);
    }
    fn draw_polyline(&mut self, points: &[Vector2D]) {
        self.recorder.draw_polyline(points);
    }
    fn draw_polyline_chain(&mut self, chain: &ShapeLineChain) {
        self.recorder.draw_polyline_chain(chain);
    }
    fn draw_polylines(&mut self, point_lists: &[Vec<Vector2D>]) {
        self.recorder.draw_polylines(point_lists);
    }
    fn draw_circle(&mut self, center: Vector2D, radius: f64) {
        self.recorder.draw_circle(center, radius);
    }
    fn draw_hole_wall(&mut self, center: Vector2D, hole_radius: f64, wall_width: f64) {
        self.recorder.draw_hole_wall(center, hole_radius, wall_width);
    }
    fn draw_arc(&mut self, center: Vector2D, radius: f64, start_angle: EdaAngle, angle: EdaAngle) {
        self.recorder.draw_arc(center, radius, start_angle, angle);
    }
    fn draw_arc_segment(
        &mut self,
        center: Vector2D,
        radius: f64,
        start_angle: EdaAngle,
        angle: EdaAngle,
        width: f64,
        max_error: f64,
    ) {
        self.recorder
            .draw_arc_segment(center, radius, start_angle, angle, width, max_error);
    }
    fn draw_ellipse(&mut self, center: Vector2D, major: f64, minor: f64, rotation: EdaAngle) {
        self.recorder.draw_ellipse(center, major, minor, rotation);
    }
    fn draw_ellipse_arc(
        &mut self,
        center: Vector2D,
        major: f64,
        minor: f64,
        rotation: EdaAngle,
        start_angle: EdaAngle,
        end_angle: EdaAngle,
    ) {
        self.recorder
            .draw_ellipse_arc(center, major, minor, rotation, start_angle, end_angle);
    }
    fn draw_rectangle(&mut self, start: Vector2D, end: Vector2D) {
        self.recorder.draw_rectangle(start, end);
    }
    fn draw_polygon_pointlist(&mut self, points: &[Vector2D]) {
        self.recorder.draw_polygon_pointlist(points);
    }
    fn draw_polygon(&mut self, poly_set: &ShapePolySet, stroke_triangulation: bool) {
        self.recorder.draw_polygon(poly_set, stroke_triangulation);
    }
    fn draw_polygon_chain(&mut self, chain: &ShapeLineChain) {
        self.recorder.draw_polygon_chain(chain);
    }
    fn draw_curve(&mut self, s: Vector2D, ca: Vector2D, cb: Vector2D, e: Vector2D, filter: f64) {
        self.recorder.draw_curve(s, ca, cb, e, filter);
    }
    fn draw_glyph(&mut self, glyph: &Glyph, nth: usize, total: usize) -> Result<(), GalError> {
        self.recorder.draw_glyph(glyph, nth, total);
        Ok(())
    }
    fn bitmap_text(&mut self, text: &str, position: Vector2I, angle: EdaAngle) {
        self.recorder.bitmap_text(text, position, angle);
    }

    // --- screen ---
    fn resize_screen(&mut self, width: i32, height: i32) {
        self.resize(width, height);
    }
    fn clear_screen(&mut self) {
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            self.gl.clear_color(0.0, 0.0, 0.0, 1.0);
            self.gl
                .clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
        }
    }

    // --- transforms ---
    fn transform(&mut self, m: &Matrix3x3D) {
        self.recorder.transform(m);
    }
    fn rotate(&mut self, angle: f64) {
        self.recorder.rotate(angle);
    }
    fn translate(&mut self, t: Vector2D) {
        self.recorder.translate(t);
    }
    fn scale(&mut self, s: Vector2D) {
        self.recorder.scale(s);
    }
    fn save(&mut self) {
        self.recorder.save();
    }
    fn restore(&mut self) {
        self.recorder.restore();
    }

    // --- transform matrix override: half-pixel look-at snap (opengl_gal.cpp:3249) ---
    fn compute_world_screen_matrix(&mut self) {
        let s = &mut self.recorder.state;
        s.compute_world_scale();
        let r = s.world_scale;
        if r != 0.0 {
            let snap = |f: f64| ((f / r).ceil() - 0.5) * r;
            s.look_at_point.x = snap(s.look_at_point.x);
            s.look_at_point.y = snap(s.look_at_point.y);
        }
        s.compute_world_screen_matrix();
    }

    // --- groups ---
    fn begin_group(&mut self) -> i32 {
        self.recorder.begin_group()
    }
    fn end_group(&mut self) {
        self.recorder.end_group();
    }
    fn draw_group(&mut self, group_number: i32) {
        if let Some(id) = self.recorder.group_item(group_number) {
            self.cached_draw_order.push(id);
        }
    }
    fn change_group_color(&mut self, group_number: i32, new_color: Color4d) {
        self.recorder.change_group_color(group_number, new_color);
    }
    fn change_group_depth(&mut self, group_number: i32, depth: i32) {
        self.recorder.change_group_depth(group_number, depth);
    }
    fn delete_group(&mut self, group_number: i32) {
        self.recorder.delete_group(group_number);
    }
    fn clear_cache(&mut self) {
        self.recorder.clear_cache();
        self.cached_draw_order.clear();
    }

    // --- targets ---
    fn set_target(&mut self, target: RenderTarget) {
        self.recorder.set_target(target);
    }
    fn get_target(&self) -> RenderTarget {
        self.recorder.get_target()
    }
    fn clear_target(&mut self, target: RenderTarget) {
        let buf = self.buffer_for(target);
        self.compositor.set_buffer(&self.gl, buf);
        let color = if target == RenderTarget::Overlay {
            Color4d::new(0.0, 0.0, 0.0, 1.0)
        } else {
            self.recorder.state.clear_color
        };
        self.compositor.clear_buffer(&self.gl, color);
    }

    fn start_diff_layer(&mut self) {
        self.recorder.set_target(RenderTarget::Temp);
        self.clear_target(RenderTarget::Temp);
        self.in_diff = true;
    }
    fn end_diff_layer(&mut self) {
        if self.in_diff {
            // flush temp, then |temp - main| into main
            self.flush_managers_to_current_buffer(RenderTarget::Temp);
            self.compositor
                .draw_buffer_difference(&self.gl, self.compositor.temp, self.compositor.main);
            self.in_diff = false;
        }
    }

    // --- grid ---
    /// `OPENGL_GAL::DrawGrid` forces the NONCACHED target; we do the same then
    /// run the shared grid logic through the `draw_grid_*` hooks below.
    fn draw_grid(&mut self) {
        let prev = self.recorder.get_target();
        self.recorder.set_target(RenderTarget::Noncached);
        kicad_gal::grid::draw_grid(self);
        self.recorder.set_target(prev);
    }
    fn draw_grid_axes(&mut self, start: Vector2D, end: Vector2D) {
        let prev = self.recorder.state.stroke_color;
        self.recorder.state.stroke_color = self.recorder.state.axes_color;
        self.recorder.draw_line(start, end);
        self.recorder.state.stroke_color = prev;
    }
    fn draw_grid_line(&mut self, start: Vector2D, end: Vector2D) {
        self.recorder.state.stroke_color = self.recorder.state.grid_color;
        self.recorder.draw_line(start, end);
    }
    fn draw_grid_cross(&mut self, point: Vector2D) {
        self.recorder.state.stroke_color = self.recorder.state.grid_color;
        let s = f64::from(self.recorder.state.line_width) / self.recorder.state.world_scale.max(1e-9);
        self.recorder
            .draw_line(Vector2D::new(point.x - s, point.y), Vector2D::new(point.x + s, point.y));
        self.recorder
            .draw_line(Vector2D::new(point.x, point.y - s), Vector2D::new(point.x, point.y + s));
    }
    fn draw_grid_point(&mut self, point: Vector2D, width: f64, height: f64) {
        // width/height in device px -> world.
        let ws = self.recorder.state.world_scale.max(1e-9);
        let (w, h) = (width / ws / 2.0, height / ws / 2.0);
        let fill_prev = self.recorder.state.is_fill_enabled;
        self.recorder.state.is_fill_enabled = true;
        self.recorder.state.fill_color = self.recorder.state.grid_color;
        self.recorder.draw_rectangle(
            Vector2D::new(point.x - w, point.y - h),
            Vector2D::new(point.x + w, point.y + h),
        );
        self.recorder.state.is_fill_enabled = fill_prev;
    }

    // --- frame lifecycle ---
    fn begin_drawing(&mut self) {
        unsafe {
            self.gl.bind_vertex_array(Some(self.vao));
            self.gl.enable(glow::DEPTH_TEST);
            self.gl.depth_func(glow::LESS);
            self.gl.enable(glow::BLEND);
            self.gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
            self.gl.active_texture(glow::TEXTURE0 + shaders::FONT_TEXTURE_UNIT);
            self.gl.bind_texture(glow::TEXTURE_2D, Some(self.font_tex));
            self.gl.active_texture(glow::TEXTURE0);
        }

        self.compositor.begin(&self.gl);

        // world<->screen + uniforms
        self.compute_world_screen_matrix();
        self.set_frame_uniforms();

        // Clear the app buffers (each frame is a full redraw).
        for t in [RenderTarget::Cached, RenderTarget::Overlay, RenderTarget::Temp] {
            self.clear_target(t);
        }

        // Reset the transient managers (cached persists).
        self.recorder.managers[1].clear();
        self.recorder.managers[2].clear();
        self.recorder.managers[3].clear();
        self.cached_draw_order.clear();
    }

    fn end_drawing(&mut self) {
        // Draw cached + noncached into the main buffer.
        self.compositor.set_buffer(&self.gl, self.compositor.main);
        self.program.use_program(&self.gl);
        unsafe { self.gl.bind_vertex_array(Some(self.vao)) };

        let order = std::mem::take(&mut self.cached_draw_order);
        // noncached (manager 1) — whole arena
        self.gpu[1].draw_all(&self.gl, &self.recorder.managers[1], &self.attribs, true);
        // cached (manager 0) — recorded group order
        self.gpu[0].draw_cached(&self.gl, &self.recorder.managers[0], &order, &self.attribs, true);
        self.cached_draw_order = order;

        // Overlay into the overlay buffer.
        self.compositor.set_buffer(&self.gl, self.compositor.overlay);
        self.gpu[2].draw_all(&self.gl, &self.recorder.managers[2], &self.attribs, true);

        // Composite main -> overlay -> screen through the AA presentor.
        self.compositor.draw_buffer(&self.gl, self.compositor.main);
        self.compositor.draw_buffer(&self.gl, self.compositor.overlay);
        self.compositor.present(&self.gl);
    }

    fn update_display_options(&mut self, options: &GalDisplayOptions) -> bool {
        let new_aa = AaMode::from_option(options.antialiasing_mode);
        let changed = new_aa != self.aa;
        if changed {
            self.aa = new_aa;
            let _ = self.compositor.set_aa(&self.gl, new_aa);
        }
        self.recorder.state.options = options.clone();
        self.recorder.state.updated_gal_display_options() || changed
    }
}

impl GlowGal {
    /// Flush a target's manager into the currently-bound buffer (used by diff).
    fn flush_managers_to_current_buffer(&mut self, target: RenderTarget) {
        let idx = match target {
            RenderTarget::Cached => 0,
            RenderTarget::Noncached => 1,
            RenderTarget::Overlay => 2,
            RenderTarget::Temp => 3,
        };
        self.program.use_program(&self.gl);
        self.gpu[idx].draw_all(&self.gl, &self.recorder.managers[idx], &self.attribs, true);
    }
}

impl Drop for GlowGal {
    fn drop(&mut self) {
        unsafe {
            self.gl.delete_texture(self.font_tex);
            self.gl.delete_vertex_array(self.vao);
        }
        for g in &self.gpu {
            g.delete(&self.gl);
        }
    }
}
