//! Ported from `libs/kimath/include/geometry/shape_circle.h` (the header-only
//! parts needed by the base layer; `TransformToPolygon`/`Format` are deferred to
//! the shapes layer).

use crate::box2::Box2I;
use crate::circle::Circle;
use crate::eda_angle::EdaAngle;
use crate::seg::Seg;
use crate::shape::{Shape, ShapeType};
use crate::trigo::rotate_point_about;
use crate::vector2d::{Vector2I, Vector2L};

/// `SHAPE_CIRCLE`
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ShapeCircle {
    circle: Circle,
}

impl ShapeCircle {
    pub fn new(center: Vector2I, radius: i32) -> Self {
        ShapeCircle {
            circle: Circle::new(center, radius),
        }
    }

    pub fn from_circle(circle: Circle) -> Self {
        ShapeCircle { circle }
    }

    pub fn set_radius(&mut self, radius: i32) {
        self.circle.radius = radius;
    }

    pub fn set_center(&mut self, center: Vector2I) {
        self.circle.center = center;
    }

    pub fn get_radius(&self) -> i32 {
        self.circle.radius
    }

    pub fn get_center(&self) -> Vector2I {
        self.circle.center
    }

    pub fn get_circle(&self) -> Circle {
        self.circle
    }

    pub fn move_by(&mut self, vector: Vector2I) {
        self.circle.center += vector;
    }

    pub fn rotate(&mut self, angle: EdaAngle, center: Vector2I) {
        rotate_point_about(&mut self.circle.center, center, angle);
    }
}

impl Shape for ShapeCircle {
    fn shape_type(&self) -> ShapeType {
        ShapeType::Circle
    }

    fn bbox(&self, clearance: i32) -> Box2I {
        let rc = Vector2I::new(
            self.circle.radius.wrapping_add(clearance),
            self.circle.radius.wrapping_add(clearance),
        );

        Box2I::new(
            self.circle.center - rc,
            Vector2L::new(rc.x as i64 * 2, rc.y as i64 * 2),
        )
    }

    fn collide_seg(
        &self,
        seg: &Seg,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool {
        let min_dist = clearance + self.circle.radius;
        let pn = seg.nearest_point(self.circle.center);
        let dist_sq = (pn - self.circle.center).squared_euclidean_norm();

        if dist_sq == 0 || dist_sq < Seg::square(min_dist) {
            if let Some(location) = location {
                let pts = self.circle.intersect_seg(seg);

                if !pts.is_empty() && dist_sq == 0 {
                    *location = pts[0];
                } else {
                    *location = pn;
                }
            }

            if let Some(actual) = actual {
                *actual = 0.max((dist_sq as f64).sqrt() as i32 - self.circle.radius);
            }

            return true;
        }

        false
    }

    fn is_solid(&self) -> bool {
        true
    }
}
