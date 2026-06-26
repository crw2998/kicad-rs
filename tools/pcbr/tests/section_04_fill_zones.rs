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

/// §4.1 — before `fill`, `conflicts`/`drc` were WRONG: the unfilled GND zone got
/// reported as clearance/short violations against every nearby track, anchored at
/// the meaningless `Zone [GND] @ (0.000, 0.000)`. CORRECT: a stale/unfilled pour
/// must NOT invent a `(0,0)` short — `conflicts` should auto-refill or simply not
/// fabricate a zone-outline violation.
///
/// §4.1: ALREADY FIXED in current source — EXCLUDED from the red list. On today's
/// binary `conflicts` returns 0 with no `(0.000, 0.000)` anchor even after adding
/// a fresh full-board zone that has never been filled, so the phantom-(0,0)
/// symptom no longer reproduces. This test is kept as a GUARD (it passes today and
/// must keep passing); it is not a `#[ignore]`d red repro.
#[test]
fn conflicts_invents_no_phantom_zero_zero_short_before_fill() {
    let b = Board::fixture("routed");
    // Add a fresh full-board GND pour on F.Cu. `zone` leaves it UNFILLED (no
    // filled_polygon yet) — exactly the stale-pour state the agents hit before a
    // `fill`. Its outline rectangle is anchored at (0,0).
    let _ = pcbr_board(&b, "zone", &["--net", "GND", "--layer", "F.Cu", "--full-board"]);
    // Run conflicts WITHOUT filling. The bug would surface zone-outline shorts
    // anchored at (0.000, 0.000); the fix surfaces none.
    let v = pcbr_board(&b, "conflicts", &["--json"]).json();
    let items = v["items"].as_array().cloned().unwrap_or_default();
    let phantom = items.iter().any(|it| {
        it["at"].as_array().into_iter().flatten().any(|a| {
            a["x"].as_f64().map(|x| x.abs() < 1e-6).unwrap_or(false)
                && a["y"].as_f64().map(|y| y.abs() < 1e-6).unwrap_or(false)
        })
    });
    assert!(
        !phantom,
        "conflicts must not anchor a phantom short at (0.000, 0.000) on an unfilled \
         zone; got: {v}"
    );
    // And the text surface must likewise never print the meaningless zone origin.
    let txt = pcbr_board(&b, "conflicts", &[]);
    assert!(
        !txt.contains("0.000, 0.000"),
        "conflicts text must not anchor a violation at (0.000, 0.000); got: {}",
        txt.out()
    );
}

/// §4.2 — the documented "stitch a GND island down with `via … --net GND` then
/// `fill`" workflow silently no-ops unless the via lands on the ISLANDED endpoint
/// (and only when the other layer's pour reaches it). A stitch via on the
/// already-connected partner pad left the unconnected count unchanged, with no
/// signal which endpoint was the island. CORRECT: stitching the GND ratsnest
/// edge's reported endpoint should tie that island to the plane and drop the
/// `unconnected` count.
///
/// Deterministic repro: rip GND + refill so 5 GND pads become islands. `ratsnest
/// --net GND` reports the C21.2↔C20.2 island edge with C21.2 as endpoint `a`
/// (the natural first pick). Stitching that `a` endpoint no-ops today (only the
/// `b`/island endpoint C20.2 works), so the assertion fails — reproducing the
/// "via did nothing, and the tool never said why" friction.
#[test]
#[ignore = "pcbr bug §4.2: stitch via on the reported GND ratsnest endpoint no-ops; \
            no signal which endpoint is the island"]
fn gnd_stitch_via_on_reported_endpoint_ties_the_island() {
    let b = Board::fixture("routed");
    // Disconnect GND's tracks then refill: the pour alone leaves 5 islanded pads.
    let _ = pcbr_board(&b, "rip", &["--net", "GND"]);
    let _ = pcbr_board(&b, "fill", &[]);
    let before = net_unconnected(&b, "GND");
    assert!(
        before > 0,
        "fixture sanity: ripping GND should island some pads; got {before} unconnected"
    );

    // Take the GND ratsnest edge's first-reported endpoint `a` — the endpoint an
    // agent would stitch first — and drop a GND via there, then fill.
    let rn = pcbr_board(&b, "ratsnest", &["--net", "GND", "--json"]).json();
    let edge = rn
        .as_array()
        .and_then(|es| es.first())
        .expect("GND ratsnest should report at least one island edge");
    let ax = edge["a"]["x"].as_f64().expect("edge.a.x");
    let ay = edge["a"]["y"].as_f64().expect("edge.a.y");
    let at = format!("{ax},{ay}");
    let _ = pcbr_board(&b, "via", &["--at", &at, "--net", "GND"]);
    let _ = pcbr_board(&b, "fill", &[]);

    let after = net_unconnected(&b, "GND");
    assert!(
        after < before,
        "stitching a GND via on the ratsnest-reported endpoint a=({at}) + fill should \
         tie that island and drop GND unconnected ({before} -> still {after}); the \
         documented stitch workflow no-ops on the partner endpoint with no diagnostic"
    );
}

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
