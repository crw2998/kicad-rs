//! Repro suite — FRICTION CATALOG §10 RENDER.
//! See `scratch/route-jlc/PCBR_AGENT_FRICTION.md`. Each test asserts the CORRECT
//! behaviour, so it fails on today's `pcbr` and passes once the bug is fixed.
//! Run: `cargo test -p pcbr --test section_10_render -- --ignored`.

mod common;
use common::*;

/// §10.1 — `render` does NOT visualize zone/pour copper, only traces and pads.
/// Rendering the GND pour showed "NO zone pour visible at all" despite `fill`
/// succeeding, so render was useless for debugging GND islands and agents fell
/// back to hand point-in-polygon tests on the raw `filled_polygon`s. THE key
/// render repro.
///
/// The `routed` fixture carries a filled GND pour (two `(zone …)` blocks with
/// several `filled_polygon`s across both layers). After a fresh `fill` we render
/// both copper layers to SVG and assert the pour is actually drawn as a filled
/// AREA — an SVG `<polygon>`/`<path>` element (the pour outline), as opposed to
/// the only shapes render emits today: `<line>` (traces) + `<rect>`/`<circle>`
/// (pads/vias). CORRECT: a filled board renders its zone copper.
#[test]
#[ignore = "pcbr bug §10.1: render draws traces+pads but NOT the zone/pour copper"]
fn render_draws_zone_pour_copper() {
    let b = Board::fixture("routed");
    // Sanity: the fixture really has a filled pour to draw (else the test is moot).
    let board_text = b.text();
    assert!(
        board_text.contains("filled_polygon"),
        "precondition: the `routed` fixture should carry a filled GND pour; \
         found no `filled_polygon` in the board"
    );

    // Refill so the pour is current, then render both copper layers to SVG.
    let _ = pcbr_board(&b, "fill", &[]);
    let out_svg = "render.svg";
    let r = pcbr_board(&b, "render", &["--layers", "F.Cu,B.Cu", "--out", out_svg]);
    assert!(r.ok(), "render should succeed; got: {}", r.out());

    let svg = std::fs::read_to_string(b.dir().join(out_svg)).expect("read rendered SVG");
    let n_poly = svg.matches("<polygon").count();
    let n_path = svg.matches("<path").count();
    let n_line = svg.matches("<line").count();
    assert!(
        n_poly + n_path > 0,
        "render should draw the zone pour as a filled AREA (an SVG <polygon>/<path>); \
         the SVG had 0 polygons + 0 paths and only {n_line} trace <line>s — \
         the GND pour is invisible (matches agents' 'no pour visible')"
    );
}

/// §10.2 — `render` always emits a PNG **and** an SVG sidecar with no opt-out:
/// every PNG render prints `wrote …png (via …svg)` and leaves the intermediate
/// `.svg` cluttering the workspace, with no flag to suppress it.
///
/// CORRECT: a `render --out X.png` should be able to produce just the requested
/// PNG (via an opt-out flag, e.g. `--no-sidecar`), not unconditionally drop an
/// extra `.svg`. We assert such an opt-out exists; today the only flags are
/// `--area/--board/--connection/--grid/--json/--layers/--net/--out/--ratsnest/
/// --refs`, so `--no-sidecar` errors `unknown flag` (exit 2) AND the stray
/// `render.svg` is written next to the PNG.
#[test]
#[ignore = "pcbr bug §10.2: PNG render always drops an SVG sidecar; no opt-out flag"]
fn render_png_can_suppress_svg_sidecar() {
    let b = Board::fixture("routed");
    let r = pcbr_board(&b, "render", &["--out", "render.png", "--no-sidecar"]);
    assert!(
        r.ok(),
        "`render --out X.png --no-sidecar` should produce only the PNG (no SVG \
         sidecar clutter); got exit {} / {}",
        r.status,
        r.out()
    );
    assert!(
        !b.dir().join("render.svg").exists(),
        "with the sidecar opt-out, no stray `render.svg` should be written alongside \
         the requested PNG"
    );
}
