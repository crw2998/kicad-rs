//! Repro suite — FRICTION CATALOG §4 FILL / ZONES.
//! See `scratch/route-jlc/PCBR_AGENT_FRICTION.md`. Each test asserts the CORRECT
//! behaviour, so it fails on today's `pcbr` and passes once the bug is fixed.
//! Run: `cargo test -p pcbr --test section_04_fill_zones -- --ignored`.
//!
//! §4.4 ("fill is the dominant latency / triggers harness backgrounding") is a
//! perf/harness observation, not a behavioural bug — it is covered by §9 and has
//! no assertable proxy here, so it is not reproduced as a unit test.

mod common;
use common::*;

// §4.1 — ALREADY FIXED (documented, no test). Before `fill`, `conflicts`/`drc`
// used to report the unfilled GND zone as phantom shorts anchored at the
// meaningless `Zone [GND] @ (0.000, 0.000)`. On the current binary, adding a fresh
// full-board zone that has never been filled yields `conflicts: 0` with no `(0,0)`
// anchor — the symptom no longer reproduces. Documented here.
//
// §4.2 — NOT reproduced (documented, no test). The "stitch a GND island with
// `via … --net GND` then `fill`" workflow silently no-ops unless the via lands on
// the islanded endpoint, with no signal which endpoint is the island. Which
// endpoint is the island depends on the non-deterministic rip+fill/ratsnest
// result, so an assertion flipped between fail and pass across runs (flaky).
// Documented rather than committed as a flaky test. (pcbr's non-determinism here
// is itself a finding — see §6.3.)

/// §4.3 — a conflict is attributed to copper FAR from the actual contact point:
/// the report anchors on a track's start endpoint, not where the short happens.
/// rvB-opus saw a via short reported 13 mm away because the far net's track was
/// anchored at its endpoint. CORRECT: the conflict anchor should sit at (near)
/// the true contact point, so the geometry visibly explains the short.
///
/// Deterministic repro on `power_route`: lay a 20 mm PWR track from (100,100) to
/// (120,100), then drop a SIG via at (119,100) — the true short is at (119,100),
/// at the FAR end of the track. Today `conflicts` anchors the PWR track at its
/// start (100,100), ~19 mm from the contact, so no `at[]` entry of the shorting
/// item is near the real contact point.
#[test]
#[ignore = "pcbr bug §4.3: conflict anchors on a track's start endpoint, far from \
            the true contact point"]
fn conflict_anchor_is_near_the_true_contact_point() {
    let b = Board::fixture("power_route");
    // A long horizontal PWR track whose start endpoint is at (100,100).
    let r = pcbr_board(&b, "route", &["--from", "P1.1", "--to", "P2.1", "--layer", "F.Cu"]);
    assert!(r.contains("CONNECTED"), "fixture sanity: PWR route should lay; got {}", r.out());
    // power_route has no sibling project, so a clearance>0 rule is needed for the
    // copper-collision DRC to evaluate at all.
    let _ = pcbr_board(&b, "netclass", &["--class", "Default", "--clearance", "0.3", "--nets", "PWR,SIG"]);
    // Short the FAR end of the PWR track with a SIG via. The contact is (119,100).
    let _ = pcbr_board(&b, "via", &["--at", "119,100", "--net", "SIG"]);

    let v = pcbr_board(&b, "conflicts", &["--json"]).json();
    let contact = (119.0_f64, 100.0_f64);
    // The shorting item anchors the PWR TRACK (the far net). That track anchor
    // should sit at the true contact, not at the track's start endpoint.
    let track_dist = v["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|it| it["type"] == "shorting_items")
        .flat_map(|it| it["at"].as_array().cloned().unwrap_or_default())
        .filter(|a| a["what"].as_str().unwrap_or_default().contains("Track"))
        .filter_map(|a| Some((a["x"].as_f64()?, a["y"].as_f64()?)))
        .map(|(x, y)| ((x - contact.0).powi(2) + (y - contact.1).powi(2)).sqrt())
        .fold(f64::INFINITY, f64::min);
    assert!(
        track_dist.is_finite(),
        "fixture sanity: expected a Track anchor on the shorting conflict; got {v}"
    );
    assert!(
        track_dist <= 1.0,
        "the shorting conflict should anchor the PWR track within ~1 mm of the true \
         contact (119,100); its anchor was {track_dist:.3} mm away — the track is \
         pinned at its far-off start endpoint (100,100). conflicts: {v}"
    );
}
