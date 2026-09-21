//! Round-6 group M1: **`place --side bottom` produced an electrically wrong
//! board, silently.**
//!
//! | finding | what was wrong |
//! |---------|----------------|
//! | R6-M1 | `place --side bottom` was a LAYER-FLAG flip only. `locate` reported `side: "back"` for a part whose pads were still on F.Cu; `netcheck` agreed with the netlist because connectivity is computed from those pads; nothing warned. |
//!
//! The fix ports `FOOTPRINT::Flip` (`pcbnew/footprint.cpp:2981`) and the child
//! `Flip()`s it calls (`PAD::Flip` `pad.cpp:1480`, `PADSTACK::FlipLayers`
//! `padstack.cpp:1497`, `PCB_TEXT::Flip` `pcb_text.cpp:478`, `PCB_SHAPE::Flip`
//! `pcb_shape.cpp:629`, `ZONE::Flip` `zone.cpp:1191`), wired into `place --side`
//! exactly as `FOOTPRINT::SetLayerAndFlip` (`footprint.cpp:2972`) wires it:
//! mirror about the footprint's OWN position, `FLIP_DIRECTION::LEFT_RIGHT`,
//! and only when the side really changes.
//!
//! The decisive assertion in here is ELECTRICAL, not cosmetic: a part placed on
//! the bottom must report BACK copper for its pads, a track from one of those
//! pads must land on B.Cu, and `netcheck` must still agree with the netlist.
//!
//! These assert the FIXED behaviour, so they run by default and fail on the
//! pre-fix `pcbr` (`PCBR_BIN=/path/to/old/pcbr cargo test -p pcbr --test
//! section_34_bottom_side`).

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

fn locate(b: &Board, refdes: &str) -> Value {
    let r = pcbr_board(b, "locate", &["--ref", refdes, "--json"]);
    assert!(r.ok(), "locate --ref {refdes} failed: {}", r.out());
    r.json()
}

/// Every layer `locate` reports for every pad of `refdes`, flattened.
fn pad_layers(v: &Value) -> Vec<String> {
    v["pads"]
        .as_array()
        .expect("pads")
        .iter()
        .flat_map(|p| p["layers"].as_array().expect("layers").clone())
        .filter_map(|l| l.as_str().map(str::to_string))
        .collect()
}

// ===========================================================================
// THE ELECTRICAL CONTRACT
// ===========================================================================

/// **The whole point of this section.**
///
/// Place a part on the bottom and its COPPER must be on the bottom. Before the
/// fix `locate` answered `side: "back"` while every pad's `layer` still read
/// `F.Cu` — a board whose parts are soldered to a layer that has no copper for
/// them, with no diagnostic anywhere. `status`, `netcheck` and `drc` all agreed
/// it was fine, because they read the pad layer set that was never flipped.
#[test]
fn place_side_bottom_puts_the_pads_on_back_copper() {
    let b = scratch(&["two_0603.net"]);
    assert!(init(&b, "two_0603.net", "40x40").ok());

    let before = locate(&b, "R1");
    assert_eq!(before["side"], "front");
    for p in before["pads"].as_array().unwrap() {
        assert_eq!(p["layer"], "F.Cu", "baseline: a top-side pad is on F.Cu");
    }

    let r = pcbr_board(&b, "place", &["--ref", "R1", "--at", "15,20", "--side", "bottom"]);
    assert!(r.ok(), "place --side bottom failed: {}", r.out());

    let after = locate(&b, "R1");
    assert_eq!(after["side"], "back", "the part reports the back side");

    // THE assertion. Not "the flag says back" — "the copper IS on the back".
    for p in after["pads"].as_array().unwrap() {
        assert_eq!(
            p["layer"], "B.Cu",
            "pad {} of a BOTTOM-side part must be on B.Cu, not {}. A `--side bottom` that \
             only sets the layer flag makes an electrically wrong board.",
            p["pin"], p["layer"],
        );
    }

    // …and nothing of the pad is left on the front: mask and paste follow the
    // copper (`PADSTACK::FlipLayers` swaps the mask props, the layer set flips
    // wholesale).
    let layers = pad_layers(&after);
    assert!(!layers.is_empty());
    assert!(
        layers.iter().all(|l| l.starts_with("B.")),
        "no F.* layer may survive on a flipped pad: {layers:?}"
    );
    assert!(layers.iter().any(|l| l == "B.Mask"), "solder mask flips too: {layers:?}");
    assert!(layers.iter().any(|l| l == "B.Paste"), "solder paste flips too: {layers:?}");
}

/// `--side bottom` is a MIRROR, not just a relabelling: the part's geometry is
/// reflected left-right about the placement origin, exactly as
/// `FOOTPRINT::SetLayerAndFlip` does it (`Flip( GetPosition(),
/// FLIP_DIRECTION::LEFT_RIGHT )`, `footprint.cpp:2972`).
///
/// A 0603 has pin 1 at x-0.825 and pin 2 at x+0.825 from the origin. On the
/// bottom they swap sides, because that is what the part looks like seen
/// through the board — an agent that routes to "pin 1, on the left" without the
/// mirror routes to the wrong pad.
#[test]
fn place_side_bottom_mirrors_the_geometry_about_the_placement_origin() {
    let b = scratch(&["two_0603.net"]);
    assert!(init(&b, "two_0603.net", "40x40").ok());

    assert!(pcbr_board(&b, "place", &["--ref", "R1", "--at", "15,20"]).ok());
    let top = locate(&b, "R1");
    assert!(pcbr_board(&b, "place", &["--ref", "R1", "--at", "15,20", "--side", "bottom"]).ok());
    let bot = locate(&b, "R1");

    let find = |v: &Value, pin: &str| -> (f64, f64) {
        let p = v["pads"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pin"] == pin)
            .unwrap_or_else(|| panic!("pad {pin}"));
        (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap())
    };

    for pin in ["1", "2"] {
        let (tx, ty) = find(&top, pin);
        let (bx, by) = find(&bot, pin);
        assert!(
            near(bx, 30.0 - tx) && near(by, ty),
            "pin {pin}: a LEFT-RIGHT mirror about x=15 sends ({tx},{ty}) to ({}, {ty}), \
             got ({bx},{by})",
            30.0 - tx
        );
    }

    // The orientation follows KiCad's flip arithmetic: `Flip` negates the
    // orientation and then rotates 180° for a LEFT_RIGHT flip, i.e. 180 - old.
    assert!(
        near(bot["rotation"].as_f64().unwrap(), 180.0),
        "a rot-0 part flipped left-right reads 180°, got {}",
        bot["rotation"]
    );

    // Graphics follow the part: silk / fab / courtyard move to the B.* layers.
    assert!(pcbr_board(&b, "place", &["--ref", "R2", "--at", "25,20", "--side", "bottom"]).ok());
    let text = std::fs::read_to_string(&b.path).expect("read board");
    for front in ["(layer \"F.SilkS\")", "(layer \"F.Fab\")", "(layer \"F.CrtYd\")"] {
        assert!(
            !text.contains(front),
            "both parts are on the bottom, so no footprint graphic may still be on {front}"
        );
    }
    for back in ["(layer \"B.SilkS\")", "(layer \"B.Fab\")", "(layer \"B.CrtYd\")"] {
        assert!(text.contains(back), "the flipped graphics must land on {back}");
    }
}

/// A bottom-side part must be ROUTABLE on the bottom, and the netlist check
/// must still pass afterwards. This is criterion 2 of the brief: it is the
/// difference between "the pads say B.Cu" and "the board actually works".
#[test]
fn a_bottom_side_part_routes_on_back_copper_and_netcheck_still_agrees() {
    let b = scratch(&["two_0603.net"]);
    assert!(init(&b, "two_0603.net", "40x40").ok());

    for (r, at) in [("R1", "15,20"), ("R2", "25,20")] {
        let run = pcbr_board(&b, "place", &["--ref", r, "--at", at, "--side", "bottom"]);
        assert!(run.ok(), "place {r} --side bottom: {}", run.out());
    }

    // Both nets route B.Cu-to-B.Cu with no layer change at all: the router sees
    // the pads where they really are. On the pre-fix binary the pads are on
    // F.Cu, so `--layer B.Cu` cannot start from them.
    for (from, to) in [("R1.1", "R2.1"), ("R1.2", "R2.2")] {
        let run = pcbr_board(&b, "route", &["--from", from, "--to", to, "--layer", "B.Cu", "--json"]);
        assert!(run.ok(), "route {from} -> {to} on B.Cu: {}", run.out());
        let v = run.json();
        assert_eq!(v["status"], "connected", "route {from} -> {to}: {}", run.out());
        assert_eq!(
            v["layer"], "B.Cu",
            "a track between two BOTTOM pads belongs on B.Cu, not {}",
            v["layer"]
        );
        assert_eq!(v["vias"].as_i64(), Some(0), "no layer change should be needed");
    }

    // The copper really is on B.Cu in the file, not merely reported as such.
    let text = std::fs::read_to_string(&b.path).expect("read board");
    let segs: Vec<&str> = text.split("(segment").skip(1).collect();
    assert!(!segs.is_empty(), "routing wrote segments");
    for s in &segs {
        let head = &s[..s.len().min(400)];
        assert!(
            head.contains("(layer \"B.Cu\")"),
            "every segment of this board is on B.Cu; got:\n{head}"
        );
    }

    // Connectivity and the netlist still agree.
    let (r, total) = routed(&b);
    assert_eq!((r, total), (2, 2), "both nets routed");
    let nc = pcbr_board(&b, "netcheck", &["--net", "two_0603.net", "--json"]);
    assert!(nc.ok(), "netcheck: {}", nc.out());
    let v = nc.json();
    assert_eq!(v["ok"], true, "netcheck must still agree with the netlist: {v}");
    assert_eq!(v["mismatches"].as_array().map(|a| a.len()), Some(0));
    assert_eq!(conflicts_count(&b), 0, "no copper conflicts");
}

/// `place --side top` on a bottom part flips it back, EXACTLY — the flip is its
/// own inverse. And `--side` naming the side a part is already on is a no-op:
/// `FOOTPRINT::SetLayerAndFlip` only flips `if( aLayer != GetLayer() )`
/// (`footprint.cpp:2975`), so repeated `place --side bottom` calls cannot
/// ratchet a part back and forth.
#[test]
fn the_flip_is_its_own_inverse_and_is_idempotent() {
    let b = scratch(&["two_0603.net"]);
    assert!(init(&b, "two_0603.net", "40x40").ok());

    assert!(pcbr_board(&b, "place", &["--ref", "R1", "--at", "15,20"]).ok());
    let before = locate(&b, "R1");

    let down = pcbr_board(&b, "place", &["--ref", "R1", "--at", "15,20", "--side", "bottom", "--json"]);
    assert!(down.ok(), "{}", down.out());
    assert_eq!(down.json()["moved"][0]["flipped"], true, "the side changed, so it flipped");

    // Asking for bottom again changes nothing.
    let again =
        pcbr_board(&b, "place", &["--ref", "R1", "--at", "15,20", "--side", "bottom", "--json"]);
    assert!(again.ok(), "{}", again.out());
    assert_eq!(
        again.json()["moved"][0]["flipped"],
        false,
        "already on the bottom: no second flip"
    );
    let still = locate(&b, "R1");
    assert_eq!(still["side"], "back");

    // Back to the top, and everything is where it started.
    assert!(pcbr_board(&b, "place", &["--ref", "R1", "--at", "15,20", "--side", "top"]).ok());
    let after = locate(&b, "R1");
    assert_eq!(after["side"], "front");
    assert!(near(
        after["rotation"].as_f64().unwrap(),
        before["rotation"].as_f64().unwrap()
    ));
    assert_eq!(
        before["pads"], after["pads"],
        "bottom-then-top must restore the part exactly"
    );
}

/// Where the port cannot mirror faithfully, `place` REFUSES rather than fall
/// back to the old flag-only flip. `refused_cannot_flip` keeps the same JSON
/// shape as the copper contract's refusal (`moved: []`, `count: 0`, `atomic`),
/// exits 2 and writes nothing.
///
/// The trigger used here is a footprint carrying a `(dimension …)` child, which
/// pcbr's footprint transform does not move at all — the one class of child
/// that would be left behind by a mirror.
#[test]
fn place_side_bottom_refuses_a_footprint_it_cannot_mirror() {
    let b = scratch(&["two_0603.net"]);

    // A private footprint library: the stock 0603 plus an untransformable child.
    let lib = b.dir().join("fp").join("Resistor_SMD.pretty");
    std::fs::create_dir_all(&lib).expect("mkdir lib");
    let src = fixtures_dir()
        .join("footprints/Resistor_SMD.pretty/R_0603_1608Metric.kicad_mod");
    let mut text = std::fs::read_to_string(&src).expect("read 0603");
    let cut = text.rfind(')').expect("closing paren");
    text.truncate(cut);
    text.push_str(
        "\t(dimension\n\t\t(type aligned)\n\t\t(layer \"Dwgs.User\")\n\t\t(pts (xy -0.8 -1.0) \
         (xy 0.8 -1.0))\n\t\t(height 1.0)\n\t\t(gr_text \"1.6 mm\" (at 0 -1.8 0) (layer \
         \"Dwgs.User\") (effects (font (size 1 1) (thickness 0.15))))\n\t\t(format (prefix \"\") \
         (suffix \"\") (units 3) (units_format 1) (precision 4))\n\t\t(style (thickness 0.15) \
         (arrow_length 1.27) (text_position_mode 0))\n\t)\n)\n",
    );
    std::fs::write(lib.join("R_0603_1608Metric.kicad_mod"), text).expect("write 0603");

    let fpd = b.dir().join("fp").to_string_lossy().into_owned();
    let r = pcbr(
        &b,
        &["init", "--net", "two_0603.net", "--fp-dir", &fpd, "--outline", "40x40", "--out", BOARD],
    );
    assert!(r.ok(), "init: {}", r.out());

    // A plain move is unaffected — only the SIDE change is refused.
    assert!(pcbr_board(&b, "place", &["--ref", "R1", "--at", "15,20"]).ok());
    let baseline = std::fs::read_to_string(&b.path).expect("read board");

    let bad = pcbr_board(&b, "place", &["--ref", "R1", "--at", "18,20", "--side", "bottom", "--json"]);
    assert_eq!(bad.status, 2, "a refusal exits 2: {}", bad.out());
    let v = bad.json();
    assert_eq!(v["status"], "refused_cannot_flip");
    assert_eq!(v["moved"].as_array().map(|a| a.len()), Some(0));
    assert_eq!(v["count"].as_i64(), Some(0));
    assert_eq!(v["refused_refs"][0], "R1");
    let reasons = v["unflippable"][0]["reasons"].to_string();
    assert!(reasons.contains("dimension"), "the refusal names what it cannot mirror: {reasons}");

    // Nothing written: a refusal must not leave a half-flipped part behind.
    assert_eq!(
        std::fs::read_to_string(&b.path).expect("read board"),
        baseline,
        "a refused --side must write nothing"
    );

    // The plain-text refusal says the same thing.
    let plain = pcbr_board(&b, "place", &["--ref", "R1", "--at", "18,20", "--side", "bottom"]);
    assert_eq!(plain.status, 2);
    assert!(
        plain.contains("Nothing was written") && plain.contains("dimension"),
        "refusal text: {}",
        plain.out()
    );
}

/// `footprint --at … --side bottom` predicts the flip `place` performs — pads,
/// pad LAYERS and the post-flip rotation — so an agent can decide a bottom-side
/// placement without committing it. Round 5 added the flag; round 6 made both
/// sides of it real, and this pins that they agree.
#[test]
fn footprint_side_bottom_predicts_exactly_what_place_produces() {
    let b = scratch(&["two_0603.net"]);
    assert!(init(&b, "two_0603.net", "40x40").ok());
    let fpd = fp_dir();

    let pred = {
        let r = pcbr(
            &b,
            &[
                "footprint",
                "--lib-id",
                "Resistor_SMD:R_0603_1608Metric",
                "--fp-dir",
                &fpd,
                "--at",
                "15,20",
                "--side",
                "bottom",
                "--json",
            ],
        );
        assert!(r.ok(), "footprint --side bottom: {}", r.out());
        r.json()
    };
    assert_eq!(pred["side"], "bottom");
    assert!(near(pred["rot"].as_f64().unwrap(), 180.0), "post-flip rotation: {}", pred["rot"]);
    assert!(
        pred["place_command"].as_str().unwrap_or_default().contains("--side bottom"),
        "the command it hands back must carry --side: {}",
        pred["place_command"]
    );

    assert!(pcbr_board(&b, "place", &["--ref", "R1", "--at", "15,20", "--side", "bottom"]).ok());
    let got = locate(&b, "R1");

    let pp = pred["pads"].as_array().expect("predicted pads");
    let gp = got["pads"].as_array().expect("located pads");
    assert_eq!(pp.len(), gp.len());
    for (i, (a, c)) in pp.iter().zip(gp).enumerate() {
        assert_eq!(a["pin"], c["pin"], "pad #{i} identity");
        assert!(
            near(a["at"][0].as_f64().unwrap(), c["x"].as_f64().unwrap())
                && near(a["at"][1].as_f64().unwrap(), c["y"].as_f64().unwrap()),
            "pad #{i}: predicted {:?}, locate says ({}, {})",
            a["at"],
            c["x"],
            c["y"]
        );
        let predicted: Vec<&str> =
            a["layers"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        let actual: Vec<&str> =
            c["layers"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        assert_eq!(predicted, actual, "pad #{i} layers");
        assert!(predicted.contains(&"B.Cu"), "pad #{i} predicted on back copper: {predicted:?}");
    }
    assert!(near(
        pred["rot"].as_f64().unwrap(),
        got["rotation"].as_f64().unwrap()
    ));
}
