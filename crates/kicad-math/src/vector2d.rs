//! Ported from `libs/kimath/include/math/vector2d.h`.
//!
//! `VECTOR2<T>` is generic over its coordinate type.  The crucial semantic carried
//! over from C++ is the `extended_type` promotion: `VECTOR2<int>` (i.e. [`Vector2I`])
//! computes dot/cross/squared-norm products in `i64`, while `VECTOR2<int64_t>`
//! ([`Vector2L`]) and `VECTOR2<double>` ([`Vector2D`]) stay in their own type.

use std::fmt;
use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

use crate::util::{kiround_i32, kiround_i64, rescale_f64, rescale_i64, sign};

/// Coordinate trait mirroring `VECTOR2_TRAITS<T>` plus the conversion helpers the
/// C++ template gets for free from implicit conversions / `if constexpr` branches.
pub trait VecCoord:
    Copy + PartialEq + PartialOrd + Default + fmt::Debug + fmt::Display + 'static
{
    /// `extended_type`: i64 for i32, i64 for i64, f64 for f64.
    type Ext: VecCoord<Ext = Self::Ext>;

    const IS_INTEGER: bool;
    const ECOORD_MAX: Self::Ext;
    const ECOORD_MIN: Self::Ext;
    const COORD_MAX: Self;
    const COORD_LOWEST: Self;

    fn to_ext(self) -> Self::Ext;
    /// Clamping conversion from the extended type (mirrors `KiCheckedCast` and the
    /// clamping `VECTOR2` casting constructor).
    fn from_ext_clamped(e: Self::Ext) -> Self;
    /// Wrapping (as-cast) conversion from the extended type, mirroring C++ implicit
    /// integer narrowing.
    fn from_ext_wrap(e: Self::Ext) -> Self;
    fn to_f64(self) -> f64;
    /// `KiROUND<double, Self>` for integers; a plain cast for floats.
    fn from_f64_round(v: f64) -> Self;
    /// `KiROUND<double, int>` (note: *int*, not `Self`) then cast to `Self` for
    /// integers; plain value for floats.
    ///
    /// NOTE(kicad parity): `VECTOR2::Resize` and `operator/(double)` call `KiROUND`
    /// with its default return type `int`, so even `VECTOR2L` is clamped to the
    /// `i32` range there.
    fn from_f64_resize(v: f64) -> Self;
    /// Plain truncating cast (`static_cast<T>(double)`).
    fn from_f64_trunc(v: f64) -> Self;
    fn from_i32(v: i32) -> Self;
    fn abs(self) -> Self;
    fn is_zero(self) -> bool;

    // Arithmetic mirroring C++ semantics (integer overflow wraps like
    // two's-complement hardware rather than panicking).
    fn wadd(self, o: Self) -> Self;
    fn wsub(self, o: Self) -> Self;
    fn wmul(self, o: Self) -> Self;
    fn wdiv(self, o: Self) -> Self;
    fn wneg(self) -> Self;
    /// Division by two with C++ semantics (integer truncation toward zero).
    fn half(self) -> Self;
    fn mul2(self) -> Self;
    /// The type-specific `rescale()` specialization.
    fn rescale(numerator: Self, value: Self, denominator: Self) -> Self;
}

impl VecCoord for i32 {
    type Ext = i64;

    const IS_INTEGER: bool = true;
    const ECOORD_MAX: i64 = i64::MAX;
    const ECOORD_MIN: i64 = i64::MIN;
    const COORD_MAX: i32 = i32::MAX;
    const COORD_LOWEST: i32 = i32::MIN;

    fn to_ext(self) -> i64 {
        self as i64
    }
    fn from_ext_clamped(e: i64) -> i32 {
        e.clamp(i32::MIN as i64, i32::MAX as i64) as i32
    }
    fn from_ext_wrap(e: i64) -> i32 {
        e as i32
    }
    fn to_f64(self) -> f64 {
        self as f64
    }
    fn from_f64_round(v: f64) -> i32 {
        kiround_i32(v)
    }
    fn from_f64_resize(v: f64) -> i32 {
        kiround_i32(v)
    }
    fn from_f64_trunc(v: f64) -> i32 {
        v as i32
    }
    fn from_i32(v: i32) -> i32 {
        v
    }
    fn abs(self) -> i32 {
        self.wrapping_abs()
    }
    fn is_zero(self) -> bool {
        self == 0
    }
    fn wadd(self, o: i32) -> i32 {
        self.wrapping_add(o)
    }
    fn wsub(self, o: i32) -> i32 {
        self.wrapping_sub(o)
    }
    fn wmul(self, o: i32) -> i32 {
        self.wrapping_mul(o)
    }
    fn wdiv(self, o: i32) -> i32 {
        self.wrapping_div(o)
    }
    fn wneg(self) -> i32 {
        self.wrapping_neg()
    }
    fn half(self) -> i32 {
        self / 2
    }
    fn mul2(self) -> i32 {
        self.wrapping_mul(2)
    }
    fn rescale(numerator: i32, value: i32, denominator: i32) -> i32 {
        crate::util::rescale_i32(numerator, value, denominator)
    }
}

impl VecCoord for i64 {
    type Ext = i64;

    const IS_INTEGER: bool = true;
    const ECOORD_MAX: i64 = i64::MAX;
    const ECOORD_MIN: i64 = i64::MIN;
    const COORD_MAX: i64 = i64::MAX;
    const COORD_LOWEST: i64 = i64::MIN;

    fn to_ext(self) -> i64 {
        self
    }
    fn from_ext_clamped(e: i64) -> i64 {
        e
    }
    fn from_ext_wrap(e: i64) -> i64 {
        e
    }
    fn to_f64(self) -> f64 {
        self as f64
    }
    fn from_f64_round(v: f64) -> i64 {
        kiround_i64(v)
    }
    fn from_f64_resize(v: f64) -> i64 {
        kiround_i32(v) as i64
    }
    fn from_f64_trunc(v: f64) -> i64 {
        v as i64
    }
    fn from_i32(v: i32) -> i64 {
        v as i64
    }
    fn abs(self) -> i64 {
        self.wrapping_abs()
    }
    fn is_zero(self) -> bool {
        self == 0
    }
    fn wadd(self, o: i64) -> i64 {
        self.wrapping_add(o)
    }
    fn wsub(self, o: i64) -> i64 {
        self.wrapping_sub(o)
    }
    fn wmul(self, o: i64) -> i64 {
        self.wrapping_mul(o)
    }
    fn wdiv(self, o: i64) -> i64 {
        self.wrapping_div(o)
    }
    fn wneg(self) -> i64 {
        self.wrapping_neg()
    }
    fn half(self) -> i64 {
        self / 2
    }
    fn mul2(self) -> i64 {
        self.wrapping_mul(2)
    }
    fn rescale(numerator: i64, value: i64, denominator: i64) -> i64 {
        rescale_i64(numerator, value, denominator)
    }
}

impl VecCoord for f64 {
    type Ext = f64;

    const IS_INTEGER: bool = false;
    const ECOORD_MAX: f64 = f64::MAX;
    // NOTE(kicad parity): C++ `ECOORD_MIN` is `numeric_limits<double>::min()`,
    // i.e. the smallest *positive* normal value, not the lowest value.
    const ECOORD_MIN: f64 = f64::MIN_POSITIVE;
    const COORD_MAX: f64 = f64::MAX;
    const COORD_LOWEST: f64 = f64::MIN;

    fn to_ext(self) -> f64 {
        self
    }
    fn from_ext_clamped(e: f64) -> f64 {
        e
    }
    fn from_ext_wrap(e: f64) -> f64 {
        e
    }
    fn to_f64(self) -> f64 {
        self
    }
    fn from_f64_round(v: f64) -> f64 {
        v
    }
    fn from_f64_resize(v: f64) -> f64 {
        v
    }
    fn from_f64_trunc(v: f64) -> f64 {
        v
    }
    fn from_i32(v: i32) -> f64 {
        v as f64
    }
    fn abs(self) -> f64 {
        self.abs()
    }
    fn is_zero(self) -> bool {
        self == 0.0
    }
    fn wadd(self, o: f64) -> f64 {
        self + o
    }
    fn wsub(self, o: f64) -> f64 {
        self - o
    }
    fn wmul(self, o: f64) -> f64 {
        self * o
    }
    fn wdiv(self, o: f64) -> f64 {
        self / o
    }
    fn wneg(self) -> f64 {
        -self
    }
    fn half(self) -> f64 {
        self / 2.0
    }
    fn mul2(self) -> f64 {
        self * 2.0
    }
    fn rescale(numerator: f64, value: f64, denominator: f64) -> f64 {
        rescale_f64(numerator, value, denominator)
    }
}

/// `VECTOR2<T>`.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct Vector2<T> {
    pub x: T,
    pub y: T,
}

/// `VECTOR2I`
pub type Vector2I = Vector2<i32>;
/// `VECTOR2L`
pub type Vector2L = Vector2<i64>;
/// `VECTOR2D`
pub type Vector2D = Vector2<f64>;

impl<T: VecCoord> Vector2<T> {
    pub fn new(x: T, y: T) -> Self {
        Vector2 { x, y }
    }

    /// `EuclideanNorm()`: length of the vector, with KiCad's 45° fast path and
    /// `KiROUND` for integer types.
    pub fn euclidean_norm(self) -> T {
        // 45° are common in KiCad, so we can optimize the calculation
        if self.x.abs() == self.y.abs() {
            return T::from_f64_round(self.x.abs().to_f64() * std::f64::consts::SQRT_2);
        }

        if self.x.is_zero() {
            return self.y.abs();
        }
        if self.y.is_zero() {
            return self.x.abs();
        }

        T::from_f64_round(self.x.to_f64().hypot(self.y.to_f64()))
    }

    /// `SquaredEuclideanNorm()` in the extended type.
    pub fn squared_euclidean_norm(self) -> T::Ext {
        let x = self.x.to_ext();
        let y = self.y.to_ext();
        x.wmul(x).wadd(y.wmul(y))
    }

    /// `Perpendicular()`: `(-y, x)`.
    pub fn perpendicular(self) -> Self {
        Vector2::new(self.y.wneg(), self.x)
    }

    /// `Resize( aNewLength )`: rescale to the given length with KiCad's exact
    /// integer rounding (`rescale` of squared components, then `KiROUND`).
    pub fn resize(self, new_length: T) -> Self {
        if self.x.is_zero() && self.y.is_zero() {
            return Vector2::default();
        }

        let new_x;
        let new_y;

        if self.x.abs() == self.y.abs() {
            let v = new_length.abs().to_f64() * std::f64::consts::FRAC_1_SQRT_2;
            new_x = v;
            new_y = v;
        } else {
            let x_sq = self.x.to_ext().wmul(self.x.to_ext());
            let y_sq = self.y.to_ext().wmul(self.y.to_ext());
            let l_sq = x_sq.wadd(y_sq);
            let new_length_sq = new_length.to_ext().wmul(new_length.to_ext());
            new_x = <T::Ext as VecCoord>::rescale(new_length_sq, x_sq, l_sq)
                .to_f64()
                .sqrt();
            new_y = <T::Ext as VecCoord>::rescale(new_length_sq, y_sq, l_sq)
                .to_f64()
                .sqrt();
        }

        let zero = T::default();
        let rx = if self.x < zero {
            T::from_f64_resize(new_x).wneg()
        } else {
            T::from_f64_resize(new_x)
        };
        let ry = if self.y < zero {
            T::from_f64_resize(new_y).wneg()
        } else {
            T::from_f64_resize(new_y)
        };

        Vector2::new(rx, ry) * T::from_i32(sign(new_length))
    }

    /// `Format()`
    pub fn format(&self) -> String {
        format!("( xy {} {} )", self.x, self.y)
    }

    /// `Cross( aVector )` in the extended type.
    pub fn cross(self, other: Self) -> T::Ext {
        self.x
            .to_ext()
            .wmul(other.y.to_ext())
            .wsub(self.y.to_ext().wmul(other.x.to_ext()))
    }

    /// `Dot( aVector )` in the extended type.
    pub fn dot(self, other: Self) -> T::Ext {
        self.x
            .to_ext()
            .wmul(other.x.to_ext())
            .wadd(self.y.to_ext().wmul(other.y.to_ext()))
    }

    /// `Distance( const VECTOR2<extended_type>& )` -> double.
    pub fn distance(self, other: Vector2<T::Ext>) -> f64 {
        let dx = other.x.wsub(self.x.to_ext()).to_f64();
        let dy = other.y.wsub(self.y.to_ext()).to_f64();
        Vector2D::new(dx, dy).euclidean_norm()
    }

    /// `SquaredDistance( aVector )` in the extended type.
    pub fn squared_distance(self, other: Self) -> T::Ext {
        let dx = self.x.to_ext().wsub(other.x.to_ext());
        let dy = self.y.to_ext().wsub(other.y.to_ext());
        dx.wmul(dx).wadd(dy.wmul(dy))
    }

    /// `operator/( double )`: divide with `KiROUND` for integer types.
    ///
    /// NOTE(kicad parity): KiROUND is instantiated with its default `int` return
    /// type, so `Vector2L` is clamped to i32 range here, exactly like the C++.
    pub fn div_f64(self, factor: f64) -> Self {
        Vector2::new(
            T::from_f64_resize(self.x.to_f64() / factor),
            T::from_f64_resize(self.y.to_f64() / factor),
        )
    }

    /// C++ `operator<` (compares squared norms).
    pub fn norm_lt(self, other: Self) -> bool {
        self.dot(self) < other.dot(other)
    }
    /// C++ `operator<=`.
    pub fn norm_le(self, other: Self) -> bool {
        self.dot(self) <= other.dot(other)
    }
    /// C++ `operator>`.
    pub fn norm_gt(self, other: Self) -> bool {
        self.dot(self) > other.dot(other)
    }
    /// C++ `operator>=`.
    pub fn norm_ge(self, other: Self) -> bool {
        self.dot(self) >= other.dot(other)
    }
}

impl<T: VecCoord> Add for Vector2<T> {
    type Output = Vector2<T>;
    fn add(self, rhs: Self) -> Self {
        Vector2::new(self.x.wadd(rhs.x), self.y.wadd(rhs.y))
    }
}

impl<T: VecCoord> AddAssign for Vector2<T> {
    fn add_assign(&mut self, rhs: Self) {
        *self = *self + rhs;
    }
}

impl<T: VecCoord> Sub for Vector2<T> {
    type Output = Vector2<T>;
    fn sub(self, rhs: Self) -> Self {
        Vector2::new(self.x.wsub(rhs.x), self.y.wsub(rhs.y))
    }
}

impl<T: VecCoord> SubAssign for Vector2<T> {
    fn sub_assign(&mut self, rhs: Self) {
        *self = *self - rhs;
    }
}

impl<T: VecCoord> Neg for Vector2<T> {
    type Output = Vector2<T>;
    fn neg(self) -> Self {
        Vector2::new(self.x.wneg(), self.y.wneg())
    }
}

/// Scalar multiplication.
impl<T: VecCoord> Mul<T> for Vector2<T> {
    type Output = Vector2<T>;
    fn mul(self, rhs: T) -> Self {
        Vector2::new(self.x.wmul(rhs), self.y.wmul(rhs))
    }
}

/// `operator/( double )` with KiROUND semantics for integer vectors.
impl<T: VecCoord> Div<f64> for Vector2<T> {
    type Output = Vector2<T>;
    fn div(self, rhs: f64) -> Self {
        self.div_f64(rhs)
    }
}

impl<T: VecCoord> fmt::Display for Vector2<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[ {} | {} ]", self.x, self.y)
    }
}

// --- conversions ------------------------------------------------------------

impl From<Vector2I> for Vector2L {
    fn from(v: Vector2I) -> Self {
        Vector2L::new(v.x as i64, v.y as i64)
    }
}

impl From<Vector2I> for Vector2D {
    fn from(v: Vector2I) -> Self {
        Vector2D::new(v.x as f64, v.y as f64)
    }
}

impl From<Vector2L> for Vector2D {
    fn from(v: Vector2L) -> Self {
        Vector2D::new(v.x as f64, v.y as f64)
    }
}

impl Vector2L {
    /// `VECTOR2I( VECTOR2L )` casting constructor: clamps each component.
    pub fn to_v2i_clamped(self) -> Vector2I {
        Vector2I::new(
            self.x.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
            self.y.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
        )
    }
}

impl Vector2D {
    /// `VECTOR2I( VECTOR2D )` casting constructor: clamp to i32 range, then
    /// truncate (NOT round).
    pub fn to_v2i_cast(self) -> Vector2I {
        Vector2I::new(
            self.x.clamp(i32::MIN as f64, i32::MAX as f64) as i32,
            self.y.clamp(i32::MIN as f64, i32::MAX as f64) as i32,
        )
    }
}

/// `KiROUND( const VECTOR2D& )` -> `VECTOR2I`.
pub fn kiround_v2d(v: Vector2D) -> Vector2I {
    Vector2I::new(kiround_i32(v.x), kiround_i32(v.y))
}

/// `KiROUND( double x, double y )` -> `VECTOR2I`.
pub fn kiround_xy(x: f64, y: f64) -> Vector2I {
    Vector2I::new(kiround_i32(x), kiround_i32(y))
}

/// `LexicographicalMax`
pub fn lexicographical_max<T: VecCoord>(a: Vector2<T>, b: Vector2<T>) -> Vector2<T> {
    if a.x > b.x || (a.x == b.x && a.y > b.y) {
        a
    } else {
        b
    }
}

/// `LexicographicalMin`
pub fn lexicographical_min<T: VecCoord>(a: Vector2<T>, b: Vector2<T>) -> Vector2<T> {
    if a.x < b.x || (a.x == b.x && a.y < b.y) {
        a
    } else {
        b
    }
}

/// `LexicographicalCompare`: -1, 0 or 1.
pub fn lexicographical_compare<T: VecCoord>(a: Vector2<T>, b: Vector2<T>) -> i32 {
    if a.x < b.x {
        -1
    } else if a.x > b.x {
        1
    } else if a.y < b.y {
        -1
    } else if a.y > b.y {
        1
    } else {
        0
    }
}

/// `equals( VECTOR2<T>, VECTOR2<T>, epsilon )` for floating-point vectors.
pub fn vec2_equals_eps(a: Vector2D, b: Vector2D, epsilon: f64) -> bool {
    crate::util::equals_eps(a.x, b.x, epsilon) && crate::util::equals_eps(a.y, b.y, epsilon)
}
