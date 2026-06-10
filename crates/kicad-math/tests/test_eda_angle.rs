//! Ported from `qa/tests/libs/kimath/geometry/test_eda_angle.cpp` (suite `EdaAngle`).

use kicad_math::eda_angle::{
    ANGLE_0, ANGLE_45, ANGLE_90, ANGLE_135, ANGLE_180, ANGLE_270, ANGLE_360, ANGLE_HORIZONTAL,
    ANGLE_VERTICAL, EdaAngle, EdaAngleUnit, FULL_CIRCLE,
};

struct NormalizeCase {
    angle: f64,
    exp_normalized: f64,
    exp_normalized_negative: f64,
    exp_normalized_90: f64,
    exp_normalized_180: f64,
    exp_normalized_720: f64,
}

#[test]
fn normalize() {
    //                 [0,360)   (-360,0]    [-90,90]   (-180,180]   [-360,360)
    // Original     Normalized    NormNeg      Norm90      Norm180      Norm720
    #[rustfmt::skip]
    let normalize_cases = [
        NormalizeCase { angle:   90.0, exp_normalized:  90.0, exp_normalized_negative: -270.0, exp_normalized_90:  90.0, exp_normalized_180:   90.0, exp_normalized_720:   90.0 },
        NormalizeCase { angle:  -90.0, exp_normalized: 270.0, exp_normalized_negative:  -90.0, exp_normalized_90: -90.0, exp_normalized_180:  -90.0, exp_normalized_720:  -90.0 },
        NormalizeCase { angle:  135.0, exp_normalized: 135.0, exp_normalized_negative: -225.0, exp_normalized_90: -45.0, exp_normalized_180:  135.0, exp_normalized_720:  135.0 },
        NormalizeCase { angle: -135.0, exp_normalized: 225.0, exp_normalized_negative: -135.0, exp_normalized_90:  45.0, exp_normalized_180: -135.0, exp_normalized_720: -135.0 },
        NormalizeCase { angle:  180.0, exp_normalized: 180.0, exp_normalized_negative: -180.0, exp_normalized_90:   0.0, exp_normalized_180:  180.0, exp_normalized_720:  180.0 },
        NormalizeCase { angle: -180.0, exp_normalized: 180.0, exp_normalized_negative: -180.0, exp_normalized_90:   0.0, exp_normalized_180:  180.0, exp_normalized_720: -180.0 },
        NormalizeCase { angle:  360.0, exp_normalized:   0.0, exp_normalized_negative:    0.0, exp_normalized_90:   0.0, exp_normalized_180:    0.0, exp_normalized_720:    0.0 },
        NormalizeCase { angle: -360.0, exp_normalized:   0.0, exp_normalized_negative:    0.0, exp_normalized_90:   0.0, exp_normalized_180:    0.0, exp_normalized_720: -360.0 },
        NormalizeCase { angle:  390.0, exp_normalized:  30.0, exp_normalized_negative: -330.0, exp_normalized_90:  30.0, exp_normalized_180:   30.0, exp_normalized_720:   30.0 },
        NormalizeCase { angle: -390.0, exp_normalized: 330.0, exp_normalized_negative:  -30.0, exp_normalized_90: -30.0, exp_normalized_180:  -30.0, exp_normalized_720:  -30.0 },
        NormalizeCase { angle:  720.0, exp_normalized:   0.0, exp_normalized_negative:    0.0, exp_normalized_90:   0.0, exp_normalized_180:    0.0, exp_normalized_720:    0.0 },
        NormalizeCase { angle: -720.0, exp_normalized:   0.0, exp_normalized_negative:    0.0, exp_normalized_90:   0.0, exp_normalized_180:    0.0, exp_normalized_720: -360.0 },
    ];

    for c in &normalize_cases {
        let angle = EdaAngle::new(c.angle, EdaAngleUnit::Degrees);

        assert_eq!(
            angle.normalize().as_degrees(),
            c.exp_normalized,
            "Normalize of {}",
            c.angle
        );
        assert_eq!(
            angle.normalize_negative().as_degrees(),
            c.exp_normalized_negative,
            "NormalizeNegative of {}",
            c.angle
        );
        assert_eq!(
            angle.normalize90().as_degrees(),
            c.exp_normalized_90,
            "Normalize90 of {}",
            c.angle
        );
        assert_eq!(
            angle.normalize180().as_degrees(),
            c.exp_normalized_180,
            "Normalize180 of {}",
            c.angle
        );
        assert_eq!(
            angle.normalize720().as_degrees(),
            c.exp_normalized_720,
            "Normalize720 of {}",
            c.angle
        );
    }
}

#[test]
fn constant_angles() {
    assert_eq!(ANGLE_0.as_degrees(), 0.0);
    assert_eq!(ANGLE_45.as_degrees(), 45.0);
    assert_eq!(ANGLE_90.as_degrees(), 90.0);
    assert_eq!(ANGLE_135.as_degrees(), 135.0);
    assert_eq!(ANGLE_180.as_degrees(), 180.0);
    assert_eq!(ANGLE_270.as_degrees(), 270.0);
    assert_eq!(ANGLE_360.as_degrees(), 360.0);

    assert_eq!(ANGLE_HORIZONTAL.as_degrees(), 0.0);
    assert_eq!(ANGLE_VERTICAL.as_degrees(), 90.0);
    assert_eq!(FULL_CIRCLE.as_degrees(), 360.0);
}

/// Spot-checks of the exact `Sin`/`Cos` special-casing (not in the C++ suite but
/// encoding the special-case table in eda_angle.h).
#[test]
fn exact_trig_special_cases() {
    let frac = std::f64::consts::FRAC_1_SQRT_2;

    assert_eq!(ANGLE_0.sin(), 0.0);
    assert_eq!(ANGLE_180.sin(), 0.0);
    assert_eq!(ANGLE_45.sin(), frac);
    assert_eq!(ANGLE_135.sin(), frac);
    assert_eq!(EdaAngle::from_degrees(225.0).sin(), -frac);
    assert_eq!(EdaAngle::from_degrees(315.0).sin(), -frac);
    assert_eq!(ANGLE_90.sin(), 1.0);
    assert_eq!(ANGLE_270.sin(), -1.0);

    assert_eq!(ANGLE_0.cos(), 1.0);
    assert_eq!(ANGLE_180.cos(), -1.0);
    assert_eq!(ANGLE_90.cos(), 0.0);
    assert_eq!(ANGLE_270.cos(), 0.0);
    assert_eq!(ANGLE_45.cos(), frac);
    assert_eq!(EdaAngle::from_degrees(315.0).cos(), frac);
    assert_eq!(ANGLE_135.cos(), -frac);
    assert_eq!(EdaAngle::from_degrees(225.0).cos(), -frac);

    // Negative angles are normalized first: -90 -> 270.
    assert_eq!(EdaAngle::from_degrees(-90.0).sin(), -1.0);
    assert_eq!(EdaAngle::from_degrees(-45.0).cos(), frac);
}

#[test]
fn angle_type_constructors() {
    assert_eq!(EdaAngle::new(1800.0, EdaAngleUnit::TenthsOfADegree).as_degrees(), 180.0);
    assert_eq!(
        EdaAngle::new(std::f64::consts::PI, EdaAngleUnit::Radians).as_degrees(),
        180.0
    );
    assert_eq!(EdaAngle::new(180.0, EdaAngleUnit::Degrees).as_degrees(), 180.0);
    assert_eq!(EdaAngle::from_degrees(90.0).as_tenths_of_a_degree(), 900);
    assert_eq!(EdaAngle::from_degrees(90.0).as_radians(), std::f64::consts::FRAC_PI_2);
}

#[test]
fn cardinal() {
    assert!(ANGLE_0.is_cardinal());
    assert!(ANGLE_90.is_cardinal());
    assert!(ANGLE_180.is_cardinal());
    assert!(ANGLE_270.is_cardinal());
    assert!(ANGLE_360.is_cardinal());
    assert!(EdaAngle::from_degrees(-90.0).is_cardinal());
    assert!(!ANGLE_45.is_cardinal());

    assert!(ANGLE_90.is_cardinal90());
    assert!(ANGLE_270.is_cardinal90());
    assert!(!ANGLE_0.is_cardinal90());
    assert!(!ANGLE_180.is_cardinal90());
}
