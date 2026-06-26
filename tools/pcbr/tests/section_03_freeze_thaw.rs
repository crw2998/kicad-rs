//! Repro suite — FRICTION CATALOG §3 FREEZE / THAW.
//! See `scratch/route-jlc/PCBR_AGENT_FRICTION.md`. Each test asserts the CORRECT
//! behaviour, so it fails on today's `pcbr` and passes once the bug is fixed.
//! Run: `cargo test -p pcbr --test section_03_freeze_thaw -- --ignored`.
//!
//! (The stale-binary freeze items — `--thaw` actually freezing, segments not
//! locked — were excluded from the catalog; current source is correct there, so
//! no test reproduces them. What remains below is reproducible on current source.)

mod common;
use common::*;

/// §3.1 — `freeze --thaw` unlocks correctly but the TEXT output still says the
/// freeze verb. Correct: `--thaw` should report a thaw/unlock verb.
#[test]
#[ignore = "pcbr bug §3.1: freeze --thaw prints 'freeze: locked N tracks'"]
fn thaw_reports_a_thaw_verb_not_locked() {
    let b = Board::fixture("routed");
    let _ = pcbr_board(&b, "freeze", &["--nets", "+3V3"]); // lock a net that has tracks
    let r = pcbr_board(&b, "freeze", &["--thaw", "--nets", "+3V3"]);
    assert!(r.ok(), "freeze --thaw should succeed; got: {}", r.out());
    let out = r.out().to_lowercase();
    assert!(
        !out.contains("locked"),
        "freeze --thaw must not report 'locked' (the verb contradicts the effect); got: {}",
        r.out()
    );
    assert!(
        out.contains("thaw") || out.contains("unlock"),
        "freeze --thaw should report a thaw/unlock verb; got: {}",
        r.out()
    );
}

/// §3.1 (JSON) — `--thaw --json` should report a thaw key, not `{"frozen": N}`.
#[test]
#[ignore = "pcbr bug §3.1: freeze --thaw --json still keys on 'frozen'"]
fn thaw_json_uses_a_thaw_key() {
    let b = Board::fixture("routed");
    let _ = pcbr_board(&b, "freeze", &["--nets", "+3V3"]);
    let v = pcbr_board(&b, "freeze", &["--thaw", "--nets", "+3V3", "--json"]).json();
    assert!(
        v.get("thawed").is_some() || v.get("unlocked").is_some(),
        "freeze --thaw --json should report a thawed/unlocked count, not {{frozen}}; got: {v}"
    );
}

/// §3.2 — thaw is documented as the way to unblock a boxed route, but unlocking a
/// net only lets PNS *shove*; the physical copper still blocks (the agents found
/// `freeze --thaw` was a red herring). NOT a crisp unit contract: whether the
/// previously-boxed route then completes depends on the specific congestion AND
/// pcbr's non-deterministic autoroute — asserting "SD_CMD routes after thaw" was
/// observed BOTH failing and passing across runs (flaky). SKIPPED (documented)
/// rather than committed as an unreliable red test; the catalog keeps the observation.
#[test]
#[ignore = "SKIP §3.2: thaw-as-unblock is scenario/route-dependent (flaky), not a crisp contract"]
fn thaw_unblock_is_scenario_dependent_skip() {}

/// §3.3 — there is no way to query what is frozen; `freeze` with no selector
/// errors instead of reporting state. Correct: `freeze` (no selector) should
/// report the current lock state and exit 0.
#[test]
#[ignore = "pcbr bug §3.3: no query for lock state; freeze w/o selector errors"]
fn freeze_without_selector_reports_lock_state() {
    let b = Board::fixture("routed");
    let r = pcbr_board(&b, "freeze", &[]);
    assert!(
        r.ok(),
        "`freeze` with no selector should report what's locked (exit 0), not error; got: {}",
        r.out()
    );
}

/// §3.4 — `freeze` rejects `--net` (singular) although `route`/`via`/`rip` all
/// accept `--net`. Correct: the net-selector flag should be consistent.
#[test]
#[ignore = "pcbr bug §3.4: freeze rejects --net; route/via/rip accept it"]
fn freeze_accepts_the_singular_net_flag() {
    let b = Board::fixture("routed");
    let r = pcbr_board(&b, "freeze", &["--net", "+3V3"]);
    assert!(
        r.ok(),
        "`freeze --net X` should be accepted (consistent with route/via/rip); got: {}",
        r.out()
    );
}
