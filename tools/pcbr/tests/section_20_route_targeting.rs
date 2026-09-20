//! Regression tests — H3 "route targeting and flags".
//!
//! Like `section_13`–`section_19` these assert FIXED behaviour, so they run by
//! default (they are not `#[ignore]`d). Each one FAILS on the pre-H3 binary.
//!
//! The theme: an LLM agent cannot see the board. When `route` picks a different
//! pad, ignores a flag, or reports a path it did not lay, the agent builds its
//! next ten decisions on a false premise — which costs more than an outright
//! failure.
//!
//! | id | finding | test |
//! |---|---|---|
//! | H3.1 | a `ref.pin` matching SEVERAL pads resolved to the first one silently (a SOT-223 tab and pin 2 are both `2`; a USB-C's four shields are all `S1`; a tact switch has two `1`s), and two pads sharing a number could not be routed together at all | `ambiguous_pad_reference_warns_and_names_every_candidate`, `an_index_suffix_addresses_one_of_several_pads_sharing_a_number`, `two_pads_sharing_a_number_can_be_routed_to_each_other` |
//! | H3.2 | `--waypoints` steered an undocumented leg of a layer-changing route (the source-side F.Cu leg instead of the post-via leg), producing doubled-back spurs while the report said every waypoint was visited | `waypoint_leg_selects_which_leg_a_hint_steers`, `waypoint_report_names_the_leg_and_the_layer`, `a_waypoint_leg_this_route_does_not_have_is_refused` |
//! | H3.3 | `--via-at` / `--via2-at` were read and dropped on the floor when the route's shape had no such via — 0 vias, exit 0, no warning | `via_at_on_a_same_layer_route_is_refused_not_ignored`, `via2_at_on_a_cross_layer_route_is_refused_not_ignored` |
//! | H3.4 | a second via at an existing same-net via's point was STACKED — a duplicate drill `conflicts` cannot see (same-net pairs short-circuit) | `a_route_reuses_an_existing_via_instead_of_stacking_a_drill` (the standalone `via` command was already guarded — §5.6 — but the `route` path was not) |
//! | H3.5 | a route reported `connected` while committing a long dangling tail (an RP2040 board whose two switches shared all their uuids) | `a_route_that_reports_connected_has_joined_the_two_pads` |
//! | H3.6 | the PNS router resolved clearance from the BOARD MINIMUM where the net class applies, because router-created copper and no-net pads reached the DRC engine with empty netclass attribution | `router_clears_a_no_net_pad_by_the_net_class_clearance` |
//!
//! Fixtures: `pdtrigger` (+ its `.kicad_pro`) for the four `S1` shield pads and
//! the THT header; `power_route` (4 SMD pads on an otherwise empty board) for
//! the deterministic dip/via cases; `noconn_short` (+ the smoke555 project:
//! 0.2 mm `Default` clearance) for the no-net SOIC-8 on the route line; and
//! `footprints/` + `two_switches.net` for the tact switch whose library part has
//! two pads `1` and two pads `2`.

mod common;
use common::*;

use serde_json::Value;

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/// A temp dir (cwd for every run) holding copies of the named fixture files.
fn scratch(files: &[&str]) -> Board {
    let tmp = tempfile::tempdir().expect("tempdir");
    for f in files {
        std::fs::copy(fixtures_dir().join(f), tmp.path().join(f))
            .unwrap_or_else(|e| panic!("copy fixture {f}: {e}"));
    }
    let path = tmp.path().join(BOARD);
    Board { dir: tmp, path }
}

/// A board built by the current `init` from `two_switches.net` (SW1 + SW2, two
/// instances of a tact switch whose library footprint has two pads `1` and two
/// pads `2`, plus R1).
fn two_switches() -> Board {
    let b = scratch(&["two_switches.net"]);
    let fpd = fixtures_dir().join("footprints").to_string_lossy().into_owned();
    let r = pcbr(
        &b,
        &[
            "init", "--net", "two_switches.net", "--fp-dir", fpd.as_str(), "--outline", "40x30",
            "--out", BOARD,
        ],
    );
    assert!(r.ok(), "setup: init failed:\n{}", r.out());
    b
}

/// `dump --net N --json` → the laid items (segments/arcs/vias) with geometry.
fn dump_items(b: &Board, net: &str) -> Vec<Value> {
    pcbr_board(b, "dump", &["--net", net, "--json"]).json()["items"]
        .as_array()
        .expect("dump.items")
        .clone()
}

/// Distance (mm) from `(x, y)` to a dumped segment/via item, or `None` when the
/// item is not on `layer`.
fn item_dist(item: &Value, layer: &str, x: f64, y: f64) -> Option<f64> {
    let on = item["layer"].as_str().unwrap_or("");
    let pt = |k: &str| -> (f64, f64) {
        let a = item[k].as_array().expect("point");
        (a[0].as_f64().unwrap(), a[1].as_f64().unwrap())
    };
    match item["kind"].as_str().unwrap_or("") {
        "via" => {
            let (cx, cy) = pt("at");
            Some((cx - x).hypot(cy - y))
        }
        _ => {
            if on != layer {
                return None;
            }
            let (ax, ay) = pt("start");
            let (bx, by) = pt("end");
            let (dx, dy) = (bx - ax, by - ay);
            let l2 = dx * dx + dy * dy;
            let t = if l2 <= f64::EPSILON { 0.0 } else { (((x - ax) * dx + (y - ay) * dy) / l2).clamp(0.0, 1.0) };
            Some((x - (ax + t * dx)).hypot(y - (ay + t * dy)))
        }
    }
}

/// The closest approach (mm) of this net's copper ON `layer` to `(x, y)`.
fn closest_on_layer(b: &Board, net: &str, layer: &str, x: f64, y: f64) -> f64 {
    dump_items(b, net)
        .iter()
        .filter(|i| i["kind"].as_str() != Some("via"))
        .filter_map(|i| item_dist(i, layer, x, y))
        .fold(f64::INFINITY, f64::min)
}

/// Every `(x, y)` a dumped segment ends at, on any layer.
fn endpoints(b: &Board, net: &str) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for i in dump_items(b, net) {
        for k in ["start", "end", "at"] {
            if let Some(a) = i[k].as_array() {
                out.push((a[0].as_f64().unwrap(), a[1].as_f64().unwrap()));
            }
        }
    }
    out
}

/// Does the ratsnest still ask for the link between the pads at these two mm
/// points? (Two pads in the same connectivity cluster can never carry a ratsnest
/// edge between them.) Compared by COORDINATE so the check does not depend on
/// how a pad is NAMED.
fn ratsnest_joins_points(b: &Board, a: (f64, f64), bb: (f64, f64)) -> bool {
    let near = |e: &Value, k: &str, p: (f64, f64)| {
        let (x, y) = (e[k]["x"].as_f64().unwrap_or(f64::NAN), e[k]["y"].as_f64().unwrap_or(f64::NAN));
        (x - p.0).abs() < 1e-3 && (y - p.1).abs() < 1e-3
    };
    pcbr_board(b, "ratsnest", &["--json"])
        .json()
        .as_array()
        .expect("ratsnest array")
        .iter()
        .any(|e| (near(e, "a", a) && near(e, "b", bb)) || (near(e, "a", bb) && near(e, "b", a)))
}

/// `locate --ref R.PIN --json` → the pad's mm position.
fn pad_xy(b: &Board, spec: &str) -> (f64, f64) {
    let v = pcbr_board(b, "locate", &["--ref", spec, "--json"]).json();
    (v["x"].as_f64().expect("locate.x"), v["y"].as_f64().expect("locate.y"))
}

/// The dip-route arguments shared by the H3.2 / H3.4 `power_route` cases: two
/// F.Cu SMD pads 20 mm apart, routed on B.Cu with BOTH vias pinned, so the three
/// legs are exactly F.Cu 100→105, B.Cu 105→115, F.Cu 115→120.
const DIP: [&str; 8] =
    ["--from", "P1.1", "--to", "P2.1", "--layer", "B.Cu", "--via-at", "105,100"];

fn dip_args<'a>(extra: &[&'a str]) -> Vec<&'a str> {
    let mut a: Vec<&str> = DIP.to_vec();
    a.extend_from_slice(&["--via2-at", "115,100"]);
    a.extend_from_slice(extra);
    a
}

// ===========================================================================
// H3.1 — a pad reference never resolves silently to one of several candidates
// ===========================================================================

/// H3.1 — `J1` on the PD-trigger board is a USB-C receptacle with FOUR shield
/// pads all numbered `S1`. `route --to J1.S1` used to take the first one with no
/// hint that a choice had been made, so an agent laid 10.5 mm of track under the
/// connector to a pad it never meant to reach. CORRECT: the run WARNS, naming
/// the pad it chose and every alternative, in a form that can be pasted back in.
#[test]
fn ambiguous_pad_reference_warns_and_names_every_candidate() {
    let b = Board::fixture("pdtrigger");
    let r = pcbr_board(&b, "route", &["--from", "JP1.2", "--to", "J1.S1", "--dry-run", "--json"]);
    let out = r.out();
    assert!(
        out.contains("WARNING") && out.contains("J1.S1"),
        "an ambiguous --to must WARN that it picked one of several pads; got:\n{out}"
    );
    assert!(
        out.contains("4 pads"),
        "the warning must say HOW MANY pads share the number; got:\n{out}"
    );
    for alt in ["J1.S1#1", "J1.S1#2", "J1.S1#3", "J1.S1#4"] {
        assert!(out.contains(alt), "the warning must name the candidate {alt}; got:\n{out}");
    }
    assert!(
        out.contains("3.150") && out.contains("7.330"),
        "the warning must give each candidate's position; got:\n{out}"
    );
}

/// H3.1 — the deterministic way to name ONE of the pads sharing a number:
/// `REF.PIN#N` (N-th in board order) and `REF.PIN@x,y` (nearest that point).
/// `locate` prints pads in exactly that form, so its output round-trips into
/// `route`. Two different suffixes must select two different pads.
#[test]
fn an_index_suffix_addresses_one_of_several_pads_sharing_a_number() {
    let b = Board::fixture("pdtrigger");

    // `locate --ref J1` prints the four shields as J1.S1#1 … J1.S1#4.
    let listing = pcbr_board(&b, "locate", &["--ref", "J1"]);
    assert!(listing.ok(), "locate failed: {}", listing.out());
    for n in 1..=4 {
        assert!(
            listing.contains(&format!("J1.S1#{n} at")),
            "locate --ref J1 must list the shields as J1.S1#N (missing #{n}); got:\n{}",
            listing.out()
        );
    }

    // Each suffix resolves to its OWN pad.
    let p1 = pad_xy(&b, "J1.S1#1");
    let p2 = pad_xy(&b, "J1.S1#2");
    assert!(
        (p1.0 - p2.0).abs() > 1.0,
        "J1.S1#1 {p1:?} and J1.S1#2 {p2:?} must be different pads"
    );
    // …and the coordinate form picks the same pad as the index that names it.
    let by_xy = pad_xy(&b, &format!("J1.S1@{:.3},{:.3}", p2.0, p2.1));
    assert_eq!(by_xy, p2, "J1.S1@x,y must resolve to the pad at that point");

    // `route` honours the suffix: the straight-line distance to #2 differs from
    // the (silently chosen) #1, which is exactly the 4-vs-11 mm error the agents
    // could not see.
    let to1 = pcbr_board(&b, "route", &["--from", "JP1.2", "--to", "J1.S1#1", "--dry-run", "--json"])
        .json()["straight_mm"]
        .as_f64()
        .expect("straight_mm");
    let to2 = pcbr_board(&b, "route", &["--from", "JP1.2", "--to", "J1.S1#2", "--dry-run", "--json"])
        .json()["straight_mm"]
        .as_f64()
        .expect("straight_mm");
    assert!(
        (to1 - to2).abs() > 1.0,
        "routing to J1.S1#1 ({to1:.3} mm) and J1.S1#2 ({to2:.3} mm) must target DIFFERENT pads"
    );
    // And an out-of-range index is an error, not a silent fallback to #1.
    let bad = pcbr_board(&b, "route", &["--from", "JP1.2", "--to", "J1.S1#9", "--dry-run", "--json"]);
    assert!(!bad.ok(), "J1.S1#9 names no pad and must fail; got:\n{}", bad.out());
}

/// H3.1 — a tact switch has TWO pads `1` and TWO pads `2`, and the ratsnest +
/// DRC require each same-numbered pair to be joined by copper. `route --from
/// SW1.1 --to SW1.1` was rejected as "the same pad", so an agent had to build a
/// copper zone over the pair to satisfy connectivity. CORRECT: the two pads are
/// two DIFFERENT pads and route normally once named exactly.
#[test]
fn two_pads_sharing_a_number_can_be_routed_to_each_other() {
    let b = two_switches();

    let listing = pcbr_board(&b, "locate", &["--ref", "SW1"]);
    assert!(
        listing.contains("SW1.1#1 at") && listing.contains("SW1.1#2 at"),
        "the switch's two pads numbered 1 must be addressable; got:\n{}",
        listing.out()
    );

    let r = pcbr_board(&b, "route", &["--from", "SW1.1#1", "--to", "SW1.1#2", "--json"]);
    let v = r.json();
    assert!(
        r.ok(),
        "routing between two pads that merely SHARE a number must work; exit {} json {v}",
        r.status
    );
    assert_eq!(
        v["status"].as_str(),
        Some("connected"),
        "SW1.1#1 -> SW1.1#2 must connect: {v}"
    );
    assert!(v["length_mm"].as_f64().unwrap_or(0.0) > 0.0, "it must lay copper: {v}");

    // The genuinely-identical reference is still an error, and the message now
    // points at the suffix that separates the two pads.
    let same = pcbr_board(&b, "route", &["--from", "SW1.1#1", "--to", "SW1.1#1", "--json"]);
    assert!(!same.ok(), "a pad to ITSELF is still an error; got:\n{}", same.out());
    assert!(same.out().contains("same pad"), "got:\n{}", same.out());
}

// ===========================================================================
// H3.2 — a waypoint steers a NAMED leg, and "visited" considers the layer
// ===========================================================================

/// H3.2 — with an SMD start pad and a pinned via, `--waypoints` were applied to
/// the source-side leg rather than the post-via leg the agent meant, producing
/// doubled-back spurs and dangling tails while the report still said every
/// waypoint was visited. Which leg a hint steers was never documented and could
/// not be chosen. CORRECT: `--waypoint-leg from|middle|to` names the leg, and
/// the copper really lands on that leg.
///
/// The dip route here has exactly three legs — F.Cu 100→105, B.Cu 105→115,
/// F.Cu 115→120 — so "which leg took the detour" is directly observable in
/// `dump`.
#[test]
fn waypoint_leg_selects_which_leg_a_hint_steers() {
    // `middle` (the documented DEFAULT for a dip): the B.Cu leg detours.
    let b = Board::fixture("power_route");
    let r = pcbr_board(&b, "route", &dip_args(&["--waypoints", "110,106", "--waypoint-leg", "middle", "--json"]));
    let v = r.json();
    assert!(r.ok(), "dip route failed: {v}");
    assert_eq!(v["status"], "connected", "{v}");
    assert!(
        closest_on_layer(&b, "PWR", "B.Cu", 110.0, 106.0) < 0.25,
        "--waypoint-leg middle must steer the B.Cu dip leg through the waypoint; dump: {:?}",
        dump_items(&b, "PWR")
    );
    assert!(
        closest_on_layer(&b, "PWR", "F.Cu", 110.0, 106.0) > 1.0,
        "the OUTER legs must be left alone; dump: {:?}",
        dump_items(&b, "PWR")
    );

    // `from`: the F.Cu source-side escape detours instead, and the dip leg stays
    // the straight 105→115 run.
    let b2 = Board::fixture("power_route");
    let r2 = pcbr_board(&b2, "route", &dip_args(&["--waypoints", "102,104", "--waypoint-leg", "from", "--json"]));
    assert!(r2.ok(), "dip route failed: {}", r2.out());
    assert!(
        closest_on_layer(&b2, "PWR", "F.Cu", 102.0, 104.0) < 0.25,
        "--waypoint-leg from must steer the from-side F.Cu leg; dump: {:?}",
        dump_items(&b2, "PWR")
    );
    assert!(
        closest_on_layer(&b2, "PWR", "B.Cu", 102.0, 104.0) > 1.0,
        "the dip leg must be left alone; dump: {:?}",
        dump_items(&b2, "PWR")
    );

    // `to`: the F.Cu landing escape detours.
    let b3 = Board::fixture("power_route");
    let r3 = pcbr_board(&b3, "route", &dip_args(&["--waypoints", "118,104", "--waypoint-leg", "to", "--json"]));
    assert!(r3.ok(), "dip route failed: {}", r3.out());
    assert!(
        closest_on_layer(&b3, "PWR", "F.Cu", 118.0, 104.0) < 0.25,
        "--waypoint-leg to must steer the to-side F.Cu leg; dump: {:?}",
        dump_items(&b3, "PWR")
    );
    assert!(
        closest_on_layer(&b3, "PWR", "B.Cu", 118.0, 104.0) > 1.0,
        "the dip leg must be left alone; dump: {:?}",
        dump_items(&b3, "PWR")
    );
}

/// H3.2 — the report must say WHICH leg each hint steered and on WHICH LAYER the
/// visit was measured, because "visited" used to be judged against every piece
/// of copper the route laid, on any layer: a trace running under the point on
/// the other side of the board counted as a visit, which is how a doubled-back
/// spur came back as `waypoints_dropped: 0`.
#[test]
fn waypoint_report_names_the_leg_and_the_layer() {
    let b = Board::fixture("power_route");
    let v = pcbr_board(&b, "route", &dip_args(&["--waypoints", "110,106", "--json"])).json();
    let w = &v["waypoints"][0];
    assert_eq!(
        w["leg"].as_str(),
        Some("middle"),
        "a dip's default waypoint leg is the between-the-vias leg: {v}"
    );
    assert_eq!(
        w["layer"].as_str(),
        Some("B.Cu"),
        "the visit must be measured on the leg's own layer: {v}"
    );
    assert_eq!(w["visited"], serde_json::json!(true), "{v}");
    assert_eq!(v["waypoints_dropped"].as_u64(), Some(0), "{v}");

    // The same facts in the text report.
    let t = Board::fixture("power_route");
    let text = pcbr_board(&t, "route", &dip_args(&["--waypoints", "110,106", "--waypoint-leg", "to"]));
    assert!(
        text.contains("[to leg, F.Cu]"),
        "the text report must name the leg and its layer; got:\n{}",
        text.out()
    );
}

/// H3.2 — a `--waypoint-leg` this route's SHAPE does not have is refused with
/// the legs it does have, rather than being quietly folded into another leg.
#[test]
fn a_waypoint_leg_this_route_does_not_have_is_refused() {
    let b = Board::fixture("power_route");
    let before = b.text();
    // S1.1 -> S2.1 is a plain same-layer F.Cu route: one leg, no via.
    let r = pcbr_board(
        &b,
        "route",
        &["--from", "S1.1", "--to", "S2.1", "--waypoints", "110,106", "--waypoint-leg", "middle"],
    );
    assert!(!r.ok(), "a leg this route has not must be refused; got:\n{}", r.out());
    assert!(
        r.out().contains("--waypoint-leg middle") && r.out().contains("'from' only"),
        "the refusal must name the legs this route DOES have; got:\n{}",
        r.out()
    );
    assert_eq!(b.text(), before, "a refused route must leave the board untouched");

    // The legs it does have are accepted.
    let ok = pcbr_board(
        &b,
        "route",
        &["--from", "S1.1", "--to", "S2.1", "--waypoints", "110,106", "--waypoint-leg", "from", "--json"],
    );
    assert!(ok.ok(), "the shape's own leg must be accepted; got:\n{}", ok.out());
}

// ===========================================================================
// H3.3 — a via-position flag is honoured or refused, never ignored
// ===========================================================================

/// H3.3 — `--via-at` on a through-hole → through-hole route was read and
/// dropped: 0 vias, a 61 mm all-F.Cu route, exit 0, no warning. CORRECT: a
/// same-layer route plants no via, so the flag is REFUSED with the reason and
/// the way to get a via (dip onto another `--layer`, or place one with `via`).
#[test]
fn via_at_on_a_same_layer_route_is_refused_not_ignored() {
    let b = Board::fixture("pdtrigger");
    let before = b.text();
    // JP1.1 and JP1.7 are both THT pads exposing F.Cu: one leg, no via.
    let r = pcbr_board(&b, "route", &["--from", "JP1.1", "--to", "JP1.7", "--via-at", "12,12", "--json"]);
    assert!(
        !r.ok(),
        "--via-at on a same-layer route must not be silently ignored; exit {} out:\n{}",
        r.status,
        r.out()
    );
    assert!(
        r.out().contains("--via-at cannot apply"),
        "the refusal must say WHY the flag cannot apply; got:\n{}",
        r.out()
    );
    assert!(
        r.out().contains("--layer"),
        "the refusal must say how to get a via instead; got:\n{}",
        r.out()
    );
    assert_eq!(b.text(), before, "a refused route must leave the board untouched");
}

/// H3.3 — `--via2-at` was ignored when the route's shape has only ONE via (the
/// pads on opposite layers, bridged by a single through via). CORRECT: refused,
/// naming the one via `--via-at` does pin.
#[test]
fn via2_at_on_a_cross_layer_route_is_refused_not_ignored() {
    let b = Board::fixture("pdtrigger");
    let before = b.text();
    // U1.9 is an F.Cu SMD pad; JP1.7 is THT, so `--layer B.Cu` resolves it to
    // B.Cu: a cross-layer route with exactly one via.
    let r = pcbr_board(
        &b,
        "route",
        &["--from", "U1.9", "--to", "JP1.7", "--layer", "B.Cu", "--via2-at", "12,12", "--json"],
    );
    assert!(
        !r.ok(),
        "--via2-at on a one-via route must not be silently ignored; exit {} out:\n{}",
        r.status,
        r.out()
    );
    assert!(
        r.out().contains("--via2-at cannot apply") && r.out().contains("ONE through via"),
        "the refusal must say the route plants only one via; got:\n{}",
        r.out()
    );
    assert_eq!(b.text(), before, "a refused route must leave the board untouched");
}

// ===========================================================================
// H3.4 — a via is reused, never stacked
// ===========================================================================

/// H3.4 — routing a second dip into an existing same-net via (or `--via2-at` on
/// a point that already carries one) used to ADD a duplicate via at the
/// identical coordinate: an unmanufacturable stacked drill that `conflicts`
/// never sees, because the clearance/hole checks short-circuit on a same-net
/// pair. CORRECT: the existing via is REUSED (connectivity is unchanged — same
/// net, same point, same span) and the report says how many.
#[test]
fn a_route_reuses_an_existing_via_instead_of_stacking_a_drill() {
    let b = Board::fixture("power_route");
    let first = pcbr_board(&b, "route", &dip_args(&["--json"]));
    assert!(first.ok(), "setup route failed: {}", first.out());
    let vias_before = dump_items(&b, "PWR").iter().filter(|i| i["kind"] == "via").count();
    assert_eq!(vias_before, 2, "setup: the dip plants two vias");

    // R4/J2 (R3-16): the two pads are now JOINED by the first route, so a plain
    // second `route` is an explicit `already_connected` no-op (it used to be a
    // silent one reported as `connected`). `--parallel` is the flag that asks
    // for a second conductor anyway — which is exactly the situation this test
    // is about, because that conductor's dip lands on the SAME via points.
    let again = pcbr_board(&b, "route", &dip_args(&["--parallel", "--json"]));
    let v = again.json();
    assert!(again.ok(), "the second route should still succeed: {v}");
    assert_eq!(v["status"], "connected", "{v}");

    let items = dump_items(&b, "PWR");
    let vias: Vec<&Value> = items.iter().filter(|i| i["kind"] == "via").collect();
    assert_eq!(
        vias.len(),
        2,
        "a second via at an existing via's point is a stacked drill; the route must reuse \
         the existing via. vias now: {vias:?}"
    );
    assert!(
        v["vias_reused"].as_u64().unwrap_or(0) > 0,
        "the report must say the route reused an existing via rather than drilling again: {v}"
    );

    // No two vias share a point.
    for (i, a) in vias.iter().enumerate() {
        for bb in vias.iter().skip(i + 1) {
            let (pa, pb) = (&a["at"], &bb["at"]);
            assert_ne!(pa, pb, "two vias at the same point ({pa}) is a duplicate drill");
        }
    }
}

// ===========================================================================
// H3.5 — `connected` means the two requested pads really are joined
// ===========================================================================

/// H3.5 — on the RP2040 board a route reported `connected 60.67 mm, conflicts 0`
/// and committed a 60 mm dangling tail that ended 1.06 mm short of SW1's
/// BOOTSEL pad. That board carried TWO switches sharing all their uuids, and
/// `route` resolves a `ref.pin` to a PNS item through the pad UUID, so the
/// router aimed at the other instance's pad.
///
/// `init` now gives every footprint instance its own uuids (H1.1), so the
/// mis-aim cannot happen — this test PASSES on the pre-H3 binary too (it is
/// deliberately written with bare pad references and coordinate checks), and pins
/// the contract so it cannot come back: a route that reports `connected` has
/// joined the two pads it was asked for, checked INDEPENDENTLY of the route's
/// own report (the net's unconnected count, and copper actually reaching both
/// pad centres).
#[test]
fn a_route_that_reports_connected_has_joined_the_two_pads() {
    let b = two_switches();
    // Bare `SW1.1` / `SW2.1` (not the `#N` form) so this runs identically on the
    // pre-H3 binary, and every check is by COORDINATE rather than by name.
    for (from, to, net) in [("R1.1", "SW1.1", "BOOT"), ("R1.2", "SW2.1", "RESET")] {
        let (fx, fy) = pad_xy(&b, from);
        let (tx, ty) = pad_xy(&b, to);
        let r = pcbr_board(&b, "route", &["--from", from, "--to", to, "--json"]);
        let v = r.json();
        assert_eq!(
            v["status"].as_str(),
            Some("connected"),
            "route {from} -> {to} must connect: {v}"
        );

        // Independent check 1 — the ratsnest no longer asks for THIS link. (Two
        // pads in the same connectivity cluster can never carry an edge between
        // them; the net has a third pad, so its total unconnected count is not
        // the right question.)
        assert!(
            !ratsnest_joins_points(&b, (fx, fy), (tx, ty)),
            "route {from} -> {to} reported `connected` but the ratsnest still wants that \
             link, so the pads are in different clusters: {v}"
        );

        // Independent check 2 — the committed copper actually REACHES both pads;
        // a route that stops 1.06 mm short has laid a dangling tail.
        let ends = endpoints(&b, net);
        for (name, px, py) in [(from, fx, fy), (to, tx, ty)] {
            let best = ends
                .iter()
                .map(|&(x, y)| (x - px).hypot(y - py))
                .fold(f64::INFINITY, f64::min);
            assert!(
                best < 0.5,
                "route {from} -> {to} reported `connected` but the copper it laid gets no \
                 closer than {best:.3} mm to {name} ({px:.3}, {py:.3}) — a dangling tail. \
                 report: {v}"
            );
        }
    }
}

// ===========================================================================
// H3.6 — the router enforces the NET CLASS clearance, not the board minimum
// ===========================================================================

/// H3.6 — three routes on the ATmega board were refused by the conflict guard
/// with "netclass 0.2000; actual 0.1270": 0.127 mm is exactly the JLCPCB
/// minimum `init --fab` writes, so the guard was catching the ROUTER'S OWN
/// output laid at the board minimum where the net class applies.
///
/// Root cause (see `crates/kicad-pns/src/pns_board_iface.rs`): the PNS rule
/// resolver delegates to the same `DrcEngine` as `drc`/`conflicts`, and a net
/// class reaches that engine only as a rule conditioned on
/// `A.hasExactNetclass('X')` — which needs BOTH the class name AND
/// `is_connected`. Router-created items (the head line, every assembled `LINE`,
/// router-made vias) carried no class at all, and PNS set `is_connected =
/// net_code > 0` while the DRC snapshot sets it true for every pad/track/via.
/// So new copper against a NO-NET pad matched no class rule on either side and
/// `eval_rules` fell through to `min_clearance`.
///
/// `noconn_short` is that case in miniature: net SIG's two pads 44 mm apart with
/// a no-net SOIC-8 sitting on the centre line, and the smoke555 project whose
/// `Default` class clearance is 0.2 mm. The old router drove the track straight
/// THROUGH U1.2 and U1.7 (two `shorting_items`, which the D1b guard then had to
/// refuse). CORRECT: the router sees the no-net pads at the class clearance and
/// routes clear of them.
#[test]
fn router_clears_a_no_net_pad_by_the_net_class_clearance() {
    let b = Board::fixture("noconn_short");
    assert_eq!(conflicts_count(&b), 0, "fixture sanity: the board starts clean");

    let r = pcbr_board(&b, "route", &["--from", "J1.1", "--to", "J2.1", "--json"]);
    let v = r.json();
    assert!(
        r.ok(),
        "the router must route CLEAR of the no-net pads instead of laying copper at the \
         board minimum and having the conflict guard refuse its own output; exit {} json {v}",
        r.status
    );
    assert_eq!(v["status"], "connected", "{v}");
    assert_eq!(v["conflicts_added"].as_i64(), Some(0), "{v}");
    assert_eq!(conflicts_count(&b), 0, "the committed route must be conflict-free");

    // And specifically: the laid copper keeps at least the `Default` class
    // clearance (0.2 mm) from the no-net pads it used to short. U1.2 sits at
    // (15.525, 14.365) — on the straight line between J1.1 and J2.1.
    let (ux, uy) = pad_xy(&b, "U1.2");
    let d = closest_on_layer(&b, "SIG", "F.Cu", ux, uy);
    assert!(
        d > 0.2,
        "the route passes {d:.4} mm from the no-net pad U1.2 ({ux}, {uy}); the Default class \
         clearance is 0.2 mm and 0.127 mm is the board minimum the router used to fall back \
         to. dump: {:?}",
        dump_items(&b, "SIG")
    );
}
