# kicad-pcb-plot coverage

C++ source of truth: `pcbnew/pcb_plotter.cpp`, `pcbnew/plot_board_layers.cpp`,
`pcbnew/plot_brditems_plotter.cpp`, `pcbnew/pcbplot.cpp/.h` (KiCad master),
plus the per-item helpers those files call (`pad.cpp`, `pcb_track.cpp`,
`pcb_shape.cpp`, `pcb_textbox.cpp`, `pcb_dimension.cpp`, `footprint.cpp`,
`board.cpp`, `common/stroke_params.cpp`, `common/string_utils.cpp`,
`common/common.cpp`, `common/title_block.cpp`,
`common/settings/builtin_color_themes.h`).

Byte-parity oracle: C++ `kicad-cli` **9.0.2**. Where master (the ported
source) deliberately differs from 9.0.2, the diff class is whitelisted below
with a one-line justification.

## Entry points (for the kicad-cli / jobset agents)

| C++ flow | Rust entry point |
|---|---|
| `PCB_PLOTTER::Plot` — single/multi file SVG/PDF/DXF/PS/Gerber export incl. PDF multi-page (`m_PDFSingle`), DXF multi-layer single file, SVG fit-page-to-board, per-format file naming | `pcb_plotter::PcbPlotter::plot(output_path, layers, common_layers, use_gerber_file_extensions, output_path_is_single, layer_name, sheet_name, sheet_path) -> Vec<PlotOutput>` (in-memory bytes + full path/name; `write_outputs` persists) |
| `PCBNEW_JOBS_HANDLER::JobExportGerbers` — `kicad-cli pcb export gerbers` multi-file loop (UIOrder iteration, Protel extensions, per-layer plot sequence) | `pcb_plotter::plot_gerbers_job(board, opts, layers, common_layers, output_path, colors, generator_version)` |
| `PCB_PLOTTER::PlotJobToPlotOpts` (Gerber subset: drill marks off, X2, netlist attributes, precision) | `pcb_plotter::apply_gerber_job_to_plot_opts` |
| `PCB_PLOTTER::BuildPlotFileName` | `pcb_plotter::build_plot_file_name` |
| `StartPlotBoard` | `plot_board_layers::start_plot_board` |
| `PlotBoardLayers` / `PlotOneBoardLayer` / `PlotStandardLayer` / `PlotLayerOutlines` | `plot_board_layers::{plot_board_layers, plot_one_board_layer, plot_standard_layer, plot_layer_outlines}` |
| `PlotInteractiveLayer` (PDF popups/bookmarks) | `plot_board_layers::plot_interactive_layer` |
| `BRDITEMS_PLOTTER` | `brditems_plotter::BrdItemsPlotter` |
| `GetGerberProtelExtension`, `AddGerberX2Header/Attribute`, file function/polarity | `pcbplot::*` |
| `COLOR_SETTINGS` builtin "KiCad Default" theme | `color_settings::ColorSettings::default_theme()` (replaceable; CLI `--theme` would need its own table) |

Notes for the CLI agent:
* Plotters write in memory; `PlotOutput { path, file_name, layer, bytes }`.
* `PcbPlotter.generator_version` feeds `%TF.GenerationSoftware` (pass the
  app version string; tests use "9.0.2").
* The **Gerber job file** (`GERBER_JOBFILE_WRITER`, `-job.gbrjob`) is NOT
  produced by this crate (`create_gerber_job_file` is carried in the options
  for the jobset agent).
* kicad-cli 9.0.2 defaults observed: gerbers = X2 on, netlist attrs on,
  Protel extensions on, precision 6, drill marks off, layers =
  `board.enabled_layers().seq_stackup_for_plotting()`, iterated in
  `Lset::ui_order()`; svg/pdf/dxf single-mode defaults are mirrored in
  `tests/oracle_kicad_cli.rs::single_plot_opts`.

## File / class map

| C++ | Rust module | Status |
|---|---|---|
| `pcb_plotter.cpp` `PCB_PLOTTER::Plot` | `pcb_plotter.rs` | Ported: layer sequencing (`getPlotSequence`), copper-layer skipping, single-vs-multi output, PDF multi-page (`ClosePage`/`StartPage` + `setupPlotterNewPDFPage` viewport reinit), DXF multi-layer single file, SVG fit-page-to-board (board outline preferred, falls back to item bbox), file naming incl. Protel extensions. Reporter/wxSafeYield/jobfile-writer omitted (no GUI; job file is jobset scope). `PlotJobToPlotOpts`: Gerber subset ported (`apply_gerber_job_to_plot_opts`); the other formats' mappings are documented in the tests/example and left to the CLI agent (they are plain field assignments). PNG not supported (kicad-plot has no PNG backend). |
| `plot_board_layers.cpp` `PlotBoardLayers`, `PlotOneBoardLayer`, `PlotLayer`, `PlotSolderMaskLayer` (min-width pipeline), `PlotClippedSilkLayer`, `PlotPolySet`, `PlotStandardLayer`, `PlotLayerOutlines`, `PlotInteractiveLayer`, `initializePlotter`, `FillNegativeKnockout`, `plotPdfBackground`, `StartPlotBoard`, `GenerateLayerPoly` | `plot_board_layers.rs`, `layer_polys.rs` | Ported, including: per-pad-per-layer plotting over `SeqStackupForPlotting`, the pad margin/shape mutations for every PAD_SHAPE (incl. the trapezoid/chamfer/custom dummy-pad polygon paths and the clamp rules), NPTH skip rule, via tenting/flashing per layer, track/arc plotting (`PCB_ARC` center/angle math), zone stored-fill plotting with insulated-island separation, DNP crossout (courtyard via `ConvertOutlineToPolygon`), negative plots, A4/auto-scale viewport math, aux origin, gerber X2 header wiring, mask min-width `SHAPE_POLY_SET` pipeline (`GenerateLayerPoly` + inflate/deflate + exact-poly add-back), subtract-mask-from-silk (both the gerber negative-polarity trick and the clipped-silk boolean path). |
| `plot_brditems_plotter.cpp` `BRDITEMS_PLOTTER` (all `Plot*`) | `brditems_plotter.rs` | Ported: `PlotPad` (full GBR_METADATA aperture/net attributes incl. external-layer rules), `PlotPadNumber`, `PlotFootprintTextItems` (REFERENCE/VALUE visibility/DNP rules, `${REFERENCE}`/`${VALUE}` gating, knockout, strikeout), `PlotFootprintGraphicItems`, `PlotBoardGraphicItem`, `PlotDimension` (all 5 dimension types via `dimension_shapes.rs`), `PlotPcbTarget`, `PlotText` (knockout via TransformTextToPolySet, multiline via `EDA_TEXT::GetLinePositions`, var resolution), `PlotZone` (gerber regions + DXF mode), `PlotShape` (all SHAPE_T incl. dashed/dotted strokes via `STROKE_PARAMS::Stroke` port, solder-mask expanded copper shapes, negative-margin deflate, gerber `PlotPolyAsRegion`), `PlotTableBorders` (cell-rect derived), `PlotDrillMarks`/`plotOneDrillMark` (small/full, white-knockout color logic, post-pass ordering). |
| `pcbplot.cpp` | `pcbplot.rs` | Ported: Protel extensions, `GetGerberFileFunctionAttribute`, `GetGerberFilePolarityAttribute`, `AddGerberX2Header/Attribute` (ProjectId GUID, SameCoordinates key, revision text-var expansion, X1 structured-comment mode). |
| `pad.cpp` `ShapePos`, `GetRoundRectCornerRadius`/`SetRoundRectCornerRadius`, `FlashLayer`, `GetSolderMaskExpansion`, `GetSolderPasteMargin`, `MergePrimitivesAsPolygon`; `pcb_track.cpp` `IsTented`, `GetLayerSet`, `IsOnLayer`, `FlashLayer`, `GetSolderMaskExpansion`, `GetDrillValue`; `pcb_shape.cpp` `GetLayerSet`, `GetSolderMaskExpansion` | `item_helpers.rs`, `brditems_plotter.rs` | Ported. DRC-rule constraint branches (`SOLDER_MASK_EXPANSION_CONSTRAINT` etc. from custom rules files) omitted — project-side data. `GetDrillValue` netclass fallback uses the stock NETCLASS defaults (0.3/0.1 mm) — netclasses live in `.kicad_pro`. |
| `pcb_dimension.cpp` `updateGeometry` ×5, `CollectKnockedOutSegments`, `segPoly/CircleIntersection`, `drawAnArrow` | `dimension_shapes.rs` | Ported (mirrors the audited kicad-zone-filler implementation, with two fixes vs. that copy: knocked-out segment endpoint order `SEG(*endpointB, aSeg.B)` and the missing `containsB` term — both verified byte-exact against the oracle). |
| `pcb_textbox.cpp` `GetDrawPos`, `GetShownText` (LinebreakText wrap); `eda_shape.cpp` `GetCornersInSequence` | `brditems_plotter.rs` | Ported (cardinal-angle corners; non-cardinal text boxes use the poly bbox). |
| `common/string_utils.cpp` `UnescapeString`, `PrintableCharCount`; `common/common.cpp` `ExpandTextVars`; `board.cpp`/`footprint.cpp` `ResolveTextVar`; `title_block.cpp` `TextVarResolver` | `text_resolver.rs`, `brditems_plotter.rs` | Ported from **9.0.2** (first `}` ends a token, one expansion pass, `m_ResolveTextRecursionDepth` 3, KIID-only cross references, footprint fields resolve to raw `GetFieldText`, `${LAYER}` of the text itself). Project `PROJECTNAME`/`CURRENT_DATE`/text variables resolve through `Board::project` when a host associates a project (the title block expands through it like `TITLE_BLOCK::TextVarResolver`); `CURRENT_DATE` uses the UTC date. Master-only `\${}` escape markers and `@{}` EXPRESSION_EVALUATOR are not ported. |
| `common/stroke_params.cpp` `STROKE_PARAMS::Stroke` | `brditems_plotter.rs::stroke_owned_shape` | Ported for SEGMENT/ARC (+ RECT/POLY/CIRCLE decomposition via `make_effective_shapes`); SH_ELLIPSE arm omitted (master-only shape). |
| `board.cpp` `ConvertBrdLayerToPolygonalContours`, `ComputeBoundingBox` | `layer_polys.rs`, `plot_board_layers.rs` | Ported / approximated: `ComputeBoundingBox` is an item-bbox union (used only for autoscale/negative/A4/SVG-fit modes). |
| `builtin_color_themes.h` (board section) | `color_settings.rs` | Ported (KiCad Default theme; DNP marker, background, drawing-sheet colors). |
| `common_plot_functions.cpp` `PlotDrawingSheet` | — | **Not ported**: kicad-wks has no DS painter yet. `plot_drawing_sheet=true` re-initializes the viewport like the C++ but draws no frame. kicad-cli gerber/pdf/dxf default this off (`--include-border-title` opt-in); SVG comparisons pass `--exclude-drawing-sheet`. |
| `PCB_BARCODE`, `PCB_POINT`, ellipse shapes, `EDA_SHAPE::GetHatching` (hatched fills) | — | **Not ported** (master-only items, not in the 9.0 file format; hatched-fill shapes plot outline+solid-fill rules only). |
| `PlotInteractiveLayer` bboxes | `plot_board_layers.rs` | Footprint bounding boxes are approximated from item polygons (affects PDF popup/bookmark rectangles only; `HyperlinkMenu` is a NOP in kicad-plot's PDF backend anyway). |

## Verification — `kicad-cli` 9.0.2 byte parity

`tests/oracle_kicad_cli.rs`; run with `cargo test -p kicad-pcb-plot -- --test-threads=1`.

### Gerber (priority format)

22 corpus boards (qa + demos, all loadable by 9.0.2, incl. zones, custom
pads, knockout/mirrored text, text boxes, dimensions, dashed graphics,
groups, DNP fab handling):

```
gerber parity: 491 files, 489 byte-exact (normalized), 2 semantic-whitelisted
```

Normalizations (each applied identically to both sides; everything else is
byte-compared):

| ID | Normalization | Justification (9.0.2 vs master) |
|---|---|---|
| N-1 | `%TF.CreationDate`, `TF.GenerationSoftware` version, `G04 Created by KiCad (...) date ...` | volatile date / version stamps |
| ~~WL-1~~ | retired | the plotter now follows 9.0.2 `GERBER_PLOTTER::Thick*`: `SetCurrentLineWidth` (aperture select) before `formatNetAttribute`. Without WL-1 the baseline (master order) matched 395/491 files; the 9.0.2 order matches 489/491. |
| ~~WL-2~~ | retired | `kicad-math` rotates boolean-op output rings to Clipper2's start (successor of the top-most vertex), so custom-pad `%AMFreePolyN*` macros match 9.0.2 verbatim on the whole corpus |
| WL-3 | G36/G37 region vertex cycles: canonical start, duplicate/collinear vertices dropped | now needed only by `issue10906-F_Mask.gts` (degenerate fracture remnants 9.0.2 leaves on a region edge) |
| WL-4 | closed stroked polylines: canonical cycle rotation + direction | `PlotShape` follows 9.0.2 (simplify + fracture, then one region/outline per polygon), but the boolean engine (i_overlay vs Clipper2) starts the fractured cycle at another vertex; a closed pen path draws identically either way |

Per-file semantic fallback (polygon-coverage XOR area, everything outside
REGION/PATH lines still byte-compared):

| Board / file | Tolerance | Justification |
|---|---|---|
| `issue5990` `-F_Silkscreen.gto` | 1e-6 mm² | knockout-text fracture bridges are boolean-engine specific; coverage identical |
| `notched_zones` `-F_Mask.gts` | 0.02 mm² | mask openings are merged by polygon booleans (mask min width): i_overlay vs Clipper2 place arc vertices / region starts differently. (Roundrect mask sizing follows 9.0.2 — radius ratio kept, not master's issue-24327 radius — and `tests/qa_ports.rs` asserts the 9.0.2 radius.) |

### SVG (4 boards, `--mode-single -l F.Cu --exclude-drawing-sheet`)

Structural comparison (`svg_structural_parity_vs_kicad_cli`): every drawing
element (`path`/`circle`/`rect`/`polyline`/`text`) with its full attribute
set and inherited `<g>` style/transform context must match in order.
Whitelist: 9.0.2 opens a new `<g>` per object block while master coalesces
consecutive identical groups (flattened away); the root `xmlns:inkscape`
declaration and `<title>` date format are master-side additions. 4/4 boards
pass.

### PDF (4 boards, `--mode-single -l F.Cu`)

Path-geometry comparison (`pdf_path_geometry_parity_vs_kicad_cli`): the
decoded content streams' path-construction operators (`m`/`l`/`c`/`re`)
must match in order, numerically within the precision of master's
`encodeDoubleForPlotter` (6 significant digits, ±half ULP).
Whitelist: WL-PDF-1 — 9.0.2 emits invisible phantom searchable text
(`BT…3 Tr…ET`), master's PDF backend strokes text only (kicad-plot port
decision, Phase 1); WL-PDF-2 — coordinate encoding `%f` (9.0.2) vs 6
significant digits (master); WL-PDF-3 — master's `PlotPoly(SHAPE_LINE_CHAIN)`
emits both endpoints of every segment (duplicate interior vertices,
`PDF_plotter.cpp` master), collapsed on both sides; painting-operator
formatting (`b` vs `h f`, pen-width re-emission order) excluded from the
geometry comparison. 4/4 boards pass.

### DXF

**Whitelisted format-level divergence**: master rewrote the DXF backend to
an AC1018 skeleton with handles/OBJECTS sections, named layers, native ARC
entities and inner/outer `ThickCircle` outlines; 9.0.2 emitted the legacy
minimal DXF (color-named layers, polygonized arcs, single-circle holes).
kicad-plot's DXF backend is the master port (snapshot-verified there), so
file-level comparison vs 9.0.2 is not meaningful; the shared geometry
pipeline is the same one verified byte-exact through Gerber. DXF is covered
by `dxf_and_ps_smoke` (valid skeleton, entity presence, no drill flashes on
Edge.Cuts — issue #24416, regression test ported).

### PS

kicad-cli 9.0.2 has **no** `pcb export ps` command, so no oracle exists; PS
output is covered by the DSC/structure smoke test here plus kicad-plot's
primitive-level PS verification (Phase 1).

### Ported C++ unit tests

* `qa/tests/pcbnew/test_plot_pad_mask.cpp` → `tests/qa_ports.rs`
  (`round_rect_mask_matches_inflated_outline`,
  `round_rect_gerber_mask_aperture_has_correct_radius`).
* `qa/tests/pcbnew/test_plot_edge_cuts_drill_marks.cpp` → `tests/qa_ports.rs`
  (`no_drill_flashes_on_edge_cuts`).

## Semantic deviations / known gaps

* **Drawing sheet** (`PlotDrawingSheet`) not rendered (no kicad-wks painter).
* **Connectivity-dependent `FlashLayer`** (`REMOVE`/`REMOVE_EXCEPT_START_END`
  unconnected-layer modes on inner layers): the C++ asks
  `GetConnectivity()->IsConnectedOnLayer`; this port exposes a
  `FlashQuery` hook and defaults to "flash" without one. None of the corpus
  boards use these modes.
* **Custom DRC-rule constraints** (mask/paste margins from `.kicad_dru`)
  are not evaluated (project-side).
* **Netclasses** (`.kicad_pro`) are not resolved: `GetDrillValue` falls back
  to the stock 0.3 mm / 0.1 mm netclass defaults for vias without an
  explicit drill, and `${NET_CLASS(...)}` resolves to "".
* **`DISABLE_ARC_RADIUS_CORRECTION`** is not replicated inside
  `GenerateLayerPoly` (only relevant when `solder_mask_min_width != 0`,
  which no modern board sets; the min-width pipeline itself is ported).
* `BOARD::ComputeBoundingBox` and footprint bounding boxes are item-union
  approximations (used only by autoscale/negative/A4/SVG-fit and PDF
  bookmark rectangles).
* `PCB_TABLE::DrawBorders` is reconstructed from the cell rectangles
  (covers external border + row/column separators; header-separator stroke
  uses the same separator stroke).
* Rectangle shapes with `corner_radius == 0` and non-negative margins are
  plotted with the raw `GetRectCorners()` vertex order (9.0.2-compatible,
  byte-verified); master's normalized `SHAPE_RECT::Outline()` ordering is
  used for the master-only rounded/shrunken cases.
* Text plotted with outline (TTF) fonts falls back to the stroke font
  (kicad-font has no outline fonts) — same note as the other phases.
* `${LAYER}` resolves for footprint texts (the footprint resolver); plain
  board texts do not resolve `${LAYER}` (the C++ resolves it to the text's
  layer name).
* Fix applied to **kicad-plot** during this phase (kept its tests green):
  glyph stroke points are converted to IU with the C++ `VECTOR2I(VECTOR2D)`
  casting constructor (truncation), not `KiROUND`
  (`plotter.rs::draw_text_with_font`); this was required for gerber
  byte-parity of every stroked text.
