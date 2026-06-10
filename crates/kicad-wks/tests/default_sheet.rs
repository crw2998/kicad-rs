//! Tests around the built-in default / empty drawing sheets
//! (`drawing_sheet_default_description.cpp`) and the writer.
//!
//! The "default layout exposes the title-block text variables" test is
//! adapted from `qa/tests/common/test_drawing_sheet_reactive.cpp`
//! (`CollectKeysFindsTitleBlockSources`): the C++ test collects text-var
//! keys through the view proxy; here we scan the parsed `tbtext` items
//! directly.

use kicad_wks::ds_data_item::DsItemKind;
use kicad_wks::{DsDataModel, WksError};

fn parse_strict(input: &str, source: &str) -> Result<DsDataModel, WksError> {
    let mut model = DsDataModel::new();
    model.parse_layout_bytes(input.as_bytes(), source, false)?;
    Ok(model)
}

/// Clear the fields that legitimately differ between a parse of an old file
/// and a parse of its re-serialization (the file format version is bumped
/// to `SEXPR_WORKSHEET_FILE_VERSION` on write).
fn normalized(mut model: DsDataModel) -> DsDataModel {
    model.file_format_version_at_load = 0;
    model
}

#[test]
fn default_layout_parses() {
    let model = parse_strict(DsDataModel::default_layout(), "default page").unwrap();

    assert_eq!(model.file_format_version_at_load, 20210606);
    assert!(model.allow_void_list);
    assert_eq!(model.default_line_width, 0.15);
    assert_eq!(model.default_text_thickness, 0.15);
    assert_eq!(model.default_text_size.x, 1.5);
    assert_eq!(model.default_text_size.y, 1.5);
    assert_eq!(model.left_margin, 10.0);
    assert_eq!(model.right_margin, 10.0);
    assert_eq!(model.top_margin, 10.0);
    assert_eq!(model.bottom_margin, 10.0);

    // 29 items in the default description (count of rect/line/tbtext lines).
    assert_eq!(model.count(), 29);
}

#[test]
fn default_layout_via_set_default_layout() {
    let mut model = DsDataModel::new();
    model.set_default_layout();
    assert_eq!(model.count(), 29);

    let mut model2 = DsDataModel::new();
    model2.set_page_layout(DsDataModel::default_layout(), false);
    assert_eq!(model, model2);
}

#[test]
fn empty_layout_parses() {
    let model = parse_strict(DsDataModel::empty_layout(), "empty page").unwrap();

    // The empty layout holds a single zero-length line.
    assert_eq!(model.count(), 1);
    assert!(matches!(model.items[0].kind, DsItemKind::Segment));
    assert_eq!(model.items[0].name, "segm1:Line");
}

#[test]
fn default_layout_reserialization_is_stable() {
    let model = parse_strict(DsDataModel::default_layout(), "default page").unwrap();

    // Compact (SaveInString) round trip.
    let w1 = model.save_in_string();
    let model2 = parse_strict(&w1, "round1").unwrap();
    assert_eq!(normalized(model.clone()), normalized(model2.clone()));

    let w2 = model2.save_in_string();
    assert_eq!(w1, w2, "SaveInString fixpoint");

    // Prettified (Save to file) round trip.
    let f1 = model.save_file_string();
    let model3 = parse_strict(&f1, "round2").unwrap();
    assert_eq!(normalized(model.clone()), normalized(model3.clone()));

    let f2 = model3.save_file_string();
    assert_eq!(f1, f2, "Save (file) fixpoint");
}

#[test]
fn empty_layout_reserialization_is_stable() {
    let model = parse_strict(DsDataModel::empty_layout(), "empty page").unwrap();

    let f1 = model.save_file_string();
    let model2 = parse_strict(&f1, "round").unwrap();
    assert_eq!(normalized(model.clone()), normalized(model2.clone()));
    assert_eq!(f1, model2.save_file_string());
}

/// Adapted from `qa/tests/common/test_drawing_sheet_reactive.cpp`
/// (`CollectKeysFindsTitleBlockSources`): the default drawing sheet always
/// surfaces at least the REVISION / TITLE / COMPANY title-block variables.
#[test]
fn default_layout_exposes_title_block_text_vars() {
    let mut model = DsDataModel::new();
    model.set_default_layout();

    let has_var = |name: &str| {
        model.items.iter().any(|item| match &item.kind {
            DsItemKind::Text(text) => text.text_base.contains(&format!("${{{name}}}")),
            _ => false,
        })
    };

    assert!(has_var("REVISION"));
    assert!(has_var("TITLE"));
    assert!(has_var("COMPANY"));
    assert!(has_var("ISSUE_DATE"));
    assert!(has_var("PAPER"));
    assert!(has_var("FILENAME"));
    assert!(has_var("SHEETPATH"));
    assert!(has_var("COMMENT1"));
    assert!(has_var("COMMENT4"));
}

#[test]
fn future_format_version_is_rejected_at_setup() {
    let input = "(kicad_wks (version 99999999) (generator \"pl_editor\") \
                 (generator_version \"99.0\") (setup (linewidth 0.15)))";
    let err = parse_strict(input, "future").unwrap_err();

    assert_eq!(
        err,
        WksError::FutureFormat {
            required_version: "99999999".to_string(),
            generator_version: "99.0".to_string(),
        }
    );
}

#[test]
fn future_format_version_without_setup_is_accepted() {
    // NOTE(kicad parity): the C++ only checks the version when a (setup ...)
    // section is encountered.
    let input = "(kicad_wks (version 99999999) (line (name \"\") (start 0 0) (end 1 1)))";
    let model = parse_strict(input, "future").unwrap();
    assert_eq!(model.count(), 1);
}
