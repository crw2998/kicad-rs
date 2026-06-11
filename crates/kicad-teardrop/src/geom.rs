//! Geometry helpers the teardrop generator needs that aren't yet ported onto
//! the `kicad-pcb` model: pad/via/track polygon transforms, `HitTest`,
//! `IsPointOnEnds`, lengths and the round/width queries
//! (`TEARDROP_MANAGER::GetWidth` / `IsRound`).

use kicad_core::math_util::kiround;
use kicad_math::convex_hull::build_convex_hull;
use kicad_math::trigo::rotate_point;
use kicad_math::{EdaAngle, Seg, ShapePolySet, Vector2I};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::padstack::PadShape;
use kicad_pcb::pad::Pad;
use kicad_pcb::pcb_track::{PcbArc, PcbTrack, PcbVia};
use kicad_plot::convert_shapes::{
    transform_circle_to_polygon, transform_oval_to_polygon,
    transform_round_chamfered_rect_to_polygon, ErrorLoc,
};

/// `STARTPOINT` / `ENDPOINT` `EDA_ITEM_FLAGS` bits (`eda_item.h`).
pub const STARTPOINT: u32 = 0x0010;
pub const ENDPOINT: u32 = 0x0020;

/// minimal segment count for circle approximation in `PAD::TransformShapeToPolygon`
/// and the teardrop helpers (`pad.cpp:2622`, `teardrop_utils.cpp` use of `16`).
const PAD_MIN_SEG_PER_CIRCLE_COUNT: i32 = 16;

/// An item a teardrop can be anchored on (pad, via, or another track).
#[derive(Clone, Copy)]
pub enum AnchorItem<'a> {
    Pad(&'a Pad),
    Via(&'a PcbVia),
    Track(&'a PcbTrack),
    Arc(&'a PcbArc),
}

impl<'a> AnchorItem<'a> {
    pub fn position(&self) -> Vector2I {
        match self {
            AnchorItem::Pad(p) => p.pos,
            // For vias start == center.
            AnchorItem::Via(v) => v.track.start,
            AnchorItem::Track(t) => (t.start + t.end) / 2.0,
            AnchorItem::Arc(a) => (a.track.start + a.track.end) / 2.0,
        }
    }
}

/// `PAD::ShapePos( aLayer )` (`pad.cpp` ShapePos): pad position adjusted by the
/// per-layer shape offset rotated into board coordinates.
pub fn pad_shape_pos(pad: &Pad, layer: PcbLayerId) -> Vector2I {
    let offset = pad.padstack.copper_layer(layer).shape.offset;

    if offset.x == 0 && offset.y == 0 {
        return pad.pos;
    }

    let mut loc_offset = offset;
    rotate_point(&mut loc_offset, pad.padstack.orientation);
    pad.pos + loc_offset
}

/// `GetRoundRectCornerRadius` (`padstack.cpp` RoundRectRadius):
/// `KiROUND( min(size.x, size.y) * round_rect_radius_ratio )`.
pub fn round_rect_corner_radius(pad: &Pad, layer: PcbLayerId) -> i32 {
    let size = pad.padstack.size(layer);
    let ratio = pad.padstack.copper_layer(layer).shape.round_rect_radius_ratio;
    kiround(size.x.min(size.y) as f64 * ratio)
}

/// `TEARDROP_MANAGER::GetWidth` (`teardrop_utils.cpp:66`).
pub fn item_width(item: &AnchorItem, layer: PcbLayerId) -> i32 {
    match item {
        AnchorItem::Via(via) => via.width(layer),
        AnchorItem::Pad(pad) => {
            let s = pad.padstack.size(layer);
            s.x.min(s.y)
        }
        AnchorItem::Track(t) => t.width,
        AnchorItem::Arc(a) => a.track.width,
    }
}

/// `TEARDROP_MANAGER::IsRound` (`teardrop_utils.cpp:88`).
pub fn item_is_round(item: &AnchorItem, layer: PcbLayerId) -> bool {
    match item {
        AnchorItem::Pad(pad) => {
            let shape = pad.padstack.shape(layer);
            let size = pad.padstack.size(layer);
            shape == PadShape::Circle || (shape == PadShape::Oval && size.x == size.y)
        }
        _ => true,
    }
}

/// `PAD::TransformShapeToPolygon( aBuffer, aLayer, 0, maxError, ERROR_INSIDE )`
/// (`pad.cpp:2613`) for the non-custom shapes that the teardrop generator uses.
/// Returns the polygon set (already positioned/rotated in board coordinates).
pub fn pad_transform_shape_to_polygon(pad: &Pad, layer: PcbLayerId, max_error: i32) -> ShapePolySet {
    let mut buffer = ShapePolySet::new();
    let size = pad.padstack.size(layer);
    let dx = size.x / 2;
    let dy = size.y / 2;
    let shape_pos = pad_shape_pos(pad, layer);
    let orientation = pad.padstack.orientation;
    let shape = pad.padstack.shape(layer);

    match shape {
        PadShape::Circle | PadShape::Oval => {
            if dx == dy || shape == PadShape::Circle {
                transform_circle_to_polygon(
                    &mut buffer,
                    shape_pos,
                    dx,
                    max_error,
                    ErrorLoc::Inside,
                    PAD_MIN_SEG_PER_CIRCLE_COUNT,
                );
            } else {
                let half_width = dx.min(dy);
                let mut delta = Vector2I::new(dx - half_width, dy - half_width);
                rotate_point(&mut delta, orientation);
                transform_oval_to_polygon(
                    &mut buffer,
                    shape_pos - delta,
                    shape_pos + delta,
                    half_width * 2,
                    max_error,
                    ErrorLoc::Inside,
                    PAD_MIN_SEG_PER_CIRCLE_COUNT,
                );
            }
        }
        PadShape::Rectangle | PadShape::Trapezoid => {
            let trap_delta = pad.padstack.copper_layer(layer).shape.trapezoid_delta_size;
            let ddx = if shape == PadShape::Trapezoid { trap_delta.x / 2 } else { 0 };
            let ddy = if shape == PadShape::Trapezoid { trap_delta.y / 2 } else { 0 };
            transform_trapezoid_to_polygon(
                &mut buffer, shape_pos, size, orientation, ddx, ddy, 0, max_error,
            );
        }
        PadShape::Roundrect | PadShape::ChamferedRect => {
            let do_chamfer = shape == PadShape::ChamferedRect;
            let corner_radius = round_rect_corner_radius(pad, layer);
            let chamfer_ratio = if do_chamfer {
                pad.padstack.copper_layer(layer).shape.chamfered_rect_ratio
            } else {
                0.0
            };
            let chamfer_positions = if do_chamfer {
                pad.padstack.copper_layer(layer).shape.chamfered_rect_positions
            } else {
                0
            };
            transform_round_chamfered_rect_to_polygon(
                &mut buffer,
                shape_pos,
                size,
                orientation,
                corner_radius,
                chamfer_ratio,
                chamfer_positions,
                0,
                max_error,
                ErrorLoc::Inside,
            );
        }
        // Custom pads are ignored by teardrops (see TEARDROP_MANAGER class doc); a
        // bare bounding rectangle keeps callers safe if one slips through.
        PadShape::Custom => {
            transform_trapezoid_to_polygon(
                &mut buffer, shape_pos, size, orientation, 0, 0, 0, max_error,
            );
        }
    }

    buffer
}

/// `TransformTrapezoidToPolygon` (`convert_basic_shapes_to_polygon.cpp`):
/// a rectangle (or trapezoid) with `ddx`/`ddy` corner deltas, rotated about
/// `pos`. `aClearance` is the inflate amount (always 0 here).
#[allow(clippy::too_many_arguments)]
fn transform_trapezoid_to_polygon(
    buffer: &mut ShapePolySet,
    pos: Vector2I,
    size: Vector2I,
    orientation: EdaAngle,
    ddx: i32,
    ddy: i32,
    clearance: i32,
    max_error: i32,
) {
    let dx = size.x / 2;
    let dy = size.y / 2;

    let mut corners = [
        Vector2I::new(-dx - ddy, dy + ddx),
        Vector2I::new(-dx + ddy, -dy - ddx),
        Vector2I::new(dx - ddy, -dy + ddx),
        Vector2I::new(dx + ddy, dy - ddx),
    ];

    for c in corners.iter_mut() {
        rotate_point(c, orientation);
        *c += pos;
    }

    buffer.new_outline();
    for c in corners.iter() {
        buffer.append(*c);
    }

    if clearance > 0 {
        buffer.inflate(
            clearance,
            kicad_math::CornerStrategy::RoundAllCorners,
            max_error,
            false,
        );
    }
}

/// Build the round-shape polygon (`TransformCircleToPolygon(..., ERROR_INSIDE, 16)`)
/// used everywhere the teardrop code treats an item as round.
pub fn round_item_polygon(center: Vector2I, radius: i32, max_error: i32) -> ShapePolySet {
    let mut buffer = ShapePolySet::new();
    transform_circle_to_polygon(
        &mut buffer,
        center,
        radius,
        max_error,
        ErrorLoc::Inside,
        PAD_MIN_SEG_PER_CIRCLE_COUNT,
    );
    buffer
}

/// The effective copper polygon of an anchor item on `aLayer`
/// (round → circle, otherwise the pad shape).
pub fn item_outline_polygon(item: &AnchorItem, layer: PcbLayerId, max_error: i32) -> ShapePolySet {
    if item_is_round(item, layer) {
        let radius = item_width(item, layer) / 2;
        round_item_polygon(item.position(), radius, max_error)
    } else if let AnchorItem::Pad(pad) = item {
        pad_transform_shape_to_polygon(pad, layer, max_error)
    } else {
        // Non-round non-pad shouldn't happen; fall back to a circle.
        let radius = item_width(item, layer) / 2;
        round_item_polygon(item.position(), radius, max_error)
    }
}

/// `PAD::HitTest( aPos, aAccuracy, aLayer )` (`pad.cpp:2032`): bounding-radius
/// reject then containment of the effective polygon. We approximate the
/// effective polygon with `pad_transform_shape_to_polygon` (ERROR_INSIDE),
/// which matches what the teardrop generator itself uses for the pad outline.
pub fn pad_hit_test(pad: &Pad, pos: Vector2I, accuracy: i32, layer: PcbLayerId, max_error: i32) -> bool {
    let poly = pad_transform_shape_to_polygon(pad, layer, max_error);
    poly.contains(pos, -1, accuracy, false)
}

/// `PCB_VIA::HitTest( aPosition, aAccuracy )` (`pcb_track.cpp:2545`).
pub fn via_hit_test(via: &PcbVia, pos: Vector2I, accuracy: i32, layer: PcbLayerId) -> bool {
    let max_dist = accuracy + via.width(layer) / 2;
    let dx = (pos.x - via.track.start.x) as i64;
    let dy = (pos.y - via.track.start.y) as i64;
    let dist = dx * dx + dy * dy;
    dist <= (max_dist as i64) * (max_dist as i64)
}

/// `TestSegmentHit` (`trigo.cpp:175`): point within `dist` of the segment.
pub fn test_segment_hit(ref_point: Vector2I, start: Vector2I, end: Vector2I, dist: i32) -> bool {
    let mut xmin = start.x;
    let mut xmax = end.x;
    let mut ymin = start.y;
    let mut ymax = end.y;

    if xmax < xmin {
        std::mem::swap(&mut xmax, &mut xmin);
    }
    if ymax < ymin {
        std::mem::swap(&mut ymax, &mut ymin);
    }

    if (ymin - ref_point.y > dist) || (ref_point.y - ymax > dist) {
        return false;
    }
    if (xmin - ref_point.x > dist) || (ref_point.x - xmax > dist) {
        return false;
    }

    let delta = start - ref_point;

    if start.x == end.x && ref_point.y > ymin && ref_point.y < ymax {
        return delta.x.abs() <= dist;
    }
    if start.y == end.y && ref_point.x > xmin && ref_point.x < xmax {
        return delta.y.abs() <= dist;
    }

    let segment = Seg::new(start, end);
    let d1 = (dist as i64) + 1;
    segment.squared_distance(ref_point) < d1 * d1
}

/// `PCB_TRACK::HitTest( aPosition, aAccuracy )` (`pcb_track.cpp:2504`).
pub fn track_hit_test(track: &PcbTrack, pos: Vector2I, accuracy: i32) -> bool {
    test_segment_hit(pos, track.start, track.end, accuracy + track.width / 2)
}

/// `PCB_TRACK::IsPointOnEnds( point, min_dist )` (`pcb_track.cpp`).
/// Returns the OR of STARTPOINT/ENDPOINT bits.
pub fn is_point_on_ends(track: &PcbTrack, point: Vector2I, mut min_dist: i32) -> u32 {
    let mut result = 0u32;

    if min_dist < 0 {
        min_dist = track.width / 2;
    }

    if min_dist == 0 {
        if track.start == point {
            result |= STARTPOINT;
        }
        if track.end == point {
            result |= ENDPOINT;
        }
    } else {
        let dist = point_distance(track.start, point);
        if min_dist as f64 >= dist {
            result |= STARTPOINT;
        }
        let dist = point_distance(track.end, point);
        if min_dist as f64 >= dist {
            result |= ENDPOINT;
        }
    }

    result
}

/// `VECTOR2I::Distance` — Euclidean distance as f64.
pub fn point_distance(a: Vector2I, b: Vector2I) -> f64 {
    let dx = (a.x - b.x) as f64;
    let dy = (a.y - b.y) as f64;
    dx.hypot(dy)
}

/// `PCB_TRACK::GetLength()` (`pcb_track.cpp:1068`): chord length (also used for
/// arcs, which inherit this).
pub fn track_length(track: &PcbTrack) -> f64 {
    point_distance(track.start, track.end)
}

/// Build a convex hull (thin wrapper to keep call sites tidy).
pub fn convex_hull(points: &[Vector2I]) -> Vec<Vector2I> {
    let mut out = Vec::new();
    build_convex_hull(&mut out, points);
    out
}
