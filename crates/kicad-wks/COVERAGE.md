# kicad-wks coverage

Port of KiCad's drawing-sheet (worksheet, `.kicad_wks`) data model and file
IO. C++ source of truth: `common/drawing_sheet/` + `include/drawing_sheet/`.

NOTE: unlike the rest of KiCad, drawing-sheet coordinates are stored in
**mm as `f64`** (relative to one of the 4 page corners), not `i32`
nanometres — the Rust types mirror the C++ types exactly.

## C++ → Rust map

| C++ source | Class / function | Status | Rust |
|---|---|---|---|
| `drawing_sheet.keywords` | `DRAWING_SHEET_LEXER` token table | Ported (55 keywords; test asserts byte-identical token list + order against the `.keywords` file) | `keywords.rs` |
| `ds_file_versions.h` | `SEXPR_WORKSHEET_FILE_VERSION` (20231118) | Ported | `ds_file_versions.rs` |
| `ds_data_item.h/.cpp` | `CORNER_ANCHOR`, `PAGE_OPTION`, `POINT_COORD`, `TB_DEFAULT_TEXTSIZE` | Ported | `ds_data_item.rs` |
| `ds_data_item.h/.cpp` | `DS_DATA_ITEM` (name/info/pos/end/linewidth/repeat/incrx/incry/incrlabel/page option; `GetStartPos[IU]`, `GetEndPos[IU]`, `GetPenSizeIU`, `MoveTo`, `MoveStartPointTo`, `MoveEndPointTo`, `IsInsidePage`, `GetClassName`) | Ported (the C++ singleton `DS_DATA_MODEL::GetTheInstance()` is replaced by an explicit `&DsDataModel` parameter) | `ds_data_item.rs` (`DsDataItem` + `DsItemKind`) |
| `ds_data_item.h/.cpp` | `DS_DATA_ITEM_TEXT` (text base/full text, orient, H/V justify, bold/italic, font face, size, color, maxlen/maxheight; `IncrementLabel`, `ReplaceAntiSlashSequence`) | Ported. `m_Font: KIFONT::FONT*` is represented by the face name (`font_face: Option<String>`), which is all the file format carries. `SetConstrainedTextSize`: only the default-size substitution is ported; the bounding-box shrink needs `EDA_TEXT::GetTextBox` font metrics (rendering layer) and is deliberately omitted | `ds_data_item.rs` (`DsTextProps`) |
| `ds_data_item.h/.cpp` | `DS_DATA_ITEM_POLYGONS` (corner list, contour indices, orient, `SetBoundingBox`, `GetCornerPosition[IU]`, `IsInsidePage`) | Ported, incl. the C++ oddity that `SetBoundingBox` truncates the mm doubles to `VECTOR2I` before rotating (`// NOTE(kicad parity)`), and that `GetCornerPositionIU` truncates instead of `KiROUND` | `ds_data_item.rs` (`DsPolyProps`) |
| `ds_data_item.h/.cpp` + `bitmap_base.h/.cpp` | `DS_DATA_ITEM_BITMAP` / `BITMAP_BASE` | File-IO subset: original encoded image bytes + scale (`DsBitmapProps`). The wxImage decode/re-encode pipeline is not ported, see deviations | `ds_data_item.rs` (`DsBitmapProps`) |
| `ds_data_model.h/.cpp` | `DS_DATA_MODEL` (margins, default line width / text size / text thickness, WS units factor, corners, item list, `SetupDrawEnvironment`, `ClearList`, `Append`, `Remove`→`Vec` ops, `GetItem`, `GetCount`, `SetDefaultLayout`, `SetEmptyLayout`, `DefaultLayout`, `EmptyLayout`, `SetPageLayout`, `LoadDrawingSheet`) | Ported. `GetTheInstance`/`SetAltInstance` singletons deliberately omitted (explicit model passing). `ResolvePath` deliberately omitted (wxWidgets env-var/project path expansion, host-app concern) | `ds_data_model.rs` |
| `drawing_sheet_parser.cpp` | `DRAWING_SHEET_PARSER` (header variants `kicad_wks`/`drawing_sheet`/`page_layout`, version handling, `FUTURE_FORMAT_ERROR` check at `setup`, setup section, line/rect/polygon/bitmap/tbtext, fonts incl. face/color, justify, options, repeat/incrx/incry/incrlabel, maxlen/maxheight, coordinate anchors, base64 `data`, legacy `pngdata`, the legacy bare-`end`-token hack, `repeat` clamped to 1..100, `atoi`/`parseDouble` semantics, truncated-input tolerance) | Ported | `drawing_sheet_parser.rs` |
| `drawing_sheet_parser.cpp` | `convertLegacyVariableRefs()` (`%K`/`%Z`/`%Y`/`%D`/`%R`/`%S`/`%N`/`%L`/`%Cx`/`%F`/`%P`/`%T`/`%%`) | Ported (incl. its unconditional application to every `tbtext`, which makes texts containing bare `%` lossy — C++ parity) | `drawing_sheet_parser.rs` |
| `drawing_sheet_parser.cpp` | overbar conversion for versions < 20210606 | Ported via `kicad_settings::string_utils::convert_to_new_overbar_notation` | `drawing_sheet_parser.rs` |
| `ds_data_model_io.cpp` | `DS_DATA_MODEL_IO::Format` (full model, items list, per-item formats, `formatCoordinate`, `formatRepeatParameters`, `formatOptions`), `DS_DATA_MODEL_STRINGIO`, `DS_DATA_MODEL_FILEIO` | Ported: `save_in_string` (compact `STRING_FORMATTER` form), `save_items_in_string`, `save_file_string` (= compact form run through `Prettify`, the `PRETTIFIED_FILE_OUTPUTFORMATTER` behaviour). Atomic-rename/fsync file plumbing not ported (caller writes the returned bytes) | `ds_data_model_io.rs` |
| `drawing_sheet_default_description.cpp` | `defaultDrawingSheet`, `emptyDrawingSheet` | Ported byte-identically | `drawing_sheet_default_description.rs` |
| `common/io/kicad/kicad_io_utils.cpp` | `KICAD_FORMAT::Prettify` (all three `FORMAT_MODE`s), `FormatStreamData` (76-char base64 chunks) | Ported (needed by the file writer; lives here because no shared crate exposes it yet) | `kicad_io_utils.rs` |
| `ds_draw_item.h/.cpp` + `ds_data_item.cpp:81-763` | `DS_DRAW_ITEM_LIST::BuildDrawItemsList`, `DS_DRAW_ITEM_{LINE,RECT,POLYPOLYGONS,TEXT,BITMAP}` geometry, `DS_DATA_ITEM*::SyncDrawItems` (repeated-item expansion + `SetConstrainedTextSize`) | **Ported.** Draw items are plain geometry records in IU; the injected [`DsTextMeasurer`] supplies the `EDA_TEXT::GetTextBox` metrics `maxlen`/`maxheight` need (neither built-in sheet uses them). Consumers: `kicad-pcb-painter::ds_view` (GAL) and `kicad-sch-plot::drawing_sheet` (`PlotDrawingSheet`) | `ds_draw_item.rs` |
| `ds_painter.h/.cpp` | `DS_DRAW_ITEM_LIST::BuildFullText` / `GetTextVars`, `TITLE_BLOCK::TextVarResolver`, `PROJECT::TextVarResolver`, `ExpandTextVars` | Ported (**9.0.2** token set). Master's `${VARIANT}` / `${VARIANT_DESC}` and the `@{...}` expression evaluator do not exist in 9.0.2 and are not ported. The GAL painting half (`KIGFX::DS_PAINTER`) lives in `kicad-pcb-painter::ds_view` | `ds_draw_item.rs` |
| `ds_proxy_view_item.*`, `ds_proxy_undo_item.*` | view proxies, undo wrappers | Deliberately omitted: UI layer. The headless equivalent of `DS_PROXY_VIEW_ITEM` is `kicad-pcb-painter::ds_view::DsProxyViewItem` | — |

## Constants / defaults mirrored

- `TB_DEFAULT_TEXTSIZE` = 1.5 mm; model defaults: `m_WSunits2Iu` 1000.0,
  default text size (1.5, 1.5), default line width 0.0, default text
  thickness 0.0, margins 10.0 mm, `m_allowVoidList` false (set true by a
  parsed `setup` section), `RB_CORNER` default anchor, repeat count 1,
  increment label 1.
- `SEXPR_WORKSHEET_FILE_VERSION` = 20231118.
- Writer `generator_version` = `"10.99"` (`GetMajorMinorVersion()` from
  `KICAD_SEMANTIC_VERSION "10.99.0-unknown"` at the ported commit).

## Semantic deviations (all commented `NOTE(kicad parity)` in code)

1. **Bitmap images**: the C++ decodes image bytes with wxImage
   (`ReadImageFile`) and drops bitmaps whose data fails to decode; the Rust
   port cannot run image codecs, so any non-empty, well-formed base64
   payload is accepted (decode failure / empty data still raises
   `"Failed to read image data."` exactly like the C++). For legacy
   `(pngdata ...)`, the C++ re-encodes the decoded wxImage as PNG for
   subsequent saves; the Rust port stores the hex-decoded bytes verbatim
   (no corpus file uses `pngdata`).
2. **`convertLegacyVariableRefs` out-of-bounds**: the C++ reads one past
   the string end on a trailing `"%C"`; the port treats the missing digit
   as "no match".
3. **`CloseContour` on an empty corner list**: C++ underflows `size_t`;
   the port saturates to 0 (only reachable from a `(polygon)` with an
   empty `(pts)` list).
4. **`parseInt` overflow**: C `atoi` is UB on overflow; the port
   saturates.
5. **`FUTURE_FORMAT_ERROR` message text** is condensed (the structured
   fields — required version, generator version — are preserved exactly).
6. **`IncrementLabel` on an empty base text**: C++ indexes `[len-1]` (UB);
   the port is a no-op.
7. The errors are `thiserror` enums (`WksError`) instead of exceptions;
   `SetPageLayout` swallows them ("best efforts") exactly like the C++.

## Verification

- `cargo test -p kicad-wks` / `cargo clippy -p kicad-wks --all-targets --
  -D warnings`: all green (48 tests: 37 unit + 2 corpus + 8 default-sheet +
  1 proptest).
- **Keyword table test** (`keywords.rs`): asserts the Rust table matches
  `common/drawing_sheet/drawing_sheet.keywords` token-for-token, in order.
- **Default sheet** (`tests/default_sheet.rs`): the built-in default and
  empty descriptions parse (29 / 1 items, version 20210606, setup applied);
  re-serialization is stable (write→parse deep-equal, write∘parse∘write
  byte-fixpoint in both the compact and the prettified file forms). The
  text-variable scan is adapted from
  `qa/tests/common/test_drawing_sheet_reactive.cpp`
  (`CollectKeysFindsTitleBlockSources`); the other two cases in that file
  (`AttachRegistersProxyAsDependent`, `InvalidationReachesProxyViaListener`)
  exercise `DS_PROXY_VIEW_ITEM`/`TEXT_VAR_TRACKER` and are out of scope
  (rendering/reactivity layer). No other drawing-sheet tests exist under
  `qa/`.
- **Corpus** (`tests/corpus.rs`): every `.kicad_wks` under
  `/root/workspace/kicad` (4 files on this system: `cern-ohl-left`,
  `pagelayout_logo` (legacy `page_layout`, polygons), `custom_ds`
  (20220228), `cartiglio_IPSES` (20220228, polygon)) parses; for each,
  `write(parse(f))` re-parses to a deeply-equal model (modulo
  `file_format_version_at_load`, which is legitimately bumped to 20231118
  on write) and `write(parse(write(parse(f)))) == write(parse(f))`
  byte-identically, in both serialization forms.
- **Property test** (`tests/proptest_roundtrip.rs`): for randomly generated
  models (all item kinds, all anchors/options, random floats/strings/
  bitmap bytes), one write+parse cycle reaches a fixpoint: models and bytes
  are stable from then on, in both forms.
- `examples/wksdiff.rs` is a small dev utility printing the line diff
  between a corpus file and its rewrite.

### Difference classes: `write(parse(f))` vs original bytes

- **Current-format files** (version 20231118; `cern-ohl-left.kicad_wks`):
  byte-identical except a single class —
  `(generator_version "7.99")` → `(generator_version "10.99")` (the value
  is the writing application's major.minor version; KiCad itself rewrites
  it the same way). Asserted by
  `current_format_files_rewrite_byte_identically_modulo_generator_version`.
- **Older files** (versions 0 / 20220228) are rewritten in the current
  format, exactly as a C++ re-save would do: header version bumped to
  20231118, `(generator "pl_editor")` quoted + `(generator_version ...)`
  added, whole file re-prettified (tabs/one-token-per-line layout, `(xy)`
  runs wrapped at column 99), `tbtext` values always quoted, legacy `%X`
  variable references rewritten to `${...}`, items canonicalized (e.g.
  `linewidth` equal to the model default suppressed). No float-formatting
  differences were observed in any corpus file (`FormatDouble2Str` port is
  exact).

## Known gaps

- View proxies / undo wrappers (`ds_proxy_view_item`, `ds_proxy_undo_item`)
  and the GAL painting half of `ds_painter` — UI layer, out of scope.  The
  draw-list layer itself (`ds_draw_item`, `SyncDrawItems`,
  `DS_DATA_ITEM_TEXT::SetConstrainedTextSize`, `BuildFullText`) **is**
  ported, in `ds_draw_item.rs`.
- `DS_DRAW_ITEM_BITMAP` carries the encoded bytes only; no consumer in this
  workspace decodes or blits them, so a drawing sheet with a bitmap loses the
  image (the sch plotter warns about it).
- Bitmap image decoding/PPI handling (`BITMAP_BASE` beyond the stored
  bytes + scale).
- `DS_DATA_MODEL::ResolvePath` (wx path/env expansion).
- Actual file writing (fsync + atomic rename of
  `PRETTIFIED_FILE_OUTPUTFORMATTER::Finish`); `save_file_string` returns
  the exact bytes instead.
