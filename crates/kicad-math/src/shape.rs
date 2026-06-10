//! Ported from `libs/kimath/include/geometry/shape.h`.
//!
//! Only the base enum/trait surface is defined here.  The later shapes
//! (`SHAPE_LINE_CHAIN`, `SHAPE_POLY_SET`, `SHAPE_COMPOUND`, ...) are expected to
//! implement [`Shape`] against this same minimal collision surface: a
//! segment-collision primitive, a bounding box and a centre.

use crate::box2::Box2I;
use crate::seg::Seg;
use crate::vector2d::Vector2I;

/// `SHAPE_TYPE`: lists all supported shapes.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum ShapeType {
    /// `SH_RECT`: axis-aligned rectangle
    Rect,
    /// `SH_SEGMENT`: line segment
    Segment,
    /// `SH_LINE_CHAIN`: line chain (polyline)
    LineChain,
    /// `SH_CIRCLE`: circle
    Circle,
    /// `SH_SIMPLE`: simple polygon
    Simple,
    /// `SH_POLY_SET`: set of polygons (with holes, etc.)
    PolySet,
    /// `SH_COMPOUND`: compound shape, consisting of multiple simple shapes
    Compound,
    /// `SH_ARC`: circular arc
    Arc,
    /// `SH_NULL`: empty shape (no shape...)
    Null,
    /// `SH_POLY_SET_TRIANGLE`: a single triangle belonging to a POLY_SET triangulation
    PolySetTriangle,
    /// `SH_ELLIPSE`: ellipse or elliptical arc
    Ellipse,
}

impl ShapeType {
    /// `SHAPE_TYPE_asString`
    pub fn as_str(&self) -> &'static str {
        match self {
            ShapeType::Rect => "SH_RECT",
            ShapeType::Segment => "SH_SEGMENT",
            ShapeType::LineChain => "SH_LINE_CHAIN",
            ShapeType::Circle => "SH_CIRCLE",
            ShapeType::Simple => "SH_SIMPLE",
            ShapeType::PolySet => "SH_POLY_SET",
            ShapeType::Compound => "SH_COMPOUND",
            ShapeType::Arc => "SH_ARC",
            ShapeType::Null => "SH_NULL",
            ShapeType::PolySetTriangle => "SH_POLY_SET_TRIANGLE",
            ShapeType::Ellipse => "SH_ELLIPSE",
        }
    }
}

/// `SHAPE::MIN_PRECISION_IU`: the minimum precision for all the points in a shape.
pub const MIN_PRECISION_IU: i32 = 4;

/// The abstract 2D shape interface (`SHAPE`), reduced to the minimal collision
/// surface needed by the base layer.
///
/// `aActual`/`aLocation` out-pointers from the C++ are modelled as
/// `Option<&mut _>` so implementors can fill them only when requested.
pub trait Shape {
    /// `Type()`
    fn shape_type(&self) -> ShapeType;

    /// `IsNull()`
    fn is_null(&self) -> bool {
        self.shape_type() == ShapeType::Null
    }

    /// `BBox( aClearance )`: bounding box with a clearance margin.
    fn bbox(&self, clearance: i32) -> Box2I;

    /// `Centre()`: centre-of-mass; the default uses the bounding box centre, like
    /// the C++ base class.
    fn centre(&self) -> Vector2I {
        self.bbox(0).centre() // if nothing better is available....
    }

    /// `Collide( const SEG&, int, int*, VECTOR2I* )`: check whether the shape
    /// boundary lies closer to `seg` than `clearance`.
    fn collide_seg(
        &self,
        seg: &Seg,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool;

    /// `Collide( const VECTOR2I&, int, int*, VECTOR2I* )`: point collision; the
    /// default forwards to the degenerate-segment collision like the C++.
    fn collide_point(
        &self,
        p: Vector2I,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool {
        self.collide_seg(&Seg::new(p, p), clearance, actual, location)
    }

    /// `IsSolid()`
    fn is_solid(&self) -> bool;

    /// `GetStart()` (optional in C++; default zero vector).
    fn get_start(&self) -> Vector2I {
        Vector2I::default()
    }

    /// `GetEnd()` (optional in C++; default zero vector).
    fn get_end(&self) -> Vector2I {
        Vector2I::default()
    }

    /// `GetWidth()` (optional in C++; default 0).
    fn get_width(&self) -> i32 {
        0
    }
}
