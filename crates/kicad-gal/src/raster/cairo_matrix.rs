//! Port of the cairo affine-matrix operations the Cairo GAL relies on
//! (`cairo_matrix_init`, `_multiply`, `_translate`, `_scale`, `_rotate`; see
//! cairo's `src/cairo-matrix.c`).
//!
//! A cairo matrix maps `x' = xx*x + xy*y + x0; y' = yx*x + yy*y + y0`.
//! `multiply(a, b)` produces the transformation "apply `a` first, then `b`",
//! and the in-place `translate`/`scale`/`rotate` helpers *prepend* their
//! operation (the new operation is applied to coordinates before the
//! existing matrix) — this ordering is load-bearing for
//! `CAIRO_GAL_BASE::{Translate,Scale,Rotate,updateWorldScreenMatrix}`.

/// `cairo_matrix_t`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CairoMatrix {
    pub xx: f64,
    pub yx: f64,
    pub xy: f64,
    pub yy: f64,
    pub x0: f64,
    pub y0: f64,
}

impl CairoMatrix {
    /// `cairo_matrix_init_identity`
    pub fn identity() -> Self {
        CairoMatrix { xx: 1.0, yx: 0.0, xy: 0.0, yy: 1.0, x0: 0.0, y0: 0.0 }
    }

    /// `cairo_matrix_init`
    pub fn new(xx: f64, yx: f64, xy: f64, yy: f64, x0: f64, y0: f64) -> Self {
        CairoMatrix { xx, yx, xy, yy, x0, y0 }
    }

    /// `cairo_matrix_multiply( result, a, b )` — result applies `a` first,
    /// then `b`.
    pub fn multiply(a: &CairoMatrix, b: &CairoMatrix) -> CairoMatrix {
        CairoMatrix {
            xx: a.xx * b.xx + a.yx * b.xy,
            yx: a.xx * b.yx + a.yx * b.yy,
            xy: a.xy * b.xx + a.yy * b.xy,
            yy: a.xy * b.yx + a.yy * b.yy,
            x0: a.x0 * b.xx + a.y0 * b.xy + b.x0,
            y0: a.x0 * b.yx + a.y0 * b.yy + b.y0,
        }
    }

    /// `cairo_matrix_translate` — prepends a translation.
    pub fn translate(&mut self, tx: f64, ty: f64) {
        let t = CairoMatrix::new(1.0, 0.0, 0.0, 1.0, tx, ty);
        *self = CairoMatrix::multiply(&t, self);
    }

    /// `cairo_matrix_scale` — prepends a scale.
    pub fn scale(&mut self, sx: f64, sy: f64) {
        let s = CairoMatrix::new(sx, 0.0, 0.0, sy, 0.0, 0.0);
        *self = CairoMatrix::multiply(&s, self);
    }

    /// `cairo_matrix_rotate` — prepends a rotation (radians; positive rotates
    /// from positive x toward positive y).
    pub fn rotate(&mut self, radians: f64) {
        let s = radians.sin();
        let c = radians.cos();
        let r = CairoMatrix::new(c, s, -s, c, 0.0, 0.0);
        *self = CairoMatrix::multiply(&r, self);
    }

    /// `cairo_matrix_transform_point`
    pub fn transform_point(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.xx * x + self.xy * y + self.x0,
            self.yx * x + self.yy * y + self.y0,
        )
    }

    /// `_cairo_matrix_transformed_circle_major_axis` (cairo-matrix.c) — the
    /// length of the major axis of the ellipse a circle of `radius` maps to.
    pub fn transformed_circle_major_axis(&self, radius: f64) -> f64 {
        let a = self.xx;
        let b = self.yx;
        let c = self.xy;
        let d = self.yy;

        let i = a * a + b * b;
        let j = c * c + d * d;

        let f = 0.5 * (i + j);
        let g = 0.5 * (i - j);
        let h = a * c + b * d;

        radius * (f + g.hypot(h)).sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiply_applies_a_first() {
        // a = scale(2), b = translate(10, 0). multiply(a, b) must scale
        // first, then translate: (1,1) -> (2,2) -> (12,2).
        let a = CairoMatrix::new(2.0, 0.0, 0.0, 2.0, 0.0, 0.0);
        let b = CairoMatrix::new(1.0, 0.0, 0.0, 1.0, 10.0, 0.0);
        let m = CairoMatrix::multiply(&a, &b);
        assert_eq!(m.transform_point(1.0, 1.0), (12.0, 2.0));
    }

    #[test]
    fn translate_prepends() {
        // m = scale(2); m.translate(10, 0) must translate the *input* first:
        // (1,1) -> (11,1) -> (22,2).
        let mut m = CairoMatrix::new(2.0, 0.0, 0.0, 2.0, 0.0, 0.0);
        m.translate(10.0, 0.0);
        assert_eq!(m.transform_point(1.0, 1.0), (22.0, 2.0));
    }

    #[test]
    fn rotate_prepends() {
        let mut m = CairoMatrix::identity();
        m.translate(100.0, 0.0);
        m.rotate(core::f64::consts::FRAC_PI_2);
        // rotate first: (1,0) -> (0,1); then translate: (100,1).
        let (x, y) = m.transform_point(1.0, 0.0);
        assert!((x - 100.0).abs() < 1e-12);
        assert!((y - 1.0).abs() < 1e-12);
    }

    #[test]
    fn major_axis() {
        let mut m = CairoMatrix::identity();
        m.scale(3.0, 2.0);
        assert!((m.transformed_circle_major_axis(1.0) - 3.0).abs() < 1e-12);
        m.rotate(0.7);
        assert!((m.transformed_circle_major_axis(1.0) - 3.0).abs() < 1e-9);
    }
}
