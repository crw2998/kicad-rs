//! `VECTOR2D` — the double-precision 2D vector used by `TOOL_EVENT` for world
//! positions, drag origin and delta.
//!
//! C++ truth: KiCad uses `math/vector2d.h`'s `VECTOR2D` (a `VECTOR2<double>`)
//! for all `TOOL_EVENT` positions.  The full workspace `kicad-math::Vector2`
//! carries a large geometry-engine dependency tree (i_overlay / i_triangle /
//! kurbo / rstar); the tool framework only needs a plain pair of doubles for
//! event positions, so we keep a dependency-free local type here (see
//! COVERAGE.md "Deviations").

/// A double-precision 2D point/vector (mirrors `KIGFX`/`VECTOR2D`).
#[derive(Copy, Clone, PartialEq, Debug, Default)]
pub struct Vec2 {
    pub x: f64,
    pub y: f64,
}

impl Vec2 {
    /// The origin `(0, 0)`.
    pub const ZERO: Vec2 = Vec2 { x: 0.0, y: 0.0 };

    #[inline]
    pub const fn new(x: f64, y: f64) -> Self {
        Vec2 { x, y }
    }
}

impl std::ops::Add for Vec2 {
    type Output = Vec2;
    #[inline]
    fn add(self, rhs: Vec2) -> Vec2 {
        Vec2::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl std::ops::Sub for Vec2 {
    type Output = Vec2;
    #[inline]
    fn sub(self, rhs: Vec2) -> Vec2 {
        Vec2::new(self.x - rhs.x, self.y - rhs.y)
    }
}
