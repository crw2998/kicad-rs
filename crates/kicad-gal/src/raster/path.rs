//! Device-space path builder with cairo path semantics, including the port
//! of cairo's arc flattening (`src/cairo-arc.c` from cairo, the code path
//! `CAIRO_GAL_BASE` hits through `cairo_arc`/`cairo_arc_negative`).
//!
//! Semantics ported from cairo:
//! - `line_to` without a current point acts as `move_to`;
//! - `new_sub_path` clears the current point (so a following arc *moves* to
//!   its start instead of drawing a connecting line — cairo_gal.cpp relies on
//!   this in `DrawCircle`, `DrawArc`, `DrawArcSegment`);
//! - `cairo_arc` sweeps in the direction of increasing angles (from positive
//!   x toward positive y, i.e. clockwise on a y-down screen), normalizing
//!   `angle2` up by full turns; `cairo_arc_negative` the reverse;
//! - arcs are flattened to cubic Béziers, at most π/2-ish per segment, with
//!   the segment count chosen from the rasterizer tolerance (cairo default
//!   0.1 device units — our `arc_tolerance_px` knob).

use tiny_skia::PathBuilder;

use super::cairo_matrix::CairoMatrix;

const MAX_FULL_CIRCLES: f64 = 65536.0;

/// A path being built in device coordinates.
pub struct DevicePath {
    pb: PathBuilder,
    has_current_point: bool,
    current: (f64, f64),
}

impl DevicePath {
    pub fn new() -> Self {
        DevicePath {
            pb: PathBuilder::new(),
            has_current_point: false,
            current: (0.0, 0.0),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.pb.is_empty()
    }

    /// `cairo_move_to`
    pub fn move_to(&mut self, x: f64, y: f64) {
        self.pb.move_to(x as f32, y as f32);
        self.has_current_point = true;
        self.current = (x, y);
    }

    /// `cairo_line_to` — becomes a `move_to` when there is no current point.
    pub fn line_to(&mut self, x: f64, y: f64) {
        if self.has_current_point {
            self.pb.line_to(x as f32, y as f32);
            self.current = (x, y);
        } else {
            self.move_to(x, y);
        }
    }

    /// `cairo_curve_to` — becomes `move_to(x1, y1)` + curve when there is no
    /// current point (cairo starts the curve at the first control point).
    pub fn curve_to(&mut self, x1: f64, y1: f64, x2: f64, y2: f64, x3: f64, y3: f64) {
        if !self.has_current_point {
            self.move_to(x1, y1);
        }
        self.pb
            .cubic_to(x1 as f32, y1 as f32, x2 as f32, y2 as f32, x3 as f32, y3 as f32);
        self.has_current_point = true;
        self.current = (x3, y3);
    }

    /// `cairo_close_path`
    pub fn close(&mut self) {
        if self.has_current_point {
            self.pb.close();
        }
    }

    /// `cairo_new_sub_path` — no new path element yet, but the current point
    /// is cleared.
    pub fn new_sub_path(&mut self) {
        self.has_current_point = false;
    }

    /// Finish into a tiny-skia path (`None` when empty/degenerate).
    pub fn finish(self) -> Option<tiny_skia::Path> {
        self.pb.finish()
    }

    /// `cairo_arc` (cairo-arc.c) — `ctm` transforms user-space arc points to
    /// device space (identity for plain arcs; the ellipse paths use a
    /// translate·rotate·scale matrix like `DrawEllipse` builds via
    /// `cairo_translate`/`_rotate`/`_scale`).
    #[allow(clippy::too_many_arguments)]
    pub fn arc(
        &mut self,
        ctm: &CairoMatrix,
        xc: f64,
        yc: f64,
        radius: f64,
        angle1: f64,
        mut angle2: f64,
        tolerance: f64,
    ) {
        // Do nothing, successfully, if radius is <= 0.
        if radius <= 0.0 {
            let (x, y) = ctm.transform_point(xc, yc);
            self.line_to(x, y); // might become a move_to
            self.line_to(x, y);
            return;
        }

        if angle2 < angle1 {
            // increase angle2 by multiples of full circle until angle2 > angle1
            angle2 = (angle2 - angle1).rem_euclid(2.0 * core::f64::consts::PI) + angle1;
        }

        self.arc_in_direction(ctm, xc, yc, radius, angle1, angle2, Direction::Forward, tolerance);
    }

    /// `cairo_arc_negative` (cairo-arc.c).
    #[allow(clippy::too_many_arguments)]
    pub fn arc_negative(
        &mut self,
        ctm: &CairoMatrix,
        xc: f64,
        yc: f64,
        radius: f64,
        angle1: f64,
        mut angle2: f64,
        tolerance: f64,
    ) {
        if radius <= 0.0 {
            let (x, y) = ctm.transform_point(xc, yc);
            self.line_to(x, y);
            self.line_to(x, y);
            return;
        }

        if angle2 > angle1 {
            // decrease angle2 by multiples of full circle until angle2 < angle1
            angle2 = -(angle1 - angle2).rem_euclid(2.0 * core::f64::consts::PI) + angle1;
        }

        self.arc_in_direction(ctm, xc, yc, radius, angle2, angle1, Direction::Reverse, tolerance);
    }

    /// `_cairo_arc_in_direction` (cairo-arc.c).
    #[allow(clippy::too_many_arguments)]
    fn arc_in_direction(
        &mut self,
        ctm: &CairoMatrix,
        xc: f64,
        yc: f64,
        radius: f64,
        mut angle_min: f64,
        mut angle_max: f64,
        dir: Direction,
        tolerance: f64,
    ) {
        debug_assert!(angle_max >= angle_min);

        if angle_max - angle_min > 2.0 * core::f64::consts::PI * MAX_FULL_CIRCLES {
            angle_max = (angle_max - angle_min).rem_euclid(2.0 * core::f64::consts::PI);
            angle_min = angle_min.rem_euclid(2.0 * core::f64::consts::PI);
            angle_max += angle_min + 2.0 * core::f64::consts::PI * MAX_FULL_CIRCLES;
        }

        // Recurse if drawing arc larger than pi.
        if angle_max - angle_min > core::f64::consts::PI {
            let angle_mid = angle_min + (angle_max - angle_min) / 2.0;
            match dir {
                Direction::Forward => {
                    self.arc_in_direction(ctm, xc, yc, radius, angle_min, angle_mid, dir, tolerance);
                    self.arc_in_direction(ctm, xc, yc, radius, angle_mid, angle_max, dir, tolerance);
                }
                Direction::Reverse => {
                    self.arc_in_direction(ctm, xc, yc, radius, angle_mid, angle_max, dir, tolerance);
                    self.arc_in_direction(ctm, xc, yc, radius, angle_min, angle_mid, dir, tolerance);
                }
            }
        } else if angle_max != angle_min {
            let mut segments = arc_segments_needed(angle_max - angle_min, radius, ctm, tolerance);
            let mut step = (angle_max - angle_min) / f64::from(segments);
            segments -= 1;

            if dir == Direction::Reverse {
                core::mem::swap(&mut angle_min, &mut angle_max);
                step = -step;
            }

            let (sx, sy) = ctm.transform_point(xc + radius * angle_min.cos(), yc + radius * angle_min.sin());
            self.line_to(sx, sy);

            for _ in 0..segments {
                self.arc_segment(ctm, xc, yc, radius, angle_min, angle_min + step);
                angle_min += step;
            }

            self.arc_segment(ctm, xc, yc, radius, angle_min, angle_max);
        } else {
            let (sx, sy) = ctm.transform_point(xc + radius * angle_min.cos(), yc + radius * angle_min.sin());
            self.line_to(sx, sy);
        }
    }

    /// `_cairo_arc_segment` (cairo-arc.c) — one ≤π/2 arc chunk as a cubic
    /// Bézier with the standard 4/3·tan(Δ/4) handle length.
    fn arc_segment(&mut self, ctm: &CairoMatrix, xc: f64, yc: f64, radius: f64, angle_a: f64, angle_b: f64) {
        let r_sin_a = radius * angle_a.sin();
        let r_cos_a = radius * angle_a.cos();
        let r_sin_b = radius * angle_b.sin();
        let r_cos_b = radius * angle_b.cos();

        let h = 4.0 / 3.0 * ((angle_b - angle_a) / 4.0).tan();

        let (x1, y1) = ctm.transform_point(xc + r_cos_a - h * r_sin_a, yc + r_sin_a + h * r_cos_a);
        let (x2, y2) = ctm.transform_point(xc + r_cos_b + h * r_sin_b, yc + r_sin_b - h * r_cos_b);
        let (x3, y3) = ctm.transform_point(xc + r_cos_b, yc + r_sin_b);

        self.curve_to(x1, y1, x2, y2, x3, y3);
    }
}

impl Default for DevicePath {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    Forward,
    Reverse,
}

/// `_arc_error_normalized` (cairo-arc.c).
fn arc_error_normalized(angle: f64) -> f64 {
    2.0 / 27.0 * (angle / 4.0).sin().powi(6) / (angle / 4.0).cos().powi(2)
}

/// `_arc_max_angle_for_tolerance_normalized` (cairo-arc.c) — table of
/// empirically measured max errors per subdivision, then the closed-form
/// error as fallback.
fn arc_max_angle_for_tolerance_normalized(tolerance: f64) -> f64 {
    use core::f64::consts::PI;

    // (angle, max error) — from cairo-arc.c.
    const TABLE: [(f64, f64); 11] = [
        (PI / 1.0, 0.0185573204439),
        (PI / 2.0, 0.000769828902304),
        (PI / 3.0, 0.0000631846628486),
        (PI / 4.0, 0.0000100639112611),
        (PI / 5.0, 0.00000262644505149),
        (PI / 6.0, 0.000000875506965049),
        (PI / 7.0, 0.000000349485504301),
        (PI / 8.0, 0.000000155431764525),
        (PI / 9.0, 0.0000000750956704159),
        (PI / 10.0, 0.0000000388687062544),
        (PI / 11.0, 0.0000000212270910213),
    ];

    for (angle, error) in TABLE {
        if error < tolerance {
            return angle;
        }
    }

    const MAX_SEGMENTS: i32 = 1000; // arbitrary, from cairo

    let mut i = TABLE.len() as i32 + 1;
    loop {
        let angle = PI / f64::from(i);
        i += 1;
        let error = arc_error_normalized(angle);
        if error <= tolerance || i >= MAX_SEGMENTS {
            return angle;
        }
    }
}

/// `_arc_segments_needed` (cairo-arc.c).
fn arc_segments_needed(angle: f64, radius: f64, ctm: &CairoMatrix, tolerance: f64) -> i32 {
    // The tolerance is in device units; scale it into the user space in
    // which the arc is described via the transformed circle's major axis.
    let major_axis = ctm.transformed_circle_major_axis(radius);
    let max_angle = arc_max_angle_for_tolerance_normalized(tolerance / major_axis);

    (angle.abs() / max_angle).ceil() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_for_default_tolerance() {
        let id = CairoMatrix::identity();
        // Big radius: normalized tolerance is tiny, more segments per turn.
        let quarter = core::f64::consts::FRAC_PI_2;
        let n_small = arc_segments_needed(quarter, 5.0, &id, 0.1);
        let n_big = arc_segments_needed(quarter, 5000.0, &id, 0.1);
        assert!(n_small <= n_big);
        assert!(n_small >= 1);
    }

    #[test]
    fn full_circle_closes() {
        let id = CairoMatrix::identity();
        let mut p = DevicePath::new();
        p.new_sub_path();
        p.arc(&id, 50.0, 50.0, 20.0, 0.0, 2.0 * core::f64::consts::PI, 0.1);
        p.close();
        let path = p.finish().unwrap();
        let b = path.bounds();
        assert!((b.left() - 30.0).abs() < 0.1 && (b.right() - 70.0).abs() < 0.1);
    }

    #[test]
    fn negative_arc_endpoints() {
        let id = CairoMatrix::identity();
        let mut p = DevicePath::new();
        p.new_sub_path();
        // Half circle drawn backwards: from angle1=0 down to -pi.
        p.arc_negative(&id, 0.0, 0.0, 10.0, 0.0, -core::f64::consts::PI, 0.1);
        let path = p.finish().unwrap();
        let b = path.bounds();
        // Upper half plane (y in [-10, 0]) since angles sweep 0 -> -pi.
        assert!(b.top() >= -10.5 && b.bottom() <= 0.5);
    }
}
