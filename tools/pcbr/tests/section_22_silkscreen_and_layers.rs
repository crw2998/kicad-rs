//! Regression tests — J5 "the board can be visually inspected"
//! (round-3 findings R3-25, R3-07, R3-45, R3-17).
//!
//! The common thread: the pictures `pcbr` produced did not show the board.
//! `render --refs` synthesised a refdes label above pad 0 instead of drawing
//! the stored field, so an agent could move a reference with `pcbr text` and
//! see NOTHING change; there was no silkscreen layer in `render` or
//! `render-gerber` at all; `render` defaulted to F.Cu+B.Cu and
//! `render-gerber` to a hard-coded {F_Cu, B_Cu, Edge_Cuts}, so on a 4-layer
//! board half the copper was missing from both — and `render-gerber` reported
//! `empty_layers: []` while omitting inner layers that had thousands of draw
//! items. And a footprint's own silk GRAPHICS could not be touched at all.
//!
//! These assert the FIXED behaviour, so they run by default and fail on the
//! pre-J5 binary.

mod common;
use common::*;

/// The board position at which the renderer drew the label `refdes`.
///
/// Written so it measures BOTH renderers: the fixed one emits the real stroked
/// glyphs inside `<g class="refdes" data-ref="…">` (the answer is the centre of
/// those strokes), the pre-J5 one emitted a synthetic
/// `<text x=… y=…>refdes</text>`. Either way the question is the same — "where
/// on the board did this picture put R1?" — so the test fails on the old binary
/// with a real coordinate, not with "attribute missing".
fn drawn_label_pos(svg: &str, refdes: &str) -> (f64, f64) {
    let open = format!(r#"<g class="refdes" data-ref="{refdes}""#);
    if let Some(start) = svg.find(&open) {
        let rest = &svg[start + open.len()..];
        let body = &rest[..rest.find("</g>").expect("refdes group is closed")];
        let mut pts: Vec<(f64, f64)> = Vec::new();
        for (xa, ya) in [("x1=\"", "y1=\""), ("x2=\"", "y2=\"")] {
            for seg in body.split("<line ").skip(1) {
                let num = |attr: &str| -> f64 {
                    let v = seg.split(attr).nth(1).expect("coordinate attribute");
                    v[..v.find('"').unwrap()].parse().expect("numeric coordinate")
                };
                pts.push((num(xa), num(ya)));
            }
        }
        assert!(!pts.is_empty(), "the {refdes} refdes group drew no strokes");
        let (x0, x1) = (
            pts.iter().map(|p| p.0).fold(f64::MAX, f64::min),
            pts.iter().map(|p| p.0).fold(f64::MIN, f64::max),
        );
        let (y0, y1) = (
            pts.iter().map(|p| p.1).fold(f64::MAX, f64::min),
            pts.iter().map(|p| p.1).fold(f64::MIN, f64::max),
        );
        return ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    }
    // Legacy form: <text x=".." y=".." …>refdes</text>
    let needle = format!(">{refdes}</text>");
    let end = svg
        .find(&needle)
        .unwrap_or_else(|| panic!("the render drew no label for {refdes}"));
    let open = svg[..end].rfind("<text ").expect("<text> open tag");
    let el = &svg[open..end];
    let num = |attr: &str| -> f64 {
        let v = el.split(attr).nth(1).expect("coordinate attribute");
        v[..v.find('"').unwrap()].parse().expect("numeric coordinate")
    };
    (num("x=\""), num("y=\""))
}

fn read(b: &Board, name: &str) -> String {
    std::fs::read_to_string(b.dir().join(name)).unwrap_or_else(|e| panic!("read {name}: {e}"))
}

/// R3-25, the decisive test the reporter ran by hand: move a refdes with
/// `pcbr text`, render, and the DRAWN label must move with it.
///
/// "moved R1's reference to (32,27), `text` confirmed `to: {x:32,y:27}` … The
/// label 'R1' was still drawn immediately above R1's pads at ~(10, 8.5)."
/// Asserting only that the board file changed would not have caught this: the
/// board file was always right. The bug was in the picture.
#[test]
fn moving_a_refdes_moves_the_drawn_label() {
    let b = Board::fixture("four_layer_silk");

    let r = pcbr_board(&b, "render", &["--refs", "--out", "before.svg"]);
    assert!(r.ok(), "render: {}", r.out());
    let before = drawn_label_pos(&read(&b, "before.svg"), "P1");

    let t = pcbr_board(&b, "text", &["--ref", "P1", "--at", "110,95", "--json"]);
    assert!(t.ok(), "text: {}", t.out());
    let to = &t.json()["fields"][0]["to"];
    assert_eq!(
        (to["x"].as_f64().unwrap(), to["y"].as_f64().unwrap()),
        (110.0, 95.0),
        "precondition: `text` must report the field at its new position"
    );

    let r = pcbr_board(&b, "render", &["--refs", "--out", "after.svg"]);
    assert!(r.ok(), "render: {}", r.out());
    let after = drawn_label_pos(&read(&b, "after.svg"), "P1");

    assert!(
        (after.0 - 110.0).abs() < 1.5 && (after.1 - 95.0).abs() < 1.5,
        "`text --ref P1 --at 110,95` moved the field, but the render still draws P1 at \
         ({:.3}, {:.3}) (it was at ({:.3}, {:.3}) before the move). The render must draw the \
         STORED field, not a synthetic label above pad 0.",
        after.0, after.1, before.0, before.1
    );
}

/// R3-25 — the silkscreen must be a layer you can ask for, and it must be the
/// REAL silk: the footprint's silk graphics and its visible fields.
#[test]
fn silk_layer_renders_the_real_silkscreen() {
    let b = Board::fixture("four_layer_silk");
    let r = pcbr_board(&b, "render", &["--silk", "--out", "silk.svg"]);
    assert!(r.ok(), "render --silk: {}", r.out());
    let svg = read(&b, "silk.svg");

    // The reference field of every part, as silk text.
    for refdes in ["P1", "P2", "S1", "S2"] {
        assert!(
            svg.contains(&format!(r#"data-ref="{refdes}" data-field="reference""#)),
            "a --silk render must carry {refdes}'s reference silk text"
        );
    }
    // P1's two fp_lines and S1's fp_arc — the footprint's own graphics, which
    // `pcbr text` cannot touch and which used to be invisible everywhere.
    assert!(
        svg.contains(r##"stroke="#5b4636""##),
        "a --silk render must draw the footprints' F.SilkS graphics"
    );
    assert!(
        svg.contains("<polyline"),
        "S1's fp_arc must be drawn as an arc polyline, not dropped"
    );
}

/// R3-25 — `text --hide` is documented as a real DRC fix (DRC skips invisible
/// text). The silk render must agree: a hidden field leaves the silkscreen.
/// `--refs` keeps it, ghosted, so parts stay identifiable during placement.
#[test]
fn hiding_a_field_removes_it_from_the_silk_render() {
    let b = Board::fixture("four_layer_silk");
    let t = pcbr_board(&b, "text", &["--ref", "P1", "--hide"]);
    assert!(t.ok(), "text --hide: {}", t.out());

    let r = pcbr_board(&b, "render", &["--silk", "--out", "silk.svg"]);
    assert!(r.ok(), "render --silk: {}", r.out());
    assert!(
        !read(&b, "silk.svg").contains(r#"data-ref="P1" data-field="reference""#),
        "a hidden reference must not appear on a silk-layer render (the gerber will not have it)"
    );

    let r = pcbr_board(&b, "render", &["--refs", "--out", "refs.svg"]);
    assert!(r.ok(), "render --refs: {}", r.out());
    let svg = read(&b, "refs.svg");
    assert!(
        svg.contains(r#"<g class="refdes" data-ref="P1" data-visible="false""#),
        "--refs must still identify a part whose refdes is hidden, marked as hidden"
    );
}

/// R3-45 — `render` defaulted to F.Cu + B.Cu, so on a 4-layer board the inner
/// copper simply was not in the picture unless you knew to ask. The default for
/// a ROUTED board must be every enabled copper layer.
#[test]
fn render_defaults_to_every_enabled_copper_layer() {
    let b = Board::fixture("four_layer_silk");
    let r = pcbr_board(&b, "render", &["--out", "d.svg"]);
    assert!(r.ok(), "render: {}", r.out());
    let svg = read(&b, "d.svg");

    // The fixture's four tracks sit at y = 100 (F.Cu), 103 (In1.Cu),
    // 106 (In2.Cu) and 110 (B.Cu).
    for (y, layer) in [("100.000", "F.Cu"), ("103.000", "In1.Cu"), ("106.000", "In2.Cu"), ("110.000", "B.Cu")] {
        assert!(
            svg.contains(&format!(r#"y1="{y}" x2="120.000" y2="{y}""#)),
            "the default render is missing the {layer} track at y={y} — a 4-layer board's \
             default view must show all of its copper"
        );
    }
}

/// R3-07 — `render-gerber` skipped inner copper AND said nothing: it returned
/// `{"pngs":[B_Cu, F_Cu, Edge_Cuts], "empty_layers": [], "warnings": []}` for a
/// board whose `In1_Cu.g1` and `In2_Cu.g2` both carried draw items. Two agents
/// shipped 4-layer boards with "the inner planes were verified, but not by a
/// gerber raster".
#[test]
fn render_gerber_rasterises_inner_copper_and_silk() {
    let b = Board::fixture("four_layer_silk");
    let g = pcbr_board(&b, "gerbers", &["--out", "g", "--json"]);
    assert!(g.ok(), "gerbers: {}", g.out());
    let files: Vec<String> = g.json()["files"]
        .as_array()
        .expect("gerbers.files")
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    for needle in ["In1_Cu", "In2_Cu", "F_Silkscreen"] {
        assert!(
            files.iter().any(|f| f.contains(needle)),
            "precondition: the plot must produce a {needle} gerber; got {files:?}"
        );
    }

    let j = pcbr(&b, &["render-gerber", "--dir", "g", "--out", "fab.png", "--json"]).json();
    let pngs: Vec<String> = j["pngs"]
        .as_array()
        .expect("render-gerber.pngs")
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();

    for needle in ["In1_Cu", "In2_Cu", "F_Cu", "B_Cu", "Edge_Cuts", "F_Silkscreen"] {
        assert!(
            pngs.iter().any(|p| p.contains(needle)),
            "render-gerber must rasterise {needle}; it produced {pngs:?} \
             (empty_layers {}, gerber_layers {})",
            j["empty_layers"], j["gerber_layers"]
        );
    }
    for p in &pngs {
        let path = b.dir().join(p);
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        assert!(size > 0, "{p} was reported but is missing or empty");
    }

    // The reporting bug in its own right: an agent trusted `empty_layers: []`
    // to mean "nothing was skipped". Every layer the directory holds must now
    // be accounted for — rasterised, or named as empty.
    let listed: Vec<String> = j["gerber_layers"]
        .as_array()
        .expect("render-gerber must report the layers it found")
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    for needle in ["In1_Cu", "In2_Cu"] {
        assert!(
            listed.iter().any(|l| l == needle),
            "gerber_layers must name {needle}; got {listed:?}"
        );
    }
}

/// R3-07 — an explicitly named layer that was never plotted must be REPORTED,
/// not silently dropped (the failure mode that made `empty_layers: []` a lie).
#[test]
fn render_gerber_reports_a_requested_layer_that_was_not_plotted() {
    let b = Board::fixture("four_layer_silk");
    assert!(pcbr_board(&b, "gerbers", &["--out", "g"]).ok());
    let j = pcbr(
        &b,
        &["render-gerber", "--dir", "g", "--out", "fab.png", "--layers", "F.Cu,In3.Cu", "--json"],
    )
    .json();
    assert_eq!(
        j["missing_layers"].as_array().map(|a| a.len()),
        Some(1),
        "a requested-but-unplotted layer must be reported: {j}"
    );
    assert_eq!(j["missing_layers"][0], "In3.Cu");
}

/// R3-17 — a footprint's own silk GRAPHICS had no CLI remedy, so an edge
/// connector's `silk_edge_clearance` warnings were unfixable and two boards
/// shipped with permanent DRC warnings. `silk` lists them and can take one off
/// the silkscreen.
#[test]
fn footprint_silk_graphics_can_be_listed_and_relayered() {
    let b = Board::fixture("four_layer_silk");

    let l = pcbr_board(&b, "silk", &["--ref", "P1", "--json"]);
    assert!(l.ok(), "silk listing: {}", l.out());
    let items = l.json()["footprints"][0]["items"].clone();
    assert_eq!(
        items.as_array().map(|a| a.len()),
        Some(2),
        "P1 carries two F.SilkS fp_lines: {items}"
    );
    assert_eq!(items[0]["layer"], "F.SilkS");
    assert_eq!(items[0]["kind"], "segment");

    let idx = items[0]["index"].as_u64().expect("item index").to_string();
    let m = pcbr_board(&b, "silk", &["--ref", "P1", "--index", &idx, "--to-layer", "F.Fab", "--json"]);
    assert!(m.ok(), "silk --to-layer: {}", m.out());
    assert_eq!(m.json()["changed"], 1);
    assert_eq!(m.json()["graphics"][0]["to"]["layer"], "F.Fab");

    // And it is really gone from the silkscreen.
    //
    // TEST MAINTENANCE (R4-T4.2): this read `after["items"]` as an INTEGER —
    // the very shape bug section 36 fixes. `silk --json` published `items`
    // twice with two different types (a COUNT at the top level, a LIST inside
    // each `footprints` entry), which broke a reporting agent's reader with
    // `KeyError: 'ref'`. `items` is now always the row list and `count` is the
    // count, so the assertion is re-pointed at `count` — the property under
    // test (one graphic left on the silkscreen) is unchanged, and is now also
    // checked against the list itself.
    let after = pcbr_board(&b, "silk", &["--ref", "P1", "--json"]).json();
    assert_eq!(
        after["count"], 1,
        "the re-layered graphic must leave the silkscreen: {after}"
    );
    assert_eq!(
        after["items"].as_array().map(|a| a.len()),
        Some(1),
        "`items` is the row list: {after}"
    );
}

/// R3-17 — the honest refusal: a graphic has no visibility flag in the file
/// format, so `--hide` on one must SAY what to do instead of doing nothing.
#[test]
fn hiding_a_silk_graphic_explains_the_real_remedy() {
    let b = Board::fixture("four_layer_silk");
    let r = pcbr_board(&b, "silk", &["--ref", "P1", "--hide"]);
    assert!(!r.ok(), "--hide on a graphic must not silently succeed: {}", r.out());
    assert!(
        r.contains("--to-layer") && r.contains("--delete"),
        "the refusal must name the remedies that do work: {}",
        r.out()
    );
}

/// R3-17 — `--delete` removes the offending graphic outright, and the change
/// survives the board round-trip.
#[test]
fn footprint_silk_graphics_can_be_deleted() {
    let b = Board::fixture("four_layer_silk");
    let d = pcbr_board(&b, "silk", &["--ref", "P2", "--delete", "--json"]);
    assert!(d.ok(), "silk --delete: {}", d.out());
    assert_eq!(d.json()["changed"], 1);

    // TEST MAINTENANCE (R4-T4.2): `items` is the ROW LIST now, `count` the
    // count — see the note in `footprint_silk_graphics_can_be_listed_and_relayered`.
    let after = pcbr_board(&b, "silk", &["--ref", "P2", "--json"]).json();
    assert_eq!(after["count"], 0, "P2's silk graphic must be gone: {after}");
    assert_eq!(after["items"].as_array().map(|a| a.len()), Some(0), "{after}");
}

/// R3-17 follow-up (found while verifying on the real rp2040 board): every
/// write re-sorts a footprint's graphics, so a listing INDEX can name a
/// different item after an edit. The uuid is the stable handle — a multi-step
/// fix addressed by uuid must hit exactly the items it named.
#[test]
fn silk_items_are_addressable_by_stable_uuid() {
    let b = Board::fixture("four_layer_silk");
    let l = pcbr_board(&b, "silk", &["--ref", "P1", "--json"]).json();
    let items = l["footprints"][0]["items"].as_array().expect("items").clone();
    assert_eq!(items.len(), 2);
    let u0 = items[0]["uuid"].as_str().expect("listing must carry the item uuid").to_string();
    let u1 = items[1]["uuid"].as_str().expect("uuid").to_string();

    // The fixture's two uuids share their first 8 chars (`20000000-…e1`/`…e2`):
    // an ambiguous prefix must be REFUSED, not silently widened to both.
    let amb = pcbr_board(&b, "silk", &["--ref", "P1", "--index", &u0[..8], "--delete"]);
    assert!(!amb.ok() && amb.contains("ambiguous"), "ambiguous prefix must refuse: {}", amb.out());

    // Step 1: move the first item by its uuid.
    let m = pcbr_board(&b, "silk", &["--ref", "P1", "--index", &u0, "--offset", "0,-0.5", "--json"]);
    assert!(m.ok(), "silk by uuid: {}", m.out());
    assert_eq!(m.json()["changed"], 1);
    assert_eq!(m.json()["graphics"][0]["from"]["uuid"], u0.as_str());

    // Step 2: re-layer the OTHER item by its full uuid, without re-listing.
    let m = pcbr_board(&b, "silk", &["--ref", "P1", "--index", &u1, "--to-layer", "F.Fab", "--json"]);
    assert!(m.ok(), "silk by uuid: {}", m.out());
    assert_eq!(m.json()["graphics"][0]["from"]["uuid"], u1.as_str());

    // Exactly u0 is left on the silkscreen, moved.
    let after = pcbr_board(&b, "silk", &["--ref", "P1", "--json"]).json();
    let left = after["footprints"][0]["items"].as_array().unwrap().clone();
    assert_eq!(left.len(), 1, "{after}");
    assert_eq!(left[0]["uuid"], u0.as_str());
    assert_eq!(left[0]["start"][1].as_f64(), Some(98.5), "u0 moved 0.5 mm up: {after}");
}
