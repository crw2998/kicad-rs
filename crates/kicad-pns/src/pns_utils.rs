//! Ported from `pcbnew/router/pns_utils.h/.cpp` — hull builders and helpers.
//!
//! These hulls define the routing geometry used by the walkaround and shove
//! algorithms; the dimension rounding (`KiROUND` vs truncation) is mirrored
//! exactly.

use kicad_math::util::{kiround_i32, sign};
use kicad_math::{
    Box2I, Intersection, Seg, ShapeArc, ShapeLineChain, ShapeRect, ShapeRef, ShapeSegment,
    ShapeSimple, Vector2I, ARC_LOW_DEF,
};

/// `PNS::HULL_MARGIN` / `PNS_HULL_MARGIN` (pns_line.h)
pub const HULL_MARGIN: i32 = 10;

/// `PNS::OctagonalHull`
pub fn octagonal_hull(p0: Vector2I, size: Vector2I, clearance: i32, chamfer: i32) -> ShapeLineChain {
    let mut s = ShapeLineChain::new();

    s.set_closed(true);

    s.append_xy(p0.x - clearance, p0.y - clearance + chamfer);

    if chamfer != 0 {
        s.append_xy(p0.x - clearance + chamfer, p0.y - clearance);
    }

    s.append_xy(p0.x + size.x + clearance - chamfer, p0.y - clearance);

    if chamfer != 0 {
        s.append_xy(p0.x + size.x + clearance, p0.y - clearance + chamfer);
    }

    s.append_xy(p0.x + size.x + clearance, p0.y + size.y + clearance - chamfer);

    if chamfer != 0 {
        s.append_xy(p0.x + size.x + clearance - chamfer, p0.y + size.y + clearance);
    }

    s.append_xy(p0.x - clearance + chamfer, p0.y + size.y + clearance);

    if chamfer != 0 {
        s.append_xy(p0.x - clearance, p0.y + size.y + clearance - chamfer);
    }

    s
}

/// `PNS::ArcHull`
pub fn arc_hull(arc: &ShapeArc, clearance: i32, walkaround_thickness: i32) -> ShapeLineChain {
    let cl = clearance + (walkaround_thickness + 1) / 2;

    // If we can't route through the arc, we might as well treat it as a circle
    if arc.get_central_angle().as_degrees() > 180.0 && arc.get_chord().length() < cl {
        let r = arc.get_radius() as i32;
        return octagonal_hull(
            arc.get_center() - Vector2I::new(r, r),
            Vector2I::new(2 * r, 2 * r),
            cl,
            (2.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2) * (r + cl) as f64) as i32,
        );
    }

    let d = arc.get_width() / 2 + cl + ShapeArc::default_accuracy_for_pcb();
    let x = ((2.0 / (1.0 + std::f64::consts::SQRT_2) * d as f64) as i32) / 2;

    let pts = arc.convert_to_polyline(ARC_LOW_DEF, None);
    let line = ShapeLineChain::from_points(&pts, false);

    let mut s = ShapeLineChain::new();
    s.set_closed(true);
    let mut reverse_line: Vec<Vector2I> = Vec::new();

    let mut seg = line.segment(0);
    let mut dir = seg.b - seg.a;
    let mut p0 = -dir.perpendicular().resize(d);
    let mut ds = -dir.perpendicular().resize(x);
    let mut pd = dir.resize(x);
    let mut dp = dir.resize(d);

    // Append the first curve
    s.append(seg.a + p0 - pd);
    s.append(seg.a - dp + ds);
    s.append(seg.a - dp - ds);
    s.append(seg.a - p0 - pd);

    for i in 1..line.segment_count() {
        // calculate a vertex normal (average of segment normals)
        let pp = (line.csegment(i - 1).b - line.csegment(i - 1).a).perpendicular().resize(d);
        let pp2 = (line.csegment(i).b - line.csegment(i).a).perpendicular().resize(d);

        let mut sa_out = line.csegment(i - 1);
        let mut sa_in = line.csegment(i - 1);
        let mut sb_out = line.csegment(i);
        let mut sb_in = line.csegment(i);

        sa_out.a += pp;
        sa_out.b += pp;
        sb_out.a += pp2;
        sb_out.b += pp2;

        sa_in.a -= pp;
        sa_in.b -= pp;
        sb_in.a -= pp2;
        sb_in.b -= pp2;

        let ip_out = sa_out.intersect_lines(&sb_out);
        let ip_in = sa_in.intersect_lines(&sb_in);

        // NOTE(kicad parity): the C++ dereferences the optionals without
        // checking; parallel consecutive polyline segments cannot occur for
        // an arc polygonization, so simply skip if degenerate.
        if let (Some(out), Some(inn)) = (ip_out, ip_in) {
            s.append(out);
            reverse_line.push(inn);
        }
    }

    seg = line.segment(-1);
    dir = seg.b - seg.a;
    p0 = -dir.perpendicular().resize(d);
    ds = -dir.perpendicular().resize(x);
    pd = dir.resize(x);
    dp = dir.resize(d);
    s.append(seg.b - p0 + pd);
    s.append(seg.b + dp - ds);
    s.append(seg.b + dp + ds);
    s.append(seg.b + p0 + pd);

    for p in reverse_line.iter().rev() {
        s.append(*p);
    }

    // make sure the hull outline is always clockwise
    if s.csegment(0).side(line.segment(0).a) < 0 {
        s.reverse()
    } else {
        s
    }
}

fn is_segment_45_degree(s: &Seg) -> bool {
    let dir = s.b - s.a;

    if dir.x.abs() <= 1 {
        return true;
    }

    if dir.y.abs() <= 1 {
        return true;
    }

    let delta = dir.x.abs() - dir.y.abs();

    (-1..=1).contains(&delta)
}

/// `PNS::SegmentHull`
pub fn segment_hull(
    seg: &ShapeSegment,
    clearance: i32,
    walkaround_thickness: i32,
) -> ShapeLineChain {
    let kink_threshold = clearance / 10;

    let mut cl = clearance + walkaround_thickness / 2;
    let d = seg.get_width() as f64 / 2.0 + cl as f64;
    let x = 2.0 / (1.0 + std::f64::consts::SQRT_2) * d;
    let dr = kiround_i32(d);
    let xr2 = kiround_i32(x / 2.0);

    let a = seg.get_seg().a;
    let mut b = seg.get_seg().b;
    let len = seg.get_seg().length();
    let mut w = b.x - a.x;
    let mut h = b.y - a.y;

    if a != b {
        if !is_segment_45_degree(seg.get_seg()) {
            if len <= kink_threshold && len > 0 {
                let ll = w.abs().max(h.abs());

                b = a + Vector2I::new(sign(w) * ll, sign(h) * ll);
            }
        } else if len <= kink_threshold {
            let delta45 = (w.abs() - h.abs()).abs();
            if w.abs() <= 1 {
                // almost vertical
                w = 0;
                cl += 1;
            } else if h.abs() <= 1 {
                // almost horizontal
                h = 0;
                cl += 1;
            } else if delta45 <= 2 {
                // almost 45 degree
                let new_w = sign(w) * w.abs().max(h.abs());
                let new_h = sign(h) * w.abs().max(h.abs());
                w = new_w;
                h = new_h;
                cl += 2;
            }

            b.x = a.x + w;
            b.y = a.y + h;
        }
    }

    if a == b {
        let xx2 = kiround_i32(2.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2) * d);

        return octagonal_hull(
            a - Vector2I::new(seg.get_width() / 2, seg.get_width() / 2),
            Vector2I::new(seg.get_width(), seg.get_width()),
            cl,
            xx2,
        );
    }

    let dir = b - a;
    let p0 = dir.perpendicular().resize(dr);
    let ds = dir.perpendicular().resize(xr2);
    let pd = dir.resize(xr2);
    let dp = dir.resize(dr);

    let mut s = ShapeLineChain::new();

    s.set_closed(true);

    s.append(b + p0 + pd);
    s.append(b + dp + ds);
    s.append(b + dp - ds);
    s.append(b - p0 + pd);
    s.append(a - p0 - pd);
    s.append(a - dp - ds);
    s.append(a - dp + ds);
    s.append(a + p0 - pd);

    // make sure the hull outline is always clockwise
    if s.csegment(0).side(a) < 0 {
        s.reverse()
    } else {
        s
    }
}

fn move_diagonal(diagonal: &mut Seg, vertices: &ShapeLineChain, clearance: i32) {
    let mut dist = 0;

    vertices.nearest_point_seg(diagonal, &mut dist);
    let move_by = (diagonal.a - diagonal.b).perpendicular().resize(dist - clearance);
    diagonal.a += move_by;
    diagonal.b += move_by;
}

/// `PNS::ConvexHull`: octagonal hull around a convex polygon.
pub fn convex_hull(convex: &ShapeSimple, clearance: i32) -> ShapeLineChain {
    // this defines the horizontal and vertical lines in the hull octagon
    let mut bbox = convex.bbox(clearance);
    bbox.normalize();

    let box_x = bbox.get_x();
    let box_y = bbox.get_y();
    let box_w = bbox.get_width() as i32;
    let box_h = bbox.get_height() as i32;
    let origin = bbox.get_origin();

    let topline =
        Seg::new(Vector2I::new(box_x, box_y + box_h), Vector2I::new(box_x + box_w, box_y + box_h));
    let rightline =
        Seg::new(Vector2I::new(box_x + box_w, box_y + box_h), Vector2I::new(box_x + box_w, box_y));
    let bottomline = Seg::new(Vector2I::new(box_x + box_w, box_y), origin);
    let leftline = Seg::new(origin, Vector2I::new(box_x, box_y + box_h));

    let vertices = convex.vertices();

    // top right diagonal
    let mut corner = origin + Vector2I::new(box_w, box_h);
    let mut toprightline = Seg::new(corner, corner + Vector2I::new(box_h, -box_h));
    move_diagonal(&mut toprightline, vertices, clearance);

    // bottom right diagonal
    corner = origin + Vector2I::new(box_w, 0);
    let mut bottomrightline = Seg::new(corner + Vector2I::new(box_h, box_h), corner);
    move_diagonal(&mut bottomrightline, vertices, clearance);

    // bottom left diagonal
    corner = origin;
    let mut bottomleftline = Seg::new(corner, corner + Vector2I::new(-box_h, box_h));
    move_diagonal(&mut bottomleftline, vertices, clearance);

    // top left diagonal
    corner = origin + Vector2I::new(0, box_h);
    let mut topleftline = Seg::new(corner + Vector2I::new(-box_h, -box_h), corner);
    move_diagonal(&mut topleftline, vertices, clearance);

    let mut octagon = ShapeLineChain::new();
    octagon.set_closed(true);

    // NOTE(kicad parity): the C++ dereferences IntersectLines() results
    // unchecked; for a normalized non-degenerate bbox they always intersect.
    let pts = [
        leftline.intersect_lines(&bottomleftline),
        bottomline.intersect_lines(&bottomleftline),
        bottomline.intersect_lines(&bottomrightline),
        rightline.intersect_lines(&bottomrightline),
        rightline.intersect_lines(&toprightline),
        topline.intersect_lines(&toprightline),
        topline.intersect_lines(&topleftline),
        leftline.intersect_lines(&topleftline),
    ];

    for p in pts.into_iter().flatten() {
        octagon.append(p);
    }

    octagon
}

/// `PNS::ApproximateSegmentAsRect`
pub fn approximate_segment_as_rect(seg: &ShapeSegment) -> ShapeRect {
    let delta = Vector2I::new(seg.get_width() / 2, seg.get_width() / 2);
    let p0 = seg.get_seg().a - delta;
    let p1 = seg.get_seg().b + delta;

    ShapeRect::from_xywh(
        p0.x.min(p1.x),
        p0.y.min(p1.y),
        (p1.x - p0.x).abs(),
        (p1.y - p0.y).abs(),
    )
}

/// `PNS::HullIntersection`: intersect a hull with a line, pruning grazing
/// corner touches (only crossings where the line actually leaves the hull
/// are kept).
pub fn hull_intersection(
    hull: &ShapeLineChain,
    line: &ShapeLineChain,
    ips: &mut Vec<Intersection>,
) {
    let mut ips_raw: Vec<Intersection> = Vec::new();

    if line.point_count() < 2 {
        return;
    }

    hull.intersect_chain(line, &mut ips_raw, false);

    for p in ips_raw.iter_mut() {
        let mut d1: [Seg; 2] = [Seg::new(Vector2I::new(0, 0), Vector2I::new(0, 0)); 2];
        let mut d2: [Vector2I; 2] = [Vector2I::new(0, 0); 2];
        let d1_idx;
        let mut d2_idx = 0usize;

        let mut ipp = *p;
        ipp.valid = false;

        if !p.is_corner_our && !p.is_corner_their {
            ipp.valid = true;
            ips.push(ipp);
            continue;
        }

        if p.index_our >= hull.segment_count() {
            p.index_our -= hull.segment_count();
        }

        if p.is_corner_our {
            d1[0] = hull.csegment(p.index_our);
            d1[1] = hull.csegment(p.index_our - 1);
            d1_idx = 2;
        } else {
            d1[0] = hull.csegment(p.index_our);
            d1_idx = 1;
        }

        if p.is_corner_their {
            if p.index_their > 0 {
                d2[d2_idx] = line.csegment(p.index_their - 1).a;
                d2_idx += 1;
            }
            if p.index_their < line.point_count() - 1 {
                d2[d2_idx] = line.csegment(p.index_their).b;
                d2_idx += 1;
            }
        } else {
            d2[0] = line.csegment(p.index_their).a;
            d2[1] = line.csegment(p.index_their).b;
            d2_idx = 2;
        }

        for di in d1.iter().take(d1_idx) {
            for dj in d2.iter().take(d2_idx) {
                if di.side(*dj) > 0 {
                    ipp.valid = true;
                }
            }
        }

        if ipp.valid {
            ips.push(ipp);
        }
    }
}

/// `PNS::BuildHullForPrimitiveShape`
pub fn build_hull_for_primitive_shape(
    shape: &ShapeRef,
    clearance: i32,
    walkaround_thickness: i32,
) -> ShapeLineChain {
    let cl = clearance + (walkaround_thickness + 1) / 2;

    match shape {
        ShapeRef::Rect(rect) => octagonal_hull(rect.get_position(), rect.get_size(), cl, 0),

        ShapeRef::Circle(circle) => {
            let r = circle.get_radius();
            octagonal_hull(
                circle.get_center() - Vector2I::new(r, r),
                Vector2I::new(2 * r, 2 * r),
                cl,
                (2.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2) * (r + cl) as f64) as i32,
            )
        }

        ShapeRef::Segment(seg) => segment_hull(seg, clearance, walkaround_thickness),

        ShapeRef::Arc(arc) => arc_hull(arc, clearance, walkaround_thickness),

        ShapeRef::Simple(convex) => convex_hull(convex, cl),

        // SH_ELLIPSE has no kicad-math port yet; C++ falls back to the
        // bbox octagon. Everything else asserts in C++ and returns an empty
        // hull.
        _ => {
            debug_assert!(false, "Unsupported hull shape");
            ShapeLineChain::new()
        }
    }
}

/// `PNS::ChangedArea( const LINE&, const LINE& )` lives in pns_line.rs.
pub fn changed_area_box(a: Option<Box2I>, b: Option<Box2I>) -> Option<Box2I> {
    match (a, b) {
        (Some(mut x), Some(y)) => {
            x.merge(&y);
            Some(x)
        }
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}
