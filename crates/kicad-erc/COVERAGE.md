# kicad-erc coverage

C++ source of truth: `/root/workspace/kicad/eeschema/erc/` (KiCad master).
Oracle: `kicad-cli` **9.0.2** (`sch erc --format json --severity-all`).

This crate ports the headless ERC: the per-code metadata and severities
(`erc_settings.cpp`, `erc_item.cpp`), the `ERC_TESTER` checks (`erc.cpp`), the
connection-graph subgraph checks (`connection_graph.cpp` `ercCheck*` /
`RunERC`), and the text/JSON report writers (`erc_report.cpp`). It runs against
a built `kicad_sch_conn::ConnectionGraph`.

Entry point: `kicad_erc::run_erc(&graph, &settings, show_all_errors)` →
`Vec<Violation>`. `erc_report::build_report` groups violations into an
`ErcReport` that serializes to the `erc.v1.json` schema.

## C++ → Rust map

| C++ source / function | Status | Rust |
| --- | --- | --- |
| `erc_settings.cpp` `ERCE_T`, default severities | **Ported** | `erc_settings.rs` `ErceT`, `ErcSettings::new` |
| `erc_settings.cpp` `m_defaultPinMap` (pin matrix) | **Ported** exactly | `DEFAULT_PIN_MAP` |
| `erc_settings.cpp` `m_PinMinDrive` | **Ported** exactly | `PIN_MIN_DRIVE` |
| `erc_settings.cpp` pin sort weights, sorting metric | **Ported** (SM_HEURISTICS default) | `pin_type_weight` |
| `erc_settings.cpp` `GetSeverity` special-cases (pin-to-pin, duplicate-pin, generic) | **Ported** | `ErcSettings::severity` |
| `erc_settings.cpp` JSON param read/write, `SHEETLIST_ERC_ITEMS_PROVIDER`, exclusions | **Deliberately omitted** — project-settings persistence / GUI marker provider; the report writer filters by severity directly | — |
| `erc_item.cpp` per-code title/settings-key/message | **Ported** | `erc_item.rs` `item_info` |
| `erc_item.cpp` `GetItemsWithSeverities` ordering | **Ported** | `ITEMS_WITH_SEVERITIES` |
| `erc_item.cpp` `ERC_TREE_MODEL::GetValue`, sheet-context item descriptions | **Deliberately omitted** — GUI tree model | — |
| `erc.cpp` `TestDuplicateSheetNames` | **Ported** | `erc.rs::test_duplicate_sheet_names` |
| `erc.cpp` `TestOffGridEndpoints` | **Ported** (wire/bus/bus-entry/pin; one pin per symbol) | `test_off_grid_endpoints` |
| `erc.cpp` `TestFourWayJunction` | **Ported** (pin-stack dedup, visible-pin preference) | `test_four_way_junction` |
| `erc.cpp` `TestLabelMultipleWires` | **Ported** | `test_label_multiple_wires` |
| `erc.cpp` `TestNoConnectPins` | **Ported** via the subgraph `ercCheckNoConnects` (the C++ `TestNoConnectPins` is a positional duplicate; `ercCheckNoConnects` produces the same `no_connect_connected` markers) | `erc_check_no_connects` |
| `erc.cpp` `TestPinToPin` (net-level) | **Ported**: pin matrix, stacked-pin skip, power-net detection, driver counting, heuristic marker resolution (nearest pin / weight ordering), pin-not-driven / power-pin-not-driven marker selection (incl. `show_all_errors`) | `test_pin_to_pin` |
| `erc.cpp` `TestPinToPin` net-chain cross-net phase | **Deferred** — needs `CONNECTION_GRAPH` net chains (`GetCommittedNetChains`), which `kicad-sch-conn` deliberately does not model (master-only feature; see its COVERAGE.md). The power-net-chain driver suppression is likewise deferred. | — |
| `erc.cpp` `TestMultUnitPinConflicts` | **Ported** | `test_mult_unit_pin_conflicts` |
| `erc.cpp` `TestDuplicatePinNets` | **Ported** (jumper-symbol skip, per-number net compare) | `test_duplicate_pin_nets` |
| `erc.cpp` `TestGroundPins` | **Ported** | `test_ground_pins` |
| `erc.cpp` `TestStackedPinNotation` | **Ported** (`ExpandStackedPinNotation` validity on shown number) | `test_stacked_pin_notation` |
| `erc.cpp` `TestSimilarLabels` | **Ported** (labels + power-pin values, case-fold buckets, cross-sheet local-label exemption) | `test_similar_labels` |
| `erc.cpp` `TestSameLocalGlobalLabel` | **Ported** | `test_same_local_global_label` |
| `erc.cpp` `TestMultiunitFootprints` | **Deferred** — needs per-instance footprint fields and the multi-unit `SCH_REFERENCE_LIST`; documented gap | `test_multiunit_footprints` (stub) |
| `erc.cpp` `TestMissingUnits` / missing input / bidi / power pins | **Deferred** — needs the lib-unit graphical-pin enumeration and reference-list; documented gap | `test_missing_units` (stub) |
| `erc.cpp` `TestMissingNetclasses` | **Deferred** — needs project `NET_SETTINGS` / netclass directives | — |
| `erc.cpp` `TestTextVars` / `TestFieldNameWhitespace` | **Deferred** — text-variable expansion (`${VAR}`) is not modeled in `kicad-sch-conn` (NOTE(kicad parity) there), and the drawing-sheet items need the worksheet layer | — |
| `erc.cpp` `TestSimModelIssues` | **Deferred** — needs the SPICE sim library manager | — |
| `erc.cpp` `TestLibSymbolIssues` (library-presence subset) | **Ported** — global + project-local `sym-lib-table`, `${VAR}` / `${KIPRJMOD}` expansion, missing-nickname / unloadable-library / missing-symbol messages. The `ERCE_LIB_SYMBOL_MISMATCH` deep `Compare` is deferred. | `lib_symbol_issues.rs` |
| `erc.cpp` `TestFootprintLinkIssues` | **Ported** — global + project-local `fp-lib-table`, `${VAR}` / `${KIPRJMOD}` expansion, and all three `cvpcb/cvpcb.cpp:40` outcomes (missing nickname / `(disabled)` row / footprint absent from the `.pretty`). Non-`KiCad` library types and text-variable footprint fields are skipped rather than guessed; see the module header. | `footprint_link_issues.rs` |
| `erc.cpp` `TestFootprintFilters` | **Deferred** — needs `LIB_SYMBOL::GetFPFilters` plus wildcard matching. Default severity is `Ignore` (`erc_settings.cpp:115`), so this is not a behaviour gap under default settings. | — |
| `erc.cpp` `RunRuleAreaERC` / rule areas | **Deferred** — rule areas are not consulted by `kicad-sch-conn` | — |
| `connection_graph.cpp` `RunERC` driver loop, `seenDriverInstances` dedup | **Ported** | `run_connection_graph_erc` |
| `connection_graph.cpp` `ercCheckMultipleDrivers` | **Ported** | `erc_check_multiple_drivers` |
| `connection_graph.cpp` `ercCheckBusToNetConflicts` | **Ported** | `erc_check_bus_to_net_conflicts` |
| `connection_graph.cpp` `ercCheckBusToBusConflicts` | **Ported** | `erc_check_bus_to_bus_conflicts` |
| `connection_graph.cpp` `ercCheckBusToBusEntryConflicts` | **Ported** (member walk, driver-name set, priority suppression) | `erc_check_bus_to_bus_entry_conflicts` |
| `connection_graph.cpp` `ercCheckFloatingWires` | **Ported** | `erc_check_floating_wires` |
| `connection_graph.cpp` `ercCheckDanglingWireEndpoints` | **Ported** (wire + bus-wire-entry, recomputed dangling) | `erc_check_dangling_wire_endpoints` |
| `connection_graph.cpp` `ercCheckNoConnects` | **Ported** (no-connect connected / dangling; isolated-pin; hier-pin suppression; power-pin via net-name; multi-pin power-symbol dangling) | `erc_check_no_connects` |
| `connection_graph.cpp` `ercCheckLabels` | **Ported** (early dangling-label report; single-pin / not-connected; bus-parent NC propagation; hierarchical-routing exemption; net-name neighbour pin crediting) | `erc_check_labels` |
| `connection_graph.cpp` `ercCheckDirectiveLabels` | **Ported** | `erc_check_directive_labels` |
| `connection_graph.cpp` `ercCheckSingleGlobalLabel` | **Ported** | `erc_check_single_global_label` |
| `connection_graph.cpp` `ercCheckHierSheets` | **Ported** (root-hier-label, dangling sheet pins, sheet-pin ↔ hier-label matching) | `erc_check_hier_sheets` |
| `connection_graph.cpp` `ercCheckLabels` bus-member sibling crediting (`collectBusMemberSiblings`) | **Partially ported** — bus-parent NC propagation and hierarchy detection are ported; the cross-instance bus-member sibling pin crediting is approximated and over-reports on `issue24449`/`issue19646` shared-bus designs (KNOWN GAP below) | `erc_check_labels` |
| `erc_report.cpp` `GetTextReport` / `WriteJsonReport` | **Ported** (JSON matches `erc.v1.json`; text report mirrors header / per-sheet sections / ignored-checks) | `erc_report.rs` |
| `erc.cpp` dangling-end machinery (`SCH_LINE`/`SCH_LABEL_BASE`/`SCH_BUS_ENTRY`/`SCH_SHEET_PIN` `UpdateDanglingState`) | **Ported** (scoped to ERC's needs) | `dangling.rs` |

## Additive changes to `kicad-sch-conn` (ADDITIVE-ONLY)

A block of read-only public accessor methods was added to
`connection_graph.rs` (`impl ConnectionGraph`) exposing introspection ERC
needs but that was otherwise private: net-name→subgraphs map, global/local
label caches, resolved subgraph name, driver display names, pin type / power /
name / number / visibility / stacked test, parent-symbol ref / value / power /
multiunit, label text, item kind / uuid / position, connection name / bus /
members / full-local-name, bus-entry connected bus, subgraph driver priority,
connected-items-empty, `screen_of_sheet_pub`, `pin_on_sheet_pub`. One
previously-unused new accessor, `pins_are_stacked`, mirrors `SCH_PIN::IsStacked`
(no pin-number comparison; type-compat via passive/NIC). No existing
`kicad-sch-conn` behaviour changed; its tests stay green.

## Global label used exactly once (not a deviation — read before "fixing" it)

A recurring report from schematic generators that wire everything with global
labels is "a mistyped global label creates a one-member orphan net and ERC says
nothing". Three separate checks live in this neighbourhood; only the middle one
fires with default settings, and that matches KiCad:

| Situation | Code / settings key | Default severity | Emitted by |
| --- | --- | --- | --- |
| Label (any kind) attached to nothing at all | `ErceT::LabelNotConnected` / `label_dangling` | Error | `erc_check_labels` (`all_pins == 0`), `erc_check_directive_labels` |
| Label whose net reaches exactly one pin — **the typo case** | `ErceT::LabelSinglePin` / `isolated_pin_label` | **Warning** | `erc_check_labels` (`all_pins == 1 && !has_nc`) |
| Global label text that occurs exactly once in the whole schematic, connected or not | `ErceT::SingleGlobalLabel` / `single_global_label` | **Ignore** | `erc_check_single_global_label` |

`single_global_label` is fully ported, but `ERC_SETTINGS::ERC_SETTINGS`
(`eeschema/erc/erc_settings.cpp:105`) defaults it to `RPT_SEVERITY_IGNORE`, so
`RunERC`/`run_erc` skips the check unless the project turns it on. Because
`--severity-all` only widens the *report* mask, `kicad-cli sch erc
--severity-all` does not resurrect an ignored check either — the text report
lists it under `** Ignored checks:`. Enable it the way KiCad does, through the
sibling `.kicad_pro`:

```json
{ "erc": { "rule_severities": { "single_global_label": "warning" } } }
```

`load_settings_for_schematic` reads that block, so the CLI honours it.

**Verified against the C++** at the pinned corpus commit
`87de73b20bb971b71dcf7f67d54867249acbeb98`:

```cpp
// eeschema/erc/erc_settings.cpp:105
m_ERCSeverities[ERCE_SINGLE_GLOBAL_LABEL] = RPT_SEVERITY_IGNORE;
```

The whole non-error default block (`erc_settings.cpp:97-126`) was compared
line for line against `ErcSettings::new()`; every entry matches, in the same
order.  The corpus argument below is kept only as corroboration — it was the
sole evidence when this was written, on a wrong premise that the C++ could not
be read.  Of the 104
corpus `.kicad_pro` files at settings `meta.version` 3 whose
`erc.rule_severities` block records `single_global_label`, 88 record `ignore`
and 16 record `warning`/`error`; the latter are legacy demos and fixtures whose
blocks also carry other stale values (`demos/video` has
`multiple_net_names: ignore`,
`unconnected_wire_endpoint: ignore`, `wire_dangling: warning`). The one
freshly-authored modern project,
`demos/jetson-agx-thor-baseboard/jetson-agx-thor-baseboard.kicad_pro`, agrees
with **every** default in `ErcSettings::new()` that it records, including
`single_global_label: ignore`, `four_way_junction: ignore`,
`isolated_pin_label` absent/`warning`, `label_dangling: error`. The ported qa
test `erc_single_global_labels` mirrors `test_erc_global_labels.cpp`, which has
to raise the severity to `ERROR` itself before it can count anything — which it
would not need if the default were reportable.

So the orphan-net typo *is* caught out of the box, as `isolated_pin_label`,
not as `single_global_label`. Behaviour pins:
`tests/global_label_once.rs` (fixtures `tests/data/global_label_{once,twice}.kicad_sch`).

## `lib_symbol_issues` noise, and how to silence it

`lib_symbol_issues` is emitted once per *symbol instance*, so a generated
schematic with no symbol library table reports one warning per part (a 217-part
design reported 502). Two mechanisms, both already honoured, remove it:

1. **A project-local `sym-lib-table` beside the schematic.** It is read after
   the global table and overrides it by nickname. The URIs KiCad writes use
   `${KIPRJMOD}`, which `expand_uri_vars_in_project` now resolves to the root
   schematic's directory (before that it stayed literal and every row failed to
   load — see `tests/lib_symbol_issues_kiprjmod.rs`).
2. **`erc.rule_severities` in the sibling `.kicad_pro`.**
   `{ "erc": { "rule_severities": { "lib_symbol_issues": "ignore" } } }`
   disables the check outright; `load_settings_for_schematic` applies it, so
   `kicad-cli-rs sch erc` honours it with no CLI flag.

`ErcReport::counts()` returns the `(total, errors, warnings)` split the text
report's footer prints, so a host can show the error/warning split on stdout
instead of a bare total.

## `footprint_link_issues`: a check the caller has to opt into calling

`footprint_link_issues` is a **warning by default** (`erc_settings.cpp:114`) —
unlike `footprint_filter`, which is `Ignore` — but like `TestLibSymbolIssues` it
is **not** part of `run_erc`, because the C++ only runs it when the CvPcb kiface
is present (`erc.cpp:2413`, `… && aCvPcb`). A host that wants it must call
`footprint_link_issues::test_footprint_link_issues(&graph, &settings, "<maj.min>")`
and extend its violation list, exactly as `kicad-cli-rs sch erc` already does for
`lib_symbol_issues::test_lib_symbol_issues`.

**As of this change `kicad-cli-rs sch erc` does not yet call it** (the CLI crate
was owned by another agent in the same wave), so a schematic with a broken
`Footprint` link still reports clean through the CLI. The wiring is a five-line
addition next to the existing `test_lib_symbol_issues` call in
`crates/kicad-cli/src/handlers/sch_erc.rs`.

The check needs a project-local `fp-lib-table` beside the schematic to be able
to say anything useful; without one, every assigned footprint is "the current
configuration does not include the footprint library '<nickname>'", the same
per-instance noise shape `lib_symbol_issues` has, and the same two escapes
(`${KIPRJMOD}`-based project table, or `rule_severities.footprint_link_issues`).

## Semantic deviations / known gaps

1. **Net chains (master-only)**: the cross-net pin-to-pin phase and the
   power-net-chain driver suppression in `TestPinToPin` are not ported because
   `kicad-sch-conn` does not model net chains. The qa
   `test_erc_net_chain_pin_to_pin.cpp` cases (which call
   `CreateNetChainFromPotential`) are therefore not ported.
2. **Dynamic power symbols**: `ERC_dynamic_power_symbol_test` (qa
   `ERCHierarchicalSchematics`, expected 2) over-reports — master's dynamic
   power-symbol subgraph generation / driver resolution differs from what
   `kicad-sch-conn` models. This sub-case is excluded from the ported qa test.
3. **Bus-member hierarchical-label crediting**: `issue24449/BusHierLabels`
   (expected 0) and the cross-instance sibling crediting in `ercCheckLabels`
   are approximated; we over-report `label_dangling` there. The
   `issue19646` case (expected 5 `label_dangling`) does pass — it is the
   bus-member-local-pins path, which is ported.
4. **Marker attribution order**: for `multiple_net_names` (driver conflict),
   `different_unit_net` and `unconnected_wire_endpoint`, which item/endpoint
   gets the marker depends on item-iteration order (documented in
   `kicad-sch-conn` COVERAGE.md). Counts are stable; the oracle compares these
   by per-sheet count.
5. **Text variables**: `${VAR}` expansion is not modeled, so
   `unresolved_variable`, `undefined_netclass`, `field_name_whitespace` and the
   variable-resolved label/value comparisons are deferred.
6. **Schematic internal units**: `kicad-sch` stores coordinates in schematic
   IU (100 nm). The off-grid check uses the 50-mil connection grid expressed in
   IU (`50 * 254`). Report positions divide IU by `pcbIUScale.IU_PER_MM` (1e6),
   matching the C++ report writer's use of `pcbIUScale`.

## Project-file (`.kicad_pro`) ERC settings + report units (Phase 4 glue)

`ERC_SETTINGS` is a `NESTED_SETTINGS` loaded from the project file's `erc`
block (`schematic.cpp:206` `new ERC_SETTINGS( &project, "erc" )`). The Phase-4
glue ports the two `PARAM_LAMBDA` loaders that affect the violation set:

* `ErcSettings::apply_project_json(&erc)` — `erc.rule_severities` (keyed by
  `ERC_ITEM::GetSettingsKey`, over `GetItemsWithSeverities`) and `erc.pin_map`
  (the `ELECTRICAL_PINTYPES_TOTAL²` `PIN_ERROR` matrix). `SeverityFromString`
  mirrors `widgets/report_severity.cpp`.
* `erc_exclusions(&erc)` — the `erc.erc_exclusions` array (string or
  `[string, comment]` entries). Parsed/returned; **exclusion→marker matching
  is not wired** (the serialized-marker string carries a position/uuid tuple a
  full marker would reproduce; `--severity-all` includes exclusions anyway, so
  the violation *set* is unaffected — documented gap).
* `load_settings_for_schematic(sch_path)` — the host convenience the CLI
  handler calls: defaults + the sibling `.kicad_pro` `erc` block.

Report units: `erc_report::build_report(.., units)` honours `--units`
(`mm`|`in`|`mils`, `EDA_UNIT_UTILS::GetLabel` + the IU→user scale); the JSON
`coordinate_units` and affected-item `pos` and the text report's
`@(x u, y u)` lines are units-aware. The JSON affected-item list is capped to
the **main + aux** items (max 2), matching `RC_ITEM::GetJsonViolation`.

**Known gap — affected-item descriptions/positions:** `GetJsonViolation` emits
each affected item's *own* `GetPosition()` and `SCH_ITEM::GetItemDescription`.
The Rust `Violation` carries the marker position (which the C++ places at the
main item, so the main item's pos matches) but not the per-item geometry or
the per-type description; affected-item `description` is therefore empty and
aux-item positions fall back to the marker position. This affects only the
report document's prose, not the violation multiset (the oracle test keys on
`(settings_key, sheet, marker x, marker y)`).

Verified: `erc_settings` unit tests (`project_json_overrides_severity_and_pinmap`,
`project_json_pin_map_override`, `erc_exclusions_parse`) and the integration
test `tests/qa_erc.rs::project_severity_override_gates_check` (on
`issue18606`: defaults emit 1 `PIN_NOT_CONNECTED`; with the project's
`pin_not_connected: ignore` applied, 0 — the gating is enforced).

## Verification

### Ported qa tests (`tests/qa_erc.rs`, 17 tests, all green)

| C++ qa test | Fixture(s) | Asserted |
| --- | --- | --- |
| `test_erc_four_way.cpp` | `issue17870` | 6 four-way junctions |
| `test_erc_label_multiple_wires.cpp` | `issue18346` | 1 label-multiple-wires |
| `test_erc_unconnected_wire_endpoints.cpp` | `erc_wire_endpoints` | 4 |
| `test_erc_wire_bus_entry.cpp` | `unconnected_bus_entry_qa` | 8 |
| `test_erc_no_connect.cpp` | `NoConnectOnPin/OnLine/WithLabel/WithGlobalLabel/WithHierarchicalLabel`, `NoConnectPinsConnectedByLine/ByLabel`, `issue24201`, `issue24201_label` | 0/0/1/1/3/1/1/0/1 |
| `test_erc_label_not_connected.cpp` | `erc_pin_not_connected_basic`, `issue7203`, `issue11926`, `issue10430`, `erc_directive_label_not_connected`, `issue23346` | 2/4/2/8/1/1 (`issue24449` excluded, see gap 3) |
| `test_erc_hierarchical_schematics.cpp` | `issue10926_1`, `issue12814` | 3/0 (`ERC_dynamic_power_symbol_test` excluded, see gap 2) |
| `test_erc_stacking_pins.cpp` | `issue6588` | 3 |
| `test_erc_multiple_pin_to_pin.cpp` | `erc_multiple_pin_to_pin` | 2 |
| `test_erc_label_names.cpp` | `issue16897`, `same_local_global_label`, `same_local_global_power` | 3 similar / 1 / (2 power, 0 label) |
| `test_erc_global_labels.cpp` | `issue13212`, `erc_label_test` | 3 / 7 |
| `test_erc_ground_pins.cpp` | `ground_pin_test_{error,ok,mixed,no_ground_net}` | 1/0/1/0 |
| `test_erc_shared_pin_multiunit.cpp` | `issue1768/issue1768` | > 0 different-unit-net |
| `test_erc_bus_member_label_local_pins.cpp` | `issue19646/issue19646` | 5 label-not-connected |
| `test_erc_power_pin_marker_location.cpp` | `issue24328/issue24328` | ≥1 power-pin-not-driven, each marker on a power-input pin |

Not ported: `test_erc_net_chain_pin_to_pin.cpp` (net chains, gap 1),
`test_erc_lib_symbol_mismatch.cpp` (lib tables), `test_erc_rule_area.cpp`
(rule areas), `test_erc_marker_deduplication.cpp` (GUI marker provider; the
underlying `pin_not_connected`/`isolated_pin_label` checks are validated by the
oracle on `netlists/multinetclasses`). The netlist-dedup logic-only cases of
`test_erc_shared_pin_multiunit.cpp` (`Issue1768_NetlistPreferUserNet*`) belong
to the netlist crate.

### Oracle (`tests/oracle.rs`, 1 test, green — 26 fixtures compared)

For 26 schematics 9.0.2 can load, the violation multiset
`(settings_key, sheet_path, x, y)` is compared against
`kicad-cli sch erc --format json --severity-all`. Deferred checks and
master-added checks 9.0.2 lacks are filtered from both sides; positionally
unstable checks (`unconnected_wire_endpoint`, `multiple_net_names`,
`endpoint_off_grid`, `different_unit_net`) are compared by per-sheet count;
shared-screen attribution checks (`label_dangling`, `single_global_label`) are
compared ignoring the sheet path. Zero non-whitelisted differences.

9.0.2-vs-master normalizations / whitelist (each justified in the test):

- `global_label_dangling` (9.0.2) → `label_dangling` (master `ercCheckLabels`).
- `isolated_pin_label` (master `LABEL_SINGLE_PIN`) ↔ `label_dangling` (9.0.2 had
  no separate single-pin code).
- Master-only checks 9.0.2 lacks, filtered both sides: `four_way_junction`,
  `ground_pin_not_ground`, `stacked_pin_name`, `same_local_global_power`,
  `duplicate_pins`, `single_global_label`, the root-hierarchical-label
  `pin_not_connected`. Each is independently validated by a ported qa test.
- `issue16897` `same_local_global_label`: master flags a global power pin whose
  value equals a same-net local label; 9.0.2 does not (whitelisted).
- `issue19646` `label_dangling`: master's bus-member-local-pins rule (qa = 5);
  9.0.2 = 0 (whitelisted).

Corpus (26 compared): the no-connect family, `erc_pin_not_connected_basic`,
`issue7203/11926/10430`, `erc_directive_label_not_connected`,
`erc_multiple_pin_to_pin`, `erc_wire_endpoints`, `unconnected_bus_entry_qa`,
`issue6588`, `issue9367`, `issue16897`, `issue17870`, `issue18346`,
`NoConnectOnLineWithHierarchicalLabel`, and the hierarchical designs
`issue10926_1`, `issue12814`, `issue13212`, `issue19646`, `issue1768`,
`issue22854/test`. (Newer-format fixtures 9.0.2 cannot load —
`erc_label_test`, `same_local_global_*`, `ground_pin_test_*` — are skipped by
the oracle and covered by the qa tests instead.)
