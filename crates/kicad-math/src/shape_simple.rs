//! Ported from `libs/kimath/include/geometry/shape_simple.h`.
//!
//! `SHAPE_SIMPLE`: a simple, filled polygon backed by a closed
//! `SHAPE_LINE_CHAIN`.

use crate::box2::Box2I;
use crate::eda_angle::EdaAngle;
use crate::seg::Seg;
use crate::shape::{Shape, ShapeType};
use crate::shape_line_chain::{LineChainBase, ShapeLineChain};
use crate::vector2d::{Vector2D, Vector2I};

/// `SHAPE_SIMPLE`
#[derive(Clone, Debug, Default)]
pub struct ShapeSimple {
    points: ShapeLineChain,
}

impl ShapeSimple {
    pub fn new() -> Self {
        let mut s = ShapeSimple {
            points: ShapeLineChain::new(),
        };
        s.points.set_closed(true);
        s
    }

    /// `SHAPE_SIMPLE( const SHAPE_LINE_CHAIN& aPoly )`
    pub fn from_chain(poly: &ShapeLineChain) -> Self {
        let mut s = ShapeSimple {
            points: poly.clone(),
        };
        s.points.set_closed(true);
        s
    }

    /// `Clear()`
    pub fn clear(&mut self) {
        self.points.clear();
    }

    /// `PointCount()`
    pub fn point_count(&self) -> i32 {
        self.points.point_count()
    }

    /// `CPoint( aIndex )`
    pub fn cpoint(&self, index: i32) -> Vector2I {
        self.points.cpoint(index)
    }

    /// `CDPoint( aIndex )`
    pub fn cdpoint(&self, index: i32) -> Vector2D {
        let v = self.cpoint(index);
        Vector2D::new(v.x as f64, v.y as f64)
    }

    /// `Vertices()`
    pub fn vertices(&self) -> &ShapeLineChain {
        &self.points
    }

    /// `Append( x, y )`
    pub fn append_xy(&mut self, x: i32, y: i32) {
        self.append(Vector2I::new(x, y));
    }

    /// `Append( aP )`
    pub fn append(&mut self, p: Vector2I) {
        self.points.append(p);
    }

    /// `Rotate( aAngle, aCenter )`
    pub fn rotate(&mut self, angle: EdaAngle, center: Vector2I) {
        self.points.rotate(angle, center);
    }

    /// `Move( aVector )`
    pub fn move_by(&mut self, vector: Vector2I) {
        self.points.move_by(vector);
    }

    /// `BBox( aClearance )`
    pub fn bbox(&self, clearance: i32) -> Box2I {
        self.points.bbox(clearance)
    }
}

impl LineChainBase for ShapeSimple {
    fn get_point(&self, index: i32) -> Vector2I {
        self.points.cpoint(index)
    }

    fn get_segment(&self, index: i32) -> Seg {
        self.points.csegment(index)
    }

    fn get_point_count(&self) -> usize {
        self.points.point_count() as usize
    }

    fn get_segment_count(&self) -> usize {
        self.points.segment_count() as usize
    }

    fn is_closed_chain(&self) -> bool {
        true
    }

    fn chain_shape_type(&self) -> ShapeType {
        ShapeType::Simple
    }
}

impl Shape for ShapeSimple {
    fn shape_type(&self) -> ShapeType {
        ShapeType::Simple
    }

    fn bbox(&self, clearance: i32) -> Box2I {
        ShapeSimple::bbox(self, clearance)
    }

    fn collide_seg(
        &self,
        seg: &Seg,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool {
        self.points.collide_seg(seg, clearance, actual, location)
    }

    fn is_solid(&self) -> bool {
        true
    }
}
