//! Column-major 4×4 `f32` matrix — the WebGL2 replacement for the fixed-function
//! matrix stack the C++ OpenGL GAL relied on.
//!
//! Two roles:
//! 1. The **MVP uniform** `u_mvpMatrix` = `ortho(projection) · modelview`, where
//!    `modelview` embeds the GAL world→screen `MATRIX3x3D` exactly as
//!    `OPENGL_GAL::BeginDrawing` loads it via `glLoadMatrixd` + `glOrtho`
//!    (`opengl_gal.cpp:591-654`).
//! 2. The **vertex-manager transform stack** (`glm::mat4`, column-major, radians)
//!    whose `translate/rotate/scale` post-multiply (`vertex_manager.h`), applied
//!    CPU-side to each vertex at insertion (`putVertex`).

use kicad_gal::Matrix3x3D;

/// Column-major 4×4 matrix. `m[col*4 + row]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mat4 {
    pub m: [f32; 16],
}

impl Default for Mat4 {
    fn default() -> Self {
        Mat4::identity()
    }
}

#[inline]
fn idx(col: usize, row: usize) -> usize {
    col * 4 + row
}

impl Mat4 {
    pub fn identity() -> Self {
        let mut m = [0.0f32; 16];
        m[0] = 1.0;
        m[5] = 1.0;
        m[10] = 1.0;
        m[15] = 1.0;
        Mat4 { m }
    }

    pub fn as_slice(&self) -> &[f32; 16] {
        &self.m
    }

    /// The modelview matrix built from the GAL world→screen `MATRIX3x3D`,
    /// reproducing the `glLoadMatrixd(matrixData)` layout in
    /// `opengl_gal.cpp:644-654`: the 2D affine 3×3 goes into columns 0,1,3 with
    /// z passed through identity (column 2 = identity-z).
    pub fn from_world_screen(ws: &Matrix3x3D) -> Self {
        let m = &ws.m; // m[row][col]
        let mut out = [0.0f32; 16];
        // col0 = (m00, m10, m20, 0)
        out[idx(0, 0)] = m[0][0] as f32;
        out[idx(0, 1)] = m[1][0] as f32;
        out[idx(0, 2)] = m[2][0] as f32;
        out[idx(0, 3)] = 0.0;
        // col1 = (m01, m11, m21, 0)
        out[idx(1, 0)] = m[0][1] as f32;
        out[idx(1, 1)] = m[1][1] as f32;
        out[idx(1, 2)] = m[2][1] as f32;
        out[idx(1, 3)] = 0.0;
        // col2 = (0, 0, 1, 0)  — z identity
        out[idx(2, 2)] = 1.0;
        // col3 = (m02, m12, m22, 1)
        out[idx(3, 0)] = m[0][2] as f32;
        out[idx(3, 1)] = m[1][2] as f32;
        out[idx(3, 2)] = m[2][2] as f32;
        out[idx(3, 3)] = 1.0;
        Mat4 { m: out }
    }

    /// A general 2D affine `MATRIX3x3D` as a 4×4 (z passed through) — used by
    /// `GAL::Transform`.
    pub fn from_affine2d(ws: &Matrix3x3D) -> Self {
        let m = &ws.m;
        let mut out = Mat4::identity();
        out.m[idx(0, 0)] = m[0][0] as f32;
        out.m[idx(0, 1)] = m[1][0] as f32;
        out.m[idx(1, 0)] = m[0][1] as f32;
        out.m[idx(1, 1)] = m[1][1] as f32;
        out.m[idx(3, 0)] = m[0][2] as f32;
        out.m[idx(3, 1)] = m[1][2] as f32;
        out
    }

    /// `glOrtho(l, r, b, t, n, f)` — the exact fixed-function ortho projection.
    /// `OPENGL_GAL` calls `glOrtho(0, screenW, screenH, 0, -depthRange.x, -depthRange.y)`.
    pub fn ortho(l: f64, r: f64, b: f64, t: f64, n: f64, f: f64) -> Self {
        let mut m = [0.0f32; 16];
        m[idx(0, 0)] = (2.0 / (r - l)) as f32;
        m[idx(1, 1)] = (2.0 / (t - b)) as f32;
        m[idx(2, 2)] = (-2.0 / (f - n)) as f32;
        m[idx(3, 0)] = (-(r + l) / (r - l)) as f32;
        m[idx(3, 1)] = (-(t + b) / (t - b)) as f32;
        m[idx(3, 2)] = (-(f + n) / (f - n)) as f32;
        m[idx(3, 3)] = 1.0;
        Mat4 { m }
    }

    /// Translation matrix.
    pub fn translation(x: f32, y: f32, z: f32) -> Self {
        let mut m = Mat4::identity();
        m.m[idx(3, 0)] = x;
        m.m[idx(3, 1)] = y;
        m.m[idx(3, 2)] = z;
        m
    }

    /// Non-uniform scale matrix.
    pub fn scaling(x: f32, y: f32, z: f32) -> Self {
        let mut m = Mat4::identity();
        m.m[idx(0, 0)] = x;
        m.m[idx(1, 1)] = y;
        m.m[idx(2, 2)] = z;
        m
    }

    /// Rotation about an arbitrary (unnormalized allowed) axis, radians —
    /// matches `glm::rotate`'s Rodrigues construction.
    pub fn rotation(angle: f32, ax: f32, ay: f32, az: f32) -> Self {
        let len = (ax * ax + ay * ay + az * az).sqrt();
        let (x, y, z) = if len > 0.0 {
            (ax / len, ay / len, az / len)
        } else {
            (0.0, 0.0, 1.0)
        };
        let c = angle.cos();
        let s = angle.sin();
        let t = 1.0 - c;
        let mut m = Mat4::identity();
        // column-major fill
        m.m[idx(0, 0)] = t * x * x + c;
        m.m[idx(0, 1)] = t * x * y + s * z;
        m.m[idx(0, 2)] = t * x * z - s * y;
        m.m[idx(1, 0)] = t * x * y - s * z;
        m.m[idx(1, 1)] = t * y * y + c;
        m.m[idx(1, 2)] = t * y * z + s * x;
        m.m[idx(2, 0)] = t * x * z + s * y;
        m.m[idx(2, 1)] = t * y * z - s * x;
        m.m[idx(2, 2)] = t * z * z + c;
        m
    }

    /// `self * translation(x,y,z)` — `glm::translate(self, v)`.
    pub fn translate(&self, x: f32, y: f32, z: f32) -> Mat4 {
        *self * Mat4::translation(x, y, z)
    }

    /// `self * rotation(angle, axis)` — `glm::rotate(self, angle, axis)`.
    pub fn rotate(&self, angle: f32, ax: f32, ay: f32, az: f32) -> Mat4 {
        *self * Mat4::rotation(angle, ax, ay, az)
    }

    /// `self * scaling(x,y,z)` — `glm::scale(self, v)`.
    pub fn scale(&self, x: f32, y: f32, z: f32) -> Mat4 {
        *self * Mat4::scaling(x, y, z)
    }

    /// Transform a direction `(x,y,z,0)` — the linear part only, no translation
    /// (the `glm::vec4(x,y,0,0)` multiply `drawLineQuad` uses to get `vs`).
    pub fn transform_dir(&self, x: f32, y: f32) -> (f32, f32) {
        let m = &self.m;
        (
            m[idx(0, 0)] * x + m[idx(1, 0)] * y,
            m[idx(0, 1)] * x + m[idx(1, 1)] * y,
        )
    }

    /// Transform an affine point `(x,y,z,1)`, dropping the w-divide (affine only).
    pub fn transform_point(&self, x: f32, y: f32, z: f32) -> (f32, f32, f32) {
        let m = &self.m;
        (
            m[idx(0, 0)] * x + m[idx(1, 0)] * y + m[idx(2, 0)] * z + m[idx(3, 0)],
            m[idx(0, 1)] * x + m[idx(1, 1)] * y + m[idx(2, 1)] * z + m[idx(3, 1)],
            m[idx(0, 2)] * x + m[idx(1, 2)] * y + m[idx(2, 2)] * z + m[idx(3, 2)],
        )
    }
}

impl core::ops::Mul for Mat4 {
    type Output = Mat4;
    fn mul(self, b: Mat4) -> Mat4 {
        let a = &self.m;
        let bb = &b.m;
        let mut out = [0.0f32; 16];
        for col in 0..4 {
            for row in 0..4 {
                let mut s = 0.0f32;
                for k in 0..4 {
                    s += a[idx(k, row)] * bb[idx(col, k)];
                }
                out[idx(col, row)] = s;
            }
        }
        Mat4 { m: out }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_gal::Matrix3x3D;

    #[test]
    fn identity_mul() {
        let i = Mat4::identity();
        let (x, y, z) = i.transform_point(3.0, -4.0, 2.0);
        assert_eq!((x, y, z), (3.0, -4.0, 2.0));
        assert_eq!(i * i, i);
    }

    #[test]
    fn translate_scale_glm_order() {
        // glm post-multiply: translate then scale => scale applied first.
        let m = Mat4::identity().translate(10.0, 20.0, 0.0).scale(2.0, 3.0, 1.0);
        let (x, y, _) = m.transform_point(1.0, 1.0, 0.0);
        // point (1,1) scaled to (2,3) then translated to (12,23)
        assert!((x - 12.0).abs() < 1e-5);
        assert!((y - 23.0).abs() < 1e-5);
    }

    #[test]
    fn rotate_z_quarter() {
        // Rotate about +z by 90deg maps (1,0)->(0,1).
        let m = Mat4::rotation(std::f32::consts::FRAC_PI_2, 0.0, 0.0, 1.0);
        let (x, y, _) = m.transform_point(1.0, 0.0, 0.0);
        assert!(x.abs() < 1e-6);
        assert!((y - 1.0).abs() < 1e-6);
    }

    #[test]
    fn ortho_maps_corners_to_ndc() {
        // glOrtho(0, W, H, 0, n, f): (0,0)->(-1,1), (W,H)->(1,-1)
        let w = 800.0;
        let h = 600.0;
        let o = Mat4::ortho(0.0, w, h, 0.0, 1.0, -1.0);
        let (x0, y0, _) = o.transform_point(0.0, 0.0, 0.0);
        assert!((x0 + 1.0).abs() < 1e-5);
        assert!((y0 - 1.0).abs() < 1e-5);
        let (x1, y1, _) = o.transform_point(w as f32, h as f32, 0.0);
        assert!((x1 - 1.0).abs() < 1e-5);
        assert!((y1 + 1.0).abs() < 1e-5);
    }

    #[test]
    fn mvp_matches_gal_to_screen() {
        // Build a world→screen matrix via kicad-gal's own transforms and check
        // that ortho·modelview maps a world point to the same NDC as manually
        // projecting GAL's ToScreen() result through glOrtho.
        let mut ws = Matrix3x3D::identity();
        ws.set_translation(kicad_math::Vector2D::new(400.0, 300.0));
        // pretend scale 2x
        let mut scale = Matrix3x3D::identity();
        scale.set_scale(kicad_math::Vector2D::new(2.0, 2.0));
        let ws = ws * scale;

        let modelview = Mat4::from_world_screen(&ws);
        let ortho = Mat4::ortho(0.0, 800.0, 600.0, 0.0, 1.0, -1.0);
        let mvp = ortho * modelview;

        // world (10, 5) -> screen via ws
        let screen = ws * kicad_math::Vector2D::new(10.0, 5.0); // (420, 310)
        // screen -> ndc via ortho
        let ndc_expected = ortho.transform_point(screen.x as f32, screen.y as f32, 0.0);
        let ndc_actual = mvp.transform_point(10.0, 5.0, 0.0);
        assert!((ndc_actual.0 - ndc_expected.0).abs() < 1e-4);
        assert!((ndc_actual.1 - ndc_expected.1).abs() < 1e-4);
    }
}
