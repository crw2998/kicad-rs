//! Ported from `libs/kimath/include/geometry/shape_arc.h` and
//! `libs/kimath/src/geometry/shape_arc.cpp`.
//!
//! The arc is stored as start/mid/end points (plus width); center, radius and
//! bounding box are cached values recomputed by `update_values()` exactly like the
//! C++.  `ConvertToPolyline` returns a plain point list here; the shapes layer can
//! wrap it into a `SHAPE_LINE_CHAIN`.

use crate::box2::Box2I;
use crate::circle::Circle;
use crate::eda_angle::{ANGLE_0, ANGLE_90, ANGLE_360, EdaAngle};
use crate::geometry_utils::{circle_to_end_segment_delta_radius, get_arc_to_segment_count};
use crate::seg::Seg;
use crate::shape::{Shape, ShapeType};
use crate::shape_circle::ShapeCircle;
use crate::trigo::{
    calc_arc_center, calc_arc_center_from_angle, rotate_point_about, rotate_point_d_about,
};
use crate::util::kiround_i32;
use crate::vector2d::{Vector2D, Vector2I, Vector2L, kiround_v2d, kiround_xy};

/// `FLIP_DIRECTION` from `core/mirror.h`.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum FlipDirection {
    /// Flip left to right (around the Y axis)
    LeftRight,
    /// Flip top to bottom (around the X axis)
    TopBottom,
}

/// `ARC_HIGH_DEF` from `base_units.h`: 0.005 mm in PCB internal units (nm).
pub const ARC_HIGH_DEF: i32 = 5000;
/// `ARC_LOW_DEF` from `base_units.h`: 0.02 mm in PCB internal units (nm).
pub const ARC_LOW_DEF: i32 = 20000;

/// `SHAPE_ARC`
#[derive(Clone, Debug)]
pub struct ShapeArc {
    start: Vector2I,
    mid: Vector2I,
    end: Vector2I,
    width: i32,

    bbox: Box2I,       // Calculated value
    center: Vector2I,  // Calculated value
    radius: f64,       // Calculated value
}

impl Default for ShapeArc {
    /// `SHAPE_ARC()`
    fn default() -> Self {
        ShapeArc {
            start: Vector2I::default(),
            mid: Vector2I::default(),
            end: Vector2I::default(),
            width: 0,
            bbox: Box2I::default(),
            center: Vector2I::default(),
            radius: 0.0,
        }
    }
}

impl PartialEq for ShapeArc {
    /// `operator==`: compares only the defining geometry, not the cached values.
    fn eq(&self, other: &Self) -> bool {
        self.start == other.start
            && self.end == other.end
            && self.mid == other.mid
            && self.width == other.width
    }
}

impl ShapeArc {
    /// `SHAPE_ARC( const VECTOR2I& aArcCenter, const VECTOR2I& aArcStartPoint,
    /// const EDA_ANGLE& aCenterAngle, int aWidth )`
    pub fn from_center_start_angle(
        arc_center: Vector2I,
        arc_start_point: Vector2I,
        center_angle: EdaAngle,
        width: i32,
    ) -> Self {
        let mut arc = ShapeArc {
            width,
            start: arc_start_point,
            ..ShapeArc::default()
        };

        let mut mid = Vector2D::from(arc_start_point);
        let mut end = Vector2D::from(arc_start_point);
        let center = Vector2D::from(arc_center);

        rotate_point_d_about(&mut mid, center, -(center_angle / 2.0));
        rotate_point_d_about(&mut end, center, -center_angle);

        arc.mid = kiround_v2d(mid);
        arc.end = kiround_v2d(end);

        arc.update_values();
        arc
    }

    /// `SHAPE_ARC( const VECTOR2I& aArcStart, const VECTOR2I& aArcMid,
    /// const VECTOR2I& aArcEnd, int aWidth )`
    pub fn from_three_points(
        arc_start: Vector2I,
        arc_mid: Vector2I,
        arc_end: Vector2I,
        width: i32,
    ) -> Self {
        let mut arc = ShapeArc {
            start: arc_start,
            mid: arc_mid,
            end: arc_end,
            width,
            ..ShapeArc::default()
        };

        arc.update_values();
        arc
    }

    /// `SHAPE_ARC( const SEG& aSegmentA, const SEG& aSegmentB, int aRadius, int aWidth )`:
    /// arc tangent to two segments with a given radius.
    pub fn from_two_segments(segment_a: &Seg, segment_b: &Seg, radius: i32, width: i32) -> Self {
        let mut arc = ShapeArc {
            width,
            ..ShapeArc::default()
        };

        let p = segment_a.intersect(segment_b, true, true);
        let p = if segment_a.length() == 0 || segment_b.length() == 0 {
            None
        } else {
            p
        };

        if p.is_none() {
            // NOTE(kicad parity): the C++ asserts in debug here ("The input segments
            // do not intersect or one is zero length.").
            // Make a 180 degree arc around aSegmentA in case we end up here in release
            arc.start = segment_a.a;
            arc.end = segment_a.b;
            arc.mid = arc.start;

            let arc_center = segment_a.center();
            rotate_point_about(&mut arc.mid, arc_center, ANGLE_90); // mid point at 90 degrees
        } else {
            let p = p.unwrap_or_default();
            let mut p_to_a = segment_a.b - p;
            let mut p_to_b = segment_b.b - p;

            if p_to_a.euclidean_norm() == 0 {
                p_to_a = segment_a.a - p;
            }

            if p_to_b.euclidean_norm() == 0 {
                p_to_b = segment_b.a - p;
            }

            let p_to_a_angle = EdaAngle::from_vector(p_to_a);
            let p_to_b_angle = EdaAngle::from_vector(p_to_b);

            let alpha = (p_to_a_angle - p_to_b_angle).normalize180();

            let dist_pc = radius as f64 / (alpha.as_radians() / 2.0).sin().abs();
            let ang_pc = p_to_a_angle - alpha / 2.0;

            let arc_center = Vector2I::new(
                p.x.wrapping_add(kiround_i32(dist_pc * ang_pc.cos())),
                p.y.wrapping_add(kiround_i32(dist_pc * ang_pc.sin())),
            );

            // The end points of the arc are the orthogonal projected lines from the
            // line segments to the center of the arc
            arc.start = segment_a.line_project(arc_center);
            arc.end = segment_b.line_project(arc_center);

            // The mid point is rotated start point around center, half the angle of
            // the arc.
            let start_vector = arc.start - arc_center;
            let end_vector = arc.end - arc_center;

            let start_angle = EdaAngle::from_vector(start_vector);
            let end_angle = EdaAngle::from_vector(end_vector);
            let mid_point_rot_angle = (start_angle - end_angle).normalize180() / 2.0;

            arc.mid = arc.start;
            rotate_point_about(&mut arc.mid, arc_center, mid_point_rot_angle);
        }

        arc.update_values();
        arc
    }

    /// `ConstructFromStartEndAngle`
    pub fn construct_from_start_end_angle(
        &mut self,
        start: Vector2I,
        end: Vector2I,
        angle: EdaAngle,
        width: f64,
    ) -> &mut Self {
        self.start = start;
        self.mid = start;
        self.end = end;
        // NOTE(kicad parity): aWidth is a double truncated into the int member.
        self.width = width as i32;

        // NOTE(kicad parity): the double center is narrowed to VECTOR2I by the
        // casting constructor (clamp + truncate, no rounding).
        let center = calc_arc_center_from_angle(Vector2D::from(start), Vector2D::from(end), angle)
            .to_v2i_cast();

        rotate_point_about(&mut self.mid, center, -(angle / 2.0));

        self.update_values();

        self
    }

    /// `ConstructFromStartEndCenter`
    pub fn construct_from_start_end_center(
        &mut self,
        start: Vector2I,
        end: Vector2I,
        center: Vector2I,
        clockwise: bool,
        _width: f64,
    ) -> &mut Self {
        // NOTE(kicad parity): the C++ never assigns aWidth to m_width in this
        // constructor; the parameter is ignored.
        let start_line = start - center;
        let end_line = end - center;

        let start_angle = EdaAngle::from_vector(start_line).normalize();
        let end_angle = EdaAngle::from_vector(end_line).normalize();

        let mut angle = end_angle - start_angle;

        if clockwise {
            angle = angle.normalize() - ANGLE_360;
        } else {
            angle = angle.normalize();
        }

        self.start = start;
        self.end = end;
        self.mid = start;

        rotate_point_about(&mut self.mid, center, -(angle / 2.0));

        self.update_values();

        self
    }

    /// `GetP0()`
    pub fn get_p0(&self) -> Vector2I {
        self.start
    }

    /// `GetP1()`
    pub fn get_p1(&self) -> Vector2I {
        self.end
    }

    /// `GetArcMid()`
    pub fn get_arc_mid(&self) -> Vector2I {
        self.mid
    }

    /// `GetStart()`
    pub fn get_start(&self) -> Vector2I {
        self.start
    }

    /// `GetEnd()`
    pub fn get_end(&self) -> Vector2I {
        self.end
    }

    /// `GetCenter()` (cached value computed by `CalcArcCenter`).
    pub fn get_center(&self) -> Vector2I {
        self.center
    }

    /// `GetRadius()` (cached value).
    pub fn get_radius(&self) -> f64 {
        self.radius
    }

    pub fn set_width(&mut self, width: i32) {
        self.width = width;
    }

    pub fn get_width(&self) -> i32 {
        self.width
    }

    /// `GetChord()`
    pub fn get_chord(&self) -> Seg {
        Seg::new(self.start, self.end)
    }

    /// `DefaultAccuracyForPCB()`
    pub fn default_accuracy_for_pcb() -> i32 {
        ARC_HIGH_DEF
    }

    /// `IsEffectiveLine()`: true if the arc is degenerate enough to be a line.
    pub fn is_effective_line(&self) -> bool {
        let v1 = Seg::new(self.start, self.mid);
        let v2 = Seg::new(self.mid, self.end);

        v1.approx_collinear(&v2, 1) && (v1.b - v1.a).dot(v2.b - v2.a) > 0
    }

    /// `IsCCW()`: true if the arc is counter-clockwise.
    pub fn is_ccw(&self) -> bool {
        let mid = Vector2L::from(self.mid);
        let v1 = Vector2L::from(self.end) - mid;
        let v2 = Vector2L::from(self.start) - mid;

        v1.cross(v2) > 0
    }

    pub fn is_clockwise(&self) -> bool {
        !self.is_ccw()
    }

    /// `update_values()`: recompute the cached center, radius and bounding box.
    fn update_values(&mut self) {
        self.center = calc_arc_center(self.start, self.mid, self.end);
        self.radius = (Vector2D::from(self.start) - Vector2D::from(self.center))
            .squared_euclidean_norm()
            .sqrt();

        // Put start, mid, and end points in the point list
        let mut points = vec![self.start, self.mid, self.end];

        let mut start_angle = self.get_start_angle();
        let mut end_angle = start_angle + self.get_central_angle();

        // we always count quadrants clockwise (increasing angle)
        if start_angle > end_angle {
            std::mem::swap(&mut start_angle, &mut end_angle);
        }

        let quad_angle_start = (start_angle.as_degrees() / 90.0).ceil() as i32;
        let quad_angle_end = (end_angle.as_degrees() / 90.0).floor() as i32;

        // very large radius means the arc is similar to a segment
        // so do not try to add more points, center cannot be handled
        // Very large is here > INT_MAX/2
        if self.radius < i32::MAX as f64 / 2.0 {
            let radius = kiround_i32(self.radius);

            // count through quadrants included in arc
            for quad_angle in quad_angle_start..=quad_angle_end {
                let mut quad_pt = self.center;

                match quad_angle % 4 {
                    0 => quad_pt += Vector2I::new(radius, 0),
                    1 | -3 => quad_pt += Vector2I::new(0, radius),
                    2 | -2 => quad_pt += Vector2I::new(-radius, 0),
                    3 | -1 => quad_pt += Vector2I::new(0, -radius),
                    _ => unreachable!(),
                }

                points.push(quad_pt);
            }
        }

        self.bbox = Box2I::default();
        self.bbox.compute(&points);
    }

    /// `BBox( aClearance )`
    pub fn bbox(&self, clearance: i32) -> Box2I {
        let mut bbox = self.bbox;

        if self.width != 0 {
            bbox.inflate(kiround_i32(self.width as f64 / 2.0) + 1);
        }

        if clearance != 0 {
            bbox.inflate(clearance);
        }

        bbox
    }

    /// `NearestPoint( const VECTOR2I& aP )`
    pub fn nearest_point(&self, p: Vector2I) -> Vector2I {
        const S_EPSILON: i64 = 8;

        let full_circle = Circle::new(self.get_center(), self.get_radius() as i32);
        let nearest_pt = full_circle.nearest_point(p);

        if (nearest_pt - self.start).squared_euclidean_norm() <= S_EPSILON {
            return self.start;
        }

        if (nearest_pt - self.end).squared_euclidean_norm() <= S_EPSILON {
            return self.end;
        }

        if self.slice_contains_point(nearest_pt) {
            return nearest_pt;
        }

        if (p - self.start).squared_euclidean_norm() <= (p - self.end).squared_euclidean_norm() {
            self.start
        } else {
            self.end
        }
    }

    /// `Collide( const SEG& aSeg, int aClearance, int* aActual, VECTOR2I* aLocation )`
    pub fn collide_seg(
        &self,
        seg: &Seg,
        clearance: i32,
        mut actual: Option<&mut i32>,
        mut location: Option<&mut Vector2I>,
    ) -> bool {
        let center = self.get_center();
        let radius = Vector2D::from(center - self.start).euclidean_norm();

        // CIRCLE and SHAPE_CIRCLE store radius as int.  When the radius exceeds
        // representable range, fall back to segment-based candidate generation to
        // avoid integer overflow.
        if radius >= i32::MAX as f64 / 2.0 {
            let arc_seg1 = Seg::new(self.start, self.mid);
            let arc_seg2 = Seg::new(self.mid, self.end);

            let candidate_pts = [
                seg.nearest_point(self.start),
                seg.nearest_point(self.mid),
                seg.nearest_point(self.end),
                arc_seg1.nearest_point(seg.a),
                arc_seg1.nearest_point(seg.b),
                arc_seg2.nearest_point(seg.a),
                arc_seg2.nearest_point(seg.b),
                seg.a,
                seg.b,
            ];

            let mut any_collides = false;

            for candidate in candidate_pts {
                let collides = self.collide_point(
                    candidate,
                    clearance,
                    actual.as_deref_mut(),
                    location.as_deref_mut(),
                );
                any_collides |= collides;

                if collides && actual.as_deref().is_none_or(|a| *a == 0) {
                    return true;
                }
            }

            return any_collides;
        }

        // NOTE(kicad parity): the double radius is implicitly truncated to int by
        // the SHAPE_CIRCLE constructor.
        let circle = ShapeCircle::new(center, radius as i32);
        let clearance_sq = Seg::square(clearance);

        // Circle or at least an arc with less space remaining than the clearance
        if self.get_central_angle().as_degrees() > 180.0
            && (self.start - self.end).squared_euclidean_norm() < clearance_sq
        {
            let a_dist_sq = (seg.a - center).squared_euclidean_norm();
            let b_dist_sq = (seg.b - center).squared_euclidean_norm();
            let radius_sq = Seg::square((radius - clearance as f64) as i32);

            if a_dist_sq < radius_sq && b_dist_sq < radius_sq {
                return false;
            }

            return circle.collide_seg(seg, clearance, actual, location);
        }

        // Possible points of the collision are:
        // 1. Intersection of the segment with the full circle
        // 2. Closest point on the segment to the center of the circle
        // 3. Closest point on the segment to the end points of the arc
        // 4. End points of the segment
        let mut candidate_pts = circle.get_circle().intersect_seg(seg);

        candidate_pts.push(seg.nearest_point(center));
        candidate_pts.push(seg.nearest_point(self.start));
        candidate_pts.push(seg.nearest_point(self.end));
        candidate_pts.push(seg.a);
        candidate_pts.push(seg.b);

        let mut any_collides = false;

        for candidate in candidate_pts {
            let collides = self.collide_point(
                candidate,
                clearance,
                actual.as_deref_mut(),
                location.as_deref_mut(),
            );
            any_collides |= collides;

            if collides && actual.as_deref().is_none_or(|a| *a == 0) {
                return true;
            }
        }

        any_collides
    }

    /// `Collide( const VECTOR2I& aP, int aClearance, int* aActual, VECTOR2I* aLocation )`:
    /// point-on-arc collision.
    pub fn collide_point(
        &self,
        p: Vector2I,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool {
        let min_dist = clearance + self.width / 2;
        let bbox = self.bbox(min_dist);

        // Fast check using bounding box:
        if !bbox.contains(p) {
            return false;
        }

        let center = Vector2L::from(self.get_center());
        let radius = Vector2D::from(center - Vector2L::from(self.start)).euclidean_norm();

        // CIRCLE stores radius as int.  When the radius exceeds representable range
        // the arc is nearly straight, so approximate it as two segments through the
        // midpoint.
        if radius >= i32::MAX as f64 / 2.0 {
            let seg1 = Seg::new(self.start, self.mid);
            let seg2 = Seg::new(self.mid, self.end);
            let dist1 = seg1.distance(p);
            let dist2 = seg2.distance(p);
            let dist = dist1.min(dist2);

            if dist <= min_dist {
                if let Some(actual) = actual {
                    *actual = 0.max(dist - self.width / 2);
                }

                if let Some(location) = location {
                    *location = if dist1 <= dist2 {
                        seg1.nearest_point(p)
                    } else {
                        seg2.nearest_point(p)
                    };
                }

                return true;
            }

            return false;
        }

        // NOTE(kicad parity): VECTOR2L center narrows to VECTOR2I (clamped) and
        // the double radius truncates to int in the CIRCLE constructor.
        let full_circle = Circle::new(center.to_v2i_clamped(), radius as i32);
        let mut nearest_pt = full_circle.nearest_point_d(Vector2D::from(p));
        let mut dist = kiround_i32(nearest_pt.distance(Vector2D::from(p)));
        let angle_to_pt = EdaAngle::from_vector(p - full_circle.center); // Angle from center to the point

        if dist == 0 {
            // Be sure to keep the sqrt of the squared distance instead of allowing a
            // EuclideanNorm because this truncates the distance to an integer before
            // subtracting
            dist = kiround_i32(
                radius
                    - ((Vector2L::from(p) - center).squared_euclidean_norm() as f64).sqrt(),
            );
            let np = center + Vector2L::new(radius as i32 as i64, 0);
            nearest_pt = Vector2D::from(np);
            rotate_point_d_about(&mut nearest_pt, Vector2D::from(center), -angle_to_pt);
        }

        // If not a 360 degree arc, need to use arc angles to decide if point collides
        if self.start != self.end {
            let ccw = self.get_central_angle() > ANGLE_0;
            let rotated_pt_angle = (angle_to_pt.normalize() - self.get_start_angle()).normalize();
            let rotated_end_angle = (self.get_end_angle() - self.get_start_angle()).normalize();

            if (ccw && rotated_pt_angle > rotated_end_angle)
                || (!ccw && rotated_pt_angle < rotated_end_angle)
            {
                let dist_startpt = (p - self.start).euclidean_norm();
                let dist_endpt = (p - self.end).euclidean_norm();

                if dist_startpt < dist_endpt {
                    dist = dist_startpt;
                    nearest_pt = Vector2D::from(self.start);
                } else {
                    dist = dist_endpt;
                    nearest_pt = Vector2D::from(self.end);
                }
            }
        }

        if dist <= min_dist {
            if let Some(location) = location {
                *location = nearest_pt.to_v2i_cast();
            }

            if let Some(actual) = actual {
                *actual = 0.max(dist - self.width / 2);
            }

            return true;
        }

        false
    }

    /// `IntersectLine( const SEG& aSeg, ... )`: intersections of this arc with an
    /// infinite line.  Ignores arc width.
    pub fn intersect_line(&self, seg: &Seg) -> Vec<Vector2I> {
        if seg.a == seg.b {
            // One point does not define a line....
            return Vec::new();
        }

        if self.get_radius() >= i32::MAX as f64 / 2.0 {
            return Vec::new();
        }

        let circ = Circle::new(self.get_center(), self.get_radius() as i32);

        circ.intersect_line(seg)
            .into_iter()
            .filter(|p| self.slice_contains_point(*p))
            .collect()
    }

    /// `Intersect( const CIRCLE& aCircle, ... )`: intersections of this arc with a
    /// circle.  Ignores arc width.
    pub fn intersect_circle(&self, circle: &Circle) -> Vec<Vector2I> {
        if self.get_radius() >= i32::MAX as f64 / 2.0 {
            return Vec::new();
        }

        let thiscirc = Circle::new(self.get_center(), self.get_radius() as i32);

        thiscirc
            .intersect_circle(circle)
            .into_iter()
            .filter(|p| self.slice_contains_point(*p))
            .collect()
    }

    /// `Intersect( const SHAPE_ARC& aArc, ... )`: intersections of this arc with
    /// another arc.  Ignores arc width.
    pub fn intersect_arc(&self, arc: &ShapeArc) -> Vec<Vector2I> {
        if self.get_radius() >= i32::MAX as f64 / 2.0
            || arc.get_radius() >= i32::MAX as f64 / 2.0
        {
            return Vec::new();
        }

        let thiscirc = Circle::new(self.get_center(), self.get_radius() as i32);
        let othercirc = Circle::new(arc.get_center(), arc.get_radius() as i32);

        thiscirc
            .intersect_circle(&othercirc)
            .into_iter()
            .filter(|p| self.slice_contains_point(*p) && arc.slice_contains_point(*p))
            .collect()
    }

    /// `GetStartAngle()`: normalized to [0, 360).
    pub fn get_start_angle(&self) -> EdaAngle {
        let center = Vector2L::from(self.get_center());
        EdaAngle::from_vector(Vector2L::from(self.start) - center).normalize()
    }

    /// `GetEndAngle()`: normalized to [0, 360).
    pub fn get_end_angle(&self) -> EdaAngle {
        let center = Vector2L::from(self.get_center());
        EdaAngle::from_vector(Vector2L::from(self.end) - center).normalize()
    }

    /// `GetLength()`
    pub fn get_length(&self) -> f64 {
        let radius = self.get_radius();
        let included_angle = self.get_central_angle();

        (radius * included_angle.as_radians()).abs()
    }

    /// `GetCentralAngle()`: the "pie slice" angle, normalized between -360..360
    /// degrees.
    pub fn get_central_angle(&self) -> EdaAngle {
        // Arcs with same start and end points can be 0 deg or 360 deg arcs.
        // However, they are expected to be circles.
        // So return 360 degrees as central arc:
        if self.start == self.end {
            return ANGLE_360;
        }

        let center = Vector2L::from(self.get_center());
        let mut angle = EdaAngle::from_vector(Vector2L::from(self.end) - center)
            - EdaAngle::from_vector(Vector2L::from(self.start) - center);

        // Using only m_start and m_end arc points to calculate the central arc is
        // not enough: there are 2 arcs having the same center and end points.
        // Using the middle point is mandatory to know what arc is the right one.
        if self.is_ccw() {
            if angle < ANGLE_0 {
                angle += ANGLE_360;
            }
        } else if angle > ANGLE_0 {
            angle -= ANGLE_360;
        }

        angle
    }

    /// `ConvertToPolyline( aMaxError, aActualError )`: polygonize with the same
    /// max-error -> segment-count logic as the C++ (`GetArcToSegmentCount` /
    /// `CircleToEndSegmentDeltaRadius`).  Returns the polyline's points.
    pub fn convert_to_polyline(
        &self,
        max_error: i32,
        actual_error: Option<&mut i32>,
    ) -> Vec<Vector2I> {
        let mut rv = Vec::new();
        let mut r = self.get_radius();
        let sa = self.get_start_angle();
        let c = self.get_center();
        let ca = self.get_central_angle();

        let start_to_end = Seg::new(self.get_p0(), self.get_p1());
        let half_max_error = 1.0f64.max(max_error as f64 / 2.0);

        let mut n: i32;

        // To calculate the arc to segment count, use the external radius instead of
        // the radius: for an arc with small radius and large width, the difference
        // can be significant
        let external_radius = r + self.width as f64 / 2.0;
        let effective_error: f64;

        if external_radius < half_max_error
            || (start_to_end.distance(self.get_arc_mid()) as f64) < half_max_error
        {
            // Should be a very rare case.  In this case, the arc is approximated by
            // one segment, with an effective error between -aMaxError/2 and
            // +aMaxError/2, as expected.
            n = 0;
            effective_error = external_radius;
        } else {
            n = get_arc_to_segment_count(external_radius as i32, max_error, ca);

            // Recalculate the effective error of approximation, that can be < aMaxError
            let seg360 = (n as f64 * 360.0 / ca.as_degrees().abs()) as i32;
            effective_error =
                circle_to_end_segment_delta_radius(external_radius as i32, seg360) as f64;
        }

        // Split the error on either side of the arc.  Since we want the start and
        // end points to be exactly on the arc, the first and last segments need to
        // be shorter to stay within the error band (since segments normally start
        // 1/2 the error band outside the arc).
        r += effective_error / 2.0;
        n *= 2;

        rv.push(self.start);

        let mut i = 1;

        while i < n {
            let mut a = sa;

            if n != 0 {
                a += (ca * i as f64) / n as f64;
            }

            let x = c.x as f64 + r * a.cos();
            let y = c.y as f64 + r * a.sin();

            rv.push(kiround_xy(x, y));

            i += 2;
        }

        rv.push(self.end);

        if let Some(actual_error) = actual_error {
            *actual_error = kiround_i32(effective_error);
        }

        rv
    }

    /// `Move( const VECTOR2I& aVector )`
    pub fn move_by(&mut self, vector: Vector2I) {
        self.start += vector;
        self.end += vector;
        self.mid += vector;
        self.update_values();
    }

    /// `Rotate( const EDA_ANGLE& aAngle, const VECTOR2I& aCenter )`
    pub fn rotate(&mut self, angle: EdaAngle, center: Vector2I) {
        rotate_point_about(&mut self.start, center, angle);
        rotate_point_about(&mut self.end, center, angle);
        rotate_point_about(&mut self.mid, center, angle);

        self.update_values();
    }

    /// `Mirror( const VECTOR2I& aVector, FLIP_DIRECTION aFlipDirection )`
    pub fn mirror(&mut self, vector: Vector2I, flip_direction: FlipDirection) {
        if flip_direction == FlipDirection::LeftRight {
            self.start.x = self.start.x.wrapping_neg().wrapping_add(2 * vector.x);
            self.end.x = self.end.x.wrapping_neg().wrapping_add(2 * vector.x);
            self.mid.x = self.mid.x.wrapping_neg().wrapping_add(2 * vector.x);
        } else {
            self.start.y = self.start.y.wrapping_neg().wrapping_add(2 * vector.y);
            self.end.y = self.end.y.wrapping_neg().wrapping_add(2 * vector.y);
            self.mid.y = self.mid.y.wrapping_neg().wrapping_add(2 * vector.y);
        }

        self.update_values();
    }

    /// `Mirror( const SEG& axis )`
    pub fn mirror_axis(&mut self, axis: &Seg) {
        self.start = axis.reflect_point(self.start);
        self.end = axis.reflect_point(self.end);
        self.mid = axis.reflect_point(self.mid);

        self.update_values();
    }

    /// `Reverse()`
    pub fn reverse(&mut self) {
        std::mem::swap(&mut self.start, &mut self.end);
    }

    /// `Reversed()`
    pub fn reversed(&self) -> ShapeArc {
        ShapeArc::from_three_points(self.end, self.mid, self.start, self.width)
    }

    /// `NearestPoints( const SHAPE_CIRCLE&, ... )`: returns `(ptA, ptB, distSq)`.
    /// Ported from `shape_arc.cpp`.
    pub fn nearest_points_circle(&self, circle: &ShapeCircle) -> (Vector2I, Vector2I, i64) {
        if self.get_center() == circle.get_center()
            && self.get_radius() == circle.get_radius() as f64
        {
            return (self.get_p0(), self.get_p0(), 0);
        }

        let mut dist_sq = i64::MAX;
        let mut pt_a = Vector2I::default();
        let mut pt_b = Vector2I::default();

        let circle1 = Circle::new(self.get_center(), self.get_radius() as i32);
        let circle2 = circle.get_circle();
        let intersections = circle1.intersect_circle(&circle2);

        let mut found_zero = false;

        for pt in &intersections {
            if self.slice_contains_point(*pt) {
                pt_a = *pt;
                pt_b = *pt;
                dist_sq = 0;
                found_zero = true;
                break;
            }
        }

        if !found_zero {
            let pts = [
                self.start,
                self.end,
                circle1.nearest_point(circle.get_center()),
            ];

            for pt in pts {
                if self.slice_contains_point(pt) {
                    let nearest_pt2 = circle2.nearest_point(pt);
                    let d = pt.squared_distance(nearest_pt2);

                    if d < dist_sq {
                        dist_sq = d;
                        pt_a = pt;
                        pt_b = nearest_pt2;
                    }
                }
            }
        }

        // Adjust point A by half the arc width towards point B
        let dir = (pt_b - pt_a).resize(self.get_width() / 2);
        pt_a += dir;

        if dist_sq < Seg::square(self.get_width() / 2) {
            dist_sq = 0;
        } else {
            dist_sq = pt_a.squared_distance(pt_b);
        }

        (pt_a, pt_b, dist_sq)
    }

    /// `NearestPoints( const SEG&, ... )`: returns `(ptA, ptB, distSq)`.
    pub fn nearest_points_seg(&self, seg: &Seg) -> (Vector2I, Vector2I, i64) {
        let mut dist_sq = i64::MAX;
        let mut pt_a = Vector2I::default();
        let mut pt_b = Vector2I::default();

        let circle = Circle::new(self.get_center(), self.get_radius() as i32);

        // First check for intersections on the circle
        let intersections = circle.intersect_seg(seg);

        for pt in &intersections {
            if self.slice_contains_point(*pt) {
                return (*pt, *pt, 0);
            }
        }

        // Check the endpoints of the segment against the nearest point on the arc
        for pt in [seg.a, seg.b] {
            if self.slice_contains_point(pt) {
                let nearest_pt = circle.nearest_point(pt);
                let d = pt.squared_distance(nearest_pt);

                if d < dist_sq {
                    dist_sq = d;
                    pt_a = nearest_pt;
                    pt_b = pt;
                }
            }
        }

        // Check the endpoints of the arc against the nearest point on the segment
        for pt in [self.start, self.end] {
            let nearest_pt = seg.nearest_point(pt);
            let d = pt.squared_distance(nearest_pt);

            if d < dist_sq {
                dist_sq = d;
                pt_a = pt;
                pt_b = nearest_pt;
            }
        }

        // Check the closest points on the segment to the circle
        let seg_nearest_pt = seg.nearest_point(self.get_center());

        if self.slice_contains_point(seg_nearest_pt) {
            let circle_nearest_pt = circle.nearest_point(seg_nearest_pt);
            let d = seg_nearest_pt.squared_distance(circle_nearest_pt);

            if d < dist_sq {
                dist_sq = d;
                pt_a = seg_nearest_pt;
                pt_b = circle_nearest_pt;
            }
        }

        // Adjust point A by half the arc width towards point B
        let dir = (pt_b - pt_a).resize(self.get_width() / 2);
        pt_a += dir;

        if dist_sq < Seg::square(self.get_width() / 2) {
            dist_sq = 0;
        } else {
            dist_sq = pt_a.squared_distance(pt_b);
        }

        (pt_a, pt_b, dist_sq)
    }

    /// `NearestPoints( const SHAPE_ARC&, ... )`: returns `(ptA, ptB, distSq)`.
    pub fn nearest_points_arc(&self, arc: &ShapeArc) -> (Vector2I, Vector2I, i64) {
        let mut dist_sq = i64::MAX;
        let mut pt_a = Vector2I::default();
        let mut pt_b = Vector2I::default();

        let adjust_for_arc_widths =
            |pt_a: &mut Vector2I, pt_b: &mut Vector2I, dist_sq: &mut i64| {
                // Adjust point A by half the arc-width towards point B
                let dir = (*pt_b - *pt_a).resize(self.get_width() / 2);
                *pt_a += dir;

                // Adjust point B by half the other arc-width towards point A
                let dir = (*pt_a - *pt_b).resize(arc.get_width() / 2);
                *pt_b += dir;

                if *dist_sq < Seg::square(self.get_width() / 2 + arc.get_width() / 2) {
                    *dist_sq = 0;
                } else {
                    *dist_sq = pt_a.squared_distance(*pt_b);
                }
            };

        let center1 = self.get_center();
        let center2 = arc.get_center();

        // Centers aren't exact, so center_dist_sq won't be exact either
        let center_dist_sq = center1.squared_distance(center2);
        let center_epsilon =
            crate::util::kiround_i64(self.get_radius().min(arc.get_radius()) / 1000.0);
        let colocated = center_dist_sq < center_epsilon * center_epsilon;

        // Start by checking endpoints
        let pts1 = [self.start, self.end];
        let pts2 = [arc.get_p0(), arc.get_p1()];

        for pt1 in pts1 {
            for pt2 in pts2 {
                let d = pt1.squared_distance(pt2);

                if d < dist_sq {
                    dist_sq = d;
                    pt_a = pt1;
                    pt_b = pt2;

                    if dist_sq == 0 {
                        return (pt_a, pt_b, dist_sq);
                    }
                }
            }
        }

        for pt in pts1 {
            if arc.slice_contains_point(pt) {
                let circle = Circle::new(center2, arc.get_radius() as i32);
                pt_a = pt;
                pt_b = circle.nearest_point(pt);
                dist_sq = pt_a.squared_distance(pt_b);

                if colocated || dist_sq == 0 {
                    if dist_sq != 0 {
                        adjust_for_arc_widths(&mut pt_a, &mut pt_b, &mut dist_sq);
                    }

                    return (pt_a, pt_b, dist_sq);
                }
            }
        }

        for pt in pts2 {
            if self.slice_contains_point(pt) {
                let circle = Circle::new(center1, self.get_radius() as i32);
                pt_a = circle.nearest_point(pt);
                pt_b = pt;
                dist_sq = pt_a.squared_distance(pt_b);

                if colocated || dist_sq == 0 {
                    if dist_sq != 0 {
                        adjust_for_arc_widths(&mut pt_a, &mut pt_b, &mut dist_sq);
                    }

                    return (pt_a, pt_b, dist_sq);
                }
            }
        }

        // The remaining checks require the arcs to be on non-concentric circles
        if colocated {
            return (pt_a, pt_b, dist_sq);
        }

        let circle1 = Circle::new(center1, self.get_radius() as i32);
        let circle2 = Circle::new(center2, arc.get_radius() as i32);

        // First check for intersections on the circles
        let intersections = circle1.intersect_circle(&circle2);

        for pt in &intersections {
            if self.slice_contains_point(*pt) && arc.slice_contains_point(*pt) {
                return (*pt, *pt, 0);
            }
        }

        let r1 = self.get_radius();
        let r2 = arc.get_radius();
        let contained = (center_dist_sq as f64) < (r1 - r2) * (r1 - r2);

        let (pt1, pt2) = if contained && r1 > r2 {
            (
                circle1.nearest_point(center2),
                circle2.furthest_point(center1),
            )
        } else if contained {
            (
                circle1.furthest_point(center2),
                circle2.nearest_point(center1),
            )
        } else {
            (
                circle1.nearest_point(center2),
                circle2.nearest_point(center1),
            )
        };

        let pt1_in_slice = self.slice_contains_point(pt1);
        let pt2_in_slice = arc.slice_contains_point(pt2);

        if pt1_in_slice && pt2_in_slice {
            let d = pt1.squared_distance(pt2);

            if d < dist_sq {
                dist_sq = d;
                pt_a = pt1;
                pt_b = pt2;
            }

            adjust_for_arc_widths(&mut pt_a, &mut pt_b, &mut dist_sq);
            return (pt_a, pt_b, dist_sq);
        }

        // Check the endpoints of arc 1 against the nearest point on arc 2
        if pt2_in_slice {
            for pt in pts1 {
                let d = pt.squared_distance(pt2);

                if d < dist_sq {
                    dist_sq = d;
                    pt_a = pt;
                    pt_b = pt2;
                }
            }
        }

        // Check the endpoints of arc 2 against the nearest point on arc 1
        if pt1_in_slice {
            for pt in pts2 {
                let d = pt.squared_distance(pt1);

                if d < dist_sq {
                    dist_sq = d;
                    pt_a = pt1;
                    pt_b = pt;
                }
            }
        }

        adjust_for_arc_widths(&mut pt_a, &mut pt_b, &mut dist_sq);
        (pt_a, pt_b, dist_sq)
    }

    /// `sliceContainsPoint( const VECTOR2I& p )`: true if the angular slice of the
    /// arc contains the (assumed on-circle) point.
    fn slice_contains_point(&self, p: Vector2I) -> bool {
        let sa = self.get_start_angle().normalize();
        let ca = self.get_central_angle();
        let ea = sa + ca;

        let mut phi = EdaAngle::from_vector(p - self.get_center()); // Angle from center to the point
        phi = phi.normalize();

        if ca >= ANGLE_0 {
            while phi < sa {
                phi += ANGLE_360;
            }

            phi >= sa && phi <= ea
        } else {
            while phi > sa {
                phi -= ANGLE_360;
            }

            phi <= sa && phi >= ea
        }
    }
}

impl Shape for ShapeArc {
    fn shape_type(&self) -> ShapeType {
        ShapeType::Arc
    }

    fn bbox(&self, clearance: i32) -> Box2I {
        ShapeArc::bbox(self, clearance)
    }

    fn collide_seg(
        &self,
        seg: &Seg,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool {
        ShapeArc::collide_seg(self, seg, clearance, actual, location)
    }

    fn collide_point(
        &self,
        p: Vector2I,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool {
        ShapeArc::collide_point(self, p, clearance, actual, location)
    }

    fn is_solid(&self) -> bool {
        true
    }

    fn get_start(&self) -> Vector2I {
        self.start
    }

    fn get_end(&self) -> Vector2I {
        self.end
    }

    fn get_width(&self) -> i32 {
        self.width
    }
}

impl std::fmt::Display for ShapeArc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Arc( P0={} P1={} Mid={} Width={} )",
            self.start, self.end, self.mid, self.width
        )
    }
}
