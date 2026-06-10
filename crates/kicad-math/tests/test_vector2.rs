//! Ported from `qa/tests/libs/kimath/math/test_vector2.cpp` (suite `VECTOR2TESTS`).
//!
//! The float/unsigned casting tests are not portable (we only implement the
//! `i32`/`i64`/`f64` specializations actually used by KiCad's geometry code).

use kicad_math::vector2d::{
    Vector2D, Vector2I, Vector2L, lexicographical_compare, lexicographical_min,
};

/// `Constexpr` test case (run-time in Rust).
#[test]
fn constexpr_like() {
    let vi_1_2 = Vector2I::new(1, 2);
    assert_eq!(vi_1_2, Vector2I::new(1, 2));
    assert_eq!(vi_1_2.x, 1);
    assert_eq!(vi_1_2.y, 2);

    let vi_3_5 = vi_1_2 + Vector2I::new(3, 4) - Vector2I::new(1, 1);
    assert_eq!(vi_3_5, Vector2I::new(3, 5));

    assert_eq!(vi_3_5.squared_euclidean_norm(), 9 + 25);
    assert!(vi_3_5.norm_gt(vi_1_2));
    assert!(vi_1_2.norm_lt(vi_3_5));
    assert_ne!(vi_1_2, vi_3_5);
    assert!(vi_1_2.norm_le(vi_1_2));
    assert!(vi_1_2.norm_ge(vi_1_2));

    assert_eq!(vi_1_2.squared_distance(vi_3_5), 4 + 9);

    assert!(lexicographical_compare(vi_1_2, vi_3_5) < 0);
    assert_eq!(lexicographical_min(vi_1_2, vi_3_5), vi_1_2);

    let vd_1_2 = Vector2D::new(1.0, 2.0);
    let vd_3_4 = Vector2D::new(3.0, 4.0);

    assert_eq!(vd_1_2, Vector2D::new(1.0, 2.0));
    assert_ne!(vd_1_2, vd_3_4);
    assert!(vd_1_2.norm_lt(vd_3_4));
    assert!(vd_1_2.norm_le(vd_3_4));
    assert!(vd_3_4.norm_gt(vd_1_2));
}

#[test]
fn test_cross_product() {
    let v1 = Vector2I::new(0, 1);
    let v2 = Vector2I::new(1, 0);

    assert_eq!(v2.cross(v1), 1);
}

#[test]
fn test_dot_product() {
    let v1 = Vector2I::new(0, 1);
    let v2 = Vector2I::new(1, 0);

    assert_eq!(v2.dot(v1), 0);
}

#[test]
fn test_resize() {
    // just some arbitrary vectors
    let v1 = Vector2I::new(4, 3);
    let v2 = Vector2I::new(5, -1);
    let v3 = Vector2I::new(-2, 1);
    let v4 = Vector2I::new(1, 1);
    let v5 = Vector2I::new(-70, -70);

    assert_eq!(v1.resize(8), Vector2I::new(6, 5));
    assert_eq!(v2.resize(10), Vector2I::new(10, -2));
    assert_eq!(v3.resize(4), Vector2I::new(-4, 2));
    assert_eq!(v4.resize(1), Vector2I::new(1, 1));
    assert_eq!(v5.resize(100), Vector2I::new(-71, -71));
}

/// `test_casting`, restricted to the implemented specializations.
#[test]
fn test_casting() {
    let vint = Vector2I::new(4, 3);
    let vdouble = Vector2D::new(4.0, 3.0);
    let vlong = Vector2L::new(4, 3);

    assert_eq!(vint, Vector2L::from(vint).to_v2i_clamped());
    assert_eq!(vint, vdouble.to_v2i_cast());
    assert_eq!(vint, vlong.to_v2i_clamped());

    assert_eq!(vdouble, Vector2D::from(vint));
    assert_eq!(vdouble, Vector2D::from(vlong));

    assert_eq!(vlong, Vector2L::from(vint));

    // Check that negative values are handled correctly
    let vint = vint - Vector2I::new(1, 1);
    let vdouble = vdouble - Vector2D::new(1.0, 1.0);
    let vlong = vlong - Vector2L::new(1, 1);

    assert_eq!(vint, Vector2I::new(3, 2));
    assert_eq!(vdouble, Vector2D::new(3.0, 2.0));
    assert_eq!(vlong, Vector2L::new(3, 2));

    // i64 clamps when out of i32 range
    let vbig = Vector2L::new(i64::MAX, i64::MIN);
    assert_eq!(vbig.to_v2i_clamped(), Vector2I::new(i32::MAX, i32::MIN));

    // f64 -> i32 casting truncates (and clamps)
    let vd = Vector2D::new(1.9, -1.9);
    assert_eq!(vd.to_v2i_cast(), Vector2I::new(1, -1));
    let vd = Vector2D::new(1e12, -1e12);
    assert_eq!(vd.to_v2i_cast(), Vector2I::new(i32::MAX, i32::MIN));
}
