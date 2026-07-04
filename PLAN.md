# KiCad → Rust → WASM → Browser: Project Plan

Goal: (1) translate KiCad's headless core from C++ to Rust, (2) compile it to wasm32,
(3) run it in the browser behind a TypeScript UI shell. C++ source of truth is a shallow
clone of KiCad master at `/root/workspace/kicad`; oracle is `kicad-cli` 9.0.2 (apt).

Strategy: translate the GUI-independent core faithfully with differential verification
against C++ KiCad; re-implement the interactive layer web-natively (WebGL2 renderer
replacing GAL, TypeScript shell replacing wx dialogs). Out of scope: 3D viewer/OCC/STEP,
ngspice simulation (wasm-ngspice possible later), Python/SWIG, IPC API server, libgit2,
printing, cvpcb/pcb_calculator/bitmap2component/pagelayout-editor, exotic importers
beyond Eagle/Altium (first pass).

## Verification backbone
- Oracle: `kicad-cli` 9.0.2 for exports/DRC/ERC reports and re-save comparisons.
- Corpus: `kicad/qa/data` + `kicad/demos` (272 boards, 396 schematics, 44 sym libs,
  1140 s-expression files total).
- Per-crate: ported C++ unit tests from `kicad/qa/tests`, proptest invariants,
  C-oracle differential tests (e.g. float formatter vs glibc snprintf).
- Every task must pass `cargo test -p <crate>` + `cargo clippy -- -D warnings` and
  ship a COVERAGE.md (ported / partial / omitted, semantic deviations).

## Phases
- **Phase 0 — Infrastructure** (DONE): oracle install, corpus, Rust workspace,
  dependency selection (see "Library map" below).
- **Phase 1 — Foundation crates** (IN PROGRESS): kicad-core, kicad-math (base +
  shapes), kicad-sexpr (+ %.10g formatter), kicad-eval, kicad-settings, kicad-font,
  kicad-plot.
- **Phase 2 — Data models & native file formats**: pcb model + .kicad_pcb IO,
  sch model + .kicad_sch/.kicad_sym IO, drawing sheet, legacy formats, importers
  (Eagle/Altium). Keystone test: load→save every corpus board, semantic-diff vs
  C++ load→save.
- **Phase 3 — Engines**: connectivity, connection graph, netlist exporters, ERC,
  DRC rules + engine (provider groups), zone filler, PNS router. Differential
  reports/geometry vs kicad-cli.
- **Phase 4 — Headless CLI parity**: Rust kicad-cli clone passing upstream
  qa/tests/cli pytest suite.
- **Phase 5 — WASM port**: wasm32 build, VFS (OPFS sync handles in worker +
  IndexedDB), wasm-bindgen/tsify API shaped like KiCad's IPC API, handles/IDs not
  serialization, optional wasm-bindgen-rayon threads, differential harness under Node.
- **Phase 6 — Browser app**: glow/WebGL2 GAL (instanced SDF capsules + i_triangle/
  lyon tessellation, tiny-skia golden backend), view layer, painters, read-only
  viewer milestone, tool framework (async/await replacing libcontext fibers),
  editing tools + undo/redo, router UI, TypeScript shell (dialogs, library browser,
  DRC panel), schematic editor. KiCanvas (MIT) is the architecture reference.
  **Expanded plan: `docs/gui-plan.md`** — canvas pixel-parity vs the real KiCad GUI
  (Xvfb reference rig, proven deterministic) + `pcbui` sister binary for UI-action parity.
- **Gerber viewer**: gerber_parser crate + hand-ported Excellon reader.

## Library map (validated June 2026, all GPL-compatible)
Geometry: i_overlay 7 (integer booleans/offset), i_triangle 0.45, rstar 0.13,
delaunator 1, kurbo 0.13. Core: uuid, natord (reference), thiserror, petgraph (ph3),
rayon (ph3; sequential fallback on wasm). Parsing: hand-rolled sexpr lexer/writer +
%.10g formatter (no crate suffices); serde_json + jsonschema; cfb (Altium),
quick-xml/roxmltree (Eagle), zip/flate2/ruzstd, csv. Eval: hand-port libeval
(evalexpr is AGPL — rejected). Plot: gerber-types, krilla (PDF), dxf, tiny-skia +
png; hand-roll SVG/PS/Excellon. Fonts: skrifa + harfrust + fontdb + kurbo; Newstroke
via build-time codegen from CC0 source. WASM: wasm-bindgen + tsify + ts-rs,
serde-wasm-bindgen, indexed_db_futures, OPFS, gloo-net, wasm-bindgen-rayon (opt-in),
dlmalloc, core-in-a-worker + comlink-style RPC. Rendering: glow (not wgpu — Naga
bloat on WebGL2 path), GAL trait kept WebGPU-ready. Image diff: image-compare + dify
(dssim is AGPL — rejected).

## Environment constraints
- This container has 1.9 GiB RAM, no swap: always `CARGO_BUILD_JOBS=2` and
  `--test-threads=2`; subagents run sequentially; corpus tests stream files one at
  a time; files >16 MB handled in #[ignore]d tests.
- Container is crash-prone: commit after every completed crate/task.
