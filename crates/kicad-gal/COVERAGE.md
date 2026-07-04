# kicad-gal coverage

Port of KiCad's Graphics Abstraction Layer (`KIGFX::GAL`) with a CPU raster
backend (`tiny-skia`) that mirrors the **Cairo GAL** — the backend the T1
parity tier compares against. C++ = KiCad master at `/root/workspace/kicad`.

## C++ file ↔ module map

| C++ source | Rust module | Status |
|---|---|---|
| `libs/kimath/include/math/matrix3x3.h` (`MATRIX3x3D`) | `src/matrix3x3.rs` | ported (double specialization only) |
| `include/gal/definitions.h` | `src/definitions.rs` | ported (`RENDER_TARGET`, `MAX_LAYERS_FOR_VIEW`, depth constants) |
| `include/gal/gal_display_options.h` + `common/gal/gal_display_options.cpp` | `src/gal_display_options.rs` | ported (value struct; the observer plumbing is replaced by `Gal::update_display_options`) |
| `include/gal/graphics_abstraction_layer.h` + `common/gal/graphics_abstraction_layer.cpp` | `src/state.rs` (data + base logic), `src/gal.rs` (virtual interface) | ported (see stubs below) |
| `common/gal/cairo/cairo_gal.cpp` `CAIRO_GAL_BASE::DrawGrid` | `src/grid.rs` (shared, over backend hooks) | ported (Cairo branch — the one T1 matches) |
| `common/gal/cairo/cairo_gal.cpp` `CAIRO_GAL_BASE::blitCursor` | `src/cursor.rs` (geometry) + `raster::RasterGal::blit_cursor` | ported |
| `common/gal/cairo/cairo_gal.cpp` + `include/gal/cairo/cairo_gal.h` (rest) | `src/raster/mod.rs` (`RasterGal`) | ported primitive-by-primitive |
| `common/gal/cairo/cairo_compositor.cpp` | `src/raster/compositor.rs` | ported |
| cairo `src/cairo-arc.c`, `src/cairo-matrix.c` (the cairo internals the GAL's output depends on) | `src/raster/path.rs`, `src/raster/cairo_matrix.rs` | ported (arc→Bézier flattening incl. the empirical error table; affine ops with cairo's prepend ordering) |
| cairo `src/cairo-mono-scan-converter.c` + `src/cairo-spline.c` (AA-off rasterization) | `src/raster/mono_fill.rs` | ported (24.8 fixed point, y+127/256 sampling, span-merge quirk) |
| cairo `src/cairo-tor-scan-converter.c` (AA-on rasterization — `CAIRO_ANTIALIAS_GOOD`, the glitter-paths analytic coverage converter) | `src/raster/tor_fill.rs` | ported (GRID 256×15 sampling, full/sub-row stepping, int16 cell accumulators, `GRID_AREA_TO_ALPHA` incl. the u8 truncation) |
| cairo `src/cairo-path-stroke-polygon.c` (stroke outline) | `src/raster/cairo_stroke.rs` | ported (feeds both scan converters) |
| `common/gal/opengl/*` (OpenGL GAL) | — | deliberately N/A for M1; the `Gal` trait is kept backend-agnostic for the M3 WebGL2 port (groups→VBO ranges, targets→FBOs; documented in `src/lib.rs`) |
| `qa/tests/common/test_gal_xor_mode.cpp` | `tests/diff_mode.rs` | ported (3 cases, driven through `Start/EndDiffLayer`) |

## Ported / verified behavior (highlights)

- `ComputeWorldScreenMatrix` exactly: `translation(screenSize/2 int div) *
  rotate * flip * scale * lookat`, `computeWorldScale = DPI · unitLength ·
  zoom · zoom_correction_factor` (defaults: DPI 91 from
  `advanced_config.cpp:344`, correction 1.0 from `common_settings.cpp:124`).
- Cairo device pipeline: `m_currentXform` (local transforms, prepend
  ordering) × `m_cairoWorldScreenMatrix`; `Save/Restore` stack; `Transform()`
  appended (not prepended) and **not group-recorded**, as in C++.
- `syncLineWidth`: `w = floor(xform(w)+0.5)`; `w<=1 → 1.0`, butt/miter,
  "odd"; else round/round, odd = `(int)w % 2`. `roundp`: odd widths snap to
  pixel centers (+0.5), even to edges.
- Every `Draw*` mirrored from `CAIRO_GAL_BASE`: DrawLine, DrawSegment (fill =
  width-stroke with **fill** color; outline mode = 2 edges + 2 half-circle
  caps at 1px incl. the retraced-edge quirk), DrawCircle, DrawHoleWall,
  DrawArc (pie when filled; the refStart/refEnd radius re-derivation),
  DrawArcSegment (fill-on → thick stroked arc, `m_lineWidth` left mutated,
  fill/stroke left as true/false — all ported; fill-off → inner/outer arcs +
  `cairo_arc_negative` start cap + `cairo_arc` end cap), DrawEllipse /
  DrawEllipseArc (unit-circle arc under a translate·rotate·scale CTM),
  DrawRectangle (4-corner path), DrawPolygon/Polyline/`drawPoly`
  (closed chains repeat the first point), DrawCurve (true cubic + the
  trailing `line_to(ep)`), DrawGlyph (stroke glyphs → `drawPoly` per stroke),
  `angle_xform`/`arc_angles_xform_and_normalize` incl. flip-X `π−θ` and
  360°-arc forcing.
- `flushPath`: fill first (winding rule), then stroke with
  `m_lineWidthInPixels`; fill+stroke combination identical.
- Compositor: 3 buffers created in order main/overlay/temp; CACHED and
  NONCACHED share the main buffer; `EndDrawing` = main → overlay onto the
  screen surface (OVER), then cursor blit; `ClearScreen` = SOURCE-paint of
  the clear color on the *current* surface; `ClearTarget` = memset-to-
  **transparent** (color argument ignored, as in C++); diff/negatives layers
  (temp buffer, DIFFERENCE/OVER merge); `SetNegativeDrawMode` → Clear blend.
- Grid: full Cairo `DrawGrid` branch — NONCACHED target, marker =
  `max(1, gridLineWidth)/worldScale`, KiROUNDed threshold (×2 for
  small-cross), tick-scaling loop, ±1 index expansion, depth `= maxDepth·
  0.75`, LINES/DOTS/SMALL_CROSS with double-width ticks, axes skip at 0,
  DOTS forcing odd rounding + stroke-enable. Cursor: wx pen semantics
  (final point excluded, alpha premultiplied to opaque RGB, forced-cursor
  dimming ×0.5).
- AA modes: `AA_NONE → CAIRO_ANTIALIAS_NONE` = the ported cairo **mono**
  scan converter; `AA_FAST`/`AA_HIGHQUALITY` (`FAST`/`GOOD`) = the ported
  cairo **tor** analytic-coverage scan converter (`tor_fill.rs`). Both are
  fed the same fixed-point flattened geometry (fills: implicit-close
  contours; strokes: the cairo polygon-stroker outline) and composited
  with pixman's integer math: opaque OVER = the LERP fast path
  (`_fill_xrgb32_lerp_opaque_spans`), translucent OVER = `IN`+`OVER`
  (`_inplace_spans` → `pixman_image_composite32` with an a8 mask).
  tiny-skia rasterization remains only for non-SourceOver blends
  (diff/negative modes).

## Pixel-convention knobs (`raster::PixelConventions`, public fields)

| Knob | Default | Justification |
|---|---|---|
| `snap_to_pixel_grid` | `true` | `CAIRO_GAL_BASE::roundp`, cairo_gal.cpp:186-198 |
| `odd_width_center_offset` | `0.5` | the `+0.5` in `roundp` (cairo samples pixel centers) |
| `min_line_width_px` | `1.0` | `syncLineWidth` clamp + butt/miter hairline switch, cairo_gal.cpp:219-226 |
| `arc_tolerance_px` | `0.1` | cairo default gstate tolerance; GAL contexts keep identity CTM so it is device px (`cairo-arc.c::_arc_segments_needed`) |
| `miter_limit` | `10.0` | cairo default miter limit (tiny-skia's default is 4) |

## Stubbed (documented)

- **`BitmapText`** — default no-op (`Gal::bitmap_text`). Base-class impl
  (stroke-font layout at 0.95× height / 0.74× stroke width) only feeds
  netname labels, hidden in all M1 scenarios.
- ~~Outline glyphs~~ — **implemented** (M2): `draw_glyph(Glyph::Outline)`
  ports the C++ triangulation fallback (cairo_gal.cpp:1961-2004): the
  glyph's `SHAPE_POLY_SET` triangulation drawn triangle-by-triangle as
  filled paths, fill/stroke state switched at `nth == 0` / restored at
  `nth == total-1`. NOTE: kicad-math's `CacheTriangulation` tessellates
  with `i_triangle`, not KiCad's tessellator — same covered area, different
  interior triangle edges (visible only as AA seam noise inside glyphs).
  Upstream (kicad-font outline font loading / render_cache plumbing) is
  still unported, so pcb text does not reach this path yet.
- **`DrawBitmap`** — not ported (needs `BITMAP_BASE`; no board-image support
  in M1 scenarios).

## Deviations (all intentional, each with a NOTE(kicad parity) or doc comment)

1. **Groups record world-space commands, not device paths.** The C++ Cairo
   VM stores copied cairo paths, but its recorder is broken in master:
   `flushPath()` strokes/fills (consuming the path) before `storePath()`
   copies it, so recorded paths are empty; pcbnew never exercises it (on
   non-OpenGL canvases every layer is `TARGET_NONCACHED`,
   `pcb_draw_panel_gal.cpp:675`). We implement the intended display-list
   semantics (record without drawing, replay through the normal draw paths —
   what OpenGL GAL does), which the M3 WebGL2 backend needs anyway.
   Consequences ported faithfully where observable: `ChangeGroupColor`
   rewrites both fill and stroke color commands; `ChangeGroupDepth` is a
   no-op; replayed state mutations leak, and anything not set inside the
   group uses replay-time state.
2. **`DrawPolygon(SHAPE_POLY_SET)` ignores holes** — ported bug-for-bug from
   cairo_gal.cpp:546-550 (zone fills are fractured before display). Locked
   by a test assertion (`golden_polygon_with_hole`).
3. Dead code not reproduced: the `min(2r, lineWidth)` context-width clamps in
   `DrawCircle`/`DrawEllipse` are overwritten by `flushPath()` before any
   stroke in the C++; noted in comments instead of re-implemented.
4. The compositor is **always valid** (no deferred `setCompositor()`):
   `SetTarget` before the first `BeginDrawing` selects a buffer instead of
   being ignored; on AA change buffers are recreated eagerly instead of at
   next `BeginDrawing`.
5. `SetNegativeDrawMode` is a backend-global blend flag; in C++ the operator
   sticks to whichever cairo context was current (gerbview-only feature).
6. The wx RGB conversion at the end of `CAIRO_GAL::EndDrawing` is dropped;
   the screen surface stays RGBA (opaque when the clear color is opaque —
   compare against captures via `RasterGal::screen_pixmap`/`encode_png`).
7. `GAL_SCOPED_ATTRS` / `GAL_CONTEXT_LOCKER` / `GAL_DRAWING_CONTEXT` RAII
   wrappers and the wx window plumbing (paint/mouse events, native cursors)
   are not ported (out of scope; locking is single-threaded here).
8. **Rectilinear fast paths are not special-cased.** Real cairo routes
   rectilinear fills/strokes (axis-aligned rectangles, butt-capped 1-px
   axis-aligned lines) through `composite_boxes` and the *rectangular*
   scan converter (`cairo-rectangular-scan-converter.c`), whose vertical
   coverage is exact 1/256ths; our AA-on port sends everything through the
   tor converter, whose vertical coverage quantizes to 15 subsample rows
   (e.g. an exact half-pixel horizontal edge is alpha 119/136 instead of
   128). Only fractional-y box edges differ; pixel-snapped geometry
   (`roundp`) mostly lands on integer/half boundaries where the y-halves
   are the only divergence. Measured impact is inside every M1 keystone T2
   envelope; revisit if a future tier tightens the AA gate.
9. Diagnostic traces: `KICAD_GAL_TRACE=1` logs `sync_line_width`,
   `set_line_width` and circle/segment/poly draws to stderr (used to debug
   draw-order/width-parity divergences against pcbnew).

## Verification

- `cargo test -p kicad-gal -j1 -- --test-threads=1`: **49 passed** (11 unit
  + 3 mono-fill + 5 tor-fill + 3 diff-mode qa port + 13 goldens/outline
  + 6 groups/targets + 8 transform math).
- Golden PNGs (128×128, AA off) under `tests/goldens/`; regenerate with
  `tests/regen-goldens.sh` (exact byte comparison; scalar tiny-skia pipeline,
  `simd` feature disabled for determinism).
- `cargo clippy -p kicad-gal --all-targets -- -D warnings`: clean.
- `cargo check -p kicad-gal --target wasm32-unknown-unknown`: clean; crate
  added to `scripts/check-wasm.sh`.
