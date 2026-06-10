//! Subset of `libs/kimath/src/convert_basic_shapes_to_polygon.cpp` needed by
//! the plotters (round-rect / chamfered-rect / oval pad fallbacks).

use kicad_core::kiround;
use kicad_math::geometry_utils::{
    circle_to_end_segment_delta_radius, get_arc_to_segment_count, get_circle_to_poly_correction,
};
use kicad_math::trigo::rotate_point;
use kicad_math::{EdaAngle, Seg, ShapeLineChain, ShapePolySet, Vector2I, ANGLE_0, ANGLE_90, FULL_CIRCLE};

/// `ERROR_LOC` (`geometry/approximation.h:31`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorLoc {
    Outside,
    Inside,
}

/// `RECT_CHAMFER_POSITIONS` (`convert_basic_shapes_to_polygon.h:36`).
pub const RECT_CHAMFER_TOP_LEFT: i32 = 1;
pub const RECT_CHAMFER_TOP_RIGHT: i32 = 2;
pub const RECT_CHAMFER_BOTTOM_LEFT: i32 = 4;
pub const RECT_CHAMFER_BOTTOM_RIGHT: i32 = 8;
pub const RECT_CHAMFER_ALL: i32 = 15;

fn angle_360() -> EdaAngle {
    EdaAngle::from_degrees(360.0)
}

fn angle_180() -> EdaAngle {
    EdaAngle::from_degrees(180.0)
}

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
        let actual_delta_radius = circle_to_end_segment_delta_radius(radius, num_segs);
        radius += get_circle_to_poly_correction(actual_delta_radius);
    }

    let mut angle = EdaAngle::from_degrees(delta.as_degrees() / 2.0);

    while angle < angle_360() {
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
    num_segs = (num_segs + 7) / 8 * 8;

    let delta = EdaAngle::from_degrees(360.0 / num_segs as f64);
    let mut radius = a_radius;

    if error_loc == ErrorLoc::Outside {
        let actual_delta_radius = circle_to_end_segment_delta_radius(radius, num_segs);
        radius += get_circle_to_poly_correction(actual_delta_radius);
    }

    buffer.new_outline();

    let mut angle = EdaAngle::from_degrees(delta.as_degrees() / 2.0);

    while angle < angle_360() {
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

    while angle < angle_180() {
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

    while angle < angle_180() {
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
                // non-rounded outline
                let outline_in = Seg::new(corner_position - incoming, corner_position);
                let mut prev_pt = arc_start;
                let mut found_end = corner_position; // default

                while ang_pos < end_angle {
                    let mut pt = arc_start_origin;
                    rotate_point(&mut pt, -ang_pos);
                    pt += arc_center;
                    ang_pos += ang_delta;

                    if outline_in.side(pt) > 0 {
                        if let Some(intersect) =
                            outline_in.intersect_lines(&Seg::new(prev_pt, pt))
                        {
                            outline.append(intersect);
                            outline.append(pt);
                            found_end =
                                Seg::new(corner_position, arc_center).reflect_point(intersect);
                        }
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
    let chamfer_cnt = (chamfer_corners & RECT_CHAMFER_ALL).count_ones() as usize;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oval_is_convex_polygon() {
        let mut poly = ShapePolySet::new();
        transform_oval_to_polygon(
            &mut poly,
            Vector2I::new(0, 0),
            Vector2I::new(1_000_000, 0),
            200_000,
            5000,
            ErrorLoc::Inside,
            0,
        );
        assert_eq!(poly.outline_count(), 1);
        assert!(poly.outline(0).point_count() > 8);

        // All points must lie within the stadium bounding box.
        for ii in 0..poly.outline(0).point_count() {
            let p = poly.outline(0).cpoint(ii);
            assert!(p.x >= -100_001 && p.x <= 1_100_001, "x out of bounds: {:?}", p);
            assert!(p.y >= -100_001 && p.y <= 100_001, "y out of bounds: {:?}", p);
        }
    }

    #[test]
    fn round_rect_corner_count() {
        let mut poly = ShapePolySet::new();
        transform_round_chamfered_rect_to_polygon(
            &mut poly,
            Vector2I::new(0, 0),
            Vector2I::new(1_000_000, 500_000),
            ANGLE_0,
            100_000,
            0.0,
            0,
            0,
            5000,
            ErrorLoc::Inside,
        );
        assert_eq!(poly.outline_count(), 1);
        // 4 rounded corners with >= 16 segs/circle → more than 12 points
        assert!(poly.outline(0).point_count() > 12);
    }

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
            5000,
            ErrorLoc::Inside,
        );
        assert_eq!(poly.outline_count(), 1);
        assert_eq!(poly.outline(0).point_count(), 8);
    }
}
