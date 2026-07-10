# kicad-pcb coverage

Board (`.kicad_pcb`) **data model** ported from `pcbnew/` (KiCad master,
board file version 20260603). No file IO (parser/writer crates build on
this); no rendering, DRC, connectivity or editing logic anywhere — those
deferrals are not repeated per row below.

| C++ source | Rust module | Status | Notes |
|---|---|---|---|
| `include/layer_ids.h`, `common/layer_id.cpp` | `layer_ids` | **Ported** | Full KiCad-9 `PCB_LAYER_ID` numbering (32 Cu even IDs, 64 odd non-Cu incl. User_1..45), `MAX_CU_LAYERS`, predicates (`IsCopperLayer`, front/back/inner/user), `FlipLayer`, `LAYER_RANGE` copper order, `LAYER_T` show/parse. GAL/SCH layer ids omitted (UI). |
| `include/lset.h`, `common/lset.cpp`, `include/base_set.h` | `lset` | **Ported** | 128-bit set; canonical names (`Name`/`NameToLayer` incl. raw-int form), all standard masks (`AllCuMask`, `FrontMask`, ... — `AllLayersMask` is all 128 bits like `LSET().set()`), `CuStack`, `Seq`, `SeqStackupTop2Bottom`, `SeqStackupForPlotting`, `TechAndUserUIOrder`/`UIOrder`, `FlipStandardLayers`, `ExtractLayer`, `FmtHex`/`FmtBin`/`ParseHex`, clear-copper/user helpers. `qa/tests/pcbnew/test_lset.cpp` fully ported + proptests (hex round-trip, bin bit-count). Omitted: wxString/UI-only helpers, `IsBetween`, `LayerCount` (unused by IO so far). |
| `pcbnew/netinfo.h`, `netinfo_item.cpp`, `netinfo_list.cpp` | `netinfo` | **Ported (data)** | `NETINFO_ITEM` (code/name/short-name/is-current/auto-generated check), `NETINFO_LIST` with permanent unconnected net 0, `getFreeNetCode`, lookup by code/name, `UNCONNECTED`/`ORPHANED` constants, `OrphanedItem` as data. Deferred: BOARD back-pointers, ratsnest, display-name unescaping (needs text-var machinery). |
| `include/board_item.h`, `pcbnew/board_connected_item.h/.cpp` | `board_item` | **Ported (flattened)** | Class hierarchy flattened into `BoardItemCommon` (uuid/layer/knockout/locked/group-by-uuid) + `BoardConnectedItem` (net code, ratsnest-visible, teardrop params). `ZONE_LAYER_OVERRIDE` lives in `pcb_track`. |
| `pcbnew/teardrop/teardrop_parameters.h` | `teardrop_parameters` | **Ported** | `TEARDROP_PARAMETERS` (+ writer's `isDefaultTeardropParameters`), `TEARDROP_PARAMETERS_LIST`, `TARGET_TD` names. |
| `pcbnew/pcb_shape.h/.cpp` | `pcb_shape` | **Ported (data)** | Connected item + `EdaShape` + solder-mask state; ctor default line width 0.10 mm. |
| `pcbnew/pcb_text.h/.cpp` | `pcb_text` | **Ported (data)** | Board-text vs footprint-text ctor variants (keep-upright, F/B.SilkS). Knockout cache not ported. |
| `pcbnew/pcb_textbox.h/.cpp` | `pcb_textbox` | **Ported (data)** | Border + 4 margins, `GetLegacyTextMargin` for ctor defaults. |
| `pcbnew/pcb_table.h`, `pcb_tablecell.h` | `pcb_table` | **Ported (data)** | Strokes, col/row maps, cells with spans (cell rect placeholder `INT_MAX/2` as in ctor). Layout (`Normalize`) deferred. |
| `pcbnew/pcb_track.h/.cpp`, `pcb_track_types.h` | `pcb_track` | **Ported (data)** | `PCB_TRACK` (0.2 mm default width, solder-mask fields), `PCB_ARC` (mid), `PCB_VIA` (VIATYPE with pinned values, padstack-based layer span/diameter/drill incl. `UNDEFINED_DRILL_DIAMETER`, `m_isFree`, zone-layer overrides as data, tenting/covering/plugging/capping/filling mode enums — the actual overrides live in the padstack mask props). Deferred: geometry (`GetLength`, `HitTest`), `GetWidthConstraint`, sanitization. |
| `pcbnew/padstack.h/.cpp` | `padstack` | **Ported (data + layer resolution)** | All enums (`PAD_SHAPE` with pinned ints, drill shapes, post-machining, backdrill, attrib, prop, unconnected-layer, custom-zone modes, TYPE/MODE), `SHAPE_PROPS`/`COPPER_LAYER_PROPS` (custom shapes as `Vec<PcbShape>`)/`MASK_LAYER_PROPS`/`DRILL_PROPS`/`POST_MACHINING_PROPS` with exact ctor defaults; `CopperLayer` (mut creates buckets like `operator[]`), `EffectiveLayerFor`, `UniqueLayers`, `IsTented/Covered/Plugged/Capped/Filled`, thermal-spoke default-angle logic, `GetBackdrillMode`, orientation normalize. Deferred: protobuf serialize, `Compare`/`Similarity`, IPC-7351 `Name`, `FlipLayers` (needs board copper count). |
| `pcbnew/pad.h/.cpp` | `pad` | **Ported (data)** | Identity (number/pin function/pin type), pos, padstack, attribute/property, pad-to-die length+delay, sim electrical type, sub-ratsnest, zone overrides; standard layer masks (`PTHMask` etc.), `RECT_CHAMFER_POSITIONS`; ctor = 60 mil circle / 30 mil drill / PTH / RR ratio 0.25 / chamfer 0.2. Deferred: effective shape/polygon caches, `ShapePos`, DRC/netlist helpers. |
| `pcbnew/pcb_field.h`, `include/template_fieldnames.h` | `pcb_field` | **Ported (data)** | `FIELD_T`, mandatory-field set, ordinal semantics, canonical names. |
| `pcbnew/footprint.h/.cpp` | `footprint` | **Ported (data)** | LIB_ID (from kicad-eda), 4 mandatory fields with C++ layers/visibility, attributes bitfield + status flags, 3D models (`FP_3DMODEL` defaults), pads/graphics(enum)/zones/groups, jumper & net-tie pad groups, clearance overrides, stackup mode/layers, private layers, path/sheet name+file/filters, variants map, embedded files, `m_link`. Deferred: courtyard caches, component classes, `GetBoundingBox`, netlist update, `EXTRUDED_3D_BODY` (not serialized in board files yet — only data members exist; omitted), `m_initial_comments`, unit info / search terms (UI). |
| `pcbnew/zone.h/.cpp`, `zone_settings.h/.cpp`, `zones.h`, `teardrop_types.h` | `zone`, `zone_settings`, `zones` | **Ported (data)** | `ZONE_SETTINGS` with exact ctor defaults; `ZONE` defaults derived through `ExportSetting(false)` exactly as the C++ ctor (empty layer set, fill version 5, thermal 0.5/0.5 mm, keepout flag defaults...); fill settings incl. hatch smoothing/island removal/thieving; teardrop type; rule-area + placement fields; filled polygons per layer as `ShapePolySet`; border hatch style/pitch. Legacy `(fill_segments)` has no storage — the parser converts them like the C++ does. Deferred: filling/hatching computation, `HatchBorder` lines, hashes, insulated-island computation (storage kept). |
| `pcbnew/pcb_dimension.h/.cpp` | `pcb_dimension` | **Ported (data)** | All five dimension types with exact ctor defaults (incl. extension height = arrowLength·sin 27.5°, radial leader = 3·arrow, leader "Leader" override text); units/format/precision/suppress-zeros/arrow/extension fields. Deferred: `updateGeometry`/`updateText`/`GetValueText` formatting. |
| `pcbnew/pcb_group.h`, `common/eda_group.h` | `pcb_group` | **Ported (data)** | Name, members as UUIDs, design-block LIB_ID link. |
| `pcbnew/pcb_generator.h` | `pcb_generator` | **Ported (data)** | PCB_GROUP base + generator type/origin + property map; `wxAny` values modeled as `GeneratorPropValue` enum matching the writer's type dispatch (number/bool/point/chain/string). |
| `pcbnew/pcb_target.h/.cpp` | `pcb_target` | **Ported** | Shape/size/width/pos; ctor 5 mm / 0.2 mm on Edge.Cuts. |
| `pcbnew/pcb_reference_image.h`, `common/reference_image.cpp`, `include/bitmap_base.h` | `pcb_reference_image` | **Ported (data)** | Pos + transform-origin offset; `BITMAP_BASE` serialized subset (scale, ppi, mirror flags, raw image bytes). Deferred: wxImage decode/render, pixel-size derivation. |
| `include/board_design_settings.h`, `pcbnew/board_design_settings.cpp` | `board_design_settings` | **Partial (board-file relevant subset)** | `(setup ...)` fields (mask/paste, tenting/covering/plugging/capping/filling, aux/grid origin, zone_defaults, `m_HasStackup`); per-layer-class line/text defaults; track/via/diff-pair lists + custom selections; DRC minimums (the `rules.*` values); teardrop list; meander settings (`PNS::MEANDER_SETTINGS` data with ctor defaults) for tuning patterns; dimension defaults; default FP text items; copper/user layer counts + enabled-layers semantics (`SetEnabledLayers` forces mandatory layers). **Not duplicated:** the JSON_SETTINGS param table — project-file side lives in kicad-settings. **Deferred:** DRC severities/exclusions map, `m_DRCEngine`, `NET_SETTINGS`/netclasses (project), master pad (`m_Pad_Master`), `GetCurrentViaSize`-style selection helpers, PCB_PLOT_PARAMS (`(pcbplotparams)`) — to be ported with the writer (it is its own ~1k-line format class). |
| `pcbnew/board_stackup_manager/board_stackup.h/.cpp`, `stackup_predefined_prms.h` | `board_stackup` | **Ported (data + defaults synthesis)** | Items (copper/dielectric/mask/paste/silk) with sublayer `DIELECTRIC_PRMS` (material/thickness/epsilon/loss tangent/color/model), ctor defaults (0.035 mm copper, 0.01 mm mask, FR4 4.5/0.02), `BuildDefaultStackupList` (used when `(stackup)` absent) incl. dielectric thickness distribution and core/prepreg alternation, `BuildBoardThicknessFromStackup`, finish/edge fields. Deferred: `FormatBoardStackup` (writer), `SynchronizeWithBoard`, dialog helpers. |
| `pcbnew/board.h`, `board.cpp` | `board` | **Ported (aggregate data)** | File format version (`SEXPR_BOARD_FILE_VERSION` 20260603) + generator tag, page info (A4 ctor default ≠ PAGE_INFO A3 default), title block, layers table (`LAYER` rows with standard names from `LayerName()` and the C++ default types incl. `LT_AUX` for user layers), design settings, properties map, nets, item containers (footprints, tracks enum incl. boxed vias, zones, drawings enum, groups, generators), legacy-load flags, embedded files, chaining epsilon. Markers modeled as a placeholder (never serialized). Deferred: connectivity, listeners, high-light, item-by-id caches, the synthetic solder-mask-bridges zone, `PCB_BOARD_OUTLINE`, `PCB_POINT`s, component classes, variants (board-level `m_variantNames` etc. — to be added with the parser if the corpus needs them), text-var adapter. |

## Semantic deviations
- Pointer-based parent/group links are UUIDs or implied by containment.
- `PCB_VIA::GetDrillValue` returns `Option<i32>` instead of falling back to
  the netclass (netclasses are project data, not in this crate).
- `Padstack::copper_layer` (const path) falls back to the first entry
  instead of throwing when ALL_LAYERS is absent; unreachable through the
  provided constructors.
- `BOARD` uses `BTreeMap<PcbLayerId, BoardLayer>` and only stores the 96
  defined layers (the C++ map covers raw ints 0..127; the undefined even
  IDs 64..126 never carry data).

## Parser (`.kicad_pcb` / `.kicad_mod` reader)

| C++ source | Rust module | Status | Notes |
|---|---|---|---|
| `common/pcb.keywords` (→ `pcb_lexer.h`) | `pcb_keywords` | **Ported (generated)** | All 432 keywords in file order; `tests/pcb_keywords_match_cpp.rs` asserts byte-for-byte parity with the `.keywords` file and `Keyword`-trait round-trips. |
| `pcbnew/pcb_plot_params.h/.cpp` (model) | `pcb_plot_params` | **Ported (data)** | All serialized fields + ctor defaults (incl. `m_plotViaOnMaskLayer` legacy optional, PLOT_FORMAT/DRILL_MARKS/DXF enums, precision clamp setters). Omitted: `Format()` (writer), `IsSameAs` (writer/dialog), runtime `COLOR_SETTINGS`. |
| `pcbnew/pcb_plot_params.cpp` `PCB_PLOT_PARAMS_PARSER` + `common/pcb_plot_params.keywords` | `pcb_plot_params_parser` | **Ported** | Token-for-token, incl. legacy pre-20240819 layer renumbering (`remapLegacyLayerLSET`), pretty-v3 integer `layerselection`, `excludeedgelayer`/`viasonmask` legacy upgrades, unknown-token skip. Runs on the caller's lexer (the C++ uses a synced secondary lexer); the dispatch table is checked against `pcb_plot_params.keywords`. |
| `common/stroke_params.cpp` `STROKE_PARAMS_PARSER::ParseStroke` | `stroke_params_parser` | **Ported** | width/type/color; same `Expecting` errors. |
| `common/embedded_files.cpp` `EMBEDDED_FILES_PARSER::ParseEmbedded` | `embedded_files_parser` | **Ported** | Bar-delimited data, empty-data 9.0.0 writer bug tolerance, `name`/`type`/`checksum`/`data`. Deferred: eager `DecompressAndDecode` + MMH3 checksum verification (decode is lazy via kicad-eda; checksums unported there). |
| `pcb_io_kicad_sexpr_parser.cpp` `Parse`, `parseBOARD(_unchecked)`, `parseHeader` | `pcb_io_kicad_sexpr_parser` (mod.rs, board_sections.rs) | **Ported** | Initial comment blocks, version gates (`m_tooRecent` → FUTURE_FORMAT_ERROR wrapping), legacy `host`/`page` tokens, every section dispatch, unknown-token errors at the same place. Deferred: append-to-existing-board mode (`m_appendToExisting`, `CurStrToKIID` UUID reset, `m_preserveDestinationStackup`), progress reporter, GUI rescue of undefined layers (non-GUI C++ path = hard IO_ERROR is ported), barcode `AssembleBarcode()` re-render, `FixupEmbeddedData`, `GroupsSanityCheck`. |
| ↳ `parseGeneralSection`, `parsePAGE_INFO`, `parseTITLE_BLOCK` | `board_sections` | **Ported** | Page-size clamps, `page`→`paper` for ≤20200119, legacy `(general ...)` skip loop. |
| ↳ `parseLayers`, `parseLayer`, `createOldLayerMapping` | `board_sections` | **Ported** | Cu-stack renumbering (incl. `Inner%d.Cu` legacy map), translated layer-name rescue (it/pl/fr), `m_LegacyVisibleLayers`, odd-layer-count error. |
| ↳ `parseBoardStackup` | `board_sections` | **Ported** | Sublayers (`addsublayer`), 128-item corruption cap, duplicated-stackup dedup, pre-20210824 color alpha upgrade, moving-target token skip. |
| ↳ `parseSetup`, `parseDefaults`, `parseDefaultTextDims`, `parseZoneDefaults`, `parseZoneLayerProperty` | `board_sections` | **Ported** | All legacy (pre-6.0) tokens, tenting/covering/plugging/capping/filling, pcbplotparams sub-parse + `viasonmask`→tenting upgrade, default-stackup synthesis when `(stackup)` absent. NOTE: master-pad `pad_size`/`pad_drill` and GAL `visible_elements` are parsed but dropped (no model storage). |
| ↳ `parseNETINFO_ITEM`, `parseNETCLASS`, `parseNET_CHAINS_SECTION`, `parseNet` | `board_sections`, `mod.rs` | **Ported** | Net-code remap table (`m_netCodes`/`getNetCode`), `NETINFO_LIST::AppendNet` consecutive-code renumbering (model fixed to match C++), overbar conversion <20210606, legacy netclasses stored as `LegacyNetclass` in BDS (project `NET_SETTINGS` is out of scope), net chains incl. legacy `(member ...)` wrapper + terminal pads. |
| ↳ `parseEDA_TEXT`, `parseRenderCache`, `parsePCB_TEXT(_effects)` | `texts` | **Ported** | 60-mil default size fallback, `%V`/`%R` upgrades, hidden-fp-text → `Field%d` conversion, keep-upright/`unlocked` semantics, fp-relative rotate+move. Render-cache polygons are parsed but dropped (no cache in the model). |
| ↳ `parsePCB_TEXTBOX`, `parsePCB_TABLECELL`, `parsePCB_TABLE`, `parseTextBoxContent` | `texts` | **Ported** | <20230825 border-from-stroke compat, legacy-margin fallback, spans, border/separator strokes; fp textbox rotate incl. poly→rect back-conversion (bbox approximation of `GetCornersInSequence`, NOTE in code). |
| ↳ `parseDIMENSION` (all 5 types + legacy) | `texts` | **Ported** | Old `width`/`feature1/2`/`crossbar`/`arrow*` format incl. `UpdateHeight` backwards call, units fetch from legacy text, style/format blocks, clamps. `dim->Update()` display recompute not modeled. |
| ↳ `parsePCB_SHAPE` | `shapes` | **Ported** | Legacy center/start/angle arcs (≤20210925), legacy width / 0-width fill rules, fill modes, net, solder-mask layers, `Normalize()` for board rects, fp-relative rotate/move incl. non-cardinal rect→poly conversion (rounded-corner discretization approximates `ROUNDRECT::TransformToPolygon`, NOTE in code). Ellipse params parsed but dropped (no ellipse state in `EdaShape`; not serialized by released formats). Bezier flattening cache not built. |
| ↳ `parsePCB_REFERENCE_IMAGE` | `shapes` | **Ported** | base64 decode (hand-rolled `wxBase64Decode` equivalent), `scale` isnormal fix, locked/uuid. Image pixels are stored as raw bytes (no wxImage decode). |
| ↳ `parsePCB_BARCODE` | `shapes` + new `pcb_barcode` model | **Ported** | All tokens incl. margins/knockout/ecc/kind aliases; `AssembleBarcode` (zint render) not ported. |
| ↳ `parse3DModel` | `shapes` | **Ported** | Pre-v5 `at` (inches, f32 math preserved), `offset`/`scale`/`rotate`/`opacity`/`hide`. |
| ↳ `parsePCB_TARGET`, `parsePCB_POINT` | `shapes` + new `pcb_point` model | **Ported** | |
| ↳ `parseFOOTPRINT(_unchecked)`, `parseFootprintStackup`, `parseFootprintVariant` | `footprint` | **Ported** | Legacy properties (ki_*, Sheetfile/name, Footprint field drop, ki_fp_filters 8.0.0rc3 bug), `StyleFromSettings` for new fields, attr bits incl. `virtual`, pre-20200826 through-hole default, ≤20220815 `net tie` keyword upgrade, pre-9.0 "0 = inherit" clearance/margin upgrades, private layers <20220427 fixup, jumper pad groups, units info, `FixUpPadsForBoard` (PTH pads expand to board copper). `(model (type extruded) ...)` parsed but dropped (EXTRUDED_3D_BODY not in model); `component_classes` names parsed but dropped (manager unported). |
| ↳ `parsePAD`, `parsePAD_option`, `parsePadstack`, `parsePostMachining` | `pad` | **Ported** | All shapes/attributes, netcode+name consistency check (mismatch → orphaned/code 0), drill incl. SMD/CONN zero-drill fix, FP-relative position, chamfer/roundrect upgrades, custom primitives (incl. proxy gr_bbox/gr_vector), per-layer padstack incl. `Inner` alias + non-strict layer tokens, thermal-spoke-angle defaulting incl. ≤20211014 custom-circle 90°, zero-size pad 1 µm pin + warning, backdrill/tertiary drill, post machining. Pad locking token consumed (session preference in C++). |
| ↳ `parseARC`, `parsePCB_TRACK`, `parsePCB_VIA`, `parseViastack` | `tracks` | **Ported** | Non-copper tracks/arcs silently dropped, soldermask layer sets, <20250228 protection-feature OFF defaults, zone_layer_connections (`PCB_VIA::GetLayerSet` span logic), padstack modes, teardrops, status/locked legacy tokens. |
| ↳ `parseZONE` | `zone` | **Ported** | Rule areas/keepouts, placement sources, all fill tokens incl. thieving (≥20260513 gate + non-positive geometry rejection), filled polygons per layer + islands, legacy stroked-fill inflate (`InflateWithLinkedHoles`), legacy `fill_segments` → polygons (`TransformOvalToPolygon` port), degenerate-zone discard, non-copper/keepout net clearing, legacy `net_name` reconciliation (creates mapped nets), hatch border style/pitch, <20230517 teardrop-zone legacy flag. Display caches (`CalculateFilledArea`, hatch lines) not modeled. |
| ↳ `parseGROUP`, `parseGENERATOR`, `resolveGroups` | `tracks`, `mod.rs` | **Ported** | `id`→`uuid` legacy, `{slash}` lib-id unescape, ghost tuning-pattern drop, member filtering by parent (board vs footprint), generator layer from first member track, properties (`wxAny` → `GeneratorPropValue`). Unknown generator types are kept as data (C++ throws via GENERATORS_MGR — NOTE in code); group cycles not checked. |
| `qa/tests/pcbnew/pcb_io/kicad_sexpr/test_kicad_sexpr.cpp` | `tests/qa_kicad_sexpr.rs` | **Ported (load half)** | Issue19775 (zone layer wildcards), Issue23125 (empty zone discard), ScientificNotation, Issue23625 (stackup cap), Issue24133 (duplicated stackup), thieving version gate + malformed-geometry tests. The save/round-trip halves belong to the writer. |

### Parser verification
- `tests/corpus_parse.rs`: all 271 `.kicad_pcb` (270 real boards + the
  deliberately-bogus `plugins/fakeboard.kicad_pcb`, asserted to fail) and all
  375 `.kicad_mod` under `qa/data` + `demos` parse; the ~85 MB jetson board
  runs as its own test (not `#[ignore]`d — it fits). The two
  royalblue54L_feather "paren-damaged" footprints actually balance and load;
  the test asserts that observed behavior.
- `tests/oracle_pcbnew.rs` + `tests/data/oracle_pcbnew_9_0_2.json`: ground
  truth extracted with the system pcbnew 9.0.2 Python module for 9 boards
  (versions `4` … `20241229`): ZoneFill-4.0.7, issue4257 (20200119),
  issue8003 (20210722), issue12109 (20211014), issue3812 (20220308, 4-layer),
  issue18142 (20240225, 6-layer), complex_hierarchy, kit-dev-coldfire-xilinx_5213,
  video (20241229). Asserted per board: file version, net count/min/max codes,
  first+last net names, footprint count + sorted references, pad count,
  track/arc/via/zone/drawing counts, board thickness, copper layer count,
  enabled layer ids + names, first footprint/pad/track/via/zone exact values,
  and whole-board pad-position and track-start coordinate sums (exercises the
  footprint-relative rotations on hundreds of rotated footprints).
- `tests/pcb_keywords_match_cpp.rs`: keyword tables == `.keywords` files.
- `tests/parser_proptests.rs`: `strtol` prefix semantics, overbar-notation
  conversion invariants.

### Parser semantic deviations (summary; details per row above)
- No append-to-existing-board mode; no progress reporting / GUI callbacks.
- Items parsed but with no model storage are validated then dropped: render
  caches, ellipse shape parameters, extruded 3D bodies, component-class
  names, master-pad defaults, GAL `visible_elements`.
- `(generated ...)` of an unknown type is kept as data instead of throwing.

## Writer (`.kicad_pcb` / `.kicad_mod` save path)

| C++ source | Rust module | Status | Notes |
|---|---|---|---|
| `pcb_io_kicad_sexpr.cpp` `SaveBoard`/`FormatBoardToFormatter`/`format(BOARD)` + header/general/paper/title/layers/setup/properties/variants/net_chains | `pcb_io_kicad_sexpr` (`format_board_to_string`, `save_board_to_string`) | **Ported** | Byte-exact token stream incl. the `PRETTIFIED_FILE_OUTPUTFORMATTER` pass (`kicad_io_utils::prettify`, `FORMAT_MODE::NORMAL`). GENERATOR_VERSION = "10.99". Net chains incl. `ValueStringCompare` ordering and synthetic chain names. |
| `format(FOOTPRINT)` + `FootprintSave`/`FP_CACHE::Save` | same (`format_footprint_to_string`, `save_footprint_to_string`) | **Ported** | All ctl-flag gating (`CTL_FOR_BOARD`, `CTL_FOR_LIBRARY` = omit pad nets / fp uuid / path / at / libname), fields, attrs, jumper groups, variants (only flags/fields differing from the base footprint), stackup, 3D models (`FormatDouble2Str` %.10g), embedded files (per-fp name-only references in board mode). `FootprintSave`'s orientation-zeroing/flip clone not ported (library footprints are required to be in normal form — NOTE in code). |
| `format(PAD)` incl. padstack modes, primitives, post-machining, backdrills | same | **Ported** | Wildcard `formatLayers` (incl. the pad `F&B.Cu` → `*.Cu` C++ collapse), zone_layer_connections, tenting/covering/plugging opt-bools, custom-shape primitives (proxy items without width). |
| `format(PCB_TRACK/ARC/VIA)` | same | **Ported** | `PCB_VIA::GetDrillValue` legacy-netclass fallback for `UNDEFINED_DRILL_DIAMETER`, via padstack/tenting overrides, zone-layer connections with the copper-span default. |
| `format(ZONE)` incl. filled polygons/islands/thieving | same | **Ported** | Enabled-layer intersection, `F&B.Cu` zone spelling, teardrop zones without uuid/name/thermal tokens, `island_area_min` only for AREA mode, priority only > 0. |
| `format(PCB_SHAPE/TEXT/TEXTBOX/TABLE/BARCODE/DIMENSION×5/TARGET/POINT/REFERENCE_IMAGE/GROUP/GENERATOR)` | same | **Ported** | Group members sorted by uuid string, empty groups skipped; generator `wxAny` property dispatch. `formatRenderCache` **not ported** (no glyph engine; render caches are dropped on save — see diff class table). |
| `BOARD_ITEM::ptr_cmp`, `BOARD::cmp_drawings` (+ std::set dedup), `PCB_TRACK::cmp_tracks`, `PCB_POINT::cmp_points`, `FOOTPRINT::cmp_drawings`/`cmp_pads`/`cmp_zones`, `EDA_SHAPE/PCB_TABLE/PCB_BARCODE::Compare`, `GetLayerSet` overrides (via tenting, recursive groups), `ValueStringCompare` | `pcb_io_kicad_sexpr::cmp` | **Ported** | Stable sorts reproduce the C++ pointer-tie insertion order; `BOARD::cmp_drawings` duplicate-drop mirrored with an explicit dedup. |
| `PCB_PLOT_PARAMS::Format` | `pcb_plot_params::format` | **Ported** | Current token set (incl. pngdpi/pngantialias/pdf_*); legacy tokens (hpgl pens, viasonmask, plotreference/plotvalue/plotfptext, excludeedgelayer) are parse-only, as in C++. |
| `BOARD_STACKUP::FormatBoardStackup` | `board_stackup::format_board_stackup` | **Ported** | Incl. spec_frequency/dielectric_model upgrade defaults and `addsublayer` markers. `format_board_stackup_as_version` omits spec_frequency/dielectric_model below format 20260511. |
| Downgraded (KiCad-9-loadable) save | `save_board_to_string_as_version` / `save_board_to_string_preserving_version` | **Ported** (gates verified against the 9.0.2 writer source + `pcbnew.LoadBoard`) | `target_version` gates the master-only serialization: numbered net table + contextual numbered net refs (pad `(net N "NAME")`, zone `(net N) (net_name …)`, track/via/shape `(net N)`) below 20251028; KiCad-9 bare `(tenting front back)` + no covering/plugging/capping/filling below 20250228 (setup, pads, vias); no jumper-pad tokens below 20250324; bare `(island)` below 20250801; no net_chains below 20260512; `(filled_areas_thickness no)` below 20250210 (pre-existing gate). `save_board_to_string_preserving_version` = target `max(parsed version, 20241229)` — the mutating-CLI (`pcbui act`/`create`) save policy, mirroring KiCad 9.0.2's own upgrade-on-save. Tests: `tests/save_preserving_version.rs`; oracle: `harness/action-parity/create-oracle.py` LoadBoards the raw output. |

### Writer verification (keystone suite)

- `tests/save_corpus.rs` — full-corpus keystones (272 `.kicad_pcb`, 375
  `.kicad_mod` under `qa/data` + `demos`; `plugins/fakeboard.kicad_pcb`
  skipped as a non-board fixture; the 85 MB jetson board runs as its own
  test, not `#[ignore]`d — it fits):
  1. **Model round-trip** `parse(save(parse(F))) == parse(F)` deep equality
     for all 270 boards (+ jetson) and 375 footprints. Equality is over
     every model field via derived `Debug`, after the normalization in
     `tests/save_util/mod.rs`; excluded fields and why (each is load-only
     state or save-canonicalization that C++ master exhibits identically):
     * board/footprint `file_format_version_at_load`, `generator`,
       `file_name`, `legacy_*` flags (how the file was read);
     * net codes (canonicalized by name on both sides — the current format
       stores no net table; codes are assigned in first-encounter order on
       every C++ load too); unreferenced/duplicate/empty-named legacy nets
       and `NETINFO_ITEM::m_Uuid` (never serialized);
     * container order (re-sorted with the writer's own `cmp` module) and
       `BOARD::cmp_drawings` duplicate drop;
     * teardrop-zone uuid/name, pad-primitive uuids, dimension/barcode
       inner-text uuids (no `(uuid)` token exists; C++ KIIDs are random per
       load);
     * `EDA_SHAPE` arc center/mid caches + `ends_swapped` (arcs are
       canonicalized through the same save→load transform; legacy
       angle-format arcs re-derive centers with ≤1 nm drift, C++ identical);
     * pad `F&B.Cu` → `*.Cu` wildcard collapse, zone enabled-layer
       intersection, `(zone_layer_connections)` re-expansion, via
       netclass-drill resolution, `min_island_area` default for non-AREA
       modes, proxy-shape width default (all emulate one C++ write/read);
     * `(layers)` table user-name/type/visibility canonicalization and the
       enabled-layer mandatory forcing; default-stackup synthesis when the
       file had no `(setup)`;
     * legacy parse-only BDS data (DRC minimums, embedded netclasses,
       user track/via/diff-pair lists, layer-class text defaults, dimension
       defaults, `max_error`, default zone settings, `viasonmask`,
       `tedit`, fp embedded-file consolidation, 3D doubles through %.10g);
     * footprints at non-cardinal angles compared with ±1 IU tolerance
       (fp-local serialization re-rounds rotated coordinates every cycle —
       C++ drifts identically).
  2. **Byte fixpoint** `save(parse(s1)) == s1`: 192 boards strict, 78 after
     net-code-remap convergence (≤10 rounds; mirrors master's
     first-encounter net numbering), 1 (`issue22475`) settles into pure
     ≤1 nm rotation drift; all 375 footprints strict.
  3. **Current-format byte diff** (file version ≥ 20250000): 94 boards
     (3 byte-identical) and 73 footprints diffed against `save(parse(F))`;
     zero unexplained differences. Diff classes (board counts):

     | class | count | explanation |
     |---|---|---|
     | version-stamp / generator-name / generator-version | 84/64/64 | resave stamps 20260603 / "pcbnew" / "10.99" |
     | masking-none-dropped | 67618 | `(tenting/covering/plugging (front none)(back none))`, `(capping/filling none)`: master only writes opt-bools with a value |
     | item-net-code-to-name | 8396 | tracks/vias/zones: `(net N)` → `(net "name")` ("Don't save netcodes") |
     | pad-net-code-dropped / pad-net-zero-dropped | 2240/– | pad `(net N "name")` → `(net "name")`; net-0 pads lose the token |
     | net-table-dropped | 662 | board-level `(net N "name")` table no longer written |
     | zone-net-name-dropped | 615 | zone `(net_name ...)` token removed |
     | teardrop-zone-uuid-dropped / -name-dropped / -thermal-dropped | 547/1/2 | teardrop zones serialize no uuid/name/thermal tokens |
     | items-reordered | 1298 | save-order comparators changed between 2025 writers and master (e.g. FOOTPRINT::cmp_drawings text criteria); content byte-preserved |
     | corrupted-stackup-dropped | 344 | qa fixtures Issue23625/Issue24133: parser caps/dedups broken stackups (qa-tested behavior) |
     | plotparams-token-added / -legacy-dropped / -hpgl-dropped / -layerselection-reformatted | 233/11/21/6 | pcbplotparams token set evolution |
     | degenerate-geometry-clamped | 108 | allegro-import VCU118 fixture: negative/zero pad sizes and drills clamped on load (C++ identical) |
     | stackup-spec-frequency-added | 85 | dielectric upgrade defaults (spec_frequency 1 GHz, constant model) |
     | synthesized-default-fields-added | 81 | FOOTPRINT ctor synthesizes missing mandatory Reference/Value/Datasheet/Description fields |
     | setup-tenting-added / setup-defaults-added / embedded-fonts-added | 56/5/8 | always-written setup blocks gained since the file's stamp |
     | trailing-garbage-dropped | 51 | teardrop_offcenter_two_segment.kicad_pcb carries literal trailing garbage both parsers ignore |
     | layer-table-renumbered / mandatory-layers-added | 38/8 | KiCad-8-numbered fixture tables re-emitted with canonical ids; SetEnabledLayers forces mandatory layers |
     | reprettified / defaults-expanded | 22/7 | hand-written one-liner fixtures / boards missing whole standard sections |
     | float-normalization | 16 | "12.000000" → "12" etc. (FormatDouble2Str) |
     | pad-fb-cu-wildcard / pad-layers-reordered | 10/2 | `F&B.Cu` → `*.Cu` for pads; canonical mask/paste order |
     | netless-item-net-dropped | 8 | `(net 0)` on rule areas / non-copper zones / netless shapes omitted |
     | island-removal-mode-added / island-area-min-dropped / island-bool-spelling | 6/1/2 | always-written mode; AREA-gated min; `(island)` → `(island yes)` |
     | fp-jumper-token-added / variant-default-flag-dropped / zone-priority-zero-dropped / zone-defaults-dropped / zone-filled-areas-thickness-dropped / shape-fill-flag-added / shape-fill-none-respelled / text-bool-token-added / zero-origin-dropped / teardrop-curve-points-renamed / fp-locked-cleared / text-angle-normalized | small | misc token-set evolution, each verified against the master writer (see comments in `tests/save_corpus.rs`) |

     Footprint classes: version/generator stamps (73/72/73),
     masking-none-dropped (613), pad-fb-cu-wildcard (7), items-reordered
     (2), synthesized-default-fields-added (2), text-angle-normalized (2),
     fp-locked-cleared (1 — standalone footprint loads clear the locked
     flag, `pcb_io_kicad_sexpr_parser.cpp:1080`).

- `tests/oracle_resave.rs` — C++ oracle differential: pcbnew 9.0.2
  (Python) re-saves 28 diverse boards (file versions 4 … 20241229,
  including all 9 boards of `tests/data/oracle_pcbnew_9_0_2.json`:
  ZoneFill-4.0.7, issue4257, issue8003, issue12109, issue3812, issue18142,
  complex_hierarchy, kit-dev-coldfire-xilinx_5213, video; plus ecc83-pp,
  interf_u, microwave, multichannel_mixer, One-Air-Max,
  RoyalBlue54L-Feather, tinytapeout-demo, vme-wren, padstacks, issue8629,
  qa complex_hierarchy, issue12609, issue14334, soldermask_track_to_pad,
  component_classes_drc, stonehenge, group_and_image_formatted,
  legacy_power, issue5313). Both models go through `normalize_board`, then
  a content signature (page/title/thickness/copper count, net names,
  footprints + pads + fp shapes, tracks/arcs/vias, zones, board
  shapes/texts, groups) is compared. Result: 28/28 with **zero
  non-whitelisted differences**. Version-gap whitelist:
  * footprint/pad/zone identity keyed by reference/content, not uuid —
    legacy boards carry duplicate `(tstamp 3)` ids that 9.0.2 regenerates
    randomly while we keep the deterministic legacy conversion;
  * orientations compared modulo 360° — the normalization convention moved
    between 9.0 ((-180, 180]) and master ([0, 360));
  * plus the `normalize_board` exclusions listed above (net codes, save
    order, legacy-only fields), which apply across any format gap.

- `tests/qa_kicad_sexpr.rs` — save halves of
  `qa/tests/pcbnew/pcb_io/kicad_sexpr/test_kicad_sexpr.cpp`: Issue19775
  round-trip (zone layers + fills + layer properties survive),
  FootprintSave_OmitsNetsOnAllBoardConnectedItems (no `(net ...)` token in
  library output), CopperThievingZone_RoundTrip, and
  CopperThievingZone_AllPatternsRoundTrip. (Issue23752 append-board is
  load-machinery the parser defers; its load halves are already covered.)

### Writer semantic deviations
- `formatRenderCache` is not ported (no font/glyph engine): `(render_cache
  ...)` blocks present in input files are dropped on save. C++ master
  re-renders them; plotting output is unaffected, editors regenerate them.
- Component classes, extruded 3D bodies and initial comments are not stored
  by the parser, so the writer cannot re-emit them (C++ master writes
  component classes back).
- `FootprintSave` orientation/flip normalization is not ported; the library
  save path expects footprints already in library normal form (front side,
  orientation 0), which all corpus libraries satisfy.
- Board-level `(variants)` are written name-sorted (C++ iterates insertion
  order); `ValueStringCompare` skips `UnescapeString`/`convertSeparators`
  (net_chains appear in 0 corpus files).

## Legacy plain-text board reader (`.brd`)

| C++ source | Rust module | Status | Notes |
|---|---|---|---|
| `pcbnew/pcb_io/kicad_legacy/pcb_io_kicad_legacy.cpp/.h` `PCB_IO_KICAD_LEGACY` (read side) | `pcb_io_kicad_legacy` | **Ported (board read)** | Loads the pre-sexpr line-oriented `PCBNEW-BOARD Version N` format into a `Board`. Sections: `$GENERAL` (Units mm/decimil, LayerCount/Ly, Enabled/VisibleLayers, BoardThickness, Nnets/Nn), `$SHEETDESCR` (page type + custom mils + portrait, title block + 9 comments), `$SETUP` (per-layer name/type, default-netclass track/clearance/via/uvia values into `legacy_default_netclass`, track-width & via-dimension lists with the tail sort/dedup, line/text class widths & sizes, mask/paste clearances, aux/grid origin; `PcbPlotParams` block skipped), `$MODULE` (Po position/orient/layer/uuid/lock-place flags, Sc/At/AR/Cd/Kw, `.Solder*`/`.LocalClearance`/`.ZoneConnection`, pads with legacy shape codes C/R/O/T + Dr drill incl. oblong + At PTH/SMD/CONN/HOLE + layer mask + Ne netcode + Po FP-relative position, T-text ref/value/other incl. hidden→USER-field, D[SCAP] FP graphics with Rotate+Move into board coords, `$SHAPE3D` Na/Sc/Of/Ro), `$DRAWSEGMENT` (Po shape/coords + De layer/angle/uuid/bezier), `$EQUIPOT` net list with the net-code remap table, `$TEXTPCB` (Te/nl multi-line, Po, De layer/mirror/uuid/style/justify), `$TRACK` tracks+vias (legacy via type 1/2/3 → MICROVIA/BLIND/THROUGH, blind/buried layer-pair from `(num>>4)&0xf`/`num&0xf`, drill default), `$ZONE` old segment fills discarded, `$NCLASS` parsed+discarded (project data), `$CZONE_OUTLINE` (corners incl. hole contours, ZInfo/ZLayer/ZAux-hatch/ZSmoothing/ZKeepout/ZOptions/ZClearance/ZMinThickness/ZPriority, `$POLYSCORNERS` fill polys, `$FILLSEGMENTS` discarded, min-thickness `InflateWithLinkedHoles`), `$COTATION` aligned dimension (legacy `Ge/Te/Po/Sb/Sd/Sg`), `$PCB_TARGET`/`$MIREPCB` mires. BIU/decimil conversion mirrors `biuParse`/`init`: `diskToBiu` starts at `IU_PER_MILS/10` (decimils) and switches to `IU_PER_MM` on `Units mm`; angles are tenths-of-a-degree (`degParse`). Legacy layer numbering (`leg_layer2new`/`leg_mask2new`/`board_layer_from_legacy_id`, back-to-front copper, all-copper-mask shortcut) ported. Format detection: `is_legacy_board` (first line `PCBNEW-BOARD`) + `.brd` extension, wired through `kicad_pcb::load_board_bytes` used by the CLI export/DRC load paths (mirrors `IO_MGR`). |
| — footprint *library* side (`FootprintEnumerate`/`FootprintLoad`, `LP_CACHE`, `$INDEX`) | — | **Omitted** | The legacy `.mod`/`.emp` footprint-library reader is not ported (no corpus need; the board reader is the Phase-4 gap). `CanReadFootprint`, `DeleteLibrary`, `IsLibraryWritable`, timestamps, progress reporter and the `$MODULE`-cache also omitted. |

**Deliberate parity deviations (documented in code with `NOTE(kicad parity)`):**
- `FOOTPRINT::FixUpPadsForBoard` (PTH pads → all board copper) is **not**
  run by the legacy reader — exactly as in the C++ legacy plugin (only the
  s-expression parser fixes pads up). A legacy PTH pad keeps the copper
  layers from its `At` mask, which may be a single side, and pcbnew 9.0.2
  plots it that way (gerber/svg goldens match). A later writer round-trip
  re-reads through the sexpr parser, which then applies the fix-up; the
  round-trip test re-applies it to both sides.
- A zone's `m_layer` (BOARD_ITEM base) is left at its ctor default; the layer
  set is the source of truth and is never serialized for zones (the sexpr
  parser leaves `m_layer` at default too).
- A dimension's computed crossbar/height geometry (`UpdateHeight`/`Update`)
  is not recomputed (that geometry is not serialized; the sexpr parser
  recomputes via the unported `updateGeometry`); `auto_units` resolves to mm
  to match the AUTOMATIC-units resave.
- The dead `endContour = false` store inside `ZCorner` (immediately
  overwritten by the corner flag) is skipped.

**Verification:** `tests/legacy_brd.rs` — every KiCad-legacy `.brd` under the
tree loads (10 boards) and survives a writer round-trip (model deep-equality
after `save_util` normalization, with the load-only legacy/sexpr differences
re-applied to both sides). `tests/oracle_legacy.rs` — 5 legacy boards
deep-compared against a pcbnew 9.0.2 `LoadBoard`+`SaveBoard` resave (only the
redundant zone closing-vertex count whitelisted). The three upstream
`ZoneFill-Legacy.brd` CLI pytest cases: `png` and `svg` pass; `gerber`'s
B.Cu layer exceeds the 0.5 % area threshold against a committed golden that
neither our reader **nor stock 9.0.2 kicad-cli** reproduces (see the
report's known-gaps section) — F.Cu passes at 0.10 %.
