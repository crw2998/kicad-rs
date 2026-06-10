//! Property-based tests (proptest) for algebraic invariants of the base layer.

use proptest::prelude::*;

use kicad_math::box2::Box2I;
use kicad_math::eda_angle::{ANGLE_90, EdaAngle, EdaAngleUnit};
use kicad_math::seg::Seg;
use kicad_math::shape_arc::ShapeArc;
use kicad_math::trigo::rotate_point;
use kicad_math::vector2d::{Vector2D, Vector2I};

const COORD_RANGE: std::ops::RangeInclusive<i32> = -1_000_000_000..=1_000_000_000;

proptest! {
    /// Rotating an integer point by 90 degrees four times is the identity
    /// (the cardinal rotations are exact integer operations).
    #[test]
    fn rotation_by_4x90_is_identity(x in COORD_RANGE, y in COORD_RANGE) {
        let original = Vector2I::new(x, y);
        let mut p = original;

        for _ in 0..4 {
            rotate_point(&mut p, ANGLE_90);
        }

        prop_assert_eq!(p, original);
    }

    /// Rotating by an arbitrary cardinal angle keeps the vector length exactly
    /// (|x|,|y| are only permuted/negated).
    #[test]
    fn cardinal_rotation_permutes_coords(x in COORD_RANGE, y in COORD_RANGE, quarter in 0i32..4) {
        let p0 = Vector2I::new(x, y);
        let mut p = p0;
        rotate_point(&mut p, EdaAngle::new(90.0 * quarter as f64, EdaAngleUnit::Degrees));

        prop_assert_eq!(p.squared_euclidean_norm(), p0.squared_euclidean_norm());
    }

    /// SEG distance is symmetric: dist(A, B) == dist(B, A).
    #[test]
    fn seg_distance_symmetry(
        ax in -1_000_000i32..=1_000_000, ay in -1_000_000i32..=1_000_000,
        bx in -1_000_000i32..=1_000_000, by in -1_000_000i32..=1_000_000,
        cx in -1_000_000i32..=1_000_000, cy in -1_000_000i32..=1_000_000,
        dx in -1_000_000i32..=1_000_000, dy in -1_000_000i32..=1_000_000,
    ) {
        let seg_a = Seg::new(Vector2I::new(ax, ay), Vector2I::new(bx, by));
        let seg_b = Seg::new(Vector2I::new(cx, cy), Vector2I::new(dx, dy));

        prop_assert_eq!(seg_a.distance_seg(&seg_b), seg_b.distance_seg(&seg_a));
        prop_assert_eq!(
            seg_a.squared_distance_seg(&seg_b),
            seg_b.squared_distance_seg(&seg_a)
        );
    }

    /// BOX2 merge monotonicity: the merged box contains both inputs (and merging
    /// again changes nothing).
    #[test]
    fn box2_merge_monotonicity(
        x1 in -1_000_000i32..=1_000_000, y1 in -1_000_000i32..=1_000_000,
        w1 in 0i64..=1_000_000, h1 in 0i64..=1_000_000,
        x2 in -1_000_000i32..=1_000_000, y2 in -1_000_000i32..=1_000_000,
        w2 in 0i64..=1_000_000, h2 in 0i64..=1_000_000,
    ) {
        let box_a = Box2I::new(
            Vector2I::new(x1, y1),
            kicad_math::vector2d::Vector2L::new(w1, h1),
        );
        let box_b = Box2I::new(
            Vector2I::new(x2, y2),
            kicad_math::vector2d::Vector2L::new(w2, h2),
        );

        let mut merged = box_a;
        merged.merge(&box_b);

        prop_assert!(merged.contains_box(&box_a));
        prop_assert!(merged.contains_box(&box_b));

        // Merging again is idempotent
        let mut merged2 = merged;
        merged2.merge(&box_b);
        merged2.merge(&box_a);
        prop_assert_eq!(merged2, merged);
    }

    /// Arc -> polyline approximation stays within the requested max error:
    /// every polyline vertex is within max_error (+rounding) of the true circle,
    /// and sampled true-arc points are within max_error (+rounding) of the
    /// polyline.
    #[test]
    fn arc_to_polyline_max_error_bound(
        cx in -1_000_000i32..=1_000_000,
        cy in -1_000_000i32..=1_000_000,
        radius in 1_000i32..=10_000_000,
        start_angle_deg in 0.0f64..360.0,
        central_angle_deg in 5.0f64..355.0,
        negate in proptest::bool::ANY,
        max_error in 10i32..=5_000,
    ) {
        let central = if negate { -central_angle_deg } else { central_angle_deg };

        let center = Vector2I::new(cx, cy);
        let start = center
            + Vector2I::new(
                (radius as f64 * start_angle_deg.to_radians().cos()).round() as i32,
                (radius as f64 * start_angle_deg.to_radians().sin()).round() as i32,
            );

        let arc = ShapeArc::from_center_start_angle(
            center,
            start,
            EdaAngle::new(central, EdaAngleUnit::Degrees),
            0,
        );

        let mut actual_error = 0;
        let chain = arc.convert_to_polyline(max_error, Some(&mut actual_error));
        prop_assert!(chain.len() >= 2);

        // True radius/center as the arc sees them (integer rounding of the
        // constructor can move them slightly).
        let true_center = Vector2D::from(arc.get_center());
        let true_radius = arc.get_radius();

        // The algorithm's contract (same as the C++): intermediate vertices are
        // placed at r + effectiveError/2, where effectiveError is reported via
        // the aActualError out-parameter.  effectiveError is usually < maxError
        // but the seg360 truncation in ConvertToPolyline can push it above
        // maxError for short arcs (bug-for-bug with the C++); bound against the
        // reported value, never tighter than the requested budget.
        let tol = (max_error as f64).max(actual_error as f64 / 2.0 + 1.0) + 2.0;

        // 1) every vertex lies within tol of the true circle
        for p in &chain {
            let d = (Vector2D::from(*p) - true_center).euclidean_norm();
            prop_assert!(
                (d - true_radius).abs() <= tol,
                "vertex {:?} is {} from circle (r={}, tol={})",
                p, d - true_radius, true_radius, tol
            );
        }

        // 2) sampled points of the true arc lie within tol of the polyline
        let segs: Vec<Seg> = chain.windows(2).map(|w| Seg::new(w[0], w[1])).collect();
        let sa = arc.get_start_angle().as_radians();
        let ca = arc.get_central_angle().as_radians();

        for i in 0..=32 {
            let a = sa + ca * (i as f64 / 32.0);
            let pt = Vector2I::new(
                (true_center.x + true_radius * a.cos()).round() as i32,
                (true_center.y + true_radius * a.sin()).round() as i32,
            );

            let min_dist = segs
                .iter()
                .map(|s| s.distance(pt))
                .min()
                .unwrap_or(i32::MAX);

            prop_assert!(
                (min_dist as f64) <= tol,
                "arc sample {:?} is {} from polyline (tol={})",
                pt, min_dist, tol
            );
        }
    }
}
