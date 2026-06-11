//! Oracle comparison for the clearance-group providers: run `kicad-cli pcb
//! drc --format json --severity-all --all-track-errors` (KiCad 9.0.2) on a
//! corpus of copper-rich boards, filter its violations to the DRCE codes this
//! provider group owns, and compare multisets of `(type, sorted item UUIDs)`
//! against this port's output on the same board.
//!
//! Run with: `cargo test -p kicad-drc --test clearance_oracle -- --ignored`
//! (requires the system `kicad-cli`).
//!
//! Whitelist entries document the individually-reviewed 9.0.2-vs-port gaps.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::rc::Rc;

use kicad_drc::board_adapter::{prepare_drc, ViolationRecord};
use kicad_drc::providers::copper_clearance::CopperClearanceProvider;
use kicad_drc::providers::creepage::CreepageProvider;
use kicad_drc::providers::disallow::DisallowProvider;
use kicad_drc::providers::edge_clearance::EdgeClearanceProvider;
use kicad_drc::providers::hole_to_hole::HoleToHoleProvider;
use kicad_drc::providers::physical_clearance::PhysicalClearanceProvider;
use kicad_drc::providers::sliver_checker::SliverCheckerProvider;
use kicad_drc::providers::solder_mask::SolderMaskProvider;
use kicad_drc::test_provider::{DrcTestContext, DrcTestProvider};

/// The settings keys of the DRCE codes this provider group owns and that the
/// oracle comparison covers. (`silk_over_copper` is excluded: it is shared
/// with the silk-clearance provider owned by another agent, which performs
/// the object-to-object check this group delegates to when the solder-mask
/// min width is zero.)
const OWNED_KEYS: &[&str] = &[
    "clearance",
    "shorting_items",
    "tracks_crossing",
    "zones_intersect",
    "hole_clearance",
    "hole_to_hole",
    "holes_co_located",
    "copper_edge_clearance",
    "silk_edge_clearance",
    "solder_mask_bridge",
    "copper_sliver",
    "items_not_allowed",
    "text_on_edge_cuts",
    "creepage",
];

struct OracleCase {
    board: &'static str,
    /// Whitelisted differences: substrings matched against the canonical
    /// `(type, uuid…)` signature, with the documented reason.
    whitelist: &'static [(&'static str, &'static str)],
}

fn signature(key: &str, mut uuids: Vec<String>) -> String {
    uuids.sort();
    format!("{key}|{}", uuids.join("|"))
}

fn run_my_providers(board_path: &Path) -> Vec<ViolationRecord> {
    let pcb = std::fs::read(board_path).expect("board file");
    let board =
        kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&pcb, "oracle").expect("parse");

    let pro_path = board_path.with_extension("kicad_pro");
    let project: Option<serde_json::Value> = std::fs::read_to_string(&pro_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    let dru_path = board_path.with_extension("kicad_dru");
    let dru = std::fs::read_to_string(&dru_path).ok();

    let prepared = prepare_drc(&board, project.as_ref(), dru.as_deref(), true).expect("prepare");

    let providers: Vec<Box<dyn DrcTestProvider>> = vec![
        Box::new(CopperClearanceProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(PhysicalClearanceProvider::new(
            prepared.snapshot.clone(),
            prepared.state.clone(),
        )),
        Box::new(HoleToHoleProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(EdgeClearanceProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(SolderMaskProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(SliverCheckerProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(DisallowProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(CreepageProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
    ];

    let mut sink = Vec::new();
    for provider in &providers {
        let mut ctx = DrcTestContext::new(&prepared.engine, &mut sink);
        provider.run(&mut ctx);
    }

    let _ = Rc::new(RefCell::new(()));
    let records = prepared.state.borrow().violations.clone();
    records
}

fn run_oracle(board_path: &Path) -> Vec<(String, Vec<String>)> {
    let out = std::env::temp_dir().join(format!(
        "drc_oracle_{}.json",
        board_path.file_stem().unwrap().to_string_lossy().replace(' ', "_")
    ));
    let status = Command::new("kicad-cli")
        .args(["pcb", "drc", "--format", "json", "--severity-all", "--all-track-errors", "-o"])
        .arg(&out)
        .arg(board_path)
        .output()
        .expect("kicad-cli runs");
    assert!(
        out.exists(),
        "kicad-cli failed for {board_path:?}: {}",
        String::from_utf8_lossy(&status.stderr)
    );

    let text = std::fs::read_to_string(&out).expect("oracle json");
    let _ = std::fs::remove_file(&out); // temp file, delete after use
    let doc: serde_json::Value = serde_json::from_str(&text).expect("oracle json parse");

    let mut result = Vec::new();
    if let Some(violations) = doc.get("violations").and_then(|v| v.as_array()) {
        for v in violations {
            let key = v.get("type").and_then(|t| t.as_str()).unwrap_or("").to_string();
            let uuids: Vec<String> = v
                .get("items")
                .and_then(|i| i.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|i| i.get("uuid").and_then(|u| u.as_str()))
                        .map(|s| s.to_string())
                        .collect()
                })
                .unwrap_or_default();
            result.push((key, uuids));
        }
    }
    result
}

fn compare_board(case: &OracleCase) -> Vec<String> {
    let board_path = Path::new(case.board);
    let oracle = run_oracle(board_path);
    let mine = run_my_providers(board_path);

    let mut oracle_sigs: BTreeMap<String, i32> = BTreeMap::new();
    for (key, uuids) in oracle {
        if OWNED_KEYS.contains(&key.as_str()) {
            *oracle_sigs.entry(signature(&key, uuids)).or_default() += 1;
        }
    }

    let mut my_sigs: BTreeMap<String, i32> = BTreeMap::new();
    for record in &mine {
        let key = record.item.settings_key();
        if OWNED_KEYS.contains(&key) {
            *my_sigs.entry(signature(key, record.item.ids.clone())).or_default() += 1;
        }
    }

    let mut diffs = Vec::new();

    let whitelisted = |sig: &str| -> Option<&'static str> {
        case.whitelist
            .iter()
            .find(|(pattern, _)| sig.contains(pattern))
            .map(|(_, reason)| *reason)
    };

    for (sig, &count) in &oracle_sigs {
        let my_count = my_sigs.get(sig).copied().unwrap_or(0);
        if my_count < count {
            if let Some(reason) = whitelisted(sig) {
                eprintln!("  whitelisted (missing): {sig} — {reason}");
            } else {
                diffs.push(format!("MISSING ({}×): {sig}", count - my_count));
            }
        }
    }
    for (sig, &count) in &my_sigs {
        let oracle_count = oracle_sigs.get(sig).copied().unwrap_or(0);
        if count > oracle_count {
            if let Some(reason) = whitelisted(sig) {
                eprintln!("  whitelisted (extra): {sig} — {reason}");
            } else {
                diffs.push(format!("EXTRA ({}×): {sig}", count - oracle_count));
            }
        }
    }

    diffs
}

#[test]
#[ignore = "requires the system kicad-cli oracle"]
fn oracle_comparison() {
    const QA: &str = "/root/workspace/kicad/qa/data/pcbnew";
    
    let cases: Vec<OracleCase> = vec![
        OracleCase { board: Box::leak(format!("{QA}/issue2512.kicad_pcb").into_boxed_str()), whitelist: &[] },
        OracleCase { board: Box::leak(format!("{QA}/issue18142.kicad_pcb").into_boxed_str()), whitelist: &[] },
        OracleCase { board: Box::leak(format!("{QA}/intersectingzones.kicad_pcb").into_boxed_str()), whitelist: &[] },
        OracleCase { board: Box::leak(format!("{QA}/reverse_via.kicad_pcb").into_boxed_str()), whitelist: &[] },
        OracleCase {
            board: Box::leak(format!("{QA}/solder_mask_bridge_test.kicad_pcb").into_boxed_str()),
            whitelist: &[(
                "0f0f7bb5-ade7-4a81-82b4-43be6a8ad05c",
                "9.0.2 flags a mask aperture over a single no-net copper rectangle; master                  (and this port) require the aperture to expose two distinct nets — the                  master qa test expects 4 bridges on this board, 9.0.2 reports 5",
            )],
        },
        OracleCase { board: Box::leak(format!("{QA}/soldermask_track_to_pad.kicad_pcb").into_boxed_str()), whitelist: &[] },
        // (keepout_disallow is covered by the ported qa test; its file format
        // postdates kicad-cli 9.0.2, which fails to load it.)
        OracleCase { board: Box::leak(format!("{QA}/issue5990.kicad_pcb").into_boxed_str()), whitelist: &[] },
        OracleCase { board: Box::leak(format!("{QA}/issue18839.kicad_pcb").into_boxed_str()), whitelist: &[] },
        // (issue14008's file format postdates kicad-cli 9.0.2.)
        OracleCase { board: Box::leak(format!("{QA}/issue10906.kicad_pcb").into_boxed_str()), whitelist: &[] },
        OracleCase { board: Box::leak(format!("{QA}/issue6443.kicad_pcb").into_boxed_str()), whitelist: &[] },
        // (drc_arc_arc_edge_clearance's file format postdates kicad-cli
        // 9.0.2; covered by the ported qa test instead.)
        OracleCase { board: Box::leak(format!("{QA}/issue5978.kicad_pcb").into_boxed_str()), whitelist: &[] },
        OracleCase { board: Box::leak(format!("{QA}/issue5854.kicad_pcb").into_boxed_str()), whitelist: &[] },
        OracleCase { board: Box::leak(format!("{QA}/issue7241.kicad_pcb").into_boxed_str()), whitelist: &[] },
        OracleCase { board: Box::leak(format!("{QA}/sliver.kicad_pcb").into_boxed_str()), whitelist: &[] },
        OracleCase {
            board: Box::leak(format!("{QA}/issue18878.kicad_pcb").into_boxed_str()),
            whitelist: &[(
                "solder_mask_bridge|",
                "9.0.2-vs-master gap: master reworked mask-aperture bridge reporting to                  emit every cross-net pair as an (aperture, item, item) triplet (the                  master qa expectation for this board went from 9 to 12); 9.0.2 emits                  2-item pairs. This port follows master (12 triplet violations).",
            )],
        },
        // (The demos boards are saved in the master file format, which
        // kicad-cli 9.0.2 cannot load; additional copper-rich qa boards are
        // used instead.)
        OracleCase { board: Box::leak(format!("{QA}/issue9081.kicad_pcb").into_boxed_str()), whitelist: &[] },
        OracleCase { board: Box::leak(format!("{QA}/issue8003.kicad_pcb").into_boxed_str()), whitelist: &[] },
        OracleCase { board: Box::leak(format!("{QA}/issue6945.kicad_pcb").into_boxed_str()), whitelist: &[] },
        OracleCase { board: Box::leak(format!("{QA}/issue7267.kicad_pcb").into_boxed_str()), whitelist: &[] },
    ];

    let mut failures = Vec::new();

    for case in &cases {
        eprintln!("== {}", case.board);
        let diffs = compare_board(case);
        for d in &diffs {
            eprintln!("  {d}");
        }
        if !diffs.is_empty() {
            failures.push(format!("{}: {} diffs", case.board, diffs.len()));
        }
    }

    assert!(failures.is_empty(), "oracle mismatches:\n{}", failures.join("\n"));
}
