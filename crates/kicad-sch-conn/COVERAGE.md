# kicad-sch-conn coverage

C++ source of truth: `/root/workspace/kicad` (KiCad master). Oracle for
verification: `kicad-cli` **9.0.2** (`sch export netlist --format kicadsexpr`).

## C++ → Rust map

| C++ source | Status | Rust module |
| --- | --- | --- |
| `eeschema/sch_connection.cpp` `SCH_CONNECTION` | **Ported** (arena-based; see below) | `sch_connection.rs` + conn ops in `connection_graph.rs` |
| `eeschema/connection_graph.cpp` `CONNECTION_SUBGRAPH` | **Ported** (ResolveDrivers, GetDriverPriority, compareDrivers, Absorb, AddItem, UpdateItemConnections, GetNetName, GetAllBusLabels, driver-name cache) | `connection_graph.rs` |
| `eeschema/connection_graph.cpp` `CONNECTION_GRAPH` full rebuild | **Ported**: updateItemConnectivity (incl. symbol/pin/generic updates, jumper pin groups, label-overlap rule, junction-midpoint rule, bus-entry linking), buildItemSubGraphs, resolveAllDrivers, collectAllDriverValues, generateGlobalPowerPinSubGraphs, generateBusAliasMembers, processSubGraphs (weak-driver `_n` rename, sheet-pin promotion, bus neighbors/parents, absorption), global-label transitive-closure pre-pass, propagateToNeighbors (hier descent/ascent, bus neighbor propagation, stale-member second pass), multi-bus-parent merge, unconnected-pin renaming, sheet-pin bus promotion, final `NET_MAP` | `connection_graph.rs` |
| `eeschema/connection_graph.cpp` incremental recalculation | **Deferred** — only `Recalculate(…, aUnconditional=true)`-equivalent full rebuild; `m_changed_items` paths, `ExtractAffectedItems`, `Merge`, `RemoveItem`, `ExchangeItem` not ported | — |
| `eeschema/connection_graph.cpp` ERC checks (`ercCheck*`, `RunERC`) | **Deferred** to the ERC wave | — |
| `eeschema/connection_graph.cpp` net chains (`RebuildNetChains`, bridge graph, `SCH_NETCHAIN` overrides, `MakeNetChainKey`) | **Deliberately omitted** — master-only feature, does not affect net membership/names | — |
| `eeschema/connection_graph.cpp` netclass label assignment (`checkNetclassDrivers`, NET_SETTINGS writes) | **Deliberately omitted** — project-settings output only, no effect on the net map | — |
| `eeschema/sch_sheet_path.cpp` `SCH_SHEET_PATH` | **Ported**: Path/Cmp/page numbers/PathHumanReadable (short-root flavour)/ComparePageNum | `sch_sheet_path.rs` |
| `eeschema/sch_sheet_path.cpp` `SCH_SHEET_LIST` | **Ported**: BuildSheetList (X/Y/uuid child ordering), SortByPageNumbers, GetSheetPathByKIIDPath, UpdateSymbolInstanceData, UpdateSheetInstanceData, CheckForMissingSymbolInstances | `sch_sheet_path.rs`, `schematic.rs` |
| `eeschema/sch_sheet_path.cpp` `AnnotatePowerSymbols` | **Deliberately omitted** — in master it mutates only a local `SCH_REFERENCE_LIST` (no `Annotate()` call), so it has no observable effect on the schematic |
| `eeschema/sch_sheet_path.cpp` reference lists (`GetSymbols`, `GetMultiUnitSymbols`, `SCH_REFERENCE*`) | **Deliberately omitted** — annotation machinery, not needed by connectivity | — |
| `eeschema/schematic.cpp` | **Partially ported**: hierarchy container, `BuildSheetListSortedByPageNumbers`, bus alias collection (`AddBusAlias` dedupe). Project/ERC/variant/text-var/embedded-files machinery stubbed | `schematic.rs` |
| `eeschema/eeschema_helpers.cpp` `LoadSchematic` fixups | **Ported**: legacy symbol-instance table (<20221002), sheet-instance table + modern empty-path root page rule, `FixLegacyPowerSymbolMismatches` (<20230221), `CheckForMissingSymbolInstances`. `PruneOrphaned{Symbol,Sheet}Instances` omitted (removes only never-looked-up stale paths) | `schematic.rs` |
| `eeschema/sch_io/kicad_sexpr` `loadHierarchy` | **Ported**: recursive sheet-file loading relative to the parent file, screen sharing by normalized path, ref counting. **VFS-injectable** (Phase 5): `Schematic::load_with(root, &mut dyn SheetReader)` routes every sub-sheet `read`/`is_file` through an injected reader; the native `Schematic::load` is now a thin wrapper using `StdFsReader` (`std::fs`), behavior byte-identical (all existing tests green). The wasm bindings inject a `kicad-vfs`-backed reader so hierarchies load without `std::fs`. | `schematic.rs` |
| `eeschema/lib_symbol.cpp` `LIB_SYMBOL::Flatten` | **Ported** (field merge down the `extends` chain, root power options; embedded files / excluded flags not copied — not used by connectivity) | `schematic.rs` |
| `eeschema/sch_symbol.cpp` `UpdatePins` | **Ported** (number matching, body-style filter, alt validation, appended/dropped pins) | `schematic.rs` (`EffectivePin`) |
| `eeschema/sch_symbol.cpp` `GetRef` / `GetUnitSelection` / `IsAnnotated` / `SubReference` / `GetValue` | **Ported** (defaults for `SCHEMATIC_SETTINGS::m_SubpartIdSeparator`/`m_SubpartFirstId`; see deviations) | `schematic.rs` |
| `eeschema/sch_pin.cpp` `GetDefaultNetName` | **Ported** incl. `unconnected-(…)` naming, stacked-pin `GetEffectivePadNumber`, unit-token rules, unannotated-UUID names | `connection_graph.rs` |
| `eeschema/sch_pin.cpp` `IsGlobalPower` / `IsLocalPower` / `IsPower` / `ConnectionPropagatesTo` | **Ported** (incl. legacy invisible power-in pin rule) | `connection_graph.rs` |
| `eeschema/sch_item.cpp` connection storage (`m_connection_map`, `m_connected_items`, `InitializeConnection`) | **Ported** as per-item per-sheet maps in the item arena | `connection_graph.rs` (`ItemData`) |
| `eeschema/sch_label.cpp` `SCH_LABEL_BASE::UpdateDanglingState` (connection side effects only) | **Ported**: exact-position pass + bus-then-wire segment-midpoint connection | `connection_graph.rs::test_dangling_ends` |
| `eeschema/sch_line.cpp`, `sch_bus_entry.cpp` `ConnectionPropagatesTo` | **Ported** | `connection_graph.rs` |
| `eeschema/sch_screen.cpp` `GetBus` / `GetBusesAndWires` / `GetSheets` ordering / `FixLegacyPowerSymbolMismatches` | **Ported** | `connection_graph.rs`, `sch_sheet_path.rs`, `schematic.rs` |
| `common/project/net_settings.cpp` `ParseBusVector` / `ParseBusGroup` | **Ported** exactly (quoted members, escaped spaces, formatting-markup quirks, suffix rules) | `net_settings.rs` |
| `common/string_utils.cpp` `EscapeString(CTX_NETNAME)`, `ExpandStackedPinNotation`, `ParseAlphaNumericPin`, `StrNumCmp` | **Ported** | `string_utils.rs` |
| `eeschema/netlist_exporters/netlist_exporter_xml.cpp` `makeListOfNets` (GNL_OPT_KICAD) | **Ported** (net-membership view only: name + (ref, pin) nodes; `class`, `pintype`, `pinfunction` omitted) | `netlist.rs` |
| `SCH_CONNECTION::AppendInfoToMsgPanel`, `PrintBusForUI` | **Deliberately omitted** — UI only | — |

## Semantic deviations (all marked `NOTE(kicad parity)` in code)

1. **Item iteration order**: the C++ iterates screen items in `EE_RTREE`
   (spatial) order; this port iterates in file order. This can permute
   subgraph codes and, in principle, which equally-ranked candidate is
   processed first (e.g. weak-driver `_1`/`_2` suffix assignment between
   same-named conflicting weak buses on the *same* sheet, `GetBus` when two
   bus lines overlap the same point). No oracle divergence was observed
   across the corpus.
2. **Text variables** (`${VAR}`) in label texts, sheet names and symbol
   values are not expanded (`GetShownText` is `UnescapeString` only).
   Cross-reference/page-number variables would need project plumbing.
3. **Label-overlap rule** counts only wire/bus lines toward the “≥ 2 lines
   under the label” check; the C++ counts graphic lines too, but graphic
   lines never form connections, so the resulting connectivity is the same.
4. **Jumper pin groups** resolve pin numbers against the current unit's
   pins; the C++ `SCH_SYMBOL::GetPin( number )` searches all units.
5. **`SCHEMATIC_SETTINGS::SubReference`** uses the defaults (separator 0,
   first id `'A'`); project-file overrides of `m_SubpartIdSeparator` /
   `m_SubpartFirstId` are not read.
6. **Rule areas** (`SCH_RULE_AREA`) are not consulted by
   `ResolveExcludedFromBoard` in the netlist view (netclass/exclusion
   directives attached via rule areas are an ERC/netclass concern).
7. **Recursion guard**: `BuildSheetList` additionally refuses any sheet
   whose target screen already appears in its own ancestry (the C++
   non-integrity path only blocks direct self-inclusion and would otherwise
   recurse infinitely).
8. **Multiple top-level sheets** (master-only) are not modeled; a hierarchy
   always has exactly one root, so `PathHumanReadable` never includes a
   top-level sheet name.

## Oracle verification (kicad-cli 9.0.2)

`tests/oracle.rs` compares the resolved nets (partition of `(ref, pin)`
nodes *and* net names) against `kicad-cli sch export netlist --format
kicadsexpr` for **48 corpus schematics**:

- demos (hierarchical): `complex_hierarchy`, `interf_u`, `sonde xilinx`,
  `video` (8 sheets, bus-heavy), `kit-dev-coldfire-xilinx_5213`,
  `vme-wren` (30+ sheets, repeated sub-sheets, modern format),
  `multichannel_mixer` (shared channel-strip screens), `One-Air-Max`
  (openair-max), `RoyalBlue54L-Feather`;
- `qa/data/eeschema/netlists/`: `bus_connection`, `bus_entries`,
  `bus_junctions`, `complex_hierarchy`, `complex_hierarchy_shared` (shared
  screens, unannotated), `component_classes`, `group_bus_matching`,
  `hierarchy_aliases` (bus aliases across hierarchy), `issue14494`,
  `issue14657`, `issue14818`, `issue16003`, `issue16439`, `issue16915`,
  `issue24330`, `legacy_power`, `multinetclasses`, `noconnects`,
  `prefix_bus_alias`, `test_global_promotion`, `test_global_promotion_2`,
  `test_hier_no_connect`, `test_hier_renaming`,
  `test_multiunit_reannotate` (+`_2`..`_5`, `_same_value`),
  `top_level_hier_pins`, `video`, `weak_vector_bus_disambiguation`;
- `qa/data/eeschema/`: `issue10926_1` (3-level hierarchy), `issue13212`
  (two sub-sheets), `NoConnectOnPin`, `NoConnectOnLine`,
  `NoConnectPinsConnectedByLine`, `NoConnectPinsConnectedByLabel`,
  `issue18606` (shorted bus members).

Pin-partition equality holds for **all 48** schematics with **no**
exceptions. Net-name whitelist (9.0.2 vs master):

| File | 9.0.2 name | Our (master) name | Justification |
| --- | --- | --- | --- |
| `issue18606` | `/A3` | `/A0` | Master sorts bus neighbors by name before propagation (determinism fix for issue 18606); master's own QA test asserts `/A0`. 9.0.2 picks an unordered-map-dependent member. |

### Version-gap behaviours (master vs. 9.0.2) — NOT oracle-checkable

**Junction at a wire midpoint connects the wire.** When a junction sits
strictly *interior* to a wire/bus segment (the trunk was never split at the
tee) and another wire ends at that same point, master connects them; **KiCad
9.0.2 does not, and leaves the branch open.**

- Master rule: `updateItemConnectivity` calls
  `screen->GetBusesAndWires( point, /*aIgnoreEndpoints=*/true )` for every
  `SCH_JUNCTION_T` and pushes the returned lines onto `connection_map[point]`.
  Ported at `connection_graph.rs` (`NOTE(kicad parity / version gap)`).
- Introduced upstream in `6b8479c967c8709ff34a5e7a8e7154e56e7dc275`
  ("Fix pin connectivity when junction is at wire midpoint", fixes
  [kicad#23143](https://gitlab.com/kicad/code/kicad/-/issues/23143)). Present
  at the pinned corpus revision `87de73b`; **absent from the 9.0 branch**, so
  `kicad-cli` 9.0.2 cannot be used as an oracle for it.
- **No corpus schematic exercises it.** A scan of all 350 `.kicad_sch` files
  under `qa/data/eeschema` + `demos` found zero junctions strictly interior to
  a wire or bus segment — the interactive `SCH_LINE_WIRE_BUS_TOOL` always
  splits the trunk, so GUI-authored files never contain the geometry. The 48
  oracle schematics therefore say nothing either way about this rule.
- Covered by behaviour-pin tests
  `tests/connectivity.rs::junction_at_wire_midpoint_*` (they assert current
  behaviour so it cannot drift silently; they are not derived from an oracle
  run).
- **Authoring hazard.** Programmatic authors *can* emit this geometry, and
  nothing warns: master reports one net, 9.0.x reports two, and neither raises
  an ERC violation (the junction also suppresses `unconnected_wire_endpoint`).
  A file that relies on this rule nets differently depending on which KiCad
  opens it. The mitigation belongs in the authoring/lint layer, not here —
  changing the graph would break master parity.

Several corpus files (`pic_programmer`, `tiny_tapeout`, `jumpers`,
`legacy_power4`, …) use file-format versions newer than 9.0.2 understands
and cannot be oracled; they are excluded rather than whitelisted.

## Ported C++ QA tests

- `qa/tests/eeschema/test_bus_parsing.cpp` → `net_settings.rs` unit tests.
- `qa/tests/eeschema/test_label_bus_connectivity.cpp` →
  `tests/connectivity.rs` (full-rebuild equivalents of both cases; the
  incremental half of `LabelNetToBusConnectivity` is covered by building
  both label states).
- `qa/tests/eeschema/test_nc_pin_connectivity.cpp` →
  `tests/connectivity.rs` (`StackedNCPins`, `NCPinStackedWithNormalPin`,
  `StackedNCPinsOnSameSymbol`; the `StackedNCPinsERC` case is ERC-wave).
- `qa/tests/eeschema/test_bus_net_name_determinism.cpp` (issue 18606) →
  `tests/connectivity.rs::shorted_bus_nets_have_deterministic_name`.

Determinism: `tests/oracle.rs::determinism_complex_hierarchy` builds the
graph twice and requires identical net maps.

## Known gaps

- Incremental recalculation (`m_changed_items`, dirty flags) — full rebuild
  only.
- ERC queries on the graph (`RunERC`, `GetBusesNeedingMigration`) — for the
  ERC wave; the subgraph internals they need (`drivers`, `no_connect`,
  `bus_entry`, `hier_*`, `multiple_drivers`) are populated and public.
- SPICE/simulation name munging beyond net naming.
- Net chains (`SCH_NETCHAIN`) and netclass label assignment.
- Text-variable expansion (see deviation 2).
