//! Ported from `qa/tests/libs/kimath/geometry/test_shape_poly_set_collision.cpp`
//! and `test_shape_poly_set_distance.cpp`.

mod geom_fixtures;

use geom_fixtures::{v, CommonTestData};
use kicad_math::seg::Seg;
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::vector2d::Vector2I;

struct CollisionFixture {
    common: CommonTestData,
    colliding_points: Vec<Vector2I>,
    non_colliding_points: Vec<Vector2I>,
    segs: Vec<(Seg, bool, Vector2I)>,
}

impl CollisionFixture {
    fn new() -> Self {
        let colliding_points = vec![
            // Inside the polygon
            v(10, 90),
            // Inside the polygon, but on a re-entrant angle of a hole
            v(15, 16),
            // On a hole edge => inside the polygon
            v(40, 25),
            // On the outline edge => inside the polygon
            v(0, 10),
        ];

        let non_colliding_points = vec![
            // Completely outside of the polygon
            v(200, 200),
            // Inside the outline and inside a hole => outside the polygon
            v(15, 12),
        ];

        let segs = vec![
            // Seg crossing the edge
            (Seg::new(v(90, 90), v(110, 110)), true, v(100, 100)),
            (Seg::new(v(110, 110), v(90, 90)), true, v(100, 100)),
            (Seg::new(v(50, -10), v(50, 50)), true, v(50, 0)),
            (Seg::new(v(50, 50), v(50, -10)), true, v(50, 0)),
            // Seg fully inside
            (Seg::new(v(80, 80), v(90, 90)), true, v(85, 85)),
            (Seg::new(v(90, 90), v(80, 80)), true, v(85, 85)),
            // Seg fully outside
            (Seg::new(v(110, 110), v(120, 120)), false, v(0, 0)),
            // Seg touching
            (Seg::new(v(100, 100), v(110, 110)), true, v(100, 100)),
            (Seg::new(v(110, 110), v(100, 100)), true, v(100, 100)),
        ];

        CollisionFixture {
            common: CommonTestData::new(),
            colliding_points,
            non_colliding_points,
            segs,
        }
    }
}

#[test]
fn has_holes() {
    let f = CollisionFixture::new();
    assert!(!f.common.solid_poly_set.has_holes());
    assert!(f.common.holey_poly_set.has_holes());
}

#[test]
fn point_on_edge() {
    let f = CollisionFixture::new();

    // Check points on corners
    assert!(f.common.holey_poly_set.point_on_edge(v(0, 50), 0));
    // Check points on outline edges
    assert!(f.common.holey_poly_set.point_on_edge(v(0, 10), 0));
    // Check points on hole edges
    assert!(f.common.holey_poly_set.point_on_edge(v(10, 11), 0));
    // Check points inside a hole -> not on edge
    assert!(!f.common.holey_poly_set.point_on_edge(v(12, 12), 0));
    // Check points inside the polygon and outside any hole -> not on edge
    assert!(!f.common.holey_poly_set.point_on_edge(v(90, 90), 0));
    // Check points outside the polygon -> not on edge
    assert!(!f.common.holey_poly_set.point_on_edge(v(200, 200), 0));
}

#[test]
fn point_in_polygon_set() {
    let f = CollisionFixture::new();

    for point in &f.colliding_points {
        assert!(
            f.common.holey_poly_set.contains(*point, -1, 0, false),
            "Point {{{}, {}}}",
            point.x,
            point.y
        );
    }

    for point in &f.non_colliding_points {
        assert!(
            !f.common.holey_poly_set.contains(*point, -1, 0, false),
            "Point {{{}, {}}}",
            point.x,
            point.y
        );
    }
}

#[test]
fn collide() {
    let f = CollisionFixture::new();

    // When clearance = 0, the behaviour should be the same as with Contains
    for point in &f.colliding_points {
        assert!(
            f.common.holey_poly_set.collide_point(*point, 0, None, None),
            "Point {{{}, {}}}",
            point.x,
            point.y
        );
    }

    for point in &f.non_colliding_points {
        assert!(
            !f.common.holey_poly_set.collide_point(*point, 0, None, None),
            "Point {{{}, {}}}",
            point.x,
            point.y
        );
    }

    // Checks with clearance > 0

    // Point at the offset zone outside of the outline => collision!
    assert!(f.common.holey_poly_set.collide_point(v(-1, 10), 5, None, None));

    // Point at the offset zone outside of a hole => collision!
    assert!(f.common.holey_poly_set.collide_point(v(11, 11), 5, None, None));
}

#[test]
fn collide_vertex() {
    let f = CollisionFixture::new();

    // Check that the set collides with the colliding points
    for point in &f.common.holey_points {
        assert!(
            f.common.holey_poly_set.collide_vertex(*point, None, 0),
            "Point {}, {} does not collide with holeyPolySet polygon",
            point.x,
            point.y
        );
    }
}

#[test]
fn collide_vertex_with_clearance() {
    let f = CollisionFixture::new();

    // Check that the set collides with the colliding points
    for point in &f.common.holey_points {
        assert!(f
            .common
            .holey_poly_set
            .collide_vertex(*point + v(1, 1), None, 2));
    }
}

#[test]
fn collide_segments() {
    let f = CollisionFixture::new();

    for (seg, expected_result, expected_location) in &f.segs {
        let mut location = Vector2I::default();

        assert_eq!(
            f.common
                .holey_poly_set
                .collide_seg(seg, 0, None, Some(&mut location)),
            *expected_result,
            "seg {:?}",
            seg
        );

        if *expected_result {
            assert_eq!(location, *expected_location, "seg {:?}", seg);
        }
    }
}

// ---------------------------------------------------------------------
// Distance tests (test_shape_poly_set_distance.cpp)
// ---------------------------------------------------------------------

const IU_PER_MM: f64 = 1e3;

fn millimeter2iu(mm: f64) -> i32 {
    (if mm < 0.0 {
        mm * IU_PER_MM - 0.5
    } else {
        mm * IU_PER_MM + 0.5
    }) as i32
}

/// `KI_TEST::BuildRectChain`
fn build_rect_chain(size: Vector2I, centre: Vector2I) -> ShapeLineChain {
    let pts = [
        v(centre.x - size.x / 2, centre.y - size.y / 2),
        v(centre.x - size.x / 2, centre.y + size.y / 2),
        v(centre.x + size.x / 2, centre.y + size.y / 2),
        v(centre.x + size.x / 2, centre.y - size.y / 2),
    ];

    ShapeLineChain::from_points(&pts, true)
}

/// `KI_TEST::BuildSquareChain`
fn build_square_chain(size: i32, centre: Vector2I) -> ShapeLineChain {
    build_rect_chain(v(size, size), centre)
}

/// `KI_TEST::BuildPolyset`
fn build_polyset(outlines: &[ShapeLineChain]) -> ShapePolySet {
    let mut polyset = ShapePolySet::new();

    for outline in outlines {
        polyset.add_outline(outline);
    }

    polyset
}

/// `KI_TEST::BuildHollowSquare`
fn build_hollow_square(outer_size: i32, inner_size: i32, centre: Vector2I) -> ShapePolySet {
    let mut polyset = ShapePolySet::new();

    polyset.add_outline(&build_rect_chain(v(outer_size, outer_size), centre));
    polyset.add_hole(&build_rect_chain(v(inner_size, inner_size), centre), -1);

    polyset
}

/// `KI_TEST::BuildHSeg`
fn build_hseg(start: Vector2I, length: i32) -> Seg {
    Seg::new(start, v(start.x + length, start.y))
}

#[test]
fn seg_distance() {
    struct Case {
        name: &'static str,
        polyset: ShapePolySet,
        seg: Seg,
        seg_width: i32,
        exp_dist: i32,
    }

    let square_10mm_0_0 = build_polyset(&[build_square_chain(millimeter2iu(10.0), v(0, 0))]);

    let squares_10mm_0_0_and_20_0 = build_polyset(&[
        build_square_chain(millimeter2iu(10.0), v(0, 0)),
        build_square_chain(millimeter2iu(10.0), v(millimeter2iu(20.0), 0)),
    ]);

    let hollow_square_20_10_at_0_0 =
        build_hollow_square(millimeter2iu(20.0), millimeter2iu(10.0), v(0, 0));
    let _ = &hollow_square_20_10_at_0_0;

    let cases = vec![
        Case {
            name: "Square poly -> 1D segment",
            polyset: square_10mm_0_0.clone(),
            seg: build_hseg(v(0, millimeter2iu(15.0)), millimeter2iu(10.0)),
            seg_width: 0,
            exp_dist: millimeter2iu(10.0),
        },
        Case {
            name: "Square poly -> 2D (thick) segment",
            polyset: square_10mm_0_0.clone(),
            seg: build_hseg(v(0, millimeter2iu(15.0)), millimeter2iu(10.0)),
            seg_width: millimeter2iu(2.0),
            exp_dist: millimeter2iu(9.0),
        },
        Case {
            name: "Two Squares poly -> 2D segment (nearest second square)",
            polyset: squares_10mm_0_0_and_20_0.clone(),
            seg: build_hseg(
                v(millimeter2iu(15.0), millimeter2iu(15.0)),
                millimeter2iu(10.0),
            ),
            seg_width: millimeter2iu(2.0),
            exp_dist: millimeter2iu(9.0),
        },
        Case {
            name: "Square poly -> one intersect",
            polyset: square_10mm_0_0.clone(),
            seg: build_hseg(v(millimeter2iu(-5.0), 0), millimeter2iu(10.0)),
            seg_width: 0,
            exp_dist: 0,
        },
        Case {
            name: "Square poly -> multiple intersection",
            polyset: square_10mm_0_0.clone(),
            seg: build_hseg(v(millimeter2iu(-5.0), 0), millimeter2iu(20.0)),
            seg_width: 0,
            exp_dist: 0,
        },
        Case {
            name: "Square poly -> 1D seg touching",
            polyset: square_10mm_0_0.clone(),
            seg: build_hseg(v(millimeter2iu(-10.0), 0), millimeter2iu(5.0)),
            seg_width: 0,
            exp_dist: 0,
        },
        Case {
            name: "Square poly -> 2D seg (end cap is nearest)",
            polyset: square_10mm_0_0.clone(),
            seg: build_hseg(v(millimeter2iu(-20.0), 0), millimeter2iu(10.0)),
            seg_width: millimeter2iu(2.0),
            exp_dist: millimeter2iu(4.0),
        },
    ];

    for c in cases {
        let dist_sq = c.polyset.squared_distance_to_seg(&c.seg, None);
        let dist = (dist_sq as f64).sqrt() as i32 - c.seg_width / 2;

        assert!(
            (dist - c.exp_dist).abs() <= 1,
            "{}: dist {} expected {}",
            c.name,
            dist,
            c.exp_dist
        );
    }
}
