//! `ZONE::HatchBorder()` (`pcbnew/zone.cpp`, 9.0.2) — the short diagonal
//! ticks / full hatch lines drawn on a zone's border.
//!
//! In C++ the segments are cached on the zone (`m_borderHatchLines`,
//! rebuilt by `HatchBorder()` whenever the outline changes); here they are
//! computed on demand from the immutable zone data.
//!
//! Also ports `FindLineSegmentIntersection`
//! (`thirdparty/other_math/math_for_graphics.cpp`) for the non-vertical
//! line case (the hatch slope is always ±0.707106).

use kicad_math::util::{kiround_i32 as kiround, kiround_i64 as kiround64};
use kicad_math::Vector2I;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::zone::Zone;
use kicad_pcb::zone_settings::ZoneBorderDisplayStyle;

/// `ZONE::GetFirstLayer()` (zone.cpp, 9.0.2): first layer in UI order.
fn zone_first_layer(zone: &Zone) -> i32 {
    if zone.layer_set.count() == 0 {
        return -1;
    }

    let ui = zone.layer_set.ui_order();
    if let Some(first) = ui.first() {
        return first.as_i32();
    }

    zone.layer_set
        .iter()
        .next()
        .map(|l| l.as_i32())
        .unwrap_or(-1)
}

/// `FindLineSegmentIntersection( a, b, xi, yi, xf, yf, x1, y1, nullptr )`
/// for a non-vertical line `y = a + bx`.
fn find_line_segment_intersection(
    a: f64,
    b: f64,
    xi: i32,
    yi: i32,
    xf: i32,
    yf: i32,
) -> Option<(f64, f64)> {
    let (xi, yi, xf, yf) = (f64::from(xi), f64::from(yi), f64::from(xf), f64::from(yf));

    if xf != xi {
        // horizontal or oblique straight segment: y = c + dx
        let d = (yf - yi) / (xf - xi);
        let c = yf - d * xf;

        if (b - d).abs() < 1e-12 {
            return None; // parallel lines
        }

        let xx = (c - a) / (b - d);
        let yy = a + b * xx;

        if yf == yi {
            // horizontal line
            if (xx >= xi && xx > xf) || (xx <= xi && xx < xf) {
                return None;
            }
        } else {
            // oblique line
            if (xx >= xi && xx > xf)
                || (xx <= xi && xx < xf)
                || (yy > yi && yy > yf)
                || (yy < yi && yy < yf)
            {
                return None;
            }
        }

        Some((xx, yy))
    } else {
        // vertical line segment
        let xx = xi;
        let yy = a + b * xx;

        if (yy >= yi && yy > yf) || (yy <= yi && yy < yf) {
            return None;
        }

        Some((xx, yy))
    }
}

/// All (outline + hole) segments of the zone outline, closing segments
/// included (`SHAPE_POLY_SET::IterateSegmentsWithHoles`).
fn iterate_segments(zone: &Zone) -> Vec<(Vector2I, Vector2I)> {
    let mut segs = Vec::new();

    for poly in zone.poly.polygons() {
        for chain in poly {
            let n = chain.point_count();
            if n < 2 {
                continue;
            }
            for i in 0..n {
                let a = chain.cpoint(i);
                let b = chain.cpoint((i + 1) % n);
                if i + 1 == n && !chain.is_closed() {
                    continue;
                }
                segs.push((a, b));
            }
        }
    }

    segs
}

/// `ZONE::HatchBorder()` — returns the border hatch segments.
pub fn hatch_lines(zone: &Zone) -> Vec<(Vector2I, Vector2I)> {
    let mut out: Vec<(Vector2I, Vector2I)> = Vec::new();

    if zone.border_style == ZoneBorderDisplayStyle::NoHatch
        || zone.border_hatch_pitch == 0
        || zone.poly.is_empty()
    {
        return out;
    }

    // Range for hatch lines.
    let first = zone.poly.vertex(0, 0, -1);
    let mut min_x = first.x;
    let mut max_x = first.x;
    let mut min_y = first.y;
    let mut max_y = first.y;

    for poly in zone.poly.polygons() {
        for chain in poly {
            for p in chain.cpoints() {
                min_x = min_x.min(p.x);
                max_x = max_x.max(p.x);
                min_y = min_y.min(p.y);
                max_y = max_y.max(p.y);
            }
        }
    }

    let spacing = if zone.border_style == ZoneBorderDisplayStyle::DiagonalEdge {
        zone.border_hatch_pitch
    } else {
        zone.border_hatch_pitch * 2
    };

    // The "length" of hatch lines (the length on horizontal axis).
    let hatch_line_len = zone.border_hatch_pitch;

    // Give a slope depending on the layer.
    let layer = zone_first_layer(zone);
    let slope_flags: Vec<i32> = if zone.is_teardrop_area() {
        vec![1, -1]
    } else if layer & 1 != 0 {
        vec![1]
    } else {
        vec![-1]
    };

    let segments = iterate_segments(zone);

    for &slope_flag in &slope_flags {
        // NOTE(kicad parity): zone.cpp uses the literal 0.707106, not
        // FRAC_1_SQRT_2 — keep the exact constant.
        #[allow(clippy::approx_constant)]
        let mut slope = 0.707106 * f64::from(slope_flag); // 45 degrees

        let (max_a, min_a_raw): (i64, i64) = if slope_flag == 1 {
            (
                kiround64(f64::from(max_y) - slope * f64::from(min_x)),
                kiround64(f64::from(min_y) - slope * f64::from(max_x)),
            )
        } else {
            (
                kiround64(f64::from(max_y) - slope * f64::from(max_x)),
                kiround64(f64::from(min_y) - slope * f64::from(min_x)),
            )
        };

        let mut min_a = (min_a_raw / i64::from(spacing)) * i64::from(spacing);

        // Offset depending on layer number for a better look on multilayer
        // boards.
        let offset = (layer * 7) / 8;
        min_a += i64::from(offset);

        let mut pointbuffer: Vec<Vector2I> = Vec::with_capacity(256);

        let mut a = min_a;
        while a < max_a {
            pointbuffer.clear();

            for (sa, sb) in &segments {
                if let Some((x, y)) =
                    find_line_segment_intersection(a as f64, slope, sa.x, sa.y, sb.x, sb.y)
                {
                    pointbuffer.push(Vector2I::new(kiround(x), kiround(y)));
                }
            }

            // sortEndsByDescendingX
            if pointbuffer.len() > 2 {
                pointbuffer.sort_by_key(|r| std::cmp::Reverse(r.x));
            }

            // Create lines or short crossing ticks.
            let mut ip = 0;
            while ip + 1 < pointbuffer.len() {
                let dx_full = pointbuffer[ip + 1].x - pointbuffer[ip].x;

                if zone.border_style == ZoneBorderDisplayStyle::DiagonalFull
                    || dx_full.abs() < 2 * hatch_line_len
                {
                    out.push((pointbuffer[ip], pointbuffer[ip + 1]));
                } else {
                    let dy = f64::from(pointbuffer[ip + 1].y - pointbuffer[ip].y);
                    slope = dy / f64::from(dx_full);

                    let dx = if dx_full > 0 {
                        hatch_line_len
                    } else {
                        -hatch_line_len
                    };

                    let x1 = kiround(f64::from(pointbuffer[ip].x) + f64::from(dx));
                    let x2 = kiround(f64::from(pointbuffer[ip + 1].x) - f64::from(dx));
                    let y1 = kiround(f64::from(pointbuffer[ip].y) + f64::from(dx) * slope);
                    let y2 = kiround(f64::from(pointbuffer[ip + 1].y) - f64::from(dx) * slope);

                    out.push((pointbuffer[ip], Vector2I::new(x1, y1)));
                    out.push((pointbuffer[ip + 1], Vector2I::new(x2, y2)));
                }

                ip += 2;
            }

            a += i64::from(spacing);
        }
    }

    out
}

/// keep PcbLayerId referenced (documentation)
#[allow(dead_code)]
fn _layer_used(l: PcbLayerId) -> PcbLayerId {
    l
}
