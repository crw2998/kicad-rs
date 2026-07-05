# kicad-pcb-painter coverage

Port of pcbnew's canvas rendering layer. Oracle: **KiCad 9.0.2** (all
gui-parity reference captures); code structure follows master `02d3e8e6`
with 9.0.2 behavioral deltas applied and noted at each use site.

Validated end-to-end by `harness/gui-parity/run-m1-keystone.py`: T1 =
pixel-exact (≤0.05% mismatch, zero interior) against Cairo AA-off captures;
T2 = perceptual envelope against both Cairo and OpenGL AA captures.

## C++ → module map

| C++ source | Module | Notes |
|---|---|---|
| `pcbnew/pcb_painter.cpp` draw(TRACK/ARC/VIA/PAD/SHAPE/TEXT/TEXTBOX/TABLE/FOOTPRINT/GROUP/ZONE/DIMENSION/TARGET) | `painter.rs` | full dispatch incl. netname rendering, locked shadows, hole walls, mask/paste margins, clearance outlines |
| `pcbnew/pcb_painter.cpp` `renderNetNameForSegment` (9.0.2:817-877) + the track/shape/via/pad `IsNetnameLayer` branches | `painter.rs` (`net_name_label_plan` = the pure placement math, exposed for tests) | label repetition along long segments (per-axis viewport divisions, `KiROUND`), viewport `Contains` filtering, `Normalize90`'d oblique rotation, via netname + "top-bottom" layer-span labels, pad number/netname sizing incl. the truncated int Y offsets and the 0.9 stroked-font X scale |
| `GAL::BitmapText` (`common/gal/graphics_abstraction_layer.cpp:298` master / `:270` 9.0.2) | `painter.rs` `gal_bitmap_text` | **the Cairo-canvas answer**: CAIRO_GAL does *not* override `BitmapText` (only OPENGL_GAL does, with the MSDF texture font); the base impl draws the **newstroke stroke font** via `FONT::Draw` at 0.95× glyph height and 0.74× line width. Ported at painter level (kicad-gal's `Gal::bitmap_text` stays a documented stub for the M3 GL backend); verified against m2 captures |
| `pcbnew/pcbnew_config.cpp:95-105` (LoadProjectSettings net colors) + `common/project/net_settings.cpp:649-915` (`GetEffectiveNetClass`/`makeEffectiveNetclass` — color aggregation only) | `net_colors.rs` | `.kicad_pro` `net_settings.net_colors` → netcode map; per-net effective-netclass PCB color (label + pattern assignments, priority sort, Default-class never colors, implicit classes colorless) |
| `pcbnew/pcb_painter.cpp` PCB_RENDER_SETTINGS (LoadColors, LoadDisplayOptions, GetColor) | `render_settings.rs`, `display_options.rs` | GetColor follows master's structure with 9.0.2 layer ids |
| `pcbnew/pcb_draw_panel_gal.cpp` (GAL_LAYER_ORDER, SetTopLayer, DisplayBoard, SyncLayersVisibility, layer deps) | `draw_panel.rs`, `gal_layers.rs` | order table transcribed verbatim |
| `pcbnew/pad.cpp` `buildEffectiveShape` + `common/eda_shape.cpp` `makeEffectiveShapes` | `pad_shapes.rs` | exact shape decomposition (roundrect = shrunk rect + 4 edge segments; custom = anchor + primitives) — kicad-connectivity's collision variant is *not* used for painting |
| `pcbnew/pcb_track.cpp`, `pad.cpp`, `footprint.cpp`, `zone.cpp`, … `ViewGetLayers` / `ViewGetLOD` | `items.rs` | 9.0.2 variants (e.g. LAYER_VIA_BBLIND; no locked-pad shadow) |
| `BOARD::ComputeBoundingBox`, `FOOTPRINT::GetBoundingBox`, `PCB_BASE_FRAME::GetDocumentExtents`, per-item `GetBoundingBox`/`ViewBBox` | `bbox.rs` | text bboxes resolve `${VAR}` (GetShownText); zoom-fit evaluates against *load-time* visibility (empirically verified — the prl visibility reaches the board after `Zoom_Automatique`) |
| `FONT::Draw` / `PCB_PAINTER::strokeText` | `text_draw.rs` | stroke font, markup, knockout |
| `zone.cpp` `ZONE::HatchBorder` | `zone_hatch.rs` | outline hatch lines (full + short ticks) |

## Known 9.0.2-vs-master cases (9.0.2 behavior shipped)

- `LAYER_VIA_BBLIND` (single blind/buried id) instead of master's
  `LAYER_VIA_BLIND` / `LAYER_VIA_BURIED` split.
- `LAYER_DRC_SHAPE1/2` retained as in 9.0.2's order table.
- `PAD::ViewGetLayers` does **not** emit `LAYER_LOCKED_ITEM_SHADOW`
  (master-only feature) — locked pads draw no shadow.
- Oval pads with equal axes become `SHAPE_CIRCLE` (both branches agree).

## M2 wave 1 (netnames / pad numbers / LOD / net-color modes)

- Track & copper-segment netnames (`renderNetNameForSegment`), via
  netname/layer-pair labels, pad numbers + netnames: fully ported and
  T1-verified against 9.0.2 captures (m2-core cells show only
  drawing-sheet diffs; m2-netcolors cells pass outright).
- Netname-layer `ViewGetLOD` completed: display-netname (unescaped) length
  gate, the `ClipLine`-to-viewport gate (incl. the C++ nuance that a fully
  offscreen segment is Cohen-Sutherland *fast-rejected without endpoint
  modification*, so only corner-grazing segments collapse to hidden),
  thresholds 4 mm (track) / 10 mm (via) / 0.5 mm (pad).
- `GetColor` restructured to the exact 9.0.2 flow: `IsBrightened` /
  `IsSelected` branches (selection state = settable `Cell`s on `PcbItem`;
  **not rig-testable until M4** — no live session — unit-tested only),
  `NET_COLOR_MODE::ALL` net-color overrides (`m_netColors` →
  netclass `GetPcbColor` → layer color; selection brightening overrides
  highlight), single-net highlight via `m_layerColorsHi/Dark`,
  high-contrast now skipped for highlighted *and selected* items.
- Net color sources wired: see `net_colors.rs` row above. `pcbui` merges a
  scenario `"pro"` delta into the board's `.kicad_pro` (mirroring
  `capture.py build_project`) and calls `load_project_net_colors`.
- Unit tests: `tests/netnames_netcolors.rs` (label-plan math, LOD gates,
  net-color modes, highlight/selection, `.kicad_pro` plumbing, raster
  smoke of the BitmapText path).

## M2 wave 2 (drawing sheet + ratsnest)

C++ → module map (oracle KiCad 9.0.2; behavioral deltas noted at each use site):

| C++ source | Module | Notes |
|---|---|---|
| `common/drawing_sheet/ds_proxy_view_item.cpp` `ViewBBox` (:61-77), `buildDrawList` (:80-105), `ViewDraw` (:108-156) | `ds_view.rs` `DsProxyViewItem` | `LAYER_DRAWINGSHEET` view item; page-rect bbox in IU; per-frame draw-list build + paint incl. the flipped-view transform (translate page-width, scale x −1, mirror the viewport left edge) |
| `common/drawing_sheet/ds_painter.cpp` `Draw` + per-type `draw()` (:233-354), `DrawBorder` (:387-400) | `ds_view.rs` `draw_item`/`draw_text`/`draw_border` | line/rect (stroke, `pen.max(default)`), poly-polygons (fill, `LAYER_DRAWINGSHEET` color), text (own color wins, else layer color; `GetShownText`=`UnescapeString`), gray `LAYER_PAGE_LIMITS` border gated on `GetShowPageLimits` |
| `common/eda_text.cpp` `GetTextBox` size half (:723-795, 9.0.2) | `ds_view.rs` `ds_text_box_size` | the `SetConstrainedTextSize` measurer: `StringBoundaryLimits` + stroke `+17%` fudge + interline stacking + `~{` overbar; injected into the `kicad-wks` draw-list builder |
| `PCB_EDIT_FRAME::SetPageSettings` context (pcb_edit_frame.cpp:900-935) | `ds_view.rs` `DsProxyViewItem::new` | constant pcbnew context: `SetIsFirstPage(true)`, page "1", count 1, empty sheet name/path (`GetScreenDesc`/`GetFullScreenDesc` are `EDA_DRAW_FRAME` stubs), `GetDrawingSheetLineWidth()`=100000 IU, `GetDefaultPenWidth()`=0, `${KICAD_VERSION}`→"KiCad E.D.A. 9.0.2" |
| `pcbnew/ratsnest/ratsnest_view_item.cpp` `ViewDraw` (:63-287), `CROSS_SIZE` (:70) | `ratsnest_view.rs` `RatsnestViewItem` | static-ratsnest arm: per-net color (net override → effective-netclass PCB color when net-color mode ≠ OFF → `LAYER_RATSNEST`), hidden-net skip, straight `DrawLine`, curved cubic `DrawCurve(source, center, center, target)` with `center=(sx+0.5dx−0.1dy, sy+0.5dy+0.1dx)` (int-truncated, C++-exact), zero-length `CROSS_SIZE` X. Dead branches (dimStatic/highlight/local-ratsnest/VISIBLE-mode layer filter) are runtime-only UI state, documented not-ported |
| `CONNECTIVITY_DATA::GetRatsnestForNet` + `CN_EDGE::IsVisible`/`GetNoLine` | `ratsnest_view.rs` `build_ratsnest_nets` | snapshots the per-net airwire anchors once (ConnectivityData borrows the board); per-edge visibility/no-line constants after a full build; net 0 skipped |
| `pcbui` sheet/ratsnest hookup + F1/F2 preset-zoom-step-about-cursor | `tools/pcbui/src/render_sheet_ratsnest.rs` | 3 hooks in `render.rs` (`set_scenario_context`:95, `add_sheet_and_ratsnest`:631, `apply_hotkey_zoom_steps`:674). `zoom_in_out_step` (:333-393) ports `COMMON_TOOLS::doZoomInOut`+`doZoomToPreset` (common_tools.cpp:252-499): `scale {*,/}=1.3` snapped to `ZOOM_LIST_PCBNEW`, anchored on the grid-snapped canvas-center cursor, then `CenterOnCursor` (GAL surface = client+1 so the mouse `(w/2,h/2)` ≠ screen-center `(w/2,(h+1)/2)` → re-center) |

**`kicad-wks` `SyncDrawItems` renderer no-op — FIXED.** The documented
Phase-2 gap (kicad-wks had the DS model + parser but never expanded it into
draw items — the reason `test_sch_export_svg[basic_test]` differed only in
drawing-sheet furniture) is closed by the new `kicad-wks::ds_draw_item`
module: `DS_DRAW_ITEM_LIST::BuildDrawItemsList` (ds_draw_item.cpp:546-570),
`DS_DATA_ITEM*::SyncDrawItems` (ds_data_item.cpp:81-763, all four kinds),
`BuildFullText`/`GetTextVars` (ds_painter.cpp:116-206, **9.0.2** token set —
no master `VARIANT`/`@{}` evaluator), `ExpandTextVars` (common.cpp:71-118),
`TITLE_BLOCK::TextVarResolver` (title_block.cpp:109-176) and
`PROJECT::TextVarResolver` (project.cpp:73-92). Font-free: a measurer
callback (`DsTextMeasure`) injects `GetTextBox` for `maxlen`/`maxheight`
texts. 6 unit tests (default-sheet geometry/labels, var resolution, nested
expansion, page-option filter, constrained-size shrink) + the crate's
existing 42.

Verification (gui-parity M2, ca-aa0 T1 ≤0.05% / interior 0):
- **Drawing sheet PASS**: `m2-sheet` interf_u 0.0007%, pic_programmer
  0.0039%, ecc83-pp 0.0010%; `m2-sheetwks` interf_u custom `.kicad_wks`
  0.0007% (sheet furniture — border, corner ticks, coordinate labels,
  title-block text-variable resolution — pixel-matches a fresh pcbnew
  session). T2 (interf_u sheet-def / sheet-wks): ours-vs-ca sim 0.9997 /
  aa 0.0%, ours-vs-gl inside the ca-vs-gl refpair envelope → PASS.
- **Ratsnest PASS**: `m2-ratsnest` unconnected-netnames straight+curved
  0.0000% (pixel-identical); straight airwires are a pixel-exact subset of
  pcbnew's on every board (test-only ≈ 0 px); multinetclasses_drc straight
  and curved diffs are identical (airwires perfect, residual is board
  geometry only). Fixed a kicad-connectivity anchor bug this exposed: a
  solid-filled copper `Poly` on `RoyalBlue54L-NFC-Antenna`'s `/ANT` net
  emitted phantom `(0,0)` ratsnest anchors (spurious airwire) — see
  kicad-connectivity/COVERAGE.md; oracle kicad-cli DRC = 0 unconnected.

Cross-owned residuals (reported, not hacked — see gui-parity/TREE-NOTES.md):
- **Zone-knockout rings** around every pad on zone-heavy M2 boards
  (multichannel_mixer-unrouted, trailcam_base/partial, stonehenge) —
  ~1 px pad/zone-fill boundary difference. Proven independent of the
  sheet/ratsnest overlay: identical 11930-px diff on
  multichannel_mixer-unrouted with the overlay disabled. Owner: the
  concurrent zone-fill/pad-geometry work in this crate/`kicad-pcb`.
- **Curved-airwire aa0 divergence** on long airwires: endpoints + control
  points match C++ exactly (short curves are pixel-identical, e.g.
  unconnected-netnames), but at Cairo-AA-off the `kicad-gal` cubic
  stroke-flatten lands a few hundred–few thousand 1-px pixels off pcbnew's
  Cairo `cairo_curve_to` on the longest curves. Lives in `kicad-gal`
  (off-limits); first exercised by curved ratsnest (M1 drew no curves).

## M2 wave 2 (exact ViewBBox / render-cache / high-contrast / grid origin)

- **Per-type `VIEW_ITEM::ViewBBox` exact ports** (`bbox.rs::view_bbox`),
  replacing the M1 fixed 2 mm safety margin, which perturbed the per-layer
  R-tree insertion order → cairo pixel-visible draw order → 1px one-sided
  shifts. The exact boxes fixed flat_hierarchy and improved StickHub
  (66→4 px). `PCB_TRACK/ARC/VIA` = `GetBoundingBox` + `Inflate(2 *
  GetBiggestClearanceValue())` (pcb_track.cpp:2150); `PAD` = box + worst
  per-unique-layer solder mask/paste margins + `GetMaxClearanceValue()`
  when `m_PadClearance` (pad.cpp:2482); `PCB_SHAPE` = box +
  `Inflate(GetWidth())` (pcb_shape.cpp:834); `FOOTPRINT` =
  `GetBoundingBox(true)` + `Inflate(GetMaxClearanceValue())`
  (footprint.cpp:2896); dimension = box ∪ text `ViewBBox`
  (pcb_dimension.cpp:808); `PCB_DIM_CENTER` → plain box
  (pcb_dimension.cpp:1814); `PCB_GROUP` member walk (pcb_group.cpp:263).
  `BoardCtx` precomputes `biggest_clearance`
  (`GetBiggestClearanceValue`, board_design_settings.cpp:1278: BDS minima ∪
  worst DRC-engine CLEARANCE/PHYSICAL/HOLE/EDGE/HOLE_TO_HOLE) and
  `max_clearance` (`GetMaxClearanceValue`, board.cpp:957: + zone-local +
  pad overrides); `pad_clearance_display` = `m_Display.m_PadClearance`.
- **`render_cache` preservation** (`kicad-pcb`): `(render_cache "text" angle
  (polygon (pts …))…)` is parsed into `PcbText/PcbTextbox::render_cache`
  (`TextRenderCache`) verbatim and written back by `formatRenderCache`
  (pcb_io_kicad_sexpr.cpp:525, glyphs-with-holes fractured, one `(polygon)`
  per outline). Load→save is byte-identical because the stored text/angle
  *are* the shown text / draw rotation (a post-load text mutation would keep
  a stale cache rather than regenerate via FreeType). **`save_corpus`
  board+footprint byte-diff round-trips green — Phase-2 fixpoint intact.**
  The painter draws outline-font texts from the cache via
  `text_draw::render_cache_glyphs` → `Glyph::Outline` (cairo triangulated
  fill), matching `draw(PCB_TEXT/TEXTBOX)`'s `font->IsOutline()` gate (no
  FreeType). Residual: at aa0 the i_triangle tessellation seams differ from
  KiCad's `CacheTriangulation`, so glyph interiors carry a few px on dense
  outline-font boards (tinytapeout / RoyalBlue54L-Feather); aa2 unaffected.
- **`PCB_DRAW_PANEL_GAL::SetHighContrastLayer`** (`draw_panel.rs`) — the
  high-contrast *layer set* population (the `SetTopLayer` half was already
  ported): active layer + (copper active) its pad/via/zone/netname/hole/
  DRC/overlay dependents + matching `LAYER_FOOTPRINTS_{FR,BK}`. Wired from
  `render.rs` only when contrast mode ≠ Normal (keeps every non-HC render —
  the whole M1 keystone — bit-identical). Lit up the `GetColor` dim/hide
  branch (previously skipped on an empty HC set): m2-hicontrast 0→18/20,
  m2-layers inner-HC 8→11/24.
- **Ratsnest visibility gate** (`draw_panel.rs sync_layers_visibility`):
  `LAYER_RATSNEST` follows `IsElementVisible(LAYER_RATSNEST)`
  (= `SetElementVisibility(LAYER_RATSNEST, m_ShowGlobalRatsnest)`,
  pcb_edit_frame.cpp:1643) rather than the C++ force-`true` — the rig never
  has an interactive local ratsnest, so element visibility is the sole gate;
  keeps ratsnest-off scenarios (all m1-basic) airwire-free.
- **Grid-origin `ORIGIN_VIEWITEM`** (`pcbui render.rs GridOriginItem`,
  CIRCLE_X, theme LAYER_GRID color) — `PCB_CONTROL::Reset`
  (pcb_control.cpp:103), the twin of the aux/place-origin marker.

## M2 (final): flipped-board-view text

- `pcb_painter.cpp draw(PCB_TEXT/PCB_TEXTBOX/PCB_DIMENSION_BASE)`: on a
  mirrored-X canvas (`GAL::IsFlippedX()`, set by `View::set_mirror` for the
  F9 flip-board action), **non-side-specific** text (layer ∉
  `LSET::SideSpecificMask()` = copper + front/back tech) is kept readable —
  its `m_Mirrored` is toggled. `PCB_TEXT` (9.0.2:2726) also shifts the anchor
  by the justify-signed, draw-rotated text-box width (`eda_text_get_text_box`)
  and strokes directly (bypassing the render cache); `PCB_TEXTBOX` (:2893)
  strokes at `GetDrawPos(true)`; `PCB_DIMENSION_BASE` (:3300) only toggles the
  mirror (centre-justified). Verified against m2-flip (interf_u dimension text,
  StickHub, trailcam_jlc).

## Not covered (out of M1/M2-wave-1 scope)

- OpenGL-specific paths (triangulation caches, shaders).
- Interactive overlays: selection/brightening *rendering flows* (the
  colors are ported, see above), router preview. (Static ratsnest lines
  are now ported — see M2 wave 2; the dynamic/local ratsnest and net
  highlighting remain interactive-only.)
- High-contrast per-item `isActive`/`hide` adjustments in `GetColor`
  (pads/vias not flashed on the primary layer) — the structural dim/hide
  is ported; the per-item switch belongs to the M2 high-contrast item.
- Hidden nets (`m_HiddenNets`, prl `board.hidden_nets`): the ratsnest
  drawing now honors them (`RatsnestViewItem` skips hidden netcodes); no
  rig scenario exercises a hidden net yet.
- Printing mode (`m_isPrinting` branches exist but are untested).
- Bitmap images (`PCB_REFERENCE_IMAGE`) drawing.
