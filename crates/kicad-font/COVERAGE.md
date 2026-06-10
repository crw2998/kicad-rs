# kicad-font coverage

C++ source of truth: `/root/workspace/kicad` (master). Rust modules map to C++ files.

## Ported

| C++ source | Class / function | Rust | Status |
|---|---|---|---|
| `common/newstroke_font.cpp` | `newstroke_font[]`, `newstroke_font_bufsize` | `src/newstroke.rs` + `data/newstroke_data.txt` | **Ported (converted, not hand-copied).** `tools/gen_newstroke.py` parses the generated C array and emits a `'\n'`-separated blob in the original 'R'-offset encoding. Verified against a C oracle compiled from the original `.cpp`: glyph count 65487, FNV-1a `0xb266b7d17fc469a6` (both checked again at test time). |
| `include/font/glyph.h`, `common/font/glyph.cpp` | `GLYPH`, `STROKE_GLYPH` (`AddPoint`/`RaisePen`/`Finalize`/`Transform`/`Move`/bbox) | `src/glyph.rs` (`Glyph` enum, `StrokeGlyph`) | **Ported.** `GLYPH` base class is an enum; `m_isHover` kept. |
| `include/font/glyph.h`, `common/font/glyph.cpp` | `OUTLINE_GLYPH` | `src/glyph.rs` (`OutlineGlyph`) | **Partial.** Data shell (`SHAPE_POLY_SET` + bbox) only; triangulation caching (`CacheTriangulation`, `Triangulate`, `GetTriangulationData`) deliberately omitted — rendering concern, belongs with the future outline-font/GAL work. |
| `include/font/font_metrics.h` | `METRICS` (1.68 / 1.23 / -0.16 + getters) | `src/font_metrics.rs` | **Ported.** |
| `include/font/text_attributes.h`, `common/font/text_attributes.cpp` | alignment enums, `GetFlippedAlignment`, `ToHAlignment`, `TEXT_ATTRIBUTES` + `Compare` | `src/text_attributes.rs` | **Ported** with deviations: `m_Font` (pointer) is represented by `font_name: String` (what `Compare` actually uses); `m_Color` (`KIGFX::COLOR4D`) omitted (colors not ported), so the color step of `Compare` is skipped; `std::hash` specialization omitted. |
| `include/font/stroke_font.h`, `common/font/stroke_font.cpp` | `STROKE_FONT`: `LoadFont`, `loadNewStrokeFont` ('R'-offset decode, `STROKE_FONT_SCALE` 1/21, `FONT_OFFSET` -8, `buildGlyphBoundingBox`), `GetInterline` (LEGACY_FACTOR 0.9583), `GetTextAsGlyphs` (tabs, spaces, `?` fallback, italic `ITALIC_TILT`, sub/superscript 0.8 / 0.35 / 0.15, `INTER_CHAR` 0.2, mirror/rotate via `STROKE_GLYPH::Transform`), `GetGlyphCount`/`GetGlyph`/`GetGlyphBoundingBox` | `src/stroke_font.rs` | **Ported.** Global glyph cache (`g_defaultFontGlyphs` + mutex) is a `OnceLock`. Int/double conversion truncations mirrored and commented (`NOTE(kicad parity)`). |
| `include/font/font.h`, `common/font/font.cpp` | `TEXT_STYLE`, `ITALIC_TILT`, `IsBold/IsItalic/IsSuperscript/IsSubscript`, `FONT::IsStroke(name)`, `linesCount`, `getLinePositions` (interline, 1.17 fudge, /1.52 and *0.052 stroke fudges, H/V alignment offsets), free `drawMarkup` (style propagation, overbar/underline bars, bbox merge), `FONT::drawMarkup`, `boundingBoxSingleLine`, `StringBoundaryLimits` (1.5 × thickness stroke inflate), free `wordbreakMarkup` (incl. the inside-markup verbatim path), `FONT::wordbreakMarkup`, `LinebreakText` | `src/font.rs` (`Font` trait + helpers) | **Ported.** `wxStringSplit` and `wxStringTokenizer(wxTOKEN_RET_DELIMS)` re-implemented (`wx_string_split`, private `tokenize_ret_delims`). |
| `include/font/font.h`, `common/font/font.cpp` | `FONT::Draw`, `drawSingleLineText`, `GetFont`/`getDefaultFont` font cache, `MARKUP_CACHE` | — | **Deliberately omitted.** `Draw`/`drawSingleLineText` need `KIGFX::GAL`; the font cache needs `OUTLINE_FONT`; the markup LRU cache is a pure performance optimization (parse results are identical without it). URL hover / `aActiveUrl` handling in `drawMarkup` omitted with them (mouse-position hit-testing is a UI concern; `Glyph::set_is_hover` exists). |
| `include/markup_parser.h`, `common/markup_parser.cpp` | PEGTL grammar (`anyString`, `anyStringWithinBraces`, `escapeSequence`, `url`, `subscript`/`superscript`/`overbar`, `grammar`), `NODE`, `MARKUP_PARSER::Parse` | `src/markup_parser.rs` | **Ported** as a hand-rolled recursive-descent parser producing the same node tree, including PEGTL backtracking behavior (unterminated markup falls back into plain text), `escapeSequence` (`{identifier}` passes through inside braces), URL nodes, and `parse_tree::discard_empty` (childless markup nodes dropped). `Parse` returning `nullptr` on invalid UTF-8 cannot occur with `&str` input, so `parse()` is total. |
| `include/gr_text.h`, `common/gr_text.cpp` | `GetPenSizeForBold/DemiBold/Normal` (int + size overloads), `ClampTextPenSize` (int/float/VECTOR2I), `InferBold`, `GetKnockoutTextMargin` | `src/gr_text.rs` | **Ported.** `GRTextWidth`/`GRPrintText` omitted (wxDC/GAL rendering + text-eval dependency). |
| `include/font/outline_font.h`, `common/font/outline_font.cpp`, `common/font/outline_decomposer.*`, `common/font/fontconfig.cpp` | `OUTLINE_FONT`, FreeType/HarfBuzz, fontconfig | — | **Deliberately omitted (per task).** The `Font` trait (`name/is_stroke/is_outline/get_interline/get_text_as_glyphs` + provided layout methods) is the slot-in point; `Glyph::Outline(OutlineGlyph)` already exists. |
| `common/font/version_info.cpp` | `VERSION_INFO` | — | Omitted (FreeType/HarfBuzz version strings). |

## Semantic deviations

- `TEXT_ATTRIBUTES`: see above (`font_name` instead of `FONT*`, no `m_Color`).
- `FONT::IsStroke(const wxString&)` accepts the *untranslated* `"Default Font"` only (the C++ compares against the translated `_( "Default Font" )`).
- C++ `int op= double` truncation-toward-zero sites are mirrored with `as i32` (which saturates instead of UB on overflow); marked `NOTE(kicad parity)`.
- `getLinePositions` hits `wxFAIL_MSG` for `INDETERMINATE` alignment in debug C++; release behavior (no offset applied) is mirrored.
- No markup parse-tree cache; results are identical, just re-parsed.

## Tests

- `tests/markup_parser.rs` ← `qa/tests/common/test_markup_parser.cpp` (`Parse` — all 9 cases; `OverbarMultipleSpacesWidth` — all 7 linebreak cases + space width checks) plus PEGTL edge cases (empty braces, nesting, escape sequences, URLs).
- `tests/stroke_font.rs` ← `qa/tests/common/test_kicad_stroke_font.cpp` (`TabCheck` — all 5 cases), glyph-count check vs `newstroke_font_bufsize`, spot-check of 'A', '0', '~', '?' polylines against an independent in-test decoder, space-glyph and unknown-font checks.
- `tests/text_attributes.rs` ← `qa/tests/common/test_text_attributes.cpp` (`Compare`, minus hash/color steps).
- `tests/metrics_golden.rs` — `StringBoundaryLimits` / `getLinePositions` / interline / pen-size goldens, derived independently with `tools/derive_goldens.py` (C++ line citations in the file header).
- `tests/proptests.rs` — markup parser totality on arbitrary strings (plain + operator-dense), strict monotone cursor advance for printable ASCII, bbox/cursor consistency.
- `src/newstroke.rs` unit tests — glyph count and FNV-1a hash vs the C oracle.

`test_outline_font.cpp`, `test_eda_text.cpp`, `test_expand_text_vars.cpp`, `test_text_var_dependency.cpp` not ported (outline font / `EDA_TEXT` / text-var layers outside this crate).

## Generator / verification tooling

- `tools/gen_newstroke.py` — one-shot converter `newstroke_font.cpp` → `data/newstroke_data.txt`.
- `tools/derive_goldens.py` — independent (Python double-precision) re-derivation of every golden constant used in `tests/metrics_golden.rs`.
- C oracle used during conversion (glyph count + hash): a 30-line C `main` compiled with gcc against the original `newstroke_font.cpp`; its outputs are baked into the tests.
