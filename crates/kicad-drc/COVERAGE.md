# kicad-drc coverage

Rust port of the KiCad DRC **engine layer** (Phase 3). The per-check geometry
providers (clearance, courtyard, creepage, …) are wave-2 work and are *not* in
this crate; this crate gives them the rules language, expression context,
constraint resolution and reporting they build on.

## C++ source files → Rust modules

| C++ source | Rust module | Status | Notes |
|---|---|---|---|
| `drc/drc_rule.h/.cpp` | `drc_rule.rs` | Ported | `DRC_CONSTRAINT_T`, `DRC_CONSTRAINT`, `DRC_RULE`, disallow flags, severities, layer conditions, implicit-source flagging, options bitset. **Omitted:** `FormatRuleFromProto`/`ToProto` (kiapi/protobuf, out of scope). |
| `drc/drc_rule_condition.cpp/.h` | `drc_rule_condition.rs` | Ported | Compile via `kicad-eval` PCB compiler; commutative `EvaluateFor`; teardrop-zone→track type override; `HasGeometryDependentFunctions`. |
| `drc/drc_rule_parser.cpp/.h` | `drc_rule_parser.rs` | Ported | Every `(rule …)/(constraint …)/(condition …)/(layer …)/(severity …)` construct, all constraint keywords, disallow/zone_connection/return_path/min_resolved_spokes/assertion bodies, min/opt/max/within_diff_pairs, deprecation rewrites, mixed-units & time-domain validation, value-with-units sub-eval. **Omitted:** `ParseComponentClassAssignmentRules` (component-class assignment files — separate grammar, no DRC engine dependency). |
| `common/drc_rules.keywords` | `drc_rules_lexer.rs` | Ported | Full keyword table; parity asserted vs the source file (`keyword_table_matches_source_file`). |
| `pcbexpr_evaluator.cpp/.h` | `pcbexpr.rs` | Ported (model-adapted) | `PCBEXPR_CONTEXT`, `PCBEXPR_VAR_REF` + the netclass/netname/type specialisations, `CreateVarRef`, `CreateFuncCall`, unit resolvers (reused from `kicad-eval`). Property lookup is over the explicit `DrcItem` field set instead of `PROPERTY_MANAGER` reflection (the Rust pcb crate has no property manager). |
| `pcbexpr_functions.cpp` | `pcbexpr.rs` | Ported / stubbed | See per-function table below. |
| `drc/drc_engine.cpp/.h` | `engine.rs` | Ported (core) | `loadImplicitRules` (board-setup/micro-via/barcode exactly; netclass & keepout via injectable descriptors), `compileRules`, the `EvalRules` rule-driven resolution path, `MatchDpSuffix`, `MAXIMUM_CLEARANCE`. **Omitted:** local-override / net-tie / inherited-from-footprint fast paths (need per-item override data the Rust pcb model doesn't carry yet); tuning-profile rules (need project TUNING_PROFILES). See "Engine deviations". |
| `drc/drc_item.cpp/.h` | `drc_item.rs` | Ported | All `DRCE_*` codes with titles + settings keys (`DRCE_TABLE`), `DRC_ITEM`/`RC_ITEM` data, `Create()` / `Create(key)`, violating-rule desc. |
| `drc/drc_report.cpp/.h`, `include/rc_json_schema.h` | `report.rs` | Ported | `WriteTextReport`, `WriteJsonReport`, the `RC_JSON::DRC_REPORT`/`VIOLATION`/`AFFECTED_ITEM`/`IGNORED_CHECK` schema (field order + excluded-key elision). |
| `drc/drc_test_provider.h` | `test_provider.rs` | Ported (adapted) | `DRC_TEST_PROVIDER` → `DrcTestProvider` trait; `DRC_TEST_PROVIDER_REGISTRY` → `DrcTestProviderRegistry`. Static self-registration (`DRC_REGISTER_TEST_PROVIDER<T>`) becomes explicit registration (no static init in Rust). |
| (new) | `item.rs` | New | `KicadT`, `ViaKind`, `PadKind`, and the owned `DrcItem` snapshot the evaluator/engine operate on. Stands in for `BOARD_ITEM*` + the property manager. |

## pcbexpr function library (`RegisterAllFunctions`)

`true` in **Geo** = registered geometry-dependent (drives
`HasGeometryDependentFunctions`). Geometry functions are wired to the
`GeometryProvider` hook; with no provider installed they return the same
conservative `0.0` the C++ returns when the relevant board cache is absent.

| Function (and DEPRECATED aliases) | Geo | Status | Notes |
|---|---|---|---|
| `existsOnLayer('x')` | | **Ported** | Wildcard layer-name match against the item layer set. |
| `isPlated()` | | **Ported** | PTH pad or via. |
| `isMicroVia()` | | **Ported** | |
| `isBlindVia()` | | **Ported** | |
| `isBuriedVia()` | | **Ported** | |
| `isBlindBuriedVia()` | | **Ported** | |
| `hasNetclass('x')` | | **Ported** | Wildcard match vs constituent netclass names. |
| `hasExactNetclass('x')` | | **Ported** | Exact effective-name match (used by implicit netclass rules). |
| `hasComponentClass('x')` | | **Ported** | Against the item's component-class names (supplied on the `DrcItem`). |
| `inDiffPair('x')` | | **Ported** | Uses `MatchDpSuffix`; base-name (and trailing-`_`) wildcard match. No board → can't confirm the complement net exists (C++ fallback semantics). |
| `isCoupledDiffPair()` | | **Ported** | A/B complement check; in single-item DP constraint contexts accepts a DP-suffixed A (mirrors the C++ board-less branch). |
| `inNetChain('x')` | | **Ported** | Wildcard match on the item's net-chain name. |
| `hasNetChain()` | | **Ported** | |
| `inNetChainClass('x')` | | **Stub (documented)** | Returns `false`: requires project `NET_SETTINGS` chain→class mapping, which the Rust port doesn't model. No production `.kicad_dru` corpus file uses it; the only QA usage is the C++ `test_libeval_compiler.cpp` `InNetChainClassWildcard` case (not portable without NET_SETTINGS). |
| `getField('x')` | | **Hook** | Delegated to `GeometryProvider::get_field` (footprint field text); `""` without a provider. |
| `fromTo('x','y')` | | **Hook** | Delegated to `GeometryProvider::from_to` (needs the from-to connectivity cache); `false` without a provider. |
| `intersectsArea('x')` / `insideArea` | ✓ | **Hook** | `GeometryProvider::intersects_area`; `false` without a provider. |
| `enclosedByArea('x')` | ✓ | **Hook** | `GeometryProvider::enclosed_by_area`. |
| `intersectsCourtyard('x')` / `insideCourtyard` | ✓ | **Hook** | `GeometryProvider::intersects_courtyard(side=None)`. |
| `intersectsFrontCourtyard` / `insideFrontCourtyard` | ✓ | **Hook** | `side=Some(true)`. |
| `intersectsBackCourtyard` / `insideBackCourtyard` | ✓ | **Hook** | `side=Some(false)`. |
| `memberOfGroup('x')` / `memberOf` | | **Hook** | `GeometryProvider::member_of_group`. |
| `memberOfFootprint('x')` | | **Stub (documented)** | Not registered in the Rust resolver (returns "Unrecognized function"); not used by any production corpus file. Trivial to add when a provider supplies footprint membership. |
| `memberOfSheet('x')` | | **Stub (documented)** | As above (schematic-sheet membership; no corpus usage). |
| `memberOfSheetOrChildren('x')` | | **Stub (documented)** | As above. |

The "Hook" functions are fully wired in the evaluator; a wave-2 provider that
owns the board geometry installs a `GeometryProvider` to answer them. Every
function actually exercised by the production `.kicad_dru` corpus
(`hasNetclass`, `insideArea`/`intersectsArea`, `insideCourtyard`,
`intersectsArea`, `intersectsBackCourtyard`, `inDiffPair`, `isCoupledDiffPair`,
`existsOnLayer`, `isPlated`, `memberOf`, `hasComponentClass`, `fromTo`) is
either fully ported or wired to the hook.

## Properties exposed on `A`/`B` (vs the C++ property manager)

Ported: `Type`, `NetClass`, `ComponentClass`(→netclass-style), `NetName`,
`Net`, `Width`, `Layer`, `Layer_Bottom`/`Layer_Top`, `Position_X`/`Position_Y`,
`Orientation`, `Reference`, `Name`, `Via_Type`, `Pad_Type`, plus the `L`
active-layer operand and the `null` literal. These are exactly the properties
referenced anywhere in the QA `.kicad_dru` corpus plus the implicit-rule
expressions. Any other `A.<prop>` resolves to a `ParseError` var-ref →
"Unrecognized property" (same diagnostic as the C++).

`Pad_Shape` is recognised as a property but currently resolves to undefined (no
corpus rule compares it); flagged for completion when a provider supplies it.

## Engine deviations from `drc_engine.cpp::EvalRules`

The rule-driven resolution path is ported faithfully: winner-takes-all over the
constraint map in rule order, layer matching (`layerTest` ∩ item/enabled
layers), disallow type-masking, hole-to-hole "both items have holes" gate,
condition evaluation (incl. commutativity), min/opt/max merge, clearance-family
`MAXIMUM_CLEARANCE` clamp, and `implicit_min` flagging. **Not yet ported** (need
per-item override / connectivity data absent from the Rust pcb model, and are
not reachable from any corpus rule):

* local clearance/zone-connection/thermal/solder-mask overrides and the net-tie
  zero-clearance fast path;
* the netclass-clearance fast path and `m_netclassClearances` cache;
* footprint-inheritance second pass for pad-borne constraints;
* tuning-profile implicit rules (need project `TUNING_PROFILES`).

These are additive: a provider/host that supplies the override data can layer
them on without changing the resolution already implemented.

## Verification

* **Corpus:** 49 production `.kicad_dru` files (all of `qa/**` + `demos/**`
  except the 2 legacy `qa/tools/drc_proto/test_cases/**` prototype-grammar
  fixtures, which the shipping parser also rejects) parse with no
  error-severity diagnostic; ≥5 spot-checked for constraint values.
* **Keyword parity:** the lexer table is checked against
  `common/drc_rules.keywords`.
* **Ported C++ tests:** `test_libeval_compiler.cpp` (SimpleExpressions,
  IntrospectedProperties, via predicates), `test_drc_stub_length.cpp` (the two
  `DRC_RULES_PARSER` cases), `test_zone_filler.cpp::ZoneLayerSpecificRules`
  (layer-specific `EvalRules`), and the `MatchDpSuffix` algorithm.

## Providers: manufacturing group

Wave-2 per-check providers ported from `pcbnew/drc/`, under
`src/providers/`. Each consumes owned *input snapshots* (built from the
`kicad-pcb` board model by a host / `board_adapter`) and resolves constraints
via `DrcEngine::eval_rules`, mirroring the C++ `m_drcEngine->EvalRules(...)`.
Shared helpers (`providers/mod.rs`): `message_text_from_value` /
`message_text_from_angle` / `format_msg_distance` / `format_msg_angle`
(port of `EDA_UNIT_UTILS::MessageTextFromValue` for the pcbnew mm scale +
`DRC_TEST_PROVIDER::formatMsg`), and `set_violating_rule`.

| C++ source | Rust module | Status | Notes |
|---|---|---|---|
| `drc_test_provider_track_width.cpp` | `providers/track_width.rs` | Ported | `DRCE_TRACK_WIDTH`; min/max, `implicit_min`→"board setup constraints", exact message strings. |
| `drc_test_provider_via_diameter.cpp` | `providers/via_diameter.rs` | Ported | `DRCE_VIA_DIAMETER`; `UNDEFINED_LAYER` eval, min/max. |
| `drc_test_provider_track_segment_length.cpp` | `providers/track_segment_length.rs` | Ported | `DRCE_TRACK_SEGMENT_LENGTH`; min/max (NOTE(rayon): sequential). |
| `drc_test_provider_track_angle.cpp` | `providers/track_angle.rs` | Ported | `DRCE_TRACK_ANGLE`; full corner-angle geometry (segment intersection, direction flipping, `angle_below_90` adjust, pad-at-junction skip). Connectivity (connected-track set) + `GetPad(p)` supplied by host. |
| `drc_test_provider_hole_size.cpp` | `providers/hole_size.rs` | Ported | `DRCE_DRILL_OUT_OF_RANGE`, `DRCE_MICROVIA_DRILL_OUT_OF_RANGE`; pad (minor<min / major>max, zero-minor skip) + via paths, exact message. |
| `drc_test_provider_annular_width.cpp` | `providers/annular_width.rs` | Ported (fast path) | `DRCE_ANNULAR_WIDTH`; vias fully (per-padstack-layer ptA/ptB from drill/width). Pad **fast path** (zero offset, simple shape) ported with orientation rotation; the slow `SHAPE_POLY_SET::NearestPoints` + same-number-pad copper aggregation path is host-driven via `slow_path_points`. |
| `drc_test_provider_text_dims.cpp` | `providers/text_dims.rs` | Ported (stroke) | `DRCE_TEXT_HEIGHT` (full) + `DRCE_TEXT_THICKNESS` stroke-font path (full). Outline (TrueType) glyph-collapse branch needs the font-render cache / glyph polygon deflate-inflate; host supplies the pre-computed collapse result (`outline_font_collapsed`). |
| `drc_test_provider_text_mirroring.cpp` | `providers/text_mirroring.rs` | Ported | `DRCE_MIRRORED_TEXT_ON_FRONT_LAYER`, `DRCE_NONMIRRORED_TEXT_ON_BACK_LAYER`; pure layer/mirror-flag + visibility/enabled/visible gating. |
| `drc_test_provider_silk_clearance.cpp` | `providers/silk_clearance.rs` | Ported (decision) | `DRCE_SILK_CLEARANCE`, `DRCE_SILK_MASK_CLEARANCE`; per-candidate decision logic ported in full (EvalRules, minClearance derivation incl. mask `max(.,0)` clamp + missing-rule skip, same-layer UUID ordering, `collide_shapes`, message suppressed at clearance 0). The two-rtree broad phase + effective-shape decomposition (18 layer pairs) is host-built. |
| `drc_test_provider_courtyard_clearance.cpp` | `providers/courtyard_clearance.rs` | Ported (decision) | `DRCE_MISSING_COURTYARD`, `DRCE_MALFORMED_COURTYARD`, `DRCE_OVERLAPPING_FOOTPRINTS`, `DRCE_PTH_IN_COURTYARD`, `DRCE_NPTH_IN_COURTYARD`; missing/malformed branching, UUID-sorted pairwise overlap, EvalRules `clearance>=0`/severity gate, message suppression at clearance 0, PTH/NPTH item assembly. `BuildCourtyardCaches` polygonisation + poly-vs-poly/hole-vs-poly `Collide` results are host-supplied (poly-vs-poly primitive not yet exposed by `kicad-math`). |
| `drc_test_provider_footprint_checks.cpp` | `providers/footprint_checks.rs` | Ported (orchestration) | `DRCE_FOOTPRINT_TYPE_MISMATCH`, `DRCE_PAD_TH_WITH_NO_HOLE`, `DRCE_PADSTACK`(+invalid), `DRCE_SHORTING_ITEMS`, `DRCE_FOOTPRINT`. The `FOOTPRINT::CheckFootprintAttributes/CheckPads/CheckNetTies/CheckNetTiePadGroups` helpers live in the pcb model; the provider ports the `Run()` orchestration (error-limit gating, codes, 1/2/3-item lists, message handling) and consumes the helper callback findings the host collects. |
| `drc_test_provider_misc.cpp` | `providers/misc.rs` | Ported (partial) | `DRCE_DISABLED_LAYER_ITEM` (full pure-logic port: SMD/CONN principal-layer test, via layer-pair, general `~enabled & AllCuMask` set) + text-var findings (`DRCE_UNRESOLVED_VARIABLE`/`GENERIC_WARNING`/`GENERIC_ERROR`). `testOutline` (`DRCE_INVALID_OUTLINE`, needs `BuildBoardPolygonOutlines`), `testAssertions` (`DRCE_ASSERTION_FAILURE`, needs `engine->ProcessAssertions`) and `testMissingTuningProfiles` (needs project `NET_SETTINGS`) are host-supplied findings. |
| `drc_test_provider_connection_width.cpp` | `providers/connection_width.rs` | Ported (algorithm) | `DRCE_CONNECTION_WIDTH`; the **`POLYGON_TEST`/`VERTEX_SET` neck detector** (`FindPairs`→`getKink`→`isSubstantial`, with `createList` winding-normalisation, `zOrder` Morton code, `locallyInside`, outline-walk bridge skip, `m_hits`/`all_hits` de-dup, the `delta_i>1`/`dist2<limit2`/substantial-both-sides gates) ported in full. Copper gather+`Fracture()` per (net,layer) and the midpoint hit-test confirmation (contributing items + `EvalRules`, exact-`Min()==W` gate) are host-supplied (`confirm` callback + pre-fractured outlines). |

### Deviations / host-supplied inputs
The providers are decoupled from `kicad-pcb`'s concrete structs (same rationale
as `item.rs`): board iteration, effective-shape building, rtree broad phases,
courtyard/outline polygonisation, connectivity, the footprint self-check
helpers and font glyph rendering live in the pcb/connectivity model and are
fed to the providers as owned input snapshots / pre-computed collision results
by a host (`board_adapter`). The DRC-specific decision logic — constraint
resolution, skip conditions, min/opt/max comparisons, violation
positions/messages/item lists, and the connection-width neck algorithm — is
ported faithfully (bug-for-bug, incl. the hole-size max-then-min message
override and the annular min-then-max override). Each non-trivial deviation is
flagged in the module docs.

### Verification
* **Unit/integration tests** (`tests/providers_manufacturing.rs`,
  `tests/providers_algorithmic.rs`): min/max enforcement and skip conditions
  for track width/segment/diameter/hole/annular, text height/thickness,
  text mirroring, disabled-layer items, courtyard missing/malformed/overlap/
  PTH-in-courtyard, plus the `connection_width` POLYGON_TEST neck detector
  (synthetic dumbbell polygon: detects a 0.1 mm neck, passes a 1.0 mm neck,
  honours the exact-`Min()` gate) and the `track_angle` corner computation
  (flags a 45° corner under a 90° min, passes a collinear continuation).
* **Message-format parity:** `format_msg_distance` reproduces the oracle's
  `MessageTextFromValue` mm strings (e.g. `0.1200 mm`), validated against the
  `kicad-cli pcb drc --format json` `connection_width` descriptions on
  `qa/data/pcbnew/connection_width_rules.kicad_pcb`.
* **Oracle:** `kicad-cli pcb drc --format json --severity-all` over the corpus
  enumerates which of this group's DRCE codes appear per board (see the final
  report); the provider message strings match the oracle `description` field
  for the connection-width case verified end-to-end.

## Providers: connectivity group

Wave-2 connectivity + parity providers (this agent). C++ sources under
`pcbnew/drc/`. Each row gives the port status of one `drc_test_provider_*.cpp`.

| C++ source | Rust module | DRCE codes | Status |
|---|---|---|---|
| `drc_test_provider_connectivity.cpp` | `providers/connectivity.rs` | `ISOLATED_COPPER`, `UNCONNECTED_ITEMS`; (deferred: `DANGLING_TRACK`/`DANGLING_VIA`, `TRACK_ON_POST_MACHINED_LAYER`, `TRACK_NOT_CENTERED_ON_VIA`) | **Ported (partial)** |
| `drc_test_provider_zone_connections.cpp` | `providers/zone_connections.rs` | `STARVED_THERMAL` | **Ported** (spoke-counting + decision; host-supplied refilled geometry) |
| `drc_test_provider_diff_pair_coupling.cpp` | `providers/diff_pair_coupling.rs` | `DIFF_PAIR_GAP_OUT_OF_RANGE`, `DIFF_PAIR_UNCOUPLED_LENGTH_TOO_LONG` | **Ported (geometry + comparison; segment path)** |
| `drc_test_provider_matched_length.cpp` | `providers/matched_length.rs` | `LENGTH_OUT_OF_RANGE`, `SKEW_OUT_OF_RANGE`, `VIA_COUNT_OUT_OF_RANGE` (space domain); (deferred: `NET_CHAIN_STUB_TOO_LONG`, `NET_CHAIN_RETURN_PATH_BREAK`) | **Ported (space-domain comparison)** |
| `drc_test_provider_schematic_parity.cpp` | `providers/schematic_parity.rs` | `DUPLICATE_FOOTPRINT`, `MISSING_FOOTPRINT`, `EXTRA_FOOTPRINT`, `NET_CONFLICT`; (deferred: `SCHEMATIC_PARITY`, `FOOTPRINT_FILTERS`, `SCHEMATIC_FIELDS_PARITY`) | **Ported (reference/net subset)** |
| `drc_test_provider_library_parity.cpp` | `providers/library_parity.rs` | `LIB_FOOTPRINT_ISSUES`, `LIB_FOOTPRINT_MISMATCH` | **Stub (documented)** |

### Per-provider notes

* **connectivity** — `UNCONNECTED_ITEMS`: one violation per unconnected
  ratsnest edge, walking every net's `RnNet::rn_edges` (= the C++
  `RunOnUnconnectedEdges`/`GetUnconnectedCount` set). `ISOLATED_COPPER`: one per
  isolated zone-fill outline from `ConnectivityData::fill_isolated_islands`
  (`m_ZoneIsolatedIslandsMap` → `m_IsolatedOutlines`), skipping copper-thieving
  zones (`fill_mode == CopperThieving`) exactly as C++. **Deferred:** dangling
  track/via (no `TestTrackEndpointDangling` in `kicad-connectivity`), post-
  machined-layer (`IsBackdrilledOrPostMachined` not modelled), not-centered-on-
  via (needs the `CN_ITEM` neighbour walk with via hit-testing).
* **zone_connections** — **ported** (the wave-1 blocker is gone now that
  `kicad-zone-filler` is complete and exposes thermal-spoke + fill geometry).
  The provider ports `testZoneLayer` **bug-for-bug**: the per-fill-outline
  spoke count (`Intersect(padOutline)` → unique-point pairing → `n/2` spokes),
  the single-connection-isolated-island discount
  (`m_SingleConnectionOutlines`), the custom-pad-proxy-spoke vs
  min-resolved-spoke decision, the manual-spoke additions (connected tracks +
  the **master-only copper-graphic-shape** `GetConnectionPoints` path), the
  "only connected to isolated islands → count them" tail, and the exact C++
  messages/positions/item lists (`(layer %s; %s {min,custom} spoke count %d;
  actual %d)` and the isolated-island variant; affected items = zone + pad).
  The provider consumes an owned `ZoneConnectionsInput` (per
  `(zone,layer,pad)` `ThermalCandidate` + per-`(zone,layer)` `ZoneLayerFill`)
  the **host** builds: refill with `kicad-zone-filler`, resolve
  `ZONE_CONNECTION` / `THERMAL_RELIEF_GAP` (the filler's inheritance-aware
  `EvalZoneConnection` / `EvalRules`, surfaced via new public accessors —
  `eval_zone_connection_for` / `eval_thermal_relief_gap_for` /
  `pad_flashes_layer` / `drc_item_for_uuid`), `MIN_RESOLVED_SPOKES` (engine
  `eval_rules`), build the pad thermal-relief outline
  (`pad_transform_shape_to_polygon`, `mid_gap = gap/2`, `ARC_LOW_DEF`,
  `ERROR_OUTSIDE`), and gather single-connection islands + connected
  tracks/shapes from `kicad-connectivity`. The DRC-quick-test pad/zone bbox
  pre-filter is omitted (pure optimization — non-overlapping pads produce zero
  spokes and are skipped anyway). The constraint name follows **master**
  (`"board setup constraints zone fill strategy"`), where 9.0.2 prints
  `"zone"`; this only affects the message string, not the violation set.
* **diff_pair_coupling** — ports the straight-segment coupling geometry
  (`commonParallelProjection` → `common_parallel_projection`, the
  `NearestPoints` gap), and the gap/uncoupled comparison (`couplingFailMin/Max`
  with the design-rule `epsilon`, `totalUncoupled > Max()`). **Deferred:** arc
  coupling (`SHAPE_ARC` angular clip), the RTREE obstruction check (no board
  copper R-tree — pairs are conservatively accepted, never suppressed).
* **matched_length** — ports the **space-domain** `checkLengths`/`checkSkews`
  (group mode)/`checkViaCounts` over a `LengthEntry` (`DRC_LENGTH_REPORT::ENTRY`)
  abstraction, plus segment/arc length computation from geometry. **Deferred:**
  every time-domain (`TIME_DOMAIN`) path and the `LENGTH_DELAY_CALCULATION`
  delay engine (no `TUNING_PROFILES`), `SKEW_WITHIN_DIFF_PAIRS` (needs
  `DpCoupledNet`), net-chain stub/return-path, `CHAIN_TOPOLOGY` trunk semantics
  and `BoardChainBridging`, and pad-to-die length (not in the pad model).
* **schematic_parity** — ports the reference/net subset over the
  `(reference, pin) → net` membership from `kicad_sch_conn::netlist_nets`:
  duplicate (case-insensitive ref, skipping `FP_BOARD_ONLY`), missing
  (netlist ref with no board footprint), extra (board footprint, non-board-only,
  not in netlist), and per-pad `NET_CONFLICT` (incl. the `unconnected-`/
  no-connect prefix tolerances). **Deferred:** value/FPID/DNP/exclude-from-BOM
  parity (`SCHEMATIC_PARITY`), footprint-filter matching (`FOOTPRINT_FILTERS`),
  and custom-field parity (`SCHEMATIC_FIELDS_PARITY`) — the Rust schematic
  netlist view does not carry the symbol `Value`/`Footprint`(FPID)/filter
  list/field map/`dnp`/`exclude_from_bom` that the C++ `NETLIST`/`COMPONENT`
  supplies via the kiway message.
* **library_parity** — stub: **every** sub-check requires the footprint library
  table (`FP_LIB_TABLE` / `FOOTPRINT_LIBRARY_ADAPTER` — `GetRow`/`HasLibrary`/
  `IsLibraryLoaded`/`LoadFootprint`) and the deep `FootprintNeedsUpdate`
  comparator. There is no self-consistency-only sub-check to port (all checks
  compare against the *library copy*). Missing Rust infra: fp-lib-table parsing,
  a library footprint loader, a `PROJECT` library adapter, and
  `FootprintNeedsUpdate`. No-op (mirrors the C++ "no project loaded" early-out).

### Verification (connectivity group)

* **Unit tests** (`src/providers/{matched_length,diff_pair_coupling}.rs`):
  the ported comparison logic — `check_lengths` (min/max), `check_skews` (group
  max-relative), `check_via_counts` (too-few/too-many messages), segment
  length (Pythagoras) and arc length (quarter-circle), and the diff-pair
  `common_parallel_projection` / `coupled_gap` / `check_gap` (with `epsilon`) /
  `check_uncoupled`.
* **Integration tests** (`tests/`):
  - `connectivity_provider.rs` — `issue9870` (from `test_drc_copper_conn.cpp`):
    provider emits `ISOLATED_COPPER` = 2 and `UNCONNECTED_ITEMS` = 3, matching
    the oracle. `oracle_isolated_unconnected` (ignored) compares both codes vs
    `kicad-cli pcb drc --severity-all` over 7 boards (issue9870,
    connection_width_rules, issue14130, issue22536, ecc83-pp,
    complex_hierarchy, kit-dev-coldfire) — **0 unexplained gaps**.
  - `schematic_parity_provider.rs` — clean board (`length_calculations`):
    zero missing/extra/duplicate/net_conflict; synthetic positives
    (remove footprint → 1 `MISSING_FOOTPRINT`; rename ref → `EXTRA_FOOTPRINT`).
    `oracle_complex_hierarchy` (ignored): ported codes match the oracle (all 0)
    on a 9.0.2-loadable board; the oracle's 68 `footprint_symbol_mismatch` are
    the **documented deferred** `SCHEMATIC_PARITY` gap.
  - `length_and_diffpair_logic.rs` — cites `test_drc_lengths.cpp` /
    `test_drc_skew.cpp`: skew group-matched pattern (5 violations), length
    in/out of range, via-count messages, diff-pair gap geometry + check,
    diff-pair uncoupled-length check.
  - `zone_connections_provider.rs` — ports
    `test_drc_starved_thermal.cpp::DRCStarvedThermal`: `test_starved_thermal`
    → **2** `STARVED_THERMAL` (master; mixes a custom-pad-spoke pad and a
    min-spoke pad) and `issue19090/issue19090` → **0** (copper graphic shapes
    count as spokes). Both refill via `kicad-zone-filler` first
    (`KI_TEST::FillZones`). Plus 5 synthetic unit tests for the ported
    counting/decision logic (`one_spoke_below_min_reports`,
    `enough_spokes_passes`, `isolated_island_spokes_discounted`,
    `no_connection_skipped`, `manual_track_spoke_counts`).
    `oracle_starved_thermal_diff` (ignored) is the differential below.

### Oracle whitelist (connectivity group)

No per-board whitelist entries were needed for the compared codes
(`ISOLATED_COPPER`, `UNCONNECTED_ITEMS`, and the schematic-parity reference/net
subset): all 7+1 compared boards matched exactly. Boards that kicad-cli 9.0.2
cannot load (newer `version 20241229` fixtures such as `length_calculations`,
`via_dangling`) are skipped by the oracle harness, not whitelisted.

**`STARVED_THERMAL` oracle differential** (`oracle_starved_thermal_diff`,
ignored): 8 thermal-relief corpus boards refilled (`iterative_refill: false`,
matching 9.0.2) and compared by `(zone_uuid, pad_uuid)` against
`kicad-cli pcb drc --format json --severity-all`. **5 exact matches**
(`issue5830` 1, `interf_u` 2, `net_tie_drc` 0, `issue2528` 0, `padstacks` 0);
3 boards differ, every difference explained by one of two documented gaps:

| board | provider | oracle | whitelist reason |
|---|---|---|---|
| issue5830 | 1 | 1 | exact |
| interf_u/interf_u | 2 | 2 | exact |
| net_tie_drc | 0 | 0 | exact |
| issue2528 | 0 | 0 | exact |
| padstacks | 0 | 0 | exact |
| test_starved_thermal | 2 | 3 | **copper-graphics gap** (master counts the gr-line spoke; 9.0.2 doesn't) — matches C++ qa expected 2 |
| issue19090/issue19090 | 0 | 1 | **copper-graphics gap** — matches C++ qa expected 0 |
| stonehenge | 2 | 0 | **fill-algorithm gap**: 2 tiny 45°-rotated SMD GND pads (coincident B1/A12) resolve 1 spoke on our i_overlay fill vs 2 on 9.0.2's Clipper2 fill (the thermal-spoke-placement structural delta documented in `kicad-zone-filler/COVERAGE.md`) |

Zero *unexplained* differences. The copper-graphics gap is `oracle - provider`
(master `drc_test_provider_zone_connections.cpp:244-269` suppresses it; 9.0.2
predates that path); the fill-algorithm gap is `provider - oracle` (near-
threshold spoke count flips on our refilled fill).

### Oracle inventory (kicad-cli 9.0.2, `qa/data/pcbnew` + `demos`)
`kicad-cli pcb drc --format json --severity-all` over 43 corpus boards; 24
exhibit this group's DRCE codes (filtered to the manufacturing set). Per-board
multisets (the expected counts a board→inputs host wiring must reproduce):

| board | codes (count) |
|---|---|
| incorrect_text_mirroring_drc | mirrored_text_on_front_layer 4, nonmirrored_text_on_back_layer 4 (= C++ `test_drc_incorrect_text_mirror.cpp` expected total **8**) |
| connection_width_rules | connection_width 3 (message strings match oracle `description` end-to-end) |
| stonehenge | annular_width 4, via_diameter 4, silk_over_copper 19 |
| issue8909 | silk_over_copper 49, silk_overlap 96 |
| issue3812 | text_height 161 |
| issue5093 | courtyards_overlap 16, silk_over_copper 5, silk_overlap 30 |
| issue7086 | courtyards_overlap 1, silk_over_copper 1 |
| issue2568 | malformed_courtyard 3 |
| issue14559 | footprint_type_mismatch 5 |
| issue2528 | drill_out_of_range 1 |
| multinetclasses_drc | track_width 2 |
| issue4774 / issue5830 / issue18 | text_height 2 / 3 / 1 (+silk) |
| footprints_load_save, soldermask_*, bad_triangulation_case, groups_load_save_v20231212, issue18839, tuning_generators_load_save | invalid_outline 1 each |
| test_copper_graphics | nonmirrored_text_on_back_layer 1 |
| issue5313 / issue14130 / skew_group_matched_drc | silk_over_copper / silk_overlap |

**Whitelist / known gap:** an end-to-end multiset *equality* check (run my
providers over each board and diff vs the oracle) requires wiring a
board→provider-inputs builder on top of `board_adapter.rs` (the sibling-owned
host layer that supplies effective shapes, rtree broad phases, courtyard
polygonisation, connectivity and the footprint self-check helper results). That
integration is the convergence point between this provider set and the adapter;
until it lands the oracle is used as the *expected-count inventory* and for
message-format parity (verified exact on `connection_width_rules`) and the
text-mirroring count (verified exact: 8 vs the C++ qa test). No code-level
discrepancies are known; the gap is integration wiring, not provider logic.

## Providers: clearance group

Ported from `pcbnew/drc/` by the clearance-group agent, on top of the shared
`board_adapter.rs` (board→`DrcItem` snapshots + per-layer effective shapes +
`DrcRtree` broad phase + `GeometryProvider` implementation; also owns
`prepare_drc()`, the host-side assembly the C++ `DRC_TOOL` / `kicad-cli`
performs: project-rule loading, implicit/netclass/keepout rules, custom-rule
parsing, severities, exclusions, `m_DRCMaxClearance` computation).

| C++ source | Rust module | Status | Notes |
|---|---|---|---|
| `drc_test_provider_copper_clearance.cpp` | `providers/copper_clearance.rs` | Ported | Track/pad/graphic/zone pairwise clearance + holes + shorting items + tracks crossing + zone-zone (same-net intersect & different-net segment sweep) + teardrop and knockout-text zone paths. NOTE(rayon): single-threaded; pointer-order pair dedup → item-index order (identical results, pairs canonically UUID-ordered before reporting). Free pads not modeled. |
| `drc_test_provider_physical_clearance.cpp` | `providers/physical_clearance.rs` | Ported | Item/item, item/zone, internal poly/arc self-clearance, zone-layer outline/hole checks. R-tree pair iteration replaced by a bbox-filtered sweep over the expanded layer sets. Footprint-courtyard tree entries and bezier internal checks omitted (no corpus coverage). |
| `drc_test_provider_hole_to_hole.cpp` | `providers/hole_to_hole.rs` | Ported | Slot-aware hole shapes, micro-via skip, blind/buried layer-overlap gate, colocated-hole check, shared checked-pairs across the via/pad passes. |
| `drc_test_provider_edge_clearance.cpp` | `providers/edge_clearance.rs` | Ported | Edge decomposition (rect/poly → boundary segments, Edge.Cuts stroke forced to 0), Margin layer, NPTH-slot milled edges, castellated-pad exemption, per-(item, edge, pos) emission dedup, silk-edge checks. Gap: `resolveSilkDisposition` CROSSES_EDGE (needs the chained board outline); rounded-rect corner-radius decomposition. |
| `drc_test_provider_solder_mask.cpp` | `providers/solder_mask.rs` | Ported | Mask poly accumulation (web/2 expansion, deflate web/2 chamfered), silk-to-mask clearance (web > 0 path), aperture/copper/zone bridge checks with the aperture net map + deferred triplet reporting (master semantics: every cross-net pair). `silk_over_copper` shared with the silk provider (other agent). |
| `drc_test_provider_sliver_checker.cpp` | `providers/sliver_checker.rs` | Ported | Per-layer copper poly accumulation + simplify + the vertex sharp-angle scan with `ADVANCED_CFG` default tolerances (0.08 mm / 20° / 0.0008 mm). Item polygonisation approximates `TransformShapeToPolygon(ERROR_INSIDE)` with fixed-count round hulls. |
| `drc_test_provider_disallow.cpp` | `providers/disallow.rs` | Ported | Text-on-Edge.Cuts, anti-track keepout per-crossing reports, `EvalRules(DISALLOW)` + HOLE_PROXY second pass (`DrcItem::is_hole_proxy`), implicit-keepout marker snapping to the outline crossing. Gaps: footprint-type keepouts (need courtyard-based footprint items), dimensions/tables/barcodes not snapshotted. |
| `drc_test_provider_creepage.cpp` | `providers/creepage.rs` | **Deferred (documented stub)** | Reports nothing. Sizing: ~465-line provider + ~2700-line `drc_creepage_utils` visibility-graph machinery + board-outline assembly; no production corpus board ships creepage rules. |

### Engine-layer additions made for these providers (additive)

* `EvalRules` post-passes ported from `drc_engine.cpp`: net-tie zero-clearance
  fast path (`FOOTPRINT::GetNetTieCache`), classic clearance-override
  precedence (`GetClearanceOverrides` + board-minimum clamps), zone/pad local
  clearance max-ing and the board-minimum clearance floor, DIFF_PAIR_GAP
  board-minimum clamp. Driven by new `item::DrcItem` fields
  (`local_clearance`, `clearance_override`, `parent_footprint_uuid`,
  `net_tie_allowed_nets`, `is_hole_proxy`).
* `GeometryProvider` hook signatures now pass the receiver `Option<&DrcItem>`
  (previously an opaque index the provider couldn't resolve);
  `board_adapter::SnapshotGeometry` implements `intersectsArea` (incl. the
  HOLE_PROXY and zone-fill branches with the deflated-outline cache),
  `intersectsCourtyard` (front/back/either over chained courtyard polygons),
  `enclosedByArea` and `memberOfGroup`.
* `disallow_mask` now keys on the explicit `is_hole_proxy` flag (was
  mis-keyed on `has_hole`).

### Known deviations (clearance group)

* Conditionally-flashed pads/vias (unconnected-layer removal modes) resolve to
  *not flashed* on non start/end layers — the connectivity-driven
  `ZLO_FORCE_FLASHED` branch isn't modeled.
* Boards with stale legacy (KiCad-5 `filled_areas_thickness no`) zone fills
  can't be reproduced: `kicad-cli` refills zones before DRC and this port has
  no zone filler (affects qa `issue4774`, `issue8407` — documented in the
  test file).
* Text effective shapes come from the embedded newstroke font via
  `kicad-font` (stroke segments); knockout-text copper uses the stroke shapes
  rather than the knockout envelope polygon.
* Zone-zone different-net sweep picks the *minimum-actual* colliding segment
  per reference segment (the C++ takes the first in R-tree order), so marker
  positions can differ on multi-collision zone pairs; violation sets match.

### Verification (clearance group)

* `tests/clearance_providers.rs`: ports of `test_drc_regressions.cpp`
  (false-positive list: 13 boards at zero violations; false-negative cases
  intersectingzones=1, issue18142=1, issue2512 clearance=4, issue7241
  text-on-edge=1, reverse_via hole_clearance=1),
  `test_drc_keepout_disallow.cpp` (3 / 0), `test_solder_mask_bridging.cpp`
  (4), `test_solder_mask_track_to_pad.cpp` (≥1, track involved),
  `test_drc_arc_arc_edge_clearance.cpp` (track-arc vs cutout-arc UUIDs),
  `test_drc_physical_clearance.cpp` (max-physical == 0 gate). 12/12 green.
* `tests/clearance_oracle.rs` (run with `-- --ignored`): 17 boards vs
  `kicad-cli pcb drc --format json --severity-all --all-track-errors`
  (9.0.2), comparing multisets of `(type, sorted item UUIDs)` filtered to
  this group's codes — **zero unexplained differences**; 2 whitelist entries
  (solder_mask_bridge_test single-no-net-aperture pair, issue18878 master
  bridge-triplet rework), each individually documented in the test.

## Run-all driver (`run_all.rs`) — Phase 4 unified DRC glue

`run_all_drc(board, project_json, dru_text, options) -> DrcRunResult` is the
host-side glue the C++ `DRC_TOOL` / `PCBNEW_JOBS_HANDLER::JobExportDrc` perform
around `DRC_ENGINE::RunTests`. It builds **one** shared `BoardSnapshot` +
compiled engine via `board_adapter::prepare_drc` (project rule minimums,
netclass/keepout/custom rules, severities, exclusions, geometry provider,
`m_DRCMaxClearance`/`m_DRCMaxPhysicalClearance`, copper R-tree), runs the
providers against it, then resolves the error-limited `RunState` violations
into the three report sections the C++ `DRC_REPORT`/`JobExportDrc` distinguish.

| C++ analogue | Rust |
|---|---|
| provider registration + `RunTests` loop | the provider list in `run_all_drc` (order is multiset-irrelevant — each provider owns disjoint codes; per-code error limits are order-independent) |
| `PCB_MARKER` marker-type switch (`pcb_marker.cpp:73`) | `is_parity_code` + the `UNCONNECTED_ITEMS` split → `violations` / `unconnected` / `parity` sections |
| `JOB_PCB_DRC::UNITS` → `EDA_UNITS` | `DrcUnits` (mm/in/mils), `units_label` + IU→user `scale` |
| `m_severity` section mask | `DrcRunOptions::severity_mask` |
| `RC_ITEM::GetJsonViolation` (main+aux items, own pos + `GetItemDescription`) | `to_resolved`: max-2 affected items, snapshot per-item position + `board_item_description` |
| `BOARD_ITEM::GetItemDescription` overrides | `board_item_description` (track/arc length, via layer-mask, pad number/net/ref, zone layer-list, footprint, graphic) over the snapshot — `MessageTextFromValue` mm suffix |
| schematic-parity netlist fetch (`JobExportDrc` KIFACE netlist) | `load_parity_netlist`: sibling `.kicad_sch` → `kicad-sch-conn` `netlist_nets` → `SchNetlist`, run only when `--schematic-parity` |

**Zone refill**: `JobExportDrc` refills zones **only** when `--refill-zones` is
passed (`store_true`, default false; `command_pcb_drc.cpp:176`). The driver
mirrors the default (no refill) — it runs against the board's stored fills, so
the clearance/zone results match `kicad-cli pcb drc` without `--refill-zones`.
(A `--refill-zones` path would call `kicad-zone-filler` before snapshotting;
the dep is already present in dev-deps for the zone-connections harness.)

### Provider coverage (run-all wiring)

**Wired** (constructible from the shared snapshot / `&Board` without bespoke
input vectors): the **clearance family** (`copper_clearance`,
`physical_clearance`, `hole_to_hole`, `edge_clearance`, `solder_mask`,
`sliver_checker`, `disallow`, `creepage`), **connectivity**
(`ISOLATED_COPPER`, `UNCONNECTED_ITEMS`), and **schematic_parity**
(`MISSING`/`DUPLICATE`/`EXTRA_FOOTPRINT`, `NET_CONFLICT`) under
`--schematic-parity`.

**Not yet wired (known gaps for the pytest closer)** — these providers are
individually ported + verified (see the manufacturing/connectivity group
sections) but need a board→provider-inputs builder on top of
`board_adapter.rs` that does not yet exist (the integration convergence point
the manufacturing-group section flags). They are filtered out of the run-all
oracle on both sides:

* dimensional: `track_width`, `via_diameter`, `track_segment_length`,
  `track_angle`, `hole_size`, `annular_width`, `text_dims`, `text_mirroring`
  (need the per-item input vectors the providers consume);
* `silk_clearance`, `courtyard_clearance` (two-rtree broad phase + courtyard
  polygonisation host inputs);
* `connection_width` (pre-fractured per-(net,layer) outlines + confirm hook);
* `zone_connections` (`STARVED_THERMAL`) — needs the refilled-geometry
  `ZoneConnectionsInput` the `tests/zone_connections_provider.rs` harness
  builds via `kicad-zone-filler`;
* `footprint_checks`, `misc` (`INVALID_OUTLINE`/assertions/tuning),
  `matched_length`, `diff_pair_coupling`, `library_parity` (host findings /
  project data not assembled by `board_adapter`).

Adding any of these is **purely additive** — the sectioning, severity gating,
error limits, units and report wiring already handle every DRCE code.

### Verification (run-all driver)

* `src/run_all.rs` unit tests: `units_label_and_scale`,
  `parity_code_classification`, and `run_all_smoke` (drives the full driver on
  `issue2512`: 3 unconnected + clearance/isolated violations, asserts units
  label `in` and that affected items carry descriptions).
* `tests/run_all_oracle.rs::oracle_full_multiset` (run with `-- --ignored`):
  **10** 9.0.2-loadable boards spanning the violation families, comparing the
  **FULL** multiset across all three report sections against
  `kicad-cli pcb drc --format json --severity-all --all-track-errors
  --schematic-parity`. UUID-keyed codes (clearance family + `isolated_copper`
  + parity) compared as `(type, sorted UUIDs)`; `unconnected_items` (no
  per-item UUIDs on the Rust ratsnest) compared by per-board count. Codes not
  yet wired are filtered both sides. **Zero unexplained differences.**

#### Consolidated run-all oracle whitelist

Per-board full-multiset result (`oracle_full_multiset`, owned codes only):

| board | result |
|---|---|
| issue9870 | exact (unconnected 3, isolated 2) |
| connection_width_rules | exact (owned set empty after filtering `connection_width`) |
| multinetclasses_drc | exact (owned set empty after filtering `track_width 2`) |
| intersectingzones | exact (clearance/zones_intersect) |
| reverse_via | exact (hole_clearance) |
| issue2512 | clearance 4 + isolated 1 exact; **unconnected 0 (oracle) vs 3 (ours)** whitelisted |
| issue18142 | hole_to_hole 1 exact; **isolated_copper 4 (ours) vs 0 (oracle)** whitelisted (4 UUID entries) |
| issue7241 | exact (text_on_edge_cuts) |
| sliver | exact (copper_sliver) |
| issue5990 | exact |

Both whitelist reasons are the **same root cause**: pre-existing
`kicad-connectivity` ratsnest / isolated-island computation deltas vs 9.0.2's
result over the board's stored fills — confirmed by running the standalone
`ConnectivityProvider` (it emits the identical 3 unconnected on issue2512 and 4
isolated on issue18142), so they are *not* run-all driver regressions. The
connectivity provider is verified-exact only on its own whitelisted board set
(issue9870 et al., per the connectivity-group section); these two boards lie
outside it. Filtering-out (not whitelisted) on both sides: `track_width`,
`connection_width`, `silk_*`, `courtyards_*`, `starved_thermal`, etc. — the
not-yet-wired providers above.
