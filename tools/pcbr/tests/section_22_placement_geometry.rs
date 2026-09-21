//! Regression tests — round-3 group J3: "placement geometry is wrong,
//! unqueryable, and unactionable".
//!
//! | finding | what was wrong |
//! |---------|----------------|
//! | R3-01 | footprint/pad geometry was not queryable before a part was placed; every agent grepped `.kicad_mod` |
//! | R3-26 | `place-check` reported a phantom `kind:"pads"` overlap for 90°/270° parts (pad size not rotated) |
//! | R3-34 | `place-check`'s `offboard` is not drc's `copper_edge_clearance`, and nothing said so |
//! | R3-35 | overlap rows gave a depth but no direction and no rectangles, so every fix was a guess |
//! | R3-10 | `crossings` is an unreliable objective; the ratsnest total hides the one bad edge |
//! | R3-50 | `graphic_overlaps` fired on rows no placement could clear |
//! | R3-32 | `place --from` returned a different JSON shape on refusal (no `count`) |
//! | R3-46 | a mixed `--from` batch is all-or-nothing — verified here, and now SAID so |
//! | R3-49 | the footprint rotation convention was undocumented |
//!
//! Like sections 13/14 these assert the FIXED behaviour, so they run by default
//! and fail on the pre-fix `pcbr`.

mod common;
use common::*;

use serde_json::Value;

/// A temp dir (cwd for every run) holding copies of fixture files.
fn scratch(files: &[&str]) -> Board {
    let tmp = tempfile::tempdir().expect("tempdir");
    for f in files {
        std::fs::copy(fixtures_dir().join(f), tmp.path().join(f))
            .unwrap_or_else(|e| panic!("copy fixture {f}: {e}"));
    }
    let path = tmp.path().join(BOARD);
    Board { dir: tmp, path }
}

fn fp_dir() -> String {
    fixtures_dir().join("footprints").to_string_lossy().into_owned()
}

fn init(b: &Board, net: &str, outline: &str) -> Run {
    let fpd = fp_dir();
    pcbr(
        b,
        &["init", "--net", net, "--fp-dir", fpd.as_str(), "--outline", outline, "--out", BOARD],
    )
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

// ===========================================================================
// R3-26 — a rotated pad's BOX must be rotated too
// ===========================================================================

/// The smoke555 reporter's controlled experiment, reproduced exactly.
///
/// Two identical 0603s at the SAME 0.85 mm pad-centre gap, once at `--rot 0`
/// (separated along x) and once at `--rot 270` (separated along y). The copper
/// geometry is the same board turned 90°, so `place-check` must say the same
/// thing about both.
///
/// It did not. An 0603 pad is 0.8 x 0.95 mm; `footprint_bbox` /
/// `footprint_extents` built each pad's box from the raw padstack size and
/// ignored `padstack.orientation`, so at 270° the box was still 0.8 wide and
/// 0.95 tall instead of 0.95 x 0.80 — 0.15 mm of phantom extent, which turned
/// the real 0.05 mm copper GAP into a reported 0.10 mm `kind:"pads"` OVERLAP.
/// `kind:"pads"` reads as an electrical short risk, and `overlap_mm` is
/// documented as "move a part this far to clear", so the number the agent was
/// told to act on was wrong.
#[test]
fn rotated_passives_do_not_report_a_phantom_pad_overlap() {
    let b = scratch(&["two_0603.net"]);
    assert!(init(&b, "two_0603.net", "30x20").ok());

    // 2.5 mm origin separation = a 0.85 mm pad-centre gap = 0.05 mm of copper
    // clearance, for BOTH orientations.
    let check = |rot: &str, x2: &str, y2: &str| -> Value {
        for (r, x, y) in [("R1", "10", "10"), ("R2", x2, y2)] {
            let at = format!("{x},{y}");
            assert!(pcbr_board(&b, "place", &["--ref", r, "--at", &at, "--rot", rot]).ok());
        }
        pcbr_board(&b, "place-check", &["--json"]).json()
    };

    let flat = check("0", "12.5", "10");
    let turned = check("270", "10", "12.5");

    for (name, v) in [("rot 0", &flat), ("rot 270", &turned)] {
        let o = &v["overlaps"];
        assert_eq!(o.as_array().map(Vec::len), Some(1), "{name}: {o}");
        assert_eq!(
            o[0]["kind"], "courtyard",
            "{name}: the pads are 0.05 mm APART — only the courtyards overlap. Got {o}"
        );
        assert!(
            o[0]["pads_overlap_mm"].is_null(),
            "{name}: pads_overlap_mm must be null when no copper overlaps. Got {o}"
        );
        // 0.45, not 0.46: `place-check` measures penetration between the
        // CACHED COURTYARD POLYGONS, and `FOOTPRINT::BuildCourtyardCaches`
        // (`pcbnew/footprint.cpp:3765`) ends with
        // `Inflate( -maxError, CHAMFER_ACUTE_CORNERS, maxError )`, maxError =
        // 5 µm — the shrink that makes TOUCHING courtyards legal. Both
        // polygons lose 5 µm on the facing edge, so every courtyard
        // penetration is 0.01 mm shallower than the drawn centrelines suggest.
        // `a_courtyard_mm` / `clear_by_mm` / `fix.dist_mm` still read 0.46
        // because they come from the drawn-graphics bbox, not the cache.
        assert!(
            near(o[0]["overlap_mm"].as_f64().unwrap(), 0.45),
            "{name}: courtyard penetration is 0.45 mm. Got {o}"
        );
    }
}

/// The same fix seen from the other end: `footprint --rot 270` must report a
/// pad's EXTENT with the rotation applied (0.95 x 0.80 for an 0603 pad whose
/// padstack size is 0.80 x 0.95), while `size_mm` keeps the library value.
#[test]
fn a_rotated_pads_extent_swaps_while_its_padstack_size_does_not() {
    let b = scratch(&[]);
    let fpd = fp_dir();
    let at = |rot: &str| -> Value {
        pcbr(
            &b,
            &[
                "footprint", "--lib-id", "Resistor_SMD:R_0603_1608Metric",
                "--fp-dir", &fpd, "--rot", rot, "--json",
            ],
        )
        .json()
    };
    for (rot, w, h) in [("0", 0.8, 0.95), ("90", 0.95, 0.8), ("270", 0.95, 0.8), ("180", 0.8, 0.95)]
    {
        let v = at(rot);
        let p = &v["pads"][0];
        assert!(
            near(p["size_mm"][0].as_f64().unwrap(), 0.8)
                && near(p["size_mm"][1].as_f64().unwrap(), 0.95),
            "rot {rot}: size_mm is the padstack size, unrotated: {p}"
        );
        let bb = &p["bbox_mm"];
        let (bw, bh) = (
            bb[2].as_f64().unwrap() - bb[0].as_f64().unwrap(),
            bb[3].as_f64().unwrap() - bb[1].as_f64().unwrap(),
        );
        assert!(near(bw, w) && near(bh, h), "rot {rot}: extent should be {w} x {h}, got {bb}");
    }
}

// ===========================================================================
// R3-01 — footprint geometry, queryable BEFORE the part is on a board
// ===========================================================================

/// The command exists, needs NO board, and answers the question four agents
/// answered with `grep -A6 '(pad "A6"' …kicad_mod`: every pad's number,
/// position, size, shape, type and layers, plus the part's extent, courtyard,
/// pitch and narrowest copper corridor.
#[test]
fn footprint_query_works_without_a_board_and_at_a_rotation() {
    let b = scratch(&[]);
    let fpd = fp_dir();
    let v: Value = pcbr(
        &b,
        &[
            "footprint", "--lib-id", "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm",
            "--fp-dir", &fpd, "--rot", "90", "--json",
        ],
    )
    .json();

    assert_eq!(v["pad_count"], 8, "{v}");
    assert_eq!(v["rot"], 90.0, "{v}");
    let p1 = v["pads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["pin"] == "1")
        .unwrap_or_else(|| panic!("no pad 1 in {v}"));
    // A SOIC-8's gull-wing pad is 1.95 x 0.60 mm; at rot 90 its EXTENT is
    // 0.60 x 1.95, and the pad itself reports rotation 90.
    assert!(near(p1["size_mm"][0].as_f64().unwrap(), 1.95), "{p1}");
    assert!(near(p1["size_mm"][1].as_f64().unwrap(), 0.6), "{p1}");
    assert_eq!(p1["rotation"], 90.0, "{p1}");
    assert_eq!(p1["type"], "smd", "{p1}");

    // The numbers a placement actually needs.
    assert!(near(v["min_pad_pitch_mm"].as_f64().unwrap(), 1.27), "{v}");
    assert!(v["min_pad_gap_mm"].as_f64().unwrap() > 0.0, "{v}");
    assert!(!v["courtyard_mm"].is_null(), "a SOIC draws a courtyard: {v}");
    // Rotating swaps the part's own extent.
    let flat: Value = pcbr(
        &b,
        &[
            "footprint", "--lib-id", "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm",
            "--fp-dir", &fpd, "--json",
        ],
    )
    .json();
    assert!(
        near(v["size_mm"][0].as_f64().unwrap(), flat["size_mm"][1].as_f64().unwrap())
            && near(v["size_mm"][1].as_f64().unwrap(), flat["size_mm"][0].as_f64().unwrap()),
        "rot 90 must transpose the part extent: {} vs {}",
        v["size_mm"],
        flat["size_mm"]
    );

    // A miss names candidates rather than just failing.
    let miss = pcbr(&b, &["footprint", "--lib-id", "SOIC-8", "--fp-dir", &fpd]);
    assert!(!miss.ok(), "{}", miss.out());
    assert!(miss.contains("did you mean"), "{}", miss.out());
}

/// `list --json` carries each part's SIZE, so one call sizes the floorplan.
/// It used to give `{ref, pads}` and nothing else.
#[test]
fn list_json_carries_each_parts_bbox_and_courtyard() {
    let b = scratch(&["two_0603.net"]);
    assert!(init(&b, "two_0603.net", "30x20").ok());
    let v: Value = pcbr_board(&b, "list", &["--json"]).json();
    let r = &v["refs"][0];
    assert!(r["bbox_mm"].is_array(), "{r}");
    assert!(r["courtyard_mm"].is_array(), "{r}");
    assert_eq!(r["footprint"], "Resistor_SMD:R_0603_1608Metric", "{r}");
    // An 0603's courtyard is 2.96 x 1.46 mm.
    assert!(near(r["size_mm"][0].as_f64().unwrap(), 2.96), "{r}");
    assert!(near(r["size_mm"][1].as_f64().unwrap(), 1.46), "{r}");
    // The text form still prints `NAME(pads)` (H2.8's contract).
    let t = pcbr_board(&b, "list", &[]);
    assert!(t.stdout.contains("R1(2)"), "{}", t.stdout);
}

// ===========================================================================
// R3-35 — an overlap row must say WHICH WAY to move, and the move must work
// ===========================================================================

/// "There is no direction, and no courtyard rectangle for either part… I could
/// not tell whether R4 had to go up, down, left or right" — three place →
/// place-check round trips per fix. Every overlap row now carries both
/// rectangles, the intersection, the four clearing distances, and a `fix` whose
/// `place --at` is applied here and must clear the overlap in ONE step.
#[test]
fn an_overlap_row_carries_a_fix_that_actually_clears_it() {
    let b = scratch(&["two_0603.net"]);
    assert!(init(&b, "two_0603.net", "30x20").ok());
    assert!(pcbr_board(&b, "place", &["--ref", "R1", "--at", "10,10"]).ok());
    assert!(pcbr_board(&b, "place", &["--ref", "R2", "--at", "12.5,10"]).ok());

    let v: Value = pcbr_board(&b, "place-check", &["--json"]).json();
    let o = &v["overlaps"][0];
    for k in [
        "a_bbox_mm",
        "b_bbox_mm",
        "a_courtyard_mm",
        "b_courtyard_mm",
        "overlap_bbox_mm",
        "clear_by_mm",
        "fix",
    ] {
        assert!(!o[k].is_null(), "overlap row is missing {k}: {o}");
    }
    // R2 is to the RIGHT of R1, so the cheap move is right by the penetration.
    assert_eq!(o["fix"]["dir"], "right", "{o}");
    assert!(near(o["fix"]["dist_mm"].as_f64().unwrap(), 0.46), "{o}");

    // Apply exactly what the row says, and the board must come back clean.
    let mover = o["fix"]["move"].as_str().unwrap().to_string();
    let at = format!(
        "{},{}",
        o["fix"]["at"][0].as_f64().unwrap(),
        o["fix"]["at"][1].as_f64().unwrap()
    );
    assert!(pcbr_board(&b, "place", &["--ref", &mover, "--at", &at]).ok());
    let after: Value = pcbr_board(&b, "place-check", &["--json"]).json();
    assert_eq!(
        after["overlaps"].as_array().map(Vec::len),
        Some(0),
        "the row's own fix must clear the overlap in one move: {after}"
    );

    // The text form says it too, so a non-JSON agent is not left guessing.
    let t = pcbr_board(&b, "place-check", &[]);
    assert!(t.ok(), "{}", t.out());
}

// ===========================================================================
// R3-34 — offboard is NOT copper_edge_clearance
// ===========================================================================

/// rp2040: "`place-check` reported `offboard 0` and was happy. `drc` on the
/// SAME board then reported 4 copper_edge_clearance errors." A part can be
/// 100 % on the board and still be a DRC error. `place-check` now reports the
/// keep-out band, measured against the SAME rule value drc gates on — and this
/// test pins the two together by running both.
#[test]
fn place_check_reports_the_copper_edge_clearance_band_drc_gates_on() {
    let b = scratch(&["two_0603.net"]);
    assert!(init(&b, "two_0603.net", "30x20").ok());
    // R1's pad-1 copper reaches x - 1.225; at x = 1.525 that is 0.300 mm from
    // the left edge, inside the 0.5 mm default band but fully ON the board.
    assert!(pcbr_board(&b, "place", &["--ref", "R1", "--at", "1.525,10"]).ok());
    assert!(pcbr_board(&b, "place", &["--ref", "R2", "--at", "15,10"]).ok());

    let v: Value = pcbr_board(&b, "place-check", &["--json"]).json();
    assert_eq!(v["offboard"].as_array().map(Vec::len), Some(0), "the part is ON the board: {v}");
    let items = v["edge_clearance_items"].as_array().expect("edge_clearance_items");
    assert_eq!(items.len(), 1, "expected exactly R1's pad 1: {v}");
    assert_eq!(items[0]["ref"], "R1", "{v}");
    assert_eq!(items[0]["side"], "left", "{v}");
    assert!(near(items[0]["clearance_mm"].as_f64().unwrap(), 0.3), "{v}");
    assert!(near(items[0]["required_mm"].as_f64().unwrap(), 0.5), "{v}");
    assert!(near(items[0]["short_by_mm"].as_f64().unwrap(), 0.2), "{v}");

    // …and drc must agree that this is a real error.
    let d: Value = pcbr_board(&b, "drc", &["--json"]).json();
    assert_eq!(
        d["by_type"]["copper_edge_clearance"].as_u64(),
        Some(1),
        "place-check and drc must not disagree: {}",
        d["by_type"]
    );

    // Moving the part out of the band clears BOTH.
    assert!(pcbr_board(&b, "place", &["--ref", "R1", "--at", "3,10"]).ok());
    let v: Value = pcbr_board(&b, "place-check", &["--json"]).json();
    assert_eq!(v["edge_clearance_items"].as_array().map(Vec::len), Some(0), "{v}");
    let d: Value = pcbr_board(&b, "drc", &["--json"]).json();
    assert!(d["by_type"]["copper_edge_clearance"].is_null(), "{}", d["by_type"]);
}

// ===========================================================================
// R3-10 — crossings needs a signal-only figure, and the total hides the worst edge
// ===========================================================================

/// "crossings moved 3 % for a change that removed an obvious fan of eight
/// crossing camera nets, because GND and +3V3 are half the edges" and
/// "a total hides the one 49 mm net that is the real problem".
#[test]
fn place_check_reports_signal_crossings_and_the_longest_edges() {
    let b = scratch(&["blinky.net"]);
    assert!(init(&b, "blinky.net", "40x30").ok());
    assert!(pcbr_board(&b, "autoplace", &["--strategy", "grid"]).ok());

    let v: Value = pcbr_board(&b, "place-check", &["--json"]).json();
    assert!(v["crossings_signal"].is_u64(), "{v}");
    assert!(v["crossings_excluded_nets"].is_array(), "{v}");
    // A 17-edge hobby board has no power SPINE: nothing is excluded by the
    // automatic rule, so the signal figure equals the total and no real
    // congestion is quietly discarded.
    assert_eq!(v["crossings_excluded_nets"].as_array().map(Vec::len), Some(0), "{v}");
    assert_eq!(v["crossings_signal"], v["crossings"], "{v}");

    // `--except` is the manual lever, and it must actually change the figure.
    let e: Value = pcbr_board(&b, "place-check", &["--except", "GND,VCC", "--json"]).json();
    let excl: Vec<&str> =
        e["crossings_excluded_nets"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(excl.contains(&"GND") && excl.contains(&"VCC"), "{e}");
    assert!(
        e["crossings_signal"].as_u64().unwrap() <= v["crossings"].as_u64().unwrap(),
        "excluding nets cannot ADD crossings: {e}"
    );

    // worst_edges: the individual connections a total hides, longest first,
    // and never from an excluded net.
    let w = v["worst_edges"].as_array().expect("worst_edges");
    assert!(!w.is_empty(), "{v}");
    let mut prev = f64::INFINITY;
    for e in w {
        let l = e["len_mm"].as_f64().unwrap();
        assert!(l <= prev + 1e-9, "worst_edges must be longest-first: {v}");
        prev = l;
        assert!(e["a"].as_str().unwrap().contains('.'), "endpoints are ref.pad: {e}");
    }
    let we: Value = pcbr_board(&b, "place-check", &["--except", "GND,VCC", "--json"]).json();
    for e in we["worst_edges"].as_array().unwrap() {
        assert!(e["net"] != "GND" && e["net"] != "VCC", "excluded nets must not appear: {e}");
    }
}

// ===========================================================================
// R3-50 — graphic_overlaps must not carry rows no placement can clear
// ===========================================================================

/// trailcam: "8 rows, all U3 vs a 0402 placed beside the module… the rows are
/// unactionable: no placement clears them short of leaving a 24 mm gap on each
/// side of the module." The ESP32-C3 module's courtyard is T-shaped, so a part
/// placed LEGALLY in the notch (drc agrees, and `overlaps` correctly says
/// nothing) still made the two parts' overall boxes intersect — and that alone
/// used to emit a row. Now it is counted, not listed.
#[test]
fn a_part_in_a_notched_courtyard_produces_no_unactionable_graphic_row() {
    let b = scratch(&["keepout_probe.net"]);
    assert!(init(&b, "keepout_probe.net", "60x50").ok());
    assert!(pcbr_board(&b, "place", &["--ref", "U1", "--at", "30,30"]).ok());
    // (18, 31) is inside the module's courtyard NOTCH and inside its overall
    // bounding box, but touches neither its copper nor its courtyard polygon.
    assert!(pcbr_board(&b, "place", &["--ref", "R1", "--at", "18,31"]).ok());

    let v: Value = pcbr_board(&b, "place-check", &["--json"]).json();
    assert_eq!(v["overlaps"].as_array().map(Vec::len), Some(0), "not a collision: {v}");
    assert_eq!(
        v["graphic_overlaps"].as_array().map(Vec::len),
        Some(0),
        "no graphic touches, so there is nothing to report: {}",
        v["graphic_overlaps"]
    );
    assert_eq!(
        v["graphic_overlaps_suppressed"]["no_graphic_contact"].as_u64(),
        Some(1),
        "…but the pair must still be COUNTED, not silently dropped: {}",
        v["graphic_overlaps_suppressed"]
    );
}

// ===========================================================================
// R3-32 / R3-46 — the refusal shape, and the atomicity of a --from batch
// ===========================================================================

/// R3-32: success gives `{moved: [...], count: N}`, refusal gave `{moved: 0}`
/// and NO `count` — "a script reading `count` raises KeyError instead of seeing
/// the refusal". Both keys now have the same type in both shapes.
///
/// R3-46 was reported as [inferred] ("I did not hit an actual abort; I
/// pre-emptively went per-part"). It is TRUE: one refusing part blocks the
/// whole batch. The behaviour is deliberate and kept — this test pins it, and
/// pins that the refusal now SAYS so and names both sides of the split.
#[test]
fn a_mixed_place_from_batch_is_atomic_and_says_so_in_the_success_shape() {
    let b = Board::fixture("partial");
    // LED1 carries copper on LED_PWR only; rip that so LED1 alone is movable.
    assert!(pcbr_board(&b, "rip", &["--net", "LED_PWR", "--include-vias"]).ok());
    let before: Value = pcbr_board(&b, "locate", &["--ref", "LED1", "--json"]).json();

    let batch = b.dir().join("batch.json");
    std::fs::write(
        &batch,
        r#"[{"ref":"LED1","x":5,"y":5},{"ref":"U3","x":30,"y":30}]"#,
    )
    .expect("write batch");

    let r = pcbr_board(&b, "place", &["--from", "batch.json", "--json"]);
    assert_eq!(r.status, 2, "a carried-copper batch must refuse: {}", r.out());
    let v = r.json();
    assert_eq!(v["status"], "refused_carries_copper", "{v}");
    // The R3-32 contract: same TYPES as the success shape.
    assert!(v["moved"].is_array() && v["moved"].as_array().unwrap().is_empty(), "{v}");
    assert_eq!(v["count"].as_u64(), Some(0), "the refusal must carry `count`: {v}");
    // The R3-46 contract: atomic, and both sides of the split are named.
    assert_eq!(v["atomic"], true, "{v}");
    assert_eq!(v["refused_refs"], serde_json::json!(["U3"]), "{v}");
    assert_eq!(v["movable_refs"], serde_json::json!(["LED1"]), "{v}");
    assert!(v["hint"].as_str().unwrap().contains("ATOMIC"), "{v}");

    // …and it really is atomic: the movable part did NOT move.
    let after: Value = pcbr_board(&b, "locate", &["--ref", "LED1", "--json"]).json();
    assert_eq!(after["at"], before["at"], "no part of a refused batch may move");

    // --from and --rip-copper DO combine (the thing esp32c3 assumed they could not).
    let ok = pcbr_board(&b, "place", &["--from", "batch.json", "--rip-copper", "--json"]);
    assert!(ok.ok(), "{}", ok.out());
    assert_eq!(ok.json()["count"].as_u64(), Some(2), "{}", ok.stdout);
}

// ===========================================================================
// R3-49 — the rotation convention, documented and pinned
// ===========================================================================

/// atmega328p spent ~20 minutes deriving which way `--rot 90` turns a part, and
/// it gated the whole floorplan. Two other agents found the semantics
/// predictable, so this is a DOCUMENTATION fix: the behaviour below is exactly
/// what pcbr has always done, and the test pins both the behaviour and the
/// sentence that now describes it.
#[test]
fn the_rotation_convention_is_documented_and_matches_the_behaviour() {
    let help = pcbr(&Board::fixture("partial"), &["place", "--help"]);
    assert!(help.ok());
    assert!(
        help.stdout.contains("rot 90 -> pins run +X"),
        "`place --help` must state the rotation convention"
    );

    let b = scratch(&["two_0603.net"]);
    // A 1x02 header is the case atmega hit: pin 1 on the origin, pin 2 +2.54 in
    // the part's own +Y.
    std::fs::write(
        b.dir().join("hdr.net"),
        r#"(export (version "E")
  (design (source "hdr") (tool "test"))
  (components
    (comp (ref "J1") (value "Conn")
      (footprint "Connector_PinHeader_2.54mm:PinHeader_1x02_P2.54mm_Vertical")))
  (nets
    (net (code "1") (name "A") (node (ref "J1") (pin "1")))
    (net (code "2") (name "B") (node (ref "J1") (pin "2")))))"#,
    )
    .expect("write hdr.net");
    assert!(init(&b, "hdr.net", "30x20").ok());

    let pin2 = |rot: &str| -> (f64, f64) {
        assert!(pcbr_board(&b, "place", &["--ref", "J1", "--at", "15,10", "--rot", rot]).ok());
        let v: Value = pcbr_board(&b, "locate", &["--ref", "J1", "--json"]).json();
        let p = v["pads"].as_array().unwrap().iter().find(|p| p["pin"] == "2").unwrap().clone();
        (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap())
    };
    // rot 0 -> +Y, 90 -> +X, 180 -> -Y, 270 -> -X (counter-clockwise on screen,
    // where +Y is DOWN).
    assert!(near(pin2("0").1 - 10.0, 2.54) && near(pin2("0").0, 15.0));
    assert!(near(pin2("90").0 - 15.0, 2.54) && near(pin2("90").1, 10.0));
    assert!(near(pin2("180").1 - 10.0, -2.54) && near(pin2("180").0, 15.0));
    assert!(near(pin2("270").0 - 15.0, -2.54) && near(pin2("270").1, 10.0));

    // And `footprint --rot` predicts it WITHOUT a board — the point of R3-01.
    let fpd = fp_dir();
    let v: Value = pcbr(
        &b,
        &[
            "footprint", "--lib-id",
            "Connector_PinHeader_2.54mm:PinHeader_1x02_P2.54mm_Vertical",
            "--fp-dir", &fpd, "--rot", "90", "--json",
        ],
    )
    .json();
    let p2 = v["pads"].as_array().unwrap().iter().find(|p| p["pin"] == "2").unwrap();
    assert!(near(p2["at"][0].as_f64().unwrap(), 2.54) && near(p2["at"][1].as_f64().unwrap(), 0.0),
        "footprint --rot 90 must predict the placed geometry: {p2}");
}
