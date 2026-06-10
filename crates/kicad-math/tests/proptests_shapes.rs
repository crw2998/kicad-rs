//! Property tests for the shapes layer: boolean-op algebraic invariants on
//! random rectilinear polygons, fracture round-trips and inflate monotonicity.

use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_poly_set::{CornerStrategy, ShapePolySet};
use kicad_math::vector2d::Vector2I;
use proptest::prelude::*;

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

fn rect_chain(x: i32, y: i32, w: i32, h: i32) -> ShapeLineChain {
    ShapeLineChain::from_points(
        &[v(x, y), v(x + w, y), v(x + w, y + h), v(x, y + h)],
        true,
    )
}

#[derive(Clone, Debug)]
struct RectSpec {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

fn rect_strategy() -> impl Strategy<Value = RectSpec> {
    (
        -1000i32..1000,
        -1000i32..1000,
        1i32..800,
        1i32..800,
    )
        .prop_map(|(x, y, w, h)| RectSpec { x, y, w, h })
}

/// A random rectilinear polygon set: the union of 1..4 random rectangles.
fn rectilinear_polyset() -> impl Strategy<Value = Vec<RectSpec>> {
    proptest::collection::vec(rect_strategy(), 1..4)
}

fn build_set(rects: &[RectSpec]) -> ShapePolySet {
    let mut set = ShapePolySet::new();

    for r in rects {
        let single = ShapePolySet::from_outline(&rect_chain(r.x, r.y, r.w, r.h));

        if set.is_empty() {
            set = single;
        } else {
            set.boolean_add(&single);
        }
    }

    set
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// area(A ∪ B) + area(A ∩ B) == area(A) + area(B) (exact on integer
    /// rectilinear geometry: all areas are exact integers in f64).
    #[test]
    fn union_intersection_area_invariant(ra in rectilinear_polyset(), rb in rectilinear_polyset()) {
        let a = build_set(&ra);
        let b = build_set(&rb);

        let mut union = a.clone();
        union.boolean_add(&b);

        let mut inter = a.clone();
        inter.boolean_intersection(&b);

        prop_assert_eq!(union.area() + inter.area(), a.area() + b.area());
    }

    /// area(A − B) + area(A ∩ B) == area(A)
    #[test]
    fn difference_area_invariant(ra in rectilinear_polyset(), rb in rectilinear_polyset()) {
        let a = build_set(&ra);
        let b = build_set(&rb);

        let mut diff = a.clone();
        diff.boolean_subtract(&b);

        let mut inter = a.clone();
        inter.boolean_intersection(&b);

        prop_assert_eq!(diff.area() + inter.area(), a.area());
    }

    /// area(A xor B) == area(A ∪ B) − area(A ∩ B)
    #[test]
    fn xor_area_invariant(ra in rectilinear_polyset(), rb in rectilinear_polyset()) {
        let a = build_set(&ra);
        let b = build_set(&rb);

        let mut xor = a.clone();
        xor.boolean_xor(&b);

        let mut union = a.clone();
        union.boolean_add(&b);

        let mut inter = a.clone();
        inter.boolean_intersection(&b);

        prop_assert_eq!(xor.area(), union.area() - inter.area());
    }

    /// Fracture then Unfracture preserves the area exactly.
    #[test]
    fn fracture_unfracture_preserves_area(ra in rectilinear_polyset(), rb in rectilinear_polyset()) {
        let a = build_set(&ra);
        let b = build_set(&rb);

        // make holes by subtracting
        let mut holey = a.clone();
        holey.boolean_subtract(&b);

        let area0 = holey.area();

        let mut frac = holey.clone();
        frac.fracture(true);
        prop_assert!(!frac.has_holes());
        prop_assert_eq!(frac.area(), area0);

        frac.unfracture();
        prop_assert_eq!(frac.area(), area0);
    }

    /// Inflate(+d) grows the area monotonically (Inflate is not exactly
    /// invertible by Deflate, so only monotonicity is asserted).
    #[test]
    fn inflate_monotonic(ra in rectilinear_polyset(), d in 1i32..200) {
        let a = build_set(&ra);
        let area0 = a.area();

        let mut grown = a.clone();
        grown.inflate(d, CornerStrategy::AllowAcuteCorners, 5, false);
        prop_assert!(grown.area() >= area0);

        let mut grown_round = a.clone();
        grown_round.inflate(d, CornerStrategy::RoundAllCorners, 5, false);
        prop_assert!(grown_round.area() >= area0);

        // Deflate shrinks
        let mut shrunk = a.clone();
        shrunk.deflate(d, CornerStrategy::AllowAcuteCorners, 5);
        prop_assert!(shrunk.area() <= area0);
    }

    /// Triangulation covers the polygon area exactly (within fp tolerance).
    #[test]
    fn triangulation_area_coverage(ra in rectilinear_polyset(), rb in rectilinear_polyset()) {
        let a = build_set(&ra);
        let b = build_set(&rb);

        let mut holey = a.clone();
        holey.boolean_subtract(&b);
        holey.cache_triangulation(false);

        let mut tri_area = 0.0;
        for i in 0..holey.triangulated_poly_count() {
            let t = holey.triangulated_polygon(i);
            for j in 0..t.get_triangle_count() {
                tri_area += t.triangle_area(j);
            }
        }

        let area = holey.area();
        prop_assert!((tri_area - area).abs() <= 1e-6 * area.max(1.0),
                     "tri {} vs poly {}", tri_area, area);
    }

    /// Convex hull contains all the input points.
    #[test]
    fn convex_hull_contains_points(pts in proptest::collection::vec((-10000i32..10000, -10000i32..10000), 3..40)) {
        let points: Vec<Vector2I> = pts.iter().map(|(x, y)| v(*x, *y)).collect();

        let mut hull = Vec::new();
        kicad_math::build_convex_hull(&mut hull, &points);

        prop_assume!(hull.len() >= 3);

        let chain = ShapeLineChain::from_points(&hull, true);

        for p in &points {
            // inside or on the edge
            prop_assert!(
                chain.point_inside_chain(*p, 0, false)
                    || kicad_math::LineChainBase::point_on_edge(&chain, *p, 1),
                "point {:?} outside hull",
                p
            );
        }
    }
}
