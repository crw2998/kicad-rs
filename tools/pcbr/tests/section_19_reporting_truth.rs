//! §19 — H2: **reporting truth and views**. A default-run REGRESSION target
//! (like §14–§18): every test asserts the fixed behaviour and FAILS on the
//! pre-H2 binary.
//!
//! These are the commands whose output MISLED the agent driving them. For an
//! LLM-driven CLI a wrong number or a lying picture is worse than a missing
//! feature: the agent believes it and acts on it.
//!
//! | id | item |
//! |---|---|
//! | H2.1 | `dump` reported every via's TRACK WIDTH as its diameter (`d=0.200` for a 0.6/0.3 via), and `render` drew vias at that width |
//! | H2.2 | `render` drew rotated footprints' pads UNROTATED — a 270° USB-C connector became one shorted bar |
//! | H2.3 | `render` cropped to the PARTS, so the board edge fell outside the default view |
//! | H2.4 | `zones` called its FILL POLYGON count `islands`, disagreeing with `islands --net` (which counts ELECTRICAL islands) |
//! | H2.5 | `place-check` tested courtyard BOUNDING BOXES (false overlaps `drc` never reports), and `offboard` named a ref with no item and no amount and could not be accepted |
//! | H2.6 | `locate --ref R` omitted the footprint's origin / rotation / side / courtyard, and listed non-copper pads as rows with empty fields |
//! | H2.7 | piping any command into `head` panicked with a broken-pipe stack trace |
//! | H2.8 | `list`'s TEXT output omitted the pad counts `--help` promises |

mod common;

use std::io::Read;
use std::process::{Command, Stdio};

use common::*;
use serde_json::Value;

/// `pdtrigger` is the fixture that exercises all of this: a 50×35 mm
/// Edge.Cuts outline, 0.6 mm / 0.3 mm vias, and parts at 90°/180°/270°
/// (J1 + U1 + C5 at 270, J2 + C1 at 90, D1 + R7 at 180) — including a U1 with
/// an UNNUMBERED paste-only thermal pad and a J1 with NPTH mounting pads.
fn pdtrigger() -> Board {
    Board::fixture("pdtrigger")
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

/// Render the board to `name.svg` inside the fixture dir and return the SVG
/// text. `render --out X.svg` writes the SVG directly (no rasteriser needed).
fn render_svg(b: &Board, args: &[&str]) -> String {
    let mut a: Vec<&str> = vec!["--out", "view.svg"];
    a.extend_from_slice(args);
    let r = pcbr_board(b, "render", &a);
    assert!(r.ok(), "render failed: {}", r.out());
    std::fs::read_to_string(b.dir().join("view.svg")).expect("read view.svg")
}

/// The `viewBox="x y w h"` of an SVG, as four f64.
fn view_box(svg: &str) -> (f64, f64, f64, f64) {
    let i = svg.find("viewBox=\"").expect("no viewBox") + 9;
    let j = i + svg[i..].find('"').unwrap();
    let v: Vec<f64> = svg[i..j].split_whitespace().map(|t| t.parse().unwrap()).collect();
    assert_eq!(v.len(), 4, "viewBox {:?}", &svg[i..j]);
    (v[0], v[1], v[2], v[3])
}

// ===========================================================================
// H2.1 — a via's diameter is its PADSTACK size, not the track width
// ===========================================================================

/// H2.1: every via in the `pdtrigger` fixture is `(size 0.6) (drill 0.3)`, so
/// `dump` must report 0.6 / 0.3 — not 0.200, the width of the tracks it joins.
/// Five of six routing agents hit this and re-read the `.kicad_pcb` by hand to
/// confirm their vias were real.
#[test]
fn dump_reports_the_vias_padstack_diameter_and_drill() {
    let b = pdtrigger();

    // The board file's own statement of the truth, so the test cannot drift.
    let text = b.text();
    assert!(text.contains("(size 0.6)") && text.contains("(drill 0.3)"), "fixture changed");

    let mut checked = 0usize;
    for net in ["GND", "VBUS", "DP"] {
        let v = pcbr_board(&b, "dump", &["--net", net, "--json"]).json();
        for it in v["items"].as_array().unwrap() {
            if it["kind"] != "via" {
                continue;
            }
            checked += 1;
            let d = it["diameter_mm"].as_f64().unwrap_or(0.0);
            assert!(
                near(d, 0.6),
                "via {} reported diameter {d} — the board says 0.6 (0.2 is the TRACK width): {it}",
                it["at"],
            );
            assert!(
                near(it["drill_mm"].as_f64().unwrap_or(0.0), 0.3),
                "via {} must report its 0.3 mm drill: {it}",
                it["at"],
            );
        }
    }
    assert!(checked > 0, "the fixture has vias on GND/VBUS/DP");

    // The TEXT form carries both numbers too.
    let t = pcbr_board(&b, "dump", &["--net", "GND"]);
    assert!(
        t.stdout.contains("d=0.600") && t.stdout.contains("drill=0.300"),
        "dump text must state the via diameter AND drill:\n{}",
        t.out()
    );
    assert!(
        !t.stdout.contains("d=0.200"),
        "no via may be printed at the track width:\n{}",
        t.out()
    );
}

/// H2.1 (render): the same lie in the picture — vias were drawn at
/// `track.width`, so agents reported them as "tiny". A 0.6 mm via is a 0.3 mm
/// radius circle, with its 0.3 mm drill (0.15 mm radius) knocked out.
#[test]
fn render_draws_vias_at_their_padstack_diameter() {
    let b = pdtrigger();
    let svg = render_svg(&b, &[]);
    // Via bodies are the grey `#7f8c8d` circles.
    assert!(
        svg.contains(r##"r="0.300" fill="#7f8c8d""##),
        "vias must be drawn at their 0.6 mm padstack diameter (r=0.300)"
    );
    assert!(
        !svg.contains(r##"r="0.100" fill="#7f8c8d""##),
        "no via may be drawn at the 0.2 mm track width (r=0.100)"
    );
}

// ===========================================================================
// H2.2 — rotated footprints' pads must be drawn rotated
// ===========================================================================

/// H2.2: `draw_pads` emitted an axis-aligned `<rect>` from the pad's UNROTATED
/// width/height with no transform, so J1 (a USB-C connector at 270°) rendered
/// as one solid shorted bar and U1 (an SSOP at 270°) as a shorted block. The
/// board file and the gerbers were right — only the picture lied, and the
/// tool's own placement workflow tells the agent to LOOK at that picture before
/// routing.
#[test]
fn render_draws_rotated_pads_rotated() {
    let b = pdtrigger();
    let svg = render_svg(&b, &[]);

    // KiCad's rotation is the negated SVG angle (both Y-down), so a 270° part
    // yields rotate(-270 …) and a 90° part rotate(-90 …).
    assert!(
        svg.contains(r#"transform="rotate(-270"#),
        "J1/U1/C5 sit at 270° — their pads must carry a rotation transform"
    );
    assert!(
        svg.contains(r#"transform="rotate(-90"#),
        "J2/C1 sit at 90° — their pads must carry a rotation transform"
    );

    // J1 alone has 18 SMD fingers at 270°, U1 another 11: a handful of stray
    // transforms would not be the fix.
    let rotated = svg.matches(r#"<rect"#).filter(|_| true).count();
    let with_rot = svg.matches(r#"transform="rotate("#).count();
    assert!(
        with_rot >= 30,
        "only {with_rot} of {rotated} pad rects are rotated; the fixture has 30+ pads on \
         90°/180°/270° parts"
    );

    // An UNROTATED part must stay unrotated (no blanket transform).
    assert!(svg.contains(r#"<rect x="#), "unrotated pads are still plain rects");
}

// ===========================================================================
// H2.3 — the default view must contain the board outline
// ===========================================================================

/// H2.3: `board_bbox` unioned pads and tracks only, never Edge.Cuts, so the
/// default view cropped to the PARTS. On this 50×35 mm board the parts start at
/// y≈6.3, so the viewBox began at y=4.3 and the whole top edge — and the empty
/// copper-free margin an agent judges a fan-out by — was off-picture. Agents
/// reported "the 40×30 outline never appears" and "the top 6.7 mm is missing".
#[test]
fn render_default_view_contains_the_board_outline() {
    let b = pdtrigger();
    // The fixture's Edge.Cuts rectangle.
    assert!(b.text().contains("(end 50 35)"), "fixture outline changed");

    let svg = render_svg(&b, &[]);
    let (x, y, w, h) = view_box(&svg);
    assert!(
        x <= 0.0 && y <= 0.0 && x + w >= 50.0 && y + h >= 35.0,
        "default viewBox {x} {y} {w} {h} does not contain the 0,0-50,35 board outline"
    );

    // …and `--area` must still crop exactly where it is told: the fix must not
    // silently widen a DELIBERATE crop.
    let svg = render_svg(&b, &["--area", "10,10,20,20"]);
    let (x, y, w, h) = view_box(&svg);
    assert!(
        near(x, 10.0) && near(y, 10.0) && near(w, 10.0) && near(h, 10.0),
        "--area 10,10,20,20 must give viewBox 10 10 10 10, got {x} {y} {w} {h}"
    );
}

// ===========================================================================
// H2.4 — `zones` must not call its fill-polygon count "islands"
// ===========================================================================

/// H2.4: `zones` reported `islands=6` / `islands=25` where `islands --net GND`
/// reported 1 region and 0 islands, and an agent reading `islands=25` concludes
/// the pour is shattered. They count different things and always will: `zones`
/// counts the FRACTURED fill polygons of one zone (geometry — KiCad splits a
/// single contiguous pour into as many simple polygons as its holes need),
/// `islands` clusters the net's fill with its pads/tracks/vias and counts the
/// electrically separate REGIONS. So the `zones` field is named
/// `filled_polygons` and must never be called `islands` again.
#[test]
fn zones_names_its_fill_polygon_count_so_it_cannot_be_read_as_islands() {
    let b = pdtrigger();
    assert!(pcbr_board(&b, "fill", &[]).ok());

    let z = pcbr_board(&b, "zones", &["--json"]).json();
    let zones = z["zones"].as_array().expect("zones list");
    assert!(!zones.is_empty(), "the fixture has pours: {z}");

    let mut total = 0u64;
    for row in zones {
        assert!(
            row.get("islands").is_none(),
            "a zone row must not carry an `islands` key — that name means the ELECTRICAL \
             island count `islands --net` reports: {row}"
        );
        let n = row["filled_polygons"]
            .as_u64()
            .unwrap_or_else(|| panic!("zone row has no filled_polygons: {row}"));
        total += n;
        for fill in row["fills"].as_array().into_iter().flatten() {
            assert!(fill.get("islands").is_none(), "per-layer key renamed too: {fill}");
            assert!(fill["polygons"].is_array(), "per-layer polygons list: {fill}");
        }
    }

    // The two numbers really do differ on a healthy board — which is exactly
    // why they must not share a name.
    let isl = pcbr_board(&b, "islands", &["--net", "GND", "--json"]).json();
    let gnd = isl["nets"]
        .as_array()
        .and_then(|n| n.first())
        .unwrap_or_else(|| panic!("no island report: {isl}"));
    let islands = gnd["summary"]["islands"].as_i64().unwrap();
    assert_eq!(islands, 0, "the fixture's GND pour is whole: {gnd}");
    assert!(total > 0, "but `zones` counts {total} fill polygons for it");

    // The text form says what the number means and where the other one lives.
    let t = pcbr_board(&b, "zones", &[]);
    assert!(t.stdout.contains("filled_polygons="), "text uses the new name:\n{}", t.out());
    assert!(
        t.stdout.contains("islands --net"),
        "text must point at the command that gives the ELECTRICAL count:\n{}",
        t.out()
    );
}

// ===========================================================================
// H2.5 — place-check must test the real courtyard, and explain "offboard"
// ===========================================================================

/// Build the T-shaped-courtyard scenario from committed fixtures: the
/// ESP32-C3-WROOM-02 module (whose F.CrtYd is 28.5 mm wide at the antenna end
/// and only 19.5 mm wide along the body, leaving a 4.5 mm notch down each side)
/// plus two 0603s. Returns the board with U1 at (40,35).
fn esp_board() -> Board {
    let b = Board::fixture("keepout_probe");
    // The fixture is already `init`+`place`d with U1 at (40,35); re-assert the
    // courtyard is the T we rely on.
    assert!(b.text().contains("-9.75"), "ESP32 courtyard notch missing from fixture");
    b
}

/// H2.5: a part placed in the ESP32 module's courtyard NOTCH does not overlap
/// its courtyard — `drc` says so — but `place-check` compared BOUNDING BOXES
/// and reported "U1 vs R3 (1.46 mm)" / "U1 vs C6 (0.48 mm)" forever, so the 5-6
/// false overlaps on one agent's board could never be driven to zero. The
/// courtyard test now runs the same poly-vs-poly collision
/// (`kicad_drc::board_adapter::polysets_collide` over the same
/// `footprint_courtyard` outlines) that `drc`'s `courtyard_clearance` provider
/// runs, so the two AGREE.
#[test]
fn place_check_courtyard_overlaps_agree_with_drc() {
    let b = esp_board();

    // U1's courtyard: x 25.75..54.25 for the antenna end, but only 30.25..49.75
    // along the body (y 28.15..42.15). (28,35) is INSIDE the left notch: inside
    // U1's bounding box, outside its courtyard.
    assert!(pcbr_board(&b, "place", &["--ref", "R1", "--at", "28,35"]).ok());
    // Park R2 well clear so it cannot confuse the result.
    assert!(pcbr_board(&b, "place", &["--ref", "R2", "--at", "70,70"]).ok());

    let v = pcbr_board(&b, "place-check", &["--json"]).json();
    let overlaps = v["overlaps"].as_array().unwrap();
    assert!(
        overlaps.is_empty(),
        "R1 sits in U1's courtyard NOTCH — no real collision, yet place-check reports {overlaps:?}"
    );

    // …and `drc` agrees: no courtyards_overlap on this board.
    let d = pcbr_board(&b, "drc", &["--json"]).json();
    let courtyard_violations = d["by_type"]
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(k, _)| k.contains("courtyard") || k.contains("overlapping_footprints"))
                .map(|(_, n)| n.as_i64().unwrap_or(0))
                .sum::<i64>()
        })
        .unwrap_or(0);
    assert_eq!(
        courtyard_violations, 0,
        "drc must agree there is no courtyard overlap: {}",
        d["by_type"]
    );

    // The check still catches a REAL courtyard collision: (40,35) is the
    // module's centre, squarely inside the body courtyard.
    assert!(pcbr_board(&b, "place", &["--ref", "R1", "--at", "40,35"]).ok());
    let v = pcbr_board(&b, "place-check", &["--json"]).json();
    let overlaps = v["overlaps"].as_array().unwrap();
    assert_eq!(overlaps.len(), 1, "R1 on top of U1 must be reported: {v}");
    let mut pair = [overlaps[0]["a"].as_str().unwrap(), overlaps[0]["b"].as_str().unwrap()];
    pair.sort();
    assert_eq!(pair, ["R1", "U1"], "{overlaps:?}");
    assert!(
        overlaps[0]["overlap_mm"].as_f64().unwrap_or(0.0) > 0.0,
        "a real overlap carries a penetration depth: {overlaps:?}"
    );
}

/// H2.5: `offboard: ["U1"]` named the part and nothing else. One agent spent
/// trial placements on a scratch copy bisecting for the limit; the real cause
/// was a courtyard poking 0.15 mm past the edge. Every offending item is now
/// measured: what, which board edge, and how many mm.
#[test]
fn place_check_offboard_names_the_item_the_edge_and_the_amount() {
    let b = pdtrigger();
    // J2 is a 2-pin terminal block at x=44.5 on a board that ends at x=50;
    // push it out over the right edge.
    assert!(pcbr_board(&b, "place", &["--ref", "J2", "--at", "49.5,27", "--keep-copper"]).ok());

    let v = pcbr_board(&b, "place-check", &["--json"]).json();
    assert_eq!(v["offboard"], serde_json::json!(["J2"]), "{v}");

    let items = v["offboard_items"].as_array().unwrap_or_else(|| {
        panic!(
            "`offboard` names the ref and nothing else — no item, no amount, no edge — so the \
             agent has to bisect trial placements to find the limit: {v}"
        )
    });
    assert_eq!(items.len(), 1, "{v}");
    let row = &items[0];
    assert_eq!(row["ref"], "J2");
    assert!(
        row["overhang_mm"].as_f64().unwrap_or(0.0) > 0.0,
        "the overhang must be measured in mm: {row}"
    );
    assert_eq!(row["side"], "right", "and named against a board edge: {row}");
    let detail = row["items"].as_array().expect("per-item detail");
    assert!(
        detail.iter().any(|i| i["what"] == "courtyard"),
        "the courtyard's own overhang must be listed: {row}"
    );
    assert!(
        detail.iter().any(|i| i["what"].as_str().unwrap_or("").starts_with("pad J2.")),
        "and each offending PAD by number: {row}"
    );
    for i in detail {
        assert!(i["bbox_mm"].is_array(), "each item carries its bbox: {i}");
        assert!(i["overhang_mm"].as_f64().unwrap_or(0.0) > 0.0, "…and its amount: {i}");
    }

    // The text form is just as specific.
    let t = pcbr_board(&b, "place-check", &[]);
    assert!(
        t.stdout.contains("J2") && t.stdout.contains("past the right board edge"),
        "text must say which item is off the board and by how much:\n{}",
        t.out()
    );
}

/// H2.5: a DELIBERATE overhang (a board-edge connector) was always flagged with
/// no way to accept it, so `offboard` could never reach the 0 the placement
/// workflow asks for. `--allow-offboard REFS` / `--allow-overhang MM` accept it
/// — and still report it, so the decision stays visible.
#[test]
fn place_check_can_accept_a_deliberate_overhang() {
    let b = pdtrigger();
    assert!(pcbr_board(&b, "place", &["--ref", "J2", "--at", "49.5,27", "--keep-copper"]).ok());

    let by_ref = pcbr_board(&b, "place-check", &["--allow-offboard", "J2", "--json"]);
    assert!(by_ref.ok(), "{}", by_ref.out());
    let v = by_ref.json();
    assert_eq!(v["offboard"].as_array().unwrap().len(), 0, "accepted by ref: {v}");
    assert_eq!(
        v["offboard_allowed"].as_array().unwrap().len(),
        1,
        "…but still reported, with its amount: {v}"
    );
    assert!(v["offboard_allowed"][0]["overhang_mm"].as_f64().unwrap_or(0.0) > 0.0, "{v}");

    // By amount: 5 mm covers J2's overhang, 0.01 mm does not.
    let wide = pcbr_board(&b, "place-check", &["--allow-overhang", "5", "--json"]).json();
    assert_eq!(wide["offboard"].as_array().unwrap().len(), 0, "{wide}");
    let tight = pcbr_board(&b, "place-check", &["--allow-overhang", "0.01", "--json"]).json();
    assert_eq!(tight["offboard"], serde_json::json!(["J2"]), "{tight}");
}

// ===========================================================================
// H2.6 — locate must report the footprint's placement
// ===========================================================================

/// H2.6: `locate --ref U1` gave pads and nothing else, so an agent planning a
/// fan-out — which needs the part's origin, which way it is turned and how much
/// room its courtyard claims — parsed the `.kicad_pcb` by hand. It also listed
/// paste/NPTH pads as rows with an empty pin, net AND layer.
#[test]
fn locate_reports_footprint_placement_and_labels_non_copper_pads() {
    let b = pdtrigger();
    let v = pcbr_board(&b, "locate", &["--ref", "U1", "--json"]).json();

    // Placement: origin, rotation, side, courtyard, extent.
    let at = v["at"].as_array().unwrap_or_else(|| {
        panic!("locate --ref U1 reports no footprint ORIGIN (`at`), so a fan-out plan has to \
                parse the .kicad_pcb by hand: {v}")
    });
    assert!(near(at[0].as_f64().unwrap(), 14.5), "origin x: {v}");
    assert!(near(at[1].as_f64().unwrap(), 17.5), "origin y: {v}");
    let rot = v["rotation"]
        .as_f64()
        .unwrap_or_else(|| panic!("locate --ref U1 reports no ROTATION: {v}"));
    assert!(near(rot, 270.0), "rotation: {v}");
    assert_eq!(v["side"], "front", "{v}");
    assert!(
        v["footprint"].as_str().unwrap_or("").contains("SSOP-10"),
        "the library footprint: {v}"
    );
    let c = v["courtyard_mm"]
        .as_array()
        .unwrap_or_else(|| panic!("locate --ref U1 reports no COURTYARD extents: {v}"));
    assert_eq!(c.len(), 4, "{v}");
    assert!(
        c[2].as_f64().unwrap() > c[0].as_f64().unwrap()
            && c[3].as_f64().unwrap() > c[1].as_f64().unwrap(),
        "a real courtyard rectangle: {v}"
    );
    assert!(v["bbox_mm"].as_array().map(|a| a.len()) == Some(4), "{v}");

    // Every pad row is self-explanatory: a type, and the layers it really
    // occupies — U1's unnumbered thermal pad is paste-only.
    let pads = v["pads"].as_array().unwrap();
    let mut saw_non_copper = false;
    for p in pads {
        assert!(!p["type"].as_str().unwrap_or("").is_empty(), "pad has a type: {p}");
        let layers = p["layers"].as_array().expect("layer list");
        assert!(!layers.is_empty(), "pad names the layers it occupies: {p}");
        if !p["copper"].as_bool().unwrap_or(true) {
            saw_non_copper = true;
        }
    }
    assert!(saw_non_copper, "U1's paste-only thermal pad must be marked no-copper: {pads:?}");

    let t = pcbr_board(&b, "locate", &["--ref", "U1"]);
    assert!(t.stdout.contains("rot 270"), "text reports the rotation:\n{}", t.out());
    assert!(t.stdout.contains("courtyard ("), "text reports the courtyard:\n{}", t.out());
    assert!(
        t.stdout.contains("(unnumbered)") && t.stdout.contains("(no copper)"),
        "a non-copper pad row must read as what it is, not as empty fields:\n{}",
        t.out()
    );

    // J1's NPTH mounting pads get the same treatment.
    let j1 = pcbr_board(&b, "locate", &["--ref", "J1", "--json"]).json();
    assert!(
        j1["pads"].as_array().unwrap().iter().any(|p| p["type"] == "np_thru_hole"),
        "J1's NPTH mounting pads are labelled: {j1}"
    );
}

// ===========================================================================
// H2.7 — a closed stdout must not panic
// ===========================================================================

/// H2.7: `pcbr … | head -4` produced
/// `thread 'main' panicked … failed printing to stdout: Broken pipe (os error
/// 32)` and exit 101. Paging long output is a reflex and three agents hit it
/// repeatedly, reading the stack trace as a pcbr crash. Every standard CLI dies
/// quietly on SIGPIPE instead.
///
/// The consumer here closes the read end immediately — the deterministic form
/// of `| head -n`, which otherwise races the producer.
#[test]
fn a_closed_stdout_exits_quietly_instead_of_panicking() {
    let b = pdtrigger();
    for args in [
        vec!["dump", "--board", BOARD, "--net", "GND"],
        vec!["list", "--board", BOARD, "--json"],
        vec!["--help"],
    ] {
        let mut child = Command::new(pcbr_bin())
            .args(&args)
            .current_dir(b.dir())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn pcbr");
        // Close the pipe's READ end before the child writes: every write to
        // stdout now fails with EPIPE, exactly as it does after `head` exits.
        drop(child.stdout.take());

        let mut stderr = String::new();
        child.stderr.take().unwrap().read_to_string(&mut stderr).ok();
        let st = child.wait().expect("wait");

        assert!(
            !stderr.contains("panicked") && !stderr.contains("Broken pipe"),
            "`pcbr {}` must not print a panic when stdout is closed:\n{stderr}",
            args.join(" ")
        );
        assert_ne!(
            st.code(),
            Some(101),
            "`pcbr {}` must not exit with the panic status:\n{stderr}",
            args.join(" ")
        );
    }
}

// ===========================================================================
// H2.8 — `list`'s text output must carry the pad counts help promises
// ===========================================================================

/// H2.8: `list --help` says "refs (footprints, with pad counts) and nets (with
/// pad counts)", but the text form printed bare names — so an agent that did
/// not pass `--json` silently lost the one number the command exists to give.
#[test]
fn list_text_output_carries_the_pad_counts_help_promises() {
    let b = pdtrigger();

    let help = pcbr(&b, &["list", "--help"]);
    assert!(help.ok() && help.stdout.contains("with pad counts"), "{}", help.out());

    let j: Value = pcbr_board(&b, "list", &["--json"]).json();
    let t = pcbr_board(&b, "list", &[]);
    assert!(t.ok(), "{}", t.out());

    for r in j["refs"].as_array().unwrap() {
        let want = format!("{}({})", r["ref"].as_str().unwrap(), r["pads"].as_u64().unwrap());
        assert!(
            t.stdout.contains(&want),
            "text `list` must print `{want}` (the pad count --help promises):\n{}",
            t.stdout
        );
    }
    for n in j["nets"].as_array().unwrap() {
        let want = format!("{}({})", n["net"].as_str().unwrap(), n["pads"].as_u64().unwrap());
        assert!(t.stdout.contains(&want), "text `list` must print `{want}`:\n{}", t.stdout);
    }
}
