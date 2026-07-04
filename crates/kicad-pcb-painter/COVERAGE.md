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

## Not covered (out of M1/M2-wave-1 scope)

- OpenGL-specific paths (triangulation caches, shaders).
- Interactive overlays: selection/brightening *rendering flows* (the
  colors are ported, see above), router preview, ratsnest lines (layer
  exists; no geometry emitted).
- High-contrast per-item `isActive`/`hide` adjustments in `GetColor`
  (pads/vias not flashed on the primary layer) — the structural dim/hide
  is ported; the per-item switch belongs to the M2 high-contrast item.
- Hidden nets (`m_HiddenNets`, prl `board.hidden_nets`) — only consumed by
  ratsnest drawing, which does not exist yet.
- Printing mode (`m_isPrinting` branches exist but are untested).
- Bitmap images (`PCB_REFERENCE_IMAGE`) drawing.
