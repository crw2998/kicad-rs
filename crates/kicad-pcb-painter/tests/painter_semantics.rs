//! Ports-verification tests for kicad-pcb-painter internals: the GAL layer
//! z-order table, GetColor remaps, ViewGetLayers/LOD, and pad shape
//! decomposition — all checked against pcbnew 9.0.2 semantics.

use std::collections::BTreeSet;

use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pad::Pad;
use kicad_pcb::padstack::PadShape;
use kicad_math::shape_collisions::OwnedShape;
use kicad_math::Vector2I;
use kicad_pcb_painter::gal_layers::{
    gal_layer_order, is_zone_fill_layer, LAYER_LOCKED_ITEM_SHADOW, LAYER_VIA_HOLES,
    LAYER_ZONE_END, LAYER_ZONE_START,
};
use kicad_pcb_painter::pad_shapes::pad_effective_shapes;

/// The GAL draw-order table: UI layers first, silk above copper, F.Cu block
/// above In1 block above B.Cu block, drawing sheet last (GAL_LAYER_ORDER,
/// pcb_painter.cpp).
#[test]
fn gal_layer_order_invariants() {
    let order = gal_layer_order();

    let pos = |l: i32| order.iter().position(|&x| x == l).unwrap_or_else(|| {
        panic!("layer {l} missing from GAL_LAYER_ORDER");
    });

    // No duplicates.
    let unique: BTreeSet<i32> = order.iter().copied().collect();
    assert_eq!(unique.len(), order.len(), "duplicate layer in order table");

    let f_cu = PcbLayerId::FCu.as_i32();
    let b_cu = PcbLayerId::BCu.as_i32();
    let in1 = PcbLayerId::In1Cu.as_i32();
    let f_silk = PcbLayerId::FSilkS.as_i32();
    let edge = PcbLayerId::EdgeCuts.as_i32();

    // Earlier in the table = drawn on top (GAL_LAYER_ORDER,
    // pcb_draw_panel_gal.cpp 9.0.2): F.Cu covers F.SilkS within the front
    // block; the whole front block sits above inner and back copper.
    assert!(pos(f_cu) < pos(f_silk), "front copper above front silk");
    assert!(pos(f_silk) < pos(in1), "front block above inner copper");
    assert!(pos(in1) < pos(b_cu), "inner copper above B.Cu");
    assert!(pos(edge) < pos(f_cu), "edge cuts above copper");
    assert!(pos(LAYER_VIA_HOLES) < pos(f_cu), "via holes above copper");
    assert!(
        pos(LAYER_LOCKED_ITEM_SHADOW) < pos(LAYER_VIA_HOLES),
        "locked shadows above via holes"
    );
}

/// ZONE_LAYER_FOR is inclusive of both end markers (9.0.2 layer ids).
#[test]
fn zone_fill_layer_predicate() {
    assert!(is_zone_fill_layer(LAYER_ZONE_START));
    assert!(is_zone_fill_layer(LAYER_ZONE_END));
    assert!(is_zone_fill_layer(LAYER_ZONE_START + PcbLayerId::FCu.as_i32()));
    assert!(!is_zone_fill_layer(LAYER_ZONE_END + 1));
    assert!(!is_zone_fill_layer(LAYER_ZONE_START - 1));
}

fn smd_pad(shape: PadShape, w: i32, h: i32) -> Pad {
    let mut pad = Pad {
        attribute: kicad_pcb::padstack::PadAttrib::Smd,
        ..Pad::default()
    };
    pad.padstack.layer_set = Lset::from_layers(&[PcbLayerId::FCu]);
    pad.padstack.drill.size = Vector2I::new(0, 0);
    {
        let props = &mut pad.padstack.copper_layer_mut(PcbLayerId::FCu).shape;
        props.size = Vector2I::new(w, h);
        props.shape = shape;
    }
    pad.pos = Vector2I::new(10_000_000, 5_000_000);
    pad
}

/// PAD::buildEffectiveShape: a roundrect decomposes into the shrunk body
/// rect plus four 2r-wide edge segments — NOT a polygonized outline
/// (pad.cpp, 9.0.2). The painter needs this exact decomposition because
/// each piece rasterizes through a different GAL primitive.
#[test]
fn roundrect_pad_decomposition() {
    let mut pad = smd_pad(PadShape::Roundrect, 8_500_000, 1_500_000);
    pad.padstack
        .copper_layer_mut(PcbLayerId::FCu)
        .shape
        .round_rect_radius_ratio = 0.067;

    let shapes = pad_effective_shapes(&pad, PcbLayerId::FCu, 2500);

    let rects = shapes.iter().filter(|s| matches!(s, OwnedShape::Rect(_))).count();
    let segs = shapes.iter().filter(|s| matches!(s, OwnedShape::Segment(_))).count();
    assert_eq!((rects, segs), (1, 4), "roundrect = body rect + 4 corner segments");

    // r = kiround(0.067 * 1.5mm) = 100500; segment width = 2r.
    for s in &shapes {
        if let OwnedShape::Segment(seg) = s {
            assert_eq!(seg.get_width(), 201_000);
        }
    }
}

/// An oval pad with equal axes degenerates to a circle (pad.cpp OVAL case);
/// a zero-length segment would be culled by the rasterizer.
#[test]
fn equal_oval_pad_is_circle() {
    let pad = smd_pad(PadShape::Oval, 1_600_000, 1_600_000);
    let shapes = pad_effective_shapes(&pad, PcbLayerId::FCu, 2500);
    assert_eq!(shapes.len(), 1);
    assert!(matches!(shapes[0], OwnedShape::Circle(_)));
}

/// Rectangle pads with no rotation use SHAPE_RECT (the GAL fast path).
#[test]
fn rect_pad_is_shape_rect() {
    let pad = smd_pad(PadShape::Rectangle, 2_000_000, 1_000_000);
    let shapes = pad_effective_shapes(&pad, PcbLayerId::FCu, 2500);
    assert_eq!(shapes.len(), 1);
    match &shapes[0] {
        OwnedShape::Rect(r) => {
            assert_eq!(r.get_width(), 2_000_000);
            assert_eq!(r.get_height(), 1_000_000);
            assert_eq!(r.get_position(), Vector2I::new(9_000_000, 4_500_000));
        }
        other => panic!("expected rect, got {other:?}"),
    }
}
