# kicad-sch-plot coverage

Port of KiCad headless schematic plotting: `eeschema/sch_plotter.cpp` plus the
per-item `SCH_*::Plot` methods, driven by `kicad/cli/command_sch_export_plot.cpp`.

## CLI entry points (for the kicad-cli agent)

`kicad/cli/command_sch_export_plot.cpp` → maps onto this crate as:

| CLI                                  | Rust                                                     |
|--------------------------------------|----------------------------------------------------------|
| `sch export {svg,pdf,ps,dxf}`        | `SchPlotter::plot(PlotFormat::{Svg,Pdf,Post,Dxf}, opts)` |
| `--exclude-drawing-sheet`            | `SchPlotOpts::plot_drawing_sheet = false`               |
| `--no-background-color`              | `SchPlotOpts::use_background_color = false`             |
| `-b/--black-and-white`               | `SchPlotOpts::black_and_white = true`                   |
| `--pages A,B,…`                      | `SchPlotOpts::plot_pages`                               |
| `-t/--theme`                         | `SchPlotOpts::theme` (only the default theme is wired)  |
| `-o` (file or dir)                   | `SchPlotOpts::output_file` / `output_directory`         |
| DXF units                            | `SchPlotOpts::dxf_file_unit`                            |
| PNG dpi / antialias                  | `SchPlotOpts::png_dpi` / `png_antialias` (PNG not impl) |

`SchPlotter::load(root)` opens a `.kicad_sch` and resolves the full sheet
hierarchy through `kicad-sch-conn`.  `plot()` returns one `PlotOutput { path,
bytes }` per produced file: SVG/PS/DXF are one-per-sheet, PDF is a single
multi-page document.  Callers persist the bytes (the plotter writes into memory,
mirroring the rest of kicad-plot).

`HPGL` is removed in master and rejected by the CLI; it is intentionally
unsupported (`SchPlotError::Unsupported`).

## File-by-file status

| C++ source | Status | Notes |
|---|---|---|
| `sch_plotter.cpp` orchestration | **ported** | sheet-list build + page-number sort + page selection; per-format setup (PDF multi-page, SVG/PS/DXF per-sheet); page sizing (AUTO/A4/A); viewport (`schIUScale.IU_PER_MILS/10`); background fill; output-file naming with sheet-path separator sanitisation. |
| `command_sch_export_plot.cpp` | **ported (option mapping)** | `SchPlotOpts` mirrors `SCH_PLOT_OPTS`; HPGL rejected. |
| `builtin_color_themes.h` (sch subset) | **ported** | `theme.rs` — the default theme colours used headless. |
| `sch_line.cpp::Plot` | **ported** | wire/bus/graphic dash styles, default net-class widths (6 mil wire / 12 mil bus). PDF hyperlink popups not emitted (see gaps). |
| `sch_junction.cpp::Plot` | **ported (geometry)** | filled dot, effective diameter (`GetJunctionSize` default = 36 mil). Bus-vs-wire **colour** needs connectivity — see gaps. |
| `sch_no_connect.cpp::Plot` | **ported** | the diagonal X. |
| `sch_bus_entry.cpp::Plot` | **ported** | segment + dash style. |
| `sch_shape.cpp::Plot` | **partial** | segment/rect/circle/arc/poly/bezier geometry + solid/colour fills, applied through a coordinate `transform` closure (used for lib-symbol bodies). Hatch fills, dimming, ellipse(-arc), and the `aBodyStyle == -1` table-cell path are **not** ported. |
| `sch_screen.cpp::Plot` | **partial** | item classification + background/foreground/junction passes; symbols + rule areas now plotted in both passes. Symbol field/pin text over-plotting and the hop-over wire shaping (`m_plotHopOver`) are **not** ported. |
| `sch_symbol.cpp::Plot`, `lib_symbol.cpp::Plot` | **ported (geometry)** | `symbol.rs`: lib body graphics via the symbol `TRANSFORM` + `m_pos` offset (both background-fill and foreground passes), per-unit/body-style filtering. Symbol **field text** and lib **text** drawings (`LAYER_DEVICE`) deferred (text pipeline). DNP symbols are **skipped** (see below). |
| `sch_symbol.cpp::PlotDNP` | **deliberately omitted** | DNP symbols are not plotted at all (matches the 9.0.2 oracle, which omits DNP bodies; master plots body + cross). The cross needs `GetBodyBoundingBox`/`GetBodyAndPinsBoundingBox` (un-ported, text-extent dependent). |
| `sch_pin.cpp::PlotPinType` | **ported** | pin line + all `GRAPHIC_PINSHAPE` decorations (inverted/clock/falling-edge/input-low/output-low/nonlogic) + N.C. electrical-type cross. Orientation via `PinDrawOrient(transform)`; deco sizing via `m_PinSymbolSize`; hidden pins skipped. |
| `sch_pin.cpp::PlotPinTexts`, `SCH_PIN::Plot` text | **not ported** | pin name/number stroke text (needs the text-positioning pipeline). |
| `sch_field.cpp::Plot` | **not ported** | field text + intersheet-ref hyperlinks. |
| `sch_text.cpp::Plot`, `sch_textbox.cpp::Plot` | **not ported** | stroke text (the kicad-plot `text()`/`plot_text()` path is verified; wiring deferred). |
| `sch_label.cpp::Plot` (all 4 kinds, directive, intersheet refs) | **partial** | `SCH_HIERLABEL::CreateGraphicShape` outline (`items.rs`) ported and oracle-validated. Local/global/directive label graphic shapes and **all** label text + fields not yet wired (global/directive shapes need text-box width → font measurement). |
| `sch_sheet_pin.cpp::CreateGraphicShape` | **ported (shape)** | sheet-pin graphic outline (INPUT/OUTPUT icon swap). Sheet-pin text deferred. |
| `sch_table.cpp`, `sch_tablecell.cpp::Plot` | **not ported** | |
| `sch_sheet.cpp::Plot` | **partial** | sheet pins' graphic shapes ported; sheet rectangle/background, sheet fields and sheet-pin text not yet wired. |
| `sch_bitmap.cpp::Plot` | **not ported** | needs `REFERENCE_IMAGE::PlotImage`. |
| `sch_rule_area.cpp::Plot` | **ported** | `items.rs::plot_rule_area` — closed poly (first point re-appended) on `LAYER_RULE_AREAS`, background-fill + foreground passes. Oracle-validated. |
| `common_plot_functions.cpp::PlotDrawingSheet` | **stub** | see below. |

## Drawing sheet (`PlotDrawingSheet`)

`PlotDrawingSheet` delegates to `DS_DRAW_ITEM_LIST::BuildDrawItemsList`, which
expands the drawing-sheet **data model** into concrete draw items
(`common/drawing_sheet/ds_data_item.cpp` `SyncDrawItems`), performing
title-block text-var substitution and repeated-item expansion.  The kicad-wks
port ships the data model and per-item coordinate maths but **not** that
draw-item generation (explicitly stubbed in `kicad-wks/src/ds_data_item.rs`).

Decision: `drawing_sheet::plot_drawing_sheet` is a documented no-op so the
orchestration is fully wired; full support requires porting `SyncDrawItems`
additively into kicad-wks first.  The oracle path runs with
`--exclude-drawing-sheet`.

## Known gaps (summary)

1. **All stroke text** — pin name/number text, symbol field text, label/sheet
   text + fields, plain `SCH_TEXT`/`SCH_TEXTBOX`, and `SCH_TABLE` cells are not
   yet wired.  The plotter `plot_text()` + kicad-font stroke-glyph path is
   verified end-to-end; the blocker is the schematic text-*positioning* helpers
   (`GetShownText` var-resolution, `GetDrawPos`/`GetSchematicTextOffset`/
   `GetLinePositions`, symbol-field bounding-box centering) which live in
   kicad-sch and are not ported.  This is the single largest remaining chunk
   (text dominates the per-item path counts: pin-name `#006464`, pin-number
   `#A90000`, fields `#840084`, label text, symbol-reference text).
2. **DNP symbols** — not plotted (matches the 9.0.2 oracle).  Master plots the
   body + a cross-out marker; the marker needs the un-ported body bounding box.
3. **Connectivity-dependent colour/width** — bus junctions render with the
   wire (green) colour, and wire/bus widths use the *default* net-class rather
   than per-net resolution, because the connection graph is not run during
   plotting.  `kicad-sch-conn::ConnectionGraph::calculate` is available but not
   yet wired into the plot passes (also the prerequisite for net-name
   hyperlinks).
4. **Symbol-body arcs/ellipses under transform** — geometry is emitted but
   ellipse(-arc) and hatch fills are not; arcs go through `arc_3pt`.  No oracle
   extras were observed once DNP symbols were excluded, but exact arc
   tessellation under mirrors is not separately property-tested.
5. **Global / local / directive label graphic shapes** — only the hier-label /
   sheet-pin template outline is ported (global-label body length needs font
   measurement).
6. **`SCH_SHEET` rectangle / `SCH_BITMAP` / `SCH_TABLE` borders** — not wired.
7. **Drawing sheet** — no-op pending the kicad-wks `SyncDrawItems` draw-item
   port (above).  The drawing-sheet oracle path therefore confirms only that
   enabling the frame leaves the schematic-item geometry unchanged.
8. **PNG** — `createPNGFiles` not ported (the kicad-plot PNG backend exists).
9. **PDF metadata / hierarchical links / property popups** — `HyperlinkBox`/
   `HyperlinkMenu`/`Bookmark` are NOPs in the kicad-plot PDF backend, so these
   are not emitted (option flags plumbed).
10. **Themes** — only the built-in default theme; named themes fall back to it.

## Oracle verification

### Full-structural SVG oracle — `tests/oracle_svg.rs` (14 schematics)

Compares our SVG against `kicad-cli sch export svg` (9.0.2) across the 13
single-sheet demo pages + the 15-page hierarchy root, with
`--exclude-drawing-sheet --no-background-color`.

Every `<path>` is grouped by its **inherited** stroke colour (the SVG plotter
puts the colour on the `<path>` for symbol/pin geometry but on a wrapping `<g>`
for wires), and path data is normalised (command letters upper-cased, numbers
rounded — this cancels the `M x,y` vs `Mx y` formatting difference).

Assertions per schematic:

* **Wire `#009600`** — *exact* (no missing, no extra).  Fully ported,
  connectivity-independent.
* **Bus `#000084`, device/pin/sheet `#840000`, rule-area `#FF0000`,
  hier-label/sheet-pin `#725600`** — strict subset (`ours ⊆ oracle`, **zero
  extras**).  This proves our symbol-body + pin geometry, rule-area and label
  graphic shapes are byte-for-byte correct wherever we emit them; the
  "missing" remainder in each group is the deferred *text* glyphs.

The one exemption: the **hierarchy-root** page is exempt from the `#840000`
strict-subset check because its mechanical-spacer symbols
(`antmicroMechanicalParts:Spacer_*`) have a visible passive pin that 9.0.2 does
not plot but master does (a 9.0.2-vs-master per-item difference).  Wire parity
is still asserted for it.  (kicad-cli is also OOM-prone on that 15-page export
in this environment; `run_oracle` skips rather than fails if it produces no
output.)

#### Normalizations / whitelisted (volatile or deferred)

* `<title>` / wall-clock date — volatile, never compared.
* Text-colour groups (`#006464` pin names, `#A90000` pin numbers, `#840084`
  fields, `#0F0F0F` local-label text, `#0000C2` symbol-reference text) — the
  text renderers are deferred, so these groups are not asserted.
* `stroke:none` fill-only paths — fill tessellation differs between 9.0.2 and
  master; not asserted.
* DNP symbols — not plotted (see gaps), matching 9.0.2.

### PDF content-stream oracle — `tests/oracle_pdf.rs` (4 schematics)

Decompresses the FlateDecode page content streams of both our PDF and
`kicad-cli sch export pdf` (9.0.2), splits them into path sub-strings grouped by
the current `RG` stroke colour, normalises operands, and asserts the **wire**
sub-paths are a subset (zero extras) with ≥50 % overlap.

### Drawing-sheet path — `tests/oracle_drawing_sheet.rs` (3 schematics)

Runs the pipeline *without* `--exclude-drawing-sheet` (`plot_drawing_sheet =
true`).  Since the drawing-sheet renderer is a documented no-op, it asserts that
the schematic **wire** geometry is identical with the frame enabled (the
frame/title-block strokes are oracle-only `#840000`, not wire-coloured).

### Unit / smoke

`tests/items.rs` unit-tests each simple renderer against expected SVG geometry
without the oracle.  `tests/smoke.rs` exercises every format
(SVG/PS/DXF/PDF, single and multi-sheet).

### Test summary (exact)

```
items                 6 passed
oracle_drawing_sheet  3 passed
oracle_pdf            4 passed
oracle_svg           14 passed
smoke                 6 passed
lib (unit) / doc      0 tests
```

All `cargo test -p kicad-sch-plot` green; `cargo clippy -p kicad-sch-plot
--all-targets -- -D warnings` clean.  Temp oracle files are deleted per
schematic.
