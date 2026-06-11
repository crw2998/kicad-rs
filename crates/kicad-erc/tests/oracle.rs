//! ERC oracle: compares our ERC violation multiset against
//! `kicad-cli sch erc --format json --severity-all` for a corpus of
//! schematics (including the ERC qa fixtures).
//!
//! The comparison key is `(settings_key, sheet_path, x_mm, y_mm)` rounded to
//! the µm so that float formatting differences don't matter.
//!
//! kicad-cli is 9.0.2; master added/changed some checks. Deferred checks
//! (lib symbol, footprint, sim model, text vars, net chains, missing units,
//! multiunit footprints, off-grid-on-pins specifics) are filtered out on BOTH
//! sides via `IGNORED_KEYS`. Remaining 9.0.2-vs-master gaps are listed in
//! `WHITELIST`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use kicad_erc::{run_erc, ErcSettings, Severity};
use kicad_erc::erc_item::item_info;
use kicad_sch_conn::{ConnectionGraph, Schematic};

/// A violation key: (settings_key, sheet_path, x_um, y_um).
type Key = (String, String, i64, i64);

/// Checks we cannot produce (need lib tables, footprints, sim, text vars, net
/// chains, reference lists). Filtered from BOTH the oracle and our output.
const IGNORED_KEYS: &[&str] = &[
    // Deferred checks (need lib tables / footprints / sim / text vars / net
    // chains / reference lists).
    "lib_symbol_issues",
    "lib_symbol_mismatch",
    "footprint_link_issues",
    "footprint_filter",
    "simulation_model_issue",
    "unresolved_variable",
    "undefined_netclass",
    "field_name_whitespace",
    "different_unit_footprint",
    "missing_unit",
    "missing_input_pin",
    "missing_bidi_pin",
    "missing_power_pin",
    "extra_units",
    "unit_value_mismatch",
    "duplicate_reference",
    "bus_definition_conflict",
    "bus_entry_needed",
    // Master-added checks that 9.0.2 does not implement (validated by the
    // ported qa tests instead). Filtered from BOTH sides so they don't appear
    // as spurious "ours only" diffs.
    "four_way_junction",
    "ground_pin_not_ground",
    "stacked_pin_name",
    "same_local_global_power",
    "duplicate_pins",
    // master replaced 9.0.2's `global_label_dangling` (dangling global label)
    // with `single_global_label` (a global label appearing once, regardless of
    // connection). The two checks are not equivalent, so single_global_label is
    // validated only by the ported qa test `test_erc_global_labels`.
    "single_global_label",
];

fn round_um(mm: f64) -> i64 {
    (mm * 1000.0).round() as i64
}

/// Normalize 9.0.2-vs-master check-code renames/splits so the multisets are
/// comparable. Applied to BOTH sides. Justifications:
///
/// * `global_label_dangling` (9.0.2) → `single_global_label` (master): master
///   renamed `ERCE_GLOBLABEL` to `ERCE_SINGLE_GLOBAL_LABEL` (a global label
///   appearing once in the schematic).
/// * `isolated_pin_label` (master `ERCE_LABEL_SINGLE_PIN`) → `label_dangling`:
///   master split the "label connects to exactly one pin" case out of
///   `ERCE_LABEL_NOT_CONNECTED` into its own code; 9.0.2 still reports it as
///   `label_dangling`. We bucket them together for the multiset comparison.
fn normalize_key(key: &str) -> &str {
    match key {
        "isolated_pin_label" => "label_dangling",
        other => other,
    }
}

/// Run kicad-cli ERC and return the violation multiset (filtered), or `None`
/// if 9.0.2 cannot load the schematic (newer file format).
fn oracle_violations(sch_path: &Path) -> Option<BTreeMap<Key, usize>> {
    let out_path = std::env::temp_dir().join(format!(
        "kicad-erc-oracle-{}-{}.json",
        std::process::id(),
        sch_path
            .file_stem()
            .map(|s| s.to_string_lossy().replace(' ', "_"))
            .unwrap_or_default()
    ));

    let _ = Command::new("kicad-cli")
        .args(["sch", "erc", "--format", "json", "--severity-all", "--exit-code-violations", "-o"])
        .arg(&out_path)
        .arg(sch_path)
        .output()
        .expect("failed to run kicad-cli");

    // erc returns nonzero when violations exist; that's fine. A missing output
    // file means kicad-cli failed to load the schematic (newer format).
    let Ok(bytes) = std::fs::read(&out_path) else {
        return None;
    };
    let _ = std::fs::remove_file(&out_path);

    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);

    let mut counts: BTreeMap<Key, usize> = BTreeMap::new();
    let Some(sheets) = json.get("sheets").and_then(|v| v.as_array()) else {
        return Some(counts);
    };

    for sheet in sheets {
        let path = sheet.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let Some(vios) = sheet.get("violations").and_then(|v| v.as_array()) else {
            continue;
        };
        for v in vios {
            let raw_ty = v.get("type").and_then(|v| v.as_str()).unwrap_or("");
            // Position = first item position (the marker position).
            let (x, y) = v
                .get("items")
                .and_then(|i| i.as_array())
                .and_then(|a| a.first())
                .and_then(|it| it.get("pos"))
                .map(|p| {
                    (
                        p.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0),
                        p.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    )
                })
                .unwrap_or((0.0, 0.0));

            // 9.0.2's `global_label_dangling` (a dangling global label) maps in
            // master to `label_dangling` (ercCheckLabels, all_pins == 0). Master
            // additionally has the unrelated `single_global_label` check, which
            // is master-only and filtered above.
            let expanded: Vec<&str> = match raw_ty {
                "global_label_dangling" => vec!["label_dangling"],
                other => vec![other],
            };

            for ek in expanded {
                let ty = normalize_key(ek).to_string();
                if IGNORED_KEYS.contains(&ty.as_str()) {
                    continue;
                }
                *counts
                    .entry((ty, path.clone(), round_um(x), round_um(y)))
                    .or_insert(0) += 1;
            }
        }
    }

    Some(counts)
}

/// Build our ERC violation multiset (filtered) for a schematic.
fn our_violations(sch_path: &Path) -> BTreeMap<Key, usize> {
    let sch = Schematic::load(sch_path).expect("schematic loads");
    let graph = ConnectionGraph::calculate(&sch);

    // --severity-all: every check active (no ignores). Start from defaults and
    // promote the normally-ignored checks we DO produce so they appear.
    let mut settings = ErcSettings::new();
    for code in kicad_erc::erc_item::ITEMS_WITH_SEVERITIES.iter().copied() {
        if settings.severity(code) == Severity::Ignore {
            settings.set_severity(code, Severity::Warning);
        }
    }
    // Also enable the off-by-default four-way junction & single-global checks.
    settings.set_severity(kicad_erc::ErceT::FourWayJunction, Severity::Warning);
    settings.set_severity(kicad_erc::ErceT::SingleGlobalLabel, Severity::Warning);

    let violations = run_erc(&graph, &settings, false);

    let mut counts: BTreeMap<Key, usize> = BTreeMap::new();
    for v in &violations {
        // master-added root-hierarchical-label check shares the
        // `pin_not_connected` code; 9.0.2 lacks it. Re-key it so it is filtered
        // like other master-only checks (validated by qa label-not-connected
        // tests, which assert master's count).
        if v.code == kicad_erc::ErceT::PinNotConnected
            && v.message.contains("in root sheet cannot be connected")
        {
            continue;
        }
        let key = normalize_key(item_info(v.code).settings_key).to_string();
        if IGNORED_KEYS.contains(&key.as_str()) {
            continue;
        }
        let path = graph.sheets().paths[v.sheet.min(graph.sheets().paths.len() - 1)]
            .path_human_readable(graph.schematic(), false, false);
        let x = v.pos.x as f64 / 1e6;
        let y = v.pos.y as f64 / 1e6;
        *counts.entry((key, path, round_um(x), round_um(y))).or_insert(0) += 1;
    }

    counts
}

fn data(rel: &str) -> PathBuf {
    PathBuf::from("/root/workspace/kicad/qa/data/eeschema").join(rel)
}

/// Codes whose *position/attribution* legitimately differs between 9.0.2 and
/// master, so they are compared by per-(code, sheet) COUNT instead of exact
/// position. Each is independently validated against master behaviour by a
/// ported qa test.
///
/// * `unconnected_wire_endpoint`: master's `SCH_LINE::UpdateDanglingState`
///   frees touching wire endpoints differently than 9.0.2, so which endpoint
///   of a multi-wire junction is flagged differs (the *count* of dangling
///   endpoints per sheet is stable). qa: `test_erc_unconnected_wire_endpoints`,
///   `test_erc_wire_bus_entry`.
/// * `multiple_net_names` (`ERCE_DRIVER_CONFLICT`): the marker lands on the
///   "secondary" driver, and which driver is secondary depends on item
///   iteration order (documented in kicad-sch-conn COVERAGE.md). Count is
///   stable.
/// * `endpoint_off_grid`: for bus / bus-entry items both connection points may
///   be off-grid; which endpoint's marker is enumerated first differs between
///   9.0.2 and master, but the per-sheet count is stable. qa:
///   `test_erc_wire_bus_entry`.
/// * `different_unit_net` (`ERCE_DIFFERENT_UNIT_NET`): the marker lands on the
///   first-seen of the two conflicting shared pins; which is "first" depends on
///   net-map iteration order. Count is stable. qa: `test_erc_shared_pin_multiunit`.
const COUNT_ONLY_KEYS: &[&str] = &[
    "unconnected_wire_endpoint",
    "multiple_net_names",
    "endpoint_off_grid",
    "different_unit_net",
];

/// Per-fixture whitelist of (fixture stem, code) positional mismatches that are
/// genuine 9.0.2-vs-master differences, each justified in one line.
fn is_whitelisted(stem: &str, key: &Key) -> bool {
    matches!(
        (stem, key.0.as_str()),
        // 9.0.2 does not flag a global power pin whose value exactly equals a
        // local label on the *same net* as same_local_global; master's
        // TestSameLocalGlobalLabel does. (The capitalization fixture's intent
        // is only the three `similar_*` warnings.)
        ("issue16897", "same_local_global_label")
    )
}

/// Sheet-insensitive whitelist (code only): per-fixture master-vs-9.0.2 gaps.
fn is_whitelisted_si(stem: &str, key: &(String, i64, i64)) -> bool {
    matches!(
        (stem, key.0.as_str()),
        // issue19646 exercises master's bus-member-label-with-local-pins rule
        // (`ercCheckLabels` bus-parent credit path), which is master-only.
        // master reports 5 `label_dangling`; 9.0.2 reports 0. Validated by the
        // ported qa test `test_erc_bus_member_label_local_pins` (expects 5).
        ("issue19646", "label_dangling")
    )
}

/// Codes whose *sheet attribution* legitimately differs for shared screens (a
/// screen instantiated by multiple sheet paths): the C++ reports the violation
/// on the specific subgraph instance it processes first, which depends on
/// subgraph iteration order. Compared by (code, x, y) ignoring the sheet path.
///
/// qa: `test_erc_global_labels` (`ERCSingleGlobalLabels` / issue13212 uses two
/// instances of one sub-screen).
const SHEET_INSENSITIVE_KEYS: &[&str] = &["label_dangling", "single_global_label"];

/// Partition a position-keyed multiset into:
/// - exact (code, sheet, x, y),
/// - count-only (code, sheet),
/// - sheet-insensitive (code, x, y).
#[allow(clippy::type_complexity)]
fn split_count_only(
    counts: &BTreeMap<Key, usize>,
) -> (
    BTreeMap<Key, usize>,
    BTreeMap<(String, String), usize>,
    BTreeMap<(String, i64, i64), usize>,
) {
    let mut exact = BTreeMap::new();
    let mut by_sheet = BTreeMap::new();
    let mut sheet_insensitive = BTreeMap::new();
    for (k, &n) in counts {
        if COUNT_ONLY_KEYS.contains(&k.0.as_str()) {
            *by_sheet.entry((k.0.clone(), k.1.clone())).or_insert(0) += n;
        } else if SHEET_INSENSITIVE_KEYS.contains(&k.0.as_str()) {
            *sheet_insensitive.entry((k.0.clone(), k.2, k.3)).or_insert(0) += n;
        } else {
            exact.insert(k.clone(), n);
        }
    }
    (exact, by_sheet, sheet_insensitive)
}

/// `Ok(true)` = compared & matched, `Ok(false)` = skipped (unloadable by
/// 9.0.2), `Err` = mismatch.
fn compare(sch_path: &Path) -> Result<bool, String> {
    let Some(oracle) = oracle_violations(sch_path) else {
        return Ok(false);
    };
    let ours = our_violations(sch_path);

    let stem = sch_path.file_stem().unwrap().to_string_lossy().to_string();

    let (oracle_exact, oracle_cnt, oracle_si) = split_count_only(&oracle);
    let (ours_exact, ours_cnt, ours_si) = split_count_only(&ours);

    let mut diffs = Vec::new();

    let mut all_keys: std::collections::BTreeSet<&Key> = std::collections::BTreeSet::new();
    all_keys.extend(oracle_exact.keys());
    all_keys.extend(ours_exact.keys());
    for k in all_keys {
        let o = oracle_exact.get(k).copied().unwrap_or(0);
        let r = ours_exact.get(k).copied().unwrap_or(0);
        if o != r && !is_whitelisted(&stem, k) {
            diffs.push(format!("  {:?}: oracle={} ours={}", k, o, r));
        }
    }

    let mut all_cnt: std::collections::BTreeSet<&(String, String)> =
        std::collections::BTreeSet::new();
    all_cnt.extend(oracle_cnt.keys());
    all_cnt.extend(ours_cnt.keys());
    for k in all_cnt {
        let o = oracle_cnt.get(k).copied().unwrap_or(0);
        let r = ours_cnt.get(k).copied().unwrap_or(0);
        if o != r {
            diffs.push(format!("  (count-only) {:?}: oracle={} ours={}", k, o, r));
        }
    }

    let mut all_si: std::collections::BTreeSet<&(String, i64, i64)> =
        std::collections::BTreeSet::new();
    all_si.extend(oracle_si.keys());
    all_si.extend(ours_si.keys());
    for k in all_si {
        let o = oracle_si.get(k).copied().unwrap_or(0);
        let r = ours_si.get(k).copied().unwrap_or(0);
        if o != r && !is_whitelisted_si(&stem, k) {
            diffs.push(format!("  (sheet-insensitive) {:?}: oracle={} ours={}", k, o, r));
        }
    }

    if diffs.is_empty() {
        Ok(true)
    } else {
        Err(format!(
            "ERC mismatch for {}:\n{}",
            sch_path.display(),
            diffs.join("\n")
        ))
    }
}

/// The diverse corpus (≥15) including ERC qa fixtures.
fn corpus() -> Vec<PathBuf> {
    vec![
        data("NoConnectOnPin.kicad_sch"),
        data("NoConnectOnLine.kicad_sch"),
        data("NoConnectOnLineWithLabel.kicad_sch"),
        data("NoConnectOnLineWithGlobalLabel.kicad_sch"),
        data("NoConnectPinsConnectedByLine.kicad_sch"),
        data("NoConnectPinsConnectedByLabel.kicad_sch"),
        data("erc_pin_not_connected_basic.kicad_sch"),
        data("issue7203.kicad_sch"),
        data("issue11926.kicad_sch"),
        data("issue10430.kicad_sch"),
        data("erc_directive_label_not_connected.kicad_sch"),
        data("erc_multiple_pin_to_pin.kicad_sch"),
        data("erc_wire_endpoints.kicad_sch"),
        data("unconnected_bus_entry_qa.kicad_sch"),
        data("issue6588.kicad_sch"),
        data("issue9367.kicad_sch"),
        data("erc_label_test.kicad_sch"),
        data("issue16897.kicad_sch"),
        data("same_local_global_power.kicad_sch"),
        data("ground_pin_test_error.kicad_sch"),
        data("ground_pin_test_ok.kicad_sch"),
        data("ground_pin_test_mixed.kicad_sch"),
        data("issue17870.kicad_sch"),
        data("issue18346.kicad_sch"),
        data("NoConnectOnLineWithHierarchicalLabel.kicad_sch"),
        data("issue10926_1.kicad_sch"),
        data("issue12814.kicad_sch"),
        data("issue13212.kicad_sch"),
        data("issue19646/issue19646.kicad_sch"),
        data("issue1768/issue1768.kicad_sch"),
        data("issue22854/test.kicad_sch"),
    ]
}

#[test]
fn erc_oracle_corpus() {
    if Command::new("kicad-cli").arg("version").output().is_err() {
        eprintln!("kicad-cli not available; skipping oracle test");
        return;
    }

    let mut failures = Vec::new();
    let mut ran = 0;

    for path in corpus() {
        if !path.exists() {
            eprintln!("fixture missing, skipping: {}", path.display());
            continue;
        }
        match compare(&path) {
            Ok(true) => ran += 1,
            Ok(false) => eprintln!("9.0.2 cannot load, skipping oracle: {}", path.display()),
            Err(e) => {
                ran += 1;
                failures.push(e);
            }
        }
    }

    eprintln!("oracle compared {} fixtures", ran);
    assert!(ran >= 15, "expected at least 15 oracle-comparable fixtures, ran {}", ran);

    if !failures.is_empty() {
        panic!(
            "{} of {} fixtures diverged:\n\n{}",
            failures.len(),
            ran,
            failures.join("\n\n")
        );
    }
}
