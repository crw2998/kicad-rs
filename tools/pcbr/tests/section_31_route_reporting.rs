//! Round-4 — **the numbers a route/rip report leaves behind must still be true
//! one command later** (round-4 findings R4-09, R4-11, R4-12 + two tier-4
//! reporting items).
//!
//! Every test here is a report an agent read in round 4 and could not act on:
//!
//! * **R4-09** — `CAM_HREF` was committed at `length_mm 69.08, segments 3` and
//!   was **253.57 mm / 30 segments** six routes later. The committing route's
//!   report is never revised, `route` reports only what THIS connection added,
//!   and `status` gives a board-wide total — so the growth was found by `dump`
//!   plus hand-summing. A route must report the net's TOTAL copper after the
//!   write, and must name every OTHER net it moved.
//! * **R4-11** — `rip --connection J1.1-U1.4` (an 18.723 mm connection) reported
//!   `tracks_removed: 8, length_mm: 24.917` and took the separate `U1.4-U1.8`
//!   dip with it, then reported `floating_vias: []` while `drc --quick` one
//!   command later reported `via_dangling: 1`.
//! * **R4-12** — `laid_not_connected` named no obstacle at all, unlike
//!   `no_copper` which names net, compass side, gap and three next commands.
//!   One such miss was a PLACEMENT error found by hand with `locate` + `dump`.
//! * **tier 4** — `rip --dry-run` reported `removed: 0` beside
//!   `tracks_removed: 5`, so a gate written `if removed == 0` skipped a real
//!   rip; and `dump --json` dropped the `length_mm` only the text form had,
//!   which is what forced the hand-summing above.
//!
//! Run: `cargo test -p pcbr --test section_31_route_reporting`.

mod common;
use common::*;

use serde_json::Value;

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/// `(length_mm, segments)` of a net's copper as `dump` sees it — the ground
/// truth every report here is checked against. Sums the per-item `length_mm`
/// so the check is independent of the top-level total `dump` also reports.
fn dump_net(b: &Board, net: &str) -> (f64, usize) {
    let v = pcbr_board(b, "dump", &["--net", net, "--json"]).json();
    let items = v["items"].as_array().cloned().unwrap_or_default();
    let len: f64 = items
        .iter()
        .filter(|i| i["kind"] != "via")
        .map(|i| {
            i["length_mm"]
                .as_f64()
                .unwrap_or_else(|| panic!("dump --json must carry per-item length_mm: {i}"))
        })
        .sum();
    let segs = items.iter().filter(|i| i["kind"] != "via").count();
    (len, segs)
}

/// The `shoved_nets` row for `net`, if this route moved it.
fn shoved_row<'a>(v: &'a Value, net: &str) -> Option<&'a Value> {
    v["shoved_nets"].as_array()?.iter().find(|r| r["net"] == net)
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

// ---------------------------------------------------------------------------
// R4-09 — a route must report the net's total copper, and name what it moved
// ---------------------------------------------------------------------------

/// R4-09, part 1: REPRODUCE THE GROWTH, then check the report against `dump`.
///
/// Two camera nets routed in sequence on the same corridor of the trail-cam
/// board: the second route shoves the first one's committed copper. Before this
/// fix the only evidence of that anywhere in the tool was `shoved: 7` — a count
/// of router-world items that names no net and no amount — while CAM_PCLK's own
/// committing report (`40.028 mm, 6 seg`) stayed on the agent's screen as the
/// last word on a net that was now 44.000 mm / 12 seg.
///
/// The route that MOVED the copper must say so, with numbers that match `dump`.
#[test]
fn a_route_reports_the_nets_it_shoved() {
    let b = Board::fixture("partial");

    // 1) Commit CAM_PCLK. Nothing else on the board moves, so the report must
    //    NOT claim it shoved anything (the ordinary case stays silent).
    let first = pcbr_board(&b, "route", &["--from", "U3.7", "--to", "U4.17", "--layer", "F.Cu", "--json"]);
    let v1 = first.json();
    assert_eq!(v1["status"], "connected", "setup: CAM_PCLK must route: {v1}");
    let committed = v1["length_mm"].as_f64().expect("length_mm");
    assert!(
        v1["shoved_nets"].is_null(),
        "an undisturbing route must not claim to have moved anything: {v1}"
    );
    let (dumped, _) = dump_net(&b, "CAM_PCLK");
    assert!(
        near(v1["net_length_mm"].as_f64().expect("net_length_mm"), dumped, 1e-6),
        "R4-09: net_length_mm must equal what `dump --net` sums ({} vs {dumped}): {v1}",
        v1["net_length_mm"]
    );

    // 2) Route the neighbouring camera net. PNS shoves CAM_PCLK aside.
    let second = pcbr_board(&b, "route", &["--from", "U3.8", "--to", "U4.18", "--layer", "F.Cu", "--json"]);
    let v2 = second.json();
    assert_eq!(v2["status"], "connected", "setup: CAM_D4 must route: {v2}");

    let (grown, grown_segs) = dump_net(&b, "CAM_PCLK");
    assert!(
        grown > dumped + 0.5,
        "setup: this pair must reproduce the growth (CAM_PCLK {dumped} -> {grown} mm)"
    );

    // The heart of R4-09: the route that grew it must NAME it, with the before
    // and after an agent can check against `dump` — the committing route's own
    // report is never revised, so this is the only place the growth surfaces.
    let row = shoved_row(&v2, "CAM_PCLK").unwrap_or_else(|| {
        panic!("R4-09: the route that shoved CAM_PCLK must report it in shoved_nets: {v2}")
    });
    assert!(
        near(row["length_before_mm"].as_f64().unwrap_or(0.0), committed, 1e-6),
        "shoved_nets must quote the length the net was COMMITTED at ({committed}): {row}"
    );
    assert!(
        near(row["length_after_mm"].as_f64().unwrap_or(0.0), grown, 1e-6),
        "shoved_nets.length_after_mm must equal what `dump --net CAM_PCLK` sums now \
         ({grown}): {row}"
    );
    assert!(
        near(
            row["delta_mm"].as_f64().unwrap_or(0.0),
            grown - committed,
            1e-6
        ),
        "delta_mm must be after - before: {row}"
    );
    assert_eq!(
        row["segments_after"].as_u64(),
        Some(grown_segs as u64),
        "segments_after must equal the item count `dump` lists: {row}"
    );

    // …and the same truth in the text report, which is what an agent reads by
    // default (the growth was invisible there too).
    let text = pcbr_board(&b, "route", &["--from", "U3.9", "--to", "U4.19", "--layer", "F.Cu"]);
    assert!(text.ok(), "setup: CAM_D0 must route: {}", text.out());
    assert!(
        text.contains("now holds"),
        "R4-09: the text report must state the net's TOTAL copper after the write:\n{}",
        text.out()
    );
}

/// R4-09, part 2: `length_mm` is this connection's copper, `net_length_mm` is
/// the net's. On a net routed in TWO legs the second leg's report must show
/// both, so "how long is this net now?" never needs a `dump` and a hand sum.
#[test]
fn a_route_reports_the_nets_total_not_just_its_own_leg() {
    let b = Board::fixture("partial");

    let first = pcbr_board(&b, "route", &["--from", "J2.1", "--to", "R23.1", "--json"]);
    let v1 = first.json();
    assert_eq!(v1["status"], "connected", "setup: SD_D2 leg 1 must route: {v1}");
    let leg1 = v1["length_mm"].as_f64().expect("length_mm");

    let second = pcbr_board(&b, "route", &["--from", "R23.1", "--to", "U3.14", "--json"]);
    let v2 = second.json();
    assert_eq!(v2["status"], "connected", "setup: SD_D2 leg 2 must route: {v2}");
    let leg2 = v2["length_mm"].as_f64().expect("length_mm");
    let total = v2["net_length_mm"]
        .as_f64()
        .unwrap_or_else(|| panic!("R4-09: every committing route must report net_length_mm: {v2}"));

    let (dumped, segs) = dump_net(&b, "SD_D2");
    assert!(
        near(total, dumped, 1e-6),
        "net_length_mm ({total}) must equal the `dump --net SD_D2` sum ({dumped}): {v2}"
    );
    assert!(
        total > leg2 + 0.5,
        "the net's total must include the OTHER leg too (leg2 {leg2}, leg1 {leg1}, \
         total {total}): {v2}"
    );
    assert_eq!(
        v2["net_segments"].as_u64(),
        Some(segs as u64),
        "net_segments must equal the item count `dump` lists: {v2}"
    );
}

// ---------------------------------------------------------------------------
// R4-11 — `rip --connection A-B` must remove only that connection's copper,
// and must call a via dangling when DRC would
// ---------------------------------------------------------------------------

/// R4-11, part 1: the over-reach. On smoke555 the VCC net is
/// `J1.1 — U1.4 — (F.Cu stub, via, B.Cu dip, via, F.Cu stub) — U1.8 — R1.1/C3.1`.
/// Ripping `J1.1-U1.4` used to remove 8 items / 24.917 mm — the whole U1.4-U1.8
/// dip as well — leaving a dangling via and a 1.238 mm stub behind.
///
/// The rip must take the A↔B leg and nothing else: the dip is a different
/// connection's copper.
#[test]
fn rip_connection_takes_only_that_connections_copper() {
    let b = Board::fixture("smoke555");

    // The dip's own copper, by geometry, so the assertion names what survived.
    let dip_points = [
        (18.866393, 17.008258), // via 1
        (21.133607, 12.991742), // via 2
        (18.866393, 15.258956), // the B.Cu corner between them
    ];
    let dip_present = |bd: &Board| -> usize {
        let v = pcbr_board(bd, "dump", &["--net", "VCC", "--json"]).json();
        let items = v["items"].as_array().cloned().unwrap_or_default();
        dip_points
            .iter()
            .filter(|(x, y)| {
                items.iter().any(|i| {
                    ["start", "end", "at"].iter().any(|k| {
                        let p = &i[*k];
                        p.is_array()
                            && near(p[0].as_f64().unwrap_or(0.0), *x, 1e-3)
                            && near(p[1].as_f64().unwrap_or(0.0), *y, 1e-3)
                    })
                })
            })
            .count()
    };
    assert_eq!(dip_present(&b), 3, "setup: the U1.4-U1.8 dip must be on the fixture");

    let r = pcbr_board(&b, "rip", &["--connection", "J1.1-U1.4", "--json"]);
    let v = r.json();
    assert!(r.ok(), "rip failed: {}", r.out());

    assert_eq!(
        dip_present(&b),
        3,
        "R4-11: `rip --connection J1.1-U1.4` must leave the U1.4-U1.8 dip alone: {v}"
    );
    // Every removed item must be on the J1.1↔U1.4 leg, which is the two F.Cu
    // segments between those pads (4.533 + 10.320 mm). It used to report 24.917.
    assert!(
        near(v["length_mm"].as_f64().unwrap_or(0.0), 14.853, 0.01),
        "R4-11: the rip must remove the leg's own length (~14.853 mm), not a \
         neighbour's copper too: {v}"
    );
    assert_eq!(v["vias_removed"].as_i64(), Some(0), "the leg carries no via: {v}");
    assert_eq!(
        v["orphans_removed"].as_i64(),
        Some(0),
        "with the leg correctly scoped there is nothing left dangling to sweep: {v}"
    );

    // …and the board agrees: `drc` sees no dangling via afterwards.
    let d = pcbr_board(&b, "drc", &["--quick", "--json"]).json();
    assert_eq!(
        d["by_type"]["via_dangling"].as_i64().unwrap_or(0),
        0,
        "R4-11: the rip must not leave a dangling via behind: {}",
        d["by_type"]
    );
}

/// R4-11, part 2: rip's dangling test must be DRC's test.
///
/// The field board had a via whose only remaining copper was a stub on ONE
/// layer. Rip's test was "a via with no attached copper at all", so it reported
/// `floating_vias: []` while `drc --quick` one command later reported
/// `via_dangling: 1` for that very via. Round 3 already moved `clean --dangling`
/// onto `ConnectivityData::test_track_endpoint_dangling`; rip must use it too.
#[test]
fn rip_floating_vias_agrees_with_drc() {
    let b = Board::fixture("smoke555");

    // Cut one B.Cu leg of the U1.4-U1.8 dip: via 1 keeps its F.Cu stub and
    // loses its B.Cu trace, which is exactly the field board's state.
    let cut = pcbr_board(
        &b,
        "remove-track",
        &["--at", "18.866,16.13", "--layer", "B.Cu", "--force", "--json"],
    );
    assert!(cut.ok(), "setup: cut the dip's B.Cu leg: {}", cut.out());

    let drc = pcbr_board(&b, "drc", &["--quick", "--json"]).json();
    let dangling = drc["by_type"]["via_dangling"].as_i64().unwrap_or(0);
    assert_eq!(dangling, 1, "setup: DRC must see one dangling via: {}", drc["by_type"]);

    let r = pcbr_board(&b, "rip", &["--connection", "J1.1-U1.4", "--dry-run", "--json"]);
    let v = r.json();
    assert!(r.ok(), "rip --dry-run failed: {}", r.out());
    let floating = v["floating_vias"].as_array().cloned().unwrap_or_default();
    assert_eq!(
        floating.len() as i64, dangling,
        "R4-11: rip's floating_vias must agree with `drc --quick`'s via_dangling \
         ({dangling}); rip said {}: {v}",
        floating.len()
    );
    let row = &floating[0];
    assert!(
        near(row["at"][0].as_f64().unwrap_or(0.0), 18.866393, 1e-3)
            && near(row["at"][1].as_f64().unwrap_or(0.0), 17.008258, 1e-3),
        "the reported via must be the one DRC names: {row}"
    );
    assert_eq!(
        row["drc"], "via_dangling",
        "the row must name the DRC finding it corresponds to: {row}"
    );
    assert_eq!(
        row["pre_existing"], serde_json::json!(true),
        "this via was already dangling before the rip, and the report must say so: {row}"
    );
}

// ---------------------------------------------------------------------------
// R4-12 — `laid_not_connected` must name the obstacle
// ---------------------------------------------------------------------------

/// R4-12. Five of atmega328p's eleven first-pass failures were
/// `laid_not_connected` and named no obstacle at all, while `no_copper` named
/// net, compass side, gap and three next commands. The same miss must now carry
/// the blockers, WHERE the two halves stopped, and what sits on the straight
/// line between the pads.
#[test]
fn laid_not_connected_names_its_blockers() {
    let b = Board::fixture("partial");
    let before = b.text();

    let r = pcbr_board(&b, "route", &["--from", "R10.2", "--to", "U4.4", "--json"]);
    let v = r.json();
    assert!(!r.ok(), "a non-connecting route must exit non-zero: {v}");
    assert_eq!(v["status"], "laid_not_connected", "setup: this is the boxed-in case: {v}");
    assert_eq!(before, b.text(), "a miss must still write nothing");

    // The blocker treatment `no_copper` already had.
    let blockers = v["blockers"].as_array().cloned().unwrap_or_default();
    assert!(
        !blockers.is_empty(),
        "R4-12: a laid_not_connected miss must name what is in the way: {v}"
    );
    for k in ["pad", "net", "layer", "kind", "x", "y", "gap_mm", "side"] {
        assert!(
            !blockers[0][k].is_null(),
            "every blocker row needs {k} (the shape `no_copper` reports): {}",
            blockers[0]
        );
    }

    // WHERE it stopped: the gap between the two halves it left on the board.
    let u = &v["unjoined"];
    let gap = u["gap_mm"]
        .as_f64()
        .unwrap_or_else(|| panic!("R4-12: the miss must report the gap it left: {v}"));
    assert!(gap > 0.0, "a gap of 0 mm would mean the pads were joined: {u}");
    assert!(u["from_at"].is_array() && u["to_at"].is_array(), "both ends of the gap: {u}");

    // …and the reason prose carries it, so the default (text) report is as
    // actionable as the JSON.
    let reason = v["reason"].as_str().unwrap_or("");
    assert!(
        reason.contains("Blocked by:") && reason.contains(&format!("{gap:.3}")),
        "R4-12: the reason must name the blockers and quote the gap: {reason:?}"
    );

    // The corridor scan: U4.3 is U4's neighbouring pin, on the straight line.
    let corridor = v["corridor_pads"].as_array().cloned().unwrap_or_default();
    assert!(
        corridor.iter().any(|c| c["pad"] == "U4.3"),
        "R4-12: pads ON the straight line between the two pads must be listed: {v}"
    );
    // …but a fine-pitch neighbour is NOT a placement error, and the report must
    // not say it is (U4 has 26 pads).
    assert!(
        !reason.contains("PLACEMENT:"),
        "R4-12: the placement diagnosis is for SMALL parts; a fine-pitch \
         neighbouring pin must not be reported as one: {reason:?}"
    );
    assert!(
        corridor[0]["part_pads"].as_u64().unwrap_or(0) > 4,
        "the row must carry the part's pad count, which is what scales the advice: {}",
        corridor[0]
    );
}

// ---------------------------------------------------------------------------
// Tier 4 — `rip --dry-run` removed, and `dump --json` length_mm
// ---------------------------------------------------------------------------

/// Tier 4. `rip --dry-run` reported `removed: 0` beside `tracks_removed: 5,
/// vias_removed: 2`, while the help documents `removed` as the total — so a gate
/// written `if removed == 0: nothing to do` skipped a real rip. `removed` is now
/// the true total either way; `dry_run: true` is what says nothing was written.
#[test]
fn rip_dry_run_reports_the_true_total() {
    for args in [
        vec!["--net", "CAM_SCL", "--include-vias"],
        vec!["--connection", "U3.35-U4.5"],
    ] {
        let b = Board::fixture("routed");
        let before = b.text();

        let mut dry = args.clone();
        dry.extend_from_slice(&["--dry-run", "--json"]);
        let r = pcbr_board(&b, "rip", &dry);
        let v = r.json();
        assert!(r.ok(), "rip --dry-run failed: {}", r.out());
        assert_eq!(before, b.text(), "a dry run must not touch the board");

        let tracks = v["tracks_removed"].as_i64().unwrap_or(0);
        let vias = v["vias_removed"].as_i64().unwrap_or(0);
        assert!(tracks + vias > 0, "setup: this rip must have something to take: {v}");
        assert_eq!(
            v["removed"].as_i64(),
            Some(tracks + vias),
            "tier 4: `removed` is the TOTAL, not 0, under --dry-run too: {v}"
        );
        assert_eq!(
            v["would_remove"].as_i64(),
            Some(tracks + vias),
            "would_remove stays as the explicit alias: {v}"
        );
        assert_eq!(v["dry_run"], serde_json::json!(true), "and dry_run says nothing was written: {v}");

        // The real rip removes exactly what the dry run promised.
        let mut real = args.clone();
        real.push("--json");
        let w = pcbr_board(&b, "rip", &real).json();
        assert_eq!(
            w["removed"], v["removed"],
            "the dry run must predict the real rip's `removed`: dry {v}, real {w}"
        );
    }
}

/// Tier 4. `dump --json` dropped the per-item `length_mm` that only the text
/// form had, which is what forced the hand-summing that exposed R4-09. The JSON
/// must carry it per item AND as the net's total, and it must agree with the
/// text form and with `route`'s `net_length_mm`.
#[test]
fn dump_json_carries_length() {
    let b = Board::fixture("routed");
    let v = pcbr_board(&b, "dump", &["--net", "CAM_SCL", "--json"]).json();
    let items = v["items"].as_array().cloned().unwrap_or_default();
    assert!(!items.is_empty(), "setup: CAM_SCL must carry copper: {v}");

    let mut sum = 0.0;
    for i in &items {
        if i["kind"] == "via" {
            continue;
        }
        sum += i["length_mm"]
            .as_f64()
            .unwrap_or_else(|| panic!("tier 4: every segment/arc needs length_mm: {i}"));
    }
    let total = v["length_mm"]
        .as_f64()
        .unwrap_or_else(|| panic!("tier 4: dump --json must report the net's total length_mm: {v}"));
    assert!(near(total, sum, 1e-6), "the total must be the sum of the items: {total} vs {sum}");

    // The text form's `len=` values are the same numbers.
    let text = pcbr_board(&b, "dump", &["--net", "CAM_SCL"]);
    let from_text: f64 = text
        .out()
        .lines()
        .filter_map(|l| l.split("len=").nth(1))
        .filter_map(|n| n.trim().parse::<f64>().ok())
        .sum();
    assert!(
        near(from_text, sum, 0.01),
        "JSON and text must report the same copper ({from_text} vs {sum}):\n{}",
        text.out()
    );
}

// ---------------------------------------------------------------------------
// K1a's cross-layer finding — `--layer L` must actually route ON L
// ---------------------------------------------------------------------------

/// A cross-layer route is two legs joined by one via, and WHERE the via goes
/// decides which layer carries the bulk: beside the `to` pad and leg 1 (the
/// source layer) is the long one, beside `from` and leg 2 (the target layer)
/// is. It used to be beside `to` unconditionally — right only when the FROM pad
/// is the one already on `--layer`.
///
/// So for the common "SMD pad -> through-hole pad" shape, `--layer` was a lie:
/// K1a measured `route --from U3.32 --to U4.14 --layer In1.Cu` reporting
/// `connected, 56.35 mm, layer F.Cu->In1.Cu` while the board got 55.46 mm of
/// F.Cu and **0.88 mm of In1.Cu**. `route`'s CLI cannot work around it the way
/// `autoroute` did (it canonicalises the pad order when unsteered), so the
/// requested layer has to win here.
///
/// Reproduced on smoke555: C3.1 is F.Cu-only, J1.1 is a through-hole pad, and
/// `C3.1` sorts before `J1.1`, so the canonical order puts the SMD pad first —
/// exactly the shape that used to misplace the via.
#[test]
fn a_cross_layer_route_runs_on_the_layer_it_was_given() {
    let b = Board::fixture("smoke555");
    assert!(
        pcbr_board(&b, "rip", &["--net", "VCC", "--include-vias"]).ok(),
        "setup: clear VCC so the pair is routable"
    );

    let r = pcbr_board(&b, "route", &["--from", "C3.1", "--to", "J1.1", "--layer", "B.Cu", "--json"]);
    let v = r.json();
    assert_eq!(v["status"], "connected", "setup: the pair must route: {v}");
    assert_eq!(v["vias"].as_i64(), Some(1), "a cross-layer route plants one via: {v}");

    // Split the net's copper by layer, from `dump` — the board, not the report.
    let items = pcbr_board(&b, "dump", &["--net", "VCC", "--json"]).json()["items"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let on = |layer: &str| -> f64 {
        items
            .iter()
            .filter(|i| i["layer"] == layer)
            .map(|i| i["length_mm"].as_f64().unwrap_or(0.0))
            .sum()
    };
    let (front, back) = (on("F.Cu"), on("B.Cu"));
    assert!(
        back > front,
        "`--layer B.Cu` must put the BULK of the connection on B.Cu, not a stub \
         (F.Cu {front:.3} mm vs B.Cu {back:.3} mm): {v}"
    );
    // The F.Cu part is only the pad escape up to the via.
    assert!(
        front < 3.0,
        "only the pad escape belongs on the source layer (F.Cu {front:.3} mm): {v}"
    );
}
