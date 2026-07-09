//! The GPU vertex layout — a byte-exact port of `KIGFX::VERTEX`
//! (`include/gal/opengl/vertex_common.h`).
//!
//! Layout (32 bytes, no padding):
//! `[x@0 y@4 z@8]` floats, `[r@12 g@13 b@14 a@15]` unsigned bytes,
//! `[s0@16 s1@20 s2@24 s3@28]` floats (shader mode + 3 params).

use bytemuck::{Pod, Zeroable};

/// `enum SHADER_MODE` (`vertex_common.h:45`) — the per-vertex shader selector,
/// kept consistent with the GLSL sources. Values match the C++ exactly.
pub mod shader_mode {
    pub const NONE: f32 = 0.0;
    pub const FILLED_CIRCLE: f32 = 2.0;
    pub const STROKED_CIRCLE: f32 = 3.0;
    pub const FONT: f32 = 4.0;
    pub const LINE_A: f32 = 5.0;
    pub const LINE_B: f32 = 6.0;
    pub const LINE_C: f32 = 7.0;
    pub const LINE_D: f32 = 8.0;
    pub const LINE_E: f32 = 9.0;
    pub const LINE_F: f32 = 10.0;
    pub const HOLE_WALL: f32 = 11.0;
}

/// `struct VERTEX { GLfloat x,y,z; GLubyte r,g,b,a; GLfloat shader[4]; }`.
///
/// `#[repr(C)]` + no padding reproduces the C++ struct byte-for-byte so the
/// interleaved attribute pointers (offsets 0/12/16, stride 32) match.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct Vertex {
    /// Coordinates (world → transformed by the vertex-manager matrix at insert).
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// Color, unsigned bytes 0..255 (fed as a normalized `vec4` attribute).
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
    /// Shader mode + up to 3 params (`a_shaderParams`).
    pub shader: [f32; 4],
}

impl Default for Vertex {
    fn default() -> Self {
        Vertex::zeroed()
    }
}

/// `VERTEX_SIZE` — `sizeof(VERTEX)` = 32 bytes.
pub const VERTEX_SIZE: usize = core::mem::size_of::<Vertex>();
/// `VERTEX_STRIDE` — 8 floats.
pub const VERTEX_STRIDE: usize = VERTEX_SIZE / core::mem::size_of::<f32>();

/// `COORD_OFFSET` — 0.
pub const COORD_OFFSET: usize = 0;
/// `COORD_STRIDE` — 3 floats (x,y,z).
pub const COORD_STRIDE: i32 = 3;

/// `COLOR_OFFSET` — 12.
pub const COLOR_OFFSET: usize = 12;
/// `COLOR_STRIDE` — 4 unsigned bytes.
pub const COLOR_STRIDE: i32 = 4;

/// `SHADER_OFFSET` — 16.
pub const SHADER_OFFSET: usize = 16;
/// `SHADER_STRIDE` — 4 floats.
pub const SHADER_STRIDE: i32 = 4;

/// `INDEX_SIZE` — `sizeof(GLuint)` = 4.
pub const INDEX_SIZE: usize = core::mem::size_of::<u32>();

impl Vertex {
    /// Set the color from a `Color4d` (0..1 floats) exactly as
    /// `VERTEX_MANAGER::Color`: `component * 255.0`, truncated to a byte
    /// (Rust `as u8` saturates out-of-range, matching a clamp+truncate).
    #[inline]
    pub fn set_color(&mut self, color: kicad_settings::color4d::Color4d) {
        self.r = (color.r * 255.0) as u8;
        self.g = (color.g * 255.0) as u8;
        self.b = (color.b * 255.0) as u8;
        self.a = (color.a * 255.0) as u8;
    }
}

/// Reinterpret a slice of vertices as raw bytes for buffer upload.
#[inline]
pub fn vertices_as_bytes(v: &[Vertex]) -> &[u8] {
    bytemuck::cast_slice(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_matches_cpp() {
        // vertex_common.h byte offsets/sizes.
        assert_eq!(VERTEX_SIZE, 32, "sizeof(VERTEX)");
        assert_eq!(VERTEX_STRIDE, 8);
        assert_eq!(COORD_OFFSET, 0);
        assert_eq!(COORD_STRIDE, 3);
        assert_eq!(COLOR_OFFSET, 12);
        assert_eq!(COLOR_STRIDE, 4);
        assert_eq!(SHADER_OFFSET, 16);
        assert_eq!(SHADER_STRIDE, 4);
        assert_eq!(INDEX_SIZE, 4);
    }

    #[test]
    fn field_offsets_exact() {
        let v = Vertex::default();
        let base = &v as *const _ as usize;
        assert_eq!(&v.x as *const _ as usize - base, 0);
        assert_eq!(&v.y as *const _ as usize - base, 4);
        assert_eq!(&v.z as *const _ as usize - base, 8);
        assert_eq!(&v.r as *const _ as usize - base, 12);
        assert_eq!(&v.g as *const _ as usize - base, 13);
        assert_eq!(&v.b as *const _ as usize - base, 14);
        assert_eq!(&v.a as *const _ as usize - base, 15);
        assert_eq!(&v.shader as *const _ as usize - base, 16);
    }

    #[test]
    fn color_conversion() {
        let mut v = Vertex::default();
        v.set_color(kicad_settings::color4d::Color4d::new(1.0, 0.5, 0.0, 1.0));
        assert_eq!(v.r, 255);
        assert_eq!(v.g, 127); // 0.5*255 = 127.5 truncates to 127
        assert_eq!(v.b, 0);
        assert_eq!(v.a, 255);
    }

    #[test]
    fn bytes_roundtrip() {
        let verts = vec![
            Vertex { x: 1.0, y: 2.0, z: 3.0, r: 10, g: 20, b: 30, a: 40, shader: [5.0, 0.0, 1.0, 2.0] },
            Vertex::default(),
        ];
        let bytes = vertices_as_bytes(&verts);
        assert_eq!(bytes.len(), 2 * VERTEX_SIZE);
        // first 4 bytes = x = 1.0f32 little-endian
        assert_eq!(&bytes[0..4], &1.0f32.to_le_bytes());
        // color bytes at offset 12
        assert_eq!(&bytes[12..16], &[10, 20, 30, 40]);
    }
}
