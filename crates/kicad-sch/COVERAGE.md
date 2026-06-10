# kicad-sch coverage

Port of the eeschema data model AND the s-expression parser backing the
`.kicad_sch` / `.kicad_sym` file formats (C++ master,
`SEXPR_SCHEMATIC_FILE_VERSION 20260512`).  Rendering, hit-testing,
connectivity, ERC, netlisting, editing and the save/format side are out of
scope by design.

## C++ → Rust map

| C++ source | Rust module | Status |
|---|---|---|
| `include/layer_ids.h` (`SCH_LAYER_ID`) | `layer_ids` | **Ported** (enum order preserved; numeric offset by `GAL_LAYER_ID_END` dropped — never serialized) |
| `libs/kimath/include/transform.h`, `src/transform.cpp` | `transform` | **Ported** (`TransformCoordinate` point/box, `InverseTransform`, `MapAngles` incl. the always-swap epsilon oddity — see deviations; `std::hash` specialization omitted, `derive(Hash)` instead) |
| `eeschema/sch_item.h/.cpp` (`SCH_ITEM`, `BODY_STYLE`, `AUTOPLACE_ALGO`) | `sch_item` | **Partial**: serialized state flattened into `SchItemCommon` (uuid, layer, unit, bodyStyle, private, fieldsAutoplaced, isLocked). Omitted: connectivity maps, rule-area cache, `DANGLING_END_ITEM`, swap/compare plumbing, ViewGetLayers (runtime) |
| `include/template_fieldnames.h`, `common/template_fieldnames.cpp` | `template_fieldnames` | **Partial**: `FIELD_T`, mandatory-field sets, canonical `GetDefaultFieldName`/`GetUserFieldName`. Omitted: translations, `TEMPLATE_FIELDNAME`/`TEMPLATES` (project settings concern) |
| `eeschema/sch_field.h/.cpp` | `sch_field` | **Partial**: ids, ordinals, name/canonical-name semantics, show-name, allow-autoplace, generated-field detection (`common/common.cpp:460`), netclass-name translation table, default layers, `SetText` trimming, `NextFieldOrdinal`/`FindField`. Omitted: `GetShownText` variable resolution, render cache, hypertext, search/replace |
| `common/pin_type.h`, `eeschema/pin_type.cpp` | `pin_type` | **Ported** (enums incl. `INHERIT`, canonical electrical names, pin-shape and orientation-angle token tables). UI name/bitmap tables omitted |
| `eeschema/sch_pin.h/.cpp` | `sch_pin` | **Partial**: lib-pin and symbol-pin ctor defaults, `ALT` map, `Option`-based inherit fields, resolved getters (orientation/shape/type/length/visible/name), `SetAlt` validation, name/number space replacement, default size constants. Omitted: stacked-pin notation helpers, net-name map, dangling, layout cache, `PinDrawOrient` |
| `eeschema/symbol.h` (`SYMBOL`) | `symbol` | **Ported** (flattened `SymbolCommon`; `SYMBOL_ORIENTATION_T` as int consts). `m_previewUnit`/`m_previewBodyStyle` omitted (UI) |
| `eeschema/lib_symbol.h/.cpp` | `lib_symbol` | **Partial**: ctor defaults incl. the five mandatory fields, options (normal/global/local power), unit count/locking, De Morgan + custom body styles, unit display names, drawings container (pins/shapes/texts/textboxes with unit+bodyStyle), keywords, fp filters, jumper pin groups, embedded files, `LetterSubReference`, `GetGraphicalPins`/`GetUnitDrawItems` filter semantics. Parent link stored as `parent_name` (what `(extends)` stores); resolution/`Flatten()`/`Compare()` deferred to the library container/parser layer |
| `eeschema/sch_symbol.h/.cpp` | `sch_symbol` | **Partial**: ctor defaults (mandatory fields + layers, prefix "U", unit 1, BASE), lib id + sch lib-symbol-name, optional cached `LibSymbol`, pins (uuid+number+alt), `SCH_SYMBOL_INSTANCE`, `SetOrientation`/`GetOrientation` matrix math (exact product order), `SCH_VARIANT` maps, `PassthroughMode`, `AddHierarchicalReference`/`UpdatePrefix`. Omitted: `UpdatePins`/field-update logic, references resolution, `m_Value`/`m_Footprint` instance leftovers |
| `eeschema/sch_sheet_path.h` (`SCH_SYMBOL_INSTANCE`, `SCH_SHEET_INSTANCE`) | `sch_symbol`, `sch_sheet` | **Partial**: serialized fields incl. the variant maps (`SCH_SYMBOL_VARIANT`/`SCH_SHEET_VARIANT`). Omitted: `SCH_SHEET_PATH`/`SCH_SHEET_LIST` navigation |
| `eeschema/sch_sheet.h/.cpp` | `sch_sheet` | **Partial**: ctor defaults (size 500×150 mils, AUTOPLACE_AUTO, mandatory Sheetname/Sheetfile fields), border/background, pins, exclude flags + DNP, instances. `SCH_SCREEN*` link omitted (resolved by filename at a higher level) |
| `eeschema/sch_sheet_pin.h/.cpp` | `sch_sheet_pin` | **Ported** (SHEET_SIDE + opposite + file angle mapping, ctor defaults; parent-orientation-dependent default side approximated as LEFT — noted in code) |
| `eeschema/sch_line.h/.cpp` | `sch_line` | **Partial**: layer normalization, start/end, stroke, default width constants. Omitted: dangling state, `m_lastResolved*` caches, merge/break editing ops |
| `eeschema/sch_shape.h/.cpp` | `sch_shape` | **Ported** (over `kicad-eda::EdaShape`; plus the schematic `formatFill` token table). Plot/hatch omitted |
| `eeschema/sch_junction.h/.cpp` | `sch_junction` | **Ported** (pos/diameter/color; `m_lastResolved*` caches omitted) |
| `eeschema/sch_no_connect.h/.cpp` | `sch_no_connect` | **Ported** |
| `eeschema/sch_bus_entry.h/.cpp` | `sch_bus_entry` | **Ported** (both subclasses as `BusEntryKind`; connected-item pointers and resolved caches omitted) |
| `eeschema/sch_bitmap.h/.cpp`, `include/reference_image.h`, `common/reference_image.cpp` | `sch_bitmap` | **Partial**: pos + scale + raw image bytes (what `(image …)` stores). Image decoding (`BITMAP_BASE`/wxImage, PPI, pixel-size) deferred |
| `eeschema/sch_rule_area.h/.cpp` | `sch_rule_area` | **Partial**: shape + the four exclusion flags. Directive/contained-item caches (connectivity) omitted |
| `eeschema/sch_group.h/.cpp`, `common/eda_group.h` | `sch_group` | **Ported** (name, members as UUIDs, design-block lib id) |
| `eeschema/sch_text.h/.cpp` | `sch_text` | **Ported** (EDA_TEXT + exclude_from_sim; hypertext extraction omitted) |
| `eeschema/sch_textbox.h/.cpp` | `sch_textbox` | **Ported** (margins incl. `GetLegacyTextMargin`) |
| `eeschema/sch_label.h/.cpp` | `sch_label` | **Partial**: `SPIN_STYLE` (rotate/mirror/CCWRotationsTo), `LABEL_FLAG_SHAPE` + token table, all four label classes with ctor defaults (incl. global-label intersheet-refs field), `getTextTypeToken`, autorotate flag, spin-style ⇄ text-angle/justification application (`SetSpinStyle`/`GetSpinStyle`, added for the parser). Omitted: connectivity, `GetShownText` |
| `eeschema/sch_table.h/.cpp`, `sch_tablecell.h/.cpp` | `sch_table` | **Ported** (border/separator strokes, col/row sizes, cells with spans) |
| `eeschema/bus_alias.h` | `bus_alias` | **Ported** (trimming semantics) |
| `eeschema/sch_file_versions.h` | `sch_file_versions` | **Ported** (current schematic + symbol-lib versions) |
| `eeschema/sch_screen.h` + `sch_io_kicad_sexpr.cpp::Format` | `sch_screen` | **Partial**: file-level model `SchematicFile` (version/generator/uuid/paper/title block/lib_symbols/bus aliases/items/net chains/instances/embedded files), `SymbolLibFile`, `SchItem` enum, `SchNetChain` serialized fields + name validity. Omitted: RTree, item queries, append/migration logic, `SCH_SCREENS` |
| `eeschema/sch_marker.h` | — | **Deliberately omitted** (runtime only; never saved — `sch_io_kicad_sexpr.cpp:488`) |
| `eeschema/schematic.h`, `connection_graph.h`, `sch_connection.h`, ERC/netlist/plotting | — | **Deliberately omitted** (out of scope for the file data model) |

### Parser (load side)

| C++ source | Rust module | Status |
|---|---|---|
| `eeschema/schematic.keywords` | `schematic_keywords` | **Ported** (full 197-keyword table; `tests/schematic_keywords_match_cpp.rs` diffs it against the C++ file) |
| `sch_io_kicad_sexpr_parser.cpp/.h` — lexer plumbing, `parseInternalUnits` (INT_MAX·0.7071 clamp), `parseKIID` (duplicate-UUID regeneration), EDA_TEXT parse incl. minimum-size clamp, overbar conversion gate (<20210606), `FUTURE_FORMAT` version check | `sch_io_kicad_sexpr_parser::mod` | **Ported** |
| `sch_io_kicad_sexpr_parser.cpp` — `ParseLib`/`ParseSymbol`/`ParseSymbolDrawItems` (lib symbols: unit-name `_N_M` convention, `extends`, legacy arc fixups ≤20230121, hidden-text→field conversion, per-symbol error recovery for issue #22241) | `sch_io_kicad_sexpr_parser::lib_symbol` | **Ported** |
| `sch_io_kicad_sexpr_parser.cpp` — schematic item parsers (`parseSchField` incl. mandatory-field resolution + Netclass i18n #24403, labels incl. spin styles, sheets/pins, 6.0 dashed-default fixup, textboxes/tables/images) | `sch_io_kicad_sexpr_parser::schematic_items` | **Ported** |
| `sch_io_kicad_sexpr_parser.cpp` — `parseSchematic` / `ParseSchematic` (all version gates, symbol orientation matrices, instance migration <20200828, variants, groups + `resolveGroups`, `UpdateLocalLibSymbolLinks`, `FixupEmbeddedData`, degenerate-polyline→`SCH_LINE` conversion) | `sch_io_kicad_sexpr_parser::schematic` | **Ported** |
| `common/string_utils.cpp` — `ConvertToNewOverbarNotation`, `UnescapeString`, hyperlink validation | `sch_io_kicad_sexpr_parser::string_utils` | **Partial** (only the functions the load path needs) |
| `common/stroke_params.cpp` (`STROKE_PARAMS_PARSER`) | `stroke_params_parser` | **Ported** (parse side) |
| `common/embedded_files.cpp` (parse side of `(embedded_files …)`) | `embedded_files_parser` | **Ported** (data kept as stored; decompression not ported) |
| `sch_io_kicad_sexpr_lib_cache.cpp` — `Load()` single-file branch, `updateParentSymbolLinks`, parse-error flag | `sch_io_kicad_sexpr_lib_cache` | **Partial** (load side only; directory libraries, mod-time tracking and the save side omitted) |
| `sch_io_kicad_sexpr.cpp` — `Format`/`Save*` (writer) | — | **Deliberately omitted** (read-only crate) |

### Model extensions added for the parser

- `SchVariant` + per-instance variant maps on `SCH_SYMBOL_INSTANCE` /
  `SCH_SHEET_INSTANCE` (file version 20250922+) — supersedes the old
  "variants not modeled" deviation.
- `PassthroughMode` on `SchSymbol`.
- `SchSymbol::add_hierarchical_reference` / `update_prefix`.
- `SchLabelBase::set_spin_style` / `get_spin_style` (spin-style ⇄
  text-angle/justification application, needed by pre-20210615 files).
- `SchSheetPin::set_side`.
- `SchSheet::set_fields` mirroring the lazy `GetField` quirk that creates a
  missing mandatory `Sheetfile` field (makes the C++ "Missing sheet file
  property" error unreachable — see the `NOTE(kicad parity)` in
  `sch_sheet.rs`).

## Tests

- Ported from `qa/tests/eeschema/test_sch_pin.cpp`: DefaultProperties (data
  subset), alternate-pin type/shape resolution (issue #22286), `SetAlt`
  validation.
- Ported from `qa/tests/eeschema/test_lib_part.cpp`: DefaultProperties,
  DefaultDrawings, DefaultFields, SubReference (first 10 cases),
  GetUnitItems.  `Compare()` cases not ported (compare plumbing omitted).
- Default-value tests citing C++ ctor lines for every item type.
- Token-table round-trip tests: pin electrical types, pin shapes, pin
  orientation angles, label/sheet-pin shapes, text-type tokens, fill modes.
- TRANSFORM orientation matrix/composition/round-trip tests plus proptests
  (`tests/prop_transform.rs`): group closure + `GetOrientation` totality,
  inverse correctness.
- `tests/corpus.rs`: every `.kicad_sch` (396) and `.kicad_sym` (44) under
  `qa/data` + `demos`, and the system symbol libraries under
  `/usr/share/kicad/symbols` (224 libs, 22078 symbols), parse with no errors
  or recovered-from warnings.
- `tests/parser_regressions.rs`: degenerate two-point polyline →
  zero-length `SCH_LINE` (the `AddPoint(…, true)` duplication parity bug
  found via a2.kicad_sch / issue24328.kicad_sch / som_io.kicad_sch);
  too-few-points rejection; >2-point polylines staying `SCH_SHAPE`; ports of
  `qa/tests/eeschema/test_issue24403_directive_label_i18n.cpp` (load half)
  and `qa/tests/eeschema/test_symbol_library_parse_error.cpp` (issue
  #22241 recovery; save-blocking half not portable — no writer).
- `tests/spot_checks.rs`: 10 corpus schematics across versions
  20200512–20260512 and 3 symbol libraries checked against ground truth
  hand-derived from the raw s-expression text (token counting + reading the
  cited lines): symbol/wire/bus/junction/no-connect/label/sheet/text counts,
  lib_id + reference + position of specific symbols, label and global-label
  texts/positions, sheet names/file names, paper sizes, library symbol
  name lists, pin number/name/type/shape/position/orientation/length.
- Ported from `qa/tests/eeschema/test_bus_alias_whitespace.cpp`: trimming
  semantics (in `bus_alias` unit tests).

## Semantic deviations

1. **Class hierarchy flattened**: `EDA_ITEM`→`SCH_ITEM` state lives in
   `SchItemCommon` embedded by value (same convention as `kicad-pcb`);
   `SYMBOL` state in `SymbolCommon`.  Parent pointers are replaced by a
   `FieldParentKind` discriminant on fields and by passing the library pin
   into `SchPin::resolved_*`.
2. **`TRANSFORM::MapAngles`** ports the C++ epsilon-test oddity verbatim:
   the residual-error condition is true for every input, so the angles are
   always swapped (`transform.cpp:107`); documented in the test.
3. **`LIB_SYMBOL` derivation** is stored as `parent_name` (the `(extends)`
   token) instead of a `weak_ptr`; accessors return local data only —
   derived-symbol fallthrough (description/keywords/fp-filters/unit count)
   must be resolved by the owning library, as must `Flatten()`.
4. **`SCH_PIN` constructor settings override**: the C++ lib-pin ctor pulls
   pin length / text sizes from `SYMBOL_EDITOR_SETTINGS` when running in the
   app; the data model keeps the hard defaults (100/50/50 mils).
5. **`SCH_FIELD::GetName`** skips the label-field display-name translation
   (`SCH_LABEL_BASE::GetDefaultFieldName` translated branch) — canonical
   names only.
6. **`IsGeneratedField`** approximates the wx `\w` regex class with
   `char::is_alphanumeric() || '_'` (Unicode word chars match in both).
7. **Groups**: per-item `EDA_ITEM::m_group` back-pointer is not stored;
   membership lives only in `SchGroup::members` (UUIDs), which is what the
   file stores.
8. **Variants** (`SCH_SYMBOL_VARIANT` / `SCH_SHEET_VARIANT`, file version
   20250922+) are modeled as `SchVariant` maps on the instance structs and
   parsed; variant *application* (switching the active variant) is not
   ported.
9. **`SCH_SHEET_PIN` default side** is `LEFT`; the C++ picks TOP for
   vertically-oriented parent sheets (parser always overwrites it).
10. `PartialEq` is not derived on shapes/symbols/files (the underlying
    `ShapePolySet` has no equality); the C++ `compare()`/`operator==`
    machinery is not ported.

### Parser deviations

11. **No append / clipboard modes**: `m_appending` is always false and the
    clipboard `ParseSymbol`/paste paths are not exposed; loading always
    builds a fresh `SchematicFile`.
12. **Ellipses**: `(ellipse …)` / `(ellipse_arc …)` geometry is parsed and
    validated but the C++ conversion to a polygonized shape
    (`ConvertToPoly`) is not ported; the raw parameters are kept on the
    shape.
13. **Bezier flattening** (`RebuildBezierToSegmentsPointsList`) is not
    ported — control points are stored, the flattened polyline cache is
    not built.
14. **Font resolution** (`ResolveFont`) and embedded-font loading are
    rendering concerns and are not ported.
15. **Images**: `(image …)` data is kept as raw bytes; the C++ wxImage
    decode + PPI rescale (`SetImage`) is not ported.
16. **Root sheet instance**: the C++ moves the root `(sheet_instances)`
    entry onto the root `SCH_SHEET`; the Rust model keeps all entries in
    `SchematicFile::sheet_instances` (there is no live sheet hierarchy to
    hang them on).
