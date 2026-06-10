//! `TRANSFORM` (`libs/kimath/include/transform.h`,
//! `libs/kimath/src/transform.cpp`) — the 2x2 integer rotation/mirror matrix
//! used by placed schematic symbols.

use kicad_math::box2::Box2I;
use kicad_math::eda_angle::{EdaAngle, ANGLE_0, ANGLE_360};
use kicad_math::vector2d::{Vector2D, Vector2I};

/// `TRANSFORM` — integer 2x2 matrix `[ [x1 y1] [x2 y2] ]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Transform {
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
}

impl Default for Transform {
    /// `TRANSFORM()` (`transform.h:55`): identity — draw in the normal
    /// orientation.
    fn default() -> Self {
        Transform {
            x1: 1,
            y1: 0,
            x2: 0,
            y2: 1,
        }
    }
}

impl Transform {
    /// `TRANSFORM( int ax1, int ay1, int ax2, int ay2 )` (`transform.h:63`).
    pub const fn new(x1: i32, y1: i32, x2: i32, y2: i32) -> Self {
        Transform { x1, y1, x2, y2 }
    }

    /// `TRANSFORM::TransformCoordinate( const VECTOR2I& )`
    /// (`transform.cpp:44`).
    pub fn transform_coordinate(&self, point: Vector2I) -> Vector2I {
        Vector2I::new(
            self.x1 * point.x + self.y1 * point.y,
            self.x2 * point.x + self.y2 * point.y,
        )
    }

    /// `TRANSFORM::TransformCoordinate( const BOX2I& )` (`transform.cpp:50`).
    pub fn transform_box(&self, rect: &Box2I) -> Box2I {
        let mut out = Box2I::default();
        out.set_origin(self.transform_coordinate(rect.get_origin()));
        out.set_end(self.transform_coordinate(rect.get_end()));
        out
    }

    /// `TRANSFORM::InverseTransform()` (`transform.cpp:59`).
    ///
    /// NOTE(kicad parity): the C++ divides each cofactor by the determinant
    /// with integer division; this is only exact for the ±1 matrices the
    /// schematic uses, and we mirror it as-is.
    pub fn inverse_transform(&self) -> Transform {
        // The determinant is never 0 for the orientation matrices used by
        // symbols; mirror the C++ (which simply assumes invertibility).
        let det = self.x1 * self.y2 - self.x2 * self.y1;
        Transform {
            x1: self.y2 / det,
            y1: -self.y1 / det,
            x2: -self.x2 / det,
            y2: self.x1 / det,
        }
    }

    /// `TRANSFORM::MapAngles( EDA_ANGLE*, EDA_ANGLE* )` (`transform.cpp:81`).
    ///
    /// Transforms the two angles in place and returns `true` if they were
    /// swapped to keep the span direction consistent.
    pub fn map_angles(&self, angle1: &mut EdaAngle, angle2: &mut EdaAngle) -> bool {
        let epsilon = EdaAngle::from_degrees(0.1);
        let mut swap = false;

        let delta = *angle2 - *angle1;

        let x = angle1.cos();
        let y = angle1.sin();
        let v = Vector2D::new(
            x * self.x1 as f64 + y * self.y1 as f64,
            x * self.x2 as f64 + y * self.y2 as f64,
        );
        *angle1 = EdaAngle::from_vector(v);

        let x = angle2.cos();
        let y = angle2.sin();
        let v = Vector2D::new(
            x * self.x1 as f64 + y * self.y1 as f64,
            x * self.x2 as f64 + y * self.y2 as f64,
        );
        *angle2 = EdaAngle::from_vector(v);

        let delta_transformed = *angle2 - *angle1;
        let residual_error = (delta_transformed - delta).normalize();

        if residual_error > epsilon || residual_error < epsilon.invert().normalize() {
            std::mem::swap(angle1, angle2);
            swap = true;
        }

        if *angle2 < *angle1 {
            if *angle2 < ANGLE_0 {
                *angle2 = angle2.normalize();
            } else {
                *angle1 = angle1.normalize() - ANGLE_360;
            }
        }

        swap
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_identity() {
        // `transform.h:55`
        let t = Transform::default();
        assert_eq!((t.x1, t.y1, t.x2, t.y2), (1, 0, 0, 1));
        assert_eq!(
            t.transform_coordinate(Vector2I::new(3, -7)),
            Vector2I::new(3, -7)
        );
    }

    #[test]
    fn transform_coordinate_matches_matrix() {
        // mirror-Y matrix from SCH_SYMBOL::SetOrientation (sch_symbol.cpp:2669)
        let t = Transform::new(-1, 0, 0, 1);
        assert_eq!(
            t.transform_coordinate(Vector2I::new(5, 9)),
            Vector2I::new(-5, 9)
        );
    }

    #[test]
    fn inverse_of_rotation() {
        // CCW rotation matrix (sch_symbol.cpp:2653): (0, 1, -1, 0)
        let t = Transform::new(0, 1, -1, 0);
        let inv = t.inverse_transform();
        assert_eq!((inv.x1, inv.y1, inv.x2, inv.y2), (0, -1, 1, 0));

        // inverse(inverse(t)) == t
        assert_eq!(inv.inverse_transform(), t);

        // t * inv == identity through coordinates
        let p = Vector2I::new(123, -45);
        assert_eq!(inv.transform_coordinate(t.transform_coordinate(p)), p);
    }

    #[test]
    fn map_angles_identity() {
        // NOTE(kicad parity): the C++ residual-error test
        // (`transform.cpp:107`, `residualError > epsilon || residualError <
        // epsilon.Invert().Normalize()`) compares a [0,360)-normalized
        // residual against 0.1 and 359.9 with `||`, which is true for every
        // input — so MapAngles always swaps.  We port the oddity verbatim:
        // identity transform on (10°, 80°) swaps to (80°, 10°), then the
        // ordering fix-up turns angle1 into 80° - 360° = -280°.
        let t = Transform::default();
        let mut a1 = EdaAngle::from_degrees(10.0);
        let mut a2 = EdaAngle::from_degrees(80.0);
        let swapped = t.map_angles(&mut a1, &mut a2);
        assert!(swapped);
        assert!((a1.as_degrees() - -280.0).abs() < 1e-9);
        assert!((a2.as_degrees() - 10.0).abs() < 1e-9);
    }

    #[test]
    fn map_angles_mirror_swaps() {
        // Mirroring reverses the winding, so MapAngles swaps the angles.
        let t = Transform::new(-1, 0, 0, 1);
        let mut a1 = EdaAngle::from_degrees(0.0);
        let mut a2 = EdaAngle::from_degrees(90.0);
        let swapped = t.map_angles(&mut a1, &mut a2);
        assert!(swapped);
        // After the transform the span is still 90 degrees.
        let span = (a2 - a1).normalize();
        assert!((span.as_degrees() - 90.0).abs() < 1e-6);
    }
}
