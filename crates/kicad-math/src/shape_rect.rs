//! Ported from `libs/kimath/include/geometry/shape_rect.h` and
//! `libs/kimath/src/geometry/shape_rect.cpp`.
//!
//! NOTE: the rounded-corner support (`m_radius > 0`, which needs `ROUNDRECT`
//! from `geometry/roundrect.h`) is not ported; the radius accessors exist but
//! `outline()`/`collide_seg()` only implement the sharp-corner rectangle.

use crate::box2::Box2I;
use crate::eda_angle::EdaAngle;
use crate::seg::Seg;
use crate::shape::{Shape, ShapeType};
use crate::shape_line_chain::ShapeLineChain;
use crate::trigo::rotate_point_about;
use crate::vector2d::{Vector2I, Vector2L};

/// `SHAPE_RECT`
#[derive(Clone, Debug, Default)]
pub struct ShapeRect {
    /// Top-left corner
    p0: Vector2I,
    /// Width
    w: i32,
    /// Height
    h: i32,
    /// Corner radius (rounded-rect support not ported)
    radius: i32,
}

impl ShapeRect {
    pub fn new() -> Self {
        Self::default()
    }

    /// `SHAPE_RECT( const BOX2I& )`
    pub fn from_box(b: &Box2I) -> Self {
        ShapeRect {
            p0: b.get_position(),
            w: b.get_width() as i32,
            h: b.get_height() as i32,
            radius: 0,
        }
    }

    /// `SHAPE_RECT( int aX0, int aY0, int aW, int aH )`
    pub fn from_xywh(x0: i32, y0: i32, w: i32, h: i32) -> Self {
        ShapeRect {
            p0: Vector2I::new(x0, y0),
            w,
            h,
            radius: 0,
        }
    }

    /// `SHAPE_RECT( const VECTOR2I& aP0, int aW, int aH )`
    pub fn from_pos_wh(p0: Vector2I, w: i32, h: i32) -> Self {
        ShapeRect { p0, w, h, radius: 0 }
    }

    /// `SHAPE_RECT( const VECTOR2I& aP0, const VECTOR2I& aP1 )`
    pub fn from_corners(p0: Vector2I, p1: Vector2I) -> Self {
        ShapeRect {
            p0,
            w: p1.x - p0.x,
            h: p1.y - p0.y,
            radius: 0,
        }
    }

    /// `BBox( aClearance )`
    pub fn bbox(&self, clearance: i32) -> Box2I {
        Box2I::new(
            Vector2I::new(self.p0.x - clearance, self.p0.y - clearance),
            Vector2L::new(
                self.w as i64 + 2 * clearance as i64,
                self.h as i64 + 2 * clearance as i64,
            ),
        )
    }

    /// `GetInflated( aOffset )`
    pub fn get_inflated(&self, offset: i32) -> ShapeRect {
        let mut r = ShapeRect::from_pos_wh(
            self.p0 - Vector2I::new(offset, offset),
            self.w + 2 * offset,
            self.h + 2 * offset,
        );
        r.set_radius(self.radius + offset);
        r
    }

    /// `Diagonal()`
    pub fn diagonal(&self) -> i32 {
        Vector2I::new(self.w, self.h).euclidean_norm()
    }

    /// `MajorDimension()`
    pub fn major_dimension(&self) -> i32 {
        self.w.max(self.h)
    }

    /// `MinorDimension()`
    pub fn minor_dimension(&self) -> i32 {
        self.w.min(self.h)
    }

    /// `GetPosition()`
    pub fn get_position(&self) -> Vector2I {
        self.p0
    }

    /// `GetSize()`
    pub fn get_size(&self) -> Vector2I {
        Vector2I::new(self.w, self.h)
    }

    /// `GetWidth()`
    pub fn get_width(&self) -> i32 {
        self.w
    }

    /// `GetHeight()`
    pub fn get_height(&self) -> i32 {
        self.h
    }

    /// `GetRadius()`
    pub fn get_radius(&self) -> i32 {
        self.radius
    }

    /// `SetRadius( aRadius )`
    pub fn set_radius(&mut self, radius: i32) {
        self.radius = radius;
    }

    /// `Move( aVector )`
    pub fn move_by(&mut self, vector: Vector2I) {
        self.p0 += vector;
    }

    /// `Rotate( aAngle, aCenter )`: this can only rotate by multiples of 90
    /// degrees exactly; everything else produces the rotated bounding corners.
    pub fn rotate(&mut self, angle: EdaAngle, center: Vector2I) {
        let mut c1 = self.p0;
        let mut c2 = self.p0 + Vector2I::new(self.w, self.h);
        rotate_point_about(&mut c1, center, angle);
        rotate_point_about(&mut c2, center, angle);

        self.p0 = Vector2I::new(c1.x.min(c2.x), c1.y.min(c2.y));
        self.w = (c2.x - c1.x).abs();
        self.h = (c2.y - c1.y).abs();
    }

    /// `Normalize()`
    pub fn normalize(&mut self) {
        if self.w < 0 {
            self.w = -self.w;
            self.p0.x -= self.w;
        }

        if self.h < 0 {
            self.h = -self.h;
            self.p0.y -= self.h;
        }
    }

    /// `Outline()`
    pub fn outline(&self) -> ShapeLineChain {
        // NOTE: rounded corners (m_radius > 0) are not supported in this port.
        let mut outline = ShapeLineChain::new();
        outline.append(self.p0);
        outline.append(Vector2I::new(self.p0.x + self.w, self.p0.y));
        outline.append(Vector2I::new(self.p0.x + self.w, self.p0.y + self.h));
        outline.append(Vector2I::new(self.p0.x, self.p0.y + self.h));
        outline.set_closed(true);
        outline
    }

    /// `Collide( const SEG&, ... )` with the bbox-contains early-out logic.
    pub fn collide_seg(
        &self,
        seg: &Seg,
        clearance: i32,
        mut actual: Option<&mut i32>,
        mut location: Option<&mut Vector2I>,
    ) -> bool {
        if self.radius > 0 {
            let line_chain = self.outline();
            return line_chain.collide_seg(seg, clearance, actual, location);
        }

        let bbox = self.bbox(0);

        if bbox.contains(seg.a) {
            if let Some(loc) = location.as_deref_mut() {
                *loc = seg.a;
            }
            if let Some(act) = actual.as_deref_mut() {
                *act = 0;
            }
            return true;
        }

        if bbox.contains(seg.b) {
            if let Some(loc) = location.as_deref_mut() {
                *loc = seg.b;
            }
            if let Some(act) = actual.as_deref_mut() {
                *act = 0;
            }
            return true;
        }

        let corners = [
            Vector2I::new(self.p0.x, self.p0.y),
            Vector2I::new(self.p0.x, self.p0.y + self.h),
            Vector2I::new(self.p0.x + self.w, self.p0.y + self.h),
            Vector2I::new(self.p0.x + self.w, self.p0.y),
            Vector2I::new(self.p0.x, self.p0.y),
        ];

        let mut closest_dist_sq = i64::MAX;
        let mut nearest = Vector2I::default();

        for i in 0..4 {
            let side = Seg::new(corners[i], corners[i + 1]);
            let dist_sq = side.squared_distance_seg(seg);

            if dist_sq < closest_dist_sq {
                if location.is_some() {
                    nearest = side.nearest_point_seg(seg);
                }

                closest_dist_sq = dist_sq;
            } else if location.is_some() && dist_sq == closest_dist_sq {
                let near = side.nearest_point_seg(seg);

                if (near - seg.a).squared_euclidean_norm()
                    < (nearest - seg.a).squared_euclidean_norm()
                {
                    nearest = near;
                }
            }
        }

        if closest_dist_sq == 0 || closest_dist_sq < Seg::square(clearance) {
            if let Some(act) = actual {
                *act = (closest_dist_sq as f64).sqrt() as i32;
            }
            if let Some(loc) = location {
                *loc = nearest;
            }
            return true;
        }

        false
    }

    /// `Format()`
    pub fn format(&self) -> String {
        format!(
            "SHAPE_RECT( {}, {}, {}, {}, {});",
            self.p0.x, self.p0.y, self.w, self.h, self.radius
        )
    }
}

impl Shape for ShapeRect {
    fn shape_type(&self) -> ShapeType {
        ShapeType::Rect
    }

    fn bbox(&self, clearance: i32) -> Box2I {
        ShapeRect::bbox(self, clearance)
    }

    fn collide_seg(
        &self,
        seg: &Seg,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool {
        ShapeRect::collide_seg(self, seg, clearance, actual, location)
    }

    fn is_solid(&self) -> bool {
        true
    }

    fn get_width(&self) -> i32 {
        self.w
    }
}
