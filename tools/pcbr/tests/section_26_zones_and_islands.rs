//! Regression tests — J6a "zones, islands and pour ergonomics" (round-3 field
//! findings R3-40, R3-41, R3-47, R3-09 (islands), R3-18, R3-31, R3-38, R3-42,
//! R3-21). Like sections 13/14 these assert FIXED behaviour and run by default;
//! each fails on the pre-fix `pcbr`.
//!
//! Fixtures: `blinky.net` + `footprints/` (a fresh `init`ed 50x40 board),
//! `partial` (trail-cam base with a fragmented GND pour: 6 stranded pads, two
//! of them — U4.15/U4.25 — in the same island), `pdtrigger` (USB-C board whose
//! J1.A12/J1.B1 GND pads share one location next to VBUS pads).

mod common;
use common::*;

use serde_json::Value;

/// A temp dir holding `blinky.net`, `init`ed to a 50x40 board.
fn blinky() -> Board {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::copy(fixtures_dir().join("blinky.net"), tmp.path().join("blinky.net")).unwrap();
    let b = Board { path: tmp.path().join(BOARD), dir: tmp };
    let fpd = fixtures_dir().join("footprints").to_string_lossy().into_owned();
    let r = pcbr(
        &b,
        &["init", "--net", "blinky.net", "--fp-dir", &fpd, "--outline", "50x40", "--out", BOARD],
    );
    assert!(r.ok(), "init: {}", r.out());
    b
}

/// The `islands --json` entry for one net.
fn islands_net(b: &Board, net: &str) -> Value {
    let v = pcbr_board(b, "islands", &["--net", net, "--json"]).json();
    v["nets"][0].clone()
}

fn filled_area(b: &Board, net: &str) -> f64 {
    islands_net(b, net)["regions"]
        .as_array()
        .map(|rs| rs.iter().map(|r| r["area_mm2"].as_f64().unwrap()).sum())
        .unwrap_or(0.0)
}

// ===========================================================================
// R3-40 — polygon pours
// ===========================================================================

/// `zone --points` writes a polygon outline with exactly those vertices; the
/// pour fills (an L-shaped GND region) and reports `outline: polygon`.
#[test]
fn zone_points_writes_a_polygon_pour_that_fills() {
    let b = blinky();
    let r = pcbr_board(
        &b,
        "zone",
        &["--net", "GND", "--layer", "F.Cu", "--points", "0,0;50,0;50,40;30,40;30,20;0,20", "--json"],
    );
    assert!(r.ok(), "polygon zone refused: {}", r.out());
    let j = r.json();
    assert_eq!(j["outline"], "polygon");
    assert_eq!(j["points_mm"].as_array().map(|a| a.len()), Some(6));
    assert!((j["outline_area_mm2"].as_f64().unwrap() - 1400.0).abs() < 1e-6, "{j}");
    let text = b.text();
    for xy in ["(xy 30 40)", "(xy 30 20)", "(xy 0 20)"] {
        assert!(text.contains(xy), "board must carry polygon vertex {xy}");
    }
    assert!(pcbr_board(&b, "fill", &[]).ok());
    let a = filled_area(&b, "GND");
    assert!(a > 1000.0 && a < 1400.0, "L-shaped fill area {a} mm² (outline 1400 minus knockouts)");
}

/// Self-intersecting and degenerate polygons are refused with a message naming
/// the problem, and the board is not written.
#[test]
fn zone_points_rejects_bad_polygons_without_writing() {
    let b = blinky();
    let before = b.text();
    for (pts, needle) in [
        ("0,0;10,10;10,0;0,10", "self-intersecting"),     // bow-tie
        ("0,0;10,0;10,10;5,0;0,10", "self-intersecting"), // vertex on another edge
        ("0,0;10,0;20,0", "degenerate"),                  // collinear
        ("0,0;10,0", "at least 3"),
        ("0,0;10,0;10,10;0,10;0,5;0,15", "degenerate"), // folded-back spike
        ("0,0;10;10,10", "not `x,y`"),
    ] {
        let r = pcbr_board(&b, "zone", &["--net", "GND", "--layer", "F.Cu", "--points", pts]);
        assert!(!r.ok(), "{pts} must be refused; got {}", r.out());
        assert!(r.contains(needle), "{pts}: expected '{needle}' in {}", r.out());
    }
    assert_eq!(b.text(), before, "a refused polygon must not write the board");
}

// ===========================================================================
// R3-41 — different-net priority ties
// ===========================================================================

/// OBSERVED before the fix: a VCC island drawn inside a GND full-board pour at
/// the same (default) priority got NO copper or all of it depending on the two
/// random UUIDs. Now the smaller new pour is raised above the tie and owns its
/// outline deterministically.
#[test]
fn smaller_different_net_pour_is_raised_above_an_equal_priority_plane() {
    let b = blinky();
    assert!(pcbr_board(&b, "zone", &["--net", "GND", "--layer", "F.Cu", "--full-board"]).ok());
    let r = pcbr_board(&b, "zone", &["--net", "VCC", "--layer", "F.Cu", "--area", "30,0,50,20", "--json"]);
    assert!(r.ok(), "{}", r.out());
    let j = r.json();
    assert_eq!(j["priority"], 1, "VCC island must be raised above the GND plane: {j}");
    assert_eq!(j["priority_auto"], true);
    assert!(j["priority_reason"].as_str().unwrap_or("").contains("GND"), "{j}");
    assert!(pcbr_board(&b, "fill", &[]).ok());
    let vcc = filled_area(&b, "VCC");
    assert!(vcc > 300.0, "VCC island must own its copper after fill (got {vcc} mm²)");
}

/// A tie the tool does not resolve (an explicit equal --priority) is warned
/// about, naming today's UUID winner and the --set-priority fix.
#[test]
fn explicit_equal_priority_different_net_overlap_warns() {
    let b = blinky();
    assert!(pcbr_board(&b, "zone", &["--net", "GND", "--layer", "F.Cu", "--full-board"]).ok());
    let r = pcbr_board(
        &b,
        "zone",
        &["--net", "VCC", "--layer", "F.Cu", "--area", "30,0,50,20", "--priority", "0", "--json"],
    );
    assert!(r.ok(), "{}", r.out());
    assert!(r.stderr.contains("SAME") && r.stderr.contains("UUID"), "tie must warn: {}", r.stderr);
    assert!(r.stderr.contains("--set-priority"), "warning must give the fix: {}", r.stderr);
    let ties = r.json()["priority_ties"].as_array().cloned().unwrap_or_default();
    assert_eq!(ties.len(), 1, "one tie listed");
    assert_eq!(ties[0]["net"], "GND");
    // The JSON index is the `zones` handle.
    let zi = ties[0]["index"].as_u64().unwrap();
    let zs = pcbr_board(&b, "zones", &["--json"]).json();
    let row = zs["zones"].as_array().or_else(|| zs.as_array()).unwrap()[zi as usize].clone();
    assert!(row.to_string().contains("GND"), "priority_ties index must be the `zones` index: {row}");
    // No same-layer different-net overlap -> no warning.
    let r2 = pcbr_board(&b, "zone", &["--net", "VCC", "--layer", "B.Cu", "--area", "0,0,10,10"]);
    assert!(!r2.stderr.contains("UUID"), "no tie, no warning: {}", r2.stderr);
}

// ===========================================================================
// R3-47 + R3-09 — islands stitch groups, numeric coordinates
// ===========================================================================

#[test]
fn islands_groups_stranded_pads_per_island_and_keeps_per_pad_list() {
    let b = Board::fixture("partial");
    let n = islands_net(&b, "GND");
    let stranded = n["stranded_pads"].as_array().unwrap();
    assert_eq!(stranded.len(), 6, "per-pad list unchanged");
    let groups = n["stitch_groups"].as_array().expect("stitch_groups present");
    assert_eq!(groups.len(), 5, "U4.15 + U4.25 share an island: 6 pads, 5 stitches");
    assert_eq!(n["summary"]["stitch_groups"], 5);
    let u4 = groups
        .iter()
        .find(|g| g["pads"].as_array().unwrap().iter().any(|p| p == "U4.15"))
        .unwrap();
    assert_eq!(u4["pad_count"], 2);
    assert!(u4["pads"].as_array().unwrap().iter().any(|p| p == "U4.25"));
    assert!(u4["at"][0].is_f64() && u4["at"][1].is_f64());
    // Every stranded pad names its group.
    for s in stranded {
        assert!(s["group"].is_u64(), "stranded pad without group: {s}");
    }
    let t = pcbr_board(&b, "islands", &["--net", "GND"]);
    assert!(t.contains("5 stitch group(s)"), "{}", t.out());
    assert!(t.contains("stitching ANY ONE"), "{}", t.out());
}

#[test]
fn islands_json_coordinates_are_numeric_arrays_too() {
    let b = Board::fixture("partial");
    let n = islands_net(&b, "GND");
    for r in n["regions"].as_array().unwrap() {
        let c = r["centroid_mm"].as_array().expect("centroid_mm array");
        assert_eq!(c.len(), 2);
        assert!(c.iter().all(Value::is_f64), "{r}");
        let bb = r["bbox_mm"].as_array().expect("bbox_mm array");
        assert_eq!(bb.len(), 4);
        for v in bb {
            let f = v.as_f64().unwrap();
            assert!(((f * 1000.0).round() / 1000.0 - f).abs() < 1e-9, "bbox rounded to µm: {f}");
        }
        assert!(r["centroid"]["x"].is_f64() && r["bbox"]["x0"].is_f64(), "legacy objects kept");
    }
}

// ===========================================================================
// R3-18 / R3-31 / R3-38 — set-zone-connect
// ===========================================================================

#[test]
fn set_zone_connect_accepts_comma_list_and_counts_changes() {
    let b = Board::fixture("routed");
    let r = pcbr_board(&b, "set-zone-connect", &["--ref", "U4.2,C10.2", "--mode", "solid", "--json"]);
    assert!(r.ok(), "comma list refused: {}", r.out());
    let j = r.json();
    assert_eq!(j["count"], 2);
    assert_eq!(j["changed"], 2, "changed must be a real count: {j}");
    assert_eq!(b.text().matches("(zone_connect 2)").count(), 2);
    // Re-applying changes nothing, and says so.
    let j2 = pcbr_board(&b, "set-zone-connect", &["--ref", "U4.2,C10.2", "--mode", "solid", "--json"]).json();
    assert_eq!(j2["changed"], 0);
    assert_eq!(j2["unchanged"], 2);
}

#[test]
fn set_zone_connect_no_match_names_the_failing_term() {
    let b = Board::fixture("routed");
    let before = b.text();
    let r = pcbr_board(&b, "set-zone-connect", &["--ref", "U4.2,ZZ9.1", "--mode", "solid"]);
    assert!(!r.ok());
    assert!(r.contains("ZZ9.1") && r.contains("no footprint reference matches 'ZZ9'"), "{}", r.out());
    assert!(r.contains("comma list"), "{}", r.out());
    assert_eq!(b.text(), before, "partial batch must not be written");
    let r = pcbr_board(&b, "set-zone-connect", &["--ref", "U4.999", "--mode", "solid"]);
    assert!(r.contains("has no pad '999'"), "{}", r.out());
}

#[test]
fn set_zone_connect_dry_run_reports_reverts_without_writing() {
    let b = Board::fixture("routed");
    assert!(pcbr_board(&b, "set-zone-connect", &["--ref", "U4.2", "--mode", "solid"]).ok());
    let before = b.text();
    let r = pcbr_board(&b, "set-zone-connect", &["--ref", "*", "--mode", "inherited", "--dry-run", "--json"]);
    assert!(r.ok(), "{}", r.out());
    assert_eq!(b.text(), before, "--dry-run must not write");
    let j = r.json();
    assert_eq!(j["dry_run"], true);
    assert_eq!(j["changed"], 1);
    let changed: Vec<&Value> =
        j["pads"].as_array().unwrap().iter().filter(|p| p["changed"] == true).collect();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0]["ref"], "U4.2");
    assert_eq!(changed[0]["old"], "solid");
    // Text form of the real run lists exactly the changed pad and flags the override.
    let t = pcbr_board(&b, "set-zone-connect", &["--ref", "*", "--mode", "inherited"]);
    assert!(t.contains("U4.2: solid -> inherited"), "{}", t.out());
    assert!(t.contains("deliberate"), "{}", t.out());
    assert!(!b.text().contains("(zone_connect"), "real run writes");
}

// ===========================================================================
// R3-42 — starved_thermal explanation
// ===========================================================================

#[test]
fn fill_explains_starved_thermal_with_neighbours_and_colocated_pads() {
    let b = Board::fixture("pdtrigger");
    // Undo the fixture's deliberate `solid` overrides so the thermals starve.
    assert!(pcbr_board(&b, "set-zone-connect", &["--ref", "J1", "--mode", "inherited"]).ok());
    let j = pcbr_board(&b, "fill", &["--json"]).json();
    let st = j["starved_thermal"].as_array().expect("fill --json starved_thermal");
    let a12 = st.iter().find(|d| d["pad"] == "J1.A12").expect("J1.A12 starved");
    assert_eq!(a12["net"], "GND");
    assert!(a12["colocated_pads"].as_array().unwrap().iter().any(|p| p == "J1.B1"), "{a12}");
    let near = a12["nearby"].as_array().unwrap();
    assert!(
        near.iter().any(|n| n["net"] == "VBUS" && n["side"] == "above (-y)" && n["gap_mm"].as_f64().unwrap() < 0.3),
        "VBUS neighbour 0.2 mm above must be named: {a12}"
    );
    assert!(a12["fix"].as_str().unwrap().contains("--ref J1.A12,J1.B1 --mode solid"), "{a12}");
    // The fix it prints works.
    assert!(pcbr_board(&b, "set-zone-connect", &["--ref", "J1.A12,J1.B1", "--mode", "solid"]).ok());
    let j = pcbr_board(&b, "fill", &["--json"]).json();
    let left: Vec<&Value> = j["starved_thermal"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["pad"] == "J1.A12" || d["pad"] == "J1.B1")
        .collect();
    assert!(left.is_empty(), "fix must clear both co-located pads: {left:?}");
}

// ===========================================================================
// R3-21 — documentation: a filled pour satisfies the ratsnest
// ===========================================================================

#[test]
fn help_states_filled_pours_satisfy_the_ratsnest() {
    let b = Board::fixture("routed");
    // [R3-20] each claim is asserted against the command whose help must carry
    // it, now that `<cmd> --help` prints only that command's section.
    let fill = pcbr(&b, &["fill", "--help"]).out();
    assert!(fill.contains("A FILLED POUR SATISFIES ITS NET'S RATSNEST"), "fill help:\n{fill}");
    let status = pcbr(&b, &["status", "--help"]).out();
    assert!(status.contains("FILLED POURS COUNT AS CONNECTIONS"), "status help:\n{status}");
    assert!(status.contains("claim about the board AS CURRENTLY FILLED"), "status help:\n{status}");
}

/// The documented behaviour, verified: GND pads count as routed only once the
/// pour is FILLED; `zone` alone changes nothing and `unfill` reverts it.
#[test]
fn status_connectivity_follows_the_fill() {
    let b = blinky();
    assert_eq!(net_unconnected(&b, "GND"), 5);
    assert!(pcbr_board(&b, "zone", &["--net", "GND", "--layer", "F.Cu", "--full-board"]).ok());
    assert_eq!(net_unconnected(&b, "GND"), 5, "an unfilled zone connects nothing");
    assert!(pcbr_board(&b, "fill", &[]).ok());
    assert_eq!(net_unconnected(&b, "GND"), 0, "filled pour satisfies the GND ratsnest");
    assert!(pcbr_board(&b, "unfill", &[]).ok());
    assert_eq!(net_unconnected(&b, "GND"), 5);
}
