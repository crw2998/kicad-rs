//! Ported from `qa/tests/libs/kimath/geometry/test_circle.cpp` (suite `Circle`).

use kicad_math::circle::Circle;
use kicad_math::seg::Seg;
use kicad_math::shape::MIN_PRECISION_IU;
use kicad_math::util::kiround_i32;
use kicad_math::vector2d::Vector2I;

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

fn min_precision_45deg() -> i32 {
    // NOTE(kicad parity): the C++ test uses the literal 0.7071, not M_SQRT1_2.
    #[allow(clippy::approx_constant)]
    const SQRT1_2_LITERAL: f64 = 0.7071;
    kiround_i32(MIN_PRECISION_IU as f64 * SQRT1_2_LITERAL)
}

fn compare_length(a: i32, b: i32) -> bool {
    if a > b + MIN_PRECISION_IU {
        false
    } else {
        a >= b - MIN_PRECISION_IU
    }
}

fn compare_vector2i(a: Vector2I, b: Vector2I) -> bool {
    compare_length(a.x, b.x) && compare_length(a.y, b.y)
}

/// `KI_TEST::CheckUnorderedMatches` equivalent.
fn check_unordered_matches(expected: &[Vector2I], actual: &[Vector2I]) {
    assert_eq!(expected.len(), actual.len(), "expected {expected:?}, got {actual:?}");

    for e in expected {
        assert!(
            actual.iter().any(|a| compare_vector2i(*e, *a)),
            "expected point {e:?} not found in {actual:?}"
        );
    }
}

#[test]
fn parameter_ctor_mod() {
    let center = v(10, 20);
    let radius = 10;

    let mut circle = Circle::new(center, radius);

    assert_eq!(circle.center, v(10, 20));
    assert_eq!(circle.radius, 10);

    circle.center += v(10, 10);
    circle.radius += 20;

    assert_eq!(circle.center, v(20, 30));
    assert_eq!(circle.radius, 30);
}

#[test]
fn contains() {
    let p45 = min_precision_45deg();

    let cases: &[(&str, Circle, Vector2I, bool)] = &[
        ("on center", Circle::new(v(100, 100), 200), v(100, 100), false),
        ("0 deg", Circle::new(v(100, 100), 200), v(300, 100), true),
        (
            "0 deg, allowed tolerance pos",
            Circle::new(v(100, 100), 200),
            v(100, 300 + MIN_PRECISION_IU),
            true,
        ),
        (
            "0 deg, allowed tolerance neg",
            Circle::new(v(100, 100), 200),
            v(100, 300 - MIN_PRECISION_IU),
            true,
        ),
        (
            "0 deg, allowed tolerance pos + 1",
            Circle::new(v(100, 100), 200),
            v(100, 300 + MIN_PRECISION_IU + 1),
            false,
        ),
        (
            "0 deg, allowed tolerance neg - 1",
            Circle::new(v(100, 100), 200),
            v(100, 300 - MIN_PRECISION_IU - 1),
            false,
        ),
        ("45 deg", Circle::new(v(100, 100), 200), v(241, 241), true),
        (
            "45 deg, allowed tolerance pos",
            Circle::new(v(100, 100), 200),
            v(241 + p45, 241 + p45),
            true,
        ),
        (
            "45 deg, allowed tolerance pos + 1",
            Circle::new(v(100, 100), 200),
            v(241 + p45 + 1, 241 + p45 + 1),
            false,
        ),
        ("90 deg", Circle::new(v(100, 100), 200), v(100, 300), true),
        ("180 deg", Circle::new(v(100, 100), 200), v(-100, 100), true),
        ("270 deg", Circle::new(v(100, 100), 200), v(100, -100), true),
    ];

    for (name, circle, point, exp) in cases {
        assert_eq!(circle.contains(*point), *exp, "{name}");
    }
}

#[test]
fn nearest_point() {
    let cases: &[(&str, Circle, Vector2I, Vector2I)] = &[
        // special case: when at the circle center, return a point on the x axis
        ("on center", Circle::new(v(10, 10), 20), v(10, 10), v(30, 10)),
        ("inside", Circle::new(v(10, 10), 20), v(10, 20), v(10, 30)),
        ("outside", Circle::new(v(10, 10), 20), v(10, 50), v(10, 30)),
        ("angled", Circle::new(v(10, 10), 20), v(50, 50), v(24, 24)),
    ];

    for (name, circle, point, exp) in cases {
        assert_eq!(circle.nearest_point(*point), *exp, "{name}");
    }
}

#[test]
fn intersect_circle() {
    let cases: &[(&str, Circle, Circle, &[Vector2I])] = &[
        (
            "two point aligned",
            Circle::new(v(10, 10), 20),
            Circle::new(v(10, 45), 20),
            &[Vector2I { x: 0, y: 27 }, Vector2I { x: 21, y: 27 }],
        ),
        (
            "two point angled",
            Circle::new(v(10, 10), 20),
            Circle::new(v(20, 20), 20),
            &[Vector2I { x: 2, y: 28 }, Vector2I { x: 28, y: 2 }],
        ),
        (
            "tangent aligned, external",
            Circle::new(v(10, 10), 20),
            Circle::new(v(10, 50), 20),
            &[Vector2I { x: 10, y: 30 }],
        ),
        (
            "tangent aligned, internal",
            Circle::new(v(10, 10), 40),
            Circle::new(v(10, 30), 20),
            &[Vector2I { x: 10, y: 50 }],
        ),
        (
            "no intersection",
            Circle::new(v(10, 10), 20),
            Circle::new(v(10, 51), 20),
            &[],
        ),
        (
            "KiROUND overflow 1",
            Circle::new(v(44798001, -94001999), 200001),
            Circle::new(v(44797999, -94001999), 650001),
            &[],
        ),
        (
            "KiROUND overflow 2",
            Circle::new(v(50747999, -92402001), 650001),
            Circle::new(v(50748001, -92402001), 200001),
            &[],
        ),
        (
            "KiROUND overflow 3",
            Circle::new(v(43947999, -92402001), 650001),
            Circle::new(v(43948001, -92402001), 200001),
            &[],
        ),
        (
            "KiROUND overflow 4",
            Circle::new(v(46497999, -94001999), 200001),
            Circle::new(v(46498001, -94001999), 650001),
            &[],
        ),
        (
            "Co-centered, same radius", // Exercise d=0
            Circle::new(v(205999999, 136367974), 3742026),
            Circle::new(v(205999999, 136367974), 3742026),
            &[],
        ),
    ];

    for (name, c1, c2, exp) in cases {
        let ret1 = c1.intersect_circle(c2);
        check_unordered_matches(exp, &ret1);

        // Test the other direction
        let ret2 = c2.intersect_circle(c1);
        check_unordered_matches(exp, &ret2);
        let _ = name;
    }
}

#[test]
fn intersect_seg() {
    let cases: &[(&str, Circle, Seg, &[Vector2I])] = &[
        (
            "two point aligned",
            Circle::new(v(0, 0), 20),
            Seg::new(v(10, -40), v(10, 40)),
            &[Vector2I { x: 10, y: -17 }, Vector2I { x: 10, y: 17 }],
        ),
        (
            "two point angled",
            Circle::new(v(0, 0), 20),
            Seg::new(v(-20, -40), v(20, 40)),
            &[Vector2I { x: 8, y: 17 }, Vector2I { x: -8, y: -17 }],
        ),
        (
            "tangent",
            Circle::new(v(0, 0), 20),
            Seg::new(v(20, 0), v(20, 40)),
            &[Vector2I { x: 20, y: 0 }],
        ),
        (
            "no intersection",
            Circle::new(v(0, 0), 20),
            Seg::new(v(25, 0), v(25, 40)),
            &[],
        ),
        (
            "no intersection: seg end points inside circle",
            Circle::new(v(0, 0), 20),
            Seg::new(v(0, 10), v(0, -10)),
            &[],
        ),
    ];

    for (name, circle, s, exp) in cases {
        let ret = circle.intersect_seg(s);
        assert_eq!(exp.len(), ret.len(), "{name}");
        check_unordered_matches(exp, &ret);
    }
}

#[test]
fn intersect_line() {
    let cases: &[(&str, Circle, Seg, &[Vector2I])] = &[
        (
            "two point aligned",
            Circle::new(v(0, 0), 20),
            Seg::new(v(10, 45), v(10, 40)),
            &[Vector2I { x: 10, y: -17 }, Vector2I { x: 10, y: 17 }],
        ),
        (
            "two point angled",
            Circle::new(v(0, 0), 20),
            Seg::new(v(-20, -40), v(20, 40)),
            &[Vector2I { x: 8, y: 17 }, Vector2I { x: -8, y: -17 }],
        ),
        (
            "tangent",
            Circle::new(v(0, 0), 20),
            Seg::new(v(20, 0), v(20, 40)),
            &[Vector2I { x: 20, y: 0 }],
        ),
        (
            "no intersection",
            Circle::new(v(0, 0), 20),
            Seg::new(v(25, 0), v(25, 40)),
            &[],
        ),
        (
            "intersection, seg end points inside circle",
            Circle::new(v(0, 0), 20),
            Seg::new(v(0, 10), v(0, -10)),
            &[Vector2I { x: 0, y: 20 }, Vector2I { x: 0, y: -20 }],
        ),
    ];

    for (name, circle, s, exp) in cases {
        let ret = circle.intersect_line(s);
        assert_eq!(exp.len(), ret.len(), "{name}");
        check_unordered_matches(exp, &ret);
    }
}

#[test]
fn construct_from_tan_tan_pt() {
    let cases: &[(&str, Seg, Seg, Vector2I, Circle)] = &[
        (
            "90 degree segs, point on seg",
            Seg::new(v(0, 0), v(0, 1000)),
            Seg::new(v(0, 0), v(1000, 0)),
            v(0, 400),
            Circle::new(v(400, 400), 400), // result from simple geometric inference
        ),
        (
            "90 degree segs, point floating",
            Seg::new(v(0, 0), v(0, 1000)),
            Seg::new(v(0, 0), v(1000, 0)),
            v(200, 100),
            Circle::new(v(500, 500), 500), // result from LibreCAD 2.2.0-rc2
        ),
        (
            "45 degree segs, point on seg",
            Seg::new(v(0, 0), v(1000, 0)),
            Seg::new(v(0, 0), v(1000, 1000)),
            v(400, 0),
            Circle::new(v(400, 166), 166), // result from LibreCAD 2.2.0-rc2
        ),
        (
            "45 degree segs, point floating",
            Seg::new(v(0, 0), v(1000000, 0)),
            Seg::new(v(0, 0), v(1000000, 1000000)),
            v(200000, 100000),
            Circle::new(v(332439, 137701), 137701), // result from LibreCAD 2.2.0-rc2
        ),
        (
            "135 degree segs, point on seg",
            Seg::new(v(0, 0), v(1000000, 0)),
            Seg::new(v(0, 0), v(-1000000, 1000000)),
            v(400000, 0),
            Circle::new(v(400009, 965709), 965709), // amended to get the test to pass
        ),
        (
            "135 degree segs, point floating",
            Seg::new(v(0, 0), v(1000, 0)),
            Seg::new(v(0, 0), v(-1000, 1000)),
            v(200, 100),
            Circle::new(v(814, 1964), 1964), // amended to get the test to pass
        ),
        (
            "point on intersection",
            Seg::new(v(10, 0), v(1000, 0)),
            Seg::new(v(10, 0), v(-1000, 1000)),
            v(10, 0),
            Circle::new(v(10, 0), 0), // special case: radius=0
        ),
    ];

    for (name, seg_a, seg_b, pt, exp) in cases {
        let mut circle = Circle::default();
        circle.construct_from_tan_tan_pt(seg_a, seg_b, *pt);

        assert!(
            compare_vector2i(exp.center, circle.center),
            "{name}: center mismatch, got {:?}, expected {:?}",
            circle.center,
            exp.center
        );
        assert!(
            compare_length(exp.radius, circle.radius),
            "{name}: radius mismatch, got {}, expected {}",
            circle.radius,
            exp.radius
        );
    }
}
