//! Port of `libs/kimath/include/math/util.h` + `libs/kimath/src/math/util.cpp`
//! (only the scalar helpers; geometry lives in other crates).

/// Port of `KiROUND<double, int>`: round halfway cases away from zero and
/// clamp the result to `i32` limits.
///
/// The C++ logs an overflow warning (and asserts in debug builds) when the
/// value does not fit; per project convention that behavior is reduced to the
/// saturating result. NaN returns 0 (the C++23 code path).
pub fn kiround(v: f64) -> i32 {
    kiround_to(v, i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Port of `KiROUND<double, int64_t>`.
pub fn kiround_i64(v: f64) -> i64 {
    kiround_to(v, i64::MIN, i64::MAX)
}

fn kiround_to(v: f64, lo: i64, hi: i64) -> i64 {
    if v.is_nan() {
        // C++ (C++23 branch): warn and return 0.
        return 0;
    }

    // C++: `long long rounded = std::llround( v );` — round half away from
    // zero. f64::round has identical half-away-from-zero semantics; the `as`
    // cast saturates where llround would be UB.
    let rounded = v.round() as i64;

    // C++: std::clamp to the return type's limits, warning when clamping.
    rounded.clamp(lo, hi)
}

/// Port of `KiCheckedCast<long long, int>`: clamp an `i64` into `i32`
/// (the C++ logs an overflow message; reduced to the saturating result).
pub fn ki_checked_cast(v: i64) -> i32 {
    if v > i64::from(i32::MAX) {
        i32::MAX
    } else if v < i64::from(i32::MIN) {
        i32::MIN
    } else {
        v as i32
    }
}

/// Port of the `rescale<int>` specialization: `numerator * value /
/// denominator` with round-to-nearest, using 64-bit intermediates.
///
/// NOTE(kicad parity): the C++ returns `int` from an `int64_t` expression —
/// an implementation-defined narrowing that wraps modulo 2^32 on every
/// platform KiCad targets; `as i32` reproduces that.
pub fn rescale_i32(numerator: i32, value: i32, denominator: i32) -> i32 {
    let num = i64::from(numerator) * i64::from(value);
    let den = i64::from(denominator);

    // round to nearest
    if (num < 0) ^ (den < 0) {
        ((num - den / 2) / den) as i32
    } else {
        ((num + den / 2) / den) as i32
    }
}

/// Port of the `rescale<int64_t>` specialization (the `__int128` branch,
/// which is what KiCad uses on gcc/clang).
pub fn rescale_i64(numerator: i64, value: i64, denominator: i64) -> i64 {
    let num = i128::from(numerator) * i128::from(value);
    let den = i128::from(denominator);

    let q = if (num < 0) ^ (den < 0) {
        (num - den / 2) / den
    } else {
        (num + den / 2) / den
    };

    // NOTE(kicad parity): the C++ truncates the __int128 result to int64_t.
    q as i64
}

/// Port of `sign()`: -1, 0 or +1.
pub fn sign<T: PartialOrd + Default>(val: T) -> i32 {
    let zero = T::default();
    i32::from(zero < val) - i32::from(val < zero)
}

/// Port of `equals()`: floating point comparison within a relative/absolute
/// epsilon (AlmostEqualRelativeAndAbs).
pub fn equals_with_epsilon(first: f64, second: f64, epsilon: f64) -> bool {
    let diff = (first - second).abs();

    if diff < epsilon {
        return true;
    }

    let first = first.abs();
    let second = second.abs();
    let largest = if first > second { first } else { second };

    diff <= largest * epsilon
}

/// `equals()` with its default epsilon (`std::numeric_limits<double>::epsilon()`).
pub fn equals(first: f64, second: f64) -> bool {
    equals_with_epsilon(first, second, f64::EPSILON)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ported from qa/tests/libs/kimath/math/test_util.cpp,
    // BOOST_AUTO_TEST_CASE( test_rescale_int64 ).
    #[test]
    fn test_rescale_int64() {
        // Order: numerator, value, denominator, result.
        const CASES: &[(i64, i64, i64, i64)] = &[
            (10, 10, 1, 100),
            (10, 10, -1, -100),
            (10, -10, 1, -100),
            (10, -10, -1, 100),
            (1, 9, 1, 9),
            (1, 9, -1, -9),
            (1, -9, 1, -9),
            (1, -9, -1, 9),
            (10, 10, 2, 50),
            (10, 10, -2, -50),
            (10, -10, 2, -50),
            (10, -10, -2, 50),
            (1, 9, 2, 5),
            (1, 9, -2, -5),
            (1, -9, 2, -5),
            (1, -9, -2, 5),
            (1, 17, 4, 4),
            (1, 17, -4, -4),
            (1, -17, 4, -4),
            (1, -17, -4, 4),
            (1, 19, 4, 5),
            (1, 19, -4, -5),
            (1, -19, 4, -5),
            (1, -19, -4, 5),
            (1, 0, 4, 0),
            (1, 0, -4, 0),
            (-1, 0, 4, 0),
            (-1, 0, -4, 0),
            // sqrt(2^63) = 3037000499.98..
            (3037000499, 3037000499, 1, 9223372030926249001),
            (3037000499, 3037000499, -1, -9223372030926249001),
            (3037000499, -3037000499, 1, -9223372030926249001),
            (3037000499, -3037000499, -1, 9223372030926249001),
            // sqrt(2^63 * 10) = 9603838834.99..
            (9603838834, 9603838834, 10, 9223372034944647956),
            (9603838834, 9603838834, -10, -9223372034944647956),
            (9603838834, -9603838834, 10, -9223372034944647956),
            (9603838834, -9603838834, -10, 9223372034944647956),
            (i64::MAX, 10, 10, i64::MAX),
            (i64::MAX, 10, -10, -i64::MAX),
            (i64::MAX, -10, 10, -i64::MAX),
            (i64::MAX, -10, -10, i64::MAX),
            (i64::MAX, 10, i64::MAX, 10),
            (i64::MAX, 10, -i64::MAX, -10),
            (i64::MAX, -10, i64::MAX, -10),
            (i64::MAX, -10, -i64::MAX, 10),
            (i64::MAX, i64::MAX, i64::MAX, i64::MAX),
            (i64::MAX, i64::MAX, -i64::MAX, -i64::MAX),
            (i64::MAX, -i64::MAX, i64::MAX, -i64::MAX),
            (i64::MAX, -i64::MAX, -i64::MAX, i64::MAX),
        ];

        for &(numerator, value, denominator, result) in CASES {
            assert_eq!(
                rescale_i64(numerator, value, denominator),
                result,
                "rescale_i64({numerator}, {value}, {denominator}) failed"
            );
        }
    }

    // No dedicated C++ QA suite covers KiROUND; these verify the documented
    // semantics (round half away from zero, saturate, NaN -> 0).
    #[test]
    fn kiround_half_away_from_zero() {
        assert_eq!(kiround(0.5), 1);
        assert_eq!(kiround(-0.5), -1);
        assert_eq!(kiround(0.49999), 0);
        assert_eq!(kiround(-0.49999), 0);
        assert_eq!(kiround(1.5), 2);
        assert_eq!(kiround(-1.5), -2);
        assert_eq!(kiround(2.5), 3);
        assert_eq!(kiround(0.0), 0);
    }

    #[test]
    fn kiround_saturates() {
        assert_eq!(kiround(1e12), i32::MAX);
        assert_eq!(kiround(-1e12), i32::MIN);
        assert_eq!(kiround(f64::INFINITY), i32::MAX);
        assert_eq!(kiround(f64::NEG_INFINITY), i32::MIN);
        assert_eq!(kiround_i64(1e300), i64::MAX);
        assert_eq!(kiround_i64(-1e300), i64::MIN);
        assert_eq!(kiround(i32::MAX as f64), i32::MAX);
        assert_eq!(kiround(i32::MIN as f64), i32::MIN);
    }

    #[test]
    fn kiround_nan_is_zero() {
        assert_eq!(kiround(f64::NAN), 0);
        assert_eq!(kiround_i64(f64::NAN), 0);
    }

    #[test]
    fn checked_cast() {
        assert_eq!(ki_checked_cast(42), 42);
        assert_eq!(ki_checked_cast(i64::from(i32::MAX) + 1), i32::MAX);
        assert_eq!(ki_checked_cast(i64::from(i32::MIN) - 1), i32::MIN);
    }

    #[test]
    fn rescale_i32_rounds() {
        assert_eq!(rescale_i32(1, 19, 4), 5);
        assert_eq!(rescale_i32(1, -19, 4), -5);
        assert_eq!(rescale_i32(1, 19, -4), -5);
        assert_eq!(rescale_i32(10, 10, 2), 50);
        // 64-bit intermediate avoids overflow of numerator * value
        assert_eq!(rescale_i32(i32::MAX, 2, i32::MAX), 2);
    }

    #[test]
    fn sign_works() {
        assert_eq!(sign(5i32), 1);
        assert_eq!(sign(-5i32), -1);
        assert_eq!(sign(0i32), 0);
        assert_eq!(sign(0.5f64), 1);
        assert_eq!(sign(-0.5f64), -1);
    }

    #[test]
    fn float_equals() {
        assert!(equals(1.0, 1.0));
        assert!(equals(1.0, 1.0 + f64::EPSILON / 4.0));
        assert!(!equals(1.0, 1.1));
        assert!(equals_with_epsilon(100.0, 100.5, 0.01));
        assert!(!equals_with_epsilon(100.0, 102.0, 0.01));
    }
}
