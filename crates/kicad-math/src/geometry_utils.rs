//! Ported from `libs/kimath/include/geometry/geometry_utils.h` and
//! `libs/kimath/src/geometry/geometry_utils.cpp`.

use crate::box2::Box2I;
use crate::eda_angle::EdaAngle;
use crate::util::kiround_i32;
use crate::vector2d::{VecCoord, Vector2, Vector2I};

/// To approximate a circle by segments, a minimal seg count is mandatory.
const MIN_SEGCOUNT_FOR_CIRCLE: i32 = 8;

/// `GetArcToSegmentCount`: the number of segments to approximate an arc with a
/// given maximum error (this number is >= 2).
pub fn get_arc_to_segment_count(radius: i32, error_max: i32, arc_angle: EdaAngle) -> i32 {
    // calculate the number of segments to approximate a circle by segments
    // given the max distance between the middle of a segment and the circle

    // avoid divide-by-zero
    let radius = radius.max(1);
    let error_max = error_max.max(1);

    // error relative to the radius value:
    let rel_error = error_max as f64 / radius as f64;
    // minimal arc increment in degrees:
    let mut arc_increment = 180.0 / std::f64::consts::PI * (1.0 - rel_error).acos() * 2.0;

    // Ensure a minimal arc increment reasonable value for a circle
    // (360.0 degrees). For very small radius values, this is mandatory.
    arc_increment = (360.0 / MIN_SEGCOUNT_FOR_CIRCLE as f64).min(arc_increment);

    let seg_count = kiround_i32(arc_angle.as_degrees().abs() / arc_increment);

    // Ensure at least two segments are used for algorithmic safety
    seg_count.max(2)
}

/// `CircleToEndSegmentDeltaRadius`: radius difference between the circle tangent
/// to segment middles and the circle through segment ends.
pub fn circle_to_end_segment_delta_radius(radius: i32, seg_count: i32) -> i32 {
    // The minimal seg count is 3, otherwise we cannot calculate the result
    // in practice, the min count is clamped to 8 in kicad
    let seg_count = if seg_count <= 2 { 3 } else { seg_count };

    // The angle between the center of the segment and one end of the segment
    // when the circle is approximated by aSegCount segments
    let alpha = std::f64::consts::PI / seg_count as f64;

    // aRadius is the radius of the circle tangent to the middle of each segment
    // and aRadius/cos(alpha) is the radius of the circle defined by seg ends
    kiround_i32((radius as f64 * (1.0 - 1.0 / alpha.cos())).abs())
}

/// `GetCircleToPolyCorrection`: radius correction to approximate a circle from
/// the outside.
///
/// NOTE(kicad parity): the C++ has a process-global `DISABLE_ARC_RADIUS_CORRECTION`
/// RAII switch that makes this return 0; that global is deliberately not ported.
/// Pass 0 explicitly where the correction must be disabled.
pub fn get_circle_to_poly_correction(max_error: i32) -> i32 {
    // Push all the error to the outside by increasing the radius
    max_error
}

/// `GetVectorSnapped45`: snap a vector onto the nearest 0/45/90 degree line.
pub fn get_vector_snapped_45<T: VecCoord>(vec: Vector2<T>, only45: bool) -> Vector2<T> {
    let mut new_vec = vec;
    let abs_vec = Vector2::new(vec.x.abs(), vec.y.abs());

    if !only45 && abs_vec.x.to_ext() > abs_vec.y.to_ext().mul2() {
        // snap along x-axis
        new_vec.y = T::default();
    } else if !only45 && abs_vec.y.to_ext() > abs_vec.x.to_ext().mul2() {
        // snap onto y-axis
        new_vec.x = T::default();
    } else if abs_vec.x > abs_vec.y {
        // snap away from x-axis towards 45
        new_vec.y = T::from_f64_trunc(vec.x.to_f64().copysign(vec.y.to_f64()));
    } else {
        // snap away from y-axis towards 45
        new_vec.x = T::from_f64_trunc(vec.y.to_f64().copysign(vec.x.to_f64()));
    }

    new_vec
}

/// `GetVectorSnapped90`: snap a vector onto the nearest horizontal/vertical line.
pub fn get_vector_snapped_90<T: VecCoord>(vec: Vector2<T>) -> Vector2<T> {
    let mut new_vec = vec;
    let abs_vec = Vector2::new(vec.x.abs(), vec.y.abs());

    if abs_vec.x >= abs_vec.y {
        new_vec.y = T::default();
    } else {
        new_vec.x = T::default();
    }

    new_vec
}

/// `GetClampedCoords`: clamp a vector to values that can be negated, respecting
/// the i32 limits with the given padding.
pub fn get_clamped_coords<T: VecCoord>(coords: Vector2<T>, padding: u32) -> Vector2I {
    if T::IS_INTEGER {
        let max = i32::MAX as i64 - padding as i64;
        let min = -max;
        let x = coords.x.to_ext().to_f64() as i64;
        let y = coords.y.to_ext().to_f64() as i64;
        Vector2I::new(x.clamp(min, max) as i32, y.clamp(min, max) as i32)
    } else {
        let max = i32::MAX as f64 - padding as f64;
        let min = -max;
        let x = coords.x.to_f64().clamp(min, max);
        let y = coords.y.to_f64().clamp(min, max);
        // quiet KiROUND
        Vector2I::new(kiround_i32(x), kiround_i32(y))
    }
}

/// `IsVec2SafeXY`: check both coordinates are strictly within i32 limits.
pub fn is_vec2_safe_xy<T: VecCoord>(vec: Vector2<T>) -> bool {
    let min = i32::MIN as f64;
    let max = i32::MAX as f64;

    vec.x.to_f64() > min && vec.x.to_f64() < max && vec.y.to_f64() > min && vec.y.to_f64() < max
}

/// Utility for the line clipping code; returns the boundary code of a point.
fn clip_out_code(clip_box: &Box2I, x: i32, y: i32) -> i32 {
    let mut code = if y < clip_box.get_y() {
        2
    } else if y > clip_box.get_bottom() {
        1
    } else {
        0
    };

    if x < clip_box.get_x() {
        code |= 4;
    } else if x > clip_box.get_right() {
        code |= 8;
    }

    code
}

/// `ClipLine`: stock Cohen-Sutherland clipping.  Returns true if the segment is
/// fully outside the box; clips the endpoints in place otherwise.
pub fn clip_line(clip_box: &Box2I, x1: &mut i32, y1: &mut i32, x2: &mut i32, y2: &mut i32) -> bool {
    let mut outcode1 = clip_out_code(clip_box, *x1, *y1);
    let mut outcode2 = clip_out_code(clip_box, *x2, *y2);

    while outcode1 != 0 || outcode2 != 0 {
        // Fast reject
        if outcode1 & outcode2 != 0 {
            return true;
        }

        // Choose a side to clip
        let thisoutcode = if outcode1 != 0 { outcode1 } else { outcode2 };

        let x;
        let y;

        /* One clip round
         * Since we use the full range of 32 bit ints, the proportion
         * computation has to be done in 64 bits to avoid horrible
         * results */
        if thisoutcode & 1 != 0 {
            // Clip the bottom
            y = clip_box.get_bottom();
            x = (*x1 as i64 + (*x2 - *x1) as i64 * (y - *y1) as i64 / (*y2 - *y1) as i64) as i32;
        } else if thisoutcode & 2 != 0 {
            // Clip the top
            y = clip_box.get_y();
            x = (*x1 as i64 + (*x2 - *x1) as i64 * (y - *y1) as i64 / (*y2 - *y1) as i64) as i32;
        } else if thisoutcode & 8 != 0 {
            // Clip the right
            x = clip_box.get_right();
            y = (*y1 as i64 + (*y2 - *y1) as i64 * (x - *x1) as i64 / (*x2 - *x1) as i64) as i32;
        } else {
            // if( thisoutcode & 4 ), obviously, clip the left
            x = clip_box.get_x();
            y = (*y1 as i64 + (*y2 - *y1) as i64 * (x - *x1) as i64 / (*x2 - *x1) as i64) as i32;
        }

        // Put the result back and update the boundary code
        // No ambiguity, otherwise it would have been a fast reject
        if thisoutcode == outcode1 {
            *x1 = x;
            *y1 = y;
            outcode1 = clip_out_code(clip_box, *x1, *y1);
        } else {
            *x2 = x;
            *y2 = y;
            outcode2 = clip_out_code(clip_box, *x2, *y2);
        }
    }

    false
}

/// `KIGEOM::BoxHitTest( const VECTOR2I&, const BOX2I&, int )`
pub fn box_hit_test_point(hitter: Vector2I, hittee: &Box2I, accuracy: i32) -> bool {
    let hittee = hittee.get_inflated(accuracy);
    hittee.contains(hitter)
}

/// `KIGEOM::BoxHitTest( const BOX2I&, const BOX2I&, bool, int )`
pub fn box_hit_test_box(
    hitter: &Box2I,
    hittee: &Box2I,
    hittee_contained: bool,
    accuracy: i32,
) -> bool {
    let hitter = hitter.get_inflated(accuracy);

    if hittee_contained {
        hitter.contains_box(hittee)
    } else {
        hitter.intersects(hittee)
    }
}
