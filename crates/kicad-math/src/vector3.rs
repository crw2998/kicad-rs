//! Ported from `libs/kimath/include/math/vector3.h`.

use std::fmt;
use std::ops::{DivAssign, MulAssign};

use crate::vector2d::VecCoord;

/// `VECTOR3<T>`
#[derive(Copy, Clone, PartialEq, Debug, Default)]
pub struct Vector3<T> {
    pub x: T,
    pub y: T,
    pub z: T,
}

/// `VECTOR3I`
pub type Vector3I = Vector3<i32>;
/// `VECTOR3D`
pub type Vector3D = Vector3<f64>;

impl<T: VecCoord> Vector3<T> {
    pub fn new(x: T, y: T, z: T) -> Self {
        Vector3 { x, y, z }
    }

    /// `Cross( aVector )`
    ///
    /// NOTE(kicad parity): unlike `VECTOR2`, the C++ `VECTOR3::Cross` computes the
    /// products in the *coordinate* type, not the extended type.
    pub fn cross(self, other: Self) -> Self {
        Vector3::new(
            self.y.wmul(other.z).wsub(self.z.wmul(other.y)),
            self.z.wmul(other.x).wsub(self.x.wmul(other.z)),
            self.x.wmul(other.y).wsub(self.y.wmul(other.x)),
        )
    }

    /// `Dot( aVector )` in the extended type.
    pub fn dot(self, other: Self) -> T::Ext {
        self.x
            .to_ext()
            .wmul(other.x.to_ext())
            .wadd(self.y.to_ext().wmul(other.y.to_ext()))
            .wadd(self.z.to_ext().wmul(other.z.to_ext()))
    }

    /// `EuclideanNorm()`
    ///
    /// NOTE(kicad parity): C++ returns `sqrt(...)` implicitly converted (truncated)
    /// to `T`.
    pub fn euclidean_norm(self) -> T {
        let x = self.x.to_ext();
        let y = self.y.to_ext();
        let z = self.z.to_ext();
        let sq = x.wmul(x).wadd(y.wmul(y)).wadd(z.wmul(z));
        T::from_f64_trunc(sq.to_f64().sqrt())
    }

    /// `Normalize()`: in-place normalization (integer division for integer types,
    /// like the C++).  Vectors with zero norm are returned unchanged.
    pub fn normalize(&mut self) -> Self {
        let norm = self.euclidean_norm();

        if norm <= T::default() {
            // NOTE(kicad parity): wxCHECK in C++; we just return unchanged.
            return *self;
        }

        self.x = self.x.wdiv(norm);
        self.y = self.y.wdiv(norm);
        self.z = self.z.wdiv(norm);

        *self
    }

    /// `SetAll( val )`
    pub fn set_all(&mut self, val: T) -> Self {
        self.x = val;
        self.y = val;
        self.z = val;

        *self
    }
}

impl<T: VecCoord> MulAssign<T> for Vector3<T> {
    fn mul_assign(&mut self, scalar: T) {
        self.x = self.x.wmul(scalar);
        self.y = self.y.wmul(scalar);
        self.z = self.z.wmul(scalar);
    }
}

impl<T: VecCoord> DivAssign<T> for Vector3<T> {
    fn div_assign(&mut self, scalar: T) {
        self.x = self.x.wdiv(scalar);
        self.y = self.y.wdiv(scalar);
        self.z = self.z.wdiv(scalar);
    }
}

impl<T: VecCoord> fmt::Display for Vector3<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[ {} | {} | {} ]", self.x, self.y, self.z)
    }
}
