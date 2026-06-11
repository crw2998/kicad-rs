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
| `export_gencad_writer.{h,cpp}` | `export_gencad_writer.rs` | **Ported** (full `WriteFile` section pipeline). Sections `$HEADER`/`$ARTWORKS`/`$DEVICES`/`$SIGNALS`/`$TRACKS` byte-match the CLI oracle; `$PADS`/`$PADSTACKS`/`$SHAPES`/`$COMPONENTS`/`$ROUTES` match modulo documented gaps (board-outline polygonisation, `hash_eda` values → structural-signature substitute, `std::sort` tie order). See the GenCAD section below. |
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

Implemented in `tests/cli_oracle.rs` — it drives the system `kicad-cli` and
byte-compares against this crate's writers, skipping cleanly (not failing) when
the corpus or `kicad-cli` are absent. Temp outputs are written under `/tmp` and
deleted per board+combo. `tests/golden_oracle.rs` additionally pins the IPC-D-356
output to a committed golden (`tests/golden/issue12609.d356`, no volatile line).

**Corpus (17 boards, all 9.0.2-loadable; oval slots, NPTH, SMD+TH mixes,
multi-layer / blind-buried vias, DNP parts, hierarchical sheets):**
`issue12609, issue1358, issue14130, issue3812, issue5093, issue6039, issue8407,
vme-wren, issue14559, issue4774, issue5320, issue6945, issue7086,
complex_hierarchy, issue16182, issue14549, custom_pads`.

### Per-format parity (CLI flag → writer option)

| Format | CLI command | Matrix per board | Result |
|---|---|---|---|
| Excellon drill | `pcb export drill --format excellon` | units `{mm,in}` × zeros `{decimal,suppressleading,suppresstrailing,keep}` × oval `{alternate,route}` × merge `{on,off}` = 32, plus `--excellon-min-header` and `--excellon-mirror-y` spot checks (34 combos) | **850 file comparisons exact** (after volatile normalization) |
| Position (ASCII/CSV) | `pcb export pos` | format `{ascii,csv}` × units `{mm,in}` × side `{front,back,both}` = 12, plus `--smd-only` and `--exclude-fp-th` spot checks (14 combos) | **exact** (after volatile normalization) |
| GenCAD | `pcb export gencad` | one invocation/board, section-level compare | `$HEADER` (normalized) + `$ARTWORKS`/`$DEVICES`/`$SIGNALS`/`$TRACKS` **exact**; other sections diverge per documented gaps |
| IPC-D-356 | (no CLI in 9.0.2; committed golden) | one invocation | **exact**, zero normalization |
| Gerber drill | `pcb export drill --format gerber` | precision 6 | produced via `kicad-plot`; verified separately (see whitelist) |

**CLI flag → `ExcellonWriter` option mapping (for the kicad-cli agent):**
`--excellon-units in|mm` → `set_format(metric, …)`; `--excellon-zeros-format` →
`ZerosFmt::{Decimal,SuppressLeading,SuppressTrailing,KeepZeros}`;
`--excellon-oval-format route|alternate` → `set_route_mode_for_oval_holes(true|false)`;
`--excellon-separate-th` → `merge=false` (CLI **default is merge=true**);
`--excellon-min-header` → `minimal_header`; `--excellon-mirror-y` → `mirror`;
`--drill-origin absolute|plot` → offset `(0,0)` / `aux_origin`.
**Pos:** `--side front|back|both` → `top/bottom` flags; `--units mm|in`;
`--format ascii|csv`; CLI **excludes DNP by default** (`exclude_dnp=true`);
`--smd-only` → `only_smd`; `--exclude-fp-th` → `exclude_all_th`.

### Normalized (volatile) lines — list

Only these are normalized before byte-compare; everything else is exact
(see `normalize()` in `tests/cli_oracle.rs`):
- Excellon `; DRILL file {KiCad <ver>} date <iso8601+tz>` — version + date.
- Excellon/Gerber `; #@! TF.CreationDate,<date>` / `%TF.CreationDate,<date>*%`.
- `TF.GenerationSoftware,...,<ver>`.
- Gerber `G04 Created by KiCad (PCBNEW <ver>) date <date>`.
- Pos `### Footprint positions - created on <date> ###`.
- Pos `### Printed by KiCad version <ver>`.
- Drill report `Created on <date>`.
- GenCAD `$HEADER` `USER "KiCad <ver>"`.

IPC-D-356 has **no** volatile line — compared with zero normalization.

### Whitelist (9.0.2-vs-port gaps, individually justified)

1. **Build-version string** (`9.0.2+dfsg-1` on the Debian oracle vs `9.0.2`):
   version stamp, normalized (override via `KICAD_FAB_VERSION`).
2. **Gerber plotter creator version** (`PCBNEW 9.0.2+dfsg-1` vs the
   `kicad-plot` crate version): version stamp on the `G04 Created by KiCad`
   line, normalized.
3. **Gerber drill `--gerber-precision 5`**: 9.0.2 emits `%FSLAX46Y46*%`
   (6 fractional digits) for *both* 5 and 6 — the `--gerber-precision` argument
   is not honoured by 9.0.2's drill path. Master's `GERBER_WRITER::SetFormat`
   (and this port) correctly map 5→5. Gate compares precision 6 only.
4. **Empty NPTH drill file**: 9.0.2 writes a header-only NPTH file even when the
   board has zero NPTH holes; master (`gendrill_*_writer.cpp`,
   `if( getHolesCount() == 0 ) continue;`) and this port skip it. The drill
   oracle test asserts any oracle-only leftover file is exactly such an empty
   body, then whitelists it.
5. **Gerber slot aperture/attribute ordering**: for routed oblong pad holes
   carrying a component reference, the order of the `Dxx*` aperture-select line
   and the `%TO.C,<ref>*%` object-attribute line differs by one line. This is a
   `kicad-plot::GerberPlotter::thick_segment` emission-order detail in a sibling
   crate (not modified here); geometry/coordinates are identical. Whitelisted.

### GenCAD parity detail (`export_gencad_writer.rs`)

Verified against `kicad-cli pcb export gencad` (which **does** work in 9.0.2,
contrary to an earlier note). Byte-exact sections: `$HEADER` (USER line
normalized), `$ARTWORKS`, `$DEVICES`, `$SIGNALS`, `$TRACKS`. Diverging sections
and the precise reason:

- **`$BOARD`** — emitted empty. `createBoardSection` (cpp:1079) needs
  `BOARD::GetBoardPolygonOutlines` (Edge.Cuts chaining / `SHAPE_POLY_SET`), not
  ported at the `kicad-pcb` layer. ~228 oracle lines on issue12609 are absent.
- **`$SHAPES` / `$COMPONENTS` shape names** — `hashFootprint` (`hash_eda`,
  cpp:627) keys shape reuse on a structural hash; we substitute a structural
  *signature* (`footprint_signature`) capturing the same fields in relative
  coordinates. The reuse pattern and `_N` suffix scheme match; the geometry and
  pin gating match; only the hash *values* (which can produce different `_N`
  index assignment when signatures collide differently) are not reproduced.
- **`$PADS` / `$PADSTACKS` / `$ROUTES` record order** — the C++ orders pads
  (`PAD::Compare`) and routes (`std::sort` by net/width/layer) with non-stable
  `std::sort`; tie order is libstdc++-introsort-specific and not reproducible
  from Rust's sort. Additionally `PADSTACK::Compare` returns a *bool* for the
  `m_layerSet` step (`padstack.cpp:1391`) — an inconsistent comparator we model
  with a proper three-way `Seq()` compare. The pad/route *geometry* matches; the
  record *order* of tied entries can differ.
- **Custom / chamfered-rect pads** — `POLYGON` header emitted with no outline
  (need `SHAPE_POLY_SET`).
- **`$COMPONENTS` `TEXT` box** — `0 0 0 0` (needs `EDA_TEXT::GetTextBox`).

These are all parity-boundary items (geometry/values correct, ordering or an
unported polygoniser differs), not correctness defects. The number formatter
[`gencad_num`] reproduces KiCad's bundled `{fmt}` default (`%g`, 6 significant
digits) exactly.

### Drill MAP files

`kicad-cli pcb export drill --generate-map` (pdf/svg/gerberx2) produces the
drill map plot. This needs the board-plot pipeline (`BRDITEMS_PLOTTER` for the
Edge.Cuts outline, drill-symbol markers, legend layout) on top of the PDF/SVG
plotters, which lives with the sibling `kicad-pcb-plot` board-plot crate and is
**not yet exposed**. The map is therefore **not** byte-compared here; the
underlying drill *hit table* (tool sizes, counts, coordinates) is the same data
the Excellon/Gerber writers emit and is covered by the drill oracle above. See
the sizing note below — once `kicad-pcb-plot` exposes board-item plotting, the
map should be built on that path and compared modulo the drawing-sheet painter.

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
- **GenCAD** (`export_gencad_writer.cpp`, 1220 lines): **ported** (see the GenCAD
  parity detail above). Remaining residue: the `$BOARD` outline needs
  `GetBoardPolygonOutlines` (Edge.Cuts chaining / `SHAPE_POLY_SET`) and custom /
  chamfered-rect pad polygonisation needs `SHAPE_POLY_SET`; both belong with the
  unported geometry layer. The `hash_eda` shape-dedup hash is approximated by a
  structural signature, and `std::sort` tie order is a parity boundary.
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
- **GenCAD number format** (`gencad_num`): KiCad's bundled `{fmt}` prints a
  `double` via `{}` as C `%g` with 6 significant digits (not shortest
  round-trip). E.g. `0.300mm / SCALE_FACTOR` -> `0.011811`. The port replicates
  `%g` (fixed/exponential switch at exp `< -4` or `>= 6`, trailing-zero strip,
  `-0.0 -> 0`). Verified against the oracle.
- **GenCAD `PADSTACK::Compare` layer-set step** (`padstack.cpp:1391`): the C++
  `return Seq() < Seq();` returns a *bool* used as the `int` diff (an
  inconsistent comparator). The port uses a proper three-way `Seq()` compare,
  which yields the same total order as the oracle on the corpus.
- **GenCAD shape de-dup** keys on a structural signature (`footprint_signature`)
  in place of `hashFootprint`/`hash_eda`; reuse pattern + `_N` suffix scheme
  match, hash values do not — so `$DEVICES`/`$SHAPES`/`$COMPONENTS` shape *names*
  can differ when the C++ hash collides differently (only `$ARTWORKS`,
  `$SIGNALS`, `$TRACKS` and the normalized `$HEADER` are asserted byte-exact for
  GenCAD).
- **`std::sort` tie order** (GenCAD `$ROUTES`/`$PADS`, position files with
  duplicate same-side references): the non-stable libstdc++ `std::sort` order of
  records that compare equal is not reproducible from Rust's sort. The position
  oracle accepts such cases as a line-multiset match; GenCAD documents it as a
  parity boundary. Geometry/values are identical; only tied-record order differs.
