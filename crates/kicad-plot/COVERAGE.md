# kicad-plot coverage

C++ source of truth: `/root/workspace/kicad/common/plotters/`,
`include/plotters/`, plus the gerber metadata and page-size helpers the
plotters need.

## Gerber emission decision

KiCad's own printf-style RS-274X emission is ported verbatim (header lines,
aperture definitions, AM macro bodies, D-codes) instead of going through the
`gerber-types` builder crate, so the produced bytes match the C++ plotter
line-for-line. `gerber_parser` (which sits on top of `gerber-types`) is used
only as a dev-dependency to re-parse and validate our output, and a
`kicad-cli` oracle test asserts byte-equality of the header/aperture/flash
conventions against the C++ 9.0.2 output.

## File / class map

| C++ source | Rust module | Status |
|---|---|---|
| `include/plotters/plotter.h` (`PLOTTER`, `PLOT_FORMAT`, `PLOT_TEXT_MODE`, `DXF_UNITS`, `DXF_OUTLINE_MODE`, `PLOT_PARAMS`) | `plotter.rs`, `types.rs` | Ported. `PLOTTER` maps to the `Plotter` trait + `PlotterState`; `PLOT_PARAMS`/`GBR_METADATA` `void* aData` maps to the `PlotData` enum. `PlotImage` (wxImage) and `ThickArc(EDA_SHAPE&)` omitted (no wxImage/EDA_SHAPE in the workspace); the `(center, angles)` ThickArc overload is ported. |
| `common/plotters/plotter.cpp` | `plotter.rs` | Ported: ctor defaults, `userToDeviceCoordinates`/`userToDeviceSize` (exact math), `Arc` (3-point + center/angle), `polyArc`, `MoveTo/LineTo/FinishTo/PenFinish` pen model, `ThickSegment`/`ThickArc`/`ThickRect`/`ThickCircle`/`FilledCircle`/`ThickPoly`/`ThickOval`, `PlotPoly(SHAPE_LINE_CHAIN)`, `Marker` + all 7 marker parts and the 58-entry pattern table, `Text`/`PlotText` (stroke glyphs via kicad-font, outline glyph branch included), `GetDot/Dash/GapMarkLenIU`. `BezierCurve`: the fallback uses adaptive de Casteljau subdivision instead of `BEZIER_POLY` (deviation; vertex placement may differ slightly). `@{...}` text expression evaluation is not run (deviation, noted in code). `OpenFile` records the name only — output is kept in memory (`output()`/`into_output()`). |
| `common/plotters/common_plot_functions.cpp` | `plotter.rs` | `GetDefaultPlotExtension` ported. `PlotDrawingSheet` omitted (needs DS_* drawing-sheet item classes, out of scope for this crate). |
| `common/plotters/GERBER_plotter.cpp` + `plotter_gerber.h` + `gbr_plotter_apertures.h` + `gbr_plotter_aperture_macros.h` | `gerber_plotter.rs` | Ported: viewport/format (`SetGerberCoordinatesFormat`), header (FS/MO/LPD/G01/aperture-list marker), work-file splice in `EndPlot`, `emitDcode`, `selectAperture`/`GetOrCreateAperture` (size and corner-list variants, with the 2-IU `polyCompare` tolerance), `writeApertureList` (all aperture types incl. AM_ROUND_RECT corner math, AM_ROT_RECT, OUTLINE4P..8P, AM_ROTATED_OVAL, regular polys, FreePoly), `APER_MACRO_FREEPOLY(_LIST)`, all AM header strings byte-for-byte, `PenTo`, `Rect`, `Circle`, `Arc` (short-arc polyline fallback + G75/G02/G03 quadrant emission), `plotArc` (both overloads incl. SHAPE_ARC device-space CW/CCW determination), `PlotPoly` (vec + chain with arcs, G36/G37 regions), `PlotGerberRegion`, `PlotPolyAsRegion`, `plotRoundRectAsRegion`, Thick* + FilledCircle with net attributes, all `FlashPad*` incl. `FlashPadChamferRoundRect`, `FlashRegularPolygon`, `Text`/`PlotText`, `SetLayerPolarity`, `Start/EndBlock`, `ClearAllAttributes`, `formatNetAttribute`/`clearNetAttribute` (including the C++ dictionary-wipe-after-store quirk, kept bug-for-bug). `m_gerberDisableApertMacros` paths included. Temp-file plumbing replaced by an in-memory work buffer (same splice semantics). |
| `common/gbr_metadata.cpp` + `gbr_metadata.h` + `gbr_netlist_metadata.h` | `gbr_metadata.rs` | Ported: `GBR_APERTURE_METADATA::FormatAttribute` (all 31 attributes), `GBR_DATA_FIELD`, `GBR_NETLIST_METADATA`, `GBR_METADATA`, `FormatNetAttribute` (TO.P/TO.N/TO.C dictionary diffing incl. `m_TryKeepPreviousAttributes`), `ConvertNotAllowedCharsInGerber`, `FormatStringToGerber`, `GbrMakeProjectGUIDfromString` (validated byte-for-byte against kicad-cli). `GbrMakeCreationDateAttributeString` and `GBR_CMP_PNP_METADATA` omitted (caller-side helpers for job/placement files). `FormatStringFromGerber` (reader direction) omitted. |
| `common/plotters/SVG_plotter.cpp` | `svg_plotter.rs` | Ported: header/DOCTYPE/viewBox emission, `XmlEsc`, `setSVGPlotStyle` (fill/opacity/stroke style incl. the m_precision width formatting and the dasharray variants with their `{:f}` vs precision formatting quirks), `SetSvgCoordinatesFormat`, `emitSetRGBColor`, `SetDash`, `Rect` (incl. zero-size→line workaround and the 6-decimal `{:f}` rect numbers), `Circle` (small-diameter fill switch), `Arc` (mirror/flag handling), `BezierCurve` (native path C command), `PlotPoly` (evenodd fill rule), `PenTo` path emission, `StartLayer`/`EndLayer`, `Text` (hidden zero-opacity searchable text + stroked text group with `<desc>`), `PlotText`. `PlotImage` omitted (wxImage/PNG encoding). |
| `common/plotters/PS_plotter.cpp` (`PS_PLOTTER`) | `ps_plotter.rs` | Ported: DSC prologue (byte-for-byte PSMacro), BoundingBox/DocumentMedia/Orientation, landscape rototranslate, scale adjust, `SetCurrentLineWidth`, `emitSetRGBColor` (%.3g), `SetDash`, `Rect` (incl. rounded-corner SHAPE_RECT path), `Circle`, `Arc` (device-angle ordering incl. the mirror^direction swap), `PlotPoly` (vec + chain), `PenTo`, `Text`/`PlotText` (phantom + stroked). `PlotImage` omitted. |
| `common/plotters/PS_plotter.cpp` (`PSLIKE_PLOTTER`) | `pslike.rs` | Ported: `SetColor` color/negative/B&W logic, `FlashPadCircle/Oval/Rect/RoundRect/Custom/Trapez`, `FlashRegularPolygon` (no-op), `encodeStringForPlotter`, `getFillId`. **Omitted:** `computeTextParameters`, `returnPostscriptTextWidth` and the 4×256 Helvetica AFM width tables — they are only used for native (non-stroked) PS/PDF text, which is not ported (all text output is stroked). |
| `common/plotters/DXF_plotter.cpp` + `plotter_dxf.h` | `dxf_plotter.rs`, `dxf_colors.rs` | Ported: full AC1018 skeleton (`StartPlot` HEADER/TABLES/APPID/LTYPE/STYLE/LAYER/VPORT/VIEW/UCS/DIMSTYLE/BLOCK_RECORD/BLOCKS/ENTITIES, `writeObjectsSection` with dictionaries/placeholders/layouts), handle allocation (`nextHandle`/`emitEntityHandle`/`emitSymbolTableHeader`), both 249-entry color tables (generated from the C++ source), `FindNearestLegacyColor`, `GetCurrentLayerName`, `SetUnits`, `formatCoord` (16-digit trailing-zero-trim), `SetColor`/`SetDash`, `Rect` (incl. POINT degenerate + rounded-corner), `Circle` (CIRCLE / filled POLYLINE+VERTEX+SEQEND), `PlotPoly` (vec incl. the thick-outline BooleanAdd/Fracture merge; chain incl. arc approximation via `arcPts`), `PenTo` LINE entities with linetype, `Arc`, sketch/filled `ThickSegment/Arc/Rect/Circle/Poly`, `FilledCircle`, all `FlashPad*`, and the R12-style TEXT emission (`plotOneLineOfText` with `%%o`/`%%O` overbar conversion, oblique 15°, KICAD/KICADB/KICADI/KICADBI styles, mirroring flag 72/73 alignment codes) with the native/stroked dispatch in `Text`/`PlotText` (non-ASCII, multiline and ^{}/_{} fall back to strokes). |
| `common/plotters/PDF_plotter.cpp` + `plotters_pslike.h` (`PDF_PLOTTER`) | `pdf_plotter.rs` | Ported: hand-written PDF objects — xref table, `startPdfObject`/`closePdfObject`, `startPdfStream`/`closePdfStream` (zlib via flate2, like wxZlibOutputStream/wxZLIB_ZLIB), `StartPage`/`ClosePage` (page dict, MediaBox, deferred /Length, default CTM line), multi-page support, `encodeStringForPlotter` (ASCII7 vs UTF-16BE), `encodeDoubleForPlotter`, `SetCurrentLineWidth`, `emitSetRGBColor` (rg/RG), `SetDash`, `Rect` (zero-size, thick→polygon and rounded-corner branches), `Circle` (0.551784 bezier approximation), `Arc`/`arcPath` polygonization, `PlotPoly` (vec + chain with reversed arc paths), `PenTo`, `HyperlinkBox` → /Link /URI (and `#page` → internal /Dest, NOP action when missing), `Bookmark` → outline tree (`addOutlineNode`/`emitOutline(Node)`/`emitGoToAction` Fit/FitR), info dict, catalog, byte-exact xref/trailer. **Omitted/stubbed:** native text (PDF_STROKE_FONT/PDF_OUTLINE_FONT embedding — `Text`/`PlotText` fall back to stroked text, i.e. `PLOT_TEXT_MODE::STROKE` behaviour; the font/XObject resource dictionaries are emitted empty), `PlotImage` (image XObjects/SMask), `HyperlinkMenu` (JavaScript popup annotations; the static `ShM` /Names JavaScript object is still emitted so the catalog stays valid), 3D model embedding (`Plot3DModel`, `CreateC2WMatrixFromAngles`), `ADVANCED_CFG` debug (uncompressed) mode. |
| `common/plotters/pdf_stroke_font.cpp/.h`, `pdf_outline_font.cpp/.h` | — | Deliberately omitted (native PDF text); stroked text is used instead. |
| `common/plotters/PNG_plotter.cpp`, `plotter_png.h` | — | Deliberately omitted (raster output via wxImage; out of scope per task). |
| `common/page_info.cpp` + `include/page_info.h` | `page_info.rs` | Minimal port: standard page size table (sizes in mils, KiROUND'd from mm), `SetType` (enum + case-insensitive string), portrait handling, `GetSizeMils`/`GetWidth/HeightMils`/IU accessors, `IsCustom`. `Format()` (s-expr output), margins and the static user-size mutators omitted. |
| `libs/kimath/src/convert_basic_shapes_to_polygon.cpp` (subset) | `convert_shapes.rs` | `TransformCircleToPolygon` (chain + polyset), `TransformOvalToPolygon`, `CornerListToPolygon`, `CornerListRemoveDuplicates`, `TransformRoundChamferedRectToPolygon` ported (needed by the round-rect/chamfer/oval pad fallbacks). `TransformTrapezoidToPolygon`, `TransformArcToPolygon`, `TransformRingToPolygon`, `ConvertArcToPolyline` omitted (not used by the plotters). |
| `common/render_settings.cpp` (subset) | `types.rs` | `GetDashLength`/`GetDotLength`/`GetGapLength` with the ISO 128-2 ratios and the active `correction = 1.0` branch; `GetDefaultPenWidth`, `GetLayerColor` substitute. |
| `common/callback_gal.cpp` + `common/font/font.cpp` `FONT::Draw` path | `plotter.rs::draw_text_with_font` | The stroke/outline glyph dispatch of `CALLBACK_GAL::DrawGlyph` plus `FONT::Draw`/`drawSingleLineText` line layout, implemented on top of kicad-font's `Font::get_line_positions` / `draw_markup`. |

## Semantic deviations

- **Output model:** plotters write to in-memory buffers; `open_file()` only
  records the filename (used in SVG/PDF headers). The Gerber temp work file
  and the PDF stream work file are in-memory buffers with the same splice /
  compress-then-write semantics.
- **Dates:** `wxDateTime`/`ctime` are replaced by a clock-free civil-date
  conversion (UTC). The PS `%%CreationDate` uses ctime layout, gerber/SVG use
  ISO-8601, PDF uses `D:Y:M:D:H:M:S` — formats match, time zone is UTC
  instead of local.
- **BezierCurve fallback** uses adaptive de Casteljau subdivision rather than
  `BEZIER_POLY::GetPoly`; same tolerance parameter, slightly different
  vertex placement. (SVG overrides it with the native `C` path command, as in
  C++.)
- `PLOTTER::Text`/`PlotText` do not run the `@{...}` `EXPRESSION_EVALUATOR`.
- Gerber `plotArc(SHAPE_ARC)` rounds device coordinates with KiROUND before
  building the device-space SHAPE_ARC used for the CW/CCW decision (the C++
  VECTOR2D→VECTOR2I conversion does the same rounding).
- `GbrApertureAttrib` is a plain enum; custom "Other" attributes carry their
  string in `GBR_APERTURE_METADATA`/`Aperture::custom_attribute` like C++.
- DXF `ThickPoly` sketch mode calls inflate/deflate with
  `CornerStrategy::RoundAllCorners` (same as `CORNER_STRATEGY::ROUND_ALL_CORNERS`).
- `wxCHECK`/`wxASSERT` guards are kept as silent early-returns.

## Verification

- Unit tests in-module (formatting `%g`, gbr metadata, page sizes,
  convert-shapes, PS string encoding, PDF encoders) plus integration tests:
  - `tests/transform.rs` — hand-traced device-transform values citing
    `plotter.cpp:93-128`, per-format viewport scales, proptest invariants
    (affine, mirror involution).
  - `tests/gerber.rs` — emission asserts for every flashed pad shape,
    aperture dedup, X2 TA/TO attributes, G36/G37 regions, G75/G02/G03 arc
    quadrant handling, polarity, insta snapshot, and a full synthetic plot
    re-parsed with `gerber_parser` (0 parse errors, aperture count match,
    FS/MO round-trip).
  - `tests/oracle_kicad_cli.rs` — runs C++ `kicad-cli pcb export gerbers` on
    `qa/data/pcbnew/footprints_load_save.kicad_pcb` and asserts byte-level
    equality of header lines, aperture-definition blocks
    (`%TA…%ADD10R,2.000000X2.000000*%…%TD*%`), flash records
    (`D10*` + `%TO.P,REF**,1*%` + `X100000000Y-100000000D03*`) and
    the ProjectId GUID algorithm.
  - `tests/svg.rs` — roxmltree re-parse (DTD allowed), structure + numeric
    precision (4-digit mantissa, `{:f}` rect numbers), arc flags, text nodes,
    XML escaping.
  - `tests/pdf.rs` — lopdf parse: page tree, decoded Flate content stream
    operators, MediaBox, Info/Root, /Link URI annotation, /Outlines,
    multi-page.
  - `tests/ps_dxf.rs` — insta golden snapshots of full PS and DXF plots
    (PS date scrubbed), DXF TEXT entity field checks, PS pen-model emission.

## wasm32

Compiles for `wasm32-unknown-unknown`. `format.rs::unix_now()` is cfg-gated:
native uses `std::time::SystemTime`; on wasm32 (no wall clock —
`SystemTime::now()` would panic at runtime) it returns the Unix epoch, so plot
creation-date headers are deterministic. See docs/wasm-io-audit.md.
