//! Parser regression tests for bugs found against the corpus, plus ports of
//! the applicable C++ qa parser tests (each test cites its C++ source).

use kicad_eda::stroke_params::LineStyle;
use kicad_math::vector2d::Vector2I;
use kicad_sch::sch_io_kicad_sexpr_lib_cache::load_symbol_lib;
use kicad_sch::sch_field::is_netclass_label_field_name;
use kicad_sch::{SchIoKicadSexprParser, SchItem, SchLine, SchematicFile};

fn parse_str(input: &str) -> Result<SchematicFile, kicad_sexpr::ki_exception::Error> {
    let mut parser = SchIoKicadSexprParser::new(input.as_bytes(), "test.kicad_sch");
    parser.parse_schematic()
}

fn parse_file(path: &str) -> SchematicFile {
    let bytes = std::fs::read(path).unwrap();
    let mut parser = SchIoKicadSexprParser::new(&bytes, path);
    parser.parse_schematic().unwrap()
}

fn find_line_by_uuid<'a>(file: &'a SchematicFile, uuid: &str) -> Option<&'a SchLine> {
    file.items.iter().find_map(|item| match item {
        SchItem::Line(line) if line.common.uuid.as_string() == uuid => Some(line),
        _ => None,
    })
}

/// Regression: a `(polyline …)` whose two points are identical must load as a
/// zero-length `SCH_LINE`, not be rejected as "too few points".
///
/// `SCH_SHAPE::AddPoint` (`eeschema/sch_shape.cpp:528`) appends with
/// `aAllowDuplication = true`, so `EDA_SHAPE::GetPointCount()` sees 2 points
/// and the `T_polyline` branch of `parseSchematic`
/// (`sch_io_kicad_sexpr_parser.cpp:2991`) converts the shape to a SCH_LINE.
/// An earlier Rust port used duplicate-dropping append, which collapsed the
/// two identical points to one and made these three corpus files fail:
/// - qa/data/eeschema/netlists/bus_connection/a2.kicad_sch:15
/// - qa/data/eeschema/issue24328/issue24328.kicad_sch:3063
/// - demos/jetson-agx-thor-baseboard/som_io.kicad_sch:20811
#[test]
fn degenerate_two_point_polyline_becomes_zero_length_line() {
    // Same shape as a2.kicad_sch:15 (version 20230221).
    let input = r#"(kicad_sch (version 20230221) (generator eeschema)
  (uuid 65d67cd4-61d3-4c2e-ab3f-57d073d8e5c5)
  (paper "A5")
  (lib_symbols)
  (polyline (pts (xy 94.615 55.88) (xy 94.615 55.88))
    (stroke (width 0) (type default))
    (uuid 300762f2-ee23-4493-a534-946205569afe)
  )
)
"#;

    let file = parse_str(input).unwrap();
    let line = find_line_by_uuid(&file, "300762f2-ee23-4493-a534-946205569afe")
        .expect("degenerate polyline should be converted to a SCH_LINE");

    // 94.615 mm × 10000 IU/mm.
    assert_eq!(line.start, Vector2I::new(946150, 558800));
    assert_eq!(line.end, line.start);
    assert!(line.is_graphic_line(), "converted line must be on LAYER_NOTES");
}

/// The three corpus files that exposed the degenerate-polyline bug must parse
/// and contain the zero-length line with the stroke/uuid from the file.
#[test]
fn degenerate_polylines_in_corpus_files() {
    // The corpus is the upstream KiCad tree (CONVENTIONS.md:
    // `/root/workspace/kicad`), outside this workspace and possibly absent.
    if !std::path::Path::new("/root/workspace/kicad/qa/data").is_dir() {
        eprintln!("C++ tree not available; skipping");
        return;
    }

    // qa/data/eeschema/netlists/bus_connection/a2.kicad_sch:15
    let a2 = parse_file("/root/workspace/kicad/qa/data/eeschema/netlists/bus_connection/a2.kicad_sch");
    let line = find_line_by_uuid(&a2, "300762f2-ee23-4493-a534-946205569afe").unwrap();
    assert_eq!(line.start, Vector2I::new(946150, 558800));
    assert_eq!(line.end, line.start);

    // qa/data/eeschema/issue24328/issue24328.kicad_sch:3063 — (xy 137.16
    // 279.4) twice, stroke type dash.
    let i24328 =
        parse_file("/root/workspace/kicad/qa/data/eeschema/issue24328/issue24328.kicad_sch");
    let line = find_line_by_uuid(&i24328, "a3f7ec51-d79c-48fd-abb9-471f9176bf31").unwrap();
    assert_eq!(line.start, Vector2I::new(1371600, 2794000));
    assert_eq!(line.end, line.start);
    assert_eq!(line.stroke.line_style, LineStyle::Dash);

    // demos/jetson-agx-thor-baseboard/som_io.kicad_sch:20811 — (xy 511.81
    // -13.97) twice.
    let som_io =
        parse_file("/root/workspace/kicad/demos/jetson-agx-thor-baseboard/som_io.kicad_sch");
    let line = find_line_by_uuid(&som_io, "f5b0ade1-1ee9-4096-aa05-88678ad500e2").unwrap();
    assert_eq!(line.start, Vector2I::new(5118100, -139700));
    assert_eq!(line.end, line.start);
}

/// A polyline with a single point still throws "Schematic polyline has too
/// few points" (`sch_io_kicad_sexpr_parser.cpp:3007`).
#[test]
fn single_point_polyline_is_rejected() {
    let input = r#"(kicad_sch (version 20230221) (generator eeschema)
  (uuid 65d67cd4-61d3-4c2e-ab3f-57d073d8e5c5)
  (paper "A4")
  (lib_symbols)
  (polyline (pts (xy 94.615 55.88))
    (stroke (width 0) (type default))
    (uuid 300762f2-ee23-4493-a534-946205569afe)
  )
)
"#;

    let err = parse_str(input).unwrap_err();
    assert!(
        err.to_string().contains("Schematic polyline has too few points"),
        "unexpected error: {err}"
    );
}

/// A polyline with more than 2 points stays a SCH_SHAPE
/// (`sch_io_kicad_sexpr_parser.cpp:3010`).
#[test]
fn three_point_polyline_stays_shape() {
    let input = r#"(kicad_sch (version 20230221) (generator eeschema)
  (uuid 65d67cd4-61d3-4c2e-ab3f-57d073d8e5c5)
  (paper "A4")
  (lib_symbols)
  (polyline (pts (xy 0 0) (xy 10 0) (xy 10 10))
    (stroke (width 0) (type default))
    (uuid 300762f2-ee23-4493-a534-946205569afe)
  )
)
"#;

    let file = parse_str(input).unwrap();
    let shapes = file
        .items
        .iter()
        .filter(|i| matches!(i, SchItem::Shape(_)))
        .count();
    assert_eq!(shapes, 1);
    assert!(find_line_by_uuid(&file, "300762f2-ee23-4493-a534-946205569afe").is_none());
}

/// Port of `TranslatedFieldNameRoundTripsAsCanonical` (load half) from
/// `qa/tests/eeschema/test_issue24403_directive_label_i18n.cpp`: a file
/// written by a non-English UI (German "Netzklasse") must be recognised as a
/// directive net class binding when loaded, with the field name normalised to
/// the canonical "Netclass" token.  (The save half is not ported — the Rust
/// crate has no writer.)
#[test]
fn issue24403_translated_netclass_field_name_loads_as_canonical() {
    let input = r#"(kicad_sch (version 20260512) (generator "qa_test") (generator_version "9.99")
  (paper "A4")
  (lib_symbols)
  (directive_label "" (length 2.54) (shape round)
    (at 0 0 0)
    (effects (font (size 1.27 1.27)) (justify left bottom))
    (uuid "00000000-0000-0000-0000-000000024403")
    (property  "Netzklasse" "HighSpeed" (at 0 -1 0)
      (effects (font (size 1.27 1.27)) (justify left bottom))
    )
  )
  (sheet_instances (path "/" (page "1")))
)
"#;

    let file = parse_str(input).unwrap();

    let mut directive_count = 0;
    let mut netclass_field_count = 0;

    for item in &file.items {
        if let SchItem::DirectiveLabel(directive) = item {
            directive_count += 1;

            for field in &directive.label.fields {
                if field.get_canonical_name() == "Netclass" {
                    netclass_field_count += 1;
                    assert_eq!(field.text.text, "HighSpeed");
                    // The in-memory name itself is normalised at parse time
                    // (sch_io_kicad_sexpr_parser.cpp:2379).
                    assert_eq!(field.name, "Netclass");
                }
            }
        }
    }

    assert_eq!(directive_count, 1);
    assert_eq!(netclass_field_count, 1);
}

/// Port of `IsNetclassLabelFieldNameRecognisesTranslations` from
/// `qa/tests/eeschema/test_issue24403_directive_label_i18n.cpp`.
#[test]
fn issue24403_is_netclass_label_field_name_recognises_translations() {
    assert!(is_netclass_label_field_name("Netclass"));
    assert!(is_netclass_label_field_name("Net Class"));
    assert!(is_netclass_label_field_name("Netzklasse"));
    assert!(is_netclass_label_field_name("Classe de xarxa"));
    assert!(is_netclass_label_field_name("Classe d'Equipot"));
    assert!(is_netclass_label_field_name("Clase de red"));
    assert!(is_netclass_label_field_name("网络类"));

    assert!(!is_netclass_label_field_name("Component Class"));
    assert!(!is_netclass_label_field_name("Reference"));
    assert!(!is_netclass_label_field_name(""));
}

/// Build the synthetic 5-symbol library from
/// `qa/tests/eeschema/test_symbol_library_parse_error.cpp`
/// (`CreateValidLibrary`).
fn make_valid_library(symbol_count: usize) -> String {
    let mut out = String::new();
    out.push_str("(kicad_symbol_lib (version 20231120) (generator \"kicad_symbol_editor\")\n");
    out.push_str("  (generator_version \"8.0\")\n");

    for i in 1..=symbol_count {
        out.push_str(&format!("  (symbol \"Symbol_{i}\"\n"));
        out.push_str("    (exclude_from_sim no) (in_bom yes) (on_board yes)\n");
        out.push_str("    (duplicate_pin_numbers_are_jumpers no)\n");
        out.push_str("    (property \"Reference\" \"U\" (at 0 0 0)\n");
        out.push_str("      (effects (font (size 1.27 1.27)))\n");
        out.push_str("    )\n");
        out.push_str(&format!("    (property \"Value\" \"Symbol_{i}\" (at 0 2.54 0)\n"));
        out.push_str("      (effects (font (size 1.27 1.27)))\n");
        out.push_str("    )\n");
        out.push_str("    (property \"Footprint\" \"\" (at 0 0 0)\n");
        out.push_str("      (effects (font (size 1.27 1.27)) hide)\n");
        out.push_str("    )\n");
        out.push_str("    (property \"Datasheet\" \"\" (at 0 0 0)\n");
        out.push_str("      (effects (font (size 1.27 1.27)) hide)\n");
        out.push_str("    )\n");
        out.push_str(&format!(
            "    (property \"Description\" \"Test symbol {i}\" (at 0 0 0)\n"
        ));
        out.push_str("      (effects (font (size 1.27 1.27)) hide)\n");
        out.push_str("    )\n");
        out.push_str(&format!("    (symbol \"Symbol_{i}_1_1\"\n"));
        out.push_str("      (rectangle (start -2.54 2.54) (end 2.54 -2.54)\n");
        out.push_str("        (stroke (width 0.254) (type default))\n");
        out.push_str("        (fill (type background))\n");
        out.push_str("      )\n");
        out.push_str("    )\n");
        out.push_str("  )\n");
    }

    out.push_str(")\n");
    out
}

/// `CorruptLibraryAfterSymbol` from the same C++ test: insert garbage into
/// the `(symbol "Symbol_<n+1>"` header so that symbol fails to parse.
fn corrupt_library_after_symbol(content: &str, symbol_number: usize) -> String {
    let search_for = format!("Symbol_{symbol_number}_1_1");
    let mut content = content.to_owned();

    if let Some(pos) = content.find(&search_for) {
        let next = format!("  (symbol \"Symbol_{}", symbol_number + 1);
        if let Some(pos) = content[pos..].find(&next).map(|p| p + pos) {
            content.insert_str(pos + 10, "CORRUPT_DATA_HERE{{{invalid}}}syntax###");
        }
    }

    content
}

/// Port of `ValidLibraryLoadsCompletely` from
/// `qa/tests/eeschema/test_symbol_library_parse_error.cpp`.
#[test]
fn valid_library_loads_completely() {
    let content = make_valid_library(5);
    let lib = load_symbol_lib(content.as_bytes(), "test_lib.kicad_sym").unwrap();

    assert!(!lib.has_parse_error());
    assert_eq!(lib.file.symbols.len(), 5);

    for i in 1..=5 {
        let name = format!("Symbol_{i}");
        assert!(
            lib.file.symbol(&name).is_some(),
            "Symbol {name} should be present"
        );
    }
}

/// Port of `ParseErrorSkipsCorruptSymbol` (and the load half of
/// `SaveAfterParseErrorIsPrevented` / `CacheTracksParseErrorState`) from
/// `qa/tests/eeschema/test_symbol_library_parse_error.cpp` (issue #22241):
/// a library with a corrupt symbol still loads every valid symbol, skipping
/// only the bad one, and the parse-error flag is set (the C++ cache uses it
/// to block saving).
#[test]
fn parse_error_skips_corrupt_symbol() {
    let symbol_count = 5;
    let corrupt_symbol = 3;

    let content = make_valid_library(symbol_count);
    let content = corrupt_library_after_symbol(&content, corrupt_symbol - 1);
    assert!(content.contains("CORRUPT_DATA_HERE"), "corruption must apply");

    let lib = load_symbol_lib(content.as_bytes(), "test_lib.kicad_sym").unwrap();

    // The C++ Load() throws an IO_ERROR to notify of the parse error; the
    // Rust port reports it through the warning list / parse-error flag.
    assert!(lib.has_parse_error());

    for i in 1..corrupt_symbol {
        let name = format!("Symbol_{i}");
        assert!(
            lib.file.symbol(&name).is_some(),
            "Symbol {name} should be present (before corrupt symbol)"
        );
    }

    assert!(
        lib.file.symbol(&format!("Symbol_{corrupt_symbol}")).is_none(),
        "Symbol_{corrupt_symbol} should NOT be present (corrupt symbol)"
    );

    for i in corrupt_symbol + 1..=symbol_count {
        let name = format!("Symbol_{i}");
        assert!(
            lib.file.symbol(&name).is_some(),
            "Symbol {name} should be present (after corrupt symbol, recovered)"
        );
    }

    assert_eq!(lib.file.symbols.len(), symbol_count - 1);
}
