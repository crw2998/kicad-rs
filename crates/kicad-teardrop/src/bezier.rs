//! `BEZIER_POLY` (`libs/kimath/src/bezier_curves.cpp`).
//!
//! Direct port of the cubic/quadratic Bezier-to-polyline flattener used by the
//! teardrop curved-edge generator (`computeCurvedForRoundShape` /
//! `computeCurvedForRectShape` build `BEZIER_POLY(...).GetPoly(...)`).
//!
//! Based on "Fast, Precise Flattening of Cubic Bezier segment offset Curves"
//! by Hain et al., matching the upstream C++ implementation bug-for-bug so that
//! generated teardrop outlines reproduce KiCad's vertices exactly.

use kicad_core::math_util::kiround;
use kicad_math::Vector2I;

/// A 2D point in `f64` (mirrors `VECTOR2D` as used inside `BEZIER_POLY`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct P {
    x: f64,
    y: f64,
}

impl P {
    fn new(x: f64, y: f64) -> Self {
        P { x, y }
    }

    fn sub(self, o: P) -> P {
        P::new(self.x - o.x, self.y - o.y)
    }

    fn add(self, o: P) -> P {
        P::new(self.x + o.x, self.y + o.y)
    }

    fn scale(self, s: f64) -> P {
        P::new(self.x * s, self.y * s)
    }

    fn dot(self, o: P) -> f64 {
        self.x * o.x + self.y * o.y
    }

    fn cross(self, o: P) -> f64 {
        self.x * o.y - self.y * o.x
    }

    fn squared_norm(self) -> f64 {
        self.x * self.x + self.y * self.y
    }

    fn norm(self) -> f64 {
        self.squared_norm().sqrt()
    }

    fn is_nan(self) -> bool {
        self.x.is_nan() || self.y.is_nan()
    }
}

/// `BEZIER_POLY` — quadratic (3 control points) or cubic (4 control points).
pub struct BezierPoly {
    ctrl: Vec<P>,
}

impl BezierPoly {
    /// `BEZIER_POLY( const VECTOR2I&, const VECTOR2I&, const VECTOR2I&, const VECTOR2I& )`
    /// (`bezier_curves.cpp:88`) — cubic Bezier.
    pub fn cubic(start: Vector2I, ctrl1: Vector2I, ctrl2: Vector2I, end: Vector2I) -> Self {
        BezierPoly {
            ctrl: vec![
                P::new(start.x as f64, start.y as f64),
                P::new(ctrl1.x as f64, ctrl1.y as f64),
                P::new(ctrl2.x as f64, ctrl2.y as f64),
                P::new(end.x as f64, end.y as f64),
            ],
        }
    }

    fn from_pts(pts: Vec<P>) -> Self {
        BezierPoly { ctrl: pts }
    }

    /// `BEZIER_POLY::GetPoly( std::vector<VECTOR2I>&, int )` (`bezier_curves.cpp:164`).
    pub fn get_poly(&self, max_error: i32) -> Vec<Vector2I> {
        let buffer = self.get_poly_d(max_error as f64);
        buffer
            .into_iter()
            .map(|pt| Vector2I::new(kiround(pt.x), kiround(pt.y)))
            .collect()
    }

    /// `BEZIER_POLY::GetPoly( std::vector<VECTOR2D>&, double )` (`bezier_curves.cpp:580`).
    fn get_poly_d(&self, mut max_error: f64) -> Vec<P> {
        if max_error <= 0.0 {
            max_error = 10.0;
        }

        let mut out = Vec::new();

        if self.ctrl.len() == 3 {
            self.get_quad_poly(&mut out, max_error);
        } else if self.ctrl.len() == 4 {
            self.get_cubic_poly(&mut out, max_error);
        }

        out
    }

    fn is_nan(&self) -> bool {
        self.ctrl.iter().any(|p| p.is_nan())
    }

    /// `BEZIER_POLY::isFlat` (`bezier_curves.cpp:123`).
    fn is_flat(&self, max_error: f64) -> bool {
        if self.ctrl.len() == 3 {
            let d21 = self.ctrl[1].sub(self.ctrl[0]);
            let d31 = self.ctrl[2].sub(self.ctrl[0]);

            let t = d21.dot(d31) / d31.squared_norm();
            let u = t.clamp(0.0, 1.0);
            let p = self.ctrl[0].add(d31.scale(u));
            let delta = self.ctrl[1].sub(p);

            0.5 * delta.norm() <= max_error
        } else if self.ctrl.len() == 4 {
            let delta = self.ctrl[3].sub(self.ctrl[0]);

            let d21 = self.ctrl[1].sub(self.ctrl[0]);
            let d31 = self.ctrl[2].sub(self.ctrl[0]);

            let cross1 = delta.cross(d21);
            let cross2 = delta.cross(d31);

            let inv_delta_sq = 1.0 / delta.squared_norm();
            let d1 = (cross1 * cross1) * inv_delta_sq;
            let d2 = (cross2 * cross2) * inv_delta_sq;

            let factor = if cross1 * cross2 > 0.0 { 3.0 / 4.0 } else { 4.0 / 9.0 };
            let f2 = factor * factor;
            let tol = max_error * max_error;

            d1 * f2 <= tol && d2 * f2 <= tol
        } else {
            false
        }
    }

    /// `BEZIER_POLY::eval` (`bezier_curves.cpp:190`).
    fn eval(&self, t: f64) -> P {
        let omt = 1.0 - t;
        let omt2 = omt * omt;

        if self.ctrl.len() == 3 {
            self.ctrl[0]
                .scale(omt2)
                .add(self.ctrl[1].scale(2.0 * omt * t))
                .add(self.ctrl[2].scale(t * t))
        } else {
            let omt3 = omt * omt2;
            let t2 = t * t;
            let t3 = t * t2;
            self.ctrl[0]
                .scale(omt3)
                .add(self.ctrl[1].scale(3.0 * t * omt2))
                .add(self.ctrl[2].scale(3.0 * t2 * omt))
                .add(self.ctrl[3].scale(t3))
        }
    }

    /// `BEZIER_POLY::getQuadPoly` (`bezier_curves.cpp:214`).
    fn get_quad_poly(&self, out: &mut Vec<P>, max_error: f64) {
        let ddx = 2.0 * self.ctrl[1].x - self.ctrl[0].x - self.ctrl[2].x;
        let ddy = 2.0 * self.ctrl[1].y - self.ctrl[0].y - self.ctrl[2].y;
        let u0 = (self.ctrl[1].x - self.ctrl[0].x) * ddx + (self.ctrl[1].y - self.ctrl[0].y) * ddy;
        let u2 = (self.ctrl[2].x - self.ctrl[1].x) * ddx + (self.ctrl[2].y - self.ctrl[1].y) * ddy;
        let cross = (self.ctrl[2].x - self.ctrl[0].x) * ddy - (self.ctrl[2].y - self.ctrl[0].y) * ddx;
        let x0 = u0 / cross;
        let x2 = u2 / cross;
        let scale = cross.abs() / (ddx.hypot(ddy) * (x2 - x0).abs());

        let a0 = approx_int(x0);
        let a2 = approx_int(x2);

        let n = (0.5 * (a2 - a0).abs() * (scale / max_error).sqrt()).ceil() as i32;

        let v0 = approx_inv_int(a0);
        let v2 = approx_inv_int(a2);

        out.push(self.ctrl[0]);

        for ii in 0..n {
            let u = approx_inv_int(a0 + (a2 - a0) * ii as f64 / n as f64);
            let t = (u - v0) / (v2 - v0);
            out.push(self.eval(t));
        }

        out.push(self.ctrl[2]);
    }

    /// `BEZIER_POLY::numberOfInflectionPoints` (`bezier_curves.cpp:249`).
    fn number_of_inflection_points(&self) -> i32 {
        let d21 = self.ctrl[1].sub(self.ctrl[0]);
        let d32 = self.ctrl[2].sub(self.ctrl[1]);
        let d43 = self.ctrl[3].sub(self.ctrl[2]);

        let cross1 = d21.cross(d32) * d32.cross(d43);
        let cross2 = d21.cross(d32) * d21.cross(d43);

        if cross1 < 0.0 {
            return 1;
        } else if cross2 > 0.0 {
            return 0;
        }

        let b1 = d21.dot(d32) > 0.0;
        let b2 = d32.dot(d43) > 0.0;

        if b1 ^ b2 {
            return 0;
        }

        -1
    }

    /// `BEZIER_POLY::thirdControlPointDeviation` (`bezier_curves.cpp:275`).
    fn third_control_point_deviation(&self) -> f64 {
        let delta = self.ctrl[1].sub(self.ctrl[0]);
        let len_sq = delta.squared_norm();

        if len_sq < 1e-6 {
            return 0.0;
        }

        let len = len_sq.sqrt();
        let r = (self.ctrl[1].y - self.ctrl[0].y) / len;
        let s = (self.ctrl[0].x - self.ctrl[1].x) / len;
        let u = (self.ctrl[1].x * self.ctrl[0].y - self.ctrl[0].x * self.ctrl[1].y) / len;

        (r * self.ctrl[2].x + s * self.ctrl[2].y + u).abs()
    }

    /// `BEZIER_POLY::subdivide` (`bezier_curves.cpp:292`).
    fn subdivide(&self, t: f64) -> (BezierPoly, BezierPoly) {
        if self.ctrl.len() == 3 {
            let l0 = self.ctrl[0];
            let l1 = self.ctrl[0].add(self.ctrl[1].sub(self.ctrl[0]).scale(t));
            let l2 = self.eval(t);

            let r2 = self.ctrl[2];
            let r1 = self.ctrl[1].add(self.ctrl[2].sub(self.ctrl[1]).scale(t));
            let r0 = l2;

            (
                BezierPoly::from_pts(vec![l0, l1, l2]),
                BezierPoly::from_pts(vec![r0, r1, r2]),
            )
        } else {
            let left_ctrl1 = self.ctrl[0].add(self.ctrl[1].sub(self.ctrl[0]).scale(t));
            let tmp = self.ctrl[1].add(self.ctrl[2].sub(self.ctrl[1]).scale(t));
            let left_ctrl2 = left_ctrl1.add(tmp.sub(left_ctrl1).scale(t));
            let right_ctrl2 = self.ctrl[2].add(self.ctrl[3].sub(self.ctrl[2]).scale(t));
            let right_ctrl1 = tmp.add(right_ctrl2.sub(tmp).scale(t));
            let shared = left_ctrl2.add(right_ctrl1.sub(left_ctrl2).scale(t));

            (
                BezierPoly::from_pts(vec![self.ctrl[0], left_ctrl1, left_ctrl2, shared]),
                BezierPoly::from_pts(vec![shared, right_ctrl1, right_ctrl2, self.ctrl[3]]),
            )
        }
    }

    /// `BEZIER_POLY::recursiveSegmentation` (`bezier_curves.cpp:330`).
    fn recursive_segmentation(&self, out: &mut Vec<P>, threshold: f64) {
        let mut stack: Vec<BezierPoly> = Vec::new();
        stack.push(BezierPoly::from_pts(self.ctrl.clone()));

        while let Some(bezier) = stack.last() {
            if bezier.ctrl[3] == bezier.ctrl[0] {
                stack.pop();
            } else if bezier.is_flat(threshold) {
                out.push(bezier.ctrl[3]);
                stack.pop();
            } else {
                let (left, right) = bezier.subdivide(0.5);
                // Replace top with `right`, push `left` (mirrors the C++ in-place
                // assignment `*bezier = right; stack.push_back(left)`).
                let last = stack.len() - 1;
                stack[last] = right;
                stack.push(left);
            }
        }
    }

    /// `BEZIER_POLY::findInflectionPoints` (`bezier_curves.cpp:367`).
    /// Returns (count, t1, t2).
    fn find_inflection_points(&self) -> (i32, f64, f64) {
        let a = P::new(
            -self.ctrl[0].x + 3.0 * self.ctrl[1].x - 3.0 * self.ctrl[2].x + self.ctrl[3].x,
            -self.ctrl[0].y + 3.0 * self.ctrl[1].y - 3.0 * self.ctrl[2].y + self.ctrl[3].y,
        );
        let b = P::new(
            3.0 * self.ctrl[0].x - 6.0 * self.ctrl[1].x + 3.0 * self.ctrl[2].x,
            3.0 * self.ctrl[0].y - 6.0 * self.ctrl[1].y + 3.0 * self.ctrl[2].y,
        );
        let c = P::new(
            -3.0 * self.ctrl[0].x + 3.0 * self.ctrl[1].x,
            -3.0 * self.ctrl[0].y + 3.0 * self.ctrl[1].y,
        );

        let aa = 3.0 * a.cross(b);
        let bb = 3.0 * a.cross(c);
        let cc = b.cross(c);

        let r2 = bb * bb - 4.0 * aa * cc;

        if r2 >= 0.0 && aa != 0.0 {
            let r = r2.sqrt();
            let mut t1 = (-bb + r) / (2.0 * aa);
            let mut t2 = (-bb - r) / (2.0 * aa);

            if (t1 > 0.0 && t1 < 1.0) && (t2 > 0.0 && t2 < 1.0) {
                if t1 > t2 {
                    std::mem::swap(&mut t1, &mut t2);
                }

                if t2 - t1 > 0.00001 {
                    return (2, t1, t2);
                } else {
                    return (1, t1, 0.0);
                }
            } else if t1 > 0.0 && t1 < 1.0 {
                return (1, t1, 0.0);
            } else if t2 > 0.0 && t2 < 1.0 {
                return (1, t2, 0.0);
            }

            return (0, 0.0, 0.0);
        }

        (0, 0.0, 0.0)
    }

    /// `BEZIER_POLY::cubicParabolicApprox` (`bezier_curves.cpp:436`).
    fn cubic_parabolic_approx(&self, out: &mut Vec<P>, max_error: f64) {
        let mut c = BezierPoly::from_pts(self.ctrl.clone());

        loop {
            if c.is_nan() {
                break;
            }

            if c.is_flat(max_error) {
                out.push(c.ctrl[3]);
                break;
            }

            let d = c.third_control_point_deviation();
            let t = 2.0 * (max_error / (3.0 * d)).sqrt();

            if t > 1.0 {
                c.recursive_segmentation(out, max_error);
                break;
            }

            let (b1, b2) = c.subdivide(t);

            if b1.is_flat(max_error) {
                out.push(b1.ctrl[3]);
            } else {
                b1.recursive_segmentation(out, max_error);
            }

            c = b2;
        }
    }

    /// `BEZIER_POLY::getCubicPoly` (`bezier_curves.cpp:511`).
    fn get_cubic_poly(&self, out: &mut Vec<P>, max_error: f64) {
        out.push(self.ctrl[0]);

        if self.number_of_inflection_points() == 0 {
            self.cubic_parabolic_approx(out, max_error);
            return;
        }

        let (num, t1, _t2) = self.find_inflection_points();

        if num == 2 {
            let (sub1, tmp1) = self.subdivide(t1);
            sub1.cubic_parabolic_approx(out, max_error);

            let (num2, t1b, _) = tmp1.find_inflection_points();

            if num2 == 2 || num2 == 1 {
                let (sub2, sub3) = tmp1.subdivide(t1b);
                sub2.recursive_segmentation(out, max_error);
                sub3.cubic_parabolic_approx(out, max_error);
            } else {
                out.push(tmp1.ctrl[3]);
            }
        } else if num == 1 {
            let (sub1, sub2) = self.subdivide(t1);
            sub1.cubic_parabolic_approx(out, max_error);
            sub2.cubic_parabolic_approx(out, max_error);
        } else {
            self.cubic_parabolic_approx(out, max_error);
        }
    }
}

/// `approx_int` (`bezier_curves.cpp:176`).
fn approx_int(x: f64) -> f64 {
    let d = 0.6744897501960817;
    let d4 = d * d * d * d;
    x / (1.0 - d + (d4 + x * x * 0.25).powf(0.25))
}

/// `approx_inv_int` (`bezier_curves.cpp:183`).
fn approx_inv_int(x: f64) -> f64 {
    let p = 0.39538816;
    x * (1.0 - p + (p * p + 0.25 * x * x).sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat (degenerate) cubic should produce just the endpoints region.
    #[test]
    fn straight_line_cubic() {
        let b = BezierPoly::cubic(
            Vector2I::new(0, 0),
            Vector2I::new(1000, 0),
            Vector2I::new(2000, 0),
            Vector2I::new(3000, 0),
        );
        let poly = b.get_poly(10);
        assert!(poly.len() >= 2);
        assert_eq!(poly[0], Vector2I::new(0, 0));
        assert_eq!(*poly.last().unwrap(), Vector2I::new(3000, 0));
        // All y near 0.
        for p in &poly {
            assert!(p.y.abs() <= 1);
        }
    }

    /// A symmetric arch cubic: points stay within the convex hull bounding box
    /// and the curve is monotonic-ish in x.
    #[test]
    fn arch_cubic_within_bounds() {
        let b = BezierPoly::cubic(
            Vector2I::new(0, 0),
            Vector2I::new(0, 1_000_000),
            Vector2I::new(1_000_000, 1_000_000),
            Vector2I::new(1_000_000, 0),
        );
        let poly = b.get_poly(100);
        assert!(poly.len() > 3);
        for p in &poly {
            assert!(p.x >= -1 && p.x <= 1_000_001);
            assert!(p.y >= -1 && p.y <= 1_000_001);
        }
        assert_eq!(poly[0], Vector2I::new(0, 0));
        assert_eq!(*poly.last().unwrap(), Vector2I::new(1_000_000, 0));
    }

    /// Determinism: same control points -> identical output.
    #[test]
    fn deterministic() {
        let mk = || {
            BezierPoly::cubic(
                Vector2I::new(10, 20),
                Vector2I::new(300, 900),
                Vector2I::new(1200, 800),
                Vector2I::new(1500, 50),
            )
        };
        assert_eq!(mk().get_poly(50), mk().get_poly(50));
    }
}
