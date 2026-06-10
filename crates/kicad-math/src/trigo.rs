//! Ported from `libs/kimath/include/trigo.h` and `libs/kimath/src/trigo.cpp`.
//!
//! Note: the C++ master tree no longer has a `CalcArcAngles` function; its role is
//! covered by `SHAPE_ARC::GetStartAngle/GetEndAngle/GetCentralAngle` (see
//! `shape_arc.rs`).

use crate::eda_angle::{ANGLE_0, ANGLE_90, ANGLE_180, ANGLE_270, ANGLE_360, EdaAngle};
use crate::seg::Seg;
use crate::util::kiround_i32;
use crate::vector2d::{Vector2D, Vector2I};

/// `IsPointOnSegment`: exact point-on-segment test (horizontal, vertical and 45°
/// segments only — see the C++ docs).
pub fn is_point_on_segment(seg_start: Vector2I, seg_end: Vector2I, test_point: Vector2I) -> bool {
    let vect_seg = seg_end - seg_start; // Vector from S1 to S2
    let vect_point = test_point - seg_start; // Vector from S1 to P

    // Use 64 bits here to avoid overflow in calculations
    if vect_seg.x as i64 * vect_point.y as i64 - vect_seg.y as i64 * vect_point.x as i64 != 0 {
        return false; // Cross product non-zero, vectors not parallel
    }

    if (vect_seg.x as i64 * vect_point.x as i64 + vect_seg.y as i64 * vect_point.y as i64)
        < (vect_point.x as i64 * vect_point.x as i64 + vect_point.y as i64 * vect_point.y as i64)
    {
        return false; // Point not on segment
    }

    true
}

/// `SegmentIntersectsSegment`: test if two segments intersect, optionally
/// returning the intersection point.
pub fn segment_intersects_segment(
    a_p1_l1: Vector2I,
    a_p2_l1: Vector2I,
    a_p1_l2: Vector2I,
    a_p2_l2: Vector2I,
    intersection_point: Option<&mut Vector2I>,
) -> bool {
    // We are forced to use 64bit ints because the internal units can overflow
    // 32bit ints when multiplied with each other.
    let dx_a = a_p2_l1.x as i64 - a_p1_l1.x as i64;
    let dy_a = a_p2_l1.y as i64 - a_p1_l1.y as i64;
    let dx_b = a_p2_l2.x as i64 - a_p1_l2.x as i64;
    let dy_b = a_p2_l2.y as i64 - a_p1_l2.y as i64;
    let dx_ab = a_p1_l2.x as i64 - a_p1_l1.x as i64;
    let dy_ab = a_p1_l2.y as i64 - a_p1_l1.y as i64;

    let mut den = dy_a * dx_b - dy_b * dx_a;

    // Check if lines are parallel.
    if den == 0 {
        return false;
    }

    let mut num_a = dy_ab * dx_b - dy_b * dx_ab;
    let mut num_b = dy_ab * dx_a - dy_a * dx_ab;

    // Only compute the intersection point if requested.
    if let Some(ip) = intersection_point {
        *ip = a_p1_l1;
        ip.x = ip
            .x
            .wrapping_add(kiround_i32(dx_a as f64 * num_a as f64 / den as f64));
        ip.y = ip
            .y
            .wrapping_add(kiround_i32(dy_a as f64 * num_b as f64 / den as f64));
    }

    if den < 0 {
        den = -den;
        num_a = -num_a;
        num_b = -num_b;
    }

    // Test sign( u_a ) and return false if negative.
    if num_a < 0 {
        return false;
    }

    // Test sign( u_b ) and return false if negative.
    if num_b < 0 {
        return false;
    }

    // Test to ensure (u_a <= 1) and (u_b <= 1).
    if num_a > den {
        return false;
    }

    if num_b > den {
        return false;
    }

    true
}

/// `TestSegmentHit`: true if `ref_point` is within `dist` of the segment.
pub fn test_segment_hit(ref_point: Vector2I, start: Vector2I, end: Vector2I, dist: i32) -> bool {
    let mut xmin = start.x;
    let mut xmax = end.x;
    let mut ymin = start.y;
    let mut ymax = end.y;
    let delta = start - ref_point;

    if xmax < xmin {
        std::mem::swap(&mut xmax, &mut xmin);
    }

    if ymax < ymin {
        std::mem::swap(&mut ymax, &mut ymin);
    }

    // Check if we are outside of the bounding box.
    if (ymin - ref_point.y > dist) || (ref_point.y - ymax > dist) {
        return false;
    }

    if (xmin - ref_point.x > dist) || (ref_point.x - xmax > dist) {
        return false;
    }

    // Eliminate easy cases.
    if start.x == end.x && ref_point.y > ymin && ref_point.y < ymax {
        return delta.x.abs() <= dist;
    }

    if start.y == end.y && ref_point.x > xmin && ref_point.x < xmax {
        return delta.y.abs() <= dist;
    }

    let segment = Seg::new(start, end);
    segment.squared_distance(ref_point) < Seg::square(dist + 1)
}

/// `CalcArcMid`: the middle point of an arc, half-way between start and end.
pub fn calc_arc_mid(
    start: Vector2I,
    end: Vector2I,
    center: Vector2I,
    min_arc_angle: bool,
) -> Vector2I {
    let start_vector = start - center;
    let end_vector = end - center;

    let start_angle = EdaAngle::from_vector(start_vector);
    let end_angle = EdaAngle::from_vector(end_vector);
    let mut mid_point_rot_angle = (start_angle - end_angle).normalize180() / 2.0;

    if !min_arc_angle {
        mid_point_rot_angle += ANGLE_180;
    }

    let mut new_mid = start;
    rotate_point_about(&mut new_mid, center, mid_point_rot_angle);

    new_mid
}

/// `RotatePoint( int* pX, int* pY, const EDA_ANGLE& )`: rotate about (0, 0) with
/// the exact cheap-and-dirty cardinal special cases.
pub fn rotate_point(point: &mut Vector2I, angle: EdaAngle) {
    let angle = angle.normalize();

    let pt;

    // Cheap and dirty optimizations for 0, 90, 180, and 270 degrees.
    if angle == ANGLE_0 {
        pt = *point;
    } else if angle == ANGLE_90 {
        /* sin = 1, cos = 0 */
        pt = Vector2I::new(point.y, point.x.wrapping_neg());
    } else if angle == ANGLE_180 {
        /* sin = 0, cos = -1 */
        pt = Vector2I::new(point.x.wrapping_neg(), point.y.wrapping_neg());
    } else if angle == ANGLE_270 {
        /* sin = -1, cos = 0 */
        pt = Vector2I::new(point.y.wrapping_neg(), point.x);
    } else {
        let sinus = angle.sin();
        let cosinus = angle.cos();

        pt = Vector2I::new(
            kiround_i32(point.y as f64 * sinus + point.x as f64 * cosinus),
            kiround_i32(point.y as f64 * cosinus - point.x as f64 * sinus),
        );
    }

    *point = pt;
}

/// `GetRotated( const VECTOR2I&, const EDA_ANGLE& )`
pub fn get_rotated(vector: Vector2I, angle: EdaAngle) -> Vector2I {
    let mut result = vector;
    rotate_point(&mut result, angle);
    result
}

/// `RotatePoint( int* pX, int* pY, int cx, int cy, const EDA_ANGLE& )`
pub fn rotate_point_about(point: &mut Vector2I, centre: Vector2I, angle: EdaAngle) {
    let mut o = Vector2I::new(
        point.x.wrapping_sub(centre.x),
        point.y.wrapping_sub(centre.y),
    );

    rotate_point(&mut o, angle);

    point.x = o.x.wrapping_add(centre.x);
    point.y = o.y.wrapping_add(centre.y);
}

/// `GetRotated( const VECTOR2I&, const VECTOR2I&, const EDA_ANGLE& )`
pub fn get_rotated_about(vector: Vector2I, centre: Vector2I, angle: EdaAngle) -> Vector2I {
    let mut result = vector;
    rotate_point_about(&mut result, centre, angle);
    result
}

/// `RotatePoint( double* pX, double* pY, const EDA_ANGLE& )`
pub fn rotate_point_d(point: &mut Vector2D, angle: EdaAngle) {
    let angle = angle.normalize();

    let pt;

    // Cheap and dirty optimizations for 0, 90, 180, and 270 degrees.
    if angle == ANGLE_0 {
        pt = *point;
    } else if angle == ANGLE_90 {
        /* sin = 1, cos = 0 */
        pt = Vector2D::new(point.y, -point.x);
    } else if angle == ANGLE_180 {
        /* sin = 0, cos = -1 */
        pt = Vector2D::new(-point.x, -point.y);
    } else if angle == ANGLE_270 {
        /* sin = -1, cos = 0 */
        pt = Vector2D::new(-point.y, point.x);
    } else {
        let sinus = angle.sin();
        let cosinus = angle.cos();

        pt = Vector2D::new(
            point.y * sinus + point.x * cosinus,
            point.y * cosinus - point.x * sinus,
        );
    }

    *point = pt;
}

/// `RotatePoint( double* pX, double* pY, double cx, double cy, const EDA_ANGLE& )`
pub fn rotate_point_d_about(point: &mut Vector2D, centre: Vector2D, angle: EdaAngle) {
    let mut o = *point - centre;

    rotate_point_d(&mut o, angle);

    *point = o + centre;
}

/// `CalcArcCenter( const VECTOR2D& aStart, const VECTOR2D& aEnd, const EDA_ANGLE& )`
pub fn calc_arc_center_from_angle(start: Vector2D, end: Vector2D, angle: EdaAngle) -> Vector2D {
    let mut angle = angle;
    let mut start = start;
    let mut end = end;

    if angle < ANGLE_0 {
        std::mem::swap(&mut start, &mut end);
        angle = -angle;
    }

    if angle > ANGLE_180 {
        std::mem::swap(&mut start, &mut end);
        angle = ANGLE_360 - angle;
    }

    let chord = (start - end).euclidean_norm();
    let r = (chord / 2.0) / (angle / 2.0).sin();
    let d_squared = r * r - chord * chord / 4.0;
    let mut d = 0.0;

    if d_squared > 0.0 {
        d = d_squared.sqrt();
    }

    let mut vec2 = (end - start).resize(d);
    let vc = (end - start).resize(chord / 2.0);

    rotate_point_d(&mut vec2, -ANGLE_90);

    start + vc + vec2
}

/// `CalcArcCenter( const VECTOR2D& aStart, const VECTOR2D& aMid, const VECTOR2D& aEnd )`
///
/// This is the numerically-subtle three-point circumcenter with KiCad's error
/// propagation and "round number snapping" logic, ported verbatim.
pub fn calc_arc_center_d(start: Vector2D, mid: Vector2D, end: Vector2D) -> Vector2D {
    // If the three input points are clustered within a 10 IU bounding box, no
    // meaningful circumcircle exists so return the centroid
    const K_COINCIDENT_RADIUS: f64 = 5.0;

    let min_x = start.x.min(mid.x).min(end.x);
    let max_x = start.x.max(mid.x).max(end.x);
    let min_y = start.y.min(mid.y).min(end.y);
    let max_y = start.y.max(mid.y).max(end.y);

    if max_x - min_x < K_COINCIDENT_RADIUS && max_y - min_y < K_COINCIDENT_RADIUS {
        return Vector2D::new(
            (start.x + mid.x + end.x) / 3.0,
            (start.y + mid.y + end.y) / 3.0,
        );
    }

    let y_delta_21 = mid.y - start.y;
    let mut x_delta_21 = mid.x - start.x;
    let y_delta_32 = end.y - mid.y;
    let mut x_delta_32 = end.x - mid.x;

    // This is a special case for aMid as the half-way point when aSlope = 0 and
    // bSlope = inf or the other way around.  In that case, the center lies in a
    // straight line between aStart and aEnd
    if ((x_delta_21 == 0.0) && (y_delta_32 == 0.0)) || ((y_delta_21 == 0.0) && (x_delta_32 == 0.0))
    {
        return Vector2D::new((start.x + end.x) / 2.0, (start.y + end.y) / 2.0);
    }

    // Prevent div-by-0 errors
    if x_delta_21 == 0.0 {
        x_delta_21 = f64::EPSILON;
    }

    if x_delta_32 == 0.0 {
        x_delta_32 = -f64::EPSILON;
    }

    let mut a_slope = y_delta_21 / x_delta_21;
    let mut b_slope = y_delta_32 / x_delta_32;

    let da_slope =
        a_slope * Vector2D::new(0.5 / y_delta_21, 0.5 / x_delta_21).euclidean_norm();
    let db_slope =
        b_slope * Vector2D::new(0.5 / y_delta_32, 0.5 / x_delta_32).euclidean_norm();

    if a_slope == b_slope {
        if start == end {
            // This is a special case for a 360 degrees arc.  In this case, the
            // center is halfway between the midpoint and either end point.
            return Vector2D::new((start.x + mid.x) / 2.0, (start.y + mid.y) / 2.0);
        } else {
            // If the points are colinear, the center is at infinity, so offset
            // the slope by a minimal amount
            // Warning: This will induce a small error in the center location
            a_slope += f64::EPSILON;
            b_slope -= f64::EPSILON;
        }
    }

    // Prevent divide by zero error
    // a small value is used. std::numeric_limits<double>::epsilon() is too small
    // and generates false results
    if a_slope == 0.0 {
        a_slope = 1e-10;
    }
    if b_slope == 0.0 {
        b_slope = 1e-10;
    }

    // What follows is the calculation of the center using the slope of the two
    // lines as well as the propagated error that occurs when rounding to the
    // nearest nanometer.  The error can be +/-0.5 units but can add up to multiple
    // nanometers after the full calculation is performed.  All variables starting
    // with `d` are the delta of that variable.  This is approximately equal to the
    // standard deviation.
    const FRAC_1_SQRT_2: f64 = std::f64::consts::FRAC_1_SQRT_2;

    let ab_slope_start_end_y = a_slope * b_slope * (start.y - end.y);
    let dab_slope_start_end_y = ab_slope_start_end_y
        * ((da_slope / a_slope * da_slope / a_slope)
            + (db_slope / b_slope * db_slope / b_slope)
            + (FRAC_1_SQRT_2 / (start.y - end.y) * FRAC_1_SQRT_2 / (start.y - end.y)))
            .sqrt();

    let b_slope_start_mid_x = b_slope * (start.x + mid.x);
    let db_slope_start_mid_x = b_slope_start_mid_x
        * ((db_slope / b_slope * db_slope / b_slope)
            + (FRAC_1_SQRT_2 / (start.x + mid.x) * FRAC_1_SQRT_2 / (start.x + mid.x)))
            .sqrt();

    let a_slope_mid_end_x = a_slope * (mid.x + end.x);
    let da_slope_mid_end_x = a_slope_mid_end_x
        * ((da_slope / a_slope * da_slope / a_slope)
            + (FRAC_1_SQRT_2 / (mid.x + end.x) * FRAC_1_SQRT_2 / (mid.x + end.x)))
            .sqrt();

    let twice_ba_slope_diff = 2.0 * (b_slope - a_slope);
    let dtwice_ba_slope_diff = 2.0 * (db_slope * db_slope + da_slope * da_slope).sqrt();

    let center_numerator_x = ab_slope_start_end_y + b_slope_start_mid_x - a_slope_mid_end_x;
    let d_center_numerator_x = (dab_slope_start_end_y * dab_slope_start_end_y
        + db_slope_start_mid_x * db_slope_start_mid_x
        + da_slope_mid_end_x * da_slope_mid_end_x)
        .sqrt();

    let center_x =
        (ab_slope_start_end_y + b_slope_start_mid_x - a_slope_mid_end_x) / twice_ba_slope_diff;
    let d_center_x = center_x
        * ((d_center_numerator_x / center_numerator_x * d_center_numerator_x / center_numerator_x)
            + (dtwice_ba_slope_diff / twice_ba_slope_diff * dtwice_ba_slope_diff
                / twice_ba_slope_diff))
            .sqrt();

    let center_numerator_y = (start.x + mid.x) / 2.0 - center_x;
    let d_center_numerator_y = (1.0 / 8.0 + d_center_x * d_center_x).sqrt();

    let center_first_term = center_numerator_y / a_slope;
    let dcenter_first_term_y = center_first_term
        * ((d_center_numerator_y / center_numerator_y * d_center_numerator_y / center_numerator_y)
            + (da_slope / a_slope * da_slope / a_slope))
            .sqrt();

    let center_y = center_first_term + (start.y + mid.y) / 2.0;
    let d_center_y = (dcenter_first_term_y * dcenter_first_term_y + 1.0 / 8.0).sqrt();

    let rounded_100_center_x = ((center_x + 50.0) / 100.0).floor() * 100.0;
    let rounded_100_center_y = ((center_y + 50.0) / 100.0).floor() * 100.0;
    let rounded_10_center_x = ((center_x + 5.0) / 10.0).floor() * 10.0;
    let rounded_10_center_y = ((center_y + 5.0) / 10.0).floor() * 10.0;

    // The last step is to find the nice, round numbers near our baseline estimate
    // and see if they are within our uncertainty range.  If they are, then we use
    // this round value as the true value.  This is justified because ALL values
    // within the uncertainty range are equally true.  Using a round number will
    // make sure that we are on a multiple of 1mil or 100nm when calculating
    // centers.
    if (rounded_100_center_x - center_x).abs() < d_center_x
        && (rounded_100_center_y - center_y).abs() < d_center_y
    {
        Vector2D::new(rounded_100_center_x, rounded_100_center_y)
    } else if (rounded_10_center_x - center_x).abs() < d_center_x
        && (rounded_10_center_y - center_y).abs() < d_center_y
    {
        Vector2D::new(rounded_10_center_x, rounded_10_center_y)
    } else {
        Vector2D::new(center_x, center_y)
    }
}

/// `CalcArcCenter( const VECTOR2I&, const VECTOR2I&, const VECTOR2I& )`
pub fn calc_arc_center(start: Vector2I, mid: Vector2I, end: Vector2I) -> Vector2I {
    let d_center = calc_arc_center_d(Vector2D::from(start), Vector2D::from(mid), Vector2D::from(end));

    let x = kiround_i32(d_center.x.clamp(
        (i32::MIN + 100) as f64,
        (i32::MAX - 100) as f64,
    ));
    let y = kiround_i32(d_center.y.clamp(
        (i32::MIN + 100) as f64,
        (i32::MAX - 100) as f64,
    ));

    Vector2I::new(x, y)
}

/// `DEG2RAD`
pub fn deg2rad(deg: f64) -> f64 {
    deg * std::f64::consts::PI / 180.0
}

/// `RAD2DEG`
pub fn rad2deg(rad: f64) -> f64 {
    rad * 180.0 / std::f64::consts::PI
}

/// `RAD2DECIDEG`
pub fn rad2decideg(rad: f64) -> f64 {
    rad * 1800.0 / std::f64::consts::PI
}

/// `NormalizeAnglePos`: normalize a 1/10-degree angle to [0, 3600).
pub fn normalize_angle_pos(mut angle: i32) -> i32 {
    while angle < 0 {
        angle += 3600;
    }
    while angle >= 3600 {
        angle -= 3600;
    }
    angle
}

/// `NormalizeAngle180`: normalize a 1/10-degree angle to (-1800, 1800].
pub fn normalize_angle_180(mut angle: i32) -> i32 {
    while angle <= -1800 {
        angle += 3600;
    }
    while angle > 1800 {
        angle -= 3600;
    }
    angle
}

/// `InterceptsPositiveX`: true if the CCW arc from `start_angle` to `end_angle`
/// (degrees) crosses the positive X axis.
pub fn intercepts_positive_x(start_angle: f64, end_angle: f64) -> bool {
    let mut end = end_angle;

    if start_angle > end_angle {
        end += 360.0;
    }

    start_angle < 360.0 && end > 360.0
}

/// `InterceptsNegativeX`: true if the CCW arc from `start_angle` to `end_angle`
/// (degrees) crosses the negative X axis.
pub fn intercepts_negative_x(start_angle: f64, end_angle: f64) -> bool {
    let mut end = end_angle;

    if start_angle > end_angle {
        end += 360.0;
    }

    start_angle < 180.0 && end > 180.0
}
