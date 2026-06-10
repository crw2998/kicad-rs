# Status report

_Last updated: 2026-06-10 (Phase 2 complete)_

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

## Next up (Phase 3)
- Connectivity + connection graph, netlist exporters, ERC.
- DRC rules + engine, zone filler (differential vs kicad-cli; the i_overlay
  risk below becomes acute here).
- PNS router port.

## Known risks / deviations being tracked
- i_overlay vs Clipper2: intersection-vertex rounding and sliver decomposition may
  differ from C++ output at exact-vertex level (fill rule/orientation/nesting verified
  to match). Becomes a DRC-parity risk in Phase 3 — revisit with zone-fill differential
  tests; fallback is auditing/forking the pure-Rust clipper2 port.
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
- Remote: `colewinstanley@colewinstanley.com:/git/kicad-rs.git` (SSH key auth, works
  non-interactively). Branch `master`. Push after every milestone commit.
