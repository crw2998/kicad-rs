//! The PLACEMENT commands — moving footprints around the board so the agent can
//! lay parts out before routing. Three commands:
//!
//! - `place`: move one footprint (or a batch via `--from`) so its origin lands
//!   at an absolute (x,y) mm, with an optional absolute rotation.
//! - `autoplace`: a naive SEED placement that unstacks parts onto a grid so the
//!   agent has something un-overlapping to refine.
//! - `place-check`: a placement-quality surface — footprint overlaps, off-board
//!   parts, total ratsnest length, and ratsnest crossings.
//!
//! ## The footprint-move problem
//!
//! The board parser bakes the footprint transform into every child: each pad's
//! `pos`, every graphic shape's points, and every field/text's position are
//! stored ABSOLUTE on the board. There is no `Footprint::move`. So moving a
//! footprint is "transform every child", not "set `fp.pos`":
//!
//! - translate: add `delta` to `fp.pos` and to every child absolute point.
//! - rotate: rotate every child point about the footprint origin by the
//!   orientation delta, bump each pad's padstack orientation, set
//!   `fp.orientation`.
//! - flip (`--side`): mirror every child about the origin AND move every child
//!   to its opposite layer — pad layer sets, silk/fab/courtyard/mask/paste
//!   graphics, text mirror flags, the footprint's own layer and orientation.
//!   This is a port of `FOOTPRINT::Flip`; see the FLIP section below for why
//!   half of it (the layer half) is the electrically load-bearing half.
//!
//! `translate_footprint` is the rock-solid core (it must leave the footprint
//! internally intact — pads still coincident with their silk/courtyard). The
//! rotation path reuses the same point-visitor + `rotate_point_about`.

use kicad_math::eda_angle::{EdaAngle, EdaAngleUnit, ANGLE_0, ANGLE_180};
use kicad_math::shape_arc::FlipDirection;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::trigo::rotate_point_about;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::Board;
use kicad_pcb::footprint::{Footprint, FootprintGraphicItem, FP_IS_LOCKED};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use serde_json::{json, Value};

use crate::connect::ratsnest;
use crate::geom::Rect;
use crate::load::{die, iu_mm, load};
use crate::route::{mm_to_iu, write_board};
use crate::state_tag;

// ---------------------------------------------------------------------------
// The point visitor — the heart of a correct footprint move.
//
// `for_each_point` calls `f` with a `&mut Vector2I` for EVERY absolute point a
// footprint stores: each pad position, and every geometry point of every
// graphic child and field/text. Translate and rotate are both expressed as a
// single pass over this visitor, so the two operations can never disagree about
// which points belong to the footprint.
// ---------------------------------------------------------------------------

/// Visit every absolute point of one footprint child graphic.
fn visit_graphic_points(g: &mut FootprintGraphicItem, f: &mut impl FnMut(&mut Vector2I)) {
    match g {
        FootprintGraphicItem::Shape(s) => visit_shape_points(&mut s.shape, f),
        FootprintGraphicItem::Text(t) => f(&mut t.text.pos),
        FootprintGraphicItem::Textbox(tb) => {
            // A textbox is a rectangle shape plus its text origin.
            visit_shape_points(&mut tb.shape.shape, f);
            f(&mut tb.text.pos);
        }
        // The remaining child kinds (tables, dimensions, ref images, barcodes,
        // points) do not appear in the boards this harness handles; they carry
        // their own geometry we do not attempt to move. They are rare on real
        // footprints; `place-check` would still flag a gross mismatch.
        _ => {}
    }
}

/// Visit every absolute geometry point of an `EdaShape` (covers fp_line,
/// fp_circle, fp_arc, fp_poly, beziers). For arcs we move the cached
/// `arc_mid_data` triplet WITH the live points so the serializer's
/// no-churn fast-path (`get_arc_mid`) stays consistent after the move.
fn visit_shape_points(s: &mut kicad_eda::eda_shape::EdaShape, f: &mut impl FnMut(&mut Vector2I)) {
    use kicad_eda::eda_shape::ShapeT;

    f(&mut s.start);
    f(&mut s.end);
    match s.shape {
        ShapeT::Arc => {
            f(&mut s.arc_center);
            f(&mut s.arc_mid_data.mid);
            f(&mut s.arc_mid_data.start);
            f(&mut s.arc_mid_data.end);
            f(&mut s.arc_mid_data.center);
        }
        ShapeT::Bezier => {
            f(&mut s.bezier_c1);
            f(&mut s.bezier_c2);
            for p in s.bezier_points.iter_mut() {
                f(p);
            }
        }
        ShapeT::Poly => {
            // Polygons are mutated through the dedicated set transform below;
            // points are not individually addressable here.
        }
        _ => {}
    }
}

/// Apply `xform` (translate or rotate) to a whole footprint: `fp.pos`, every
/// pad, every graphic, every field, and every footprint-owned zone (keepout /
/// rule area). Polygon shapes are routed through a
/// matching `poly_xform` (move_by / rotate) because their points are not
/// `&mut`-addressable one at a time.
fn transform_footprint(
    fp: &mut Footprint,
    mut xform: impl FnMut(&mut Vector2I),
    mut poly_xform: impl FnMut(&mut kicad_math::shape_poly_set::ShapePolySet),
) {
    xform(&mut fp.pos);

    for pad in fp.pads.iter_mut() {
        xform(&mut pad.pos);
    }

    for g in fp.drawings.iter_mut() {
        visit_graphic_points(g, &mut xform);
        if let FootprintGraphicItem::Shape(s) = g {
            if matches!(s.shape.shape, kicad_eda::eda_shape::ShapeT::Poly) {
                poly_xform(&mut s.shape.poly);
            }
        }
    }

    for field in fp.fields.iter_mut() {
        xform(&mut field.text.text.pos);
    }

    // Footprint-owned zones (`m_zones`: rule areas / keepouts, and any copper
    // zone a library footprint carries). Their outlines are stored ABSOLUTE on
    // the board exactly like pads, so they must follow the part — the C++
    // `FOOTPRINT::Move`/`Rotate` move every `m_zones` child with the footprint
    // (UNVERIFIED against C++ source; the PNS port syncs `fp.zones` in board
    // coordinates, `pns_board_iface.rs:172`, and the DRC tests them where they
    // lie). Before this, a keepout stayed wherever the part was first seeded:
    // a phantom `items_not_allowed` near the origin, and NO protection at the
    // part's real location. [notes E5]
    for zone in fp.zones.iter_mut() {
        poly_xform(&mut zone.poly);
        for fill in zone.filled_polys_list.values_mut() {
            poly_xform(fill);
        }
    }
}

/// TRANSLATE a footprint by `delta` (IU). The rock-solid core: every absolute
/// point — `fp.pos`, pads, graphics, fields — shifts by the same vector, so the
/// footprint stays internally intact (pads remain coincident with silk and
/// courtyard).
pub(crate) fn translate_footprint(fp: &mut Footprint, delta: Vector2I) {
    transform_footprint(
        fp,
        |p| *p += delta,
        |poly| poly.move_by(delta),
    );
}

/// ROTATE a footprint about `center` (IU) by `angle`, and bump each pad's
/// padstack orientation + the footprint orientation by the same delta. Reuses
/// the same point visitor as translate, so silk/pads stay coincident.
pub(crate) fn rotate_footprint(fp: &mut Footprint, center: Vector2I, angle: EdaAngle) {
    transform_footprint(
        fp,
        |p| rotate_point_about(p, center, angle),
        |poly| poly.rotate(angle, center),
    );
    for pad in fp.pads.iter_mut() {
        pad.padstack.orientation = (pad.padstack.orientation + angle).normalize();
    }
    fp.orientation = (fp.orientation + angle).normalize();
}

// ---------------------------------------------------------------------------
// FLIP — the real `--side` transform [review place --side bottom]
//
// Until round 6, `place --side bottom` set the footprint's LAYER FLAG and
// nothing else: `locate` reported `side: "back"` while every pad's layer set
// still read F.Cu. That is an electrically WRONG board with no diagnostic —
// `netcheck` agrees with the netlist because connectivity is computed from pads
// that are on the wrong copper. What follows is a port of `FOOTPRINT::Flip`
// (`pcbnew/footprint.cpp:2981`) and the child `Flip()`s it calls, so the side
// change is a genuine mirror.
//
// WHICH AXIS: `place --side` is exactly KiCad's "set this footprint's layer
// property", i.e. `FOOTPRINT::SetLayerAndFlip` (`footprint.cpp:2972`):
//
//     if( aLayer != GetLayer() )
//         Flip( GetPosition(), FLIP_DIRECTION::LEFT_RIGHT );
//
// so the mirror centre is the footprint's OWN position and the direction is
// LEFT_RIGHT. That is the only choice that leaves the origin where `place --at`
// just put it (`Flip` mirrors `m_pos.y` about `aCentre.y`, which is a no-op when
// the two coincide), which is what every other part of `place`'s contract
// assumes. The `if` matters too: flipping an already-bottom part is a no-op, so
// `place --side bottom` stays idempotent.
//
// WHAT WE REFUSE: `flip_blockers` lists the children this model cannot mirror
// faithfully (exotic graphic kinds, ellipse shapes). `place` refuses the whole
// command when any is present rather than writing a half-mirrored part.
// ---------------------------------------------------------------------------

/// `MIRROR( VECTOR2I& aPoint, const VECTOR2I& aMirrorRef, FLIP_DIRECTION )`
/// (`include/mirror.h`) — the primitive every `Flip()` below is built on.
fn mirror_point(p: &mut Vector2I, centre: Vector2I, dir: FlipDirection) {
    match dir {
        FlipDirection::LeftRight => p.x = 2 * centre.x - p.x,
        FlipDirection::TopBottom => p.y = 2 * centre.y - p.y,
    }
}

/// `for( PCB_LAYER_ID layer : GetLayerSet() ) flipped.set( FlipLayer( layer ) )`
/// — the idiom `PAD::Flip` (`pad.cpp:1529`) and `ZONE::Flip` (`zone.cpp:1204`)
/// both use. `PcbLayerId::flipped` is `FlipLayer()` from `common/layer_id.cpp`;
/// `BOARD::FlipLayer` (`board.cpp:930`) consults the board's own opposite-layer
/// map, which for a standard stackup is the same mapping.
fn flipped_lset(ls: &Lset, cu_layers: i32) -> Lset {
    let mut out = Lset::new();
    for l in ls.iter() {
        out.set(l.flipped(cu_layers));
    }
    out
}

/// `EDA_SHAPE::flip` (`common/eda_shape.cpp:1112`).
///
/// NOTE(kicad parity): for an ARC the C++ mirrors start/end/centre and then
/// `std::swap`s the ends, because mirroring reverses the winding.
/// `set_arc_geometry` performs that same normalisation itself AND rebuilds both
/// the centre and the cached mid triplet, which keeps the serializer's
/// `get_arc_mid()` fast path valid — mirroring the raw points in place would
/// leave a stale cache behind.
fn mirror_shape(s: &mut kicad_eda::eda_shape::EdaShape, centre: Vector2I, dir: FlipDirection) {
    use kicad_eda::eda_shape::ShapeT;

    match s.shape {
        ShapeT::Segment | ShapeT::Rectangle | ShapeT::Circle => {
            mirror_point(&mut s.start, centre, dir);
            mirror_point(&mut s.end, centre, dir);
        }
        ShapeT::Arc => {
            let mut start = s.start;
            let mut mid = s.get_arc_mid();
            let mut end = s.end;
            mirror_point(&mut start, centre, dir);
            mirror_point(&mut mid, centre, dir);
            mirror_point(&mut end, centre, dir);
            s.set_arc_geometry(start, mid, end);
        }
        ShapeT::Poly => s.poly.mirror(centre, dir),
        ShapeT::Bezier => {
            mirror_point(&mut s.start, centre, dir);
            mirror_point(&mut s.end, centre, dir);
            mirror_point(&mut s.bezier_c1, centre, dir);
            mirror_point(&mut s.bezier_c2, centre, dir);
            for p in s.bezier_points.iter_mut() {
                mirror_point(p, centre, dir);
            }
        }
        // Ellipse / EllipseArc / Undefined: `flip_blockers` refuses the whole
        // command before we get here, so this arm is unreachable in practice.
        _ => {}
    }
}

/// `PCB_TEXT::Flip` (`pcbnew/pcb_text.cpp:478`) — mirror the text origin, take
/// the angle to its mirror image, flip the layer, and toggle the MIRRORED
/// rendering flag when the layer is side-specific (that is what makes bottom
/// silkscreen read correctly through the board).
fn flip_pcb_text(t: &mut kicad_pcb::pcb_text::PcbText, centre: Vector2I, dir: FlipDirection, cu_layers: i32) {
    match dir {
        FlipDirection::LeftRight => {
            t.text.pos.x = 2 * centre.x - t.text.pos.x;
            t.text.attrs.angle = -t.text.attrs.angle;
        }
        FlipDirection::TopBottom => {
            t.text.pos.y = 2 * centre.y - t.text.pos.y;
            t.text.attrs.angle = ANGLE_180 - t.text.attrs.angle;
        }
    }

    t.item.layer = t.item.layer.flipped(cu_layers);

    // `BOARD_ITEM::IsSideSpecific` (`board_item.cpp:212`): the item's layer set
    // intersected with `LSET::SideSpecificMask()` (`lset.cpp:736`).
    if Lset::side_specific_mask().test(t.item.layer) {
        t.text.attrs.mirrored = !t.text.attrs.mirrored;
    }
}

/// `mirrorBitFlags` (the lambda inside `PAD::Flip`, `pcbnew/pad.cpp:1493`):
/// swap bits `a` and `b` of `bitfield`.
fn mirror_bit_flags(bitfield: &mut i32, a: i32, b: i32) {
    let temp = *bitfield & a != 0;

    if *bitfield & b != 0 {
        *bitfield |= a;
    } else {
        *bitfield &= !a;
    }

    if temp {
        *bitfield |= b;
    } else {
        *bitfield &= !b;
    }
}

/// `PADSTACK::FlipLayers( BOARD* )` (`pcbnew/padstack.cpp:1497`).
///
/// NOTE(kicad parity): MODE::NORMAL is deliberately untouched — its single
/// `ALL_LAYERS` entry (which IS `F_Cu` as a key) describes every layer at once,
/// so re-keying it would be wrong. Only FRONT_INNER_BACK and CUSTOM re-key.
fn flip_padstack_layers(ps: &mut kicad_pcb::padstack::Padstack, cu_layers: i32) {
    use kicad_pcb::padstack::{PadstackMode, INNER_LAYERS};
    use std::collections::BTreeMap;

    match ps.mode {
        PadstackMode::Normal => {}
        PadstackMode::FrontInnerBack => {
            let old = std::mem::take(&mut ps.copper_props);
            let mut next = BTreeMap::new();
            for (key, flipped) in [
                (PcbLayerId::FCu, PcbLayerId::FCu.flipped(cu_layers)),
                (INNER_LAYERS, INNER_LAYERS),
                (PcbLayerId::BCu, PcbLayerId::BCu.flipped(cu_layers)),
            ] {
                if let Some(props) = old.get(&key) {
                    next.insert(flipped, props.clone());
                }
            }
            ps.copper_props = next;
        }
        PadstackMode::Custom => {
            let old = std::mem::take(&mut ps.copper_props);
            ps.copper_props = old
                .into_iter()
                .map(|(l, props)| (l.flipped(cu_layers), props))
                .collect();
        }
    }

    std::mem::swap(&mut ps.front_mask_props, &mut ps.back_mask_props);

    for drill in [
        &mut ps.drill,
        &mut ps.secondary_drill,
        &mut ps.tertiary_drill,
    ] {
        drill.start = drill.start.map(|l| l.flipped(cu_layers));
        drill.end = drill.end.map(|l| l.flipped(cu_layers));
    }

    std::mem::swap(&mut ps.front_post_machining, &mut ps.back_post_machining);
}

/// `PAD::Flip` (`pcbnew/pad.cpp:1480`). `parent_orient` is the parent
/// footprint's orientation at the moment of the call — `FOOTPRINT::Flip`
/// deliberately zeroes it first (`footprint.cpp:3006`) so that
/// `SetFPRelativeOrientation( -GetFPRelativeOrientation() )` reduces to simply
/// negating each pad's absolute angle.
fn flip_pad(
    pad: &mut kicad_pcb::pad::Pad,
    centre: Vector2I,
    dir: FlipDirection,
    cu_layers: i32,
    parent_orient: EdaAngle,
) {
    use kicad_pcb::pad::{
        RECT_CHAMFER_BOTTOM_LEFT, RECT_CHAMFER_BOTTOM_RIGHT, RECT_CHAMFER_TOP_LEFT,
        RECT_CHAMFER_TOP_RIGHT,
    };

    mirror_point(&mut pad.pos, centre, dir);

    let origin = Vector2I::new(0, 0);
    for props in pad.padstack.copper_props.values_mut() {
        mirror_point(&mut props.shape.offset, origin, dir);
        mirror_point(&mut props.shape.trapezoid_delta_size, origin, dir);
    }

    // SetFPRelativeOrientation( -GetFPRelativeOrientation() ), expanded:
    // new_absolute = parent - (absolute - parent).
    let relative = pad.padstack.orientation - parent_orient;
    pad.padstack.orientation = (parent_orient - relative).normalize();

    for props in pad.padstack.copper_props.values_mut() {
        let bits = &mut props.shape.chamfered_rect_positions;
        match dir {
            FlipDirection::LeftRight => {
                mirror_bit_flags(bits, RECT_CHAMFER_TOP_LEFT, RECT_CHAMFER_TOP_RIGHT);
                mirror_bit_flags(bits, RECT_CHAMFER_BOTTOM_LEFT, RECT_CHAMFER_BOTTOM_RIGHT);
            }
            FlipDirection::TopBottom => {
                mirror_bit_flags(bits, RECT_CHAMFER_TOP_LEFT, RECT_CHAMFER_BOTTOM_LEFT);
                mirror_bit_flags(bits, RECT_CHAMFER_TOP_RIGHT, RECT_CHAMFER_BOTTOM_RIGHT);
            }
        }
    }

    flip_padstack_layers(&mut pad.padstack, cu_layers);

    // THE ELECTRICAL BIT: the pad's layer set is what `locate`, `netcheck` and
    // the router all read. Without this line the part reports "back" with its
    // copper still on F.Cu.
    let flipped = flipped_lset(&pad.padstack.layer_set, cu_layers);
    pad.padstack.layer_set = flipped;
    pad.item.layer = pad.item.layer.flipped(cu_layers);

    // `PAD::FlipPrimitives` (`pad.cpp:1544`): custom-pad primitives live in
    // PAD-LOCAL coordinates, so they mirror about (0,0), not about `centre`.
    for props in pad.padstack.copper_props.values_mut() {
        for prim in props.custom_shapes.iter_mut() {
            mirror_shape(&mut prim.shape, origin, dir);
            prim.item.layer = prim.item.layer.flipped(cu_layers);
        }
    }
}

/// `ZONE::Flip` (`pcbnew/zone.cpp:1191`) — mirror the outline and every fill,
/// then re-key the layer set, the per-layer properties and the fill map.
fn flip_zone(z: &mut kicad_pcb::zone::Zone, centre: Vector2I, dir: FlipDirection, cu_layers: i32) {
    z.poly.mirror(centre, dir);
    for fill in z.filled_polys_list.values_mut() {
        fill.mirror(centre, dir);
    }

    let flipped = flipped_lset(&z.layer_set, cu_layers);
    z.layer_set = flipped;
    z.item.layer = z.item.layer.flipped(cu_layers);

    z.layer_properties = std::mem::take(&mut z.layer_properties)
        .into_iter()
        .map(|(l, p)| (l.flipped(cu_layers), p))
        .collect();
    z.filled_polys_list = std::mem::take(&mut z.filled_polys_list)
        .into_iter()
        .map(|(l, p)| (l.flipped(cu_layers), p))
        .collect();
}

/// One footprint graphic child: `PCB_SHAPE::Flip` (`pcb_shape.cpp:629`),
/// `PCB_TEXT::Flip` (`pcb_text.cpp:478`) or `PCB_TEXTBOX::Flip`
/// (`pcb_textbox.cpp:574`). This is what moves silk, fab, courtyard, mask and
/// paste graphics to the other side.
fn flip_graphic(g: &mut FootprintGraphicItem, centre: Vector2I, dir: FlipDirection, cu_layers: i32) {
    match g {
        FootprintGraphicItem::Shape(s) => {
            mirror_shape(&mut s.shape, centre, dir);
            s.item.layer = s.item.layer.flipped(cu_layers);
        }
        FootprintGraphicItem::Text(t) => flip_pcb_text(t, centre, dir, cu_layers),
        FootprintGraphicItem::Textbox(tb) => {
            mirror_shape(&mut tb.shape.shape, centre, dir);
            tb.shape.item.layer = tb.shape.item.layer.flipped(cu_layers);
            // DEVIATION (noted): the C++ recomputes a textbox's text origin from
            // its border rectangle and so does not mirror it here. This model
            // stores the origin, and `translate`/`rotate` above both move it, so
            // the flip moves it too rather than leaving it behind the box.
            mirror_point(&mut tb.text.pos, centre, dir);
            match dir {
                FlipDirection::LeftRight => tb.text.attrs.angle = -tb.text.attrs.angle,
                FlipDirection::TopBottom => {
                    tb.text.attrs.angle = ANGLE_180 - tb.text.attrs.angle
                }
            }
            if Lset::side_specific_mask().test(tb.shape.item.layer) {
                tb.text.attrs.mirrored = !tb.text.attrs.mirrored;
            }
        }
        // Refused by `flip_blockers` before we get here.
        _ => {}
    }
}

/// What this port cannot mirror faithfully. A non-empty list means `place`
/// REFUSES the side change instead of writing a half-mirrored footprint —
/// "silently wrong copper" is the one outcome this whole change exists to
/// remove, so a partial mirror is not an acceptable fallback.
pub(crate) fn flip_blockers(fp: &Footprint) -> Vec<String> {
    use kicad_eda::eda_shape::ShapeT;

    let mut out: Vec<String> = Vec::new();

    // `FOOTPRINT::SetLayerAndFlip` asserts the layer is F_Cu or B_Cu.
    if fp.item.layer != PcbLayerId::FCu && fp.item.layer != PcbLayerId::BCu {
        out.push(format!(
            "its footprint layer is {} (KiCad only flips parts on F.Cu or B.Cu)",
            Lset::name(fp.item.layer)
        ));
    }

    fn bad_shape(s: &kicad_eda::eda_shape::EdaShape, what: &str) -> Option<String> {
        matches!(s.shape, ShapeT::Ellipse | ShapeT::EllipseArc | ShapeT::Undefined).then(|| {
            format!("{what} is an ellipse/undefined shape, which this port does not mirror")
        })
    }

    for g in &fp.drawings {
        match g {
            FootprintGraphicItem::Shape(s) => out.extend(bad_shape(&s.shape, "a graphic")),
            FootprintGraphicItem::Textbox(tb) => {
                out.extend(bad_shape(&tb.shape.shape, "a textbox border"))
            }
            FootprintGraphicItem::Text(_) => {}
            other => out.push(format!(
                "it carries a {} graphic, which pcbr does not transform",
                match other {
                    FootprintGraphicItem::Table(_) => "table",
                    FootprintGraphicItem::ReferenceImage(_) => "reference-image",
                    FootprintGraphicItem::Barcode(_) => "barcode",
                    FootprintGraphicItem::Point(_) => "point",
                    _ => "dimension",
                }
            )),
        }
    }

    for pad in &fp.pads {
        for props in pad.padstack.copper_props.values() {
            for prim in &props.custom_shapes {
                out.extend(bad_shape(
                    &prim.shape,
                    &format!("pad {}'s custom primitive", pad.number),
                ));
            }
        }
    }

    out.sort();
    out.dedup();
    out
}

/// `FOOTPRINT::Flip( aCentre, aFlipDirection )` (`pcbnew/footprint.cpp:2981`).
///
/// Caller must have checked `flip_blockers` first.
pub(crate) fn flip_footprint(
    fp: &mut Footprint,
    centre: Vector2I,
    dir: FlipDirection,
    cu_layers: i32,
) {
    // `MIRROR( finalPos.y, aCentre.y ); SetPosition( finalPos );` — note the C++
    // mirrors the footprint ORIGIN about the X axis whatever `aFlipDirection`
    // says ("it is specific to a footprint, we flip around the X axis, and after
    // rotate 180 deg"). `SetPosition` carries every child with it, which is
    // exactly `translate_footprint`.
    let mut final_pos = fp.pos;
    final_pos.y = 2 * centre.y - final_pos.y;
    translate_footprint(fp, final_pos - fp.pos);

    fp.item.layer = fp.item.layer.flipped(cu_layers);

    // "Calculate the new orientation, and then clear it for pad flipping."
    let new_orientation = (-fp.orientation).normalize180();
    fp.orientation = ANGLE_0;

    let pivot = fp.pos;

    for field in fp.fields.iter_mut() {
        flip_pcb_text(&mut field.text, pivot, FlipDirection::TopBottom, cu_layers);
    }
    for pad in fp.pads.iter_mut() {
        flip_pad(pad, pivot, FlipDirection::TopBottom, cu_layers, ANGLE_0);
    }

    fp.orientation = new_orientation;

    for zone in fp.zones.iter_mut() {
        flip_zone(zone, pivot, FlipDirection::TopBottom, cu_layers);
    }
    for g in fp.drawings.iter_mut() {
        flip_graphic(g, pivot, FlipDirection::TopBottom, cu_layers);
    }

    // "Now rotate 180 deg if required".
    if dir == FlipDirection::LeftRight {
        rotate_footprint(fp, centre, ANGLE_180);
    }
}

// ---------------------------------------------------------------------------
// Footprint lookup + bbox
// ---------------------------------------------------------------------------

fn find_footprint(board: &Board, refdes: &str) -> Option<usize> {
    board.footprints.iter().position(|fp| fp.reference() == refdes)
}

/// ONE pad's copper extent as an axis-aligned mm box, WITH the pad's rotation
/// applied.
///
/// [R3-26] `footprint_bbox` and `footprint_extents` each built this box from the
/// raw padstack `size` and ignored `padstack.orientation`, so every pad of a
/// 90°/270° part got a box with its width and height the wrong way round. On two
/// 0603s rotated 270° at a 0.85 mm pad-centre gap that turned a real 0.05 mm
/// copper GAP into a reported 0.10 mm `kind:"pads"` OVERLAP — the number
/// `place-check` documents as "move a part this far to clear". `pad_contains_mm`
/// (the copper-contract test) had always been rotation-aware; only the boxes
/// were not. `Rect::from_rotated_box` is now the single source of that
/// arithmetic, shared with `render`'s label-clearing extent.
///
/// `padstack.orientation` is the pad's ABSOLUTE angle on the board (the parser
/// stores the file's `(at x y ANGLE)` verbatim and `rotate_footprint` bumps it
/// with the part), so it already folds the footprint orientation and any per-pad
/// angle together.
pub(crate) fn pad_box(pad: &kicad_pcb::pad::Pad) -> Rect {
    use kicad_pcb::padstack::ALL_LAYERS;
    let props = pad.padstack.copper_layer(ALL_LAYERS);
    Rect::from_rotated_box(
        iu_mm(pad.pos.x),
        iu_mm(pad.pos.y),
        iu_mm(props.shape.size.x),
        iu_mm(props.shape.size.y),
        pad.padstack.orientation.as_degrees(),
    )
}

/// A footprint's APPROXIMATE bounding box (mm): the union of its pad extents and
/// its graphic (silk/courtyard/etc.) points. KiCad caches no courtyard polygon
/// in this model, so this pad+graphics box is our courtyard stand-in — it is an
/// over/under-approximation noted wherever it is used. Pads contribute their
/// ROTATED half-size extent (`pad_box`); graphics (`add_shape`, which covers
/// `Poly`) contribute their points. [review A1, R3-26]
pub(crate) fn footprint_bbox(fp: &Footprint) -> Rect {
    let mut b = Rect::empty();
    for pad in &fp.pads {
        let pb = pad_box(pad);
        b.union_point(pb.x0, pb.y0);
        b.union_point(pb.x1, pb.y1);
    }
    for g in &fp.drawings {
        if let FootprintGraphicItem::Shape(s) = g {
            b.add_shape(&s.shape);
        }
    }
    // Degenerate footprints (no pads, no silk) fall back to a point at fp.pos.
    if !b.valid() {
        let (x, y) = (iu_mm(fp.pos.x), iu_mm(fp.pos.y));
        b.union_point(x, y);
    }
    b
}

/// The board outline bbox (mm) from the Edge.Cuts rectangle/lines, if any. Thin
/// wrapper over the shared `Rect::from_edge_cuts`. [review A1, A2]
fn board_outline_bbox(board: &Board) -> Option<Rect> {
    Rect::from_edge_cuts(board)
}

// ---------------------------------------------------------------------------
// place
// ---------------------------------------------------------------------------

/// One move spec: place footprint `refdes` so its origin lands at (x,y) mm,
/// optionally at absolute rotation `rot` degrees.
struct PlaceSpec {
    refdes: String,
    x: f64,
    y: f64,
    rot: Option<f64>,
}

/// Apply one move to the board. Translation first (to the target origin), then
/// (if `--rot`) rotation about the *new* origin by the orientation delta.
/// Returns the (old,new) origin and orientation for reporting.
fn apply_place(board: &mut Board, spec: &PlaceSpec, lock: bool, side_bottom: Option<bool>) -> Value {
    let fi = find_footprint(board, &spec.refdes)
        .unwrap_or_else(|| die(&format!("no footprint '{}'", spec.refdes)));

    let cu_layers = board.copper_layer_count();
    let old_pos = board.footprints[fi].pos;
    let old_orient_deg = board.footprints[fi].orientation.as_degrees();
    let old_side = side_name(&board.footprints[fi]);
    let new_pos = Vector2I::new(mm_to_iu(spec.x), mm_to_iu(spec.y));

    // --- translation (the core) ---
    let delta = new_pos - old_pos;
    translate_footprint(&mut board.footprints[fi], delta);

    // --- side change: a REAL flip, `FOOTPRINT::SetLayerAndFlip`
    // (`pcbnew/footprint.cpp:2972`) — mirror about the footprint's OWN new
    // position, LEFT_RIGHT, and only when the side actually changes.
    // [review place --side bottom]
    let mut flipped = false;
    if let Some(bottom) = side_bottom {
        let want = if bottom { PcbLayerId::BCu } else { PcbLayerId::FCu };
        if board.footprints[fi].item.layer != want {
            flip_footprint(
                &mut board.footprints[fi],
                new_pos,
                FlipDirection::LeftRight,
                cu_layers,
            );
            flipped = true;
        }
    }

    // --- rotation (about the new origin) ---
    //
    // AFTER the flip, deliberately: `--rot` is documented as ABSOLUTE, and a
    // flip rewrites the orientation (180° - old). Rotating last means the
    // orientation the caller asked for is the orientation they get, on either
    // side. With no `--rot`, the flip's own 180° - old stands, exactly as
    // KiCad's "change side" does.
    if let Some(rot_deg) = spec.rot {
        let target = EdaAngle::new(rot_deg, EdaAngleUnit::Degrees);
        let cur = board.footprints[fi].orientation;
        let angle = target - cur;
        rotate_footprint(&mut board.footprints[fi], new_pos, angle);
    }

    if lock {
        board.footprints[fi].fp_status |= FP_IS_LOCKED;
    }

    json!({
        "ref": spec.refdes,
        "from": { "x": iu_mm(old_pos.x), "y": iu_mm(old_pos.y), "rot": old_orient_deg,
                  "side": old_side },
        "to": { "x": spec.x, "y": spec.y,
                "rot": board.footprints[fi].orientation.as_degrees(),
                "side": side_name(&board.footprints[fi]) },
        // Did the part actually get mirrored by this call? `false` with
        // `--side bottom` means it was already on the bottom.
        "flipped": flipped,
    })
}

/// `top`/`bottom` for reporting, from the footprint's board layer. (`locate`
/// says `front`/`back` for the same thing; `place --side` takes top|bottom, so
/// the report echoes the word the flag uses.)
fn side_name(fp: &Footprint) -> &'static str {
    if fp.is_flipped() {
        "bottom"
    } else {
        "top"
    }
}

/// Parse a `--from FILE.json` batch: `[{"ref":"U1","x":..,"y":..,"rot":..}]`.
fn parse_from_file(path: &str) -> Vec<PlaceSpec> {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| die(&format!("read {path}: {e}")));
    let doc: Value =
        serde_json::from_str(&text).unwrap_or_else(|e| die(&format!("parse {path}: {e}")));
    let arr = doc
        .as_array()
        .unwrap_or_else(|| die(&format!("{path}: expected a JSON array of placements")));
    arr.iter()
        .map(|v| {
            let refdes = v
                .get("ref")
                .and_then(|r| r.as_str())
                .unwrap_or_else(|| die(&format!("{path}: a placement is missing \"ref\"")))
                .to_string();
            let x = v
                .get("x")
                .and_then(|n| n.as_f64())
                .unwrap_or_else(|| die(&format!("{path}: {refdes} missing numeric \"x\"")));
            let y = v
                .get("y")
                .and_then(|n| n.as_f64())
                .unwrap_or_else(|| die(&format!("{path}: {refdes} missing numeric \"y\"")));
            let rot = v.get("rot").and_then(|n| n.as_f64());
            PlaceSpec { refdes, x, y, rot }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// The copper contract [H1.2]
//
// `--help` promised "Re-placing AFTER routing rips the moved nets' copper" and
// `place` did nothing of the sort: an agent nudged C3 by 0.7 mm after routing,
// the track stayed where it was, ran across a GND pad and made a GND-VCC short
// — while `status` still reported the board routed. A mover that can silently
// short a board is worse than one that refuses, so:
//
//   * default        — REFUSE the move when the part carries copper (exit 2,
//                      nothing written), naming the nets and what to pass;
//   * --rip-copper   — the documented behaviour: rip the moved nets' track/arc
//                      copper first, then move (vias are kept, exactly as
//                      `rip --net` keeps them — E9);
//   * --keep-copper  — move anyway (the old behaviour), with a loud warning and
//                      a `copper_left` count in the report.
//
// "Carries copper" is decided per PAD, not per net: a track/arc END or a via
// CENTRE sitting on one of the footprint's pads. A part whose GND pad has no
// copper on it is not blocked just because GND is routed elsewhere.
// ---------------------------------------------------------------------------

/// Is `(x, y)` mm inside `pad`'s copper extent?
///
/// The point is taken into the pad's own frame (pads carry their own padstack
/// orientation) and tested against its size box. A rect pad is exact; a
/// round/oval pad is over-covered at the corners by at most the corner-to-edge
/// gap — far tighter than the circumscribed circle, which on a 0.95 x 2.1 mm
/// QFN pad reaches 0.1 mm past the pad's short edges and made copper that was
/// 6 µm OFF the pad read as landing on it.
pub(crate) fn pad_contains_mm(pad: &kicad_pcb::pad::Pad, x: f64, y: f64) -> bool {
    use kicad_pcb::padstack::ALL_LAYERS;
    let props = pad.padstack.copper_layer(ALL_LAYERS);
    let hw = (iu_mm(props.shape.size.x) / 2.0).max(1e-6);
    let hh = (iu_mm(props.shape.size.y) / 2.0).max(1e-6);
    let (cx, cy) = (iu_mm(pad.pos.x), iu_mm(pad.pos.y));
    let (dx, dy) = (x - cx, y - cy);
    let a = -pad.padstack.orientation.as_radians();
    let (lx, ly) = (dx * a.cos() - dy * a.sin(), dx * a.sin() + dy * a.cos());
    lx.abs() <= hw && ly.abs() <= hh
}

/// Copper attached to footprint `fi`: the indices of `board.tracks` items with
/// an endpoint (via: centre) landing on one of its pads, plus the net codes
/// involved.
fn copper_on_pads(board: &Board, fi: usize) -> (Vec<usize>, Vec<i32>) {
    use kicad_pcb::board::TrackItem;

    let on_pad = |p: kicad_math::vector2d::Vector2I| {
        let (x, y) = (iu_mm(p.x), iu_mm(p.y));
        board.footprints[fi]
            .pads
            .iter()
            .any(|pad| pad_contains_mm(pad, x, y))
    };

    let mut items = Vec::new();
    let mut nets = Vec::new();
    for (i, t) in board.tracks.iter().enumerate() {
        let (hit, net) = match t {
            TrackItem::Track(x) => (on_pad(x.start) || on_pad(x.end), x.connected.net_code),
            TrackItem::Arc(x) => (
                on_pad(x.track.start) || on_pad(x.track.end),
                x.track.connected.net_code,
            ),
            TrackItem::Via(x) => (on_pad(x.track.start), x.track.connected.net_code),
        };
        if hit {
            items.push(i);
            if net > 0 && !nets.contains(&net) {
                nets.push(net);
            }
        }
    }
    nets.sort_unstable();
    (items, nets)
}

/// What the about-to-move parts carry: per-ref attached-item counts and the
/// union of the nets involved.
struct CarriedCopper {
    /// `(refdes, attached item count)` for every moved part that carries copper.
    per_ref: Vec<(String, usize)>,
    /// Net codes of the attached copper, ascending.
    nets: Vec<i32>,
    /// Total attached items over all moved parts.
    total: usize,
}

fn carried_copper(board: &Board, refs: &[String]) -> CarriedCopper {
    let mut per_ref = Vec::new();
    let mut nets: Vec<i32> = Vec::new();
    let mut total = 0;
    for r in refs {
        let Some(fi) = find_footprint(board, r) else { continue };
        let (items, ns) = copper_on_pads(board, fi);
        if items.is_empty() {
            continue;
        }
        total += items.len();
        per_ref.push((r.clone(), items.len()));
        for n in ns {
            if !nets.contains(&n) {
                nets.push(n);
            }
        }
    }
    nets.sort_unstable();
    CarriedCopper { per_ref, nets, total }
}

/// Rip every track/arc on `nets` (vias are KEPT — `rip --net`'s E9 contract:
/// a net's vias are often hand-placed stitches). Returns
/// `(tracks_removed, vias_kept)`.
fn rip_nets(board: &mut Board, nets: &[i32]) -> (usize, usize) {
    use kicad_pcb::board::TrackItem;
    let (mut removed, mut kept) = (0usize, 0usize);
    board.tracks.retain(|t| {
        let (net, is_via) = match t {
            TrackItem::Track(x) => (x.connected.net_code, false),
            TrackItem::Arc(x) => (x.track.connected.net_code, false),
            TrackItem::Via(x) => (x.track.connected.net_code, true),
        };
        if !nets.contains(&net) {
            return true;
        }
        if is_via {
            kept += 1;
            true
        } else {
            removed += 1;
            false
        }
    });
    (removed, kept)
}

#[allow(clippy::too_many_arguments)]
pub fn place(
    board_path: &str,
    refdes: Option<&str>,
    at: Option<&str>,
    rot: Option<f64>,
    from: Option<&str>,
    side: Option<&str>,
    lock: bool,
    rip_copper: bool,
    keep_copper: bool,
    out: Option<&str>,
    as_json: bool,
) {
    let mut board = load(board_path);

    let specs: Vec<PlaceSpec> = match (from, refdes) {
        (Some(file), _) => parse_from_file(file),
        (None, Some(r)) => {
            let at = at.unwrap_or_else(|| die("place --ref needs --at X,Y"));
            let (x, y) = parse_xy(at);
            vec![PlaceSpec {
                refdes: r.to_string(),
                x,
                y,
                rot,
            }]
        }
        (None, None) => die("place needs --ref R --at X,Y (or --from FILE.json)"),
    };

    let side_bottom = match side {
        Some("bottom") => Some(true),
        Some("top") => Some(false),
        Some(other) => die(&format!("--side must be top|bottom (got {other})")),
        None => None,
    };

    // --- the side contract [review place --side bottom] ---
    //
    // `place --side` now really mirrors the part (`flip_footprint`). A handful
    // of footprint children this model carries cannot be mirrored faithfully;
    // for those we REFUSE the whole command rather than write a part whose
    // copper and layer flag disagree. Checked here, before any footprint is
    // touched and long before `write_board`, so a refusal writes nothing.
    if let Some(bottom) = side_bottom {
        let want = if bottom { PcbLayerId::BCu } else { PcbLayerId::FCu };
        let mut refused: Vec<(String, Vec<String>)> = Vec::new();
        for s in &specs {
            let fi = find_footprint(&board, &s.refdes)
                .unwrap_or_else(|| die(&format!("no footprint '{}'", s.refdes)));
            let fp = &board.footprints[fi];
            if fp.item.layer == want {
                continue; // already on that side: the flip is a no-op
            }
            let blockers = flip_blockers(fp);
            if !blockers.is_empty() {
                refused.push((s.refdes.clone(), blockers));
            }
        }
        if !refused.is_empty() {
            let detail = refused
                .iter()
                .map(|(r, b)| format!("{r} ({})", b.join("; ")))
                .collect::<Vec<_>>()
                .join(", ");
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "status": "refused_cannot_flip",
                        "moved": [],
                        "count": 0,
                        "atomic": true,
                        "side": if bottom { "bottom" } else { "top" },
                        "refused_refs": refused.iter().map(|(r, _)| r).collect::<Vec<_>>(),
                        "unflippable": refused.iter()
                            .map(|(r, b)| json!({ "ref": r, "reasons": b }))
                            .collect::<Vec<_>>(),
                        "hint": "Place the part WITHOUT --side (it stays on the top side, \
                                 electrically consistent), or flip it in the KiCad GUI. \
                                 pcbr refuses rather than set the layer flag without mirroring \
                                 the copper, which used to produce a board whose pads were on \
                                 the wrong layer while `locate` reported the other side.",
                    }))
                    .unwrap()
                );
                std::process::exit(2);
            }
            die(&format!(
                "place --side: refusing to flip {detail}. pcbr mirrors a part properly when it \
                 changes side (pads, pad layer sets, silk/fab/courtyard/mask/paste graphics, \
                 text mirror flags), and it will NOT fall back to setting the layer flag alone \
                 — that produces a board whose copper is on the wrong layer while `locate` \
                 reports the other side. Place the part without --side, or flip it in the \
                 KiCad GUI. Nothing was written."
            ));
        }
    }

    // --- the copper contract [H1.2] ---
    if rip_copper && keep_copper {
        die("place: --rip-copper and --keep-copper contradict each other; pick one");
    }
    let refs: Vec<String> = specs.iter().map(|s| s.refdes.clone()).collect();
    let carried = carried_copper(&board, &refs);
    let index = crate::netindex::NetIndex::build(&board);
    let net_names: Vec<String> = carried.nets.iter().map(|&c| index.code_name(c)).collect();
    let mut ripped: Option<(usize, usize)> = None;
    if carried.total > 0 {
        if rip_copper {
            ripped = Some(rip_nets(&mut board, &carried.nets));
        } else if keep_copper {
            eprintln!(
                "place: WARNING — --keep-copper: {} copper item(s) on the moved pads ({}) are \
                 LEFT BEHIND on net(s) {}. The tracks stay where they are, so they may now cross \
                 another net's pad — run `pcbr conflicts --board <B>` before trusting `status`.",
                carried.total,
                carried
                    .per_ref
                    .iter()
                    .map(|(r, n)| format!("{r}: {n}"))
                    .collect::<Vec<_>>()
                    .join("; "),
                net_names.join(",")
            );
        } else {
            let detail = carried
                .per_ref
                .iter()
                .map(|(r, n)| format!("{r}: {n} item(s)"))
                .collect::<Vec<_>>()
                .join("; ");
            // [R3-46] A `--from` batch is ATOMIC: one refusing part blocks the
            // whole batch and NOTHING is written (verified — a batch of
            // {LED1 (clean), U3 (43 copper items)} moved neither). That is the
            // safe contract, but the report never said so and never said which
            // of the batch WOULD have moved, so an agent "pre-emptively went
            // per-part" and issued 7 separate calls. Both lists are on the row
            // now, so a retry needs no guessing.
            let blocked: Vec<&String> = carried.per_ref.iter().map(|(r, _)| r).collect();
            let movable: Vec<&String> =
                refs.iter().filter(|r| !blocked.iter().any(|b| b == r)).collect();
            let hint = if from.is_some() {
                format!(
                    "This --from batch is ATOMIC: one refused part blocks every part in it, \
                     so NO part moved. Either re-run with \
                     --rip-copper (rips those nets' track copper first, then moves the WHOLE \
                     batch; --from and --rip-copper do combine) or --keep-copper (move anyway; \
                     the copper stays put), or drop {} from the file and re-run to move the \
                     other {} part(s).",
                    blocked.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(","),
                    movable.len()
                )
            } else {
                "Re-run with --rip-copper (rips those nets' track copper first) \
                 or --keep-copper (move anyway; the copper stays put)."
                    .to_string()
            };
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "status": "refused_carries_copper",
                        // [R3-32] The refusal used to carry `moved: 0` (an
                        // INTEGER where success carries an array) and no
                        // `count` at all, so a script reading `count` raised
                        // KeyError instead of seeing the refusal. Both keys now
                        // have the same TYPE in both shapes: `moved` is always
                        // the array of applied moves, `count` always its length.
                        "moved": [],
                        "count": 0,
                        "atomic": true,
                        "carries_copper": carried.per_ref.iter()
                            .map(|(r, n)| json!({ "ref": r, "items": n }))
                            .collect::<Vec<_>>(),
                        "refused_refs": blocked,
                        "movable_refs": movable,
                        "nets": net_names,
                        "copper_items": carried.total,
                        "hint": hint,
                    }))
                    .unwrap()
                );
                std::process::exit(2);
            }
            die(&format!(
                "place: refusing to move routed part(s) — {detail} (net(s) {}). Moving a part \
                 away from its copper leaves the tracks behind, which can cross another net's \
                 pad and SHORT the board while `status` still reads routed. {hint} \
                 Nothing was written.",
                net_names.join(",")
            ));
        }
    }

    // What still sits on the moved pads once the rip (if any) has run — vias are
    // kept, so `--rip-copper` can legitimately leave some. Reported honestly
    // rather than assumed to be zero.
    let copper_left = if ripped.is_some() {
        carried_copper(&board, &refs).total
    } else {
        carried.total
    };

    let moved: Vec<Value> = specs
        .iter()
        .map(|s| apply_place(&mut board, s, lock, side_bottom))
        .collect();

    // Persist (seed a baseline first for in-place writes, then mint a tag).
    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(board_path);
    }
    write_board(&board, dest);
    let minted = in_place.then(|| state_tag::mint(board_path, "place", &format!("{} fp(s)", moved.len())));

    if as_json {
        let mut doc = json!({
            "moved": moved,
            "count": moved.len(),
            "out": dest,
            "status": "moved",
            // The copper contract's outcome [H1.2].
            "copper_nets": net_names,
            "copper_ripped": ripped.map(|(t, _)| t).unwrap_or(0),
            "vias_kept": ripped.map(|(_, v)| v).unwrap_or(0),
            "copper_left": copper_left,
        });
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        for m in &moved {
            println!(
                "place: {} -> ({:.3}, {:.3}) rot {:.1}",
                m["ref"].as_str().unwrap_or("?"),
                m["to"]["x"].as_f64().unwrap_or(0.0),
                m["to"]["y"].as_f64().unwrap_or(0.0),
                m["to"]["rot"].as_f64().unwrap_or(0.0),
            );
        }
        if let Some((tracks, vias)) = ripped {
            println!(
                "place: ripped {tracks} track/arc segment(s) on net(s) {} before moving \
                 ({vias} via(s) kept — `rip --net N --include-vias` removes those too; \
                 {copper_left} item(s) still sit on the moved pads)",
                net_names.join(",")
            );
        }
        println!("place: moved {} footprint(s) -> {dest}", moved.len());
        if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        }
    }
}

/// `X,Y` (mm). `pub(crate)` so `footprint --at X,Y` parses its target with the
/// SAME code `place --at X,Y` parses it with — a prediction that disagreed with
/// the mover about what "10.5, 4" means would be worse than no prediction at
/// all. [R4-03]
pub(crate) fn parse_xy(s: &str) -> (f64, f64) {
    let (x, y) = s
        .split_once(',')
        .unwrap_or_else(|| die(&format!("bad --at '{s}' (want X,Y in mm)")));
    let x = x
        .trim()
        .parse::<f64>()
        .unwrap_or_else(|_| die(&format!("bad --at x in '{s}'")));
    let y = y
        .trim()
        .parse::<f64>()
        .unwrap_or_else(|_| die(&format!("bad --at y in '{s}'")));
    (x, y)
}

// ---------------------------------------------------------------------------
// autoplace
// ---------------------------------------------------------------------------

/// A naive SEED grid placement: sort footprints by refdes, lay them out
/// row-major within the board outline (if present) at a spacing derived from the
/// largest footprint bbox + a margin. This only UNSTACKS parts so the agent can
/// refine — it is explicitly NOT a finished placement.
///
/// `--out` is OVERLOADED here vs. every other mutating command: autoplace ALWAYS
/// rewrites `board_path` in place (snapshotting first); `out`, when given, is an
/// ADDITIONAL file the placement JSON (the `--from` format) is written to — it
/// does NOT redirect the board. [review autoplace --out]
///
/// `seed` is rejected (the grid strategy is deterministic). [review autoplace --seed]
pub fn autoplace(board_path: &str, strategy: &str, seed: Option<u64>, out: Option<&str>, as_json: bool) {
    if strategy != "grid" {
        die(&format!("autoplace: only --strategy grid is implemented (got {strategy})"));
    }
    // `--seed` is REJECTED rather than silently ignored. [review autoplace --seed]
    // The grid strategy is fully deterministic: parts are ordered by refdes for a
    // legible, reproducible layout, with no random component a seed could steer.
    // Accepting a seed and doing nothing with it would mislead the agent into
    // thinking it had requested a different placement. If a future strategy
    // introduces randomness, it can honor `--seed` then.
    if seed.is_some() {
        die("autoplace --strategy grid is deterministic and takes no --seed \
             (the layout is ordered by refdes, not randomized)");
    }
    let mut board = load(board_path);

    // The same copper contract `place` keeps [H1.2]: autoplace moves EVERY part,
    // so on a routed board it would strand all of the copper. It is a pre-route
    // seed, so this is almost always a mistake — refuse and say so, rather than
    // rewrite the board into a mess of shorts.
    let refs: Vec<String> = board.footprints.iter().map(|f| f.reference().to_string()).collect();
    let carried = carried_copper(&board, &refs);
    if carried.total > 0 {
        die(&format!(
            "autoplace: this board is routed — {} copper item(s) sit on the pads of {} part(s), \
             and autoplace moves EVERY part, which would leave all of that copper behind (a \
             silent short). autoplace is a PRE-route seed. Rip the copper first \
             (`pcbr rip --net N` per net) or move parts one at a time with \
             `pcbr place --ref R --at X,Y --rip-copper`. Nothing was written.",
            carried.total,
            carried.per_ref.len()
        ));
    }

    // Order by refdes for a stable, legible layout.
    let mut order: Vec<usize> = (0..board.footprints.len()).collect();
    order.sort_by(|&a, &b| {
        board.footprints[a]
            .reference()
            .cmp(board.footprints[b].reference())
    });

    // Spacing from a REPRESENTATIVE footprint size + margin. We use a high
    // percentile (75th) of per-footprint max-dimension rather than the strict
    // maximum: a single outsized part (e.g. a board-spanning logo/silk poly)
    // would otherwise blow the pitch up and collapse the grid to one column.
    // This is a seed, so a sane typical pitch (parts may still touch the rare
    // giant — `place-check` flags that) is more useful than a giant pitch.
    let mut dims: Vec<f64> = board
        .footprints
        .iter()
        .map(|fp| {
            let b = footprint_bbox(fp);
            b.width().max(b.height())
        })
        .collect();
    dims.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let rep_dim = if dims.is_empty() {
        0.0
    } else {
        dims[(dims.len() * 3 / 4).min(dims.len() - 1)]
    };
    let margin = 2.0;
    let spacing = (rep_dim + margin).max(2.0);

    // Origin + columns: fit inside the board outline if we have one, else start
    // at (0,0) and pick a roughly square grid.
    let n = order.len();
    let outline = board_outline_bbox(&board);
    let (ox, oy, cols) = match &outline {
        Some(b) => {
            let usable_w = b.width().max(spacing);
            let cols = ((usable_w / spacing).floor() as usize).max(1);
            // Start half a cell in from the outline's top-left corner.
            (b.x0 + spacing / 2.0, b.y0 + spacing / 2.0, cols)
        }
        None => {
            let cols = (n as f64).sqrt().ceil() as usize;
            (spacing / 2.0, spacing / 2.0, cols.max(1))
        }
    };

    // Build the placement specs (row-major), preserving each footprint's
    // current rotation.
    let mut specs: Vec<PlaceSpec> = Vec::with_capacity(n);
    for (i, &fi) in order.iter().enumerate() {
        let col = i % cols;
        let row = i / cols;
        let x = ox + col as f64 * spacing;
        let y = oy + row as f64 * spacing;
        specs.push(PlaceSpec {
            refdes: board.footprints[fi].reference().to_string(),
            x,
            y,
            rot: None,
        });
    }

    // Emit the placement JSON (the `--from` format) so it can be applied/edited.
    let json_doc: Vec<Value> = specs
        .iter()
        .map(|s| json!({ "ref": s.refdes, "x": s.x, "y": s.y }))
        .collect();
    let json_text = serde_json::to_string_pretty(&json_doc).unwrap();

    // Apply in-memory and write the resulting board too (always in place; `out`
    // is the placement-JSON sidecar, never a board redirect). Seed + mint a tag.
    for s in &specs {
        apply_place(&mut board, s, false, None);
    }
    state_tag::seed_baseline(board_path);
    write_board(&board, board_path);
    let minted = state_tag::mint(board_path, "autoplace", &format!("{n} fp(s)"));

    if let Some(path) = out {
        std::fs::write(path, &json_text)
            .unwrap_or_else(|e| die(&format!("write {path}: {e}")));
    }

    if as_json {
        println!("{json_text}");
    } else {
        println!(
            "autoplace: grid {}x{} cols, spacing {:.2} mm, {} footprints{}",
            cols,
            n.div_ceil(cols.max(1)),
            spacing,
            n,
            out.map(|p| format!(" -> {p}")).unwrap_or_default(),
        );
        println!("autoplace: applied to {board_path}");
        println!("{}", state_tag::line(&minted));
    }
}

// ---------------------------------------------------------------------------
// place-check
// ---------------------------------------------------------------------------

/// Do two segments AB and CD properly cross? Uses orientation signs; collinear
/// overlap is treated as non-crossing (it is rare for ratsnest edges and not a
/// useful congestion signal).
fn segments_cross(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    fn orient(p: (f64, f64), q: (f64, f64), r: (f64, f64)) -> f64 {
        (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
    }
    let d1 = orient(c, d, a);
    let d2 = orient(c, d, b);
    let d3 = orient(a, b, c);
    let d4 = orient(a, b, d);
    // Strictly opposite signs on both tests ⇒ a proper crossing (shared
    // endpoints, which ratsnest edges often have at a common pad, do not count).
    ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
}

/// A footprint's courtyard POLYGONS (front, back) in board coordinates, built
/// by the DRC courtyard builder itself (`kicad_drc::board_adapter::
/// footprint_courtyard`, the shared `FOOTPRINT::BuildCourtyardCaches` outline
/// chaining) — so `place-check` tests exactly the polygon `drc`'s
/// `courtyard_clearance` provider tests. [H2.5]
fn footprint_courtyards(fp: &Footprint) -> (ShapePolySet, ShapePolySet) {
    (
        kicad_drc::board_adapter::footprint_courtyard(fp, true),
        kicad_drc::board_adapter::footprint_courtyard(fp, false),
    )
}

/// The bounding rectangle of a footprint's courtyard (either side), or `None`
/// when the footprint draws no courtyard at all. Reported by `locate` [H2.6]
/// and used for the off-board overhang measurement.
pub(crate) fn footprint_courtyard_rect(fp: &Footprint) -> Option<Rect> {
    let mut crtyd = Rect::empty();
    for g in &fp.drawings {
        if let FootprintGraphicItem::Shape(s) = g {
            if matches!(s.item.layer, PcbLayerId::FCrtYd | PcbLayerId::BCrtYd) {
                crtyd.add_shape(&s.shape);
            }
        }
    }
    crtyd.valid().then_some(crtyd)
}

/// Per-footprint extents used to CLASSIFY a `place-check` overlap: the whole
/// bbox (pads + all graphics), each pad's own box, the courtyard bbox, and —
/// the thing that actually decides a courtyard collision — the courtyard
/// POLYGONS. [notes C2, H2.5]
struct FpExtents {
    refdes: String,
    all: Rect,
    /// One box per pad (the same half-size extent `footprint_bbox` uses). Kept
    /// per pad, not unioned, so a small part sitting BETWEEN a connector's pad
    /// rows is not misreported as a pad collision.
    pads: Vec<Rect>,
    /// Pad numbers, parallel to `pads` (for the off-board detail).
    pad_names: Vec<String>,
    courtyard: Option<Rect>,
    /// (F.CrtYd, B.CrtYd) outlines; empty polysets when the side draws none.
    crtyd_poly: (ShapePolySet, ShapePolySet),
    /// [R3-50] The SILK-layer graphics extent, and the FAB-layer graphics
    /// extent, kept apart so a `graphic_overlaps` row can name the layer it
    /// comes from — and so a fab-only touch (which no placement can clear) can
    /// be dropped instead of reported as an unactionable row.
    silk: Option<Rect>,
    fab: Option<Rect>,
}

/// The bbox of a footprint's graphics on the layers `pick` accepts, or `None`
/// when it draws none there.
fn graphics_rect(fp: &Footprint, pick: impl Fn(PcbLayerId) -> bool) -> Option<Rect> {
    let mut r = Rect::empty();
    for g in &fp.drawings {
        if let FootprintGraphicItem::Shape(s) = g {
            if pick(s.item.layer) {
                r.add_shape(&s.shape);
            }
        }
    }
    r.valid().then_some(r)
}

fn footprint_extents(fp: &Footprint) -> FpExtents {
    let mut pads = Vec::with_capacity(fp.pads.len());
    let mut pad_names = Vec::with_capacity(fp.pads.len());
    for pad in &fp.pads {
        pads.push(pad_box(pad));
        pad_names.push(if pad.number.is_empty() {
            "(unnumbered)".to_string()
        } else {
            pad.number.clone()
        });
    }
    FpExtents {
        refdes: fp.reference().to_string(),
        all: footprint_bbox(fp),
        pads,
        pad_names,
        courtyard: footprint_courtyard_rect(fp),
        crtyd_poly: footprint_courtyards(fp),
        silk: graphics_rect(fp, |l| matches!(l, PcbLayerId::FSilkS | PcbLayerId::BSilkS)),
        fab: graphics_rect(fp, |l| matches!(l, PcbLayerId::FFab | PcbLayerId::BFab)),
    }
}

/// Do two footprints' courtyards REALLY overlap, and by how much?
///
/// `drc`'s `courtyard_clearance` provider tests front-vs-front and
/// back-vs-back courtyard POLYGONS with a poly-vs-poly collision
/// (`board_adapter::build_courtyard_inputs` → `polysets_collide`), so this uses
/// the very same pair of functions. Returns `(penetration_mm, area_mm2)` of the
/// intersection, or `None` when the courtyards do not collide.
///
/// [H2.5] `place-check` used to compare the courtyards' BOUNDING BOXES, which
/// reported overlaps `drc` never saw: an ESP32-C3 module's courtyard is T-shaped
/// (narrow at the antenna end), so parts placed in the notch — legally, and
/// silently accepted by `drc` — were flagged "U1 vs R3 (1.46 mm)" forever. The
/// depth is the smaller span of the ACTUAL intersection region, which for two
/// rectangular courtyards is exactly the old bbox penetration depth.
/// [R3-35] The `region` is the intersection's BOUNDING RECTANGLE — the thing an
/// agent needs to work out which WAY to move a part. It is `None` for a
/// zero-area graze.
struct CourtyardHit {
    depth_mm: f64,
    area_mm2: f64,
    region: Option<Rect>,
}

fn courtyard_overlap(a: &FpExtents, b: &FpExtents) -> Option<CourtyardHit> {
    let mut best: Option<CourtyardHit> = None;
    for (pa, pb) in [
        (&a.crtyd_poly.0, &b.crtyd_poly.0),
        (&a.crtyd_poly.1, &b.crtyd_poly.1),
    ] {
        if pa.outline_count() == 0 || pb.outline_count() == 0 {
            continue;
        }
        if kicad_drc::board_adapter::polysets_collide(pa, pb).is_none() {
            continue;
        }
        let mut hit = ShapePolySet::new();
        hit.boolean_intersection_of(pa, pb);
        let cand = if hit.outline_count() == 0 {
            // Touching/grazing only: collide says yes, the boolean yields no
            // area. Report a zero-depth contact rather than dropping it.
            CourtyardHit { depth_mm: 0.0, area_mm2: 0.0, region: None }
        } else {
            let bb = hit.bbox(0);
            let (w, h) = (iu_mm(bb.get_width() as i32), iu_mm(bb.get_height() as i32));
            CourtyardHit {
                depth_mm: w.min(h),
                area_mm2: hit.area() / 1.0e12,
                region: Some(poly_rect(&hit)),
            }
        };
        best = Some(match best {
            Some(prev) if prev.depth_mm >= cand.depth_mm => prev,
            _ => cand,
        });
    }
    best
}

/// Penetration depth (mm) of two rects: the SMALLER of the x/y overlap spans,
/// i.e. how far one part must move (along the better axis) to clear the other.
/// `None` when they do not overlap with positive area.
fn overlap_depth(a: &Rect, b: &Rect) -> Option<f64> {
    let ix = a.x1.min(b.x1) - a.x0.max(b.x0);
    let iy = a.y1.min(b.y1) - a.y0.max(b.y0);
    (ix > 0.0 && iy > 0.0).then(|| ix.min(iy))
}

/// The intersection RECTANGLE of two overlapping rects, or `None`.
fn overlap_rect(a: &Rect, b: &Rect) -> Option<Rect> {
    let r = Rect::new(a.x0.max(b.x0), a.y0.max(b.y0), a.x1.min(b.x1), a.y1.min(b.y1));
    (r.x1 > r.x0 && r.y1 > r.y0).then_some(r)
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// A rect as the 4-number `[x0,y0,x1,y1]` mm array every other `place-check`
/// field uses.
fn rect4(r: &Rect) -> Value {
    json!([round3(r.x0), round3(r.y0), round3(r.x1), round3(r.y1)])
}

/// [R3-35] How to CLEAR an overlap, as a direction and a distance.
///
/// The overlap rows used to carry a penetration depth and nothing else: "R4~U1
/// courtyard 0.2 mm" does not say whether R4 must go up, down, left or right,
/// nor which of the two parts is cheaper to move — so every fix was a guess that
/// had to be re-measured (3 place → place-check round trips for 5 sub-0.3 mm
/// overlaps). Given the two colliding rectangles this returns, for MOVING `b`:
/// the four axis distances that clear it, and the cheapest single move.
///
/// `left`/`right` are ±x, `up`/`down` are ∓y — `up` means TOWARD THE TOP OF THE
/// BOARD RENDER, i.e. decreasing y, matching `offboard`'s `top`/`bottom` sides.
fn clear_by(a: &Rect, b: &Rect) -> Option<(f64, f64, f64, f64)> {
    overlap_rect(a, b)?;
    // Move b left until its right edge clears a's left edge, and so on.
    Some((b.x1 - a.x0, a.x1 - b.x0, b.y1 - a.y0, a.y1 - b.y0))
}

/// Gap (mm) between two rects; 0 when they touch or overlap.
fn rect_gap(a: &Rect, b: &Rect) -> f64 {
    let dx = (a.x0 - b.x1).max(b.x0 - a.x1).max(0.0);
    let dy = (a.y0 - b.y1).max(b.y0 - a.y1).max(0.0);
    (dx * dx + dy * dy).sqrt()
}

fn poly_rect(poly: &kicad_math::shape_poly_set::ShapePolySet) -> Rect {
    let bb = poly.bbox(0);
    Rect::new(
        iu_mm(bb.get_x()),
        iu_mm(bb.get_y()),
        iu_mm(bb.get_right()),
        iu_mm(bb.get_bottom()),
    )
}

/// Footprint-owned zones (keepouts / rule areas) STRANDED by a pre-fix `pcbr`.
///
/// Before footprint zones were transformed with their part, `init` left every
/// footprint zone at its LIBRARY-LOCAL coordinates and `place` never moved it,
/// so on such a board the zone still sits where it would be if the part were at
/// (0,0), rotation 0. That gives a precise test that needs no library lookup:
/// a zone is stranded when it lies OUTSIDE its footprint's pad+graphics bbox
/// AND re-reading its outline as library-local (rotate by the footprint's
/// orientation, translate by its position — exactly the transform it missed)
/// brings it at least `STRANDED_GAIN_MM` closer to the footprint.
///
/// A plain "outside the footprint bbox" test is not enough: scanning the 210
/// stock KiCad footprints that carry zones (447 zones), correctly placed by
/// `init`, 4 zones legitimately lie just outside their part's bbox (e.g. an
/// antenna keepout beyond the module outline); none of them gets closer when
/// re-transformed, so the gain test rejects them. A footprint at the origin with
/// no rotation cannot be told apart — but there the stranded and correct
/// positions coincide, so nothing is wrong. Stranded keepouts raise phantom
/// `items_not_allowed` DRC errors where they lie and protect nothing where the
/// part is. [notes E5]
pub(crate) fn stranded_keepouts(board: &Board) -> Vec<Value> {
    const STRANDED_GAIN_MM: f64 = 1.0;
    let mut out = Vec::new();
    for fp in &board.footprints {
        if fp.zones.is_empty() {
            continue;
        }
        let fb = footprint_bbox(fp);
        for (zi, z) in fp.zones.iter().enumerate() {
            if z.poly.outline_count() == 0 {
                continue;
            }
            let zr = poly_rect(&z.poly);
            let gap_now = rect_gap(&zr, &fb);
            if gap_now <= 0.0 {
                continue;
            }
            let mut as_local = z.poly.clone();
            as_local.rotate(fp.orientation, Vector2I::new(0, 0));
            as_local.move_by(fp.pos);
            let lr = poly_rect(&as_local);
            let gap_local = rect_gap(&lr, &fb);
            if gap_local + STRANDED_GAIN_MM < gap_now {
                out.push(json!({
                    "ref": fp.reference(),
                    "zone_index": zi,
                    "rule_area": z.is_rule_area,
                    "zone_bbox_mm": [round3(zr.x0), round3(zr.y0), round3(zr.x1), round3(zr.y1)],
                    "footprint_bbox_mm": [round3(fb.x0), round3(fb.y0), round3(fb.x1), round3(fb.y1)],
                    "expected_bbox_mm": [round3(lr.x0), round3(lr.y0), round3(lr.x1), round3(lr.y1)],
                }));
            }
        }
    }
    out
}

/// `place-check` options. [H2.5]
#[derive(Default)]
pub struct PlaceCheckOpts {
    /// `--allow-overhang MM`: a part whose worst overhang past the board edge is
    /// at most this is reported as ACCEPTED, not offboard (default 0 — nothing
    /// is accepted, the historical behaviour).
    pub allow_overhang_mm: f64,
    /// `--allow-offboard R1,J1`: these refs may hang off the edge by any amount
    /// (a deliberate board-edge connector).
    pub allow_offboard: Vec<String>,
    /// [R3-10] `--except GND,+3V3`: net names to leave OUT of `crossings_signal`
    /// (and out of `worst_edges`). The board-wide power nets' MST edges are not
    /// a congestion signal — they dominate the crossing count and drown out the
    /// signal fan the placement can actually fix.
    pub except_nets: Vec<String>,
    /// [R4-03] `--from CAND.json`: score a CANDIDATE placement. The moves are
    /// applied to an in-memory copy of the board and the board file is NOT
    /// written — until now the only way to evaluate a floorplan was to commit
    /// it. Same file format `place --from` takes.
    pub from: Option<String>,
    /// [R4-03] `--ref R --at X,Y [--rot DEG]`: the one-part form of the above,
    /// for the "would this part fit here?" probe that used to cost a `place`, a
    /// `place-check` and a `place` back again.
    pub cand_ref: Option<String>,
    pub cand_at: Option<String>,
    pub cand_rot: Option<f64>,
}

impl PlaceCheckOpts {
    /// The candidate moves to apply in memory before scoring, if any.
    /// `--from FILE` and `--ref/--at` are mutually exclusive.
    fn candidate_specs(&self) -> Vec<PlaceSpec> {
        match (&self.from, &self.cand_ref) {
            (Some(_), Some(_)) => die(
                "place-check: --from FILE.json and --ref R --at X,Y are two ways to say the \
                 same thing; pass one",
            ),
            (Some(file), None) => parse_from_file(file),
            (None, Some(r)) => {
                let at = self
                    .cand_at
                    .as_deref()
                    .unwrap_or_else(|| die("place-check --ref needs --at X,Y"));
                let (x, y) = parse_xy(at);
                vec![PlaceSpec { refdes: r.clone(), x, y, rot: self.cand_rot }]
            }
            (None, None) => {
                if self.cand_at.is_some() {
                    die("place-check --at needs --ref R");
                }
                Vec::new()
            }
        }
    }
}

/// Which of a footprint's items leave the board outline, and by how much.
/// One row per offending item, deepest first: `what` names the pad / courtyard /
/// graphics extent, `side` the board edge it crosses, `overhang_mm` the distance
/// past it. [H2.5]
fn offboard_detail(e: &FpExtents, ob: &Rect) -> Vec<Value> {
    // How far `r` pokes past `ob`, per side; empty when fully inside.
    let sides = |r: &Rect| -> Vec<(&'static str, f64)> {
        [
            ("left", ob.x0 - r.x0),
            ("top", ob.y0 - r.y0),
            ("right", r.x1 - ob.x1),
            ("bottom", r.y1 - ob.y1),
        ]
        .into_iter()
        .filter(|&(_, d)| d > 0.0)
        .collect()
    };

    let mut rows: Vec<Value> = Vec::new();
    let push = |rows: &mut Vec<Value>, what: String, r: &Rect| {
        for (side, d) in sides(r) {
            rows.push(json!({
                "what": what,
                "side": side,
                "overhang_mm": round3(d),
                "bbox_mm": [round3(r.x0), round3(r.y0), round3(r.x1), round3(r.y1)],
            }));
        }
    };

    for (n, pr) in e.pads.iter().enumerate() {
        push(&mut rows, format!("pad {}.{}", e.refdes, e.pad_names[n]), pr);
    }
    if let Some(c) = &e.courtyard {
        push(&mut rows, "courtyard".to_string(), c);
    }
    // The pad+graphics extent also covers silk/fab. Report it for any board
    // edge no pad and no courtyard already explains, so nothing that leaves the
    // outline goes unmentioned — and nothing is listed twice.
    let covered: Vec<String> = rows
        .iter()
        .filter_map(|r| r["side"].as_str().map(str::to_string))
        .collect();
    let mut extent: Vec<Value> = Vec::new();
    push(&mut extent, "graphics".to_string(), &e.all);
    rows.extend(
        extent
            .into_iter()
            .filter(|r| !covered.iter().any(|c| c == r["side"].as_str().unwrap_or(""))),
    );

    rows.sort_by(|a, b| {
        b["overhang_mm"]
            .as_f64()
            .unwrap_or(0.0)
            .total_cmp(&a["overhang_mm"].as_f64().unwrap_or(0.0))
    });
    rows
}

pub fn place_check(board_path: &str, opts: &PlaceCheckOpts, as_json: bool) {
    let mut board = load(board_path);

    // --- [R4-03] candidate placement: score it WITHOUT writing the board ---
    //
    // "The only way to evaluate a floorplan is to commit it" was the second
    // half of R4-03: an agent that wanted to know whether a part fits at (x,y)
    // had to `place` it, `place-check`, and `place` it back — three writes and
    // a snapshot per probe, on a board that may already be routed (where the
    // first `place` is refused outright by the copper contract).
    //
    // The candidate moves go through the SAME `apply_place` the real `place`
    // uses, on an in-memory copy, so the score is the score the committed board
    // would get. Nothing is written and no snapshot is minted. The copper
    // contract is deliberately NOT applied here: refusing to *measure* a move
    // because the part carries copper would defeat the point, and a measurement
    // cannot short anything. Tracks are left where they are, so on a routed
    // board treat `ratsnest_len_mm` as the placement's, not the routing's.
    let candidate = opts.candidate_specs();
    let candidate_moves: Vec<Value> = candidate
        .iter()
        .map(|s| apply_place(&mut board, s, false, None))
        .collect();
    let board = board;

    // --- extents per footprint ---
    let ext: Vec<FpExtents> = board.footprints.iter().map(footprint_extents).collect();

    // --- overlaps: every footprint pair that REALLY collides ---
    //
    // Each pair names WHAT collides, most severe first —
    //   "pads"      a pad box of one part overlaps a pad box of the other
    //               (copper very likely collides);
    //   "courtyard" the courtyard POLYGONS overlap (exactly what `drc` reports
    //               as courtyards_overlap) but the pad extents do not;
    //   "bbox"      one of the two draws NO courtyard, so there is nothing to
    //               test but the pad+graphics boxes, and those overlap (`drc`
    //               reports missing_courtyard for such a part).
    // plus `overlap_mm`, the penetration depth of that collision (move a part
    // by this much along the better axis to clear it). [notes C2, H2.5]
    //
    // [H2.5] A silk/fab-only bbox overlap is NOT reported here any more: it is
    // not a placement error (`drc` files it as a silk warning, if at all), and
    // counting it meant `overlaps` could never reach the zero the workflow asks
    // for. Those pairs move to `graphic_overlaps`, which is informational.
    let mut overlaps: Vec<Value> = Vec::new();
    let mut graphic_overlaps: Vec<Value> = Vec::new();
    let mut fab_only_suppressed = 0usize;
    let mut no_graphic_contact = 0usize;
    for i in 0..ext.len() {
        for j in (i + 1)..ext.len() {
            let (a, b) = (&ext[i], &ext[j]);
            let area = a.all.overlap_area(&b.all);
            if area <= 0.0 {
                // Bounding boxes disjoint ⇒ nothing inside them can collide.
                continue;
            }
            // Deepest pad-box vs pad-box overlap between the two parts, and the
            // PAIR of pad boxes that produced it (so the row can say which way
            // to move). [R3-35]
            let mut pads: Option<(f64, Rect, Rect)> = None;
            for pa in &a.pads {
                for pb in &b.pads {
                    if let Some(d) = overlap_depth(pa, pb) {
                        if pads.as_ref().map(|(m, _, _)| d > *m).unwrap_or(true) {
                            pads = Some((d, *pa, *pb));
                        }
                    }
                }
            }
            let crtyd = courtyard_overlap(a, b);
            let has_crtyd = a.courtyard.is_some() && b.courtyard.is_some();
            let all = overlap_depth(&a.all, &b.all).unwrap_or(0.0);

            // `kind`, the depth, and the two rectangles that actually collided
            // — the geometry the `clear_by`/`fix` advice is derived from.
            let (kind, depth, ra, rb) = match (&pads, &crtyd) {
                (Some((d, pa, pb)), _) => ("pads", *d, *pa, *pb),
                (None, Some(_)) => (
                    "courtyard",
                    crtyd.as_ref().unwrap().depth_mm,
                    // The courtyard BOXES are the right rectangles to report and
                    // to move against: the depth comes from the true polygon
                    // intersection, but "which way out" is an axis decision, and
                    // for the concave case the box is the conservative answer.
                    a.courtyard.unwrap_or(a.all),
                    b.courtyard.unwrap_or(b.all),
                ),
                // Neither pads nor courtyards collide. If a courtyard is
                // MISSING we cannot rule the pair out; otherwise it is
                // silk/fab only.
                (None, None) if !has_crtyd => ("bbox", all, a.all, b.all),
                (None, None) => {
                    // [R3-50] WHICH graphic layer actually touches?
                    //
                    // The row used to be emitted from the pad+graphics+courtyard
                    // BOUNDING BOXES, so it fired whenever two parts' boxes
                    // merely overlapped. On the trail-cam board that produced 7
                    // rows, all "U3 vs a small part beside the module": U3's
                    // courtyard is notched, the small parts sit legally in the
                    // notch (`drc` agrees, and H2.5 already stopped counting
                    // them as overlaps) — but their boxes intersect, so a row
                    // appeared that no placement could clear short of leaving a
                    // 24 mm gap around the module. Now the row is only emitted
                    // when SILK actually touches silk, which is the only case an
                    // agent can act on and the only one `drc` would ever file.
                    // F.Fab is a documentation layer: never manufactured, cannot
                    // collide, and a module's fab body drawing spans its whole
                    // footprint — so a fab-only touch is counted, not listed.
                    // Both suppressed classes are counted so nothing vanishes
                    // silently.
                    let silk = a
                        .silk
                        .zip(b.silk)
                        .and_then(|(sa, sb)| overlap_depth(&sa, &sb).map(|d| (d, sa, sb)));
                    let fab = a
                        .fab
                        .zip(b.fab)
                        .and_then(|(fa, fb)| overlap_depth(&fa, &fb).map(|d| (d, fa, fb)));
                    match (silk, fab) {
                        (Some((d, sa, sb)), f) => {
                            let mut layers = vec!["F.SilkS/B.SilkS"];
                            if f.is_some() {
                                layers.push("F.Fab/B.Fab");
                            }
                            graphic_overlaps.push(json!({
                                "a": a.refdes,
                                "b": b.refdes,
                                "kind": "silk",
                                "layers": layers,
                                "overlap_mm": round3(d),
                                "area_mm2": round3(sa.overlap_area(&sb)),
                                "a_bbox_mm": rect4(&sa),
                                "b_bbox_mm": rect4(&sb),
                            }));
                        }
                        // Fab only: counted, not listed. See above.
                        (None, Some(_)) => fab_only_suppressed += 1,
                        // No graphic touches at all — only the parts' overall
                        // boxes (pads + courtyard extent) intersect, which is
                        // exactly the legal-part-in-a-notched-courtyard case.
                        (None, None) => no_graphic_contact += 1,
                    }
                    continue;
                }
            };

            // [R3-35] Direction + rectangles: move `b` by `clear_by_mm[dir]`, or
            // `a` by the same amount the other way. `fix` picks the CHEAPEST
            // single move — the smaller part (fewer pads), along the shorter
            // axis — and spells out the `place --at` that performs it.
            let (mut row, dirs) = (
                json!({
                    "a": a.refdes,
                    "b": b.refdes,
                    "kind": kind,
                    "overlap_mm": round3(depth),
                    "courtyard_overlap_mm": crtyd.as_ref().map(|c| round3(c.depth_mm)),
                    "courtyard_overlap_area_mm2": crtyd.as_ref().map(|c| round3(c.area_mm2)),
                    "pads_overlap_mm": pads.as_ref().map(|(d, _, _)| round3(*d)),
                    "area_mm2": round3(area),
                    // The two rectangles that collided, and their intersection.
                    "a_bbox_mm": rect4(&ra),
                    "b_bbox_mm": rect4(&rb),
                    "a_courtyard_mm": a.courtyard.as_ref().map(rect4),
                    "b_courtyard_mm": b.courtyard.as_ref().map(rect4),
                    // For a courtyard collision this is the TRUE polygon
                    // intersection's bounding rect (a T-shaped module courtyard
                    // is not its box); elsewhere it is the box intersection.
                    // `clear_by_mm` below is deliberately the more conservative
                    // BOX-based distance — clearing the boxes always clears the
                    // polygons, the converse is not guaranteed.
                    "overlap_bbox_mm": crtyd
                        .as_ref()
                        .filter(|_| kind == "courtyard")
                        .and_then(|c| c.region.as_ref().map(rect4))
                        .or_else(|| overlap_rect(&ra, &rb).as_ref().map(rect4)),
                }),
                clear_by(&ra, &rb),
            );
            if let Some((left, right, up, down)) = dirs {
                row["clear_by_mm"] = json!({
                    "left": round3(left),
                    "right": round3(right),
                    "up": round3(up),
                    "down": round3(down),
                });
                // Cheapest part to move: fewer pads wins, ties go to `b`.
                let move_a = a.pads.len() < b.pads.len();
                let (mover, origin) = if move_a {
                    (&a.refdes, board.footprints[i].pos)
                } else {
                    (&b.refdes, board.footprints[j].pos)
                };
                // Moving `a` clears by the same distances, mirrored.
                let opts4: [(&str, f64, f64, f64); 4] = if move_a {
                    [
                        ("right", left, left, 0.0),
                        ("left", right, -right, 0.0),
                        ("down", up, 0.0, up),
                        ("up", down, 0.0, -down),
                    ]
                } else {
                    [
                        ("left", left, -left, 0.0),
                        ("right", right, right, 0.0),
                        ("up", up, 0.0, -up),
                        ("down", down, 0.0, down),
                    ]
                };
                let best = opts4
                    .iter()
                    .min_by(|x, y| x.1.total_cmp(&y.1))
                    .expect("four directions");
                let (nx, ny) = (iu_mm(origin.x) + best.2, iu_mm(origin.y) + best.3);
                row["fix"] = json!({
                    "move": mover,
                    "dir": best.0,
                    "dist_mm": round3(best.1),
                    "at": [round3(nx), round3(ny)],
                    "command": format!("pcbr place --board <B> --ref {mover} --at {nx:.3},{ny:.3}"),
                });
            }
            overlaps.push(row);
        }
    }

    // --- stranded footprint keepouts (see `stranded_keepouts`) ---
    let stranded = stranded_keepouts(&board);

    // --- offboard: footprints whose geometry leaves the Edge.Cuts outline ---
    //
    // [H2.5] `offboard: ["U1"]` named the part and nothing else, so an agent had
    // to bisect test placements on a scratch copy to find the limit — when the
    // real cause was a courtyard poking 0.15 mm past one edge. Every offending
    // ITEM is now measured: which pad / courtyard / graphic crosses which board
    // edge, and by how many mm.
    let outline = board_outline_bbox(&board);
    let mut offboard: Vec<String> = Vec::new();
    let mut offboard_items: Vec<Value> = Vec::new();
    let mut offboard_allowed: Vec<Value> = Vec::new();
    if let Some(ob) = &outline {
        for e in &ext {
            let items = offboard_detail(e, ob);
            if items.is_empty() {
                continue;
            }
            let worst = items
                .iter()
                .map(|i| i["overhang_mm"].as_f64().unwrap_or(0.0))
                .fold(0.0_f64, f64::max);
            let row = json!({
                "ref": e.refdes,
                "overhang_mm": round3(worst),
                "what": items[0]["what"].clone(),
                "side": items[0]["side"].clone(),
                "items": items,
            });
            // An INTENTIONAL overhang (a board-edge connector, a castellated
            // module) can be accepted: by ref (`--allow-offboard J1`) or by
            // amount (`--allow-overhang 0.2`). Accepted parts are reported
            // separately so the decision stays visible, and `offboard` — the
            // number the placement loop drives to zero — can actually reach 0.
            if opts.allow_offboard.iter().any(|r| r == &e.refdes)
                || worst <= opts.allow_overhang_mm + 1e-9
            {
                offboard_allowed.push(row);
            } else {
                offboard.push(e.refdes.clone());
                offboard_items.push(row);
            }
        }
    }

    // --- keepouts / rule areas ALREADY on the board ---
    //
    // [R4-05, raised by the keepout group; placement-time half] `place-check`
    // has always reported `stranded_keepouts` — a keepout left at its
    // library-local position by an older `pcbr` — but said nothing at all about
    // a CORRECTLY placed one. That is the case that costs time: the trail-cam
    // agent's `RF_Module:ESP32-WROOM-32` drops a 48 x 21 mm no-copper region on
    // the board, 21 % of its area, and the agent found out by seeing a void in
    // a render after routing. At `place-check` time the part can still be
    // moved; after routing it cannot.
    //
    // Board-owned rule areas are listed alongside footprint-owned ones: an
    // agent that drew one by hand ten commands ago is no better placed to
    // remember it than one that inherited it from a library part.
    //
    // Under `--from`/`--ref --at` these are the CANDIDATE positions: a
    // footprint's zones are transformed with it by `transform_footprint`, so
    // moving the module moves its antenna keep-out, and the row says where the
    // keep-out would land.
    //
    // Read-only, through the existing helpers (`query::all_zones`,
    // `zone::Forbids::of`), so there is exactly one definition of "what does
    // this rule area forbid" across `zones`, `locate --region` and here.
    let mut keepouts: Vec<Value> = Vec::new();
    {
        let board_area = outline.as_ref().map(|o| o.width() * o.height()).filter(|a| *a > 0.0);
        let enabled = board.enabled_layers();
        for (owner, z) in crate::query::all_zones(&board) {
            if !z.is_rule_area || z.poly.outline_count() == 0 {
                continue;
            }
            let r = poly_rect(&z.poly);
            // `area()` is IU² (nm²); 1 mm² = 1e12 nm².
            let area = z.poly.area() / 1.0e12;
            // Intersect with the board's ENABLED layers: a library keep-out
            // declares all 32 copper layers, and printing 32 names to say
            // "both sides of a 2-layer board" buries the line being read.
            let ls = z.layer_set & enabled;
            let layers: Vec<String> =
                ls.cu_stack().into_iter().filter(|&l| ls.test(l)).map(Lset::name).collect();
            keepouts.push(json!({
                "ref": owner,
                "layers": layers,
                "forbids": crate::zone::Forbids::of(z).names(),
                "bbox_mm": rect4(&r),
                "size_mm": [round3(r.width()), round3(r.height())],
                "area_mm2": round3(area),
                "board_area_pct": board_area.map(|b| round3(area / b * 100.0)),
            }));
        }
        // Biggest first: the one that will cost the most routing space.
        keepouts.sort_by(|a, b| {
            b["area_mm2"].as_f64().unwrap_or(0.0).total_cmp(&a["area_mm2"].as_f64().unwrap_or(0.0))
        });
    }

    // --- edge clearance: the DRC keep-out band `offboard` does not know about ---
    //
    // [R3-34] `offboard` answers "does any of this part's geometry leave the
    // Edge.Cuts outline?" — a purely topological test. `drc`'s
    // `copper_edge_clearance` answers a different question: is any COPPER closer
    // to the board edge than the rule allows? A part can be 100 % on-board and
    // still be four DRC errors (rp2040: U2's four top pads sat 0.30 mm from the
    // edge, the jlcpcb rule wants 0.50 mm — `place-check` said `offboard 0` and
    // an agent that trusted it routed the whole board first). So place-check now
    // reports the band too, using the SAME constraint value the DRC engine gates
    // on: `BoardDesignSettings::copper_edge_clearance` overlaid with the sibling
    // `.kicad_pro`'s `board.design_settings.rules.min_copper_edge_clearance`
    // (`kicad_drc::engine` adds it as the EdgeClearance minimum;
    // `fab_profiles::effective_board_settings` is the same overlay `rules` and
    // `drc` use), so the two cannot disagree about the NUMBER.
    //
    // They can still differ in GEOMETRY: this measures pad boxes against the
    // Edge.Cuts BOUNDING BOX, which is what `offboard` has always done, while
    // `drc` tests true shapes against every Edge.Cuts primitive. On a
    // rectangular outline they agree; on a rounded/cut-out outline `drc` is
    // authoritative and may find more. That caveat is on the row.
    let project = crate::netclass::load_sibling_project(board_path);
    let bds = crate::fab_profiles::effective_board_settings(&board, project.as_ref());
    let edge_clearance_mm = iu_mm(bds.copper_edge_clearance);
    let mut edge_clearance_items: Vec<Value> = Vec::new();
    if let (Some(ob), true) = (&outline, edge_clearance_mm > 0.0) {
        for (e, fp) in ext.iter().zip(&board.footprints) {
            // A part the agent has DECLARED a deliberate board-edge part
            // (`--allow-offboard J1`) is inside the band on purpose; flagging it
            // would be noise it cannot act on, exactly as `offboard` would be.
            if opts.allow_offboard.iter().any(|r| r == &e.refdes) {
                continue;
            }
            let mut worst: Option<(f64, &'static str, String, Rect)> = None;
            for (n, pr) in e.pads.iter().enumerate() {
                // A pad with no copper (a paste-only thermal, an NPTH mounting
                // hole) cannot violate a COPPER edge clearance.
                let cu = fp.pads[n].padstack.layer_set & board.enabled_layers();
                if !cu.cu_stack().iter().any(|&l| cu.test(l)) {
                    continue;
                }
                for (side, d) in [
                    ("left", pr.x0 - ob.x0),
                    ("top", pr.y0 - ob.y0),
                    ("right", ob.x1 - pr.x1),
                    ("bottom", ob.y1 - pr.y1),
                ] {
                    // Off-board pads are `offboard`'s business, not this one.
                    if d < 0.0 || d >= edge_clearance_mm - 1e-9 {
                        continue;
                    }
                    if worst.as_ref().map(|(w, _, _, _)| d < *w).unwrap_or(true) {
                        worst = Some((
                            d,
                            side,
                            format!("pad {}.{}", e.refdes, e.pad_names[n]),
                            *pr,
                        ));
                    }
                }
            }
            if let Some((d, side, what, pr)) = worst {
                edge_clearance_items.push(json!({
                    "ref": e.refdes,
                    "what": what,
                    "side": side,
                    "clearance_mm": round3(d),
                    "required_mm": round3(edge_clearance_mm),
                    "short_by_mm": round3(edge_clearance_mm - d),
                    "bbox_mm": rect4(&pr),
                }));
            }
        }
        edge_clearance_items.sort_by(|a, b| {
            a["clearance_mm"]
                .as_f64()
                .unwrap_or(0.0)
                .total_cmp(&b["clearance_mm"].as_f64().unwrap_or(0.0))
        });
    }

    // --- ratsnest length + crossings ---
    let rats = ratsnest(&board);
    // `+ 0.0` normalises the IEEE negative zero an empty sum can produce, which
    // printed a fully routed board's ratsnest as "-0.000 mm".
    let ratsnest_len_mm: f64 = rats.iter().map(|e| e.len_mm).sum::<f64>() + 0.0;
    let segs: Vec<((f64, f64), (f64, f64))> = rats
        .iter()
        .map(|e| ((e.a.x_mm, e.a.y_mm), (e.b.x_mm, e.b.y_mm)))
        .collect();
    let mut crossings = 0usize;
    for i in 0..segs.len() {
        for j in (i + 1)..segs.len() {
            if segments_cross(segs[i].0, segs[i].1, segs[j].0, segs[j].1) {
                crossings += 1;
            }
        }
    }

    // [R3-10] `crossings` is a poor placement OBJECTIVE on its own: a board-wide
    // power net contributes one MST edge per pad, those edges fan out across the
    // whole board and cross everything, and no placement removes them. On the
    // trailcam board GND (30 edges) and +3V3 (23) were 51 of 103 edges, so
    // removing an obvious fan of EIGHT crossing camera nets moved `crossings` by
    // 3 % — "I nearly re-placed the board a fourth time chasing a number that
    // could not move". `crossings_signal` counts crossings among the SIGNAL
    // edges only: every net named by `--except`, plus any net contributing a
    // large share of the ratsnest (a spine/power net), is left out. The excluded
    // list is reported so the figure is never a mystery.
    let mut per_net: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for e in &rats {
        *per_net.entry(e.net_name.as_str()).or_default() += 1;
    }
    // A net counts as a spine when it carries at least a tenth of the ratsnest
    // AND at least `SPINE_EDGE_FLOOR` edges in absolute terms. The floor matters:
    // on a 17-edge hobby board a 3-edge signal net is 18 % of the ratsnest and
    // is emphatically NOT a power spine, so without it `crossings_signal` would
    // quietly discard real signal congestion on exactly the small boards where
    // the plain total already works.
    const SPINE_EDGE_SHARE: f64 = 0.10;
    const SPINE_EDGE_FLOOR: usize = 8;
    let spine_min = ((rats.len() as f64 * SPINE_EDGE_SHARE).ceil() as usize).max(SPINE_EDGE_FLOOR);
    let mut excluded: Vec<String> = per_net
        .iter()
        .filter(|(_, &n)| n >= spine_min)
        .map(|(name, _)| (*name).to_string())
        .collect();
    for n in &opts.except_nets {
        if !excluded.iter().any(|e| e == n) {
            excluded.push(n.clone());
        }
    }
    excluded.sort();
    let signal: Vec<usize> = (0..rats.len())
        .filter(|&i| !excluded.iter().any(|n| n == &rats[i].net_name))
        .collect();
    let mut crossings_signal = 0usize;
    for (k, &i) in signal.iter().enumerate() {
        for &j in &signal[k + 1..] {
            if segments_cross(segs[i].0, segs[i].1, segs[j].0, segs[j].1) {
                crossings_signal += 1;
            }
        }
    }

    // [R3-10] "A total hides the one 49 mm net that is the real problem." The
    // longest individual ratsnest edges, signal nets first — the list atmega
    // built by hand (`ratsnest --json` sorted by `len_mm`) to find `VIN
    // D1.1 -> J2.8 at 49.1 mm`, which is what actually drove its re-placement.
    let mut worst_order: Vec<usize> = (0..rats.len()).collect();
    worst_order.sort_by(|&x, &y| rats[y].len_mm.total_cmp(&rats[x].len_mm));
    let worst_edges: Vec<Value> = worst_order
        .iter()
        .filter(|&&i| !excluded.iter().any(|n| n == &rats[i].net_name))
        .take(5)
        .map(|&i| {
            let e = &rats[i];
            json!({
                "net": e.net_name,
                "a": format!("{}.{}", e.a.refdes, e.a.pin),
                "b": format!("{}.{}", e.b.refdes, e.b.pin),
                "len_mm": round3(e.len_mm),
            })
        })
        .collect();

    if as_json {
        let doc = json!({
            // [R4-03] What was scored: the board as stored, or the board with
            // these candidate moves applied IN MEMORY. `written: false` is
            // always true of place-check — it is stated here so a reader of the
            // JSON alone cannot mistake a scored candidate for a committed one.
            "candidate": (!candidate_moves.is_empty()).then(|| json!({
                "from": opts.from,
                "moves": candidate_moves,
                "written": false,
                "note": "scored on an in-memory copy; the board file is UNCHANGED. \
                         Re-run `pcbr place` with the same --from/--ref --at to commit it.",
            })),
            "overlaps": overlaps,
            "graphic_overlaps": graphic_overlaps,
            "offboard": offboard,
            "offboard_items": offboard_items,
            "offboard_allowed": offboard_allowed,
            // [R3-34] The copper-edge-clearance band drc gates on, which
            // `offboard` (a pure inside/outside test) does not see.
            "edge_clearance_mm": round3(edge_clearance_mm),
            "edge_clearance_items": edge_clearance_items,
            "edge_clearance_note": "measured pad boxes vs the Edge.Cuts BOUNDING BOX; \
                 drc's copper_edge_clearance tests true shapes vs every Edge.Cuts primitive \
                 and is authoritative for a non-rectangular outline. offboard is a different \
                 test: a part fully ON the board can still break this rule.",
            "ratsnest_len_mm": (ratsnest_len_mm * 1000.0).round() / 1000.0,
            "crossings": crossings,
            // [R3-10] The placement-actionable crossing count + what it leaves out.
            "crossings_signal": crossings_signal,
            "crossings_excluded_nets": excluded,
            "worst_edges": worst_edges,
            "outline_present": outline.is_some(),
            // [R4-05] Rule areas ALREADY on the board, biggest first — the
            // no-copper regions the router and the filler will honour and that
            // nothing announced while the part could still be moved. Distinct
            // from `stranded_keepouts` below, which are keepouts in the WRONG
            // place; these are the correctly placed ones.
            "keepouts": keepouts,
            "stranded_keepouts": stranded,
            // [R3-50] Pairs deliberately NOT listed as graphic_overlaps, and why.
            "graphic_overlaps_suppressed": {
                "fab_only": fab_only_suppressed,
                "no_graphic_contact": no_graphic_contact,
            },
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        // [R4-03] Say up front that this is a HYPOTHETICAL score, and of what.
        if !candidate_moves.is_empty() {
            let moved: Vec<String> = candidate_moves
                .iter()
                .map(|m| {
                    format!(
                        "{} -> {:.3},{:.3} rot {:.1}",
                        m["ref"].as_str().unwrap_or("?"),
                        m["to"]["x"].as_f64().unwrap_or(0.0),
                        m["to"]["y"].as_f64().unwrap_or(0.0),
                        m["to"]["rot"].as_f64().unwrap_or(0.0),
                    )
                })
                .collect();
            println!(
                "place-check: scoring a CANDIDATE placement ({} move(s)): {}\n  \
                 (applied in memory only — the board file is UNCHANGED)",
                candidate_moves.len(),
                moved.join("; ")
            );
        }
        println!(
            "place-check: {} overlap pair(s), {} offboard, {} edge-clearance, rats {:.3} mm, \
             {} crossings ({} signal){}{}",
            overlaps.len(),
            offboard.len(),
            edge_clearance_items.len(),
            ratsnest_len_mm,
            crossings,
            crossings_signal,
            if outline.is_none() {
                " (no board outline)"
            } else {
                ""
            },
            if stranded.is_empty() {
                String::new()
            } else {
                format!(", {} STRANDED keepout(s)", stranded.len())
            },
        );
        if !overlaps.is_empty() {
            let pairs: Vec<String> = overlaps
                .iter()
                .map(|o| {
                    format!(
                        "{}~{} ({} overlap {:.3} mm)",
                        o["a"].as_str().unwrap_or("?"),
                        o["b"].as_str().unwrap_or("?"),
                        o["kind"].as_str().unwrap_or("?"),
                        o["overlap_mm"].as_f64().unwrap_or(0.0),
                    )
                })
                .collect();
            println!("  overlaps: {}", pairs.join(", "));
            // [R3-35] …and HOW TO CLEAR each one: which part, which way, how
            // far, and the exact `place` line that does it.
            for o in &overlaps {
                let Some(fix) = o.get("fix").filter(|f| !f.is_null()) else { continue };
                println!(
                    "    fix {}~{}: move {} {} {:.3} mm -> --at {:.3},{:.3}  (its box {} vs {})",
                    o["a"].as_str().unwrap_or("?"),
                    o["b"].as_str().unwrap_or("?"),
                    fix["move"].as_str().unwrap_or("?"),
                    fix["dir"].as_str().unwrap_or("?"),
                    fix["dist_mm"].as_f64().unwrap_or(0.0),
                    fix["at"][0].as_f64().unwrap_or(0.0),
                    fix["at"][1].as_f64().unwrap_or(0.0),
                    o["a_bbox_mm"],
                    o["b_bbox_mm"],
                );
            }
        }
        if !graphic_overlaps.is_empty() {
            let pairs: Vec<String> = graphic_overlaps
                .iter()
                .map(|o| {
                    format!("{}~{}", o["a"].as_str().unwrap_or("?"), o["b"].as_str().unwrap_or("?"))
                })
                .collect();
            println!(
                "  SILKSCREEN graphics touch (NOT a placement error, not counted): {}",
                pairs.join(", ")
            );
        }
        if fab_only_suppressed + no_graphic_contact > 0 {
            // [R3-50] Say the number, not the rows: a module's F.Fab body
            // drawing spans its whole footprint, so every neighbour "touches"
            // it and no placement can clear the rows.
            println!(
                "  ({fab_only_suppressed} pair(s) touch only on F.Fab/B.Fab — a documentation \
                 layer that is never manufactured — and {no_graphic_contact} pair(s) have \
                 overlapping overall boxes but NO touching graphic at all (a part sitting \
                 legally in a notched courtyard). Not listed: no placement can clear them.)"
            );
        }
        // [R3-34] The DRC keep-out band `offboard` cannot see.
        for row in &edge_clearance_items {
            println!(
                "  edge clearance: {} — {} is {:.3} mm from the {} board edge, rule wants \
                 {:.3} mm (short by {:.3} mm). This is ON the board, so `offboard` does NOT \
                 report it; `drc` files it as copper_edge_clearance.",
                row["ref"].as_str().unwrap_or("?"),
                row["what"].as_str().unwrap_or("?"),
                row["clearance_mm"].as_f64().unwrap_or(0.0),
                row["side"].as_str().unwrap_or("?"),
                row["required_mm"].as_f64().unwrap_or(0.0),
                row["short_by_mm"].as_f64().unwrap_or(0.0),
            );
        }
        // [H2.5] Say WHICH item is off the board and by how much, so the agent
        // can move the part by exactly that much instead of bisecting.
        for row in &offboard_items {
            println!(
                "  offboard: {} — {} is {:.3} mm past the {} board edge",
                row["ref"].as_str().unwrap_or("?"),
                row["what"].as_str().unwrap_or("?"),
                row["overhang_mm"].as_f64().unwrap_or(0.0),
                row["side"].as_str().unwrap_or("?"),
            );
            for it in row["items"].as_array().into_iter().flatten().skip(1) {
                println!(
                    "            also {} {:.3} mm past the {} edge",
                    it["what"].as_str().unwrap_or("?"),
                    it["overhang_mm"].as_f64().unwrap_or(0.0),
                    it["side"].as_str().unwrap_or("?"),
                );
            }
        }
        for row in &offboard_allowed {
            println!(
                "  offboard ACCEPTED: {} — {} is {:.3} mm past the {} board edge",
                row["ref"].as_str().unwrap_or("?"),
                row["what"].as_str().unwrap_or("?"),
                row["overhang_mm"].as_f64().unwrap_or(0.0),
                row["side"].as_str().unwrap_or("?"),
            );
        }
        // [R4-05] The no-copper regions already on the board, while the parts
        // that carry them can still be moved.
        if !keepouts.is_empty() {
            println!(
                "  {} KEEPOUT / rule area(s) on this board — no copper may be routed or poured \
                 inside them:",
                keepouts.len()
            );
            for k in &keepouts {
                let bb = &k["bbox_mm"];
                println!(
                    "    {:<6} {:.2} x {:.2} mm{} at ({:.2},{:.2})-({:.2},{:.2})  forbids {}  on {}",
                    k["ref"].as_str().unwrap_or("(board)"),
                    k["size_mm"][0].as_f64().unwrap_or(0.0),
                    k["size_mm"][1].as_f64().unwrap_or(0.0),
                    k["board_area_pct"]
                        .as_f64()
                        .map(|p| format!(" ({p:.1}% of the board)"))
                        .unwrap_or_default(),
                    bb[0].as_f64().unwrap_or(0.0),
                    bb[1].as_f64().unwrap_or(0.0),
                    bb[2].as_f64().unwrap_or(0.0),
                    bb[3].as_f64().unwrap_or(0.0),
                    k["forbids"]
                        .as_array()
                        .map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(","))
                        .unwrap_or_default(),
                    k["layers"]
                        .as_array()
                        .map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(","))
                        .unwrap_or_default(),
                );
            }
        }
        for z in &stranded {
            let zb: Vec<f64> = z["zone_bbox_mm"]
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_f64()).collect())
                .unwrap_or_default();
            println!(
                "  STRANDED keepout: {}'s {} lies outside {} at ({:.2},{:.2})-({:.2},{:.2}) mm, \
                 still at library-local coordinates (left behind by an older pcbr placement); \
                 it raises phantom DRC errors there and does NOT protect the part's real region",
                z["ref"].as_str().unwrap_or("?"),
                if z["rule_area"].as_bool().unwrap_or(false) { "rule area" } else { "zone" },
                z["ref"].as_str().unwrap_or("?"),
                zb.first().copied().unwrap_or(0.0),
                zb.get(1).copied().unwrap_or(0.0),
                zb.get(2).copied().unwrap_or(0.0),
                zb.get(3).copied().unwrap_or(0.0),
            );
        }
        // [R3-10] Say what `crossings_signal` leaves out, and name the longest
        // individual edges — the total hides the one net that is the problem.
        if !excluded.is_empty() {
            println!(
                "  crossings {crossings} total, {crossings_signal} among SIGNAL edges \
                 (spine/power nets excluded: {}). Drive crossings_signal — the total barely \
                 moves for a placement change because a power net's MST edges fan out over \
                 the whole board whatever you do.",
                excluded.join(",")
            );
        }
        if !worst_edges.is_empty() {
            let list: Vec<String> = worst_edges
                .iter()
                .take(3)
                .map(|e| {
                    format!(
                        "{} {}->{} {:.1} mm",
                        e["net"].as_str().unwrap_or("?"),
                        e["a"].as_str().unwrap_or("?"),
                        e["b"].as_str().unwrap_or("?"),
                        e["len_mm"].as_f64().unwrap_or(0.0)
                    )
                })
                .collect();
            println!("  longest signal ratsnest edges: {}", list.join(", "));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_connectivity::{BoardItemRef, ConnectivityData};

    const REAL_BOARD: &str = "/root/workspace/kicad/qa/data/pcbnew/issue16182.kicad_pcb";

    /// Translating a footprint keeps it internally intact: every pad keeps its
    /// position RELATIVE to the footprint origin (so pads stay coincident with
    /// silk), and the origin lands exactly where asked.
    #[test]
    fn translate_keeps_footprint_intact() {
        let mut board = load(REAL_BOARD);
        let fi = find_footprint(&board, "R401").unwrap();

        // Snapshot pad offsets relative to the origin before the move.
        let before_origin = board.footprints[fi].pos;
        let before_offsets: Vec<Vector2I> = board.footprints[fi]
            .pads
            .iter()
            .map(|p| p.pos - before_origin)
            .collect();

        let new_pos = Vector2I::new(mm_to_iu(120.0), mm_to_iu(123.0));
        let delta = new_pos - before_origin;
        translate_footprint(&mut board.footprints[fi], delta);

        // Origin landed exactly.
        assert_eq!(board.footprints[fi].pos, new_pos);
        // Every pad kept its offset (footprint stayed rigid).
        for (pad, off) in board.footprints[fi].pads.iter().zip(&before_offsets) {
            assert_eq!(pad.pos - new_pos, *off, "pad drifted relative to origin");
        }
    }

    /// Rotating a footprint by 90° preserves the distance of every pad from the
    /// origin (a rigid rotation) and advances the footprint orientation.
    #[test]
    fn rotate_preserves_pad_radii() {
        let mut board = load(REAL_BOARD);
        let fi = find_footprint(&board, "U401").unwrap();
        let center = board.footprints[fi].pos;
        let before_orient = board.footprints[fi].orientation.as_degrees();

        let radii_before: Vec<f64> = board.footprints[fi]
            .pads
            .iter()
            .map(|p| {
                let d = p.pos - center;
                ((d.x as f64).powi(2) + (d.y as f64).powi(2)).sqrt()
            })
            .collect();

        rotate_footprint(
            &mut board.footprints[fi],
            center,
            EdaAngle::new(90.0, EdaAngleUnit::Degrees),
        );

        let radii_after: Vec<f64> = board.footprints[fi]
            .pads
            .iter()
            .map(|p| {
                let d = p.pos - center;
                ((d.x as f64).powi(2) + (d.y as f64).powi(2)).sqrt()
            })
            .collect();

        for (a, b) in radii_before.iter().zip(&radii_after) {
            assert!((a - b).abs() < 1.0, "pad radius changed under rotation");
        }
        let after_orient = board.footprints[fi].orientation.as_degrees();
        assert!(((after_orient - before_orient).rem_euclid(360.0) - 90.0).abs() < 1e-6);
    }

    /// Moving a footprint does NOT change which pads are electrically connected
    /// (placement is geometry, not netlist): the connectivity clusters are
    /// unaffected by a translate.
    #[test]
    fn move_preserves_netlist_membership() {
        let mut board = load(REAL_BOARD);
        let fi = find_footprint(&board, "R405").unwrap();
        let net_before = board.footprints[fi].pads[0].connected.net_code;
        translate_footprint(
            &mut board.footprints[fi],
            Vector2I::new(mm_to_iu(-30.0), mm_to_iu(10.0)),
        );
        assert_eq!(board.footprints[fi].pads[0].connected.net_code, net_before);

        // And connectivity still builds.
        let mut data = ConnectivityData::build(&board);
        let _ = data.connected_items(BoardItemRef::Pad(fi, 0), 0);
    }

    #[test]
    fn segments_cross_basic() {
        // An X crosses.
        assert!(segments_cross((0.0, 0.0), (2.0, 2.0), (0.0, 2.0), (2.0, 0.0)));
        // Parallel lines do not.
        assert!(!segments_cross((0.0, 0.0), (2.0, 0.0), (0.0, 1.0), (2.0, 1.0)));
        // Shared endpoint does not count as a crossing.
        assert!(!segments_cross((0.0, 0.0), (2.0, 2.0), (0.0, 0.0), (2.0, 0.0)));
    }
}
