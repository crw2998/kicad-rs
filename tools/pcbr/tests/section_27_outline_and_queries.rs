//! R4 / J6b — MISSING COMMANDS AND BOARD-LEVEL QUERIES (round-3 findings R3-12,
//! R3-06, R3-48, R3-44, R3-53). A default-run regression target: every test
//! asserts the fixed behaviour and fails on the pre-fix binary.
//!
//! **R3-12.** There was no way to change the board outline after `init`
//! (`pcbr outline` -> "unknown command"); smoke555 shipped a 40x30 mm board
//! around ~26x12 mm of circuit. `outline --size/--rect/--fit` now resizes in
//! place, refuses (naming the items) anything that would strand copper or a
//! footprint, clips/grows zones and refills them.
//!
//! **R3-06.** `locate --at` answered one point per process; agents looped it
//! ~100 times to build occupancy maps. `locate --region` lists the copper in a
//! rectangle; `--grid P` says where a via / a track can legally be centred.
//!
//! **R3-48.** `status`'s `+5V 3/15 unconnected` hid that the net was in several
//! separate pieces. `by_net[N].clusters` / `cluster_pads` + a text summary line.
//!
//! **R3-44.** `--allow-offboard` was a `place-check`-only flag, invisible to
//! `drc`/`status`/`score`. `outline --allow-offboard` records it in the board;
//! everything later sees it and ANNOTATES (never hides) the edge errors.
//!
//! **R3-53.** `netclass --nets` writes `netclass_assignments` (+ empty
//! `netclass_patterns`): checked against KiCad 9's own QA projects — see
//! `netclass_nets_matches_kicad9_project_format`.
//!
//! Fixture `smoke555`: the round-3 smoke555 board as the agent shipped it —
//! fully routed 555 blinker, GND pours on F.Cu/B.Cu drawn to a 40x30 mm outline.
//!
//! Run: `cargo test -p pcbr --test section_27_outline_and_queries`.

mod common;
use common::*;

use serde_json::Value;

/// `(errors, warnings)` of a plain `drc --json`.
fn drc_counts(b: &Board) -> (i64, i64, Value) {
    let v = pcbr_board(b, "drc", &["--json", "--limit", "500"]).json();
    (v["errors"].as_i64().unwrap(), v["warnings"].as_i64().unwrap(), v)
}

/// The four Edge.Cuts segment endpoints' bbox from `outline --json` (show mode).
fn outline_mm(b: &Board) -> Vec<f64> {
    let v = pcbr_board(b, "outline", &["--json"]).json();
    v["outline_mm"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect()
}

// ---------------------------------------------------------------------------
// R3-12 — outline
// ---------------------------------------------------------------------------

/// `outline --fit` on the real (oversized) smoke555 board: the outline shrinks,
/// placement/routing are untouched, the pours follow the new edge, and `drc` is
/// no worse (it is 0/0 before and after).
#[test]
fn outline_fit_shrinks_real_board_and_drc_is_no_worse() {
    let b = Board::fixture("smoke555");
    let (e0, w0, _) = drc_counts(&b);
    let status0 = pcbr_board(&b, "status", &["--json"]).json();

    let r = pcbr_board(&b, "outline", &["--fit", "--margin", "1", "--json"]);
    assert!(r.ok(), "outline --fit must succeed on smoke555:\n{}", r.out());
    let v = r.json();
    let size = v["size_mm"].as_array().unwrap();
    let (w, h) = (size[0].as_f64().unwrap(), size[1].as_f64().unwrap());
    assert!(w < 40.0 && h < 30.0, "fit must be smaller than the 40x30 original: {w}x{h}");
    assert_eq!(v["refilled_zones"], 2, "both GND pours are refilled against the new edge");

    // The board file really carries the new outline.
    let o = outline_mm(&b);
    assert!((o[2] - o[0] - w).abs() < 1e-6 && (o[3] - o[1] - h).abs() < 1e-6, "{o:?} vs {w}x{h}");
    // Zone outlines no longer extend to the old 40x30 edge.
    let text = b.text();
    assert!(!text.contains("(xy 40 30)"), "zone outlines must be fitted to the new edge");

    // Routing is untouched and DRC is no worse.
    let status1 = pcbr_board(&b, "status", &["--json"]).json();
    assert_eq!(status0["routed"], status1["routed"]);
    assert_eq!(status0["track_len_mm"], status1["track_len_mm"]);
    assert_eq!(status0["vias"], status1["vias"]);
    let (e1, w1, _) = drc_counts(&b);
    assert!(e1 <= e0 && w1 <= w0, "drc got worse after --fit: {e0}/{w0} -> {e1}/{w1}");
    // And place-check agrees nothing is off the board.
    let pc = pcbr_board(&b, "place-check", &["--json"]).json();
    assert_eq!(pc["offboard"].as_array().unwrap().len(), 0, "{pc}");
}

/// An outline that would strand copper is REFUSED, every offending item named,
/// and the board file is byte-for-byte untouched.
#[test]
fn outline_refuses_to_strand_copper_and_names_items() {
    let b = Board::fixture("smoke555");
    let before = b.text();
    let r = pcbr_board(&b, "outline", &["--rect", "1,9,29,23", "--json"]);
    assert_eq!(r.status, 1, "must refuse:\n{}", r.out());
    let v = r.json();
    assert_eq!(v["ok"], false);
    let blocking = v["blocking"].as_array().unwrap();
    // The seven GND stitching vias sit outside that rectangle.
    let vias: Vec<&str> = blocking
        .iter()
        .filter_map(|x| x["what"].as_str())
        .filter(|w| w.starts_with("via GND"))
        .collect();
    assert_eq!(vias.len(), 7, "every stranded via must be named: {blocking:?}");
    assert!(vias.iter().any(|w| w.contains("(34.000,15.000)")), "{vias:?}");
    assert_eq!(b.text(), before, "a refused outline must write nothing");

    // Copper INSIDE the new outline but in the copper-to-edge band is refused
    // too: J1's pads reach x=3.15, so an edge at x=3.0 leaves 0.15 < 0.5 mm.
    let r = pcbr_board(&b, "outline", &["--rect", "3,3.6,35.4,26.9"]);
    assert_eq!(r.status, 1, "{}", r.out());
    assert!(r.contains("pad J1.1") && r.contains("copper_edge_clearance"), "{}", r.out());
    assert_eq!(b.text(), before);
}

/// Growing the board keeps a board-wide pour board-wide (the pour follows the
/// new edge), and `--size` keeps the top-left corner unless `--origin` is given.
#[test]
fn outline_grow_extends_board_wide_pours() {
    let b = Board::fixture("smoke555");
    let r = pcbr_board(&b, "outline", &["--size", "50x40", "--json"]);
    assert!(r.ok(), "{}", r.out());
    assert_eq!(outline_mm(&b), vec![0.0, 0.0, 50.0, 40.0]);
    let v = r.json();
    for z in v["zones"].as_array().unwrap() {
        assert_eq!(z["action"], "fitted_to_new_edge", "{z}");
        assert_eq!(z["outline_bbox_mm"], serde_json::json!([0.0, 0.0, 50.0, 40.0]), "{z}");
    }
    let (e, _, d) = drc_counts(&b);
    assert_eq!(e, 0, "{d}");
}

// ---------------------------------------------------------------------------
// R3-06 — locate --region / --grid
// ---------------------------------------------------------------------------

/// `locate --region` lists every copper item in the rectangle with net, layer,
/// kind and geometry, in one call.
#[test]
fn locate_region_lists_copper_items() {
    let b = Board::fixture("smoke555");
    // Around U1's left pad column (x≈17.5, y 13.1..16.9).
    let v = pcbr_board(&b, "locate", &["--region", "16.5,12.5,18.5,17.5", "--json"]).json();
    let items = v["items"].as_array().unwrap();
    let pads: Vec<&str> = items
        .iter()
        .filter(|i| i["kind"] == "pad")
        .filter_map(|i| i["ref"].as_str())
        .collect();
    for p in ["U1.1", "U1.2", "U1.3", "U1.4"] {
        assert!(pads.contains(&p), "{p} missing from {pads:?}");
    }
    let u13 = items.iter().find(|i| i["ref"] == "U1.3").unwrap();
    assert_eq!(u13["net"], "OUT");
    assert_eq!(u13["size_mm"], serde_json::json!([1.95, 0.6]));
    assert!(items.iter().any(|i| i["kind"] == "segment" && i["net"] == "TIMING" && i["layer"] == "F.Cu"));
    assert!(items.iter().any(|i| i["kind"] == "zone_fill" && i["net"] == "GND"));
    assert_eq!(v["total"].as_u64().unwrap() as usize, items.len());

    // Bounded: --limit caps the rows but not the totals.
    let v = pcbr_board(&b, "locate", &["--region", "0,0,40,30", "--limit", "5", "--json"]).json();
    assert_eq!(v["items"].as_array().unwrap().len(), 5);
    assert_eq!(v["truncated"], true);
    assert!(v["total"].as_u64().unwrap() > 50);
}

/// `--grid` answers "where can a via go?" and its answer is the one the real
/// `via` command and `drc` agree with: a free cell takes a via cleanly, an
/// other-net cell is refused by `via`'s conflict guard.
#[test]
fn locate_grid_free_cells_agree_with_via_and_drc() {
    let b = Board::fixture("smoke555");
    let v = pcbr_board(
        &b,
        "locate",
        &["--region", "16,12,24,18", "--grid", "0.25", "--net", "GND", "--json"],
    )
    .json();
    let grid: Vec<String> =
        v["grid"].as_array().unwrap().iter().map(|r| r.as_str().unwrap().to_string()).collect();
    assert_eq!(v["cols"], 32);
    assert_eq!(v["rows"], 24);
    assert_eq!(grid.len(), 24);
    // Cell whose centre is on U1.3 (OUT, 17.525,15.635) → col 6 (x=17.625), row 14 (y=15.625).
    let cell = |c: usize, r: usize| grid[r].as_bytes()[c] as char;
    assert_eq!(cell(6, 14), '#', "a via on U1.3 (net OUT) must be blocked:\n{}", grid.join("\n"));
    // U1.1 is GND: a GND via there touches own copper, it is not an obstacle.
    // (17.525,13.095) → col 6, row 4 (y=13.125).
    assert_eq!(cell(6, 4), 'o', "{}", grid.join("\n"));

    // A reported free point takes a real via with no new DRC error.
    let free = v["free_points_nearest_centre"].as_array().unwrap();
    assert!(!free.is_empty(), "the region around U1 has free cells:\n{}", grid.join("\n"));
    let (x, y) = (free[0][0].as_f64().unwrap(), free[0][1].as_f64().unwrap());
    let (e0, _, _) = drc_counts(&b);
    let r = pcbr_board(&b, "via", &["--at", &format!("{x},{y}"), "--net", "GND"]);
    assert!(r.ok(), "via at a grid-free point ({x},{y}) must be accepted:\n{}", r.out());
    let (e1, _, d) = drc_counts(&b);
    assert_eq!(e1, e0, "a via at a grid-free point must add no DRC error: {d}");

    // A '#' cell is one `via`'s conflict guard refuses.
    let r = pcbr_board(&b, "via", &["--at", "17.625,15.625", "--net", "GND"]);
    assert!(!r.ok(), "via on a '#' cell must be refused:\n{}", r.out());
}

/// A big region cannot flood the caller: an oversize grid is refused with the
/// pitch that fits.
#[test]
fn locate_grid_is_bounded() {
    let b = Board::fixture("smoke555");
    let r = pcbr_board(&b, "locate", &["--region", "0,0,40,30", "--grid", "0.1"]);
    assert!(!r.ok());
    assert!(r.contains("--grid 0.5"), "must name a pitch that fits:\n{}", r.out());
}

// ---------------------------------------------------------------------------
// R3-48 — clusters per net
// ---------------------------------------------------------------------------

/// Rip the B.Cu hop of VCC so the net falls apart: `status` must say how many
/// electrically separate pieces it is in and which pads are in each, while the
/// meaning of `unconnected` is unchanged.
#[test]
fn status_reports_electrically_separate_clusters() {
    let b = Board::fixture("smoke555");
    let r = pcbr_board(&b, "rip", &["--connection", "U1.4-U1.8"]);
    assert!(r.ok(), "{}", r.out());
    let v = pcbr_board(&b, "status", &["--json"]).json();
    let vcc = &v["by_net"]["VCC"];
    let pieces = vcc["clusters"].as_u64().expect("by_net.VCC.clusters");
    let cp = vcc["cluster_pads"].as_array().expect("by_net.VCC.cluster_pads");
    assert!(pieces >= 2, "{vcc}");
    assert_eq!(cp.len() as u64, pieces);
    // Unchanged meaning: unconnected = pieces - 1 (one MST edge per join).
    assert_eq!(vcc["unconnected"].as_u64().unwrap(), pieces - 1, "{vcc}");
    // Every VCC pad appears in exactly one piece; J1.1 and U1.8 are apart.
    let all: Vec<&str> = cp.iter().flat_map(|c| c.as_array().unwrap()).filter_map(|p| p.as_str()).collect();
    assert_eq!(all.len() as u64, vcc["pads"].as_u64().unwrap(), "{vcc}");
    let piece_of = |pad: &str| cp.iter().position(|c| c.as_array().unwrap().iter().any(|p| p == pad));
    assert_ne!(piece_of("J1.1"), piece_of("U1.8"), "{vcc}");
    // A connected net is one piece.
    assert_eq!(v["by_net"]["TIMING"]["clusters"], 1);
    assert!(v["split_nets"].as_array().unwrap().iter().any(|s| s["net"] == "VCC"));

    // Text: one summary line naming the split net.
    let t = pcbr_board(&b, "status", &[]);
    assert!(t.contains(&format!("split nets: VCC {pieces} pieces")), "{}", t.out());
}

// ---------------------------------------------------------------------------
// R3-44 — a persistent, visible --allow-offboard decision
// ---------------------------------------------------------------------------

/// Declare J1 a deliberate edge part, pull the edge in so J1 overhangs: the
/// decision is stored in the board, `place-check` accepts J1 with no flag,
/// `drc` still COUNTS J1's edge errors but annotates them, and `status`/`score`
/// show the decision and the errors on it.
#[test]
fn allow_offboard_is_persistent_and_annotates_without_hiding() {
    let b = Board::fixture("smoke555");
    let r = pcbr_board(&b, "outline", &["--allow-offboard", "J1", "--reason", "edge connector"]);
    assert!(r.ok(), "{}", r.out());
    assert!(b.text().contains("pcbr_allow_offboard"), "decision must be stored in the board");
    // J1 is exempt from the resize check, everything else still fits.
    let r = pcbr_board(&b, "outline", &["--rect", "3,3.6,35.4,26.9"]);
    assert!(r.ok(), "{}", r.out());

    // place-check (no flag): J1 accepted, not offboard.
    let pc = pcbr_board(&b, "place-check", &["--json"]).json();
    assert!(pc["offboard"].as_array().unwrap().is_empty(), "{pc}");
    assert!(
        pc["offboard_allowed"].as_array().unwrap().iter().any(|x| x["ref"] == "J1"),
        "{pc}"
    );

    // drc: the edge errors on J1 are counted AND annotated.
    let (e, _, d) = drc_counts(&b);
    assert!(e > 0, "J1's pads are 0.15 mm from the edge — real errors: {d}");
    assert!(d["declared_offboard_errors"].as_i64().unwrap() > 0, "{d}");
    let annotated = d["violations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["declared_offboard"]["ref"] == "J1")
        .count();
    assert!(annotated > 0, "{d}");
    let t = pcbr_board(&b, "drc", &[]);
    assert!(t.contains("[declared offboard: J1]"), "{}", t.out());

    // status / score: the decision and the errors on it are visible.
    let s = pcbr_board(&b, "status", &["--json"]).json();
    assert_eq!(s["drc_errors"].as_i64().unwrap(), e, "status must still count them");
    let row = &s["offboard_decisions"][0];
    assert_eq!(row["ref"], "J1");
    assert_eq!(row["reason"], "edge connector");
    assert!(row["drc_errors"].as_i64().unwrap() > 0, "{s}");
    let sc = pcbr_board(&b, "score", &["--json"]).json();
    assert_eq!(sc["drc_errors"].as_i64().unwrap(), e, "score must still count them");
    assert_eq!(sc["offboard_decisions"][0]["ref"], "J1");
    assert!(pcbr_board(&b, "score", &[]).contains("declared offboard"));

    // Clearing the decision changes no count — it only removes the annotation.
    assert!(pcbr_board(&b, "outline", &["--clear-offboard", "all"]).ok());
    let (e2, _, d2) = drc_counts(&b);
    assert_eq!(e2, e, "the declaration must never hide or add errors");
    assert!(d2.get("declared_offboard_errors").is_none());
    assert!(!b.text().contains("pcbr_allow_offboard"));
}

// ---------------------------------------------------------------------------
// R3-53 — netclass --nets vs KiCad 9's project format
// ---------------------------------------------------------------------------

/// KiCad 9 `.kicad_pro` files (e.g. `qa/data/pcbnew/multinetclasses_drc.kicad_pro`,
/// `creepage/creepage.kicad_pro`, `issue24772/fw16_MCIO8i.kicad_pro` with 316
/// entries) express an explicit net → class membership exactly as
/// `net_settings.netclass_assignments: { "NET": ["CLASS", …] }` next to
/// `"netclass_patterns": []`, with `net_settings.meta.version` 4/5. This pins
/// pcbr's output to that shape (the net_settings serializer is KiCad's port).
#[test]
fn netclass_nets_matches_kicad9_project_format() {
    let b = Board::fixture("smoke555");
    let r = pcbr_board(&b, "netclass", &["--class", "Sig", "--width", "0.2", "--nets", "OUT,CTRL"]);
    assert!(r.ok(), "{}", r.out());
    let pro: Value =
        serde_json::from_str(&std::fs::read_to_string(b.dir().join("board.kicad_pro")).unwrap()).unwrap();
    let ns = &pro["net_settings"];
    assert_eq!(ns["netclass_assignments"]["OUT"], serde_json::json!(["Sig"]));
    assert_eq!(ns["netclass_assignments"]["CTRL"], serde_json::json!(["Sig"]));
    assert!(ns["netclass_patterns"].is_array());
    assert!(ns["meta"]["version"].as_i64().unwrap() >= 4);
    assert!(ns["classes"].as_array().unwrap().iter().any(|c| c["name"] == "Sig"));
}

// ---------------------------------------------------------------------------
// H2.1 follow-up — `locate --at` must agree with `dump` about a via
// ---------------------------------------------------------------------------

/// `locate --at` took a via's hit RADIUS from `track.width` (the routing width,
/// which the file parser never sets for a via — the copper diameter lives in the
/// padstack) and reported a hardcoded `F.Cu<->B.Cu` layer string. So a point on
/// a real via's annulus answered "no trace/via at point", and a blind/buried via
/// was reported as through-hole. Both commands now go through the one shared
/// `query::ViaGeometry`, so they report the same diameter, drill and layer pair.
#[test]
fn locate_at_reports_the_same_via_geometry_as_dump() {
    let b = Board::fixture("smoke555");

    // The GND stitching via at (12,22): 0.8 mm copper, 0.4 mm drill, through.
    let d = pcbr_board(&b, "dump", &["--net", "GND", "--json"]).json();
    let dumped = d["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["kind"] == "via" && i["at"][0] == 12.0 && i["at"][1] == 22.0)
        .expect("smoke555 has a GND via at (12,22)")
        .clone();
    assert_eq!(dumped["diameter_mm"], 0.8, "fixture sanity: {dumped}");

    let at_via = |x: f64, y: f64| -> Value {
        let v = pcbr_board(&b, "locate", &["--at", &format!("{x},{y}"), "--json"]).json();
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["kind"] == "via")
            .unwrap_or_else(|| panic!("no via reported at ({x},{y}): {v}"))
            .clone()
    };
    // At the centre, and 0.3 mm off it — still inside the 0.8 mm copper, which
    // the old `track.width` radius missed entirely ("no trace/via at point").
    for (x, y) in [(12.0, 22.0), (12.3, 22.0)] {
        let got = at_via(x, y);
        assert_eq!(got["diameter_mm"], dumped["diameter_mm"], "at ({x},{y}): {got}");
        assert_eq!(got["drill_mm"], dumped["drill_mm"], "at ({x},{y}): {got}");
        assert_eq!(got["layers"], dumped["layers"], "at ({x},{y}): {got}");
        assert_eq!(got["layer"], "F.Cu<->B.Cu", "at ({x},{y}): {got}");
    }

    // A BLIND via (F.Cu -> In1.Cu) on a 4-layer board: no fixture ships one,
    // so write one into the board, carrying an existing via's net token
    // verbatim (the file spells it `(net 3)` or `(net "GND")` by version).
    assert!(pcbr_board(&b, "relayer", &["--layers", "4"]).ok());
    let text = b.text();
    let i = text.find("\t(via\n").expect("a via entry");
    let j = text[i..].find("\n\t)\n").expect("via entry end") + i + 4;
    let net_line = text[i..j]
        .lines()
        .find(|l| l.trim_start().starts_with("(net "))
        .expect("a via carries a net")
        .trim()
        .to_string();
    let blind = format!(
        "\t(via blind\n\t\t(at 30 5)\n\t\t(size 0.6)\n\t\t(drill 0.3)\n\t\t         (layers \"F.Cu\" \"In1.Cu\")\n\t\t{net_line}\n\t\t         (uuid \"11111111-2222-3333-4444-555555555555\")\n\t)"
    );
    let end = text.rfind("\n)").expect("board close");
    std::fs::write(&b.path, format!("{}\n{blind}{}", &text[..end], &text[end..])).unwrap();

    let net = net_line.trim_start_matches("(net ").trim_end_matches(')').trim_matches('"').to_string();
    let d = pcbr_board(&b, "dump", &["--net", &net, "--json"]).json();
    let dumped = d["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["at"][0] == 30.0 && i["at"][1] == 5.0)
        .unwrap_or_else(|| panic!("the blind via must parse: {d}"))
        .clone();
    assert_eq!(dumped["layers"], serde_json::json!(["F.Cu", "In1.Cu"]), "{dumped}");
    let got = at_via(30.0, 5.0);
    assert_eq!(got["layers"], dumped["layers"], "locate --at must not assume F.Cu/B.Cu: {got}");
    assert_eq!(got["layer"], "F.Cu<->In1.Cu", "{got}");
    assert_eq!(got["diameter_mm"], dumped["diameter_mm"], "{got}");
    assert_eq!(got["drill_mm"], dumped["drill_mm"], "{got}");
}
