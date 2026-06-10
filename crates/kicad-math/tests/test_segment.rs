//! Ported from `qa/tests/libs/kimath/geometry/test_segment.cpp` (suite `Segment`).

use kicad_math::seg::Seg;
use kicad_math::vector2d::Vector2I;

fn seg(x1: i32, y1: i32, x2: i32, y2: i32) -> Seg {
    Seg::from_coords(x1, y1, x2, y2)
}

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

/// Predicate `SegCollideCorrect`.
fn seg_collide_correct(seg_a: &Seg, seg_b: &Seg, clearance: i32, exp: bool) -> bool {
    let a_to_b = seg_a.collide(seg_b, clearance, None);
    let b_to_a = seg_b.collide(seg_a, clearance, None);

    a_to_b == exp && b_to_a == exp
}

/// Predicate `SegDistanceCorrect`.
fn seg_distance_correct(seg_a: &Seg, seg_b: &Seg, exp: i32) -> bool {
    let a_to_b = seg_a.distance_seg(seg_b);
    let b_to_a = seg_b.distance_seg(seg_a);

    let mut ok = a_to_b == exp && b_to_a == exp;

    // Sanity check: the collision should be consistent with the distance
    ok = ok && seg_collide_correct(seg_a, seg_b, 0, exp == 0);

    ok
}

/// Predicate `SegVecDistanceCorrect`.
fn seg_vec_distance_correct(s: &Seg, vec: Vector2I, exp: i32) -> bool {
    let squared_distance = s.squared_distance(vec);
    assert!(squared_distance >= 0);

    let dist = s.distance(vec);
    dist == exp
}

/// Predicate `SegCollinearCorrect`.
fn seg_collinear_correct(seg_a: &Seg, seg_b: &Seg, exp: bool) -> bool {
    let a_to_b = seg_a.collinear(seg_b);
    let b_to_a = seg_b.collinear(seg_a);

    a_to_b == exp && b_to_a == exp
}

/// Predicate `SegParallelCorrect`.
fn seg_parallel_correct(seg_a: &Seg, seg_b: &Seg, exp: bool) -> bool {
    let a_to_b = seg_a.approx_parallel(seg_b, 1);
    let b_to_a = seg_b.approx_parallel(seg_a, 1);

    a_to_b == exp && b_to_a == exp
}

/// Predicate `SegPerpendicularCorrect`.
fn seg_perpendicular_correct(seg_a: &Seg, seg_b: &Seg, exp: bool) -> bool {
    let a_to_b = seg_a.approx_perpendicular(seg_b);
    let b_to_a = seg_b.approx_perpendicular(seg_a);

    a_to_b == exp && b_to_a == exp
}

#[test]
fn endpoint_ctor_mod() {
    let point_a = v(10, 20);
    let point_b = v(100, 200);

    let mut segment = Seg::new(point_a, point_b);

    assert_eq!(point_a, v(10, 20));
    assert_eq!(point_b, v(100, 200));

    segment.a += v(10, 10);
    segment.b += v(100, 100);

    assert_eq!(segment.a, v(20, 30));
    assert_eq!(segment.b, v(200, 300));
}

#[test]
fn seg_seg_distance() {
    let cases: &[(&str, Seg, Seg, i32)] = &[
        ("Parallel, 10 apart", seg(0, 0, 10, 0), seg(0, 10, 10, 10), 10),
        ("Non-parallel, 10 apart", seg(0, -5, 10, 0), seg(0, 10, 10, 10), 10),
        ("Co-incident", seg(0, 0, 30, 0), seg(10, 0, 20, 0), 0),
        ("Crossing", seg(0, -10, 0, 10), seg(-20, 0, 20, 0), 0),
        ("T-junction", seg(0, -10, 0, 10), seg(-20, 0, 0, 0), 0),
        ("T-junction (no touch)", seg(0, -10, 0, 10), seg(-20, 0, -2, 0), 2),
        ("Zero-length segment A", seg(0, 0, 0, 0), seg(10, 0, 20, 0), 10),
        ("Zero-length segment B", seg(10, 0, 20, 0), seg(0, 0, 0, 0), 10),
        ("Both zero-length", seg(0, 0, 0, 0), seg(10, 0, 10, 0), 10),
    ];

    for (name, seg_a, seg_b, exp_dist) in cases {
        assert!(seg_distance_correct(seg_a, seg_b, *exp_dist), "{name}");
    }
}

#[test]
fn seg_vec_distance() {
    let cases: &[(&str, Seg, Vector2I, i32)] = &[
        ("On endpoint", seg(0, 0, 10, 0), v(0, 0), 0),
        ("On segment", seg(0, 0, 10, 0), v(3, 0), 0),
        ("At side", seg(0, 0, 10, 0), v(3, 2), 2),
        ("At end (collinear)", seg(0, 0, 10, 0), v(12, 0), 2),
        (
            "At end (not collinear)",
            seg(0, 0, 1000, 0),
            v(1000 + 200, 200),
            282, // sqrt(200^2 + 200^2) = 282.8, rounded to nearest
        ),
        (
            "Issue 18473 (inside hit with rounding error)",
            seg(187360000, 42510000, 105796472, 42510000),
            v(106645000, 42510000),
            0,
        ),
        (
            "Straight line x distance",
            seg(187360000, 42510000, 105796472, 42510000),
            v(197360000, 42510000),
            10000000,
        ),
        (
            "Straight line -x distance",
            seg(187360000, 42510000, 105796472, 42510000),
            v(104796472, 42510000),
            1000000,
        ),
    ];

    for (name, s, vec, exp_dist) in cases {
        assert!(seg_vec_distance_correct(s, *vec, *exp_dist), "{name}");
    }
}

#[test]
fn seg_seg_collision() {
    let cases: &[(&str, Seg, Seg, i32, bool)] = &[
        ("Parallel, 10 apart, 5 clear", seg(0, 0, 10, 0), seg(0, 10, 10, 10), 5, false),
        ("Parallel, 10 apart, 10 clear", seg(0, 0, 10, 0), seg(0, 10, 10, 10), 10, false),
        ("Parallel, 10 apart, 11 clear", seg(0, 0, 10, 0), seg(0, 10, 10, 10), 11, true),
        ("T-junction, 2 apart, 2 clear", seg(0, -10, 0, 0), seg(-20, 0, -2, 0), 2, false),
        ("T-junction, 2 apart, 3 clear", seg(0, -10, 0, 0), seg(-20, 0, -2, 0), 3, true),
        ("Zero-length segment A, 10 apart", seg(0, 0, 0, 0), seg(10, 0, 20, 0), 0, false),
        ("Zero-length segment A, 10 apart, 9 clear", seg(0, 0, 0, 0), seg(10, 0, 20, 0), 9, false),
        ("Zero-length segment A, 10 apart, 10 clear", seg(0, 0, 0, 0), seg(10, 0, 20, 0), 10, false),
        ("Zero-length segment A, 10 apart, 11 clear", seg(0, 0, 0, 0), seg(10, 0, 20, 0), 11, true),
        ("Zero-length segment B, 10 apart", seg(10, 0, 20, 0), seg(0, 0, 0, 0), 0, false),
        ("Both zero-length, same point", seg(5, 5, 5, 5), seg(5, 5, 5, 5), 0, true),
        ("Both zero-length, 10 apart", seg(0, 0, 0, 0), seg(10, 0, 10, 0), 0, false),
        ("Zero-length on segment", seg(5, 0, 5, 0), seg(0, 0, 10, 0), 0, true),
        ("Zero-length near segment, x overlaps but y differs", seg(5, 5, 5, 5), seg(0, 0, 10, 0), 0, false),
        ("Zero-length near segment, 4 clear", seg(5, 5, 5, 5), seg(0, 0, 10, 0), 4, false),
        ("Zero-length near segment, 5 clear", seg(5, 5, 5, 5), seg(0, 0, 10, 0), 5, false),
        ("Zero-length near segment, 6 clear", seg(5, 5, 5, 5), seg(0, 0, 10, 0), 6, true),
    ];

    for (name, seg_a, seg_b, clearance, exp_coll) in cases {
        assert!(
            seg_collide_correct(seg_a, seg_b, *clearance, *exp_coll),
            "{name}"
        );
    }
}

#[test]
fn seg_seg_collinear() {
    let cases: &[(&str, Seg, Seg, bool)] = &[
        ("coincident", seg(0, 0, 10, 0), seg(0, 0, 10, 0), true),
        ("end-to-end", seg(0, 0, 10, 0), seg(10, 0, 20, 0), true),
        ("In segment", seg(0, 0, 10, 0), seg(4, 0, 7, 0), true),
        ("At side, parallel", seg(0, 0, 10, 0), seg(4, 1, 7, 1), false),
        ("crossing", seg(0, 0, 10, 0), seg(5, -5, 5, 5), false),
    ];

    for (name, seg_a, seg_b, exp) in cases {
        assert!(seg_collinear_correct(seg_a, seg_b, *exp), "{name}");
    }
}

#[test]
fn seg_seg_parallel() {
    let cases: &[(&str, Seg, Seg, bool)] = &[
        ("coincident", seg(0, 0, 10, 0), seg(0, 0, 10, 0), true),
        ("end-to-end", seg(0, 0, 10, 0), seg(10, 0, 20, 0), true),
        ("In segment", seg(0, 0, 10, 0), seg(4, 0, 7, 0), true),
        ("At side, parallel", seg(0, 0, 10, 0), seg(4, 1, 7, 1), true),
        ("crossing", seg(0, 0, 10, 0), seg(5, -5, 5, 5), false),
    ];

    for (name, seg_a, seg_b, exp) in cases {
        assert!(seg_parallel_correct(seg_a, seg_b, *exp), "{name}");
    }
}

#[test]
fn seg_seg_perpendicular() {
    let cases: &[(&str, Seg, Seg, bool)] = &[
        ("coincident", seg(0, 0, 10, 0), seg(0, 0, 10, 0), false),
        ("end-to-end", seg(0, 0, 10, 0), seg(10, 0, 20, 0), false),
        ("In segment", seg(0, 0, 10, 0), seg(4, 0, 7, 0), false),
        ("At side, parallel", seg(0, 0, 10, 0), seg(4, 1, 7, 1), false),
        ("crossing 45 deg", seg(0, 0, 10, 0), seg(0, 0, 5, 5), false),
        ("very nearly perpendicular", seg(0, 0, 10, 0), seg(0, 0, 1, 10), true), // allow error margin of 1 IU
        ("not really perpendicular", seg(0, 0, 10, 0), seg(0, 0, 3, 10), false),
        ("perpendicular", seg(0, 0, 10, 0), seg(0, 0, 0, 10), true),
        ("perpendicular not intersecting", seg(0, 0, 10, 0), seg(15, 5, 15, 10), true),
    ];

    for (name, seg_a, seg_b, exp) in cases {
        assert!(seg_perpendicular_correct(seg_a, seg_b, *exp), "{name}");
    }
}

type SegAndPointCase = (&'static str, (i32, i32, i32, i32), (i32, i32));

const SEGMENT_AND_POINT_CASES: &[SegAndPointCase] = &[
    ("Horizontal: point on edge of seg", (0, 0, 10, 0), (0, 0)),
    ("Horizontal: point in middle of seg", (0, 0, 10, 0), (5, 0)),
    ("Horizontal: point outside seg", (0, 0, 10, 0), (20, 20)),
    ("Vertical: point on edge of seg", (0, 0, 0, 10), (0, 0)),
    ("Vertical: point in middle of seg", (0, 0, 0, 10), (0, 5)),
    ("Vertical: point outside seg", (0, 0, 0, 10), (20, 20)),
];

#[test]
fn seg_create_parallel() {
    for (name, (x1, y1, x2, y2), (px, py)) in SEGMENT_AND_POINT_CASES {
        let s = seg(*x1, *y1, *x2, *y2);
        let p = v(*px, *py);
        let par = s.parallel_seg(p);

        assert!(seg_parallel_correct(&par, &s, true), "{name}");
        assert!(seg_vec_distance_correct(&par, p, 0), "{name}");
    }
}

#[test]
fn seg_create_perpendicular() {
    for (name, (x1, y1, x2, y2), (px, py)) in SEGMENT_AND_POINT_CASES {
        let s = seg(*x1, *y1, *x2, *y2);
        let p = v(*px, *py);
        let perpendicular = s.perpendicular_seg(p);

        assert!(seg_perpendicular_correct(&perpendicular, &s, true), "{name}");
        assert!(seg_vec_distance_correct(&perpendicular, p, 0), "{name}");
    }
}

#[test]
fn line_distance() {
    let s = seg(0, 0, 10, 0);

    assert_eq!(s.line_distance(v(5, 0), false), 0);
    assert_eq!(s.line_distance(v(5, 8), false), 8);
}

#[test]
fn line_distance_sided() {
    let s = seg(0, 0, 10, 0);

    assert_eq!(s.line_distance(v(5, 8), true), 8);
    assert_eq!(s.line_distance(v(5, -8), true), -8);
}

struct SegSegIntersectCase {
    name: &'static str,
    seg_a: Seg,
    seg_b: Seg,
    ignore_endpoints: bool,
    lines: bool,
    exp_intersect: bool,
    exp_point: Vector2I,
}

fn seg_intersect_correct(c: &SegSegIntersectCase) -> bool {
    let result_a = c.seg_a.intersect(&c.seg_b, c.ignore_endpoints, c.lines);
    let result_b = c.seg_b.intersect(&c.seg_a, c.ignore_endpoints, c.lines);

    let intersects_a = result_a.is_some();
    let intersects_b = result_b.is_some();

    let mut ok = intersects_a == c.exp_intersect && intersects_b == c.exp_intersect;

    if intersects_a != intersects_b {
        ok = false;
    }

    // Check intersection point if intersection was expected
    if ok && c.exp_intersect && c.exp_point != Vector2I::default() {
        // Allow some tolerance for intersection point calculation
        let tolerance = 1;

        match (result_a, result_b) {
            (Some(point_a), Some(point_b)) => {
                ok = (point_a.x - c.exp_point.x).abs() <= tolerance
                    && (point_a.y - c.exp_point.y).abs() <= tolerance
                    && (point_b.x - c.exp_point.x).abs() <= tolerance
                    && (point_b.y - c.exp_point.y).abs() <= tolerance;
            }
            _ => ok = false,
        }
    }

    ok
}

#[test]
fn seg_seg_intersection() {
    #[rustfmt::skip]
    let cases = [
        // Basic crossing cases
        SegSegIntersectCase { name: "Crossing at origin", seg_a: seg(-10, 0, 10, 0), seg_b: seg(0, -10, 0, 10), ignore_endpoints: false, lines: false, exp_intersect: true, exp_point: v(0, 0) },
        SegSegIntersectCase { name: "Crossing at (5,5)", seg_a: seg(0, 5, 10, 5), seg_b: seg(5, 0, 5, 10), ignore_endpoints: false, lines: false, exp_intersect: true, exp_point: v(5, 5) },
        SegSegIntersectCase { name: "T-junction intersection", seg_a: seg(0, 0, 10, 0), seg_b: seg(5, -5, 5, 0), ignore_endpoints: false, lines: false, exp_intersect: true, exp_point: v(5, 0) },
        // Non-intersecting cases
        SegSegIntersectCase { name: "Parallel segments", seg_a: seg(0, 0, 10, 0), seg_b: seg(0, 5, 10, 5), ignore_endpoints: false, lines: false, exp_intersect: false, exp_point: v(0, 0) },
        SegSegIntersectCase { name: "Separated segments", seg_a: seg(0, 0, 5, 0), seg_b: seg(10, 0, 15, 0), ignore_endpoints: false, lines: false, exp_intersect: false, exp_point: v(0, 0) },
        SegSegIntersectCase { name: "Lines would intersect, but segments don't", seg_a: seg(0, 0, 2, 0), seg_b: seg(5, -5, 5, 5), ignore_endpoints: false, lines: false, exp_intersect: false, exp_point: v(0, 0) },
        // Endpoint intersection cases
        SegSegIntersectCase { name: "Endpoint touching - should intersect", seg_a: seg(0, 0, 10, 0), seg_b: seg(10, 0, 20, 0), ignore_endpoints: false, lines: false, exp_intersect: true, exp_point: v(10, 0) },
        SegSegIntersectCase { name: "Endpoint touching - ignore endpoints", seg_a: seg(0, 0, 10, 0), seg_b: seg(10, 0, 20, 0), ignore_endpoints: true, lines: false, exp_intersect: false, exp_point: v(0, 0) },
        SegSegIntersectCase { name: "Endpoint touching at angle", seg_a: seg(0, 0, 10, 0), seg_b: seg(10, 0, 15, 5), ignore_endpoints: false, lines: false, exp_intersect: true, exp_point: v(10, 0) },
        // Collinear cases
        SegSegIntersectCase { name: "Collinear overlapping segments", seg_a: seg(0, 0, 10, 0), seg_b: seg(5, 0, 15, 0), ignore_endpoints: false, lines: false, exp_intersect: true, exp_point: v(7, 0) },
        SegSegIntersectCase { name: "Collinear non-overlapping segments", seg_a: seg(0, 0, 5, 0), seg_b: seg(10, 0, 15, 0), ignore_endpoints: false, lines: false, exp_intersect: false, exp_point: v(0, 0) },
        SegSegIntersectCase { name: "Collinear touching at endpoint", seg_a: seg(0, 0, 10, 0), seg_b: seg(10, 0, 20, 0), ignore_endpoints: false, lines: false, exp_intersect: true, exp_point: v(10, 0) },
        SegSegIntersectCase { name: "Collinear contained segment", seg_a: seg(0, 0, 20, 0), seg_b: seg(5, 0, 15, 0), ignore_endpoints: false, lines: false, exp_intersect: true, exp_point: v(10, 0) },
        SegSegIntersectCase { name: "Collinear vertical overlapping", seg_a: seg(5, 0, 5, 10), seg_b: seg(5, 5, 5, 15), ignore_endpoints: false, lines: false, exp_intersect: true, exp_point: v(5, 7) },
        // Line mode cases (infinite lines)
        SegSegIntersectCase { name: "Lines intersect, segments don't", seg_a: seg(0, 0, 2, 0), seg_b: seg(5, -5, 5, 5), ignore_endpoints: false, lines: true, exp_intersect: true, exp_point: v(5, 0) },
        SegSegIntersectCase { name: "Parallel lines (infinite)", seg_a: seg(0, 0, 10, 0), seg_b: seg(0, 5, 10, 5), ignore_endpoints: false, lines: true, exp_intersect: false, exp_point: v(0, 0) },
        SegSegIntersectCase { name: "Collinear lines (infinite)", seg_a: seg(0, 0, 10, 0), seg_b: seg(20, 0, 30, 0), ignore_endpoints: false, lines: true, exp_intersect: true, exp_point: v(10, 0) },
        // Edge cases
        SegSegIntersectCase { name: "Zero-length segment intersection", seg_a: seg(5, 5, 5, 5), seg_b: seg(0, 5, 10, 5), ignore_endpoints: false, lines: false, exp_intersect: true, exp_point: v(5, 5) },
        SegSegIntersectCase { name: "Both zero-length, same point", seg_a: seg(5, 5, 5, 5), seg_b: seg(5, 5, 5, 5), ignore_endpoints: false, lines: false, exp_intersect: true, exp_point: v(5, 5) },
        SegSegIntersectCase { name: "Both zero-length, different points", seg_a: seg(5, 5, 5, 5), seg_b: seg(10, 10, 10, 10), ignore_endpoints: false, lines: false, exp_intersect: false, exp_point: v(0, 0) },
        // Diagonal intersection cases
        SegSegIntersectCase { name: "45-degree crossing", seg_a: seg(0, 0, 10, 10), seg_b: seg(0, 10, 10, 0), ignore_endpoints: false, lines: false, exp_intersect: true, exp_point: v(5, 5) },
        SegSegIntersectCase { name: "Arbitrary angle crossing", seg_a: seg(0, 0, 6, 8), seg_b: seg(0, 8, 6, 0), ignore_endpoints: false, lines: false, exp_intersect: true, exp_point: v(3, 4) },
        // Bounding box optimization test cases
        SegSegIntersectCase { name: "Far apart horizontal segments", seg_a: seg(0, 0, 10, 0), seg_b: seg(100, 0, 110, 0), ignore_endpoints: false, lines: false, exp_intersect: false, exp_point: v(0, 0) },
        SegSegIntersectCase { name: "Far apart vertical segments", seg_a: seg(0, 0, 0, 10), seg_b: seg(0, 100, 0, 110), ignore_endpoints: false, lines: false, exp_intersect: false, exp_point: v(0, 0) },
        SegSegIntersectCase { name: "Far apart diagonal segments", seg_a: seg(0, 0, 10, 10), seg_b: seg(100, 100, 110, 110), ignore_endpoints: false, lines: false, exp_intersect: false, exp_point: v(0, 0) },
    ];

    for c in &cases {
        assert!(seg_intersect_correct(c), "{}", c.name);
    }
}

#[test]
fn intersect_large_coordinates() {
    // Test with large coordinates to verify overflow protection
    let seg_a = seg(1000000000, 0, -1000000000, 0);
    let seg_b = seg(0, 1000000000, 0, -1000000000);

    let intersection = seg_a.intersect(&seg_b, false, false);

    assert!(intersection.is_some());
    let p = intersection.unwrap();
    assert_eq!(p.x, 0);
    assert_eq!(p.y, 0);
}

#[test]
fn intersect_overflow_detection() {
    // Test intersection that would overflow coordinate range; must not panic.
    let max_coord = i32::MAX;

    let seg_a = seg(0, 0, max_coord, max_coord);
    let seg_b = seg(max_coord, 0, 0, max_coord);

    // This should either work or return None due to overflow protection
    let _intersection = seg_a.intersect(&seg_b, false, false);
}

#[test]
fn intersect_precision_edge_cases() {
    let seg_a = seg(0, 0, 1000000, 1);
    let seg_b = seg(500000, -1, 500000, 2);

    let intersection = seg_a.intersect(&seg_b, false, false);

    assert!(intersection.is_some());
    let p = intersection.unwrap();
    // The intersection should be very close to (500000, 0.5)
    assert_eq!(p.x, 500000);
    assert!(p.y >= 0 && p.y <= 1);
}

#[test]
fn intersect_ignore_endpoints_edge_cases() {
    let seg_a = seg(0, 0, 10, 0);
    let seg_b = seg(5, -5, 5, 5);

    // Normal intersection should work
    let intersection1 = seg_a.intersect(&seg_b, false, false);
    assert_eq!(intersection1, Some(v(5, 0)));

    // Should still work when ignoring endpoints (this is a middle intersection)
    let intersection2 = seg_a.intersect(&seg_b, true, false);
    assert_eq!(intersection2, Some(v(5, 0)));

    // Test actual endpoint intersection
    let seg_c = seg(10, 0, 20, 0);
    let intersection3 = seg_a.intersect(&seg_c, false, false);
    assert_eq!(intersection3, Some(v(10, 0)));

    // Should not intersect when ignoring endpoints
    let intersection4 = seg_a.intersect(&seg_c, true, false);
    assert!(intersection4.is_none());
}

#[test]
fn intersect_collinear_regression_tests() {
    // horizontal segments with partial overlap
    let seg1 = seg(0, 5, 10, 5);
    let seg2 = seg(5, 5, 15, 5);

    let intersection = seg1.intersect(&seg2, false, false).unwrap();
    assert_eq!(intersection.y, 5);
    assert!(intersection.x >= 5 && intersection.x <= 10); // Should be in overlap region

    // vertical segments with complete overlap (one contained in other)
    let seg3 = seg(3, 0, 3, 20);
    let seg4 = seg(3, 5, 3, 15);

    let intersection2 = seg3.intersect(&seg4, false, false).unwrap();
    assert_eq!(intersection2.x, 3);
    assert!(intersection2.y >= 5 && intersection2.y <= 15);

    // diagonal collinear segments
    let seg5 = seg(0, 0, 10, 10);
    let seg6 = seg(5, 5, 15, 15);

    let intersection3 = seg5.intersect(&seg6, false, false).unwrap();
    assert!(intersection3.x >= 5 && intersection3.x <= 10);
    assert!(intersection3.y >= 5 && intersection3.y <= 10);
    assert_eq!(intersection3.x, intersection3.y); // Should maintain diagonal relationship

    // collinear segments that touch only at endpoints
    let seg7 = seg(0, 0, 5, 0);
    let seg8 = seg(5, 0, 10, 0);

    let intersection4 = seg7.intersect(&seg8, false, false);
    assert_eq!(intersection4, Some(v(5, 0)));

    // Same test but ignoring endpoints
    let intersection5 = seg7.intersect(&seg8, true, false);
    assert!(intersection5.is_none());

    // collinear segments that don't overlap
    let seg9 = seg(0, 0, 5, 0);
    let seg10 = seg(10, 0, 15, 0);

    let intersection6 = seg9.intersect(&seg10, false, false);
    assert!(intersection6.is_none());
}

#[test]
fn intersect_bounding_box_optimization() {
    // Segments that are clearly separated - should be rejected quickly
    let seg1 = seg(0, 0, 10, 10);
    let seg2 = seg(100, 100, 110, 110);

    assert!(seg1.intersect(&seg2, false, false).is_none());

    // Segments with overlapping bounding boxes but no intersection
    let seg3 = seg(0, 0, 10, 0);
    let seg4 = seg(5, 5, 15, 5);

    assert!(seg3.intersect(&seg4, false, false).is_none());

    // Segments with touching bounding boxes and actual intersection
    let seg5 = seg(0, 0, 10, 10);
    let seg6 = seg(10, 0, 0, 10);

    let intersection3 = seg5.intersect(&seg6, false, false);
    assert_eq!(intersection3, Some(v(5, 5)));
}

#[test]
fn intersect_line_vs_segment_mode() {
    let seg1 = seg(0, 0, 5, 0);
    let seg2 = seg(10, -5, 10, 5);

    // In segment mode, these don't intersect
    assert!(seg1.intersect(&seg2, false, false).is_none());

    // In line mode, they should intersect
    let line_intersect = seg1.intersect(&seg2, false, true);
    assert_eq!(line_intersect, Some(v(10, 0)));

    // Test collinear case in line mode
    let seg3 = seg(0, 0, 10, 0);
    let seg4 = seg(20, 0, 30, 0);

    // Segments don't intersect
    assert!(seg3.intersect(&seg4, false, false).is_none());

    // Lines (infinite) do intersect (collinear)
    assert!(seg3.intersect(&seg4, false, true).is_some());
}

#[test]
fn intersect_numerical_stability() {
    // Very small segments
    let seg1 = seg(0, 0, 1, 1);
    let seg2 = seg(0, 1, 1, 0);

    let intersection = seg1.intersect(&seg2, false, false).unwrap();
    assert!(intersection.x >= 0 && intersection.x <= 1);
    assert!(intersection.y >= 0 && intersection.y <= 1);

    // Nearly parallel segments
    let seg3 = seg(0, 0, 1000, 1);
    let seg4 = seg(0, 1, 1000, 2);

    assert!(seg3.intersect(&seg4, false, false).is_none());

    // Segments that intersect at a very acute angle
    let seg5 = seg(0, 0, 1000000, 1);
    let seg6 = seg(500000, -1, 500000, 2);

    let intersection3 = seg5.intersect(&seg6, false, false).unwrap();
    assert_eq!(intersection3.x, 500000);
}

#[test]
fn intersect_zero_length_segments() {
    let point1 = v(5, 5);
    let point2 = v(10, 10);

    let point_seg1 = Seg::new(point1, point1); // Zero-length segment (point)
    let point_seg2 = Seg::new(point2, point2); // Another zero-length segment
    let normal_seg = seg(0, 5, 10, 5); // Normal segment

    // Point intersecting with normal segment
    let intersection1 = point_seg1.intersect(&normal_seg, false, false);
    assert_eq!(intersection1, Some(point1));

    // Point not intersecting with normal segment
    assert!(point_seg2.intersect(&normal_seg, false, false).is_none());

    // Two points at same location
    let point_seg3 = Seg::new(point1, point1);
    let intersection3 = point_seg1.intersect(&point_seg3, false, false);
    assert_eq!(intersection3, Some(point1));

    // Two points at different locations
    assert!(point_seg1.intersect(&point_seg2, false, false).is_none());

    // Point on line (infinite mode)
    let line_seg = seg(0, 0, 1, 1); // Diagonal line segment
    let point_on_line = seg(100, 100, 100, 100); // Point on extended line

    assert!(point_on_line.intersect(&line_seg, false, false).is_none()); // Point not on segment

    let intersection6 = point_on_line.intersect(&line_seg, false, true);
    assert_eq!(intersection6, Some(v(100, 100))); // Point on infinite line
}

fn seg_line_intersect_correct(
    s: &Seg,
    slope: f64,
    offset: f64,
    exp_intersect: bool,
    exp_point: Vector2I,
) -> bool {
    let intersection = s.intersects_line(slope, offset);

    let intersects = intersection.is_some();
    let mut ok = intersects == exp_intersect;

    if ok && exp_intersect && exp_point != Vector2I::default() {
        let tolerance = 1;
        let p = intersection.unwrap();
        ok = (p.x - exp_point.x).abs() <= tolerance && (p.y - exp_point.y).abs() <= tolerance;
    }

    ok
}

#[test]
fn seg_line_intersection() {
    #[rustfmt::skip]
    let cases: &[(&str, Seg, f64, f64, bool, Vector2I)] = &[
        // Basic intersection cases
        ("Horizontal segment, diagonal line", seg(0, 5, 10, 5), 1.0, 0.0, true, v(5, 5)),
        ("Vertical segment, horizontal line", seg(5, 0, 5, 10), 0.0, 3.0, true, v(5, 3)),
        ("Diagonal segment, horizontal line crossing", seg(0, 0, 10, 10), 0.0, 5.0, true, v(5, 5)),
        ("Diagonal segment, vertical line (steep slope)", seg(0, 0, 10, 10), 1000.0, -5000.0, true, v(5, 5)),
        // Non-intersecting cases
        ("Horizontal segment, parallel horizontal line", seg(0, 5, 10, 5), 0.0, 10.0, false, v(0, 0)),
        ("Diagonal segment, parallel line", seg(0, 0, 10, 10), 1.0, 5.0, false, v(0, 0)),
        ("Segment above line", seg(0, 10, 10, 10), 0.0, 5.0, false, v(0, 0)),
        ("Segment to left of steep line", seg(0, 0, 2, 2), 1.0, 10.0, false, v(0, 0)),
        // Collinear cases (segment lies on line)
        ("Horizontal segment on horizontal line", seg(0, 5, 10, 5), 0.0, 5.0, true, v(5, 5)),
        ("Diagonal segment on diagonal line", seg(0, 0, 10, 10), 1.0, 0.0, true, v(5, 5)),
        ("Vertical segment, any line slope (collinear impossible)", seg(5, 0, 5, 10), 2.0, -5.0, true, v(5, 5)),
        // Edge cases
        ("Zero-length segment (point) on line", seg(3, 7, 3, 7), 2.0, 1.0, true, v(3, 7)),
        ("Zero-length segment (point) not on line", seg(3, 5, 3, 5), 2.0, 1.0, false, v(0, 0)),
        ("Line with zero slope (horizontal)", seg(0, 0, 10, 5), 0.0, 2.5, true, v(5, 2)),
        ("Very steep positive slope", seg(0, 0, 10, 1), 100.0, -250.0, true, v(2, 0)),
        ("Very steep negative slope", seg(0, 0, 10, 10), -100.0, 505.0, true, v(5, 5)),
        ("Fractional slope", seg(0, 0, 12, 8), 0.5, 1.0, true, v(6, 4)),
        // Endpoint intersections
        ("Line passes through segment start point", seg(2, 3, 80, 90), 1.0, 1.0, true, v(2, 3)),
        ("Line passes through segment end point", seg(20, 30, 8, 9), 1.0, 1.0, true, v(8, 9)),
        ("Line intersects near endpoint", seg(0, 0, 10, 0), 0.0, 0.0, true, v(5, 0)),
        // Precision edge cases
        ("Nearly parallel lines", seg(0, 0, 1000, 1), 0.0011, -0.05, true, v(500, 1)),
        ("Line intersection outside segment bounds", seg(5, 5, 10, 10), 1.0, -10.0, false, v(0, 0)),
    ];

    for (name, s, slope, offset, exp_intersect, exp_point) in cases {
        assert!(
            seg_line_intersect_correct(s, *slope, *offset, *exp_intersect, *exp_point),
            "{name}"
        );
    }
}

#[test]
fn intersect_line_vertical_segments() {
    let vertical_seg = seg(5, 0, 5, 10);

    // Horizontal line intersecting vertical segment
    assert_eq!(vertical_seg.intersects_line(0.0, 7.0), Some(v(5, 7)));

    // Diagonal line intersecting vertical segment
    assert_eq!(vertical_seg.intersects_line(2.0, -5.0), Some(v(5, 5))); // At x=5: y = 2*5 - 5 = 5

    // Line that misses vertical segment
    assert!(vertical_seg.intersects_line(1.0, 20.0).is_none());
}

#[test]
fn intersect_line_vertical_segments_correction() {
    let vertical_seg = seg(5, 0, 5, 10);

    // Line that misses vertical segment (intersection outside y-range)
    assert!(vertical_seg.intersects_line(1.0, 20.0).is_none()); // At x=5: y = 25, outside [0,10]

    // Line that intersects within segment bounds
    assert_eq!(vertical_seg.intersects_line(0.5, 2.0), Some(v(5, 5))); // 4.5 rounds up to 5
}

#[test]
fn intersect_line_parallel_detection() {
    let horizontal_seg = seg(0, 5, 10, 5);

    // Parallel but not collinear
    assert!(horizontal_seg.intersects_line(0.0, 8.0).is_none());

    // Collinear (segment lies on line)
    assert_eq!(horizontal_seg.intersects_line(0.0, 5.0), Some(v(5, 5))); // Midpoint

    let diagonal_seg = seg(0, 0, 10, 10);

    // Parallel but offset
    assert!(diagonal_seg.intersects_line(1.0, 3.0).is_none());

    // Collinear
    assert_eq!(diagonal_seg.intersects_line(1.0, 0.0), Some(v(5, 5))); // Midpoint
}

#[test]
fn intersect_line_precision_edge_cases() {
    // Very shallow segment with steep line
    let shallow_seg = seg(0, 100, 1000000, 101);

    if let Some(p) = shallow_seg.intersects_line(1000.0, -499900.0) {
        assert!(p.x >= 0 && p.x <= 1000000);
        assert!(p.y >= 100 && p.y <= 101);
    }

    // Test with very large coordinates
    let large_seg = seg(1000000, 1000000, 2000000, 2000000);
    assert_eq!(
        large_seg.intersects_line(1.0, 0.0),
        Some(v(1500000, 1500000))
    ); // Midpoint
}

#[test]
fn intersect_line_zero_length_segments() {
    let point = v(10, 20);
    let point_seg = Seg::new(point, point);

    // Point lies on line
    assert_eq!(point_seg.intersects_line(2.0, 0.0), Some(point)); // (10, 20) on y = 2x

    // Point does not lie on line
    assert!(point_seg.intersects_line(3.0, 0.0).is_none());

    // Point on horizontal line
    assert_eq!(point_seg.intersects_line(0.0, 20.0), Some(point));
}
