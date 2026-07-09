//! `kicad-gal-glow` — the WebGL2/OpenGL GAL backend (Backend B of
//! `docs/gui-plan.md §2`): a faithful port of KiCad's `OPENGL_GAL`
//! (`common/gal/opengl/*`) onto [`glow`](https://crates.io/crates/glow),
//! implementing the backend-agnostic [`kicad_gal::Gal`] trait in a **WebGL2 /
//! GLSL ES 3.00** profile.
//!
//! Compiles for `wasm32-unknown-unknown` (WebGL2 via a `glow::Context` the
//! embedder builds from a canvas' `WebGl2RenderingContext`) and for native
//! (glow over a caller-provided GL loader — no system GL link required). This
//! crate never creates a GL context; see `API.md` for the embedder contract.
//!
//! # Module map (C++ ↔ Rust)
//!
//! | Rust module        | C++ source |
//! |--------------------|------------|
//! | [`vertex`]         | `include/gal/opengl/vertex_common.h` (the `VERTEX` layout) |
//! | [`container`]      | `cached_container*.cpp`, `noncached_container.cpp` |
//! | [`vertex_manager`] | `vertex_manager.{h,cpp}` |
//! | [`gpu`]            | `gpu_manager.cpp`, `shader.cpp` |
//! | [`compositor`]     | `opengl_compositor.cpp` |
//! | [`antialiasing`]   | `antialiasing.{h,cpp}` (params) |
//! | [`shaders`]        | `common/gal/shaders/*.glsl` → GLSL ES 3.00 |
//! | [`font`]           | `gl_resources.{h,cpp}`, `bitmap_font_desc.c` (MSDF) |
//! | [`recorder`]       | `opengl_gal.cpp` primitive decomposition |
//! | [`glow_gal`]       | `opengl_gal.cpp` frame lifecycle + the `Gal` impl |
//! | [`math`]           | the fixed-function matrix stack replacement |

pub mod antialiasing;
pub mod assets;
pub mod compositor;
pub mod container;
pub mod font;
pub mod glow_gal;
pub mod gpu;
pub mod math;
pub mod recorder;
pub mod shaders;
pub mod vertex;
pub mod vertex_manager;

pub use antialiasing::AaMode;
pub use glow_gal::GlowGal;

// Re-export the shared GAL types so embedders don't need to spell out kicad-gal.
pub use kicad_gal::{Gal, GalDisplayOptions, GalError, RenderTarget};

/// Errors from [`GlowGal::new`] (GL object / shader creation). The `Gal` trait
/// methods themselves are infallible here (drawing records into CPU buffers).
#[derive(Debug, thiserror::Error)]
pub enum GlowError {
    /// A GL object (buffer/texture/FBO/VAO/program) could not be created.
    #[error("GL object creation failed: {0}")]
    GlCreate(String),
    /// A shader failed to compile or a program failed to link (message = GL log).
    #[error("shader compile/link failed: {0}")]
    Shader(String),
    /// Propagated `kicad_gal::GalError`.
    #[error(transparent)]
    Gal(#[from] kicad_gal::GalError),
}
