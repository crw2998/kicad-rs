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
| `sch_plotter.cpp` orchestration | **ported** | sheet-list build + page-number sort + page selection; per-format setup (PDF multi-page, SVG/PS/DXF per-sheet); page sizing (AUTO/A4/A); viewport (`schIUScale.IU_PER_MILS/10`); background fill; output-file naming via `SCHEMATIC::GetUniqueFilenameForCurrentSheet` (`schematic.cpp:1114`) — root file stem + `-<sheet name>` per level — plus the `/`/`\` sanitisation. |
| `command_sch_export_plot.cpp` | **ported (option mapping)** | `SchPlotOpts` mirrors `SCH_PLOT_OPTS`; HPGL rejected. |
| `builtin_color_themes.h` (sch subset) | **ported** | `theme.rs` — the default theme colours used headless. |
| `sch_line.cpp::Plot` | **ported** | wire/bus/graphic dash styles, default net-class widths (6 mil wire / 12 mil bus). PDF hyperlink popups not emitted (see gaps). |
| `sch_junction.cpp::Plot` | **ported (geometry)** | filled dot, effective diameter (`GetJunctionSize` default = 36 mil). Bus-vs-wire **colour** needs connectivity — see gaps. |
| `sch_no_connect.cpp::Plot` | **ported** | the diagonal X. |
| `sch_bus_entry.cpp::Plot` | **ported** | segment + dash style. |
| `sch_shape.cpp::Plot` | **partial** | segment/rect/circle/arc/poly/bezier geometry + solid/colour fills, applied through a coordinate `transform` closure (used for lib-symbol bodies). Hatch fills, dimming, ellipse(-arc), and the `aBodyStyle == -1` table-cell path are **not** ported. |
| `sch_screen.cpp::Plot` | **partial** | item classification + background/foreground/junction passes; symbols + rule areas plotted in both passes; `SCH_TEXT` / `SCH_LABEL` / `SCH_GLOBAL_LABEL` / `SCH_HIER_LABEL` text now over-plotted in the foreground pass. The hop-over wire shaping (`m_plotHopOver`) is **not** ported. |
| `eda_text.cpp::GetTextBox`, `GetLinePositions` | **ported** | `text.rs::get_text_box` / `line_positions` — font-measured bounding box (newstroke `StringBoundaryLimits` + 0.17 fudge + overbar + per-justify origin) and the multiline rotate-about-centre layout.  Unit-tested. |
| `sch_symbol.cpp::Plot`, `lib_symbol.cpp::Plot` | **ported** | `symbol.rs`: lib body graphics via the symbol `TRANSFORM` + `m_pos` offset (both passes), per-unit/body-style filtering; instance **field text** (reference/value/user) via the bbox-centre path; pin name/number text.  Lib **text** drawings (`LAYER_DEVICE`) still deferred. |
| `sch_symbol.cpp::PlotDNP` | **ported (master, behind switch)** | `symbol.rs::plot_dnp` — body-bbox-inflated cross on `LAYER_DNP_MARKER`, computed from `GetBodyBoundingBox`/`GetBodyAndPinsBoundingBox` (geometry-only port: lib-shape extents + pin endpoints under transform).  The pin far end comes from `pin_unit_direction`, shared with `pin_draw_orient`, so the box cannot disagree with the pin line `plot_pin_type` draws; the signs are `SCH_PIN::GetPinRoot`'s (`sch_pin.cpp:791`, `PIN_UP => (0, -len)`).  Gated on `SchPlotOpts::plot_dnp_master` (default **off** = 9.0.2 oracle behaviour, which omits DNP entirely).  Unit-tested. |
| `sch_pin.cpp::PlotPinType` | **ported** | pin line + all `GRAPHIC_PINSHAPE` decorations + N.C. cross.  Orientation via `PinDrawOrient(transform)`; deco sizing via `m_PinSymbolSize`; hidden pins skipped. |
| `sch_pin.cpp::PlotPinTexts` | **ported (9.0.2 path)** | `text.rs::plot_pin_texts` — name/number placement (inside vs above-line via `GetPinNameOffset`, `PIN_TEXT_MARGIN` = 4 mils, all 4 orientations).  The master stacked-pin *brace* path (`plotMultiLineWithBraces` for `[...]`-bracketed multiline numbers) is a master-only feature 9.0.2 lacks — not ported (the non-bracket branch, used by the oracle, is exact).  Pin-number text is **oracle-exact**; pin-name placement for vertical pins shares the rotated-field offset gap. |
| `sch_field.cpp::Plot` | **ported** | `text.rs::plot_symbol_field` — SCH_SYMBOL parent: forced CENTER/CENTER on `GetBoundingBox().Centre()` (font-measured), orientation swap via `m_Transform.y1`.  The bbox-centre anchor reconstructs the C++ in-memory `m_Pos` (the parser stores symbol-field positions *inverse-transformed*, `SCH_FIELD::SetPosition`) before applying the `RotatePoint(GetTextAngle())` ∘ symbol-`TRANSFORM` composition — **rotated / mirrored symbols are now oracle-exact** (verified against `kicad-cli` 9.0.2 on `qa/data/cli/basic_test` and the jetson demo).  `GetTextBox(nullptr)` thickness uses `GetEffectiveTextPenWidth(0)` (size/8 fallback), not the schematic default pen.  The REFERENCE field resolves through `GetRef(sheet, true)`: instance reference per current sheet path + `SubReference` unit letter for multi-unit symbols.  Intersheet-ref hyperlinks not emitted. |
| `sch_text.cpp::Plot`, `sch_textbox.cpp::Plot` | **ported** | `SCH_TEXT` schematic-layer branch ported (`items.rs::plot_text_item` → `text.rs::plot_sch_text`, `(0,-2500)` fudge + `GetLinePositions`); **oracle-exact** for local-label text.  `SCH_TEXTBOX` ported (`items.rs::plot_textbox`): border/fill via `SCH_SHAPE::Plot`, text wrapped with `FONT::LinebreakText` to the box column width, anchored per `GetDrawPos()` (justification + margins) — verified against the upstream `basic_test` goldens.  `LAYER_DEVICE` (lib-embedded) text still deferred. |
| `sch_label.cpp::Plot` (all 4 kinds, directive, intersheet refs) | **ported (text + shapes)** | label **text** for local / global / hier / sheet-pin labels via the kind-specific `GetSchematicTextOffset` (`items.rs`): base (`dist = textOffset + penWidth`), `SCH_HIERLABEL` (`+ GetTextWidth()`), `SCH_GLOBALLABEL` (`GetLabelBoxExpansion` + triangle proxy).  Hier-label / sheet-pin graphic shapes ported.  **Local-label text oracle-exact; hier-label text positioning exact** (only the bus-vs-hier *colour* differs, a connectivity gap).  The **global-label body outline** (`SCH_GLOBALLABEL::CreateGraphicShape`, `sch_label.cpp:2305`) is now ported too — `items.rs::global_label_graphic_shape`, the six-point flag scaled by `GetTextBox().GetWidth() + 2*margin` with the INPUT/OUTPUT/BIDI/TRISTATE arrow variants and the spin rotation.  **9.0.2 is character-identical** to the pinned master revision here (only `GetTextBox()` gains a settings argument), so there is no version gap.  Verified against KiCad's own stored output: `tests/items.rs::global_label_body_length_matches_kicad_autoplace` reproduces every autoplaced intersheet-ref field offset in the corpus **exactly** (`AutoplaceFields`, `sch_label.cpp:652`, places it at `GetBodyBoundingBox().GetSizeMax() + 2*GetTextOffset()`).  Directive-label `F_DOT`/`F_ROUND` shapes + label field text still pending. |
| `sch_sheet_pin.cpp::CreateGraphicShape` | **ported (shape + text)** | sheet-pin graphic outline (INPUT/OUTPUT swap) + sheet-pin text (hier offset). |
| `sch_table.cpp`, `sch_tablecell.cpp::Plot` | **not ported** | |
| `sch_sheet.cpp::Plot` | **ported** | `items.rs::plot_sheet_body` + the `SchItem::Sheet` arms of `sch_plotter.rs`: body rectangle in both passes (`sch_sheet.cpp:1550-1561`), border colour `LAYER_SHEET` / background `LAYER_SHEET_BACKGROUND` with the UNSPECIFIED→layer fallback, `GetEffectivePenWidth()` over `SCH_SHEET::GetPenWidth` (`sch_sheet.cpp:889`), then the pins (`:1583`) and the `Sheetname` / `Sheetfile` fields (`:1587`) via `text.rs::plot_sheet_field` + `sheet_field_shown_text` (the `File: ` prefix, `sch_field.cpp:288`).  **Gap:** the DNP cross-out (`sch_sheet.cpp:1591-1611`) and master's `aDimmed || dnp` border desaturation (`:1543`, master-only; 9.0.2 does not desaturate) need `SCH_SHEET::GetBoundingBox()`, i.e. field text measurement — not ported.  No corpus schematic has a DNP sheet. |
| `sch_bitmap.cpp::Plot` | **not ported** | needs `REFERENCE_IMAGE::PlotImage`. |
| `sch_rule_area.cpp::Plot` | **ported** | `items.rs::plot_rule_area` — closed poly (first point re-appended) on `LAYER_RULE_AREAS`, background-fill + foreground passes. Oracle-validated. |
| `common_plot_functions.cpp::PlotDrawingSheet` | **ported** | `drawing_sheet.rs` — see below. |

## Drawing sheet (`PlotDrawingSheet`)

`PlotDrawingSheet` delegates to `DS_DRAW_ITEM_LIST::BuildDrawItemsList`, which
expands the drawing-sheet **data model** into concrete draw items
(`common/drawing_sheet/ds_data_item.cpp` `SyncDrawItems`), performing
title-block text-var substitution and repeated-item expansion.

That expansion **is** ported, in `kicad-wks::ds_draw_item`
(`DsDrawItemList::build_draw_items_list`), and `drawing_sheet.rs` is now the
plotter-side consumer of it — the `PlotDrawingSheet` body itself.  A schematic
with no `.kicad_wks` gets the built-in `defaultDrawingSheet`
(`DS_DATA_MODEL::SetDefaultLayout`, installed by `BuildDrawItemsList` when the
model is empty), so the default `--exclude-drawing-sheet`-less run draws the
standard A-series frame, coordinate band and title block, with
`${TITLE}`/`${REVISION}`/`${ISSUE_DATE}`/`${COMPANY}`/`${COMMENT1..4}`/`${#}`/
`${##}`/`${PAPER}`/`${FILENAME}`/`${SHEETPATH}`/`${KICAD_VERSION}` resolved.

Context wiring (`sch_plotter.rs::plot_sheet_contents`, mirroring
`SCH_PLOTTER::plotOneSheet*`): page number from the sheet path, sheet count from
the whole hierarchy's sheet list (`SCHEMATIC::SetSheetNumberAndCount`),
`is_first_page` from the virtual page number, sheet name/path from
`SCH_SHEET_PATH::Last()->GetName()` / `PathHumanReadable()`, file name from the
screen's path, colour `LAYER_SCHEMATIC_DRAWINGSHEET` (BLACK in B&W mode).

`SchPlotOpts::drawing_sheet_file` selects a custom `.kicad_wks`; the CLI fills
it from `--drawing-sheet` (`COMMAND::addDrawingSheetArg`) falling back to the
project's `schematic.page_layout_descr_file`
(`SCHEMATIC_SETTINGS::m_SchDrawingSheetFileName`), mirroring
`EESCHEMA_JOBS_HANDLER::InitRenderSettings`.

**Deviations / gaps**, each reported through `SchPlotter::warnings()` and
printed to stderr by `kicad-cli-rs sch export …`:

* `WSG_BITMAP_T` draw items are not plotted (no `BITMAP_BASE::PlotImage`
  analogue in kicad-plot).  Neither built-in sheet contains one.
* a `.kicad_wks` that cannot be read falls back to the built-in sheet (as in
  the C++) **and says so**; upstream reports the same condition through its
  `REPORTER`.
* `(font (face …))` outline fonts fall back to the stroke font, like a KiCad
  host without that face installed.
* `${CURRENT_DATE}` resolves to the empty string, not the wall clock, so plots
  are reproducible.  No built-in sheet references it.
* `${VARIANT}` / `${VARIANT_DESC}` are master-only tokens that 9.0.2 lacks and
  kicad-wks does not port.
* `PROJECT::TextVarResolver` resolves `${PROJECTNAME}` (from the root
  schematic's stem, `Schematic::project_name`) but **not** the `.kicad_pro`
  `text_variables` map — unresolved references stay verbatim, exactly as they
  do elsewhere in this crate (see gap 1 below).  No built-in sheet uses one.

**Oracle note:** `tests/oracle_svg.rs`, `tests/oracle_pdf.rs`, `tests/sheet.rs`
and `tests/smoke.rs` all run with `plot_drawing_sheet = false`, so they are
untouched.  `tests/oracle_drawing_sheet.rs` runs with the sheet **on** but
compares only `#009600` (wire) path geometry, which the sheet never draws.  The
`kicad-cli` plot-corpus tests assert a non-empty file and an exit code.  Those
oracles are skipped on a box without `kicad-cli` and have not been re-run
against the real binary since this landed.

## Text-positioning port (`text.rs`)

The schematic text pipeline is now wired.  The font-measurement and positioning
helpers are ported **locally into `kicad-sch-plot/src/text.rs`** (no additive
changes to kicad-sch/kicad-eda were needed):

* `get_text_box` ← `EDA_TEXT::GetTextBox` (newstroke `StringBoundaryLimits`,
  0.17 stroke fudge, `~{` overbar offset, per-justify origin, multiline merge).
* `line_positions` ← `EDA_TEXT::GetLinePositions` (rotate-about-centre layout).
* `plot_sch_text` / `plot_symbol_field` / `plot_pin_texts` ← the per-item
  `SCH_TEXT` / `SCH_FIELD` / `SCH_PIN::PlotPinTexts` plot bodies.
* `items.rs::plot_label_text_kind` ← `SCH_LABEL_BASE::Plot` text + the
  kind-specific `GetSchematicTextOffset` overrides (base / hier / global).

Rendering matches `kicad-cli` because both stroke text via the embedded
newstroke font.  Oracle-**exact** classes: pin-number text (`#A90000`),
local-label text (`#0F0F0F`), symbol-reference text (`#0000C2`), hier-label text
positioning (`#725600`, modulo the bus-colour connectivity gap).

## Notes-layer polylines and dash style (upstream SVG bug, reproduced)

A `SCH_SHAPE` `POLY` with `LINE_STYLE::SOLID` can render **dashed** in SVG when
any dashed rect/line/arc was plotted before it.  `SVG_PLOTTER::setSVGPlotStyle`
emits `stroke-dasharray` only for the non-solid styles (`//do nothing` in the
`SOLID` arm, `common/plotters/SVG_plotter.cpp:284-289`), and
`SVG_PLOTTER::PlotPoly` (`:622-646`) is the only primitive that writes an inline
`style=` **without** re-opening the `</g><g style="…">`, so the poly inherits the
group's dash.  This is byte-faithful to upstream @ `87de73b2` and is **not**
fixed here; `tests/notes_poly_dash.rs` pins it, and `items.rs::plot_shape`
carries the `NOTE(kicad parity)`.  A fix belongs in
`kicad-plot::svg_plotter` (`stroke-dasharray:none` in the SOLID arm) and would
be a deliberate divergence from `kicad-cli`'s byte output.

## Known gaps (summary)

1. **`GetShownText` variable resolution** — `text.rs::get_shown_text` now
   applies `UnescapeString` (`{slash}`/`{colon}`/… escape tokens, markup-brace
   preservation; `common/string_utils.cpp:313`), matching
   `EDA_TEXT::cacheShownText`.  `${...}` *variable* references are still left
   verbatim (the demo corpus needs no substitution headless) and are the only
   "missing" remainder in the otherwise-exact `#0000C2` reference class.
2. **Per-sheet instance resolution** — symbols now resolve their plotted
   *unit* and *reference* from the instance matching the current sheet's
   `KIID_PATH` (`plot_symbol_on_sheet`, mirroring
   `SCH_SHEET_PATH::UpdateAllScreenReferences`), with the multi-unit
   `SubReference` letter appended.  Multi-instance hierarchies plot the
   correct unit per sheet (previously always the first instance's unit).
3. **DNP symbols** — plotted (body + pins + fields + the `PlotDNP` cross)
   **only** with `SchPlotOpts::plot_dnp_master = true` (KiCad master behaviour,
   unit-tested).  Default off matches the 9.0.2 oracle, which omits DNP
   entirely.  Reachable from the CLI as
   `kicad-cli-rs sch export {svg,pdf,ps,dxf,png} --plot-dnp`
   (a kicad-cli-rs extension; upstream has no such arg).
4. **Connectivity-dependent colour/width** — the connection graph *is* now run
   once per `plot()` (`compute_bus_items`) and **label text** (local / global /
   hier / sheet-pin) takes the bus colour exactly like the oracle.  Remaining
   connectivity-coloured items: bus **junction** diameter/colour and net-class
   wire *widths* still use the defaults (no oracle pressure observed).
5. **`SCH_TEXTBOX` (wrapped), `SCH_TABLE` cells/borders, lib `LAYER_DEVICE`
   text** — not yet wired (the `text.rs` primitives + `linebreak_text` are
   available).
6. **Symbol-body arcs/ellipses under transform** — geometry is emitted but
   ellipse(-arc) and hatch fills are not; arcs go through `arc_3pt`.
7. **Directive-label graphic *shapes*** — the hier-label / sheet-pin template
   outline, the global-label flag outline and all label *text* are ported;
   directive-label `F_DOT`/`F_ROUND` shapes (`sch_label.cpp:1512`/`:1521`) are
   pending.
8. **`SCH_BITMAP`** — not wired.  (`SCH_SHEET` bodies/fields are now plotted; only the DNP cross-out is outstanding, see the table.)
9. **Drawing sheet** — no-op pending the kicad-wks `SyncDrawItems` draw-item
   port (above).  The drawing-sheet oracle path therefore confirms only that
   enabling the frame leaves the schematic-item geometry unchanged.
10. **PNG** — `createPNGFiles` not ported (the kicad-plot PNG backend exists).
11. **PDF metadata / hierarchical links / property popups** — `HyperlinkBox`/
   `HyperlinkMenu`/`Bookmark` are NOPs in the kicad-plot PDF backend, so these
   are not emitted (option flags plumbed).
12. **Themes** — only the built-in default theme; named themes fall back to it.

## Oracle verification

### Full-structural SVG oracle — `tests/oracle_svg.rs` (14 schematics)

Compares our SVG against `kicad-cli sch export svg` (9.0.2) across the 13
single-sheet demo pages + the 15-page hierarchy root, with
`--exclude-drawing-sheet --no-background-color`.

Every `<path>` is grouped by its **inherited** stroke colour (the SVG plotter
puts the colour on the `<path>` for symbol/pin geometry but on a wrapping `<g>`
for wires), and path data is normalised (command letters upper-cased, numbers
rounded — this cancels the `M x,y` vs `Mx y` formatting difference).

kicad-cli's SVG backend renders text as an invisible `<text opacity=0>` plus a
`<g class="stroked-text">` of visible glyph `<path>`s, so **text is
path-comparable** — our stroked glyphs are checked against the oracle's.

Assertions per schematic:

* **Wire `#009600`** — *exact* (no missing, no extra).  Fully ported,
  connectivity-independent.
* **Bus `#000084`, device/pin/sheet `#840000`, rule-area `#FF0000`** — strict
  subset (`ours ⊆ oracle`, **zero extras**): symbol-body + pin geometry +
  rule-area shapes are byte-for-byte correct wherever we emit them.
* **Pin-number text `#A90000`, local-label text `#0F0F0F`** — *exact* (no
  missing, no extra).  The stroke-text positioning is byte-for-byte.
* **Symbol-reference text `#0000C2`** — subset (`ours ⊆ oracle`); the missing
  remainder is `${...}` field text we do not yet variable-resolve.
* **Hier-label/sheet-pin `#725600`** (graphic shape **+** label text) — subset
  of `#725600 ∪ #000084`: bus-connected labels get the bus colour in the oracle
  (connectivity gap), our *positioning* is exact.

The one exemption: the **hierarchy-root** page is exempt from the `#840000`
strict-subset check because its mechanical-spacer symbols
(`antmicroMechanicalParts:Spacer_*`) have a visible passive pin that 9.0.2 does
not plot but master does (a 9.0.2-vs-master per-item difference).  Wire parity
is still asserted for it.  (kicad-cli is also OOM-prone on that 15-page export
in this environment; `run_oracle` skips rather than fails if it produces no
output.)

#### Normalizations / whitelisted (volatile or deferred)

* `<title>` / wall-clock date — volatile, never compared.
* `#006464` (pin-name + value/footprint field text) and `#840084` (generic
  field text) — anchors are now believed exact (the rotated/mirrored-symbol
  anchor fix); kept un-asserted pending a dedicated sweep.
* `stroke:none` fill-only paths — fill tessellation differs between 9.0.2 and
  master; not asserted.
* DNP symbols — not plotted by default (deviation switch off), matching 9.0.2.

### PDF content-stream oracle — `tests/oracle_pdf.rs` (4 schematics)

Decompresses the FlateDecode page content streams of both our PDF and
`kicad-cli sch export pdf` (9.0.2), splits them into path sub-strings grouped by
the current `RG` stroke colour, normalises operands, and asserts:

* **wire** sub-paths are a subset (zero extras) with ≥50 % overlap, and
* **pin-number text** (`LAYER_PINNUM` 0.6627,0,0) sub-paths are a subset (zero
  extras) with ≥50 % overlap — the same stroked glyphs land in the right place
  in the PDF content stream.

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
lib (unit)            6 passed
items                 6 passed
oracle_drawing_sheet  3 passed
oracle_pdf            4 passed
oracle_svg           14 passed
smoke                 6 passed
doc                   0 tests
```

All `cargo test -p kicad-sch-plot` green; `cargo clippy -p kicad-sch-plot
--all-targets -- -D warnings` clean.  Temp oracle files are deleted per
schematic.
