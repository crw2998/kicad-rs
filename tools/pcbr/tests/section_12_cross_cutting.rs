//! Repro suite — FRICTION CATALOG §12 CROSS-CUTTING ("the tool made the agent
//! do it by hand"). See `scratch/route-jlc/PCBR_AGENT_FRICTION.md`.
//!
//! Because pcbr exposes no structured query for board geometry, every routing
//! agent dropped into Python regex against the raw `.kicad_pcb`. Each test below
//! asserts that one missing structured-query capability EXISTS — so it fails
//! today (the capability is absent) and passes once it lands. Run:
//! `cargo test -p pcbr --test section_12_cross_cutting -- --ignored`.
//!
//! Distinct from neighbouring sections: §7.5/§7.6 cover `locate`'s pad-centric
//! gaps; §3.3 covers the lock-STATE query; the items here are the board-GEOMETRY
//! queries the agents hand-rolled (point→trace/via, net geometry dump, zone
//! enumeration, single-via removal).

mod common;
use common::*;

/// §12 — "what is at point (x,y)": pcbr only answers with the nearest PAD, never
/// "this point is on net X's trace / via / zone." Agents fell back to hand-parsing
/// the file for nearby segments/vias (rvC-opus-max did this dozens of times).
///
/// On the `routed` board a GND via sits at (21.430, 62.500). CORRECT: a point
/// query there should be able to report the trace/via/net occupying the point.
/// Today `locate --at` returns only `{ref, pin, x, y, dist_mm}` (the nearest pad),
/// with no `net`/`via`/`trace`/`segment` field — so the structured point query is missing.
#[test]
#[ignore = "pcbr bug §12: no point query for net/trace/via at (x,y) — locate --at returns only the nearest pad"]
fn point_query_reports_trace_or_via_not_just_nearest_pad() {
    let b = Board::fixture("routed");
    let v = pcbr_board(&b, "locate", &["--at", "21.43,62.5", "--json"]).json();
    let has_occupant = v.get("net").is_some()
        || v.get("via").is_some()
        || v.get("trace").is_some()
        || v.get("segment").is_some()
        || v.get("items").is_some();
    assert!(
        has_occupant,
        "a point query at (21.43,62.5) (a GND via) should report the trace/via/net \
         occupying that point, not just the nearest pad; got: {v}"
    );
}

/// §12 — dump a net's segment/via geometry: agents extracted a net's intended-vs-
/// actual copper path by hand ~15× per opus run because pcbr has no command to
/// emit a net's laid geometry. (`ratsnest --net X --json` only lists UNCONNECTED
/// edges — it returns `[]` for a fully-routed net, never the laid segments/vias.)
///
/// CORRECT: a geometry dump (e.g. `pcbr dump --net GND --json`) should enumerate
/// the net's segments and vias. Today no such command exists (`unknown command`,
/// exit 2).
#[test]
#[ignore = "pcbr bug §12: no command to dump a net's laid segment/via geometry"]
fn dump_net_segment_and_via_geometry() {
    let b = Board::fixture("routed");
    let r = pcbr_board(&b, "dump", &["--net", "GND", "--json"]);
    assert!(
        r.ok(),
        "`pcbr dump --net GND --json` should enumerate the net's laid segments/vias \
         (the geometry agents hand-parsed from the file); got exit {} / {}",
        r.status,
        r.out()
    );
}

/// §12 — enumerate zones / `filled_polygon`s: GND connectivity debugging required
/// extracting `filled_polygon` islands and running point-in-polygon tests BY HAND.
/// pcbr has no command to list the board's zones / filled pours. (The existing
/// `zone` command only ADDS a rectangular pour; there is no read-only listing.)
///
/// CORRECT: a zone-enumeration query (e.g. `pcbr zones --json`) should list each
/// zone's net/layer and its filled polygons. Today no such command exists
/// (`unknown command 'zones'`, exit 2).
#[test]
#[ignore = "pcbr bug §12: no command to enumerate zones / filled_polygons"]
fn enumerate_zones_and_filled_polygons() {
    let b = Board::fixture("routed");
    let r = pcbr_board(&b, "zones", &["--json"]);
    assert!(
        r.ok(),
        "`pcbr zones --json` should enumerate the board's zones / filled pours \
         (for GND-island point-in-polygon checks agents did by hand); got exit {} / {}",
        r.status,
        r.out()
    );
}

/// §12 / §8.7 — remove or dedup a SINGLE via: routing/pinning produces co-located
/// duplicate vias (`holes_co_located`, `hole_to_hole 0.000 mm`), and `rip --net`
/// removes ALL of a net's copper, so agents hand-wrote Python to delete one via
/// S-expr block by coordinate (and once removed a load-bearing via by accident).
///
/// On the `routed` board a GND via sits at (21.430, 62.500). CORRECT: a primitive
/// to remove the single via at a coordinate (e.g. `via --at … --remove`, or a
/// `remove-via` command) should exist. Today `via --remove` errors `unknown flag`
/// and there is no `remove-via`/`unvia` command (exit 2).
#[test]
#[ignore = "pcbr bug §12/§8.7: no way to remove/dedup a single via by coordinate"]
fn remove_a_single_via_by_coordinate() {
    let b = Board::fixture("routed");
    let r = pcbr_board(&b, "via", &["--at", "21.43,62.5", "--net", "GND", "--remove"]);
    assert!(
        r.ok(),
        "removing the single via at (21.43,62.5) should be a primitive (e.g. \
         `via --at … --remove`), not require deleting `rip --net GND`'s whole net \
         or hand-editing the S-expr; got exit {} / {}",
        r.status,
        r.out()
    );
}
