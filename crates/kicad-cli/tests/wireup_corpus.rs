//! End-to-end CLI tests for the wave-B wired commands (`sch export netlist`,
//! `sch export python-bom`, `sch erc`, `pcb drc`), comparing this binary's
//! behaviour and output against the system `kicad-cli` 9.0.2 oracle.
//!
//! Content parity is asserted modulo the *same* normalizations the underlying
//! pipeline crates' oracle suites already document (date/tool stamps, the
//! cwd-relative `Sheetfile`, the legacy `~` datasheet sentinel for DRC/ERC the
//! type+uuid violation multiset). Exit-code and error-text parity is asserted
//! byte-exactly.

use std::path::Path;
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_kicad-cli-rs");
const QA_SCH: &str = "/root/workspace/kicad/qa/data/eeschema";
const QA_PCB: &str = "/root/workspace/kicad/qa/data/pcbnew";

fn oracle_available() -> bool {
    Command::new("kicad-cli").arg("version").output().is_ok()
}

fn run_bin(args: &[&str]) -> (String, String, i32) {
    let out = Command::new(BIN).args(args).output().expect("run binary");
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        out.status.code().unwrap_or(-1),
    )
}

fn run_oracle(args: &[&str]) -> (String, String, i32) {
    let out = Command::new("kicad-cli").args(args).output().expect("run oracle");
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        out.status.code().unwrap_or(-1),
    )
}

/// Normalize a netlist/xml file the way the kicad-netlist oracle does for the
/// volatile + whitelisted fields, so byte-comparison is meaningful.
fn normalize_netlist(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in s.lines() {
        let l = line.trim_start();
        // Volatile date/tool stamps.
        if (l.starts_with("(date \"") || l.starts_with("<date>")) && line.contains('T') {
            out.push("__DATE__".into());
            continue;
        }
        if l.starts_with("(tool ") || l.starts_with("<tool>") {
            out.push("__TOOL__".into());
            continue;
        }
        // orcadpcb2 / allegro / cadstar header lines carry embedded stamps.
        if l.starts_with("{ EESchema") || l.starts_with("( { EESchema") {
            out.push("__HEADER__".into());
            continue;
        }
        if l.starts_with(".TIM ") || l.starts_with("(Date:") || l.starts_with(".APP ") {
            out.push("__HEADER__".into());
            continue;
        }
        // Whitelist: cwd-relative Sheetfile path.
        if l.starts_with("(property (name \"Sheetfile\")")
            || l.starts_with("<property name=\"Sheetfile\"")
        {
            out.push("__SHEETFILE__".into());
            continue;
        }
        // Whitelist: legacy `~` datasheet/docs sentinel (parser-level
        // divergence, documented in kicad-netlist COVERAGE). Both s-expr and
        // XML flavours, in both `~` (9.0.2) and empty (master) forms.
        if l == "(docs \"~\")" || l == "<docs>~</docs>" {
            continue;
        }
        if l.contains("(field (name \"Datasheet\") \"~\")")
            || l.contains("(field (name \"Datasheet\"))")
            || l == "<field name=\"Datasheet\">~</field>"
            || l == "<field name=\"Datasheet\"/>"
        {
            continue;
        }
        out.push(line.to_string());
    }
    out
}

// ---------------------------------------------------------------------------
// sch export netlist
// ---------------------------------------------------------------------------

#[test]
fn netlist_all_formats_match_oracle() {
    if !oracle_available() {
        eprintln!("kicad-cli not available; skipping");
        return;
    }
    let sch = format!("{QA_SCH}/issue7203.kicad_sch");
    let dir = tempfile::tempdir().unwrap();

    for fmt in ["kicadsexpr", "kicadxml", "orcadpcb2", "cadstar", "pads", "allegro"] {
        let mine = dir.path().join(format!("m.{fmt}"));
        let orac = dir.path().join(format!("o.{fmt}"));
        let (_o, _e, c) = run_bin(&[
            "sch", "export", "netlist", "--format", fmt, "-o",
            mine.to_str().unwrap(), &sch,
        ]);
        assert_eq!(c, 0, "mine exit for {fmt}");
        let (_, _, oc) = run_oracle(&[
            "sch", "export", "netlist", "--format", fmt, "-o",
            orac.to_str().unwrap(), &sch,
        ]);
        assert_eq!(oc, 0, "oracle exit for {fmt}");

        let mt = std::fs::read_to_string(&mine).unwrap();
        let ot = std::fs::read_to_string(&orac).unwrap();
        let mn = normalize_netlist(&mt);
        let on = normalize_netlist(&ot);
        if fmt == "allegro" {
            // NOTE(kicad parity): `export_allegro` follows current *master*
            // (quoted device lines, `$END`, inline first node); the 9.0.2
            // oracle emits the older flavour with different packaging
            // semantics, so compare the `$NETS` graph semantically (see
            // kicad-netlist/tests/oracle.rs::oracle_allegro). Master-format
            // byte parity is proven by the upstream pytest golden
            // `basic_test.netlist.allegro` (test_sch.py).
            assert_eq!(
                allegro_net_lines(&mt),
                allegro_net_lines(&ot),
                "allegro $NETS graph mismatch"
            );
        } else if fmt == "pads" {
            // pads: 9.0.2 emits nets in hash order; compare as a sorted line
            // set (master sorts, and kicad-netlist follows master).
            let mut a = mn.clone();
            let mut b = on.clone();
            a.sort();
            b.sort();
            assert_eq!(a, b, "{fmt} netlist mismatch (sorted)");
        } else {
            assert_eq!(mn, on, "{fmt} netlist mismatch");
        }
    }
}

#[test]
fn netlist_missing_file_exit_and_message() {
    if !oracle_available() {
        return;
    }
    let (o, e, c) = run_bin(&["sch", "export", "netlist", "/tmp/does_not_exist.kicad_sch"]);
    let (oo, oe, oc) = run_oracle(&["sch", "export", "netlist", "/tmp/does_not_exist.kicad_sch"]);
    assert_eq!(c, 3);
    assert_eq!((o, e, c), (oo, oe, oc));
}

#[test]
fn netlist_bad_format_exit_and_message() {
    if !oracle_available() {
        return;
    }
    let sch = format!("{QA_SCH}/issue7203.kicad_sch");
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("x");
    let (o, e, c) = run_bin(&[
        "sch", "export", "netlist", "--format", "bogus", "-o", out.to_str().unwrap(), &sch,
    ]);
    let (oo, oe, oc) = run_oracle(&[
        "sch", "export", "netlist", "--format", "bogus", "-o", out.to_str().unwrap(), &sch,
    ]);
    assert_eq!(c, 1);
    assert_eq!((o, e, c), (oo, oe, oc));
}

#[test]
fn netlist_spice_documented_not_implemented() {
    // SPICE is deliberately not ported: a non-zero exit + diagnostic, no file.
    let sch = format!("{QA_SCH}/issue7203.kicad_sch");
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("x.cir");
    let (_o, e, c) = run_bin(&[
        "sch", "export", "netlist", "--format", "spice", "-o", out.to_str().unwrap(), &sch,
    ]);
    assert_ne!(c, 0);
    assert!(e.contains("not implemented"));
    assert!(!out.exists());
}

#[test]
fn netlist_default_output_name() {
    let sch = format!("{QA_SCH}/issue7203.kicad_sch");
    let dir = tempfile::tempdir().unwrap();
    let copied = dir.path().join("design.kicad_sch");
    std::fs::copy(&sch, &copied).unwrap();
    let (_o, _e, c) = run_bin(&["sch", "export", "netlist", copied.to_str().unwrap()]);
    assert_eq!(c, 0);
    // Default: <name>.net alongside the schematic.
    assert!(dir.path().join("design.net").exists());
}

// ---------------------------------------------------------------------------
// sch export python-bom
// ---------------------------------------------------------------------------

#[test]
fn python_bom_matches_oracle() {
    if !oracle_available() {
        return;
    }
    let sch = format!("{QA_SCH}/issue7203.kicad_sch");
    let dir = tempfile::tempdir().unwrap();
    let mine = dir.path().join("m-bom.xml");
    let orac = dir.path().join("o-bom.xml");
    let (o, _e, c) = run_bin(&["sch", "export", "python-bom", "-o", mine.to_str().unwrap(), &sch]);
    assert_eq!(c, 0);
    assert!(o.starts_with("Wrote bill of materials to '"));
    let (oo, _, oc) = run_oracle(&["sch", "export", "python-bom", "-o", orac.to_str().unwrap(), &sch]);
    assert_eq!(oc, 0);
    // stdout shape matches (path differs by tempdir; assert the prefix form).
    assert!(oo.starts_with("Wrote bill of materials to '"));

    let mn = normalize_netlist(&std::fs::read_to_string(&mine).unwrap());
    let on = normalize_netlist(&std::fs::read_to_string(&orac).unwrap());
    assert_eq!(mn, on, "python-bom xml mismatch");
}

#[test]
fn python_bom_default_output_name() {
    let sch = format!("{QA_SCH}/issue7203.kicad_sch");
    let dir = tempfile::tempdir().unwrap();
    let copied = dir.path().join("design.kicad_sch");
    std::fs::copy(&sch, &copied).unwrap();
    let (_o, _e, c) = run_bin(&["sch", "export", "python-bom", copied.to_str().unwrap()]);
    assert_eq!(c, 0);
    assert!(dir.path().join("design-bom.xml").exists());
}

// ---------------------------------------------------------------------------
// sch erc
// ---------------------------------------------------------------------------

/// ERC checks this CLI port cannot produce (lib tables / footprints / sim /
/// text vars / net chains), filtered from BOTH sides — mirrors the kicad-erc
/// oracle's IGNORED_KEYS.
const ERC_IGNORED: &[&str] = &[
    "lib_symbol_issues",
    "lib_symbol_mismatch",
    "footprint_link_issues",
    "footprint_filter",
    "simulation_model_issue",
    "unresolved_variable",
    "undefined_netclass",
];

fn erc_vios(json: &str, ignored: &[&str]) -> Vec<(String, Vec<String>)> {
    let doc: serde_json::Value = serde_json::from_str(json).unwrap();
    let mut out = Vec::new();
    if let Some(sheets) = doc.get("sheets").and_then(|s| s.as_array()) {
        for sheet in sheets {
            if let Some(vs) = sheet.get("violations").and_then(|v| v.as_array()) {
                for v in vs {
                    let ty = v["type"].as_str().unwrap_or("").to_string();
                    if ignored.contains(&ty.as_str()) {
                        continue;
                    }
                    let mut uuids: Vec<String> = v["items"]
                        .as_array()
                        .map(|i| i.iter().map(|x| x["uuid"].as_str().unwrap_or("").to_string()).collect())
                        .unwrap_or_default();
                    uuids.sort();
                    out.push((ty, uuids));
                }
            }
        }
    }
    out.sort();
    out
}

#[test]
fn erc_units_and_format_validation_match_oracle() {
    if !oracle_available() {
        return;
    }
    let sch = format!("{QA_SCH}/issue7203.kicad_sch");
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("x");
    // bad units
    let (o, e, c) = run_bin(&["sch", "erc", "--units", "furlong", "-o", out.to_str().unwrap(), &sch]);
    let (oo, oe, oc) = run_oracle(&["sch", "erc", "--units", "furlong", "-o", out.to_str().unwrap(), &sch]);
    assert_eq!((o, e, c), (oo, oe, oc));
    // bad format
    let (o, e, c) = run_bin(&["sch", "erc", "--format", "bogus", "-o", out.to_str().unwrap(), &sch]);
    let (oo, oe, oc) = run_oracle(&["sch", "erc", "--format", "bogus", "-o", out.to_str().unwrap(), &sch]);
    assert_eq!((o, e, c), (oo, oe, oc));
}

#[test]
fn erc_json_violation_multiset_matches_oracle() {
    if !oracle_available() {
        return;
    }
    // Fixtures the kicad-erc oracle confirms (no per-fixture code-rename
    // whitelist needed once lib/footprint/etc. checks are filtered out).
    for stem in ["NoConnectOnPin", "erc_pin_not_connected_basic", "ground_pin_test_error"] {
        let sch = format!("{QA_SCH}/{stem}.kicad_sch");
        if !Path::new(&sch).is_file() {
            continue;
        }
        let dir = tempfile::tempdir().unwrap();
        let mine = dir.path().join("m.json");
        let orac = dir.path().join("o.json");
        let (_o, _e, c) =
            run_bin(&["sch", "erc", "--format", "json", "--severity-all", "-o", mine.to_str().unwrap(), &sch]);
        assert_eq!(c, 0, "{stem} mine exit");
        let (_, _, oc) = run_oracle(&[
            "sch", "erc", "--format", "json", "--severity-all", "-o", orac.to_str().unwrap(), &sch,
        ]);
        if oc != 0 || !orac.exists() {
            continue; // 9.0.2 cannot load this fixture
        }
        let mv = erc_vios(&std::fs::read_to_string(&mine).unwrap(), ERC_IGNORED);
        let ov = erc_vios(&std::fs::read_to_string(&orac).unwrap(), ERC_IGNORED);
        assert_eq!(mv, ov, "{stem} ERC violation multiset mismatch");
    }
}

#[test]
fn erc_default_output_and_summary() {
    let sch = format!("{QA_SCH}/NoConnectOnPin.kicad_sch");
    if !Path::new(&sch).is_file() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let copied = dir.path().join("design.kicad_sch");
    std::fs::copy(&sch, &copied).unwrap();
    let (o, _e, c) = run_bin(&["sch", "erc", copied.to_str().unwrap()]);
    assert_eq!(c, 0);
    assert!(o.contains("Found ") && o.contains(" violations\n"));
    assert!(o.contains("Saved ERC Report to "));
    assert!(dir.path().join("design-erc.rpt").exists());
}

/// The stdout error/warning split (kicad-cli-rs extension, see
/// `handlers/sch_erc.rs`).  `Found N violations` stays byte-faithful to
/// upstream; the split is an *additional* line, sourced from
/// `ErcReport::counts()` so it cannot drift from the `.rpt` footer.
#[test]
fn erc_stdout_splits_errors_from_warnings() {
    let sch = format!("{QA_SCH}/erc_label_test.kicad_sch");
    if !Path::new(&sch).is_file() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let copied = dir.path().join("design.kicad_sch");
    std::fs::copy(&sch, &copied).unwrap();
    let (o, _e, c) = run_bin(&["sch", "erc", copied.to_str().unwrap()]);
    assert_eq!(c, 0);

    // Upstream line unchanged.
    let total: usize = o
        .lines()
        .find_map(|l| l.strip_prefix("Found ")?.strip_suffix(" violations")?.parse().ok())
        .expect("upstream 'Found N violations' line");

    let split = o
        .lines()
        .find(|l| l.starts_with("Errors "))
        .expect("stdout must split errors from warnings");
    let nums: Vec<usize> = split
        .split_whitespace()
        .filter_map(|t| t.parse().ok())
        .collect();
    assert_eq!(nums.len(), 2, "expected 'Errors E  Warnings W', got {split:?}");
    assert!(nums[0] > 0 && nums[1] > 0, "fixture should have both: {split:?}");

    // Consistent with the report footer, which is what `counts()` feeds.
    let rpt = std::fs::read_to_string(dir.path().join("design-erc.rpt")).unwrap();
    assert!(
        rpt.contains(&format!(
            "** ERC messages: {total}  Errors {}  Warnings {}",
            nums[0], nums[1]
        )),
        "stdout split must match the .rpt footer:\n{rpt}"
    );
}

/// `--erc-severity <rule_id>=level` (kicad-cli-rs extension): the CLI spelling
/// of a `.kicad_pro` `erc.rule_severities` entry.
#[test]
fn erc_severity_override_suppresses_a_rule() {
    let sch = format!("{QA_SCH}/erc_label_test.kicad_sch");
    if !Path::new(&sch).is_file() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let copied = dir.path().join("design.kicad_sch");
    std::fs::copy(&sch, &copied).unwrap();

    let (base, _e, c) = run_bin(&["sch", "erc", copied.to_str().unwrap()]);
    assert_eq!(c, 0);
    let base_rpt = std::fs::read_to_string(dir.path().join("design-erc.rpt")).unwrap();
    assert!(
        base_rpt.contains("[lib_symbol_issues]"),
        "fixture must raise lib_symbol_issues to make this test meaningful"
    );

    let (muted, _e, c) = run_bin(&[
        "sch",
        "erc",
        "--erc-severity",
        "lib_symbol_issues=ignore",
        copied.to_str().unwrap(),
    ]);
    assert_eq!(c, 0);
    let muted_rpt = std::fs::read_to_string(dir.path().join("design-erc.rpt")).unwrap();
    assert!(
        !muted_rpt.contains("[lib_symbol_issues]"),
        "--erc-severity ...=ignore must suppress the rule:\n{muted_rpt}"
    );

    let n = |s: &str| -> usize {
        s.lines()
            .find_map(|l| l.strip_prefix("Found ")?.strip_suffix(" violations")?.parse().ok())
            .unwrap()
    };
    assert!(n(&muted) < n(&base), "suppressing a rule must lower the count");
}

/// Bad `--erc-severity` input fails loudly (ERR_ARGS) rather than silently
/// doing nothing.
#[test]
fn erc_severity_override_rejects_bad_input() {
    let sch = format!("{QA_SCH}/erc_label_test.kicad_sch");
    if !Path::new(&sch).is_file() {
        return;
    }
    for spec in ["lib_symbol_issues=nope", "bogus_rule=ignore", "no_equals_sign"] {
        let (_o, e, c) = run_bin(&["sch", "erc", "--erc-severity", spec, &sch]);
        assert_eq!(c, 1, "{spec}: expected ERR_ARGS");
        assert!(!e.is_empty(), "{spec}: expected a diagnostic on stderr");
    }
}

// ---------------------------------------------------------------------------
// pcb drc
// ---------------------------------------------------------------------------

/// The DRC violation codes this CLI port's clearance-family providers own
/// (the only providers it currently runs — see COVERAGE.md). Used to filter
/// BOTH sides.
const DRC_OWNED: &[&str] = &[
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

fn drc_vios(json: &str) -> Vec<(String, Vec<String>)> {
    let doc: serde_json::Value = serde_json::from_str(json).unwrap();
    let mut out = Vec::new();
    if let Some(vs) = doc.get("violations").and_then(|v| v.as_array()) {
        for v in vs {
            let ty = v["type"].as_str().unwrap_or("").to_string();
            if !DRC_OWNED.contains(&ty.as_str()) {
                continue;
            }
            let mut uuids: Vec<String> = v["items"]
                .as_array()
                .map(|i| i.iter().map(|x| x["uuid"].as_str().unwrap_or("").to_string()).collect())
                .unwrap_or_default();
            uuids.sort();
            out.push((ty, uuids));
        }
    }
    out.sort();
    out
}

#[test]
fn drc_clearance_family_multiset_matches_oracle() {
    if !oracle_available() {
        return;
    }
    for stem in ["issue8003", "intersectingzones"] {
        let board = format!("{QA_PCB}/{stem}.kicad_pcb");
        if !Path::new(&board).is_file() {
            continue;
        }
        let dir = tempfile::tempdir().unwrap();
        let mine = dir.path().join("m.json");
        let orac = dir.path().join("o.json");
        let (_o, _e, c) = run_bin(&[
            "pcb", "drc", "--format", "json", "--severity-all", "--all-track-errors",
            "-o", mine.to_str().unwrap(), &board,
        ]);
        assert_eq!(c, 0, "{stem} mine exit");
        let (_, _, oc) = run_oracle(&[
            "pcb", "drc", "--format", "json", "--severity-all", "--all-track-errors",
            "-o", orac.to_str().unwrap(), &board,
        ]);
        if oc != 0 || !orac.exists() {
            continue;
        }
        let mv = drc_vios(&std::fs::read_to_string(&mine).unwrap());
        let ov = drc_vios(&std::fs::read_to_string(&orac).unwrap());
        assert_eq!(mv, ov, "{stem} DRC clearance-family multiset mismatch");
    }
}

#[test]
fn drc_units_format_validation_match_oracle() {
    if !oracle_available() {
        return;
    }
    let board = format!("{QA_PCB}/issue8003.kicad_pcb");
    if !Path::new(&board).is_file() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("x");
    let (o, e, c) = run_bin(&["pcb", "drc", "--units", "furlong", "-o", out.to_str().unwrap(), &board]);
    let (oo, oe, oc) = run_oracle(&["pcb", "drc", "--units", "furlong", "-o", out.to_str().unwrap(), &board]);
    assert_eq!((o, e, c), (oo, oe, oc), "bad-units parity");

    let (o, e, c) = run_bin(&["pcb", "drc", "--format", "bogus", "-o", out.to_str().unwrap(), &board]);
    let (oo, oe, oc) = run_oracle(&["pcb", "drc", "--format", "bogus", "-o", out.to_str().unwrap(), &board]);
    assert_eq!((o, e, c), (oo, oe, oc), "bad-format parity");
}

#[test]
fn drc_missing_file_matches_oracle() {
    if !oracle_available() {
        return;
    }
    let (o, e, c) = run_bin(&["pcb", "drc", "/tmp/no_such_board.kicad_pcb"]);
    let (oo, oe, oc) = run_oracle(&["pcb", "drc", "/tmp/no_such_board.kicad_pcb"]);
    assert_eq!(c, 3);
    assert_eq!((o, e, c), (oo, oe, oc));
}

#[test]
fn drc_exit_code_violations() {
    // On a board where the clearance family fires, --exit-code-violations
    // returns ERR_RC_VIOLATIONS (5).
    let board = format!("{QA_PCB}/issue8003.kicad_pcb");
    if !Path::new(&board).is_file() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("d.json");
    let (_o, _e, c) = run_bin(&[
        "pcb", "drc", "--format", "json", "--severity-all", "--exit-code-violations",
        "-o", out.to_str().unwrap(), &board,
    ]);
    assert_eq!(c, 5);
}

#[test]
fn drc_default_output_and_summary() {
    let board = format!("{QA_PCB}/issue8003.kicad_pcb");
    if !Path::new(&board).is_file() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let copied = dir.path().join("brd.kicad_pcb");
    std::fs::copy(&board, &copied).unwrap();
    let (o, _e, c) = run_bin(&["pcb", "drc", copied.to_str().unwrap()]);
    assert_eq!(c, 0);
    assert!(o.contains("Found ") && o.contains(" violations\n"));
    assert!(o.contains("Found 0 unconnected items\n"));
    assert!(o.contains("Saved DRC Report to "));
    assert!(dir.path().join("brd-drc.rpt").exists());
}

/// Parse an allegro netlist's `$NETS` section into sorted `net\tnode` lines —
/// handles both the 9.0.2 (`NAME;,` + continuation lines) and master
/// (`NAME; node,` inline) flavours. Mirror of
/// `kicad-netlist/tests/oracle.rs::allegro_net_lines`.
fn allegro_net_lines(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_nets = false;
    let mut current = String::new();

    let push_nodes = |net: &str, frag: &str, out: &mut Vec<String>| {
        for node in frag.split(',') {
            let node = node.trim();
            if !node.is_empty() {
                out.push(format!("{net}\t{node}"));
            }
        }
    };

    for line in s.lines() {
        let trimmed = line.trim_end();
        if trimmed == "$NETS" {
            in_nets = true;
            continue;
        }
        if !in_nets {
            continue;
        }
        if trimmed.starts_with('$') {
            break;
        }
        if let Some(stripped) = trimmed.strip_prefix('\t') {
            push_nodes(&current, stripped, &mut out);
        } else if let Some(semi) = trimmed.rfind(';') {
            current = trimmed[..semi].trim().to_owned();
            push_nodes(&current.clone(), &trimmed[semi + 1..], &mut out);
        }
    }

    out.sort();
    out
}
