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
| `sch_shape.cpp::Plot` | **partial** | segment/rect/circle/arc/poly/bezier geometry + solid/colour fills. Hatch fills, dimming, ellipse(-arc), and the `aBodyStyle == -1` table-cell path are **not** ported. |
| `sch_screen.cpp::Plot` | **partial** | item classification + background/foreground/junction passes. Symbol field/pin over-plotting on overlap, and the hop-over wire shaping (`m_plotHopOver`) are **not** ported. |
| `sch_symbol.cpp::Plot`, `lib_symbol.cpp::Plot`, `PlotDNP`, `PlotPins` | **not ported** | symbol body + transform + pins + DNP. |
| `sch_pin.cpp` (`PlotPinType`, `PlotPinTexts`, `Plot`) | **not ported** | pin shapes / electrical-type decorations / name+number text. |
| `sch_field.cpp::Plot` | **not ported** | field text + intersheet-ref hyperlinks. |
| `sch_text.cpp::Plot`, `sch_textbox.cpp::Plot` | **not ported** | stroke text (the kicad-plot `text()` path is verified; wiring deferred). |
| `sch_label.cpp::Plot` (all 4 kinds, directive, intersheet refs) | **not ported** | label shape (`CreateGraphicShape` / spin style) + text + fields. |
| `sch_table.cpp`, `sch_tablecell.cpp::Plot` | **not ported** | |
| `sch_sheet.cpp::Plot`, `sch_sheet_pin.cpp` | **not ported** | sheet rect/background, pins, fields, DNP. |
| `sch_bitmap.cpp::Plot` | **not ported** | needs `REFERENCE_IMAGE::PlotImage`. |
| `sch_rule_area.cpp::Plot` | **not ported** | (poly fill variant of `SCH_SHAPE`). |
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

1. **Symbols, pins, fields, labels, text, textbox, tables, sheets, bitmaps,
   rule areas** — item renderers not yet wired (the simple geometric items
   are).  These are the bulk of the remaining per-item `Plot` port.
2. **Connectivity-dependent colour/width** — bus junctions render with the
   wire (green) colour, and wire/bus widths use the *default* net-class rather
   than per-net resolution, because the connection graph is not run during
   plotting.  Resolving this requires wiring `kicad-sch-conn`'s connection
   graph (also the prerequisite for net-name hyperlinks).
3. **Drawing sheet** — no-op pending the kicad-wks draw-item port (above).
4. **PNG** — `createPNGFiles` not ported (the kicad-plot PNG backend exists;
   wiring deferred).
5. **PDF metadata / hierarchical links / property popups** — the option flags
   are plumbed but the hyperlink/bookmark emission is not wired.
6. **Themes** — only the built-in default theme is implemented; named themes
   fall back to it.

## Oracle verification

`tests/oracle_svg.rs` compares our SVG output against `kicad-cli sch export svg`
(9.0.2) across **14** corpus schematics (13 single-sheet demo pages + the
15-page `jetson-agx-thor-baseboard` hierarchy root), with
`--exclude-drawing-sheet --no-background-color`.

Because only wires are fully ported with no connectivity dependency, the
comparison restricts to the **wire colour group** (`#009600`) **open** polylines
and requires an *exact* match of every emitted `<path d=…>` (whitespace
normalised).  All 14 pass — this validates the full orchestration (sheet-list
build, multi-page iteration, page sizing, viewport, file naming) and the
`SCH_LINE::Plot` geometry end-to-end.

### Normalizations / whitelisted diff classes

* `<title>` (embeds file name + wall-clock date) — volatile, ignored.
* `inkscape` xmlns — master's SVG plotter emits it, 9.0.2 does not; header-only,
  ignored.
* Closed (`…Z`) paths inside the wire group — label / sheet-pin / bus-entry
  shapes, out of scope, ignored.
* Junction stroke outline: a `FILLED_SHAPE` circle with pen width 0 emits
  `stroke:none` here vs a hairline stroke in 9.0.2 (an SVG-plotter group-emit
  timing detail); the filled dot itself is identical. Benign, documented.

`tests/items.rs` unit-tests each ported renderer (wire/bus/no-connect/bus-entry/
junction + the background-pass no-op) against the expected SVG geometry without
the oracle.  `tests/smoke.rs` exercises every format (SVG/PS/DXF/PDF, single and
multi-sheet).
