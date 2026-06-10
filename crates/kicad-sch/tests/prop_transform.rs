//! Property tests for the `TRANSFORM` / symbol-orientation algebra
//! (`libs/kimath/src/transform.cpp`, `eeschema/sch_symbol.cpp:2641`).

use kicad_math::vector2d::Vector2I;
use kicad_sch::sch_symbol::{get_orientation, set_orientation};
use kicad_sch::symbol::symbol_orientation::*;
use kicad_sch::transform::Transform;
use proptest::prelude::*;

/// The incremental orientation operations.
fn incremental_op() -> impl Strategy<Value = i32> {
    prop_oneof![
        Just(SYM_ROTATE_CLOCKWISE),
        Just(SYM_ROTATE_COUNTERCLOCKWISE),
        Just(SYM_MIRROR_X),
        Just(SYM_MIRROR_Y),
    ]
}

proptest! {
    /// Any sequence of incremental rotations/mirrors keeps the transform an
    /// orthogonal ±1 matrix with determinant ±1, and `GetOrientation` can
    /// always express it as one of the standard orientations (i.e. the
    /// round-trip through `SetOrientation` reproduces the matrix).
    #[test]
    fn orientation_group_is_closed(ops in proptest::collection::vec(incremental_op(), 0..16)) {
        let mut t = Transform::default();

        for op in ops {
            set_orientation(&mut t, op);
        }

        // Entries stay in {-1, 0, 1} and the determinant is ±1.
        for v in [t.x1, t.y1, t.x2, t.y2] {
            prop_assert!((-1..=1).contains(&v));
        }
        let det = t.x1 * t.y2 - t.x2 * t.y1;
        prop_assert!(det == 1 || det == -1);

        // GetOrientation finds a standard orientation reproducing it.
        let orientation = get_orientation(&t);
        let mut t2 = Transform::default();
        set_orientation(&mut t2, orientation);
        prop_assert_eq!(t, t2);
    }

    /// `InverseTransform` is a true inverse on coordinates for every
    /// orientation matrix.
    #[test]
    fn inverse_round_trips_points(
        ops in proptest::collection::vec(incremental_op(), 0..8),
        x in -100_000i32..100_000,
        y in -100_000i32..100_000,
    ) {
        let mut t = Transform::default();

        for op in ops {
            set_orientation(&mut t, op);
        }

        let inv = t.inverse_transform();
        let p = Vector2I::new(x, y);
        prop_assert_eq!(inv.transform_coordinate(t.transform_coordinate(p)), p);
        prop_assert_eq!(t.transform_coordinate(inv.transform_coordinate(p)), p);
    }
}
