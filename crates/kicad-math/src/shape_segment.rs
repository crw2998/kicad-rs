//! Ported from `libs/kimath/include/geometry/shape_segment.h`.

use crate::box2::Box2I;
use crate::eda_angle::EdaAngle;
use crate::seg::Seg;
use crate::shape::{Shape, ShapeType};
use crate::trigo::rotate_point_about;
use crate::vector2d::Vector2I;

/// `SHAPE_SEGMENT`: a line segment with width.
#[derive(Clone, Debug, Default)]
pub struct ShapeSegment {
    seg: Seg,
    width: i32,
}

impl ShapeSegment {
    pub fn new(a: Vector2I, b: Vector2I, width: i32) -> Self {
        ShapeSegment {
            seg: Seg::new(a, b),
            width,
        }
    }

    pub fn from_seg(seg: Seg, width: i32) -> Self {
        ShapeSegment { seg, width }
    }

    /// `BBox( aClearance )`
    pub fn bbox(&self, clearance: i32) -> Box2I {
        let mut b = Box2I::new(
            self.seg.a,
            crate::vector2d::Vector2L::new(
                (self.seg.b.x - self.seg.a.x) as i64,
                (self.seg.b.y - self.seg.a.y) as i64,
            ),
        );
        b.inflate(clearance + (self.width + 1) / 2);
        b
    }

    /// `Collide( const SEG&, ... )`
    pub fn collide_seg(
        &self,
        seg: &Seg,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool {
        if seg.a == seg.b {
            return self.collide_point(seg.a, clearance, actual, location);
        }

        let min_dist = (self.width + 1) / 2 + clearance;
        let dist_sq = self.seg.squared_distance_seg(seg);

        if dist_sq == 0 || dist_sq < Seg::square(min_dist) {
            if let Some(loc) = location {
                *loc = self.seg.nearest_point_seg(seg);
            }
            if let Some(act) = actual {
                *act = 0.max((dist_sq as f64).sqrt() as i32 - (self.width + 1) / 2);
            }
            return true;
        }

        false
    }

    /// `Collide( const VECTOR2I&, ... )`
    pub fn collide_point(
        &self,
        p: Vector2I,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool {
        let min_dist = (self.width + 1) / 2 + clearance;
        let dist_sq = self.seg.squared_distance(p);

        if dist_sq == 0 || dist_sq < Seg::square(min_dist) {
            if let Some(loc) = location {
                *loc = self.seg.nearest_point(p);
            }
            if let Some(act) = actual {
                *act = 0.max((dist_sq as f64).sqrt() as i32 - (self.width + 1) / 2);
            }
            return true;
        }

        false
    }

    /// `SetSeg`
    pub fn set_seg(&mut self, seg: Seg) {
        self.seg = seg;
    }

    /// `GetSeg`
    pub fn get_seg(&self) -> &Seg {
        &self.seg
    }

    /// `SetWidth`
    pub fn set_width(&mut self, width: i32) {
        self.width = width;
    }

    /// `GetWidth`
    pub fn get_width(&self) -> i32 {
        self.width
    }

    /// `GetTotalLength()`
    pub fn get_total_length(&self) -> i32 {
        self.seg.length() + self.width
    }

    /// `GetCenter()`
    pub fn get_center(&self) -> Vector2I {
        self.seg.center()
    }

    /// `GetAngle()`
    pub fn get_angle(&self) -> EdaAngle {
        EdaAngle::from_vector(self.seg.b - self.seg.a)
    }

    /// `Rotate( aAngle, aCenter )`
    pub fn rotate(&mut self, angle: EdaAngle, center: Vector2I) {
        rotate_point_about(&mut self.seg.a, center, angle);
        rotate_point_about(&mut self.seg.b, center, angle);
    }

    /// `Move( aVector )`
    pub fn move_by(&mut self, vector: Vector2I) {
        self.seg.a += vector;
        self.seg.b += vector;
    }

    /// `Format()`
    pub fn format(&self) -> String {
        format!(
            "SHAPE_SEGMENT( VECTOR2I( {}, {}), VECTOR2I( {}, {}), {} );",
            self.seg.a.x, self.seg.a.y, self.seg.b.x, self.seg.b.y, self.width
        )
    }
}

impl Shape for ShapeSegment {
    fn shape_type(&self) -> ShapeType {
        ShapeType::Segment
    }

    fn bbox(&self, clearance: i32) -> Box2I {
        ShapeSegment::bbox(self, clearance)
    }

    fn collide_seg(
        &self,
        seg: &Seg,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool {
        ShapeSegment::collide_seg(self, seg, clearance, actual, location)
    }

    fn collide_point(
        &self,
        p: Vector2I,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool {
        ShapeSegment::collide_point(self, p, clearance, actual, location)
    }

    fn is_solid(&self) -> bool {
        true
    }

    fn get_start(&self) -> Vector2I {
        self.seg.a
    }

    fn get_end(&self) -> Vector2I {
        self.seg.b
    }

    fn get_width(&self) -> i32 {
        self.width
    }
}
