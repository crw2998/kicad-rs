//! §39 — rule-aware diagnostics (powerbank routing attempt C, findings 2 and 4).
//!
//! * `route` refusals name blockers only on the layers the attempt used at
//!   each pad, give the rule each blocker is held to, and say when a pad is a
//!   PACKAGE FLOOR (no route can leave it under the rules).
//! * `drc` warns when a footprint's clearance override is smaller than a rule
//!   it silently replaces, and `drc --floor` lists the floored pads up front.
//!
//! Fixture `rule_diag` (2 layers, every pad F.Cu, a filled B.Cu GND plane
//! under all of them once `fill` has run):
//! * U1: HV pad 1 at (100,100) and GND pad 2 at (101.8,100), 0.8 mm apart —
//!   under the 2.5 mm `HV to GND` rule every point of either pad is too close
//!   to the other for the copper that must leave it.
//! * J1: HV pad 1 at (120,100), GND pad 2 ten mm away (not a floor).
//! * O1: footprint `(clearance 0.2)`, HV pad 1 and SIG pad 2 2 mm apart,
//!   under a 4 mm `HV to LV` rule.
//! * S1: the far end of SIG.

mod common;
use common::*;

const RULES: &str = "(version 1)\n\
(rule \"HV to GND\" (condition \"(A.NetClass == 'HV' && B.NetClass == 'GNDC') || (A.NetClass == 'GNDC' && B.NetClass == 'HV')\") (constraint clearance (min 2.5mm)))\n\
(rule \"HV to LV\" (condition \"(A.NetClass == 'HV' && B.NetClass == 'LV') || (A.NetClass == 'LV' && B.NetClass == 'HV')\") (constraint clearance (min 4mm)))\n";

fn setup() -> Board {
    let b = Board::fixture("rule_diag");
    for (class, net) in [("HV", "HV"), ("GNDC", "GND"), ("LV", "SIG")] {
        let r = pcbr_board(&b, "netclass", &["--class", class, "--nets", net, "--clearance", "0.2"]);
        assert!(r.ok(), "netclass {class}: {}", r.out());
    }
    std::fs::write(b.dir().join("board.kicad_dru"), RULES).expect("write rule file");
    let r = pcbr_board(&b, "fill", &[]);
    assert!(r.ok(), "fill: {}", r.out());
    b
}

#[test]
fn drc_warns_when_a_footprint_clearance_override_replaces_a_larger_rule() {
    let b = setup();
    let d = pcbr_board(&b, "drc", &["--quick", "--json"]).json();
    let rows = d["clearance_overrides"].as_array().expect("clearance_overrides");
    assert_eq!(rows.len(), 1, "only O1 carries an override: {d:#}");
    let o = &rows[0];
    assert_eq!(o["ref"], "O1", "{o:#}");
    assert_eq!(o["source"], "footprint", "{o:#}");
    assert_eq!(o["override_mm"].as_f64(), Some(0.2), "{o:#}");
    assert_eq!(o["rule"], "rule 'HV to LV'", "{o:#}");
    assert_eq!(o["rule_mm"].as_f64(), Some(4.0), "{o:#}");

    let text = pcbr_board(&b, "drc", &["--quick"]);
    assert!(
        text.contains("WARNING clearance override: O1: footprint clearance 0.200 mm overrides rule 'HV to LV' (4.000 mm"),
        "{}",
        text.out()
    );
}

#[test]
fn drc_floor_lists_the_pads_no_route_can_leave() {
    let b = setup();
    let d = pcbr_board(&b, "drc", &["--quick", "--floor", "--json"]).json();
    let rows = d["floor"]["rows"].as_array().expect("floor rows");
    let pads: Vec<&str> = rows.iter().map(|r| r["pad"].as_str().unwrap_or("")).collect();
    assert_eq!(pads, ["U1.1", "U1.2"], "{d:#}");
    let block = &rows[0]["layers"][0]["blocked_by"][0];
    assert_eq!(rows[0]["layers"][0]["layer"], "F.Cu", "{d:#}");
    assert_eq!(block["pad"], "U1.2", "{d:#}");
    assert_eq!(block["rule"], "rule 'HV to GND'", "{d:#}");
    assert_eq!(block["required_mm"].as_f64(), Some(2.5), "{d:#}");
    // The farthest point of U1.1 (x = 99.5) is 1.8 mm from U1.2's edge.
    let far = block["farthest_mm"].as_f64().unwrap_or(0.0);
    assert!((far - 1.8).abs() < 0.01, "{d:#}");

    // Without --floor nothing is computed.
    let d = pcbr_board(&b, "drc", &["--quick", "--json"]).json();
    assert!(d["floor"].is_null(), "{d:#}");

    // A wide enough gap is not a floor: J1's pads are 10 mm apart. And a very
    // thin track does not rescue U1 (the floor is the pad geometry itself).
    let d = pcbr_board(&b, "drc", &["--quick", "--floor-width", "0", "--json"]).json();
    let pads: Vec<&str> =
        d["floor"]["rows"].as_array().unwrap().iter().map(|r| r["pad"].as_str().unwrap()).collect();
    assert_eq!(pads, ["U1.1", "U1.2"], "{d:#}");
}

#[test]
fn route_refusal_names_the_floor_and_only_blockers_on_the_routed_layer() {
    let b = setup();
    let r = pcbr_board(&b, "route", &["--from", "U1.1", "--to", "J1.1", "--no-retry", "--json"]);
    assert!(!r.ok(), "a floored pad cannot route: {}", r.out());
    let d = r.json();
    let reason = d["reason"].as_str().unwrap_or("");
    assert!(reason.contains("PACKAGE FLOOR"), "{reason}");
    assert!(reason.contains("U1.1 [HV]") && reason.contains("U1.2 [GND]"), "{reason}");
    assert!(reason.contains("This attempt ran on F.Cu only"), "{reason}");
    assert_eq!(d["floor"][0]["pad"], "U1.1", "{d:#}");
    assert_eq!(d["attempted"]["from"]["layer"], "F.Cu", "{d:#}");

    // The filled B.Cu GND plane lies under every pad; it must not be named as
    // what blocks an F.Cu route.
    let blockers = d["blockers"].as_array().expect("blockers");
    assert!(!blockers.is_empty(), "{d:#}");
    for bl in blockers {
        assert_ne!(bl["layer"], "B.Cu", "an F.Cu route was blamed on B.Cu copper: {d:#}");
    }
    // Each copper blocker carries the rule it is held to.
    let u12 = blockers.iter().find(|bl| bl["ref"] == "U1.2").expect("U1.2 blocks U1.1");
    assert_eq!(u12["required_mm"].as_f64(), Some(2.5), "{d:#}");
    assert_eq!(u12["rule"], "rule 'HV to GND'", "{d:#}");

    // Escape: U1.1 has no legal track start; J1.1 is wide open.
    let esc = d["escape"].as_array().expect("escape");
    let free = |pad: &str| {
        esc.iter().find(|e| e["pad"] == pad).and_then(|e| e["free"].as_u64()).unwrap_or(u64::MAX)
    };
    assert_eq!(free("U1.1"), 0, "{d:#}");
    assert!(free("J1.1") > 0, "{d:#}");
}

/// `partial`: U4 is a 0.5 mm-pitch part and +3V3 is a 0.4 mm-wide class. At
/// that width no track can leave U4.4 without breaking clearance to its
/// neighbours, but a narrower one can — a WIDTH floor, not a package floor,
/// and the refusal must say which width fits.
#[test]
fn route_tells_a_width_floor_from_a_package_floor() {
    let b = Board::fixture("partial");
    let r = pcbr_board(&b, "route", &["--from", "U4.4", "--to", "U4.6", "--no-retry", "--json"]);
    assert!(!r.ok(), "{}", r.out());
    let d = r.json();
    let reason = d["reason"].as_str().unwrap_or("");
    assert!(reason.contains("WIDTH FLOOR"), "{reason}");
    assert!(!reason.contains("PACKAGE FLOOR"), "{reason}");
    let row = d["floor"].as_array().and_then(|f| f.iter().find(|f| f["pad"] == "U4.4")).expect("U4.4 floor row");
    assert_eq!(row["kind"], "width", "{d:#}");
    let w = row["max_width_mm"].as_f64().expect("max_width_mm");
    assert!(w > 0.0 && w < row["width_mm"].as_f64().unwrap(), "{d:#}");
    assert!(reason.contains(&format!("--width {w:.3}")), "{reason}");
}

/// `boxed_pad`: U1.1 sits inside a closed ring of GND track on F.Cu (and
/// B.Cu). A track can START on the pad, but cannot get out — the refusal must
/// put the failure AT U1.1 and name the ring, not send the agent down the
/// corridor between the pads.
#[test]
fn a_pad_inside_a_ring_is_reported_boxed_in_not_between() {
    let b = Board::fixture("boxed_pad");
    let r = pcbr_board(&b, "route", &["--from", "U1.1", "--to", "U2.1", "--layer", "F.Cu", "--no-retry", "--json"]);
    assert!(!r.ok(), "{}", r.out());
    let d = r.json();
    let reason = d["reason"].as_str().unwrap_or("");
    assert!(!reason.contains("BETWEEN"), "{reason}");
    assert!(reason.contains("The failure is AT U1.1"), "{reason}");
    let e = d["escape"].as_array().unwrap().iter().find(|e| e["pad"] == "U1.1").expect("U1.1 escape");
    assert!(e["free"].as_u64().unwrap() > 0, "{d:#}");
    assert_eq!(e["escapes"], false, "{d:#}");
    assert!(
        e["walls"].as_array().unwrap().iter().any(|w| w["net"] == "GND" && w["what"] == "F.Cu track"),
        "the GND ring must be named as the wall: {d:#}"
    );
    let e2 = d["escape"].as_array().unwrap().iter().find(|e| e["pad"] == "U2.1").expect("U2.1 escape");
    assert_eq!(e2["escapes"], true, "{d:#}");
}

/// `boxed_pad` plus a filled F.Cu GND POUR around U1 (islands kept: it touches
/// no GND pad). The router does not treat pours as obstacles, so the refusal
/// must blame the F.Cu GND ring only, never the pour — naming a pour sent
/// agents to rip planes that were not in the way.
#[test]
fn pours_are_never_named_as_what_blocks_a_route() {
    let b = Board::fixture("boxed_pad");
    let path = b.dir().join("board.kicad_pcb");
    let text = b.text();
    let zone = r#"  (zone (net 2) (net_name "GND") (layer "F.Cu") (uuid 55555555-0000-0000-0000-000000000001) (hatch edge 0.5)
    (connect_pads (clearance 0.3))
    (min_thickness 0.2)
    (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5) (island_removal_mode 1))
    (polygon (pts (xy 6.5 6.5) (xy 13.5 6.5) (xy 13.5 13.5) (xy 6.5 13.5)))
  )
)"#;
    let i = text.rfind(')').expect("closing paren");
    std::fs::write(&path, format!("{}{zone}\n", &text[..i])).expect("rewrite fixture");
    assert!(pcbr_board(&b, "fill", &[]).ok());
    assert!(b.text().contains("filled_polygon"), "setup: the pour must be filled");

    let r = pcbr_board(&b, "route", &["--from", "U1.1", "--to", "U2.1", "--layer", "F.Cu", "--no-retry", "--json"]);
    assert!(!r.ok(), "{}", r.out());
    let d = r.json();
    let reason = d["reason"].as_str().unwrap_or("");
    assert!(reason.contains("The failure is AT U1.1"), "{reason}");
    assert!(!reason.contains("zone"), "a pour must not be named: {reason}");
    assert!(reason.contains("pcbr rip --net GND"), "the ring is rippable: {reason}");
    for bl in d["blockers"].as_array().unwrap() {
        assert_ne!(bl["kind"], "zone", "{d:#}");
    }
    for e in d["escape"].as_array().unwrap() {
        for w in e["walls"].as_array().unwrap().iter().chain(e["blocked_by"].as_array().unwrap()) {
            assert!(!w["what"].as_str().unwrap_or("").ends_with("zone"), "{d:#}");
        }
    }
}
