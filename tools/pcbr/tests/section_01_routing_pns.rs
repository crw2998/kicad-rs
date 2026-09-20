//! Repro suite — FRICTION CATALOG §1 ROUTING / PNS.
//! See `scratch/route-jlc/PCBR_AGENT_FRICTION.md`. Each test asserts the CORRECT
//! behaviour, so it fails on today's `pcbr` and passes once the bug is fixed.
//! Run: `cargo test -p pcbr --test section_01_routing_pns -- --ignored`.
//!
//! Verified on the current freshly-built binary. Three catalog items are NOT
//! reproduced because the current source is already correct for the assertable
//! proxy (added as documented exclusions, not failing tests):
//!   §1.5  `--waypoints` wild detour — current source keeps a waypointed route
//!         within ~1.5× the straight-line on every routable net I could probe;
//!         no >2× detour reproduces, so it is EXCLUDED as already-fixed.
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
// FIXED (Issue 3): the standalone `route` now routes through the per-route
// connectivity verify (`verify_connectivity:true`) and rolls its copper back on a
// non-connecting result, so a `committed_not_connected` outcome persists nothing
// AND reports `copper_added:false`. Un-ignored — it now asserts the fixed contract.
#[test]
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
// FIXED (Issue 2/3): a plain `route` canonicalises the pad order (routes the
// lexicographically-smaller ref.pin first) and the reverse-retry converges the
// status, so `A->B` and `B->A` reach the same outcome. Un-ignored.
#[test]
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

/// FOCUSED (Issue 3) — routing into a genuinely BOXED-IN pad must be an HONEST
/// FAILURE that leaves NO phantom copper on the board: the standalone `route`
/// runs through the per-route connectivity verify, so it rolls its committed
/// copper back and exits non-zero, the JSON reports
/// `committed_not_connected` / `copper_added:false` / `completed:false`, and the
/// board's track + via COUNTS are unchanged (nothing persisted). This is the
/// §2.5 honesty contract applied to the single-`route` path.
/// (`R10.2 -> U4.4` on `partial` is the deterministic boxed-in case.)
#[test]
fn route_into_boxed_pad_is_honest_failure_with_no_phantom_copper() {
    let b = Board::fixture("partial");
    let count = |txt: &str, tok: &str| txt.matches(tok).count();
    let before = b.text();
    let (segs0, vias0) = (count(&before, "(segment"), count(&before, "(via"));

    let run = pcbr_board(&b, "route", &["--from", "R10.2", "--to", "U4.4", "--json"]);
    let v = run.json();

    // Honest labelling: a non-connecting route is a FAILURE, never a success.
    assert!(!run.ok(), "a non-connecting route must exit non-zero; json: {v}");
    // R4/J2 (R3-30): this state has ONE name now — `laid_not_connected`, the
    // name `autoroute`'s summary bucket already used. (Nothing is *committed* in
    // this state: the copper is rolled back, which is what the rest of this test
    // asserts.) The old token `committed_not_connected` is retired.
    assert_eq!(v["status"], "laid_not_connected", "json: {v}");
    assert_eq!(v["completed"], serde_json::json!(false), "json: {v}");
    assert_eq!(v["connected"], serde_json::json!(false), "json: {v}");
    assert_eq!(
        v["copper_added"], serde_json::json!(false),
        "a rolled-back route must report copper_added:false; json: {v}"
    );
    assert_eq!(v["length_mm"].as_f64(), Some(0.0), "json: {v}");
    assert_eq!(v["vias"].as_i64(), Some(0), "json: {v}");

    // No phantom copper: the board is byte-identical and its track/via counts
    // are unchanged (nothing was committed).
    let after = b.text();
    assert_eq!(before, after, "the board must be byte-identical (nothing persisted)");
    assert_eq!(count(&after, "(segment"), segs0, "track count changed — phantom copper left behind");
    assert_eq!(count(&after, "(via"), vias0, "via count changed — phantom via left behind");
}

// ---------------------------------------------------------------------------
// G1 — mutating commands must not silently corrupt copper. These assert the
// FIXED contract and run by default (not `#[ignore]`d).
// ---------------------------------------------------------------------------

/// The `.history` dir pcbr keeps next to a board — its presence/contents show
/// whether a command minted a tag (i.e. looked like a successful edit).
fn history_listing(b: &Board) -> Vec<String> {
    let dir = b.dir().join(format!("{BOARD}.history"));
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

/// D1b — `route` used to commit copper that SHORTS another net and report
/// `status: connected`, exit 0. CORRECT: the route is refused — non-zero exit,
/// `status: refused_conflict`, nothing persisted (byte-identical board, no
/// history tag), and `conflicts` unchanged.
///
/// Fails on the old code: it exited 0 with `status: connected` and wrote the
/// shorting copper.
///
/// SETUP CHANGED BY H3.6 (no assertion changed). This used to drive the
/// `noconn_short` fixture (net SIG pads J1/J2 44 mm apart with a no-net SOIC-8
/// on the centre line), where PNS laid a 44.331 mm route straight THROUGH U1.2
/// and U1.7. That short was itself a symptom of H3.6: PNS evaluated a no-net pad
/// and its own head line with EMPTY netclass attribution, so the clearance
/// resolver fell through to the board minimum instead of the `Default` class —
/// the router simply did not see the pads. With the attribution fixed the router
/// routes cleanly AROUND them (that is now asserted by
/// `section_20`'s `router_clears_a_no_net_pad_by_the_net_class_clearance`), so
/// the guard needs a conflict PNS still produces: a via pinned by `--via-at`
/// goes exactly where it is told, and here it is told to land on SIG pad S1.1.
#[test]
fn route_that_adds_a_conflict_is_refused_and_commits_nothing() {
    let b = Board::fixture("power_route");
    assert_eq!(conflicts_count(&b), 0, "fixture sanity: the board starts clean");
    let before = b.text();
    let hist_before = history_listing(&b);

    let run = pcbr_board(
        &b,
        "route",
        &["--from", "P1.1", "--to", "P2.1", "--layer", "B.Cu", "--via-at", "100,110", "--json"],
    );
    let v = run.json();
    assert!(!run.ok(), "a conflict-creating route must exit non-zero; exit {} json {v}", run.status);
    assert_eq!(v["status"], "refused_conflict", "json: {v}");
    assert_eq!(v["completed"], serde_json::json!(false), "json: {v}");
    assert_eq!(v["connected"], serde_json::json!(false), "json: {v}");
    assert_eq!(v["copper_added"], serde_json::json!(false), "json: {v}");
    assert_eq!(v["length_mm"].as_f64(), Some(0.0), "json: {v}");
    assert!(
        v["conflicts_added"].as_i64().unwrap_or(0) > 0,
        "the refusal must report the measured conflict rise; json: {v}"
    );
    assert!(
        v["new_conflicts"].as_array().is_some_and(|a| !a.is_empty()),
        "the refusal must list the new collisions; json: {v}"
    );
    assert!(
        v["reason"].as_str().unwrap_or_default().contains("--allow-conflicts"),
        "the reason must be actionable (name the opt-out); json: {v}"
    );

    assert_eq!(b.text(), before, "a refused route must leave the board byte-identical");
    assert_eq!(history_listing(&b), hist_before, "a refused route must mint no history tag");
    assert_eq!(conflicts_count(&b), 0, "a refused route must not add conflicts");
}

/// D1b opt-out — `--allow-conflicts` is the explicit, KiCad-style
/// "allow DRC violations" escape: the same route commits (exit 0, `connected`)
/// but reports the conflict delta, and `conflicts` really rises. Fails on the old
/// code (unknown flag → exit 2).
#[test]
fn route_allow_conflicts_commits_and_reports_the_delta() {
    let b = Board::fixture("power_route");
    let run = pcbr_board(
        &b,
        "route",
        &[
            "--from", "P1.1", "--to", "P2.1", "--layer", "B.Cu", "--via-at", "100,110",
            "--allow-conflicts", "--json",
        ],
    );
    assert!(run.ok(), "--allow-conflicts should commit; got exit {} / {}", run.status, run.out());
    let v = run.json();
    assert_eq!(v["status"], "connected", "json: {v}");
    let added = v["conflicts_added"].as_i64().unwrap_or(0);
    assert!(added > 0, "the committed route must report the conflicts it added; json: {v}");
    assert!(run.stderr.contains("WARNING"), "an opted-in conflict must warn; stderr: {}", run.stderr);
    assert_eq!(conflicts_count(&b), added, "conflicts should reflect the committed route");
}

/// D1b delta semantics — the guard measures a DELTA: conflicts the board already
/// carries must never block an unrelated clean route. On `power_route`, a
/// deliberate PWR via on SIG pad S1 (conflicts 0 → 2, placed with
/// --allow-conflicts) then a clean PWR route P1→P2 far away must still connect
/// (exit 0) and leave the count unchanged. Fails on the old code only through
/// the unknown `--allow-conflicts` flag / missing delta fields — it guards
/// against an absolute-count guard regressing in.
#[test]
fn route_is_not_refused_for_pre_existing_conflicts() {
    let b = Board::fixture("power_route");
    let via = pcbr_board(&b, "via", &["--at", "100,110", "--net", "PWR", "--allow-conflicts"]);
    assert!(via.ok(), "setup: the deliberate short should be placed; got {}", via.out());
    let pre = conflicts_count(&b);
    assert!(pre > 0, "setup: the board should now carry a conflict (got {pre})");

    let run = pcbr_board(&b, "route", &["--from", "P1.1", "--to", "P2.1", "--json"]);
    let v = run.json();
    assert!(run.ok(), "a clean route must not be refused for pre-existing conflicts; json: {v}");
    assert_eq!(v["status"], "connected", "json: {v}");
    assert_eq!(v["conflicts_added"].as_i64(), Some(0), "json: {v}");
    assert_eq!(conflicts_count(&b), pre, "the clean route must not change the conflict count");
}

/// D3c — `route --from S1.1 --to S1.1` (a pad to ITSELF) used to report
/// `status: connected`, exit 0, 0 mm laid, and mint a history tag. CORRECT: a
/// clear error naming the problem, non-zero exit, board untouched, no tag.
/// Fails on the old code (exit 0).
#[test]
fn route_from_a_pad_to_itself_is_an_error() {
    let b = Board::fixture("power_route");
    let before = b.text();
    let run = pcbr_board(&b, "route", &["--from", "S1.1", "--to", "S1.1", "--json"]);
    assert!(!run.ok(), "a self-route must exit non-zero; got exit {} / {}", run.status, run.out());
    assert!(
        run.out().contains("same pad"),
        "the error must say source and target are the same pad; got {}",
        run.out()
    );
    assert_eq!(b.text(), before, "a self-route must not touch the board");
    assert!(history_listing(&b).is_empty(), "a self-route must mint no history tag");
}
