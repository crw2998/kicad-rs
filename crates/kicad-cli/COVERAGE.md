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
| `src/string_utils.rs` | `EscapeString(…, CTX_FILENAME)` (`common/string_utils.cpp:264`). |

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
| `sym export svg` | **stub(kicad-sch-plot)** | arg set ported; seam = `SymExportSvg` trait below. |
| `fp export svg` | **skel/stub(kicad-pcb-plot)** | minimal args; seam = `FpExportSvg`. |
| `pcb drc` | **stub(kicad-drc)** | full master arg set parsed (incl. master-only `--refill-zones`, `--save-board`); seam = `PcbDrc`. |
| `pcb export {brep,drill,dxf,gencad,gerber,gerbers,glb,ipc2581,ipcd356,odb,pdf,ply,pos,step,stl,svg,vrml,xao}` | **skel/stub(kicad-pcb-plot)** | registered with input/output args for help/usage; per-format arg sets are wave-B. |
| `pcb render` | **skel/stub** | registered. |
| `sch erc` | **stub(kicad-erc)** | full master arg set parsed; seam = `SchErc`. |
| `sch export {bom,dxf,hpgl,netlist,pdf,ps,python-bom,svg}` | **skel/stub(kicad-sch-plot/kicad-netlist)** | registered. |
| `jobset run` | **skel/stub** | registered (`-f/--file`, input, `-o`). |

Master adds `pcb import`/`pcb upgrade`/gerber subcommands and `pcb export hpgl`
to the tree; these are present in `kicad_cli.cpp` behind feature paths. Wave-A
mirrors the subcommands visible in the installed oracle plus master's
documented additions; the remaining ones are wave-B (note `pcb export hpgl`
exists in master's export list — add it when wiring kicad-pcb-plot).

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

- `cargo test -p kicad-cli-rs`: **21 passed** (15 golden + 6 corpus).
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
- pytest `test_common.py` subset (run via a `kicad-cli` shim symlink, since the
  full pytest deps — cairosvg/PIL/numpy — are not installable here): the 12
  assertions of `test_version`, `test_version_plain`, `test_version_commit`,
  `test_help` all pass. Full-suite closure (drc/erc/export image diffs) is
  wave-B.

## Deliberate omissions

- `gerber *`, `pcb import`, `pcb upgrade`, `sch upgrade`, IPC-API server: not in
  wave-A scope; not registered (or skeletal) — wave-B.
- Legacy/non-KiCad library conversion in `sym`/`fp upgrade` (`SCH_IO_MGR::
  ConvertLibrary`): out of scope; the C++ legacy-path diagnostics are emitted.
- `--variant` / `${VARIANT}` multi-output plumbing (`COMMAND::Perform`): not
  wired (no wave-A command uses it).
