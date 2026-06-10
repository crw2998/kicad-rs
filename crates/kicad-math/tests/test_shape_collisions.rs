//! Ported from `qa/tests/libs/kimath/geometry/test_shape_line_chain_collision.cpp`
//! plus the shape-vs-shape arc collision tests deferred from
//! `test_shape_arc.cpp` (`CollideArc`, `CollideCircle`,
//! `CollideArcToShapeLineChain`).

mod geom_fixtures;

use geom_fixtures::v;
use kicad_math::eda_angle::{EdaAngle, EdaAngleUnit};
use kicad_math::shape_arc::ShapeArc;
use kicad_math::shape_circle::ShapeCircle;
use kicad_math::shape_collisions::{collide_shapes, ShapeRef};
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::vector2d::Vector2I;
use kicad_math::ARC_HIGH_DEF;

// ---------------------------------------------------------------------
// test_shape_line_chain_collision.cpp
// ---------------------------------------------------------------------

#[test]
fn collide_line_to_line() {
    let mut line_a = ShapeLineChain::new();
    line_a.append(v(0, 0));
    line_a.append(v(10, 0));

    let mut line_b = ShapeLineChain::new();
    line_b.append(v(5, 5));
    line_b.append(v(5, -5));

    let mut location = Vector2I::default();
    let mut actual = 0;
    let collided = collide_shapes(
        &ShapeRef::LineChain(&line_a),
        &ShapeRef::LineChain(&line_b),
        0,
        Some(&mut actual),
        Some(&mut location),
        None,
    );

    assert!(collided);
    assert_eq!(actual, 0);
    assert_eq!(location, v(5, 0));
}

#[test]
fn collide_line_to_arc() {
    let mut line_a = ShapeLineChain::new();
    line_a.append(v(0, 0));
    line_a.append(v(10, 0));

    let mut arc_b = ShapeLineChain::new();
    arc_b.append_arc(&ShapeArc::from_three_points(v(5, 5), v(6, 4), v(7, 0), 0));

    let mut location = Vector2I::default();
    let mut actual = 0;
    let collided = collide_shapes(
        &ShapeRef::LineChain(&line_a),
        &ShapeRef::LineChain(&arc_b),
        0,
        Some(&mut actual),
        Some(&mut location),
        None,
    );

    assert!(collided);
    assert_eq!(actual, 0);
    assert_eq!(location, v(7, 0));
}

#[test]
fn collide_arc_to_arc_chain() {
    let mut arc_a = ShapeLineChain::new();
    arc_a.append_arc(&ShapeArc::from_three_points(v(0, 0), v(10, 0), v(5, 5), 0));

    let mut arc_b = ShapeLineChain::new();
    arc_b.append_arc(&ShapeArc::from_three_points(v(5, 5), v(5, -5), v(10, 0), 0));

    let mut location = Vector2I::default();
    let mut actual = 0;
    let collided = collide_shapes(
        &ShapeRef::LineChain(&arc_a),
        &ShapeRef::LineChain(&arc_b),
        0,
        Some(&mut actual),
        Some(&mut location),
        None,
    );

    assert!(collided);
    assert_eq!(actual, 0);
    assert_eq!(location, v(5, 5));
}

#[test]
fn collide_with_clearance() {
    let mut line_a = ShapeLineChain::new();
    line_a.append(v(0, 0));
    line_a.append(v(10, 0));

    let mut line_b = ShapeLineChain::new();
    line_b.append(v(5, 6));
    line_b.append(v(-5, 6));

    let mut location = Vector2I::default();
    let mut actual = 0;
    let collided = collide_shapes(
        &ShapeRef::LineChain(&line_a),
        &ShapeRef::LineChain(&line_b),
        7,
        Some(&mut actual),
        Some(&mut location),
        None,
    );

    assert!(collided);
    assert_eq!(actual, 6);
    assert_eq!(location, v(0, 0));
}

#[test]
fn collide_no_clearance() {
    let mut line_a = ShapeLineChain::new();
    line_a.append(v(0, 0));
    line_a.append(v(10, 0));

    let mut line_b = ShapeLineChain::new();
    line_b.append(v(5, 6));
    line_b.append(v(-5, 6));

    let mut location = Vector2I::default();
    let mut actual = 0;
    let collided = collide_shapes(
        &ShapeRef::LineChain(&line_a),
        &ShapeRef::LineChain(&line_b),
        0,
        Some(&mut actual),
        Some(&mut location),
        None,
    );

    assert!(!collided);
    assert_eq!(actual, 0);
}

// ---------------------------------------------------------------------
// test_shape_arc.cpp: CollideArc (deferred to this layer)
// ---------------------------------------------------------------------

const IU_PER_MM: f64 = 1e6;

fn mm_to_iu(mm: f64) -> i32 {
    (if mm < 0.0 {
        mm * IU_PER_MM - 0.5
    } else {
        mm * IU_PER_MM + 0.5
    }) as i32
}

/// `ARC_DATA_MM`
struct ArcDataMm {
    center_x: f64,
    center_y: f64,
    start_x: f64,
    start_y: f64,
    center_angle: f64,
    width: f64,
}

impl ArcDataMm {
    fn generate_arc(&self) -> ShapeArc {
        ShapeArc::from_center_start_angle(
            v(mm_to_iu(self.center_x), mm_to_iu(self.center_y)),
            v(mm_to_iu(self.start_x), mm_to_iu(self.start_y)),
            EdaAngle::new(self.center_angle, EdaAngleUnit::Degrees),
            mm_to_iu(self.width),
        )
    }
}

struct ArcArcCollideCase {
    name: &'static str,
    arc1: ArcDataMm,
    arc2: ArcDataMm,
    clearance: f64,
    exp_result: bool,
}

fn arc_arc_collide_cases() -> Vec<ArcArcCollideCase> {
    let d = |center_x, center_y, start_x, start_y, center_angle, width| ArcDataMm {
        center_x,
        center_y,
        start_x,
        start_y,
        center_angle,
        width,
    };

    vec![
        ArcArcCollideCase {
            name: "case 1: No intersection",
            arc1: d(73.843527, 74.355869, 71.713528, 72.965869, -76.36664803, 0.2),
            arc2: d(71.236473, 74.704131, 73.366472, 76.094131, -76.36664803, 0.2),
            clearance: 0.0,
            exp_result: false,
        },
        ArcArcCollideCase {
            name: "case 2: No intersection",
            arc1: d(82.542335, 74.825975, 80.413528, 73.435869, -76.4, 0.2),
            arc2: d(76.491192, 73.839894, 78.619999, 75.23, -76.4, 0.2),
            clearance: 0.0,
            exp_result: false,
        },
        ArcArcCollideCase {
            name: "case 3: No intersection",
            arc1: d(89.318807, 74.810106, 87.19, 73.42, -76.4, 0.2),
            arc2: d(87.045667, 74.632941, 88.826472, 75.794131, -267.9, 0.2),
            clearance: 0.0,
            exp_result: false,
        },
        ArcArcCollideCase {
            name: "case 4: Co-centered not intersecting",
            arc1: d(94.665667, 73.772941, 96.446472, 74.934131, -267.9, 0.2),
            arc2: d(94.665667, 73.772941, 93.6551, 73.025482, -255.5, 0.2),
            clearance: 0.0,
            exp_result: false,
        },
        ArcArcCollideCase {
            name: "case 5: Not intersecting, but end points very close",
            arc1: d(72.915251, 80.493054, 73.570159, 81.257692, -260.5, 0.2),
            arc2: d(73.063537, 82.295989, 71.968628, 81.581351, -255.5, 0.2),
            clearance: 0.0,
            exp_result: false,
        },
        ArcArcCollideCase {
            name: "case 6: Coincident centers, colliding due to arc thickness",
            arc1: d(79.279991, 80.67988, 80.3749, 81.394518, -255.5, 0.3),
            arc2: d(79.279991, 80.67988, 80.3749, 81.694518, -255.5, 0.3),
            clearance: 0.0,
            exp_result: true,
        },
        ArcArcCollideCase {
            name: "case 7: Single intersection",
            arc1: d(88.495265, 81.766089, 90.090174, 82.867869, -255.5, 0.2),
            arc2: d(86.995265, 81.387966, 89.090174, 82.876887, -255.5, 0.2),
            clearance: 0.0,
            exp_result: true,
        },
        ArcArcCollideCase {
            name: "case 8: Double intersection",
            arc1: d(96.149734, 81.792126, 94.99, 83.37, -347.2, 0.2),
            arc2: d(94.857156, 81.240589, 95.91, 83.9, -288.5, 0.2),
            clearance: 0.0,
            exp_result: true,
        },
        ArcArcCollideCase {
            name: "case 9: Endpoints within arc width",
            arc1: d(72.915251, 86.493054, 73.970159, 87.257692, -260.5, 0.2),
            arc2: d(73.063537, 88.295989, 71.968628, 87.581351, -255.5, 0.2),
            clearance: 0.0,
            exp_result: true,
        },
        ArcArcCollideCase {
            name: "case 10: Endpoints close, outside, no collision",
            arc1: d(78.915251, 86.393054, 79.970159, 87.157692, 99.5, 0.2),
            arc2: d(79.063537, 88.295989, 77.968628, 87.581351, -255.5, 0.2),
            clearance: 0.0,
            exp_result: false,
        },
        ArcArcCollideCase {
            name: "case 11: Endpoints close, inside, collision due to arc width",
            arc1: d(85.915251, 86.993054, 86.970159, 87.757692, 99.5, 0.2),
            arc2: d(86.063537, 88.295989, 84.968628, 87.581351, -255.5, 0.2),
            clearance: 0.0,
            exp_result: true,
        },
        ArcArcCollideCase {
            name: "case 12: Simulated differential pair length-tuning",
            arc1: d(94.6551, 88.296, 95.6551, 88.296, 90.0, 0.1),
            arc2: d(94.6551, 88.296, 95.8551, 88.296, 90.0, 0.1),
            clearance: 0.1,
            exp_result: false,
        },
        ArcArcCollideCase {
            name: "case 13: One arc fully enclosed in other, non-concentric",
            arc1: d(73.77532, 93.413654, 75.70532, 93.883054, 60.0, 0.1),
            arc2: d(73.86532, 93.393054, 75.86532, 93.393054, 90.0, 0.3),
            clearance: 0.0,
            exp_result: true,
        },
        ArcArcCollideCase {
            name: "case 14: One arc fully enclosed in other, concentric",
            arc1: d(79.87532, 93.413654, 81.64532, 94.113054, 60.0, 0.1),
            arc2: d(79.87532, 93.413654, 81.86532, 93.393054, 90.0, 0.3),
            clearance: 0.0,
            exp_result: true,
        },
        ArcArcCollideCase {
            name: "case 15: Arcs separated by clearance",
            arc1: d(303.7615, 149.9252, 303.695968, 149.925237, 90.0262, 0.065),
            arc2: d(303.6345, 149.2637, 303.634523, 148.85619, 89.9957, 0.065),
            clearance: 0.15,
            exp_result: false,
        },
    ]
}

#[test]
fn collide_arc() {
    for c in arc_arc_collide_cases() {
        let arc1 = c.arc1.generate_arc();
        let arc2 = c.arc2.generate_arc();

        let mut arc1_slc = ShapeLineChain::from_arc(&arc1, false, None);
        arc1_slc.set_width(0);

        let mut arc2_slc = ShapeLineChain::from_arc(&arc2, false, None);
        arc2_slc.set_width(0);

        let mut actual = 0;
        let mut location = Vector2I::default();

        let result_arc_to_arc = collide_shapes(
            &ShapeRef::Arc(&arc1),
            &ShapeRef::Arc(&arc2),
            mm_to_iu(c.clearance),
            Some(&mut actual),
            Some(&mut location),
            None,
        );

        // For arc to chain collisions, we need to re-calculate the clearances
        // because the SHAPE_LINE_CHAIN is zero width
        let clearance = mm_to_iu(c.clearance) + arc2.get_width() / 2;

        let result_arc_to_chain = collide_shapes(
            &ShapeRef::Arc(&arc1),
            &ShapeRef::LineChain(&arc2_slc),
            clearance,
            Some(&mut actual),
            Some(&mut location),
            None,
        );

        let clearance = mm_to_iu(c.clearance) + arc1.get_width() / 2;
        let result_chain_to_arc = collide_shapes(
            &ShapeRef::LineChain(&arc1_slc),
            &ShapeRef::Arc(&arc2),
            clearance,
            Some(&mut actual),
            Some(&mut location),
            None,
        );

        let clearance = arc1.get_width() / 2 + arc2.get_width() / 2;
        let result_chain_to_chain = collide_shapes(
            &ShapeRef::LineChain(&arc1_slc),
            &ShapeRef::LineChain(&arc2_slc),
            clearance,
            Some(&mut actual),
            Some(&mut location),
            None,
        );

        assert_eq!(result_arc_to_arc, c.exp_result, "{} (arc-arc)", c.name);
        assert_eq!(result_arc_to_chain, c.exp_result, "{} (arc-chain)", c.name);
        assert_eq!(result_chain_to_arc, c.exp_result, "{} (chain-arc)", c.name);
        assert_eq!(result_chain_to_chain, c.exp_result, "{} (chain-chain)", c.name);
    }
}

/// `CollideCircle` (deferred from test_shape_arc.cpp)
#[test]
fn collide_circle() {
    // Issue 20336, large arc
    let mut arc = ShapeArc::from_three_points(
        v(183000000, 65710001),
        v(150496913, 147587363),
        v(116291153, 66406583),
        0,
    );
    let circle = ShapeCircle::new(v(116300000, 133100000), 300000);

    let arc_clearance = 2000000 / 2;
    let exp_result = true;
    let exp_distance = 53319;

    // Test a zero width arc (distance should equal the clearance)
    {
        let mut dist = -1;
        assert_eq!(
            collide_shapes(
                &ShapeRef::Arc(&arc),
                &ShapeRef::Circle(&circle),
                arc_clearance,
                Some(&mut dist),
                None,
                None,
            ),
            exp_result
        );
        assert_eq!(dist, exp_distance);
    }

    // Test by changing the width of the arc (distance should equal zero)
    {
        let mut dist = -1;
        arc.set_width(arc_clearance * 2);
        assert_eq!(
            collide_shapes(
                &ShapeRef::Arc(&arc),
                &ShapeRef::Circle(&circle),
                0,
                Some(&mut dist),
                None,
                None,
            ),
            exp_result
        );

        if exp_result {
            assert_eq!(dist, 0);
        } else {
            assert_eq!(dist, -1);
        }
    }
}

/// `CollideArcToShapeLineChain` (deferred from test_shape_arc.cpp)
#[test]
fn collide_arc_to_shape_line_chain() {
    let arc = ShapeArc::from_three_points(
        v(206000000, 140110000),
        v(201574617, 139229737),
        v(197822958, 136722959),
        250000,
    );

    let lc = ShapeLineChain::from_points(
        &[
            v(159600000, 142500000),
            v(159600000, 142600000),
            v(166400000, 135800000),
            v(166400000, 111600000),
            v(190576804, 111600000),
            v(192242284, 113265480),
            v(192255720, 113265480),
            v(203682188, 124691948),
            v(203682188, 140332188),
            v(206000000, 142650000),
        ],
        false,
    );

    assert!(collide_shapes(
        &ShapeRef::Arc(&arc),
        &ShapeRef::LineChain(&lc),
        100000,
        None,
        None,
        None
    ));
    assert!(collide_shapes(
        &ShapeRef::LineChain(&lc),
        &ShapeRef::Arc(&arc),
        100000,
        None,
        None,
        None
    ));

    let seg = kicad_math::Seg::new(v(203682188, 124691948), v(203682188, 140332188));
    assert!(arc.collide_seg(&seg, 0, None, None));
}

// ---------------------------------------------------------------------
// Extra shape-vs-shape matrix smoke tests (rect/segment/circle/simple)
// ---------------------------------------------------------------------

#[test]
fn rect_circle_collisions() {
    use kicad_math::ShapeRect;

    let rect = ShapeRect::from_xywh(0, 0, 100, 100);

    // circle just outside the right edge
    let far = ShapeCircle::new(v(160, 50), 50);
    assert!(!collide_shapes(
        &ShapeRef::Rect(&rect),
        &ShapeRef::Circle(&far),
        9,
        None,
        None,
        None
    ));
    assert!(collide_shapes(
        &ShapeRef::Rect(&rect),
        &ShapeRef::Circle(&far),
        11,
        None,
        None,
        None
    ));

    let mut actual = i32::MAX;
    assert!(collide_shapes(
        &ShapeRef::Rect(&rect),
        &ShapeRef::Circle(&far),
        11,
        Some(&mut actual),
        None,
        None
    ));
    assert_eq!(actual, 10);

    // circle inside the rect collides regardless
    let inside = ShapeCircle::new(v(50, 50), 10);
    assert!(collide_shapes(
        &ShapeRef::Rect(&rect),
        &ShapeRef::Circle(&inside),
        0,
        None,
        None,
        None
    ));

    // MTV pushes the circle out
    let overlapping = ShapeCircle::new(v(95, 50), 20);
    let mut mtv = Vector2I::default();
    assert!(collide_shapes(
        &ShapeRef::Rect(&rect),
        &ShapeRef::Circle(&overlapping),
        0,
        None,
        None,
        Some(&mut mtv)
    ));
    assert!(mtv.x > 0, "MTV should push the circle away: {:?}", mtv);
}

#[test]
fn segment_segment_collisions() {
    use kicad_math::ShapeSegment;

    let a = ShapeSegment::new(v(0, 0), v(100, 0), 10);
    let b = ShapeSegment::new(v(50, 20), v(50, 100), 10);

    // gap = 20 - 5 - 5 = 10
    assert!(!collide_shapes(
        &ShapeRef::Segment(&a),
        &ShapeRef::Segment(&b),
        9,
        None,
        None,
        None
    ));
    assert!(collide_shapes(
        &ShapeRef::Segment(&a),
        &ShapeRef::Segment(&b),
        11,
        None,
        None,
        None
    ));

    let mut actual = i32::MAX;
    assert!(collide_shapes(
        &ShapeRef::Segment(&a),
        &ShapeRef::Segment(&b),
        11,
        Some(&mut actual),
        None,
        None
    ));
    assert_eq!(actual, 10);
}

#[test]
fn circle_circle_collisions() {
    let a = ShapeCircle::new(v(0, 0), 50);
    let b = ShapeCircle::new(v(150, 0), 50);

    assert!(!collide_shapes(
        &ShapeRef::Circle(&a),
        &ShapeRef::Circle(&b),
        49,
        None,
        None,
        None
    ));
    assert!(collide_shapes(
        &ShapeRef::Circle(&a),
        &ShapeRef::Circle(&b),
        51,
        None,
        None,
        None
    ));

    let mut actual = i32::MAX;
    let mut location = Vector2I::default();
    assert!(collide_shapes(
        &ShapeRef::Circle(&a),
        &ShapeRef::Circle(&b),
        51,
        Some(&mut actual),
        Some(&mut location),
        None
    ));
    assert_eq!(actual, 50);
    assert_eq!(location, v(75, 0));
}

#[test]
fn simple_polygon_collisions() {
    use kicad_math::ShapeSimple;

    let mut triangle = ShapeSimple::new();
    triangle.append(v(0, 0));
    triangle.append(v(100, 0));
    triangle.append(v(0, 100));

    let circle_inside = ShapeCircle::new(v(20, 20), 5);
    assert!(collide_shapes(
        &ShapeRef::Simple(&triangle),
        &ShapeRef::Circle(&circle_inside),
        0,
        None,
        None,
        None
    ));

    let circle_outside = ShapeCircle::new(v(200, 200), 5);
    assert!(!collide_shapes(
        &ShapeRef::Simple(&triangle),
        &ShapeRef::Circle(&circle_outside),
        0,
        None,
        None,
        None
    ));
}

#[test]
fn polyset_shape_collisions() {
    use kicad_math::{ShapePolySet, ShapeSegment};

    let outline = ShapeLineChain::from_points(
        &[v(0, 0), v(1000, 0), v(1000, 1000), v(0, 1000)],
        true,
    );
    let mut polyset = ShapePolySet::from_outline(&outline);
    let hole =
        ShapeLineChain::from_points(&[v(250, 250), v(750, 250), v(750, 750), v(250, 750)], true);
    polyset.add_hole(&hole, -1);
    polyset.cache_triangulation(false);

    // Segment inside the hole, not touching: distance to hole edge = 250-100=150
    let seg_in_hole = ShapeSegment::new(v(450, 450), v(550, 550), 100);
    assert!(!collide_shapes(
        &ShapeRef::PolySet(&polyset),
        &ShapeRef::Segment(&seg_in_hole),
        0,
        None,
        None,
        None
    ));

    // Circle overlapping the outline edge
    let circle = ShapeCircle::new(v(1050, 500), 100);
    let mut actual = i32::MAX;
    assert!(collide_shapes(
        &ShapeRef::PolySet(&polyset),
        &ShapeRef::Circle(&circle),
        0,
        Some(&mut actual),
        None,
        None
    ));
    assert_eq!(actual, 0);

    // Rect fully inside the material region: needs triangulation dispatch
    let rect = kicad_math::ShapeRect::from_xywh(50, 50, 100, 100);
    assert!(collide_shapes(
        &ShapeRef::PolySet(&polyset),
        &ShapeRef::Rect(&rect),
        0,
        None,
        None,
        None
    ));

    // Rect fully inside the hole: no collision
    let rect_in_hole = kicad_math::ShapeRect::from_xywh(400, 400, 100, 100);
    assert!(!collide_shapes(
        &ShapeRef::PolySet(&polyset),
        &ShapeRef::Rect(&rect_in_hole),
        0,
        None,
        None,
        None
    ));
}

#[test]
fn compound_collisions() {
    use kicad_math::{OwnedShape, ShapeCompound, ShapeSegment};

    let mut compound = ShapeCompound::new();
    compound.add_shape(OwnedShape::Circle(ShapeCircle::new(v(0, 0), 50)));
    compound.add_shape(OwnedShape::Segment(ShapeSegment::new(
        v(0, 0),
        v(200, 0),
        20,
    )));

    // circle near the end of the segment but outside the circle
    let probe = ShapeCircle::new(v(200, 40), 10);
    let mut actual = i32::MAX;
    assert!(collide_shapes(
        &ShapeRef::Compound(&compound),
        &ShapeRef::Circle(&probe),
        25,
        Some(&mut actual),
        None,
        None
    ));
    assert_eq!(actual, 20); // 40 - 10 (probe radius) - 10 (segment half width)

    let far = ShapeCircle::new(v(500, 500), 10);
    assert!(!collide_shapes(
        &ShapeRef::Compound(&compound),
        &ShapeRef::Circle(&far),
        0,
        None,
        None,
        None
    ));
}

#[test]
fn arc_chain_collision_uses_true_arcs() {
    // A chain containing an arc must collide segments against the true arc
    // (SHAPE_LINE_CHAIN::Collide( SEG& ) skips arc polyline segments and tests
    // the stored arcs instead).
    let arc = ShapeArc::from_three_points(v(0, 0), v(100000, 100000), v(200000, 0), 0);
    let mut chain = ShapeLineChain::new();
    chain.append_arc_with_accuracy(&arc, ARC_HIGH_DEF);

    // Horizontal segment just above the true arc apex
    let seg = kicad_math::Seg::new(v(50000, 100200), v(150000, 100200));

    // distance from the true arc to the segment is 200; the polyline
    // approximation would be further away (up to maxError below the apex)
    let mut actual = i32::MAX;
    assert!(chain.collide_seg(&seg, 250, Some(&mut actual), None));
    assert_eq!(actual, 200);

    assert!(!chain.collide_seg(&seg, 150, None, None));
}

/// Ported from `test_shape_rect_corner.cpp` (`ShapeRectCornerRadius`).
#[test]
fn shape_rect_corner_radius() {
    let mut rect = kicad_math::ShapeRect::from_corners(v(0, 0), v(10, 10));
    rect.set_radius(2);
    assert_eq!(rect.get_radius(), 2);
}

/// SHAPE_RECT::Collide( SEG ) early-out behaviour: endpoints inside the
/// rect collide immediately with actual == 0.
#[test]
fn shape_rect_collide_seg_early_out() {
    let rect = kicad_math::ShapeRect::from_xywh(0, 0, 100, 100);

    let mut actual = -1;
    let mut location = Vector2I::default();

    // Segment with an endpoint inside
    let seg = kicad_math::Seg::new(v(50, 50), v(500, 500));
    assert!(rect.collide_seg(&seg, 0, Some(&mut actual), Some(&mut location)));
    assert_eq!(actual, 0);
    assert_eq!(location, v(50, 50));

    // Segment crossing without endpoints inside
    let seg = kicad_math::Seg::new(v(-50, 50), v(150, 50));
    assert!(rect.collide_seg(&seg, 0, None, None));

    // Segment outside with clearance
    let seg = kicad_math::Seg::new(v(120, 0), v(120, 100));
    assert!(!rect.collide_seg(&seg, 20, None, None));
    assert!(rect.collide_seg(&seg, 21, None, None));

    let mut actual = -1;
    assert!(rect.collide_seg(&seg, 21, Some(&mut actual), None));
    assert_eq!(actual, 20);
}
