//! Ports of the save-side halves of the applicable C++ qa tests
//! (`qa/tests/eeschema/…`); each test cites its C++ source.

use kicad_math::vector2d::Vector2I;
use kicad_sch::sch_io_kicad_sexpr_lib_cache::{load_symbol_lib, save_loaded_symbol_lib};
use kicad_sch::{
    save_schematic_to_string, FieldParentKind, FieldT, SchDirectiveLabel, SchField,
    SchIoKicadSexprParser, SchItem, SchematicFile,
};

/// Build the synthetic library of `test_symbol_library_parse_error.cpp`
/// (`CreateValidLibrary`).
fn valid_library(symbol_count: usize) -> String {
    let mut s = String::new();
    s.push_str(
        "(kicad_symbol_lib (version 20231120) (generator \"kicad_symbol_editor\")\n  \
         (generator_version \"8.0\")\n",
    );

    for i in 1..=symbol_count {
        s.push_str(&format!(
            "  (symbol \"Symbol_{i}\"\n    (exclude_from_sim no) (in_bom yes) (on_board yes)\n    \
             (duplicate_pin_numbers_are_jumpers no)\n    \
             (property \"Reference\" \"U\" (at 0 0 0)\n      (effects (font (size 1.27 1.27)))\n    )\n    \
             (property \"Value\" \"Symbol_{i}\" (at 0 2.54 0)\n      (effects (font (size 1.27 1.27)))\n    )\n    \
             (property \"Footprint\" \"\" (at 0 0 0)\n      (effects (font (size 1.27 1.27)) hide)\n    )\n    \
             (property \"Datasheet\" \"\" (at 0 0 0)\n      (effects (font (size 1.27 1.27)) hide)\n    )\n    \
             (property \"Description\" \"Test symbol {i}\" (at 0 0 0)\n      (effects (font (size 1.27 1.27)) hide)\n    )\n    \
             (symbol \"Symbol_{i}_1_1\"\n      (rectangle (start -2.54 2.54) (end 2.54 -2.54)\n        \
             (stroke (width 0.254) (type default))\n        (fill (type background))\n      )\n    )\n  )\n",
        ));
    }

    s.push_str(")\n");
    s
}

/// `CorruptLibraryAfterSymbol` — insert garbage in the symbol following
/// `aSymbolNumber`.
fn corrupt_library_after_symbol(content: &str, symbol_number: usize) -> String {
    let mut content = content.to_owned();
    let search_for = format!("Symbol_{symbol_number}_1_1");

    if let Some(pos) = content.find(&search_for) {
        let next = format!("  (symbol \"Symbol_{}", symbol_number + 1);
        if let Some(pos) = content[pos..].find(&next).map(|p| p + pos) {
            content.insert_str(pos + 10, "CORRUPT_DATA_HERE{{{invalid}}}syntax###");
        }
    }

    content
}

/// Ported from `test_symbol_library_parse_error.cpp` —
/// `SaveAfterParseErrorIsPrevented`: the save path is blocked when the
/// library loaded with parse errors (issue #22241).
#[test]
fn save_after_parse_error_is_prevented() {
    let content = corrupt_library_after_symbol(&valid_library(5), 2);

    // The load recovers (warnings record the parse error); only the
    // corrupt symbol is missing.
    let lib = load_symbol_lib(content.as_bytes(), "corrupt.kicad_sym").unwrap();
    assert!(lib.has_parse_error());
    assert_eq!(lib.file.symbols.len(), 4); // 4 symbols loaded

    // The save must be refused.
    let err = save_loaded_symbol_lib(&lib, "corrupt.kicad_sym").unwrap_err();
    assert!(err.to_string().contains("parse error"));
}

/// Ported from `test_symbol_library_parse_error.cpp` —
/// `CacheTracksParseErrorState` (save-relevant half): a valid library has
/// no parse error and saves fine.
#[test]
fn cache_tracks_parse_error_state() {
    let content = valid_library(3);
    let lib = load_symbol_lib(content.as_bytes(), "valid.kicad_sym").unwrap();
    assert!(!lib.has_parse_error());

    let saved = save_loaded_symbol_lib(&lib, "valid.kicad_sym").unwrap();
    for i in 1..=3 {
        assert!(saved.contains(&format!("(symbol \"Symbol_{i}\"")));
    }

    // The corrupt library flags the error.
    let corrupt = corrupt_library_after_symbol(&valid_library(3), 1);
    let lib = load_symbol_lib(corrupt.as_bytes(), "corrupt.kicad_sym").unwrap();
    assert!(lib.has_parse_error());
}

/// Ported from `test_issue24403_directive_label_i18n.cpp` —
/// `CanonicalNetclassEmittedForTranslatedFieldName`: a directive label
/// carrying a translated net-class field name must serialize the canonical
/// "Netclass" token.
#[test]
fn canonical_netclass_emitted_for_translated_field_name() {
    let mut label = SchDirectiveLabel::new(Vector2I::new(0, 0));

    // AddDirectiveLabel( "Netzklasse", "HighSpeed" ): the field arrives
    // with the translated name (the canonical-name mapping happens in
    // GetCanonicalName / the writer).
    let mut field = SchField::new(FieldParentKind::Label, FieldT::User, "Netzklasse");
    field.set_text("HighSpeed");
    field.ordinal = label.label.next_field_ordinal();
    label.label.fields.push(field);

    let mut file = SchematicFile::default();
    file.items.push(SchItem::DirectiveLabel(label));

    let contents = save_schematic_to_string(&file);

    assert!(
        contents.contains("\"Netclass\""),
        "Saved schematic must contain canonical \"Netclass\" token"
    );
    assert!(
        !contents.contains("\"Netzklasse\""),
        "Saved schematic must not contain translated \"Netzklasse\" token"
    );
    assert!(
        contents.contains("HighSpeed"),
        "Saved schematic must preserve the net class value"
    );
}

/// Ported from `test_issue24403_directive_label_i18n.cpp` —
/// `TranslatedFieldNameRoundTripsAsCanonical` (save half): a file written
/// with the legacy translated form re-serializes canonically.
#[test]
fn translated_field_name_round_trips_as_canonical() {
    let body = "(kicad_sch (version 20260512) (generator \"qa_test\") (generator_version \"9.99\")\n  \
                (paper \"A4\")\n  (lib_symbols)\n  \
                (directive_label \"\" (length 2.54) (shape round)\n    (at 0 0 0)\n    \
                (effects (font (size 1.27 1.27)) (justify left bottom))\n    \
                (uuid \"00000000-0000-0000-0000-000000024403\")\n    \
                (property  \"Netzklasse\" \"HighSpeed\" (at 0 -1 0)\n      \
                (effects (font (size 1.27 1.27)) (justify left bottom))\n    )\n  )\n  \
                (sheet_instances (path \"/\" (page \"1\")))\n)\n";

    let mut parser = SchIoKicadSexprParser::new(body.as_bytes(), "issue24403.kicad_sch");
    let file = parser.parse_schematic().unwrap();

    let contents = save_schematic_to_string(&file);

    assert!(contents.contains("\"Netclass\""));
    assert!(!contents.contains("\"Netzklasse\""));
    assert!(contents.contains("HighSpeed"));
}

/// Spiritual port of `test_save_load_schematic.cpp` —
/// `TestSaveLoadSimpleSchematic` (the parts that exist without a live
/// SCHEMATIC): a default schematic with a directive label saves and
/// reloads with its identity preserved.
#[test]
fn save_load_simple_schematic() {
    let mut file = SchematicFile::default();
    let label = SchDirectiveLabel::new(Vector2I::new(2540, 2540));
    file.items.push(SchItem::DirectiveLabel(label));

    let saved = save_schematic_to_string(&file);

    let mut parser = SchIoKicadSexprParser::new(saved.as_bytes(), "roundtrip.kicad_sch");
    let reloaded = parser.parse_schematic().unwrap();

    assert_eq!(reloaded.uuid, file.uuid);
    assert_eq!(reloaded.paper, file.paper);
    assert_eq!(reloaded.items.len(), 1);
    assert!(matches!(reloaded.items[0], SchItem::DirectiveLabel(_)));

    // And the resave is a byte fixpoint.
    assert_eq!(save_schematic_to_string(&reloaded), saved);
}
