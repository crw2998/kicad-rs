# kicad-rs conventions (read before working on any crate)

## Layout
- C++ source of truth: `/root/workspace/kicad` (KiCad master, shallow clone), **pinned at commit `87de73b20bb971b71dcf7f67d54867249acbeb98`** (2026-06-09). See "Corpus provenance" below — do **not** re-clone master tip.
- Rust workspace: `/root/workspace/kicad-rs`. Work ONLY inside your assigned `crates/<name>/` directory. Do not edit the root `Cargo.toml` except adding nothing — all shared deps are already declared; reference them from your crate's `Cargo.toml`. You MAY add crate-local dev-dependencies to your own crate's Cargo.toml.
- Test corpus: real KiCad files under `/root/workspace/kicad/qa/data` and `/root/workspace/kicad/demos`.
- Oracle: C++ `kicad-cli` 9.0.2 is installed system-wide. gcc is available for C oracle programs.

## Corpus provenance (read before re-creating `/root/workspace/kicad`)

The corpus is **upstream master pinned at `87de73b20bb971b71dcf7f67d54867249acbeb98`**
(2026-06-09), not master tip and not a 9.0.x tag.

- **Why that commit.** It defines exactly the file-format versions this port
  implements: `SEXPR_BOARD_FILE_VERSION 20260603`, `SEXPR_SCHEMATIC_FILE_VERSION
  20260512`, `SEXPR_SYMBOL_LIB_FILE_VERSION 20260508`. It is master as of this
  repo's first commit.
- **Why not master tip.** Upstream keeps bumping the format, so newer QA data
  fails to load with "created with a more recent version … dated 20260624 /
  20260629 / 20260818 / 20260819 / 20260828 / 20260901 or later". Cloning tip
  breaks ~15 test targets across kicad-pcb, kicad-sch, kicad-sexpr,
  kicad-settings, kicad-drc and kicad-zone-filler.
- **Why not `9.0.2` / branch `9.0`.** The oracle *binary* is 9.0.2, but the 9.0
  branch does not contain many files the tests read (e.g.
  `qa/data/pcbnew/issue24474/`, `qa/data/pcbnew/issue24523/`,
  `qa/data/eeschema/issue24328/`, `demos/jetson-agx-thor-baseboard/`).
- **Sparse set.** `qa/data` and `demos`, plus seven individual C++ files that
  tests read directly: `common/drc_rules.keywords`, `common/pcb.keywords`,
  `common/pcb_plot_params.keywords`,
  `common/drawing_sheet/drawing_sheet.keywords`, `common/gal/color4d.cpp`,
  `common/settings/builtin_color_themes.h`, `eeschema/schematic.keywords`.
  Checkout is ~800 MB; `.git` adds ~210 MB and can be dropped afterwards if the
  disk is tight.

Re-fetch:

```sh
mkdir -p /root/workspace/kicad && cd /root/workspace/kicad
git init -q && git remote add origin https://gitlab.com/kicad/code/kicad.git
git sparse-checkout set --no-cone '/qa/data/' '/demos/' \
  '/common/drc_rules.keywords' '/common/pcb.keywords' \
  '/common/pcb_plot_params.keywords' '/common/drawing_sheet/drawing_sheet.keywords' \
  '/common/gal/color4d.cpp' '/common/settings/builtin_color_themes.h' \
  '/eeschema/schematic.keywords'
git fetch --depth 1 --filter=blob:none origin 87de73b20bb971b71dcf7f67d54867249acbeb98
git checkout FETCH_HEAD
```

Tests that read the corpus must **skip with a message** when it is absent
(`eprintln!("C++ tree not available; skipping"); return;`), never `include_str!`
a path outside this workspace — that turns a missing corpus into a build
failure for the whole crate. Small fixtures that must be compiled in are
vendored under the owning crate's `tests/data/` (e.g.
`crates/kicad-cli/tests/data/jobset/common.kicad_jobset`).

## Toolchain
- cargo is at `$HOME/.cargo/bin/cargo` (run `source $HOME/.cargo/env` first, or use the full path).

## Code rules
- Canonical coordinates are `i32` nanometers (internal units). All intermediate products/distances use `i64` (or `i128` where the C++ uses extended precision). Never silently convert to f64 in correctness-critical paths; mirror the C++.
- Mirror C++ semantics bug-for-bug. When the C++ does something odd, port the oddity and add a `// NOTE(kicad parity):` comment.
- Errors: `thiserror` enums. No `unwrap()`/`expect()` in library code paths reachable from untrusted input (files).
- Keep module names close to the C++ file names so reviewers can map them (e.g. `shape_line_chain.rs` ← `shape_line_chain.cpp`).
- `#![forbid(unsafe_code)]` in every crate.
- Code must pass: `cargo test -p <crate>` and `cargo clippy -p <crate> --all-targets -- -D warnings`.

## Verification (mandatory)
- Port the relevant C++ unit tests from `/root/workspace/kicad/qa/tests/` into Rust `#[test]`s — cite the C++ test file in a comment.
- Add property tests (proptest) for algebraic invariants where applicable.
- Before finishing, run the full verification and paste the exact final output (test counts) into your report.

## Deliverables per crate
1. Working code + tests.
2. `crates/<name>/COVERAGE.md`: table of C++ source files/classes → ported / partially ported (what's missing) / deliberately omitted (why). List any semantic deviations.
3. Final report: what was ported, verification output (exact `cargo test` summary lines), known gaps.
