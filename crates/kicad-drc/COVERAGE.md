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
| `intersectsCourtyard('x')` / `insideCourtyard` | ✓ | **Hook** | `GeometryProvider::intersects_courtyard(side=None)`; the snapshot provider memoizes like `BOARD::m_IntersectsCourtyardCache` (see "Performance work (2026-10-23)"). |
| `intersectsFrontCourtyard` / `insideFrontCourtyard` | ✓ | **Hook** | `side=Some(true)`. |
| `intersectsBackCourtyard` / `insideBackCourtyard` | ✓ | **Hook** | `side=Some(false)`. |
| `memberOfGroup('x')` / `memberOf` | | **Hook** | `GeometryProvider::member_of_group`. |
| `memberOfFootprint('x')` | | **Hook** | `GeometryProvider::member_of_footprint`; the snapshot provider ports `testFootprintSelector`: the item's PARENT footprint (`GetParentFootprint`, so a footprint never matches itself) against a case-sensitive `wxString::Matches` reference wildcard, a `lib:fp` FPID when the selector contains `:`, or `${CLASS:name}`. Empty argument reports the C++ "Missing footprint argument" error. |
| `memberOfSheet('x')` | | **Stub (documented)** | Not registered (returns "Unrecognized function"): schematic-sheet membership; no corpus usage. |
| `memberOfSheetOrChildren('x')` | | **Stub (documented)** | As above. |

The "Hook" functions are fully wired in the evaluator; a wave-2 provider that
owns the board geometry installs a `GeometryProvider` to answer them. Every
function actually exercised by the production `.kicad_dru` corpus
(`hasNetclass`, `insideArea`/`intersectsArea`, `insideCourtyard`,
`intersectsArea`, `intersectsBackCourtyard`, `inDiffPair`, `isCoupledDiffPair`,
`existsOnLayer`, `isPlated`, `memberOf`, `memberOfFootprint`, `hasComponentClass`,
`fromTo`) is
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

`board_adapter::resolve_netclasses` mirrors `NET_SETTINGS::makeEffectiveNetclass`
(`net_settings.cpp`): every effective netclass — a single defined class, a
composite of pattern/label matches, **or an implicit class assigned by name but
never configured** — folds the *Default* netclass in as the lowest-priority
constituent, so any parameter (clearance, track width, via/uvia sizes) a class
leaves unset inherits from Default. Previously a net assigned to an undefined
class resolved to a nameless 0-clearance netclass; now it inherits Default's
clearance, matching `PAD::GetOwnClearance` (the pad-clearance display rings on
`multinetclasses_drc`).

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
| `drc_test_provider_silk_clearance.cpp` | `providers/silk_clearance.rs` | Ported (decision) | `DRCE_SILK_CLEARANCE`, `DRCE_SILK_MASK_CLEARANCE`; per-candidate decision logic ported in full (EvalRules, minClearance derivation incl. mask `max(.,0)` clamp + missing-rule skip, same-layer UUID ordering, `collide_shapes`, message suppressed at clearance 0). The two-rtree broad phase + effective-shape decomposition (18 layer pairs) is host-built (`board_adapter::build_tier_c_inputs`). The `QueryCollidingPairs` `collidingCompounds` per-item-pair de-dup (one violation per item pair across all sub-shapes / all layer pairs) is ported in the provider's `run` loop. **Wired in run-all driver Tier C.** |
| `drc_test_provider_courtyard_clearance.cpp` | `providers/courtyard_clearance.rs` | Ported (decision) | `DRCE_MISSING_COURTYARD`, `DRCE_MALFORMED_COURTYARD`, `DRCE_OVERLAPPING_FOOTPRINTS`, `DRCE_PTH_IN_COURTYARD`, `DRCE_NPTH_IN_COURTYARD`; missing/malformed branching, UUID-sorted pairwise overlap, EvalRules `clearance>=0`/severity gate, message suppression at clearance 0, PTH/NPTH item assembly. `BuildCourtyardCaches` polygonisation + poly-vs-poly/hole-vs-poly `Collide` results are host-supplied (poly-vs-poly primitive not yet exposed by `kicad-math`). The `MALFORMED_COURTYARDS` flag is raised by `chain_courtyard_shapes_checked` (unclosed contour → `(not a closed shape)`); the item COUNT per broken courtyard differs from 9.0.2 — see the Tier B notes below. |
| `drc_test_provider_footprint_checks.cpp` | `providers/footprint_checks.rs` | Ported (orchestration) | `DRCE_FOOTPRINT_TYPE_MISMATCH`, `DRCE_PAD_TH_WITH_NO_HOLE`, `DRCE_PADSTACK`(+invalid), `DRCE_SHORTING_ITEMS`, `DRCE_FOOTPRINT`. The `FOOTPRINT::CheckFootprintAttributes/CheckPads/CheckNetTies/CheckNetTiePadGroups` helpers live in the pcb model; the provider ports the `Run()` orchestration (error-limit gating, codes, 1/2/3-item lists, message handling) and consumes the helper callback findings the host collects. |
| `drc_test_provider_misc.cpp` | `providers/misc.rs` | Ported (partial) | `DRCE_DISABLED_LAYER_ITEM` (full pure-logic port: SMD/CONN principal-layer test, via layer-pair, general `~enabled & AllCuMask` set) + text-var findings (`DRCE_UNRESOLVED_VARIABLE`/`GENERIC_WARNING`/`GENERIC_ERROR`). `testOutline` (`DRCE_INVALID_OUTLINE`, needs `BuildBoardPolygonOutlines`), `testAssertions` (`DRCE_ASSERTION_FAILURE`, needs `engine->ProcessAssertions`) and `testMissingTuningProfiles` (needs project `NET_SETTINGS`) are host-supplied findings. |
| `drc_test_provider_connection_width.cpp` | `providers/connection_width.rs` | Ported (algorithm) | `DRCE_CONNECTION_WIDTH`; the **`POLYGON_TEST`/`VERTEX_SET` neck detector** (`FindPairs`→`getKink`→`isSubstantial`, with `createList` winding-normalisation, `zOrder` Morton code, `locallyInside`, outline-walk bridge skip, `m_hits`/`all_hits` de-dup, the `delta_i>1`/`dist2<limit2`/substantial-both-sides gates) ported in full. Copper gather+`Fracture()` per (net,layer) and the midpoint hit-test confirmation (contributing items + `EvalRules`, exact-`Min()==W` gate) are host-supplied (`confirm` callback + pre-fractured outlines, built by `board_adapter::build_tier_c_inputs` + the `run_tier_c` `confirm_neck` hit-test). **Wired in run-all driver Tier C.** |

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

**Courtyard polygonisation (round 5, was a deviation, now exact).**
`chain_courtyard_shapes` is the port of the `ConvertOutlineToPolygon` call
inside `FOOTPRINT::BuildCourtyardCaches` (`pcbnew/footprint.cpp:3717-3817`)
and now mirrors all three of its numbers: `maxError = 0.005 mm`
(`COURTYARD_MAX_ERROR` — *not* `ARC_LOW_DEF`), `chainingEpsilon = 0.02 mm`
(`COURTYARD_CHAINING_EPSILON`), and the closing
`Inflate( -maxError, CHAMFER_ACUTE_CORNERS, maxError )` that shrinks the cached
courtyard so *touching* courtyards stay legal. It previously used `ARC_LOW_DEF`
(0.02 mm), a 0.01 mm chaining epsilon, and no shrink, which let a curved
courtyard bulge ~0.0105 mm past its true outline and produce false
`courtyards_overlap` errors against neighbours 0.01 mm away. `GetCourtyard()` /
`GetCachedCourtyard()` are KiCad's only courtyard accessors and both return the
shrunk cache, so every consumer (DRC overlap, `intersectsCourtyard`,
placement checks) sees the same polygon.

**Footprints as DRC items.** Footprints are not pushed into
`BoardSnapshot::items` (only their pads / fields / graphics / zones are), so
`item_by_uuid` cannot resolve a footprint UUID. `BoardSnapshot::footprint_by_uuid`
plus `FootprintMeta::{position, layer, drc}` cover the two places that need it:
`EvalRules( COURTYARD_CLEARANCE_CONSTRAINT, fpA, fpB, … )` (which previously got
a `DrcItem::default()`, so `A.Type == 'Footprint'` could never match), and the
report resolver, which previously gave every footprint-addressed violation an
empty description at position (0,0).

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
| `drc_test_provider_connectivity.cpp` | `providers/connectivity.rs` | `ISOLATED_COPPER`, `UNCONNECTED_ITEMS`, `DANGLING_TRACK`, `DANGLING_VIA`; (deferred: `TRACK_ON_POST_MACHINED_LAYER`, `TRACK_NOT_CENTERED_ON_VIA`) | **Ported** |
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
  zones (`fill_mode == CopperThieving`) exactly as C++. `DANGLING_TRACK` /
  `DANGLING_VIA`: one per track/arc/via whose endpoint connects to nothing,
  via `ConnectivityData::test_track_endpoint_dangling` (port of
  `CONNECTIVITY_DATA::TestTrackEndpointDangling`, `aIgnoreTracksInPads = true`).
  The trace/arc branch re-tests each endpoint against the connected items'
  effective shapes at `accuracy = width/2` (with the zone / both-ends-in-pad
  early-outs and the `getMinDist` start/end attribution); the via branch flags
  no-connection (net > 0) or single-layer-only connection. The C++ inline
  `VIA_DANGLING_CONSTRAINT` ignore-gate is handled centrally by the run-state
  severity filter (`DanglingVia` defaults to **warning**), so the provider
  emits the raw `DRC_ITEM` exactly as C++ creates it.
  **Note (Part 2 / ratsnest coverage):** the per-net ratsnest is now built for
  *all* nets, not just the lowest-numbered ones. The connectivity algo's
  `new_item` was missing the `markItemNetAsDirty` that
  `CN_CONNECTIVITY_ALGO::Add` runs for every connected item
  (`connectivity_algo.cpp:233`); only zone nets were marked dirty, so
  `net_count()`/`m_dirtyNets` covered only nets 0..max-zone-net and
  `UNCONNECTED_ITEMS` under-fired on higher nets (e.g. the trail-cam SD_D1
  floaters). The fix is purely in the ratsnest/dirty bookkeeping — it does
  **not** touch `search_clusters`/`connected_items` (the router's cluster
  path), so the router is unaffected. **Deferred:** post-machined-layer
  (`IsBackdrilledOrPostMachined` not modelled), not-centered-on-via (needs the
  `CN_ITEM` neighbour walk with via hit-testing).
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
  pre-filter is applied by the `pcbr` host in a conservative form (the pad's
  copper box grown by half the largest resolvable thermal gap + slack, against
  the zone outline box merged with its fill boxes), so it only skips pads whose
  thermal outline cannot cross the fill — pads that produce zero spokes and
  are skipped anyway — before any rule is evaluated. The resolver accessors
  live on `kicad_zone_filler::ZoneRuleResolver`, which borrows the board
  read-only (the `ZoneFiller` methods delegate to it). The constraint name follows **master**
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
    `trailcam_connectivity_provider_counts` runs the full provider on the
    trail-cam board and asserts the KiCad-9.0.2 oracle counts: `track_dangling`
    = 6, `via_dangling` = 0, `unconnected_items` = 2, `isolated_copper` = 0.
    Dangling-endpoint branch coverage lives in
    `kicad-connectivity/tests/dangling.rs` (synthetic single-layer /
    no-connection / two-layer via cases + the trail-cam oracle counts).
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

**Wired — Tier A (dimensional / text; wave-3).** The pure-board-geometry
providers are now wired into `run_all_drc` via a single host-side input
builder, `board_adapter::build_tier_a_inputs(board, snapshot) -> TierAInputs`,
which ports each provider's `Run()` board iteration into the owned per-item
input vector it consumes (reusing the snapshot's pre-built `DrcItem`s, keyed by
UUID, so netclass / type / via-kind resolution matches the clearance family).
They report bare `DrcItem`s into the same sink as the connectivity / parity
providers (marker position resolved from the affected item's snapshot geometry
in `to_resolved`):

* `track_width` — `board->Tracks()` traces/arcs → `GetWidth()`/layer;
* `track_segment_length` — `GetLength()` (Euclidean for traces, arc length via
  `ShapeArc::from_three_points` for arcs);
* `via_diameter` — vias → `GetWidth(ALL_LAYERS)`;
* `hole_size` — pads with a drill → `GetDrillSize()`; vias → `GetDrillValue()`
  (+ micro-via classification);
* `annular_width` — vias (per unique padstack layer, `drill/2`/`width(layer)/2`)
  + PTH pads (fast-path annulus `(size−drill)/2` rotated by orientation; the
  custom-shape / same-number-copper **slow path** stays a documented host gap —
  `slow_path_points = None`, so a 1 mm-pad/1 mm-drill J2 mounting pad resolves a
  fast-path **0** annulus where 9.0.2's `NearestPoints` reads −0.0043 mm; both
  fail any positive min);
* `text_dims` — visible field/text/textbox → `GetTextSize().y` /
  `GetEffectiveTextPenWidth()` (snapshotted on the text item; the outline-font
  glyph-collapse branch remains host-supplied);
* `text_mirroring` — top/bottom text layers → `IsMirrored()` + layer
  enabled/visible (mirror flag read from the raw board texts);
* `track_angle` — straight traces; the connected-track set is derived by
  shared-endpoint adjacency (the `connectivity->GetConnectedTracks` analogue)
  and `pad_at` answers `board->GetPad(p, {layer})` over the snapshot's flashing
  pads;
* `misc` — `testDisabledLayers` only (SMD/CONN principal-layer, via layer-pair,
  general layer-set branching); the outline / assertion / tuning-profile
  host-supplied findings are left empty (no board-outline polygonisation /
  `ProcessAssertions` / project `NET_SETTINGS` in this path).

`DrcRunOptions::quick` (default `false`) runs **only** the original clearance +
connectivity + parity subset, skipping Tier A — threaded from the `pcbr drc`
CLI as `--quick` so a dense routing loop can self-check fast. The full set is
the default.

Verified on the trail-cam JLC board (`pcbr drc --fab jlcpcb`): `annular_width`
fires the 2 J2 PTH mounting pads at (58.57, 37.95)/(58.57, 29.95) with **0.0000
mm** actual annulus — matching the 9.0.2 baseline of exactly 2 on the board's
native 0.1 mm annular min — plus 19 vias whose 0.1 mm annulus the **0.13 mm**
jlcpcb fab gate rejects (genuine fab-gate failures; 9.0.2 flags them too under a
0.13 mm `m_ViasMinAnnularWidth`). `--quick` drops all 21. The other Tier A
categories report 0 on this routed board and run without panicking.

**Run-all oracle:** the Tier A codes (`track_width`, `via_diameter`,
`track_segment_length`, `track_angle`, `drill_out_of_range`,
`microvia_drill_out_of_range`, `annular_width`, `text_height`, `text_thickness`,
`mirrored_text_on_front_layer`, `nonmirrored_text_on_back_layer`,
`disabled_layer_item`) are **not** in `run_all_oracle.rs`'s `UUID_KEYS`, so they
are still filtered on both sides of `oracle_full_multiset` — wiring them runs
the providers but does not yet add a full-multiset oracle equality check (that
end-to-end convergence needs the per-board UUID/message parity sweep flagged in
the manufacturing-group section). Wiring is verified by
`tests/tier_a_wiring.rs` (builder geometry extraction + full-vs-quick firing on
the trail-cam board) and the `board_adapter` inline-board builder unit test.

**Wired — Tier B (footprint self-checks / courtyard / zone-connection /
rule-driven; wave-4).** The providers whose inputs need a *ported model helper*
or *reuse existing snapshot geometry*. Built by
`board_adapter::build_tier_b_inputs(board, snapshot, engine) -> TierBInputs`
and run by `run_all::run_tier_b` (gated on `!quick`, into the same bare sink):

* `footprint_checks` (`DRCE_PADSTACK`/`DRCE_PADSTACK_INVALID`,
  `DRCE_PAD_TH_WITH_NO_HOLE`, `DRCE_FOOTPRINT_TYPE_MISMATCH`,
  `DRCE_SHORTING_ITEMS`/`DRCE_FOOTPRINT`) — the host ports the
  `FOOTPRINT::CheckFootprintAttributes` / `CheckPads` (→ `PAD::CheckPad` /
  `doCheckPad`) / `CheckNetTiePadGroups` helper bodies into
  `board_adapter::collect_footprint_findings`, faithfully reproducing the C++
  control flow: `GetLikelyAttribute` vs `GetTypeName` mismatch, the padstack
  attribute/property switch (`DRCE_PADSTACK`/`_INVALID` cases), and the
  `doCheckPad` "PTH pad hole leaves no copper" subtraction (pad copper polygon
  built with an ERROR_INSIDE bias `BooleanSubtract` the hole oval built with an
  ERROR_OUTSIDE bias → empty). `GetPrincipalLayer` is the marker layer, the pad
  is the single affected item; `ForEachUniqueLayer` (NORMAL mode → once)
  guarantees one finding per pad. **Deferred:** `CheckNetTies` (the copper-
  graphic polygonisation + per-layer collision shorting analysis) — only the
  net-tie *group* validation (`CheckNetTiePadGroups`) is ported; the
  `aForPadProperties`-gated "(not fully inside copper)" branch (off in DRC) and
  the per-layer `FRONT_INNER_BACK`/`CUSTOM` padstack duplication are
  documented gaps with no production-board coverage.
* `courtyard_clearance` (`DRCE_MISSING_COURTYARD`, `DRCE_MALFORMED_COURTYARD`,
  `DRCE_OVERLAPPING_FOOTPRINTS`, `DRCE_PTH_IN_COURTYARD`/`DRCE_NPTH_IN_COURTYARD`)
  — reuses the snapshot's chained courtyard polygons
  (`FootprintMeta::courtyard_{front,back}`, from `BuildCourtyardCaches`). The
  per-footprint missing/has-courtyard branch and the UUID-sorted pairwise
  front-front / back-back overlap loop are ported; the poly-vs-poly overlap is
  computed by `polysets_collide` (vertex-inside-other + edge-crossing — the
  `kicad-math` poly-vs-poly primitive is still unexposed). The
  `MALFORMED_COURTYARDS` flag IS now raised: `chain_courtyard_shapes_checked`
  reports `ConvertOutlineToPolygon`'s **false** return (an unclosed contour)
  and the `(not a closed shape)` handler message, so a footprint with a broken
  courtyard is reported `malformed_courtyard` instead of falling through to
  `missing_courtyard` (which defaults to `Ignore`, i.e. it used to vanish).
  **Deferred:** (a) the *number* of `DRCE_MALFORMED_COURTYARD` items — 9.0.2
  calls the handler once per discontinuity walk and restarts chaining over the
  unused `PCB_SHAPE`s, so one gap in a ring can be reported several times
  (`issue2568`: oracle 3, this port 1 — same footprint, same diagnosis);
  matching it needs per-`PCB_SHAPE` chaining with the C++'s `SKIP_STRUCT`
  restart order rather than this port's flattened-segment chaining; (b) the
  other `ConvertOutlineToPolygon` failure modes (`(self-intersecting)`,
  null/very-small shapes); (c) master's `report_gap`, which reports BOTH open
  ends at the midpoint between the two nearest shapes from a kd-tree and
  deduplicates by shape pair — the snapshot keeps no per-shape identity, so we
  follow 9.0.2 (one call, at the dead end); and (d) the hole-in-courtyard
  sweep — no corpus coverage on the wired board.
* `matched_length` / `diff_pair_coupling` — **rule-driven**: `build_tier_b_inputs`
  extracts each engine `DRC_RULE`'s `LENGTH`/`SKEW`/`VIA_COUNT` (resp.
  `DIFF_PAIR_GAP`/`MAX_UNCOUPLED`) constraints into `MatchedLengthRule` /
  `DiffPairRule`, and `run_tier_b` runs the provider's space-domain comparison
  functions per rule. With no such user rule (the common case, incl. this
  board) both lists are empty → the providers emit nothing but are wired and
  cannot break. (A full check additionally needs a host-assembled
  `DRC_LENGTH_REPORT` of per-net connections — deferred; the comparison logic
  itself is unit-tested in the provider modules.)

**Wired — `zone_connections` (host-supplied).** `STARVED_THERMAL` needs the
zone filler's inheritance-aware `EvalZoneConnection`/`EvalThermalReliefGap`
resolution + the refilled/stored fill geometry, which live in
`kicad-zone-filler` — a crate *downstream* of `kicad-drc` (it depends on
`kicad-drc`), so `board_adapter` cannot build the input without a dependency
cycle. The input is therefore **host-supplied**: `DrcRunOptions` carries an
optional `zone_connections: Option<ZoneConnectionsInput>` and the host (`pcbr`,
`zone::build_zone_connections_input`) assembles it from the board's **stored
fills** (no refill — matching `kicad-cli pcb drc` without `--refill-zones`),
mirroring the `tests/zone_connections_provider.rs` `collect_input`. `run_tier_b`
runs the provider when the input is present. `--quick` (and a `None` input)
skip it.

**Provider selection** (`DrcRunOptions::providers`, not in KiCad).
`DrcProviderSet::ALL` is the full run every DRC caller passes. A narrower set
(`DrcProviderSet::only(&[DrcProvider::…])`) skips the omitted providers — the
Tier A/B/C families and connectivity together with their input construction —
for hosts that consume only some codes (`pcbr`'s inter-net conflict guard runs
copper clearance, physical clearance, hole-to-hole and solder mask). Error
limits are per code and the selected providers keep their order, so a code
whose producers are all selected gets exactly the full run's violations.

**Not yet wired (remaining gaps)** — individually ported + verified, but need
host inputs `board_adapter` does not yet assemble (filtered out of the run-all
oracle on both sides):

* `footprint_checks` `CheckNetTies` shorting analysis, `misc`
  outline/assertion/tuning findings, `library_parity` (host findings / project
  data not assembled by `board_adapter`);
* `annular_width` / `text_dims` slow paths above (`NearestPoints` pad annulus,
  outline-font glyph collapse).

Adding any of these is **purely additive** — the sectioning, severity gating,
error limits, units and report wiring already handle every DRCE code.

**Tier B verified on the trail-cam JLC board** (`pcbr drc --fab jlcpcb`):
`footprint_checks` flags exactly **2 `padstack`** "PTH pad hole leaves no
copper" on J2's PTH mounting pads at (58.570, 37.950)/(58.570, 29.950) — the
1 mm-pad / 1 mm-drill zero-annulus pads, matching the 9.0.2 baseline.
`zone_connections` flags `starved_thermal` on **U4's two GND pads** at
(13.250, 6.630) [pad 2] and (19.750, 6.630) [pad 15] (the expected baseline
pair). The port additionally reports **2 more** `starved_thermal` (R2 pad 2 at
(21.43, 62.5), C5 pad 2 at (45.5, 62.5)) — these two board-edge 0402 SMD GND
pads genuinely resolve **1** F.Cu thermal spoke in *this* board file's fill
(min 2), the same condition as the U4 pads, so a faithful run reports them; the
count is invariant under refill (verified) and is a property of this specific
fill, not a port defect (the task's "2" baseline reflects a board state where
those pads had ≥2 spokes). `courtyard_clearance`, `matched_length` and
`diff_pair_coupling` report **0** (no overlap / no length-or-DP rule) and run
without panic or false-positives. `--quick` drops every Tier B code.

**Wired — Tier C (silk clearance / connection width; broad-phase + polygon).**
The two providers that need the broad-phase R-trees / merged-copper polygon
infrastructure are wired via
`board_adapter::build_tier_c_inputs(board, snapshot, engine) -> TierCInputs`
and `run_all::run_tier_c`, gated behind `!quick` exactly like Tiers A/B:

* `silk_clearance` — the host builds the two `DRC_RTREE`s (silk features on
  F/B.SilkS; target features on the mask/copper/edge/courtyard/fab/paste/adhes
  layers), walks the **18 `LAYER_PAIR`s** in the C++ order, queries the target
  tree per silk-item bbox, decomposes each item's effective shape into
  sub-shapes and emits one `SilkCandidate` per (silk sub-shape, target
  sub-shape). Rule-area zones are excluded (`isRuleArea`); tented targets
  (vias) substitute the hole shape (or skip when no hole); same-footprint
  PCB_SHAPE pairs are skipped. The provider's `run` ports the
  `QueryCollidingPairs` `collidingCompounds` de-dup so each item pair yields at
  most one violation across all its sub-shapes and across all layer pairs (so a
  silk-over-pad pair that collides on F.Mask reports `silk_over_copper` and is
  not also reported as `silk_overlap` on F.Cu — the F.Mask pair is visited
  first, matching the C++ layer-pair order). **Two 9.0.2-parity points:**
  (1) `silk_over_copper` ("Silkscreen clipped by solder mask") is, in 9.0.2,
  produced by `drc_test_provider_solder_mask::testSilkToMaskClearance`, which
  tests each silk feature against the **unified whole-board solder-mask polygon**
  (`m_fullSolderMaskRTree`) and emits **one** `DRCE_SILK_CLEARANCE` per silk
  feature (`SetItems(item)` — silk only). kicad-rs produces the same code from
  the silk provider's per-pad F.Mask path (its own solder-mask provider only does
  the silk path for soldermask-min-width > 0), so the `run` de-dup keys the mask
  path **per silk feature** (`cand.ref_uuid`), not per (silk, pad) pair —
  otherwise a reference label straddling two adjacent pad masks double-counts.
  (2) an unfilled silk **circle** is a single `SHAPE_ARC(center, end, ANGLE_360,
  width)` (`EDA_SHAPE::makeEffectiveShapes`), built in `board_adapter`'s
  `pcb_shape_collision_shapes`; the prior 36-gon fat-segment ring's round caps
  over-reach the true circle and phantom-fired silk_overlap on sub-micron
  near-misses (R24 silk circle vs J2 reference text).
* `connection_width` — the host gathers all flashing copper per `(netcode,
  layer)` (zones via their per-layer fill, tracks/arcs on-layer,
  vias/pads via `FlashLayer`), merges into one `SHAPE_POLY_SET`, `Fracture()`s
  it and keeps the outlines (`NetLayerPolys`); resolves the distinct
  `CONNECTION_WIDTH_CONSTRAINT` min-widths from the engine rules and the doubled
  `2*(DRCEpsilon+maxError+extraClearance)` epsilon. One provider runs per
  `(net, layer)` dataset with a `confirm` closure capturing that layer; the
  closure ports `min_checker`'s midpoint hit-test (copper R-tree
  `GetObjectsAt`+HitTest at the choke point, plus copper-zone
  `HitTestFilledArea`), runs `EvalRules(CONNECTION_WIDTH, item1, item2, layer)`
  over the first two contributing items, and the provider gates on the exact
  `Min() == W`.

**Tier C verified on the trail-cam JLC board** (`pcbr drc --fab jlcpcb`):
`silk_clearance` reports **36 `silk_over_copper` + 25 `silk_overlap`** (cosmetic
silk-over-pad / silk-over-silk issues, faithful to KiCad), matching EXACTLY the
KiCad 9.0.2 oracle on `trailcam_kicad9.kicad_pcb` (`kicad-cli pcb drc`,
default-class clearance 0.2 mm). `connection_width` reports
**0** (no necks below the min connection width) and runs without panic. The
`connection_width` neck path is verified non-trivially on
`qa/data/pcbnew/connection_width_rules.kicad_pcb` (**3** `connection_width`,
matching the 9.0.2 oracle). `--quick` drops every Tier C code.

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

## Performance work and diagnostics (2026-10-19, finding 4 of the rule-parity brief)

Full `kicad-cli-rs pcb drc` on the 429-footprint powerbank power board (152-rule
`.kicad_dru`) aborted at a 2.9 GB address-space limit after ~370 s. It now
finishes in 27 s at 0.19 GB peak RSS with a byte-identical report. Changes
(all result-preserving; verified by diffing the full JSON report before/after):

| Where | Change |
|---|---|
| `build_silk_candidates` / `providers/silk_clearance.rs` | **The memory blow-up.** Candidates were materialised per (silk sub-shape × target sub-shape) with deep copies of both `DrcItem`s and both shapes: 6.4 M candidates, each silk stroke over a GND pour cloning the whole fill. A candidate is now one broad-phase item pair holding `Rc`-shared items, uuids and shape lists; the provider walks the sub-shape pairs itself in the same order and evaluates the rules once per pair (9 651 candidates). |
| `providers/solder_mask.rs`, `providers/sliver_checker.rs` | Item shapes are appended (`append_shape_outlines`, `TransformShapeToPolygon` semantics) and unioned by the one `Simplify()` the C++ also does, instead of `boolean_add` per item into a growing polygon (quadratic). |
| `drc_rule_condition.rs` / `engine.rs` | `SharedItems`: one `EvalRules` call copies its two items once (`Rc`) for every rule condition instead of once per condition (×2 for the commutative retry). `PcbExprContext::items` holds `Rc<DrcItem>`. |
| kicad-math `shape_collisions.rs` | Exact bbox pre-filters (see kicad-math COVERAGE). |

Diagnostic environment knobs (not in KiCad; off by default):

- `KICAD_RS_DRC_TRACE=1` — after each `run_all_drc` phase / provider, print elapsed
  seconds and current / peak RSS to stderr (`run_all::trace`; pcbr adds the
  zone-connections input build).
- `KICAD_RS_DRC_NO_ERROR_LIMIT=1` — lift the per-code report caps
  (`ERROR_LIMIT` 199 / `EXTENDED_ERROR_LIMIT` 499) so every violation is listed;
  for parity analysis, since a capped list's composition depends on discovery order.

Rule-file errors: `prepare_drc` now returns the parser's reporter errors as `Err`
(KiCad's null log reporter makes `reportError` throw, aborting `InitEngine`), and
`kicad-cli-rs pcb drc` prints them before exiting 3.

## Performance work (2026-10-23, rule-evaluation hot path)

Full `pcbr drc --json` on the attempt-C power board (151-rule `.kicad_dru`, 111
`A.intersectsCourtyard('REF') && B.memberOfFootprint('REF')` "neck" rules, 429
footprints) went from 493 s to 46 s on the 2-vCPU perf VM (`--quick`: 457 s to
40 s; video demo 94 s to 36 s); every JSON report is byte-identical to the
pre-change one (attempt C full and quick, video, cm5_minima, coldfire). All
changes are caches or exact pre-filters; none changes an answer:

| Where | Change | Why the result cannot change |
|---|---|---|
| `board_adapter::wildcard_match` | No allocation: exact `==` when the pattern has no `*` / `?`, else a greedy matcher that backtracks to the last `*` (was a recursive matcher over two freshly collected `Vec<char>`; ~70 % of all CPU). | Same language (case-sensitive, `?` = one char); proptest against the old matcher, non-ASCII included. |
| `BoardSnapshot::intersects_courtyard_impl` | Selector → footprint list memoized per argument; bbox reject (item shapes vs courtyard vertices, 2 IU slack) before the polygon collide; collide result memoized per (item, shape layer, footprint, side), like KiCad's `BOARD::m_IntersectsCourtyardCache` (`pcbexpr_functions.cpp`). | The selector list is computed by the old scan predicate. The reject only skips pairs that `collide_polyset_shape` provably reports as non-colliding (see the doc comment; arcs are never rejected). The snapshot is immutable once shared (`Rc`), so memoized answers never go stale; the test `intersects_courtyard_cache.rs` compares every query against the old loop on two demo boards. |
| `BoardSnapshot::zones_named` (`intersectsArea`), `enclosedByArea` | Argument → zone list memoized; KIID sniffing hoisted out of the per-zone loop. | Same predicate, pure inputs. |
| `BoardSnapshot::collision_fill` (copper-clearance item-vs-zone, solder-mask item-vs-zone) | Zone fills are collided through a copy with a cached triangulation, built once per (zone, layer). The snapshot drops fill triangulations, so `collide_polyset_shape` re-triangulated the whole fill on every rect / polygon collide. | `cache_triangulation( false )` stores exactly the `build_triangulation( false )` triangles the uncached path recomputes; nothing else in a collide reads the triangulation. KiCad fills always carry a cached triangulation. |
| `DrcRuleCondition::run` / `SharedItems` | One VM `Context` (with its `PcbExprContext`) per evaluated item pair, re-armed for every condition run instead of allocated per run. | Every `PcbExprContext` field is overwritten and the value stack drained before each run; no error callback is ever set. |
| `run_all::run_tier_a` track-angle `pad_at` (`BOARD::GetPad( p, layer )`) | `PadPointIndex`: R-tree of pad shape boxes (all layers, +1 mm) as broad phase; was a scan of every snapshot item per track junction (15 s on the video demo). | The exact per-pad predicate runs on every candidate; a pad whose shapes cannot contain the point is never a candidate it could have accepted. Test `pad_point_index.rs`. |
| kicad-math `splitCollinearOutlines` (in `Simplify()`) | R-tree candidate enumeration for outlines over 32 points (was all pairs: the sliver checker's per-layer union `Simplify()` took ~25 s). | Candidates are visited in the same ascending order; proptest that both modes find the same pair and split identically. |
| `prepare_drc` | The `.kicad_pro` rule minimums are overlaid on a copy of the design settings (`BoardSnapshot::build_with_settings`) instead of on a clone of the whole board, zone fills included. | The clone differed from the board only in `design_settings`, and every settings read of the snapshot build and of `prepare_drc` now goes through the overlaid copy. |


## Performance work (2026-10-23, providers round 2)

Measured on the 2-vCPU perf VM against `perf/integration` (`a581ae0`); every
`pcbr drc --json --limit 100000` report (attempt C full and quick, video,
cm5_minima, coldfire, attempt D full) is byte-identical to the pre-change
(`5423700`) reports. All changes are early-outs the C++ has, skips that are
provably output-neutral, or indexes that return the same answer:

| Where | Change | Why the result cannot change |
|---|---|---|
| `DrcEngine::has_rules_for_constraint_type` + `track_angle`, `track_segment_length`, `track_width`, `via_diameter`, `annular_width`, `text_dims` | Ported each C++ `Run()`'s `HasRulesForConstraintType( … )` early-out (text dims: neither height nor thickness). `run_tier_a` no longer builds the track-angle `PadPointIndex` when no TRACK_ANGLE rule exists. | Without such a rule `EvalRules` returns a constraint with neither min nor max, and every one of these providers reports only on a failed min / max. (Board-setup implicit rules always carry track width, via diameter, annular width and silk text height / thickness, so only track angle and segment length are skipped on real boards.) |
| `build_connection_width_inputs` | The per-(net, layer) copper gather / merge / `Fracture()` is skipped when no distinct connection-width minimum passes `minWidth − epsilon > 0` (attempt C: 610 datasets, 3.1 s). | The C++ builds the polygons, but only `min_checker` reads them and it is submitted only for widths passing that test; the Rust provider applies the same test. |
| `providers/fill_index.rs` (`IndexedFill`), used by copper-clearance `testItemAgainstZone` (item and hole vs fill) and solder-mask item vs zone fills, built lazily once per (zone, layer) per provider run (`ClearanceRun::indexed_fill`) | R-tree over the fill's edges (in `IterateSegmentsWithHoles` order) and its cached triangles, replacing the whole-fill walks of `collide_shapes_with_polyset`: segment / circle distance (`SquaredDistanceToSeg` / `SquaredDistance`), containment (`containsSingle`) and the triangle loop for other shapes. This is the role of KiCad's `m_CopperZoneRTreeCache` (`DRC_RTREE::QueryColliding( bbox, shape, … )`). | Same `(actual, location)` with the same tie-breaking: per polygon the first edge (iteration order) at the minimum distance, then the first polygon; only edges within `|clearance|` (+256 IU for `SEG::SquaredDistance`'s rounding / f64 projection) can decide a hit, and all of them are candidates. Containment uses `PointInside`'s per-edge crossing test verbatim over the edges straddling the point's row (either half-row: a closed chain has an even number of straddling edges). Triangles are visited in triangulation order with the verbatim out-of-reach filter. Test `tests/fill_index.rs` compares every answer against the unindexed functions on four demo boards (plus probes on / next to fill vertices and edges); a denser `--ignored` variant exists. |
| `copper_clearance::other_shape_for`, `test_item_against_zone` | The other item's / the item's shape list is borrowed (`Cow`) instead of cloned per pair; only the unflashed-hole substitution allocates. | Same shapes, same order. |
| `copper_clearance::test_zones_to_zones` | Zone B's oriented fill segments + R-tree (`ZoneSegIndex`) built once per (zone, layer) for the pass, like the C++ `poly_segments` / `seg_rtrees` (attempt C: 348 builds for 145 distinct fills). | Same segment vector in the same order → identical bulk-loaded tree and query order. |

Timings (wall s, `pcbr drc --json --limit 100000`, one run each under the
shared CPU lock; run-to-run noise is about ±1 s):

| Board | `perf/integration` | guards | + fill index | + borrows, zone-zone cache | final |
|---|---|---|---|---|---|
| attempt C full | 46.1 | 44.1 | 34.2 / 36.0 / 35.0 | 35.2 / 33.8 / 34.2 | 34.8 |
| attempt C `--quick` | 39.5 | — | 30.1 | 30.8 | 29.7 |
| video | 34.3 | 32.0 | 26.3 | 27.8 | 25.7 |
| cm5_minima | 39.5 | — | — | 32.8 | 32.4 |
| coldfire | 11.8 | — | — | 9.1 | 8.8 |
| attempt D full | 176.6 | — | — | 143.3 | 139.0 |

("final" adds the lazy triangle tree and frees the fill indexes before the
zone-to-zone pass; the pre-change `5423700` attempt D full took 1294 s.)

Per phase (`KICAD_RS_DRC_TRACE`): attempt C copper clearance 26.5 → 17.4 s,
solder mask 1.4 → 0.3 s, tier C inputs 3.1 → 0.03 s; attempt D copper clearance
85.0 → 57.1 s, tier C inputs 10.3 → 0.03 s; video copper clearance 5.8 →
< 0.3 s. Peak RSS is unchanged within ~20 MB (the fill indexes are freed before
the zone-to-zone pass, and each `IndexedFill` builds its triangle tree only on
the first non-segment / non-circle query).

After these changes the attempt C profile is led by rule evaluation
(`DrcEngine::eval_rules` ≈ 43 % inclusive, mostly from the copper-clearance
item-vs-item pairs; `Uop::exec`, `intersects_courtyard`, `member_of_footprint`)
and `kicad-connectivity` (`search_connections`, whose `point_inside_chain` /
`squared_distance_to_polygon_seg` walks are the remaining unindexed fill
walks); the indexed fill collide itself is ≈ 2.5 %.
