//! Repro suite — FRICTION CATALOG §11 CONFIGURATION / CORRECTNESS GOTCHAS.
//! See `scratch/route-jlc/PCBR_AGENT_FRICTION.md`. The §11.1 test asserts the
//! CORRECT behaviour (so it fails today); §11.2 is a documented SKIP.
//! Run: `cargo test -p pcbr --test section_11_config_gotchas -- --ignored`.

mod common;
use common::*;

/// §11.1 — pcbr silently loads the sibling `.kicad_pro` by basename for the
/// clearance/netclass rules: `route`/`fill`/`conflicts`/`drc` behave differently
/// depending on whether a matching `.kicad_pro` is present, with NO indication of
/// which rules are in effect. A subagent probed routes on a renamed copy lacking
/// the netclass rules, got a bogus early "routed cleanly," then had to redo
/// everything against the real rules.
///
/// We reproduce the SILENT divergence and assert pcbr SIGNALS which rules apply.
/// Setup uses only the harness CLI: tighten the Default netclass clearance to
/// 1.0 mm via `pcbr netclass` (writing the sibling `board.kicad_pro`). With that
/// project present, `drc` reports hundreds of clearance violations; delete the
/// project and the SAME board reports 0 — a silent flip with no mention of the
/// project/netclass anywhere in the output.
///
/// CORRECT: the project-absent `drc` output should SIGNAL the rules source
/// (name the netclass/project in effect, or WARN that the `.kicad_pro` is missing
/// so board-default rules are being used) instead of silently giving a different
/// answer. We assert that signal appears in the no-project output; today it does not.
#[test]
#[ignore = "pcbr bug §11.1: drc/conflicts silently flip on the sibling .kicad_pro with no rules-in-effect signal"]
fn drc_signals_which_netclass_rules_are_in_effect() {
    // Start from the fixture WITH its sibling project, then tighten Default
    // clearance so the project's rules visibly disagree with the board default.
    let b = Board::fixture("routed");
    let nc = pcbr_board(&b, "netclass", &["--class", "Default", "--clearance", "1.0"]);
    assert!(nc.ok(), "netclass edit should succeed; got: {}", nc.out());

    // WITH the project: the tightened netclass rule produces clearance violations.
    let with_pro = pcbr_board(&b, "drc", &["--json"]).json();
    let n_with = with_pro["count"].as_i64().unwrap_or(-1);
    assert!(
        n_with > 0,
        "precondition: with the 1.0 mm-clearance project, drc should flag \
         violations on the tightly-routed board; got {n_with}"
    );

    // Remove the sibling project; the SAME board now silently reports 0 violations
    // (board-default rules) with no hint that the rule source changed.
    std::fs::remove_file(b.dir().join("board.kicad_pro")).expect("remove .kicad_pro");
    let no_pro = pcbr_board(&b, "drc", &[]);
    let txt = no_pro.out().to_lowercase();
    let n_without = pcbr_board(&b, "drc", &["--json"]).json()["count"]
        .as_i64()
        .unwrap_or(-1);

    // Demonstrate the silent divergence in the failure message...
    assert!(
        txt.contains("netclass")
            || txt.contains("net class")
            || txt.contains("kicad_pro")
            || txt.contains("project")
            || txt.contains("board default")
            || txt.contains("no project"),
        "drc gives a different answer with vs without the sibling .kicad_pro \
         ({n_with} violations WITH the project's 1.0 mm clearance, {n_without} WITHOUT) \
         but never SIGNALS which rules are in effect — it should name the netclass/\
         project, or WARN the .kicad_pro is missing so board-default rules apply. \
         drc output was: {}",
        no_pro.out()
    );
}

/// §11.2 — A pcbr TEST temp-file collision (two unit tests sharing a PID-based
/// filename) produced a spurious `die()` / `exit status: 2` that *looked* like
/// the freeze bug reproducing; unique paths fixed it.
///
/// SKIPPED (pcbr TEST-harness bug, not the CLI): this was a defect in pcbr's own
/// internal test harness (a shared temp filename), not in the `pcbr` binary's
/// behaviour, and it is moot for THIS suite — `common::Board` already gives each
/// test a unique `tempfile::tempdir()`, so there is no shared-PID path to collide
/// on. There is no CLI behaviour to assert; documented here so the catalog item
/// is accounted for.
#[test]
#[ignore = "SKIP §11.2: temp-file PID collision was a pcbr unit-test-harness bug, not the CLI"]
fn temp_file_pid_collision_skip() {
    // Intentionally empty: documented skip, NOT a reproduction.
    // (This suite's Board::fixture uses a unique tempdir per test, so the
    // original shared-PID-filename collision cannot occur here.)
}
