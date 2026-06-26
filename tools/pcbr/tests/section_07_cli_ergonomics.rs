//! Repro suite — FRICTION CATALOG §7 CLI ERGONOMICS.
//! Each test asserts the ergonomic behaviour the agents wanted; it fails today.
//! Run: `cargo test -p pcbr --test section_07_cli_ergonomics -- --ignored`.
//!
//! Not separately reproduced here (documented-only in the catalog): §7.3 flag
//! vocabulary inconsistency (covered by §3.4's `freeze --net` test), §7.4 the
//! `+`-prefixed-net shell-quoting footgun (a shell concern, not a pcbr API bug),
//! and §7.7 `--json` schema surprises (covered structurally by §6.4).

mod common;
use common::*;

/// §7.1 — a flag before the subcommand (`pcbr --board B status`) fails with the
/// misleading "unknown command '--board'". Correct: tolerate flag-before-subcommand.
#[test]
#[ignore = "pcbr bug §7.1: `pcbr --board B status` -> unknown command '--board'"]
fn flag_before_subcommand_is_tolerated() {
    let b = Board::fixture("routed");
    let r = pcbr(&b, &["--board", BOARD, "status"]);
    assert!(
        r.ok(),
        "`pcbr --board B status` should work (or error about ordering, not 'unknown command'); got: {}",
        r.out()
    );
}

/// §7.2 — `<subcommand> --help` exits non-zero instead of printing help.
/// Correct: per-subcommand `--help` should succeed (exit 0).
#[test]
#[ignore = "pcbr bug §7.2: `autoroute --help` errors (exit!=0) instead of helping"]
fn subcommand_help_succeeds() {
    let b = Board::fixture("routed");
    let r = pcbr(&b, &["autoroute", "--help"]);
    assert!(
        r.ok(),
        "`autoroute --help` should print help and exit 0; got exit {} / {}",
        r.status,
        r.out()
    );
}

/// §7.5 — `locate --ref X.N --json` returns only `{ref,pin,x,y}` — no layer, no
/// net. Correct: locate should report the pad's net and layer too.
#[test]
#[ignore = "pcbr bug §7.5: locate --json omits the pad's net and layer"]
fn locate_reports_net_and_layer() {
    let b = Board::fixture("routed");
    let v = pcbr_board(&b, "locate", &["--ref", "U4.2", "--json"]).json();
    assert!(
        v.get("net").is_some() && v.get("layer").is_some(),
        "locate --ref --json should include the pad's net and layer; got: {v}"
    );
}

/// §7.6 — there is no whole-footprint locate; `locate --ref U4` (no `.pin`) errors.
/// Correct: a footprint-only ref should enumerate the footprint's pads.
#[test]
#[ignore = "pcbr bug §7.6: locate has no whole-footprint form (`--ref U4` errors)"]
fn locate_supports_whole_footprint() {
    let b = Board::fixture("routed");
    let r = pcbr_board(&b, "locate", &["--ref", "U4"]);
    assert!(
        r.ok(),
        "`locate --ref U4` (whole footprint) should list its pads, not error; got: {}",
        r.out()
    );
}

/// §7.8 — there is no command-discovery surface: `pcbr list` does not exist.
/// Correct: a `list`/inventory command (refs/nets) should exist.
#[test]
#[ignore = "pcbr bug §7.8: no `list` command for refs/nets discovery"]
fn list_command_exists() {
    let b = Board::fixture("routed");
    let r = pcbr_board(&b, "list", &[]);
    assert!(
        r.ok(),
        "`pcbr list` should enumerate refs/nets; got: {}",
        r.out()
    );
}
