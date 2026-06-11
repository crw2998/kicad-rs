//! Port of `pns_mouse_trail_tracer.h/.cpp` — `MOUSE_TRAIL_TRACER`, the posture
//! solver. Pure data + algorithm; the UI/debug side-channel (`PNS_DBG`, router
//! singleton lookup of the debug decorator) is dropped.
//!
//! The solver remembers a "mouse trail" (a poly-line of cursor positions) and,
//! given a new cursor point, decides whether the next routing segment should
//! start straight or diagonal (the [`Direction45`] "posture"). It blends three
//! inputs exactly as the C++ does:
//!  * the area-ratio test against the trail (disabled with `set_mouse_disabled`),
//!  * a manual flip (`flip_posture`),
//!  * correction relative to the previous segment's direction.

use kicad_math::{ShapeLineChain, Vector2I};

use crate::direction45::{
    Direction, Direction45, ANG_ACUTE, ANG_HALF_FULL, ANG_OBTUSE, ANG_RIGHT,
};

/// `PNS::MOUSE_TRAIL_TRACER`
pub struct MouseTrailTracer {
    trail: ShapeLineChain,
    tolerance: i32,
    direction: Direction45,
    last_seg_direction: Direction45,
    forced: bool,
    disable_mouse: bool,
    manually_forced: bool,
}

impl Default for MouseTrailTracer {
    fn default() -> Self {
        MouseTrailTracer::new()
    }
}

impl MouseTrailTracer {
    pub fn new() -> Self {
        let mut t = MouseTrailTracer {
            trail: ShapeLineChain::new(),
            tolerance: 0,
            direction: Direction45::default(),
            last_seg_direction: Direction45::default(),
            forced: false,
            disable_mouse: false,
            manually_forced: false,
        };
        t.clear();
        t
    }

    /// `Clear()`
    pub fn clear(&mut self) {
        self.forced = false;
        self.manually_forced = false;
        self.trail.clear();
    }

    /// `SetTolerance`
    pub fn set_tolerance(&mut self, toll: i32) {
        self.tolerance = toll;
    }

    /// `SetDefaultDirections`
    pub fn set_default_directions(&mut self, init_direction: Direction45, last_seg_dir: Direction45) {
        self.direction = init_direction;
        self.last_seg_direction = last_seg_dir;
    }

    /// `SetMouseDisabled`
    pub fn set_mouse_disabled(&mut self, disabled: bool) {
        self.disable_mouse = disabled;
    }

    /// `IsManuallyForced`
    pub fn is_manually_forced(&self) -> bool {
        self.manually_forced
    }

    /// `AddTrailPoint`
    pub fn add_trail_point(&mut self, p: Vector2I) {
        if self.trail.segment_count() == 0 {
            self.trail.append(p);
        } else {
            // SEG s_new( trail.CLastPoint(), aP )
            let s_new = kicad_math::Seg::new(self.trail.clast_point(), p);

            if self.trail.segment_count() > 2 {
                // limit = tolerance^2  (extended precision, matches SEG::ecoord)
                let limit = (self.tolerance as i64) * (self.tolerance as i64);

                for i in 0..self.trail.segment_count() - 2 {
                    let s_trail = self.trail.csegment(i);

                    if s_trail.squared_distance_seg(&s_new) <= limit {
                        self.trail = self.trail.slice(0, i);
                        break;
                    }
                }
            }

            self.trail.append(p);
        }

        self.trail.simplify2(false);
    }

    /// `GetTrailLeadVector`
    pub fn get_trail_lead_vector(&self) -> Vector2I {
        if self.trail.point_count() < 2 {
            Vector2I::new(0, 0)
        } else {
            self.trail.clast_point() - self.trail.cpoint(0)
        }
    }

    /// `FlipPosture`
    pub fn flip_posture(&mut self) {
        self.direction = self.direction.right();
        self.forced = true;
        self.manually_forced = true;
    }

    /// `GetPosture( aP )`
    pub fn get_posture(&mut self, p: Vector2I) -> Direction45 {
        // Tuning factor for how good the "fit" of the trail must be to the posture
        const AREA_RATIO_THRESHOLD: f64 = 1.3;
        // Tuning factor to minimize flutter
        const AREA_RATIO_EPSILON: f64 = 0.25;
        // Minimum distance factor of the trail before the min area test is used
        const MIN_AREA_CUTOFF_DISTANCE_FACTOR: f64 = 6.0;
        // How far away from p0 before whatever posture we solved is locked in
        const LOCK_DISTANCE_FACTOR: i32 = 30;
        // How close to p0 we unlock the posture again if one was locked already
        const UNLOCK_DISTANCE_FACTOR: i32 = 10;

        if self.trail.point_count() < 2 || self.manually_forced {
            // If mouse trail detection is enabled, using the last seg direction
            // as a starting point gives the best results. Otherwise, assume we
            // switch postures every segment.
            if !self.manually_forced && self.last_seg_direction.direction() != Direction::Undefined {
                self.direction = if self.disable_mouse {
                    self.last_seg_direction.right()
                } else {
                    self.last_seg_direction
                };
            }

            return self.direction;
        }

        let p0 = self.trail.cpoint(0);
        let ref_length = kicad_math::Seg::new(p0, p).length() as f64;

        let mut straight =
            Direction45::default().build_initial_trace(p0, p, false, crate::CornerMode::Mitered45);
        straight.set_closed(true);
        straight.append_chain(&self.trail.reverse());
        straight.simplify2(false);

        let area_s = straight.area(false);

        let mut diag =
            Direction45::default().build_initial_trace(p0, p, true, crate::CornerMode::Mitered45);
        diag.append_chain(&self.trail.reverse());
        diag.set_closed(true);
        diag.simplify2(false);

        let area_diag = diag.area(false);
        let ratio = area_s / (area_diag + 1.0);

        // heuristic to detect that the user dragged back the cursor to the
        // beginning of the trace; in this case cancel any forced posture and
        // restart the trail
        if self.forced && ref_length < (UNLOCK_DISTANCE_FACTOR * self.tolerance) as f64 {
            self.forced = false;
            let start = p0;
            self.trail.clear();
            self.trail.append(start);
        }

        let mut area_ok = false;

        // Check the actual trail area against the cutoff. Prevents flutter when
        // the trail is very close to a straight line.
        if !self.forced && ref_length > MIN_AREA_CUTOFF_DISTANCE_FACTOR * self.tolerance as f64 {
            let area_cutoff = self.tolerance as f64 * ref_length;
            let mut trail = self.trail.clone();
            trail.set_closed(true);

            if trail.area(false) > area_cutoff {
                area_ok = true;
            }
        }

        let straight_direction = Direction45::from_seg(&straight.csegment(0), false);
        let diag_direction = Direction45::from_seg(&diag.csegment(0), false);

        let new_direction =
            if !self.forced && area_ok && ratio > AREA_RATIO_THRESHOLD + AREA_RATIO_EPSILON {
                diag_direction
            } else if !self.forced
                && area_ok
                && ratio < (1.0 / AREA_RATIO_THRESHOLD) - AREA_RATIO_EPSILON
            {
                straight_direction
            } else if self.direction.is_diagonal() {
                diag_direction
            } else {
                straight_direction
            };

        if !self.disable_mouse && new_direction != self.direction {
            self.direction = new_direction;
        }

        // If we have a last segment, correct the direction relative to it. For
        // segment exit, we want to correct to the least obtuse.
        if !self.manually_forced
            && !self.disable_mouse
            && self.last_seg_direction.direction() != Direction::Undefined
        {
            if straight_direction == self.last_seg_direction {
                self.direction = straight_direction;
            } else if diag_direction == self.last_seg_direction {
                self.direction = diag_direction;
            } else {
                match self.direction.angle(&self.last_seg_direction) {
                    ANG_HALF_FULL => {
                        // Force a better (acute) connection
                        self.direction = if self.direction.is_diagonal() {
                            straight_direction
                        } else {
                            diag_direction
                        };
                    }
                    ANG_ACUTE => {
                        // Force a better connection by flipping if possible
                        let candidate = if self.direction.is_diagonal() {
                            straight_direction
                        } else {
                            diag_direction
                        };

                        if candidate.angle(&self.last_seg_direction) == ANG_RIGHT {
                            self.direction = candidate;
                        }
                    }
                    ANG_RIGHT => {
                        let candidate = if self.direction.is_diagonal() {
                            straight_direction
                        } else {
                            diag_direction
                        };

                        if candidate.angle(&self.last_seg_direction) == ANG_OBTUSE {
                            self.direction = candidate;
                        }
                    }
                    _ => {}
                }
            }
        }

        // If we get far away from the initial point, lock in the current
        // solution to prevent flutter.
        if !self.forced && ref_length > (LOCK_DISTANCE_FACTOR * self.tolerance) as f64 {
            self.forced = true;
        }

        self.direction
    }
}
