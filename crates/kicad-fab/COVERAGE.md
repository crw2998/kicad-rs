# kicad-fab coverage

Fabrication-output exporters ported from `pcbnew/exporters/`. Each Rust module
mirrors a C++ source file. Writers return their output as in-memory
`String`/`Vec<u8>`; the CLI layer persists them.

## C++ source → Rust module map

| C++ file | Rust module | Status |
|---|---|---|
| `gendrill_writer_base.{h,cpp}` | `gendrill_writer_base.rs` | Ported: hole/tool-list build, layer-pair enumeration, `.FileFunction` attribute, file naming, drill report. Drill **map** plotting (`genDrillMapFile`) is **deferred** — see below. Backdrill / IPC-4761 protection / post-machining branches omitted (not represented in the board model / not exercised by the CLI corpus). |
| `gendrill_excellon_writer.{h,cpp}` | `gendrill_excellon_writer.rs` | Ported: full Excellon NC drill file (header, units/zero-format/origin/mirror/minimal-header/merge options, tool table with `TA.AperFunction` comments, round + oblong holes in route-mode G00/M15/G01/M16 and canned-slot G85 mode). |
| `gendrill_gerber_writer.{h,cpp}` | `gendrill_gerber_writer.rs` | Ported: Gerber X2 drill files via `kicad-plot`'s `GerberPlotter` (FlashPadCircle for round, routed `ThickSegment` for oblong), X2 header (`AddGerberX2Header` ported locally), per-aperture attributes. IPC-4761 via-protection files (`createProtectionFile`) **omitted** (no such features in the corpus / board model). |
| `place_file_exporter.{h,cpp}` | `place_file_exporter.rs` | Ported: `GenPositionData` ASCII + CSV (units, front/back/both, smd-only / exclude-TH / exclude-DNP / exclude-BOM, negate-bottom-X, drill/place-file origin, column alignment). `GenReportData` (`.rpt`) not exercised by the CLI pos path → omitted. |
| `gerber_placefile_writer.{h,cpp}` (`PLACEFILE_GERBER_WRITER`) | — | **Deferred** (gerber pos flavour). See sizing note. |
| `export_d356.{h,cpp}` | `export_d356.rs` | Ported in full: pad + via test-point records, access codes, soldermask codes, via tenting, net-name canonicalization/truncation/uniquification, record formatting. |
| `export_gencad_writer.{h,cpp}` | — | **Deferred** (large, deep geometry deps). See sizing note. |
| IPC-2581 / ODB++ | — | **Deferred** (not exercised by the CLI pytest suite). See sizing note. |

## CLI entry points (for the kicad-cli agent)

- Excellon drill: `ExcellonWriter::new(board)` → `set_format(metric, zeros, lhs, rhs)`,
  `set_options(mirror, minimal_header, offset, merge)`,
  `set_route_mode_for_oval_holes(bool)`, `create_drill_files() -> Vec<DrillFile>`
  (`DrillFile { filename, contents: String }`). `base_mut().gen_drill_report()`
  produces the `.rpt` report. Drill origin: pass `board.design_settings.aux_origin`
  for `--drill-origin plot`, else `(0,0)`.
- Gerber drill: `GerberDrillWriter::new(board)` → `set_format(precision)`,
  `set_options(offset)`, `create_drill_files() -> Vec<GerberDrillFile>`
  (`{ filename, contents: Vec<u8> }`).
- Position files (ascii/csv): `PlaceFileExporter::new(board, units_mm, only_smd,
  exclude_all_th, exclude_dnp, exclude_bom, top, bottom, format_csv,
  use_aux_origin, negate_bottom_x)` → `gen_position_data() -> String`.
  Filename decoration: `PlaceFileExporter::decorate_filename(base, front, back)`.
- IPC-D-356: `Ipc356dWriter::new(board)` → `set_do_not_export_unconnected_pads(bool)`,
  `write() -> String`.

The build-version string used in headers is `gendrill_excellon_writer::build_version()`
(`"9.0.2"` by default, override via `KICAD_FAB_VERSION`).

## Oracle byte-compare (kicad-cli 9.0.2)

Corpus (17 boards, all 9.0.2-loadable; include oval slots, NPTH, SMD+TH mixes,
multi-layer/blind-buried vias): `issue14130, issue1358, issue12609, issue3812,
issue5093, issue6039, issue5990, issue8407, vme-wren, issue14559, issue4774,
issue5320, issue6945, issue7086, complex_hierarchy, issue16182, issue14549`.

Option matrices compared per board:
- Excellon: units {mm,in} × zeros {decimal,suppressleading,suppresstrailing,keep}
  × merge {on,off} × oval {alternate,route} = 32 combos.
- Gerber drill: precision 6 (see whitelist for precision 5).
- Pos: {ascii,csv} × units {in,mm} × side {front,back,both} = 12, plus
  smd-only / exclude-fp-th / negate-bottom-x option spot checks.
- IPC-D-356: single invocation (no options).

### Normalized (volatile) lines — list

Only these are normalized before byte-compare; everything else is exact:
- Excellon `; DRILL file {KiCad <ver>} date <iso8601+tz>` — version + date.
- Excellon/Gerber `; #@! TF.CreationDate,<date>` / `%TF.CreationDate,<date>*%`.
- `TF.GenerationSoftware,...,<ver>` / `TF.GenerationSoftware,KiCad,Pcbnew,<ver>`.
- Gerber `G04 Created by KiCad (PCBNEW <ver>) date <date>`.
- Pos `### Footprint positions - created on <date> ###`.
- Pos `### Printed by KiCad version <ver>`.
- Drill report `Created on <date>`.

IPC-D-356 has **no** volatile line — compared with zero normalization.

### Whitelist (9.0.2-vs-master gaps, individually justified)

1. **Build-version string** (`9.0.2+dfsg-1` on the Debian oracle vs `9.0.2`):
   version stamp, normalized.
2. **Gerber plotter creator version** (`PCBNEW 9.0.2+dfsg-1` vs the
   `kicad-plot` crate version): version stamp on the `G04 Created by KiCad`
   line, normalized.
3. **Gerber drill `--gerber-precision 5`**: 9.0.2 emits `%FSLAX46Y46*%`
   (6 fractional digits) for *both* 5 and 6 — the `--gerber-precision` argument
   is not honoured by 9.0.2's drill path. Master's `GERBER_WRITER::SetFormat`
   (and this port) correctly map 5→5. Gate compares precision 6 only.
4. **Empty NPTH Gerber drill file**: 9.0.2 writes a header-only NPTH `.gbr`
   even when the board has zero NPTH holes; master (`gendrill_gerber_writer.cpp:82`,
   `if( getHolesCount() == 0 ) continue;`) and this port skip it. Oracle-only
   empty files are whitelisted.
5. **Gerber slot aperture/attribute ordering**: for routed oblong pad holes
   carrying a component reference, the order of the `Dxx*` aperture-select line
   and the `%TO.C,<ref>*%` object-attribute line differs by one line. This is a
   `kicad-plot::GerberPlotter::thick_segment` emission-order detail in a sibling
   crate (not modified here); geometry/coordinates are identical. Whitelisted.

## Deferred-work sizing notes

- **Drill map** (`genDrillMapFile`, ~340 lines): needs the board-plot pipeline
  (`BRDITEMS_PLOTTER` to draw Edge.Cuts outlines, drill-symbol `Marker`s, the
  legend text layout) on top of the PDF/SVG/PS/DXF/Gerber plotters. The plotter
  backends exist in `kicad-plot`, but `BRDITEMS_PLOTTER` and the page-fit /
  legend layout are not yet ported (they belong with the sibling
  `kicad-pcb-plot` board-plot pipeline). Estimated ~1–1.5 days once
  `kicad-pcb-plot` exposes board-item plotting. The C++ map drawing matches the
  board-plot path, so it should be built on that rather than re-implemented.
- **Gerber position file** (`PLACEFILE_GERBER_WRITER`, ~400 lines): flashes
  footprint reference apertures on F_Cu/B_Cu via the Gerber plotter with custom
  aperture functions; ~0.5 day, mostly aperture-attribute plumbing.
- **GenCAD** (`export_gencad_writer.cpp`, 1220 lines): depends on board-outline
  polygon extraction (`GetBoardPolygonOutlines`), `hash_eda` footprint hashing
  for shape dedup, footprint flipping, and `TransformRoundChamferedRectToPolygon`.
  Self-contained text output but ~2 days given the geometry/hash dependencies.
- **IPC-2581** (9.3k lines) and **ODB++**: not exercised by the CLI pytest
  suite. IPC-2581 is the single largest exporter (XML tree builder with
  layer/net/component/package cross-referencing); a faithful port is multi-week.
  ODB++ is a multi-file archive writer (~3–4 days). Both deferred per task scope.
- **STEP / 3D**: out of scope permanently.

## Semantic deviations / parity notes

- `build_version()` is pinned (not read from a build system) so non-volatile
  header lines byte-match the oracle; override with `KICAD_FAB_VERSION`.
- Decimal-format Excellon trailing-zero trimming, suppress-leading/trailing and
  keep-zeros padding follow the C++ `%0*d` sign-aware zero padding exactly.
- `D356_RECORD::soldermask` is value-initialized to 0 here; the C++ struct leaves
  it uninitialized in the via path but relies on it being 0 before the tenting
  bits are OR'd in — this port makes that explicit.
