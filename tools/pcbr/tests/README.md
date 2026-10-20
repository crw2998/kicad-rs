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
| `custom_rules` | `power_route` with SIG pad S1 moved onto the straight PWR path (110, 100.6); the test writes HV/LV net classes and a `.kicad_dru` | sibling `.kicad_dru` binding in drc / route (§38) |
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

`section_18_identity_editing.rs` is a default-run regression target for H1 — identity and editing gaps:
H1.1 (`init` gave every placed footprint instance its OWN uuids instead of cloning the library file's
embedded ones, so two copies of one part no longer share item identity and `route` reaches both; the
derivation is deterministic, so `init` is byte-reproducible), H1.2 (`place` REFUSES to move a part that
carries copper — `--rip-copper` rips the moved nets' track copper first, `--keep-copper` moves and warns —
so a re-place can never silently short the board), H1.3 (`remove-track` deletes ONE segment by point/layer,
and `rip --connection` sweeps up the fragments it orphaned, reporting `orphans_removed`; `--keep-orphans`
opts out), H1.4 (`zone --remove` / `zone --set-priority` edit an existing zone, selected by `--index` from
`zones` or by `--net`/`--layer`) and H1.5 (`text` moves / rotates / hides a footprint's reference or value
silk, `--ref` globbing for a batch; hiding clears the silk violations the text caused). Each of the 13
tests fails on the pre-H1 binary.

New fixtures for H1.1: `footprints/Button_Switch_SMD.pretty/Panasonic_EVQPUJ_EVQPUA.kicad_mod` (a stock
KiCad footprint that carries 25 EMBEDDED uuids) and `two_switches.net` (SW1 + SW2 of that part, plus R1),
so the duplicate-identity bug reproduces without a system library.

G4 test maintenance: §5.1 now asserts the explicit-scope resolution its own message names (both payloads
carry `scope`; `conflicts.count` equals `drc`'s `by_type` summed over `conflicts.scope.types`), and §6.5's
stale "full drc count == 0" precondition (full `drc` now folds in `unconnected_items` and runs Tier A/B
checks) is taken on the copper-only `drc --quick` subset instead, with stronger completeness assertions.

`section_19_reporting_truth.rs` is a default-run regression target for H2 — **reporting truth and
views**: the commands whose output MISLED the agent driving them. H2.1 (`dump` printed every via's
inherited `PCB_TRACK` width as its diameter — `d=0.200` for a 0.6/0.3 via — and `render` drew vias at
that width; both now use the padstack diameter + drill), H2.2 (`render` drew rotated footprints' pads
UNROTATED, so a USB-C connector at 270° became one shorted bar; pads now carry the KiCad-to-SVG
rotation), H2.3 (`board_bbox` never unioned Edge.Cuts, so the default view cropped to the PARTS and
the board edge fell outside it; `--area` still crops exactly), H2.4 (`zones` called its FRACTURED
fill-polygon count `islands`, which reads as the ELECTRICAL island count `islands --net` reports —
renamed `filled_polygons`, with the text output pointing at `islands --net`), H2.5 (`place-check`
compared courtyard BOUNDING BOXES, reporting overlaps `drc` never sees on a T-shaped module
courtyard; it now runs the same `footprint_courtyard` + `polysets_collide` pair `drc`'s
`courtyard_clearance` provider runs, silk-only touches move to the informational `graphic_overlaps`,
`offboard_items` says which pad/courtyard crosses which board edge by how many mm, and
`--allow-overhang MM` / `--allow-offboard REFS` accept a deliberate board-edge overhang), H2.6
(`locate --ref R` reports the footprint's origin / rotation / side / courtyard / extent, and every pad
row carries its type and full layer list so a paste-only or NPTH pad is not a row of empty fields),
H2.7 (`pcbr … | head` panicked with `failed printing to stdout: Broken pipe` and exit 101; SIGPIPE is
restored to SIG_DFL so it dies quietly like every other CLI) and H2.8 (`list`'s TEXT form prints the
pad counts `--help` promises, as `NAME(pads)`). All 11 tests fail on the pre-H2 binary.

H2 fixtures: none new. `pdtrigger` already carries a 50×35 Edge.Cuts outline, 0.6/0.3 vias, parts at
90°/180°/270°, a U1 with an unnumbered paste-only thermal pad and a J1 with NPTH mounting pads;
`keepout_probe` carries the ESP32-C3-WROOM-02 whose F.CrtYd is the T-shape (28.5 mm wide at the
antenna end, 19.5 mm along the body) that reproduces H2.5's false courtyard overlap.

H2 shared code: the courtyard outline chaining moved out of `BoardSnapshot::build_courtyard_caches`
into the public `kicad_drc::board_adapter::chain_courtyard_shapes`, with
`footprint_courtyard(&Footprint, front)` building it straight from a footprint's graphics and
`polysets_collide` made public — so `place-check` and `drc` share ONE courtyard builder and ONE
collision predicate instead of agreeing by coincidence.

`section_20_route_targeting.rs` is a default-run regression target for H3 — **route targeting and
flags**: the cases where `route` silently did something other than what it was asked and still
reported success. H3.1 (a `ref.pin` that matches SEVERAL pads — a SOT-223's tab and pin 2 are both
`2`, a USB-C receptacle's four shields are all `S1`, a tact switch has two `1`s — resolved to the
FIRST match with no warning, and two pads sharing a number could not be routed to each other at all;
`REF.PIN#N` / `REF.PIN@x,y` now name one exactly, `locate`/`ratsnest`/`dump` print that same form,
and a bare ambiguous reference WARNS with every candidate), H3.2 (`--waypoints` steered an
undocumented leg of a layer-changing route — the source-side F.Cu leg rather than the post-via leg —
producing doubled-back spurs while the report claimed every waypoint was visited; the leg each hint
steers is now documented per route shape, selectable with `--waypoint-leg from|middle|to`, and
`visited` is measured only against copper on THAT leg's layer), H3.3 (`--via-at` on a route with no
via and `--via2-at` on a route with only one were read and dropped on the floor; they are now
REFUSED with the reason), H3.4 (a route planting a via on an existing same-net via's point STACKED a
duplicate drill that `conflicts` cannot see — it now REUSES the via and reports `vias_reused`; the
standalone `via` command was already guarded by the §5.6 fix in `cmd_via`, the ROUTE path was not), H3.5 (a route that reports `connected` really has joined
the two requested pads — this one PASSES on the pre-H3 binary too: its RP2040 cause was the shared
footprint uuids H1.1 fixed, and the test pins the contract), and H3.6 (the PNS rule resolver fell
through to the BOARD MINIMUM where the net class applies, because router-created copper and no-net
pads reached the shared `DrcEngine` with empty netclass attribution). 10 of the 11 tests fail on the
pre-H3 binary; `a_route_that_reports_connected_has_joined_the_two_pads` passes on both by design.

H3 fixtures: none new (`pdtrigger` for the four `S1` shields + THT header, `power_route` for the
deterministic dip/via geometry, `noconn_short` for the no-net SOIC-8, `footprints/` +
`two_switches.net` for the tact switch with two pads `1`).

H3 test maintenance: §01's two D1b guard tests (`route_that_adds_a_conflict_is_refused_and_commits_nothing`,
`route_allow_conflicts_commits_and_reports_the_delta`) moved from `noconn_short` to a `--via-at`-pinned
via on `power_route` — **no assertion changed**. Their old setup relied on PNS driving a track straight
through the no-net SOIC-8, which was itself the H3.6 bug: with the netclass attribution fixed the router
routes clear of those pads (now asserted by §20's `router_clears_a_no_net_pad_by_the_net_class_clearance`),
so the guard needs a conflict PNS still produces — a via goes exactly where `--via-at` puts it.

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

## H4 — autoroute effectiveness (`section_21_autoroute_effectiveness.rs`)

Unlike the `section_02`…`section_20` repro files, **section 21 is NOT `#[ignore]`d**: it asserts
behaviour that is already fixed, so it runs in the default `cargo test -p pcbr` and guards against
regression. Each test fails on the pre-H4 binary:

| test | pre-H4 behaviour on the `partial` fixture |
|---|---|
| `autoroute_dips_to_another_layer_when_the_home_layer_will_not_take_it` | `--nets CAM_D0` → 0/1 connected, 0 vias, status `unroutable` (64 s) |
| `autoroute_dip_layers_zero_stays_on_one_layer` | `--dip-layers` did not exist |
| `autoroute_summary_buckets_account_for_every_connection` | `--nets SD_CMD` → `unconnected` 2 but the buckets summed to 1 |
| `autoroute_rows_never_contradict_their_status` | a demoted row kept its "…the pads are connected" reason |
| `autoroute_max_detour_skips_instead_of_committing` | `--max-detour` did not exist |
| `autoroute_rip_up_never_loses_a_connection` | `--rip-up` did not exist |
| `autoroute_is_deterministic_for_a_fixed_input` | passes on both (determinism was already held) |

## R4/J1 — the router and the board edge (`section_22_board_edge.rs`)

Default-run (not `#[ignore]`d). Fixtures: `edge_escape` (tight 20x12 mm outline, an `attr conn`
shell pad walling off two VBUS pads, so the shortest route runs OUTSIDE the board) and
`boxed_pad` (U1.1 inside a closed GND track ring).

| test | pre-fix behaviour |
|---|---|
| `autoroute_does_not_lay_copper_outside_a_tight_board_outline` | 1/1 "connected" via a VBUS track at y=12.125 on a 0..12 board; `drc` → `copper_edge_clearance: 3` (R3-24) |
| `route_does_not_lay_copper_outside_a_tight_board_outline` | same copper from `route` |
| `route_never_persists_copper_steered_off_the_board` | a `--waypoints` hint off the board was followed off the board |
| `a_boxed_in_route_names_the_blocking_copper_and_its_side` | `no_copper` with no `blockers` and no net named (R3-15) |

## R4/J4 — board-write safety and copper hygiene (`section_25_write_safety.rs`)

Default-run (not `#[ignore]`d). Fixture `write_safety`: `power_route` plus a GND pad G1 (97,116), an
unfilled PWR pour on F.Cu over (95,97)-(125,103) and unfilled GND pours on F.Cu + B.Cu over
(95,113)-(125,119). Races are reproduced deterministically with two TEST-ONLY env hooks in
`state_tag.rs`: `PCBR_TEST_BARRIER_BEFORE_WRITE=P` parks a pcbr process after its compute, before it
writes; `PCBR_TEST_BARRIER_HOLDING_LOCK=P` parks it while holding the write lock (each creates
`P.waiting`, then waits for `P` to exist).

| test | pre-fix behaviour |
|---|---|
| `stale_background_writer_is_refused_and_first_write_survives` | the stale `autoroute` exited 0 over a committed `route`; history showed `autoroute parent=<route tag>` (R3-23) |
| `external_edit_is_recorded_instead_of_a_false_parent` | a write after a hand edit claimed the pre-edit tag as parent (R3-23) |
| `read_only_commands_are_not_blocked_while_a_write_is_in_progress` | (guarantee) no lock existed; a second writer proceeded concurrently |
| `via_in_a_different_net_pour_warns` | GND via in the PWR pour placed without a word (R3-05) |
| `same_net_stitching_via_in_a_pour_is_placed_silently` | (control) passes on both |
| `via_in_a_footprint_keepout_is_refused` | via in U1's antenna keepout placed; `drc` → `items_not_allowed` (R3-05) |
| `via_below_the_annular_minimum_is_refused` | 0.5/0.25 via (annular 0.125 < 0.13) placed (R3-05) |
| `clean_dangling_sweeps_orphans_and_agrees_with_drc` | `clean` did not exist (R3-08) |
| `clean_pad_stubs_is_opt_in` | `clean` did not exist (R3-08) |
| `history_says_unmeasured_instead_of_a_bare_dash` | `conflicts -` (R3-51) |
| `text_write_carries_copper_metrics_and_stays_pinned` | a `text` tag read `conflicts -` and was not GC-protected (R3-51) |
| `metrics_are_not_recorded_against_a_tag_whose_bytes_changed` | a check annotated HEAD with numbers measured on other bytes (R3-51) |
