//! Port of `MATRIX3x3` / `MATRIX3x3D` (`libs/kimath/include/math/matrix3x3.h`).
//!
//! Only the `double` specialization (`MATRIX3x3D`) is ported; that is the only
//! instantiation GAL uses. Data layout and every operation mirror the C++
//! header, including the adjugate-based `Inverse()`.

use kicad_math::{Vector2D, Vector3D};

/// `MATRIX3x3D` — row-major 3x3 matrix of `f64` (`m[row][col]`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix3x3D {
    /// `m_data` — public in C++, kept public here as well.
    pub m: [[f64; 3]; 3],
}

impl Default for Matrix3x3D {
    /// `MATRIX3x3()` — all members are initialized to **zero** (not identity).
    fn default() -> Self {
        Matrix3x3D { m: [[0.0; 3]; 3] }
    }
}

impl Matrix3x3D {
    /// `MATRIX3x3( T a00, ..., T a22 )`
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        a00: f64,
        a01: f64,
        a02: f64,
        a10: f64,
        a11: f64,
        a12: f64,
        a20: f64,
        a21: f64,
        a22: f64,
    ) -> Self {
        Matrix3x3D {
            m: [[a00, a01, a02], [a10, a11, a12], [a20, a21, a22]],
        }
    }

    /// A fresh identity matrix (`MATRIX3x3()` + `SetIdentity()`).
    pub fn identity() -> Self {
        let mut r = Self::default();
        r.set_identity();
        r
    }

    /// `SetIdentity()`
    pub fn set_identity(&mut self) {
        for j in 0..3 {
            for i in 0..3 {
                self.m[i][j] = if i == j { 1.0 } else { 0.0 };
            }
        }
    }

    /// `SetTranslation( VECTOR2<T> )`
    pub fn set_translation(&mut self, translation: Vector2D) {
        self.m[0][2] = translation.x;
        self.m[1][2] = translation.y;
    }

    /// `GetTranslation()`
    pub fn get_translation(&self) -> Vector2D {
        Vector2D::new(self.m[0][2], self.m[1][2])
    }

    /// `SetRotation( T aAngle )` — angle in radians, positive is
    /// anti-clockwise. Only touches the 2x2 rotation block.
    pub fn set_rotation(&mut self, angle: f64) {
        let cos_value = angle.cos();
        let sin_value = angle.sin();
        self.m[0][0] = cos_value;
        self.m[0][1] = -sin_value;
        self.m[1][0] = sin_value;
        self.m[1][1] = cos_value;
    }

    /// `SetScale( VECTOR2<T> )`
    pub fn set_scale(&mut self, scale: Vector2D) {
        self.m[0][0] = scale.x;
        self.m[1][1] = scale.y;
    }

    /// `GetScale()`
    pub fn get_scale(&self) -> Vector2D {
        Vector2D::new(self.m[0][0], self.m[1][1])
    }

    /// `Determinant()`
    pub fn determinant(&self) -> f64 {
        let m = &self.m;
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    }

    /// `Inverse()` — adjugate divided by the determinant, exactly as the C++
    /// (no singularity guard; a singular matrix produces inf/NaN, as in C++).
    pub fn inverse(&self) -> Matrix3x3D {
        let m = &self.m;
        let mut result = Matrix3x3D::default();

        result.m[0][0] = m[1][1] * m[2][2] - m[2][1] * m[1][2];
        result.m[0][1] = m[0][2] * m[2][1] - m[2][2] * m[0][1];
        result.m[0][2] = m[0][1] * m[1][2] - m[1][1] * m[0][2];

        result.m[1][0] = m[1][2] * m[2][0] - m[2][2] * m[1][0];
        result.m[1][1] = m[0][0] * m[2][2] - m[2][0] * m[0][2];
        result.m[1][2] = m[0][2] * m[1][0] - m[1][2] * m[0][0];

        result.m[2][0] = m[1][0] * m[2][1] - m[2][0] * m[1][1];
        result.m[2][1] = m[0][1] * m[2][0] - m[2][1] * m[0][0];
        result.m[2][2] = m[0][0] * m[1][1] - m[1][0] * m[0][1];

        result * (1.0 / self.determinant())
    }

    /// `Transpose()`
    pub fn transpose(&self) -> Matrix3x3D {
        let mut result = Matrix3x3D::default();
        for i in 0..3 {
            for j in 0..3 {
                result.m[j][i] = self.m[i][j];
            }
        }
        result
    }
}

/// `operator*( MATRIX3x3, MATRIX3x3 )`
impl core::ops::Mul for Matrix3x3D {
    type Output = Matrix3x3D;

    fn mul(self, b: Matrix3x3D) -> Matrix3x3D {
        let mut result = Matrix3x3D::default();
        for i in 0..3 {
            for j in 0..3 {
                result.m[i][j] = self.m[i][0] * b.m[0][j]
                    + self.m[i][1] * b.m[1][j]
                    + self.m[i][2] * b.m[2][j];
            }
        }
        result
    }
}

/// `operator*( MATRIX3x3, VECTOR2 )` — the 3rd (z) component of the vector is
/// assumed to be 1 (affine point transform).
impl core::ops::Mul<Vector2D> for Matrix3x3D {
    type Output = Vector2D;

    fn mul(self, v: Vector2D) -> Vector2D {
        Vector2D::new(
            self.m[0][0] * v.x + self.m[0][1] * v.y + self.m[0][2],
            self.m[1][0] * v.x + self.m[1][1] * v.y + self.m[1][2],
        )
    }
}

/// `operator*( MATRIX3x3, VECTOR3 )`
impl core::ops::Mul<Vector3D> for Matrix3x3D {
    type Output = Vector3D;

    fn mul(self, v: Vector3D) -> Vector3D {
        Vector3D::new(
            self.m[0][0] * v.x + self.m[0][1] * v.y + self.m[0][2] * v.z,
            self.m[1][0] * v.x + self.m[1][1] * v.y + self.m[1][2] * v.z,
            self.m[2][0] * v.x + self.m[2][1] * v.y + self.m[2][2] * v.z,
        )
    }
}

/// `operator*( MATRIX3x3, T aScalar )`
impl core::ops::Mul<f64> for Matrix3x3D {
    type Output = Matrix3x3D;

    fn mul(self, scalar: f64) -> Matrix3x3D {
        let mut result = Matrix3x3D::default();
        for i in 0..3 {
            for j in 0..3 {
                result.m[i][j] = self.m[i][j] * scalar;
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_and_default() {
        let z = Matrix3x3D::default();
        assert_eq!(z.m, [[0.0; 3]; 3]);
        let i = Matrix3x3D::identity();
        assert_eq!(i * Vector2D::new(3.0, -4.0), Vector2D::new(3.0, -4.0));
    }

    #[test]
    fn translation_rotation_scale() {
        let mut t = Matrix3x3D::identity();
        t.set_translation(Vector2D::new(5.0, -2.0));
        assert_eq!(t * Vector2D::new(1.0, 1.0), Vector2D::new(6.0, -1.0));
        assert_eq!(t.get_translation(), Vector2D::new(5.0, -2.0));

        let mut r = Matrix3x3D::identity();
        r.set_rotation(core::f64::consts::FRAC_PI_2);
        let p = r * Vector2D::new(1.0, 0.0);
        assert!((p.x - 0.0).abs() < 1e-15 && (p.y - 1.0).abs() < 1e-15);

        let mut s = Matrix3x3D::identity();
        s.set_scale(Vector2D::new(2.0, 3.0));
        assert_eq!(s * Vector2D::new(1.0, 1.0), Vector2D::new(2.0, 3.0));
        assert_eq!(s.get_scale(), Vector2D::new(2.0, 3.0));
    }

    #[test]
    fn inverse_round_trip() {
        let mut m = Matrix3x3D::identity();
        m.set_rotation(0.3);
        let mut t = Matrix3x3D::identity();
        t.set_translation(Vector2D::new(11.0, -7.0));
        let mut s = Matrix3x3D::identity();
        s.set_scale(Vector2D::new(2.5, -0.5));

        let combined = t * m * s;
        let inv = combined.inverse();
        let p = Vector2D::new(3.0, 4.0);
        let back = inv * (combined * p);
        assert!((back.x - p.x).abs() < 1e-12);
        assert!((back.y - p.y).abs() < 1e-12);
    }

    #[test]
    fn determinant_and_transpose() {
        let m = Matrix3x3D::new(1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 10.0);
        assert_eq!(m.determinant(), -3.0);
        let t = m.transpose();
        assert_eq!(t.m[0][1], 4.0);
        assert_eq!(t.m[2][0], 3.0);
    }
}
