# kicad-zone-filler coverage

Port of `pcbnew/zone_filler.cpp/.h` (KiCad master) plus the supporting
geometry it needs from `pcbnew`/`common`.

## C++ source → Rust module map

| C++ source | Rust module | Status |
|---|---|---|
| `pcbnew/zone_filler.cpp/.h` | `src/zone_filler.rs` | Ported (see per-function table below) |
| `pcbnew/convert_shape_list_to_polygon.cpp` (`BuildBoardPolygonOutlines`, `ConvertOutlineToPolygon`, `TestBoardOutlinesGraphicItems`) | `src/board_outline.rs` | Ported |
| `libs/kimath/src/convert_basic_shapes_to_polygon.cpp` | `src/convert_shapes.rs` | Ported (circle/oval/arc/ring/trapezoid/round-chamfered-rect) |
| `pcbnew/zone.cpp` `ZONE::BuildSmoothedPoly` + smoothing | `src/smoothed_poly.rs` | Ported (chamfer/fillet incl. shared-boundary smoothing with neighbour zones) |
| `libs/kimath/.../vertex_set` (`VERTEX_CONNECTOR` for `connect_nearby_polys`) | `src/vertex_set.rs` | Ported |
| `pcbnew/pad.cpp` `TransformShapeToPolygon`/`TransformHoleToPolygon`/`MergePrimitivesAsPolygon`/`BuildEffectivePolygon` | `src/item_transforms.rs` | Ported |
| `pcbnew/pcb_track.cpp` `TransformShapeToPolygon` (track/arc/via) | `src/item_transforms.rs` | Ported (copper layers; no solder-mask expansion) |
| `pcbnew/pcb_text.cpp` `TransformTextToPolySet`/`TransformShapeToPolygon`/`GetBoundingBox`/`buildBoundingHull`/`GetDrawRotation` | `src/item_transforms.rs` | Ported |
| `common/eda_text.cpp` `GetTextBox` | `src/item_transforms.rs` | Ported |
| `common/font/font.cpp` `FONT::Draw`/`drawSingleLineText` + `common/callback_gal.cpp` stroke decomposition | `src/item_transforms.rs` (`font_draw_strokes`, on top of `kicad-font`) | Ported |
| `common/eda_shape.cpp` `TransformShapeToPolygon`/`getBoundingBox`/`computeArcBBox`/`GetRectCorners` | `src/item_transforms.rs` | Ported (ELLIPSE/ELLIPSE_ARC omitted — not producible by the board parser) |
| `pcbnew/pcb_textbox.cpp` / `pcb_table.cpp` / `pcb_target.cpp` `TransformShapeToPolygon` + bboxes | `src/item_transforms.rs` | Ported |
| `pcbnew/pcb_dimension.cpp` `updateGeometry` (all 5 types), `TransformShapeToPolygon`, `GetBoundingBox`, `segPolyIntersection`, `segCircleIntersection`, `CollectKnockedOutSegments`, `drawAnArrow` | `src/item_transforms.rs` | Ported (shapes only; `updateText` content/position recompute skipped — the parsed text is already laid out by the same algorithm at save time) |

## ZONE_FILLER feature coverage

| C++ | Status |
|---|---|
| `Fill` orchestration: priority order, fill waves, dirty-zone selection | Ported (fill *wave* sequential; `NOTE(rayon)` for the C++ thread pool — see "Optional parallelism") |
| Same-net-higher-priority knockouts (`subtractHigherPriorityZones`) | Ported |
| Island removal modes via `kicad-connectivity` `fill_isolated_islands` | Ported |
| Iterative refill (issue 21746) incl. convergence cap | Ported (`FillOptions::iterative_refill`, default true like master) |
| `buildCopperItemClearances` (engine-resolved clearances, board-edge clearance via board outline, rule-area knockouts, NPTH/hole knockouts) | Ported |
| `knockoutThermalReliefs` (incl. hatch-zone via thermals) | Ported |
| `addKnockout` (pads/vias incl. custom-pad convex hull, text incl. knockout text, shapes, textboxes, tables, targets, dimensions+text hull) | Ported |
| `buildThermalSpokes`: templates incl. custom pads, spoke angle/width via `EvalRules`, re-connection test, DRC epsilon | Ported; spoke data exposed via `ZoneFiller::thermal_spokes` |
| Constraint-resolution accessors for the `kicad-drc` starved-thermal provider | Added (public): `eval_zone_connection_for` (= `DRC_ENGINE::EvalZoneConnection`), `eval_thermal_relief_gap_for` (= `EvalRules(THERMAL_RELIEF_GAP)`), `pad_flashes_layer`, `drc_item_for_uuid` — surface the filler's inheritance-aware resolution to the DRC provider. They live on `ZoneRuleResolver` (borrows `&Board` + engine + snapshot; `ZoneRuleResolver::new` = the resolution of a filler that has not run `fill`, i.e. no `IsConnectedOnLayer` cache), which the `ZoneFiller` methods delegate to, so a host needs no `&mut Board` copy |
| Smoothing (chamfer/fillet) | Ported (`smoothed_poly.rs`) |
| Hatch fill (`addHatchFillTypeOnZone`) | Ported |
| Copper thieving (dots/squares/hatch stamps, stagger) | Ported |
| Non-copper zone fill (`fillNonCopperZone`) incl. knockout graphics | Ported |
| Final Simplify/Fracture sequence | Ported in C++ order |
| Arc approximation constants | Identical (`max_error` from board settings, `ARC_HIGH_DEF` = 5000) |
| Single zone+layer entry (`fillSingleZone`) | Ported (`ZoneFiller::fill_single_zone`) |
| Thread-pool parallelism | Partial via optional `parallel` feature (default OFF) — see "Optional parallelism (`parallel` feature)" below |
| Progress reporter / GUI `COMMIT` machinery | Deferred (out of scope) |
| Backdrill / post-machining hole knockouts | Not modeled (`NOTE(kicad parity)` at the knockout sites) |
| `PCB_BARCODE` knockouts | Not modeled (no barcode support in kicad-pcb model) |

## Known semantic deviations

* Text variable expansion (`${VAR}`) is not performed in
  `item_transforms::shown_text` — raw stored text is rendered. Resolved
  field text (reference/value strings) is stored expanded in the file, so
  this only affects copper text that uses `${…}` (rare).
* Outline (TTF) fonts are rendered with the stroke font.
* `PCB_TEXT::GetDrawRotation` keep-upright is keyed off the parsed
  keep-upright attribute alone (the C++ also requires a parent footprint;
  board texts never set the flag, so behaviour matches for parsed boards).
* Net-tie / coincident-pad QA checks use polygon-overlap instead of the C++
  `SHAPE::GetClearance` distance (overlap == clearance 0 for the regression
  being tested).
* Dimension `updateText` (value formatting + auto-position) is not re-run on
  load; the parsed text is used as saved (the C++ recompute is idempotent on
  a saved board).
* Known gap **outside this crate** (kicad-settings): plain-string
  `netclass_assignments` values at net_settings schema 4 are dropped (the
  C++ loader accepts strings and arrays), so `hasNetclass()` DRC rules don't
  match on such projects — `zone_layer_specific_rules` skips its EvalRules
  assertions when this happens (`issue23339_zone_layer_rules`).
* `kicad-math` change made for this crate: `ShapePolySet` round-corner
  inflate now requests half the Clipper2 angular step from i_overlay
  (`corner_join`), compensating i_overlay's floor-rounded per-arc segment
  count; without it, round joins dip up to 2x max_error inside the true
  offset and refilled boards fail copper-clearance DRC.

## Ported C++ QA tests (`tests/zone_filler_qa.rs`)

From `qa/tests/pcbnew/test_zone_filler.cpp`: BasicZoneFills, NotchedZones,
RegressionZoneFillTests (14 boards), RegressionZoneClearanceWithIterativeRefill,
RegressionSliverZoneFillTests, RegressionTeardropFill, RegressionNetTie,
RegressionZonePriorityIsolatedIslands, RegressionViaFlashingUnreachableZone,
RegressionViaZoneNetShort, HatchZoneThermalConnectivity,
RegressionShallowArcZoneFill, RegressionIterativeRefillRespectsKeepouts,
RegressionTHPadInnerLayerFlashing, RegressionCoincidentPadClearance,
ZoneViaNetClearance, ZoneLayerSpecificRules,
RegressionZoneFillMinWidthAfterKnockout, RegressionSameNetOverlappingZones,
RegressionDiffNetOverlappingZones, RegressionThermalReliefsToNowhere,
RegressionKeepoutBoundaryMissingFill, RegressionCascadingIslandRefill,
IterativeRefillConvergenceLimit (termination only),
HatchZoneViaConnectionRespectsSetting, CopperThievingZone_* (6 tests),
RegressionNonCopperZoneKeepoutIslands.

Deliberately omitted: the nine teardrop-*generation* geometry tests
(`RegressionRoundRectTeardropGeometry`, `RegressionTeardropSpike`,
`OvalPadTeardropGeometry`, `LargeCircleTeardropGeometry`,
`OffCenterTeardropSymmetry`, `ElongatedPadTeardropContainment`,
`TwoSegmentAngledTeardropNoSelfIntersection`,
`OffCenterTwoSegmentTeardropNoSpike`,
`MultiTrackSharedInsideJunctionNoSelfIntersection`) exercise
`TEARDROP_MANAGER` (ported + tested in the `kicad-teardrop` crate).

## Stored-fill differential (`tests/stored_fill_differential.rs`)

Every modern-format corpus board (file version >= 20250000) with stored
fills is refilled with its own settings and compared per zone-layer fill.
Classification: **exact** (canonical vertex lists identical), **micro**
(rel. area delta < 1e-6, all XOR fragments <= ~2 nm wide), **sliver**
(rel. area delta < 1e-3, all XOR fragments <= ~10 µm = 2*ARC_HIGH_DEF wide —
i.e. within the fill's own arc-approximation tolerance), **structural**
(anything else).

| group | boards | exact | micro | sliver | structural |
|---|---|---|---|---|---|
| small (<500 KB, 21 boards) | 21 | 0 | 0 | 27 | 43 |
| large_a (cm5_minima, pic_programmer, stickhub, connect) | 4 | 0 | 6 | 10 | 20 |
| large_b (issue11814, issue22826) | 2 | 0 | 0 | 549 | 50 |
| large_c (pns pic_programmer, stickhub-extra-via, ultrasound) | 3 | 0 | 1 | 1 | 7 |
| large_d (video-v10) | 1 | 0 | 0 | 0 | 2 |
| issue7325 (re-enabled after the i_overlay fix, own `#[test]`) | 1 | 0 | 0 | 4 | 1 |
| **total** | **32** | **0** | **7** | **591** | **123** |

Caveats on the *structural* bucket here:
* qa fixtures frequently carry **stale stored fills** (saved without a
  refill after edits, or by an older master); e.g. `issue22983`'s
  `…LayerMismatch` zone is stored unfilled, `api_kitchen_sink` and
  `zone_refill_cascading_islands` stored fills predate current behaviour
  (their *behavioral* QA tests — island counts, DRC — pass against our
  refill).
* most structural entries have rel. area delta in 1e-4…1e-2 and are
  thermal-spoke / smoothing-arc placement differences (an entire ~0.5 mm
  spoke face moving by ~max_error makes the XOR fragment wider than the
  10 µm sliver bound while the area stays within a fraction of a percent).
* genuinely large deltas were investigated individually; the only
  reproducible *defect* found is the i_overlay robustness failure below.

**issue7325 (formerly excluded / known i_overlay failure) — FIXED:**
refilling `qa/data/pcbnew/issue7325.kicad_pcb` zone 3 on B.Cu used to make
i_overlay 7.0.0 grow a contour Vec without bound (~2.0 GB allocation) inside
`ShapePolySet::boolean_subtract` (fill minus clearance holes). Root cause —
a fragmentation-split bug (collinear-overlap split points dropped for
operands >16k segments) that corrupted winding counts, plus an unguarded
dead-end in the contour walk — is fixed in the vendored
`third_party/i_overlay` (see `crates/kicad-math/COVERAGE.md` for the full
analysis and the upstreamable diff). The board now runs in the differential
(`stored_fill_differential_issue7325`, no longer `#[ignore]`d):
4 sliver + 1 structural; the structural entry is zone 3 B.Cu itself at
rel-area-delta 3.6e-5 (XOR fragments wider than the 10 µm sliver bound, the
usual vertex-placement class; was 1.2e-1 with the truncated i_overlay
result). Clearance DRC on our refill of this board: 0 violations — same as
the stored fills. A focused fill-sanity test
(`tests/debug_clearance.rs::issue7325_zone3_bcu_fill_completes_and_is_sane`)
asserts the fill completes, is non-empty, and stays inside both the board
outline and the zone outline; the kicad-math-level regression on the exact
fatal operands is `kicad-math/tests/test_boolean_issue7325_regression.rs`.
(The board's 20250926 file version postdates pcbnew 9.0.2, so no 9.0.2
python-refill oracle comparison is possible for it.)

Invariants (checked on every refilled board): fills stay inside the board
outline; same-net zones of different priority don't overlap (teardrop areas
excepted, as in the C++); refilling twice is bit-identical (determinism
test over 6 representative boards).

## 9.0.2 oracle differential (`tests/oracle_refill_902.rs`)

14 old-format boards (file version <= 20241229) refilled by the installed
pcbnew 9.0.2 python bindings, then compared against our refill
(`iterative_refill: false`, matching 9.0.2):

| board | exact | micro | sliver | structural |
|---|---|---|---|---|
| demos/ecc83/ecc83-pp | 0 | 0 | 0 | 1 |
| issue12609 | 0 | 0 | 5 | 1 |
| issue12831 | 0 | 0 | 1 | 0 |
| issue12964 | 0 | 0 | 2 | 0 |
| issue1358 | 0 | 0 | 1 | 1 |
| issue14130 | 0 | 0 | 1 | 0 |
| issue14334 | 0 | 0 | 1 | 0 |
| issue15280 | 0 | 0 | 2 | 0 |
| issue16182 | 0 | 0 | 1 | 2 |
| issue18142 | 0 | 0 | 1 | 3 |
| issue19090 | 0 | 0 | 1 | 0 |
| issue19956 | 0 | 0 | 1 | 0 |
| fill_bad | 0 | 0 | 0 | 1 |
| intersectingzones | 0 | 0 | 3 | 0 |
| **total** | **0** | **0** | **20** | **9** |

Structural-vs-9.0.2 root causes:
* `fill_bad` (rel 1.2e-2) — the board exists to test master's
  "missing zone clearance expansion" fix, absent in 9.0.2 (**whitelisted
  master-vs-9.0.2 change**).
* `issue16182` (rel 3.9e-2 / 1.4e-3) — the copper-sliver regression board;
  master changed sliver handling after 9.0.2 (**whitelisted**).
* `issue18142` (3 zones, rel ~1e-3, absolute XOR < 30 µm² each) — teardrop
  fixture; tiny absolute deviations on micro-sized teardrop zones.
* `ecc83-pp` (rel 2.0e-4), `issue12609` (rel 2.1e-3), `issue1358`
  (rel 4.7e-5) — thermal-spoke / rounded-corner placement: i_overlay round
  joins place arc vertices differently from Clipper2, so a spoke face can
  shift by up to ~max_error, producing an XOR fragment wider than the 10 µm
  sliver bound while area error stays < 0.25 %.

## i_overlay verdict

See the final report; summary:
* **Vertex-exact parity with Clipper2 is not achievable**: i_overlay places
  round-join arc vertices differently (and its `RoundJoinBuilder` floors the
  per-arc segment count — compensated in `kicad-math::corner_join` by
  requesting half the Clipper2 step, otherwise round corners dip up to
  2x max_error inside the offset and produce real DRC violations).
* **DRC parity holds** after that fix: all 46 ported C++ zone-fill QA tests
  (including the clearance-sensitive regressions) pass; invariants hold;
  fills deterministic.
* **One robustness defect (now fixed)**: i_overlay 7.0.0 `find_contour`
  unbounded growth on issue7325 (1 of ~750 corpus zone-layer fills), rooted
  in a fragmentation-split bug that dropped collinear-overlap split points on
  operands >16k segments. Fixed in the vendored `third_party/i_overlay`
  (workspace `[patch.crates-io]`); root cause, verification against KiCad
  9.0.2's Clipper2 and the upstreamable diff are documented in
  `crates/kicad-math/COVERAGE.md`. All 655 boolean ops of the previously
  failing fill now match Clipper2 areas (residual deltas ≤ 2.7e-7 are the
  vertex-rounding class); differential and oracle totals are unchanged on all
  other boards.
* Recommendation: **GO** (no clipper2 fork needed for DRC-grade parity), with
  the vendored i_overlay patch submitted upstream; NO-GO only if
  byte-identical fills to KiCad are a requirement.

## Optional parallelism (`parallel` feature, default OFF)

The C++ filler runs fill waves and tessellation on a thread pool
(`pcbnew/zone_filler.cpp`, `GetKiCadThreadPool()`/`tp.submit_task`). The
optional `parallel` cargo feature mirrors this **only where it is a clean,
byte-deterministic win**:

| Loop | Parallel? | Notes |
|---|---|---|
| `build_fill_dag` (O(N²) `fill_item_dependency` scan) | **Yes** | Engine-free (`&Board` geometry only). Parallelized over the outer index; each row's successor list is built independently and merged in `i`-order. |
| `resolve_conditional_via_flashing` | **Yes** | Engine-free; per-via decisions collected then applied in `(track,layer)` order. |
| `resolve_conditional_pad_flashing` | **Yes** | Engine-free; per-footprint decisions collected then applied in `(fp,pad,layer)` order. |
| Per-zone fill *wave* (`run_fill_waves`/`fill_single_zone`) | **No** | Threads through the shared DRC engine + `BoardSnapshot`, which are `!Sync` (`Rc` + `RefCell` memo caches populated *during* the fill). Making them `Sync` = ~100 `Rc`/`RefCell` → `Arc`/`Mutex` conversions across parity-locked `kicad-drc` (incl. the pcbexpr VM). Not a clean win; deferred. The single-fill mutations (`spoke_records`/`pre_knockout_fill_cache`/`need_refill`) are already `(zone,layer)`-keyed and applied post-wave, so a future `Sync` kicad-drc could parallelize the wave with no filler-side change. |
| Tessellation (`CacheTriangulation`) | n/a | Not ported — the data model does not triangulate (see `run_fill_waves`). |
| Island detection (`FindIsolatedCopperIslands`, multi-threaded in C++) | n/a | Lives in `kicad-connectivity`, out of this crate. |

**Determinism contract.** Every parallel loop uses `crate::par`
(order-preserving `IndexedParallelIterator::collect` — no float reduction);
mutations are applied sequentially afterward. Proven by
`scripts/check-parallel-determinism.sh`: refilled-board serializations of 7
corpus boards (incl. issue7325) are **byte-identical** between the feature off
and on builds. The feature-gated test `tests/parallel_determinism.rs` also
asserts within-process refill determinism and emits the per-feature
artifacts the script diffs.

**Benchmark (4-core/3.8 GiB VM, opt-level 1).** Because the parallelized
loops are a small fraction of total fill time (the bulk is the sequential,
engine-bound per-zone fill), the wall-clock win is **marginal** on most
boards — see the run notes in the Phase-5 status. The feature exists so the
fast loops scale on boards with very many zones/pads/vias and as scaffolding
for a future `Sync`-kicad-drc wave parallelization.

**wasm32.** `--features parallel` compiles on **stable** for
`wasm32-unknown-unknown` but does *not* link rayon there (it stays
sequential), keeping `scripts/check-wasm.sh` green. Real web-worker threads
need `--features parallel-wasm-threads`, which pulls `wasm-bindgen-rayon`
1.3.0 (satisfies the locked `wasm-bindgen 0.2.123`; lockfile undisturbed) and
a **nightly atomics build-std** toolchain plus COOP/COEP + `initThreadPool`
from the web layer. Full rationale in `docs/wasm-architecture.md` §9.1.
