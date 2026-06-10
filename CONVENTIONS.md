# kicad-rs conventions (read before working on any crate)

## Layout
- C++ source of truth: `/root/workspace/kicad` (KiCad master, shallow clone).
- Rust workspace: `/root/workspace/kicad-rs`. Work ONLY inside your assigned `crates/<name>/` directory. Do not edit the root `Cargo.toml` except adding nothing — all shared deps are already declared; reference them from your crate's `Cargo.toml`. You MAY add crate-local dev-dependencies to your own crate's Cargo.toml.
- Test corpus: real KiCad files under `/root/workspace/kicad/qa/data` and `/root/workspace/kicad/demos`.
- Oracle: C++ `kicad-cli` 9.0.2 is installed system-wide. gcc is available for C oracle programs.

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
