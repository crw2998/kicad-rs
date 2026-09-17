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
    // Deliberate short: opt out of `via`'s conflict guard (D1d).
    let _ = pcbr_board(&b, "via", &["--at", "119,100", "--net", "SIG", "--allow-conflicts"]);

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

// FIXED (Issue 1) — `unfill` is the first-class INVERSE of `fill`. A filled pour
// is a static router obstacle (it boxes a surrounded pad in and blocks any
// different-net track crossing it), and the only escape used to be hand-stripping
// filled_polygon blocks out of the board file (~27 times in the rvI run). `unfill`
// drops that copper while KEEPING the zone outlines, mints a result tag, and a
// later `fill` restores the pour — the route-all -> fill-last workflow.
#[test]
fn unfill_drops_fill_keeps_outlines_and_round_trips() {
    let b = Board::fixture("routed");
    let zones0 = pcbr_board(&b, "zones", &["--json"]).json()["count"].as_i64().unwrap();
    assert!(zones0 >= 1, "fixture sanity: routed must have copper zones (got {zones0})");

    // Fill so there is filled_polygon copper to strip.
    let _ = pcbr_board(&b, "fill", &[]);
    let fp_filled = b.text().matches("filled_polygon").count();
    assert!(fp_filled > 0, "fill must lay filled_polygon (got {fp_filled})");

    // Unfill: the copper is gone, the zone OUTLINES (zone count) are unchanged,
    // every zone reads unfilled, and a result tag was minted.
    let v = pcbr_board(&b, "unfill", &["--json"]).json();
    assert_eq!(
        v["islands_dropped"].as_i64(), Some(fp_filled as i64),
        "unfill must report every dropped island; json: {v}"
    );
    assert!(v["zones_unfilled"].as_i64().unwrap() >= 1, "json: {v}");
    assert!(v["tag"].is_string(), "unfill must mint a result tag; json: {v}");

    assert_eq!(
        b.text().matches("filled_polygon").count(), 0,
        "unfill must drop ALL filled_polygon copper"
    );
    let zj = pcbr_board(&b, "zones", &["--json"]).json();
    assert_eq!(zj["count"].as_i64(), Some(zones0), "zone OUTLINES must remain after unfill");
    for z in zj["zones"].as_array().unwrap() {
        assert_eq!(
            z["filled"], serde_json::json!(false),
            "every zone must read unfilled after unfill; zone: {z}"
        );
    }

    // Fill again restores the pour copper (the route-all -> fill-last cycle).
    let _ = pcbr_board(&b, "fill", &[]);
    assert_eq!(
        b.text().matches("filled_polygon").count(), fp_filled,
        "fill after unfill must restore the pour copper"
    );
}

// FIXED (Issue 1) — `unfill --layer L` scopes the strip to a single copper layer,
// so a multi-layer pour keeps its other layer's copper. The `routed` fixture
// pours GND on both F.Cu and B.Cu.
#[test]
fn unfill_layer_scoped_keeps_other_layer() {
    let b = Board::fixture("routed");
    let _ = pcbr_board(&b, "fill", &[]);
    let fp_all = b.text().matches("filled_polygon").count();
    assert!(fp_all >= 2, "fixture sanity: expected pours on >1 layer (got {fp_all})");

    let v = pcbr_board(&b, "unfill", &["--layer", "B.Cu", "--json"]).json();
    let dropped = v["islands_dropped"].as_i64().unwrap() as usize;
    assert!(dropped >= 1 && dropped < fp_all, "a layer scope must drop SOME but not all; json: {v}");

    let fp_after = b.text().matches("filled_polygon").count();
    assert_eq!(fp_after, fp_all - dropped, "unfill dropped exactly its reported islands");
    assert!(fp_after > 0, "the other layer's pour must survive a --layer-scoped unfill");
}
