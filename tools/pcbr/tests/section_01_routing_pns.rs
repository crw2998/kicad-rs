//! Repro suite — FRICTION CATALOG §1 ROUTING / PNS.
//! See `scratch/route-jlc/PCBR_AGENT_FRICTION.md`. Each test asserts the CORRECT
//! behaviour, so it fails on today's `pcbr` and passes once the bug is fixed.
//! Run: `cargo test -p pcbr --test section_01_routing_pns -- --ignored`.
//!
//! Verified on the current freshly-built binary. Three catalog items are NOT
//! reproduced because the current source is already correct for the assertable
//! proxy (added as documented exclusions, not failing tests):
//!   §1.5  `--waypoints` wild detour — current source keeps a waypointed route
//!         within ~1.5× the straight-line on every routable net I could probe
//!         (see `waypoints_path_stays_within_a_sane_bound`); no >2× detour
//!         reproduces, so it is EXCLUDED as already-fixed.
//!   §1.7  pinned `--via-at`/`--via2-at` ARE honoured now (the dip vias land at
//!         the exact pinned coords), so the "pinned position ignored" symptom is
//!         already fixed; the residual default-via-on-adjacent-pad heuristic is
//!         observational (§1.8) — see below.
//!   §1.9  two 0.5 mm-pitch vias DO raise a `hole_to_hole` DRC violation on the
//!         current binary, so the collision is detected; the "route wraps instead
//!         of erroring" symptom is observational (a PNS cost-model artifact, not a
//!         unit-testable contract) — EXCLUDED.
//! Observational items with no assertable contract (§1.2 unactionable NO_COPPER
//! diagnostic, §1.3 NO_PATH on congested pads, §1.8 default via lands on a
//! neighbour pad, §1.10 PNS shove surfaces no per-track report) are documented
//! as SKIPs at their position below rather than faked.

mod common;
use common::*;

/// §1.1 — `route` reports it "laid" copper (`copper_added:true`, non-zero
/// `length_mm`) on a `committed_not_connected` result, but the copper is NOT
/// persisted: the board is byte-identical afterwards and connectivity is
/// unchanged. The result is self-contradictory ("laid 12.669 mm … not
/// persisted"). Correct: if no copper is persisted, `copper_added` must be
/// false and `length_mm` must be 0 — the success claim must match reality.
#[test]
#[ignore = "pcbr bug §1.1: committed_not_connected reports copper_added:true but persists nothing"]
fn route_copper_claim_matches_what_was_persisted() {
    let b = Board::fixture("partial");
    // R10.2 -> U4.4 (+3V3) deterministically returns COMMITTED_NOT_CONNECTED on F.Cu.
    let before = b.text();
    let v = pcbr_board(&b, "route", &["--from", "R10.2", "--to", "U4.4", "--json"]).json();
    let after = b.text();
    let board_unchanged = before == after;
    let connected = v["connected"].as_bool().unwrap_or(false);
    let copper_added = v["copper_added"].as_bool().unwrap_or(false);
    let length = v["length_mm"].as_f64().unwrap_or(0.0);
    // When the board was not mutated, the route persisted no copper, so it must
    // not advertise that it added copper / laid length.
    if board_unchanged && !connected {
        assert!(
            !copper_added && length == 0.0,
            "route did not persist copper (board byte-identical, not connected) yet reported \
             copper_added={copper_added} length_mm={length}; the 'laid {length:.3} mm … not \
             persisted' claim is self-contradictory. json: {v}"
        );
    } else {
        // If the route DID change the board, then it must actually be connected
        // (a persisted route that doesn't connect is the same broken contract).
        assert!(
            connected,
            "route mutated the board but reports connected=false; copper_added={copper_added} \
             length_mm={length}. json: {v}"
        );
    }
}

// §1.2 — SKIPPED (observational). `route` returning `NO_COPPER — … the pad is
// boxed in by existing copper` is a genuine congestion result; the friction is
// that the *diagnostic* never names the blocking copper or the layer that would
// work. There is no correct-behaviour contract to assert without prescribing a
// specific message, so this is not reproduced as a unit test.

// §1.3 — SKIPPED (observational). `NO_PATH` on trivially-adjacent pads was a
// mix of real congestion and a waypoint-handling weakness. On the current
// binary the 0.5 mm +3V3 pads fail (boxed) with OR without a waypoint on the
// congested `partial` board, so there is no clean "waypoint makes the easy
// route fail, removing it succeeds" pair to assert against deterministically.

/// §1.4 — routing is direction-dependent: `A → B` and `B → A` give different
/// results on the same (undirected) net. On `partial`, `U4.4 → R10.2` returns
/// `no_path` (no copper attempted) while `R10.2 → U4.4` returns
/// `committed_not_connected` (copper attempted). Correct: a route between two
/// pads is undirected — both orders must reach the same outcome.
#[test]
#[ignore = "pcbr bug §1.4: route outcome depends on pad order (A->B != B->A)"]
fn route_outcome_is_independent_of_pad_order() {
    let fwd = {
        let b = Board::fixture("partial");
        pcbr_board(&b, "route", &["--from", "U4.4", "--to", "R10.2", "--json"])
            .json()["status"]
            .as_str()
            .unwrap_or("?")
            .to_string()
    };
    let rev = {
        let b = Board::fixture("partial");
        pcbr_board(&b, "route", &["--from", "R10.2", "--to", "U4.4", "--json"])
            .json()["status"]
            .as_str()
            .unwrap_or("?")
            .to_string()
    };
    assert_eq!(
        fwd, rev,
        "route is undirected: U4.4->R10.2 gave '{fwd}' but R10.2->U4.4 gave '{rev}'; \
         the two pad orders must produce the same result"
    );
}

/// §1.5 — EXCLUDED: already fixed for the assertable proxy. A waypointed route
/// should not detour wildly between honoured waypoints (the catalog saw 50–188
/// mm committed for ~35 mm point-to-point). On the current binary every
/// routable net I probed stays within ~1.5× of the straight-line even with
/// off-axis / zig-zag waypoints, so the >2× wild-detour does NOT reproduce.
/// This test encodes the bound the catalog wanted and PASSES today (kept as a
/// guard, not a red repro).
#[test]
#[ignore = "pcbr §1.5: already fixed — waypointed route stays within a sane length bound"]
fn waypoints_path_stays_within_a_sane_bound() {
    let b = Board::fixture("partial");
    // U3.26(26.24,24.00) -> R22.1(43.57,39.60); straight-line ~23.32 mm. Route it
    // on the free B.Cu layer with a reasonable on-line waypoint near the midpoint.
    let v = pcbr_board(
        &b,
        "route",
        &["--from", "U3.26", "--to", "R22.1", "--layer", "B.Cu", "--waypoints", "35,32", "--json"],
    )
    .json();
    assert_eq!(v["connected"].as_bool(), Some(true), "setup: route should connect; got {v}");
    let straight = 23.32_f64;
    let len = v["length_mm"].as_f64().unwrap_or(f64::MAX);
    assert!(
        len < 2.0 * straight,
        "a waypointed route should not detour wildly: laid {len:.2} mm for a {straight:.2} mm \
         straight-line (bound = {:.2} mm). json: {v}",
        2.0 * straight
    );
}

/// §1.6 — passing two `--waypoints` flags honours only the LAST set; the first
/// is silently dropped. On `power_route`, `--waypoints "110,108"` alone and
/// `--waypoints "110,95" --waypoints "110,108"` produce the SAME length
/// (26.627 mm), while the both-honoured single string `"110,95;110,108"`
/// produces 38.385 mm / 5 segments (visiting both points). Correct: two
/// repeated flags must honour BOTH waypoints (same as the combined string), or
/// error — not silently drop the first.
#[test]
#[ignore = "pcbr bug §1.6: repeated --waypoints flags silently honour only the last"]
fn repeated_waypoints_flags_honour_all_waypoints() {
    // Both waypoints honoured via one combined string (the documented fix).
    let combined = {
        let b = Board::fixture("power_route");
        pcbr_board(
            &b,
            "route",
            &["--from", "P1.1", "--to", "P2.1", "--waypoints", "110,95;110,108", "--json"],
        )
        .json()
    };
    // Two separate flags — should behave identically to the combined string.
    let two_flags = {
        let b = Board::fixture("power_route");
        pcbr_board(
            &b,
            "route",
            &[
                "--from", "P1.1", "--to", "P2.1", "--waypoints", "110,95", "--waypoints",
                "110,108", "--json",
            ],
        )
        .json()
    };
    let lc = combined["length_mm"].as_f64().unwrap();
    let sc = combined["segments"].as_i64().unwrap();
    let lf = two_flags["length_mm"].as_f64().unwrap();
    let sf = two_flags["segments"].as_i64().unwrap();
    assert!(
        (lc - lf).abs() < 0.5 && sc == sf,
        "two `--waypoints` flags should honour BOTH waypoints (like the combined \
         \"110,95;110,108\" string: {lc:.3} mm, {sc} seg) but produced {lf:.3} mm, {sf} seg — \
         the first flag was silently dropped (only the last honoured)"
    );
}

// §1.7 — EXCLUDED (already fixed): pinned `--via-at` / `--via2-at` now place the
// dip vias at the EXACT pinned coordinates. A same-layer dip P1->P2 on B.Cu with
// `--via-at "104,100" --via2-at "116,100"` writes vias at (104,100) and
// (116,100) verbatim, so the "pinned position is ignored" symptom no longer
// reproduces. (The residual default-TO-side-via heuristic is §1.8, below.)

// §1.8 — SKIPPED (observational). "Default short-hop via lands ON an adjacent
// pad at fine pitch" is a heuristic-quality complaint about the UNPINNED via
// placement on a specific fine-pitch fan-out; with vias now honoured when
// pinned (§1.7) the workaround exists, and there is no general assertable
// contract for where an auto-via "should" land without prescribing the heuristic.

// §1.9 — EXCLUDED (already fixed for the assertable proxy): two 0.5 mm-pitch
// vias DO raise a `hole_to_hole` DRC violation on the current binary (placing
// two `via` stitches 0.5 mm apart + `drc` reports `hole_to_hole`), so the
// collision IS detected. The catalog symptom (the ROUTE wraps to 72–170 mm
// instead of erroring) is a PNS cost-model artifact, not a unit-testable
// contract, so it is not reproduced here.

// §1.10 — SKIPPED (observational). "PNS shove silently relocates neighbour
// tracks; no per-route shove report" — the route result DOES carry a `shoved`
// count, but a deterministic shove (`shoved > 0`) could not be provoked on the
// synthetic fixtures (parallel nets never cross) nor reproducibly on `partial`
// (every probe reported `shoved:0`). With no way to deterministically force a
// shove, the "which tracks moved" report has no fixture to assert against, so
// this stays a documented gap rather than a faked test.

/// §1.11 — `route --suggest`/`--dry-run` mislabels its result: a dry run that
/// persists NO copper (board byte-identical) still reports `copper_added:true`,
/// and `--suggest` on a short connection that routes directly should not claim
/// to have added copper while doing a dry run. Correct: under `--dry-run` the
/// board must be unmodified AND `copper_added` must be false (nothing was
/// committed). The "(direct)" suggestion must agree with the short route.
#[test]
#[ignore = "pcbr bug §1.11: --dry-run reports copper_added:true though it commits nothing"]
fn suggest_dry_run_does_not_mutate_and_labels_honestly() {
    let b = Board::fixture("power_route");
    let before = b.text();
    let v = pcbr_board(
        &b,
        "route",
        &["--from", "P1.1", "--to", "P2.1", "--suggest", "--dry-run", "--json"],
    )
    .json();
    let after = b.text();
    // Dry run must not touch the board.
    assert_eq!(
        before, after,
        "route --suggest --dry-run must not modify the board; it did. json: {v}"
    );
    // And, having committed nothing, it must not claim copper_added.
    assert_eq!(
        v["dry_run"].as_bool(),
        Some(true),
        "expected dry_run:true; json: {v}"
    );
    assert_eq!(
        v["copper_added"].as_bool(),
        Some(false),
        "a --dry-run committed no copper (board byte-identical) yet reported \
         copper_added={:?}; the dry-run result must report copper_added:false. json: {v}",
        v["copper_added"]
    );
}
