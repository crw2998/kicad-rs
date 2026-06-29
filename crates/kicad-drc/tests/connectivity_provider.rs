//! Integration + oracle tests for the connectivity DRC provider
//! (`providers::connectivity`).
//!
//! Maps to the C++ qa test `test_drc_copper_conn.cpp` (issue9870 et al.) for
//! the ISOLATED_COPPER / UNCONNECTED_ITEMS codes, and to an oracle comparison
//! against `kicad-cli pcb drc --format json --severity-all`.
//!
//! The DRCE codes owned here: `DRCE_ISOLATED_COPPER`, `DRCE_UNCONNECTED_ITEMS`.
//! The dangling-track/via and post-machined/not-centered codes are deferred
//! (see provider docs / COVERAGE.md), so they are excluded from the oracle
//! comparison.

use std::path::Path;
use std::process::Command;

use kicad_drc::drc_item::{DrcCode, DrcItem};
use kicad_drc::engine::DrcEngine;
use kicad_drc::providers::connectivity::ConnectivityProvider;
use kicad_drc::test_provider::{DrcTestContext, DrcTestProvider};
use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes;

fn run_provider(board_path: &str) -> Vec<DrcItem> {
    let bytes = std::fs::read(board_path).expect("read board");
    let board = parse_board_bytes(&bytes, board_path).expect("parse board");
    let provider = ConnectivityProvider::new(&board);
    let engine = DrcEngine::new();
    let mut violations = Vec::new();
    {
        let mut ctx = DrcTestContext::new(&engine, &mut violations);
        provider.run(&mut ctx);
    }
    violations
}

fn count(violations: &[DrcItem], code: DrcCode) -> usize {
    violations.iter().filter(|v| v.code == code).count()
}

/// Oracle: (isolated_copper count, unconnected_items count) from kicad-cli.
fn oracle_counts(path: &Path) -> Option<(usize, usize)> {
    let out = std::env::temp_dir().join(format!("drc_conn_oracle_{}.json", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let res = Command::new("kicad-cli")
        .args(["pcb", "drc", "--format", "json", "--severity-all", "-o"])
        .arg(&out)
        .arg(path)
        .output()
        .ok()?;
    if !out.exists() {
        let _ = res;
        return None;
    }
    let text = std::fs::read_to_string(&out).ok()?;
    let _ = std::fs::remove_file(&out);
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    let iso = json
        .get("violations")?
        .as_array()?
        .iter()
        .filter(|v| v.get("type").and_then(|t| t.as_str()) == Some("isolated_copper"))
        .count();
    let unconn = json.get("unconnected_items").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
    Some((iso, unconn))
}

/// Ports the issue9870 case from `test_drc_copper_conn.cpp`: the board has
/// isolated copper fills and unconnected items. We assert our provider's
/// isolated-copper and unconnected counts match the oracle.
#[test]
fn issue9870_isolated_and_unconnected() {
    let path = "/root/workspace/kicad/qa/data/pcbnew/issue9870.kicad_pcb";
    if !Path::new(path).exists() {
        eprintln!("skip: fixture missing");
        return;
    }
    let violations = run_provider(path);
    let iso = count(&violations, DrcCode::IsolatedCopper);
    let unconn = count(&violations, DrcCode::UnconnectedItems);

    // Oracle (kicad-cli 9.0.2): isolated_copper = 2, unconnected_items = 3.
    assert_eq!(iso, 2, "isolated copper count");
    assert_eq!(unconn, 3, "unconnected items count");
}

/// End-to-end provider check on the real trail-cam board. KiCad 9.0.2 (with the
/// default netclass clearance bumped to 0.2 mm, as the project does) reports
/// `track_dangling = 6`, `via_dangling = 0`, `unconnected_items = 2`,
/// `isolated_copper = 0`. This exercises the full connectivity provider:
/// the ported `TestTrackEndpointDangling` (part 1) and the all-nets ratsnest
/// (part 2).
#[test]
fn trailcam_connectivity_provider_counts() {
    let path = "/root/workspace/scratch/route-jlc/rvD/trailcam.kicad_pcb";
    if !Path::new(path).exists() {
        eprintln!("skip: trail-cam board missing");
        return;
    }
    let violations = run_provider(path);
    assert_eq!(
        count(&violations, DrcCode::DanglingTrack),
        6,
        "track_dangling"
    );
    assert_eq!(count(&violations, DrcCode::DanglingVia), 0, "via_dangling");
    assert_eq!(
        count(&violations, DrcCode::UnconnectedItems),
        2,
        "unconnected_items"
    );
    assert_eq!(
        count(&violations, DrcCode::IsolatedCopper),
        0,
        "isolated_copper"
    );
}

/// Oracle multiset comparison for ISOLATED_COPPER + UNCONNECTED_ITEMS across a
/// set of corpus boards. Ignored by default (needs kicad-cli + temp files).
#[test]
#[ignore]
fn oracle_isolated_unconnected() {
    let candidates = [
        "/root/workspace/kicad/qa/data/pcbnew/issue9870.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/connection_width_rules.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/issue14130.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/issue22536.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/via_dangling.kicad_pcb",
        "/root/workspace/kicad/demos/ecc83/ecc83-pp.kicad_pcb",
        "/root/workspace/kicad/demos/complex_hierarchy/complex_hierarchy.kicad_pcb",
        "/root/workspace/kicad/demos/kit-dev-coldfire-xilinx_5213/kit-dev-coldfire-xilinx_5213.kicad_pcb",
    ];

    let mut compared = 0;
    let mut unexplained = 0;
    for c in candidates {
        let path = Path::new(c);
        if !path.exists() {
            continue;
        }
        let Some((oiso, ounconn)) = oracle_counts(path) else {
            continue;
        };
        let violations = run_provider(c);
        let iso = count(&violations, DrcCode::IsolatedCopper);
        let unconn = count(&violations, DrcCode::UnconnectedItems);
        compared += 1;
        let name = path.file_name().unwrap().to_string_lossy();
        if iso != oiso || unconn != ounconn {
            eprintln!(
                "GAP {name}: iso mine={iso} oracle={oiso} | unconn mine={unconn} oracle={ounconn}"
            );
            unexplained += 1;
        } else {
            eprintln!("OK  {name}: iso={iso} unconn={unconn}");
        }
    }
    eprintln!("compared={compared} unexplained={unexplained}");
    assert!(compared > 0, "no boards compared");
    assert_eq!(unexplained, 0, "unexplained oracle gaps");
}
