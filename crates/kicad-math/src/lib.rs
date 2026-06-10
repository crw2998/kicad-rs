//! `kicad-math`: foundation layer of the KiCad `kimath` C++ -> Rust port.
//!
//! Canonical coordinates are `i32` nanometers; intermediate products use `i64`
//! (`i128` inside `rescale`), mirroring the C++ `extended_type` promotion.
//!
//! Module names map 1:1 to the C++ files:
//! - [`util`]            <- `math/util.h` / `math/util.cpp`
//! - [`vector2d`]        <- `math/vector2d.h`
//! - [`vector3`]         <- `math/vector3.h`
//! - [`box2`]            <- `math/box2.h`
//! - [`eda_angle`]       <- `geometry/eda_angle.h` / `.cpp`
//! - [`seg`]             <- `geometry/seg.h` / `.cpp`
//! - [`trigo`]           <- `trigo.h` / `trigo.cpp`
//! - [`geometry_utils`]  <- `geometry/geometry_utils.h` / `.cpp`
//! - [`circle`]          <- `geometry/circle.h` / `.cpp`
//! - [`shape`]           <- `geometry/shape.h` (base enum/trait only)
//! - [`shape_circle`]    <- `geometry/shape_circle.h`
//! - [`shape_arc`]       <- `geometry/shape_arc.h` / `.cpp`
//!
//! Shapes layer:
//! - [`shape_line_chain`] <- `geometry/shape_line_chain.h` / `.cpp`
//! - [`shape_rect`]       <- `geometry/shape_rect.h` / `.cpp`
//! - [`shape_segment`]    <- `geometry/shape_segment.h`
//! - [`shape_simple`]     <- `geometry/shape_simple.h`
//! - [`shape_poly_set`]   <- `geometry/shape_poly_set.h` / `.cpp`
//! - [`shape_collisions`] <- `geometry/shape_collisions.cpp` (+ minimal `shape_compound`)
//! - [`convex_hull`]      <- `geometry/convex_hull.cpp`

#![forbid(unsafe_code)]

pub mod box2;
pub mod circle;
pub mod convex_hull;
pub mod eda_angle;
pub mod geometry_utils;
pub mod seg;
pub mod shape;
pub mod shape_arc;
pub mod shape_circle;
pub mod shape_collisions;
pub mod shape_line_chain;
pub mod shape_poly_set;
pub mod shape_rect;
pub mod shape_segment;
pub mod shape_simple;
pub mod trigo;
pub mod util;
pub mod vector2d;
pub mod vector3;

pub use box2::{Box2, Box2D, Box2I, Box2L, OptBox2I};
pub use circle::Circle;
pub use eda_angle::{
    ANGLE_0, ANGLE_45, ANGLE_90, ANGLE_135, ANGLE_180, ANGLE_270, ANGLE_360, ANGLE_HORIZONTAL,
    ANGLE_VERTICAL, EdaAngle, EdaAngleUnit, FULL_CIRCLE,
};
pub use seg::{Ecoord, Seg};
pub use shape::{MIN_PRECISION_IU, Shape, ShapeType};
pub use convex_hull::build_convex_hull;
pub use shape_arc::{ARC_HIGH_DEF, ARC_LOW_DEF, FlipDirection, ShapeArc};
pub use shape_circle::ShapeCircle;
pub use shape_collisions::{OwnedShape, ShapeCompound, ShapeRef, collide_shapes};
pub use shape_line_chain::{Intersection, LineChainBase, ShapeLineChain};
pub use shape_poly_set::{CornerStrategy, PolySetPolygon, ShapePolySet, VertexIndex};
pub use shape_rect::ShapeRect;
pub use shape_segment::ShapeSegment;
pub use shape_simple::ShapeSimple;
pub use vector2d::{VecCoord, Vector2, Vector2D, Vector2I, Vector2L};
pub use vector3::{Vector3, Vector3D, Vector3I};
