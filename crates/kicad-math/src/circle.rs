//! Ported from `libs/kimath/include/geometry/circle.h` and
//! `libs/kimath/src/geometry/circle.cpp`.

use crate::eda_angle::EdaAngle;
use crate::seg::Seg;
use crate::shape::MIN_PRECISION_IU;
use crate::trigo::{calc_arc_mid, rotate_point};
use crate::util::kiround_i64;
use crate::vector2d::{Vector2D, Vector2I, Vector2L};

/// `CIRCLE`
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Circle {
    pub radius: i32,
    pub center: Vector2I,
}

impl Circle {
    /// `CIRCLE( const VECTOR2I& aCenter, int aRadius )`
    pub fn new(center: Vector2I, radius: i32) -> Self {
        Circle { center, radius }
    }

    /// `ConstructFromTanTanPt`: construct this circle such that it is tangent to
    /// the given (infinite) lines and passes through the given point — the fillet
    /// solution.
    ///
    /// NOTE(kicad parity): on unsolvable input the C++ fires `wxCHECK` and returns
    /// the partial result; we do the same minus the assertion.
    pub fn construct_from_tan_tan_pt(&mut self, line_a: &Seg, line_b: &Seg, p: Vector2I) -> &mut Self {
        let furthest_from = |intersect: Vector2I, pt1: Vector2I, pt2: Vector2I| -> Vector2I {
            if (pt1 - intersect).euclidean_norm() > (pt2 - intersect).euclidean_norm() {
                pt1
            } else {
                pt2
            }
        };

        let closest_to = |intersect: Vector2I, pt1: Vector2I, pt2: Vector2I| -> Vector2I {
            if (pt1 - intersect).euclidean_norm() <= (pt2 - intersect).euclidean_norm() {
                pt1
            } else {
                pt2
            }
        };

        let anglebisector;

        if line_a.approx_parallel(line_b, 1) {
            // Special case, no intersection point between the two lines
            // The center will be in the line equidistant between the two given lines
            // The radius will be half the distance between the two lines
            // The possible centers can be found by intersection

            let perpendicular_a_to_b = Seg::new(line_a.a, line_b.line_project(line_a.a));
            let mid_pt = perpendicular_a_to_b.center();
            self.radius = (mid_pt - line_a.a).euclidean_norm();

            anglebisector = line_a.parallel_seg(mid_pt);

            self.center = p; // use this circle as a construction to find the actual centers
            let possible_centers = self.intersect_line(&anglebisector);

            let (Some(first), Some(last)) = (possible_centers.first(), possible_centers.last())
            else {
                return self; // No solutions exist!
            };

            // For the special case of the two segments being parallel, we will
            // return the solution whose center is closest to line_a.A
            self.center = closest_to(line_a.a, *first, *last);
        } else {
            // General case, using homothety.
            // All circles inscribed in the same angle are homothetic with center at
            // the intersection.  In this code, the prefix "h" denotes "the
            // homothetic image"
            let Some(intersect_point) = line_a.intersect_lines(line_b) else {
                return self; // Lines do not intersect but are not parallel?
            };

            if p == intersect_point {
                // Special case: The point is at the intersection of the two lines
                self.center = p;
                self.radius = 0;
                return self;
            }

            // Calculate bisector
            let line_a_pt = furthest_from(intersect_point, line_a.a, line_a.b);
            let line_b_pt = furthest_from(intersect_point, line_b.a, line_b.b);
            let bisector_pt = calc_arc_mid(line_a_pt, line_b_pt, intersect_point, true);

            anglebisector = Seg::new(intersect_point, bisector_pt);

            // Create an arbitrary circle that is tangent to both lines
            let mut h_solution = Circle::new(anglebisector.line_project(p), 0);
            h_solution.radius = line_a.line_distance(h_solution.center, false);

            // Find the homothetic image of aP in the construction circle (hSolution)
            let through_p = Seg::new(intersect_point, p);
            let h_projections = h_solution.intersect_line(&through_p);

            let (Some(first), Some(last)) = (h_projections.first(), h_projections.last()) else {
                return self; // No solutions exist!
            };

            // We want to create a fillet, so the projection of homothetic projection
            // of aP should be the one closest to the intersection
            let h_selected = closest_to(intersect_point, *first, *last);

            let h_tan_line_a = line_a.line_project(h_solution.center);
            let h_tan_line_b = line_b.line_project(h_solution.center);

            // To minimise errors, use the furthest away tangent point from aP
            if (h_tan_line_a - p).squared_euclidean_norm()
                > (h_tan_line_b - p).squared_euclidean_norm()
            {
                // Find the tangent at line A by homothetic inversion
                let h_t = Seg::new(h_tan_line_a, h_selected);
                let Some(act_tan_a) = h_t.parallel_seg(p).intersect_lines(line_a) else {
                    return self; // No solutions exist!
                };

                // Find circle center by perpendicular intersection with the angle bisector
                let perpendicular_to_tan_a = line_a.perpendicular_seg(act_tan_a);
                let Some(act_center) = perpendicular_to_tan_a.intersect_lines(&anglebisector)
                else {
                    return self; // No solutions exist!
                };

                self.center = act_center;
                self.radius = line_a.line_distance(self.center, false);
            } else {
                // Find the tangent at line B by inversion
                let h_t = Seg::new(h_tan_line_b, h_selected);
                let Some(act_tan_b) = h_t.parallel_seg(p).intersect_lines(line_b) else {
                    return self; // No solutions exist!
                };

                // Find circle center by perpendicular intersection with the angle bisector
                let perpendicular_to_tan_b = line_b.perpendicular_seg(act_tan_b);
                let Some(act_center) = perpendicular_to_tan_b.intersect_lines(&anglebisector)
                else {
                    return self; // No solutions exist!
                };

                self.center = act_center;
                self.radius = line_b.line_distance(self.center, false);
            }
        }

        self
    }

    /// `Contains( const VECTOR2I& aP ) const`: true if `aP` is on the
    /// circumference within `SHAPE::MIN_PRECISION_IU`.
    pub fn contains(&self, p: Vector2I) -> bool {
        let distance = (Vector2L::from(p) - Vector2L::from(self.center)).euclidean_norm();

        distance <= self.radius as i64 + MIN_PRECISION_IU as i64
            && distance >= self.radius as i64 - MIN_PRECISION_IU as i64
    }

    /// The *non-const* C++ `Contains` overload: true if `aP` is strictly inside.
    ///
    /// NOTE(kicad parity): the C++ has two `Contains` overloads differing only in
    /// constness and semantics; this is the interior test.
    pub fn contains_inside(&self, p: Vector2I) -> bool {
        (p - self.center).euclidean_norm() < self.radius
    }

    /// `NearestPoint( const VECTOR2I& aP )`
    pub fn nearest_point(&self, p: Vector2I) -> Vector2I {
        let mut vec = p - self.center;

        // Handle special case where aP is equal to this circle's center
        if vec.x == 0 && vec.y == 0 {
            vec.x = 1; // Arbitrary, to ensure the return value is always on the circumference
        }

        vec.resize(self.radius) + self.center
    }

    /// `NearestPoint( const VECTOR2D& aP )`
    pub fn nearest_point_d(&self, p: Vector2D) -> Vector2D {
        let mut vec = p - Vector2D::from(self.center);

        // Handle special case where aP is equal to this circle's center
        if vec.x == 0.0 && vec.y == 0.0 {
            vec.x = 1.0;
        }

        vec.resize(self.radius as f64) + Vector2D::from(self.center)
    }

    /// `FurthestPoint( const VECTOR2I& aP )`
    pub fn furthest_point(&self, p: Vector2I) -> Vector2I {
        let mut vec = self.center - p;

        if vec.x == 0 && vec.y == 0 {
            vec.x = 1;
        }

        vec.resize(self.radius) + self.center
    }

    /// `FurthestPoint( const VECTOR2D& aP )`
    pub fn furthest_point_d(&self, p: Vector2D) -> Vector2D {
        let mut vec = Vector2D::from(self.center) - p;

        if vec.x == 0.0 && vec.y == 0.0 {
            vec.x = 1.0;
        }

        vec.resize(self.radius as f64) + Vector2D::from(self.center)
    }

    /// `Intersect( const CIRCLE& aCircle )`: 0, 1 (tangent) or 2 intersection
    /// points.
    pub fn intersect_circle(&self, circle: &Circle) -> Vec<Vector2I> {
        // From https://mathworld.wolfram.com/Circle-CircleIntersection.html
        let mut retval = Vec::new();

        let vec_c_to_c = Vector2L::from(circle.center) - Vector2L::from(self.center);
        let d = vec_c_to_c.euclidean_norm();
        let r1 = self.radius as i64;
        let r2 = circle.radius as i64;

        if d > (r1 + r2) || d < (r1 - r2).abs() {
            return retval; // circles do not intersect
        }

        if d == 0 {
            return retval; // circles are co-centered. Don't return intersection points
        }

        // Equation (3)
        let x = ((d * d) + (r1 * r1) - (r2 * r2)) / (2 * d);
        let r1sq_minus_xsq = (r1 * r1) - (x * x);

        if r1sq_minus_xsq < 0 {
            return retval; // circles do not intersect
        }

        // Equation (4)
        let y = kiround_i64((r1sq_minus_xsq as f64).sqrt());

        // Now correct back to original coordinates
        let rot_angle = EdaAngle::from_vector(vec_c_to_c);
        let mut solution1 = Vector2L::new(x, y).to_v2i_clamped();
        rotate_point(&mut solution1, -rot_angle);
        solution1 += self.center;
        retval.push(solution1);

        if y != 0 {
            let mut solution2 = Vector2L::new(x, -y).to_v2i_clamped();
            rotate_point(&mut solution2, -rot_angle);
            solution2 += self.center;
            retval.push(solution2);
        }

        retval
    }

    /// `Intersect( const SEG& aSeg )`: intersections within the segment bounds.
    pub fn intersect_seg(&self, seg: &Seg) -> Vec<Vector2I> {
        let mut retval = Vec::new();

        for intersection in self.intersect_line(seg) {
            if seg.contains_point(intersection) {
                retval.push(intersection);
            }
        }

        retval
    }

    /// `IntersectLine( const SEG& aLine )`: intersections with the infinite line.
    pub fn intersect_line(&self, line: &Seg) -> Vec<Vector2I> {
        let mut retval = Vec::new();

        // Let O be the center of this circle, 1 and 2 the intersection points of
        // the line and M be the center of the chord connecting points 1 and 2.
        //
        // M is O projected perpendicularly to the line since a chord is always
        // perpendicular to the radius.
        //
        // M1 = M2 = sqrt( Radius^2 - OM^2 )

        let m = line.line_project(self.center); // O projected perpendicularly to the line
        let om_dist = (Vector2L::from(m) - Vector2L::from(self.center)).euclidean_norm();

        if om_dist > self.radius as i64 + MIN_PRECISION_IU as i64 {
            return retval; // does not intersect
        } else if om_dist >= self.radius as i64 - MIN_PRECISION_IU as i64 {
            retval.push(m);
            return retval; // tangent
        }

        let radius_squared = self.radius as i64 * self.radius as i64;
        let om_dist_squared = om_dist * om_dist;

        let m_to_1_dist = ((radius_squared - om_dist_squared) as f64).sqrt() as i32;

        let m_to_1_vec = (line.b - line.a).resize(m_to_1_dist);
        let m_to_2_vec = -m_to_1_vec;

        retval.push(m_to_1_vec + m);
        retval.push(m_to_2_vec + m);

        retval
    }
}
