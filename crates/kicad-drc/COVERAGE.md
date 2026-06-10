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
