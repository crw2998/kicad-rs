# kicad-cli-rs — coverage

Rust port of `kicad/kicad/kicad_cli.cpp` + `kicad/kicad/cli/command_*.cpp`
(the `kicad-cli` headless front-end). Phase 4, wave-A: command-tree skeleton,
argparse-compatible help/usage/error rendering, and the no-sibling-dependency
commands (`version`, `sym upgrade`, `fp upgrade`).

## Architecture

| Rust file | C++ source |
|---|---|
| `src/argparse.rs` | `thirdparty/argparse/include/argparse/argparse.hpp` (help/usage/error formatting + the `parse_args_internal` dispatch) — re-implemented for byte-exact output. |
| `src/commands.rs` | the `commandStack` registration in `kicad_cli.cpp` + every `command_*.cpp` arg definition. |
| `src/exit_codes.rs` | `include/cli/exit_codes.h`. |
| `src/handlers/version.rs` | `command_version.cpp`. |
| `src/handlers/sym_upgrade.rs` | `command_sym_upgrade.cpp` + `EESCHEMA_JOBS_HANDLER::JobSymUpgrade` (KiCad-sexpr branch). |
| `src/handlers/fp_upgrade.rs` | `command_fp_upgrade.cpp` + `PCBNEW_JOBS_HANDLER::JobFpUpgrade` (KiCad-sexpr branch). |
| `src/handlers/pcb_export.rs` | shared `PCBNEW_JOBS_HANDLER` plumbing: `convertLayerArg` (`:523`), `getBoard`, `resolveJobOutputPath`/`EnsurePathExists`, build-version. |
| `src/handlers/pcb_export_gerber.rs` | `command_pcb_export_gerber{,s}.cpp` + `JobExportGerber{,s}` (→ `kicad-pcb-plot::plot_gerbers_job` / `PcbPlotter::plot`). |
| `src/handlers/pcb_export_drill.rs` | `command_pcb_export_drill.cpp` + `JobExportDrill` (→ `kicad-fab` Excellon/Gerber writers). |
| `src/handlers/pcb_export_pos.rs` | `command_pcb_export_pos.cpp` + `JobExportPos` (→ `kicad-fab::PlaceFileExporter`). |
| `src/handlers/pcb_export_plot.rs` | `command_pcb_export_{svg,pdf,dxf,ps}.cpp` + `JobExport{Svg,Pdf,Dxf,Ps}` (→ `kicad-pcb-plot::PcbPlotter::plot`). |
| `src/handlers/sch_export_plot.rs` | `command_sch_export_plot.cpp` + `JobExportPlot` (→ `kicad-sch-plot::SchPlotter`). |
| `src/jobs/executor_impl.rs` | the real `JobExecutor` (`CliJobExecutor`) — dispatches jobset jobs into the export handlers. SEAM(jobs). |
| `src/string_utils.rs` | `EscapeString(…, CTX_FILENAME)` (`common/string_utils.cpp:264`). |

**Routing note:** `Parser` now carries a `route_path` (full root→leaf chain,
e.g. `kicad-cli pcb export svg`) used only for handler dispatch, alongside the
existing `path` (parent-name + child, e.g. `export svg`) which still drives the
byte-exact `Usage:` rendering. This disambiguates the `pcb`/`sch` `export
{svg,pdf,dxf,ps}` collision without changing any help/usage text.

The library entry point is `kicad_cli_rs::run(argv_tail) -> Output { stdout,
stderr, code }`; `main.rs` prints the streams and `exit()`s. This split keeps
the streams/exit-code independently assertable in tests (the upstream pytest
suite checks `stderr == ''`).

## Command tree

Legend: **done** = implemented & tested; **stub(X)** = parses args, routed to
`todo_subcommand()` returning `ERR_UNKNOWN`, reserved for wave-B crate *X*;
**skel** = registered for help/usage only (arg set minimal, no handler).

| Command | Status | Notes |
|---|---|---|
| `version` (`--format plain\|commit\|about`) | **done** | plain/commit/about + `-v`/`--version` redirect; `Invalid format`→stderr/ERR_ARGS. |
| `sym upgrade` | **done** | native `.kicad_sym`: packed↔packed, packed→dir (unpack, one `{escape}.kicad_sym` per symbol), dir→packed (merge), dir→dir. Legacy/non-KiCad conversion out of scope (emits the C++ "Output path must be specified to convert legacy…" message). |
| `fp upgrade` | **done** | native `.pretty` dir of `.kicad_mod`; per-footprint resave when any `< SEXPR_BOARD_FILE_VERSION` or `--force`. |
| `sym export svg` | **wired (kicad-sch-plot)** | `handlers/sym_export_svg.rs` — passes pytest `test_sym.py::test_sym_export_svg`. |
| `fp export svg` | **wired (kicad-pcb-plot)** | `handlers/fp_export_svg.rs` — passes pytest `test_fp.py::test_fp_export_svg`. |
| `pcb drc` | **wired (partial, kicad-drc)** | Full option translation: units (mm/in/mils + `Invalid units specified`), format (report/json + `Invalid report format`), severity mask, `--all-track-errors`, `--exit-code-violations`, master-only `--refill-zones`/`--save-board` (accepted; refill/save not performed), default `<name>-drc.{rpt,json}` naming, stdout `Found N violations` / `Found 0 unconnected items` / (parity) `Found 0 schematic parity issues` / `Saved DRC Report to …`, exit codes (3/4/5). **Runs only the uniformly-constructible clearance-family providers** (copper/physical/hole-to-hole/edge/solder-mask/sliver/disallow/creepage) — `kicad-drc` exposes the other providers (connectivity, connection_width, zone-connections, dimensional, parity) with per-provider input-extraction constructors and no unified driver, so they are not yet run here. The clearance-family violation `(type,uuids)` multiset is **oracle-byte-exact**; report affected-item *descriptions/positions* are bounded by the engine port (UUIDs only). `--schematic-parity` accepted but netlist fetch not wired. |
| `sch erc` | **wired (kicad-erc)** | Full option translation: units, format, severity mask, `--exit-code-violations`, default `<name>-erc.{rpt,json}`, stdout `Found N violations` / `Saved ERC Report to …`, exit codes (3/4/5). Violation `(type,uuids)` multiset matches the oracle after filtering the engine's documented deferred checks (lib_symbol/footprint/sim/text-var/net-chain/netclass). Project-specific severity overrides not loaded (defaults only); affected-item descriptions / non-mm coordinate units bounded by the `kicad-erc` report port. In addition to `run_erc`, the handler calls `test_lib_symbol_issues` and — since round 7 — `test_footprint_link_issues` (`ERC_TESTER::TestFootprintLinkIssues`, `eeschema/erc/erc.cpp:2413`), so a `Footprint` field naming an unresolvable `fp-lib-table` nickname, a footprint missing from an existing library, or a disabled library row is reported instead of passing clean.  The C++ gates that check on the cvpcb kiface being loadable; headless it always runs. |
| `sch export netlist` | **wired (kicad-netlist)** | All six writer formats (`kicadsexpr`, `kicadxml`, `cadstar`, `orcadpcb2`, `pads`, `allegro`) — output **oracle-byte-exact** after the same volatile/whitelist normalizations the `kicad-netlist` oracle documents (date/tool, cwd-relative `Sheetfile`, legacy `~` datasheet sentinel). `spice`/`spicemodel` → documented not-implemented diagnostic + non-zero exit (no file). `--variant` parsed (master-only); single-variant default path only. `Invalid format`/missing-file (`Schematic file does not exist or is not accessible`) parity. |
| `sch export python-bom` | **wired (kicad-netlist)** | XML BOM via the `kicad-netlist` XML exporter; default `<name>-bom.xml`; stdout `Wrote bill of materials to '…'.`. Oracle-byte-exact for schematics with no `exclude_from_bom`/`exclude_from_board` symbols (the GNL_OPT_BOM-vs-GNL_OPT_KICAD symbol-omission divergence is not modeled — see deviation). |
| `pcb export gerbers` | **wired (kicad-pcb-plot)** | Full multi-layer loop via `plot_gerbers_job` (UIOrder iteration, Protel extensions, per-layer file naming). `--layers`/`--common-layers`→`convertLayerArg`; gerber flag set (`--no-x2`, `--no-netlist`, `--subtract-soldermask`, `--disable-aperture-macros`, `--no-protel-ext`, `--use-drill-file-origin`, `--exclude-refdes/-value`, `--include-border-title`, `--precision` 5/6 with the `should be either 5 or 6` error). Stdout `Plotted to '…'.` per file; `Board file does not exist…`/ERR_INVALID_INPUT_FILE; default output-dir = board dir. **File set + naming oracle-exact**; layer bytes oracle-exact (normalized) — proven by `kicad-pcb-plot`'s gerber oracle (491/489 byte-exact). **Gaps:** the `.gbrjob` job file (GERBER_JOBFILE_WRITER, 784 lines, needs board stackup/net-settings not in the kicad-pcb port) is NOT written; `--board-plot-params` accepted but the board's stored `(pcbplotparams …)` block isn't parsed by kicad-pcb, so it falls back to default opts. |
| `pcb export gerber` (single file) | **wired (kicad-pcb-plot)** | Single-file `PcbPlotter::plot` over the layer list; same flag/precision translation as gerbers; default output `<board>.<protel-ext>`. |
| `pcb export drill` | **wired (kicad-fab)** | Excellon + Gerber drill via `ExcellonWriter`/`GerberDrillWriter`. Full flag→option mapping (`--format` excellon/gerber + `Invalid drill format`; `--excellon-units` mm/in; `--excellon-zeros-format`; `--excellon-oval-format` route/alternate; `--excellon-mirror-y`/`--excellon-min-header`/`--excellon-separate-th`; `--drill-origin` absolute/plot→aux-origin; `--gerber-precision` 5/6; `--generate-report`→`<board>-drill.rpt` or `--report-path`, plus the supplied-without-flag warning). Stdout `Created file '…'` per file + `Done.`. **Excellon bytes oracle-exact** (normalized; kicad-fab proved 850 file comparisons). **Gaps:** `--generate-map` (drill map plot) deferred — needs the board-plot drill-map pipeline (documented in kicad-fab); `--generate-tenting` accepted, gerber via-protection deferred. |
| `pcb export pos` | **wired (kicad-fab)** | ASCII/CSV via `PlaceFileExporter` (single naked file; default `<board>.{pos,csv}`). `--format` ascii/csv/gerber (+`Invalid format`, `"both" not supported for Gerber`); `--units` in/mm; `--side` front/back/both; `--smd-only`/`--exclude-fp-th`/`--exclude-dnp`/`--use-drill-file-origin`/`--bottom-negate-x`. Stdout `Wrote position data to '…'.`. **Bytes oracle-exact** (normalized). **Gap:** `gerber` flavour (`PLACEFILE_GERBER_WRITER`) deferred in kicad-fab → not-implemented diagnostic + `ERR_UNKNOWN`. |
| `pcb export {svg,pdf,dxf,ps}` | **wired (kicad-pcb-plot)** | `PcbPlotter::plot` per format. Layer args; `--mode-single`/`--mode-multi`; `-m/--mirror`, `--black-and-white`, `--negative`, `--exclude-refdes/-value`, `--include-border-title`, `--subtract-soldermask`, `--scale`, `--drill-shape-opt`, `--fit-page-to-board` (svg), `--exclude-drawing-sheet` (svg), `--output-units`/`--use-drill-origin`/`--use-contours` (dxf). Per-format parity bounded by `kicad-pcb-plot` (svg structural, pdf path-geometry, dxf format-level whitelist, ps no-oracle); CLI test asserts arg translation + a valid `<svg`/`%PDF` file + exit. `--theme` accepted (default theme only). |
| `pcb export {brep,gencad,glb,ipc2581,ipcd356,odb,ply,step,stl,vrml,xao}` | **stub** | registered (input/output args) → not-implemented stub (`ERR_UNKNOWN`/2). `gencad`/`ipcd356` writers exist in kicad-fab but aren't CLI-wired here (no oracle pressure in the pytest set); the rest are unsupported-in-port. |
| `pcb render` | **stub** | unsupported-in-port: not-implemented stub (`ERR_UNKNOWN`/2). |
| `sch export {pdf,svg,ps,dxf}` | **wired (kicad-sch-plot)** | `SchPlotter::load`/`plot` per format. `--exclude-drawing-sheet` (the drawing sheet + title block is now actually plotted by default — `kicad-sch-plot::drawing_sheet`), `--drawing-sheet SHEET_PATH` (`COMMAND::addDrawingSheetArg`) overriding the project's `schematic.page_layout_descr_file`, drawing-sheet warnings on stderr, `-n/--no-background-color`, `-b/--black-and-white`, `--pages A,B,…`, `-t/--theme` (default theme), `-o` file-or-dir. Plot-byte parity bounded by `kicad-sch-plot` (structural/positioning, DNP off by default for 9.0.2 parity). CLI test asserts arg translation + a non-empty `<svg`/`%PDF` file + exit. |
| `sch export bom` | **wired (kicad-netlist)** | `handlers/sch_export_bom.rs` — `JobExportBom` field/group/sort/filter CSV machinery; passes the pytest `test_sch.py` BOM tests incl. multi-variant `%VARIANT%` placeholder handling. |
| `sch export hpgl` | **stub** | deprecated/rejected upstream; registered, routed to stub. |
| `gerber info` | **wired (src/gerbview)** | Gerber/Excellon reader port (`readgerb/rs274d/rs274x/excellon` subset) → file type, item count, bounding box, aperture count, `--area` copper area (polyset union), text/json output, `--units mm/inch/mils`, `--strict`. All 12 `TestGerberInfo` pytest cases pass. |
| `gerber diff` | **wired (src/gerbview)** | `ConvertGerberToPolySet` + boolean diff (`CalculateGerberDiff`), `--no-align`/`CalculateAlignment`, text/json/png output (`RenderDiffToPng` via kicad-plot `PngPlotter`), `--exit-code-only` (5 = different), `--tolerance` inflate. 14/15 `TestGerberDiff` cases pass (the 15th is upstream-skipped). Self-diff is exactly 0; our `pcb export gerbers` output diffs ≤0.1 % against the 4.0.7 goldens. |
| `gerber convert png` | **wired (src/gerbview)** | `RenderGerberToPng`: DPI/width/height viewport (`CalculatePlotterViewport`), `--transparent`, fore/background hex colours, window-viewport override (`--origin-*`/`--window-*`), `--strict`. All 8 unskipped `TestGerberConvertPng` cases pass. |
| `jobset run` | **wired (kicad-pcb-plot/kicad-fab)** | Real `JobExecutor` (`src/jobs/executor_impl.rs::CliJobExecutor`) replaces `UnwiredExecutor` in the live wiring. Dispatches `pcb_export_gerbers`/`pcb_export_gerber`/`pcb_export_drill`/`pcb_export_pos` from the jobs' JSON settings into the same plot/fab entry points (writing into the per-destination temp dir; folder/archive output handlers pack them). End-to-end test (`tests/jobset_real.rs`): the `issue24474` gerber-archive destination produces gerbers+drill **byte-identical** (normalized) to direct `pcb export gerbers`/`drill`. **Gap:** DRC/ERC, sch plot, and BOM jobs report a clear "not yet wired in the jobset runner" diagnostic and fail the job (no silent success) — wiring them needs the sibling DRC/ERC handlers to accept a job-settings surface (they currently take CLI `ParsedArgs`). |

Master adds `pcb import`/`pcb upgrade` and `pcb export hpgl`; `pcb import` is
wired (`handlers/pcb_import.rs`, PADS importer via kicad-pads). The master-only
`gerber {info,diff,convert png}` group is fully wired (see `src/gerbview/`):
the installed 9.0.2 oracle has **no** `gerber` subcommand, so parity is proven
against the upstream pytest suite's structural assertions plus self-consistency
(identical-file diff = 0, our-export-vs-golden diff below the upstream
thresholds) rather than an oracle byte-compare.

### `src/gerbview/` (gerbview kiface port)

| Rust file | C++ source |
|---|---|
| `gerbview/image.rs` | `gerbview/readgerb.cpp` (`LoadGerberFile`), `rs274d.cpp`, `rs274x.cpp`, `rs274_read_XY_and_IJ_coordinates.cpp`, `gerber_file_image.cpp` (state, `StepAndRepeatItem`, `GetDcodesCount`), Excellon subset of `excellon_read_drill_file.cpp` (header/M/G commands, tool defs, drill hits, G85 slots, routed paths incl. `computeCenter`). |
| `gerbview/geometry.rs` | `dcode.cpp::ConvertShapeToPolygon` (+`addHoleToPolygon`), `gerber_draw_item.cpp` (`GetABPosition`, `ConvertSegmentToPolygon`, `GetBoundingBox`), `gerber_to_polyset.cpp`, `gerber_diff.cpp` (diff math + text/json formatting), `gerber_file_image.cpp::CalculateCopperArea`. |
| `gerbview/render.rs` | `gerber_to_png.cpp` (`CalculatePlotterViewport`, `RenderGerberToPng`, `RenderItem`), `gerber_diff.cpp::RenderDiffToPng`. |
| `handlers/gerber_cmds.rs` | `kicad/cli/command_gerber_{info,diff,convert_png}.cpp` + `gerbview/gerbview_jobs_handler.cpp`. |

Deliberate gerbview omissions (documented): aperture-macro (`%AM`) *flash
geometry* (`am_primitive.cpp`) — definitions are consumed, macro flashes plot
nothing and record a warning (no pytest fixture uses macros); negative items
over a *transparent* background paint the background colour instead of cairo's
CLEAR operator; X2 attributes are skipped (not needed by info/diff/png).

## Wave-B trait seams

To be added by sibling crates (not yet declared, to keep this crate building
standalone). Suggested shape:

```rust
// in a future src/seams.rs
pub trait PcbDrc      { fn run(&self, opts: &DrcOptions) -> i32; }
pub trait SchErc      { fn run(&self, opts: &ErcOptions) -> i32; }
pub trait SymExportSvg{ fn run(&self, opts: &SymSvgOptions) -> i32; }
pub trait FpExportSvg { fn run(&self, opts: &FpSvgOptions) -> i32; }
pub trait PcbPlot     { fn run(&self, fmt: PcbPlotFormat, opts: &PlotOptions) -> i32; }
```

The parsed `ParsedArgs` already exposes everything these need:
`get`/`get_or_default` (single-valued: `--output`, `--format`, `--units`,
`input`), `flag` (`--severity-*`, `--exit-code-violations`, …), `is_used`, and
`appended("--define-var")` for `-D key=value` (split on first `=`, mirroring
`COMMAND::Perform` command.cpp:79). Common plumbing still TODO for wave-B:
layer-name→LSET parsing, page-size/units mapping onto `PcbPlotParams`, drill
origin/units, `--define-var`→project text-vars application, output-dir creation
rules per export type.

## Argparse parity (the contract)

The help/usage/error text is byte-identical to the C++ argparse `operator<<`,
`usage()`, `get_arguments_length()`, `get_length_of_longest_argument()`,
`get_inline_usage()`, `get_usage_full()` and `parse_args_internal`. Verified
behaviours: `--help`/`-h` (exit 0), missing positional
(`input: 1 argument(s) expected. 0 provided.`), unknown optional
(`Unknown argument: X`), unknown subcommand
(`Failed to parse 'X', did you mean 'Y'` via Levenshtein over the sorted
subcommand map), extra positional
(`Zero positional arguments expected, did you mean <opt usage_full>`), error
text to **stdout** then the offending command's help, exit `ERR_ARGS`.

### 9.0.2 oracle deltas (we follow MASTER source text)

The installed oracle is 9.0.2; master's argparse and command sources differ.
Per task policy we emit **master** text and whitelist these deltas:

1. **Usage path** — master sets `m_parser_path = <parent program-name> + " " +
   <child name>`, so top-level commands render `Usage: kicad-cli sym …` and
   nested ones `Usage: sym upgrade …` / `Usage: export svg …`. 9.0.2 renders
   only the leaf name (`Usage: upgrade …`). (argparse.hpp:2264)
2. **`sym upgrade` IO type** — master `addCommonArgs(…, FILE_OR_DIRECTORY,
   FILE_OR_DIRECTORY)` → `INPUT_FILE_OR_DIR` / "Output file or directory".
   9.0.2 used `FILE`.
3. **`pcb drc`** — master has `--format`/`--units` with metavars `FORMAT`/`UNITS`
   and two master-only flags `--refill-zones`, `--save-board`. `--define-var`
   renders as `--define-var, -D` (master arg order `LONG, SHORT`); 9.0.2 shows
   `-D, --define-var`.

## Verification

- `cargo test -p kicad-cli-rs`: **72 passed** across all targets (17 lib +
  15 golden + 4 jobset_command + 1 jobset_real + 5 jobset_runner +
  6 pcb_export_corpus + 3 sch_export_plot_corpus + 6 upgrade + 15 wireup).
  `cargo clippy -p kicad-cli-rs --all-targets -- -D warnings` clean.
  (wireup note: the allegro netlist oracle comparison is now semantic over the
  `$NETS` graph — `export_allegro` follows *master* format while the installed
  oracle is 9.0.2; master byte-parity is proven by the upstream pytest golden
  `basic_test.netlist.allegro`.)
- PCB fab/plot oracle tests (`tests/pcb_export_corpus.rs`, vs `kicad-cli` 9.0.2,
  on `issue12609` + `issue5093`):
  - `pcb export gerbers`: produced **file set + naming oracle-exact** (oracle's
    extra `-job.gbrjob` is the documented gap); Edge.Cuts layer bytes byte-exact
    (normalized). stderr-empty, `Plotted to '…'.` stdout.
  - `pcb export gerber` (single): valid Gerber (`%FS…`) produced, stdout parity.
  - `pcb export drill`: Excellon `.drl` **byte-exact** (normalized: date +
    `9.0.2` vs `9.0.2+dfsg-1`); `Created file '…'` + `Done.` stdout.
  - `pcb export pos`: ASCII `.pos` **byte-exact** (normalized date/version);
    `Wrote position data to '…'.` stdout.
  - `pcb export {svg,pdf}`: valid `<svg`/`%PDF` produced; layer/mode args.
  - arg validation: missing board → 3; bad drill/pos format → 1 + exact message;
    bad gerber precision → 1 + exact message.
- Jobset E2E (`tests/jobset_real.rs`): the `issue24474` gerber-archive
  destination, run through the live `CliJobExecutor`, produces gerbers + drill
  **byte-identical (normalized)** to direct `pcb export gerbers`/`drill`.
- Schematic plot (`tests/sch_export_plot_corpus.rs`, on `complex_hierarchy` +
  `NoConnectOnPin`): `sch export svg` per-sheet SVGs and `sch export pdf`
  single `%PDF` document produced; `--exclude-drawing-sheet`/`--pages` accepted;
  missing-file → 3 + exact message.
- Prior wave-B oracle tests (`tests/wireup_corpus.rs`, vs `kicad-cli` 9.0.2,
  unchanged, still green):
  - `sch export netlist`: all six writer formats byte-exact (normalized) on
    `issue7203`; missing-file / bad-format / spice-not-implemented / default
    output-name.
  - `sch export python-bom`: XML byte-exact (normalized); default output-name.
  - `sch erc`: violation `(type,uuids)` multiset (deferred-checks filtered)
    on `NoConnectOnPin` / `erc_pin_not_connected_basic` / `ground_pin_test_error`;
    units/format validation; default output-name + summary lines.
  - `pcb drc`: clearance-family `(type,uuids)` multiset byte-exact on
    `issue8003` / `intersectingzones`; units/format validation; missing-file;
    `--exit-code-violations` → 5; default output-name + summary lines.
- Golden tests (`tests/cli_golden.rs`) byte-compare root/`version`/`sym`/`sym
  upgrade` help, all error messages and exit codes.
- Corpus tests (`tests/upgrade_corpus.rs`, port of `test_sym.py` /
  `test_fp.py`): `sym upgrade` packed→packed (3 symbols), unpack→repack→direct
  round-trip equality, missing-input (exit 3), output-conflict (exit 4);
  `fp upgrade` force-resave (2 footprints), missing-dir (exit 2).
- Oracle byte-compare (`sym`/`fp upgrade --force`): output identical to
  `kicad-cli` 9.0.2 **except** the format-version fields
  (`(version …)`, `(generator_version …)`) and the master-format symbol/
  footprint field additions (`in_pos_files`, `duplicate_pin_numbers_are_jumpers`,
  `show_name`, `do_not_autoplace`, relocated `hide`) — the Phase-2 diff-class
  deltas; our writers (kicad-sch/kicad-pcb) emit master format by design.
- **Upstream pytest parity** (`/root/workspace/kicad/qa/tests/cli/`, run with
  `KICAD_CLI` pointing at our debug binary; pytest 8.3.5 + numpy/PIL/cairosvg):

  | file | result | non-passes |
  |---|---|---|
  | `test_common.py` | **5 passed** | — |
  | `test_gerber.py` | **40 passed**, 2 skipped | both skips are upstream `pytest.mark.skip` (excellon png/diff). |
  | `test_pcb.py` | **10 passed**, 1 failed | The legacy `.brd` board reader is ported (`kicad-pcb::pcb_io_kicad_legacy`, see that crate's COVERAGE.md). `test_pcb_export_png[ZoneFill-Legacy]` and `test_pcb_export_svg[ZoneFill-Legacy]` **pass**; `test_pcb_export_gerber[ZoneFill-Legacy]` **fails on its B.Cu layer only** (5.4 % vs the 0.5 % area threshold) against a committed golden that neither our reader nor stock 9.0.2 `kicad-cli` reproduces — our B.Cu gerber matches 9.0.2's own `kicad-cli` output to 0.013 % and F.Cu passes at 0.10 % (known gap, see report). `test_pcb_export_svg[ZoneFill-4.0.7]` **passes** at the full 850 dpi (re-run 2026-06-12 on a 3.8 GiB instance; previously env-blocked). |
  | `test_sch.py` | **30 passed**, 1 failed | Both `test_sch_export_svg` image comparisons re-run at the full 600 dpi (2026-06-12, 3.8 GiB instance; previously env-blocked): the no-sheet case (`basic_test_nobg_bnw_nods`) **passes**; the with-sheet case (`basic_test`) fails with a diff confined to drawing-sheet furniture — border, grid labels, title block (diff image inspected) — i.e. the unported drawing-sheet renderer (kicad-wks `SyncDrawItems`, documented). |
  | `test_sym.py` | **1 passed**, 1 skipped | upstream skip (gitlab issue 22988). |
  | `test_fp.py` | **2 passed** | — |
  | `test_pcb_import.py` | **8 passed** | — |
  | `test_pads_importer.py` | 2 skipped | upstream data gap: no `config.json` ships in `qa/data/pcbnew/plugins/pads/` so `PADS_TEST_CASES` is empty (the C++ CLI skips identically). |

  Tally (full-suite run 2026-06-12, 4-core/3.8 GiB instance): `106 passed,
  2 failed, 5 skipped in 101s`. Excluding `test_utils.py` (10 passes — the
  suite's own comparison-utility self-tests, not CLI-parity tests):
  **96 of 103 CLI-parity tests pass**. Itemized non-passes:
  1. `test_pcb_export_gerber[ZoneFill-Legacy]` — fails on B.Cu only against a
     committed golden unreproducible by any 9.0.2 tooling (our output matches
     9.0.2 `kicad-cli` to 0.013 %; see the `test_pcb.py` row).
  2. `test_sch_export_svg[basic_test]` — diff confined to drawing-sheet
     furniture; the kicad-wks drawing-sheet renderer (`SyncDrawItems`) is a
     documented no-op. (Formerly env-blocked at 600 dpi; confirmed at full
     resolution 2026-06-12.)
  3. 5 upstream skips: excellon png/diff ×2 (`pytest.mark.skip`), sym upgrade
     (gitlab 22988), pads importer ×2 (no `config.json` in
     `qa/data/pcbnew/plugins/pads/`; the C++ CLI skips identically).

## Jobset subsystem (`src/jobs/`) — wave-B

Rust port of `common/jobs/*` (the `.kicad_jobset` model + registry + output
handlers), `kicad/jobs_runner.cpp` (`JOBS_RUNNER`) and
`kicad/cli/command_jobset_run.cpp` (`jobset run`).

| Rust file | C++ source | Status |
|---|---|---|
| `src/jobs/jobset.rs` | `common/jobs/jobset.{h,cpp}` (`JOBSET`, `JOBSET_JOB`, `JOBSET_DESTINATION`, the `to_json`/`from_json` of each, `FindDestination`, `GetJobsForDestination`) | **done** |
| `src/jobs/registry.rs` | `common/jobs/job_registry.{h,cpp}` + the `REGISTER_JOB`/`REGISTER_DEPRECATED_JOB` table across `common/jobs/job_*.cpp`; plus each job's `GetDefaultDescription()` | **done** (metadata only — no typed factory; see below) |
| `src/jobs/output.rs` | `common/jobs/jobs_output_{folder,archive}.cpp` (`OutputPrecheck`, `HandleOutputs`) + `gestfich.cpp` `CopyDirectory`/`CopyFilesOrDirectory` | **done** |
| `src/jobs/textvars.rs` | `common/common.cpp` `ExpandTextVars`/`ExpandEnvVarSubstitutions` (the `${TOKEN}` subset used by output paths) | **partial** — see gaps |
| `src/jobs/runner.rs` | `kicad/jobs_runner.cpp` (`RunJobsAllDestinations`, `RunJobsForDestination`, `runSpecialExecute`, `runSpecialCopyFiles`) | **done** (kiface dispatch via `JobExecutor` seam) |
| `src/jobs/run_command.rs` | `kicad/cli/command_jobset_run.cpp` (`doPerform`) | **done** |
| `src/commands.rs` `build_jobset` | `command_jobset_run.cpp` ctor arg set (`--stop-on-error`, `--file`/`-f` `JOB_FILE`, `--output` `OUTPUT`, positional `INPUT_FILE`) | **done** — byte-matches 9.0.2 oracle `--help` |

### Round-trip / unknown-field fidelity

Each job/output `settings` blob is kept as an opaque `serde_json::Value`, so
every field — including ones the runner never reads — round-trips verbatim
(the kicad-settings unknown-field-preservation convention). Serialization uses
`kicad_settings::json_settings::dump_pretty_sorted` (alphabetical keys, 2-space
indent, trailing newline) to match nlohmann's `std::setw(2)` writer. Unknown
**top-level** keys are also preserved by overlaying the typed `jobs`/`outputs`/
`meta.version` onto the loaded document. Verified semantically equal +
idempotent against the only `.kicad_jobset` in the corpus.

### Engine seam (`JobExecutor`)

The kiface-backed jobs (DRC/ERC/export/plot) live in the sibling-owned
`src/handlers/*`. The runner dispatches them through the `JobExecutor` trait so
it can stay decoupled. `run_command::UnwiredExecutor` is the live placeholder:
it reports "not yet wired" and returns `ERR_UNKNOWN` for any real job (so a run
never silently "succeeds" without artifacts). **SEAM(jobs):** the closer agent
should replace `UnwiredExecutor` with a dispatcher that, given a `Kiface` +
`JobsetJob`, deserializes the job's `settings` into the matching CLI option
struct and calls the corresponding `handlers::*` function (e.g.
`sch_export_netlist`, `pcb_drc`), writing into the supplied `temp_dir` per
`JOB::GetFullOutputPath` (configured `output_filename`/`output_dir` resolved
under the temp dir). The two **special** jobs (`special_execute`,
`special_copyfiles`) are fully handled inline by the runner and need no seam.

### Console reporter parity (MASTER text)

The runner emits the **master** `jobs_runner.cpp` strings (`Running jobs for
destination <id>`, `Running job N: <desc>`, the ANSI `\033[3x;1m…` success/fail
lines, and `N jobs succeeded, M job failed`). The installed 9.0.2 oracle uses
older text (`Performing jobs for output <id>`, `Running job N, <desc>` with a
comma) — per task policy we follow master source.

### Exit codes

`jobset run` returns `ERR_INVALID_INPUT_FILE` (3) on project-load failure,
`ERR_JOBS_RUN_FAILED` (6) when a destination fails or `--output` names a
non-existent destination, else `SUCCESS` (0). Per-job `ERR_RC_VIOLATIONS` (5)
marks the run failed but still generates the destination's outputs (mirroring
jobs_runner.cpp:314); any other non-zero suppresses outputs.

### Known gaps / deviations

- **Oracle e2e**: the corpus board (`issue24474`) is master-format; the
  installed 9.0.2 `kicad-cli` cannot load it ("Failed to load board") so a
  full byte-compare of produced artifacts against the 9.0.2 binary is not
  possible for this fixture. The runner orchestration (selection, temp dirs,
  folder/archive output, token resolution, stop-on-error, exit codes) is
  verified against the upstream pytest oracle's expectations
  (`test_jobset_run_relative_project_path`: archive at
  `output/${PROJECTNAME}-gerber.zip`, exit 0) using a mock executor for the
  kiface jobs (the closer wires the real ones).
- **`ExpandTextVars` subset**: only single-pass `${TOKEN}` substitution is
  ported (all jobset output paths use it). `@{…}` math expressions, `\${…}`
  escape markers, and recursive expansion are not ported (no fixture uses
  them). Token resolution covers `${PROJECTNAME}` + project `text_variables`;
  `${CURRENT_DATE}`/`${VCSHASH}`/etc. are not wired.
- **Archive compression**: uses the `zip` crate (Deflate). wx's
  `wxZipOutputStream` also deflates, but the exact compressed bytes are not
  guaranteed identical to wx's zlib settings; archive *contents* (member names
  + bytes) match. Folder-output bytes are exact (plain file copy).
- **Project loading**: `text_variables` are read directly from the
  `.kicad_pro` JSON rather than via the full `ProjectFile`/`SETTINGS_MANAGER`
  machinery (only the name + text vars are needed for path resolution).
- **`special_execute` env**: `OUTPUT_TMP_PATH_VAR_NAME` is exported as
  `KICAD_OUTPUT_TMP_DIR`; commands run via `/bin/sh -c` (Unix only).
- **Registry**: stores dispatch metadata + default descriptions, not a typed
  job factory — unnecessary because settings are opaque JSON.

## Deliberate omissions

- `gerber *`, `pcb import`, `pcb upgrade`, `sch upgrade`, IPC-API server: not in
  wave-A scope; not registered (or skeletal) — wave-B.
- Legacy/non-KiCad library conversion in `sym`/`fp upgrade` (`SCH_IO_MGR::
  ConvertLibrary`): out of scope; the C++ legacy-path diagnostics are emitted.
- `--variant` / `${VARIANT}` multi-output plumbing (`COMMAND::Perform`): not
  wired (only `sch export netlist`'s single-variant default path is honoured).
- **SPICE netlist** (`spice`/`spicemodel`): the `NETLIST_EXPORTER_SPICE`
  simulation pipeline is not ported; the handler emits
  `SPICE netlist export is not implemented in kicad-cli-rs` to stderr and
  returns `ERR_UNKNOWN` (2). For the closer: whitelist this exit/message.
- **python-bom symbol omission** (`GNL_OPT_BOM` vs `GNL_OPT_KICAD`): the
  `kicad-netlist` XML exporter does not filter out `exclude_from_bom` /
  `exclude_from_board` symbols, so `python-bom` and `kicadxml` output is
  identical and only matches the BOM oracle when no symbol carries those flags
  (the verified corpus case). Schematics with excluded symbols will diverge.
- **DRC provider coverage**: only the clearance-family providers run (see the
  command table); `pcb drc` therefore under-reports for boards whose only
  violations come from the other provider groups (e.g. `issue9870`:
  connectivity / connection_width / via_diameter). `--exit-code-violations`
  reflects the clearance-family count only. Wiring the remaining providers
  needs a unified "run all providers" driver in `kicad-drc` (each provider
  currently has a bespoke input-extraction constructor).
- **DRC/ERC report-document parity**: affected-item `description` strings are
  empty and `coordinate_units` is fixed to `mm` in the engine report ports, so
  the full `.json`/`.rpt` document is *not* byte-exact; the CLI tests assert
  the violation `(type,uuids)` multiset, counts, and exit codes instead. For
  the closer: full report parity needs `GetItemDescription` / units-aware
  position formatting in `kicad-drc`/`kicad-erc`.
