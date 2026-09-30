//! Geometry transforms for board items — the `Rotate` / `Flip` / `Mirror` /
//! `Move` primitives the edit tools call. `kicad-pcb` is data-model only, so
//! every transform lives here, built on `kicad_math::trigo` and direct field
//! writes. Footprint children store **absolute** board coordinates (the writer
//! converts to footprint-relative on save), so a footprint transform visits
//! every child's absolute point + bumps the padstack/footprint orientation —
//! the same visitor `pcbr::place` uses (validated by its pad-radius test).

use kicad_math::eda_angle::{EdaAngle, ANGLE_0, ANGLE_180};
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

/// `PCB_TEXT::KeepUpright` (`pcb_text.cpp:317`, 9.0.2): if the text keeps
/// upright and its normalized angle is >= 180 degrees, negate both
/// justifications and turn it by 180 degrees so it stays readable.
fn keep_upright(t: &mut kicad_eda::eda_text::EdaText) {
    use kicad_font::{GrTextHAlign, GrTextVAlign};

    if !t.attrs.keep_upright {
        return;
    }

    let mut new_angle = t.attrs.angle.normalize();

    if new_angle >= ANGLE_180 {
        // static_cast<GR_TEXT_H_ALIGN_T>( -GetHorizJustify() )
        t.attrs.halign = match t.attrs.halign {
            GrTextHAlign::Left => GrTextHAlign::Right,
            GrTextHAlign::Right => GrTextHAlign::Left,
            other => other,
        };
        t.attrs.valign = match t.attrs.valign {
            GrTextVAlign::Top => GrTextVAlign::Bottom,
            GrTextVAlign::Bottom => GrTextVAlign::Top,
            other => other,
        };
        new_angle = (new_angle + ANGLE_180).normalize();
        t.attrs.angle = new_angle;
    }
}

/// `PCB_TEXT::Rotate` (`pcb_text.cpp:377`, 9.0.2): rotate the text position
/// about `center` and add the angle, normalized to [0, 360). No keep-upright
/// here — only `FOOTPRINT::Rotate` applies that afterwards.
fn rotate_pcb_text(t: &mut kicad_eda::eda_text::EdaText, center: Vector2I, angle: EdaAngle) {
    rotate_point_about(&mut t.pos, center, angle);
    t.attrs.angle = (t.attrs.angle + angle).normalize();
}

/// `EDA_SHAPE::rotate` (`eda_shape.cpp:635`, 9.0.2). A rectangle turned by a
/// non-cardinal angle becomes a 4-point polygon (a "diamond"); polygons only
/// rotate their outline.
pub fn rotate_eda_shape(s: &mut kicad_eda::eda_shape::EdaShape, center: Vector2I, angle: EdaAngle) {
    use kicad_eda::eda_shape::ShapeT;
    let rot = |p: &mut Vector2I| rotate_point_about(p, center, angle);

    match s.shape {
        ShapeT::Segment | ShapeT::Circle => {
            rot(&mut s.start);
            rot(&mut s.end);
        }
        ShapeT::Arc => {
            rot(&mut s.start);
            rot(&mut s.end);
            rot(&mut s.arc_center);
            rot(&mut s.arc_mid_data.start);
            rot(&mut s.arc_mid_data.end);
            rot(&mut s.arc_mid_data.mid);
            rot(&mut s.arc_mid_data.center);
        }
        ShapeT::Rectangle if angle.is_cardinal() => {
            rot(&mut s.start);
            rot(&mut s.end);
        }
        ShapeT::Rectangle => {
            // Convert non-cardinally-rotated rect to a diamond
            s.shape = ShapeT::Poly;
            s.poly.remove_all_contours();
            s.poly.new_outline();
            s.poly.append(s.start);
            s.poly.append(Vector2I::new(s.end.x, s.start.y));
            s.poly.append(s.end);
            s.poly.append(Vector2I::new(s.start.x, s.end.y));
            s.poly.rotate(angle, center);
        }
        ShapeT::Poly => s.poly.rotate(angle, center),
        ShapeT::Bezier => {
            rot(&mut s.start);
            rot(&mut s.end);
            rot(&mut s.bezier_c1);
            rot(&mut s.bezier_c2);
            for p in s.bezier_points.iter_mut() {
                rot(p);
            }
        }
        // UNIMPLEMENTED_FOR( SHAPE_T_asString() ) in the C++.
        _ => {}
    }
}

/// `BOARD_ITEM::Rotate` for a footprint's graphic children.
///
/// NOTE(kicad parity): `PCB_TEXTBOX::Rotate`'s re-conversion of a cardinally
/// rotated polygon back to a rectangle, and table/dimension/barcode/image
/// rotation, are not ported; those children keep their geometry.
fn rotate_footprint_graphic(g: &mut FootprintGraphicItem, center: Vector2I, angle: EdaAngle) {
    match g {
        FootprintGraphicItem::Shape(s) => rotate_eda_shape(&mut s.shape, center, angle),
        FootprintGraphicItem::Text(t) => rotate_pcb_text(&mut t.text, center, angle),
        FootprintGraphicItem::Textbox(tb) => {
            rotate_eda_shape(&mut tb.shape.shape, center, angle);
            tb.text.attrs.angle = (tb.text.attrs.angle + angle).normalize();
        }
        _ => {}
    }
}

/// `FOOTPRINT::SetPosition` (`footprint.cpp:2522`, 9.0.2): translate the
/// anchor and every child by the same integer delta.
pub fn set_footprint_position(fp: &mut Footprint, pos: Vector2I) {
    let delta = pos - fp.pos;
    move_footprint(fp, delta);
}

/// `FOOTPRINT::SetOrientation` (`footprint.cpp:2610`, 9.0.2): store the new
/// angle (normalized to [-180, 180)) and rotate fields, pads, zones and
/// drawings about the anchor by the change in angle.
pub fn set_footprint_orientation(fp: &mut Footprint, new_angle: EdaAngle) {
    let angle_change = new_angle - fp.orientation; // change in rotation

    fp.orientation = new_angle.normalize180();

    let center = fp.pos;

    for field in fp.fields.iter_mut() {
        rotate_pcb_text(&mut field.text.text, center, angle_change);
    }

    // PAD::Rotate: RotatePoint( m_pos ) + PADSTACK::SetOrientation (Normalize).
    for pad in fp.pads.iter_mut() {
        rotate_point_about(&mut pad.pos, center, angle_change);
        pad.padstack.orientation = (pad.padstack.orientation + angle_change).normalize();
    }

    for z in fp.zones.iter_mut() {
        rotate_zone(z, center, angle_change);
    }

    for g in fp.drawings.iter_mut() {
        rotate_footprint_graphic(g, center, angle_change);
    }
}

/// `FOOTPRINT::Rotate( centre, angle )` (`footprint.cpp:2425`, 9.0.2):
/// move the anchor to its rotated position, re-orient by `angle` about the
/// new anchor (`SetOrientation`), then keep field and text children upright.
pub fn rotate_footprint(fp: &mut Footprint, center: Vector2I, angle: EdaAngle) {
    if angle == ANGLE_0 {
        return;
    }

    let new_orientation = fp.orientation + angle;
    let mut newpos = fp.pos;
    rotate_point_about(&mut newpos, center, angle);
    set_footprint_position(fp, newpos);
    set_footprint_orientation(fp, new_orientation);

    for field in fp.fields.iter_mut() {
        keep_upright(&mut field.text.text);
    }

    for g in fp.drawings.iter_mut() {
        if let FootprintGraphicItem::Text(t) = g {
            keep_upright(&mut t.text);
        }
    }
}

/// `PCB_SHAPE::Rotate` → `EDA_SHAPE::rotate`.
pub fn rotate_shape(s: &mut PcbShape, center: Vector2I, angle: EdaAngle) {
    rotate_eda_shape(&mut s.shape, center, angle);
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
