//! Round-4 group K2: **the placement QUERIES** — "where will this pad be if I
//! put the part here", and "what shape is this part really".
//!
//! | finding | what was missing |
//! |---------|------------------|
//! | R4-03 | no command answered "where will pad X be if I place this part at (x,y) rot r?" — 4 of 6 agents added the origin to dozens of pads BY HAND; and the only way to score a floorplan was to COMMIT it |
//! | R4-04 | `footprint` reported bounding boxes only, so a module's T-shaped courtyard read as a solid 48 x 41 rectangle and a connector's F.Fab body drawing was invisible |
//!
//! These assert the FIXED behaviour, so they run by default and fail on the
//! pre-fix `pcbr` (`PCBR_BIN=/path/to/old/pcbr cargo test -p pcbr --test
//! section_32_placement_queries`).
//!
//! The R4-03 tests deliberately do not just check that `--at` adds two numbers:
//! they place the part FOR REAL and assert the prediction equals what `locate
//! --ref` then reports, pad by pad, at 0°, 90°, 270° and on the bottom side.
//! A prediction that merely looks plausible is what the agents already had.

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

/// `pcbr footprint --lib-id … --fp-dir <fixtures> --json <extra…>`.
fn footprint(b: &Board, lib_id: &str, extra: &[&str]) -> Value {
    let fpd = fp_dir();
    let mut args = vec!["footprint", "--lib-id", lib_id, "--fp-dir", fpd.as_str(), "--json"];
    args.extend_from_slice(extra);
    let r = pcbr(b, &args);
    assert!(r.ok(), "footprint {lib_id} {extra:?} failed: {}", r.out());
    r.json()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

/// Like [`near`] but with an explicit tolerance. Used for the courtyard
/// POLYGON, which KiCad deliberately shrinks by 5 µm relative to the drawn
/// outline `courtyard_mm` bounds (`FOOTPRINT::BuildCourtyardCaches`'
/// `Inflate(-maxError)` — it is what makes touching courtyards legal).
fn within(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() < tol
}

/// The 5 µm courtyard shrink, plus room for float printing.
const CRTYD_EPS: f64 = 0.006;

const ESP32: &str = "RF_Module:ESP32-C3-WROOM-02";
const USB_C: &str = "Connector_USB:USB_C_Receptacle_HRO_TYPE-C-31-M-12";
const R0603: &str = "Resistor_SMD:R_0603_1608Metric";

// ===========================================================================
// R4-03 — `footprint --at X,Y` must predict what `place` + `locate` produce
// ===========================================================================

/// The core contract, and the reason this section exists.
///
/// Before the fix, `footprint --rot` reported pad coordinates RELATIVE to the
/// footprint origin and the help said "add (X,Y) for board coordinates". Four
/// of six round-4 agents did exactly that, by hand, for every pad of every
/// part — rp2040 "~20 min of hand arithmetic" for ~40 pads across 8 parts,
/// atmega328p "the largest single block of my time" for 30 parts. The tool had
/// the answer all along.
///
/// So this does not check arithmetic in the abstract: for each of four
/// placements it asks `footprint --at`, then really places the part, then asks
/// `locate --ref`, and requires the two to agree pad for pad, plus the overall
/// extent and the courtyard box. If `--at` and `place` could ever disagree,
/// this fails.
#[test]
fn footprint_at_predicts_exactly_what_place_then_locate_reports() {
    for (rot, at, side) in [
        // Unrotated, the plain case.
        (None, "30,35", None),
        // Rotated — where hand arithmetic actually went wrong (the rotation
        // matrix has to be evaluated per pad, and +Y is DOWN).
        (Some("90"), "40,30", None),
        (Some("270"), "25,45", None),
        // Mirrored: the bottom side. Round 6 made `place --side bottom` a real
        // `FOOTPRINT::Flip`, so this case now exercises flip + rotation
        // together; the prediction still has to be what the mover produces.
        (Some("180"), "35,40", Some("bottom")),
    ] {
        let b = scratch(&["keepout_probe.net"]);
        assert!(init(&b, "keepout_probe.net", "80x80").ok());

        // --- the PREDICTION, from the library, with nothing on the board ---
        let mut extra: Vec<&str> = vec!["--at", at];
        if let Some(r) = rot {
            extra.extend_from_slice(&["--rot", r]);
        }
        if let Some(s) = side {
            extra.extend_from_slice(&["--side", s]);
        }
        let pred = footprint(&b, ESP32, &extra);
        assert_eq!(
            pred["frame"], "board",
            "--at must switch the reported frame to absolute board mm"
        );
        assert_eq!(pred["at_mm"][0].as_f64(), Some(at.split(',').next().unwrap().parse().unwrap()));

        // --- now actually do it ---
        let mut place = vec!["--ref", "U1", "--at", at];
        if let Some(r) = rot {
            place.extend_from_slice(&["--rot", r]);
        }
        if let Some(s) = side {
            place.extend_from_slice(&["--side", s]);
        }
        let p = pcbr_board(&b, "place", &place);
        assert!(p.ok(), "place failed: {}", p.out());

        let got = pcbr_board(&b, "locate", &["--ref", "U1", "--json"]).json();
        let pp = pred["pads"].as_array().expect("predicted pads");
        let gp = got["pads"].as_array().expect("located pads");
        assert_eq!(pp.len(), gp.len(), "pad count differs for {rot:?} @ {at}");
        assert!(!pp.is_empty(), "the ESP32 module has pads");

        for (i, (a, c)) in pp.iter().zip(gp).enumerate() {
            let (px, py) = (a["at"][0].as_f64().unwrap(), a["at"][1].as_f64().unwrap());
            let (lx, ly) = (c["x"].as_f64().unwrap(), c["y"].as_f64().unwrap());
            assert!(
                near(px, lx) && near(py, ly),
                "pad #{i} ({} vs {}) at rot {rot:?} @ {at}: predicted ({px}, {py}), \
                 locate says ({lx}, {ly})",
                a["pin"],
                c["pin"],
            );
            // The pad's own rotation must be predicted too — it is what
            // `place-check` boxes the copper with.
            assert!(
                near(
                    a["rotation"].as_f64().unwrap_or(0.0),
                    c["rotation"].as_f64().unwrap_or(0.0)
                ),
                "pad #{i} rotation at rot {rot:?}: {} vs {}",
                a["rotation"],
                c["rotation"],
            );
        }

        // The extents an agent floorplans with must agree as well.
        for field in ["bbox_mm", "courtyard_mm"] {
            let (a, c) = (&pred[field], &got[field]);
            assert!(!a.is_null(), "{field} missing from the prediction");
            for k in 0..4 {
                assert!(
                    near(a[k].as_f64().unwrap(), c[k].as_f64().unwrap()),
                    "{field}[{k}] at rot {rot:?} @ {at}: predicted {a}, locate says {c}"
                );
            }
        }
    }
}

/// `--at` must not change the numbers, only the frame they are expressed in:
/// relative + origin == absolute, exactly. (A separate code path that "also"
/// computed the placement could drift; it is the same transform.)
#[test]
fn absolute_equals_relative_plus_the_placement_origin() {
    let b = scratch(&["keepout_probe.net"]);
    assert!(init(&b, "keepout_probe.net", "80x80").ok());

    let rel = footprint(&b, ESP32, &["--rot", "90"]);
    let abs = footprint(&b, ESP32, &["--rot", "90", "--at", "31.5,27.25"]);

    assert_eq!(rel["frame"], "footprint", "no --at ⇒ the historical relative frame");
    assert!(rel["at_mm"].is_null());

    let (rp, ap) = (rel["pads"].as_array().unwrap(), abs["pads"].as_array().unwrap());
    assert_eq!(rp.len(), ap.len());
    for (r, a) in rp.iter().zip(ap) {
        assert!(
            near(r["at"][0].as_f64().unwrap() + 31.5, a["at"][0].as_f64().unwrap())
                && near(r["at"][1].as_f64().unwrap() + 27.25, a["at"][1].as_f64().unwrap()),
            "pad {} : relative {} + (31.5, 27.25) != absolute {}",
            r["pin"],
            r["at"],
            a["at"],
        );
    }
    // And the command that would commit it is spelled out, so the prediction
    // and the move cannot be typed differently.
    assert!(
        abs["place_command"]
            .as_str()
            .unwrap_or_default()
            .contains("--at 31.500,27.250 --rot 90.0"),
        "place_command: {}",
        abs["place_command"]
    );
}

/// **CHANGED IN ROUND 6** (was `bottom_side_prediction_matches_places_flag_only_behaviour`).
///
/// Until round 6 `place --side bottom` was a LAYER-FLAG flip with no geometric
/// mirror: `locate` reported `side: "back"` for a part whose pads were still on
/// F.Cu. This test used to PIN that, asserting `top["pads"] == bot["pads"]` and
/// a `side_note` saying the part is not mirrored. `place` now performs a real
/// `FOOTPRINT::Flip`, so the assertions are inverted on purpose: the prediction
/// must MIRROR, and must mirror exactly the way the mover does.
#[test]
fn bottom_side_prediction_matches_places_real_mirror() {
    let b = scratch(&["keepout_probe.net"]);
    assert!(init(&b, "keepout_probe.net", "80x80").ok());

    let top = footprint(&b, ESP32, &["--at", "30,35"]);
    let bot = footprint(&b, ESP32, &["--at", "30,35", "--side", "bottom"]);
    assert_eq!(top["side"], "top");
    assert_eq!(bot["side"], "bottom");
    assert!(top["side_note"].is_null());
    let note = bot["side_note"].as_str().unwrap_or_default();
    assert!(
        note.contains("MIRRORED") && note.contains("B.Cu"),
        "the bottom-side prediction must say it is mirrored, got: {note:?}"
    );
    assert_ne!(top["pads"], bot["pads"], "a bottom placement IS mirrored now");

    // The mirror is LEFT-RIGHT about the placement origin (`FOOTPRINT::Flip`
    // with `aCentre = GetPosition()`, `FLIP_DIRECTION::LEFT_RIGHT`): y is
    // untouched, x reflects about 30, and every pad moves to the B.* layers.
    let tp = top["pads"].as_array().expect("top pads");
    let bp = bot["pads"].as_array().expect("bottom pads");
    assert_eq!(tp.len(), bp.len());
    // `pads` comes out in the order the board writer SAVES in (pad number, then
    // FP-relative position - `FOOTPRINT::cmp_pads`), and the mirror genuinely
    // reorders same-numbered pads, so pair the two lists by position.
    let mut expect: Vec<(f64, f64)> = tp
        .iter()
        .map(|p| (60.0 - p["at"][0].as_f64().unwrap(), p["at"][1].as_f64().unwrap()))
        .collect();
    let mut actual: Vec<(f64, f64)> = bp
        .iter()
        .map(|p| (p["at"][0].as_f64().unwrap(), p["at"][1].as_f64().unwrap()))
        .collect();
    expect.sort_by(|a, b| a.partial_cmp(b).unwrap());
    actual.sort_by(|a, b| a.partial_cmp(b).unwrap());
    for (m, a) in expect.iter().zip(&actual) {
        assert!(near(m.0, a.0) && near(m.1, a.1), "mirror about x=30: expected {m:?}, got {a:?}");
    }
    for p in bp {
        let layers: Vec<&str> =
            p["layers"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        // A through-hole pad's copper mask is every copper layer (`*.Cu`), which
        // flips to itself; what must never survive is an F.* layer.
        assert!(
            !layers.is_empty() && layers.iter().all(|l| !l.starts_with("F.")),
            "a bottom-side pad keeps no F.* layer: {layers:?}"
        );
    }

    // ...and `place --side bottom` produces exactly that, pad for pad.
    assert!(pcbr_board(&b, "place", &["--ref", "U1", "--at", "30,35", "--side", "bottom"]).ok());
    let got = pcbr_board(&b, "locate", &["--ref", "U1", "--json"]).json();
    assert_eq!(got["side"], "back");
    let gp = got["pads"].as_array().expect("located pads");
    assert_eq!(bp.len(), gp.len());
    for (i, (a, c)) in bp.iter().zip(gp).enumerate() {
        assert!(
            near(a["at"][0].as_f64().unwrap(), c["x"].as_f64().unwrap())
                && near(a["at"][1].as_f64().unwrap(), c["y"].as_f64().unwrap()),
            "pad #{i}: predicted {:?}, locate says ({}, {})",
            a["at"],
            c["x"],
            c["y"]
        );
    }
}

/// A bad `--side` is refused, exactly as `place --side` refuses it.
#[test]
fn footprint_side_is_validated() {
    let b = scratch(&["keepout_probe.net"]);
    assert!(init(&b, "keepout_probe.net", "80x80").ok());
    let fpd = fp_dir();
    let r = pcbr(
        &b,
        &["footprint", "--lib-id", ESP32, "--fp-dir", &fpd, "--side", "left", "--json"],
    );
    assert!(!r.ok(), "--side left must be refused");
    assert!(r.contains("top|bottom"), "refusal must name the valid values: {}", r.out());
}

// ===========================================================================
// R4-03 (second half) — score a CANDIDATE placement without writing the board
// ===========================================================================

/// atmega328p's ask: "`place-check` should be able to score a *candidate*
/// placement JSON without writing the board." Before this, evaluating a
/// floorplan meant committing it — `place`, `place-check`, `place` back — which
/// on a routed board the copper contract refuses outright.
///
/// The candidate must be scored as if committed (same overlaps, same numbers)
/// and the board file must be byte-identical afterwards.
#[test]
fn place_check_scores_a_candidate_without_touching_the_board() {
    let b = scratch(&["keepout_probe.net"]);
    assert!(init(&b, "keepout_probe.net", "80x80").ok());

    // A clean baseline: module in one corner, the two passives well away.
    for (r, at) in [("U1", "25,25"), ("R1", "60,60"), ("R2", "65,60")] {
        assert!(pcbr_board(&b, "place", &["--ref", r, "--at", at]).ok());
    }
    let base = pcbr_board(&b, "place-check", &["--json"]).json();
    assert_eq!(
        base["overlaps"].as_array().map(|a| a.len()),
        Some(0),
        "baseline should be clean: {}",
        base["overlaps"]
    );
    assert!(base["candidate"].is_null(), "no candidate given ⇒ no candidate block");

    let before = b.text();

    // --- the probe: drop R1 right on top of the module ---
    let cand =
        pcbr_board(&b, "place-check", &["--ref", "R1", "--at", "25,25", "--json"]).json();
    assert_eq!(b.text(), before, "place-check --ref/--at must NOT write the board");
    let c = &cand["candidate"];
    assert!(!c.is_null(), "a scored candidate must be reported as such");
    assert_eq!(c["written"], false);
    assert_eq!(c["moves"][0]["ref"], "R1");
    assert_eq!(c["moves"][0]["to"]["x"].as_f64(), Some(25.0));
    let n = cand["overlaps"].as_array().map(|a| a.len()).unwrap_or(0);
    assert!(n > 0, "R1 on top of U1 must collide; got {}", cand["overlaps"]);

    // --- and the score must be the score the committed board would get ---
    assert!(pcbr_board(&b, "place", &["--ref", "R1", "--at", "25,25"]).ok());
    let real = pcbr_board(&b, "place-check", &["--json"]).json();
    assert_eq!(
        real["overlaps"], cand["overlaps"],
        "a scored candidate must equal the committed result"
    );
    assert!(
        near(
            real["ratsnest_len_mm"].as_f64().unwrap(),
            cand["ratsnest_len_mm"].as_f64().unwrap()
        ),
        "ratsnest: candidate {} vs committed {}",
        cand["ratsnest_len_mm"],
        real["ratsnest_len_mm"],
    );
}

/// The batch form: the same `--from FILE.json` `place` takes, scored without
/// writing — a whole floorplan evaluated in one call.
#[test]
fn place_check_scores_a_candidate_floorplan_file() {
    let b = scratch(&["keepout_probe.net"]);
    assert!(init(&b, "keepout_probe.net", "80x80").ok());
    for (r, at) in [("U1", "25,25"), ("R1", "60,60"), ("R2", "65,60")] {
        assert!(pcbr_board(&b, "place", &["--ref", r, "--at", at]).ok());
    }
    let before = b.text();

    let plan = b.dir().join("cand.json");
    std::fs::write(
        &plan,
        r#"[{"ref":"R1","x":60.0,"y":20.0},{"ref":"R2","x":61.0,"y":20.0,"rot":90}]"#,
    )
    .unwrap();

    let out = pcbr_board(&b, "place-check", &["--from", "cand.json", "--json"]).json();
    assert_eq!(b.text(), before, "place-check --from must NOT write the board");
    let moves = out["candidate"]["moves"].as_array().expect("candidate moves");
    assert_eq!(moves.len(), 2);
    assert_eq!(moves[1]["ref"], "R2");
    assert!(near(moves[1]["to"]["rot"].as_f64().unwrap(), 90.0));
    assert_eq!(out["candidate"]["from"], "cand.json");

    // Committing the very same file must reproduce the scored result.
    assert!(pcbr_board(&b, "place", &["--from", "cand.json"]).ok());
    let real = pcbr_board(&b, "place-check", &["--json"]).json();
    assert_eq!(real["overlaps"], out["overlaps"]);
    assert_eq!(real["offboard"], out["offboard"]);
}

/// The two candidate forms contradict each other; say so rather than guessing.
#[test]
fn place_check_refuses_both_candidate_forms_at_once() {
    let b = scratch(&["keepout_probe.net"]);
    assert!(init(&b, "keepout_probe.net", "80x80").ok());
    std::fs::write(b.dir().join("cand.json"), r#"[{"ref":"R1","x":10.0,"y":10.0}]"#).unwrap();
    let r = pcbr_board(
        &b,
        "place-check",
        &["--from", "cand.json", "--ref", "R1", "--at", "10,10"],
    );
    assert!(!r.ok(), "--from and --ref/--at together must be refused");
    assert!(r.contains("pass one"), "{}", r.out());
}

// ===========================================================================
// R4-04 — a bounding box is not a shape
// ===========================================================================

/// trailcam's 15 minutes: the ESP32 module's `courtyard_mm` is its BOUNDING
/// BOX. Whether the courtyard is a solid rectangle or a T decides whether a
/// decoupling cap may sit next to the VDD pin, and nothing in the CLI said
/// which — so the agent probed it with three throwaway `place` calls plus
/// `place-check`.
///
/// `ESP32-C3-WROOM-02`'s courtyard is a T: a full-width band at the antenna end
/// (28.5 mm) and a 19.5 mm body below it. That is 83 % of the 28.5 x 25.5 box,
/// and the missing 17 % is exactly the free space the agent was hunting for.
#[test]
fn a_modules_t_shaped_courtyard_is_reported_as_a_polygon_not_a_box() {
    let b = scratch(&["keepout_probe.net"]);
    assert!(init(&b, "keepout_probe.net", "80x80").ok());

    let fp = footprint(&b, ESP32, &[]);

    // The old answer, still there.
    let bb = fp["courtyard_mm"].as_array().expect("courtyard bbox");
    let (w, h) = (
        bb[2].as_f64().unwrap() - bb[0].as_f64().unwrap(),
        bb[3].as_f64().unwrap() - bb[1].as_f64().unwrap(),
    );
    assert!(near(w, 28.5) && near(h, 25.5), "courtyard box {w} x {h}");

    // The new answer: that box is NOT the shape.
    assert_eq!(
        fp["courtyard_is_bbox"], false,
        "the ESP32 module's courtyard is a T, not a rectangle"
    );
    assert_eq!(fp["courtyard_side"], "front");
    let pts = fp["courtyard_points_mm"].as_array().expect("courtyard_points_mm");
    assert_eq!(pts.len(), 8, "a T has 8 vertices, got {pts:?}");
    let fill = fp["courtyard_fill_pct"].as_f64().expect("courtyard_fill_pct");
    assert!(
        (80.0..86.0).contains(&fill),
        "the T fills ~83 % of its box, got {fill} %"
    );
    assert!(fp["courtyard_area_mm2"].as_f64().unwrap() < w * h);

    // The notch is real and locatable: the courtyard's narrow part is 19.5 mm
    // wide, so some vertices sit at ±9.75 while the box reaches ±14.25.
    let xs: Vec<f64> = pts.iter().map(|p| p[0].as_f64().unwrap()).collect();
    assert!(
        xs.iter().any(|x| within(x.abs(), 9.75, CRTYD_EPS))
            && xs.iter().any(|x| within(x.abs(), 14.25, CRTYD_EPS)),
        "the outline must show BOTH widths (19.5 and 28.5 mm), got {xs:?}"
    );

    // Contrast: a part whose courtyard really is a rectangle says so, so the
    // flag is informative in both directions.
    let r = footprint(&b, R0603, &[]);
    assert_eq!(r["courtyard_is_bbox"], true, "an 0603's courtyard IS its box");
    assert!(near(r["courtyard_fill_pct"].as_f64().unwrap(), 100.0));
    assert_eq!(r["courtyard_points_mm"].as_array().map(|a| a.len()), Some(4));
}

/// The courtyard polygon must travel with the part: `--at`/`--rot` give it in
/// board coordinates, which is the only form a floorplanner can use.
#[test]
fn the_courtyard_polygon_follows_at_and_rot() {
    let b = scratch(&["keepout_probe.net"]);
    assert!(init(&b, "keepout_probe.net", "80x80").ok());

    let rel = footprint(&b, ESP32, &[]);
    let abs = footprint(&b, ESP32, &["--at", "40,40"]);
    let rp = rel["courtyard_points_mm"].as_array().unwrap();
    let ap = abs["courtyard_points_mm"].as_array().unwrap();
    assert_eq!(rp.len(), ap.len());
    for (r, a) in rp.iter().zip(ap) {
        assert!(
            near(r[0].as_f64().unwrap() + 40.0, a[0].as_f64().unwrap())
                && near(r[1].as_f64().unwrap() + 40.0, a[1].as_f64().unwrap()),
            "courtyard vertex {r} + (40,40) != {a}"
        );
    }

    // Rotating 90° swaps the T's axis; the polygon must reflect that, and its
    // bbox must match the (independently computed) courtyard_mm.
    let rot = footprint(&b, ESP32, &["--rot", "90"]);
    let bb = rot["courtyard_mm"].as_array().unwrap();
    let pts = rot["courtyard_points_mm"].as_array().unwrap();
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in pts {
        let (x, y) = (p[0].as_f64().unwrap(), p[1].as_f64().unwrap());
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    assert!(
        within(x0, bb[0].as_f64().unwrap(), CRTYD_EPS)
            && within(y0, bb[1].as_f64().unwrap(), CRTYD_EPS)
            && within(x1, bb[2].as_f64().unwrap(), CRTYD_EPS)
            && within(y1, bb[3].as_f64().unwrap(), CRTYD_EPS),
        "rotated polygon bbox ({x0},{y0})-({x1},{y1}) != courtyard_mm {bb:?}"
    );
    // 28.5 x 25.5 turned 90° is 25.5 x 28.5 (less the 5 µm shrink on EACH
    // side, so 2 * CRTYD_EPS of slack on a span).
    assert!(
        within(x1 - x0, 25.5, 2.0 * CRTYD_EPS) && within(y1 - y0, 28.5, 2.0 * CRTYD_EPS),
        "rotated courtyard polygon is {} x {} mm",
        x1 - x0,
        y1 - y0
    );
}

/// pdtrigger's 25 minutes: "deciding which way the USB-C connector's opening
/// faces is only answerable from the F.Fab body drawing" — so the agent read
/// the `.kicad_mod` directly, **despite the help telling it not to**. When a
/// tool's help forbids the only route to an answer, that is the tool's problem.
///
/// The three graphic layers of a USB-C receptacle say three different things
/// and used to be summed into one `bbox_mm`. Now each is reported separately,
/// which is what makes the orientation question answerable through the CLI.
#[test]
fn graphics_are_reported_per_layer_so_a_connectors_body_is_visible() {
    let b = scratch(&["keepout_probe.net"]);
    assert!(init(&b, "keepout_probe.net", "80x80").ok());

    let fp = footprint(&b, USB_C, &[]);
    let by = fp["graphics_by_layer"].as_object().expect("graphics_by_layer");

    // The F.Fab BODY outline — the drawing that answers "which way does it
    // face" — is its own row, not folded into the overall bbox.
    let fab = by.get("F.Fab").expect("F.Fab row");
    assert_eq!(fab["shapes"].as_u64(), Some(4), "the body outline is 4 segments");
    let fb = fab["bbox_mm"].as_array().unwrap();
    assert!(
        near(fb[0].as_f64().unwrap(), -4.47)
            && near(fb[1].as_f64().unwrap(), -3.65)
            && near(fb[2].as_f64().unwrap(), 4.47)
            && near(fb[3].as_f64().unwrap(), 3.65),
        "F.Fab body bbox {fb:?}"
    );

    // …and it is NOT the courtyard, which reaches 1.62 mm further on one side
    // only. Reporting one merged box could never have shown that.
    let crt = by.get("F.CrtYd").expect("F.CrtYd row");
    let cb = crt["bbox_mm"].as_array().unwrap();
    assert!(
        near(cb[1].as_f64().unwrap(), -5.27) && near(cb[3].as_f64().unwrap(), 4.15),
        "F.CrtYd bbox {cb:?} — the asymmetry is the orientation cue"
    );
    assert_ne!(fab["bbox_mm"], crt["bbox_mm"]);
    assert!(by.contains_key("F.SilkS"), "silk must be its own row too: {by:?}");
    // Bounded: one row per drawn layer, whatever the part.
    assert!(by.len() <= 8, "graphics_by_layer must stay small, got {} rows", by.len());

    // And in BOARD coordinates, which is where the decision is actually made:
    // at rot 270 the body's long axis runs along y.
    let placed = footprint(&b, USB_C, &["--at", "20,10", "--rot", "270"]);
    let pb = placed["graphics_by_layer"]["F.Fab"]["bbox_mm"].as_array().unwrap();
    assert!(
        near(pb[0].as_f64().unwrap(), 20.0 - 3.65)
            && near(pb[2].as_f64().unwrap(), 20.0 + 3.65)
            && near(pb[1].as_f64().unwrap(), 10.0 - 4.47)
            && near(pb[3].as_f64().unwrap(), 10.0 + 4.47),
        "placed F.Fab bbox {pb:?}"
    );
}

/// The per-shape view is opt-in, because a large module has hundreds of
/// segments and an agent's context is finite. `--graphics F.Fab` gives the four
/// segments of the body outline with their endpoints — enough to reconstruct a
/// non-rectangular body that a bbox cannot describe.
#[test]
fn graphics_layer_detail_is_opt_in_and_lists_real_segments() {
    let b = scratch(&["keepout_probe.net"]);
    assert!(init(&b, "keepout_probe.net", "80x80").ok());

    let plain = footprint(&b, USB_C, &[]);
    assert!(plain["graphics"].is_null(), "no --graphics ⇒ no per-shape dump");

    let d = footprint(&b, USB_C, &["--graphics", "F.Fab"]);
    let shapes = d["graphics"]["shapes"].as_array().expect("graphics.shapes");
    assert_eq!(shapes.len(), 4);
    assert!(shapes.iter().all(|s| s["layer"] == "F.Fab" && s["kind"] == "segment"));
    assert!(
        shapes.iter().any(|s| near(s["start_mm"][0].as_f64().unwrap(), -4.47)
            && near(s["start_mm"][1].as_f64().unwrap(), -3.65)),
        "the body's top-left corner segment must be listed: {shapes:?}"
    );
    assert_eq!(d["graphics"]["omitted"].as_u64(), Some(0));

    // `all` reaches every layer.
    let a = footprint(&b, USB_C, &["--graphics", "all"]);
    assert_eq!(a["graphics"]["shapes"].as_array().map(|s| s.len()), Some(13));
}

/// The text form has to carry the same news — an agent that did not pass
/// `--json` must not be told a T is a rectangle.
#[test]
fn text_output_says_whether_the_courtyard_is_a_rectangle() {
    let b = scratch(&["keepout_probe.net"]);
    assert!(init(&b, "keepout_probe.net", "80x80").ok());
    let fpd = fp_dir();

    let t = pcbr(&b, &["footprint", "--lib-id", ESP32, "--fp-dir", &fpd]);
    assert!(t.ok(), "{}", t.out());
    assert!(
        t.contains("NOT a rectangle"),
        "the T-shaped courtyard must be called out in text: {}",
        t.stdout
    );
    assert!(t.contains("graphics  F.CrtYd"), "per-layer graphics in text: {}", t.stdout);

    let r = pcbr(&b, &["footprint", "--lib-id", R0603, "--fp-dir", &fpd]);
    assert!(r.ok(), "{}", r.out());
    assert!(r.contains("a plain RECTANGLE"), "{}", r.stdout);
}

// ===========================================================================
// R4-05 (placement-time half) — a keepout the agent can still act on
// ===========================================================================

/// `place-check` has always reported `stranded_keepouts` — a keepout left at
/// its library-local position — but said nothing about a CORRECTLY placed one.
/// That is the case that costs time: trailcam's `RF_Module:ESP32-WROOM-32`
/// drops a 48 x 21 mm no-copper region on the board, 21 % of its area, and the
/// agent found out by seeing a void in a render after routing. At
/// `place-check` time the part can still be moved.
///
/// The fixture module carries a 28 x 11 mm antenna keep-out on every copper
/// layer, forbidding all five classes.
#[test]
fn place_check_surfaces_a_placed_footprints_keepout() {
    let b = scratch(&["keepout_probe.net"]);
    assert!(init(&b, "keepout_probe.net", "80x80").ok());
    assert!(pcbr_board(&b, "place", &["--ref", "U1", "--at", "25,25"]).ok());

    let v = pcbr_board(&b, "place-check", &["--json"]).json();
    let ks = v["keepouts"].as_array().expect("place-check must report keepouts");
    assert_eq!(ks.len(), 1, "the module's antenna keep-out: {ks:?}");
    let k = &ks[0];
    assert_eq!(k["ref"], "U1", "the row must name the part that carries it");
    assert!(
        near(k["size_mm"][0].as_f64().unwrap(), 28.0)
            && near(k["size_mm"][1].as_f64().unwrap(), 11.0),
        "keep-out size {k}"
    );
    // It sits on the board, where the part is — not at the library origin.
    let bb = k["bbox_mm"].as_array().unwrap();
    assert!(
        near(bb[0].as_f64().unwrap(), 11.0) && near(bb[2].as_f64().unwrap(), 39.0),
        "keep-out must be at the PART's position: {bb:?}"
    );
    assert!(near(k["area_mm2"].as_f64().unwrap(), 308.0), "{k}");
    // 308 / (80 * 80) = 4.8 % of the board — the number that says "this
    // matters" without the agent computing it.
    assert!(near(k["board_area_pct"].as_f64().unwrap(), 4.813), "{k}");
    let forbids: Vec<&str> =
        k["forbids"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert_eq!(forbids, ["tracks", "vias", "pads", "copperpour", "footprints"]);
    // The 32-copper-layer library declaration is intersected with the board's
    // ENABLED layers, so a 2-layer board reads two names, not thirty-two.
    let layers: Vec<&str> =
        k["layers"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert_eq!(layers, ["F.Cu", "B.Cu"], "layers must be the board's, not the library's");
    // Correctly placed ⇒ NOT stranded. The two fields answer different
    // questions and must not be confused.
    assert_eq!(v["stranded_keepouts"].as_array().map(|a| a.len()), Some(0));

    // The text form says it too, with the percentage.
    let t = pcbr_board(&b, "place-check", &[]);
    assert!(
        t.contains("KEEPOUT / rule area(s)") && t.contains("4.8% of the board"),
        "{}",
        t.out()
    );
}

/// …and a CANDIDATE move takes its keep-out with it, so "where would the
/// no-copper region land if I moved this module?" is answerable without
/// writing the board. That is the whole point of asking before committing.
#[test]
fn a_candidate_move_carries_the_parts_keepout() {
    let b = scratch(&["keepout_probe.net"]);
    assert!(init(&b, "keepout_probe.net", "80x80").ok());
    assert!(pcbr_board(&b, "place", &["--ref", "U1", "--at", "25,25"]).ok());
    let before = b.text();

    let v = pcbr_board(&b, "place-check", &["--ref", "U1", "--at", "55,50", "--json"]).json();
    assert_eq!(b.text(), before, "still a read-only probe");
    let bb = v["keepouts"][0]["bbox_mm"].as_array().unwrap();
    assert!(
        near(bb[0].as_f64().unwrap(), 41.0) && near(bb[2].as_f64().unwrap(), 69.0),
        "the keep-out must follow the candidate placement: {bb:?}"
    );
}
