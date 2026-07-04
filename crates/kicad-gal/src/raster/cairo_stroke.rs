//! Cairo's polygon stroker (`cairo-path-stroke-polygon.c` +
//! `cairo-pen.c`, cairo 1.18), ported for pixel-exact AA-off strokes.
//!
//! tiny-skia's stroker approximates round caps/joins with conic sections;
//! cairo tessellates them with a *pen* — a regular polygon whose vertex
//! count comes from the gstate tolerance — so the cap/join boundary pixels
//! differ. This port reproduces cairo's stroke outline exactly (24.8 fixed
//! point, integer slope comparisons, pen fans, miter logic), producing
//! polygon contours for the mono scan converter.
//!
//! Scope: identity CTM (the GAL pre-transforms to device space), no dashes
//! (the painter dashes geometry itself), butt/round caps, miter/round
//! joins — exactly the combinations `CAIRO_GAL` uses.

use super::mono_fill::{fixed_from_f64, Fixed};

const FIXED_ONE_F: f64 = 256.0;

#[inline]
fn fixed_to_f64(v: Fixed) -> f64 {
    f64::from(v) / FIXED_ONE_F
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Point {
    pub x: Fixed,
    pub y: Fixed,
}

#[derive(Clone, Copy, Debug)]
struct Slope {
    dx: Fixed,
    dy: Fixed,
}

impl Slope {
    fn init(a: Point, b: Point) -> Slope {
        Slope {
            dx: b.x - a.x,
            dy: b.y - a.y,
        }
    }
}

/// `_cairo_slope_compare` (cairo-slope.c).
fn slope_compare(a: &Slope, b: &Slope) -> i32 {
    let ady_bdx = i64::from(a.dy) * i64::from(b.dx);
    let bdy_adx = i64::from(b.dy) * i64::from(a.dx);

    match ady_bdx.cmp(&bdy_adx) {
        std::cmp::Ordering::Less => return -1,
        std::cmp::Ordering::Greater => return 1,
        std::cmp::Ordering::Equal => {}
    }

    if a.dx == 0 && a.dy == 0 && b.dx == 0 && b.dy == 0 {
        return 0;
    }
    if a.dx == 0 && a.dy == 0 {
        return 1;
    }
    if b.dx == 0 && b.dy == 0 {
        return -1;
    }

    if (a.dx ^ b.dx) < 0 || (a.dy ^ b.dy) < 0 {
        if a.dx > 0 || (a.dx == 0 && a.dy > 0) {
            return -1;
        }
        return 1;
    }

    0
}

// ---------------------------------------------------------------------
// Pen (cairo-pen.c)
// ---------------------------------------------------------------------

struct PenVertex {
    point: Point,
    slope_cw: Slope,
    slope_ccw: Slope,
}

struct Pen {
    vertices: Vec<PenVertex>,
}

impl Pen {
    /// `_cairo_pen_vertices_needed` (identity CTM: major axis == radius).
    fn vertices_needed(tolerance: f64, radius: f64) -> usize {
        if tolerance >= 4.0 * radius {
            1
        } else if tolerance >= radius {
            4
        } else {
            let divisor = (1.0 - tolerance / radius).acos();
            if divisor == 0.0 {
                return 4;
            }
            let mut num = (2.0 * std::f64::consts::PI / divisor).ceil() as usize;
            if num % 2 == 1 {
                num += 1;
            }
            num.max(4)
        }
    }

    /// `_cairo_pen_init` (identity CTM, no reflection).
    fn new(radius: f64, tolerance: f64) -> Pen {
        let n = Self::vertices_needed(tolerance, radius);

        let mut vertices: Vec<PenVertex> = (0..n)
            .map(|i| {
                let theta = 2.0 * std::f64::consts::PI * i as f64 / n as f64;
                PenVertex {
                    point: Point {
                        x: fixed_from_f64(radius * theta.cos()),
                        y: fixed_from_f64(radius * theta.sin()),
                    },
                    slope_cw: Slope { dx: 0, dy: 0 },
                    slope_ccw: Slope { dx: 0, dy: 0 },
                }
            })
            .collect();

        // _cairo_pen_compute_slopes
        for i in 0..n {
            let prev = vertices[(i + n - 1) % n].point;
            let cur = vertices[i].point;
            let next = vertices[(i + 1) % n].point;
            vertices[i].slope_cw = Slope::init(prev, cur);
            vertices[i].slope_ccw = Slope::init(cur, next);
        }

        Pen { vertices }
    }

    /// `_cairo_pen_find_active_cw_vertices`.
    fn find_active_cw(&self, inp: &Slope, out: &Slope) -> (usize, usize) {
        let n = self.vertices.len();
        let (mut lo, mut hi) = (0usize, n);
        let mut i = (lo + hi) >> 1;

        loop {
            if slope_compare(&self.vertices[i].slope_cw, inp) < 0 {
                lo = i;
            } else {
                hi = i;
            }
            i = (lo + hi) >> 1;
            if hi - lo <= 1 {
                break;
            }
        }
        if slope_compare(&self.vertices[i].slope_cw, inp) < 0 {
            i += 1;
            if i == n {
                i = 0;
            }
        }
        let start = i;

        if slope_compare(out, &self.vertices[i].slope_ccw) >= 0 {
            let (mut lo, mut hi) = (i, i + n);
            let mut ii = (lo + hi) >> 1;
            loop {
                let j = if ii >= n { ii - n } else { ii };
                if slope_compare(&self.vertices[j].slope_cw, out) > 0 {
                    hi = ii;
                } else {
                    lo = ii;
                }
                ii = (lo + hi) >> 1;
                if hi - lo <= 1 {
                    break;
                }
            }
            if ii >= n {
                ii -= n;
            }
            i = ii;
        }

        (start, i)
    }

    /// `_cairo_pen_find_active_ccw_vertices`.
    fn find_active_ccw(&self, inp: &Slope, out: &Slope) -> (usize, usize) {
        let n = self.vertices.len();
        let (mut lo, mut hi) = (0usize, n);
        let mut i = (lo + hi) >> 1;

        loop {
            if slope_compare(inp, &self.vertices[i].slope_ccw) < 0 {
                lo = i;
            } else {
                hi = i;
            }
            i = (lo + hi) >> 1;
            if hi - lo <= 1 {
                break;
            }
        }
        if slope_compare(inp, &self.vertices[i].slope_ccw) < 0 {
            i += 1;
            if i == n {
                i = 0;
            }
        }
        let start = i;

        if slope_compare(&self.vertices[i].slope_cw, out) <= 0 {
            let (mut lo, mut hi) = (i, i + n);
            let mut ii = (lo + hi) >> 1;
            loop {
                let j = if ii >= n { ii - n } else { ii };
                if slope_compare(out, &self.vertices[j].slope_ccw) > 0 {
                    hi = ii;
                } else {
                    lo = ii;
                }
                ii = (lo + hi) >> 1;
                if hi - lo <= 1 {
                    break;
                }
            }
            if ii >= n {
                ii -= n;
            }
            i = ii;
        }

        (start, i)
    }
}

// ---------------------------------------------------------------------
// Stroker (cairo-path-stroke-polygon.c)
// ---------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Face {
    ccw: Point,
    point: Point,
    cw: Point,
    /// Unit vector (doubles).
    dev_slope: (f64, f64),
    /// Fixed-point direction.
    dev_vector: Slope,
}

/// Line cap (only the ones the Cairo GAL uses).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Cap {
    Butt,
    Round,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Join {
    Miter,
    Round,
}

pub struct StrokeStyle {
    pub line_width: f64,
    pub cap: Cap,
    pub join: Join,
    pub miter_limit: f64,
}

struct Stroker {
    style: StrokeStyle,
    half_line_width: f64,
    tolerance: f64,
    spline_cusp_tolerance: f64,
    pen: Pen,

    first_point: Point,
    current_face: Face,
    first_face: Face,
    has_current_face: bool,
    has_first_face: bool,
    has_initial_sub_path: bool,

    cw: Vec<Point>,
    ccw: Vec<Point>,
    out: Vec<(Vec<Point>, i32)>,
}

fn normalize_slope(dx0: f64, dy0: f64) -> (f64, f64) {
    if dx0 == 0.0 {
        if dy0 > 0.0 {
            (0.0, 1.0)
        } else {
            (0.0, -1.0)
        }
    } else if dy0 == 0.0 {
        if dx0 > 0.0 {
            (1.0, 0.0)
        } else {
            (-1.0, 0.0)
        }
    } else {
        let mag = dx0.hypot(dy0);
        (dx0 / mag, dy0 / mag)
    }
}

fn slope_compare_sgn(dx1: f64, dy1: f64, dx2: f64, dy2: f64) -> i32 {
    let c = dx1 * dy2 - dx2 * dy1;
    if c > 0.0 {
        1
    } else if c < 0.0 {
        -1
    } else {
        0
    }
}

impl Stroker {
    fn new(style: StrokeStyle, tolerance: f64) -> Stroker {
        let half_line_width = style.line_width / 2.0;

        // Identity CTM: scaled_hlw == half_line_width.
        let spline_cusp_tolerance = if half_line_width <= tolerance {
            -1.0
        } else {
            let mut t = 1.0 - tolerance / half_line_width;
            t *= t;
            t *= 2.0;
            t - 1.0
        };

        let pen = Pen::new(half_line_width, tolerance);

        Stroker {
            style,
            half_line_width,
            tolerance,
            spline_cusp_tolerance,
            pen,
            first_point: Point { x: 0, y: 0 },
            current_face: Face {
                ccw: Point { x: 0, y: 0 },
                point: Point { x: 0, y: 0 },
                cw: Point { x: 0, y: 0 },
                dev_slope: (0.0, 0.0),
                dev_vector: Slope { dx: 0, dy: 0 },
            },
            first_face: Face {
                ccw: Point { x: 0, y: 0 },
                point: Point { x: 0, y: 0 },
                cw: Point { x: 0, y: 0 },
                dev_slope: (0.0, 0.0),
                dev_vector: Slope { dx: 0, dy: 0 },
            },
            has_current_face: false,
            has_first_face: false,
            has_initial_sub_path: false,
            cw: Vec::new(),
            ccw: Vec::new(),
            out: Vec::new(),
        }
    }

    fn compute_face(&self, point: Point, dev_slope: Slope) -> Face {
        let slope_dx = fixed_to_f64(dev_slope.dx);
        let slope_dy = fixed_to_f64(dev_slope.dy);
        let (udx, udy) = normalize_slope(slope_dx, slope_dy);

        // Identity CTM branch.
        let face_dx = -udy * self.half_line_width;
        let face_dy = udx * self.half_line_width;

        let offset_ccw = Point {
            x: fixed_from_f64(face_dx),
            y: fixed_from_f64(face_dy),
        };
        let offset_cw = Point {
            x: -offset_ccw.x,
            y: -offset_ccw.y,
        };

        Face {
            ccw: Point {
                x: point.x + offset_ccw.x,
                y: point.y + offset_ccw.y,
            },
            point,
            cw: Point {
                x: point.x + offset_cw.x,
                y: point.y + offset_cw.y,
            },
            dev_slope: (udx, udy),
            dev_vector: dev_slope,
        }
    }

    /// `add_fan`.
    fn add_fan(&self, in_v: &Slope, out_v: &Slope, midpt: Point, clockwise: bool, c: &mut Vec<Point>) {
        if self.pen.vertices.is_empty() {
            return;
        }

        if clockwise {
            let (mut start, stop) = self.pen.find_active_cw(in_v, out_v);
            while start != stop {
                let v = self.pen.vertices[start].point;
                c.push(Point {
                    x: midpt.x + v.x,
                    y: midpt.y + v.y,
                });
                start += 1;
                if start == self.pen.vertices.len() {
                    start = 0;
                }
            }
        } else {
            let (mut start, stop) = self.pen.find_active_ccw(in_v, out_v);
            while start != stop {
                let v = self.pen.vertices[start].point;
                c.push(Point {
                    x: midpt.x + v.x,
                    y: midpt.y + v.y,
                });
                if start == 0 {
                    start = self.pen.vertices.len();
                }
                start -= 1;
            }
        }
    }

    fn join_is_clockwise(a: &Face, b: &Face) -> bool {
        slope_compare(&a.dev_vector, &b.dev_vector) < 0
    }

    /// `inner_join` (the active `#else` branch).
    fn inner_join(&mut self, in_f: &Face, out_f: &Face, clockwise: bool) {
        if clockwise {
            self.ccw.push(in_f.point);
            self.ccw.push(out_f.ccw);
        } else {
            self.cw.push(in_f.point);
            self.cw.push(out_f.cw);
        }
    }

    /// `inner_close` (the active `#else` branch).
    fn inner_close(&mut self, in_f: &Face, out_f: &Face) {
        let clockwise = Self::join_is_clockwise(in_f, out_f);
        let (inner_is_ccw, inpt) = if clockwise {
            (true, out_f.ccw)
        } else {
            (false, out_f.cw)
        };

        let inner = if inner_is_ccw { &mut self.ccw } else { &mut self.cw };

        inner.push(in_f.point);
        inner.push(inpt);
        if let Some(&last) = inner.last() {
            if let Some(first) = inner.first_mut() {
                *first = last;
            }
        }
    }

    /// `outer_join` / `outer_close` common body.
    fn outer_join_common(
        &mut self,
        in_f: &Face,
        out_f: &Face,
        clockwise: bool,
        inpt: Point,
        outpt: Point,
        outer_is_cw: bool,
    ) {
        let _ = inpt;

        match self.style.join {
            Join::Round => {
                if in_f.dev_slope.0 * out_f.dev_slope.0 + in_f.dev_slope.1 * out_f.dev_slope.1
                    < self.spline_cusp_tolerance
                {
                    let (iv, ov, mid) = (in_f.dev_vector, out_f.dev_vector, in_f.point);
                    let mut contour = std::mem::take(if outer_is_cw {
                        &mut self.cw
                    } else {
                        &mut self.ccw
                    });
                    self.add_fan(&iv, &ov, mid, clockwise, &mut contour);
                    if outer_is_cw {
                        self.cw = contour;
                    } else {
                        self.ccw = contour;
                    }
                }
                // else: bevel join
            }
            Join::Miter => {
                let in_dot_out = in_f.dev_slope.0 * out_f.dev_slope.0
                    + in_f.dev_slope.1 * out_f.dev_slope.1;
                let ml = self.style.miter_limit;

                if 2.0 <= ml * ml * (1.0 + in_dot_out) {
                    let x1 = fixed_to_f64(inpt.x);
                    let y1 = fixed_to_f64(inpt.y);
                    let (dx1, dy1) = in_f.dev_slope;

                    let x2 = fixed_to_f64(outpt.x);
                    let y2 = fixed_to_f64(outpt.y);
                    let (dx2, dy2) = out_f.dev_slope;

                    let my = ((x2 - x1) * dy1 * dy2 - y2 * dx2 * dy1 + y1 * dx1 * dy2)
                        / (dx1 * dy2 - dx2 * dy1);
                    let mx = if dy1.abs() >= dy2.abs() {
                        (my - y1) * dx1 / dy1 + x1
                    } else {
                        (my - y2) * dx2 / dy2 + x2
                    };

                    // Bevel instead when the miter lands outside the faces.
                    let ix = fixed_to_f64(in_f.point.x);
                    let iy = fixed_to_f64(in_f.point.y);
                    let fdx1 = x1 - ix;
                    let fdy1 = y1 - iy;
                    let fdx2 = x2 - ix;
                    let fdy2 = y2 - iy;
                    let mdx = mx - ix;
                    let mdy = my - iy;

                    if slope_compare_sgn(fdx1, fdy1, mdx, mdy)
                        != slope_compare_sgn(fdx2, fdy2, mdx, mdy)
                    {
                        let p = Point {
                            x: fixed_from_f64(mx),
                            y: fixed_from_f64(my),
                        };
                        let outer = if outer_is_cw { &mut self.cw } else { &mut self.ccw };
                        if let Some(last) = outer.last_mut() {
                            *last = p;
                        }
                        return;
                    }
                }
                // else: bevel
            }
        }

        let outer = if outer_is_cw { &mut self.cw } else { &mut self.ccw };
        outer.push(outpt);
    }

    /// `outer_join`.
    fn outer_join(&mut self, in_f: &Face, out_f: &Face, clockwise: bool) {
        if in_f.cw == out_f.cw && in_f.ccw == out_f.ccw {
            return;
        }
        let (inpt, outpt, outer_is_cw) = if clockwise {
            (in_f.cw, out_f.cw, true)
        } else {
            (in_f.ccw, out_f.ccw, false)
        };
        self.outer_join_common(in_f, out_f, clockwise, inpt, outpt, outer_is_cw);
    }

    /// `outer_close`.
    fn outer_close(&mut self, in_f: &Face, out_f: &Face) {
        if in_f.cw == out_f.cw && in_f.ccw == out_f.ccw {
            return;
        }
        let clockwise = Self::join_is_clockwise(in_f, out_f);
        let (inpt, outpt, outer_is_cw) = if clockwise {
            (in_f.cw, out_f.cw, true)
        } else {
            (in_f.ccw, out_f.ccw, false)
        };
        self.outer_join_common(in_f, out_f, clockwise, inpt, outpt, outer_is_cw);
    }

    /// `add_cap`.
    fn add_cap(&mut self, f: &Face, into_ccw_contour: bool) {
        if self.style.cap == Cap::Round {
            let slope = Slope {
                dx: -f.dev_vector.dx,
                dy: -f.dev_vector.dy,
            };
            let (iv, mid) = (f.dev_vector, f.point);
            let mut contour = std::mem::take(if into_ccw_contour {
                &mut self.ccw
            } else {
                &mut self.cw
            });
            self.add_fan(&iv, &slope, mid, false, &mut contour);
            if into_ccw_contour {
                self.ccw = contour;
            } else {
                self.cw = contour;
            }
        }

        let c = if into_ccw_contour { &mut self.ccw } else { &mut self.cw };
        c.push(f.cw);
    }

    fn add_leading_cap(&mut self, face: &Face) {
        let mut reversed = *face;
        reversed.dev_vector = Slope {
            dx: -reversed.dev_vector.dx,
            dy: -reversed.dev_vector.dy,
        };
        reversed.dev_slope = (-reversed.dev_slope.0, -reversed.dev_slope.1);
        std::mem::swap(&mut reversed.cw, &mut reversed.ccw);
        self.add_cap(&reversed, true);
    }

    fn add_trailing_cap(&mut self, face: &Face) {
        self.add_cap(face, true);
    }

    /// `add_caps`.
    fn add_caps(&mut self) {
        if self.has_initial_sub_path
            && !self.has_first_face
            && !self.has_current_face
            && self.style.cap == Cap::Round
        {
            // Degenerate sub-path → full circle.
            let slope = Slope { dx: 256, dy: 0 };
            let face = self.compute_face(self.first_point, slope);

            self.add_leading_cap(&face);
            self.add_trailing_cap(&face);

            if let Some(&first) = self.ccw.first() {
                self.ccw.push(first);
            }

            let c = std::mem::take(&mut self.ccw);
            if c.len() >= 2 {
                self.out.push((c, -1));
            }
        } else {
            if self.has_current_face {
                let f = self.current_face;
                self.add_trailing_cap(&f);
            }

            let c = std::mem::take(&mut self.ccw);
            if c.len() >= 2 {
                self.out.push((c, -1));
            }

            if self.has_first_face {
                let f = self.first_face;
                self.ccw.push(f.cw);
                self.add_leading_cap(&f);

                let c = std::mem::take(&mut self.ccw);
                if c.len() >= 2 {
                    self.out.push((c, -1));
                }
            }

            let c = std::mem::take(&mut self.cw);
            if c.len() >= 2 {
                self.out.push((c, 1));
            }
        }
    }

    /// `move_to`.
    fn move_to(&mut self, p: Point) {
        self.add_caps();
        self.has_first_face = false;
        self.has_current_face = false;
        self.has_initial_sub_path = false;
        self.first_point = p;
        self.current_face.point = p;
    }

    /// `line_to`.
    fn line_to(&mut self, p: Point) {
        self.has_initial_sub_path = true;

        let p1 = self.current_face.point;
        if p1 == p {
            return;
        }

        let dev_slope = Slope::init(p1, p);
        let start = self.compute_face(p1, dev_slope);

        if self.has_current_face {
            let cmp = slope_compare(&self.current_face.dev_vector, &start.dev_vector);
            if cmp != 0 {
                let clockwise = cmp < 0;
                let cur = self.current_face;
                if cur.ccw != start.ccw || cur.cw != start.cw {
                    self.outer_join(&cur, &start, clockwise);
                    self.inner_join(&cur, &start, clockwise);
                }
            }
        } else {
            if !self.has_first_face {
                self.first_face = start;
                self.has_first_face = true;
            }
            self.has_current_face = true;

            self.cw.push(start.cw);
            self.ccw.push(start.ccw);
        }

        let mut cur = start;
        cur.point = p;
        cur.ccw.x += dev_slope.dx;
        cur.ccw.y += dev_slope.dy;
        cur.cw.x += dev_slope.dx;
        cur.cw.y += dev_slope.dy;
        self.current_face = cur;

        self.cw.push(cur.cw);
        self.ccw.push(cur.ccw);
    }

    /// `spline_to` (cairo-path-stroke-polygon.c).
    fn spline_to(&mut self, point: Point, tangent: Slope) {
        if tangent.dx == 0 && tangent.dy == 0 {
            // Reversed-face fan around the current point.
            let mut face = self.current_face;

            face.dev_vector = Slope { dx: -face.dev_vector.dx, dy: -face.dev_vector.dy };
            face.dev_slope = (-face.dev_slope.0, -face.dev_slope.1);
            std::mem::swap(&mut face.cw, &mut face.ccw);

            let clockwise = Self::join_is_clockwise(&self.current_face, &face);
            let (iv, ov, mid) = (self.current_face.dev_vector, face.dev_vector, self.current_face.point);
            let mut contour = std::mem::take(if clockwise { &mut self.cw } else { &mut self.ccw });
            self.add_fan(&iv, &ov, mid, clockwise, &mut contour);
            if clockwise {
                self.cw = contour;
            } else {
                self.ccw = contour;
            }

            self.current_face = face;
        } else {
            let face = self.compute_face(point, tangent);

            if face.dev_slope.0 * self.current_face.dev_slope.0
                + face.dev_slope.1 * self.current_face.dev_slope.1
                < self.spline_cusp_tolerance
            {
                let clockwise = Self::join_is_clockwise(&self.current_face, &face);

                let dx = face.point.x - self.current_face.point.x;
                let dy = face.point.y - self.current_face.point.y;

                self.current_face.cw.x += dx;
                self.current_face.cw.y += dy;
                let cwp = self.current_face.cw;
                self.cw.push(cwp);

                self.current_face.ccw.x += dx;
                self.current_face.ccw.y += dy;
                let ccwp = self.current_face.ccw;
                self.ccw.push(ccwp);

                let (iv, ov, mid) = (self.current_face.dev_vector, face.dev_vector, self.current_face.point);
                let mut contour = std::mem::take(if clockwise { &mut self.cw } else { &mut self.ccw });
                self.add_fan(&iv, &ov, mid, clockwise, &mut contour);
                if clockwise {
                    self.cw = contour;
                } else {
                    self.ccw = contour;
                }
            }

            self.cw.push(face.cw);
            self.ccw.push(face.ccw);

            self.current_face = face;
        }
    }

    /// `curve_to` (cairo-path-stroke-polygon.c) + `_cairo_spline_init` /
    /// `_cairo_spline_decompose` (cairo-spline.c).
    fn curve_to(&mut self, b: Point, c: Point, d: Point) {
        let a = self.current_face.point;

        let Some((initial_slope, final_slope)) = spline_slopes(a, b, c, d) else {
            self.line_to(d);
            return;
        };

        self.has_initial_sub_path = true;

        let face = self.compute_face(a, initial_slope);

        if self.has_current_face {
            let clockwise = Self::join_is_clockwise(&self.current_face, &face);
            let cur = self.current_face;
            self.outer_join(&cur, &face, clockwise);
            self.inner_join(&cur, &face, clockwise);
        } else {
            if !self.has_first_face {
                self.first_face = face;
                self.has_first_face = true;
            }
            self.has_current_face = true;

            self.cw.push(face.cw);
            self.ccw.push(face.ccw);
        }
        self.current_face = face;

        // _cairo_spline_decompose with the stroker's tolerance.
        let mut last_point = a;
        decompose_spline_knots(
            [a, b, c, d],
            self.tolerance * self.tolerance,
            &mut last_point,
            &mut |p, t| self.spline_to(p, t),
        );
        self.spline_to(d, final_slope);
    }

    /// `close_path`.
    fn close_path(&mut self) {
        let first = self.first_point;
        self.line_to(first);

        if self.has_first_face && self.has_current_face {
            let cur = self.current_face;
            let first_f = self.first_face;
            self.outer_close(&cur, &first_f);
            self.inner_close(&cur, &first_f);

            let c = std::mem::take(&mut self.ccw);
            if c.len() >= 2 {
                self.out.push((c, -1));
            }
            let c = std::mem::take(&mut self.cw);
            if c.len() >= 2 {
                self.out.push((c, 1));
            }
        }

        self.has_initial_sub_path = false;
        self.has_first_face = false;
        self.has_current_face = false;
    }
}

/// `_cairo_spline_init`'s slope selection; `None` = treat as a line.
fn spline_slopes(a: Point, b: Point, c: Point, d: Point) -> Option<(Slope, Slope)> {
    if a == b && c == d {
        return None;
    }

    let initial = if a != b {
        Slope::init(a, b)
    } else if a != c {
        Slope::init(a, c)
    } else if a != d {
        Slope::init(a, d)
    } else {
        return None;
    };

    let final_slope = if c != d {
        Slope::init(c, d)
    } else if b != d {
        Slope::init(b, d)
    } else {
        return None;
    };

    Some((initial, final_slope))
}

/// `_cairo_spline_decompose_into` + `_cairo_spline_add_point`: emits
/// `(point, slope-to-knot-b)` per subdivided knot, deduplicating repeats.
fn decompose_spline_knots(
    knots: [Point; 4],
    tolerance_squared: f64,
    last_point: &mut Point,
    emit: &mut dyn FnMut(Point, Slope),
) {
    #[inline]
    fn lerp_half(a: Point, b: Point) -> Point {
        Point {
            x: a.x + ((b.x - a.x) >> 1),
            y: a.y + ((b.y - a.y) >> 1),
        }
    }

    // `_cairo_spline_error_squared`.
    fn error_squared(k: &[Point; 4]) -> f64 {
        let to_f = |v: Fixed| f64::from(v) / 256.0;

        let mut bdx = to_f(k[1].x - k[0].x);
        let mut bdy = to_f(k[1].y - k[0].y);
        let mut cdx = to_f(k[2].x - k[0].x);
        let mut cdy = to_f(k[2].y - k[0].y);

        if k[0] != k[3] {
            let dx = to_f(k[3].x - k[0].x);
            let dy = to_f(k[3].y - k[0].y);
            let v = dx * dx + dy * dy;

            let u = bdx * dx + bdy * dy;
            if u <= 0.0 {
                // ...
            } else if u >= v {
                bdx -= dx;
                bdy -= dy;
            } else {
                bdx -= u / v * dx;
                bdy -= u / v * dy;
            }

            let u = cdx * dx + cdy * dy;
            if u <= 0.0 {
                // ...
            } else if u >= v {
                cdx -= dx;
                cdy -= dy;
            } else {
                cdx -= u / v * dx;
                cdy -= u / v * dy;
            }
        }

        let berr = bdx * bdx + bdy * bdy;
        let cerr = cdx * cdx + cdy * cdy;
        berr.max(cerr)
    }

    fn recurse(
        s1: &[Point; 4],
        tolerance_squared: f64,
        last_point: &mut Point,
        emit: &mut dyn FnMut(Point, Slope),
        depth: u32,
    ) {
        if depth > 64 || error_squared(s1) < tolerance_squared {
            // _cairo_spline_add_point( spline, &s1->a, &s1->b )
            if *last_point != s1[0] {
                emit(s1[0], Slope::init(s1[0], s1[1]));
                *last_point = s1[0];
            }
            return;
        }

        // _de_casteljau.
        let ab = lerp_half(s1[0], s1[1]);
        let bc = lerp_half(s1[1], s1[2]);
        let cd = lerp_half(s1[2], s1[3]);
        let abbc = lerp_half(ab, bc);
        let bccd = lerp_half(bc, cd);
        let fin = lerp_half(abbc, bccd);

        let first = [s1[0], ab, abbc, fin];
        let second = [fin, bccd, cd, s1[3]];

        recurse(&first, tolerance_squared, last_point, emit, depth + 1);
        recurse(&second, tolerance_squared, last_point, emit, depth + 1);
    }

    recurse(&knots, tolerance_squared, last_point, emit, 0);
}

/// Stroke pre-flattened contours to polygon contours (fixed 24.8 points).
///
/// `contours`: (points, closed). Curves must already be flattened with the
/// cairo tolerance (the stroker's spline handling adds fans only at cusps,
/// which flattened near-collinear joints reproduce via the same fan/bevel
/// gates).
/// A path element for [`stroke_path`], in fixed 24.8 device coordinates.
pub enum PathOp {
    MoveTo(Point),
    LineTo(Point),
    /// Cubic Bézier (control, control, end) — strokes via the cairo spline
    /// face walk, exactly like `_cairo_path_fixed_interpret`'s `curve_to`.
    CurveTo(Point, Point, Point),
    Close,
}

/// `_cairo_path_fixed_stroke_to_polygon` over an already-fixed path.
pub fn stroke_path(ops: &[PathOp], style: StrokeStyle, tolerance: f64) -> Vec<(Vec<Point>, i32)> {
    if style.line_width <= 0.0 {
        return Vec::new();
    }

    let mut stroker = Stroker::new(style, tolerance);

    if (stroker.style.cap == Cap::Round || stroker.style.join == Join::Round)
        && stroker.pen.vertices.len() <= 1
    {
        return Vec::new();
    }

    for op in ops {
        match op {
            PathOp::MoveTo(p) => stroker.move_to(*p),
            PathOp::LineTo(p) => stroker.line_to(*p),
            PathOp::CurveTo(b, c, d) => stroker.curve_to(*b, *c, *d),
            PathOp::Close => stroker.close_path(),
        }
    }

    stroker.add_caps();

    stroker.out
}
