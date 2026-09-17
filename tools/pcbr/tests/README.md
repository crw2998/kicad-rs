# pcbr friction-reproduction suite

One integration-test target per section of the friction catalog
(`scratch/route-jlc/PCBR_AGENT_FRICTION.md`). Each test **asserts the correct
behaviour**, so it **fails on today's `pcbr`** (reproducing the bug) and will
**pass once the bug is fixed** — i.e. a red, executable bug list.

Tests are `#[ignore]`d so the default `cargo test -p pcbr` stays green. Run the repros:

```text
cargo test -p pcbr -- --ignored                              # whole suite (red)
cargo test -p pcbr --test section_05_drc_conflicts -- --ignored   # one section
```

## Layout
- `common/mod.rs` — shared harness (drives the real `pcbr` binary against a fixture).
- `section_NN_<theme>.rs` — one target per catalog section; one `#[test]` per numbered item.
- `fixtures/` — board data taken from the trail-camera project.

## Harness API (`mod common; use common::*;`)
- `Board::fixture("routed")` → a writable temp copy of a fixture (board + its
  `.kicad_pro`, renamed to `board.kicad_pro`, + `trailcam.net`). Cleaned on drop.
  - `Board::fixture_no_project(name)` — same but WITHOUT the `.kicad_pro` (for §11.1).
  - `b.dir()` (temp dir), `b.path` (the board), `b.text()` (board file contents).
- `BOARD` = `"board.kicad_pcb"` (the board's name inside the temp dir, which is cwd).
- `pcbr(&b, &["cmd","--board",BOARD,"--flag"])` → `Run`. Raw arg vector.
- `pcbr_board(&b, "cmd", &["--flag"])` → runs `cmd --board board.kicad_pcb --flag`.
- `Run`: `.status:i32`, `.stdout`, `.stderr`, `.ok()`, `.out()` (both streams),
  `.contains(s)`, `.json()` (parses stdout, panics on non-JSON).
- Convenience: `routed(&b)->(i64,i64)` (routed,connections); `net_unconnected(&b,"GND")->i64`;
  `conflicts_count(&b)->i64`.

## Fixtures
| name | what | use for |
|---|---|---|
| `routed` | rvC trail-cam board, fully routed 101/101, GND pour both layers | status / drc / conflicts / render / freeze |
| `partial` | rvC sonnet base, 76/101 — camera + SD nets still open | routing / autoroute |
| `power_route` | synthetic 4-pad board: net PWR (J1↔J2), SIG (J3↔J4), ~20 mm apart | deterministic route/via |
| `close_nets` | synthetic 2-pad board: nets N1, N2 1.1 mm apart | clearance / shorts |
| `noconn_short` | net SIG pads J1/J2 44 mm apart with a no-net SOIC-8 (U1, from smoke555) on the route line, + smoke555 `.kicad_pro` (0.2 mm track/clearance) | `route` conflict guard (D1b) |
| `keepout_probe` | ESP32-C3-WROOM-02 (U1 at 40,35, antenna keepout at (26,16.9)-(54,27.9)) + R1/R2 whose net X crosses the antenna; built by the fixed `init`+`place` from `keepout_probe.net` | footprint keepouts follow their part (E5) |
| `keepout_stranded` | same netlist/placement built by the PRE-fix pcbr: keepout stranded at library-local (-14,-18.1)-(14,-7.1) | `place-check` stranded-keepout detection (E5) |
| `via_shove` (+ `.kicad_pro`) | PD-trigger history snapshot, net DP ripped, CC1/DM vias at Sig 0.5/0.24 beside the DP corridor | a same-layer DP route that SHOVES a via (E1 root cause) |
| `pdtrigger` (+ `.kicad_pro`) | the delivered PD-trigger board: 0.18 mm tracks / 0.24 mm drills (jlcpcb-legal, below board defaults), project without `rules`, THT header JP1 | `drc --fab` relax report + project precedence (E3), `rules --fab` (E6), pad layer text (E4) |
| `footprints/` + `blinky.net`, `two_0603.net`, `keepout_probe.net` | a 7-footprint `--fp-dir` (stock KiCad libs) and small netlists, so `init` tests need no system library | `init` seeding (B2), tiled/inner pours (E7/E8), `place-check` kinds (C2) |

`section_14_zones_placement.rs` is a regression (not repro) target like §13: its tests run by default and
assert the fixed behaviour for notes.md E5/E7/E8/B2/C2 (each fails on the pre-fix binary).

`section_15_fab_via_integrity.rs` is likewise a default-run regression target, for notes.md E1 (shoved via
keeps its size; the board-write guard refuses vias with no annular ring), E2 (`drc --quick`/`conflicts`
list degenerate vias), E3 (`drc --fab` reports relaxed constraints and is not overridden by project rules),
E4 (THT pad layers limited to enabled copper) and E6 (`init --fab`/`rules --fab` persist the minimums in
the `.kicad_pro`). Each fails on the pre-fix binary.

`section_16_reporting_contract.rs` is a default-run regression target for G4 — determinism and the
machine-readable reporting contract: notes.md D1c (`ratsnest` identical across repeated calls, edges
oriented a < b), E10 (`drc`/`conflicts` list errors before warnings before the `--limit` cap and report
`shown`/`truncated`/`limit`), D2 (every key `autoroute --help`'s `Reports {…}` names exists in the JSON),
F4 (text `dump` lists the geometry), D3b (`route --dry-run` reports the computed length/segments/vias),
D3d (`route` reports per-waypoint `visited`/`distance_mm`/`tolerance_mm` + `waypoints_dropped`) and D4
(`route` + every `autoroute` row report `straight_mm`/`detour_ratio`/`detour_excessive`). Each fails on
the pre-G4 binary.

`section_17_render_fab_views.rs` is a default-run regression target for G5 — rendering and fab views:
notes.md F7 (`render` fills pour polygons without stroking their keyhole seams), F1 (`render --out X.png`
and `route --suggest --out X.png` refuse up front, exit 2, writing nothing, when no cairosvg rasteriser is
found — simulated with an empty `PATH` and a `python3 -S` shim, no test hook) and F3 (`render-gerber`
help/output state the one-PNG-per-layer contract; empty layers are skipped and reported). F5 (aperture-macro
flashes rasterised) is tested next to the rasteriser in `crates/kicad-cli/tests/gerber_macro_render.rs`.
Each fails on the pre-G5 binaries.

G4 test maintenance: §5.1 now asserts the explicit-scope resolution its own message names (both payloads
carry `scope`; `conflicts.count` equals `drc`'s `by_type` summed over `conflicts.scope.types`), and §6.5's
stale "full drc count == 0" precondition (full `drc` now folds in `unconnected_items` and runs Tier A/B
checks) is taken on the copper-only `drc --quick` subset instead, with stronger completeness assertions.

`trailcam.net` is copied next to every fixture (for `netcheck --net trailcam.net`).

## Convention (follow `section_03_freeze_thaw.rs` / `section_07_cli_ergonomics.rs`)
- One `#[test]` per numbered catalog item; descriptive fn name.
- `#[ignore = "pcbr bug §X.Y: <one line>"]`.
- Doc-comment each test: the item, and what CORRECT behaviour you assert.
- Assert the CORRECT behaviour so the test FAILS today; put the actual pcbr output
  in the assert message so the failure shows the reproduction.

## RULES for authors (important)
1. **Verify on the current freshly-built binary.** Before finalizing a test, run the
   pcbr command yourself and confirm today's behaviour is wrong. Then confirm the test
   FAILS for that reason: `cargo test -p pcbr --test section_NN -- --ignored`.
2. **If an item is ALREADY FIXED** (correct behaviour already happens), do NOT write a
   test — document it with a `//` comment ("§X.Y: already fixed in current source") and the
   README table, and move on. No empty test, no green "guard".
3. **Observational items** (timing/perf, harness backgrounding, shell-quoting footguns,
   non-determinism): write the closest assertable PROXY if one exists; otherwise just
   DOCUMENT it with a `//` comment and a README row — do NOT add a no-op `fn …_skip() {}`
   or a hardcoded panic. **Every test in this suite must reproduce a real bug (fail today).**
4. Don't edit `common/mod.rs` or other sections' files. Don't edit `pcbr` Rust source.

## Results (per catalog item)

Reproduced = a red `#[ignore]`d test fails on the current binary. Fixed / skip = the issue no
longer reproduces (verified) or isn't a crisp CLI contract — **documented** in the section header
and the row below, NOT a test.

| § | item | outcome | test fn (or note) |
|---|---|---|---|
| 1.1 | route claims copper it didn't persist | **repro** | `route_copper_claim_matches_what_was_persisted` |
| 1.4 | route outcome depends on pad order | **repro** | `route_outcome_is_independent_of_pad_order` |
| 1.6 | repeated `--waypoints`: only last honored | **repro** | `repeated_waypoints_flags_honour_all_waypoints` |
| 1.11 | `--suggest --dry-run` mislabels (copper_added:true) | **repro** | `suggest_dry_run_does_not_mutate_and_labels_honestly` |
| 1.5 / 1.7 / 1.9 | waypoint detour / via-at pinning / dup-via DRC | fixed | verified on current binary |
| 1.2 / 1.3 / 1.8 / 1.10 | unactionable diagnostics / shove report | skip | observational |
| 2.1 | `autoroute --clean` backs out a routable net | **repro** | `autoroute_clean_routes_a_net_that_routes_without_clean` |
| 2.2 | `autoroute --clean --except GND` no-op | **repro** | `autoroute_clean_except_gnd_routes_at_least_one_net` |
| 2.3 | non-clean autoroute makes inter-net shorts | **repro** | `autoroute_does_not_create_inter_net_shorts` |
| 2.5 | failed connection commits copper + mislabels | **repro** | `autoroute_failed_connection_commits_no_copper_and_is_labelled_honestly` |
| 2.4 | `--nets` over-routing | fixed | scoping now correct |
| 3.1 | `--thaw` reports the freeze verb (text + JSON) | **repro** | `thaw_reports_a_thaw_verb_not_locked`, `thaw_json_uses_a_thaw_key` |
| 3.2 | thaw doesn't unblock a boxed route | skip (flaky) | scenario/route-dependent — pcbr autoroute is non-deterministic |
| 3.3 | no way to query lock state | **repro** | `freeze_without_selector_reports_lock_state` |
| 3.4 | `freeze` rejects `--net` (inconsistent) | **repro** | `freeze_accepts_the_singular_net_flag` |
| 4.2 | GND stitch via no-ops on the wrong endpoint | skip (flaky) | which endpoint is the island is non-deterministic (rip+fill/ratsnest) |
| 4.3 | conflict anchor far from the contact | **repro** | `conflict_anchor_is_near_the_true_contact_point` |
| 4.1 | phantom `(0,0)` short before fill | fixed | documented (no test) |
| 5.1 | `drc` vs `conflicts` disagree | **repro** | `drc_and_conflicts_agree_on_the_same_board` |
| 5.2 | `drc` violation lines carry no location | **repro** | `drc_violation_lines_carry_a_location` |
| 5.3 | `drc --json` omits position | **repro** | `drc_json_items_include_a_position` |
| 5.4 | shorting anchor far from contact | **repro** | `shorting_conflict_anchor_is_near_the_contact` |
| 5.5 | headline lumps warnings into "N violations" | **repro** | `drc_headline_separates_errors_from_warnings` |
| 5.6 | `via` leaves exact-duplicate drills | **repro** | `via_does_not_leave_exact_duplicate_drills` |
| 5.7 | no compact/`--limit` mode | **repro** | `conflicts_supports_a_limit_flag` |
| 5.8 | redundant short + mask-bridge | skip | needs un-settable mask width |
| 6.1 / 6.2 | status counts pour-connected GND as unconnected / routed undercounts | **not a bug** | status was already correct; the pads are genuinely floating, `drc` just doesn't check connectivity (see §6.5 + connect.rs) |
| 6.4 | `status --json` schema (list/code-keyed/None) | **repro** | `status_json_by_net_is_keyed_by_name_with_counts` |
| 6.5 | green gates hide incompleteness | **repro** | `green_gates_reflect_incompleteness` |
| 6.3 | ratsnest non-determinism | skip | deterministic now |
| 7.1 | flag before subcommand | **repro** | `flag_before_subcommand_is_tolerated` |
| 7.2 | `<sub> --help` exits non-zero | **repro** | `subcommand_help_succeeds` |
| 7.5 | `locate --json` omits net/layer | **repro** | `locate_reports_net_and_layer` |
| 7.6 | no whole-footprint locate | **repro** | `locate_supports_whole_footprint` |
| 7.8 | no `list` command | **repro** | `list_command_exists` |
| 8.3 | `rip --connection` rips the whole net | **repro** | `rip_connection_removes_only_that_connection` |
| 8.6 | no `undo --count` | **repro** | `undo_supports_count` |
| 8.7 | no remove-single-via | **repro** | `remove_single_via_is_supported` |
| 8.1 / 8.2 / 8.4 / 8.5 | undo-on-fill / failed-route snapshot / rip orphans / history cap | fixed | verified on current binary |
| 9.1 | no incremental autoroute progress | **repro** | `autoroute_supports_incremental_progress` |
| 9.2 | no region/incremental fill | **repro** | `fill_supports_region_scope` |
| 9.3 / 9.4 | debug-build perf / harness sleep | skip | not a CLI contract |
| 10.1 | render doesn't draw the pour | **repro** | `render_draws_zone_pour_copper` |
| 10.2 | render always drops an SVG sidecar | **repro** | `render_png_can_suppress_svg_sidecar` |
| 11.1 | rules silently depend on sibling `.kicad_pro` | **repro** | `drc_signals_which_netclass_rules_are_in_effect` |
| 11.2 | test temp-file PID collision | skip | pcbr unit-test harness, not the CLI |
| 12 | no point-query / net-geometry dump / zone enumeration / remove-via | **repro** | `point_query_…`, `dump_net_segment_…`, `enumerate_zones_…`, `remove_a_single_via_…` |

### G1 — mutating commands must not silently corrupt copper (fixed; tests run by default)

| id | item | test fn (section file) |
|---|---|---|
| D1b | `route` committed conflict-creating copper and reported `connected` / exit 0 | `route_that_adds_a_conflict_is_refused_and_commits_nothing`, `route_allow_conflicts_commits_and_reports_the_delta`, `route_is_not_refused_for_pre_existing_conflicts` (§01) |
| D1d | `via` placed on another net's copper and reported success | `via_that_adds_a_conflict_is_refused`, `via_inside_another_nets_pour_is_accepted` (§05) |
| D3c | `route --from X --to X` reported `connected` / exit 0 | `route_from_a_pad_to_itself_is_an_error` (§01) |
| E9 | `rip --net` silently deleted the net's vias | `rip_net_keeps_vias_unless_asked_and_counts_them_separately` (§08) |

The guard is the FAST local form of the refilled whole-board conflict delta (same DRC on
the edit's neighbourhood, pours ignored). It is cross-validated against the slow refilled
delta by unit tests in `src/conflicts.rs`: `fast_guard_matches_refilled_delta_on_small_fixtures`
(62 via placements, runs by default) and `fast_guard_matches_refilled_delta_on_routed_board`
(11 cases on `routed`, `#[ignore]`d — ~13 min in a debug build).

Because `route`/`via` now refuse a mutation that raises the conflict count, repro tests
that build a DELIBERATE short with `via` (§4.3, §5.1/§5.3/§5.7 shared setup, §5.4, §8.7)
pass `--allow-conflicts` in their setup step so they still exercise the scenario they
were written for (no assertion changed).

**Totals: 39 reproductions — every section test is a red repro that FAILS today.**
The already-fixed items (9) and the observational / non-reproducible items are **documented** in
the relevant section headers (and the rows above) — NOT turned into no-op tests. The 9 already-fixed
were real when the routing agents hit them (older/debug binaries) but pass on a current build,
reinforcing the catalog's "use a fresh release build" note.

Note: two items (§3.2, §4.2) flipped between fail and pass across runs — pcbr's `autoroute`/`fill`
connectivity outcome is itself **non-deterministic** for the same input — so they are documented
rather than committed as flaky tests. (That non-determinism is its own finding, a stronger §6.3.)

Verification: every red test was run on a freshly-built `pcbr` and confirmed to fail for its
documented reason. `cargo test -p pcbr --no-fail-fast -- --ignored` → **42 failed, 0 passed**
(deterministic). Default `cargo test -p pcbr` is green — 64 unit tests; all 42 section tests are
`#[ignore]`d red repros and don't run by default.
