//! M2 wave-1 unit tests, all C++-derived (pcbnew 9.0.2):
//! - `renderNetNameForSegment` label math (`net_name_label_plan`),
//! - netname-layer `ViewGetLOD` gates (track/via/pad),
//! - `GetColor` net-color modes (`NET_COLOR_MODE` ALL/RATSNEST/OFF, the
//!   `m_netColors` map, the netclass `GetPcbColor` fallback),
//! - `GetColor` highlight/selection branches (pure data — there is no live
//!   session in M2, so these are unit-verified only; rig coverage is M4),
//! - the `.kicad_pro` `net_settings` → netcode color-map plumbing,
//! - a raster smoke test that netname text really rasterizes.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use kicad_gal::{Gal, GalDisplayOptions, RasterGal};
use kicad_math::eda_angle::{ANGLE_HORIZONTAL, ANGLE_VERTICAL};
use kicad_math::{Box2D, EdaAngle, Vector2D, Vector2I};
use kicad_pcb_painter::gal_layers::{
    get_netname_layer, B_CU, F_CU, F_SILKS, LAYER_PADS, LAYER_PAD_NETNAMES, LAYER_TRACKS,
    LAYER_VIAS, LAYER_VIA_NETNAMES,
};
use kicad_pcb_painter::items::mm_to_iu;
use kicad_pcb_painter::painter::net_name_label_plan;
use kicad_pcb_painter::{BoardCtx, ItemRef, PcbItem, PcbPainter};
use kicad_settings::color4d::Color4d;
use kicad_view::painter::{brightened, darkened};
use kicad_view::view::View;
use kicad_view::view_item::{ViewItem, LOD_HIDE};

// ---------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------

/// A minimal 2-layer board: one 20 mm GND track (0.25 mm), one GND via, one
/// footprint with a GND pad and an unconnected pad.
const BOARD: &str = r#"(kicad_pcb
  (version 20241229)
  (generator "pcbnew")
  (generator_version "9.0")
  (general (thickness 1.6) (legacy_teardrops no))
  (paper "A4")
  (layers
    (0 "F.Cu" signal)
    (2 "B.Cu" signal)
    (5 "F.SilkS" user "F.Silkscreen")
    (25 "Edge.Cuts" user)
  )
  (net 0 "")
  (net 1 "GND")
  (net 2 "VCC")
  (net 3 "unconnected-(U1-Pad2)")
  (segment (start 100 100) (end 120 100) (width 0.25) (layer "F.Cu") (net 1))
  (via (at 110 100) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1))
  (segment (start 100 105) (end 120 105) (width 0.25) (layer "F.Cu") (net 0))
  (footprint "test:fp"
    (layer "F.Cu")
    (at 130 100)
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "GND"))
    (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu") (net 3 "unconnected-(U1-Pad2)"))
  )
)"#;

fn load_ctx() -> Rc<BoardCtx> {
    let board = kicad_pcb::load_board_bytes(BOARD.as_bytes(), "test.kicad_pcb").unwrap();
    let mut visible = kicad_pcb::lset::Lset::new();
    visible.parse_hex("ffffffff_ffffffff_ffffffff_ffffffff");
    BoardCtx::new(board, visible, BTreeSet::new(), None)
}

fn project_json() -> serde_json::Value {
    serde_json::json!({
        "meta": { "version": 3 },
        "net_settings": {
            "meta": { "version": 5 },
            "classes": [
                {
                    "name": "Default",
                    "priority": 2147483647,
                    // The Default netclass never paints (HasPcbColor() is
                    // false for the default class, netclass.h:185).
                    "pcb_color": "rgb(255, 0, 255)",
                    "clearance": 0.2,
                    "track_width": 0.2
                },
                { "name": "Power", "priority": 0, "pcb_color": "rgb(0, 255, 0)" },
                { "name": "Blue",  "priority": 5, "pcb_color": "rgb(0, 0, 255)" },
                { "name": "NoColor", "priority": 1 }
            ],
            "net_colors": { "VCC": "rgb(255, 255, 0)" },
            "netclass_assignments": { "GND": ["Blue", "Power"] },
            "netclass_patterns": [
                { "pattern": "unconnected-*", "netclass": "Blue" }
            ]
        }
    })
}

fn track_item(ctx: &Rc<BoardCtx>) -> Rc<PcbItem> {
    PcbItem::new(ctx.clone(), ItemRef::BoardTrack(0))
}

fn via_item(ctx: &Rc<BoardCtx>) -> Rc<PcbItem> {
    PcbItem::new(ctx.clone(), ItemRef::BoardTrack(1))
}

fn pad_item(ctx: &Rc<BoardCtx>, pad: usize) -> Rc<PcbItem> {
    PcbItem::new(ctx.clone(), ItemRef::FpPad(0, pad))
}

fn color(r: f64, g: f64, b: f64) -> Color4d {
    Color4d::new(r, g, b, 1.0)
}

// ---------------------------------------------------------------------
// net_name_label_plan (renderNetNameForSegment math)
// ---------------------------------------------------------------------

#[test]
fn label_plan_hides_short_segments() {
    let viewport = Box2D::new(Vector2D::new(0.0, 0.0), Vector2D::new(1e9, 1e9));
    // length < width * strlen("GND") → no label.
    let plan = net_name_label_plan(
        Vector2I::new(0, 0),
        Vector2I::new(700_000, 0),
        250_000,
        &viewport,
        "GND",
    );
    assert!(plan.is_none(), "3 chars x 0.25mm > 0.7mm segment");

    // Exactly at the limit passes (strict '<' in the C++).
    let plan = net_name_label_plan(
        Vector2I::new(0, 0),
        Vector2I::new(750_000, 0),
        250_000,
        &viewport,
        "GND",
    );
    assert!(plan.is_some());
}

#[test]
fn label_plan_horizontal_repeats_by_viewport_width() {
    // Viewport 10 mm wide; 30 mm horizontal segment → KiROUND(30/10) = 3
    // names at 1/4, 2/4, 3/4 of the segment.
    let viewport = Box2D::new(
        Vector2D::new(0.0, -5e6),
        Vector2D::new(f64::from(mm_to_iu(10.0)), 1e7),
    );
    let a = Vector2I::new(0, 0);
    let b = Vector2I::new(mm_to_iu(30.0), 0);
    let plan = net_name_label_plan(a, b, 250_000, &viewport, "GND").unwrap();

    assert_eq!(plan.orientation, ANGLE_HORIZONTAL);
    assert_eq!(plan.text_size, 250_000.0);
    assert_eq!(plan.pen_width, 250_000.0 / 12.0);

    // Only the position inside the 10mm viewport survives Contains().
    assert_eq!(plan.positions, vec![Vector2I::new(mm_to_iu(7.5), 0)]);
}

#[test]
fn label_plan_vertical_and_oblique_orientation() {
    let viewport = Box2D::new(Vector2D::new(-1e9, -1e9), Vector2D::new(2e9, 2e9));

    let plan = net_name_label_plan(
        Vector2I::new(0, 0),
        Vector2I::new(0, mm_to_iu(20.0)),
        250_000,
        &viewport,
        "GND",
    )
    .unwrap();
    assert_eq!(plan.orientation, ANGLE_VERTICAL);
    assert_eq!(plan.positions, vec![Vector2I::new(0, mm_to_iu(10.0))]);

    // 45° down-right: textOrientation = -EDA_ANGLE(segV) normalized to
    // (-90, 90]: -(45°) = -45°.
    let plan = net_name_label_plan(
        Vector2I::new(0, 0),
        Vector2I::new(mm_to_iu(20.0), mm_to_iu(20.0)),
        250_000,
        &viewport,
        "GND",
    )
    .unwrap();
    assert_eq!(plan.orientation, -EdaAngle::from_degrees(45.0));
}

#[test]
fn label_plan_positions_outside_viewport_filtered() {
    // Viewport far away from the segment: plan exists, no positions drawn.
    let viewport = Box2D::new(Vector2D::new(1e9, 1e9), Vector2D::new(1e6, 1e6));
    let plan = net_name_label_plan(
        Vector2I::new(0, 0),
        Vector2I::new(mm_to_iu(20.0), 0),
        250_000,
        &viewport,
        "GND",
    )
    .unwrap();
    assert!(plan.positions.is_empty());
}

// ---------------------------------------------------------------------
// Netname-layer LOD gates
// ---------------------------------------------------------------------

/// A view whose viewport covers the fixture board around (100,100)..(135,100) mm.
fn make_view(ctx: &Rc<BoardCtx>, scale: f64) -> View {
    let gal = RasterGal::new(800, 600, &GalDisplayOptions::default()).unwrap();
    let mut view = View::new();
    view.set_gal(Rc::new(RefCell::new(gal)));

    let mut painter = PcbPainter::new();
    painter.display.net_names_mode = 3;
    view.set_painter(Rc::new(RefCell::new(painter)));

    let _ = ctx;
    view.set_layer_visible(LAYER_TRACKS, true);
    view.set_layer_visible(LAYER_VIAS, true);
    view.set_layer_visible(LAYER_PADS, true);

    // PCB_VIEW-style boundary so set_center is not clamped.
    let pos = f64::from(i32::MIN);
    let size = f64::from(i32::MAX) - f64::from(i32::MIN);
    view.set_boundary(Box2D::new(Vector2D::new(pos, pos), Vector2D::new(size, size)));

    view.set_scale(scale);
    view.set_center(Vector2D::new(
        f64::from(mm_to_iu(110.0)),
        f64::from(mm_to_iu(100.0)),
    ));
    view
}

#[test]
fn track_netname_lod_gates() {
    let ctx = load_ctx();
    let track = track_item(&ctx);
    let netname_layer = get_netname_layer(F_CU);

    // Wide open view: LOD = threshold/width = 4mm / 0.25mm = 16; the item
    // draws when the view scale exceeds it (VIEW::drawItem compares
    // ViewGetLOD > scale → skip).
    let view = make_view(&ctx, 0.001);
    let lod = track.view_get_lod(netname_layer, &view);
    assert!((lod - 16.0).abs() < 1e-9, "lod = {lod}");

    // The copper layer itself has no such gate.
    assert_eq!(track.view_get_lod(F_CU, &view), 0.0);

    // Unconnected (net 0) tracks never show a netname.
    let no_net = PcbItem::new(ctx.clone(), ItemRef::BoardTrack(2));
    assert_eq!(no_net.view_get_lod(netname_layer, &view), LOD_HIDE);

    // ClipLine gate nuance ported exactly: a segment wholly on one side of
    // the viewport is *fast-rejected without endpoint modification*
    // (Cohen-Sutherland), so the `(end-start) == 0` hide does NOT fire —
    // the labels are instead filtered per-position at paint time
    // (viewport.Contains). The gate only hides corner-grazing segments
    // whose clip collapses to a point.
    let mut far_view = make_view(&ctx, 10.0);
    far_view.set_center(Vector2D::new(0.0, 0.0));
    let lod = track.view_get_lod(netname_layer, &far_view);
    assert!((lod - 16.0).abs() < 1e-9, "fast-reject keeps the LOD value, lod = {lod}");
}

#[test]
fn via_and_pad_netname_lod_thresholds() {
    let ctx = load_ctx();
    let view = make_view(&ctx, 0.001);

    // Via: threshold 10mm / width 0.6mm.
    let via = via_item(&ctx);
    let lod = via.view_get_lod(LAYER_VIA_NETNAMES, &view);
    assert!((lod - 10.0 / 0.6).abs() < 1e-6, "lod = {lod}");

    // Pad: threshold 0.5mm / min bbox side 1mm.
    let pad = pad_item(&ctx, 0);
    let lod = pad.view_get_lod(LAYER_PAD_NETNAMES, &view);
    assert!((lod - 0.5).abs() < 1e-9, "lod = {lod}");
}

// ---------------------------------------------------------------------
// GetColor: net color modes
// ---------------------------------------------------------------------

fn painter_with_colors() -> PcbPainter {
    let mut p = PcbPainter::new();
    p.settings.base.layer_colors.insert(F_CU, color(0.5, 0.0, 0.0));
    p.settings.base.layer_colors.insert(B_CU, color(0.0, 0.5, 0.0));
    p.settings.base.layer_colors.insert(F_SILKS, color(0.9, 0.9, 0.9));
    p.settings.base.set_highlight_factor(0.5);
    p.settings.base.set_select_factor(0.75);
    p.settings.base.update();
    p
}

#[test]
fn net_color_mode_all_uses_net_and_netclass_colors() {
    use kicad_pcb_painter::display_options::NetColorMode;

    let ctx = load_ctx();
    let track = track_item(&ctx);
    let mut p = painter_with_colors();

    // OFF / RATSNEST (no highlight): plain layer color.
    for mode in [NetColorMode::Off, NetColorMode::Ratsnest] {
        p.settings.net_color_mode = mode;
        p.settings.net_colors.insert(1, color(1.0, 1.0, 0.0));
        assert_eq!(p.settings.get_color(Some(&*track), F_CU), color(0.5, 0.0, 0.0));
    }

    // ALL + explicit net color.
    p.settings.net_color_mode = NetColorMode::All;
    assert_eq!(p.settings.get_color(Some(&*track), F_CU), color(1.0, 1.0, 0.0));

    // ALL + netclass fallback (no explicit color).
    p.settings.net_colors.clear();
    p.settings.netclass_pcb_colors.insert(1, color(0.0, 1.0, 0.0));
    assert_eq!(p.settings.get_color(Some(&*track), F_CU), color(0.0, 1.0, 0.0));

    // ALL + no colors at all → layer color.
    p.settings.netclass_pcb_colors.clear();
    assert_eq!(p.settings.get_color(Some(&*track), F_CU), color(0.5, 0.0, 0.0));

    // The ALL branch only applies to copper layers.
    p.settings.net_colors.insert(1, color(1.0, 1.0, 0.0));
    assert_eq!(
        p.settings.get_color(Some(&*track), F_SILKS),
        color(0.9, 0.9, 0.9)
    );
}

#[test]
fn net_color_mode_all_highlight_and_selection() {
    use kicad_pcb_painter::display_options::NetColorMode;

    let ctx = load_ctx();
    let track = track_item(&ctx);
    let mut p = painter_with_colors();
    p.settings.net_color_mode = NetColorMode::All;
    let net = color(1.0, 1.0, 0.0);
    p.settings.net_colors.insert(1, net);

    // Highlighted net: netColor.Brighten( m_highlightFactor ).
    p.settings.base.set_highlight(true, 1, false);
    assert_eq!(p.settings.get_color(Some(&*track), F_CU), brightened(net, 0.5));

    // Highlight enabled on another net: netColor.Darken( 1 - factor ).
    p.settings.base.set_highlight(true, 2, false);
    assert_eq!(p.settings.get_color(Some(&*track), F_CU), darkened(net, 0.5));

    // Selection brightening overrides highlighting.
    track.selected.set(true);
    assert_eq!(p.settings.get_color(Some(&*track), F_CU), brightened(net, 0.75));
    track.selected.set(false);
}

#[test]
fn single_net_highlight_uses_precomputed_maps() {
    let ctx = load_ctx();
    let track = track_item(&ctx);
    let mut p = painter_with_colors();
    // RATSNEST mode (the default): highlight uses m_layerColorsHi/Dark.
    let base = color(0.5, 0.0, 0.0);

    p.settings.base.set_highlight(true, 1, false);
    assert_eq!(
        p.settings.get_color(Some(&*track), F_CU),
        brightened(base, 0.5),
        "m_layerColorsHi[F_Cu] = layer color brightened by highlightFactor"
    );

    p.settings.base.set_highlight(true, 2, false);
    assert_eq!(
        p.settings.get_color(Some(&*track), F_CU),
        darkened(base, 0.5),
        "m_layerColorsDark[F_Cu] = layer color darkened by 1-highlightFactor"
    );
}

#[test]
fn selection_and_brightened_branches() {
    let ctx = load_ctx();
    let track = track_item(&ctx);
    let p = painter_with_colors();
    let base = color(0.5, 0.0, 0.0);

    // IsBrightened: Brightened( m_selectFactor ).WithAlpha( 0.8 ).
    track.brightened.set(true);
    let mut expected = brightened(base, 0.75);
    expected.a = 0.8;
    assert_eq!(p.settings.get_color(Some(&*track), F_CU), expected);
    track.brightened.set(false);

    // IsSelected: m_layerColorsSel (precomputed by RENDER_SETTINGS::update).
    track.selected.set(true);
    let expected = p.settings.base.layer_colors_sel.get(&F_CU).copied().unwrap();
    assert_eq!(p.settings.get_color(Some(&*track), F_CU), expected);
    track.selected.set(false);
}

// ---------------------------------------------------------------------
// net_settings plumbing (.kicad_pro → netcode maps)
// ---------------------------------------------------------------------

#[test]
fn project_net_colors_resolution() {
    let ctx = load_ctx();
    let mut p = PcbPainter::new();

    kicad_pcb_painter::net_colors::load_project_net_colors(
        &mut p.settings,
        &ctx.board,
        Some(&project_json()),
    );

    // Explicit net_colors: VCC (netcode 2) → yellow.
    assert_eq!(p.settings.net_colors.get(&2), Some(&color(1.0, 1.0, 0.0)));
    assert_eq!(p.settings.net_colors.len(), 1);

    // GND is assigned [Blue(prio 5), Power(prio 0)]: the aggregate takes the
    // highest-priority (lowest number) class that defines a PCB color →
    // Power green (makeEffectiveNetclass fills lowest→highest priority).
    assert_eq!(
        p.settings.netclass_pcb_colors.get(&1),
        Some(&color(0.0, 1.0, 0.0))
    );

    // unconnected-(U1-Pad2) matches the "unconnected-*" pattern → Blue.
    assert_eq!(
        p.settings.netclass_pcb_colors.get(&3),
        Some(&color(0.0, 0.0, 1.0))
    );

    // VCC has no netclass assignment → Default → never a netclass color.
    assert_eq!(p.settings.netclass_pcb_colors.get(&2), None);

    // No project → both maps empty.
    kicad_pcb_painter::net_colors::load_project_net_colors(&mut p.settings, &ctx.board, None);
    assert!(p.settings.net_colors.is_empty());
    assert!(p.settings.netclass_pcb_colors.is_empty());
}

// ---------------------------------------------------------------------
// Raster smoke: netname text really rasterizes through BitmapText
// ---------------------------------------------------------------------

fn lit_pixels(gal: &RasterGal) -> usize {
    let pixmap = gal.screen_pixmap();
    pixmap
        .pixels()
        .iter()
        .filter(|p| p.red() > 0 || p.green() > 0 || p.blue() > 0)
        .count()
}

fn render_layer(
    item: &Rc<PcbItem>,
    layer: i32,
    painter: &mut PcbPainter,
    look_at_mm: (f64, f64),
) -> usize {
    use kicad_view::painter::Painter;

    let mut gal = RasterGal::new(400, 300, &GalDisplayOptions::default()).unwrap();
    gal.set_world_unit_length(1.0);
    gal.set_screen_dpi(1.0);
    // 5e-5 px per IU: the 400x300 canvas covers 8mm x 6mm of board.
    gal.set_zoom_factor(5e-5);
    gal.set_look_at_point(Vector2D::new(
        look_at_mm.0 * 1e6,
        look_at_mm.1 * 1e6,
    ));
    gal.set_clear_color(Color4d::new(0.0, 0.0, 0.0, 1.0));
    gal.compute_world_screen_matrix();

    gal.begin_drawing();
    let drew = painter.draw(&**item as &dyn ViewItem, layer, &mut gal);
    gal.end_drawing();
    assert!(drew, "painter did not accept the item");
    lit_pixels(&gal)
}

#[test]
fn netname_text_rasterizes() {
    let ctx = load_ctx();
    let track = track_item(&ctx);

    let mut p = painter_with_colors();
    p.settings
        .base
        .layer_colors
        .insert(get_netname_layer(F_CU), Color4d::new(1.0, 1.0, 1.0, 1.0));
    p.settings.base.update();

    // net names off (mode < 2 for tracks): nothing.
    p.display.net_names_mode = 1;
    assert_eq!(
        render_layer(&track, get_netname_layer(F_CU), &mut p, (110.0, 100.0)),
        0
    );

    // mode 2 (tracks): the GND label strokes pixels.
    p.display.net_names_mode = 2;
    let lit = render_layer(&track, get_netname_layer(F_CU), &mut p, (110.0, 100.0));
    assert!(lit > 20, "expected stroked netname pixels, got {lit}");
}

#[test]
fn pad_number_and_netname_rasterize() {
    let ctx = load_ctx();
    let pad = pad_item(&ctx, 0);

    let mut p = painter_with_colors();
    p.settings
        .base
        .layer_colors
        .insert(LAYER_PAD_NETNAMES, Color4d::new(1.0, 1.0, 1.0, 1.0));
    p.settings.base.update();

    // Everything off: nothing on the pad netname layer.
    p.display.net_names_mode = 0;
    p.display.pad_numbers = false;
    assert_eq!(render_layer(&pad, LAYER_PAD_NETNAMES, &mut p, (130.0, 100.0)), 0);

    // Pad numbers only.
    p.display.pad_numbers = true;
    let numbers_only = render_layer(&pad, LAYER_PAD_NETNAMES, &mut p, (130.0, 100.0));
    assert!(numbers_only > 5, "pad number pixels: {numbers_only}");

    // Numbers + netname (mode 1 = pads): strictly more ink.
    p.display.net_names_mode = 1;
    let both = render_layer(&pad, LAYER_PAD_NETNAMES, &mut p, (130.0, 100.0));
    assert!(both > numbers_only, "expected netname + number ({both} vs {numbers_only})");
}
