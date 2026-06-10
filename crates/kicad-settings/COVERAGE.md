# kicad-settings coverage

C++ source of truth: `/root/workspace/kicad` (master). Status legend:
**ported** / **partial** (what's missing) / **omitted** (why).

| C++ source / class | Rust module | Status | Notes |
|---|---|---|---|
| `common/settings/json_settings.cpp`, `include/settings/json_settings.h` — `JSON_SETTINGS` | `json_settings.rs` | partial | Ported: dotted-path → JSON-pointer model (`PointerFromString`), `Get`/`Set`/`GetJson`/`Contains`/`At`, `Load`, `Store` (incl. `m_modified |= !MatchesFile`), `ResetToDefaults`, schema versioning, `registerMigration`/`Migrate`, future-format detection, `LoadFromFile`/`SaveToFile` semantics as string + file APIs (defaults loaded first, `m_original` kept, clear-unknown-keys paths emptied before the recursive `update(..., merge_objects=true)` merge so unknown JSON round-trips), `FormatAsString`, comment-tolerant parsing (nlohmann `ignore_comments`). Missing: wxConfig legacy migration (`MigrateFromLegacy`, `fromLegacy*`), file-permission / directory-creation / atomic-write handling, `GetFileHistories`, `SETTINGS_MANAGER` integration, `SetIfPresent` helpers (trivial, unused here). |
| `include/settings/json_settings_internals.h` — `JSON_SETTINGS_INTERNALS` | `json_settings.rs` (`JsonSettingsInternals`) | ported | Pointer create/lookup mirrors nlohmann `operator[](json_pointer)` incl. array index/`-`/fill-with-null semantics. |
| `include/settings/parameters.h`, `common/settings/parameters.cpp` | `parameters.rs` | partial | Ported: `PARAM<T>` (min/max, read-only), `PARAM_PATH`, `PARAM_ENUM`, `PARAM_LAMBDA`, `PARAM_SCALED`, `PARAM_LIST` (incl. abort-on-element-type-error load vs. skip-on-error `MatchesFile`), `PARAM_PATH_LIST`, `PARAM_SET`, `PARAM_MAP` (clear-unknown-keys by default, partial-fill on mid-load type error), `PARAM_WXSTRING_MAP` (array behavior). The C++ raw member pointer is expressed as a shared `Setting<T>` (`Rc<RefCell<T>>`) cell. Omitted: nothing in the param family. |
| `common/settings/nested_settings.cpp` — `NESTED_SETTINGS` | `nested_settings.rs` | ported | Load-from-parent (clear + top-level `update`, version check, migration, `Load()` even on failure), save-to-parent (`Store`, diff check, top-level merge into parent doc). Ownership inverted: parents don't keep nested-settings pointer lists; concrete types orchestrate (see `ProjectFile`). |
| `common/settings/common_settings.cpp` — `COMMON_SETTINGS` | `common_settings.rs` | partial | Representative subset: appearance, auto_backup, input (incl. mouse-drag enums and WXK modifier defaults), graphics, system, session, do_not_show_again, `environment.vars` (as plain map; external-env override bookkeeping not ported). Full 0→6 migration chain registered; 0→1, 1→2, 3→4, 5→6 fully ported; 2→3 (3Dresolver.cfg import) and 4→5 (wx `ToDIP` display scaling) are environment-dependent and ported as the no-change path C++ takes when the cfg file / scale factor is absent (4→5 still erases the `dip` marker). Omitted groups: git repositories, API/python, spacemouse, package manager, dialog control geometry — same parameter patterns as ported ones. |
| `common/project/project_file.cpp` — `PROJECT_FILE` | `project_file.rs` | partial | Ported: `sheets`/`boards` (`FILE_INFO_PAIR`), `schematic.top_level_sheets` (`TOP_LEVEL_SHEET_INFO`), `text_variables` (array behavior), `libraries.pinned_*`, `pcbnew.find_by_properties.recent_queries`, `cvpcb.equivalence_files`, `pcbnew.page_layout_descr_file` + last_paths, `schematic.legacy_lib_dir`/`legacy_lib_list`/`bus_aliases`, `board.ipc2581.*`, nested `net_settings`, `m_wasMigrated` force-save semantics, migrations 1→2 and 2→3 (layer presets). Omitted: typed `PARAM_LAYER_PRESET`/`PARAM_VIEWPORT`/`PARAM_VIEWPORT3D`/`PARAM_LAYER_PAIRS` (subtrees preserved as raw JSON and still migrated; C++ would re-normalize them on save), `MigrateFromLegacy` (wxConfig), `PROJECT`-dependent top-level-sheet fixups in `LoadFromFile`, `SaveAs` path rewriting, `COMPONENT_CLASS_SETTINGS`/`TUNING_PROFILES` nested objects (their subtrees round-trip as unknown JSON). |
| `common/project/net_settings.cpp` — `NET_SETTINGS` | `net_settings.rs` | partial | Ported: netclasses (`classes`, default + named, `readNetClass`/`saveNetclass` key set), `net_colors`, `net_chain_classes`, `netclass_assignments`, `netclass_patterns`, full 0→5 migration chain (incl. overbar conversion). Omitted: `ERC`/aliases helpers, runtime netclass resolution, bus-member pattern expansion (`ForEachBusMember`); patterns are kept verbatim. |
| `common/project/board_project_settings.cpp` — `PARAM_LAYER_PRESET::MigrateToV9Layers`, `MigrateToNamedRenderLayers` | `board_project_settings.rs` | ported | Pure-JSON migrations only; the param classes themselves are omitted (see PROJECT_FILE row). |
| `common/layer_id.cpp` — `BoardLayerFromLegacyId` | `layer_ids.rs` | ported | Plus the GAL render-layer offset → visibility-layer-name table from `common/settings/layer_settings_utils.cpp` (`VisibilityLayerFromRenderLayer` ∘ `VisibilityLayerToString`). |
| `common/gal/color4d.cpp` — `COLOR4D` string forms | `color4d.rs` | partial | Ported: `SetFromWxString` (wxColour `rgb()`/`rgba()`/hex), `SetFromHexString`, `ToCSSString`, `ToHexString`, `ToColour` rounding, JSON to/from. Omitted: color math (Invert/Brighten/HSV/HSL — GAL), named-color database, `m_text` CSS-custom-color passthrough. |
| `common/string_utils.cpp` — `ConvertToNewOverbarNotation` | `string_utils.rs` | ported | Incl. the bail-out on already-converted `~{` input. |
| `qa/tests/common/test_color4d.cpp` | `color4d.rs` tests | partial | Ported `BasicOps`, `ToWx`, `FromWx`; the remaining cases test unported GAL color math. |

## Semantic deviations (all marked `NOTE(kicad parity)` in code)

1. **Parse errors**: a malformed JSON file returns `Err(SettingsError::Parse)` instead of
   attempting wxConfig legacy migration (not ported). A missing `meta.version` returns
   `Ok(LoadResult { success: false, .. })` and still loads, exactly like C++.
2. **String params with wrong-typed values**: C++ `Get<wxString>` throws (caught in
   `Load`, leaving the already-loaded default); we return `None` and reset to default —
   observably identical except when `m_resetParamsIfMissing` is false.
3. **`FILE_INFO_PAIR` malformed entries** produce a nil-UUID pair instead of a
   randomly generated `KIID`.
4. **NET_SETTINGS distance fields** are kept in file units (f64 mm; integer mils for
   wire/bus widths via the same int round-trip) instead of converting to integer
   internal units and back. File output is identical for values representable at
   1 IU resolution.
5. **COMMON_SETTINGS migrations 2→3 / 4→5** take the "config absent / scale 1.0" path
   (see table); **PROJECT_FILE `LoadFromFile`** skips the `PROJECT`-object-dependent
   top-level-sheets fixups.
6. **`MigrateToV9Layers`** skips a non-numeric `activeLayer` instead of letting the
   exception escape the migration.
7. **Output formatting**: keys are serialized alphabetically with 2-space indent like
   nlohmann, but minor whitespace details may differ; verification compares parsed
   documents, not bytes.
8. **`wxString::ToLong` UB** in COMMON_SETTINGS 3→4 (uninitialized output on parse
   failure) is replaced by 0.

## Verification

- 51 unit tests (`cargo test -p kicad-settings`): 30 lib + 12 param-framework + 6
  corpus/spot-check + 3 nested/migration integration cases inside the lib tests.
- Corpus: 289 `.kicad_pro` files under `qa/data` + `demos` all load; 287 have a
  readable schema version (2 corpus files genuinely lack `meta.version`); 156 are
  migrated (v1/v2 → v3). Each file passes save → reload → save idempotence and
  unknown-key preservation (every original key survives except under
  clear-unknown-keys paths, i.e. `text_variables`). 0 `.kicad_prl` files exist in the
  corpus; the harness loads any future additions as generic documents.
- Spot checks with hard-coded expected values: `kit-dev-coldfire-xilinx_5213.kicad_pro`
  (sheets, netclasses), `issue5854.kicad_pro` (v1→v3 layer-preset migration, expected
  v9 ids and render-layer names computed by hand), `fill_bad.kicad_pro`
  (text variables), `issue18142.kicad_pro` (pinned libraries).
- `cargo clippy -p kicad-settings --all-targets -- -D warnings` passes.
