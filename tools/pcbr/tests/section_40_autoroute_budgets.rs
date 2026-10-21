//! §40 — autoroute time budgets and rip-up outside the pass (powerbank routing
//! attempt C, finding 3).
//!
//! * `--timeout SECONDS` stops the pass and KEEPS what it already committed
//!   (the board used to be written only at the very end, so a pass killed by
//!   an external `timeout` lost everything).
//! * `--budget-per-connection SECONDS` stops one connection from trying every
//!   alternative once its budget is spent, and says so on its row.
//! * `--rip-up-any` lets rip-up rip copper of nets outside `--nets` (never
//!   locked copper), under the same strict-gain rule.
//!
//! The timeout is exercised through `PCBR_TIMEOUT_AFTER_CONNECTIONS=N`, a test
//! knob that makes the deadline pass after N connections, so the assertions do
//! not depend on how fast the machine is.

mod common;
use common::*;

fn routed(b: &Board) -> i64 {
    pcbr_board(b, "status", &["--json"]).json()["routed"].as_i64().expect("status routed")
}

fn autoroute_env(b: &Board, env: &[(&str, &str)], args: &[&str]) -> Run {
    let mut cmd = std::process::Command::new(pcbr_bin());
    cmd.current_dir(b.dir()).arg("autoroute").arg("--board").arg("board.kicad_pcb").args(args);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("run pcbr");
    Run {
        status: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

#[test]
fn a_timed_out_pass_keeps_and_writes_what_it_committed() {
    let b = Board::fixture("partial");
    let before = routed(&b);
    let r = autoroute_env(
        &b,
        &[("PCBR_TIMEOUT_AFTER_CONNECTIONS", "2")],
        &["--nets", "+3V3,SD_CMD", "--rip-up", "0", "--timeout", "600", "--json"],
    );
    assert!(r.ok(), "{}", r.out());
    let v = r.json();
    assert_eq!(v["timed_out"], true, "{v:#}");
    assert_eq!(v["attempted"].as_i64(), Some(2), "{v:#}");
    let connected = v["connected"].as_i64().unwrap();
    assert!(connected >= 1, "setup: one of the first two connections routes: {v:#}");
    let not_attempted = v["not_attempted"].as_i64().unwrap();
    assert!(not_attempted >= 1, "{v:#}");
    assert_eq!(
        v["not_attempted_connections"].as_array().map(|a| a.len() as i64),
        Some(not_attempted),
        "{v:#}"
    );
    // What it connected is on disk.
    assert_eq!(routed(&b), before + connected, "the kept connections must be written");

    // The text report says what happened and how to continue.
    let b = Board::fixture("partial");
    let r = autoroute_env(
        &b,
        &[("PCBR_TIMEOUT_AFTER_CONNECTIONS", "2")],
        &["--nets", "+3V3,SD_CMD", "--rip-up", "0", "--timeout", "600"],
    );
    assert!(r.contains("TIMED OUT (--timeout)"), "{}", r.out());
    assert!(r.contains("re-run the same command to continue"), "{}", r.out());
}

#[test]
fn a_pass_within_its_timeout_reports_not_timed_out() {
    let b = Board::fixture("partial");
    let r = pcbr_board(&b, "autoroute", &["--nets", "SD_CMD", "--rip-up", "0", "--timeout", "600", "--json"]);
    assert!(r.ok(), "{}", r.out());
    let v = r.json();
    assert_eq!(v["timed_out"], false, "{v:#}");
    assert_eq!(v["not_attempted"].as_i64(), Some(0), "{v:#}");

    for bad in ["0", "-3", "soon"] {
        let r = pcbr_board(&b, "autoroute", &["--nets", "SD_CMD", "--timeout", bad]);
        assert!(!r.ok(), "--timeout {bad} must be refused: {}", r.out());
        let r = pcbr_board(&b, "autoroute", &["--nets", "SD_CMD", "--budget-per-connection", bad]);
        assert!(!r.ok(), "--budget-per-connection {bad} must be refused: {}", r.out());
    }
}

#[test]
fn a_spent_connection_budget_stops_the_alternatives_and_says_so() {
    let b = Board::fixture("partial");
    let r = pcbr_board(
        &b,
        "autoroute",
        &["--nets", "+3V3", "--rip-up", "0", "--budget-per-connection", "0.000001", "--json"],
    );
    assert!(r.ok(), "{}", r.out());
    let v = r.json();
    let rows = v["results"].as_array().expect("results");
    let cut: Vec<&serde_json::Value> = rows
        .iter()
        .filter(|row| {
            row["reason"].as_str().unwrap_or("").contains("not every dip layer / alternative pad pair was tried")
        })
        .collect();
    assert!(!cut.is_empty(), "a failed row must say its budget cut it short: {v:#}");
    for row in &cut {
        assert_ne!(row["status"], "connected", "{row:#}");
        assert!(row["reason"].as_str().unwrap().contains("--budget-per-connection"), "{row:#}");
    }
}

/// Fixture `rip_any`: net A's pads sit at the left and right board edges, and a
/// net-B track (a stub from B1 down to the bottom edge, B2 not yet connected)
/// walls the board in two. A cannot be routed on F.Cu without moving B; B can
/// be routed B1 -> B2 above A's line.
#[test]
fn rip_up_any_rips_a_net_outside_the_pass_and_puts_it_back() {
    let args = ["--nets", "A", "--dip-layers", "0", "--alt-pairs", "0", "--json"];

    // Without the flag: the copper in the way is out of scope, and the row
    // says how to let rip-up try it.
    let b = Board::fixture("rip_any");
    let v = pcbr_board(&b, "autoroute", &args).json();
    assert_eq!(v["connected"].as_i64(), Some(0), "{v:#}");
    let row = &v["rip_up"]["out_of_scope"][0];
    assert_eq!(row["blocking_nets"][0], "B", "{v:#}");
    assert!(row["why"].as_str().unwrap_or("").contains("--rip-up-any"), "{v:#}");

    // With it: recovered, and B comes back connected.
    let b = Board::fixture("rip_any");
    let mut a = args.to_vec();
    a.push("--rip-up-any");
    let v = pcbr_board(&b, "autoroute", &a).json();
    assert_eq!(v["connected"].as_i64(), Some(1), "{v:#}");
    let rec = &v["rip_up"]["recovered_outside"][0];
    assert_eq!(rec["ripped_nets"][0], "B", "{v:#}");
    let s = pcbr_board(&b, "status", &["--json"]).json();
    assert_eq!(s["unconnected"].as_i64(), Some(0), "both nets must end connected: {s:#}");
    let d = pcbr_board(&b, "drc", &["--quick", "--json"]).json();
    assert_eq!(d["errors"].as_i64(), Some(0), "{d:#}");
}

#[test]
fn rip_up_any_never_rips_locked_copper() {
    let b = Board::fixture("rip_any");
    let r = pcbr_board(&b, "freeze", &["--net", "B"]);
    assert!(r.ok(), "freeze: {}", r.out());
    let v = pcbr_board(
        &b,
        "autoroute",
        &["--nets", "A", "--dip-layers", "0", "--alt-pairs", "0", "--rip-up-any", "--json"],
    )
    .json();
    assert_eq!(v["connected"].as_i64(), Some(0), "{v:#}");
    let row = &v["rip_up"]["out_of_scope"][0];
    assert_eq!(row["locked_nets"][0], "B", "{v:#}");
    assert!(row["why"].as_str().unwrap_or("").contains("pcbr freeze --thaw --nets B"), "{v:#}");
    // B's copper is untouched.
    assert!(b.text().contains("(start 110 91.2)"), "locked copper must not move");
}

/// The same wall, but B2 now sits BELOW A's line, so once B is ripped and A
/// routed straight across, B cannot come back on F.Cu: the transaction must be
/// restored exactly (`victim_lost`) and nothing about B may change.
#[test]
fn rip_up_any_restores_the_board_when_a_ripped_net_cannot_come_back() {
    let b = Board::fixture("rip_any");
    let path = b.dir().join("board.kicad_pcb");
    let text = b.text().replace("(at 111 96)", "(at 110 118.8)");
    std::fs::write(&path, text).expect("rewrite fixture");
    let before = b.text();
    let v = pcbr_board(
        &b,
        "autoroute",
        &["--nets", "A", "--dip-layers", "0", "--alt-pairs", "0", "--rip-up-any", "--json"],
    )
    .json();
    assert_eq!(v["connected"].as_i64(), Some(0), "{v:#}");
    let row = &v["rip_up"]["out_of_scope"][0];
    assert_eq!(row["rip_up_any"], "victim_lost", "{v:#}");
    assert!(v["rip_up"]["recovered_outside"].as_array().unwrap().is_empty(), "{v:#}");
    // B's copper is exactly as it was.
    let after = b.text();
    assert_eq!(after.matches("(segment").count(), before.matches("(segment").count(), "{after}");
    assert!(after.contains("(start 110 91.2)") && after.contains("(end 110 119.3)"), "{after}");
    let s = pcbr_board(&b, "status", &["--json"]).json();
    assert_eq!(s["by_net"]["B"]["unconnected"].as_i64().unwrap_or(0), 0, "B stays connected: {s:#}");
}
