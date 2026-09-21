//! Regression tests — G2 "zones and placement geometry" (notes.md E5, E7, E8, B2, C2).
//!
//! Like `section_13_zone_connect.rs` these assert FIXED behaviour, so they run
//! by default (not `#[ignore]`d). Each one fails on the pre-fix `pcbr`.
//!
//! Fixtures used (all under `tests/fixtures/`):
//! - `footprints/` — a tiny `--fp-dir` (7 stock KiCad footprints, incl. the
//!   ESP32-C3-WROOM-02 module whose antenna KEEPOUT is a footprint-owned zone),
//!   so `init` does not depend on a system KiCad library.
//! - `blinky.net` (9 parts), `two_0603.net` (2 resistors), `keepout_probe.net`
//!   (ESP32-C3 module + two resistors whose net X must cross the antenna).
//! - `keepout_probe.kicad_pcb` — that netlist `init`ed + placed by the FIXED
//!   pcbr (U1 at 40,35: antenna keepout correctly at (26,16.9)-(54,27.9)).
//! - `keepout_stranded.kicad_pcb` — the same flow run by the PRE-FIX pcbr: the
//!   keepout is stranded at its library-local (-14,-18.1)-(14,-7.1).

mod common;
use common::*;

use std::path::Path;

/// A temp dir (cwd for every run) holding optional copies of fixture files.
fn scratch(files: &[&str]) -> Board {
    let tmp = tempfile::tempdir().expect("tempdir");
    for f in files {
        std::fs::copy(fixtures_dir().join(f), tmp.path().join(f))
            .unwrap_or_else(|e| panic!("copy fixture {f}: {e}"));
    }
    let path = tmp.path().join(BOARD);
    Board { dir: tmp, path }
}

/// `scratch` + a fixture board copied in as `board.kicad_pcb`.
fn scratch_board(board_fixture: &str, files: &[&str]) -> Board {
    let b = scratch(files);
    std::fs::copy(fixtures_dir().join(board_fixture), &b.path)
        .unwrap_or_else(|e| panic!("copy fixture {board_fixture}: {e}"));
    b
}

fn fp_dir() -> String {
    fixtures_dir().join("footprints").to_string_lossy().into_owned()
}

/// `init --net NET --fp-dir fixtures/footprints --outline WxH --out board.kicad_pcb [extra]`.
fn init(b: &Board, net: &str, outline: &str, extra: &[&str]) -> Run {
    let fpd = fp_dir();
    let mut args = vec![
        "init", "--net", net, "--fp-dir", fpd.as_str(), "--outline", outline, "--out", BOARD,
    ];
    args.extend_from_slice(extra);
    pcbr(b, &args)
}

/// Every `(xy X Y)` of every FOOTPRINT-owned zone (`\t\t(zone` blocks) in the
/// board text, one Vec per zone.
fn footprint_zone_points(text: &str) -> Vec<Vec<(f64, f64)>> {
    let mut zones = Vec::new();
    let mut cur: Option<Vec<(f64, f64)>> = None;
    for line in text.lines() {
        if line == "\t\t(zone" {
            cur = Some(Vec::new());
            continue;
        }
        if let Some(pts) = cur.as_mut() {
            if line == "\t\t)" {
                zones.push(cur.take().unwrap());
                continue;
            }
            let mut rest = line;
            while let Some(i) = rest.find("(xy ") {
                let tail = &rest[i + 4..];
                let end = tail.find(')').expect("xy close");
                let mut it = tail[..end].split_whitespace().map(|v| v.parse::<f64>().unwrap());
                pts.push((it.next().unwrap(), it.next().unwrap()));
                rest = &tail[end..];
            }
        }
    }
    zones
}

fn bbox(pts: &[(f64, f64)]) -> (f64, f64, f64, f64) {
    pts.iter().fold(
        (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
        |(a, b, c, d), &(x, y)| (a.min(x), b.min(y), c.max(x), d.max(y)),
    )
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

fn pad_xy(b: &Board, refpin: &str) -> (f64, f64) {
    let v = pcbr_board(b, "locate", &["--ref", refpin, "--json"]).json();
    (v["x"].as_f64().unwrap(), v["y"].as_f64().unwrap())
}

/// Segments (start,end,layer) whose sampled centreline enters the rect.
fn segments_entering(text: &str, r: (f64, f64, f64, f64)) -> Vec<String> {
    let mut hits = Vec::new();
    let mut block: Option<Vec<&str>> = None;
    let mut total = 0;
    for line in text.lines() {
        if line == "\t(segment" {
            block = Some(Vec::new());
            continue;
        }
        if let Some(bl) = block.as_mut() {
            if line == "\t)" {
                total += 1;
                let get = |key: &str| -> Vec<f64> {
                    bl.iter()
                        .find(|l| l.trim_start().starts_with(key))
                        .map(|l| {
                            l.trim().trim_start_matches(key).trim_end_matches(')').split_whitespace()
                                .map(|v| v.parse::<f64>().unwrap()).collect()
                        })
                        .unwrap_or_default()
                };
                let (s, e) = (get("(start "), get("(end "));
                assert!(s.len() == 2 && e.len() == 2, "segment parse failed: {bl:?}");
                let inside = (0..=200).any(|t| {
                    let t = t as f64 / 200.0;
                    let (x, y) = (s[0] + (e[0] - s[0]) * t, s[1] + (e[1] - s[1]) * t);
                    x >= r.0 && x <= r.2 && y >= r.1 && y <= r.3
                });
                if inside {
                    hits.push(format!("{s:?}->{e:?}"));
                }
                block = None;
                continue;
            }
            bl.push(line);
        }
    }
    // Parser-coverage guard: every `(segment` block was parsed.
    assert_eq!(total, text.matches("\n\t(segment\n").count(), "segment parser coverage");
    hits
}

fn drc_types(b: &Board) -> Vec<String> {
    let v = pcbr_board(b, "drc", &["--json"]).json();
    v["violations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| it["type"].as_str().unwrap().to_string())
        .collect()
}

fn count(types: &[String], t: &str) -> usize {
    types.iter().filter(|x| x.as_str() == t).count()
}

// ===========================================================================
// E5 — footprint keepouts follow their part
// ===========================================================================

/// E5: `place --at X,Y --rot 90` moves AND rotates the footprint's keepout
/// zone with its pads. The rotation convention is taken from the pads
/// themselves (whichever 90° map carries the pads must carry the keepout), and
/// the result is also pinned numerically.
#[test]
fn place_moves_and_rotates_footprint_keepout_with_its_part() {
    let b = scratch_board("keepout_probe.kicad_pcb", &[]);
    let o = (40.0, 35.0);
    let zones0 = footprint_zone_points(&b.text());
    assert_eq!(zones0.len(), 1, "fixture has one footprint zone (U1 antenna keepout)");
    // Fixture sanity: the keepout starts where it belongs.
    assert_eq!(bbox(&zones0[0]), (26.0, 16.9, 54.0, 27.9), "fixture keepout bbox");
    let pins = ["1", "10", "19"];
    let pads0: Vec<(f64, f64)> = pins.iter().map(|p| pad_xy(&b, &format!("U1.{p}"))).collect();

    let r = pcbr_board(&b, "place", &["--ref", "U1", "--at", "30,30", "--rot", "90"]);
    assert!(r.ok(), "place failed: {}", r.out());
    let o2 = (30.0, 30.0);
    let pads1: Vec<(f64, f64)> = pins.iter().map(|p| pad_xy(&b, &format!("U1.{p}"))).collect();
    let zones1 = footprint_zone_points(&b.text());
    assert_eq!(zones1.len(), 1);

    // Which 90° rotation carried the pads?
    let maps: [fn((f64, f64)) -> (f64, f64); 2] = [|(x, y)| (y, -x), |(x, y)| (-y, x)];
    let apply = |m: fn((f64, f64)) -> (f64, f64), p: (f64, f64)| {
        let (dx, dy) = m((p.0 - o.0, p.1 - o.1));
        (dx + o2.0, dy + o2.1)
    };
    let carried: Vec<_> = maps
        .iter()
        .filter(|m| {
            pads0.iter().zip(&pads1).all(|(a, b1)| {
                let e = apply(**m, *a);
                near(e.0, b1.0) && near(e.1, b1.1)
            })
        })
        .collect();
    assert_eq!(carried.len(), 1, "pads must follow exactly one rigid 90° map: {pads0:?} -> {pads1:?}");
    let m = *carried[0];

    // The keepout's every corner follows the SAME map.
    for p in &zones0[0] {
        let e = apply(m, *p);
        assert!(
            zones1[0].iter().any(|q| near(q.0, e.0) && near(q.1, e.1)),
            "keepout corner {p:?} should move to {e:?}; keepout is now {:?} (was {:?})",
            zones1[0],
            zones0[0]
        );
    }
    // And numerically: antenna now left of the rotated module.
    assert_eq!(bbox(&zones1[0]), (11.9, 16.0, 22.9, 44.0), "rotated keepout bbox");
}

/// E5: `init` instantiates the library keepout RELATIVE to where it seeds the
/// part (the library stores it footprint-local: (-14,-18.1)-(14,-7.1)), and a
/// following `place` keeps it there. Pre-fix, the board kept the library-local
/// numbers verbatim.
#[test]
fn init_and_place_put_footprint_keepout_at_the_part() {
    let b = scratch(&["keepout_probe.net"]);
    let r = init(&b, "keepout_probe.net", "80x60", &[]);
    assert!(r.ok(), "init failed: {}", r.out());
    let r = pcbr_board(&b, "place", &["--ref", "U1", "--at", "40,35"]);
    assert!(r.ok(), "place failed: {}", r.out());
    let z = footprint_zone_points(&b.text());
    assert_eq!(z.len(), 1);
    assert_eq!(
        bbox(&z[0]),
        (26.0, 16.9, 54.0, 27.9),
        "keepout must sit at U1 (40,35) + local (-14,-18.1)-(14,-7.1)"
    );
}

/// E5 end to end (the ESP32 near-miss): with the module placed, the router
/// must NOT run net X straight across the antenna keepout, and copper that is
/// forced into it (a via) must be reported by `drc` as items_not_allowed.
/// Pre-fix the keepout was stranded off-board, so the route went straight
/// through (y=19.4) and DRC saw nothing.
#[test]
fn router_avoids_and_drc_flags_a_correctly_placed_keepout() {
    let b = scratch(&["keepout_probe.net"]);
    assert!(init(&b, "keepout_probe.net", "80x60", &[]).ok());
    for (r, at) in [("U1", "40,35"), ("R1", "12,20"), ("R2", "68,20")] {
        let p = pcbr_board(&b, "place", &["--ref", r, "--at", at]);
        assert!(p.ok(), "place {r}: {}", p.out());
    }
    let keepout = (26.0, 16.9, 54.0, 27.9);

    let r = pcbr_board(&b, "route", &["--from", "R1.1", "--to", "R2.1"]);
    assert!(r.ok() && r.contains("CONNECTED"), "route should still connect around it: {}", r.out());
    let hits = segments_entering(&b.text(), keepout);
    assert!(hits.is_empty(), "route entered the antenna keepout: {hits:?}\n{}", r.out());
    assert_eq!(count(&drc_types(&b), "items_not_allowed"), 0, "routed copper must respect the keepout");

    // Force copper into the keepout: DRC must see it. (`via`'s conflict guard
    // does not count keepout violations today; --allow-conflicts keeps this
    // test about DRC even if it ever does.)
    let v = pcbr_board(&b, "via", &["--at", "40,20", "--net", "X", "--allow-conflicts"]);
    assert!(v.ok(), "via: {}", v.out());
    assert_eq!(
        count(&drc_types(&b), "items_not_allowed"),
        1,
        "a via inside U1's placed keepout must be an items_not_allowed DRC error"
    );
}

/// E5 detection: a saved board whose keepout was stranded by the pre-fix pcbr
/// is flagged by `place-check` (JSON + text), with where it should be; the
/// fixed board is not flagged.
#[test]
fn place_check_flags_stranded_footprint_keepout() {
    let b = scratch_board("keepout_stranded.kicad_pcb", &[]);
    let r = pcbr_board(&b, "place-check", &["--json"]);
    assert!(r.ok(), "{}", r.out());
    let v = r.json();
    let s = v["stranded_keepouts"].as_array().unwrap_or_else(|| panic!("no stranded_keepouts key: {}", r.stdout));
    assert_eq!(s.len(), 1, "one stranded keepout: {}", r.stdout);
    assert_eq!(s[0]["ref"], "U1");
    assert_eq!(s[0]["expected_bbox_mm"], serde_json::json!([26.0, 16.9, 54.0, 27.9]));
    let t = pcbr_board(&b, "place-check", &[]);
    assert!(t.contains("STRANDED keepout: U1"), "text must name it: {}", t.out());

    let good = scratch_board("keepout_probe.kicad_pcb", &[]);
    let v = pcbr_board(&good, "place-check", &["--json"]).json();
    assert_eq!(v["stranded_keepouts"].as_array().map(|a| a.len()), Some(0), "fixed board is not flagged");
}

// ===========================================================================
// E7 — tiled same-net pours
// ===========================================================================

fn islands_summary(b: &Board, net: &str) -> (i64, i64, i64, f64) {
    let v = pcbr_board(b, "islands", &["--net", net, "--json"]).json();
    let n = &v["nets"][0];
    let area: f64 = n["regions"].as_array().unwrap().iter().map(|r| r["area_mm2"].as_f64().unwrap()).sum();
    (
        n["summary"]["regions"].as_i64().unwrap(),
        n["summary"]["islands"].as_i64().unwrap(),
        n["summary"]["stranded_pads"].as_i64().unwrap(),
        area,
    )
}

/// E7: a GND pour tiled from two ABUTTING `--area` rectangles on one layer
/// passes DRC (0 zones_intersect — the second tile gets a distinct priority
/// automatically) and is ONE connected region with the same stranded pads and
/// (to 0.1 mm²) the same copper as a single `--full-board` pour.
#[test]
fn tiled_pour_from_abutting_areas_has_no_zones_intersect_and_matches_full_pour() {
    let full = scratch(&["blinky.net"]);
    assert!(init(&full, "blinky.net", "50x40", &[]).ok());
    let tiled = scratch(&["blinky.net"]);
    std::fs::copy(&full.path, &tiled.path).unwrap();

    assert!(pcbr_board(&full, "zone", &["--net", "GND", "--layer", "F.Cu", "--full-board"]).ok());
    assert!(pcbr_board(&full, "fill", &[]).ok());

    let z1 = pcbr_board(&tiled, "zone", &["--net", "GND", "--layer", "F.Cu", "--area", "0,0,25,40", "--json"]);
    assert!(z1.ok(), "{}", z1.out());
    let z2 = pcbr_board(&tiled, "zone", &["--net", "GND", "--layer", "F.Cu", "--area", "25,0,50,40", "--json"]);
    assert!(z2.ok(), "{}", z2.out());
    assert!(pcbr_board(&tiled, "fill", &[]).ok());

    let t = drc_types(&tiled);
    assert_eq!(count(&t, "zones_intersect"), 0, "tiled pour must not trip zones_intersect: {t:?}");

    let (fr, _fi, fs, fa) = islands_summary(&full, "GND");
    let (tr, ti, ts, ta) = islands_summary(&tiled, "GND");
    assert_eq!(tr, 1, "tiled plane is one region");
    assert_eq!(ti, 0);
    assert_eq!((tr, ts), (fr, fs), "tiled vs full-board: regions/stranded pads");
    assert!((ta - fa).abs() < 0.1, "tiled copper {ta} mm² vs full-board {fa} mm²");

    assert_eq!(z1.json()["priority"], 0);
    assert_eq!(z2.json()["priority"], 1, "abutting same-net tile gets a distinct priority");
    assert_eq!(z2.json()["priority_auto"], true);
}

/// E7: `--priority N` is written to the board, and an explicit priority equal
/// to a touching same-net zone warns that DRC will report zones_intersect.
#[test]
fn zone_priority_flag_is_persisted_and_equal_priority_clash_warns() {
    let b = scratch(&["blinky.net"]);
    assert!(init(&b, "blinky.net", "50x40", &[]).ok());
    let r = pcbr_board(&b, "zone", &["--net", "GND", "--layer", "F.Cu", "--area", "0,0,25,40", "--priority", "3"]);
    assert!(r.ok(), "{}", r.out());
    assert!(b.text().contains("(priority 3)"), "priority must be serialized");
    let r = pcbr_board(&b, "zone", &["--net", "GND", "--layer", "F.Cu", "--area", "25,0,50,40", "--priority", "3"]);
    assert!(r.ok(), "{}", r.out());
    assert!(r.stderr.contains("zones_intersect"), "equal-priority clash must warn: {}", r.out());
}

// ===========================================================================
// E8 — inner-layer pours
// ===========================================================================

/// E8: on a 4-layer board a GND pour on In1.Cu is accepted, fills, is one
/// region on In1.Cu with pads connected, adds no DRC error, and (when the
/// plotter binary is built) the In1.Cu gerber carries a filled region.
#[test]
fn zone_on_inner_layer_fills_and_plots() {
    let b = scratch(&["blinky.net"]);
    let r = init(&b, "blinky.net", "50x40", &["--layers", "4"]);
    assert!(r.ok(), "{}", r.out());
    let before = drc_types(&b);

    let z = pcbr_board(&b, "zone", &["--net", "GND", "--layer", "In1.Cu", "--full-board"]);
    assert!(z.ok(), "In1.Cu zone must be accepted on a 4-layer board: {}", z.out());
    assert!(pcbr_board(&b, "fill", &[]).ok());

    let v = pcbr_board(&b, "islands", &["--net", "GND", "--layer", "In1.Cu", "--json"]).json();
    let n = &v["nets"][0];
    assert_eq!(n["summary"]["regions"], 1, "one In1.Cu region: {v}");
    let reg = &n["regions"][0];
    assert_eq!(reg["layer"], "In1.Cu");
    assert!(reg["area_mm2"].as_f64().unwrap() > 1500.0, "In1.Cu plane area: {reg}");
    assert!(reg["pads"].as_i64().unwrap() >= 1, "the THT GND pad (J1.2) ties the plane: {reg}");

    let after = drc_types(&b);
    let mut before_sorted = before.clone();
    before_sorted.sort();
    let mut after_sorted = after.clone();
    after_sorted.sort();
    assert_eq!(after_sorted, before_sorted, "inner pour must not add DRC violations");

    let render = pcbr_board(&b, "render", &["--layers", "In1.Cu", "--out", "in1.svg"]);
    assert!(render.ok(), "{}", render.out());
    let svg = std::fs::read_to_string(b.dir().join("in1.svg")).unwrap();
    assert!(svg.contains("<polygon"), "render --layers In1.Cu must draw the pour");

    let cli = Path::new(pcbr_bin()).with_file_name("kicad-cli-rs");
    if !cli.is_file() {
        eprintln!("SKIP gerber half: {} not built", cli.display());
        return;
    }
    let g = pcbr_board(&b, "gerbers", &["--out", "g"]);
    assert!(g.ok(), "{}", g.out());
    let gbr = std::fs::read_dir(b.dir().join("g"))
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().ends_with("In1_Cu.g1"))
        .expect("In1_Cu gerber");
    let text = std::fs::read_to_string(gbr.path()).unwrap();
    assert!(text.matches("G36*").count() >= 1, "In1.Cu gerber must contain the pour region");
}

/// E8: clear errors (exit 2) for a copper layer the board lacks and for a
/// non-copper layer; each names the board's real copper layers.
#[test]
fn zone_rejects_absent_inner_layer_and_non_copper_layer() {
    let b = scratch(&["blinky.net"]);
    assert!(init(&b, "blinky.net", "50x40", &[]).ok());
    let r = pcbr_board(&b, "zone", &["--net", "GND", "--layer", "In1.Cu", "--full-board"]);
    assert_eq!(r.status, 2, "{}", r.out());
    assert!(
        r.stderr.contains("does not exist on this 2-copper-layer board") && r.stderr.contains("F.Cu, B.Cu"),
        "{}",
        r.out()
    );
    let r = pcbr_board(&b, "zone", &["--net", "GND", "--layer", "F.SilkS", "--full-board"]);
    assert_eq!(r.status, 2, "{}", r.out());
    assert!(r.stderr.contains("not a copper layer"), "{}", r.out());
}

// ===========================================================================
// B2 — init seeds parts inside the outline
// ===========================================================================

fn offboard(b: &Board) -> Vec<String> {
    let v = pcbr_board(b, "place-check", &["--json"]).json();
    v["offboard"].as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_string()).collect()
}

/// B2: `init --outline 40x30` on the 9-part blinky seeds every part INSIDE the
/// outline (pre-fix: R2, R3, U1 at y=35.4 → offboard) with no overlaps.
#[test]
fn init_seeds_every_part_inside_the_outline() {
    let b = scratch(&["blinky.net"]);
    let r = init(&b, "blinky.net", "40x30", &["--json"]);
    assert!(r.ok(), "{}", r.out());
    assert_eq!(offboard(&b), Vec::<String>::new(), "no part may be seeded off the outline");
    assert_eq!(r.json()["seed_offboard"], serde_json::json!([]));
    let v = pcbr_board(&b, "place-check", &["--json"]).json();
    assert_eq!(v["overlaps"].as_array().unwrap().len(), 0, "seed must not stack parts: {v}");
}

/// B2: when the outline cannot hold the parts, init says so (stderr WARNING +
/// `seed_offboard`), and names exactly the refs place-check will call offboard.
#[test]
fn init_reports_parts_that_do_not_fit_the_outline() {
    let b = scratch(&["blinky.net"]);
    let r = init(&b, "blinky.net", "12x8", &["--json"]);
    assert!(r.ok(), "{}", r.out());
    let mut listed: Vec<String> = r.json()["seed_offboard"]
        .as_array()
        .unwrap_or_else(|| panic!("no seed_offboard: {}", r.stdout))
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect();
    assert!(!listed.is_empty(), "9 parts cannot fit 12x8 mm");
    assert!(r.stderr.contains("WARNING") && r.stderr.contains("do not fit"), "{}", r.out());
    let mut pc = offboard(&b);
    listed.sort();
    pc.sort();
    assert_eq!(listed, pc, "init's list must match place-check offboard");
}

// ===========================================================================
// C2 — place-check names the collision
// ===========================================================================

/// C2 (clean 2-part board, two 0603s side by side): at 2.90 mm the courtyards
/// overlap (by 0.05 mm — the drawn 0.06 mm less the 2 x 5 µm
/// `BuildCourtyardCaches` shrink) but the pads do not → kind "courtyard"; at
/// 2.40 mm the pads overlap (0.05 mm) → kind "pads"; at 3.20 mm nothing. Text
/// names the kind and the two parts.
#[test]
fn place_check_names_collision_kind_parts_and_depth() {
    let b = scratch(&["two_0603.net"]);
    assert!(init(&b, "two_0603.net", "30x20", &[]).ok());
    let at = |sep: f64| {
        assert!(pcbr_board(&b, "place", &["--ref", "R1", "--at", "10,10"]).ok());
        let x = format!("{},10", 10.0 + sep);
        assert!(pcbr_board(&b, "place", &["--ref", "R2", "--at", &x]).ok());
        pcbr_board(&b, "place-check", &["--json"]).json()["overlaps"].clone()
    };

    assert_eq!(at(3.2).as_array().unwrap().len(), 0);

    let o = at(2.9);
    assert_eq!(o.as_array().unwrap().len(), 1, "{o}");
    let mut pair = [o[0]["a"].as_str().unwrap(), o[0]["b"].as_str().unwrap()];
    pair.sort();
    assert_eq!(pair, ["R1", "R2"], "{o}");
    assert_eq!(o[0]["kind"], "courtyard", "{o}");
    // 0.05, not 0.06: `place-check` measures penetration between the CACHED
    // COURTYARD POLYGONS, and `FOOTPRINT::BuildCourtyardCaches`
    // (`pcbnew/footprint.cpp:3765`) ends with
    // `Inflate( -maxError, CHAMFER_ACUTE_CORNERS, maxError )`, maxError = 5 µm
    // — the shrink that makes TOUCHING courtyards legal. Both polygons lose
    // 5 µm on the facing edge, so a courtyard penetration reads 0.01 mm
    // shallower than the drawn centrelines. `clear_by_mm` / `fix.dist_mm`
    // still read 0.06 because they come from the drawn-graphics bbox.
    assert!(near(o[0]["overlap_mm"].as_f64().unwrap(), 0.05), "{o}");
    let t = pcbr_board(&b, "place-check", &[]);
    assert!(
        t.contains("R1~R2 (courtyard overlap 0.050 mm)") || t.contains("R2~R1 (courtyard overlap 0.050 mm)"),
        "{}",
        t.out()
    );

    let o = at(2.4);
    assert_eq!(o[0]["kind"], "pads", "{o}");
    assert!(near(o[0]["overlap_mm"].as_f64().unwrap(), 0.05), "{o}");
}
