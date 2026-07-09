# kicad-gal-glow — embedder API contract (for `kicad-wasm` / `web/`)

Status: **STABLE for M3** (written first-hour; refined as the port lands). This is
the seam the `kicad-wasm` view module and the `web/app/` host code build against.
The concurrent kicad-wasm agent owns everything on the JS side; this crate owns the
Rust WebGL2 backend. Coordinate through this file + `harness/gui-parity/TREE-NOTES.md`.

`kicad-gal-glow` is Backend B from `docs/gui-plan.md §2`: a faithful port of KiCad's
`OPENGL_GAL` onto [`glow`](https://crates.io/crates/glow) in a **WebGL2 (GLSL ES 3.00)**
profile. It implements the backend-agnostic `kicad_gal::Gal` trait (identical to the
`RasterGal` CPU backend), so `kicad-view` / `kicad-pcb-painter` drive it unchanged.

---

## 1. Construction

```rust
use kicad_gal_glow::GlowGal;
use kicad_gal::{Gal, GalDisplayOptions};
use std::rc::Rc;

// The embedder creates the glow::Context from the canvas' WebGL2 context and
// hands it in (wrapped in Rc so the backend and embedder can share it).
let gl: Rc<glow::Context> = /* see §2 */;
let mut gal = GlowGal::new(gl, width_px, height_px, &GalDisplayOptions::default())?;
```

Signature:

```rust
impl GlowGal {
    pub fn new(
        gl: std::rc::Rc<glow::Context>,
        width: i32,
        height: i32,
        options: &kicad_gal::GalDisplayOptions,
    ) -> Result<GlowGal, kicad_gal::GalError>;
}
```

- `gl` — a **WebGL2** context. glow objects (framebuffers, textures, programs) are
  created eagerly in `new`; the context must be current and valid.
- `width`/`height` — the drawable size in **device pixels** (canvas backing store,
  i.e. `canvas.width`/`canvas.height`, already multiplied by devicePixelRatio if the
  embedder wants hi-DPI). `options.scale_factor` is the *additional* KiCad hi-DPI
  factor and is normally left at `1.0` when the embedder already sizes the canvas in
  device pixels.
- Returns `GalError::SurfaceCreation` if FBO/texture allocation fails,
  `GalError` variants for shader-compile failures (message names the failing stage).

`GlowGal` is **single-threaded** and **`!Send`/`!Sync`** (a `glow::Context` and the
WebGL2 context are main-thread objects). Create and drive it on the same thread that
owns the canvas (the main thread; `web/`'s engine stays in its worker, rendering runs
on the main thread against the mirrored item store — matches `docs/gui-plan.md §3`).

## 2. Getting a `glow::Context` on the JS side (kicad-wasm)

The kicad-wasm agent constructs the context from the canvas' WebGL2 rendering context:

```rust
// wasm32, inside kicad-wasm
let canvas: web_sys::HtmlCanvasElement = /* from DOM */;
let webgl2: web_sys::WebGl2RenderingContext = canvas
    .get_context("webgl2")?.unwrap()
    .dyn_into()?;
let gl = glow::Context::from_webgl2_context(webgl2);
let gal = kicad_gal_glow::GlowGal::new(std::rc::Rc::new(gl), w, h, &opts)?;
```

Recommended context attributes (pass to `get_context` via a `WebGlContextAttributes`):
`{ alpha: false, antialias: false, depth: true, stencil: true, preserveDrawingBuffer: true }`.
`antialias:false` because AA is done by this backend (SMAA/SSAA), matching KiCad.
`preserveDrawingBuffer:true` only if the harness reads the default framebuffer back
with `gl.readPixels` instead of the crate's `read_pixels` helper (see §5).

For **native** (glutin/OSMesa test path) the embedder uses
`glow::Context::from_loader_function(...)` instead. The crate does **not** create or
own any GL context — the embedder always provides it.

## 3. The `Gal` trait (drawing)

`GlowGal` implements `kicad_gal::Gal` in full. The frame protocol is exactly the
`RasterGal` one (so painter/view code is backend-agnostic):

```rust
gal.set_target(RenderTarget::Cached);      // or Noncached / Overlay / Temp
gal.begin_drawing();
//   ... painter issues draw_line / draw_circle / draw_polygon / draw_group / ...
gal.end_drawing();                          // composites all buffers, presents to screen
```

Cached-target draws should be wrapped in groups for the display-list fast path:

```rust
let g = gal.begin_group();                  // returns a group id (i32)
//   ... draws recorded into the cached VBO range ...
gal.end_group();
// later frames, without re-recording:
gal.draw_group(g);
gal.change_group_color(g, new_color);       // rewrites the range's color in place
gal.delete_group(g);
```

Group ids are stable until `delete_group`/`clear_cache`. `Overlay`/`Noncached`/`Temp`
targets are transient (rebuilt every frame); `Cached` persists across frames.

World↔screen transform is driven through the same `Gal` accessors as the raster
backend (`set_look_at_point`, `set_zoom_factor`, `set_screen_size`, `set_flip`,
`compute_world_screen_matrix`, `to_world`/`to_screen`). Zoom-to-fit math is identical
to `kicad-view`'s (both compute it from the board bbox + canvas size).

## 4. Resize

```rust
impl GlowGal {
    pub fn resize(&mut self, width: i32, height: i32);
}
```

Reallocates the compositor FBOs/renderbuffers to the new device-pixel size (and to
`2×` internally when supersampling AA is active). Call on canvas resize **before** the
next `begin_drawing`. Also updates `GalState::screen_size`. Cached groups survive a
resize (the vertex data is size-independent world coordinates).

## 5. Screenshot / read-pixels (testing)

```rust
impl GlowGal {
    /// RGBA8, tightly packed, `width*height*4` bytes, **top-row-first**
    /// (already flipped from GL's bottom-first order to image order).
    pub fn read_pixels(&self) -> Vec<u8>;
    pub fn screen_size(&self) -> (i32, i32);
}
```

`read_pixels` reads the presented default framebuffer (the on-screen result). Call it
**after** `end_drawing`. The Playwright/SwiftShader harness can alternatively read the
canvas directly with `gl.readPixels`; `read_pixels` exists so the native OSMesa smoke
test and any Rust-side golden comparison have a backend-owned path. Byte order matches
`RasterGal::screen_pixmap` (RGBA, row-major, top-left origin) so the two backends'
outputs are directly comparable pixel-for-pixel by the T3 tier.

## 6. Display options / AA

```rust
gal.update_display_options(&new_options);   // Gal trait method; returns true if refresh needed
```

`GalDisplayOptions::antialiasing_mode` selects the present path, mirroring the C++
compositor:
- `GalAntialiasingMode::None` → direct blit, no AA.
- `GalAntialiasingMode::Fast` → **SMAA** 3-pass (edges/blend/neighborhood).
- `GalAntialiasingMode::HighQuality` → **2× supersampling** internal buffer + linear
  downsample (matches KiCad's `AA_HIGHQUALITY` = SUPERSAMPLING, and the
  `u_antialiasingOffset` half-pixel jitter).

Changing the AA mode recreates the compositor buffers (as the C++ `clean()` does).

## 7. What the crate does NOT own / touch

- Does not create the WebGL2 context, the canvas, or any DOM. Embedder provides `gl`.
- Does not depend on `kicad-wasm`, `kicad-pcb-painter`, `kicad-view`, or `web/`.
- Does not spawn threads; no `wasm-bindgen` in its public surface (pure `glow` + the
  `Gal` trait). kicad-wasm wraps it with the JS bindings.

## 8. Cargo

```toml
[dependencies]
kicad-gal-glow = { path = "../kicad-gal-glow" }
```

Builds for `wasm32-unknown-unknown` (WebGL2 via `js-sys`/`web-sys`, pulled by glow's
default features) and for native (glow over a caller-provided GL loader — no system GL
link required). No default features to toggle.

## 9. Open coordination items (answer in TREE-NOTES.md)

- Canvas sizing/DPR ownership: the embedder sizes the canvas backing store; this crate
  treats `width`/`height` as device pixels. Confirm the kicad-wasm side keeps
  `options.scale_factor == 1.0` and does DPR itself, OR sets `scale_factor = dpr` and
  sizes the canvas in CSS pixels — pick one; the uniforms are computed either way but
  the two must agree. (Default assumption here: **embedder sizes in device px,
  scale_factor = 1.0**.)
- Whether the harness reads pixels via `GlowGal::read_pixels` (backend-owned, flipped)
  or JS `gl.readPixels` (needs `preserveDrawingBuffer:true`). Either works.
