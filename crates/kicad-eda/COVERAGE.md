# kicad-eda coverage

Shared EDA data-model types used by the board / schematic / worksheet
formats. C++ sources under `/root/workspace/kicad`.

| C++ source | Rust module | Status | Notes |
|---|---|---|---|
| `include/page_info.h`, `common/page_info.cpp` | `page_info` | **Ported** | Moved here from kicad-plot (which now re-exports it). Sizes in mils, `SetType`/`SetPortrait`/custom-size semantics, type-name parse. wx-specific `GetSizeIU` overloads reduced to `get_width_iu/get_height_iu(scale)`. |
| `include/title_block.h`, `common/title_block.cpp` | `title_block` | **Ported** | Data (title/date/rev/company + 9 comments) and `Format` (via kicad-sexpr `OutputFormatter`, compact master-style output). Deferred: `GetContextualTextVars`/`TextVarResolver` (text-variable expansion, app layer) and `GetCurrentDate/Time*` (wxDateTime). |
| `include/stroke_params.h`, `common/stroke_params.cpp` | `stroke_params` | **Ported** (model + Format) | `STROKE_PARAMS`, `LINE_STYLE` values, file tokens (`GetLineStyleToken` + inverse), UI names, `STROKE_PARAMS::Format`. **Decision:** `STROKE_PARAMS_PARSER::ParseStroke` is deferred to the format crates — it runs on each format's DSNLEXER keyword table; the token mapping it needs is `LineStyle::from_token`. GAL stroking (`STROKE_PARAMS::Stroke`) and message-panel code deliberately omitted (rendering). |
| `include/eda_text.h`, `common/eda_text.cpp` | `eda_text` | **Partial (data model)** | Serialized state (text, hyperlink, pos, visible, TEXT_ATTRIBUTES incl. angle/line-spacing/keep-upright; color carried alongside since the kicad-font attrs port omits it). File-IO-relevant accessors: `SetBold` (simulated bold for stroke fonts incl. `m_StoredStrokeWidth` restore), `SetBoldFlag` (parser path), `GetEffectiveTextPenWidth`, `IsDefaultFormatting`, `Compare`. Pen-size helpers from `common/gr_text.cpp` (`GetPenSizeForBold/DemiBold/Normal`, `ClampTextPenSize`). **Deferred:** rendering / bounding box / render cache / effective shape (needs fonts), shown-text caching & text-variable references (`GetTextVarReferences`), search/replace, `Format` (writer crate), outline-font real-bold (needs font manager). |
| `include/eda_shape.h`, `common/eda_shape.cpp` | `eda_shape` | **Partial (data model + arc math)** | `SHAPE_T`, `FILL_T`, geometric fields (start/end/center, bezier ctrl points, poly as kicad-math `ShapePolySet`, corner radius, `m_proxyItem`), stroke + fill. Arc math ported exactly: `SetArcGeometry` (winding flip + `m_endsSwapped`), `SetCachedArcData`/`GetArcMid` (cached-mid no-churn), `CalcArcAngles`, `GetArcAngle`, `GetSegmentAngle`, `IsClockwiseArc`, `GetRadius`, `SetArcAngleAndEnd`. C++ qa tests ported (`test_eda_shape.cpp` `SetAngleAndEnd` issue-13626 + `SetArcGeometry` issue-15694 cases). **Deferred:** hit-testing, plotting, hatching, polygonization/`RebuildBezierToSegmentsPointsList`, editing helpers, ellipse accessors (ELLIPSE/ELLIPSE_ARC are never serialized — converted to beziers on save). |
| `include/embedded_files.h`, `common/embedded_files.cpp` | `embedded_files` | **Partial** | Corpus check: `(embedded_files` with real zstd data exists (e.g. `qa/data/pcbnew/issue22102.kicad_pcb`, demos), so decode is ported: `EMBEDDED_FILE` data model (compressed/base64 text kept verbatim for byte-identical re-save) + `DecompressAndDecode` via `base64` + `ruzstd` (pure-Rust zstd decoder), 1 GB limit as in C++. Tested against the real corpus file. **Deferred:** `CompressAndEncode` (zstd *compression*; ruzstd is decode-only — writers re-emit the stored base64 verbatim), checksum verification (`MMH3_HASH`, legacy SHA-256) and `data_hash` refresh, font-cache helpers, `WriteEmbeddedFiles` (writer crate). |
| `include/lib_id.h`, `common/lib_id.cpp` | `lib_id` | **Ported** (decision: lives in kicad-eda, shared by pcb + sch) | Parse/Format, `HasIllegalChars`/`FixIllegalChars`/`isLegalChar`, validity predicates. Omitted: UI-only sub-library name (never serialized). |
| `common/eda_units.cpp` `FormatInternalUnits` | `units_fmt` | **Ported** | `{:.10f}`-trim / `{:.10g}` split exactly as C++; `%g` helper copied from kicad-plot `format.rs` (kicad-eda must not depend on kicad-plot). Proptest: every i32 IU value round-trips through the printed mm string. |
| `gal/color4d`, `font/text_attributes` | re-exports | **Referenced** | Live in kicad-settings / kicad-font; re-exported from `lib.rs` so EDA users have one import point. |

## Semantic deviations
- `EdaText` stores `Color4d` next to `TextAttributes` (C++ keeps it inside
  `TEXT_ATTRIBUTES`); the kicad-font port omits color as a rendering concern.
- `TitleBlock` uses named fields + `[String; 9]` instead of the C++
  `wxArrayString` indexed by `TEXTS_IDX`; out-of-range `SetComment` is ignored
  (the C++ grows the array, but only 9 slots ever serialize).
- `EmbeddedFile::decompress_and_decode` does not verify or refresh
  `data_hash` (deferred); `is_valid` is caller-maintained.
