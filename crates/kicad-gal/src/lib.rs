//! Port of KiCad's Graphics Abstraction Layer (`KIGFX::GAL`).
//!
//! C++ sources of truth (KiCad master at `/root/workspace/kicad`):
//!
//! | Rust module            | C++ source                                                  |
//! |-------------------------|-------------------------------------------------------------|
//! | [`matrix3x3`]           | `libs/kimath/include/math/matrix3x3.h`                      |
//! | [`definitions`]         | `include/gal/definitions.h`                                 |
//! | [`gal_display_options`] | `include/gal/gal_display_options.h`, `common/gal/gal_display_options.cpp` |
//! | [`state`], [`gal`]      | `include/gal/graphics_abstraction_layer.h`, `common/gal/graphics_abstraction_layer.cpp` |
//! | [`grid`]                | `common/gal/cairo/cairo_gal.cpp` (`CAIRO_GAL_BASE::DrawGrid`) |
//! | [`cursor`]              | `common/gal/cairo/cairo_gal.cpp` (`CAIRO_GAL_BASE::blitCursor`) |
//! | [`raster`]              | `common/gal/cairo/cairo_gal.cpp`, `include/gal/cairo/cairo_gal.h` |
//! | [`raster::compositor`]  | `common/gal/cairo/cairo_compositor.cpp`                     |
//! | [`raster::cairo_arc`]   | cairo's `src/cairo-arc.c` (the arc flattening the Cairo GAL inherits) |
//!
//! The only backend implemented in M1 is the CPU rasterizer
//! ([`raster::RasterGal`], on `tiny-skia`), whose semantics mirror
//! `CAIRO_GAL`/`CAIRO_GAL_BASE` primitive-by-primitive: it is the golden
//! backend for the T1 parity tier (AA off, compared against real KiCad
//! Cairo-GAL canvas screenshots).
//!
//! Design note for the future WebGL2 backend (`kicad-gal-glow`, M3): the
//! [`gal::Gal`] trait is free of `tiny-skia` types — all drawing arguments are
//! `kicad-math` / `kicad-font` / `kicad-settings` types. Groups map naturally
//! to VBO ranges in a cached vertex container (record on `begin_group`..
//! `end_group`, replay = draw the range; `change_group_color` rewrites the
//! color attribute of the range), and render targets map to FBOs
//! (main/overlay/temp color attachments composited in `end_drawing`, exactly
//! like `opengl_compositor.cpp`).

#![forbid(unsafe_code)]

pub mod cursor;
pub mod definitions;
pub mod gal;
pub mod gal_display_options;
pub mod grid;
pub mod matrix3x3;
pub mod raster;
pub mod state;

pub use definitions::{
    GRID_DEPTH, MAX_DEPTH, MAX_LAYERS_FOR_VIEW, MIN_DEPTH, RenderTarget, TARGETS_NUMBER,
};
pub use gal::{Gal, GalError};
pub use gal_display_options::{
    CrossHairMode, GalAntialiasingMode, GalDisplayOptions, GridSnapping, GridStyle,
};
pub use matrix3x3::Matrix3x3D;
pub use raster::{PixelConventions, RasterGal};
pub use state::GalState;

// Re-export the shared value types so backend users don't need to spell out
// the source crates for common GAL argument types.
pub use kicad_font::{Glyph, TextAttributes};
pub use kicad_settings::color4d::Color4d;
