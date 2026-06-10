//! Ported from `qa/tests/libs/kimath/math/test_box2.cpp` (suite `BOX2TESTS`).

use kicad_math::box2::{Box2D, Box2I};
use kicad_math::vector2d::{Vector2D, Vector2I, Vector2L};

fn vec_within_tol_d(a: Vector2D, b: Vector2D, tol: f64) -> bool {
    (a.x - b.x).abs() <= tol && (a.y - b.y).abs() <= tol
}

#[test]
fn default_constructor() {
    let b = Box2I::default();
    assert_eq!(b.get_position(), Vector2I::new(0, 0));
    assert_eq!(b.get_size(), Vector2L::new(0, 0));
}

#[test]
fn basic_int() {
    let b = Box2I::from_pos_size(Vector2I::new(1, 2), Vector2I::new(3, 4));

    assert_eq!(b.get_position(), Vector2I::new(1, 2));
    assert_eq!(b.get_size(), Vector2L::new(3, 4));

    // Check the equality operator
    assert_eq!(b, Box2I::from_pos_size(Vector2I::new(1, 2), Vector2I::new(3, 4)));

    // Inflate in-place
    let mut inflated = b;
    inflated.inflate(1);
    assert_eq!(inflated.get_position(), Vector2I::new(0, 1));
    assert_eq!(inflated.get_size(), Vector2L::new(5, 6));

    // GetInflated
    let inflated2 = b.get_inflated(1);
    assert_eq!(inflated2, inflated);
}

/// The `Constexpr` C++ test, run-time in Rust.
#[test]
fn constexpr_like() {
    let box_1_2_3_4 = Box2I::from_pos_size(Vector2I::new(1, 2), Vector2I::new(3, 4));
    assert_eq!(box_1_2_3_4.get_position(), Vector2I::new(1, 2));
    assert_eq!(box_1_2_3_4.get_size(), Vector2L::new(3, 4));

    let box0_1_5_6 = box_1_2_3_4.get_inflated(1);
    assert_eq!(box0_1_5_6.get_position(), Vector2I::new(0, 1));
    assert_eq!(box0_1_5_6.get_size(), Vector2L::new(5, 6));

    assert!(box_1_2_3_4.squared_diagonal() < box0_1_5_6.squared_diagonal());

    let mut box1_2_100_4 = box_1_2_3_4.get_with_offset(Vector2I::new(100, 0));
    box1_2_100_4.merge(&box_1_2_3_4);
    assert_eq!(box1_2_100_4.get_position(), Vector2I::new(1, 2));
    assert_eq!(box1_2_100_4.get_size(), Vector2L::new(103, 4));
}

#[test]
fn basic_double() {
    let tol = 0.000001;
    let b = Box2D::from_pos_size(Vector2D::new(1.0, 2.0), Vector2D::new(3.0, 4.0));

    // Inflate by non-integer amount
    let mut inflated = b;
    inflated.inflate(1.5);
    assert!(vec_within_tol_d(
        inflated.get_position(),
        Vector2D::new(-0.5, 0.5),
        tol
    ));
    assert!(vec_within_tol_d(
        inflated.get_size(),
        Vector2D::new(6.0, 7.0),
        tol
    ));
}

#[test]
fn by_corners() {
    let box_by_corners = Box2I::by_corners(Vector2I::new(1, 2), Vector2I::new(3, 4));
    let box_by_pos_size = Box2I::from_pos_size(Vector2I::new(1, 2), Vector2I::new(2, 2));

    assert_eq!(box_by_corners, box_by_pos_size);
}

#[test]
fn by_centre() {
    let box_by_center = Box2I::by_center(Vector2I::new(100, 100), Vector2L::new(20, 20));
    let box_by_pos_size = Box2I::from_pos_size(Vector2I::new(90, 90), Vector2I::new(20, 20));

    assert_eq!(box_by_center, box_by_pos_size);
}

#[test]
fn test_closest_point_to() {
    let b = Box2D::from_pos_size(Vector2D::new(1.0, 2.0), Vector2D::new(3.0, 4.0));

    // check all quadrants

    // top left
    assert_eq!(b.nearest_point(Vector2D::new(0.0, 0.0)), Vector2D::new(1.0, 2.0));

    // top
    assert_eq!(b.nearest_point(Vector2D::new(2.0, 0.0)), Vector2D::new(2.0, 2.0));

    // top right
    assert_eq!(b.nearest_point(Vector2D::new(6.0, 0.0)), Vector2D::new(4.0, 2.0));

    // right
    assert_eq!(b.nearest_point(Vector2D::new(6.0, 5.0)), Vector2D::new(4.0, 5.0));

    // bottom right
    assert_eq!(b.nearest_point(Vector2D::new(6.0, 7.0)), Vector2D::new(4.0, 6.0));

    // bottom
    assert_eq!(b.nearest_point(Vector2D::new(3.0, 7.0)), Vector2D::new(3.0, 6.0));

    // bottom left
    assert_eq!(b.nearest_point(Vector2D::new(0.0, 7.0)), Vector2D::new(1.0, 6.0));

    // left
    assert_eq!(b.nearest_point(Vector2D::new(0.0, 3.0)), Vector2D::new(1.0, 3.0));

    // inside
    assert_eq!(b.nearest_point(Vector2D::new(2.0, 4.0)), Vector2D::new(2.0, 4.0));
}

#[test]
fn test_farthest_point_to() {
    let b = Box2D::from_pos_size(Vector2D::new(1.0, 2.0), Vector2D::new(3.0, 4.0));

    // note: the farthest point always is on a corner of the box

    // outside:

    // top left
    assert_eq!(b.farthest_point_to(Vector2D::new(0.0, 0.0)), Vector2D::new(4.0, 6.0));

    // top right
    assert_eq!(b.farthest_point_to(Vector2D::new(6.0, 0.0)), Vector2D::new(1.0, 6.0));

    // bottom right
    assert_eq!(b.farthest_point_to(Vector2D::new(6.0, 7.0)), Vector2D::new(1.0, 2.0));

    // bottom left
    assert_eq!(b.farthest_point_to(Vector2D::new(0.0, 7.0)), Vector2D::new(4.0, 2.0));

    // inside:

    // top left
    assert_eq!(b.farthest_point_to(Vector2D::new(2.0, 3.0)), Vector2D::new(4.0, 6.0));

    // top right
    assert_eq!(b.farthest_point_to(Vector2D::new(3.0, 3.0)), Vector2D::new(1.0, 6.0));

    // bottom right
    assert_eq!(b.farthest_point_to(Vector2D::new(3.0, 5.0)), Vector2D::new(1.0, 2.0));

    // bottom left
    assert_eq!(b.farthest_point_to(Vector2D::new(2.0, 5.0)), Vector2D::new(4.0, 2.0));
}

#[test]
fn test_intersects_circle() {
    let b = Box2D::from_pos_size(Vector2D::new(1.0, 2.0), Vector2D::new(6.0, 8.0));

    // box inside circle (touching corners)
    assert!(b.intersects_circle(Vector2D::new(4.0, 6.0), 5));

    // box completely inside circle
    assert!(b.intersects_circle(Vector2D::new(4.0, 6.0), 6));

    // circle completely inside box
    assert!(b.intersects_circle(Vector2D::new(4.0, 6.0), 2));

    // circle outside box
    assert!(!b.intersects_circle(Vector2D::new(14.0, 6.0), 5));
}

#[test]
fn test_intersects_circle_edge() {
    let b = Box2D::from_pos_size(Vector2D::new(1.0, 2.0), Vector2D::new(6.0, 8.0));

    // box touching edge
    assert!(b.intersects_circle_edge(Vector2D::new(4.0, 6.0), 5, 1));

    // box completely inside circle
    assert!(!b.intersects_circle_edge(Vector2D::new(4.0, 6.0), 6, 1));

    // circle completely inside box
    assert!(b.intersects_circle_edge(Vector2D::new(4.0, 6.0), 2, 1));

    // circle outside box
    assert!(!b.intersects_circle_edge(Vector2D::new(14.0, 6.0), 5, 1));
}
