//! Ported from `qa/tests/libs/kimath/geometry/test_shape_poly_set_arcs.cpp` and
//! `test_shape_poly_set_split_outlines.cpp`, plus exact-vertex differential
//! checks against KiCad/Clipper2 semantics.

mod geom_fixtures;

use geom_fixtures::{is_poly_set_valid, v, CommonTestData};
use kicad_math::shape_arc::ShapeArc;
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::vector2d::Vector2I;

// ---------------------------------------------------------------------
// test_shape_poly_set_arcs.cpp
// ---------------------------------------------------------------------

/// `TestSimplify`: simplifying should not change the arcs of the polygon.
#[test]
fn curved_polys_test_simplify() {
    let test_data = CommonTestData::new();

    let polys_to_test = vec![
        ("Case 1: Single polygon", test_data.holey_curved_poly_single.clone()),
        ("Case 2: Wraparound polygon", test_data.curved_poly_wrap_round.clone()),
        // Case 3 (multi polygon) disabled in the C++ test too: "clipper seems to
        // not handle multiple outlines correctly"
    ];

    for (name, mut test_poly) in polys_to_test {
        let original_area = test_poly.area();

        let mut original_arcs: Vec<ShapeArc> = Vec::new();
        test_poly.get_arcs(&mut original_arcs);

        for i in 1..=3 {
            test_poly.simplify();

            let mut found_arcs: Vec<ShapeArc> = Vec::new();
            test_poly.get_arcs(&mut found_arcs);

            assert!(is_poly_set_valid(&test_poly), "{} iter {}", name, i);
            assert_eq!(test_poly.area(), original_area, "{} iter {}", name, i);
            assert_eq!(original_arcs.len(), found_arcs.len(), "{} iter {}", name, i);

            // CheckUnorderedMatches: arcs can be reversed after Simplify
            let mut unmatched = found_arcs.clone();
            for orig in &original_arcs {
                let pos = unmatched
                    .iter()
                    .position(|f| *f == *orig || orig.reversed() == *f);
                assert!(
                    pos.is_some(),
                    "{} iter {}: arc {:?} not found",
                    name,
                    i,
                    orig
                );
                unmatched.remove(pos.unwrap());
            }
        }
    }
}

/// `TestIntersectUnion`: area(A) + area(B) - area(A∩B) == area(A∪B)
#[test]
fn curved_polys_test_intersect_union() {
    let test_data = CommonTestData::new();

    let polys_to_test = vec![(
        "Case 1: Single polygon",
        test_data.holey_curved_poly_single.clone(),
    )];

    for (name, mut test_poly) in polys_to_test {
        let mut op_poly = test_data.holey_curved_poly_inter.clone();

        // Remove all arcs before any booleanOps
        op_poly.clear_arcs();
        test_poly.clear_arcs();

        assert!(is_poly_set_valid(&test_poly), "{}", name);
        assert!(is_poly_set_valid(&op_poly), "{}", name);

        let test_poly_area = test_poly.area();
        let op_poly_area = op_poly.area();

        let mut intersection_poly = test_poly.clone();
        intersection_poly.boolean_intersection(&op_poly);
        let intersect_area = intersection_poly.area();

        assert!(is_poly_set_valid(&intersection_poly), "{}", name);

        let mut union_poly = test_poly.clone();
        union_poly.boolean_add(&op_poly);
        let union_area = union_poly.area();

        assert!(is_poly_set_valid(&union_poly), "{}", name);

        // Acceptable error of 0.01%
        let expected = test_poly_area + op_poly_area - intersect_area;
        let rel_err = ((expected - union_area) / union_area).abs();
        assert!(
            rel_err < 0.0001,
            "{}: expected {} union {} rel err {}",
            name,
            expected,
            union_area,
            rel_err
        );
    }
}

/// `TestClearArcs`
#[test]
fn curved_polys_test_clear_arcs() {
    let test_data = CommonTestData::new();

    let polys_to_test = vec![
        ("Case 1: Single polygon", test_data.holey_curved_poly_single.clone()),
        ("Case 2: Intersect polygon", test_data.holey_curved_poly_inter.clone()),
        ("Case 3: Multi polygon", test_data.holey_curved_poly_multi.clone()),
    ];

    for (name, mut test_poly) in polys_to_test {
        let original_area = test_poly.area();
        test_poly.clear_arcs();

        assert!(is_poly_set_valid(&test_poly), "{}", name);
        assert_eq!(test_poly.area(), original_area, "{}", name);

        let mut arc_buffer: Vec<ShapeArc> = Vec::new();
        test_poly.get_arcs(&mut arc_buffer);

        assert_eq!(arc_buffer.len(), 0, "{}", name);
    }
}

// ---------------------------------------------------------------------
// test_shape_poly_set_split_outlines.cpp
// ---------------------------------------------------------------------

#[test]
fn split_coincident_outline_opposite_direction() {
    let mut poly = ShapePolySet::new();
    let mut outline1 = ShapeLineChain::from_ints(&[
        7600000, 9000000, 6600000, 9000000, 6600000, 8750000, 7000000, 8750000, 7000000,
        9000000, 7250000, 9000000, 7250000, 8500000, 7000000, 8500000, 7000000, 8750000,
        6600000, 8750000, 6600000, 8000000, 7600000, 8000000,
    ]);
    outline1.set_closed(true);
    poly.add_outline(&outline1);

    poly.simplify();

    assert_eq!(poly.outline_count(), 1);
    assert_eq!(poly.outline(0).point_count(), 10);
    assert!(is_poly_set_valid(&poly));
}

#[test]
fn split_coincident_outline_same_direction() {
    let mut poly = ShapePolySet::new();
    let mut outline1 = ShapeLineChain::from_ints(&[
        9912310, 8325057, 9288816, 8948550, 8000000, 8567586, 9428364, 8547698, 9585009,
        8652365, 9613140, 8624234, 9471719, 8482813, 9428364, 8547698, 8000000, 8567586,
    ]);
    outline1.set_closed(true);
    poly.add_outline(&outline1);

    poly.simplify();

    assert_eq!(poly.outline_count(), 1);
    assert_eq!(poly.outline(0).point_count(), 7);
    assert!(is_poly_set_valid(&poly));
}

// ---------------------------------------------------------------------
// Differential spot-checks: hand-computed boolean-op results as exact
// vertex lists (matching KiCad/Clipper2 NonZero semantics).
// ---------------------------------------------------------------------

fn rect_chain(x: i32, y: i32, w: i32, h: i32) -> ShapeLineChain {
    ShapeLineChain::from_points(
        &[v(x, y), v(x + w, y), v(x + w, y + h), v(x, y + h)],
        true,
    )
}

/// Collects the outline's points normalized: rotated so the lexicographically
/// smallest point is first (vertex *sets* are exact; the starting vertex is
/// backend-dependent).
fn normalized_points(chain: &ShapeLineChain) -> Vec<(i32, i32)> {
    let mut pts: Vec<(i32, i32)> = chain.cpoints().iter().map(|p| (p.x, p.y)).collect();

    let min_idx = pts
        .iter()
        .enumerate()
        .min_by_key(|(_, p)| **p)
        .map(|(i, _)| i)
        .unwrap();

    pts.rotate_left(min_idx);
    pts
}

#[test]
fn union_overlapping_rects_exact() {
    // A = [0,100]x[0,100], B = [50,150]x[20,80]
    let mut a = ShapePolySet::from_outline(&rect_chain(0, 0, 100, 100));
    let b = ShapePolySet::from_outline(&rect_chain(50, 20, 100, 60));
    a.boolean_add(&b);

    assert_eq!(a.outline_count(), 1);
    assert_eq!(a.hole_count(0), 0);
    // area = 100*100 + 100*60 - 50*60
    assert_eq!(a.area(), 10000.0 + 6000.0 - 3000.0);

    let pts = normalized_points(a.outline(0));
    let expected = vec![
        (0, 0),
        (0, 100), // depends on orientation; check as a set below
    ];
    let _ = expected;

    let expected_set: std::collections::BTreeSet<(i32, i32)> = [
        (0, 0),
        (100, 0),
        (100, 20),
        (150, 20),
        (150, 80),
        (100, 80),
        (100, 100),
        (0, 100),
    ]
    .into_iter()
    .collect();

    let got_set: std::collections::BTreeSet<(i32, i32)> = pts.iter().copied().collect();
    assert_eq!(got_set, expected_set);
    assert_eq!(pts.len(), 8);

    // Orientation: outline must be positive (KiCad convention)
    assert!(a.outline(0).area(false) > 0.0);
}

#[test]
fn intersection_rects_exact() {
    let mut a = ShapePolySet::from_outline(&rect_chain(0, 0, 100, 100));
    let b = ShapePolySet::from_outline(&rect_chain(50, 50, 100, 100));
    a.boolean_intersection(&b);

    assert_eq!(a.outline_count(), 1);

    let got: std::collections::BTreeSet<(i32, i32)> =
        normalized_points(a.outline(0)).into_iter().collect();
    let expected: std::collections::BTreeSet<(i32, i32)> =
        [(50, 50), (100, 50), (100, 100), (50, 100)].into_iter().collect();

    assert_eq!(got, expected);
    assert_eq!(a.area(), 2500.0);
}

#[test]
fn xor_concentric_rects_exact() {
    let mut a = ShapePolySet::from_outline(&rect_chain(0, 0, 100, 100));
    let b = ShapePolySet::from_outline(&rect_chain(25, 25, 50, 50));
    a.boolean_xor(&b);

    // XOR = outer minus inner: one outline with one hole
    assert_eq!(a.outline_count(), 1);
    assert_eq!(a.hole_count(0), 1);
    assert_eq!(a.area(), 10000.0 - 2500.0);

    let hole: std::collections::BTreeSet<(i32, i32)> =
        normalized_points(a.hole(0, 0)).into_iter().collect();
    let expected: std::collections::BTreeSet<(i32, i32)> =
        [(25, 25), (75, 25), (75, 75), (25, 75)].into_iter().collect();
    assert_eq!(hole, expected);
}

#[test]
fn subtract_corner_notch_exact() {
    // 100x100 square minus a 30x30 notch at the top-left corner
    let mut a = ShapePolySet::from_outline(&rect_chain(0, 0, 100, 100));
    let b = ShapePolySet::from_outline(&rect_chain(0, 0, 30, 30));
    a.boolean_subtract(&b);

    assert_eq!(a.outline_count(), 1);
    assert_eq!(a.hole_count(0), 0);
    assert_eq!(a.area(), 10000.0 - 900.0);

    let got: std::collections::BTreeSet<(i32, i32)> =
        normalized_points(a.outline(0)).into_iter().collect();
    let expected: std::collections::BTreeSet<(i32, i32)> = [
        (30, 0),
        (100, 0),
        (100, 100),
        (0, 100),
        (0, 30),
        (30, 30),
    ]
    .into_iter()
    .collect();
    assert_eq!(got, expected);
}

#[test]
fn subtract_split_into_two_exact() {
    // 100x20 bar minus a 20x40 vertical bar through the middle: splits in two
    let mut a = ShapePolySet::from_outline(&rect_chain(0, 0, 100, 20));
    let b = ShapePolySet::from_outline(&rect_chain(40, -10, 20, 40));
    a.boolean_subtract(&b);

    assert_eq!(a.outline_count(), 2);
    assert_eq!(a.area(), 100.0 * 20.0 - 20.0 * 20.0);

    let mut got: Vec<std::collections::BTreeSet<(i32, i32)>> = (0..2)
        .map(|i| normalized_points(a.outline(i)).into_iter().collect())
        .collect();
    got.sort();

    let mut expected = vec![
        [(0, 0), (40, 0), (40, 20), (0, 20)]
            .into_iter()
            .collect::<std::collections::BTreeSet<(i32, i32)>>(),
        [(60, 0), (100, 0), (100, 20), (60, 20)]
            .into_iter()
            .collect::<std::collections::BTreeSet<(i32, i32)>>(),
    ];
    expected.sort();

    assert_eq!(got, expected);
}

// ---------------------------------------------------------------------
// Misc: fracture/unfracture geometric sanity on the holey fixture
// ---------------------------------------------------------------------

#[test]
fn fracture_holey_fixture() {
    let data = CommonTestData::new();
    let mut poly = data.holey_poly_set.clone();

    let area0 = poly.area();
    assert!(poly.has_holes());

    poly.fracture(true);

    assert!(!poly.has_holes());
    assert_eq!(poly.outline_count(), 1);
    assert!((poly.area() - area0).abs() < 1e-9);

    poly.unfracture();

    assert!(poly.has_holes());
    assert_eq!(poly.outline_count(), 1);
    assert_eq!(poly.hole_count(0), 2);
    assert!((poly.area() - area0).abs() < 1e-9);
}

#[test]
fn normalize_area_outlines() {
    let data = CommonTestData::new();
    let mut poly = data.holey_poly_set.clone();
    let area0 = poly.area();

    let outlines = poly.normalize_area_outlines();
    assert_eq!(outlines, 1);
    assert!((poly.area() - area0).abs() < 1e-9);
    assert_eq!(poly.hole_count(0), 2);
}

#[test]
fn rebuild_holes_from_contours() {
    // outline + hole + island, all given as independent outlines
    let outline = rect_chain(0, 0, 100, 100);
    let hole = rect_chain(20, 20, 60, 60);
    let island = rect_chain(40, 40, 20, 20);

    let mut poly = ShapePolySet::new();
    poly.add_outline(&outline);
    poly.add_outline(&hole);
    poly.add_outline(&island);

    poly.rebuild_holes_from_contours();

    assert_eq!(poly.outline_count(), 2);
    let with_hole = (0..2)
        .find(|i| poly.hole_count(*i) == 1)
        .expect("expected one polygon with a hole");
    assert_eq!(poly.hole_count(with_hole), 1);
}

#[test]
fn collide_vertex_index_returned() {
    let data = CommonTestData::new();

    let mut closest = kicad_math::VertexIndex::default();
    assert!(data
        .holey_poly_set
        .collide_vertex(v(100, 100), Some(&mut closest), 0));
    assert_eq!(closest.polygon, 0);
    assert_eq!(closest.contour, 0);
    assert_eq!(closest.vertex, 0);

    let mut closest = kicad_math::VertexIndex::default();
    assert!(data
        .holey_poly_set
        .collide_edge(v(1, 11), Some(&mut closest), 2));
    assert_eq!(closest.polygon, 0);
}

#[test]
fn chamfered_inflate_area_monotonic() {
    // Inflate must be monotonic in area for every corner strategy
    use kicad_math::CornerStrategy::*;

    for strategy in [
        AllowAcuteCorners,
        ChamferAcuteCorners,
        RoundAcuteCorners,
        ChamferAllCorners,
        RoundAllCorners,
    ] {
        let mut a = ShapePolySet::from_outline(&ShapeLineChain::from_points(
            &[v(0, 0), v(10000, 0), v(0, 8000)],
            true,
        ));
        let area0 = a.area();
        a.inflate(500, strategy, 50, false);
        assert!(
            a.area() > area0,
            "inflate did not grow for {:?}: {} -> {}",
            strategy,
            area0,
            a.area()
        );
    }
}

#[test]
fn is_self_intersecting() {
    let mut poly = ShapePolySet::new();
    let bowtie = ShapeLineChain::from_points(
        &[v(0, 0), v(100, 100), v(100, 0), v(0, 100)],
        true,
    );
    poly.add_outline(&bowtie);
    assert!(poly.is_self_intersecting());
    assert!(poly.is_polygon_self_intersecting(0));

    let mut square = ShapePolySet::new();
    square.add_outline(&rect_chain(0, 0, 100, 100));
    assert!(!square.is_self_intersecting());
}

#[test]
fn convex_hull_basic() {
    // From convex_hull.cpp: hull of a point cloud, counter-clockwise order
    let pts = [
        v(0, 0),
        v(100, 0),
        v(100, 100),
        v(0, 100),
        v(50, 50), // interior
        v(50, -10),
    ];

    let mut hull: Vec<Vector2I> = Vec::new();
    kicad_math::build_convex_hull(&mut hull, &pts);

    let got: std::collections::BTreeSet<(i32, i32)> =
        hull.iter().map(|p| (p.x, p.y)).collect();
    let expected: std::collections::BTreeSet<(i32, i32)> =
        [(0, 0), (50, -10), (100, 0), (100, 100), (0, 100)]
            .into_iter()
            .collect();

    assert_eq!(got, expected);
}
