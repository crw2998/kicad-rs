# kicad-sch coverage

Port of the eeschema data model, the s-expression parser AND the
s-expression writer backing the `.kicad_sch` / `.kicad_sym` file formats
(C++ master, `SEXPR_SCHEMATIC_FILE_VERSION 20260512`,
`SEXPR_SYMBOL_LIB_FILE_VERSION 20260508`).  Rendering, hit-testing,
connectivity, ERC, netlisting and editing are out of scope by design.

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
| `sch_io_kicad_sexpr_lib_cache.cpp` — `Load()` single-file branch, `updateParentSymbolLinks`, parse-error flag | `sch_io_kicad_sexpr_lib_cache` | **Partial** (load side; directory libraries and mod-time tracking omitted) |

### Writer (save side)

| C++ source | Rust module | Status |
|---|---|---|
| `sch_io_kicad_sexpr.cpp` — `Format( SCH_SHEET* )` + `saveSymbol`/`saveField`/`saveBitmap`/`saveSheet`/`saveJunction`/`saveNoConnect`/`saveBusEntry`/`saveShape`/`saveRuleArea`/`saveLine`/`saveText`/`saveTextBox`/`saveTable`/`saveGroup`/`saveInstances` + net-chain block | `sch_io_kicad_sexpr` (`format_schematic_to_string` / `save_schematic_to_string`) | **Ported** byte-for-byte incl. the `(type, uuid)` multiset item order, lib-cache map order, `FormatDouble2Str`/`FormatInternalUnits`/`FormatAngle` floats and the `KICAD_FORMAT::Prettify` NORMAL pass run by `PRETTIFIED_FILE_OUTPUTFORMATTER::Finish`.  Omitted: the selection/clipboard `Format( SCH_SELECTION* )` overload and its `aForClipboard`/`aRelativePath` branches, `GroupsSanityCheck` GUI prompt, file/rename plumbing, `EmbedFonts` (font outlines; `ClearEmbeddedFonts` *is* applied), library-management entry points (`SaveSymbol`-to-disk, `CreateLibrary`, `DeleteLibrary`, `cacheLib`, enumeration) |
| `sch_io_kicad_sexpr_lib_cache.cpp` — `Save()` (single-file branch), `SaveSymbol`, `saveDcmInfoAsFields`, `saveSymbolDrawItem`, `saveField`, `savePin`, `saveText`, `saveTextBox`, `formatLibraryHeader` + the `Save()` parse-error gate (issue #22241) | `sch_io_kicad_sexpr_lib_cache` (`save_symbol_lib_to_string` / `save_symbol` / `format_lib_symbol` / `save_loaded_symbol_lib`) | **Ported**, incl. inheritance-depth + name library order, `GetUnitDrawItems` grouping, the virtual `SCH_ITEM::operator<` multiset comparator (`SCH_PIN::compare` with `StrNumCmp`, `SCH_SHAPE::compare` over `EDA_SHAPE::Compare` with its EPSILON-2 tests, the `SCH_TEXT`/`SCH_TEXTBOX` `operator<` overrides bug-for-bug) and the `Quotes`-pop `_N_M` sub-symbol naming.  Omitted: directory-library save branch, file deletes/source-file tracking |
| `sch_io_kicad_sexpr_common.cpp` — `formatFill`, `formatArc`/`formatCircle`/`formatRect`/`formatBezier`/`formatPoly`/`formatEllipse`/`formatEllipseArc`, `formatIU` | `sch_io_kicad_sexpr_common` | **Ported** (token tables were already in `pin_type`/`sch_label`/`sch_sheet_pin`; ellipse geometry written with zero defaults — the model drops the payload, see parser deviation 12) |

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
  semantics (in `bus_alias` unit tests).  (The bus-alias *save* path no
  longer exists: master persists bus aliases in the project file.)

### Writer verification (keystone suite)

- `tests/save_corpus.rs` (corpus = every `.kicad_sch` (396) and
  `.kicad_sym` (44) under `qa/data` + `demos`, plus the 224 system symbol
  libraries under `/usr/share/kicad/symbols`; streamed one file at a time):
  1. **Model round-trip**: `parse(save(parse(F)))` deep-equals `parse(F)`
     for all 396 + 44 + 224 files (Debug-based field-localizing diff;
     load-only metadata excluded per `tests/save_util/mod.rs` — see the
     normalization list below).
  2. **Byte fixpoint**: `save(parse(save(parse(F))))` is byte-identical to
     `save(parse(F))`.  Strict for 369/396 schematics, 42/44 qa/demos
     libraries and 224/224 system libraries; the rest settle after one
     extra round (C++-inherited first-save reorders: instance-group
     sorting feeding back into the symbol unit/Reference, and the
     ordinal-0 hidden-text-converted library fields).
  3. `tests/save_byte_diff.rs` — **current-format byte diff**: for the 223
     `.kicad_sch` and 1 `.kicad_sym` at version ≥ 20250000,
     `save(parse(F))` is diffed against the original bytes and every
     difference classified; zero unexplained classes (table below).
  4. System symbol libraries (KiCad 9.0-era, version 20241209): checks
     1 + 2, all strict.
- `tests/qa_save_tests.rs`: ports of
  `test_symbol_library_parse_error.cpp` (`SaveAfterParseErrorIsPrevented`,
  `CacheTracksParseErrorState` — the save-blocking half that was
  unportable for the parser-only crate), the save halves of
  `test_issue24403_directive_label_i18n.cpp`
  (`CanonicalNetclassEmittedForTranslatedFieldName`,
  `TranslatedFieldNameRoundTripsAsCanonical`), and a data-model-level port
  of `test_save_load_schematic.cpp` `TestSaveLoadSimpleSchematic`.
  Not portable: `test_sch_ellipse_roundtrip.cpp` (the model drops the
  ellipse payload — parser deviation 12), the hierarchy-dependent
  `test_save_load_schematic.cpp` cases (live `SCHEMATIC`/sheet lists).

#### Check-3 difference classes (resave vs ≥ 20250000 originals)

All `.kicad_sch` counts; the single current-format `.kicad_sym` shows only
version/generator stamps, `new-format-token-added` and one reorder.  Every
class is a verified C++-master writer behavior; 2 files are byte-identical.

| class | count | meaning |
|---|---|---|
| `version-stamp` / `generator-version` / `generator-name` | 221 / 214 / 213 | resave is stamped `20260512` / `"10.99"`; old writers also wrote `(generator eeschema)` unquoted |
| `new-format-token-added` | 17243 | always-written tokens the file's writer predates: `show_name`, `do_not_autoplace` (20251028), `in_pos_files`, `duplicate_pin_numbers_are_jumpers` (20250324), `body_style`, `embedded_fonts`, rule-area `dnp`/`exclude_from_sim`/`in_bom`/`on_board` (20250610) |
| `tilde-empty-respelled` | 1156 | pre-20250318 `"~"` empty-string spelling → `""` |
| `items-reordered` | 747 | content-preserving reorders into the `(type, uuid)` / `operator<` save order (line multisets match exactly) |
| `ordinal-instance-normalized` | 532 | `(unit N)` / Reference property rewritten from a different instance than the C++ ordinal-path pick (no live hierarchy in a standalone file; all values live in `(instances …)`) |
| `hidden-text-converted-to-field` | 366 | invisible lib `(text …)` → hidden `"Field42"` property (incl. decidegree → degree angle) |
| `power-global-respelled` | 281 | pre-20250227 `(power)` → `(power global)` |
| `hide-effects-to-property` | 126 | field `hide` moved out of `(effects …)`; also covers hidden schematic text forced visible on load |
| `float-normalization` | 105 | equal-valued float respellings |
| `uuid-quoted` | 94 | `(uuid X)` → `(uuid "X")` (`FormatUuid` quotes) |
| `netclass-field-name-normalized` | 39 | `"Net Class"`/translations → canonical `"Netclass"` (issue #24403) |
| `terminal-less-net-chain-dropped` | 37 | chains without both terminals are skipped (`sch_io_kicad_sexpr.cpp:570`) |
| `duplicate-uuid-regenerated` | 28 | `parseKIID` dedup (deterministic `KIID::Increment` port; C++ randomizes) |
| `duplicate-mandatory-field-merged` | 25 | file-gated (openair-max/Battery-Holder): `"DESCRIPTION"` + `"Description"` both map onto the mandatory slot, last wins |
| `sim-enable-field-converted` | 25 | file-gated (issue21739/topology_mismatch): legacy `Sim.Enable` field → `exclude_from_sim` attribute |
| `bus-alias-dropped` | 23 | bus aliases persist in the project file since 20250925 |
| `body-styles-token-added` | 15 | `(body_styles demorgan)` written since 20250827 |
| `reprettified` | 7 | original not in current prettify layout (hand-written fixtures) |
| `missing-uuid-generated` | 4 | fixtures without a schematic-level uuid get a fresh one |
| `bare-bool-respelled` | 3 | `(fields_autoplaced)`/`(do_not_autoplace)` bare → `… yes` |
| `coordinate-rounded-to-iu` / `default-effects-omitted` / `default-passthrough-dropped` / `mandatory-field-text-trimmed` / `legacy-symbol-instances-dropped` | 2/2/2/2/1 | sub-100 nm coordinates and the image-scale `{:g}` precision round on load; all-defaults `(effects)` omitted; `(passthrough default)` omitted; mandatory field text trimmed; empty legacy `(symbol_instances)` table is load-only |

#### Round-trip normalization (load-only state, documented exclusions)

Fields excluded from the model-equality comparison, each because a resave
legitimately rewrites it (C++ identical unless noted):
`version`/`generator`/`generator_version` (restamped); `bus_aliases` and
`symbol_instances` (load-only); item order, lib-cache order, lib-drawing
order, instance grouping and group-member order (writer-canonical); field
uuids and all lib-symbol uuids (never serialized); field layer/unit/body
style/autoplace/lock (never serialized; only reachable via the
hidden-text conversion); mandatory field name case (canonical on save);
user-field ordinals (renumbered on reload) and the loader's
duplicate-name `name_1` resolution; `EDA_SHAPE` `ends_swapped` + the
`ArcMid` cache/center (re-derived from the written points); lib
`unit_count`/`unit_display_names` limited to units that still have draw
items; embedded files (fonts cleared when not flagged embedded, empty
entries skipped, name order); net-chain member sets (sorted/unique,
synthetic + empty names dropped) and terminal-less chains; image scale
(`{:g}` 6-digit precision); symbol `(unit)`/Reference re-derived from the
first stored instance.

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
    hang them on).  The writer symmetrically writes the whole list (the
    C++ writes the root instance only — identical bytes for files the C++
    itself wrote).
17. **`lib_symbols` cache key fix**: the parser now keys the schematic's
    lib-symbol cache by `LIB_ID::Format()` ("Library:Item"), matching
    `SCH_SCREEN::AddLibSymbol` (`sch_screen.cpp:1452`); it previously used
    the item name only, which collided across libraries and broke
    `UpdateLocalLibSymbolLinks` resolution.

### Writer deviations

18. **Ordinal instance selection** (`saveSymbol`): the C++ resolves the
    parent screen's *ordinal sheet path* through the live hierarchy and
    normalizes the `(unit)` token and Reference property to that
    instance.  A standalone file has no hierarchy; the writer uses the
    instance whose path is exactly `[file uuid]` (the C++ result when the
    file is the root of its own project), else the first stored instance
    (the C++ no-ordinal-path fallback).  With no instance data at all the
    C++ writes the `SCH_SYMBOL_INSTANCE` defaults (unit 1); the port keeps
    the symbol's own unit so instance-less legacy files stay lossless.
19. **Project names**: the C++ writes the *live* project name for
    current-project instance groups; the port writes the name stored in
    each instance (identical bytes unless the project was renamed).
20. **Orphan-instance pruning** (`GetSheetPathByKIIDPath`) needs the live
    sheet list and is not applied: all stored symbol/sheet instances are
    written.
21. **`EmbedFonts()`** (collecting font outlines into embedded files) is
    rendering-dependent and not ported; `ClearEmbeddedFonts()` (dropping
    font entries when `embedded_fonts` is `no`) is applied.  Files loaded
    with fonts already embedded round-trip unchanged.
22. **Library draw-item tie-break**: for *fully identical* shapes the C++
    multiset falls back to a uuid comparison, but library-shape uuids are
    never serialized (fresh random per load), making that order random per
    run in C++; the port drops the uuid tie-break and stable-sorts (one of
    the valid C++ outcomes, deterministic).  The broken
    `SCH_TEXT`/`SCH_TEXTBOX` `operator<` `excluded_from_sim` branch (true
    in both directions) is ported as-is.
23. **Ellipses**: `(ellipse …)`/`(ellipse_arc …)` are written with zeroed
    geometry — the model does not retain the payload (parser deviation
    12); no released file contains them.
24. **`SHAPE_T::SEGMENT` is written as a two-point `(polyline …)`**
    (`format_segment_as_poly`).  **Verified against the C++** at the pinned
    corpus commit `87de73b20bb971b71dcf7f67d54867249acbeb98`: SEGMENT falls
    into the `default:` arm of `SCH_IO_KICAD_SEXPR::saveShape`
    (`sch_io_kicad_sexpr.cpp:1484-1486`) and
    `SCH_IO_KICAD_SEXPR_LIB_CACHE::saveSymbolDrawItem`
    (`…_lib_cache.cpp:654-655`); both arms contain only
    `UNIMPLEMENTED_FOR( … )`, i.e. `wxFAIL_MSG` (`include/macros.h:96-97`),
    so no formatter is reached and nothing is written whatever the build's
    assertion level.  Upstream gets away with it because the parser never
    yields a SEGMENT: `(polyline …)` parses into `SHAPE_T::POLY` in symbols
    (`sch_io_kicad_sexpr_parser.cpp:1882`) and on sheets (`:4300`).  That
    holds for round-tripping files but not for programmatic authors, who can
    build a SEGMENT through the public API; dropping it is silent geometry
    loss, so the port emits the two-point polyline the parser would have
    produced for the same geometry.  A schematic-level two-point polyline is
    read back as a `SCH_LINE` (legacy-line conversion at
    `sch_io_kicad_sexpr_parser.cpp:3002-3027`), exactly as a two-point
    `SHAPE_T::POLY` already was.  `SHAPE_T::UNDEFINED` still writes nothing
    (there is no geometry to write) but now carries a `debug_assert!`, so a
    bad construction fails loudly in debug as the C++ assertion does.
25. **Selection/clipboard `Format( SCH_SELECTION* )`**, design-block
    sheets, `SCH_TABLE` `SKIP_STRUCT` promotion and the library-management
    I/O entry points (`CreateLibrary`/`DeleteLibrary`/directory caches)
    are editor concerns and not ported.
