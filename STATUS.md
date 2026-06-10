# Status report

_Last updated: 2026-06-10_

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
| kicad-font | **NOT STARTED** (next) | — |
| kicad-plot | **NOT STARTED** | — |

Workspace check (2026-06-10): `cargo test --workspace` all green, 0 failures.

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

## Container/ops notes
- 1.9 GiB RAM, no swap: CARGO_BUILD_JOBS=2, --test-threads=2, sequential subagents.
  One earlier subagent OOM'd while reporting (its work was complete and verified).
- No git remote configured yet — commits are local. NEED: remote URL + credentials to push.
