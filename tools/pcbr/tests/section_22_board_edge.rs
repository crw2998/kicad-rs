//! R4 / J1 — THE ROUTER AND THE BOARD EDGE (round-3 findings R3-24, R3-15).
//!
//! **R3-24.** `autoroute` laid a 3.2 mm VBUS track completely OUTSIDE the
//! esp32c3 board rectangle; `drc --fab jlcpcb` then reported ten
//! `copper_edge_clearance` errors, while the two cheap in-loop gates an agent is
//! told to use (`conflicts`, `status`) both said the board was fine. The agent
//! lost about half its session ripping and hand-routing the USB-C escape. Root
//! cause: the PNS board sync never turned `Edge.Cuts` into obstacles, so the
//! walkaround happily went round an obstacle on the OUTSIDE of the board.
//!
//! The `edge_escape` fixture is that failure in miniature: a tight 20 x 12 mm
//! outline, two VBUS pads 0.6 mm clear of the bottom edge, and between them an
//! edge connector's shell pad (an `attr conn` pad, which the edge-clearance rule
//! exempts — exactly like a USB-C receptacle) forming a wall from mid-board to
//! the edge. The SHORTEST way round that wall runs outside the board, which is
//! the route the edge-blind router took (measured before the fix: three
//! segments, the middle one `(5.125,12.125) -> (14.875,12.125)`, and
//! `copper_edge_clearance: 3` from `drc`).
//!
//! **R3-15.** A miss said "boxed in by existing copper" / "rip an adjacent net"
//! without naming the copper or the side, which drove ~100-call `locate --at`
//! sweeps. The `boxed_pad` fixture closes a GND track ring around U1.1.
//!
//! Run: `cargo test -p pcbr --test section_22_board_edge`.

mod common;
use common::*;

/// The fixture outline (mm) of `edge_escape`: x 0..20, y 0..12.
const EDGE_ESCAPE_OUTLINE: (f64, f64, f64, f64) = (0.0, 0.0, 20.0, 12.0);

/// `copper_edge_clearance` violations in a `drc --json` report.
fn edge_violations(board: &Board) -> i64 {
    let v = pcbr_board(board, "drc", &["--json"]).json();
    v["by_type"]["copper_edge_clearance"].as_i64().unwrap_or(0)
}

/// Every `(segment (start x y) (end x y) …)` endpoint in the board text.
fn segment_endpoints(text: &str) -> Vec<(f64, f64)> {
    let mut pts = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if !l.starts_with("(segment") {
            continue;
        }
        for key in ["(start ", "(end "] {
            if let Some(i) = l.find(key) {
                let rest = &l[i + key.len()..];
                let nums: Vec<f64> = rest
                    .split(|c: char| c == ')' || c.is_whitespace())
                    .filter(|t| !t.is_empty())
                    .take(2)
                    .filter_map(|t| t.parse().ok())
                    .collect();
                if nums.len() == 2 {
                    pts.push((nums[0], nums[1]));
                }
            }
        }
    }
    pts
}

/// Assert no committed track endpoint lies outside the outline. (The DRC check
/// above is the authoritative one; this is the plain-geometry restatement of
/// the headline bug — "a track laid OUTSIDE the board rectangle" — so a failure
/// message shows the offending coordinates directly.)
fn assert_all_copper_inside(board: &Board, outline: (f64, f64, f64, f64)) {
    let (x0, y0, x1, y1) = outline;
    for (x, y) in segment_endpoints(&board.text()) {
        assert!(
            x >= x0 && x <= x1 && y >= y0 && y <= y1,
            "a committed track endpoint ({x:.3}, {y:.3}) lies OUTSIDE the board outline \
             {x0}..{x1} x {y0}..{y1} (R3-24)"
        );
    }
}

/// R3-24 — `autoroute` on a tight outline must not commit copper that breaks
/// board-edge clearance. Before the fix: `connected: 1`, and `drc` reported
/// `copper_edge_clearance: 3` for a VBUS track at y = 12.125 on a 0..12 board.
/// After: the router goes round the connector on the INSIDE of the board, the
/// connection still completes, and `drc` has no edge violation.
#[test]
fn autoroute_does_not_lay_copper_outside_a_tight_board_outline() {
    let b = Board::fixture("edge_escape");
    assert_eq!(edge_violations(&b), 0, "setup: the fixture itself must be edge-clean");

    let v = pcbr_board(&b, "autoroute", &["--json"]).json();
    assert_eq!(v["attempted"].as_i64(), Some(1), "setup: one VBUS connection; json {v}");

    assert_eq!(
        edge_violations(&b),
        0,
        "autoroute committed copper that violates board-edge clearance (R3-24). autoroute json: {v}\n\
         board VBUS copper:\n{}",
        pcbr_board(&b, "dump", &["--net", "VBUS"]).out()
    );
    assert_all_copper_inside(&b, EDGE_ESCAPE_OUTLINE);

    // Not merely "refused to route": there IS a legal route round the inside of
    // the connector, and a router that knows about the edge must find it.
    assert_eq!(
        v["connected"].as_i64(),
        Some(1),
        "the legal inside route exists and should be taken; json {v}"
    );
    // The new summary bucket exists and the buckets still add up.
    assert!(v["refused_edge"].is_i64(), "autoroute --json must carry `refused_edge`; json {v}");
}

/// R3-24 — the same guarantee for the single `route` command.
#[test]
fn route_does_not_lay_copper_outside_a_tight_board_outline() {
    let b = Board::fixture("edge_escape");
    let r = pcbr_board(&b, "route", &["--from", "U1.1", "--to", "U2.1", "--json"]);
    let v = r.json();
    assert_eq!(
        edge_violations(&b),
        0,
        "route committed copper that violates board-edge clearance (R3-24). route json: {v}"
    );
    assert_all_copper_inside(&b, EDGE_ESCAPE_OUTLINE);
    assert_eq!(v["status"], "connected", "the legal inside route exists; json {v}");
}

/// R3-24 — whatever the router does with a hint that points OFF the board, it
/// must never persist copper out there: either it drops/ignores the hint and
/// routes inside, or it refuses with `refused_edge` and leaves the board
/// byte-identical. A `refused_edge` must name the offending spot.
#[test]
fn route_never_persists_copper_steered_off_the_board() {
    let b = Board::fixture("edge_escape");
    let before = b.text();
    let r = pcbr_board(
        &b,
        "route",
        &["--from", "U1.1", "--to", "U2.1", "--waypoints", "10,12.8", "--json"],
    );
    let v = r.json();
    assert_eq!(edge_violations(&b), 0, "copper steered off the board was committed; json {v}");
    assert_all_copper_inside(&b, EDGE_ESCAPE_OUTLINE);
    if v["status"] == "refused_edge" {
        assert!(!r.ok(), "a refused route must exit non-zero");
        assert_eq!(b.text(), before, "a refused_edge route must not touch the board file");
        let hits = v["edge_violations"].as_array().expect("refused_edge carries edge_violations");
        assert!(!hits.is_empty(), "refused_edge must name at least one spot; json {v}");
        assert_eq!(hits[0]["net"], "VBUS", "json {v}");
    }
}

/// R3-15 — a boxed-in pad must be reported WITH the copper that boxes it in:
/// net, layer, kind, position and side. U1.1 sits inside a closed GND track
/// ring 0.85 mm from each face; before the fix the reason said only "boxed in
/// by existing copper … rip an adjacent net" and the JSON had no `blockers`.
///
/// R4/J2: the `boxed_pad` fixture gained a SECOND closed GND ring, on B.Cu at
/// 3 mm radius. R3-14's escape retry (route now tries a via dip off a clear
/// side of a boxed pad before giving up) legitimately escaped the F.Cu-only
/// ring by dropping a via inside it and running on B.Cu — a good route, and a
/// fixture that no longer boxed anything in. The B.Cu ring closes that door
/// (there is no legal via site with an escape on either layer), so the refusal
/// path this test is about is exercised again. The B.Cu ring sits 2.5 mm from
/// the pad's copper, outside the 2.0 mm blocker probe, so the blockers named
/// below are still exactly the four F.Cu ring sides.
#[test]
fn a_boxed_in_route_names_the_blocking_copper_and_its_side() {
    let b = Board::fixture("boxed_pad");
    let r = pcbr_board(&b, "route", &["--from", "U1.1", "--to", "U2.1", "--json"]);
    let v = r.json();
    assert!(!r.ok(), "the route cannot escape the ring; json {v}");
    let status = v["status"].as_str().unwrap_or("?");
    assert!(
        status == "no_copper" || status == "no_path",
        "expected a boxed-in miss, got {status}; json {v}"
    );

    let blockers = v["blockers"].as_array().unwrap_or_else(|| panic!("no `blockers` in {v}"));
    assert!(!blockers.is_empty(), "no blockers named; json {v}");
    for bl in blockers {
        assert_eq!(bl["pad"], "U1.1", "blocker for the wrong pad: {bl}");
        assert_eq!(bl["net"], "GND", "the ring is GND copper: {bl}");
        assert_eq!(bl["layer"], "F.Cu", "{bl}");
        assert_eq!(bl["kind"], "track", "{bl}");
        let gap = bl["gap_mm"].as_f64().unwrap_or(-1.0);
        assert!((gap - 0.85).abs() < 0.01, "gap should be the 0.85 mm ring clearance: {bl}");
    }
    // The ring surrounds the pad: all four sides must be named, each once, and
    // the anchor point must be ON the ring (8.5 / 11.5 mm), not on the pad.
    let mut sides: Vec<&str> = blockers.iter().filter_map(|b| b["side"].as_str()).collect();
    sides.sort();
    assert_eq!(sides, vec!["east", "north", "south", "west"], "json {v}");
    for bl in blockers {
        let (x, y) = (bl["x"].as_f64().unwrap(), bl["y"].as_f64().unwrap());
        let on_ring = [8.5, 11.5].iter().any(|r| (x - r).abs() < 1e-6 || (y - r).abs() < 1e-6);
        assert!(on_ring, "blocker anchor ({x}, {y}) is not on the GND ring: {bl}");
    }

    // The prose names the net and what to do about it, for agents reading text.
    let reason = v["reason"].as_str().unwrap_or("");
    assert!(reason.contains("[GND]"), "reason must name the blocking net: {reason}");
    assert!(reason.contains("pcbr rip --net GND"), "reason must say what to rip: {reason}");
    assert!(
        reason.contains("different pad pair on the same net"),
        "atmega asked for the 'different pad pair' hint: {reason}"
    );
}
