//! Cairo `ANTIALIAS_NONE` fill rasterization, ported for pixel-exact T1
//! parity with real pcbnew's Cairo canvas.
//!
//! tiny-skia's scan converter quantizes edges to its own fixed-point grid
//! and breaks exact-tie samples differently from cairo, which shows up as
//! ±1 px flips along fill boundaries (and every `roundp`-snapped polygon
//! edge is an exact tie). This module ports the algorithm real cairo uses
//! for AA-off fills:
//!
//! - `_cairo_fixed_from_double` (cairo-fixed-private.h): coordinates snap
//!   to 24.8 fixed point, round-half-even.
//! - `_cairo_spline_decompose` (cairo-spline.c): cubic Béziers flatten by
//!   recursive de Casteljau on the *fixed-point* knots until the control
//!   points are within the gstate tolerance of the chord.
//! - the mono scan converter (cairo-mono-scan-converter.c): scanlines are
//!   sampled at `y + 127/256`; edge crossings evaluate with exact floored
//!   integer division; span bounds use
//!   `I(x) = floor(x + 127/256)` (round-half-*down*); spans separated by
//!   ≤ 1 px merge (the `I(next->x.quo) > xend + 1` test).

/// 24.8 fixed point (`cairo_fixed_t`).
pub type Fixed = i32;

const FRAC_BITS: i32 = 8;
const FIXED_ONE: i64 = 1 << FRAC_BITS;
const FRAC_MASK_HALF: i64 = (1 << (FRAC_BITS - 1)) - 1; // 127

/// `_cairo_fixed_from_double` — round-half-even to 1/256.
pub fn fixed_from_f64(v: f64) -> Fixed {
    (v * 256.0).round_ties_even() as Fixed
}

/// `_cairo_fixed_integer_round_down(x)` = `floor(x + 127/256)`.
#[inline]
fn i_round_down(x: i64) -> i32 {
    ((x + FRAC_MASK_HALF) >> FRAC_BITS) as i32
}

/// Floored division (the C `floored_muldivrem` quotient).
#[inline]
fn floor_div(a: i64, b: i64) -> i64 {
    let q = a / b;
    let r = a % b;
    if (a >= 0) != (b >= 0) && r != 0 {
        q - 1
    } else {
        q
    }
}

#[derive(Clone, Copy)]
struct Edge {
    /// Top point (fixed).
    x1: i64,
    y1: i64,
    /// Bottom point (fixed).
    x2: i64,
    y2: i64,
    /// +1 downward, -1 upward.
    dir: i32,
    /// First scanline row.
    ytop: i32,
    /// One past the last scanline row.
    ybot: i32,
}

/// A filled span: row `y`, pixels `x1..x2` (half open).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub y: i32,
    pub x1: i32,
    pub x2: i32,
}

/// `_cairo_spline_decompose_into` on fixed-point knots.
#[allow(clippy::too_many_arguments)]
fn decompose_spline(
    ax: Fixed,
    ay: Fixed,
    bx: Fixed,
    by: Fixed,
    cx: Fixed,
    cy: Fixed,
    dx: Fixed,
    dy: Fixed,
    tolerance_squared: f64,
    out: &mut Vec<(Fixed, Fixed)>,
) {
    #[inline]
    fn lerp_half(a: (Fixed, Fixed), b: (Fixed, Fixed)) -> (Fixed, Fixed) {
        (a.0 + ((b.0 - a.0) >> 1), a.1 + ((b.1 - a.1) >> 1))
    }

    fn error_squared(
        a: (Fixed, Fixed),
        b: (Fixed, Fixed),
        c: (Fixed, Fixed),
        d: (Fixed, Fixed),
    ) -> f64 {
        let to_f = |v: Fixed| f64::from(v) / 256.0;

        let mut bdx = to_f(b.0 - a.0);
        let mut bdy = to_f(b.1 - a.1);
        let mut cdx = to_f(c.0 - a.0);
        let mut cdy = to_f(c.1 - a.1);

        if a != d {
            let dx = to_f(d.0 - a.0);
            let dy = to_f(d.1 - a.1);
            let v = dx * dx + dy * dy;

            let u = bdx * dx + bdy * dy;
            if u <= 0.0 {
                // leave b deltas
            } else if u >= v {
                bdx -= dx;
                bdy -= dy;
            } else {
                bdx -= u / v * dx;
                bdy -= u / v * dy;
            }

            let u = cdx * dx + cdy * dy;
            if u <= 0.0 {
                // leave c deltas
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
        s1: &mut [(Fixed, Fixed); 4],
        tolerance_squared: f64,
        out: &mut Vec<(Fixed, Fixed)>,
        depth: u32,
    ) {
        if depth > 64 || error_squared(s1[0], s1[1], s1[2], s1[3]) < tolerance_squared {
            out.push(s1[0]);
            return;
        }

        // _de_casteljau
        let ab = lerp_half(s1[0], s1[1]);
        let bc = lerp_half(s1[1], s1[2]);
        let cd = lerp_half(s1[2], s1[3]);
        let abbc = lerp_half(ab, bc);
        let bccd = lerp_half(bc, cd);
        let fin = lerp_half(abbc, bccd);

        let mut s2 = [fin, bccd, cd, s1[3]];
        let mut s1b = [s1[0], ab, abbc, fin];

        recurse(&mut s1b, tolerance_squared, out, depth + 1);
        recurse(&mut s2, tolerance_squared, out, depth + 1);
    }

    let mut knots = [(ax, ay), (bx, by), (cx, cy), (dx, dy)];
    recurse(&mut knots, tolerance_squared, out, 0);
    out.push((dx, dy));
}

/// Flatten a tiny-skia path (lines + curves) into fixed-point contours the
/// way cairo does; each contour carries whether it was explicitly closed.
pub fn path_to_contours_open(
    path: &tiny_skia::Path,
    tolerance: f64,
) -> Vec<(Vec<(Fixed, Fixed)>, bool)> {
    use tiny_skia::PathSegment;

    let mut contours: Vec<(Vec<(Fixed, Fixed)>, bool)> = Vec::new();
    let mut current: Vec<(Fixed, Fixed)> = Vec::new();
    let tol_sq = tolerance * tolerance;

    let mut flush = |current: &mut Vec<(Fixed, Fixed)>, closed: bool| {
        if current.len() >= 2 {
            contours.push((std::mem::take(current), closed));
        } else {
            current.clear();
        }
    };

    for seg in path.segments() {
        match seg {
            PathSegment::MoveTo(p) => {
                flush(&mut current, false);
                current.push((fixed_from_f64(f64::from(p.x)), fixed_from_f64(f64::from(p.y))));
            }
            PathSegment::LineTo(p) => {
                current.push((fixed_from_f64(f64::from(p.x)), fixed_from_f64(f64::from(p.y))));
            }
            PathSegment::QuadTo(c, p) => {
                // Elevate the quad to a cubic (cairo paths only carry
                // cubics; tiny-skia strokers can emit quads).
                if let Some(&(sx, sy)) = current.last() {
                    let s = (f64::from(sx) / 256.0, f64::from(sy) / 256.0);
                    let c = (f64::from(c.x), f64::from(c.y));
                    let p2 = (f64::from(p.x), f64::from(p.y));
                    let c1 = (s.0 + 2.0 / 3.0 * (c.0 - s.0), s.1 + 2.0 / 3.0 * (c.1 - s.1));
                    let c2 = (p2.0 + 2.0 / 3.0 * (c.0 - p2.0), p2.1 + 2.0 / 3.0 * (c.1 - p2.1));
                    let mut pts = Vec::new();
                    decompose_spline(
                        sx,
                        sy,
                        fixed_from_f64(c1.0),
                        fixed_from_f64(c1.1),
                        fixed_from_f64(c2.0),
                        fixed_from_f64(c2.1),
                        fixed_from_f64(p2.0),
                        fixed_from_f64(p2.1),
                        tol_sq,
                        &mut pts,
                    );
                    current.extend(pts.into_iter().skip(1));
                }
            }
            PathSegment::CubicTo(c1, c2, p) => {
                if let Some(&(sx, sy)) = current.last() {
                    let mut pts = Vec::new();
                    decompose_spline(
                        sx,
                        sy,
                        fixed_from_f64(f64::from(c1.x)),
                        fixed_from_f64(f64::from(c1.y)),
                        fixed_from_f64(f64::from(c2.x)),
                        fixed_from_f64(f64::from(c2.y)),
                        fixed_from_f64(f64::from(p.x)),
                        fixed_from_f64(f64::from(p.y)),
                        tol_sq,
                        &mut pts,
                    );
                    current.extend(pts.into_iter().skip(1));
                }
            }
            PathSegment::Close => {
                flush(&mut current, true);
            }
        }
    }

    flush(&mut current, false);

    contours
}

/// Rasterize `path` with cairo's mono scan converter (nonzero winding).
/// `clip` is the surface size; spans are clipped to `[0, clip.0) × [0, clip.1)`.
pub fn fill_path_mono(path: &tiny_skia::Path, tolerance: f64, clip: (i32, i32)) -> Vec<Span> {
    // cairo implicitly closes open subpaths when filling.
    let contours: Vec<Vec<(Fixed, Fixed)>> = path_to_contours_open(path, tolerance)
        .into_iter()
        .map(|(mut pts, closed)| {
            let _ = closed;
            if let (Some(&first), Some(&last)) = (pts.first(), pts.last()) {
                if first != last {
                    pts.push(first);
                }
            }
            pts
        })
        .collect();

    fill_contours_mono(&contours, clip)
}

/// The mono scan converter over closed fixed-point contours.
pub fn fill_contours_mono(contours: &[Vec<(Fixed, Fixed)>], clip: (i32, i32)) -> Vec<Span> {
    let dir_contours: Vec<(Vec<(Fixed, Fixed)>, i32)> =
        contours.iter().map(|c| (c.clone(), 1)).collect();
    fill_edges_mono(&dir_contours, clip)
}

/// The mono scan converter over *directed* point chains: consecutive points
/// become edges whose winding is multiplied by the chain's direction and no
/// implicit closing edge is added (`_cairo_polygon_add_contour`). This is
/// how cairo's stroker feeds its cw (+1) / ccw (-1) contours.
pub fn fill_edges_mono(contours: &[(Vec<(Fixed, Fixed)>, i32)], clip: (i32, i32)) -> Vec<Span> {
    let mut edges: Vec<Edge> = Vec::new();

    for (contour, contour_dir) in contours {
        for w in contour.windows(2) {
            let (x1, y1) = (i64::from(w[0].0), i64::from(w[0].1));
            let (x2, y2) = (i64::from(w[1].0), i64::from(w[1].1));

            if y1 == y2 {
                continue;
            }

            let (tx, ty, bx, by, dir) = if y1 < y2 {
                (x1, y1, x2, y2, 1)
            } else {
                (x2, y2, x1, y1, -1)
            };

            // Edge participates in rows [I(top), I(bottom)) clipped.
            let ytop = i_round_down(ty).max(0);
            let ybot = i_round_down(by).min(clip.1);

            if ybot <= ytop {
                continue;
            }

            edges.push(Edge {
                x1: tx,
                y1: ty,
                x2: bx,
                y2: by,
                dir: dir * contour_dir,
                ytop,
                ybot,
            });
        }
    }

    if edges.is_empty() {
        return Vec::new();
    }

    edges.sort_by_key(|e| e.ytop);

    let ymin = edges[0].ytop;
    let ymax = edges.iter().map(|e| e.ybot).max().unwrap_or(ymin);

    let mut spans: Vec<Span> = Vec::new();
    let mut active: Vec<Edge> = Vec::new();
    let mut next_edge = 0usize;

    for y in ymin..ymax {
        while next_edge < edges.len() && edges[next_edge].ytop == y {
            active.push(edges[next_edge]);
            next_edge += 1;
        }
        active.retain(|e| e.ybot > y);

        if active.is_empty() {
            continue;
        }

        // Sample at y + 127/256: x = x_top + floor((ysample - y_top)·dx/dy).
        let ysample = i64::from(y) * FIXED_ONE + FRAC_MASK_HALF;
        let mut crossings: Vec<(i64, i32)> = active
            .iter()
            .map(|e| {
                let x = if e.x1 == e.x2 {
                    e.x1
                } else {
                    e.x1 + floor_div((ysample - e.y1) * (e.x2 - e.x1), e.y2 - e.y1)
                };
                (x, e.dir)
            })
            .collect();
        crossings.sort_by_key(|c| c.0);

        // The `row()` winding walk with the ≤1 px span-merge quirk.
        let mut winding = 0i32;
        let mut xstart: Option<i32> = None;

        for (i, &(x, dir)) in crossings.iter().enumerate() {
            winding += dir;

            if winding == 0 {
                let xend = i_round_down(x);
                let next_x = crossings.get(i + 1).map(|c| i_round_down(c.0));

                if next_x.map(|nx| nx > xend + 1).unwrap_or(true) {
                    if let Some(x1) = xstart.take() {
                        let x1c = x1.max(0);
                        let x2c = xend.min(clip.0);
                        if x2c > x1c {
                            spans.push(Span {
                                y,
                                x1: x1c,
                                x2: x2c,
                            });
                        }
                    }
                }
            } else if xstart.is_none() {
                xstart = Some(i_round_down(x));
            }
        }
    }

    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect_path(x0: f32, y0: f32, x1: f32, y1: f32) -> tiny_skia::Path {
        let mut pb = tiny_skia::PathBuilder::new();
        pb.move_to(x0, y0);
        pb.line_to(x1, y0);
        pb.line_to(x1, y1);
        pb.line_to(x0, y1);
        pb.close();
        pb.finish().unwrap()
    }

    #[test]
    fn tie_rect_rounds_like_cairo() {
        // cairo: rect [10.5, 30.5) × [10.5, 20.5) fills x 10..=29, y 10..=19.
        let spans = fill_path_mono(&rect_path(10.5, 10.5, 30.5, 20.5), 0.1, (64, 64));
        assert_eq!(spans.first(), Some(&Span { y: 10, x1: 10, x2: 30 }));
        assert_eq!(spans.last(), Some(&Span { y: 19, x1: 10, x2: 30 }));
        assert_eq!(spans.len(), 10);
    }

    #[test]
    fn offset_rect() {
        // cairo: [10.75, 30.75) × [5.75, 15.5) fills x 11..=30, y 6..=14.
        let spans = fill_path_mono(&rect_path(10.75, 5.75, 30.75, 15.5), 0.1, (64, 64));
        assert_eq!(spans.first(), Some(&Span { y: 6, x1: 11, x2: 31 }));
        assert_eq!(spans.last(), Some(&Span { y: 14, x1: 11, x2: 31 }));
    }

    #[test]
    fn vertex_row_quirk() {
        // The triangle (5.5,5.5) (35.5,20.5) (5.5,35.5): the vertex row 20
        // extends to pixel 35 (sampling at y+127/256 puts the crossing just
        // right of 35.5) — verified against real cairo.
        let mut pb = tiny_skia::PathBuilder::new();
        pb.move_to(5.5, 5.5);
        pb.line_to(35.5, 20.5);
        pb.line_to(5.5, 35.5);
        pb.close();
        let path = pb.finish().unwrap();

        let spans = fill_path_mono(&path, 0.1, (64, 64));
        let row20: Vec<_> = spans.iter().filter(|s| s.y == 20).collect();
        assert_eq!(row20.len(), 1);
        assert_eq!(row20[0].x1, 5);
        assert_eq!(row20[0].x2, 36);

        let row6: Vec<_> = spans.iter().filter(|s| s.y == 6).collect();
        assert_eq!(row6[0].x1, 5);
        assert_eq!(row6[0].x2, 7);
    }
}
