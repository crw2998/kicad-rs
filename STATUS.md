# Status report

_Last updated: 2026-10-23 (DRC / fill / route / autoroute performance: 5-40x faster,
results unchanged; see the 2026-10-23 section). 2026-10-21: pcbr routing-friction fixes from the powerbank attempt C. 2026-10-19: pcbr `.kicad_dru` parity + full-DRC memory fix. Phase 5 — WASM port — complete 2026-06-12: 392 wasm-vs-native
comparisons with 0 unexplained diffs; workspace 185 suites green._

## Phase 0 — Infrastructure: DONE
- kicad-cli 9.0.2 installed (oracle), gcc (C oracle programs), Rust stable 1.96.
- Workspace with 7 crates, pinned deps resolved, corpus identified (1140 s-expr files).

## Phase 1 — Foundation crates

| Crate | Status | Verification |
|---|---|---|
| kicad-core | **DONE** | 59 tests green (KIID qa tests, 34 StrNumCmp pairs, 48 rescale cases, proptests); clippy clean |
| kicad-math (base) | **DONE** | 70 tests green (qa/tests/libs/kimath data ported exactly); clippy clean |
| kicad-math (shapes) | **DONE** | 172 tests total green, 17/17 suites (SHAPE_LINE_CHAIN/POLY_SET/collisions; boolean ops on i_overlay; exact C++ test data); clippy clean |
| kicad-sexpr | **DONE** | DSNLEXER + OUTPUTFORMATTER + FormatDouble2Str byte-verified vs compiled C oracle (~42k cases); corpus: 1140 files tokenized (66.7M tokens), 1134 round-trip to tree (2 upstream files are paren-damaged; 4 >16MB files in #[ignore]d test) |
| kicad-eval | **DONE** | libeval_compiler port incl. lemon grammar quirks; all qa test cases ported; VM-vs-treewalk proptest equivalence; clippy clean |
| kicad-settings | **DONE** | JSON_SETTINGS/params/migrations; 289 corpus .kicad_pro load+round-trip with unknown-field preservation; clippy clean |
| kicad-font | **DONE** | Newstroke codegen (65487 glyphs, FNV hash verified vs C oracle), STROKE_FONT, layout/metrics, markup parser; 19 tests green; clippy clean |
| kicad-plot | **DONE** | PLOTTER base + Gerber/SVG/PS/DXF/PDF backends; 63 tests green incl. byte-equal header/aperture/flash oracle checks vs `kicad-cli pcb export gerbers`; gerber_parser/roxmltree/lopdf re-parse validation; clippy clean |

**PHASE 1 COMPLETE.** Workspace check (2026-06-10): `cargo test --workspace` — all 49
test binaries pass, 0 failures (1 test deliberately #[ignore]d: 85 MB-board round-trip
exceeds this container's RAM). `cargo clippy --workspace --all-targets -- -D warnings`
clean.

## Phase 2 — Data models & native file formats

| Crate | Status | Verification |
|---|---|---|
| kicad-eda | **DONE** | Shared model crate: eda_text, eda_shape (arc math vs C++ qa data), stroke_params, title_block, page_info (moved from kicad-plot, re-exported), lib_id, embedded_files (zstd decode), KICAD_FORMAT Prettify/io utils |
| kicad-pcb | **DONE** | Full board model + PCB_IO_KICAD_SEXPR parser (9211 C++ lines, format versions 4..20260603) + writer. Keystone: 271 boards (incl. 85 MB jetson) + 375 .kicad_mod model-round-trip + byte fixpoint; 94 current-format boards byte-diffed vs originals (48 verified diff classes, zero unexplained); pcbnew 9.0.2 python resave differential on 28 boards, zero non-whitelisted diffs; 432-keyword table verified vs pcb.keywords; qa test_kicad_sexpr.cpp ported both halves |
| kicad-sch | **DONE** | Full eeschema model + parser + writer. 396/396 .kicad_sch, 44/44 .kicad_sym, 224/224 system libs (22078 symbols) parse + model-round-trip + byte fixpoint; 223 current-format files byte-diffed (28 verified diff classes, zero unexplained); 13 hand-derived spot checks; qa ports (sch_pin, lib_part, issue24403 i18n, #22241 parse-error gate) |
| kicad-wks | **DONE** | Drawing-sheet model + parser + writer + default sheets; corpus round-trip byte-fixpoint; keyword table verified vs drawing_sheet.keywords; 48 tests |

**PHASE 2 COMPLETE.** Workspace check (2026-06-10): `cargo test --workspace`
— 63 test binaries, 0 failures (1 deliberate #[ignore]: >16MB-file sexpr
round-trip). `cargo clippy --workspace --all-targets -- -D warnings` clean.
Run heavy corpus suites with `--test-threads=1` and `CARGO_PROFILE_DEV_DEBUG=0`
on this container (threads=2 OOMs save_corpus; debuginfo overflows the disk).

Phase-2 scope still open (deferred, tracked for later): legacy (pre-sexpr)
formats and Eagle/Altium importers from the original PLAN.md Phase-2 list.

Oracle note: the C++ tree is master (board 20260603 / sch 20260512) while the
installed kicad-cli/pcbnew oracle is 9.0.2 (board 20241229) — the keystone
therefore combines (a) model round-trip + byte fixpoint over the full corpus,
(b) byte diffs vs current-format originals with exhaustive diff-class
accounting, and (c) semantic differential vs pcbnew 9.0.2 python resaves
behind a documented version-gap whitelist. Per-crate COVERAGE.md has the tables.

## Phase 3 — Engines

| Crate | Status | Verification |
|---|---|---|
| kicad-connectivity | **DONE** | CN algo/clusters/ratsnest (delaunator+MST)/from_to_cache + effective shapes; 45/45 corpus boards net-consistent (7212 items); kicad-cli drc unconnected oracle 15 exact + 2 whitelisted |
| kicad-sch-conn | **DONE** | SCH_CONNECTION + CONNECTION_GRAPH (driver ranking, bus propagation, hier merging) + sheet-path hierarchy; pin-partition equality vs kicad-cli netlist 48/48 schematics (1 whitelisted name); qa bus/label/nc ports |
| kicad-drc | **DONE** | Rules lexer/parser (49/49 .kicad_dru), pcbexpr on kicad-eval, EvalRules, all 28 test providers (creepage + library_parity stubs documented), board_adapter, JSON/text reports; per-group kicad-cli oracles zero-unexplained; 122+ tests |
| kicad-netlist | **DONE** | kicadsexpr/kicadxml/orcadpcb2/cadstar/pads/allegro; 31/31 schematics byte-equal (normalized) vs kicad-cli per format; spice deferred (sim model lib) |
| kicad-erc | **DONE** | ERC_TESTER checks + pin matrix + reports; 17 qa erc test ports; 26-schematic kicad-cli oracle zero non-whitelisted |
| kicad-zone-filler | **DONE** | ZONE_FILLER port; 46/46 fill qa cases; stored-fill differential 31 boards (~716 zone-layer fills) + pcbnew 9.0.2 python refill oracle 14 boards, all divergences classified; thermal spokes feed DRC starved-thermal |
| kicad-teardrop | **DONE** | TEARDROP_MANAGER (curved/straight/two-segment, bezier); 7 stored-teardrop corpus boards (nanometer-exact curved cases); qa ports; 12 tests |
| kicad-pns | **DONE** | Full router library: world model (NODE overlay semantics proptested), walkaround, topology, shove+springback, optimizer, line placer (3 modes), dragger, diff-pair + meander machinery, ROUTER facade, headless board iface on DrcEngine, qa pns_regressions replay 6/8 PASS (1 fixture unresolvable in C++ too, 1 needs Edge.Cuts sync); 133 tests |

**PHASE 3 COMPLETE.** Workspace check (2026-06-11): `cargo test` in 3 batches
(foundation+formats / engines / zone-filler+pns) — 101 test binaries, 0
failures. `cargo clippy --workspace --all-targets -- -D warnings` clean.
Fixed during verification: oracle_resave now sequences the python resave
before any Rust parse and holds one parsed board at a time (vme-wren OOMed
the old ordering).

i_overlay resolution: the Phase-1 risk is CLOSED. Verdict GO — vertex-exact
Clipper2 parity is impossible by construction (round-join vertex placement)
but DRC parity holds across all qa fill regressions; divergences bounded by
arc tolerance. Two real fixes landed: kicad-math corner_join round-join step
(offsets dipped 2x max_error) and a vendored i_overlay 7.0.0 patch
(third_party/i_overlay, [patch.crates-io]) fixing a frag-solver collinear-
overlap bug (wrong booleans >16k segments) + unbounded find_contour walk;
upstreamable diff in kicad-math/COVERAGE.md.

Phase-3 deferred items (documented per-crate): creepage + library_parity DRC
providers; matched-length time domain; SPICE netlist (sim model lib); PNS
multi/component draggers + DP/meander placer shells + text/dimension/edge
sync; incremental connectivity/connection-graph recalculation.

## Phase 4 — Headless CLI parity

| Crate | Status | Verification |
|---|---|---|
| kicad-pcb-plot | **DONE** | PCB_PLOTTER/PlotStandardLayer/BRDITEMS_PLOTTER; 491 gerber files across 22 boards: 489 byte-exact (normalized), 2 semantic-whitelisted; SVG/PDF structural parity; qa plot test ports |
| kicad-fab | **DONE** | Excellon/gerber drill, pos, IPC-D-356, GenCAD; 850 drill + 238 pos comparisons byte-exact vs kicad-cli, 68 gencad sections; IPC-2581/ODB deferred (not pytest-exercised) |
| kicad-sch-plot | **DONE** | SCH_PLOTTER + all item renderers incl. stroke text (GetTextBox/PlotPinTexts ports); full-structural SVG oracle, pin-number/label text EXACT on 14 schematics; 5 real plot bugs found+fixed via image diffing |
| kicad-pads | **DONE** | PADS ascii importer (81 C++-test ports); active pytest contract satisfied |
| kicad-cli (bin kicad-cli-rs) | **DONE** | Hand-rolled argparse byte-matching C++ help/errors; full command tree; jobset subsystem + executor; gerbview subset (gerber info/diff/convert png, ~2.3k lines) for the test_gerber suite; legacy .brd reader wired |

**PHASE 4 COMPLETE.** Workspace check (2026-06-12): `cargo test` in 4 batches
(foundation+formats / engines / zone-filler+pns / plot+fab+cli) — 136 suite
results, 0 failures. `cargo clippy --workspace --all-targets -- -D warnings`
clean (23 crates).

**KEYSTONE — upstream qa/tests/cli pytest suite vs kicad-cli-rs: 96 of 103
CLI-parity tests pass** (full-suite run 2026-06-12 on the 4-core/3.8 GiB
instance: `106 passed, 2 failed, 5 skipped in 101s`; the extra 10 passes are
`test_utils.py`, the suite's own comparison-utility self-tests, excluded from
the parity count). The formerly env-blocked 600-850 dpi image comparisons were
re-run at full resolution: `test_pcb_export_svg[ZoneFill-4.0.7]` (850 dpi) and
`test_sch_export_svg[basic_test_nobg_bnw_nods]` (600 dpi) now PASS.
Non-passes, itemized: 1 failed = upstream's ZoneFill-Legacy B.Cu golden is
unreproducible by ANY 9.0.2 tooling (we match 9.0.2 kicad-cli to 0.013%);
1 failed = `test_sch_export_svg[basic_test]` differs ONLY in drawing-sheet
furniture (border/grid labels/title block — diff image inspected at 600 dpi),
the documented kicad-wks `SyncDrawItems` renderer no-op; 5 = upstream's
own skips. STEP/render/3D permanently out of scope (no OpenCascade path).
Remaining wired-but-deferred: spice netlist, pos-gerber flavor, drill maps,
gbrjob, full DRC provider wiring into run-all (dimensional/silk/courtyard
groups verified standalone, not yet in the unified driver).

## Phase 5 — WASM port: DONE (2026-06-12, 4-core/3.8 GiB instance)
Subagent plan (6 agents: 2 Fable, 4 Opus): (1) wasm32 build enablement
[Opus]; (2) VFS + worker architecture [Fable]; (3) kiapi API surface design
[Opus]; then (4) bindings implementation [Opus] → (5) Node differential
harness, the phase keystone [Fable]; (6) optional rayon threading [Opus].
1-3 parallel, then 4 → 5; 6 anytime after 1.

**Wave 1 (agents 1-3) COMPLETE:**

| agent | result |
|---|---|
| 1 wasm32 enablement | All 25 library crates check on `wasm32-unknown-unknown` (kicad-cli stays native-only). Only true blocker: uuid v4 RNG → `js` feature (WebCrypto) on wasm. Runtime-trap gates: kicad-pns `TimeLimit` (no `Instant` on wasm — router budget disabled, wire `performance.now()` later) and kicad-plot `unix_now()` (epoch stub). Gate script `scripts/check-wasm.sh`; IO contract for downstream agents in `docs/wasm-io-audit.md`. |
| 2 VFS + worker (Fable) | `kicad-vfs`: sync `Vfs` trait + `NativeFs` / `MemFs` / `OpfsFs` backends. OPFS strategy = pre-opened sync-access-handle pool (wa-sqlite style; async confined to mount/top-up; manifest in `pool/m`; temp+rename atomic saves; mount self-heals). IndexedDB tier = snapshot-in / coalesced write-behind over MemFs's dirty log — **no COOP/COEP needed** (only future rayon needs it). Mem+OPFS share one `FsTree` core; contract suite parameterized over NativeFs AND MemFs pins semantics to real std::fs (28 tests + 6 proptests). `web/`: worker RPC protocol + client + IDB storage adapter (TS, strict tsc clean). Architecture doc `docs/wasm-architecture.md`. |
| 3 kiapi API surface | `kicad-wasm`: compiling skeleton, design in `docs/wasm-api-design.md`. Opaque u32 doc handles in a `Registry` under one `Session` entry class (models carry lifetimes/!Send internals — JS classes rejected); items addressed by KIID strings; structured `ApiError` via tsify (no panics across the boundary); tsify+serde-wasm-bindgen for all DTOs. v1 matrix: board open/parse/save/query + DRC/zone-fill/plot/fab wired as skeletons; sch ops blocked on the sch-conn loader injection. Full dep chain checks on wasm32. |

Wave-1 verification (2026-06-12): `cargo check --workspace` clean;
`scripts/check-wasm.sh` 25/25 ok; `cargo test -p kicad-vfs -p kicad-wasm`
38 passed 0 failed; `cargo clippy --workspace --all-targets -- -D warnings`
clean.

**Wave 2 (agents 4, 6) COMPLETE:**

| agent | result |
|---|---|
| 4 bindings implementation | Every v1 operation implemented (board open/parse/save/query, runDrc, refillZones, plotBoard svg/pdf/dxf/ps/gerber→bytes, exportFab ×5, and the schematic side via the new `kicad-sch-conn` `SheetReader`/`load_with` injection: open/save/hierarchy/6 netlist formats/runErc/plotSchematic). Stopgap VfsBackend retired for `kicad_vfs::VfsHandle`; wasm worker seam (`wasm_seam.rs`) synced with `web/src/worker.ts`. Differential tests: 24/24 — full Session API over 14 boards + 7 hierarchical schematics equals direct crate calls (saves byte-equal; DRC/ERC/netlists/plots/fab identical; documented envelope: legacy-file uuid minting + timestamps). cdylib links for wasm32; wasm-bindgen-cli 0.2.123 generates js+d.ts with the full typed surface. |
| 6 rayon (optional) | `parallel` feature (default OFF) on kicad-zone-filler: the three engine-free Sync-safe loops (fill-DAG scan, via/pad conditional flashing) via order-preserving par_map. Fill wave stays sequential (`!Sync` Rc/RefCell DRC snapshot caches; Sync-conversion of kicad-drc scoped as future work); kicad-drc untouched ("not worth it" documented). Determinism gate: 7 corpus boards refill byte-identical off-vs-on (`scripts/check-parallel-determinism.sh`); 73 tests green both states. Honest benchmark: ~3% on issue7325, noise on small boards. wasm: `parallel` = sequential fallback on stable wasm32; real threads behind `parallel-wasm-threads` (nightly atomics; COOP/COEP documented §9.1). |

**KEYSTONE (agent 5, Fable) — Node wasm-vs-native differential harness:
392 comparisons, 0 unexplained diffs.** `scripts/run-wasm-diff.sh` runs the
real wasm32 cdylib (`[profile.wasm-diff]`, wasm-bindgen `--target nodejs`,
Node 22) through the actual worker seam (vfs_mount_memory → Session.mounted()
→ ops → vfs_take_dirty) vs a native reference runner on the same operation
manifest. 33 corpus cases (26 boards incl. stonehenge, video 5.8 MB,
vme-wren 69 MB; 7 hierarchical schematics) × (save, nets, items, DRC,
SVG/gerber/DXF plots, 5 fab outputs, zone refill+save; sch: hierarchy,
6 netlists, ERC, save, plot): EQUAL 244, NORMALIZED-ts 120, NORMALIZED-uuid
25+3, DIFF 0. uuid normalization admitted only where a native double-load
probe proves parser nondeterminism on that input; every load-stable input is
EQUAL or ts-only. Zone-fill/geometry stack byte-identical x86-64 vs wasm32;
all 25 DXF plots byte-equal. Full table: harness/wasm-diff/RESULTS.md.
Real wasm bugs found+fixed by the harness: kicad-sch-conn rooted-path
handling (std::path::absolute unsupported + `is_absolute("/x")` false on
wasm32-unknown-unknown → lexical normalize + has_root()); plot_board
single-mode file_name was "."; Board.file_name unset by open_board.
Not in harness scope (documented): PDF/PS plot comparison (compressed
streams/dates need their own normalizers); jetson 85 MB (RAM); one Node
segfault flake on issue3812 DXF under memory pressure (4/4 re-runs clean).

**Remaining for true in-browser verification (needs a real browser; not
runnable on this box):** OpfsFs runtime (mount, pool top-up, two-tab Busy,
crash-heal), `vfs_mount_opfs` seam, IndexedDB write-behind in a live worker,
optional `performance.now()` injection (plot dates, pns TimeLimit), and
`parallel-wasm-threads` (nightly atomics build + COOP/COEP).

**PHASE 5 COMPLETE.** Workspace check (2026-06-12, `scripts/phase5-verify.sh`):
`cargo test` in 4 batches (foundation+formats+vfs / engines / zone-filler+
pns+wasm at O1 / plot+fab+cli) — 185 suite results, 0 failures.
`cargo clippy --workspace --all-targets -- -D warnings` clean (25 crates).
`scripts/check-wasm.sh` 25/25. Keystone: 392 wasm-vs-native comparisons,
0 unexplained diffs (see above).

## Handoff notes for the next instance (more vCPU/RAM expected)
- Everything below "Container/ops notes" was tuned for a 2-core/1.9 GiB/7.9 GiB
  box. On bigger hardware: raise CARGO_BUILD_JOBS, drop --test-threads=1, and
  the whole workspace may test in one pass again (keep CARGO_INCREMENTAL=0 +
  DEBUG=0 unless disk is plentiful). DONE 2026-06-12: the formerly env-blocked
  600-850dpi pytest image comparisons were re-run on the 4-core/3.8 GiB
  instance — 2 pass at full resolution; 1 fails only on drawing-sheet
  furniture (the documented kicad-wks renderer gap). See the keystone block.
- pytest harness: KICAD_CLI=<path to target/debug/kicad-cli-rs> selects our
  binary for /root/workspace/kicad/qa/tests/cli.
- Subagent conventions that worked: per-crate ownership (one agent per crate;
  same-crate concurrency only with explicit file-ownership lists), every prompt
  carries the resource preamble + "your final message is data", oracle-first
  verification with explicit normalization/whitelist discipline, commit+push
  per milestone (this repo's history is the audit trail).

## Known risks / deviations being tracked
- i_overlay vs Clipper2: RESOLVED in Phase 3 (see Phase 3 section) — GO verdict,
  vendored patch in third_party/i_overlay pending upstreaming to iShape-Rust/iOverlay.
- Arc metadata is dropped on boolean-op intersection vertices (C++ behaves the same).
- kicad-core SeedGenerator produces different byte streams than boost mt19937 (semantics
  preserved, not bytes).
- Two corpus files (royalblue54L_feather) are paren-unbalanced upstream; tolerated by
  KiCad's per-document parser, asserted as expected failures in our generic tree parser.
  (Phase 2 confirmed: as .kicad_mod footprints they load fine — the suspicious parens
  are inside quoted strings; the board-level parser asserts the observed behavior.)
- Phase-2 writer parity gaps (each NOTE(kicad parity)-commented + in COVERAGE.md):
  render caches dropped on save (need font rendering, Phase 3+); board (variants)
  written name-sorted vs C++ insertion order; lib-drawing uuid tie-break replaced by
  stable insertion order (C++ is random per load); sch ordinal-instance pick
  approximates GetOrdinalPath; EmbedFonts() not ported; ellipse payloads
  parsed-but-dropped (absent from all released files).

## Container/ops notes
- 1.9 GiB RAM, no swap: CARGO_BUILD_JOBS=2, --test-threads=2. One earlier subagent
  OOM'd while reporting (its work was complete and verified). Since 2026-06-10
  parallel subagents are OK (memory situation adjusted) — keep per-cargo limits;
  concurrent agents serialize on the cargo lock ("Blocking waiting for file lock"
  is normal).
- 7.9 GiB disk, fills up fast: run `rm -rf target/debug/incremental` or `cargo clean`
  between phases; `apt-get clean` after installs. Disk hit 100% once after Phase 1
  (resolved with cargo clean; clippy re-verified clean afterwards).
- Build flags for this container: ALWAYS `CARGO_INCREMENTAL=0` (saves disk; also,
  deleting incremental/ under an active rustc corrupts the build — learned the hard
  way) and `CARGO_PROFILE_DEV_DEBUG=0` (debuginfo overflows the disk). Zone-fill-
  heavy tests need `CARGO_PROFILE_DEV_OPT_LEVEL=1` (O0 fills ~30x slower). Full
  workspace tests no longer fit in one target dir: run in batches with
  `rm -rf target/debug` between (see Phase 3 check). Heavy corpus suites:
  `--test-threads=1` (two big boards in RAM OOMed threads=2).
- Remote: `colewinstanley@colewinstanley.com:/git/kicad-rs.git` (SSH key auth, works
  non-interactively). Branch `master`. Push after every milestone commit.

## 2026-10-19 — `.kicad_dru` parity in pcbr (powerbank power board)

Brief: `/mnt/agent/scratch/kicad-rs-rule-parity/BRIEF.md`; results and per-rule
counts: `RESULTS.md` beside it. Branch `fix-pcbr-friction-findings`.

- **pcbr reads the sibling `.kicad_dru`** (finding 1) wherever it reads the
  `.kicad_pro`: drc/status/conflicts, fill, route/autoroute (router clearance
  resolver), zone connections, outline, locate. A rule file that fails to parse or
  compile stops the command with the engine's messages. `drc --json` names
  `rules.{project,rule_file}`, adds `by_rule` and per-row `rule`/`uuid`.
- **`memberOfFootprint()`** (finding 2) ported (`testFootprintSelector`); rule-file
  errors now fail `prepare_drc` and are printed by `kicad-cli-rs pcb drc`.
- **Full DRC memory** (finding 4): the silk-clearance candidate builder deep-copied
  a pour fill per silk stroke (6.4 M candidates). Full `kicad-cli-rs pcb drc` on the
  power board: abort at 2.9 GB after 370 s → 27 s / 0.19 GB (KiCad 9.0.2: 5 s /
  0.45 GB), report byte-identical. Also append-then-simplify mask/sliver unions,
  shared rule-condition items, exact bbox pre-filters in kicad-math collisions.
  Knobs: `KICAD_RS_DRC_TRACE=1`, `KICAD_RS_DRC_NO_ERROR_LIMIT=1`.
- **Router max clearance**: `build_from_board` now does `SetMaxClearance(worst +
  epsilon)`; the 0.8 mm default let the optimizer cut under any rule > 0.8 mm.
- Parity on the power board (KiCad 9.0.2 refilled reference, 499-row capped
  clearance list): every KiCad clearance row is reported by pcbr with the same item
  pair, rule and actual distance; unconnected 418 vs 416 (GND 155 vs 153, all other
  nets equal); track_width split identical net by net.
- Creepage provider remains the documented stub (brief Task 4, out of scope).
- Toolchain moved to Rust 1.99: its new clippy lints fixed (mechanical) so
  `-D warnings` passes for the touched crates and their dependencies.

## 2026-10-21 — pcbr friction from the powerbank routing attempt C

Brief: `/mnt/agent/scratch/kicad-rs-friction-attemptC/BRIEF.md` (fixtures beside
it). Branch `fix-pcbr-friction-findings`.

- **`fill` panic** (finding 1): a stored zone fill that is a zero-area sliver
  unfractures to a polygon with no outline, and `split_collinear_outlines` indexed
  it (the C++ reads the same empty vector — undefined behaviour). Skipped there; the
  following union drops it. `fill --region` on the power board fills again. Tests in
  kicad-math and kicad-zone-filler carry the sliver.
- **Route refusals** (finding 2): blockers are measured per layer the attempt used
  at each pad (plus, for a dip, the inner layer beside the pad, marked
  `via_landing`), so an F.Cu pad is no longer "blocked" by B.Cu/In1/In2 pours at
  0.000 mm. Each blocker carries the rule it is held to (`required_mm`, `rule`).
  New JSON `attempted`, `escape` (can a track start on each endpoint pad and
  flood-fill its way out: is the failure AT a pad or between them) and `floor`
  (see below), mirrored in the prose. Copper pours are not obstacles to the router
  (PNS syncs only rule-area keepouts, as KiCad does; `fill` knocks a pour back), so
  refusals no longer name pours at all — the brief's premise that `route` treats
  pours as obstacles was wrong, and `locate --grid` and `route` now agree.
- **`autoroute --timeout S`** (finding 3) stops before its next router call and
  keeps/writes what it committed (`timed_out`, `not_attempted_connections`);
  `--budget-per-connection S` stops a connection's alternatives; `--rip-up-any`
  lets rip-up rip and re-route unlocked nets outside the pass under the same
  strict-gain rule. Measured on the six-net batch with `--timeout 240`: stopped at
  259 s, 7 connections kept and written, 5 listed as not attempted.
- **Clearance overrides** (finding 4a): `drc` warns (`clearance_overrides`) when a
  pad/footprint `(clearance …)` is smaller than a rule it replaces. U103 with its
  stock `(clearance 0.2)` restored: "footprint clearance 0.200 mm overrides rule
  'HV-internal to low-voltage creepage (outer surface)' (4.000 mm)".
- **Package floor** (finding 4b): `drc --floor [--floor-width W]` lists pads no
  track can leave under the rules (every point of the pad too close to an other-net
  pad of its own footprint). Power board, tiered rules, 0.127 mm: 32 pads in 8
  parts (the brief's `package_floor.py`: 54 pad pairs in 8 parts). `route` names a
  floored endpoint and tells a PACKAGE floor (no width fits) from a WIDTH floor
  (names the widest track that does fit).
- New pcbr module `rule_probe.rs` (probe tracks in a scratch DRC snapshot) backs the
  last three. Tests: pcbr §39 (rule diagnostics), §40 (autoroute budgets).

## 2026-10-23 — performance: DRC, fill, route, autoroute (results unchanged)

Brief: `/mnt/agent/scratch/kicad-rs-perf/BRIEF.md` and `EXPLORATION-BRIEF.md`; progress notes in
`/mnt/agent/scratch/kicad-rs-perf/PROGRESS.md`. Measured on a 2 vCPU / 3.9 GB VM, one process at a time,
`ulimit -v 3000000`. Every output below is byte-identical to the 5423700 build (board paths normalized),
except `d-route-filled` (5423700 hit its own 120 s `--timeout`; it now connects) and the random snapshot
`tag`/`parent` names in `autoroute` JSON.

| command (board) | 5423700 | now | x |
|---|---|---|---|
| `drc` full (attempt C, 151 rules) | 493 s | 17 s | 28 |
| `drc --quick` (attempt C) | 457 s | 18 s | 26 |
| `drc` full / `--quick` (attempt D, 173 rules) | 1294 / 1237 s | 56 / 58 s | 23 |
| `status` (attempt C / D) | 470 / 1281 s | 18 / 57 s | 27 / 23 |
| `fill` (attempt C) | 176 s | 37 s | 4.7 |
| `route --dry-run` J5.8->U703.5 / R418.2->U401.5 (filled D) | 55 / 176 s | 2.2 / 5.2 s | 25 / 34 |
| `route` U503.1->U505.8 (filled D, `--timeout 120`) | timed out | 6.8 s, connected | |
| `autoroute --nets SS_P5,HS_TMR,PG_PDB_n --rip-up 0` (filled D) | 178 s | 11 s | 16 |
| `ratsnest` (attempt C / D) | 3.1 / 15 s | 0.5 / 0.9 s | 7 / 18 |
| `drc` demos: video / cm5_minima / coldfire / vme-wren | 94 / 54 / 19 / 1349 s | 2.3 / 17 / 1.4 / 245 s | 41 / 3 / 14 / 5.5 |

For reference, `kicad-cli pcb drc` 9.0.2 on the same VM: attemptC-kicad9 813 s, attemptD-kicad9 96 s, video
4 s, coldfire 2 s. Peak RSS rose (attempt C DRC 279 -> 409 MB, vme-wren 766 -> 1047 MB): per-run indexes and
caches plus mimalloc.

What changed (each crate's COVERAGE.md has the detail and the identity argument):
- **kicad-drc rule evaluation**: `wildcard_match` allocation-free (exact `==` fast path; proptest against
  the old matcher); `intersectsCourtyard` resolves its argument once, rejects by bbox, and memoizes per
  (item, layer, footprint, side) like `BOARD::m_IntersectsCourtyardCache`; `intersectsArea` argument memo;
  one VM context reused per evaluated pair. This was ~70% of all DRC CPU on the powerbank rule files.
- **kicad-drc providers**: KiCad's `HasRulesForConstraintType` early-outs (track angle, segment length,
  width, via diameter, annular width, text dims); connection-width inputs skipped when no width can be
  tested; zone fills triangulated once; per-(zone, layer) fill-edge R-tree for item/hole-vs-fill distance
  (`providers/fill_index.rs`, same tie-breaking); zone-to-zone segment trees cached; no per-pair shape clone;
  track-angle pad lookup through an R-tree.
- **kicad-drc / pcbr preparation**: `prepare_drc` overlays project settings without cloning the board;
  thermal (zone-connections) input borrows the board through `ZoneRuleResolver` (kicad-zone-filler) and
  prepares DRC once, with a conservative bbox prefilter; `DrcRunOptions::providers` lets the route/conflict
  guard run only the four providers that can report a conflict type (default: all).
- **kicad-math**: `splitCollinearOutlines` candidate pairs from an R-tree for outlines > 32 points, visited
  in the original (i, j) order (sliver checker 27 s -> 0.9 s on attempt C).
- **kicad-connectivity**: R-tree candidate search in `visit_item` (hits in item-id order); per-island edge /
  triangle indexes for zone checks, keeping the existing predicates exactly; `build_without_ratsnest()` for
  callers that never read the ratsnest. A filled attempt-D build: 13-16 s -> ~0.5 s.
- **kicad-pns**: the router memoizes clearances for pairs involving router-made items (head line, shoved
  lines, new vias), not only board-item pairs; this was ~73% of a filled-board route.
- **pcbr**: route/autoroute snapshot track lists instead of cloning the filled board; the conflict delta
  builds its local boards without zones and runs before/after on two threads; autoroute hands its connection
  status from rip-up to sweep to report instead of re-measuring.
- **build**: mimalloc is the global allocator of the native `pcbr` / `kicad-cli-rs` binaries (3-6%).
  The zone-filler `parallel` feature is opt-in (`--features parallel`): its loops are 0.13% of fill time and
  it measured 9% slower with glibc malloc. Fat LTO / codegen-units=1 measured 0-2%: release profile unchanged.

Findings on the brief: `--quick` IS a subset of full (attempt D 1237 vs 1294 s at 5423700; the 7m45/20 min
pair was not the same board state); the router never treats pours as obstacles, the filled-board route cost
was rule evaluation (73%) and connectivity over fills (26%); the attempt-D `unfilled.kicad_pcb` is a later
snapshot in which U503.1-U505.8 is already connected. PNS shove keeps KiCad's 1 s wall-clock budget, so
shove-heavy outcomes still depend on machine speed (faster code now finishes shoves that used to hit it).

Threading: DRC providers and the fill wave stay single-threaded (the engine is `Rc`/`RefCell`), so a
16-core workstation gains only its faster single core, not its core count; the conflict guard's two-thread
split is the only parallel step. What is left on these boards: copper-clearance rule evaluation (~85% of
attempt C/D DRC), and on vme-wren connection-width input preparation (125 s) and connectivity (32 s).

Rule generator (powerbank `src/netclasses.py`): rule-file size no longer dominates pcbr, but each
neck rule is still evaluated for every copper pair. Scoping SMD neck rules with `(layer outer)` lets both
engines skip them on inner layers before the condition runs; reordering the condition does not help (no
`&&` short-circuit in either VM).

Verification (2026-10-23, Rust 1.99.1): `cargo test -p <pkg> -- --test-threads=1` for all 37 workspace
packages, 0 failures (python3-dev needed for kicad-python); ignored oracle/parity tests run explicitly and
passing: kicad-drc run_all_oracle, clearance_oracle, schematic_parity_provider, connectivity_provider,
zone_connections_provider, courtyard_malformed corpus, fill_index dense; kicad-connectivity oracle;
kicad-zone-filler stored_fill_differential_large_a-d; scripts/check-parallel-determinism.sh PASS.
`cargo clippy --workspace --all-targets -- -D warnings` is clean for every changed crate; on Rust 1.99.1 it
reports five lints in files this work does not touch (kicad-pcb-painter painter.rs:1881, kicad-plot
tests/pdf.rs:118, kicad-wasm view/mod.rs:832, pcbui serve.rs:1242/1244).

## Phase 6 — GUI: canvas parity + action parity (plan: docs/gui-plan.md)

| Milestone | Status | Verification |
|---|---|---|
| M0 — parity rig | **DONE** (2026-07-04) | Capture rig (harness/gui-parity): 100/100 smoke + 120/120 m1-basic + 108 noise-floor refs of real pcbnew 9.0.2 canvas under Xvfb; **25/25 cold re-runs byte-identical** (DETERMINISM.md) + 1 orchestrator-independent re-capture identical; crop (35,98,1286×1045) sentinel-checked. parity-compare: 17 tests, clippy clean; T1 edge-mask strict + T2 MSSIM/pixelmatch tiers. Noise floor (17 boards, GL-vs-Cairo): thresholds.json {aa2-fit ≥0.8322 sim, ≤7.70% aa-mismatch; aa2-layer ≥0.8568, ≤5.85%}; aa0 T2 envelope documented WEAK (grid-dot backend difference) → strong gates = T1-vs-Cairo + T2-aa2 (noise-floor/REPORT.md). ACTIONS-PARITY.md: 562 actions (A=188 B=238 C=136), idempotent regeneration. Rig traps found+fixed: prl preset clobbers visible_layers; crosshair persistence; XTEST-only canvas hotkeys; legacy stroked-fill dialog; font-substitution notice poisoning canvas (fonts pinned in manifests). |
| M1 — native renderer core | **DONE** (2026-07-05) | crates kicad-gal (Cairo-semantics raster: cairo mono scan converter + full cairo polygon-stroker + pixman OVER ports; 40 tests), kicad-view (VIEW/LOD/z-order + superliminal RTree port for pixel-visible draw order + exact zoom-fit math; 48 tests), kicad-settings COLOR_SETTINGS (291 params, builtin scrape 0 mismatches; 64 tests), kicad-pcb-painter (PCB_PAINTER port: all M1 item families incl. dimensions, pad buildEffectiveShape-exact shapes, GAL_LAYER_ORDER scrape-tested), tools/pcbui `render`. **KEYSTONE: T1 60/60 PASS** (10 boards × {fit,fcu,bcu}×{def,cls} vs real pcbnew Cairo-aa0 canvas refs: ≤0.05% mismatches, ZERO interior, many cells 0px = pixel-identical to real KiCad screenshots), **T2 118/120 PASS** (aa2 vs both backends; per-cell measured ref-pair envelope −0.005 sim / ×1.25+0.05% aa; orchestrator-regenerated independently, byte-identical table → harness/gui-parity/M1-KEYSTONE.md). 2 residual T2 cells (aa-count arm only, vs GL, ~0.05% absolute excess) + 4 extra boards with a draw-order/width-parity T1 residual (tinytapeout 1.78% … OAM 0.054%) → explicit M2 work items (port cairo AA scan converter; finish draw-order state parity). master-vs-9.0.2 render differences matched to 9.0.2 and documented in COVERAGE.md. |
| M3 — WebGL2 backend + browser viewer | **DONE** (2026-07-09, integration + browser-validation; T2 gate not met on SwiftShader, root-caused) | `kicad-gal-glow` (OPENGL_GAL→glow ES-3.00 port) wired into the `kicad-wasm` viewer behind `renderer=webgl`: worker-owned `OffscreenCanvas`→WebGL2→`GlowGal::from_webgl2_context`; `View` swaps the `dyn Gal` at scene build; frame path = `read_pixels`→RGBA transferable (the parity path; direct `transferControlToOffscreen` present deferred — the worker owns the render, main thread only `putImageData`s). **First-ever on-GPU run** (SwiftShader/ANGLE): found+fixed 2 real GL bugs — (1) ES-3.00 `int*float` shader reject (`2 * pixelR`→`2.0 * pixelR`, VS wouldn't compile at all), (2) `draw_polygon` fan-filled **fractured** (non-convex) zone pours → overfilled every knockout/slit; now earcut-triangulates a clone like `drawTriangulatedPolyset` — plus a worker error-propagation fix (ApiError messages were lost as `[object Object]`). **Browser-validated correct**: present-quad V orientation (identity beats all flips ~2×), `read_pixels` flip, FBO-per-buffer compositing, depth ordering, 2× supersampling render, SMAA compile/render. **Raster path HELD**: browser≡canonical-wasm 30/30 + raster≡real-KiCad-Cairo **0-interior** on this build (refactor byte-safe). **webgl T1 0/30** (webgl-aa0 vs raster) — but T1@channel-tol-0 is **not a valid GL gate**: KiCad's OWN real backends fail it (real pcbnew **GL-vs-Cairo** interf_u/fit = **63 850 interior** @tol0). **webgl T2 0/17** vs REAL pcbnew GL refs (per-cell ref-pair envelope): sim 0.74–0.87 (StickHub 0.38 outlier) below the 0.88–0.97 refpair floor. Root cause: semi-transparent multi-layer copper pours composite **±1** off Cairo AND real-pcbnew-GL on SwiftShader's software rasterizer (blend funcs, clears, `c*255` quant all match KiCad; **real pcbnew GL matches Cairo**; an RGBA16F intermediate gives byte-identical SwiftShader output → not 8-bit precision) — amplified by MSSIM over large uniform fills — plus MSDF-vs-stroke text + analytic-AA edges. Documented residual (STOP-with-evidence; no refs/thresholds/gates touched). **Perf** (SwiftShader = CPU software-GL, so absolute fps ≪ 30-fps hardware budget): webgl **warm** pan reuses cached VBO groups (only the MVP uniform changes, no CPU re-record) → interf_u **3.1 fps vs raster 1.9** (320 vs 514 ms/frame), stonehenge 2.1 vs 1.8; webgl cold slower (context+record+upload: 735/918 vs 498/548 ms). kicad-gal-glow 54 tests green + clippy `-D warnings` + wasm32 check; kicad-wasm tests/clippy + `tsc --noEmit` clean; COVERAGE.md + **harness/gui-parity/M3-KEYSTONE.md** (raster + webgl tiers) + run-m3-keystone.mjs `--consolidate` updated. |
| M4 — tool framework + headless action surface | **DONE** (2026-07-09, 1 documented residual) | New crate **kicad-pcb-tools** (port of `pcbnew/tools/*` + `board_commit.cpp` on the `kicad-tool` framework): `BoardCommit` implementing `kicad_tool::CommitHost` (staged Add/Remove/Modify with pre-images; Push side-effect train = connectivity rebuild (kicad-connectivity), **stale-teardrop-zone removal** (`TEARDROP_MANAGER::RemoveTeardrops`, net+bbox galvanic proxy on pre-images), undo-level record; no auto-refill on edits — matching the oracle), PICKED_ITEMS_LIST undo/redo (exact pre-image restore ≡ pcbnew's child-KIID-regenerating clone under UUID normalization), KIID selection, and 26 actions across EDIT_TOOL (rotate/flip/mirror/swap/delete/deleteFull/duplicate-noop/changeTrackWidth), ALIGN_DISTRIBUTE (all 10; `distribute.cpp` deltas verbatim), ZONE_FILLER (zoneUnfillAll + **headless zoneFillAll** over kicad-zone-filler — dialog-bound in the GUI; verified via board state: 2 cold fills byte-identical AND unfill→refill byte-reproduces trailcam's stored fills), BOARD_EDITOR_CONTROL (lock/unlock/toggleLock/zoneMerge), transition-registered on a real `ToolManager` (names verbatim incl. `mirrorHoriontally`). **pcbui** gains `act`/`undo`/`redo`/`actions` (`--items` KIID selection, `--project` netclass, `--at`/`--param`, multi-action + in-session undo per process, pcbr-format-compatible `.history` tags). **KEYSTONE: action-parity oracle 44/45 after + 45/45 undo** (recorded real-pcbnew-9.0.2 ground truth incl. the new seq2 multi-action+double-undo case; both sides through our serializer + positional-UUID normalization) → **harness/action-parity/M4-KEYSTONE.md** (gen_m4_keystone.py); 25 actions verified-against-oracle (19 Tier A + 2 B + 4 C) + zoneFillAll implemented. **Full-Tier-A feasibility completed** (probe_m4w2.py: +136 probes → all 188 classified): 19 verified / 1 implemented / 58 no-op-verified / 43 interactive-M5 / 38 N/A-dialog / 29 N/A-not-registered; ACTIONS-PARITY.md statuses regenerated. Oracle findings root-caused: IPC RunAction drops the rotate multiplier (−90° both directions); multi-item pivot = BestSnapAnchor(bbox centre) on the 0.5 mm grid; flip = LEFT_RIGHT (mirror-Y + 180°); arc start/end swap on mirror; KeepUpright on rotated fields; `SELECTION` iterates heap-pointer order (zoneMerge firstZone = reverse-file-order stand-in, N=1); Clipper2 ring-start canonicalization (max-y/max-x). The 1 miss (`seq-rotate-flip-C2`) is a **recording artifact**: the rig's recovery Escape cleared the selection and pcbnew cursor-picked the GND zone for the flip — M5 gesture scope (evidence in M4-KEYSTONE.md); superseded by seq2. kicad-pcb-tools 12 tests green, clippy `-D warnings` clean, wasm32 check green (check-wasm.sh); pcbui clippy clean; **M1 keystone render spot-check T1 60/60 HELD**. |
| M2 — display-family parity | **DONE** (2026-07-05, documented residuals) | 197-cell matrix (11 families × 29 boards, m2-matrix.json) vs real pcbnew 9.0.2 refs. **Families T1 147/197, T2 182/194** (per-cell aa2 ref-pair envelope); **M1 keystone HELD at T1 60/60, T2 120/120**; residual-boards 14/24. Waves 1-2 (netnames/net-colors/ViewBBox/render-cache/sheet/ratsnest/high-contrast) + final wave: flip-board view (F9 → `VIEW::SetMirror` X-flip; non-side-specific TEXT/TEXTBOX/DIMENSION mirror+anchor per pcb_painter.cpp:2726/2893/3300 — flip 3/4), full-window crosshair (`window.cursor.*` → GAL force/fullscreen modes, grid-snapped `mouse_end`, dimmed 0.5-alpha idle pen — gridcursor 18/18 + 24/24 T2), netclass effective-clearance Default-inheritance (`makeEffectiveNetclass` fold incl. implicit classes, board_adapter::resolve_netclasses — restored pad-clearance rings, +8 cells across netnames/netcolors/ratsnest/core). All 50 T1-residual cells root-caused into 8 documented clusters (zone-fill inner-edge ~1px on pcbr/downgraded boards = 36 cells dominant; PCB_REFERENCE_IMAGE raster; per-layer padstack; near-miss rounding; netclass-colored clearance rings) → **harness/gui-parity/M2-KEYSTONE.md** (script-written, gen-m2-keystone.py). kicad-drc 90 + kicad-pcb-painter 28 tests green, clippy -D warnings clean, wasm32 checks green; no refs/thresholds/gates touched. |
| supervision — live follow viewer | **DONE** (2026-07-10) | `pcbui serve <board>` = a read-only browser mirror an LLM agent's board edits stream into (std-only HTTP+WS on one localhost port, whole-file push, polling watcher gated by a parse check). **Wave 1** (agent-driven follow loop): browser re-parses+re-renders every pushed board while preserving the viewport; **follow-view keystone BYTE-IDENTICAL** — the WS-delivered board rendered in-browser (M3 `applyScenario` path) equals native `pcbui render` at 0 mismatch across initial + `act`/`pcbr`/raw/torn-write mutations, + viewport-preservation + torn-write-safety proofs (`harness/follow-view/e2e.mjs`). **Wave 2** (supervision polish): (1) **DRC overlay** — a client requests `{type:"drc"}` (or toggles auto-DRC, re-run on each push) → the SAME in-process `kicad-drc` engine `pcbr drc` uses runs on a per-client single-slot background thread (coalescing; pushes never blocked) → `{markers:[{kiids,pos,severity,message}]}` streamed back → theme-colored `PCB_MARKER` arrows drawn via an additive viewer overlay + a click-to-pan side list; (2) **history panel** — the meta frame carries the recent `.history` tag list (op/ts/metrics), rendered read-only (agent owns mutation); (3) **changed-item highlight** — each accepted board is KIID-diffed vs the previous (per-item serialized-hash keyed by KIID, positions from the painter bbox) and the added/modified/removed items flash for 3 s via an additive `set_highlight` overlay. **Extended keystone: 13/13 PASS** (10 wave-1 checks HELD byte-identical + DRC-request-returns-located-markers on a known-violation board + mutated-KIID-in-`changed`-meta + tag-list-grows-on-`--tag`). Additive-only view API (`viewerSetDrcMarkers`/`viewerClearDrcMarkers`/`viewerSetHighlight`/`viewerClearHighlight`; overlays draw nothing when empty ⇒ scenario byte-identity untouched — documented in kicad-wasm/COVERAGE.md). `serve.rs` stays std-only (threads + `Condvar`, no tokio/tiny_http). pcbui 19 tests + kicad-wasm tests green, clippy `-D warnings` clean, `tsc --noEmit` clean, wasm32 build green. Copy-paste walkthrough in **TRYIT.md** (every command run-verified). |
