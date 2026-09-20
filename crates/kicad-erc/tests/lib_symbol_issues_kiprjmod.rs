//! `TestLibSymbolIssues` + a project-local `sym-lib-table`.
//!
//! KiCad writes every project-local library-table row as
//! `${KIPRJMOD}/<file>.kicad_sym` (34 of the 39 `sym-lib-table` files in the
//! pinned corpus). `${KIPRJMOD}` is resolved from the loaded `PROJECT`, not
//! from the environment, so before `expand_uri_vars_in_project` existed the
//! URI stayed literal, the library never loaded, and every symbol in the
//! schematic produced a `lib_symbol_issues` warning — the exact noise that
//! buries real ERC findings on a generated design.

use std::path::PathBuf;

use kicad_erc::lib_symbol_issues::{expand_uri_vars_in_project, test_lib_symbol_issues};
use kicad_erc::ErcSettings;
use kicad_sch_conn::{ConnectionGraph, Schematic};

fn fixture(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(rel)
}

fn lib_issue_messages(rel: &str) -> Vec<String> {
    let sch = Schematic::load(&fixture(rel)).expect("fixture loads");
    let graph = ConnectionGraph::calculate(&sch);
    // Point the global-table lookup at a directory with no table so only the
    // project-local one is in play.
    std::env::set_var("KICAD_CONFIG_HOME", fixture("kiprjmod/no-such-config"));
    test_lib_symbol_issues(&graph, &ErcSettings::new(), "9.0")
        .into_iter()
        .map(|v| v.message)
        .collect()
}

/// A project-local table whose URI uses `${KIPRJMOD}` resolves, so the two
/// `Device:R` symbols produce no library warnings.
///
/// Fails before the `${KIPRJMOD}` support: two
/// "The symbol library 'Device' was not found at '${KIPRJMOD}/Device.kicad_sym'".
#[test]
fn project_local_table_with_kiprjmod_resolves() {
    let msgs = lib_issue_messages("kiprjmod/kiprjmod.kicad_sch");
    assert!(msgs.is_empty(), "expected no lib_symbol_issues, got {msgs:?}");
}

/// Control: the same schematic with no `sym-lib-table` beside it still reports
/// the missing nickname once per symbol.
#[test]
fn no_table_still_reports_missing_library() {
    let msgs = lib_issue_messages("global_label_twice.kicad_sch");
    assert_eq!(msgs.len(), 2, "one per Device:R symbol: {msgs:?}");
    assert!(
        msgs.iter().all(|m| m
            == "The current configuration does not include the symbol library 'Device'"),
        "{msgs:?}"
    );
}

#[test]
fn kiprjmod_expands_to_the_project_directory() {
    let dir = PathBuf::from("/some/proj");
    assert_eq!(
        expand_uri_vars_in_project("${KIPRJMOD}/Device.kicad_sym", Some(&dir)),
        "/some/proj/Device.kicad_sym"
    );
    // With no project, the variable is left alone unless the environment has
    // it (the environment path is covered by the unit test in the module).
    std::env::remove_var("KIPRJMOD");
    assert_eq!(
        expand_uri_vars_in_project("${KIPRJMOD}/x", None),
        "${KIPRJMOD}/x"
    );
}
