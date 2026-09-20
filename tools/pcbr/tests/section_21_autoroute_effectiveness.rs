//! H4 — AUTOROUTE EFFECTIVENESS. Every field agent ran `autoroute`, judged the
//! result unusable and hand-routed the board instead. These tests pin the
//! behaviours that changed so it is worth keeping:
//!
//!  * it uses MORE THAN ONE copper layer (dips through vias) instead of cramming
//!    every connection onto F.Cu and placing no via at all;
//!  * a connection it will not keep is reported with a status that has a SUMMARY
//!    BUCKET, and the buckets add up to `unconnected`;
//!  * a row that kept no copper reports no copper and a reason that matches its
//!    status (no `committed_not_connected` row claiming "the pads are connected");
//!  * `--max-detour` SKIPS a gross wrap-around instead of committing it;
//!  * `--rip-up` can only ever raise the connected count;
//!  * the pass is deterministic for a fixed input.
//!
//! Scope: the `partial` fixture (the rvC trail-cam board at 76/101) restricted to
//! one or two nets with `--nets`, so each test is seconds rather than the minutes
//! a whole-board pass costs on a debug build.
//!
//! Run: `cargo test -p pcbr --test section_21_autoroute_effectiveness`.

mod common;
use common::*;

/// How many vias the board file carries (the fixture starts with some, so the
/// interesting quantity is always the DELTA across a run).
fn via_count(text: &str) -> usize {
    text.matches("(via").count()
}

/// The largest length a `reason` string CLAIMS to have laid ("laid 12.669 mm but
/// the pads are still electrically separate"). 0.0 when it claims none — note
/// that "laid 0 mm" (the honest boxed-in reason) claims nothing.
fn claimed_laid_mm(reason: &str) -> f64 {
    let mut worst = 0.0f64;
    let mut rest = reason;
    while let Some(i) = rest.find("laid ") {
        rest = &rest[i + "laid ".len()..];
        let num: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        if let Ok(v) = num.parse::<f64>() {
            worst = worst.max(v);
        }
    }
    worst
}

/// Sum the miss buckets of an `autoroute --json` report (R4/J1 added the
/// seventh, `refused_edge` — board-edge refusals, R3-24).
fn bucket_sum(v: &serde_json::Value) -> i64 {
    [
        "no_path",
        "no_copper",
        "laid_not_connected",
        "refused_conflict",
        "unroutable",
        "skipped_detour",
        "refused_edge",
    ]
    .iter()
    .map(|k| v[k].as_i64().unwrap_or(-1_000_000))
    .sum()
}

/// The copper GEOMETRY of a board, uuid-free: one sorted line per segment/arc/via
/// (layer + endpoints + width). Two runs that lay the same copper produce the
/// same signature even though every uuid is freshly minted.
fn copper_signature(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Option<String> = None;
    let mut depth = 0i32;
    for line in text.lines() {
        let t = line.trim();
        if cur.is_none() && (t.starts_with("(segment") || t.starts_with("(via") || t.starts_with("(arc")) {
            cur = Some(String::new());
            depth = 0;
        }
        if let Some(buf) = cur.as_mut() {
            for ch in t.chars() {
                match ch {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
            }
            if !t.starts_with("(uuid") {
                buf.push_str(t);
                buf.push(' ');
            }
            if depth <= 0 {
                out.push(buf.trim().to_string());
                cur = None;
            }
        }
    }
    out.sort();
    out
}

/// H4.1 — `autoroute` must USE THE OTHER COPPER LAYERS. `CAM_D0` (U3.9↔U4.19,
/// 35.4 mm across a congested F.Cu) cannot be routed on the home layer; the pass
/// must retry it as a dip (`F.Cu -> via -> B.Cu -> via -> F.Cu`) and connect it.
///
/// Pre-H4 this connection came back `unroutable`, 0 vias, 0 mm — the board
/// finished with every track on F.Cu and not one via, which is exactly why a
/// 4-layer board got no inner-layer copper at all.
#[test]
fn autoroute_dips_to_another_layer_when_the_home_layer_will_not_take_it() {
    let b = Board::fixture("partial");
    let before_vias = via_count(&b.text());
    let v = pcbr_board(&b, "autoroute", &["--nets", "CAM_D0", "--json"]).json();
    assert_eq!(v["attempted"].as_i64(), Some(1), "setup: CAM_D0 has one open connection; got {v}");
    assert_eq!(
        v["connected"].as_i64(),
        Some(1),
        "autoroute left CAM_D0 unrouted; it must retry a blocked connection on another \
         copper layer (a via dip) instead of giving up on F.Cu. json: {v}"
    );
    assert!(
        v["vias_total"].as_i64().unwrap_or(0) >= 1,
        "autoroute connected CAM_D0 without placing a via — a cross-layer dip must place \
         through vias. json: {v}"
    );
    let row = &v["results"][0];
    assert!(
        row["layer"].as_str().unwrap_or("").contains("->"),
        "the kept route must report a multi-layer shape (e.g. F.Cu->B.Cu->F.Cu), got {}",
        row["layer"]
    );
    // …and the dip's vias really are on the written board.
    assert!(
        via_count(&b.text()) > before_vias,
        "the written board must carry the dip's vias (was {before_vias})"
    );
}

/// H4.1b — `--dip-layers 0` restores the single-layer pass, so the flag is real
/// and the multi-layer behaviour is attributable to it (not to some other change).
#[test]
fn autoroute_dip_layers_zero_stays_on_one_layer() {
    let b = Board::fixture("partial");
    let v = pcbr_board(&b, "autoroute", &["--nets", "CAM_D0", "--dip-layers", "0", "--json"]).json();
    assert_eq!(
        v["vias_total"].as_i64(),
        Some(0),
        "--dip-layers 0 must not place any via (it disables multi-layer routing). json: {v}"
    );
}

/// H4.5 — EVERY row lands in a summary bucket. Pre-H4 a connection the conflict
/// guard backed out was reported `unroutable`, and the summary had no bucket for
/// it: on this net `unconnected` was 2 while `no_path + no_copper +
/// laid_not_connected` was 1, so a connection simply vanished from the totals
/// (measured on rp2040: unconnected 16, buckets 14).
#[test]
fn autoroute_summary_buckets_account_for_every_connection() {
    let b = Board::fixture("partial");
    let v = pcbr_board(&b, "autoroute", &["--nets", "SD_CMD", "--json"]).json();
    let attempted = v["attempted"].as_i64().unwrap_or(0);
    let connected = v["connected"].as_i64().unwrap_or(0);
    let unconnected = v["unconnected"].as_i64().unwrap_or(-1);
    assert!(attempted >= 2, "setup: SD_CMD must have ≥2 open connections; got {v}");
    assert!(unconnected >= 1, "setup: expected ≥1 miss on SD_CMD to bucket; got {v}");
    assert_eq!(unconnected, attempted - connected, "unconnected must be attempted - connected");
    assert_eq!(
        bucket_sum(&v),
        unconnected,
        "the miss buckets must SUM to unconnected — a status with no bucket makes \
         connections disappear from the report. json: {v}"
    );
}

/// H4.5b — a row that kept no copper must SAY so, and no row may contradict its
/// own status. (§2.5 asserts this for one net; this is the whole-report form,
/// including the `refused_conflict` / `skipped_detour` statuses H4 added.)
#[test]
fn autoroute_rows_never_contradict_their_status() {
    let b = Board::fixture("partial");
    // `+3V3` carries the pre-H4 self-contradicting row (a `committed_not_connected`
    // whose reason claims 12.669 mm of copper it did not keep); `SD_CMD` adds a
    // boxed-in `no_copper` row, whose "laid 0 mm" reason is honest and must pass.
    let v = pcbr_board(&b, "autoroute", &["--nets", "+3V3,SD_CMD", "--json"]).json();
    let results = v["results"].as_array().expect("results array");
    assert!(!results.is_empty(), "setup: expected rows; got {v}");
    let known = [
        "connected",
        "no_path",
        "no_copper",
        // R4/J2 (R3-30): the per-row token for this state is now the same name
        // as the summary bucket below (`laid_not_connected`); the old
        // `committed_not_connected` is retired.
        "laid_not_connected",
        "unroutable",
        "refused_conflict",
        "skipped_detour",
        "refused_edge",
    ];
    for r in results {
        let status = r["status"].as_str().unwrap_or("?");
        assert!(known.contains(&status), "unknown status token {status:?} in row {r}");
        if status == "connected" {
            continue;
        }
        let reason = r["reason"].as_str().unwrap_or("");
        assert!(
            !reason.contains("the pads are connected"),
            "row {} is reported {status} but its reason claims the pads ARE connected: {reason:?}",
            r["connection"]
        );
        assert_eq!(
            r["vias"].as_i64(),
            Some(0),
            "a non-connected row must report no committed vias: {r}"
        );
        assert_eq!(
            r["length_mm"].as_f64(),
            Some(0.0),
            "a non-connected row must report no committed length: {r}"
        );
        // …and its reason must not quote copper the board does not carry
        // ("laid 12.669 mm but the pads are still electrically separate" on a row
        // whose own length_mm is 0 — pre-H4's R10.2-U4.4 +3V3 row).
        assert_eq!(
            claimed_laid_mm(reason),
            0.0,
            "row {} reports length_mm 0 but its reason claims it laid copper: {reason:?}",
            r["connection"]
        );
    }
}

/// H4.3 — `--max-detour R` SKIPS a connection it can only route as a detour
/// beyond the caller's budget, instead of committing it. The budget is read off
/// the SAME connection routed without one, so the test states the router's
/// actual numbers rather than hard-coding a length that a router change would
/// invalidate.
///
/// R4/J2 (R3-28): the net this test uses changed from `CAM_D0` to `CAM_PCLK`.
/// `CAM_D0`'s reported length used to include copper the router SHOVED (other
/// nets' items, re-added under fresh uuids), which inflated its "detour" past
/// the 3 mm excess the budget needs; measured honestly it is 37.54 mm for a
/// 35.37 mm straight line (+2.16 mm), so there is no gross detour to refuse and
/// the SETUP assertion below could no longer hold. `CAM_PCLK` on the same
/// fixture really is +3.57 mm (1.10x), so the test still exercises the budget —
/// against a detour that is real.
#[test]
fn autoroute_max_detour_skips_instead_of_committing() {
    // 1. route CAM_PCLK with no budget and measure what it costs.
    let (ratio, excess) = {
        let b = Board::fixture("partial");
        let v = pcbr_board(&b, "autoroute", &["--nets", "CAM_PCLK", "--json"]).json();
        assert_eq!(
            v["connected"].as_i64(),
            Some(1),
            "setup: CAM_PCLK must route when no detour budget is given; got {v}"
        );
        let r = &v["results"][0];
        let len = r["length_mm"].as_f64().expect("length_mm");
        let straight = r["straight_mm"].as_f64().expect("straight_mm");
        (r["detour_ratio"].as_f64().expect("detour_ratio"), len - straight)
    };
    // The budget only bites when the route is also DETOUR_FLAG_EXCESS_MM (3 mm)
    // longer than the straight line — a ratio alone over-flags short links.
    assert!(
        excess >= 3.0,
        "setup: CAM_D0's route must be >= 3 mm longer than the straight line for the          detour budget to apply; it was {excess:.2} mm"
    );
    // 2. the same connection with a budget just under what it needs.
    let budget = format!("{:.3}", ratio - 0.02);
    let b = Board::fixture("partial");
    let v = pcbr_board(&b, "autoroute", &["--nets", "CAM_PCLK", "--max-detour", &budget, "--json"])
        .json();
    assert_eq!(
        v["connected"].as_i64(),
        Some(0),
        "--max-detour {budget} must refuse a {ratio:.3}x route; got {v}"
    );
    assert_eq!(
        v["skipped_detour"].as_i64(),
        Some(1),
        "the refused connection must be counted in skipped_detour: {v}"
    );
    assert_eq!(
        v["length_mm_total"].as_f64(),
        Some(0.0),
        "a skipped connection must commit no copper: {v}"
    );
    assert_eq!(v["vias_total"].as_i64(), Some(0), "a skipped connection must place no via: {v}");
    let row = &v["results"][0];
    assert_eq!(row["status"].as_str(), Some("skipped_detour"), "row {row}");
    assert!(
        row["reason"].as_str().unwrap_or("").contains("max-detour"),
        "the row must say which budget it exceeded: {row}"
    );
    // …and the board really is untouched: the via count did not move.
    assert_eq!(
        via_count(&b.text()),
        via_count(&Board::fixture("partial").text()),
        "a skipped connection must leave no via on the board"
    );
}

/// H4.2 — rip-up-and-retry may only ever RAISE the connected count. The pass
/// keeps a rip-up transaction solely when the stuck connection joins AND every
/// ripped connection comes back, so `--rip-up 0` can never beat the default.
#[test]
fn autoroute_rip_up_never_loses_a_connection() {
    let nets = "SD_CMD,SD_D1";
    let without = {
        let b = Board::fixture("partial");
        let v =
            pcbr_board(&b, "autoroute", &["--nets", nets, "--rip-up", "0", "--json"]).json();
        v["connected"].as_i64().unwrap_or(-1)
    };
    let b = Board::fixture("partial");
    let v = pcbr_board(&b, "autoroute", &["--nets", nets, "--json"]).json();
    let with = v["connected"].as_i64().unwrap_or(-1);
    assert!(without >= 0 && with >= 0, "both runs must report a connected count");
    assert!(
        with >= without,
        "rip-up-and-retry LOWERED the connected count ({with} with, {without} without) — it \
         must restore the board whenever a transaction does not strictly gain. json: {v}"
    );
}

/// H4 — the pass stays DETERMINISTIC: the same placement routed twice commits the
/// same copper geometry (uuids are freshly minted each run and are excluded).
#[test]
fn autoroute_is_deterministic_for_a_fixed_input() {
    let run = || {
        let b = Board::fixture("partial");
        let _ = pcbr_board(&b, "autoroute", &["--nets", "CAM_D0", "--json"]);
        copper_signature(&b.text())
    };
    let a = run();
    let c = run();
    assert!(!a.is_empty(), "setup: the pass must commit some copper");
    assert_eq!(a, c, "two identical autoroute runs committed different copper geometry");
}
