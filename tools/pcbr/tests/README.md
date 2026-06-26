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
| 6.1 | status counts pour-connected GND as unconnected | **repro** | `status_counts_pour_connected_gnd_as_connected`, `status_agrees_with_drc_on_pour_only_gnd` |
| 6.2 | routed count omits pour-completed connections | **repro** | `routed_count_reflects_pour_completed_connections` |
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

**Totals: 42 reproductions — every section test is a red repro that FAILS today.**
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
