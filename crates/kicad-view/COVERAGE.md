# kicad-view coverage

Port of KiCad's VIEW system (`KIGFX::VIEW` and friends) plus the
`PAINTER`/`RENDER_SETTINGS` base classes and the pcbnew zoom-to-fit math.
C++ = KiCad master at `/root/workspace/kicad`. Consumes `kicad-gal`
(frozen; not modified) for the `Gal` trait, `RenderTarget`,
`MAX_LAYERS_FOR_VIEW` and the raster backend used in tests.

## C++ file ↔ module map

| C++ source | Rust module | Status |
|---|---|---|
| `include/view/view_item.h`, `common/view/view_item.cpp` | `src/view_item.rs` | ported (`ViewItem` trait, `VIEW_UPDATE_FLAGS`, `VIEW_VISIBILITY_FLAGS`, `LOD_HIDE`/`LOD_SHOW`, `lod_scale_for_threshold`) |
| `common/view/view.cpp` `VIEW_ITEM_DATA` (lines 56-226) | `src/view.rs` (`ItemEntry`, arena slot) | ported (flags/requiredUpdate/drawPriority/layers/bbox/groups) |
| `include/view/view.h`, `common/view/view.cpp` (`VIEW`) | `src/view.rs` | ported (see per-method notes below) |
| `include/view/view_rtree.h` | `src/view_rtree.rs` | ported over `rstar` (workspace dep) instead of `KIRTREE::DYNAMIC_RTREE` |
| `include/view/view_group.h`, `common/view/view_group.cpp` | `src/view_group.rs` | ported (incl. the zone/pad/via/clearance/points visibility remap and the selection-overlay plated-holes force-draw) |
| `include/view/view_overlay.h`, `common/view/view_overlay.cpp` | `src/view_overlay.rs` | ported (command list; `COMMAND_POLYGON` + `COMMAND_POINT_POLYGON` merged — both call the point-list `DrawPolygon`) |
| `include/gal/painter.h` (`PAINTER`) | `src/painter.rs` (`Painter` trait) | ported (**placement deviation**: lives here, not in kicad-gal — kicad-gal is frozen) |
| `include/render_settings.h`, `common/render_settings.cpp` (`RENDER_SETTINGS`) | `src/painter.rs` (`RenderSettings`) | ported (ctor defaults, `update()` color math, dash/dot/gap, accessors) |
| `include/gal/color4d.h` `Brightened/Darkened/Mix/GetBrightness` | `src/painter.rs` free functions | ported (kicad-settings' `Color4d` deliberately omits the GAL color math) |
| `include/layer_ids.h` (subset) | `src/layer_ids.rs` | constants the ported code touches, values computed from the enum chain and spot-checked against the explicit offsets; full table is kicad-pcb-painter's job |
| `common/tool/common_tools.cpp` `doZoomFit` (322-409) | `src/zoom_fit.rs` | ported for `ZOOM_FIT_ALL` + PCB-editor margins (the on-open "Zoom Auto" path); full call chain traced in the module docs with file:line |

No C++ unit tests exist for `common/view/`; all tests are hand-built
(`tests/view_core.rs`, `tests/viewport_math.rs`, `tests/zoom_fit_math.rs`,
`tests/render_smoke.rs`, `tests/render_settings.rs` — 48 tests).

## Ownership model (the one deliberate architecture deviation)

C++ couples items to the view intrusively: `VIEW_ITEM::m_viewPrivData`
points at a `VIEW_ITEM_DATA` owned by the item but managed by the `VIEW`,
and `VIEW::OnDestroy` (called from `~VIEW_ITEM`) auto-removes dying items.

Rust port:

- Items are `Rc<dyn ViewItem>` (dyn-friendly, `!Send` — like the rest of
  kicad-rs). `View::add` clones the `Rc` into a **generational arena** and
  returns a `ViewItemHandle { index, generation }`; the `VIEW_ITEM_DATA`
  payload lives in the arena slot next to the `Rc`.
- `Rc` pointer identity replaces C++ pointer identity:
  `View::handle_for(&Rc<dyn ViewItem>)` maps an item back to its handle
  (used by `VIEW_GROUP` children, which may or may not be registered).
- There is **no OnDestroy hook**: the arena's `Rc` keeps a registered item
  alive, so nothing can dangle; callers must `View::remove` explicitly.
  `Remove` frees the slot immediately (generation bump) instead of the C++
  null-slot + GC-every-4096 scheme; the 5%-ratio heuristic in
  `UpdateItems` counts arena slots like C++ counts `m_allItems` (incl.
  nulls).
- `VIEW::Update()` is `const` in C++ (with a `mutable` pending flag), and
  is invoked mid-draw; the port mirrors that with `Cell`s
  (`flags`, `required_update`, `has_pending_item_updates`) so the draw
  pass runs on `&View`.
- GAL and painter are `Rc<RefCell<dyn Gal>>` / `Rc<RefCell<dyn Painter>>`
  (`SharedGal`/`SharedPainter`), mirroring the C++ raw `m_gal`/`m_painter`
  pointers. All internal borrows are short-lived; item `view_draw`
  implementations get `&View` and borrow the GAL themselves (as C++ does
  through `aView->GetGAL()`).
- Items whose filtered `view_get_layers()` is empty at `Add` time are
  registered but never enter the R-trees or the update loop — exactly the
  C++ early-return (`in_all_items = false`).

## VIEW: ported behavior highlights

- **Layer table**: all `VIEW_MAX_LAYERS = 2048` layers pre-created
  (`renderingOrder = id`, visible, `TARGET_CACHED`), `TOP_LAYER_MODIFIER =
  -2048`. `m_layers` is a `Vec` indexed by id (the C++ `std::map` is fully
  pre-populated, so this is equivalent; out-of-range ids are *skipped*
  where C++ `operator[]` would create a phantom layer — noted inline).
- **Ordering**: `compareRenderingOrder` sorts **descending** — the layer
  with the largest renderingOrder is drawn *first* (bottom), smallest
  *last* (top); GAL depth = renderingOrder (smaller = closer). The C++
  doc-comment on `SetLayerOrder` ("lower values are rendered first") is
  wrong; the behavior is ported, not the comment. C++ uses unstable
  `std::sort`; we use a stable sort, so **ties keep ascending-id order**
  (the order the map iteration feeds the sort) — deterministic, asserted
  in tests.
- **Top layers**: `SetTopLayer` adds `TOP_LAYER_MODIFIER` (no resort — the
  caller runs `UpdateAllLayersOrder`, as in C++), `EnableTopLayer`,
  `ClearTopLayers`, `GetTopLayer` (= smallest id in the set, C++
  `*begin()` of `std::set<unsigned>`).
- **redrawRect/Redraw**: `Redraw()` builds the world rect from
  `ToWorld(0,0)`/`ToWorld(screenSize)`, `BOX2ISafe` (kicad-math
  `box2i_safe`), then per ordered layer: skip empty R-tree; draw when
  `visible && IsTargetDirty(target) && areRequiredLayersEnabled(id)`;
  `SetTarget` + `SetLayerDepth(renderingOrder)`; diff/negatives layer
  bracketing; `DRAW_ITEM_VISITOR` (LOD strict `itemLOD < m_scale`,
  `isRenderable()` = flags == VISIBLE exactly, forced-transparency
  deferral); optional priority-sorted deferred draw (stable sort; C++
  unstable); forced-transparent second pass on `TARGET_NONCACHED`
  (bug-for-bug: with draw priority on, the second pass queues items that
  are never drawn; `EnableDepthTest(true)` is OpenGL-only and absent from
  the `Gal` trait — noted inline). `MarkClean()` at the end.
- **draw(item, layer, immediate)**: cached-layer path via
  `m_layerCachedFlagCache` (synced in redrawRect) → `DrawGroup`/`Update`;
  immediate path → `painter.draw(...)` else `view_draw` fallback.
  `draw(item)` sorts layers descending unless the GAL is an OpenGL engine.
- **Deferred updates**: `Update(flags)` accumulates; `UpdateItems`
  processes (INITIAL_ADD → ALL; LAYERS → updateLayers; GEOMETRY →
  updateBbox; cached layers get updateItemGeometry / updateItemColor),
  including the ratio > 0.05 bulk R-tree rebuild with the
  `LAYERS|GEOMETRY → REPAINT` flag rewrite. `m_gal->IsVisible() /
  IsInitialized()` guards map to "a GAL is assigned" (no window here).
- **Dirty targets**: per-target flags, `ClearTargets` re-marks everything
  when CACHED/NONCACHED changed, `MarkDirty`/`MarkClean`/`IsTargetDirty`.
- **Viewport**: `SetScale` (min/max clamp; anchor (0,0) = C++ default-arg
  sentinel meaning "current center"), `SetCenter` with per-axis boundary
  clamping, boundary default from `numeric_limits<int>` (±2^30 origin,
  2^31-1 size), `SetViewport`/`GetViewport`, `ToWorld`/`ToScreen`
  (point/vector/size; `ToWorld(double)` takes `fabs`, `ToScreen(double)`
  doesn't — ported as-is), `SetMirror` (Y-mirror asserts, as in C++).
- **SetRequired**: the C++ removal bug (`erase( aRequired )` erases layer
  id 0, not `aRequiredId` — view.cpp:487) is ported bug-for-bug and locked
  by a test.
- **Queries**: pair-returning `Query` walks layers in reverse order
  (top-of-stack first), skipping `displayOnly`/hidden layers; the
  callback `Query` walks forward. Note the ctor-registered preview group
  has a maximum bbox and hits every query — same as real KiCad.
- **Preview / overlays**: `MakeOverlay`, `InitPreview`, `ClearPreview`,
  `AddToPreview` (ownership flag = extra `Rc` kept until clear),
  `ShowPreview`. After `Clear()` the preview is dropped; call
  `init_preview()` to restore (C++ leaves a dead preview until
  `InitPreview`).

## Deliberately omitted (with reasons)

- `VIEW::DataReference()` — shares `m_allItems`/`m_layers` between VIEW
  instances via `shared_ptr` for the printing pipeline; the arena is not
  shareable across views. Revisit if/when the print path is ported.
- `VIEW::SetCenter( aCenter, obscuringScreenRects )` — dodges modeless
  dialogs in find/focus flows using `SHAPE_POLY_SET::BooleanSubtract` +
  step-wise `Deflate`; GUI-only, needs BOX2D→poly plumbing. The plain
  `SetCenter` is fully ported.
- `VIEW::ReorderLayerData` — GerbView-only ("Sort by X2") layer-id remap.
- `VIEW::CopySettings` — `wxASSERT( false, "not implemented" )` in C++.
- `VIEW::OnDestroy` — unnecessary under the `Rc` ownership model (above).
- `RENDER_SETTINGS::m_printDC`, `LoadColors(COLOR_SETTINGS*)` — wx/theme
  plumbing; theme loading belongs to kicad-pcb-painter + kicad-settings.
- `GAL_SCOPED_ATTRS`/`GAL_UPDATE_CONTEXT`/`GAL_DRAWING_CONTEXT` RAII —
  replaced by explicit save/restore (`view_group`/`view_overlay` restore
  layer depth manually); the drawing-context bracketing is the frame
  driver's job (see "frame order" below).

## Semantic deviations (all intentional, noted inline)

1. **Stable sorts** for layer order and draw priority where C++ uses
   unstable `std::sort` (ties are unspecified in C++; ours are
   deterministic: ascending layer id / queue order).
2. `AddBatch`/R-tree `BulkLoad` insert in a loop instead of packed bulk
   loading (rstar insert ≠ R*-tree forced reinsertion; observable item set
   identical, perf-only difference).
3. `Remove` frees the arena slot immediately (no 4096-removal GC); handles
   go stale via generations instead of dangling.
4. Out-of-range layer ids from `ViewGetLayers()` are skipped where C++
   `map::operator[]` would create an invisible phantom layer entry.
5. `lod_scale_for_threshold` treats a painter-less view as "not printing"
   (C++ dereferences null).
6. `RenderSettings::update()` uses `powi(3)` for `pow(brightness, 3)`
   (≤1 ulp vs glibc's correctly-rounded `pow`; invisible at 8-bit color
   quantization).
7. `Painter::draw(item, layer, gal)` takes the GAL as an argument (C++
   `PAINTER::m_gal` + `SetGAL`); the virtual `RENDER_SETTINGS::GetColor`
   lives on the `Painter` trait (`get_color`) because `RenderSettings` is
   plain data. Grid/cursor color virtuals have no base implementation in
   C++ and live in the painter crate's settings wrapper.
8. `VIEW_GROUP::updateDrawList()` virtual → `ViewGroup::items()`; Rust
   selections should compose a `ViewGroup` (or implement their own
   `ViewItem`) rather than subclass.
9. Diagnostic trace: `KICAD_VIEW_TRACE=1` logs every `View::add` (bbox +
   filtered layers) to stderr — used to compare the R-tree *inputs* against
   pcbnew's (the per-layer draw order is R-tree-structure-sensitive, and
   the trees only match when every inserted bbox matches).

## Zoom-fit: traced call chain (details + file:line in `src/zoom_fit.rs`)

`PCB_EDIT_FRAME` ctor posts `ACTIONS::zoomFitScreen`
(pcb_edit_frame.cpp:493) → `COMMON_TOOLS::ZoomFitScreen`
(common_tools.cpp:304) → `doZoomFit(ZOOM_FIT_ALL)` (common_tools.cpp:322):
`bBox = GetDocumentExtents(false)` (pcb_base_frame.cpp:624: Edge_Cuts
visible → board-edges bbox, else full-board bbox; empty → page fallback,
pcb_base_frame.cpp:600) — `defaultBox = GetDefaultViewBBox()`
(pcb_draw_panel_gal.cpp:663: drawing-sheet bbox when visible) —
`SetScale(1.0)`; `screenSize = ToWorld(clientSize, false)`; empty bbox →
defaultBox; `scale = GetScale() / max(|vx/ssx|, |vy/ssy|)`; non-finite →
`SetCenter(0,0)` and stop; `margin = clientHeight < 768 ? 1.10 : 1.04`;
`SetScale(scale/margin)`; `SetCenter(bBox.Centre())` (integer-division
centre). Exactness caveats asserted in tests: the world-screen translation
uses **integer** `screenSize/2`, so an odd canvas dimension (1045) biases
the viewport centre by half a pixel relative to `SetCenter`'s argument.

## What the painter agent must know

- Implement `Painter` (wrap `RenderSettings` in `PcbRenderSettings`,
  expose it via `get_settings`/`get_settings_mut`, do the
  pcb_painter.cpp:208 color resolution in `get_color`, dispatch in `draw`
  by downcasting `item.as_any()`).
- Give the `View` your painter/GAL as `Rc<RefCell<_>>`
  (`view.set_painter(...)`, `view.set_gal(...)`).
- Per-layer setup mirrors `PCB_DRAW_PANEL_GAL::setDefaultLayerDeps`
  (pcb_draw_panel_gal.cpp:671+): on the raster (Cairo-like) backend set
  **every** layer target to `RenderTarget::Noncached` except overlays
  (`TARGET_OVERLAY`), then apply `GAL_LAYER_ORDER` via
  `set_layer_order(layer, index_in_table, false)` + `sort_ordered_layers()`.
- Frame order (from `EDA_DRAW_PANEL_GAL::DoRePaint`,
  common/draw_panel_gal.cpp:250-408, Cairo branch — see
  `tests/common/mod.rs::render_frame`): `view.update_items()` →
  `gal.begin_drawing()` → set clear/grid/cursor colors → if view dirty and
  NONCACHED dirty: `gal.clear_screen()` → `view.clear_targets()` → if
  NONCACHED dirty: `gal.draw_grid()` → `view.redraw()` →
  `gal.draw_cursor(pos)` → `gal.end_drawing()`.
- `zoom_fit_screen(view, document_extents, default_view_bbox)` expects the
  *board-side* bboxes (`GetDocumentExtents(false)` semantics: board edges
  when Edge_Cuts is visible); the GAL screen size stands in for
  `GetClientSize()`.
- `layer_ids.rs` holds only the constants this crate needs; the canonical
  z-order table and full GAL-layer id table belong to kicad-pcb-painter.
- LOD helpers: item `view_get_lod` values are compared strictly against
  `view.get_scale()`; use `lod_scale_for_threshold(view, what, threshold)`
  for threshold-size gates. `VIEW_GROUP` children are skipped only when
  `view_get_lod == LOD_HIDE` (selection ignores LOD scale).

## Verification

- `cargo test -p kicad-view -j1 -- --test-threads=1`: **50 passed**
  (19 view_core + 6 viewport_math + 6 zoom_fit_math + 6 render_smoke +
  11 render_settings + 2 lib), 0 failed.
- `cargo clippy -p kicad-view --all-targets -- -D warnings`: clean.
- `cargo check -p kicad-view --target wasm32-unknown-unknown`: clean;
  crate added to `scripts/check-wasm.sh`.
