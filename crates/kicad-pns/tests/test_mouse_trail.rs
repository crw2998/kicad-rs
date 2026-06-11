//! Unit tests for the posture solver `pns_mouse_trail_tracer.cpp`.
//! No upstream qa case exists; these exercise the documented behaviour
//! (default direction, trail-lead vector, manual flip, last-seg correction).

use kicad_math::Vector2I;
use kicad_pns::{Direction, Direction45, MouseTrailTracer};

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

#[test]
fn empty_trail_returns_default_direction() {
    let mut t = MouseTrailTracer::new();
    t.set_default_directions(Direction45::new(Direction::E), Direction45::default());
    // Fewer than 2 points and no last-seg direction => returns the init dir.
    assert_eq!(t.get_posture(v(1000, 0)).direction(), Direction::E);
}

#[test]
fn last_seg_direction_seeds_posture_when_trail_short() {
    let mut t = MouseTrailTracer::new();
    // No init direction, but a last-seg direction; mouse enabled => use it.
    t.set_default_directions(Direction45::default(), Direction45::new(Direction::N));
    assert_eq!(t.get_posture(v(0, -1000)).direction(), Direction::N);
}

#[test]
fn mouse_disabled_flips_to_last_seg_right() {
    let mut t = MouseTrailTracer::new();
    t.set_mouse_disabled(true);
    t.set_default_directions(Direction45::default(), Direction45::new(Direction::N));
    // disableMouse => last_seg.Right()
    let expected = Direction45::new(Direction::N).right().direction();
    assert_eq!(t.get_posture(v(0, -1000)).direction(), expected);
}

#[test]
fn flip_posture_turns_right_and_forces() {
    let mut t = MouseTrailTracer::new();
    t.set_default_directions(Direction45::new(Direction::E), Direction45::default());
    let before = t.get_posture(v(1000, 0));
    t.flip_posture();
    assert!(t.is_manually_forced());
    // After a manual flip the posture is the right turn of the previous dir,
    // and the manual force locks it (GetPosture returns it unchanged).
    assert_eq!(t.get_posture(v(2000, 0)).direction(), before.right().direction());
}

#[test]
fn trail_lead_vector_is_endpoint_delta() {
    let mut t = MouseTrailTracer::new();
    assert_eq!(t.get_trail_lead_vector(), v(0, 0));
    t.add_trail_point(v(0, 0));
    t.add_trail_point(v(1000, 500));
    assert_eq!(t.get_trail_lead_vector(), v(1000, 500));
}
