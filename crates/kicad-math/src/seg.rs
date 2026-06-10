//! Ported from `libs/kimath/include/geometry/seg.h` and
//! `libs/kimath/src/geometry/seg.cpp`.
//!
//! All intermediate products use `ecoord` = `i64` (with `i128` inside `rescale`),
//! mirroring the overflow-safe integer math of the C++.

use crate::eda_angle::EdaAngle;
use crate::util::{isqrt_i64, kiround_i64, rescale_i32, rescale_i64, sign};
use crate::vector2d::{Vector2I, Vector2L, kiround_xy};

/// `SEG::ecoord`
pub type Ecoord = i64;

/// `SEG`
#[derive(Copy, Clone, Debug)]
pub struct Seg {
    /// Start point (`SEG::A`).
    pub a: Vector2I,
    /// End point (`SEG::B`).
    pub b: Vector2I,
    /// index within the parent shape
    index: i32,
}

impl Default for Seg {
    fn default() -> Self {
        Seg {
            a: Vector2I::default(),
            b: Vector2I::default(),
            index: -1,
        }
    }
}

impl PartialEq for Seg {
    fn eq(&self, other: &Self) -> bool {
        self.a == other.a && self.b == other.b
    }
}

impl Seg {
    /// `SEG( const VECTOR2I& aA, const VECTOR2I& aB )`
    pub fn new(a: Vector2I, b: Vector2I) -> Self {
        Seg { a, b, index: -1 }
    }

    /// `SEG( int aX1, int aY1, int aX2, int aY2 )`
    pub fn from_coords(x1: i32, y1: i32, x2: i32, y2: i32) -> Self {
        Seg::new(Vector2I::new(x1, y1), Vector2I::new(x2, y2))
    }

    /// `SEG( const VECTOR2I& aA, const VECTOR2I& aB, int aIndex )`
    pub fn with_index(a: Vector2I, b: Vector2I, index: i32) -> Self {
        Seg { a, b, index }
    }

    /// `SEG::Square( int a )`
    pub fn square(a: i32) -> Ecoord {
        a as i64 * a as i64
    }

    /// `Index()`
    pub fn index(&self) -> i32 {
        self.index
    }

    /// `LineProject( aP )`: perpendicular projection of `aP` onto the line through
    /// A and B.
    pub fn line_project(&self, p: Vector2I) -> Vector2I {
        let d = Vector2L::from(self.b) - Vector2L::from(self.a);
        let l_squared = d.dot(d);

        if l_squared == 0 {
            return self.a;
        }

        let t = d.dot(Vector2L::from(p) - Vector2L::from(self.a));

        let xp = rescale_i64(t, d.x, l_squared);
        let yp = rescale_i64(t, d.y, l_squared);

        Vector2L::new(self.a.x as i64 + xp, self.a.y as i64 + yp).to_v2i_clamped()
    }

    /// `Side( aP )`: which side of the directed line A->B the point lies on.
    /// < 0: left, 0: on the line, > 0: right.
    pub fn side(&self, p: Vector2I) -> i32 {
        let det = (self.b - self.a).cross(p - self.a);

        if det < 0 {
            -1
        } else if det > 0 {
            1
        } else {
            0
        }
    }

    /// `LineDistance( aP, aDetermineSide )`: distance from `aP` to the infinite
    /// line; if `determine_side` the sign indicates the side (negative = left).
    pub fn line_distance(&self, p: Vector2I, determine_side: bool) -> i32 {
        let pp = self.a.y as i64 - self.b.y as i64;
        let q = self.b.x as i64 - self.a.x as i64;
        let r = -pp * self.a.x as i64 - q * self.a.y as i64;
        let l = pp * pp + q * q;
        let det = pp * p.x as i64 + q * p.y as i64 + r;
        let mut dist_sq: Ecoord = 0;

        if l > 0 {
            dist_sq = rescale_i64(det, det, l);
        }

        let dist = isqrt_i64(dist_sq);

        if determine_side {
            (sign(det) as i64 * dist) as i32
        } else {
            dist.abs() as i32
        }
    }

    /// `Angle( const SEG& aOther )`: smallest angle between the two segments.
    pub fn angle(&self, other: &Seg) -> EdaAngle {
        let this_angle = EdaAngle::from_vector(self.a - self.b).normalize180();
        let other_angle = EdaAngle::from_vector(other.a - other.b).normalize180();

        (this_angle - other_angle).normalize180().abs()
    }

    /// `NearestPoint( const VECTOR2I& aP )`: closest point on this segment to `aP`.
    pub fn nearest_point(&self, p: Vector2I) -> Vector2I {
        let d = Vector2L::new(
            self.b.x as i64 - self.a.x as i64,
            self.b.y as i64 - self.a.y as i64,
        );

        let l_squared = d.x * d.x + d.y * d.y;

        if l_squared == 0 {
            return self.a;
        }

        let pa = Vector2L::new(p.x as i64 - self.a.x as i64, p.y as i64 - self.a.y as i64);

        let t = d.dot(pa);

        if t < 0 {
            return self.a;
        } else if t > l_squared {
            return self.b;
        }

        let xp = rescale_i64(t, d.x, l_squared);
        let yp = rescale_i64(t, d.y, l_squared);

        Vector2L::new(self.a.x as i64 + xp, self.a.y as i64 + yp).to_v2i_clamped()
    }

    /// `NearestPoint( const SEG& aSeg )`: point on this segment closest to any
    /// point of `aSeg`.
    pub fn nearest_point_seg(&self, seg: &Seg) -> Vector2I {
        if let Some(p) = self.intersect(seg, false, false) {
            return p;
        }

        let pts_origin = [
            seg.nearest_point(self.a),
            seg.nearest_point(self.b),
            self.nearest_point(seg.a),
            self.nearest_point(seg.b),
        ];

        let pts_out = [self.a, self.b, pts_origin[2], pts_origin[3]];

        let pts_dist = [
            (pts_origin[0] - self.a).squared_euclidean_norm(),
            (pts_origin[1] - self.b).squared_euclidean_norm(),
            (pts_origin[2] - seg.a).squared_euclidean_norm(),
            (pts_origin[3] - seg.b).squared_euclidean_norm(),
        ];

        let mut min_i = 0;

        for i in 0..4 {
            if pts_dist[i] < pts_dist[min_i] {
                min_i = i;
            }
        }

        pts_out[min_i]
    }

    /// `NearestPoints( const SEG&, ... )`: closest points between this segment and
    /// `aSeg`, returning `(point_on_self, point_on_seg, squared_distance)`.
    pub fn nearest_points(&self, seg: &Seg) -> (Vector2I, Vector2I, i64) {
        if let Some(p) = self.intersect(seg, false, false) {
            return (p, p, 0);
        }

        let pts_origin = [
            seg.nearest_point(self.a),
            seg.nearest_point(self.b),
            self.nearest_point(seg.a),
            self.nearest_point(seg.b),
        ];

        let pts_a_out = [self.a, self.b, pts_origin[2], pts_origin[3]];
        let pts_b_out = [pts_origin[0], pts_origin[1], seg.a, seg.b];

        let pts_dist = [
            (pts_origin[0] - self.a).squared_euclidean_norm(),
            (pts_origin[1] - self.b).squared_euclidean_norm(),
            (pts_origin[2] - seg.a).squared_euclidean_norm(),
            (pts_origin[3] - seg.b).squared_euclidean_norm(),
        ];

        let mut min_i = 0;

        for i in 0..4 {
            if pts_dist[i] < pts_dist[min_i] {
                min_i = i;
            }
        }

        (pts_a_out[min_i], pts_b_out[min_i], pts_dist[min_i])
    }

    /// `ReflectPoint( aP )`: reflect a point using this segment as axis.
    pub fn reflect_point(&self, p: Vector2I) -> Vector2I {
        let d = self.b - self.a;
        let l_squared = d.dot(d);
        let t = d.dot(p - self.a);

        let c = if l_squared == 0 {
            Vector2L::from(p)
        } else {
            Vector2L::new(
                self.a.x as i64 + rescale_i64(t, d.x as i64, l_squared),
                self.a.y as i64 + rescale_i64(t, d.y as i64, l_squared),
            )
        };

        Vector2L::new(2 * c.x - p.x as i64, 2 * c.y - p.y as i64).to_v2i_clamped()
    }

    /// `checkCollinearOverlap` from seg.cpp.
    fn check_collinear_overlap(
        &self,
        seg: &Seg,
        use_x_axis: bool,
        ignore_endpoints: bool,
        pt: Option<&mut Vector2I>,
    ) -> bool {
        // Extract coordinates based on the chosen axis
        let (seg1_start, seg1_end, seg2_start, seg2_end, coord1_start, coord1_end);

        if use_x_axis {
            seg1_start = self.a.x;
            seg1_end = self.b.x;
            seg2_start = seg.a.x;
            seg2_end = seg.b.x;
            coord1_start = self.a.y;
            coord1_end = self.b.y;
        } else {
            seg1_start = self.a.y;
            seg1_end = self.b.y;
            seg2_start = seg.a.y;
            seg2_end = seg.b.y;
            coord1_start = self.a.x;
            coord1_end = self.b.x;
        }

        // Find segment ranges on the projection axis
        let seg1_min = seg1_start.min(seg1_end);
        let seg1_max = seg1_start.max(seg1_end);
        let seg2_min = seg2_start.min(seg2_end);
        let seg2_max = seg2_start.max(seg2_end);

        // Check for overlap
        let overlaps = seg1_max >= seg2_min && seg2_max >= seg1_min;
        if !overlaps {
            return false;
        }

        // Check if intersection is only at endpoints when ignore_endpoints is true
        if ignore_endpoints {
            // Calculate overlap region
            let overlap_start = seg1_min.max(seg2_min);
            let overlap_end = seg1_max.min(seg2_max);

            // If overlap region has zero length, segments only touch at endpoint
            if overlap_start == overlap_end {
                // Check if the touch point corresponds to actual segment endpoints
                let mut is_endpoint_touch = false;

                if (overlap_start == seg1_min || overlap_start == seg1_max)
                    && (overlap_start == seg2_min || overlap_start == seg2_max)
                {
                    is_endpoint_touch = true;
                }

                if is_endpoint_touch {
                    return false; // Ignore endpoint-only intersection
                }
            }
        }

        // Calculate intersection point if requested
        if let Some(pt) = pt {
            // Find midpoint of overlap region
            let overlap_start = seg1_min.max(seg2_min);
            let overlap_end = seg1_max.min(seg2_max);
            let intersection_proj = (overlap_start + overlap_end) / 2;

            // Calculate corresponding coordinate on the other axis
            let intersection_other = if seg1_end != seg1_start {
                // Use this segment's line equation to find other coordinate
                coord1_start.wrapping_add(rescale_i32(
                    intersection_proj - seg1_start,
                    coord1_end - coord1_start,
                    seg1_end - seg1_start,
                ))
            } else {
                // Degenerate segment (point) or perpendicular to projection axis
                coord1_start
            };

            // Set result based on projection axis
            if use_x_axis {
                *pt = Vector2I::new(intersection_proj, intersection_other);
            } else {
                *pt = Vector2I::new(intersection_other, intersection_proj);
            }
        }

        true
    }

    /// `intersects` (internal) from seg.cpp.
    fn intersects_impl(
        &self,
        seg: &Seg,
        ignore_endpoints: bool,
        lines: bool,
        pt: Option<&mut Vector2I>,
    ) -> bool {
        // Quick rejection: check if segment bounding boxes overlap
        // (Skip for line mode since infinite lines can intersect anywhere)
        if !lines {
            let this_min_x = self.a.x.min(self.b.x);
            let this_max_x = self.a.x.max(self.b.x);
            let this_min_y = self.a.y.min(self.b.y);
            let this_max_y = self.a.y.max(self.b.y);

            let other_min_x = seg.a.x.min(seg.b.x);
            let other_max_x = seg.a.x.max(seg.b.x);
            let other_min_y = seg.a.y.min(seg.b.y);
            let other_max_y = seg.a.y.max(seg.b.y);

            if this_max_x < other_min_x
                || other_max_x < this_min_x
                || this_max_y < other_min_y
                || other_max_y < this_min_y
            {
                return false;
            }
        }

        // Calculate direction vectors and offset vector.
        // Using parametric form: P1 = A + t*dir1, P2 = seg.A + s*dir2
        let dir1 = Vector2L::from(self.b) - Vector2L::from(self.a); // direction vector e
        let dir2 = Vector2L::from(seg.b) - Vector2L::from(seg.a); // direction vector f
        let offset = Vector2L::from(seg.a) - Vector2L::from(self.a); // offset vector ac
        let determinant = dir2.cross(dir1);

        // Handle parallel/collinear case
        if determinant == 0 {
            // Check if lines are collinear (not just parallel) using cross product
            let collinear_test = dir1.cross(offset);

            if collinear_test != 0 {
                return false; // Parallel but not collinear
            }

            // Lines are collinear - for infinite lines, they always intersect
            if lines {
                if let Some(pt) = pt {
                    // If seg is degenerate (point), use its start point
                    if seg.a == seg.b {
                        *pt = seg.a;
                    } else if self.a == self.b {
                        // If this segment is degenerate (point), use its start point
                        *pt = self.a;
                    } else {
                        let midpoint = (self.a + seg.a) / 2.0;
                        *pt = midpoint;
                    }
                }
                return true;
            }

            // For segments, check overlap using the axis with larger coordinate range
            let use_x_axis = dir1.x.abs() >= dir1.y.abs();
            return self.check_collinear_overlap(seg, use_x_axis, ignore_endpoints, pt);
        }

        // param2_num = f x ac (parameter for second segment: s = p/d)
        // param1_num = e x ac (parameter for first segment: t = q/d)
        let param2_num = dir2.cross(offset);
        let param1_num = dir1.cross(offset);

        // For segments (not infinite lines), check if intersection is within both segments
        if !lines {
            // Parameters must be in [0,1] for intersection within segments
            if determinant > 0 {
                // d > 0: check 0 <= q <= d and 0 <= p <= d
                if param1_num < 0
                    || param1_num > determinant
                    || param2_num < 0
                    || param2_num > determinant
                {
                    return false;
                }
            } else {
                // d < 0: check d <= q <= 0 and d <= p <= 0
                if param1_num > 0
                    || param1_num < determinant
                    || param2_num > 0
                    || param2_num < determinant
                {
                    return false;
                }
            }

            // Optionally exclude endpoint intersections (when segments share vertices)
            if ignore_endpoints
                && (param1_num == 0 || param1_num == determinant)
                && (param2_num == 0 || param2_num == determinant)
            {
                return false;
            }
        }

        if let Some(pt) = pt {
            // Use parametric equation: intersection = seg.A + (q/d) * f
            let scaled_dir2 = Vector2L::new(
                rescale_i64(param1_num, dir2.x, determinant),
                rescale_i64(param1_num, dir2.y, determinant),
            );
            let result = Vector2L::from(seg.a) + scaled_dir2;

            // Verify result fits in coordinate type range
            let max_coord = i32::MAX as i64;
            let min_coord = i32::MIN as i64;

            if result.x > max_coord
                || result.x < min_coord
                || result.y > max_coord
                || result.y < min_coord
            {
                return false; // Intersection exists but coordinates overflow
            }

            *pt = Vector2I::new(result.x as i32, result.y as i32);
        }

        true
    }

    /// `Intersects( const SEG& aSeg )`
    pub fn intersects(&self, seg: &Seg) -> bool {
        self.intersects_impl(seg, false, false, None)
    }

    /// `Intersect( aSeg, aIgnoreEndpoints, aLines )`
    pub fn intersect(&self, seg: &Seg, ignore_endpoints: bool, lines: bool) -> Option<Vector2I> {
        let mut ip = Vector2I::default();

        if self.intersects_impl(seg, ignore_endpoints, lines, Some(&mut ip)) {
            Some(ip)
        } else {
            None
        }
    }

    /// `IntersectLines( aSeg )`: intersection of the infinite lines through the
    /// segments.
    pub fn intersect_lines(&self, seg: &Seg) -> Option<Vector2I> {
        self.intersect(seg, false, true)
    }

    /// `IntersectsLine( aSlope, aOffset, aIntersection )`: intersection with the
    /// line `y = slope * x + offset`.
    pub fn intersects_line(&self, slope: f64, offset: f64) -> Option<Vector2I> {
        let seg_a = Vector2L::from(self.a);
        let seg_b = Vector2L::from(self.b);
        let seg_dir = seg_b - seg_a;

        // Handle vertical segment case
        if seg_dir.x == 0 {
            // Vertical segment: x = A.x, find y on the line
            let intersect_y = slope * self.a.x as f64 + offset;
            let intersect_y_int = crate::util::kiround_i32(intersect_y);

            // Check if intersection is within segment's y-range
            let seg_min_y = self.a.y.min(self.b.y);
            let seg_max_y = self.a.y.max(self.b.y);

            if intersect_y_int >= seg_min_y && intersect_y_int <= seg_max_y {
                return Some(Vector2I::new(self.a.x, intersect_y_int));
            }
            return None;
        }

        let line_dir = Vector2L::new(1000, (slope * 1000.0) as i64);
        let cross_product = seg_dir.cross(line_dir);

        if cross_product == 0 {
            // Parallel lines - check if segment lies on the line
            let expected_y = slope * self.a.x as f64 + offset;
            let diff = (self.a.y as f64 - expected_y).abs();

            if diff < 0.5 {
                // Collinear: segment lies on the line, return midpoint
                return Some((self.a + self.b) / 2.0);
            }

            return None; // Parallel but not collinear
        }

        // Find intersection using parametric equations
        let numerator = slope * seg_a.x as f64 + offset - seg_a.y as f64;
        let denominator = seg_dir.y as f64 - slope * seg_dir.x as f64;

        let t = numerator / denominator;

        // Check if intersection is within segment bounds
        if (0.0..=1.0).contains(&t) {
            return Some(kiround_xy(
                seg_a.x as f64 + t * seg_dir.x as f64,
                seg_a.y as f64 + t * seg_dir.y as f64,
            ));
        }

        None
    }

    /// `PerpendicularSeg( aP )`
    pub fn perpendicular_seg(&self, p: Vector2I) -> Seg {
        let slope = self.b - self.a;
        let end_point = slope.perpendicular() + p;

        Seg::new(p, end_point)
    }

    /// `ParallelSeg( aP )`
    pub fn parallel_seg(&self, p: Vector2I) -> Seg {
        let slope = self.b - self.a;
        let end_point = slope + p;

        Seg::new(p, end_point)
    }

    /// `Collide( aSeg, aClearance, aActual )`
    pub fn collide(&self, seg: &Seg, clearance: i32, actual: Option<&mut i32>) -> bool {
        // Handle negative clearance
        if clearance < 0 {
            if let Some(actual) = actual {
                *actual = 0;
            }

            return false;
        }

        // Handle zero-length segments (points) specially.
        if self.a == self.b {
            let dist = seg.distance(self.a);

            if let Some(actual) = actual {
                *actual = dist;
            }

            return dist == 0 || dist < clearance;
        }

        if seg.a == seg.b {
            let dist = self.distance(seg.a);

            if let Some(actual) = actual {
                *actual = dist;
            }

            return dist == 0 || dist < clearance;
        }

        // Check for exact intersection first
        if self.intersects_impl(seg, false, false, None) {
            if let Some(actual) = actual {
                *actual = 0;
            }

            return true;
        }

        let clearance_sq = clearance as i64 * clearance as i64;
        let mut min_dist_sq = i64::MAX;

        // There are 4 points to check: start and end of this segment, and
        // start and end of the other segment.
        for dist in [
            self.squared_distance(seg.a),
            self.squared_distance(seg.b),
            seg.squared_distance(self.a),
            seg.squared_distance(self.b),
        ] {
            if dist == 0 {
                if let Some(actual) = actual {
                    *actual = 0;
                }

                return true;
            }

            min_dist_sq = min_dist_sq.min(dist);
        }

        if let Some(actual) = actual {
            *actual = isqrt_i64(min_dist_sq) as i32;
        }

        min_dist_sq < clearance_sq
    }

    /// `SquaredDistance( const SEG& aSeg )`
    pub fn squared_distance_seg(&self, seg: &Seg) -> Ecoord {
        // Handle zero-length segments (points) specially.
        if self.a == self.b {
            return seg.squared_distance(self.a);
        }

        if seg.a == seg.b {
            return self.squared_distance(seg.a);
        }

        if self.intersects(seg) {
            return 0;
        }

        let pts = [
            seg.nearest_point(self.a) - self.a,
            seg.nearest_point(self.b) - self.b,
            self.nearest_point(seg.a) - seg.a,
            self.nearest_point(seg.b) - seg.b,
        ];

        let mut m = i64::MAX;

        for pt in pts {
            m = m.min(pt.squared_euclidean_norm());
        }

        m
    }

    /// `Distance( const SEG& aSeg )`
    pub fn distance_seg(&self, seg: &Seg) -> i32 {
        isqrt_i64(self.squared_distance_seg(seg)) as i32
    }

    /// `SquaredDistance( const VECTOR2I& aP )`: integer-exact squared distance to a
    /// point.
    pub fn squared_distance(&self, p: Vector2I) -> Ecoord {
        let ab = Vector2L::new(
            self.b.x as i64 - self.a.x as i64,
            self.b.y as i64 - self.a.y as i64,
        );
        let ap = Vector2L::new(p.x as i64 - self.a.x as i64, p.y as i64 - self.a.y as i64);

        let e = ap.dot(ab);

        if e <= 0 {
            return ap.squared_euclidean_norm();
        }

        let f = ab.squared_euclidean_norm();

        if e >= f {
            let bp = Vector2L::new(p.x as i64 - self.b.x as i64, p.y as i64 - self.b.y as i64);

            return bp.dot(bp);
        }

        let g = ap.squared_euclidean_norm() as f64 - (e as f64 * e as f64) / f as f64;

        // The only way g can be negative is if there was a rounding error since
        // e is the projection of aP onto ab and therefore cannot be greater than
        // the length of ap and f is guaranteed to be greater than e, meaning
        // e * e / f cannot be greater than ap.SquaredEuclideanNorm()
        if g < 0.0 || g > i64::MAX as f64 {
            return 0;
        }

        kiround_i64(g)
    }

    /// `Distance( const VECTOR2I& aP )`
    pub fn distance(&self, p: Vector2I) -> i32 {
        isqrt_i64(self.squared_distance(p)) as i32
    }

    /// `CanonicalCoefs`: returns `(qA, qB, qC)`.
    pub fn canonical_coefs(&self) -> (Ecoord, Ecoord, Ecoord) {
        let qa = self.a.y as i64 - self.b.y as i64;
        let qb = self.b.x as i64 - self.a.x as i64;
        let qc = -qa * self.a.x as i64 - qb * self.a.y as i64;
        (qa, qb, qc)
    }

    /// `Collinear( aSeg )`
    pub fn collinear(&self, seg: &Seg) -> bool {
        let (qa, qb, qc) = self.canonical_coefs();

        let d1 = (seg.a.x as i64 * qa + seg.a.y as i64 * qb + qc).abs();
        let d2 = (seg.b.x as i64 * qa + seg.b.y as i64 * qb + qc).abs();

        d1 <= 1 && d2 <= 1
    }

    /// `mutualDistanceSquared` from seg.cpp.
    fn mutual_distance_squared(&self, seg: &Seg) -> Option<(Ecoord, Ecoord)> {
        let mut a = *self;
        let mut b = *seg;

        if a.squared_length() < b.squared_length() {
            std::mem::swap(&mut a, &mut b);
        }

        let p = a.a.y as i64 - a.b.y as i64;
        let q = a.b.x as i64 - a.a.x as i64;
        let r = -p * a.a.x as i64 - q * a.a.y as i64;

        let l = p * p + q * q;

        if l == 0 {
            return None;
        }

        let det1 = p * b.a.x as i64 + q * b.a.y as i64 + r;
        let det2 = p * b.b.x as i64 + q * b.b.y as i64 + r;

        let dsq1 = rescale_i64(det1, det1, l);
        let dsq2 = rescale_i64(det2, det2, l);

        Some((sign(det1) as i64 * dsq1, sign(det2) as i64 * dsq2))
    }

    /// `ApproxCollinear( aSeg, aDistanceThreshold )`
    pub fn approx_collinear(&self, seg: &Seg, distance_threshold: i32) -> bool {
        let threshold_squared = Seg::square(distance_threshold);

        let Some((d1_sq, d2_sq)) = self.mutual_distance_squared(seg) else {
            return false;
        };

        d1_sq.abs() <= threshold_squared && d2_sq.abs() <= threshold_squared
    }

    /// `ApproxParallel( aSeg, aDistanceThreshold )`
    pub fn approx_parallel(&self, seg: &Seg, distance_threshold: i32) -> bool {
        let threshold_squared = Seg::square(distance_threshold);

        let Some((d1_sq, d2_sq)) = self.mutual_distance_squared(seg) else {
            return false;
        };

        (d1_sq - d2_sq).abs() <= threshold_squared
    }

    /// `ApproxPerpendicular( aSeg )`
    pub fn approx_perpendicular(&self, seg: &Seg) -> bool {
        let perp = self.perpendicular_seg(self.a);

        seg.approx_parallel(&perp, 1)
    }

    /// `Overlaps( aSeg )`
    pub fn overlaps(&self, seg: &Seg) -> bool {
        if seg.a == seg.b {
            // single point corner case
            if self.a == seg.a || self.b == seg.a {
                return false;
            }

            return self.contains_point(seg.a);
        }

        if !self.collinear(seg) {
            return false;
        }

        if self.contains_point(seg.a) || self.contains_point(seg.b) {
            return true;
        }

        if seg.contains_point(self.a) || seg.contains_point(self.b) {
            return true;
        }

        false
    }

    /// `Contains( const SEG& aSeg )`
    pub fn contains_seg(&self, seg: &Seg) -> bool {
        if seg.a == seg.b {
            // single point corner case
            return self.contains_point(seg.a);
        }

        if !self.collinear(seg) {
            return false;
        }

        self.contains_point(seg.a) && self.contains_point(seg.b)
    }

    /// `Contains( const VECTOR2I& aP )`
    pub fn contains_point(&self, p: Vector2I) -> bool {
        self.squared_distance(p) <= 3
    }

    /// `Length()`
    pub fn length(&self) -> i32 {
        (self.a - self.b).euclidean_norm()
    }

    /// `SquaredLength()`
    pub fn squared_length(&self) -> Ecoord {
        (self.a - self.b).squared_euclidean_norm()
    }

    /// `TCoef( aP )`
    pub fn t_coef(&self, p: Vector2I) -> Ecoord {
        let d = self.b - self.a;
        d.dot(p - self.a)
    }

    /// `Reverse()`
    pub fn reverse(&mut self) {
        std::mem::swap(&mut self.a, &mut self.b);
    }

    /// `Reversed()`
    pub fn reversed(&self) -> Seg {
        Seg::new(self.b, self.a)
    }

    /// `Center()`
    pub fn center(&self) -> Vector2I {
        self.a + (self.b - self.a) / 2.0
    }
}

impl std::fmt::Display for Seg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[ {} - {} ]", self.a, self.b)
    }
}
