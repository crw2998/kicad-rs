//! GL glue — shader-program compilation and the GPU draw submission
//! (`GPU_MANAGER` + `SHADER`). WebGL2 / GLSL ES 3.00 via `glow`.
//!
//! **Browser-validated-only**: this module issues real GL calls and cannot run
//! on this headless box (no GL context). It is written to compile for both
//! `wasm32` (WebGL2) and native (glow over a caller-provided loader).
//!
//! WebGL2 adaptations vs the desktop C++ (documented in COVERAGE.md):
//! - no `glMapBuffer` → vertices live in the container's CPU mirror and are
//!   uploaded with `buffer_data` (the RAM-container path).
//! - no client-side vertex/index arrays → everything goes through GL buffers +
//!   a bound VAO; indices for the batched-small-range draw are uploaded to an
//!   element buffer.
//! - fixed-function `glVertexPointer/glColorPointer` → generic attribute
//!   pointers (`a_position` / `a_color` / `a_shaderParams`) at the exact same
//!   offsets (0 / 12 / 16) and stride (32).

use glow::HasContext;

use crate::shaders;
use crate::vertex::{
    self, COLOR_OFFSET, COLOR_STRIDE, COORD_OFFSET, COORD_STRIDE, SHADER_OFFSET, SHADER_STRIDE,
    VERTEX_SIZE,
};
use crate::vertex_manager::VertexManager;

/// A compiled+linked GLSL ES 3.00 program.
pub struct Program {
    pub program: glow::Program,
}

fn compile(gl: &glow::Context, ty: u32, src: &str) -> Result<glow::Shader, String> {
    unsafe {
        let sh = gl.create_shader(ty)?;
        gl.shader_source(sh, src);
        gl.compile_shader(sh);
        if !gl.get_shader_compile_status(sh) {
            let log = gl.get_shader_info_log(sh);
            gl.delete_shader(sh);
            return Err(log);
        }
        Ok(sh)
    }
}

impl Program {
    pub fn new(gl: &glow::Context, vs: &str, fs: &str) -> Result<Program, String> {
        unsafe {
            let program = gl.create_program()?;
            let v = compile(gl, glow::VERTEX_SHADER, vs)?;
            let f = compile(gl, glow::FRAGMENT_SHADER, fs)?;
            gl.attach_shader(program, v);
            gl.attach_shader(program, f);
            gl.link_program(program);
            let ok = gl.get_program_link_status(program);
            gl.delete_shader(v);
            gl.delete_shader(f);
            if !ok {
                let log = gl.get_program_info_log(program);
                gl.delete_program(program);
                return Err(log);
            }
            Ok(Program { program })
        }
    }

    pub fn uniform(&self, gl: &glow::Context, name: &str) -> Option<glow::UniformLocation> {
        unsafe { gl.get_uniform_location(self.program, name) }
    }
    pub fn attrib(&self, gl: &glow::Context, name: &str) -> Option<u32> {
        unsafe { gl.get_attrib_location(self.program, name) }
    }
    pub fn use_program(&self, gl: &glow::Context) {
        unsafe { gl.use_program(Some(self.program)) };
    }
}

/// The generic-attribute locations of the main `kicad` program.
#[derive(Clone, Copy)]
pub struct AttribLocations {
    pub position: u32,
    pub color: u32,
    pub shader_params: u32,
}

impl AttribLocations {
    pub fn query(gl: &glow::Context, p: &Program) -> AttribLocations {
        AttribLocations {
            position: p.attrib(gl, shaders::ATTR_POSITION).unwrap_or(0),
            color: p.attrib(gl, shaders::ATTR_COLOR).unwrap_or(1),
            shader_params: p.attrib(gl, shaders::ATTR_SHADER_PARAMS).unwrap_or(2),
        }
    }
}

/// Configure the interleaved attribute pointers into the currently-bound
/// `ARRAY_BUFFER`, matching `GPU_MANAGER::EndDrawing`'s pointer setup.
///
/// # Safety
/// The correct `ARRAY_BUFFER` and a VAO must be bound.
pub unsafe fn set_attrib_pointers(gl: &glow::Context, a: &AttribLocations) {
    unsafe {
        gl.enable_vertex_attrib_array(a.position);
        gl.vertex_attrib_pointer_f32(
            a.position,
            COORD_STRIDE,
            glow::FLOAT,
            false,
            VERTEX_SIZE as i32,
            COORD_OFFSET as i32,
        );
        gl.enable_vertex_attrib_array(a.color);
        // color = 4 unsigned bytes, normalized to 0..1 (fixed-function
        // glColorPointer normalized the GLubyte color).
        gl.vertex_attrib_pointer_f32(
            a.color,
            COLOR_STRIDE,
            glow::UNSIGNED_BYTE,
            true,
            VERTEX_SIZE as i32,
            COLOR_OFFSET as i32,
        );
        gl.enable_vertex_attrib_array(a.shader_params);
        gl.vertex_attrib_pointer_f32(
            a.shader_params,
            SHADER_STRIDE,
            glow::FLOAT,
            false,
            VERTEX_SIZE as i32,
            SHADER_OFFSET as i32,
        );
    }
}

/// Per-manager GPU buffers + the draw submission (`GPU_MANAGER`).
pub struct GpuManager {
    vbo: glow::Buffer,
    ibo: glow::Buffer,
    /// last uploaded vertex count (to know if we can `buffer_sub_data`).
    uploaded_bytes: usize,
    index_scratch: Vec<u32>,
}

/// Threshold above which an item is drawn with its own `drawArrays` instead of
/// being batched into the index buffer (`GPU_CACHED_MANAGER`, 1000 verts).
const HUGE_ITEM_THRESHOLD: u32 = 1000;

impl GpuManager {
    pub fn new(gl: &glow::Context) -> Result<GpuManager, String> {
        unsafe {
            let vbo = gl.create_buffer()?;
            let ibo = gl.create_buffer()?;
            Ok(GpuManager {
                vbo,
                ibo,
                uploaded_bytes: 0,
                index_scratch: Vec::new(),
            })
        }
    }

    /// Upload a manager's CPU vertex mirror to the VBO (RAM-container `Unmap`).
    fn upload(&mut self, gl: &glow::Context, verts: &[vertex::Vertex]) {
        let bytes = vertex::vertices_as_bytes(verts);
        unsafe {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            if bytes.len() == self.uploaded_bytes && !bytes.is_empty() {
                gl.buffer_sub_data_u8_slice(glow::ARRAY_BUFFER, 0, bytes);
            } else {
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STREAM_DRAW);
                self.uploaded_bytes = bytes.len();
            }
        }
    }

    /// Draw a whole non-cached manager in one `glDrawArrays(GL_TRIANGLES, ...)`.
    pub fn draw_all(
        &mut self,
        gl: &glow::Context,
        manager: &VertexManager,
        attribs: &AttribLocations,
        depth_test: bool,
    ) {
        let verts = manager.upload_slice();
        if verts.is_empty() {
            return;
        }
        self.upload(gl, verts);
        unsafe {
            if depth_test {
                gl.enable(glow::DEPTH_TEST);
            } else {
                gl.disable(glow::DEPTH_TEST);
            }
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            set_attrib_pointers(gl, attribs);
            gl.draw_arrays(glow::TRIANGLES, 0, verts.len() as i32);
        }
    }

    /// Draw the cached manager: batch small item ranges through an index buffer
    /// (`glDrawElements`), draw huge items directly (`glDrawArrays`) — a faithful
    /// port of `GPU_CACHED_MANAGER::EndDrawing`'s VRANGE logic (WebGL2 requires
    /// the indices in an element buffer rather than a client pointer).
    pub fn draw_cached(
        &mut self,
        gl: &glow::Context,
        manager: &VertexManager,
        draw_order: &[u32], // item ids to draw, in order
        attribs: &AttribLocations,
        depth_test: bool,
    ) {
        let verts = manager.upload_slice();
        if verts.is_empty() {
            return;
        }
        self.upload(gl, verts);
        let container = match manager.cached_container() {
            Some(c) => c,
            None => return,
        };

        unsafe {
            if depth_test {
                gl.enable(glow::DEPTH_TEST);
            } else {
                gl.disable(glow::DEPTH_TEST);
            }
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            set_attrib_pointers(gl, attribs);

            self.index_scratch.clear();
            for &id in draw_order {
                let range = match container.item_range(id) {
                    Some(r) if r.size > 0 => r,
                    _ => continue,
                };
                if range.size <= HUGE_ITEM_THRESHOLD {
                    for i in range.offset..range.offset + range.size {
                        self.index_scratch.push(i);
                    }
                } else {
                    // flush pending batch, then draw this huge item directly
                    self.flush_indices(gl);
                    gl.draw_arrays(glow::TRIANGLES, range.offset as i32, range.size as i32);
                }
            }
            self.flush_indices(gl);
        }
    }

    unsafe fn flush_indices(&mut self, gl: &glow::Context) {
        if self.index_scratch.is_empty() {
            return;
        }
        let bytes: &[u8] = bytemuck::cast_slice(self.index_scratch.as_slice());
        unsafe {
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(self.ibo));
            gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, bytes, glow::STREAM_DRAW);
            gl.draw_elements(
                glow::TRIANGLES,
                self.index_scratch.len() as i32,
                glow::UNSIGNED_INT,
                0,
            );
        }
        self.index_scratch.clear();
    }

    pub fn delete(&self, gl: &glow::Context) {
        unsafe {
            gl.delete_buffer(self.vbo);
            gl.delete_buffer(self.ibo);
        }
    }
}

#[cfg(test)]
mod tests {
    // The huge-item threshold constant must match the C++ (1000).
    #[test]
    fn huge_threshold() {
        assert_eq!(super::HUGE_ITEM_THRESHOLD, 1000);
    }
}
