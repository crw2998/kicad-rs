//! Ported from `libs/kimath/include/math/box2.h`.
//!
//! `BOX2<Vec>` stores an origin in the coordinate type and a *size in the extended
//! type* (`i64` for [`Box2I`]), which is what makes the i32 box's area/diagonal and
//! corner arithmetic overflow-safe.

use crate::eda_angle::EdaAngle;
use crate::trigo::{rotate_point_about, segment_intersects_segment};
use crate::vector2d::{VecCoord, Vector2, Vector2I, Vector2L, kiround_v2d};

fn pmax<T: PartialOrd>(a: T, b: T) -> T {
    if a < b { b } else { a }
}

fn pmin<T: PartialOrd>(a: T, b: T) -> T {
    if b < a { b } else { a }
}

fn pclamp<T: PartialOrd + Copy>(v: T, lo: T, hi: T) -> T {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

/// `BOX2<Vec>`
#[derive(Copy, Clone, Debug, Default)]
pub struct Box2<T: VecCoord> {
    pos: Vector2<T>,
    size: Vector2<T::Ext>,
    init: bool,
}

/// `BOX2I`
pub type Box2I = Box2<i32>;
/// `BOX2L`
pub type Box2L = Box2<i64>;
/// `BOX2D`
pub type Box2D = Box2<f64>;

/// `OPT_BOX2I`
pub type OptBox2I = Option<Box2I>;

impl<T: VecCoord> Box2<T> {
    /// `BOX2( const Vec& aPos, const SizeVec& aSize )`; normalizes like the C++.
    pub fn new(pos: Vector2<T>, size: Vector2<T::Ext>) -> Self {
        let mut b = Box2 {
            pos,
            size,
            init: true,
        };
        b.normalize();
        b
    }

    /// Convenience constructor taking the size in the coordinate type.
    pub fn from_pos_size(pos: Vector2<T>, size: Vector2<T>) -> Self {
        Box2::new(pos, Vector2::new(size.x.to_ext(), size.y.to_ext()))
    }

    /// `ByCorners`
    pub fn by_corners(corner1: Vector2<T>, corner2: Vector2<T>) -> Self {
        Box2::new(
            corner1,
            Vector2::new(
                corner2.x.to_ext().wsub(corner1.x.to_ext()),
                corner2.y.to_ext().wsub(corner1.y.to_ext()),
            ),
        )
    }

    /// `ByCenter`
    pub fn by_center(center: Vector2<T>, size: Vector2<T::Ext>) -> Self {
        let half = Vector2::new(size.x.half(), size.y.half());
        let pos = Vector2::new(
            T::from_ext_clamped(center.x.to_ext().wsub(half.x)),
            T::from_ext_clamped(center.y.to_ext().wsub(half.y)),
        );
        Box2::new(pos, size)
    }

    /// `SetMaximum()`
    pub fn set_maximum(&mut self) {
        if T::IS_INTEGER {
            // We want to be able to invert the box, so don't use lowest()
            self.pos.x = T::from_ext_clamped(T::COORD_MAX.to_ext().wneg());
            self.pos.y = self.pos.x;
            let max2 = T::COORD_MAX.to_ext().wadd(T::COORD_MAX.to_ext());
            self.size.x = max2;
            self.size.y = max2;
        } else {
            self.pos.x = T::from_f64_trunc(T::COORD_LOWEST.to_f64() / 2.0);
            self.pos.y = self.pos.x;
            self.size.x = T::COORD_MAX.to_ext();
            self.size.y = T::COORD_MAX.to_ext();
        }

        self.init = true;
    }

    /// `Centre()`
    pub fn centre(&self) -> Vector2<T> {
        Vector2::new(
            T::from_ext_clamped(self.pos.x.to_ext().wadd(self.size.x.half())),
            T::from_ext_clamped(self.pos.y.to_ext().wadd(self.size.y.half())),
        )
    }

    /// Alias `GetCenter()`.
    pub fn get_center(&self) -> Vector2<T> {
        self.centre()
    }

    /// `Compute( aPointList )`: bounding box of a point list.
    pub fn compute(&mut self, points: &[Vector2<T>]) {
        let Some(first) = points.first() else {
            return;
        };

        let mut vmin = *first;
        let mut vmax = *first;

        for p in points {
            vmin.x = pmin(vmin.x, p.x);
            vmin.y = pmin(vmin.y, p.y);
            vmax.x = pmax(vmax.x, p.x);
            vmax.y = pmax(vmax.y, p.y);
        }

        self.set_origin(vmin);
        self.set_size_vec(Vector2::new(
            vmax.x.to_ext().wsub(vmin.x.to_ext()),
            vmax.y.to_ext().wsub(vmin.y.to_ext()),
        ));
    }

    /// `Move( aMoveVector )`
    pub fn move_by(&mut self, move_vector: Vector2<T>) {
        self.pos += move_vector;
    }

    /// `Normalize()`: ensure width/height are positive.
    pub fn normalize(&mut self) -> &mut Self {
        if self.size.y < T::Ext::default() {
            self.size.y = self.size.y.wneg();
            self.pos.y = T::from_ext_clamped(self.pos.y.to_ext().wsub(self.size.y));
        }

        if self.size.x < T::Ext::default() {
            self.size.x = self.size.x.wneg();
            self.pos.x = T::from_ext_clamped(self.pos.x.to_ext().wsub(self.size.x));
        }

        self
    }

    fn normalized_copy(&self) -> Self {
        let mut b = *self;
        b.normalize();
        b
    }

    /// `Contains( const Vec& aPoint )`
    pub fn contains(&self, point: Vector2<T>) -> bool {
        let mut rel_pos = point - self.pos;
        // NOTE(kicad parity): the C++ narrows the extended size back to the
        // coordinate type here (`Vec size = m_Size`).
        let mut size = Vector2::new(
            T::from_ext_clamped(self.size.x),
            T::from_ext_clamped(self.size.y),
        );

        if size.x < T::default() {
            size.x = size.x.wneg();
            rel_pos.x = rel_pos.x.wadd(size.x);
        }

        if size.y < T::default() {
            size.y = size.y.wneg();
            rel_pos.y = rel_pos.y.wadd(size.y);
        }

        rel_pos.x >= T::default()
            && rel_pos.y >= T::default()
            && rel_pos.y <= size.y
            && rel_pos.x <= size.x
    }

    /// `Contains( x, y )`
    pub fn contains_xy(&self, x: T, y: T) -> bool {
        self.contains(Vector2::new(x, y))
    }

    /// `Contains( const BOX2& )`
    pub fn contains_box(&self, rect: &Box2<T>) -> bool {
        self.contains(rect.get_origin()) && self.contains(rect.get_end())
    }

    pub fn get_size(&self) -> Vector2<T::Ext> {
        self.size
    }
    pub fn get_x(&self) -> T {
        self.pos.x
    }
    pub fn get_y(&self) -> T {
        self.pos.y
    }
    pub fn get_origin(&self) -> Vector2<T> {
        self.pos
    }
    pub fn get_position(&self) -> Vector2<T> {
        self.pos
    }
    pub fn get_end(&self) -> Vector2<T> {
        Vector2::new(self.get_right(), self.get_bottom())
    }
    pub fn get_width(&self) -> T::Ext {
        self.size.x
    }
    pub fn get_height(&self) -> T::Ext {
        self.size.y
    }

    pub fn get_right(&self) -> T {
        T::from_ext_clamped(self.pos.x.to_ext().wadd(self.size.x))
    }

    pub fn get_bottom(&self) -> T {
        T::from_ext_clamped(self.pos.y.to_ext().wadd(self.size.y))
    }

    pub fn get_left(&self) -> T {
        self.get_x()
    }
    pub fn get_top(&self) -> T {
        self.get_y()
    }

    /// `GetSizeMax()`: the larger of width/height.
    ///
    /// NOTE(kicad parity): the C++ declares the return type as `int`, narrowing the
    /// extended size; we return the extended type instead.
    pub fn get_size_max(&self) -> T::Ext {
        if self.size.x > self.size.y {
            self.size.x
        } else {
            self.size.y
        }
    }

    pub fn set_origin(&mut self, pos: Vector2<T>) {
        self.pos = pos;
        self.init = true;
    }

    pub fn set_origin_xy(&mut self, x: T, y: T) {
        self.set_origin(Vector2::new(x, y));
    }

    pub fn set_size_vec(&mut self, size: Vector2<T::Ext>) {
        self.size = size;
        self.init = true;
    }

    pub fn set_size(&mut self, w: T::Ext, h: T::Ext) {
        self.set_size_vec(Vector2::new(w, h));
    }

    pub fn offset_xy(&mut self, dx: T, dy: T) {
        self.pos.x = self.pos.x.wadd(dx);
        self.pos.y = self.pos.y.wadd(dy);
    }

    pub fn offset(&mut self, offset: Vector2<T>) {
        self.offset_xy(offset.x, offset.y);
    }

    /// `GetWithOffset`
    pub fn get_with_offset(&self, move_vector: Vector2<T>) -> Self {
        let mut ret = *self;
        ret.move_by(move_vector);
        ret
    }

    pub fn set_x(&mut self, val: T) {
        self.set_origin(Vector2::new(val, self.pos.y));
    }
    pub fn set_y(&mut self, val: T) {
        self.set_origin(Vector2::new(self.pos.x, val));
    }
    pub fn set_width(&mut self, val: T::Ext) {
        self.set_size(val, self.size.y);
    }
    pub fn set_height(&mut self, val: T::Ext) {
        self.set_size(self.size.x, val);
    }

    /// `SetEnd( const Vec& pos )`
    pub fn set_end(&mut self, pos: Vector2<T>) {
        self.set_size_vec(Vector2::new(
            pos.x.to_ext().wsub(self.pos.x.to_ext()),
            pos.y.to_ext().wsub(self.pos.y.to_ext()),
        ));
    }

    pub fn set_end_xy(&mut self, x: T, y: T) {
        self.set_end(Vector2::new(x, y));
    }

    /// `Intersects( const BOX2& )`: true if the boxes share at least one point.
    pub fn intersects(&self, rect: &Box2<T>) -> bool {
        // this logic taken from wxWidgets' geometry.cpp file:
        let me = self.normalized_copy();
        let rect = rect.normalized_copy();

        let left = pmax(me.pos.x.to_ext(), rect.pos.x.to_ext());
        let right = pmin(
            me.pos.x.to_ext().wadd(me.size.x),
            rect.pos.x.to_ext().wadd(rect.size.x),
        );
        let top = pmax(me.pos.y.to_ext(), rect.pos.y.to_ext());
        let bottom = pmin(
            me.pos.y.to_ext().wadd(me.size.y),
            rect.pos.y.to_ext().wadd(rect.size.y),
        );

        left <= right && top <= bottom
    }

    /// `Intersect( const BOX2& )`: the common area (or an all-zero box).
    pub fn intersect(&self, rect: &Box2<T>) -> Self {
        let me = self.normalized_copy();
        let rect = rect.normalized_copy();

        let top_left = Vector2::new(pmax(me.pos.x, rect.pos.x), pmax(me.pos.y, rect.pos.y));
        let bottom_right_x = pmin(
            me.pos.x.to_ext().wadd(me.size.x),
            rect.pos.x.to_ext().wadd(rect.size.x),
        );
        let bottom_right_y = pmin(
            me.pos.y.to_ext().wadd(me.size.y),
            rect.pos.y.to_ext().wadd(rect.size.y),
        );
        // NOTE(kicad parity): C++ stores these ecoords into the coordinate-typed
        // `bottomRight` vector via implicit narrowing.
        let bottom_right = Vector2::new(
            T::from_ext_wrap(bottom_right_x),
            T::from_ext_wrap(bottom_right_y),
        );

        if top_left.x < bottom_right.x && top_left.y < bottom_right.y {
            Box2::new(
                top_left,
                Vector2::new(
                    bottom_right.x.to_ext().wsub(top_left.x.to_ext()),
                    bottom_right.y.to_ext().wsub(top_left.y.to_ext()),
                ),
            )
        } else {
            Box2::new(
                Vector2::new(T::default(), T::default()),
                Vector2::new(T::Ext::default(), T::Ext::default()),
            )
        }
    }

    /// `IntersectsCircle( aCenter, aRadius )`
    pub fn intersects_circle(&self, center: Vector2<T>, radius: i32) -> bool {
        if !self.init {
            return false;
        }

        let closest = self.nearest_point(center);

        let dx = center.x.to_f64() - closest.x.to_f64();
        let dy = center.y.to_f64() - closest.y.to_f64();

        let r = radius as f64;

        (dx * dx + dy * dy) <= (r * r)
    }

    /// `IntersectsCircleEdge( aCenter, aRadius, aWidth )`
    pub fn intersects_circle_edge(&self, center: Vector2<T>, radius: i32, width: i32) -> bool {
        if !self.init {
            return false;
        }

        // Test if the circle intersects at all
        if !self.intersects_circle(center, radius + width / 2) {
            return false;
        }

        let farpt = self.farthest_point_to(center);
        // Farthest point must be further than the inside of the line
        let fx = farpt.x.to_f64() - center.x.to_f64();
        let fy = farpt.y.to_f64() - center.y.to_f64();

        let r = radius as f64 - width as f64 / 2.0;

        (fx * fx + fy * fy) > (r * r)
    }

    /// `Format()`
    pub fn format(&self) -> String {
        format!(
            "( box corner {} w {} h {} )",
            self.pos.format(),
            self.size.x,
            self.size.y
        )
    }

    /// `Inflate( dx, dy )`: inflate (or deflate, for negative arguments) without
    /// letting a deflate eat more size than the box has.
    pub fn inflate_xy(&mut self, dx: T, dy: T) -> &mut Self {
        let dx = dx.to_ext();
        let dy = dy.to_ext();
        let zero = T::Ext::default();

        if self.size.x >= zero {
            if self.size.x < dx.mul2().wneg() {
                // Don't allow deflate to eat more width than we have,
                self.pos.x = T::from_ext_clamped(self.pos.x.to_ext().wadd(self.size.x.half()));
                self.size.x = zero;
            } else {
                // The inflate is valid.
                self.pos.x = T::from_ext_clamped(self.pos.x.to_ext().wsub(dx));
                self.size.x = self.size.x.wadd(dx.mul2());
            }
        } else {
            // size.x < 0:
            if self.size.x > dx.mul2() {
                // Don't allow deflate to eat more width than we have,
                self.pos.x = T::from_ext_clamped(self.pos.x.to_ext().wsub(self.size.x.half()));
                self.size.x = zero;
            } else {
                // The inflate is valid.
                self.pos.x = T::from_ext_clamped(self.pos.x.to_ext().wadd(dx));
                self.size.x = self.size.x.wsub(dx.mul2()); // size.x < 0: inflate when dx > 0
            }
        }

        if self.size.y >= zero {
            if self.size.y < dy.mul2().wneg() {
                // Don't allow deflate to eat more height than we have,
                self.pos.y = T::from_ext_clamped(self.pos.y.to_ext().wadd(self.size.y.half()));
                self.size.y = zero;
            } else {
                // The inflate is valid.
                self.pos.y = T::from_ext_clamped(self.pos.y.to_ext().wsub(dy));
                self.size.y = self.size.y.wadd(dy.mul2());
            }
        } else {
            // size.y < 0:
            if self.size.y > dy.mul2() {
                // Don't allow deflate to eat more height than we have,
                self.pos.y = T::from_ext_clamped(self.pos.y.to_ext().wsub(self.size.y.half()));
                self.size.y = zero;
            } else {
                // The inflate is valid.
                self.pos.y = T::from_ext_clamped(self.pos.y.to_ext().wadd(dy));
                self.size.y = self.size.y.wsub(dy.mul2()); // size.y < 0: inflate when dy > 0
            }
        }

        self
    }

    /// `Inflate( aDelta )`
    pub fn inflate(&mut self, delta: T) -> &mut Self {
        self.inflate_xy(delta, delta)
    }

    /// `GetInflated( aDx, aDy )`
    #[must_use]
    pub fn get_inflated_xy(&self, dx: T, dy: T) -> Self {
        let mut ret = *self;
        ret.inflate_xy(dx, dy);
        ret
    }

    /// `GetInflated( aDelta )`
    #[must_use]
    pub fn get_inflated(&self, delta: T) -> Self {
        self.get_inflated_xy(delta, delta)
    }

    /// `Merge( const BOX2& )`
    pub fn merge(&mut self, rect: &Box2<T>) -> &mut Self {
        if !self.init {
            if rect.init {
                self.pos = rect.get_position();
                self.size = rect.get_size();
                self.init = true;
            }

            return self;
        }

        self.normalize(); // ensure width and height >= 0
        let rect = rect.normalized_copy();
        let mut end = self.get_end();
        let rect_end = rect.get_end();

        // Change origin and size in order to contain the given rect
        self.pos.x = pmin(self.pos.x, rect.pos.x);
        self.pos.y = pmin(self.pos.y, rect.pos.y);
        end.x = pmax(end.x, rect_end.x);
        end.y = pmax(end.y, rect_end.y);
        self.set_end(end);
        self
    }

    /// `Merge( const Vec& aPoint )`
    pub fn merge_point(&mut self, point: Vector2<T>) -> &mut Self {
        if !self.init {
            self.pos = point;
            self.size = Vector2::new(T::Ext::default(), T::Ext::default());
            self.init = true;
            return self;
        }

        self.normalize(); // ensure width and height >= 0

        let mut end = self.get_end();

        self.pos.x = pmin(self.pos.x, point.x);
        self.pos.y = pmin(self.pos.y, point.y);
        end.x = pmax(end.x, point.x);
        end.y = pmax(end.y, point.y);
        self.set_end(end);
        self
    }

    /// `GetArea()`
    pub fn get_area(&self) -> T::Ext {
        self.get_width().wmul(self.get_height())
    }

    /// `Diagonal()`
    pub fn diagonal(&self) -> T::Ext {
        self.size.euclidean_norm()
    }

    /// `SquaredDiagonal()`
    pub fn squared_diagonal(&self) -> T::Ext {
        self.size.squared_euclidean_norm()
    }

    /// `SquaredDistance( const Vec& aP )`
    ///
    /// NOTE(kicad parity): the C++ expression for the "point on the high side"
    /// branch is `m_Pos - x2` (always `-size`, clamped to 0), so points beyond the
    /// right/bottom edges report zero axis distance.  Ported bug-for-bug.
    pub fn squared_distance(&self, p: Vector2<T>) -> T::Ext {
        let zero = T::Ext::default();
        let x2 = self.pos.x.to_ext().wadd(self.size.x);
        let y2 = self.pos.y.to_ext().wadd(self.size.y);

        let xdiff = pmax(
            if p.x < self.pos.x {
                self.pos.x.to_ext().wsub(p.x.to_ext())
            } else {
                self.pos.x.to_ext().wsub(x2)
            },
            zero,
        );
        let ydiff = pmax(
            if p.y < self.pos.y {
                self.pos.y.to_ext().wsub(p.y.to_ext())
            } else {
                self.pos.y.to_ext().wsub(y2)
            },
            zero,
        );

        xdiff.wmul(xdiff).wadd(ydiff.wmul(ydiff))
    }

    /// `Distance( const Vec& aP )`
    pub fn distance(&self, p: Vector2<T>) -> T::Ext {
        T::Ext::from_f64_trunc(self.squared_distance(p).to_f64().sqrt())
    }

    /// `SquaredDistance( const BOX2& aBox )`
    pub fn squared_distance_box(&self, other: &Box2<T>) -> T::Ext {
        let mut s = T::Ext::default();

        let o_right = other.pos.x.to_ext().wadd(other.size.x);
        let o_bottom = other.pos.y.to_ext().wadd(other.size.y);
        let right = self.pos.x.to_ext().wadd(self.size.x);
        let bottom = self.pos.y.to_ext().wadd(self.size.y);

        if o_right < self.pos.x.to_ext() {
            let d = o_right.wsub(self.pos.x.to_ext());
            s = s.wadd(d.wmul(d));
        } else if other.pos.x.to_ext() > right {
            let d = other.pos.x.to_ext().wsub(self.size.x).wsub(self.pos.x.to_ext());
            s = s.wadd(d.wmul(d));
        }

        if o_bottom < self.pos.y.to_ext() {
            let d = o_bottom.wsub(self.pos.y.to_ext());
            s = s.wadd(d.wmul(d));
        } else if other.pos.y.to_ext() > bottom {
            let d = other.pos.y.to_ext().wsub(self.size.y).wsub(self.pos.y.to_ext());
            s = s.wadd(d.wmul(d));
        }

        s
    }

    /// `Distance( const BOX2& aBox )`
    pub fn distance_box(&self, other: &Box2<T>) -> T::Ext {
        T::Ext::from_f64_trunc(self.squared_distance_box(other).to_f64().sqrt())
    }

    /// `NearestPoint( const Vec& aPoint )`
    pub fn nearest_point(&self, point: Vector2<T>) -> Vector2<T> {
        let me = self.normalized_copy();

        let nx = pclamp(point.x, me.get_left(), me.get_right());
        let ny = pclamp(point.y, me.get_top(), me.get_bottom());

        Vector2::new(nx, ny)
    }

    /// `FarthestPointTo( const Vec& aPoint )`
    pub fn farthest_point_to(&self, point: Vector2<T>) -> Vector2<T> {
        let me = self.normalized_copy();

        let center = me.get_center();

        let fx = if point.x < center.x {
            me.get_right()
        } else {
            me.get_left()
        };
        let fy = if point.y < center.y {
            me.get_bottom()
        } else {
            me.get_top()
        };

        Vector2::new(fx, fy)
    }

    /// `IsValid()`
    pub fn is_valid(&self) -> bool {
        self.init
    }
}

impl<T: VecCoord> PartialEq for Box2<T> {
    fn eq(&self, other: &Self) -> bool {
        let t1 = self.normalized_copy();
        let t2 = other.normalized_copy();
        t1.pos == t2.pos && t1.size == t2.size
    }
}

impl Box2I {
    /// `Intersects( const Vec& aPoint1, const Vec& aPoint2 )`: true if this
    /// rectangle intersects the segment.
    pub fn intersects_segment(&self, point1: Vector2I, point2: Vector2I) -> bool {
        if self.contains(point1) || self.contains(point2) {
            return true;
        }

        let p2 = Vector2I::new(self.get_end().x, self.get_origin().y);
        let p4 = Vector2I::new(self.get_origin().x, self.get_end().y);

        // Only need to test 3 sides since a straight line can't enter and exit on same side
        if segment_intersects_segment(point1, point2, self.get_origin(), p2, None) {
            return true;
        }

        if segment_intersects_segment(point1, point2, p2, self.get_end(), None) {
            return true;
        }

        if segment_intersects_segment(point1, point2, self.get_end(), p4, None) {
            return true;
        }

        false
    }

    /// `GetBoundingBoxRotated( aRotCenter, aAngle )`
    pub fn get_bounding_box_rotated(&self, rot_center: Vector2I, angle: EdaAngle) -> Box2I {
        let mut corners = [Vector2I::default(); 4];

        // Build the corners list
        corners[0] = self.get_origin();
        corners[2] = self.get_end();
        corners[1] = Vector2I::new(corners[0].x, corners[2].y);
        corners[3] = Vector2I::new(corners[2].x, corners[0].y);

        // Rotate all corners, to find the bounding box
        for corner in &mut corners {
            rotate_point_about(corner, rot_center, angle);
        }

        // Find the corners bounding box
        let mut start = corners[0];
        let mut end = corners[0];

        for corner in &corners[1..] {
            start.x = start.x.min(corner.x);
            start.y = start.y.min(corner.y);
            end.x = end.x.max(corner.x);
            end.y = end.y.max(corner.y);
        }

        let mut bbox = Box2I::default();
        bbox.set_origin(start);
        bbox.set_end(end);

        bbox
    }

    /// `Intersects( const BOX2&, const EDA_ANGLE& )`: intersection with a rotated
    /// rectangle.
    pub fn intersects_rotated(&self, rect: &Box2I, rotation: EdaAngle) -> bool {
        if !self.init {
            return false;
        }

        let rotation = rotation.normalize();

        // Prevent floating point comparison errors
        const ROT_EPSILON: f64 = 0.000000001;
        const ROT_PARALLEL: [f64; 3] = [0.0, 180.0, 360.0];
        const ROT_PERPENDICULAR: [f64; 3] = [0.0, 90.0, 270.0];

        // Test for non-rotated rectangle
        for ii in ROT_PARALLEL {
            if (rotation.as_degrees() - ii).abs() < ROT_EPSILON {
                return self.intersects(rect);
            }
        }

        // Test for rectangle rotated by multiple of 90 degrees
        for jj in ROT_PERPENDICULAR {
            if (rotation.as_degrees() - jj).abs() < ROT_EPSILON {
                let mut rot_rect = Box2I::default();

                // Rotate the supplied rect by 90 degrees
                rot_rect.set_origin(rect.centre());
                rot_rect.inflate_xy(
                    crate::util::ki_checked_cast_i32(rect.get_height()),
                    crate::util::ki_checked_cast_i32(rect.get_width()),
                );
                return self.intersects(&rot_rect);
            }
        }

        /* There is some non-orthogonal rotation.
         * There are three cases to test:
         * A) One point of this rect is inside the rotated rect
         * B) One point of the rotated rect is inside this rect
         * C) One of the sides of the rotated rect intersect this
         */

        let mut corners = [
            Vector2I::new(self.get_left(), self.get_top()),
            Vector2I::new(self.get_right(), self.get_top()),
            Vector2I::new(self.get_right(), self.get_bottom()),
            Vector2I::new(self.get_left(), self.get_bottom()),
        ];

        let r_centre = rect.centre();

        for corner in &corners {
            let mut delta = *corner - r_centre;
            crate::trigo::rotate_point(&mut delta, -rotation);
            delta += r_centre;

            if rect.contains(delta) {
                return true;
            }
        }

        /* Test B : Any corners of rotated rect exist in this one? */
        let w = crate::util::ki_checked_cast_i32(rect.get_width() / 2);
        let h = crate::util::ki_checked_cast_i32(rect.get_height() / 2);

        // Construct corners around center of shape
        corners[0] = Vector2I::new(-w, -h);
        corners[1] = Vector2I::new(w, -h);
        corners[2] = Vector2I::new(w, h);
        corners[3] = Vector2I::new(-w, h);

        // Rotate and test each corner
        for corner in &mut corners {
            crate::trigo::rotate_point(corner, rotation);
            *corner += r_centre;

            if self.contains(*corner) {
                return true;
            }
        }

        /* Test C : Any sides of rotated rect intersect this */
        self.intersects_segment(corners[0], corners[1])
            || self.intersects_segment(corners[1], corners[2])
            || self.intersects_segment(corners[2], corners[3])
            || self.intersects_segment(corners[3], corners[0])
    }
}

/// `BOX2ISafe( const BOX2D& )`
pub fn box2i_safe(input: &Box2D) -> Box2I {
    let high = i32::MAX as f64;
    let low = -(i32::MAX as f64);

    let left = input.get_left().clamp(low, high) as i32;
    let top = input.get_top().clamp(low, high) as i32;

    let right = input.get_right().clamp(low, high) as i64;
    let bottom = input.get_bottom().clamp(low, high) as i64;

    Box2I::new(
        Vector2I::new(left, top),
        Vector2L::new(right - left as i64, bottom - top as i64),
    )
}

/// `KiROUND( const BOX2D& )`
pub fn kiround_box2d(box_d: &Box2D) -> Box2I {
    let origin = kiround_v2d(box_d.get_origin());
    let size = kiround_v2d(box_d.get_size());
    Box2I::new(origin, Vector2L::new(size.x as i64, size.y as i64))
}
