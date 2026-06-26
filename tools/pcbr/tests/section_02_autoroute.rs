//! Repro suite — FRICTION CATALOG §2 AUTOROUTE (the headline failures).
//! See `scratch/route-jlc/PCBR_AGENT_FRICTION.md`. Each test asserts the CORRECT
//! behaviour, so it fails on today's `pcbr` and passes once the bug is fixed.
//! Run: `cargo test -p pcbr --test section_02_autoroute -- --ignored`.
//!
//! NOTE: the `--clean` tests (§2.1, §2.2) run a full per-candidate DRC re-check
//! and take ~60–70 s EACH on the debug binary. They are scoped to a SINGLE net
//! (`--nets CAM_PCLK` / a one-edge `--region`) to keep them as cheap as the bug
//! allows. The non-clean tests (§2.3, §2.5) are a few seconds.
//!
//! §2.4 (`autoroute --nets "+3V3"` over-routing into 49 unrelated nets) is NOT
//! reproduced: on the current binary `--nets "+3V3"` touches ONLY +3V3 (every
//! result row's net_name == "+3V3"), so the scoping bug is already fixed —
//! documented exclusion below, not a failing test.

mod common;
use common::*;

/// §2.1 — `autoroute … --clean` backs out a route that would otherwise
/// succeed, so it routes ZERO nets (the documented "clean" workflow is a
/// silent no-op). `CAM_PCLK` routes cleanly WITHOUT `--clean` (connected:1),
/// but WITH `--clean` the same net comes back `unroutable` /
/// "backed out (--clean): would short another net" → connected:0. Correct:
/// `--clean` should keep the routes that don't actually short anything, so a
/// net that routes fine on its own must still route under `--clean`.
#[test]
#[ignore = "pcbr bug §2.1: autoroute --clean backs out a routable net (routes 0)"]
fn autoroute_clean_routes_a_net_that_routes_without_clean() {
    let b = Board::fixture("partial");
    let v = pcbr_board(&b, "autoroute", &["--nets", "CAM_PCLK", "--clean", "--json"]).json();
    let attempted = v["attempted"].as_i64().unwrap_or(0);
    let connected = v["connected"].as_i64().unwrap_or(0);
    assert!(attempted >= 1, "setup: expected ≥1 attempted CAM_PCLK connection; got {v}");
    assert!(
        connected >= 1,
        "autoroute --clean backed out a net that routes fine without --clean: \
         attempted={attempted} connected={connected}. --clean must not roll back routes \
         that don't actually short anything. json: {v}"
    );
}

/// §2.2 — whole-board `autoroute --clean --except GND` produced ZERO effect for
/// the agents (ran minutes, 0 routes laid). Scoped to a single in-region CAM
/// connection it still routes nothing under `--clean` (the same backout as
/// §2.1, via the `--except GND` denylist + `--region` path the agents used).
/// The `--region 18,5,21,43` box selects exactly one edge (CAM_PCLK U3.7↔U4.17)
/// which routes WITHOUT `--clean`. Correct: `--clean --except GND` must route
/// ≥1 of the non-GND nets it can reach, not back everything out.
#[test]
#[ignore = "pcbr bug §2.2: autoroute --clean --except GND routes nothing (zero effect)"]
fn autoroute_clean_except_gnd_routes_at_least_one_net() {
    let b = Board::fixture("partial");
    let (routed_before, _) = routed(&b);
    let v = pcbr_board(
        &b,
        "autoroute",
        &["--clean", "--except", "GND", "--region", "18,5,21,43", "--json"],
    )
    .json();
    // The run must produce real output (not an empty/blank result — the agents
    // saw 0-byte output files); attempted ≥1 proves the scope picked a net.
    let attempted = v["attempted"].as_i64().unwrap_or(0);
    let connected = v["connected"].as_i64().unwrap_or(0);
    assert!(attempted >= 1, "setup: region must select ≥1 non-GND connection; got {v}");
    let (routed_after, _) = routed(&b);
    assert!(
        connected >= 1 && routed_after > routed_before,
        "autoroute --clean --except GND was a no-op: attempted={attempted} connected={connected}, \
         status routed {routed_before} -> {routed_after}. It must lay ≥1 reachable non-GND net \
         (status must increase). json: {v}"
    );
}

/// §2.3 — `autoroute` WITHOUT `--clean` shoves through net boundaries and
/// creates real inter-net shorts. Routing four CAM data nets then filling
/// yields ~18 conflicts (shorting_items + clearance violations between
/// different nets) where the clean partial board had 0. Correct: autoroute must
/// respect net clearances — laying tracks must not create inter-net shorts.
#[test]
#[ignore = "pcbr bug §2.3: non-clean autoroute creates inter-net shorts/clearance violations"]
fn autoroute_does_not_create_inter_net_shorts() {
    let b = Board::fixture("partial");
    // Baseline: a freshly-filled clean board has no conflicts.
    let _ = pcbr_board(&b, "fill", &[]);
    let before = conflicts_count(&b);
    assert_eq!(before, 0, "setup: clean partial board should start at 0 conflicts; got {before}");
    let v = pcbr_board(
        &b,
        "autoroute",
        &["--nets", "CAM_D0,CAM_D1,CAM_D2,CAM_D3", "--json"],
    )
    .json();
    // (conflicts must be re-checked against a fresh fill, per §4.1.)
    let _ = pcbr_board(&b, "fill", &[]);
    let after = conflicts_count(&b);
    assert_eq!(
        after, 0,
        "autoroute (no --clean) created {after} inter-net conflicts (was {before}); \
         autoroute must honour net clearances and not short nets. autoroute json: {v}"
    );
}

// §2.4 — EXCLUDED (already fixed). `autoroute --nets "+3V3"` on the current
// binary attempts only +3V3 connections (every result row's net_name is
// "+3V3"); it no longer over-routes into FB_5V/+5V/SD_* etc. The `--nets`
// scoping bug from the catalog is fixed, so no failing test reproduces it.

/// §2.5 — `autoroute --json` commits copper on a FAILED connection and labels
/// it dishonestly. A `committed_not_connected` result (the pads are NOT
/// connected — a failure) still reports `vias: 2` and is rolled into
/// `vias_total` / `length_mm_total`, and its `reason` reads "routed … and the
/// pads are connected" — directly contradicting its own not-connected status.
/// Correct: a failed (not-connected) connection must persist NO copper
/// (`vias == 0`, `length_mm == 0`, excluded from the totals) and must not claim
/// the pads are connected.
#[test]
#[ignore = "pcbr bug §2.5: autoroute commits vias on a FAILED (committed_not_connected) row + mislabels it"]
fn autoroute_failed_connection_commits_no_copper_and_is_labelled_honestly() {
    let b = Board::fixture("partial");
    // SD_D1 has one connection that connects (U3.26-R22.1) and one that fails
    // (R22.1-J2.8 -> committed_not_connected) on the current binary.
    let v = pcbr_board(&b, "autoroute", &["--nets", "SD_D1", "--json"]).json();
    let results = v["results"].as_array().expect("autoroute results array");

    // Per-net rows must carry the net NAME (not just a numeric code).
    for r in results {
        assert!(
            r["net_name"].as_str().is_some(),
            "every result row must report net_name (a name, not just the numeric `net` code); \
             got {r}"
        );
    }

    let failed: Vec<_> = results
        .iter()
        .filter(|r| r["status"].as_str() != Some("connected"))
        .collect();
    assert!(
        !failed.is_empty(),
        "setup: expected SD_D1 to contain a non-connecting connection; got {v}"
    );
    for r in &failed {
        let status = r["status"].as_str().unwrap_or("?");
        let vias = r["vias"].as_i64().unwrap_or(-1);
        let len = r["length_mm"].as_f64().unwrap_or(-1.0);
        let reason = r["reason"].as_str().unwrap_or("");
        // A failed connection must not have committed copper.
        assert!(
            vias == 0 && len == 0.0,
            "a FAILED connection ({}, status={status}) committed copper: vias={vias} \
             length_mm={len:.3}. A miss must write no copper. row: {r}",
            r["connection"]
        );
        // ... and must not claim the pads are connected.
        assert!(
            !reason.contains("the pads are connected"),
            "a not-connected result (status={status}) reports reason \"{reason}\" which claims \
             the pads ARE connected — the reason must match the status. row: {r}"
        );
    }
}
