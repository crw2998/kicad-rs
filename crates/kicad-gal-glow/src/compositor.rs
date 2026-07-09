//! `OPENGL_COMPOSITOR` — FBO buffers, target switching, present, and the
//! DIFF/negatives hooks. **Browser-validated-only** (issues real GL).
//!
//! WebGL2 adaptation (documented in COVERAGE.md): the desktop code uses ONE FBO
//! with N color attachments + `glDrawBuffer` to switch. WebGL2's `drawBuffers`
//! indexing is awkward, so we use **one FBO per compositor buffer**, each a
//! `COLOR_ATTACHMENT0` RGBA8 texture + its own `DEPTH24_STENCIL8` renderbuffer.
//! This is equivalent: the C++ shares one depth buffer but re-clears it per
//! target (each `ClearTarget` clears DEPTH), so per-FBO depth yields identical
//! results. Buffer handles are 1-indexed; `0` = `DIRECT_RENDERING` (screen).
//!
//! Present blend funcs match the C++: buffer→buffer blit is premultiplied over
//! (`ONE, ONE_MINUS_SRC_ALPHA`), scene draw is `SRC_ALPHA, ONE_MINUS_SRC_ALPHA`.

use glow::HasContext;

use crate::antialiasing::AaMode;
use crate::assets;
use crate::gpu::Program;
use crate::shaders;
use kicad_settings::color4d::Color4d;

pub const DIRECT_RENDERING: u32 = 0;

struct Buffer {
    fbo: glow::Framebuffer,
    color: glow::Texture,
    depth: glow::Renderbuffer,
    w: i32,
    h: i32,
}

pub struct Compositor {
    buffers: Vec<Buffer>,
    screen_w: i32,
    screen_h: i32,
    aa: AaMode,
    cur: u32,

    // GAL app buffers.
    pub main: u32,
    pub temp: u32,
    pub overlay: u32,

    // AA-internal buffers.
    ssaa: u32,
    smaa_base: u32,
    smaa_edges: u32,
    smaa_blend: u32,

    // present / diff resources.
    blit: Program,
    quad: glow::Buffer,
    xor: Program,
    smaa_area: Option<glow::Texture>,
    smaa_search: Option<glow::Texture>,
    smaa_pass: [Option<Program>; 3],
}

impl Compositor {
    pub fn new(gl: &glow::Context, w: i32, h: i32, aa: AaMode) -> Result<Compositor, String> {
        let blit = Program::new(gl, shaders::BLIT_VERT, shaders::BLIT_FRAG)?;
        let xor = Program::new(gl, shaders::XOR_DIFF_VERT, shaders::XOR_DIFF_FRAG)?;
        let quad = make_quad(gl)?;

        let mut c = Compositor {
            buffers: Vec::new(),
            screen_w: w,
            screen_h: h,
            aa,
            cur: DIRECT_RENDERING,
            main: 0,
            temp: 0,
            overlay: 0,
            ssaa: 0,
            smaa_base: 0,
            smaa_edges: 0,
            smaa_blend: 0,
            blit,
            quad,
            xor,
            smaa_area: None,
            smaa_search: None,
            smaa_pass: [None, None, None],
        };
        c.initialize(gl)?;
        Ok(c)
    }

    fn initialize(&mut self, gl: &glow::Context) -> Result<(), String> {
        let (iw, ih) = self.aa.internal_buffer_size(self.screen_w, self.screen_h);
        // AA-internal buffers get the low handles, then main/temp/overlay.
        match self.aa {
            AaMode::None => {}
            AaMode::Supersampling => {
                self.ssaa = self.create_buffer(gl, iw, ih)?;
                self.set_linear(gl, self.ssaa);
            }
            AaMode::Smaa => {
                self.smaa_base = self.create_buffer(gl, iw, ih)?;
                self.smaa_edges = self.create_buffer(gl, iw, ih)?;
                self.smaa_blend = self.create_buffer(gl, iw, ih)?;
                self.set_linear(gl, self.smaa_base);
                self.set_linear(gl, self.smaa_edges);
                self.set_linear(gl, self.smaa_blend);
                self.load_smaa(gl)?;
            }
        }
        self.main = self.create_buffer(gl, iw, ih)?;
        self.temp = self.create_buffer(gl, iw, ih)?;
        self.overlay = self.create_buffer(gl, iw, ih)?;
        Ok(())
    }

    fn create_buffer(&mut self, gl: &glow::Context, w: i32, h: i32) -> Result<u32, String> {
        unsafe {
            let fbo = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));

            let color = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(color));
            // RGBA8, faithful to OPENGL_COMPOSITOR (opengl_compositor.cpp:266).
            // NOTE (browser-validated): semi-transparent copper pours composite
            // ±1 off Cairo/real-pcbnew-GL on SwiftShader's software rasterizer —
            // an 8-bit blend/interpolation rounding artifact of SwiftShader, not
            // a port bug (blend funcs, clears, and c*255 quantization all match
            // KiCad; real pcbnew GL matches Cairo). An RGBA16F intermediate was
            // tried and produced byte-identical SwiftShader output, so the
            // residual is not 8-bit precision. Documented in COVERAGE.md.
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                w,
                h,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(color),
                0,
            );

            let depth = gl.create_renderbuffer()?;
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
            gl.renderbuffer_storage(glow::RENDERBUFFER, glow::DEPTH24_STENCIL8, w, h);
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::DEPTH_STENCIL_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(depth),
            );

            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            if status != glow::FRAMEBUFFER_COMPLETE {
                return Err(format!("framebuffer incomplete: 0x{status:x}"));
            }
            self.buffers.push(Buffer { fbo, color, depth, w, h });
            Ok(self.buffers.len() as u32)
        }
    }

    fn set_linear(&self, gl: &glow::Context, handle: u32) {
        if let Some(b) = self.buffers.get(handle as usize - 1) {
            unsafe {
                gl.bind_texture(glow::TEXTURE_2D, Some(b.color));
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            }
        }
    }

    fn load_smaa(&mut self, gl: &glow::Context) -> Result<(), String> {
        unsafe {
            let area = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(area));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RG8 as i32,
                assets::AREATEX_WIDTH as i32,
                assets::AREATEX_HEIGHT as i32,
                0,
                glow::RG,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(assets::SMAA_AREA)),
            );
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            self.smaa_area = Some(area);

            let search = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(search));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::R8 as i32,
                assets::SEARCHTEX_WIDTH as i32,
                assets::SEARCHTEX_HEIGHT as i32,
                0,
                glow::RED,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(assets::SMAA_SEARCH)),
            );
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            self.smaa_search = Some(search);
        }
        for i in 0..3u8 {
            let vs = shaders::smaa_source(i + 1, true);
            let fs = shaders::smaa_source(i + 1, false);
            self.smaa_pass[i as usize] = Program::new(gl, &vs, &fs).ok();
        }
        Ok(())
    }

    pub fn begin(&mut self, gl: &glow::Context) {
        match self.aa {
            AaMode::None => {}
            AaMode::Supersampling => {
                self.set_buffer(gl, self.ssaa);
                self.clear_buffer(gl, Color4d::new(0.0, 0.0, 0.0, 1.0));
            }
            AaMode::Smaa => {
                self.set_buffer(gl, self.smaa_base);
                self.clear_buffer(gl, Color4d::new(0.0, 0.0, 0.0, 1.0));
            }
        }
    }

    pub fn set_buffer(&mut self, gl: &glow::Context, handle: u32) {
        self.cur = handle;
        unsafe {
            if handle == DIRECT_RENDERING {
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                gl.viewport(0, 0, self.screen_w, self.screen_h);
            } else {
                let b = &self.buffers[handle as usize - 1];
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(b.fbo));
                gl.viewport(0, 0, b.w, b.h);
            }
        }
    }

    pub fn clear_buffer(&self, gl: &glow::Context, color: Color4d) {
        let alpha = if self.cur == DIRECT_RENDERING { 1.0 } else { 0.0 };
        unsafe {
            gl.clear_color(color.r as f32, color.g as f32, color.b as f32, alpha as f32);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
        }
    }

    fn buffer_texture(&self, handle: u32) -> glow::Texture {
        self.buffers[handle as usize - 1].color
    }

    /// Single-arg `DrawBuffer` — route a GAL buffer to the AA target (or screen).
    pub fn draw_buffer(&mut self, gl: &glow::Context, source: u32) {
        let dest = match self.aa {
            AaMode::None => DIRECT_RENDERING,
            AaMode::Supersampling => self.ssaa,
            AaMode::Smaa => self.smaa_base,
        };
        self.blit(gl, source, dest);
    }

    /// Two-arg blit: fullscreen-quad present of `source` onto `dest` with the
    /// premultiplied-over blend.
    fn blit(&mut self, gl: &glow::Context, source: u32, dest: u32) {
        self.set_buffer(gl, dest);
        let tex = self.buffer_texture(source);
        unsafe {
            gl.disable(glow::DEPTH_TEST);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            self.blit.use_program(gl);
            if let Some(loc) = self.blit.uniform(gl, "u_tex") {
                gl.uniform_1_i32(Some(&loc), 0);
            }
            self.draw_quad(gl, &self.blit);
        }
    }

    /// `Present` — resolve the AA target to the screen.
    pub fn present(&mut self, gl: &glow::Context) {
        match self.aa {
            AaMode::None => {}
            AaMode::Supersampling => {
                let tex = self.buffer_texture(self.ssaa);
                self.set_buffer(gl, DIRECT_RENDERING);
                unsafe {
                    gl.disable(glow::BLEND);
                    gl.disable(glow::DEPTH_TEST);
                    gl.active_texture(glow::TEXTURE0);
                    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                    gl.color_mask(true, true, true, false);
                    self.blit.use_program(gl);
                    if let Some(loc) = self.blit.uniform(gl, "u_tex") {
                        gl.uniform_1_i32(Some(&loc), 0);
                    }
                    self.draw_quad(gl, &self.blit);
                    gl.color_mask(true, true, true, true);
                }
            }
            AaMode::Smaa => self.present_smaa(gl),
        }
    }

    fn present_smaa(&mut self, gl: &glow::Context) {
        // 3-pass SMAA. Browser-validated-only; if a pass failed to compile we
        // fall back to a straight blit of the base buffer.
        if self.smaa_pass.iter().any(|p| p.is_none()) {
            let src = self.smaa_base;
            self.blit(gl, src, DIRECT_RENDERING);
            return;
        }
        let metrics = (
            1.0 / self.screen_w as f32,
            1.0 / self.screen_h as f32,
            self.screen_w as f32,
            self.screen_h as f32,
        );
        let base = self.buffer_texture(self.smaa_base);
        let edges = self.buffer_texture(self.smaa_edges);
        let blend = self.buffer_texture(self.smaa_blend);
        let area = self.smaa_area.unwrap();
        let search = self.smaa_search.unwrap();

        unsafe {
            gl.disable(glow::BLEND);
            gl.disable(glow::DEPTH_TEST);

            // Pass 1: base -> edges
            self.set_buffer(gl, self.smaa_edges);
            self.clear_buffer(gl, Color4d::new(0.0, 0.0, 0.0, 0.0));
            let p1 = self.smaa_pass[0].as_ref().unwrap();
            p1.use_program(gl);
            set_metrics(gl, p1, metrics);
            bind_unit(gl, p1, "colorTex", 0, base);
            self.draw_quad(gl, p1);

            // Pass 2: edges + area + search -> blend
            self.set_buffer(gl, self.smaa_blend);
            self.clear_buffer(gl, Color4d::new(0.0, 0.0, 0.0, 0.0));
            let p2 = self.smaa_pass[1].as_ref().unwrap();
            p2.use_program(gl);
            set_metrics(gl, p2, metrics);
            bind_unit(gl, p2, "edgesTex", 0, edges);
            bind_unit(gl, p2, "areaTex", 1, area);
            bind_unit(gl, p2, "searchTex", 3, search);
            self.draw_quad(gl, p2);

            // Pass 3: base + blend -> screen (alpha masked off)
            self.set_buffer(gl, DIRECT_RENDERING);
            let p3 = self.smaa_pass[2].as_ref().unwrap();
            p3.use_program(gl);
            set_metrics(gl, p3, metrics);
            bind_unit(gl, p3, "colorTex", 0, base);
            bind_unit(gl, p3, "blendTex", 1, blend);
            gl.color_mask(true, true, true, false);
            self.draw_quad(gl, p3);
            gl.color_mask(true, true, true, true);
        }
    }

    /// `DrawBufferDifference` — write `|src - dst|` into `dst` (gerbview XOR).
    /// Snapshots `dst` into a scratch texture (can't sample+render the same
    /// attachment), then runs the xor shader.
    pub fn draw_buffer_difference(&mut self, gl: &glow::Context, src: u32, dst: u32) {
        let (w, h) = (self.buffers[dst as usize - 1].w, self.buffers[dst as usize - 1].h);
        let src_tex = self.buffer_texture(src);
        let dst_tex = self.buffer_texture(dst);
        unsafe {
            let scratch = match gl.create_texture() {
                Ok(t) => t,
                Err(_) => return,
            };
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(scratch));
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                w,
                h,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            // copy dst -> scratch
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.buffers[dst as usize - 1].fbo));
            gl.read_buffer(glow::COLOR_ATTACHMENT0);
            gl.copy_tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, 0, 0, w, h);

            // render |src - scratch| into dst
            self.set_buffer(gl, dst);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::BLEND);
            self.xor.use_program(gl);
            bind_unit(gl, &self.xor, "srcTex", 0, src_tex);
            bind_unit(gl, &self.xor, "dstTex", 1, scratch);
            let _ = dst_tex;
            self.draw_quad(gl, &self.xor);

            gl.delete_texture(scratch);
            gl.active_texture(glow::TEXTURE0);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
        }
    }

    fn draw_quad(&self, gl: &glow::Context, program: &Program) {
        unsafe {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.quad));
            let pos = program.attrib(gl, "a_position").unwrap_or(0);
            gl.enable_vertex_attrib_array(pos);
            gl.vertex_attrib_pointer_f32(pos, 2, glow::FLOAT, false, 16, 0);
            if let Some(tc) = program.attrib(gl, "a_texcoord") {
                gl.enable_vertex_attrib_array(tc);
                gl.vertex_attrib_pointer_f32(tc, 2, glow::FLOAT, false, 16, 8);
            }
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        }
    }

    pub fn resize(&mut self, gl: &glow::Context, w: i32, h: i32) -> Result<(), String> {
        self.delete_buffers(gl);
        self.buffers.clear();
        self.screen_w = w;
        self.screen_h = h;
        self.initialize(gl)
    }

    pub fn set_aa(&mut self, gl: &glow::Context, aa: AaMode) -> Result<(), String> {
        if aa == self.aa {
            return Ok(());
        }
        self.aa = aa;
        self.delete_buffers(gl);
        self.buffers.clear();
        self.initialize(gl)
    }

    fn delete_buffers(&self, gl: &glow::Context) {
        unsafe {
            for b in &self.buffers {
                gl.delete_framebuffer(b.fbo);
                gl.delete_texture(b.color);
                gl.delete_renderbuffer(b.depth);
            }
        }
    }

    pub fn screen_size(&self) -> (i32, i32) {
        (self.screen_w, self.screen_h)
    }
}

fn set_metrics(gl: &glow::Context, p: &Program, m: (f32, f32, f32, f32)) {
    if let Some(loc) = p.uniform(gl, "SMAA_RT_METRICS") {
        unsafe { gl.uniform_4_f32(Some(&loc), m.0, m.1, m.2, m.3) };
    }
}

fn bind_unit(gl: &glow::Context, p: &Program, name: &str, unit: u32, tex: glow::Texture) {
    unsafe {
        gl.active_texture(glow::TEXTURE0 + unit);
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        if let Some(loc) = p.uniform(gl, name) {
            gl.uniform_1_i32(Some(&loc), unit as i32);
        }
    }
}

fn make_quad(gl: &glow::Context) -> Result<glow::Buffer, String> {
    // interleaved [x, y, u, v] fullscreen triangle strip, V flipped so texture
    // row 0 (bottom of the y-flipped ortho render) maps to screen bottom.
    #[rustfmt::skip]
    let verts: [f32; 16] = [
        -1.0, -1.0, 0.0, 0.0,
         1.0, -1.0, 1.0, 0.0,
        -1.0,  1.0, 0.0, 1.0,
         1.0,  1.0, 1.0, 1.0,
    ];
    unsafe {
        let buf = gl.create_buffer()?;
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(buf));
        let quad_bytes: &[u8] = bytemuck::cast_slice(&verts[..]);
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, quad_bytes, glow::STATIC_DRAW);
        Ok(buf)
    }
}
