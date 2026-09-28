//! `sch erc` must run `ERC_TESTER::TestFootprintLinkIssues`
//! (`eeschema/erc/erc.cpp:1986` + `cvpcb/cvpcb.cpp:40 testFootprintLink`).
//!
//! `kicad-erc::footprint_link_issues` implements the rule, but the CLI handler
//! only called `test_lib_symbol_issues`, so a symbol whose `Footprint` field
//! names a library nickname no `fp-lib-table` row provides reported **clean**
//! through `kicad-cli-rs sch erc` — the only ERC surface the generator agents
//! use, and the one they now gate on.
//!
//! Fails before the wiring (`footprint_link_issues` absent from the report,
//! violation count 0 on a knowingly-broken fixture); passes after.
//!
//! The fixture is `kicad-erc`'s (`crates/kicad-erc/tests/data/fplink/`): a
//! project-local `fp-lib-table` with an enabled `fpdemo` row and a `(disabled)`
//! `offlib` row, and an `fpdemo.pretty/` holding only `R_0603.kicad_mod`.
//! `KICAD_CONFIG_HOME` is pointed at a non-existent directory so the host's own
//! KiCad install cannot supply a global table.

use std::path::{Path, PathBuf};
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_kicad-cli-rs");

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../kicad-erc/tests/data/fplink")
}

fn run_erc(sch: &Path, out_json: &Path) -> (String, i32) {
    let out = Command::new(BIN)
        .args(["sch", "erc", "--format", "json", "--severity-all", "-o"])
        .arg(out_json)
        .arg(sch)
        .env("KICAD_CONFIG_HOME", fixture_dir().join("no-such-config"))
        .output()
        .expect("run kicad-cli-rs");

    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        out.status.code().unwrap_or(-1),
    )
}

fn violation_types(json: &str) -> Vec<String> {
    let doc: serde_json::Value = serde_json::from_str(json).expect("ERC json");
    let mut out = Vec::new();

    for sheet in doc["sheets"].as_array().into_iter().flatten() {
        for v in sheet["violations"].as_array().into_iter().flatten() {
            out.push(v["type"].as_str().unwrap_or_default().to_owned());
        }
    }

    out
}

fn violation_descriptions(json: &str) -> Vec<String> {
    let doc: serde_json::Value = serde_json::from_str(json).expect("ERC json");
    let mut out = Vec::new();

    for sheet in doc["sheets"].as_array().into_iter().flatten() {
        for v in sheet["violations"].as_array().into_iter().flatten() {
            if v["type"].as_str() == Some("footprint_link_issues") {
                out.push(v["description"].as_str().unwrap_or_default().to_owned());
            }
        }
    }

    out
}

#[test]
fn cli_reports_unresolvable_footprint_links() {
    let sch = fixture_dir().join("fplink.kicad_sch");
    if !sch.is_file() {
        eprintln!("kicad-erc fplink fixture not available; skipping");
        return;
    }

    let tmp = tempfile::tempdir().unwrap();
    let json_path = tmp.path().join("fplink-erc.json");
    let (stdout, code) = run_erc(&sch, &json_path);

    assert_eq!(code, 0, "sch erc exit; stdout:\n{stdout}");
    let json = std::fs::read_to_string(&json_path).expect("report written");

    let types = violation_types(&json);
    assert!(
        types.iter().any(|t| t == "footprint_link_issues"),
        "sch erc did not run TestFootprintLinkIssues; reported types: {types:?}\nstdout:\n{stdout}"
    );

    // The three `testFootprintLink` outcomes the fixture provokes.
    let descs = violation_descriptions(&json);
    let joined = descs.join("\n");
    assert!(
        joined.contains("does not include the footprint library 'nfc-mic'"),
        "missing-nickname case not reported: {descs:?}"
    );
    assert!(
        joined.contains("Footprint 'R_0806' not found in library 'fpdemo'"),
        "missing-footprint case not reported: {descs:?}"
    );

    assert!(
        joined.contains("footprint library 'offlib' is not enabled"),
        "disabled-library case not reported: {descs:?}"
    );
    // Every broken link in the fixture, and nothing else.
    assert_eq!(descs.len(), 4, "{descs:?}");
}
