//! R4/J7 — AUTOROUTE STAGING. Three round-3 field agents independently built
//! the same winning strategy by hand out of shell loops over `route-net`:
//!
//!  1. route the fragile signal / escape nets first;
//!  2. route the flexible power nets after them;
//!  3. when a connection fails, try a DIFFERENT pad pair of the same two
//!     clusters before giving up.
//!
//! These tests pin that `autoroute` now does it itself (R3-02, R3-13), that its
//! per-connection progress is observable while it runs (R3-39), that a failed
//! row says WHAT it hit and WHEN (R3-36), that a compact `--summary` exists
//! (R3-52), that the `--order` help states the measured result (R3-19), and
//! that the rip-up pass accounts for every stuck connection (R3-03).
//!
//! Scope: the `partial` fixture (the rvC trail-cam board at 76/101) restricted
//! with `--nets`, so each run is a few router passes, not a whole board.
//!
//! Run: `cargo test -p pcbr --test section_29_autoroute_staging`.

mod common;
use common::*;

/// Row index (commit order) of every row of `net` in `results`.
fn rows_of(v: &serde_json::Value, key: &str, net: &str) -> Vec<usize> {
    v[key]
        .as_array()
        .unwrap_or_else(|| panic!("no `{key}` array in {v}"))
        .iter()
        .enumerate()
        .filter(|(_, r)| r["net_name"] == net)
        .map(|(i, _)| i)
        .collect()
}

/// The cheap flags for a test that is about ORDER only (one router pass per
/// connection: no dips, no alternatives, no rip-up).
const CHEAP: [&str; 6] = ["--dip-layers", "0", "--rip-up", "0", "--alt-pairs", "0"];

/// R3-02 — nets classified as POWER route after the signal nets by default.
/// On this fixture `+3V3` is a `Power`-class net (0.4 mm) with 1 mm pad-to-pad
/// connections, which shortest-first commits BEFORE `SD_CMD`'s 4.5 mm escape —
/// exactly the order that let a `+3V3` star wall off the camera and QSPI
/// escapes in the field.
#[test]
fn power_nets_route_after_signal_nets_by_default() {
    let b = Board::fixture("partial");
    let mut args = vec!["--nets", "+3V3,SD_CMD", "--json"];
    args.extend_from_slice(&CHEAP);
    let v = pcbr_board(&b, "autoroute", &args).json();
    let sig = rows_of(&v, "results", "SD_CMD");
    let pwr = rows_of(&v, "results", "+3V3");
    assert!(!sig.is_empty() && !pwr.is_empty(), "setup: both nets must have open connections: {v}");
    assert!(
        sig.iter().max() < pwr.iter().min(),
        "every SD_CMD (signal) connection must be committed before any +3V3 (power) \
         connection; commit order was signal {sig:?} vs power {pwr:?}"
    );
    // …and the report says which nets it deferred and why.
    let power = v["staging"]["power_nets"].as_array().expect("staging.power_nets");
    let row = power.iter().find(|p| p["net"] == "+3V3").expect("+3V3 classified as power");
    assert!(row["why"].as_str().unwrap_or("").contains("Power"), "classification reason: {row}");
    assert_eq!(row["deferred"], true);
    for r in v["results"].as_array().unwrap() {
        let want = if r["net_name"] == "+3V3" { "power" } else { "signal" };
        assert_eq!(r["stage"], want, "row stage: {r}");
    }
}

/// R3-02 — `--no-power-last` restores the pure `--order` sort, and `--first`
/// puts the named nets ahead of everything.
#[test]
fn staging_flags_first_and_no_power_last() {
    // --no-power-last: shortest-first again, so a 1 mm +3V3 link leads.
    let b = Board::fixture("partial");
    let mut args = vec!["--nets", "+3V3,SD_CMD", "--no-power-last", "--json"];
    args.extend_from_slice(&CHEAP);
    let v = pcbr_board(&b, "autoroute", &args).json();
    assert_eq!(v["results"][0]["net_name"], "+3V3", "--no-power-last must not defer +3V3: {v}");
    assert_eq!(v["staging"]["power_last"], false);

    // --first +3V3: the power net is explicitly staged first.
    let b = Board::fixture("partial");
    let mut args = vec!["--nets", "+3V3,SD_CMD", "--first", "+3V3", "--json"];
    args.extend_from_slice(&CHEAP);
    let v = pcbr_board(&b, "autoroute", &args).json();
    let sig = rows_of(&v, "results", "SD_CMD");
    let pwr = rows_of(&v, "results", "+3V3");
    assert!(pwr.iter().max() < sig.iter().min(), "--first +3V3 must route +3V3 first: {v}");

    // A typo in a stage list is refused, not silently ignored.
    let b = Board::fixture("partial");
    let r = pcbr_board(&b, "autoroute", &["--nets", "SD_CMD", "--first", "+3V33", "--json"]);
    assert!(!r.ok(), "an unknown --first net must be refused: {}", r.out());
    assert!(r.contains("+3V33"), "the refusal must name the bad net: {}", r.out());
}

/// R3-13 — when the planned (MST) pad pair will not route, the pass retries
/// other pad pairs joining the SAME two clusters, and reports which pair it
/// used. On this fixture `U4.10-U4.11` (+3V3) is boxed in on U4's fine-pitch
/// row, while `R5.2-U4.10` joins the same two clusters and routes.
#[test]
fn a_failed_pair_is_retried_on_an_alternative_pad_pair() {
    let run = |alt: &str| {
        let b = Board::fixture("partial");
        let v = pcbr_board(
            &b,
            "autoroute",
            &["--nets", "+3V3", "--rip-up", "0", "--alt-pairs", alt, "--json"],
        )
        .json();
        (v, b)
    };
    let (without, _) = run("0");
    let (with, b) = run("3");
    let c0 = without["connected"].as_i64().unwrap();
    let c3 = with["connected"].as_i64().unwrap();
    assert!(
        c3 > c0,
        "--alt-pairs 3 must close more +3V3 connections than --alt-pairs 0 ({c3} vs {c0}): {with}"
    );
    let alt_rows: Vec<&serde_json::Value> = with["results"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["status"] == "connected" && r["alt_pair"].as_i64().unwrap_or(0) > 0)
        .collect();
    assert!(!alt_rows.is_empty(), "a row must report that an alternative pair was used: {with}");
    for r in &alt_rows {
        assert_ne!(
            r["connection"], r["planned_connection"],
            "an alternative-pair row must name the pair actually routed: {r}"
        );
    }
    assert_eq!(with["alt_pairs"]["used"].as_i64(), Some(alt_rows.len() as i64));
    // …and the board agrees: the pass's connected count is what `status` sees
    // for +3V3 (the planned pads really are joined through the alternative).
    let before_unconn = net_unconnected(&Board::fixture("partial"), "+3V3");
    assert_eq!(
        net_unconnected(&b, "+3V3"),
        before_unconn - c3,
        "status must see exactly the connections the pass reports as connected"
    );
}

/// R3-39 — `--progress` prints one flushed stderr line per connection as it is
/// committed or given up (`progress k/N net NAME pair A-B STATUS`), and stdout
/// stays pure JSON.
#[test]
fn progress_prints_one_line_per_connection() {
    let b = Board::fixture("partial");
    let mut args = vec!["--nets", "+3V3,SD_CMD", "--progress", "--json"];
    args.extend_from_slice(&CHEAP);
    let r = pcbr_board(&b, "autoroute", &args);
    let v = r.json(); // stdout is still one JSON document
    let n = v["attempted"].as_i64().unwrap() as usize;
    assert!(n >= 2, "setup: expected several connections: {v}");
    let lines: Vec<&str> = r
        .stderr
        .lines()
        .filter(|l| l.starts_with("progress ") && l.contains(&format!("/{n} net ")))
        .collect();
    assert_eq!(
        lines.len(),
        n,
        "--progress must print exactly one `k/{n} net …` line per connection; stderr was:\n{}",
        r.stderr
    );
    for (k, (line, row)) in lines.iter().zip(v["results"].as_array().unwrap()).enumerate() {
        let conn = row["connection"].as_str().unwrap();
        let status = row["status"].as_str().unwrap();
        assert!(
            line.starts_with(&format!("progress {}/{n} net ", k + 1))
                && line.contains(&format!(" pair {conn} "))
                && line.contains(status),
            "progress line {k} must name the connection and its status ({conn} {status}): {line}"
        );
    }
}

/// R3-36 — a failed batch row carries WHAT the attempt hit, in `route`'s own
/// shapes (`new_conflicts` for a refused route, `blockers` for a boxed-in pad),
/// and says the reason reflects the board AT THAT ATTEMPT.
#[test]
fn failed_rows_carry_conflict_and_blocker_detail() {
    let b = Board::fixture("partial");
    let v = pcbr_board(&b, "autoroute", &["--nets", "+3V3,SD_CMD", "--rip-up", "0", "--json"]).json();
    let rows = v["results"].as_array().unwrap();
    let failed: Vec<&serde_json::Value> = rows.iter().filter(|r| r["status"] != "connected").collect();
    assert!(!failed.is_empty(), "setup: expected misses: {v}");
    let mut saw_conflict = false;
    let mut saw_blocker = false;
    for r in &failed {
        assert_eq!(r["reason_as_of"], "attempt", "a main-pass miss is as of its attempt: {r}");
        let k = r["attempt"].as_i64().expect("attempt index");
        assert!(
            r["reason_note"].as_str().unwrap_or("").contains(&format!("attempt {k} of")),
            "the row must say which board state its reason describes: {r}"
        );
        match r["status"].as_str().unwrap() {
            "refused_conflict" => {
                let c = r["new_conflicts"].as_array().expect("refused_conflict row needs new_conflicts");
                assert!(!c.is_empty() && c[0]["at"].is_array(), "conflict detail shape: {r}");
                saw_conflict = true;
            }
            "no_copper" | "no_path" => {
                let bl = r["blockers"].as_array().expect("boxed-in row needs blockers");
                assert!(!bl.is_empty() && bl[0]["net"].is_string(), "blocker detail shape: {r}");
                saw_blocker = true;
            }
            _ => {}
        }
    }
    assert!(saw_conflict, "setup: expected a refused_conflict miss: {v}");
    assert!(saw_blocker, "setup: expected a no_copper/no_path miss: {v}");
}

/// R3-52 — `--summary` keeps the totals and buckets, drops the per-connection
/// `results`, and lists only the FAILED rows (with capped detail).
#[test]
fn summary_mode_lists_only_failed_rows() {
    let full = {
        let b = Board::fixture("partial");
        pcbr_board(&b, "autoroute", &["--nets", "+3V3,SD_CMD", "--rip-up", "0", "--json"]).json()
    };
    let b = Board::fixture("partial");
    let r = pcbr_board(
        &b,
        "autoroute",
        &["--nets", "+3V3,SD_CMD", "--rip-up", "0", "--json", "--summary"],
    );
    let v = r.json();
    assert!(v.get("results").is_none(), "--summary must not emit every row: {v}");
    for k in ["attempted", "connected", "unconnected", "no_path", "refused_conflict", "vias_total"] {
        assert_eq!(v[k], full[k], "--summary must keep the total {k}");
    }
    let failed = v["failed"].as_array().expect("--summary lists failed rows");
    assert_eq!(failed.len() as i64, v["unconnected"].as_i64().unwrap(), "one row per failure");
    assert!(failed.iter().all(|r| r["status"] != "connected"));
    for row in failed {
        if let Some(c) = row["new_conflicts"].as_array() {
            assert!(c.len() <= 3, "summary rows cap their conflict list: {row}");
            assert!(row["new_conflicts_count"].as_u64().unwrap() >= c.len() as u64);
        }
    }
    assert!(
        r.stdout.len() * 2 < serde_json::to_string_pretty(&full).unwrap().len(),
        "--summary must be materially smaller than the full report"
    );
}

/// R3-19 — the `--order` help states the measured result instead of implying
/// the choice does not matter.
#[test]
fn order_help_states_the_measurement() {
    let b = Board::fixture("partial");
    let r = pcbr(&b, &["autoroute", "--help"]);
    let out = r.out();
    assert!(
        out.contains("46/50") && out.contains("41/50"),
        "the --order help must quote the trailcam measurement (short 46/50 vs long 41/50)"
    );
}

/// R3-03 — the rip-up pass accounts for every stuck connection it looked at,
/// so its cost can be judged against what it recovered.
#[test]
fn rip_up_reports_what_it_did_with_every_stuck_connection() {
    let b = Board::fixture("partial");
    let v = pcbr_board(&b, "autoroute", &["--nets", "SD_CMD,SD_D1", "--rip-up", "3", "--json"]).json();
    let ru = &v["rip_up"];
    let stuck = ru["stuck"].as_i64().expect("rip_up.stuck");
    let parts: i64 = ["not_eligible", "no_victims", "still_blocked", "victim_lost", "conflict", "no_gain", "recovered"]
        .iter()
        .map(|k| ru[*k].as_i64().unwrap_or_else(|| panic!("rip_up.{k} missing: {ru}")))
        .sum();
    assert_eq!(parts, stuck, "every stuck connection must land in one rip-up outcome: {ru}");
    assert_eq!(ru["k"].as_i64(), Some(3));
}
