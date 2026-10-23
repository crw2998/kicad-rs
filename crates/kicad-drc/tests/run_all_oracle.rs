//! Full-run oracle for the unified [`kicad_drc::run_all::run_all_drc`] driver.
//!
//! For a corpus of 9.0.2-loadable boards, run `kicad-cli pcb drc --format json
//! --severity-all --all-track-errors` (KiCad 9.0.2) and compare its FULL
//! violation multiset — across every report section (markers / unconnected /
//! parity) — against this port's `run_all_drc` output, filtered to the DRCE
//! codes the driver currently owns.
//!
//! Comparison strategy (per the providers' affected-item fidelity):
//! * **UUID-keyed** codes (clearance family, isolated_copper): compared as a
//!   multiset of `(type, sorted item UUIDs)`.
//! * **count-keyed** codes (`unconnected_items`): the connectivity provider
//!   does not carry the two ratsnest endpoint UUIDs (the Rust ratsnest node
//!   has position but not the parent board item), so these are compared by
//!   per-board count, mirroring `tests/connectivity_provider.rs`.
//!
//! Codes the driver does not yet own (silk / courtyard / connection-width /
//! dimensional / zone-connection / footprint-self-check families) are filtered
//! out of BOTH sides — they are run-all wiring gaps documented in COVERAGE.md,
//! not logic regressions (the underlying providers are separately verified).
//!
//! Run with: `cargo test -p kicad-drc --test run_all_oracle -- --ignored`
//! (requires the system `kicad-cli`).

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use kicad_drc::run_all::{run_all_drc, DrcRunOptions, DrcUnits};

const QA: &str = "/root/workspace/kicad/qa/data/pcbnew";

/// UUID-keyed codes the driver owns and compares as `(type, sorted UUIDs)`.
const UUID_KEYS: &[&str] = &[
    // clearance family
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
    // connectivity (carries the zone UUID)
    "isolated_copper",
    // parity (carry footprint/pad UUIDs)
    "missing_footprint",
    "duplicate_footprints",
    "extra_footprint",
    "net_conflict",
];

/// Count-keyed codes (no per-item UUIDs on the Rust side yet).
const COUNT_KEYS: &[&str] = &["unconnected_items"];

fn all_owned(key: &str) -> bool {
    UUID_KEYS.contains(&key) || COUNT_KEYS.contains(&key)
}

struct Case {
    board: &'static str,
    parity: bool,
    /// `(signature-substring, reason)` whitelist for UUID diffs.
    whitelist: &'static [(&'static str, &'static str)],
    /// Per-type count tolerances for COUNT_KEYS (`type → reason`) where an
    /// exact match is not expected.
    count_whitelist: &'static [(&'static str, &'static str)],
}

fn signature(key: &str, mut uuids: Vec<String>) -> String {
    uuids.sort();
    format!("{key}|{}", uuids.join("|"))
}

/// Oracle violations across all three report sections.
fn run_oracle(board_path: &Path) -> Vec<(String, Vec<String>)> {
    let out = std::env::temp_dir().join(format!(
        "run_all_oracle_{}.json",
        board_path.file_stem().unwrap().to_string_lossy().replace(' ', "_")
    ));
    let status = Command::new("kicad-cli")
        .args([
            "pcb",
            "drc",
            "--format",
            "json",
            "--severity-all",
            "--all-track-errors",
            "--schematic-parity",
            "-o",
        ])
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
    let _ = std::fs::remove_file(&out);
    let doc: serde_json::Value = serde_json::from_str(&text).expect("oracle json parse");

    let mut result = Vec::new();
    for section in ["violations", "unconnected_items", "schematic_parity"] {
        if let Some(arr) = doc.get(section).and_then(|v| v.as_array()) {
            for v in arr {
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
    }
    result
}

fn run_mine(board_path: &Path, parity: bool) -> Vec<(String, Vec<String>)> {
    let pcb = std::fs::read(board_path).expect("board file");
    let board =
        kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&pcb, "oracle").expect("parse");

    let pro_path = board_path.with_extension("kicad_pro");
    let project: Option<serde_json::Value> = std::fs::read_to_string(&pro_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    let dru_path = board_path.with_extension("kicad_dru");
    let dru = std::fs::read_to_string(&dru_path).ok();

    let mask = kicad_drc::drc_rule::Severity::Error as u32
        | kicad_drc::drc_rule::Severity::Warning as u32
        | kicad_drc::drc_rule::Severity::Exclusion as u32;

    let options = DrcRunOptions {
        units: DrcUnits::Mm,
        report_all_track_errors: true,
        check_parity: parity,
        board_path: Some(board_path),
        severity_mask: mask,
        quick: false,
        zone_connections: None,
        providers: kicad_drc::run_all::DrcProviderSet::ALL,
    };

    let result =
        run_all_drc(&board, project.as_ref(), dru.as_deref(), &options).expect("run_all_drc");

    let mut out = Vec::new();
    for section in [&result.violations, &result.unconnected, &result.parity] {
        for v in section {
            out.push((v.item.settings_key().to_string(), v.item.ids.clone()));
        }
    }
    out
}

fn compare(case: &Case) -> (Vec<String>, BTreeMap<String, (i32, i32)>) {
    let board_path = Path::new(case.board);
    let oracle = run_oracle(board_path);
    let mine = run_mine(board_path, case.parity);

    // UUID multiset.
    let mut oracle_sigs: BTreeMap<String, i32> = BTreeMap::new();
    let mut oracle_counts: BTreeMap<String, i32> = BTreeMap::new();
    for (key, uuids) in oracle {
        if UUID_KEYS.contains(&key.as_str()) {
            *oracle_sigs.entry(signature(&key, uuids)).or_default() += 1;
        } else if COUNT_KEYS.contains(&key.as_str()) {
            *oracle_counts.entry(key).or_default() += 1;
        }
    }

    let mut my_sigs: BTreeMap<String, i32> = BTreeMap::new();
    let mut my_counts: BTreeMap<String, i32> = BTreeMap::new();
    for (key, uuids) in mine {
        if UUID_KEYS.contains(&key.as_str()) {
            *my_sigs.entry(signature(&key, uuids)).or_default() += 1;
        } else if COUNT_KEYS.contains(&key.as_str()) {
            *my_counts.entry(key).or_default() += 1;
        }
    }

    let whitelisted = |sig: &str| -> Option<&'static str> {
        case.whitelist
            .iter()
            .find(|(p, _)| sig.contains(p))
            .map(|(_, r)| *r)
    };

    let mut diffs = Vec::new();
    for (sig, &count) in &oracle_sigs {
        let my = my_sigs.get(sig).copied().unwrap_or(0);
        if my < count {
            if let Some(reason) = whitelisted(sig) {
                eprintln!("  whitelisted (missing): {sig} — {reason}");
            } else {
                diffs.push(format!("MISSING ({}×): {sig}", count - my));
            }
        }
    }
    for (sig, &count) in &my_sigs {
        let o = oracle_sigs.get(sig).copied().unwrap_or(0);
        if count > o {
            if let Some(reason) = whitelisted(sig) {
                eprintln!("  whitelisted (extra): {sig} — {reason}");
            } else {
                diffs.push(format!("EXTRA ({}×): {sig}", count - o));
            }
        }
    }

    // Count keys.
    let count_whitelisted = |key: &str| -> Option<&'static str> {
        case.count_whitelist
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, r)| *r)
    };
    let mut count_report: BTreeMap<String, (i32, i32)> = BTreeMap::new();
    let mut keys: Vec<String> = oracle_counts.keys().chain(my_counts.keys()).cloned().collect();
    keys.sort();
    keys.dedup();
    for k in keys {
        let o = oracle_counts.get(&k).copied().unwrap_or(0);
        let m = my_counts.get(&k).copied().unwrap_or(0);
        count_report.insert(k.clone(), (o, m));
        if o != m && count_whitelisted(&k).is_none() {
            diffs.push(format!("COUNT MISMATCH {k}: oracle {o} vs mine {m}"));
        } else if o != m {
            eprintln!("  whitelisted (count {k}: {o} vs {m}): {}", count_whitelisted(&k).unwrap());
        }
    }

    (diffs, count_report)
}

#[test]
#[ignore = "requires the system kicad-cli oracle"]
fn oracle_full_multiset() {
    let cases: Vec<Case> = vec![
        Case { board: leak("issue9870"), parity: false, whitelist: &[], count_whitelist: &[] },
        Case {
            board: leak("connection_width_rules"),
            parity: false,
            whitelist: &[],
            // connection_width is a documented run-all gap; it is not in the
            // owned set so it is filtered, but unconnected may differ if the
            // board has ratsnest — none expected here.
            count_whitelist: &[],
        },
        Case { board: leak("multinetclasses_drc"), parity: false, whitelist: &[], count_whitelist: &[] },
        Case { board: leak("intersectingzones"), parity: false, whitelist: &[], count_whitelist: &[] },
        Case { board: leak("reverse_via"), parity: false, whitelist: &[], count_whitelist: &[] },
        Case {
            board: leak("issue2512"),
            parity: false,
            whitelist: &[],
            // Pre-existing kicad-connectivity ratsnest delta (not a run-all
            // regression): the standalone `ConnectivityProvider` emits the same
            // 3 unconnected_items here. 9.0.2 (with the board's stored fills)
            // resolves these nets as connected; our ratsnest over
            // `kicad-connectivity` does not. issue2512's clearance/isolated
            // multiset matches exactly. Documented connectivity-group gap
            // (provider verified exact only on its whitelisted board set).
            count_whitelist: &[(
                "unconnected_items",
                "kicad-connectivity ratsnest delta vs 9.0.2 stored fills",
            )],
        },
        Case {
            board: leak("issue18142"),
            parity: false,
            // Pre-existing kicad-connectivity isolated-island delta (not a
            // run-all regression): the standalone provider emits the same 4
            // isolated_copper here; 9.0.2 reports 0 over the board's stored
            // fills. The owned clearance multiset (hole_to_hole 1) matches.
            whitelist: &[
                ("isolated_copper|0926c658", "kicad-connectivity isolated-island delta vs 9.0.2"),
                ("isolated_copper|23416a56", "kicad-connectivity isolated-island delta vs 9.0.2"),
                ("isolated_copper|57fd00dd", "kicad-connectivity isolated-island delta vs 9.0.2"),
                ("isolated_copper|cc66d48f", "kicad-connectivity isolated-island delta vs 9.0.2"),
            ],
            count_whitelist: &[],
        },
        Case { board: leak("issue7241"), parity: false, whitelist: &[], count_whitelist: &[] },
        Case { board: leak("sliver"), parity: false, whitelist: &[], count_whitelist: &[] },
        Case { board: leak("issue5990"), parity: false, whitelist: &[], count_whitelist: &[] },
    ];

    let mut all_diffs = Vec::new();
    for case in &cases {
        let name = Path::new(case.board).file_stem().unwrap().to_string_lossy().into_owned();
        let (diffs, counts) = compare(case);
        eprintln!("== {name} ==  counts={counts:?}");
        for d in &diffs {
            eprintln!("  {d}");
            all_diffs.push(format!("{name}: {d}"));
        }
    }

    assert!(all_diffs.is_empty(), "unexplained oracle diffs:\n{}", all_diffs.join("\n"));
}

fn leak(stem: &str) -> &'static str {
    Box::leak(format!("{QA}/{stem}.kicad_pcb").into_boxed_str())
}

/// Compile-time guard: `all_owned` covers exactly the union of the two key
/// sets (keeps the two lists from drifting).
#[test]
fn owned_key_sets_disjoint() {
    for k in UUID_KEYS {
        assert!(!COUNT_KEYS.contains(k), "{k} in both key sets");
        assert!(all_owned(k));
    }
    for k in COUNT_KEYS {
        assert!(all_owned(k));
    }
}
