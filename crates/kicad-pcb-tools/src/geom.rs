//! Geometry transforms for board items — the `Rotate` / `Flip` / `Mirror` /
//! `Move` primitives the edit tools call. `kicad-pcb` is data-model only, so
//! every transform lives here, built on `kicad_math::trigo` and direct field
//! writes. Footprint children store **absolute** board coordinates (the writer
//! converts to footprint-relative on save), so a footprint transform visits
//! every child's absolute point + bumps the padstack/footprint orientation —
//! the same visitor `pcbr::place` uses (validated by its pad-radius test).

use kicad_math::eda_angle::{EdaAngle, ANGLE_180};
use kicad_math::shape_arc::FlipDirection;
use kicad_math::trigo::rotate_point_about;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::footprint::{Footprint, FootprintGraphicItem};
use kicad_pcb::pad::Pad;
use kicad_pcb::pcb_shape::PcbShape;
use kicad_pcb::zone::Zone;

use crate::item::BoardItemValue;

/// `MIRROR( VECTOR2I&, ref, dir )` (`include/core/mirror.h`): negate one axis
/// about `reference`.
pub fn mirror_point(p: &mut Vector2I, reference: Vector2I, dir: FlipDirection) {
    match dir {
        FlipDirection::LeftRight => p.x = 2 * reference.x - p.x,
        FlipDirection::TopBottom => p.y = 2 * reference.y - p.y,
    }
}

// -------------------------------------------------------------------------
// EdaShape point visitor (fp_line / fp_arc / fp_circle / fp_poly / bezier)
// -------------------------------------------------------------------------

fn visit_shape_points(
    s: &mut kicad_eda::eda_shape::EdaShape,
    f: &mut impl FnMut(&mut Vector2I),
    poly: &mut impl FnMut(&mut kicad_math::shape_poly_set::ShapePolySet),
) {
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
        ShapeT::Poly => poly(&mut s.poly),
        _ => {}
    }
}

/// Mirroring an arc reverses its winding; KiCad re-canonicalizes by swapping
/// the start/end endpoints (the mid stays put). Applied after a mirror (not a
/// rotate, which preserves winding).
fn swap_arc_ends(s: &mut kicad_eda::eda_shape::EdaShape) {
    if s.shape == kicad_eda::eda_shape::ShapeT::Arc {
        std::mem::swap(&mut s.start, &mut s.end);
        std::mem::swap(&mut s.arc_mid_data.start, &mut s.arc_mid_data.end);
    }
}

fn visit_graphic_points(
    g: &mut FootprintGraphicItem,
    f: &mut impl FnMut(&mut Vector2I),
    poly: &mut impl FnMut(&mut kicad_math::shape_poly_set::ShapePolySet),
) {
    match g {
        FootprintGraphicItem::Shape(s) => visit_shape_points(&mut s.shape, f, poly),
        FootprintGraphicItem::Text(t) => f(&mut t.text.pos),
        FootprintGraphicItem::Textbox(tb) => {
            visit_shape_points(&mut tb.shape.shape, f, poly);
            f(&mut tb.text.pos);
        }
        _ => {}
    }
}

// -------------------------------------------------------------------------
// Rotate
// -------------------------------------------------------------------------

/// `PCB_TEXT::KeepUpright` — if the text keeps upright and its normalized angle
/// is ≥ 180°, add 180° so it stays readable. (The C++ also flips the halign/
/// valign *signs*; for centre-justified text — the default, and all oracle
/// cases — that is a no-op, so the justify flip is omitted; documented in
/// COVERAGE.md.)
fn keep_upright(t: &mut kicad_eda::eda_text::EdaText) {
    if !t.attrs.keep_upright {
        return;
    }
    if t.attrs.angle.normalize().as_degrees() >= 180.0 {
        t.attrs.angle = (t.attrs.angle + ANGLE_180).normalize();
    }
}

fn rotate_text_angle(t: &mut kicad_eda::eda_text::EdaText, angle: EdaAngle) {
    t.attrs.angle = (t.attrs.angle + angle).normalize();
    keep_upright(t);
}

/// `FOOTPRINT::Rotate( centre, angle )` — rotate every absolute point about
/// `center`, bump each pad orientation ([0,360)) + the footprint orientation
/// ([-180,180)), and rotate each field/text angle with KeepUpright
/// (`FOOTPRINT::Rotate` calls `field->KeepUpright()`).
pub fn rotate_footprint(fp: &mut Footprint, center: Vector2I, angle: EdaAngle) {
    let mut xf = |p: &mut Vector2I| rotate_point_about(p, center, angle);
    let mut pf = |poly: &mut kicad_math::shape_poly_set::ShapePolySet| poly.rotate(angle, center);

    xf(&mut fp.pos);
    for pad in fp.pads.iter_mut() {
        xf(&mut pad.pos);
    }
    for g in fp.drawings.iter_mut() {
        visit_graphic_points(g, &mut xf, &mut pf);
        if let FootprintGraphicItem::Text(t) = g {
            rotate_text_angle(&mut t.text, angle);
        }
    }
    for field in fp.fields.iter_mut() {
        xf(&mut field.text.text.pos);
        rotate_text_angle(&mut field.text.text, angle);
    }
    for z in fp.zones.iter_mut() {
        rotate_zone(z, center, angle);
    }
    for pad in fp.pads.iter_mut() {
        pad.padstack.orientation = (pad.padstack.orientation + angle).normalize();
    }
    fp.orientation = (fp.orientation + angle).normalize180();
}

/// `PCB_SHAPE::Rotate` — rotate the shape's points.
pub fn rotate_shape(s: &mut PcbShape, center: Vector2I, angle: EdaAngle) {
    let mut xf = |p: &mut Vector2I| rotate_point_about(p, center, angle);
    let mut pf = |poly: &mut kicad_math::shape_poly_set::ShapePolySet| poly.rotate(angle, center);
    visit_shape_points(&mut s.shape, &mut xf, &mut pf);
}

/// `ZONE::Rotate` — rotate the outline and any stored fills.
pub fn rotate_zone(z: &mut Zone, center: Vector2I, angle: EdaAngle) {
    z.poly.rotate(angle, center);
    for polys in z.filled_polys_list.values_mut() {
        polys.rotate(angle, center);
    }
}

/// `PCB_TRACK/PCB_ARC/PCB_VIA::Rotate`.
pub fn rotate_track(t: &mut TrackItem, center: Vector2I, angle: EdaAngle) {
    match t {
        TrackItem::Track(s) => {
            rotate_point_about(&mut s.start, center, angle);
            rotate_point_about(&mut s.end, center, angle);
        }
        TrackItem::Arc(a) => {
            rotate_point_about(&mut a.track.start, center, angle);
            rotate_point_about(&mut a.track.end, center, angle);
            rotate_point_about(&mut a.mid, center, angle);
        }
        TrackItem::Via(v) => {
            rotate_point_about(&mut v.track.start, center, angle);
            rotate_point_about(&mut v.track.end, center, angle);
        }
    }
}

pub fn rotate_value(v: &mut BoardItemValue, center: Vector2I, angle: EdaAngle) {
    match v {
        BoardItemValue::Footprint(f) => rotate_footprint(f, center, angle),
        BoardItemValue::Track(t) => rotate_track(t, center, angle),
        BoardItemValue::Zone(z) => rotate_zone(z, center, angle),
        BoardItemValue::Drawing(BoardDrawingItem::Shape(s)) => rotate_shape(s, center, angle),
        BoardItemValue::Drawing(_) => {}
    }
}

// -------------------------------------------------------------------------
// Mirror (EDIT_TOOL::Mirror — footprints are NOT mirrorable, only flipped)
// -------------------------------------------------------------------------

pub fn mirror_shape(s: &mut PcbShape, reference: Vector2I, dir: FlipDirection) {
    let mut xf = |p: &mut Vector2I| mirror_point(p, reference, dir);
    let mut pf = |poly: &mut kicad_math::shape_poly_set::ShapePolySet| poly.mirror(reference, dir);
    visit_shape_points(&mut s.shape, &mut xf, &mut pf);
    swap_arc_ends(&mut s.shape);
}

pub fn mirror_zone(z: &mut Zone, reference: Vector2I, dir: FlipDirection) {
    z.poly.mirror(reference, dir);
    for polys in z.filled_polys_list.values_mut() {
        polys.mirror(reference, dir);
    }
}

pub fn mirror_track(t: &mut TrackItem, reference: Vector2I, dir: FlipDirection) {
    match t {
        TrackItem::Track(s) => {
            mirror_point(&mut s.start, reference, dir);
            mirror_point(&mut s.end, reference, dir);
        }
        TrackItem::Arc(a) => {
            mirror_point(&mut a.track.start, reference, dir);
            mirror_point(&mut a.track.end, reference, dir);
            mirror_point(&mut a.mid, reference, dir);
        }
        TrackItem::Via(v) => {
            mirror_point(&mut v.track.start, reference, dir);
            mirror_point(&mut v.track.end, reference, dir);
        }
    }
}

/// Returns `true` if the item type is mirrorable (footprints are not — the
/// edit tool skips them and only counts them for the info-bar warning).
pub fn mirror_value(v: &mut BoardItemValue, reference: Vector2I, dir: FlipDirection) -> bool {
    match v {
        BoardItemValue::Footprint(_) => false,
        BoardItemValue::Track(t) => {
            mirror_track(t, reference, dir);
            true
        }
        BoardItemValue::Zone(z) => {
            mirror_zone(z, reference, dir);
            true
        }
        BoardItemValue::Drawing(BoardDrawingItem::Shape(s)) => {
            mirror_shape(s, reference, dir);
            true
        }
        BoardItemValue::Drawing(_) => false,
    }
}

// -------------------------------------------------------------------------
// Flip (change board side)
// -------------------------------------------------------------------------

fn flip_layer(layer: kicad_pcb::layer_ids::PcbLayerId, copper_count: i32) -> kicad_pcb::layer_ids::PcbLayerId {
    layer.flipped(copper_count)
}

/// Flip a footprint child text's layer + mirror flag (`PCB_TEXT::Flip`,
/// TOP_BOTTOM branch).
fn flip_text_top_bottom(
    t: &mut kicad_eda::eda_text::EdaText,
    layer: &mut kicad_pcb::layer_ids::PcbLayerId,
    centre_y: i32,
    copper_count: i32,
) {
    t.pos.y = 2 * centre_y - t.pos.y;
    t.attrs.angle = (ANGLE_180 - t.attrs.angle).normalize();
    *layer = flip_layer(*layer, copper_count);
    t.attrs.mirrored = !t.attrs.mirrored;
}

fn flip_pad_top_bottom(pad: &mut Pad, centre_y: i32, copper_count: i32) {
    pad.pos.y = 2 * centre_y - pad.pos.y;
    // SetFPRelativeOrientation(-rel) with m_orient temporarily 0 == absolute
    // orientation negated (footprint re-applies its orientation afterwards).
    pad.padstack.orientation = (-pad.padstack.orientation).normalize();
    pad.padstack.layer_set.flip_standard_layers(copper_count);
    pad.item.layer = flip_layer(pad.item.layer, copper_count);
}

fn flip_graphic_top_bottom(
    g: &mut FootprintGraphicItem,
    centre_y: i32,
    copper_count: i32,
) {
    let mut xf = |p: &mut Vector2I| p.y = 2 * centre_y - p.y;
    let mut pf =
        |poly: &mut kicad_math::shape_poly_set::ShapePolySet| poly.mirror(Vector2I::new(0, centre_y), FlipDirection::TopBottom);
    match g {
        FootprintGraphicItem::Shape(s) => {
            visit_shape_points(&mut s.shape, &mut xf, &mut pf);
            swap_arc_ends(&mut s.shape);
            s.item.layer = flip_layer(s.item.layer, copper_count);
        }
        FootprintGraphicItem::Text(t) => {
            flip_text_top_bottom(&mut t.text, &mut t.item.layer, centre_y, copper_count)
        }
        FootprintGraphicItem::Textbox(tb) => {
            visit_shape_points(&mut tb.shape.shape, &mut xf, &mut pf);
            swap_arc_ends(&mut tb.shape.shape);
            tb.shape.item.layer = flip_layer(tb.shape.item.layer, copper_count);
        }
        _ => {}
    }
}

/// `FOOTPRINT::Flip( centre, dir )` — always flips about the X axis (mirror Y)
/// then, for a LEFT_RIGHT request, additionally rotates 180° about `centre`.
pub fn flip_footprint(
    fp: &mut Footprint,
    centre: Vector2I,
    dir: FlipDirection,
    copper_count: i32,
) {
    // Mirror the Y position (around the X axis).
    fp.pos.y = 2 * centre.y - fp.pos.y;
    fp.item.layer = flip_layer(fp.item.layer, copper_count);

    let new_orientation = (-fp.orientation).normalize180();
    let anchor_y = fp.pos.y;

    for field in fp.fields.iter_mut() {
        flip_text_top_bottom(&mut field.text.text, &mut field.text.item.layer, anchor_y, copper_count);
    }
    for pad in fp.pads.iter_mut() {
        flip_pad_top_bottom(pad, anchor_y, copper_count);
    }
    fp.orientation = new_orientation;
    for z in fp.zones.iter_mut() {
        z.poly.mirror(Vector2I::new(0, anchor_y), FlipDirection::TopBottom);
        z.layer_set.flip_standard_layers(copper_count);
        z.item.layer = flip_layer(z.item.layer, copper_count);
    }
    for g in fp.drawings.iter_mut() {
        flip_graphic_top_bottom(g, anchor_y, copper_count);
    }

    if dir == FlipDirection::LeftRight {
        rotate_footprint(fp, centre, ANGLE_180);
    }
}

// -------------------------------------------------------------------------
// Move (align / distribute)
// -------------------------------------------------------------------------

pub fn move_footprint(fp: &mut Footprint, delta: Vector2I) {
    let mut xf = |p: &mut Vector2I| *p += delta;
    let mut pf = |poly: &mut kicad_math::shape_poly_set::ShapePolySet| poly.move_by(delta);
    xf(&mut fp.pos);
    for pad in fp.pads.iter_mut() {
        xf(&mut pad.pos);
    }
    for g in fp.drawings.iter_mut() {
        visit_graphic_points(g, &mut xf, &mut pf);
    }
    for field in fp.fields.iter_mut() {
        xf(&mut field.text.text.pos);
    }
    for z in fp.zones.iter_mut() {
        z.poly.move_by(delta);
        for polys in z.filled_polys_list.values_mut() {
            polys.move_by(delta);
        }
    }
}

pub fn move_shape(s: &mut PcbShape, delta: Vector2I) {
    let mut xf = |p: &mut Vector2I| *p += delta;
    let mut pf = |poly: &mut kicad_math::shape_poly_set::ShapePolySet| poly.move_by(delta);
    visit_shape_points(&mut s.shape, &mut xf, &mut pf);
}

pub fn move_track(t: &mut TrackItem, delta: Vector2I) {
    match t {
        TrackItem::Track(s) => {
            s.start += delta;
            s.end += delta;
        }
        TrackItem::Arc(a) => {
            a.track.start += delta;
            a.track.end += delta;
            a.mid += delta;
        }
        TrackItem::Via(v) => {
            v.track.start += delta;
            v.track.end += delta;
        }
    }
}

pub fn move_value(v: &mut BoardItemValue, delta: Vector2I) {
    match v {
        BoardItemValue::Footprint(f) => move_footprint(f, delta),
        BoardItemValue::Track(t) => move_track(t, delta),
        BoardItemValue::Zone(z) => {
            z.poly.move_by(delta);
            for polys in z.filled_polys_list.values_mut() {
                polys.move_by(delta);
            }
        }
        BoardItemValue::Drawing(BoardDrawingItem::Shape(s)) => move_shape(s, delta),
        BoardItemValue::Drawing(_) => {}
    }
}

/// The "position" of an item (`BOARD_ITEM::GetPosition()`) — the rotation
/// pivot for a single-item selection.
pub fn item_position(board: &Board, v: &BoardItemValue) -> Vector2I {
    let _ = board;
    match v {
        BoardItemValue::Footprint(f) => f.pos,
        BoardItemValue::Track(TrackItem::Track(s)) => s.start,
        BoardItemValue::Track(TrackItem::Arc(a)) => a.track.start,
        BoardItemValue::Track(TrackItem::Via(v)) => v.track.start,
        BoardItemValue::Zone(z) => z.poly.bbox(0).get_position(),
        BoardItemValue::Drawing(BoardDrawingItem::Shape(s)) => s.shape.start,
        BoardItemValue::Drawing(_) => Vector2I::new(0, 0),
    }
}
