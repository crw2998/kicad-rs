//! Ported from `libs/kimath/src/geometry/convex_hull.cpp`.
//!
//! Andrew's monotone chain 2D convex hull algorithm.

use crate::eda_angle::EdaAngle;
use crate::shape_poly_set::ShapePolySet;
use crate::trigo::rotate_point;
use crate::vector2d::Vector2I;

/// 2D cross product of OA and OB vectors.
fn cross_product(o: Vector2I, a: Vector2I, b: Vector2I) -> i64 {
    (a.x - o.x) as i64 * (b.y - o.y) as i64 - (a.y - o.y) as i64 * (b.x - o.x) as i64
}

/// `BuildConvexHull( aResult, aPoly )`: fills `result` with a list of points on
/// the convex hull in counter-clockwise order.
pub fn build_convex_hull(result: &mut Vec<Vector2I>, poly: &[Vector2I]) {
    let mut poly = poly.to_vec();
    let point_count = poly.len();

    if point_count < 2 {
        // Should not happen, but who knows
        return;
    }

    // Sort points lexicographically
    poly.sort_by_key(|a| (a.x, a.y));

    let mut k = 0usize;

    result.clear();
    result.resize(2 * point_count, Vector2I::default());

    // Build lower hull
    for p in poly.iter().take(point_count) {
        while k >= 2 && cross_product(result[k - 2], result[k - 1], *p) <= 0 {
            k -= 1;
        }
        result[k] = *p;
        k += 1;
    }

    // Build upper hull
    let t = k + 1;
    for ii in (0..point_count - 1).rev() {
        while k >= t && cross_product(result[k - 2], result[k - 1], poly[ii]) <= 0 {
            k -= 1;
        }
        result[k] = poly[ii];
        k += 1;
    }

    // The last point in the list is the same as the first one; remove it
    if k > 1 && result[0] == result[k - 1] {
        k -= 1;
    }

    result.truncate(k);
}

/// `BuildConvexHull( aResult, const SHAPE_POLY_SET& )`
pub fn build_convex_hull_of_polyset(result: &mut Vec<Vector2I>, polygons: &ShapePolySet) {
    build_convex_hull_of_polyset_at(result, polygons, Vector2I::new(0, 0), EdaAngle::default());
}

/// `BuildConvexHull( aResult, const SHAPE_POLY_SET&, aPosition, aRotation )`
pub fn build_convex_hull_of_polyset_at(
    result: &mut Vec<Vector2I>,
    polygons: &ShapePolySet,
    position: Vector2I,
    rotation: EdaAngle,
) {
    // Build the convex hull of the SHAPE_POLY_SET
    let mut buf: Vec<Vector2I> = Vec::new();

    for cnt in 0..polygons.outline_count() {
        let poly = polygons.outline(cnt);

        for ii in 0..poly.point_count() {
            buf.push(poly.cpoint(ii));
        }
    }

    build_convex_hull(result, &buf);

    // Move and rotate the points according to aPosition and aRotation
    for pt in result.iter_mut() {
        rotate_point(pt, rotation);
        *pt += position;
    }
}
