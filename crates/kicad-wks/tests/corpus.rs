//! Corpus round-trip verification over every `.kicad_wks` file in the C++
//! tree (`/root/workspace/kicad`):
//!
//! - every file parses;
//! - `write(parse(f))` re-parses to a deeply-equal model;
//! - `write(parse(write(parse(f)))) == write(parse(f))` byte-identical
//!   (idempotent fixpoint), both for the compact `SaveInString` form and
//!   for the prettified file form (`Save`).

use std::path::{Path, PathBuf};

use kicad_wks::{DsDataModel, WksError, SEXPR_WORKSHEET_FILE_VERSION};

fn kicad_tree() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../kicad"))
}

fn find_wks_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();

        if path.is_dir() {
            find_wks_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "kicad_wks") {
            out.push(path);
        }
    }
}

fn corpus() -> Vec<PathBuf> {
    let mut files = Vec::new();
    find_wks_files(&kicad_tree(), &mut files);
    files.sort();
    assert!(
        files.len() >= 4,
        "expected the .kicad_wks corpus under {:?}, found {} files",
        kicad_tree(),
        files.len()
    );
    files
}

fn parse_strict(bytes: &[u8], source: &str) -> Result<DsDataModel, WksError> {
    let mut model = DsDataModel::new();
    model.parse_layout_bytes(bytes, source, false)?;
    Ok(model)
}

fn normalized(mut model: DsDataModel) -> DsDataModel {
    // The file format version is bumped on write; everything else must
    // round-trip exactly.
    model.file_format_version_at_load = 0;
    model
}

#[test]
fn corpus_parses_and_roundtrips() {
    let files = corpus();
    let mut parsed = 0;

    for path in &files {
        let src = path.display().to_string();
        let bytes = std::fs::read(path).unwrap();

        let model = parse_strict(&bytes, &src)
            .unwrap_or_else(|e| panic!("{src}: parse failed: {e}"));
        assert!(model.count() > 0, "{src}: no items parsed");
        parsed += 1;

        // write(parse(f)) re-parses to a deeply-equal model -- compact form.
        let w1 = model.save_in_string();
        let model2 = parse_strict(w1.as_bytes(), &src)
            .unwrap_or_else(|e| panic!("{src}: reparse of SaveInString failed: {e}"));
        assert_eq!(
            normalized(model.clone()),
            normalized(model2.clone()),
            "{src}: model not deeply equal after SaveInString round trip"
        );
        assert_eq!(
            model2.file_format_version_at_load, SEXPR_WORKSHEET_FILE_VERSION,
            "{src}: rewritten file must carry the current format version"
        );

        // Idempotent fixpoint -- compact form.
        let w2 = model2.save_in_string();
        assert_eq!(w1, w2, "{src}: SaveInString not a fixpoint");

        // write(parse(f)) re-parses to a deeply-equal model -- file (prettified) form.
        let f1 = model.save_file_string();
        let model3 = parse_strict(f1.as_bytes(), &src)
            .unwrap_or_else(|e| panic!("{src}: reparse of Save output failed: {e}"));
        assert_eq!(
            normalized(model.clone()),
            normalized(model3.clone()),
            "{src}: model not deeply equal after Save round trip"
        );

        // Idempotent fixpoint -- file form.
        let f2 = model3.save_file_string();
        assert_eq!(f1, f2, "{src}: Save (file) output not a fixpoint");
    }

    println!("corpus: {parsed}/{} files parsed and round-tripped", files.len());
}

/// For corpus files already in the current format (version
/// `SEXPR_WORKSHEET_FILE_VERSION` = 20231118), `write(parse(f))` must equal
/// the original bytes except for the documented difference classes (see
/// COVERAGE.md): currently only the `(generator_version "...")` value,
/// which carries the writing application's version.
#[test]
fn current_format_files_rewrite_byte_identically_modulo_generator_version() {
    let mut checked = 0;

    for path in corpus() {
        let src = path.display().to_string();
        let original = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();

        let model = parse_strict(original.as_bytes(), &src).unwrap();

        if model.file_format_version_at_load != SEXPR_WORKSHEET_FILE_VERSION {
            continue;
        }

        let written = model.save_file_string();

        // Difference class 1: generator_version is the writing app's
        // major.minor version.
        let normalize = |s: &str| -> String {
            let mut out = String::with_capacity(s.len());
            for line in s.lines() {
                if line.trim_start().starts_with("(generator_version ") {
                    out.push_str("\t(generator_version <NORMALIZED>)\n");
                } else {
                    out.push_str(line);
                    out.push('\n');
                }
            }
            out
        };

        assert_eq!(
            normalize(&original),
            normalize(&written),
            "{src}: current-format file did not rewrite byte-identically \
             (modulo generator_version)"
        );

        checked += 1;
    }

    assert!(checked >= 1, "no current-format corpus files found");
}
