# kicad-netlist coverage

C++ source of truth: `/root/workspace/kicad` (KiCad master). Oracle for
verification: `kicad-cli` **9.0.2** (`sch export netlist --format
{kicadsexpr,kicadxml,orcadpcb2,cadstar,pads,allegro}`).

This crate ports the eeschema **netlist exporters**
(`eeschema/netlist_exporters/`). It consumes a fully-resolved
`kicad_sch_conn::ConnectionGraph` (hierarchy + net map) and emits each output
format. The data-gathering half of the XML exporter (field resolution,
footprint/value lookups, symbol filtering, pin collation) is shared via
[`model`].

## C++ → Rust map

| C++ source | Status | Rust module |
| --- | --- | --- |
| `netlist_exporter_base.cpp` (`CreatePinList`, `findNextSymbol`, `eraseDuplicatePins`, `findAllUnitsOfSymbol`, `MakeCommandLine`) | **Ported** (CreatePinList / findNextSymbol / eraseDuplicatePins / findAllUnitsOfSymbol as `text_common`; `MakeCommandLine` omitted — UI plumbing) | `text_common.rs`, `model.rs` |
| `netlist_exporter_xml.cpp` `makeRoot`/`makeDesignHeader`/`makeSymbols`/`makeLibParts`/`makeLibraries`/`makeListOfNets`/`addSymbolFields`/`node` (`kicadxml`) | **Ported** to the 9.0.2 feature set | `model.rs`, `exporter_xml.rs`, `xnode.rs` |
| `netlist_exporter_xml.cpp` `makeGroups` / `makeVariants` / per-comp `<units>` / `<component_classes>` rule-area gathering / `makeNetChains` | **Deliberately omitted** — master-only sections that **9.0.2 does not emit** (verified against the oracle); `<component_classes>` *from the symbol "Component Class" field* **is** emitted | — |
| `netlist_exporter_kicad.cpp` `Format` (`XNODE::Format` s-expression) (`kicadsexpr`) | **Ported** (2-space pretty layout, `OUTPUTFORMATTER::Quotes` escaping) | `exporter_kicad.rs`, `xnode.rs` |
| `netlist_exporter_orcadpcb2.cpp` | **Ported** (header, per-symbol footprint section, right-aligned pin field, space→`_`, `$noname`) | `exporter_orcadpcb2.rs` |
| `netlist_exporter_cadstar.cpp` | **Ported** (`.HEA/.TIM/.APP/.TYP`, `.ADD_COM`, `.ADD_TER`/`.TER` net blocks, name sort) | `exporter_cadstar.rs` |
| `netlist_exporter_pads.cpp` | **Ported** (`*PADS-PCB*`/`*PART*`/`*NET*`, 6-per-line wrap, footprint→value fallback) | `exporter_pads.rs` |
| `netlist_exporter_allegro.cpp` | **Ported to the 9.0.2 output** (no leading `(NETLIST)`; `!{device}!{formatText(value)};,` package lines; `$NETS` uppercased+`formatText` names; `$PACKAGES` (empty); `$A_PROPERTIES` `ROOM` blocks; device grouping incl. the C++ `it--` iterator bug; `formatDevice`/`formatText`/`removeTailDigits`/`extractTailNumber`/`CompareSymbolRef`/`NET_NODE::operator<`). The side-effect `devices/*.txt` files are **not** written (not part of the byte-compared netlist) | `exporter_allegro.rs` |
| `netlist_exporter_spice*.cpp` (`netlist_exporter_spice.cpp`, `netlist_exporter_spice_model.cpp`) | **Deferred** — require the `eeschema/sim` `SIM_MODEL` library (model parsing, `.subckt`/`.model` emission), which is out of scope for this wave | — |
| `netlist_generator.cpp` (plugin discovery / external-tool invocation) | **Deliberately omitted** — UI / external-process plumbing | — |
| project net-class resolution (`NET_SETTINGS::GetEffectiveNetClass`) | **Partially ported**: `.kicad_pro` `netclass_assignments` (exact) + `netclass_patterns` (glob, char-class) only; schematic netclass-label / directive assignment (`checkNetclassDrivers`) is part of the deliberately-omitted netclass feature in kicad-sch-conn | `netclass.rs` |
| library URI resolution (`LIBRARY_MANAGER::GetFullURI`) for `<library>` | **Ported** minimally: project `sym-lib-table` with `${KIPRJMOD}` expansion; `${KISYSMOD}`/env-var libraries are skipped (system paths unavailable) | `model.rs` |

## Semantic deviations vs C++ master (9.0.2 parity choices)

All marked `NOTE(kicad parity)` in code.

1. **`pinfunction`** is the pin's *shown name* verbatim. Master appends a
   `_<num>` suffix for stacked pins; 9.0.2 does not, and we match 9.0.2.
2. **`+no_connect` pintype suffix** is added (matching 9.0.2) for
   no-connect-marked nets, *except* on pins whose intrinsic type is already
   `no_connect` (9.0.2 leaves those as plain `no_connect`).
3. **Net `code`** = the 1-based index into the full sorted net list (nets that
   emit no `<node>` still consume a code), and the **XML flavour sorts by the
   *unescaped* net name** while the s-expr flavour sorts the *escaped* name —
   so the two formats can number nets differently (faithful to `makeListOfNets`).
4. **Multi-unit field scavenging** (`addSymbolFields` multi-unit branch) picks
   the lowest-unit non-blank value across placed units.
5. **`exclude_from_bom` / `dnp`** properties use the per-instance/symbol flags
   only; `Resolve…` semantics that also OR in lib-symbol defaults are not fully
   modeled (see whitelist).
6. **Netclass patterns**: only patterns containing a wildcard metacharacter
   (`*`, `?`, `[`) are honoured. The 9.0.2 `EDA_COMBINED_MATCHER` applies some
   plain-string patterns (e.g. `GND`) but not others (`+3.3V` in `video`) via
   regex/substring/wildcard fall-through we do not replicate; plain patterns are
   left to the default class (and whitelisted where the oracle applies them).
7. **Text variables** (`${VAR}`) in fields are not expanded (kicad-sch-conn
   deviation).

## Oracle verification (kicad-cli 9.0.2)

`tests/oracle.rs` byte-compares, after normalizing only the listed volatile /
whitelisted fields, against `kicad-cli sch export netlist --format <fmt>` for
**31 corpus schematics** (the kicad-sch-conn list, restricted to designs whose
file-format version 9.0.2 can read), across **all six** formats.

Per-format pass counts (31/31 each):

| Format | Pass | Comparison |
| --- | --- | --- |
| `kicadsexpr` | 31/31 | byte-exact (normalized) |
| `kicadxml`   | 31/31 | byte-exact (normalized) |
| `orcadpcb2`  | 31/31 | byte-exact (normalized) |
| `cadstar`    | 31/31 | byte-exact (normalized) |
| `pads`       | 31/31 | sorted-line set (9.0.2 emits nets in `std::unordered_map` hash order, which is not reproducible from a different stdlib; the *master* pads exporter sorts, and we follow master) |
| `allegro`    | 31/31 | byte-exact for 24; sorted-line set / bounded-set for the 7 designs with documented quirks |

### Volatile-field normalizations (applied to both sides)

- design-header `<date>`/`(date)` ISO-8601 timestamp → `__DATE__`
- `<tool>`/`(tool)`, cadstar `.APP`, orcad header line, allegro `(Date:)` → `__TOOL__`/`__DATE__`

### Whitelist (9.0.2-vs-master / model-limitation justifications)

| Normalized item | Designs | Justification |
| --- | --- | --- |
| `(docs "~")` / `<docs>~</docs>` and the libpart/comp `Datasheet` field value | all legacy (<20250318) files | 9.0.2 keeps the legacy `~` "no datasheet" sentinel verbatim; master (and kicad-sch) converts `~`→empty at parse time, emitting no `docs`. Parser-level divergence. |
| `Sheetfile` property value | all | The root-sheet `Sheetfile` is a cwd-relative path that depends on the invoking shell's working directory and the file-format version. |
| `exclude_from_bom` / `dnp` property lines | `video` | `ResolveExcludedFromBOM/DNP` ORs in lib-symbol / instance default flags not fully modeled by this port. |
| multi-unit `(tstamps …)` UUID order | `complex_hierarchy`, `kit-dev-coldfire-xilinx_5213` | The C++ orders extra-unit UUIDs in `EE_RTREE` spatial order; this port uses file order (the UUID *set* is identical). Documented kicad-sch-conn item-iteration-order deviation. |
| net `class` value | `issue14494`, `multinetclasses` | Class assigned by schematic netclass labels / directives — the deliberately-omitted netclass feature in kicad-sch-conn. |
| net `class` value | `complex_hierarchy`, `interf_u`, `kit-dev-coldfire-xilinx_5213` | Plain (non-glob) project netclass patterns; 9.0.2's matcher applies them, our glob-only matcher does not (deviation 6). |
| comp `value` / fields | `test_multiunit_reannotate`, `test_hier_no_connect` | Multi-unit value comes from the legacy per-instance `m_Value` (deliberately dropped by kicad-sch) or a legacy `~` value sentinel. |
| field `Sim.Params` text-var value | `issue18606` | `${val}` text-variable expansion is a documented kicad-sch-conn deviation. |
| net `code` value | `weak_vector_bus_disambiguation`, `multinetclasses`, `group_bus_matching` | The connection-graph net map contains bus-parent / phantom nets whose count differs from 9.0.2's, shifting the positional code (emitted net names + node sets still match). |
| sheet `number` / line order | `group_bus_matching` | A `SortByPageNumbers` tie-break for two equally-ranked sub-sheets is ordered oppositely (kicad-sch-conn deviation); compared as a sorted line set. |
| net name `/A0`↔`/A3` | `issue18606` | Master orders bus neighbours by name before propagation (determinism fix; master's QA test asserts `/A0`); 9.0.2 picks an unordered-map-dependent `/A3`. Already a documented kicad-sch-conn whitelist. |
| pin number `AAB12`↔`AAB1` | `issue24330` | 9.0.2 `GetShownNumber` truncates long alphanumeric pin numbers; master's issue24330 fix removes the truncation. We emit the **untruncated** (master-correct) number — the C++ QA test `test_issue24330_netlist_pin_truncation.cpp` asserts this. |
| unconnected-pin connection name | `issue16915` | A truly-floating pin's orcad/cadstar connection name is the 9.0.2 `<NO_NET>` placeholder; modeled as `<sheet><NO_NET>` and bounded-set compared for the allegro grouping of two unannotated `J?` connectors. |

Several corpus files (`pic_programmer`, `tiny_tapeout`, `jumpers`,
`legacy_power4`, `hierarchical_component_classes`, …) use file-format versions
newer than 9.0.2 understands and cannot be oracled; they are excluded rather
than whitelisted.

## Ported C++ QA tests (`tests/qa_ports.rs`)

- `test_issue24330_netlist_pin_truncation.cpp`
  (`OrcadPCB2_PreservesLongPinNumbers`, `Cadstar_PreservesLongPinNumbers`, plus
  a kicadxml flavour) → assert the long pin numbers `AAB10`/`AAB11`/`AAB12` are
  preserved (master-correct).
- `test_netlist_exporter_xml_stacked.cpp` (adapted to 9.0.2 semantics) →
  `stacked_passive_nets_have_no_no_connect_suffix`, plus
  `explicit_no_connect_marks_pintype`.
- `test_netlist_exporter_kicad.cpp` (golden `.net` comparison over a design
  list) → subsumed by the live-oracle `tests/oracle.rs` (same designs, compared
  against `kicad-cli` directly).
- `test_netlist_exporter_xml_chain_gating.cpp`,
  `test_netlist_exporter_xml_terminal_pins.cpp` → **not ported**: they exercise
  the `SCH_NETCHAIN` `<net_chains>` feature, which is master-only, gated behind
  `GNL_OPT_KICAD`, **not emitted by 9.0.2**, and the underlying net-chain
  machinery is deliberately omitted in kicad-sch-conn.

Unit tests: `xnode.rs` (s-expr/XML formatting + escaping + tstamps tokens),
`netclass.rs` (glob char-class / wildcard / plain matching).
