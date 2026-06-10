//! Ported from `qa/tests/libs/kimath/geometry/test_shape_arc.cpp` (suite `ShapeArc`).
//!
//! The cases needing `SHAPE_LINE_CHAIN` / `SHAPE_POLY_SET` (`CollideArc`,
//! `CollideArcToShapeLineChain`, `CollideArcToPolygonApproximation`,
//! `TransformShallowArcToPolygon` etc.) are deferred to the shapes layer.

use kicad_math::box2::Box2I;
use kicad_math::eda_angle::{EdaAngle, EdaAngleUnit};
use kicad_math::seg::Seg;
use kicad_math::shape::{MIN_PRECISION_IU, Shape, ShapeType};
use kicad_math::shape_arc::ShapeArc;
use kicad_math::vector2d::{Vector2I, Vector2L};

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

fn deg(d: f64) -> EdaAngle {
    EdaAngle::new(d, EdaAngleUnit::Degrees)
}

/// `KI_TEST::IsVecWithinTol<VECTOR2I>`
fn vec_within_tol(a: Vector2I, b: Vector2I, tol: i32) -> bool {
    (a.x - b.x).abs() <= tol && (a.y - b.y).abs() <= tol
}

/// `KI_TEST::IsWithin<double>`
fn within(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

/// `KI_TEST::IsWithinWrapped<double>`
fn within_wrapped(a: f64, b: f64, wrap: f64, tol: f64) -> bool {
    let diff = (a - b).rem_euclid(wrap);
    diff <= tol || (wrap - diff) <= tol
}

/// `KI_TEST::IsBoxWithinTol<BOX2I>`
fn box_within_tol(a: &Box2I, b: &Box2I, tol: i32) -> bool {
    vec_within_tol(a.get_origin(), b.get_origin(), tol)
        && vec_within_tol(a.get_end(), b.get_end(), tol)
}

/// `ARC_PROPERTIES`
struct ArcProperties {
    center_point: Vector2I,
    start_point: Vector2I,
    end_point: Vector2I,
    center_angle: f64,
    start_angle: f64,
    end_angle: f64,
    radius: i32,
    bbox: Box2I,
}

fn bbox(x: i32, y: i32, w: i64, h: i64) -> Box2I {
    Box2I::new(v(x, y), Vector2L::new(w, h))
}

/// `CheckArcGeom`
fn check_arc_geom(arc: &ShapeArc, props: &ArcProperties, syn_err_iu: i32) {
    // Angular error - note this can get quite large for very small arcs,
    // as the integral position rounding has a relatively greater effect
    let angle_tol_deg = 2.0;

    // Position error - rounding to nearest integer
    let pos_tol = 1;

    assert!(
        vec_within_tol(arc.get_p0(), props.start_point, pos_tol),
        "P0 {:?} != {:?}",
        arc.get_p0(),
        props.start_point
    );
    assert!(
        vec_within_tol(arc.get_p1(), props.end_point, pos_tol),
        "P1 {:?} != {:?}",
        arc.get_p1(),
        props.end_point
    );
    assert!(
        vec_within_tol(arc.get_center(), props.center_point, syn_err_iu),
        "center {:?} != {:?}",
        arc.get_center(),
        props.center_point
    );
    assert!(
        within_wrapped(
            arc.get_central_angle().as_degrees(),
            props.center_angle,
            360.0,
            angle_tol_deg
        ),
        "central angle {} != {}",
        arc.get_central_angle().as_degrees(),
        props.center_angle
    );
    assert!(
        within_wrapped(
            arc.get_start_angle().as_degrees(),
            props.start_angle,
            360.0,
            angle_tol_deg
        ),
        "start angle {} != {}",
        arc.get_start_angle().as_degrees(),
        props.start_angle
    );
    assert!(
        within_wrapped(
            arc.get_end_angle().as_degrees(),
            props.end_angle,
            360.0,
            angle_tol_deg
        ),
        "end angle {} != {}",
        arc.get_end_angle().as_degrees(),
        props.end_angle
    );
    assert!(
        within(arc.get_radius(), props.radius as f64, syn_err_iu as f64),
        "radius {} != {}",
        arc.get_radius(),
        props.radius
    );

    // Angle normalization contracts
    assert!(arc.get_start_angle().as_degrees() >= 0.0);
    assert!(arc.get_start_angle().as_degrees() <= 360.0);
    assert!(arc.get_end_angle().as_degrees() >= 0.0);
    assert!(arc.get_end_angle().as_degrees() <= 360.0);
    assert!(arc.get_central_angle().as_degrees() >= -360.0);
    assert!(arc.get_central_angle().as_degrees() <= 360.0);

    // Check the chord agrees
    let chord = arc.get_chord();
    assert!(vec_within_tol(chord.a, props.start_point, pos_tol));
    assert!(vec_within_tol(chord.b, props.end_point, pos_tol));

    // All arcs are solid
    assert!(arc.is_solid());

    assert!(
        box_within_tol(&arc.bbox(0), &props.bbox, pos_tol),
        "bbox {:?} != {:?}",
        arc.bbox(0),
        props.bbox
    );
}

/// `CheckArc` (the C++ also exercises `Clone()`; we exercise the derived `Clone`).
fn check_arc(arc: &ShapeArc, props: &ArcProperties, syn_err_iu: i32) {
    check_arc_geom(arc, props, syn_err_iu);

    let new_arc = arc.clone();
    assert_eq!(new_arc.shape_type(), ShapeType::Arc);
    check_arc_geom(&new_arc, props, syn_err_iu);
}

#[test]
fn null_ctor() {
    let arc = ShapeArc::default();

    assert_eq!(arc.get_width(), 0);

    let null_props = ArcProperties {
        center_point: v(0, 0),
        start_point: v(0, 0),
        end_point: v(0, 0),
        center_angle: 0.0,
        start_angle: 0.0,
        end_angle: 0.0,
        radius: 0,
        bbox: Box2I::default(),
    };

    check_arc(&arc, &null_props, 1);
}

#[test]
fn basic_sme_geom() {
    struct Case {
        name: &'static str,
        start: Vector2I,
        mid: Vector2I,
        end: Vector2I,
        width: i32,
        props: ArcProperties,
    }

    let cases = [
        Case {
            name: "S(-100,0), M(0,100), E(100,0)",
            start: v(-100, 0),
            mid: v(0, 100),
            end: v(100, 0),
            width: 0,
            props: ArcProperties {
                center_point: v(0, 0),
                start_point: v(-100, 0),
                end_point: v(100, 0),
                center_angle: 180.0,
                start_angle: 180.0,
                end_angle: 0.0,
                radius: 100,
                bbox: bbox(-100, 0, 200, 100),
            },
        },
        Case {
            name: "S(100,0), M(0,100), E(-100,0) (reversed)",
            start: v(100, 0),
            mid: v(0, 100),
            end: v(-100, 0),
            width: 0,
            props: ArcProperties {
                center_point: v(0, 0),
                start_point: v(100, 0),
                end_point: v(-100, 0),
                center_angle: -180.0,
                start_angle: 0.0,
                end_angle: 180.0,
                radius: 100,
                bbox: bbox(-100, 0, 200, 100),
            },
        },
        // This data has a midpoint not exactly at the midway point of the arc.
        // This should be corrected by the constructor.
        Case {
            name: "S(100,0), M(-100,0), E(0,100) (bad midpoint)",
            start: v(100, 0),
            mid: v(-100, 0),
            end: v(0, 100),
            width: 0,
            props: ArcProperties {
                center_point: v(0, 0),
                start_point: v(100, 0),
                end_point: v(0, 100),
                center_angle: -270.0,
                start_angle: 0.0,
                end_angle: 90.0,
                radius: 100,
                bbox: bbox(-100, -100, 200, 200),
            },
        },
    ];

    for c in &cases {
        let this_arc = ShapeArc::from_three_points(c.start, c.mid, c.end, c.width);
        println!("case: {}", c.name);
        check_arc(&this_arc, &c.props, 1);
    }
}

struct ArcCentrePtAngle {
    center_point: Vector2I,
    start_point: Vector2I,
    center_angle: f64,
}

#[test]
fn basic_cpa_geom() {
    struct Case {
        name: &'static str,
        geom: ArcCentrePtAngle,
        width: i32,
        props: ArcProperties,
    }

    let cases = [
        Case {
            name: "C(0,0) 114 + 360 degree",
            geom: ArcCentrePtAngle {
                center_point: v(0, 0),
                start_point: v(-306451, 687368),
                center_angle: 360.0,
            },
            width: 0,
            props: ArcProperties {
                center_point: v(0, 0),
                start_point: v(-306451, 687368),
                end_point: v(-306451, 687368),
                center_angle: 360.0,
                start_angle: 113.95929,
                end_angle: 113.95929,
                radius: 752587,
                bbox: bbox(-752587, -752587, 1505174, 1505174),
            },
        },
        Case {
            name: "C(0,0) 180 + 360 degree",
            geom: ArcCentrePtAngle {
                center_point: v(0, 0),
                start_point: v(-100, 0),
                center_angle: 360.0,
            },
            width: 0,
            props: ArcProperties {
                center_point: v(0, 0),
                start_point: v(-100, 0),
                end_point: v(-100, 0),
                center_angle: 360.0,
                start_angle: 180.0,
                end_angle: 180.0,
                radius: 100,
                bbox: bbox(-100, -100, 200, 200),
            },
        },
        Case {
            name: "C(0,0) 180 + 90 degree",
            geom: ArcCentrePtAngle {
                center_point: v(0, 0),
                start_point: v(-100, 0),
                center_angle: 90.0,
            },
            width: 0,
            props: ArcProperties {
                center_point: v(0, 0),
                start_point: v(-100, 0),
                end_point: v(0, -100),
                center_angle: 90.0,
                start_angle: 180.0,
                end_angle: 270.0,
                radius: 100,
                bbox: bbox(-100, -100, 100, 100),
            },
        },
        Case {
            name: "C(100,200)  0 - 30 degree",
            geom: ArcCentrePtAngle {
                center_point: v(100, 200),
                start_point: v(300, 200),
                center_angle: -30.0,
            },
            width: 0,
            props: ArcProperties {
                center_point: v(100, 200),
                start_point: v(300, 200),
                end_point: v(273, 100), // 200 * sin(30) = 100, 200 * cos(30) = 173
                center_angle: -30.0,
                start_angle: 0.0,
                end_angle: 330.0,
                radius: 200,
                bbox: bbox(273, 100, 27, 100),
            },
        },
        // This is a "fan shape" which includes the top quadrant point,
        // so it exercises the bounding box code (centre and end points
        // do not contain the top quadrant)
        Case {
            name: "C(0,0) 30 + 120 degree",
            geom: ArcCentrePtAngle {
                center_point: v(0, 0),
                start_point: v(17320, 10000),
                center_angle: 120.0,
            },
            width: 0,
            props: ArcProperties {
                center_point: v(0, 0),
                start_point: v(17320, 10000),
                end_point: v(-17320, 10000),
                center_angle: 120.0,
                start_angle: 30.0,
                end_angle: 150.0,
                radius: 20000,
                // bbox defined by: centre, top quadrant point, two endpoints
                bbox: bbox(-17320, 10000, 17320 * 2, 10000),
            },
        },
        // An arc that covers three quadrant points (L/R, bottom)
        Case {
            name: "C(0,0) 150 + 240 degree",
            geom: ArcCentrePtAngle {
                center_point: v(0, 0),
                start_point: v(-17320, 10000),
                center_angle: 240.0,
            },
            width: 0,
            props: ArcProperties {
                center_point: v(0, 0),
                start_point: v(-17320, 10000),
                end_point: v(17320, 10000),
                center_angle: 240.0,
                start_angle: 150.0,
                end_angle: 30.0,
                radius: 20000,
                // bbox defined by: L/R quads, bottom quad and start/end
                bbox: bbox(-20000, -20000, 40000, 30000),
            },
        },
        // Same as above but reverse direction
        Case {
            name: "C(0,0) 30 - 300 degree",
            geom: ArcCentrePtAngle {
                center_point: v(0, 0),
                start_point: v(17320, 10000),
                center_angle: -240.0,
            },
            width: 0,
            props: ArcProperties {
                center_point: v(0, 0),
                start_point: v(17320, 10000),
                end_point: v(-17320, 10000),
                center_angle: -240.0,
                start_angle: 30.0,
                end_angle: 150.0,
                radius: 20000,
                // bbox defined by: L/R quads, bottom quad and start/end
                bbox: bbox(-20000, -20000, 40000, 30000),
            },
        },
    ];

    for c in &cases {
        let this_arc = ShapeArc::from_center_start_angle(
            c.geom.center_point,
            c.geom.start_point,
            deg(c.geom.center_angle),
            c.width,
        );
        println!("case: {}", c.name);
        check_arc(&this_arc, &c.props, 1);
    }
}

#[test]
fn basic_ttr_geom() {
    struct Case {
        name: &'static str,
        segment_1: Seg,
        segment_2: Seg,
        radius: i32,
        width: i32,
        props: ArcProperties,
    }

    let cases = [
        Case {
            name: "90 degree segments intersecting",
            segment_1: Seg::from_coords(0, 0, 0, 1000),
            segment_2: Seg::from_coords(0, 0, 1000, 0),
            radius: 1000,
            width: 0,
            props: ArcProperties {
                center_point: v(1000, 1000),
                start_point: v(0, 1000), // start on first segment
                end_point: v(1000, 0),   // end on second segment
                center_angle: 90.0,      // positive angle due to start/end
                start_angle: 180.0,
                end_angle: 270.0,
                radius: 1000,
                bbox: bbox(0, 0, 1000, 1000),
            },
        },
        Case {
            name: "45 degree segments intersecting",
            segment_1: Seg::from_coords(0, 0, 0, 1000),
            segment_2: Seg::from_coords(0, 0, 1000, 1000),
            radius: 1000,
            width: 0,
            props: ArcProperties {
                center_point: v(1000, 2414),
                start_point: v(0, 2414),    // start on first segment
                end_point: v(1707, 1707),   // end on second segment
                center_angle: 135.0,        // positive angle due to start/end
                start_angle: 180.0,
                end_angle: 315.0,
                radius: 1000,
                bbox: bbox(0, 1414, 1707, 1000),
            },
        },
        Case {
            name: "135 degree segments intersecting",
            segment_1: Seg::from_coords(0, 0, 0, 1000),
            segment_2: Seg::from_coords(0, 0, 1000, -1000),
            radius: 1000,
            width: 0,
            props: ArcProperties {
                center_point: v(1000, 414),
                start_point: v(0, 414),  // start on first segment ( radius * tan(45 / 2) )
                end_point: v(293, -293), // end on second segment (radius * 1-cos(45)) )
                center_angle: 45.0,      // positive angle due to start/end
                start_angle: 180.0,
                end_angle: 225.0,
                radius: 1000,
                bbox: bbox(0, -293, 293, 707),
            },
        },
    ];

    for c in &cases {
        for test_case in 0..8 {
            let mut seg1 = c.segment_1;
            let mut seg2 = c.segment_2;
            let mut props = ArcProperties {
                center_point: c.props.center_point,
                start_point: c.props.start_point,
                end_point: c.props.end_point,
                center_angle: c.props.center_angle,
                start_angle: c.props.start_angle,
                end_angle: c.props.end_angle,
                radius: c.props.radius,
                bbox: c.props.bbox,
            };

            if test_case > 3 {
                // Swap input segments.
                seg1 = c.segment_2;
                seg2 = c.segment_1;

                // The result should swap start and end points and invert the angles:
                props.end_point = c.props.start_point;
                props.start_point = c.props.end_point;
                props.start_angle = c.props.end_angle;
                props.end_angle = c.props.start_angle;
                props.center_angle = -c.props.center_angle;
            }

            // Test all combinations of start and end points for the segments
            if (test_case % 4) == 1 || (test_case % 4) == 3 {
                // Swap start and end points for seg1
                std::mem::swap(&mut seg1.a, &mut seg1.b);
            }

            if (test_case % 4) == 2 || (test_case % 4) == 3 {
                // Swap start and end points for seg2
                std::mem::swap(&mut seg2.a, &mut seg2.b);
            }

            let this_arc = ShapeArc::from_two_segments(&seg1, &seg2, c.radius, c.width);

            println!("case: {} variant {}", c.name, test_case);
            // Error of 4 IU permitted for the center and radius calculation
            check_arc(&this_arc, &props, MIN_PRECISION_IU);
        }
    }
}

#[test]
fn basic_sec_geom() {
    struct Case {
        name: &'static str,
        start: Vector2I,
        end: Vector2I,
        center: Vector2I,
        clockwise: bool,
        expected_mid: Vector2I,
    }

    let cases = [
        Case { name: "180 deg, clockwise", start: v(100, 0), end: v(0, 0), center: v(50, 0), clockwise: true, expected_mid: v(50, -50) },
        Case { name: "180 deg, anticlockwise", start: v(100, 0), end: v(0, 0), center: v(50, 0), clockwise: false, expected_mid: v(50, 50) },
        Case { name: "180 deg flipped, clockwise", start: v(0, 0), end: v(100, 0), center: v(50, 0), clockwise: true, expected_mid: v(50, 50) },
        Case { name: "180 deg flipped, anticlockwise", start: v(0, 0), end: v(100, 0), center: v(50, 0), clockwise: false, expected_mid: v(50, -50) },
        Case { name: "90 deg, clockwise", start: v(-100, 0), end: v(0, 100), center: v(0, 0), clockwise: true, expected_mid: v(-71, 71) },
        Case { name: "90 deg, anticlockwise", start: v(-100, 0), end: v(0, 100), center: v(0, 0), clockwise: false, expected_mid: v(71, -71) },
    ];

    for c in &cases {
        let mut this_arc = ShapeArc::default();
        this_arc.construct_from_start_end_center(c.start, c.end, c.center, c.clockwise, 0.0);

        assert_eq!(this_arc.get_arc_mid(), c.expected_mid, "{}", c.name);
    }
}

#[test]
fn collide_pt() {
    struct Case {
        name: &'static str,
        geom: ArcCentrePtAngle,
        arc_clearance: i32,
        point: Vector2I,
        exp_result: bool,
        exp_distance: i32,
    }

    fn cpa(cx: i32, cy: i32, sx: i32, sy: i32, angle: f64) -> ArcCentrePtAngle {
        ArcCentrePtAngle {
            center_point: v(cx, cy),
            start_point: v(sx, sy),
            center_angle: angle,
        }
    }

    #[rustfmt::skip]
    let cases = [
        Case { name: " 270deg, 0 cl, 0   deg    ", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 0, point: v(100, 0), exp_result: true, exp_distance: 0 },
        Case { name: " 270deg, 0 cl, 90  deg    ", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 0, point: v(0, 100), exp_result: true, exp_distance: 0 },
        Case { name: " 270deg, 0 cl, 180 deg    ", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 0, point: v(-100, 0), exp_result: true, exp_distance: 0 },
        Case { name: " 270deg, 0 cl, 270 deg    ", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 0, point: v(0, -100), exp_result: true, exp_distance: 0 },
        Case { name: " 270deg, 0 cl, 45  deg    ", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 0, point: v(71, 71), exp_result: true, exp_distance: 0 },
        Case { name: " 270deg, 0 cl, -45 deg    ", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 0, point: v(71, -71), exp_result: false, exp_distance: -1 },
        Case { name: "-270deg, 0 cl, 0   deg    ", geom: cpa(0, 0, 100, 0, -270.0), arc_clearance: 0, point: v(100, 0), exp_result: true, exp_distance: 0 },
        Case { name: "-270deg, 0 cl, 90  deg    ", geom: cpa(0, 0, 100, 0, -270.0), arc_clearance: 0, point: v(0, 100), exp_result: true, exp_distance: 0 },
        Case { name: "-270deg, 0 cl, 180 deg    ", geom: cpa(0, 0, 100, 0, -270.0), arc_clearance: 0, point: v(-100, 0), exp_result: true, exp_distance: 0 },
        Case { name: "-270deg, 0 cl, 270 deg    ", geom: cpa(0, 0, 100, 0, -270.0), arc_clearance: 0, point: v(0, -100), exp_result: true, exp_distance: 0 },
        Case { name: "-270deg, 0 cl, 45  deg    ", geom: cpa(0, 0, 100, 0, -270.0), arc_clearance: 0, point: v(71, 71), exp_result: false, exp_distance: -1 },
        Case { name: "-270deg, 0 cl, -45 deg    ", geom: cpa(0, 0, 100, 0, -270.0), arc_clearance: 0, point: v(71, -71), exp_result: true, exp_distance: 0 },
        Case { name: " 270deg, 5 cl, 0   deg, 5 pos X", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 5, point: v(105, 0), exp_result: true, exp_distance: 5 },
        Case { name: " 270deg, 5 cl, 0  deg, 5 pos Y", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 5, point: v(100, -5), exp_result: true, exp_distance: 5 },
        Case { name: " 270deg, 5 cl, 90  deg, 5 pos", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 5, point: v(0, 105), exp_result: true, exp_distance: 5 },
        Case { name: " 270deg, 5 cl, 180 deg, 5 pos", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 5, point: v(-105, 0), exp_result: true, exp_distance: 5 },
        Case { name: " 270deg, 5 cl, 270 deg, 5 pos", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 5, point: v(0, -105), exp_result: true, exp_distance: 5 },
        Case { name: " 270deg, 5 cl, 0   deg, 5 neg", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 5, point: v(105, 0), exp_result: true, exp_distance: 5 },
        Case { name: " 270deg, 5 cl, 90  deg, 5 neg", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 5, point: v(0, 105), exp_result: true, exp_distance: 5 },
        Case { name: " 270deg, 5 cl, 180 deg, 5 neg", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 5, point: v(-105, 0), exp_result: true, exp_distance: 5 },
        Case { name: " 270deg, 5 cl, 270 deg, 5 neg", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 5, point: v(0, -105), exp_result: true, exp_distance: 5 },
        Case { name: " 270deg, 5 cl, 45  deg, 5 pos", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 5, point: v(74, 75), exp_result: true, exp_distance: 5 }, // 74.246, -74.246
        Case { name: " 270deg, 5 cl, -45 deg, 5 pos", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 5, point: v(74, -75), exp_result: false, exp_distance: -1 }, // 74.246, -74.246
        Case { name: " 270deg, 5 cl, 45  deg, 5 neg", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 5, point: v(67, 67), exp_result: true, exp_distance: 5 }, // 67.17, 67.17
        Case { name: " 270deg, 5 cl, -45 deg, 5 neg", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 5, point: v(67, -67), exp_result: false, exp_distance: -1 }, // 67.17, -67.17
        Case { name: " 270deg, 4 cl, 0   deg pos", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 4, point: v(105, 0), exp_result: false, exp_distance: -1 },
        Case { name: " 270deg, 4 cl, 90  deg pos", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 4, point: v(0, 105), exp_result: false, exp_distance: -1 },
        Case { name: " 270deg, 4 cl, 180 deg pos", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 4, point: v(-105, 0), exp_result: false, exp_distance: -1 },
        Case { name: " 270deg, 4 cl, 270 deg pos", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 4, point: v(0, -105), exp_result: false, exp_distance: -1 },
        Case { name: "  90deg, 0 cl,   0 deg    ", geom: cpa(0, 0, 71, -71, 90.0), arc_clearance: 0, point: v(71, -71), exp_result: true, exp_distance: 0 },
        Case { name: "  90deg, 0 cl,  45 deg    ", geom: cpa(0, 0, 71, -71, 90.0), arc_clearance: 0, point: v(100, 0), exp_result: true, exp_distance: 0 },
        Case { name: "  90deg, 0 cl,  90 deg    ", geom: cpa(0, 0, 71, -71, 90.0), arc_clearance: 0, point: v(71, 71), exp_result: true, exp_distance: 0 },
        Case { name: "  90deg, 0 cl, 135 deg    ", geom: cpa(0, 0, 71, -71, 90.0), arc_clearance: 0, point: v(0, -100), exp_result: false, exp_distance: -1 },
        Case { name: "  90deg, 0 cl, -45 deg    ", geom: cpa(0, 0, 71, -71, 90.0), arc_clearance: 0, point: v(0, 100), exp_result: false, exp_distance: -1 },
        Case { name: " -90deg, 0 cl,   0 deg    ", geom: cpa(0, 0, 71, 71, -90.0), arc_clearance: 0, point: v(71, -71), exp_result: true, exp_distance: 0 },
        Case { name: " -90deg, 0 cl,  45 deg    ", geom: cpa(0, 0, 71, 71, -90.0), arc_clearance: 0, point: v(100, 0), exp_result: true, exp_distance: 0 },
        Case { name: " -90deg, 0 cl,  90 deg    ", geom: cpa(0, 0, 71, 71, -90.0), arc_clearance: 0, point: v(71, 71), exp_result: true, exp_distance: 0 },
        Case { name: " -90deg, 0 cl, 135 deg    ", geom: cpa(0, 0, 71, 71, -90.0), arc_clearance: 0, point: v(0, -100), exp_result: false, exp_distance: -1 },
        Case { name: " -90deg, 0 cl, -45 deg    ", geom: cpa(0, 0, 71, 71, -90.0), arc_clearance: 0, point: v(0, 100), exp_result: false, exp_distance: -1 },
        Case { name: "issue 11358 collide", geom: cpa(119888000, 60452000, 120904000, 60452000, 360.0), arc_clearance: 0, point: v(120395500, 59571830), exp_result: true, exp_distance: 0 },
        Case { name: "issue 11358 dist", geom: cpa(119888000, 60452000, 120904000, 60452000, 360.0), arc_clearance: 100, point: v(118872050, 60452000), exp_result: true, exp_distance: 50 },
    ];

    for c in &cases {
        let mut arc = ShapeArc::from_center_start_angle(
            c.geom.center_point,
            c.geom.start_point,
            deg(c.geom.center_angle),
            0,
        );

        // Test a zero width arc (distance should equal the clearance)
        {
            let mut dist = -1;
            assert_eq!(
                arc.collide_point(c.point, c.arc_clearance, Some(&mut dist), None),
                c.exp_result,
                "{} (clearance)",
                c.name
            );
            assert_eq!(dist, c.exp_distance, "{} (clearance dist)", c.name);
        }

        // Test by changing the width of the arc (distance should equal zero)
        {
            let mut dist = -1;
            arc.set_width(c.arc_clearance * 2);
            assert_eq!(
                arc.collide_point(c.point, 0, Some(&mut dist), None),
                c.exp_result,
                "{} (width)",
                c.name
            );

            if c.exp_result {
                assert_eq!(dist, 0, "{} (width dist)", c.name);
            } else {
                assert_eq!(dist, -1, "{} (width dist)", c.name);
            }
        }
    }
}

#[test]
fn collide_seg() {
    struct Case {
        name: &'static str,
        geom: ArcCentrePtAngle,
        arc_clearance: i32,
        seg: Seg,
        exp_result: bool,
        exp_distance: i32,
        collide_point: Vector2I,
    }

    fn cpa(cx: i32, cy: i32, sx: i32, sy: i32, angle: f64) -> ArcCentrePtAngle {
        ArcCentrePtAngle {
            center_point: v(cx, cy),
            start_point: v(sx, sy),
            center_angle: angle,
        }
    }

    #[rustfmt::skip]
    let cases = [
        Case { name: "0   deg    ", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 0, seg: Seg::new(v(100, 0), v(50, 0)), exp_result: true, exp_distance: 0, collide_point: v(100, 0) },
        Case { name: "90  deg    ", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 0, seg: Seg::new(v(0, 100), v(0, 50)), exp_result: true, exp_distance: 0, collide_point: v(0, 100) },
        Case { name: "180 deg    ", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 0, seg: Seg::new(v(-100, 0), v(-50, 0)), exp_result: true, exp_distance: 0, collide_point: v(-100, 0) },
        Case { name: "270 deg    ", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 0, seg: Seg::new(v(0, -100), v(0, -50)), exp_result: true, exp_distance: 0, collide_point: v(0, -100) },
        Case { name: "45  deg    ", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 0, seg: Seg::new(v(71, 71), v(35, 35)), exp_result: true, exp_distance: 0, collide_point: v(70, 70) },
        Case { name: "-45 deg    ", geom: cpa(0, 0, 100, 0, 270.0), arc_clearance: 0, seg: Seg::new(v(71, -71), v(35, -35)), exp_result: false, exp_distance: -1, collide_point: v(0, 0) },
        Case { name: "seg inside arc start", geom: cpa(0, 0, 71, -71, 90.0), arc_clearance: 10, seg: Seg::new(v(90, 0), v(-35, 0)), exp_result: true, exp_distance: 10, collide_point: v(100, 0) },
        Case { name: "seg inside arc end", geom: cpa(0, 0, 71, -71, 90.0), arc_clearance: 10, seg: Seg::new(v(-35, 0), v(90, 0)), exp_result: true, exp_distance: 10, collide_point: v(100, 0) },
        Case { name: "large diameter arc", geom: cpa(172367922, 82282076, 162530000, 92120000, -45.0), arc_clearance: 433300, seg: Seg::new(v(162096732, 92331236), v(162096732, 78253268)), exp_result: true, exp_distance: 433268, collide_point: v(162530000, 92120000) },
        Case { name: "upside down collide", geom: cpa(26250000, 16520000, 28360000, 16520000, 90.0), arc_clearance: 0, seg: Seg::new(v(27545249, 18303444), v(27545249, 18114500)), exp_result: true, exp_distance: 0, collide_point: v(27545249, 18185662) },
    ];

    for c in &cases {
        let mut arc = ShapeArc::from_center_start_angle(
            c.geom.center_point,
            c.geom.start_point,
            deg(c.geom.center_angle),
            0,
        );

        // Test a zero width arc (distance should equal the clearance)
        {
            let mut dist = -1;
            assert_eq!(
                arc.collide_seg(&c.seg, c.arc_clearance, Some(&mut dist), None),
                c.exp_result,
                "{} (clearance)",
                c.name
            );
            assert_eq!(dist, c.exp_distance, "{} (clearance dist)", c.name);
        }

        // Test by changing the width of the arc (distance should equal zero)
        {
            let mut dist = -1;
            arc.set_width(c.arc_clearance * 2);
            assert_eq!(
                arc.collide_seg(&c.seg, 0, Some(&mut dist), None),
                c.exp_result,
                "{} (width)",
                c.name
            );

            if c.exp_result {
                assert_eq!(dist, 0, "{} (width dist)", c.name);
            } else {
                assert_eq!(dist, -1, "{} (width dist)", c.name);
            }
        }

        // Test Collide Point
        if c.exp_result {
            // re-create the zero-width arc, mirroring the C++ test which uses
            // separate BOOST_TEST_CONTEXT blocks but a shared arc whose width was
            // changed; the C++ resets nothing, so use the widened arc.
            let mut collide_point = Vector2I::default();
            let mut dist = -1;
            arc.collide_seg(
                &c.seg,
                c.arc_clearance,
                Some(&mut dist),
                Some(&mut collide_point),
            );
            assert_eq!(collide_point, c.collide_point, "{} (collide point)", c.name);
        }
    }
}

#[test]
fn arc_to_polyline() {
    struct Case {
        name: &'static str,
        geom: ArcCentrePtAngle,
    }

    let cases = [
        Case {
            name: "Zero rad",
            geom: ArcCentrePtAngle {
                center_point: v(0, 0),
                start_point: v(0, 0),
                center_angle: 180.0,
            },
        },
        Case {
            name: "Semicircle",
            geom: ArcCentrePtAngle {
                center_point: v(0, 0),
                start_point: v(-1000000, 0),
                center_angle: 180.0,
            },
        },
        // check that very small circles don't fall apart and that reverse angles
        // work too
        Case {
            name: "Extremely small semicircle",
            geom: ArcCentrePtAngle {
                center_point: v(0, 0),
                start_point: v(-1000, 0),
                center_angle: -180.0,
            },
        },
        // Make sure it doesn't only work for "easy" angles
        Case {
            name: "Non-round geometry",
            geom: ArcCentrePtAngle {
                center_point: v(0, 0),
                start_point: v(1234567, 0),
                center_angle: 42.22,
            },
        },
    ];

    let width = 0;

    // Note: do not expect accuracies around 1 to work.  We use integers internally
    // so we're liable to rounding errors.  In PCBNew accuracy defaults to 5000 and
    // we don't recommend anything lower than 1000 (for performance reasons).
    let accuracy = 100;
    let epsilon = 1;

    let points_near_circle = |points: &[Vector2I], centre: Vector2I, rad: i32, tol: i32| -> bool {
        points.iter().all(|p| {
            let dist = (*p - centre).euclidean_norm();
            (dist - rad).abs() <= tol
        })
    };

    for c in &cases {
        let this_arc = ShapeArc::from_center_start_angle(
            c.geom.center_point,
            c.geom.start_point,
            deg(c.geom.center_angle),
            width,
        );

        let chain = this_arc.convert_to_polyline(accuracy, None);

        // Start point (exactly) where expected
        assert_eq!(chain[0], c.geom.start_point, "{}", c.name);

        // End point (exactly) where expected
        assert_eq!(*chain.last().unwrap(), this_arc.get_p1(), "{}", c.name);

        let radius = (c.geom.center_point - c.geom.start_point).euclidean_norm();

        // Other points within accuracy + epsilon (for rounding) of where they should be
        assert!(
            points_near_circle(&chain, c.geom.center_point, radius, accuracy + epsilon),
            "{}: endpoints not near circle",
            c.name
        );

        let mid_points: Vec<Vector2I> = chain
            .windows(2)
            .map(|w| (w[0] + w[1]) / 2.0)
            .collect();

        assert!(
            points_near_circle(&mid_points, c.geom.center_point, radius, accuracy + epsilon),
            "{}: midpoints not near circle",
            c.name
        );
    }
}

/// `CollideNearlyFlatArcDoesNotOverflow`: arcs with near-INT_MAX radius must not
/// crash in `Collide`.
#[test]
fn collide_nearly_flat_arc_does_not_overflow() {
    // Values from the core dump: a nearly-flat arc with enormous radius
    let start = v(68208364, -8000);
    let mid = v(771364, 500000);
    let end = v(35224335, -7999);
    let width = 1270000;

    let arc = ShapeArc::from_three_points(start, mid, end, width);

    // Radius should be near or above INT_MAX/2, triggering the segment fallback
    assert!(arc.get_radius() >= i32::MAX as f64 / 2.0);

    // Point near the arc endpoints.  Must not crash.
    let test_pt = v(35224298, -5381);
    let mut actual = 0;
    let mut location = Vector2I::default();

    arc.collide_point(test_pt, 635000, Some(&mut actual), Some(&mut location));

    // Segment near the arc.  Must not crash.
    let test_seg = Seg::new(v(35224298, -5381), v(35696364, -32988651));

    arc.collide_seg(&test_seg, 635000, Some(&mut actual), Some(&mut location));
}

/// `DegenerateArcCoincidentPoints`: three near-coincident points must not
/// fabricate a multi-metre circumcircle.
#[test]
fn degenerate_arc_coincident_points() {
    let arc = ShapeArc::from_three_points(
        v(135674000, 84576744),
        v(135673999, 84576744),
        v(135673998, 84576744),
        100000,
    );

    assert!(arc.get_radius() < 10.0);

    let poly = arc.convert_to_polyline(ShapeArc::default_accuracy_for_pcb(), None);

    let mut poly_bbox = Box2I::default();
    poly_bbox.compute(&poly);

    assert!(poly_bbox.get_width() < 1000); // < 1 um
    assert!(poly_bbox.get_height() < 1000);
    assert!(arc.get_length() < 1000.0);
}
