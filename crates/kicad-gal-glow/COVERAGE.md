# kicad-gal-glow coverage

Port of KiCad's **`OPENGL_GAL`** (`common/gal/opengl/*`, `common/gal/shaders/*`)
onto [`glow`](https://crates.io/crates/glow) in a **WebGL2 / GLSL ES 3.00**
profile, implementing the backend-agnostic `kicad_gal::Gal` trait (identical
seam to the `RasterGal` CPU backend). C++ = KiCad master at
`/root/workspace/kicad` (9.0.2 divergences via `git show v9.0.2:<path>`).

The CPU half (vertex layout, containers, transform stack, primitive
decomposition, glyph metrics, matrix/uniform math, shader-source assembly,
asset parsing) is unit-tested here. The GL half (buffer upload + draw calls,
FBO compositor, AA present, on-GPU shader compilation) **cannot run on this
headless box** and is **browser-validated-only** (the Playwright/SwiftShader
harness owned by the kicad-wasm agent). Every GL-touching module says so.

## C++ ↔ Rust module map

| C++ source | Rust module | Status |
|---|---|---|
| `include/gal/opengl/vertex_common.h` (`VERTEX`, offsets) | `src/vertex.rs` | ported, byte-exact (tests) |
| `vertex_manager.{h,cpp}` (`VERTEX_MANAGER`, transform stack) | `src/vertex_manager.rs` | ported (glm mat4, `m_noTransform` gate) |
| `cached_container*.cpp` + `noncached_container.cpp` | `src/container.rs` | ported (best-fit suballocator + bump arena) |
| `gpu_manager.cpp` + `shader.cpp` | `src/gpu.rs` | ported (VRANGE batching, attrib pointers, program compile) — GL |
| `opengl_compositor.cpp` | `src/compositor.rs` | ported (FBO buffers, present, diff) — GL |
| `antialiasing.{h,cpp}` | `src/antialiasing.rs` (params) + `src/compositor.rs` (GL) | ported: NONE/SSAA full, SMAA best-effort |
| `common/gal/shaders/*.glsl` | `src/shaders.rs` (+ `shaders/smaa_base.glsl`) | translated GLSL 1.20 → ES 3.00 |
| `gl_resources.{h,cpp}`, `bitmap_font_desc.c` | `src/font.rs` | ported (MSDF glyph lookup + metrics) |
| `opengl_gal.cpp` primitive decomposition | `src/recorder.rs` | ported (lines/circles/arcs/polys/text/groups) |
| `opengl_gal.cpp` frame lifecycle + `Gal` impl | `src/glow_gal.rs` | ported (Begin/EndDrawing, targets, uniforms) — GL |
| fixed-function matrix stack (`glLoadMatrixd`/`glOrtho`) | `src/math.rs` | replacement (Mat4 = ortho·modelview) |
| `SmaaAreaTex.h`/`SmaaSearchTex.h`/`bitmap_font_img.c` | `assets/*.bin` + `src/assets.rs` | codegen’d binaries |

## Vertex pipeline (ported, tested)

- `VERTEX` = `{f32 x,y,z; u8 r,g,b,a; f32 shader[4]}`, **32 bytes**, offsets
  0/12/16, `#[repr(C)]` + `Pod` → byte-exact upload. Colors stored `c*255`.
- Transform stack is a column-major `Mat4` matching `glm::mat4` post-multiply
  semantics, with the **`m_noTransform` gate** reproduced faithfully:
  `translate/rotate/scale` only take effect between `push_matrix`/`pop_matrix`.
- `CachedContainer`: a best-fit suballocator over one growable `Vec<Vertex>`;
  each group is a `[offset,size)` `VERTEX_ITEM`; grow doubles/`next_pow2` and
  relocates; `change_color`/`change_depth` rewrite stored vertices in place;
  `max_index` = upload length. `NoncachedContainer`: per-frame bump arena.
- `GpuManager` (GL): the VRANGE logic (batch items ≤1000 verts via an element
  buffer + `drawElements`, huge items via `drawArrays`), attrib pointers at the
  exact C++ offsets/stride.

## GLSL translation decisions (`src/shaders.rs`)

Applied to `kicad_vert`/`kicad_frag`/`xor_diff` and the blit/SMAA passes:

- `#version 120` → `#version 300 es` + `precision highp float; precision highp int;`
- `attribute` → `in`; `varying` → `out` (VS) / `in` (FS).
- fixed-function `gl_ModelViewProjectionMatrix` → uniform **`u_mvpMatrix`**
  (computed CPU-side as `ortho · modelview`, `modelview` embedding the world→
  screen `MATRIX3x3D` exactly as `glLoadMatrixd`, `ortho` = `glOrtho(0,W,H,0,
  -depth.x,-depth.y)`).
- `gl_Vertex` → attribute `a_position`; `gl_Color` → attribute `a_color`
  (normalized u8), carried to the FS in varying `v_color`.
- `gl_TexCoord[0].st` → varying `v_texCoord`; `gl_MultiTexCoord0` → `a_texcoord`.
- `gl_FragColor` → `out vec4 fragColor`; `texture2D(` → `texture(`;
  `ftransform()` → `u_mvpMatrix * a_position` (main) / `a_position` (fullscreen).
- The shader-mode switch (`FILLED_CIRCLE=2 … HOLE_WALL=11`), pixel-grid snapping
  (`roundr`/`roundv`), analytic-AA distance fns, MSDF `median`+`smoothstep`, and
  the five uniforms (`u_worldPixelSize/u_screenPixelSize/u_pixelSizeMultiplier/
  u_minLinePixelWidth/u_antialiasingOffset`) are preserved unchanged.

### ES 3.00 deviations

- `u_fontTextureWidth` (an `int`) is explicitly `float(...)`-cast in the MSDF
  derivative (ES 3.00 forbids the implicit `float*int` GLSL 1.20 allowed).
- SMAA base uses `texture2D` behind its own sampling macros; the ES-3.00
  preamble injects `#define texture2D texture` + `#define SMAA_GLSL_3` so the
  verbatim base compiles. The tiny SMAA pass wrappers are translated inline.
- Unused GLSL-120 locals/params (`color`, `endV`, `dir`) kept for fidelity
  (WebGL compilers do not error on them).

## Compositor / AA (GL, browser-validated-only)

- **WebGL2 buffer model deviation**: desktop GL uses ONE FBO with N color
  attachments + `glDrawBuffer`. WebGL2's `drawBuffers` indexing is awkward, so
  this port uses **one FBO per compositor buffer** (RGBA8 `COLOR_ATTACHMENT0` +
  own `DEPTH24_STENCIL8` renderbuffer). Equivalent: the C++ shares one depth
  buffer but re-clears it per `ClearTarget`, so per-FBO depth yields identical
  results. `CACHED` + `NONCACHED` still share the **main** buffer; `OVERLAY`,
  `TEMP` are separate (matches the C++ target→buffer mapping).
- Present blends match the C++: scene draw `SRC_ALPHA,ONE_MINUS_SRC_ALPHA`;
  buffer blit `ONE,ONE_MINUS_SRC_ALPHA` (premultiplied over); offscreen clears
  to alpha 0, screen to alpha 1.
- AA: **NONE** (direct blit) and **SUPERSAMPLING** (2× internal buffer, linear
  downsample, `u_antialiasingOffset=(0.5,-0.5)·screenPx`) are full ports.
  **SMAA** is a faithful-structure best-effort: 3 buffers + area/search
  textures (`RG8`/`R8`) + the 3-pass `Present` with the ES-3.00-assembled
  shaders; needs in-browser validation (see below).
- **DIFF (gerbview XOR)**: `Start/EndDiffLayer` → temp buffer + the `|src-dst|`
  fragment shader via `copyTexSubImage2D` snapshot (no `glBlendEquation` — the
  C++ OpenGL path has none; negatives are a no-op there too).

## Primitive decomposition (`src/recorder.rs`, ported + tested)

`drawLineQuad` (6 verts, LINE_A..F, `vs` = transformed direction), `drawSegment`
(filled quad / hollow = 2 edges + 2 stroked semicircle caps), `DrawCircle`
(3-vert bounding triangle, FILLED/STROKED_CIRCLE), `DrawHoleWall`, `DrawArc`
(fan fill / line-quad stroke, `calcAngleStep = min(1e6/r, 2π/64)`),
`DrawArcSegment` (`GetArcToSegmentCount`, even round-up), ellipse/ellipse-arc,
`DrawPolygon` (cached triangulation from kicad-math + fan fallback),
polyline(s), `DrawRectangle`, `DrawCurve` (fixed cubic subdivision),
`DrawGlyph` (stroke→polylines, outline→triangulation), and **BitmapText**
(MSDF `drawBitmapChar`: 6 textured verts/glyph, `SHADER_FONT` texcoords, glyph
metrics + advance from `bitmap_font_desc.c`). Groups map to cached-container
items; `DrawGroup` records draw order for `EndDrawing`.

## Asset provenance (`scripts/gen-glow-assets.py`)

Generated from KiCad master; **not** run at build time (checked-in `.bin` +
`include_bytes!`). Regenerate: `python3 scripts/gen-glow-assets.py`.

| asset | bytes | dims/format | sha256 (first 16) |
|---|---|---|---|
| `font_atlas.bin` | 3,145,728 | 1024×1024 RGB8 MSDF | `d5dacfe1271181e4` |
| `font_glyphs.bin` | 44,916 | 89 spans, 1217 glyphs | `52e407816424c679` |
| `smaa_area.bin` | 179,200 | 160×560 RG8 | `35065cef2a02cabc` |
| `smaa_search.bin` | 1,024 | 64×16 R8 | `3694eae5e9d44b8e` |

## Stubbed / approximated (documented)

- **BitmapText overbars / superscripts** (`~{}`, `^{`, `_{`, `\n`): the C++
  falls back to the stroke font; the plain-text MSDF subset is implemented,
  markup is not (netname labels are plain).
- **Grid**: the OpenGL `DrawGrid` stencil-based DOTS path is not reproduced;
  the shared Cairo-style `grid::draw_grid` hooks are used (approximate; crosses
  = 2 short lines, points = small filled rects). Browser-validated-only.
- **Cursor blit** (`blitCursor`): not drawn (the crosshair is immediate-mode in
  C++; `draw_cursor` stores the position as the base trait does).
- **`DrawCurve`** uses fixed 32-segment cubic subdivision (KiCad’s `BEZIER_POLY`
  adaptive flattener isn’t exposed by kicad-math); visually equivalent at
  screen scale, documented deviation.
- **`RAM`-vs-GPU container split**: WebGL2 has no `glMapBuffer`; both containers
  use the RAM path (CPU mirror + `bufferData`). The GPU-mapped path is N/A.

## Browser-validation results (M3, SwiftShader/ANGLE ES 3.00)

Driven in headless Chromium via `kicad-wasm`'s worker-owned OffscreenCanvas →
WebGL2 → `GlowGal` (see `harness/gui-parity/browser/webgl-keystone.mjs`).

1. **On-GPU compile/link** — VALIDATED, one bug found+fixed: the main VS had
   `vec4(0, 2 * pixelR, 0, 0)` (`2 * pixelR` = `int * float`), which ES 3.00
   rejects (no implicit conversion). Now `2.0 * pixelR` (regression-tested in
   `shaders.rs`). blit/xor compile clean. SMAA compiles only under AA=Fast.
2. **Main-pipeline pixel output** — VALIDATED as visually correct (traces, pads,
   MSDF text, silk, grid, connectors all render in the right place/colour).
   Found+fixed: `draw_polygon` fan-filled **fractured** (non-convex) zone pours,
   overfilling every knockout/slit — now triangulates a clone (earcut) like
   `OPENGL_GAL::drawTriangulatedPolyset`. Residual: semi-transparent, multi-layer
   copper pours composite **±1** off Cairo/real-pcbnew-GL (e.g. GND pour green
   82→83). Root-caused as a SwiftShader software-GL blend/interpolation rounding
   artifact: blend funcs, buffer clears, and `c*255` quantization all match
   KiCad; **real pcbnew GL matches Cairo**, and an RGBA16F intermediate gives
   byte-identical SwiftShader output (so it is not 8-bit precision). This ±1 is
   the dominant term in the T2 MSSIM gap on SwiftShader (see M3-KEYSTONE.md).
3. **Present-quad V orientation** — VALIDATED correct: identity alignment beats
   vflip/hflip/rot180 by ~2× (not upside-down / not mirrored).
4. **SMAA 3-pass** — compiles + renders under AA=Fast (smoke); not gated.
5. **Supersampling (2× + downsample)** — VALIDATED renders (T2 aa2 path).
6. **Diff-mode `copyTexSubImage2D` + xor** — not exercised (no gerbview/diff
   scenario in the M3 set); remains browser-validated-only.
7. **`read_pixels` row-flip** — VALIDATED correct (top-left origin; frames align
   with the raster backend pixel-for-pixel modulo the ±1 fill residual).
8. **Depth ordering across layers** — VALIDATED (layers stack correctly; copper
   pours sit under tracks/pads as expected).

## Verification

- `cargo test -p kicad-gal-glow` — CPU-side unit + integration tests (vertex
  layout, container ranges, transform/MVP math, shader assembly, MSDF metrics,
  angle-step, asset integrity, recorder scenes).
- `cargo clippy -p kicad-gal-glow --all-targets -- -D warnings` — clean.
- `cargo check -p kicad-gal-glow --target wasm32-unknown-unknown` — clean;
  crate added to `scripts/check-wasm.sh`.
- `tests/native_smoke.rs` — `KICAD_GLOW_NATIVE_TEST=1` gate; skips gracefully
  (no GL context on this box).
