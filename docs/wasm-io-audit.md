# WASM I/O audit (Phase 5, agent 1 — wasm32 build enablement)

This is the contract between the wasm32 *build* work and the downstream agents
that supply real I/O and time on `wasm32-unknown-unknown`:

- **VFS agent (2)** — owns `crates/kicad-vfs`: must provide the byte-level file
  read/write/list backend that the library crates currently reach for via
  `std::fs`. Everything in the "file I/O" rows below is a function the VFS must
  eventually back (today these compile on wasm but return `Err`/panic at
  runtime because the browser has no `std::fs`).
- **Bindings agent (4)** — owns `crates/kicad-wasm`: must wire the API entry
  points so that file paths are resolved through the VFS rather than the OS, and
  must inject a wall/monotonic clock if time-budgeting is desired (see the
  "time" rows).

## How compilation was achieved

`std::fs`, `std::env`, and `std::path` **exist** on `wasm32-unknown-unknown` and
compile fine — they just fail or return empty at runtime. So almost no gating
was needed for *compilation*. Only two genuinely-unbuildable things existed:

1. `uuid` v4 refuses to compile on wasm32 without a randomness source.
2. (None else blocked the build.) `std::time::{Instant,SystemTime}::now()` *do*
   compile but **panic at runtime** on wasm32-unknown-unknown (no clock); these
   were gated so the wasm build does not trap.

## Changes made for the build

| Crate | Location | OS dependency | What I did | What bindings/VFS must provide |
|---|---|---|---|---|
| kicad-core | `Cargo.toml` | `uuid` v4 needs an RNG; wasm32 has no OS RNG → hard `compile_error!` | Added `[target.'cfg(target_arch="wasm32")'.dependencies] uuid = {..., features=["js"]}` so uuid routes through getrandom's web backend (`crypto.getRandomValues`) | Nothing — works in any browser/worker context that exposes WebCrypto. KIIDs get real v4 UUIDs. |
| kicad-pns | `src/time_limit.rs` | `std::time::Instant::now()` panics at runtime on wasm32 | cfg-gated: on wasm32 `TimeLimit` drops the `start` field and `expired()` always returns `false` (budget never trips → router runs each optimization pass to completion) | Optional: a monotonic clock (`performance.now()`) if browser time-budgeting of the router is wanted. Functionally correct without it, just not time-bounded. |
| kicad-plot | `src/format.rs` | `std::time::SystemTime::now()` panics at runtime on wasm32 | cfg-gated `unix_now()`: returns `0` (Unix epoch) on wasm32 | Optional: inject a real wall clock if plot creation-date headers (`%%CreationDate`, PDF `D:...`, ISO-8601) must be real timestamps. Deterministic-epoch output is otherwise fine and arguably better for reproducibility. |

## File I/O sites that COMPILE but need the VFS at runtime

These are `std::fs` calls in **library** (non-test) code. They build on wasm32
but will `Err` at runtime until routed through the VFS. The bindings layer
should keep these path-based APIs but resolve the path via the VFS, or callers
should hand pre-read bytes to the in-memory parser variants instead.

| Crate | Function / site | std API | Kind | Runtime on wasm today |
|---|---|---|---|---|
| kicad-settings | `json_settings.rs:583` `load_from_file`, `:627` `save_to_file` | `fs::read_to_string`, `fs::write` | settings JSON load/save | returns `Err` |
| kicad-settings | `project_file.rs:432` load, `:456` save | `fs::read_to_string`, `fs::write` | `.kicad_pro` load/save | returns `Err` |
| kicad-sch-conn | `schematic.rs:247` `load` | `fs::read` | reads a `.kicad_sch` by path | returns `Err` |
| kicad-wks | `ds_data_model.rs:180` `load_drawing_sheet` | `fs::read` | drawing-sheet `.kicad_wks` load | returns `Err` (falls through to default sheet) |
| kicad-netlist | `model.rs:942` (sym-lib-table read), `netclass.rs:40` (`.kicad_pro` read) | `fs::read_to_string` | lib-table / project-file lookups for netlist export | returns `Err` (treated as "not found") |
| kicad-erc | `lib.rs:34` (project file), `lib_symbol_issues.rs:205,214` (sym-lib-table global+local), `:272` (symbol lib file) | `fs::read_to_string`, `fs::read` | ERC reads project + symbol library tables + library files for lib-symbol parity checks | returns `Err` (those ERC sub-checks no-op / skip) |
| kicad-pads | `import.rs:71` `import_file`, `pads_common.rs:82` file read, `:143` `read_dir` | `fs::read_to_string`, `fs::read`, `fs::read_dir` | PADS ASCII import reads a file / scans a directory | returns `Err` |
| kicad-pcb-plot | `pcb_plotter.rs:474,477` write output | `fs::create_dir_all`, `fs::write` | writes plotted gerber/svg/pdf bytes to disk | returns `Err`; **prefer** the in-memory variant that returns the bytes for the bindings layer to hand to the VFS |
| kicad-drc | `run_all.rs:475` | `fs::read` | **TEST-ONLY** (`#[cfg(test)]`) — not in the lib build | n/a |

Note: the in-memory parser/serializer paths (parse-from-`&[u8]`,
serialize-to-`String`/`Vec<u8>`) already exist throughout these crates and are
the wasm-friendly surface — the `fs::*` wrappers above are convenience entry
points. The bindings layer should prefer the byte/string variants and let the
VFS own the actual storage.

## Environment-variable lookups (compile + run, degrade gracefully)

`std::env::var`/`vars` return `Err`/empty on wasm32 (no panic). All current
sites already treat absence as a default, so they are safe — but they are the
hooks where browser-side config would be injected.

| Crate | Site | Env var(s) | Behavior on wasm | What bindings might supply |
|---|---|---|---|---|
| kicad-fab | `gendrill_excellon_writer.rs:426` | `KICAD_FAB_VERSION` | falls back to `"9.0.2"` | optional override of the drill-header version string |
| kicad-erc | `lib_symbol_issues.rs:147,154` | text-variable expansion via `env::var`/`env::vars` | no vars found → no substitution | project text-variables, if ERC parity needs them |
| kicad-erc | `lib_symbol_issues.rs:184` | `KICAD_CONFIG_HOME` | `None` → global sym-lib-table path not resolved → check skipped | config-home equivalent, if global lib parity is wanted |

(`std::env::temp_dir` / `std::env::set_var` also appear in kicad-pads and
kicad-erc but only inside `#[cfg(test)]` blocks — not in the wasm lib build.)

## Not an issue for wasm

- `std::process` / `std::net` / `std::thread`: only in `kicad-cli` (out of scope).
- All heavy compute crates (math/geometry on `i_overlay`/`rstar`/`kurbo`,
  zone-filler, pns router, drc, connectivity) are pure-CPU and compile + run on
  wasm32 with no I/O. `getrandom` is only pulled in via uuid.
