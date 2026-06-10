//! Ported from `libs/kimath/include/geometry/eda_angle.h` and
//! `libs/kimath/src/geometry/eda_angle.cpp`.
//!
//! The value is stored in **degrees** as `f64`, exactly like the C++.

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

use crate::util::{equals, kiround_i32};
use crate::vector2d::{VecCoord, Vector2, Vector2D};

/// `EDA_ANGLE::DEGREES_TO_RADIANS`
pub const DEGREES_TO_RADIANS: f64 = std::f64::consts::PI / 180.0;

/// `EDA_ANGLE_T`: the unit used when constructing an angle.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum EdaAngleUnit {
    /// `TENTHS_OF_A_DEGREE_T`
    TenthsOfADegree,
    /// `DEGREES_T`
    Degrees,
    /// `RADIANS_T`
    Radians,
}

/// `EDA_ANGLE`
#[derive(Copy, Clone, PartialEq, PartialOrd, Debug, Default)]
pub struct EdaAngle {
    /// value in degrees
    value: f64,
}

pub const ANGLE_HORIZONTAL: EdaAngle = EdaAngle::from_degrees(0.0);
pub const ANGLE_VERTICAL: EdaAngle = EdaAngle::from_degrees(90.0);
pub const FULL_CIRCLE: EdaAngle = EdaAngle::from_degrees(360.0);

pub const ANGLE_0: EdaAngle = EdaAngle::from_degrees(0.0);
pub const ANGLE_45: EdaAngle = EdaAngle::from_degrees(45.0);
pub const ANGLE_90: EdaAngle = EdaAngle::from_degrees(90.0);
pub const ANGLE_135: EdaAngle = EdaAngle::from_degrees(135.0);
pub const ANGLE_180: EdaAngle = EdaAngle::from_degrees(180.0);
pub const ANGLE_270: EdaAngle = EdaAngle::from_degrees(270.0);
pub const ANGLE_360: EdaAngle = EdaAngle::from_degrees(360.0);

impl EdaAngle {
    /// `EDA_ANGLE( double aValue, EDA_ANGLE_T aAngleType )`
    pub fn new(value: f64, unit: EdaAngleUnit) -> Self {
        let value = match unit {
            EdaAngleUnit::Radians => value / DEGREES_TO_RADIANS,
            EdaAngleUnit::TenthsOfADegree => value / 10.0,
            EdaAngleUnit::Degrees => value,
        };

        EdaAngle { value }
    }

    /// `EDA_ANGLE( double aAngleInDegrees )` (the constexpr degree constructor).
    pub const fn from_degrees(degrees: f64) -> Self {
        EdaAngle { value: degrees }
    }

    pub fn from_radians(radians: f64) -> Self {
        EdaAngle::new(radians, EdaAngleUnit::Radians)
    }

    pub fn from_tenths_of_a_degree(tenths: f64) -> Self {
        EdaAngle::new(tenths, EdaAngleUnit::TenthsOfADegree)
    }

    /// `EDA_ANGLE( const VECTOR2D& aVector )`, including the exact special cases.
    pub fn from_vector2d(v: Vector2D) -> Self {
        let value = if v.x == 0.0 && v.y == 0.0 {
            0.0
        } else if v.y == 0.0 {
            if v.x >= 0.0 {
                0.0
            } else {
                -180.0
            }
        } else if v.x == 0.0 {
            if v.y >= 0.0 {
                90.0
            } else {
                -90.0
            }
        } else if v.x == v.y {
            if v.x >= 0.0 {
                45.0
            } else {
                -180.0 + 45.0
            }
        } else if v.x == -v.y {
            if v.x >= 0.0 {
                -45.0
            } else {
                180.0 - 45.0
            }
        } else {
            return EdaAngle::new(v.y.atan2(v.x), EdaAngleUnit::Radians);
        };

        EdaAngle { value }
    }

    /// Construct from any vector type via the implicit `VECTOR2D` conversion the
    /// C++ relies on.
    pub fn from_vector<T: VecCoord>(v: Vector2<T>) -> Self {
        EdaAngle::from_vector2d(Vector2D::new(v.x.to_f64(), v.y.to_f64()))
    }

    pub fn as_degrees(&self) -> f64 {
        self.value
    }

    pub fn as_tenths_of_a_degree(&self) -> i32 {
        kiround_i32(self.value * 10.0)
    }

    pub fn as_radians(&self) -> f64 {
        self.value * DEGREES_TO_RADIANS
    }

    /// `IsCardinal()`: true if a multiple of 90 degrees.
    pub fn is_cardinal(&self) -> bool {
        let mut test = self.value;

        while test < 0.0 {
            test += 90.0;
        }

        while test >= 90.0 {
            test -= 90.0;
        }

        test == 0.0
    }

    /// `IsCardinal90()`: true if 90/270 degrees (modulo 180).
    pub fn is_cardinal90(&self) -> bool {
        let mut test = self.value.abs();

        while test >= 180.0 {
            test -= 180.0;
        }

        test == 90.0
    }

    pub fn is_zero(&self) -> bool {
        self.value == 0.0
    }

    pub fn is_horizontal(&self) -> bool {
        self.value == 0.0 || self.value == 180.0
    }

    pub fn is_vertical(&self) -> bool {
        self.value == 90.0 || self.value == 270.0
    }

    pub fn is_parallel_to(&self, mut angle: EdaAngle) -> bool {
        // Normalize90 is inclusive on both ends [-90, +90]
        // but we need it to be (-90, +90] for this test to work
        let mut this_normalized = self.normalize90();

        if equals(this_normalized.as_degrees(), -90.0) {
            this_normalized = EdaAngle::from_degrees(90.0);
        }

        angle = angle.normalize90();

        if equals(angle.as_degrees(), -90.0) {
            angle = EdaAngle::from_degrees(90.0);
        }

        equals(this_normalized.as_degrees(), angle.as_degrees())
    }

    pub fn invert(&self) -> EdaAngle {
        EdaAngle::from_degrees(-self.value)
    }

    /// `Sin()` with KiCad's exact special-casing of cardinal/45° values.
    pub fn sin(&self) -> f64 {
        let test = self.normalize();

        if test.value == 0.0 || test.value == 180.0 {
            0.0
        } else if test.value == 45.0 || test.value == 135.0 {
            std::f64::consts::FRAC_1_SQRT_2
        } else if test.value == 225.0 || test.value == 315.0 {
            -std::f64::consts::FRAC_1_SQRT_2
        } else if test.value == 90.0 {
            1.0
        } else if test.value == 270.0 {
            -1.0
        } else {
            self.as_radians().sin()
        }
    }

    /// `Cos()` with KiCad's exact special-casing of cardinal/45° values.
    pub fn cos(&self) -> f64 {
        let test = self.normalize();

        if test.value == 0.0 {
            1.0
        } else if test.value == 180.0 {
            -1.0
        } else if test.value == 90.0 || test.value == 270.0 {
            0.0
        } else if test.value == 45.0 || test.value == 315.0 {
            std::f64::consts::FRAC_1_SQRT_2
        } else if test.value == 135.0 || test.value == 225.0 {
            -std::f64::consts::FRAC_1_SQRT_2
        } else {
            self.as_radians().cos()
        }
    }

    pub fn tan(&self) -> f64 {
        self.as_radians().tan()
    }

    pub fn arccos(x: f64) -> EdaAngle {
        EdaAngle::new(x.acos(), EdaAngleUnit::Radians)
    }

    pub fn arcsin(x: f64) -> EdaAngle {
        EdaAngle::new(x.asin(), EdaAngleUnit::Radians)
    }

    pub fn arctan(x: f64) -> EdaAngle {
        EdaAngle::new(x.atan(), EdaAngleUnit::Radians)
    }

    pub fn arctan2(y: f64, x: f64) -> EdaAngle {
        EdaAngle::new(y.atan2(x), EdaAngleUnit::Radians)
    }

    /// `Normalize()`: [0, 360).
    #[must_use]
    pub fn normalize(&self) -> EdaAngle {
        let mut value = self.value;

        while value < 0.0 {
            value += 360.0;
        }

        while value >= 360.0 {
            value -= 360.0;
        }

        EdaAngle { value }
    }

    /// `Normalized()` (alias of [`EdaAngle::normalize`] in this by-value port).
    #[must_use]
    pub fn normalized(&self) -> EdaAngle {
        self.normalize()
    }

    /// `NormalizeNegative()`: (-360, 0].
    #[must_use]
    pub fn normalize_negative(&self) -> EdaAngle {
        let mut value = self.value;

        while value <= -360.0 {
            value += 360.0;
        }

        while value > 0.0 {
            value -= 360.0;
        }

        EdaAngle { value }
    }

    /// `Normalize90()`: [-90, 90].
    #[must_use]
    pub fn normalize90(&self) -> EdaAngle {
        let mut value = self.value;

        while value < -90.0 {
            value += 180.0;
        }

        while value > 90.0 {
            value -= 180.0;
        }

        EdaAngle { value }
    }

    /// `Normalize180()`: (-180, 180].
    #[must_use]
    pub fn normalize180(&self) -> EdaAngle {
        let mut value = self.value;

        while value <= -180.0 {
            value += 360.0;
        }

        while value > 180.0 {
            value -= 360.0;
        }

        EdaAngle { value }
    }

    /// `Normalize720()`: [-360, 360).
    #[must_use]
    pub fn normalize720(&self) -> EdaAngle {
        let mut value = self.value;

        while value < -360.0 {
            value += 360.0;
        }

        while value >= 360.0 {
            value -= 360.0;
        }

        EdaAngle { value }
    }

    /// `KeepUpright()`
    #[must_use]
    pub fn keep_upright(&self) -> EdaAngle {
        let in_angle = self.normalize();
        let in_degrees = in_angle.as_degrees();

        let out_degrees = if in_degrees <= 45.0 || in_degrees >= 315.0
            || (in_degrees > 135.0 && in_degrees <= 225.0)
        {
            0.0
        } else {
            90.0
        };

        EdaAngle::from_degrees(out_degrees)
    }

    /// `Round( int digits )`
    #[must_use]
    pub fn round(&self, digits: i32) -> EdaAngle {
        let scale = 10.0f64.powi(digits);
        let rounded = kiround_i32(self.as_degrees() * scale) as f64 / scale;
        EdaAngle::from_degrees(rounded)
    }

    /// `std::abs( EDA_ANGLE )`
    #[must_use]
    pub fn abs(&self) -> EdaAngle {
        EdaAngle::from_degrees(self.value.abs())
    }
}

impl Neg for EdaAngle {
    type Output = EdaAngle;
    fn neg(self) -> EdaAngle {
        self.invert()
    }
}

impl Add for EdaAngle {
    type Output = EdaAngle;
    fn add(self, rhs: EdaAngle) -> EdaAngle {
        EdaAngle::from_degrees(self.value + rhs.value)
    }
}

impl Sub for EdaAngle {
    type Output = EdaAngle;
    fn sub(self, rhs: EdaAngle) -> EdaAngle {
        EdaAngle::from_degrees(self.value - rhs.value)
    }
}

impl AddAssign for EdaAngle {
    fn add_assign(&mut self, rhs: EdaAngle) {
        self.value += rhs.value;
    }
}

impl SubAssign for EdaAngle {
    fn sub_assign(&mut self, rhs: EdaAngle) {
        self.value -= rhs.value;
    }
}

impl Mul<f64> for EdaAngle {
    type Output = EdaAngle;
    fn mul(self, rhs: f64) -> EdaAngle {
        EdaAngle::from_degrees(self.value * rhs)
    }
}

impl Div<f64> for EdaAngle {
    type Output = EdaAngle;
    fn div(self, rhs: f64) -> EdaAngle {
        EdaAngle::from_degrees(self.value / rhs)
    }
}

impl Div<EdaAngle> for EdaAngle {
    type Output = f64;
    fn div(self, rhs: EdaAngle) -> f64 {
        self.value / rhs.value
    }
}

impl std::fmt::Display for EdaAngle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.value)
    }
}
