//! Ported from `libs/kimath/include/math/util.h` and `libs/kimath/src/math/util.cpp`.

/// `KiROUND<double, int>`: round half away from zero, clamp to `i32` range.
///
/// NOTE(kicad parity): the C++ implementation calls `std::llround` and clamps to the
/// return type's limits; NaN yields 0 (matching the C++23 branch).
pub fn kiround_i32(v: f64) -> i32 {
    if v.is_nan() {
        return 0;
    }

    // `as` casts saturate in Rust, mirroring the clamp in KiROUND.
    let rounded = v.round() as i64;
    rounded.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

/// `KiROUND<double, int64_t>`: round half away from zero, clamp to `i64` range.
pub fn kiround_i64(v: f64) -> i64 {
    if v.is_nan() {
        return 0;
    }

    v.round() as i64
}

/// `KiCheckedCast<int64_t, int>`: clamp an `i64` to the `i32` range.
///
/// NOTE(kicad parity): the C++ version logs an overflow message; we just clamp.
pub fn ki_checked_cast_i32(v: i64) -> i32 {
    v.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

/// `rescale<int>`: scale `value` by the rational `numerator / denominator` with
/// round-to-nearest semantics, using a 64-bit intermediate.
pub fn rescale_i32(numerator: i32, value: i32, denominator: i32) -> i32 {
    let num = numerator as i64 * value as i64;
    let den = denominator as i64;

    // round to nearest
    if (num < 0) ^ (den < 0) {
        ((num - den / 2) / den) as i32
    } else {
        ((num + den / 2) / den) as i32
    }
}

/// `rescale<int64_t>`: scale `value` by `numerator / denominator` with round-to-nearest
/// semantics, using a 128-bit intermediate (the C++ uses `__int128`).
pub fn rescale_i64(numerator: i64, value: i64, denominator: i64) -> i64 {
    let num = numerator as i128 * value as i128;
    // NOTE(kicad parity): C++ computes `aDenominator / 2` in 64 bits before widening.
    let half_den = (denominator / 2) as i128;
    let den = denominator as i128;

    if (num < 0) ^ (denominator < 0) {
        ((num - half_den) / den) as i64
    } else {
        ((num + half_den) / den) as i64
    }
}

/// Generic (floating point) `rescale`: `numerator * value / denominator`.
pub fn rescale_f64(numerator: f64, value: f64, denominator: f64) -> f64 {
    numerator * value / denominator
}

/// `sign( T val )`: -1, 0, or 1.
pub fn sign<T: PartialOrd + Default>(val: T) -> i32 {
    let zero = T::default();

    (zero < val) as i32 - (val < zero) as i32
}

/// `equals()` from util.h: compare two floats for equality within `epsilon`
/// (Bruce Dawson's AlmostEqualRelativeAndAbs).
pub fn equals_eps(first: f64, second: f64, epsilon: f64) -> bool {
    let diff = (first - second).abs();

    if diff < epsilon {
        return true;
    }

    let first = first.abs();
    let second = second.abs();
    let largest = if first > second { first } else { second };

    diff <= largest * epsilon
}

/// `equals()` with the default epsilon (`std::numeric_limits<double>::epsilon()`).
pub fn equals(first: f64, second: f64) -> bool {
    equals_eps(first, second, f64::EPSILON)
}

/// `ct_sqrt( std::numeric_limits<int64_t>::max() )` from seg.cpp.
const SQRT_MAX_I64: i64 = 3_037_000_499;

/// Integer square root, ported from the `isqrt` template in `seg.cpp`.
///
/// Negative inputs return `sqrt(i64::MAX)` exactly as the C++ does.
pub fn isqrt_i64(x: i64) -> i64 {
    if x < 0 {
        return SQRT_MAX_I64;
    }

    let mut r = (x as f64).sqrt() as i64;

    while r < SQRT_MAX_I64 && r * r < x {
        r += 1;
    }

    // `||` short-circuits, so `r * r` is only evaluated when `r <= SQRT_MAX_I64`
    // (same as the C++).
    while r > SQRT_MAX_I64 || r * r > x {
        r -= 1;
    }

    r
}
