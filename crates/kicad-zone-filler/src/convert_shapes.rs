//! Full port of `libs/kimath/src/convert_basic_shapes_to_polygon.cpp`.
//!
//! The circle / oval / round-chamfered-rect transforms were first ported (and
//! verified against the C++) in `crates/kicad-plot/src/convert_shapes.rs`;
//! those function bodies are copied here (crates must not depend on
//! `kicad-plot`) and re-verified against current master, then the missing
//! functions (trapezoid, ring, arc + the `ConvertArcToPolyline` helpers and
//! `ARC_CHORD_PARAMS`) are added.
//!
//! NOTE(kicad parity): master's `TransformArcToPolygon` is the
//! `ARC_CHORD_PARAMS`-based implementation (the issue-22475 shallow-arc fix):
//! a mid-point within 1 IU of the chord is treated as a straight segment, and
//! any arc whose chord parameters cannot be computed (collinear points) or
//! whose polyline points overflow the i32 coordinate space falls back to a
//! straight-segment (oval) outline. Ported bug-for-bug.

use kicad_core::math_util::kiround;
use kicad_math::geometry_utils::{
    circle_to_end_segment_delta_radius, get_arc_to_segment_count, get_circle_to_poly_correction,
};
use kicad_math::trigo::rotate_point;
use kicad_math::{
    EdaAngle, Seg, ShapeLineChain, ShapePolySet, Vector2D, Vector2I, ANGLE_0, ANGLE_180, ANGLE_360,
    ANGLE_90, FULL_CIRCLE,
};

/// `ERROR_LOC` (`include/geometry/approximation.h`): where the approximation
/// error of a polygonized circle/arc is placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorLoc {
    /// `ERROR_OUTSIDE`
    Outside,
    /// `ERROR_INSIDE`
    Inside,
}

/// `RECT_CHAMFER_POSITIONS` (`convert_basic_shapes_to_polygon.h:36`).
pub const RECT_NO_CHAMFER: i32 = 0;
pub const RECT_CHAMFER_TOP_LEFT: i32 = 1;
pub const RECT_CHAMFER_TOP_RIGHT: i32 = 2;
pub const RECT_CHAMFER_BOTTOM_LEFT: i32 = 4;
pub const RECT_CHAMFER_BOTTOM_RIGHT: i32 = 8;
pub const RECT_CHAMFER_ALL: i32 = 15;

/// `TransformCircleToPolygon( SHAPE_LINE_CHAIN&, ... )`
/// (`convert_basic_shapes_to_polygon.cpp:45`).
pub fn transform_circle_to_polygon_chain(
    buffer: &mut ShapeLineChain,
    center: Vector2I,
    a_radius: i32,
    error: i32,
    error_loc: ErrorLoc,
    min_seg_count: i32,
) {
    let mut num_segs = get_arc_to_segment_count(a_radius, error, FULL_CIRCLE);
    num_segs = num_segs.max(min_seg_count);

    // Round up to 8 to make segment approximations align properly at 45-degrees
    num_segs = (num_segs + 7) / 8 * 8;

    let delta = EdaAngle::from_degrees(360.0 / num_segs as f64);
    let mut radius = a_radius;

    if error_loc == ErrorLoc::Outside {
        // The outer radius should be radius+aError
        // Recalculate the actual approx error, as it can be smaller than aError
        // because numSegs is clamped to a minimal value
        let actual_delta_radius = circle_to_end_segment_delta_radius(radius, num_segs);
        radius += get_circle_to_poly_correction(actual_delta_radius);
    }

    let mut angle = EdaAngle::from_degrees(delta.as_degrees() / 2.0);

    while angle < ANGLE_360 {
        let mut corner = Vector2I::new(radius, 0);
        rotate_point(&mut corner, angle);
        corner += center;
        buffer.append(corner);
        angle += delta;
    }

    buffer.set_closed(true);
}

/// `TransformCircleToPolygon( SHAPE_POLY_SET&, ... )`
/// (`convert_basic_shapes_to_polygon.cpp:80`).
pub fn transform_circle_to_polygon(
    buffer: &mut ShapePolySet,
    center: Vector2I,
    a_radius: i32,
    error: i32,
    error_loc: ErrorLoc,
    min_seg_count: i32,
) {
    let mut num_segs = get_arc_to_segment_count(a_radius, error, FULL_CIRCLE);
    num_segs = num_segs.max(min_seg_count);

    // Round up to 8 to make segment approximations align properly at 45-degrees
    num_segs = (num_segs + 7) / 8 * 8;

    let delta = EdaAngle::from_degrees(360.0 / num_segs as f64);
    let mut radius = a_radius;

    if error_loc == ErrorLoc::Outside {
        let actual_delta_radius = circle_to_end_segment_delta_radius(radius, num_segs);
        radius += get_circle_to_poly_correction(actual_delta_radius);
    }

    buffer.new_outline();

    let mut angle = EdaAngle::from_degrees(delta.as_degrees() / 2.0);

    while angle < ANGLE_360 {
        let mut corner = Vector2I::new(radius, 0);
        rotate_point(&mut corner, angle);
        corner += center;
        buffer.append(corner);
        angle += delta;
    }

    // Finish circle
    let mut corner = Vector2I::new(radius, 0);
    rotate_point(&mut corner, EdaAngle::from_degrees(delta.as_degrees() / 2.0));
    corner += center;
    buffer.append(corner);
}

/// `TransformOvalToPolygon` (`convert_basic_shapes_to_polygon.cpp:122`).
pub fn transform_oval_to_polygon(
    buffer: &mut ShapePolySet,
    a_start: Vector2I,
    a_end: Vector2I,
    width: i32,
    error: i32,
    error_loc: ErrorLoc,
    min_seg_count: i32,
) {
    // To build the polygonal shape outside the actual shape, we use a bigger
    // radius to build rounded ends. However, the width of the segment is too
    // big; so, later, we clamp the polygonal shape with the bounding box of
    // the segment.
    let mut radius = width / 2;
    let mut num_segs = get_arc_to_segment_count(radius, error, FULL_CIRCLE);
    num_segs = num_segs.max(min_seg_count);
    num_segs = (num_segs + 7) / 8 * 8;

    let delta = EdaAngle::from_degrees(360.0 / num_segs as f64);

    if error_loc == ErrorLoc::Outside {
        let actual_delta_radius = circle_to_end_segment_delta_radius(radius, num_segs);
        let correction = get_circle_to_poly_correction(actual_delta_radius);
        radius += correction;
    }

    // end point is the coordinate relative to aStart
    let mut endp = a_end - a_start;
    let mut startp = a_start;
    let mut polyshape = ShapePolySet::new();

    polyshape.new_outline();

    // normalize the position in order to have endp.x >= 0
    if endp.x < 0 {
        endp = a_start - a_end;
        startp = a_end;
    }

    let delta_angle = EdaAngle::from_vector(endp);
    let seg_len = endp.euclidean_norm();

    // Compute the outlines of the segment, and creates a polygon
    // add right rounded end:
    polyshape.append(Vector2I::new(seg_len, radius));

    let half_delta = EdaAngle::from_degrees(delta.as_degrees() / 2.0);
    let mut angle = half_delta;

    while angle < ANGLE_180 {
        let mut corner = Vector2I::new(0, radius);
        rotate_point(&mut corner, angle);
        corner.x += seg_len;
        polyshape.append(corner);
        angle += delta;
    }

    // Finish right arc:
    polyshape.append(Vector2I::new(seg_len, -radius));

    // Left arc start:
    polyshape.append(Vector2I::new(0, -radius));

    // add left rounded end:
    let mut angle = half_delta;

    while angle < ANGLE_180 {
        let mut corner = Vector2I::new(0, -radius);
        rotate_point(&mut corner, angle);
        polyshape.append(corner);
        angle += delta;
    }

    // Finish left arc:
    polyshape.append(Vector2I::new(0, radius));

    // Now trim the edges of the polygonal shape which will be slightly
    // outside the track width.
    let mut bbox = ShapePolySet::new();
    bbox.new_outline();
    let halfwidth = width / 2;
    bbox.append(Vector2I::new(-radius - 2, halfwidth));
    bbox.append(Vector2I::new(-radius - 2, -halfwidth));
    bbox.append(Vector2I::new(radius + seg_len + 2, -halfwidth));
    bbox.append(Vector2I::new(radius + seg_len + 2, halfwidth));

    // Now, clamp the shape
    polyshape.boolean_intersection(&bbox);
    // Note the final polygon is a simple, convex polygon with no hole
    // due to the shape of initial polygons

    // Rotate and move the polygon to its right location
    polyshape.rotate(-delta_angle, Vector2I::new(0, 0));
    polyshape.move_by(startp);

    buffer.append_set(&polyshape);
}

/// `ROUNDED_CORNER` (`convert_basic_shapes_to_polygon.cpp:236`).
#[derive(Debug, Clone, Copy)]
struct RoundedCorner {
    position: Vector2I,
    radius: i32,
}

impl RoundedCorner {
    fn new(x: i32, y: i32) -> Self {
        RoundedCorner { position: Vector2I::new(x, y), radius: 0 }
    }
}

/// `CornerListToPolygon` (`convert_basic_shapes_to_polygon.cpp:246`).
/// Corner list requirements: no concave shape, corners in clockwise order,
/// no duplicate corners.
fn corner_list_to_polygon(
    outline: &mut ShapePolySet,
    corners: &mut [RoundedCorner],
    inflate: i32,
    error: i32,
    error_loc: ErrorLoc,
) {
    outline.new_outline();

    let count = corners.len();
    let mut incoming = corners[0].position - corners[count - 1].position;

    for n in 0..count {
        let cur = corners[n];
        let next = corners[(n + 1) % count];
        let outgoing = next.position - cur.position;

        if inflate == 0 && cur.radius == 0 {
            outline.append(cur.position);
        } else {
            let mut corner_position = cur.position;
            let mut radius = cur.radius;
            let mut end_angle;
            let tan_angle2: f64;

            if (incoming.x == 0 && outgoing.y == 0) || (incoming.y == 0 && outgoing.x == 0) {
                end_angle = ANGLE_90;
                tan_angle2 = 1.0;
            } else {
                let cos_num =
                    incoming.x as f64 * outgoing.x as f64 + incoming.y as f64 * outgoing.y as f64;
                let cos_den = incoming.euclidean_norm() as f64 * outgoing.euclidean_norm() as f64;
                let angle = (cos_num / cos_den).acos();
                tan_angle2 = ((std::f64::consts::PI - angle) / 2.0).tan();
                end_angle = EdaAngle::from_radians(angle);
            }

            if inflate != 0 && tan_angle2 != 0.0 {
                radius += inflate;
                corner_position += incoming.resize((inflate as f64 / tan_angle2) as i32)
                    + incoming.perpendicular().resize(-inflate);
            }

            // Ensure 16+ segments per 360deg and ensure first & last segment
            // are the same size
            let num_segs = 16.max(get_arc_to_segment_count(radius, error, FULL_CIRCLE));
            let ang_delta = EdaAngle::from_degrees(360.0 / num_segs as f64);
            let mut last_seg = end_angle;

            if last_seg > ANGLE_0 {
                while last_seg > ang_delta {
                    last_seg -= ang_delta;
                }
            } else {
                while last_seg < -ang_delta {
                    last_seg += ang_delta;
                }
            }

            let mut ang_pos = if last_seg.is_zero() {
                ang_delta
            } else {
                EdaAngle::from_degrees((ang_delta + last_seg).as_degrees() / 2.0)
            };

            let arc_transition_distance =
                if tan_angle2 > 0.0 { radius as f64 / tan_angle2 } else { 0.0 };
            let mut arc_start = corner_position - incoming.resize(arc_transition_distance as i32);
            let arc_center = arc_start + incoming.perpendicular().resize(radius);
            let arc_end;
            let arc_start_origin;

            if error_loc == ErrorLoc::Inside {
                arc_end = Seg::new(corner_position, arc_center).reflect_point(arc_start);
                arc_start_origin = arc_start - arc_center;
                outline.append(arc_start);
            } else {
                // The outer radius should be radius+aError, recalculate
                // because numSegs is clamped
                let actual_delta_radius = circle_to_end_segment_delta_radius(radius, num_segs);
                let radius_extend = get_circle_to_poly_correction(actual_delta_radius);
                arc_start += incoming.perpendicular().resize(-radius_extend);
                arc_start_origin = arc_start - arc_center;

                // To avoid "ears", we only add segments crossing/within the
                // non-rounded outline.
                // Note: outlineIn is short and must be treated as defining an
                // infinite line
                let outline_in = Seg::new(corner_position - incoming, corner_position);
                let mut prev_pt = arc_start;
                let mut found_end = corner_position; // default

                while ang_pos < end_angle {
                    let mut pt = arc_start_origin;
                    rotate_point(&mut pt, -ang_pos);
                    pt += arc_center;
                    ang_pos += ang_delta;

                    if outline_in.side(pt) > 0 {
                        // NOTE(kicad parity): C++ `wxCHECK_RET` returns from
                        // the whole function when no intersection exists.
                        let Some(intersect) = outline_in.intersect_lines(&Seg::new(prev_pt, pt))
                        else {
                            return;
                        };
                        outline.append(intersect);
                        outline.append(pt);
                        found_end = Seg::new(corner_position, arc_center).reflect_point(intersect);
                        break;
                    }

                    end_angle -= ang_delta; // if skipping first, also skip last
                    prev_pt = pt;
                }

                arc_end = found_end;
            }

            while ang_pos < end_angle {
                let mut pt = arc_start_origin;
                rotate_point(&mut pt, -ang_pos);
                outline.append(pt + arc_center);
                ang_pos += ang_delta;
            }

            outline.append(arc_end);
        }

        incoming = outgoing;
    }
}

/// `CornerListRemoveDuplicates` (`convert_basic_shapes_to_polygon.cpp:372`).
fn corner_list_remove_duplicates(corners: &mut Vec<RoundedCorner>) {
    let mut prev = corners[0].position;

    for pos in (0..corners.len()).rev() {
        if corners[pos].position == prev {
            corners.remove(pos);
        } else {
            prev = corners[pos].position;
        }
    }
}

/// `TransformTrapezoidToPolygon` (`convert_basic_shapes_to_polygon.cpp:386`).
#[allow(clippy::too_many_arguments)]
pub fn transform_trapezoid_to_polygon(
    buffer: &mut ShapePolySet,
    position: Vector2I,
    a_size: Vector2I,
    rotation: EdaAngle,
    a_delta_x: i32,
    a_delta_y: i32,
    a_inflate: i32,
    error: i32,
    error_loc: ErrorLoc,
) {
    let mut outline = ShapePolySet::new();
    let mut size = Vector2I::new(a_size.x / 2, a_size.y / 2);
    let mut delta_x = a_delta_x;
    let mut delta_y = a_delta_y;
    let mut inflate = a_inflate;
    let mut corners: Vec<RoundedCorner> = Vec::new();

    if inflate < 0 {
        if delta_x == 0 && delta_y == 0 {
            // rectangle
            size.x = 1.max(size.x + inflate);
            size.y = 1.max(size.y + inflate);
        } else if delta_x != 0 {
            // horizontal trapezoid
            let slope = delta_x as f64 / size.x as f64;
            let y_shrink =
                kiround((size.x as f64).hypot(delta_x as f64) * inflate as f64 / size.x as f64);
            size.y = 1.max(size.y + y_shrink);
            size.x = 1.max(size.x + inflate);
            delta_x = kiround(size.x as f64 * slope);

            if delta_x > size.y {
                // shrinking turned the trapezoid into a triangle
                corners.reserve(3);
                corners.push(RoundedCorner::new(-size.x, -size.y - delta_x));
                corners.push(RoundedCorner::new(kiround(size.y as f64 / slope), 0));
                corners.push(RoundedCorner::new(-size.x, size.y + delta_x));
            }
        } else {
            // vertical trapezoid
            let slope = delta_y as f64 / size.y as f64;
            let x_shrink =
                kiround((size.y as f64).hypot(delta_y as f64) * inflate as f64 / size.y as f64);
            size.x = 1.max(size.x + x_shrink);
            size.y = 1.max(size.y + inflate);
            delta_y = kiround(size.y as f64 * slope);

            if delta_y > size.x {
                corners.reserve(3);
                corners.push(RoundedCorner::new(0, -kiround(size.x as f64 / slope)));
                corners.push(RoundedCorner::new(size.x + delta_y, size.y));
                corners.push(RoundedCorner::new(-size.x - delta_y, size.y));
            }
        }

        inflate = 0;
    }

    if corners.is_empty() {
        corners.reserve(4);
        corners.push(RoundedCorner::new(-size.x + delta_y, -size.y - delta_x));
        corners.push(RoundedCorner::new(size.x - delta_y, -size.y + delta_x));
        corners.push(RoundedCorner::new(size.x + delta_y, size.y - delta_x));
        corners.push(RoundedCorner::new(-size.x - delta_y, size.y + delta_x));

        if delta_y.abs() == size.x.abs() || delta_x.abs() == size.y.abs() {
            corner_list_remove_duplicates(&mut corners);
        }
    }

    corner_list_to_polygon(&mut outline, &mut corners, inflate, error, error_loc);

    if !rotation.is_zero() {
        outline.rotate(rotation, Vector2I::new(0, 0));
    }

    outline.move_by(position);
    buffer.append_set(&outline);
}

/// `TransformRoundChamferedRectToPolygon`
/// (`convert_basic_shapes_to_polygon.cpp:459`).
#[allow(clippy::too_many_arguments)]
pub fn transform_round_chamfered_rect_to_polygon(
    buffer: &mut ShapePolySet,
    position: Vector2I,
    a_size: Vector2I,
    rotation: EdaAngle,
    a_corner_radius: i32,
    chamfer_ratio: f64,
    chamfer_corners: i32,
    a_inflate: i32,
    error: i32,
    error_loc: ErrorLoc,
) {
    let mut outline = ShapePolySet::new();
    let mut size = Vector2I::new(a_size.x / 2, a_size.y / 2);
    // NOTE(kicad parity): the C++ counts the bits of the full 8-bit chamfer
    // bitfield (`std::bitset<8>( aChamferCorners ).count()`).
    let chamfer_cnt = (chamfer_corners as u32 & 0xff).count_ones() as usize;
    let mut chamfer_deduct = 0.0;
    let mut corner_radius = a_corner_radius;
    let mut inflate = a_inflate;

    if inflate < 0 {
        size.x = 1.max(size.x + inflate);
        size.y = 1.max(size.y + inflate);
        chamfer_deduct = inflate as f64 * (2.0 - std::f64::consts::SQRT_2);
        corner_radius = 0.max(corner_radius + inflate);
        inflate = 0;
    }

    let mut corners: Vec<RoundedCorner> = Vec::with_capacity(4 + chamfer_cnt);
    corners.push(RoundedCorner { position: Vector2I::new(-size.x, -size.y), radius: corner_radius });
    corners.push(RoundedCorner { position: Vector2I::new(size.x, -size.y), radius: corner_radius });
    corners.push(RoundedCorner { position: Vector2I::new(size.x, size.y), radius: corner_radius });
    corners.push(RoundedCorner { position: Vector2I::new(-size.x, size.y), radius: corner_radius });

    if chamfer_corners != 0 {
        let shorter_side = a_size.x.min(a_size.y);
        let chamfer = 0.max(kiround(chamfer_ratio * shorter_side as f64 + chamfer_deduct));
        let cham_id = [
            RECT_CHAMFER_TOP_LEFT,
            RECT_CHAMFER_TOP_RIGHT,
            RECT_CHAMFER_BOTTOM_RIGHT,
            RECT_CHAMFER_BOTTOM_LEFT,
        ];
        let sign = [0, 1, -1, 0, 0, -1, 1, 0];

        let mut pos = 0usize;

        for cc in 0..4usize {
            if chamfer_corners & cham_id[cc] == 0 {
                pos += 1;
                continue;
            }

            corners[pos].radius = 0;

            if chamfer == 0 {
                pos += 1;
                continue;
            }

            let dup = corners[pos];
            corners.insert(pos + 1, dup);
            // C++ indexes `sign[( 2 * cc - 2 ) & 7]` with int wrap-around.
            corners[pos].position.x += sign[(2 * cc) & 7] * chamfer;
            corners[pos].position.y += sign[(2 * cc).wrapping_sub(2) & 7] * chamfer;
            corners[pos + 1].position.x += sign[(2 * cc + 1) & 7] * chamfer;
            corners[pos + 1].position.y += sign[(2 * cc).wrapping_sub(1) & 7] * chamfer;
            pos += 2;
        }

        if chamfer_cnt > 1 && 2 * chamfer >= shorter_side {
            corner_list_remove_duplicates(&mut corners);
        }
    }

    corner_list_to_polygon(&mut outline, &mut corners, inflate, error, error_loc);

    if !rotation.is_zero() {
        outline.rotate(rotation, Vector2I::new(0, 0));
    }

    outline.move_by(position);
    buffer.append_set(&outline);
}

/// `ARC_CHORD_PARAMS` (`libs/kimath/src/geometry/arc_chord_params.cpp:30`):
/// arc geometry computed in a chord-based coordinate system, numerically
/// stable for shallow arcs.
#[derive(Debug, Clone, Copy)]
struct ArcChordParams {
    half_chord: f64,
    ux: f64,
    uy: f64,
    nx: f64,
    ny: f64,
    sagitta: f64,
    radius: f64,
    center_offset: f64,
    midx: f64,
    midy: f64,
}

impl ArcChordParams {
    /// `ARC_CHORD_PARAMS::Compute` — `None` on degenerate (collinear) input.
    fn compute(start: Vector2I, mid: Vector2I, end: Vector2I) -> Option<ArcChordParams> {
        let dx = end.x as f64 - start.x as f64;
        let dy = end.y as f64 - start.y as f64;
        let chord_len = (dx * dx + dy * dy).sqrt();

        if chord_len <= 0.0 {
            return None;
        }

        let mx = mid.x as f64 - start.x as f64;
        let my = mid.y as f64 - start.y as f64;
        let cross = mx * dy - my * dx;

        if cross == 0.0 {
            return None;
        }

        let sagitta = cross.abs() / chord_len;

        if sagitta <= 0.0 {
            return None;
        }

        let half_chord = chord_len / 2.0;
        let radius = (half_chord * half_chord + sagitta * sagitta) / (2.0 * sagitta);

        if radius <= 0.0 {
            return None;
        }

        let ux = dx / chord_len;
        let uy = dy / chord_len;
        let mut nx = -uy;
        let mut ny = ux;

        if cross < 0.0 {
            nx = -nx;
            ny = -ny;
        }

        let center_offset = radius - sagitta;
        let midx = (start.x as f64 + end.x as f64) * 0.5;
        let midy = (start.y as f64 + end.y as f64) * 0.5;

        Some(ArcChordParams {
            half_chord,
            ux,
            uy,
            nx,
            ny,
            sagitta,
            radius,
            center_offset,
            midx,
            midy,
        })
    }

    /// `ARC_CHORD_PARAMS::GetStartAngle`.
    fn get_start_angle(&self) -> EdaAngle {
        let sin_half = self.half_chord / self.radius;
        let cos_half = self.center_offset / self.radius;

        // Direction from center to start: -sin(half) * u - cos(half) * n
        EdaAngle::from_vector2d(Vector2D::new(
            -sin_half * self.ux - cos_half * self.nx,
            -sin_half * self.uy - cos_half * self.ny,
        ))
    }

    /// `ARC_CHORD_PARAMS::GetEndAngle`.
    fn get_end_angle(&self) -> EdaAngle {
        let sin_half = self.half_chord / self.radius;
        let cos_half = self.center_offset / self.radius;

        // Direction from center to end: sin(half) * u - cos(half) * n
        EdaAngle::from_vector2d(Vector2D::new(
            sin_half * self.ux - cos_half * self.nx,
            sin_half * self.uy - cos_half * self.ny,
        ))
    }

    /// `ARC_CHORD_PARAMS::GetArcAngle` — total swept angle, radians.
    fn get_arc_angle(&self) -> f64 {
        let ratio = (self.half_chord / self.radius).clamp(0.0, 1.0);
        let base_angle = 2.0 * ratio.asin();

        if self.sagitta > self.radius {
            return 2.0 * std::f64::consts::PI - base_angle;
        }

        base_angle
    }
}

/// `ConvertArcToPolyline( SHAPE_LINE_CHAIN&, aStart, aMid, aEnd, ... )`
/// (`convert_basic_shapes_to_polygon.cpp:526`) — chord-parameter based.
fn convert_arc_to_polyline_3pt(
    polyline: &mut ShapeLineChain,
    start: Vector2I,
    mid: Vector2I,
    end: Vector2I,
    accuracy: f64,
    error_loc: ErrorLoc,
    radial_offset: f64,
) -> i32 {
    let Some(params) = ArcChordParams::compute(start, mid, end) else {
        polyline.append(start);

        if end != start {
            polyline.append(end);
        }

        return 0;
    };

    let arc_angle = params.get_arc_angle();

    if arc_angle <= 0.0 {
        polyline.append(start);
        polyline.append(end);
        return 0;
    }

    let max_coord = i32::MAX as f64;

    // `append_point` lambda: false on overflow / non-finite coordinates, in
    // which case the polyline is replaced by the straight chord.
    let append_point = |polyline: &mut ShapeLineChain, alpha: f64, effective_radius: f64| -> bool {
        let u_offset = effective_radius * alpha.sin();
        let n_offset = params.center_offset - effective_radius * alpha.cos();

        let x = params.midx + params.ux * u_offset + params.nx * n_offset;
        let y = params.midy + params.uy * u_offset + params.ny * n_offset;

        if !x.is_finite() || !y.is_finite() || x.abs() > max_coord || y.abs() > max_coord {
            // "Arc approximation overflow: falling back to straight segment."
            // NOTE(kicad parity): the C++ clears the *whole* polyline built so
            // far (including any previously appended end caps).
            polyline.clear();
            polyline.append(start);
            polyline.append(end);
            return false;
        }

        polyline.append(Vector2I::new(kiround(x), kiround(y)));
        true
    };

    let effective_radius = params.radius + radial_offset;

    let arc_angle_eda = EdaAngle::from_radians(arc_angle);
    let mut n = 2;
    let radius_for_seg = kiround(effective_radius.abs().min(max_coord));

    if radius_for_seg as f64 >= accuracy {
        n = get_arc_to_segment_count(radius_for_seg, accuracy as i32, arc_angle_eda) + 1;
    }

    let half_angle = arc_angle / 2.0;
    let delta = arc_angle / n as f64;

    if error_loc == ErrorLoc::Inside {
        for i in 0..=n {
            if !append_point(polyline, -half_angle + delta * i as f64, effective_radius) {
                return 0;
            }
        }
    } else {
        let seg360 = kiround(n as f64 * 360.0 / arc_angle_eda.as_degrees()).abs();

        if seg360 <= 0 {
            for i in 0..=n {
                if !append_point(polyline, -half_angle + delta * i as f64, effective_radius) {
                    return 0;
                }
            }

            return n;
        }

        let delta_radius = circle_to_end_segment_delta_radius(radius_for_seg, seg360);
        let error_radius = effective_radius + delta_radius as f64;

        if !append_point(polyline, -half_angle, effective_radius) {
            return 0;
        }

        for i in 0..n {
            if !append_point(polyline, -half_angle + delta * (i as f64 + 0.5), error_radius) {
                return 0;
            }
        }

        if !append_point(polyline, half_angle, effective_radius) {
            return 0;
        }
    }

    n
}

/// `ConvertArcToPolyline( SHAPE_LINE_CHAIN&, aCenter, aRadius, aStartAngle,
/// aArcAngle, ... )` (`convert_basic_shapes_to_polygon.cpp:630`).
fn convert_arc_to_polyline_center(
    polyline: &mut ShapeLineChain,
    center: Vector2I,
    radius: i32,
    start_angle: EdaAngle,
    arc_angle: EdaAngle,
    accuracy: f64,
    error_loc: ErrorLoc,
) -> i32 {
    let mut n = 2;

    if radius as f64 >= accuracy {
        n = get_arc_to_segment_count(radius, accuracy as i32, arc_angle) + 1;
    }

    let delta = arc_angle / n as f64;

    if error_loc == ErrorLoc::Inside {
        // This is the easy case: with the error on the inside the endpoints of
        // each segment are error-free.
        let mut rot = start_angle;

        for _ in 0..=n {
            let x = center.x as f64 + radius as f64 * rot.cos();
            let y = center.y as f64 + radius as f64 * rot.sin();

            polyline.append(Vector2I::new(kiround(x), kiround(y)));
            rot += delta;
        }
    } else {
        // This is the hard case: with the error on the outside it's the
        // segment midpoints that are error-free.  So we need to add a
        // half-segment at each end of the arc to get them correct.
        let seg360 = kiround(n as f64 * 360.0 / arc_angle.as_degrees()).abs();
        let actual_delta_radius = circle_to_end_segment_delta_radius(radius, seg360);
        let error_radius = radius + actual_delta_radius;

        let mut x = center.x as f64 + radius as f64 * start_angle.cos();
        let mut y = center.y as f64 + radius as f64 * start_angle.sin();

        polyline.append(Vector2I::new(kiround(x), kiround(y)));

        let mut rot = start_angle + EdaAngle::from_degrees(delta.as_degrees() / 2.0);

        for _ in 0..n {
            x = center.x as f64 + error_radius as f64 * rot.cos();
            y = center.y as f64 + error_radius as f64 * rot.sin();

            polyline.append(Vector2I::new(kiround(x), kiround(y)));
            rot += delta;
        }

        x = center.x as f64 + radius as f64 * (start_angle + arc_angle).cos();
        y = center.y as f64 + radius as f64 * (start_angle + arc_angle).sin();

        polyline.append(Vector2I::new(kiround(x), kiround(y)));
    }

    n
}

/// `TransformArcToPolygon` (`convert_basic_shapes_to_polygon.cpp:691`).
///
/// Includes master's shallow-arc handling (issue #22475): a mid-point within
/// 1 IU of the chord is converted as a straight segment, and degenerate chord
/// parameters fall back to an oval.
pub fn transform_arc_to_polygon(
    buffer: &mut ShapePolySet,
    a_start: Vector2I,
    a_mid: Vector2I,
    a_end: Vector2I,
    width: i32,
    error: i32,
    error_loc: ErrorLoc,
) {
    let start_to_end = Seg::new(a_start, a_end);
    let distance_to_mid = start_to_end.distance(a_mid);

    if distance_to_mid <= 1 {
        // Not an arc but essentially a straight line with a small error
        transform_oval_to_polygon(
            buffer,
            a_start,
            a_end,
            width + distance_to_mid,
            error,
            error_loc,
            0,
        );
        return;
    }

    // Determine arc direction using cross product. For consistent polygon
    // winding, ensure we always process a CCW arc by swapping endpoints if
    // needed.
    let start_to_mid = a_mid - a_start;
    let start_to_end_vec = a_end - a_start;
    let cross = start_to_mid.x as i64 * start_to_end_vec.y as i64
        - start_to_mid.y as i64 * start_to_end_vec.x as i64;

    let mut p0 = a_start;
    let mut p1 = a_end;

    if cross < 0 {
        std::mem::swap(&mut p0, &mut p1);
    }

    let Some(params) = ArcChordParams::compute(p0, a_mid, p1) else {
        transform_oval_to_polygon(buffer, a_start, a_end, width, error, error_loc, 0);
        return;
    };

    let start_angle = params.get_start_angle();
    let end_angle = params.get_end_angle();

    let radial_offset = width / 2;
    let arc_inner_radius = params.radius - radial_offset as f64;
    let error_loc_inner =
        if error_loc == ErrorLoc::Inside { ErrorLoc::Outside } else { ErrorLoc::Inside };
    let error_loc_outer =
        if error_loc == ErrorLoc::Inside { ErrorLoc::Inside } else { ErrorLoc::Outside };

    let mut polyshape = ShapePolySet::new();
    polyshape.new_outline();

    {
        let outline = polyshape.outline_mut(0);

        // Starting end cap (semicircle at p0)
        convert_arc_to_polyline_center(
            outline,
            p0,
            radial_offset,
            start_angle - ANGLE_180,
            ANGLE_180,
            error as f64,
            error_loc,
        );

        // Outside edge
        convert_arc_to_polyline_3pt(
            outline,
            p0,
            a_mid,
            p1,
            error as f64,
            error_loc_outer,
            radial_offset as f64,
        );

        // Ending end cap (semicircle at p1)
        convert_arc_to_polyline_center(
            outline,
            p1,
            radial_offset,
            end_angle,
            ANGLE_180,
            error as f64,
            error_loc,
        );

        // Inside edge (reversed direction)
        if arc_inner_radius > 0.0 {
            convert_arc_to_polyline_3pt(
                outline,
                p1,
                a_mid,
                p0,
                error as f64,
                error_loc_inner,
                -(radial_offset as f64),
            );
        }
    }

    buffer.append_set(&polyshape);
}

/// `TransformRingToPolygon` (`convert_basic_shapes_to_polygon.cpp:756`).
pub fn transform_ring_to_polygon(
    buffer: &mut ShapePolySet,
    centre: Vector2I,
    radius: i32,
    width: i32,
    error: i32,
    error_loc: ErrorLoc,
) {
    let inner_radius = radius - (width / 2);
    let outer_radius = inner_radius + width;

    if inner_radius <= 0 {
        // In this case, the ring is just a circle (no hole inside)
        transform_circle_to_polygon(buffer, centre, radius + (width / 2), error, error_loc, 0);
        return;
    }

    let mut tmp = ShapePolySet::new();

    transform_circle_to_polygon(&mut tmp, centre, outer_radius, error, error_loc, 0);

    // Build the hole:
    tmp.new_hole(-1);
    // The circle is the hole, so the approximation error location is the
    // opposite of aErrorLoc
    let inner_err_loc =
        if error_loc == ErrorLoc::Outside { ErrorLoc::Inside } else { ErrorLoc::Outside };
    transform_circle_to_polygon_chain(
        tmp.hole_mut(0, 0),
        centre,
        inner_radius,
        error,
        inner_err_loc,
        0,
    );

    tmp.fracture(true);
    buffer.append_set(&tmp);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Segment count must round up to a multiple of 8 and the ERROR_OUTSIDE
    /// radius correction must hold; spot-checks the first vertex against the
    /// exact construction (radius + correction, rotated by delta/2).
    #[test]
    fn circle_segment_count_and_outside_correction() {
        let radius = 500_000;
        let error = 5_000;

        let mut poly = ShapePolySet::new();
        transform_circle_to_polygon(
            &mut poly,
            Vector2I::new(0, 0),
            radius,
            error,
            ErrorLoc::Outside,
            0,
        );

        assert_eq!(poly.outline_count(), 1);

        // Recompute the expected construction parameters (same formulas).
        let mut num_segs = get_arc_to_segment_count(radius, error, FULL_CIRCLE);
        num_segs = (num_segs + 7) / 8 * 8;
        assert_eq!(num_segs % 8, 0);

        let corrected = radius
            + get_circle_to_poly_correction(circle_to_end_segment_delta_radius(radius, num_segs));
        assert!(corrected > radius, "ERROR_OUTSIDE must push the radius out");

        // The chain has num_segs distinct points plus the "Finish circle"
        // point, which duplicates the *first* point (SHAPE_LINE_CHAIN::Append
        // only dedupes against the *last* point, so it is kept — C++ parity).
        assert_eq!(poly.outline(0).point_count(), num_segs + 1);
        assert_eq!(poly.outline(0).cpoint(0), poly.outline(0).cpoint(num_segs));

        // First vertex: (corrected, 0) rotated by delta/2.
        let delta_2 = EdaAngle::from_degrees(360.0 / num_segs as f64 / 2.0);
        let mut expected = Vector2I::new(corrected, 0);
        rotate_point(&mut expected, delta_2);
        assert_eq!(poly.outline(0).cpoint(0), expected);

        // Every vertex must lie outside (or on) the exact circle.
        for ii in 0..poly.outline(0).point_count() {
            let p = poly.outline(0).cpoint(ii);
            let dist2 = p.x as i64 * p.x as i64 + p.y as i64 * p.y as i64;
            assert!(dist2 >= radius as i64 * radius as i64, "vertex {:?} inside circle", p);
        }
    }

    /// Horizontal oval (ERROR_INSIDE): the four bbox-trim corners are exact.
    #[test]
    fn oval_exact_trimmed_corners() {
        let mut poly = ShapePolySet::new();
        transform_oval_to_polygon(
            &mut poly,
            Vector2I::new(0, 0),
            Vector2I::new(1_000_000, 0),
            200_000,
            5_000,
            ErrorLoc::Inside,
            0,
        );

        assert_eq!(poly.outline_count(), 1);
        let outline = poly.outline(0);
        let pts: Vec<Vector2I> = (0..outline.point_count()).map(|i| outline.cpoint(i)).collect();

        for expected in [
            Vector2I::new(1_000_000, 100_000),
            Vector2I::new(1_000_000, -100_000),
            Vector2I::new(0, -100_000),
            Vector2I::new(0, 100_000),
        ] {
            assert!(pts.contains(&expected), "missing exact corner {:?}", expected);
        }

        // All points within the stadium bounds.
        for p in &pts {
            assert!(p.x >= -100_001 && p.x <= 1_100_001, "x out of bounds: {:?}", p);
            assert!(p.y >= -100_001 && p.y <= 100_001, "y out of bounds: {:?}", p);
        }
    }

    /// Chamfered rect: 4 chamfers of a plain rect leave exactly 8 corners.
    #[test]
    fn chamfered_rect_has_8_corners() {
        let mut poly = ShapePolySet::new();
        transform_round_chamfered_rect_to_polygon(
            &mut poly,
            Vector2I::new(0, 0),
            Vector2I::new(1_000_000, 500_000),
            ANGLE_0,
            0,
            0.25,
            RECT_CHAMFER_ALL,
            0,
            5_000,
            ErrorLoc::Inside,
        );
        assert_eq!(poly.outline_count(), 1);
        assert_eq!(poly.outline(0).point_count(), 8);
    }

    /// Round rect: 4 rounded corners with >= 16 segs/circle and symmetric
    /// vertex distribution.
    #[test]
    fn round_rect_corner_count_and_symmetry() {
        let mut poly = ShapePolySet::new();
        transform_round_chamfered_rect_to_polygon(
            &mut poly,
            Vector2I::new(0, 0),
            Vector2I::new(1_000_000, 500_000),
            ANGLE_0,
            100_000,
            0.0,
            RECT_NO_CHAMFER,
            0,
            5_000,
            ErrorLoc::Inside,
        );
        assert_eq!(poly.outline_count(), 1);
        let outline = poly.outline(0);
        assert!(outline.point_count() > 12);

        // The shape is symmetric about both axes: every vertex must have its
        // mirror images present.
        let pts: Vec<Vector2I> = (0..outline.point_count()).map(|i| outline.cpoint(i)).collect();
        for p in &pts {
            assert!(pts.contains(&Vector2I::new(-p.x, p.y)), "missing x-mirror of {:?}", p);
            assert!(pts.contains(&Vector2I::new(p.x, -p.y)), "missing y-mirror of {:?}", p);
        }
    }

    /// A plain (non-inflated) trapezoid is just its 4 exact corners.
    #[test]
    fn trapezoid_plain_corners() {
        let mut poly = ShapePolySet::new();
        transform_trapezoid_to_polygon(
            &mut poly,
            Vector2I::new(10, 20),
            Vector2I::new(1_000_000, 600_000),
            ANGLE_0,
            50_000,
            0,
            0,
            5_000,
            ErrorLoc::Inside,
        );
        assert_eq!(poly.outline_count(), 1);
        let outline = poly.outline(0);
        assert_eq!(outline.point_count(), 4);
        // corners: (-sx+dy, -sy-dx), (sx-dy, -sy+dx), (sx+dy, sy-dx), (-sx-dy, sy+dx)
        // with sx=500000 sy=300000 dx=50000 dy=0, moved by (10,20).
        assert_eq!(outline.cpoint(0), Vector2I::new(-500_000 + 10, -350_000 + 20));
        assert_eq!(outline.cpoint(1), Vector2I::new(500_000 + 10, -250_000 + 20));
        assert_eq!(outline.cpoint(2), Vector2I::new(500_000 + 10, 250_000 + 20));
        assert_eq!(outline.cpoint(3), Vector2I::new(-500_000 + 10, 350_000 + 20));
    }

    /// Ring with positive inner radius produces a fractured outline that
    /// excludes the centre but contains the mid-line.
    #[test]
    fn ring_excludes_centre() {
        let mut poly = ShapePolySet::new();
        transform_ring_to_polygon(
            &mut poly,
            Vector2I::new(0, 0),
            500_000,
            100_000,
            5_000,
            ErrorLoc::Outside,
        );
        assert!(poly.outline_count() >= 1);
        assert!(!poly.contains(Vector2I::new(0, 0), -1, 0, false));
        assert!(poly.contains(Vector2I::new(500_000, 0), -1, 0, false));
    }

    /// Ring degenerating to a circle (inner radius <= 0).
    #[test]
    fn ring_degenerates_to_circle() {
        let mut poly = ShapePolySet::new();
        transform_ring_to_polygon(
            &mut poly,
            Vector2I::new(0, 0),
            40_000,
            100_000,
            5_000,
            ErrorLoc::Inside,
        );
        assert_eq!(poly.outline_count(), 1);
        assert!(poly.contains(Vector2I::new(0, 0), -1, 0, false));
    }

    /// `TransformShallowArcToPolygon` regression test for issue #22475
    /// (`qa/tests/libs/kimath/geometry/test_shape_arc.cpp:1195`): the
    /// mid-point is only 5nm off the chord → handled without overflow.
    #[test]
    fn shallow_arc_becomes_straight_segment() {
        let mut buffer = ShapePolySet::new();

        let start = Vector2I::new(0, 0);
        let end = Vector2I::new(10_000_000, 0); // 10mm chord
        let mid = Vector2I::new(5_000_000, 5); // 5nm off the line

        let width = 250_000;
        let error = 5_000;

        transform_arc_to_polygon(&mut buffer, start, mid, end, width, error, ErrorLoc::Inside);

        assert!(buffer.outline_count() >= 1);
        let outline = buffer.outline(0);
        assert!(outline.point_count() >= 3);

        let bbox = outline.bbox(0);
        assert!(bbox.get_width() <= (end.x + width * 2) as i64);
        assert!(bbox.get_height() <= (width * 2 + 100) as i64);
    }

    /// `TransformVeryShallowArcToPolygon` (`test_shape_arc.cpp:1233`):
    /// mid-point 1nm off a 50mm chord (≤ 1 IU → straight-segment knockout).
    #[test]
    fn very_shallow_arc_is_valid() {
        let mut buffer = ShapePolySet::new();

        transform_arc_to_polygon(
            &mut buffer,
            Vector2I::new(0, 0),
            Vector2I::new(25_000_000, 1),
            Vector2I::new(50_000_000, 0),
            250_000,
            5_000,
            ErrorLoc::Inside,
        );

        assert!(buffer.outline_count() >= 1);
        assert!(buffer.outline(0).point_count() >= 3);
    }

    /// `TransformIssue22475ArcToPolygon` (`test_shape_arc.cpp:1262`): a real
    /// shallow arc (12.96µm sagitta, 1.62mm chord) must stay near the chord.
    #[test]
    fn issue_22475_arc_extent_is_reasonable() {
        let mut buffer = ShapePolySet::new();

        let start = Vector2I::new(0, 0);
        let end = Vector2I::new(1_620_000, 0);
        let mid = Vector2I::new(810_000, 12_960);
        let width = 200_000;

        transform_arc_to_polygon(&mut buffer, start, mid, end, width, 5_000, ErrorLoc::Inside);

        assert!(buffer.outline_count() >= 1);
        let bbox = buffer.outline(0).bbox(0);
        // Before the fix this produced a polygon with an enormous extent.
        assert!(bbox.get_width() <= (end.x + 2 * width) as i64);
        assert!(bbox.get_height() <= (2 * width + 12_960) as i64);
    }

    /// A proper 90° arc: the polygon must contain points on the arc path and
    /// exclude the arc center.
    #[test]
    fn real_arc_contains_path() {
        let mut buffer = ShapePolySet::new();

        // Quarter circle radius 1mm centered at origin: start (1mm, 0),
        // mid at 45°, end (0, 1mm).
        let start = Vector2I::new(1_000_000, 0);
        let mid = Vector2I::new(707_107, 707_107);
        let end = Vector2I::new(0, 1_000_000);

        transform_arc_to_polygon(&mut buffer, start, mid, end, 200_000, 5_000, ErrorLoc::Outside);

        assert!(buffer.outline_count() >= 1);
        assert!(buffer.contains(start, -1, 0, false));
        assert!(buffer.contains(mid, -1, 0, false));
        assert!(buffer.contains(end, -1, 0, false));
        assert!(!buffer.contains(Vector2I::new(0, 0), -1, 0, false));
    }
}
