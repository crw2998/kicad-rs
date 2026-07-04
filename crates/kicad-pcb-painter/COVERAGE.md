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

## Not covered (out of M1 scope)

- OpenGL-specific paths (triangulation caches, shaders).
- Interactive overlays: selection/brightening, router preview, ratsnest
  lines (layer exists; no geometry emitted).
- High-contrast *hidden* mode interactions with net colors beyond what the
  M1 scenarios exercise; net/netclass color overrides.
- Printing mode (`m_isPrinting` branches exist but are untested).
- Bitmap images (`PCB_REFERENCE_IMAGE`) drawing.
