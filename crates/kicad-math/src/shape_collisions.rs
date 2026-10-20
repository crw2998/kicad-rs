//! Ported from `libs/kimath/src/geometry/shape_collisions.cpp` (plus a minimal
//! `SHAPE_COMPOUND` from `shape_compound.h`/`.cpp`).
//!
//! The C++ dispatches `SHAPE::Collide( const SHAPE* )` through a Type() switch
//! and `static_cast`s; here the dispatch is an explicit [`ShapeRef`] enum.
//! `SHAPE_ELLIPSE` is not ported (not part of this layer's scope).

use crate::seg::Seg;
use crate::shape::{Shape, ShapeType};
use crate::shape_arc::ShapeArc;
use crate::shape_circle::ShapeCircle;
use crate::shape_line_chain::{LineChainBase, ShapeLineChain};
use crate::shape_poly_set::{ShapePolySet, TriRef};
use crate::shape_rect::ShapeRect;
use crate::shape_segment::ShapeSegment;
use crate::shape_simple::ShapeSimple;
use crate::util::kiround_i32;
use crate::vector2d::{Vector2I, Vector2L};

/// A borrowed reference to any concrete shape, used for pairwise collision
/// dispatch (the C++ `SHAPE*` + `Type()` switch).
#[derive(Copy, Clone)]
pub enum ShapeRef<'a> {
    Null,
    Circle(&'a ShapeCircle),
    Rect(&'a ShapeRect),
    Segment(&'a ShapeSegment),
    Arc(&'a ShapeArc),
    LineChain(&'a ShapeLineChain),
    Simple(&'a ShapeSimple),
    PolySet(&'a ShapePolySet),
    Compound(&'a ShapeCompound),
    Triangle(&'a TriRef),
}

impl<'a> ShapeRef<'a> {
    pub fn shape_type(&self) -> ShapeType {
        match self {
            ShapeRef::Null => ShapeType::Null,
            ShapeRef::Circle(_) => ShapeType::Circle,
            ShapeRef::Rect(_) => ShapeType::Rect,
            ShapeRef::Segment(_) => ShapeType::Segment,
            ShapeRef::Arc(_) => ShapeType::Arc,
            ShapeRef::LineChain(_) => ShapeType::LineChain,
            ShapeRef::Simple(_) => ShapeType::Simple,
            ShapeRef::PolySet(_) => ShapeType::PolySet,
            ShapeRef::Compound(_) => ShapeType::Compound,
            ShapeRef::Triangle(_) => ShapeType::PolySetTriangle,
        }
    }

    fn as_chain_base(&self) -> Option<&'a dyn LineChainBase> {
        match self {
            ShapeRef::LineChain(c) => Some(*c),
            ShapeRef::Simple(s) => Some(*s),
            ShapeRef::Triangle(t) => Some(*t),
            _ => None,
        }
    }
}

/// An owned shape, for `SHAPE_COMPOUND` storage.
#[derive(Clone, Debug)]
pub enum OwnedShape {
    Circle(ShapeCircle),
    Rect(ShapeRect),
    Segment(ShapeSegment),
    Arc(ShapeArc),
    LineChain(ShapeLineChain),
    Simple(ShapeSimple),
}

impl OwnedShape {
    pub fn as_shape_ref(&self) -> ShapeRef<'_> {
        match self {
            OwnedShape::Circle(s) => ShapeRef::Circle(s),
            OwnedShape::Rect(s) => ShapeRef::Rect(s),
            OwnedShape::Segment(s) => ShapeRef::Segment(s),
            OwnedShape::Arc(s) => ShapeRef::Arc(s),
            OwnedShape::LineChain(s) => ShapeRef::LineChain(s),
            OwnedShape::Simple(s) => ShapeRef::Simple(s),
        }
    }
}

/// Minimal `SHAPE_COMPOUND`: a flat list of sub-shapes.
#[derive(Clone, Debug, Default)]
pub struct ShapeCompound {
    shapes: Vec<OwnedShape>,
}

impl ShapeCompound {
    pub fn new() -> Self {
        Self::default()
    }

    /// `AddShape`
    pub fn add_shape(&mut self, shape: OwnedShape) {
        self.shapes.push(shape);
    }

    /// `Shapes()`
    pub fn shapes(&self) -> &[OwnedShape] {
        &self.shapes
    }

    /// `Size()`
    pub fn size(&self) -> usize {
        self.shapes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }

    /// `BBox( aClearance )`
    pub fn bbox(&self, clearance: i32) -> crate::box2::Box2I {
        let mut bb = crate::box2::Box2I::default();
        let mut first = true;

        for s in &self.shapes {
            let sub = match s {
                OwnedShape::Circle(c) => crate::shape::Shape::bbox(c, 0),
                OwnedShape::Rect(r) => r.bbox(0),
                OwnedShape::Segment(sg) => sg.bbox(0),
                OwnedShape::Arc(a) => a.bbox(0),
                OwnedShape::LineChain(lc) => lc.bbox(0),
                OwnedShape::Simple(sp) => sp.bbox(0),
            };

            if first {
                bb = sub;
                first = false;
            } else {
                bb.merge(&sub);
            }
        }

        if clearance != 0 {
            bb.inflate(clearance);
        }

        bb
    }

    /// `Move( aVector )`
    pub fn move_by(&mut self, vector: Vector2I) {
        for s in self.shapes.iter_mut() {
            match s {
                OwnedShape::Circle(c) => c.move_by(vector),
                OwnedShape::Rect(r) => r.move_by(vector),
                OwnedShape::Segment(sg) => sg.move_by(vector),
                OwnedShape::Arc(a) => a.move_by(vector),
                OwnedShape::LineChain(lc) => lc.move_by(vector),
                OwnedShape::Simple(sp) => sp.move_by(vector),
            }
        }
    }
}

// ----------------------------------------------------------------------
// The pairwise primitives (the file-static Collide() overloads in the C++)
// ----------------------------------------------------------------------

/// `Collide( SHAPE_CIRCLE, SHAPE_CIRCLE, ... )`
fn collide_circle_circle(
    a: &ShapeCircle,
    b: &ShapeCircle,
    clearance: i32,
    actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    mtv: Option<&mut Vector2I>,
) -> bool {
    let min_dist: i64 = clearance as i64 + a.get_radius() as i64 + b.get_radius() as i64;
    let min_dist_sq = min_dist * min_dist;

    let delta = b.get_center() - a.get_center();
    let dist_sq = delta.squared_euclidean_norm();

    if dist_sq == 0 || dist_sq < min_dist_sq {
        if let Some(act) = actual {
            *act = 0.max((dist_sq as f64).sqrt() as i32 - a.get_radius() - b.get_radius());
        }

        if let Some(loc) = location {
            *loc = (a.get_center() + b.get_center()) / 2.0;
        }

        if let Some(mtv) = mtv {
            *mtv = delta.resize((min_dist as f64 - (dist_sq as f64).sqrt() + 3.0) as i32);
        }

        return true;
    }

    false
}

/// `Collide( SHAPE_RECT, SHAPE_CIRCLE, ... )`
fn collide_rect_circle(
    a: &ShapeRect,
    b: &ShapeCircle,
    clearance: i32,
    actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    mtv: Option<&mut Vector2I>,
) -> bool {
    if a.get_radius() > 0 {
        let outline = a.outline();
        return collide_shapes(
            &ShapeRef::LineChain(&outline),
            &ShapeRef::Circle(b),
            clearance,
            actual,
            location,
            mtv,
        );
    }

    let c = b.get_center();
    let p0 = a.get_position();
    let size = a.get_size();
    let r = b.get_radius();
    let min_dist = clearance + r;
    let min_dist_sq = Seg::square(min_dist);

    let vts = [
        Vector2I::new(p0.x, p0.y),
        Vector2I::new(p0.x, p0.y + size.y),
        Vector2I::new(p0.x + size.x, p0.y + size.y),
        Vector2I::new(p0.x + size.x, p0.y),
        Vector2I::new(p0.x, p0.y),
    ];

    let mut nearest_side_dist_sq = i64::MAX;
    let mut nearest = Vector2I::default();

    let inside =
        c.x >= p0.x && c.x <= (p0.x + size.x) && c.y >= p0.y && c.y <= (p0.y + size.y);

    // If we're not looking for MTV or actual, short-circuit once we find a hard
    // collision
    if inside && actual.is_none() && location.is_none() && mtv.is_none() {
        return true;
    }

    for i in 0..4 {
        let side = Seg::new(vts[i], vts[i + 1]);

        let pn = side.nearest_point(c);
        let side_dist_sq = (pn - c).squared_euclidean_norm();

        if side_dist_sq < nearest_side_dist_sq {
            nearest = pn;
            nearest_side_dist_sq = side_dist_sq;

            if mtv.is_some() {
                continue;
            }

            if nearest_side_dist_sq == 0 {
                break;
            }

            if nearest_side_dist_sq < min_dist_sq && actual.is_none() {
                break;
            }
        }
    }

    if inside || nearest_side_dist_sq == 0 || nearest_side_dist_sq < min_dist_sq {
        if let Some(loc) = location {
            *loc = nearest;
        }

        if let Some(act) = actual {
            *act = 0.max((nearest_side_dist_sq as f64).sqrt() as i32 - r);
        }

        if let Some(mtv_out) = mtv {
            let delta = c - nearest;

            if inside {
                *mtv_out = -delta.resize(
                    ((min_dist as f64 + 1.0 + (nearest_side_dist_sq as f64).sqrt()).abs() + 1.0)
                        as i32,
                );
            } else {
                *mtv_out = delta.resize(
                    ((min_dist as f64 + 1.0 - (nearest_side_dist_sq as f64).sqrt()).abs() + 1.0)
                        as i32,
                );
            }
        }

        return true;
    }

    false
}

/// `pushoutForce( SHAPE_CIRCLE, SEG, int )`
fn pushout_force(a: &ShapeCircle, b: &Seg, clearance: i32) -> Vector2I {
    let mut f = Vector2I::new(0, 0);

    let c = a.get_center();
    let nearest = b.nearest_point(c);

    let r = a.get_radius();

    let dist = (nearest - c).euclidean_norm();
    let min_dist = clearance + r;

    if dist < min_dist {
        for corr in 0..5 {
            f = (a.get_center() - nearest).resize(min_dist - dist + corr);

            if b.distance(c + f) >= min_dist {
                break;
            }
        }
    }

    f
}

/// `Collide( SHAPE_CIRCLE, SHAPE_LINE_CHAIN_BASE, ... )`
fn collide_circle_chain_base(
    a: &ShapeCircle,
    b: &dyn LineChainBase,
    clearance: i32,
    actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    mtv: Option<&mut Vector2I>,
) -> bool {
    let mut closest_dist = i32::MAX;
    let mut closest_mtv_dist = i32::MAX;
    let mut nearest = Vector2I::default();
    let mut closest_mtv_seg: i32 = -1;

    let want_actual = actual.is_some();
    let want_location = location.is_some();

    if b.is_closed_chain() && b.point_inside(a.get_center(), 0, false) {
        nearest = a.get_center();
        closest_dist = 0;

        if mtv.is_some() {
            for s in 0..b.get_segment_count() {
                let dist = b.get_segment(s as i32).distance(a.get_center());

                if dist < closest_mtv_dist {
                    closest_mtv_dist = dist;
                    closest_mtv_seg = s as i32;
                }
            }
        }
    } else {
        for s in 0..b.get_segment_count() {
            let mut collision_dist = 0;
            let mut pn = Vector2I::default();

            if Shape::collide_seg(
                a,
                &b.get_segment(s as i32),
                clearance,
                if want_actual || want_location {
                    Some(&mut collision_dist)
                } else {
                    None
                },
                if want_location { Some(&mut pn) } else { None },
            ) {
                if collision_dist < closest_dist {
                    nearest = pn;
                    closest_dist = collision_dist;
                }

                if closest_dist == 0 {
                    break;
                }

                // If we're not looking for aActual then any collision will do
                if !want_actual {
                    break;
                }
            }
        }
    }

    if closest_dist == 0 || closest_dist < clearance {
        if let Some(loc) = location {
            *loc = nearest;
        }

        if let Some(act) = actual {
            *act = closest_dist;
        }

        if let Some(mtv_out) = mtv {
            let mut cmoved = *a;
            let mut f_total = Vector2I::new(0, 0);

            let mut f = Vector2I::new(0, 0);

            if closest_mtv_seg >= 0 {
                let cs = b.get_segment(closest_mtv_seg);
                let np = cs.nearest_point(a.get_center());
                f = (np - a.get_center()) + (np - a.get_center()).resize(a.get_radius());
            }

            cmoved.set_center(cmoved.get_center() + f);
            f_total += f;

            for s in 0..b.get_segment_count() {
                f = pushout_force(&cmoved, &b.get_segment(s as i32), clearance);
                cmoved.set_center(cmoved.get_center() + f);
                f_total += f;
            }

            *mtv_out = f_total;
        }

        return true;
    }

    false
}

/// `Collide( SHAPE_CIRCLE, SHAPE_SEGMENT, ... )`
fn collide_circle_segment(
    a: &ShapeCircle,
    seg: &ShapeSegment,
    clearance: i32,
    mut actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    mtv: Option<&mut Vector2I>,
) -> bool {
    if Shape::collide_seg(
        a,
        seg.get_seg(),
        clearance + seg.get_width() / 2,
        actual.as_deref_mut(),
        location,
    ) {
        if let Some(mtv_out) = mtv {
            *mtv_out = -pushout_force(a, seg.get_seg(), clearance + seg.get_width() / 2);
        }

        if let Some(act) = actual {
            *act = 0.max(*act - seg.get_width() / 2);
        }

        return true;
    }

    false
}

/// `Collide( SHAPE_LINE_CHAIN_BASE, SHAPE_LINE_CHAIN_BASE, ... )`
/// Vertex bbox of a shape whose collision geometry is exactly its vertices'
/// segments (simple polygons, line chains, rectangles); `None` for anything
/// else, which disables the triangle pre-filter for it.
fn polygonal_bbox(shape: &ShapeRef) -> Option<(i64, i64, i64, i64)> {
    match shape {
        ShapeRef::Simple(s) => chain_point_bbox(*s),
        ShapeRef::LineChain(c) => chain_point_bbox(*c),
        ShapeRef::Rect(r) => {
            let b = r.bbox(0);
            Some((b.get_left() as i64, b.get_top() as i64, b.get_right() as i64, b.get_bottom() as i64))
        }
        _ => None,
    }
}

/// `(min_x, min_y, max_x, max_y)` over a chain's vertices, `None` if empty.
fn chain_point_bbox(c: &dyn LineChainBase) -> Option<(i64, i64, i64, i64)> {
    let n = c.get_point_count();
    if n == 0 {
        return None;
    }
    let p0 = c.get_point(0);
    let mut bb = (p0.x as i64, p0.y as i64, p0.x as i64, p0.y as i64);
    for i in 1..n {
        let p = c.get_point(i as i32);
        bb.0 = bb.0.min(p.x as i64);
        bb.1 = bb.1.min(p.y as i64);
        bb.2 = bb.2.max(p.x as i64);
        bb.3 = bb.3.max(p.y as i64);
    }
    Some(bb)
}

fn collide_chain_base_chain_base(
    a: &dyn LineChainBase,
    b: &dyn LineChainBase,
    clearance: i32,
    actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    _mtv: Option<&mut Vector2I>,
) -> bool {
    // Exact early-out (perf only, not in the C++): every segment and every
    // vertex lies inside its chain's point bbox, so if the two boxes are at
    // least `clearance` apart along an axis (and not touching), no segment pair
    // can collide and neither chain can contain the other's first point —
    // the C++ result would be `false` with nothing written. DRC candidates
    // come from an R-tree query at the board's WORST-case clearance, so most
    // pairs fail this test at their own (smaller) clearance; skipping the
    // O(n·m) segment loop for them is what keeps rule-heavy boards tractable.
    if let (Some(ba), Some(bb)) = (chain_point_bbox(a), chain_point_bbox(b)) {
        let gap_x = (bb.0 - ba.2).max(ba.0 - bb.2);
        let gap_y = (bb.1 - ba.3).max(ba.1 - bb.3);
        let gap = gap_x.max(gap_y);
        if gap > 0 && gap >= clearance as i64 {
            return false;
        }
    }

    let mut closest_dist = i32::MAX;
    let mut nearest = Vector2I::default();

    let want_actual = actual.is_some();
    let want_location = location.is_some();

    if b.is_closed_chain() && a.get_point_count() > 0 && b.point_inside(a.get_point(0), 0, false)
    {
        closest_dist = 0;
        nearest = a.get_point(0);
    } else if a.is_closed_chain()
        && b.get_point_count() > 0
        && a.point_inside(b.get_point(0), 0, false)
    {
        closest_dist = 0;
        nearest = b.get_point(0);
    } else {
        let mut a_segs: Vec<Seg> = Vec::new();
        let mut b_segs: Vec<Seg> = Vec::new();

        for ii in 0..a.get_segment_count() {
            let skip = match a.as_line_chain() {
                Some(chain) => chain.is_arc_segment(ii as i32),
                None => false,
            };

            if !skip {
                a_segs.push(a.get_segment(ii as i32));
            }
        }

        for ii in 0..b.get_segment_count() {
            let skip = match b.as_line_chain() {
                Some(chain) => chain.is_arc_segment(ii as i32),
                None => false,
            };

            if !skip {
                b_segs.push(b.get_segment(ii as i32));
            }
        }

        let seg_sort = |x: &Seg, y: &Seg| (x.a.x, x.a.y).cmp(&(y.a.x, y.a.y));

        a_segs.sort_by(seg_sort);
        b_segs.sort_by(seg_sort);

        'outer: for a_seg in &a_segs {
            for b_seg in &b_segs {
                let mut dist = 0;

                if a_seg.collide(
                    b_seg,
                    clearance,
                    if want_actual || want_location {
                        Some(&mut dist)
                    } else {
                        None
                    },
                ) {
                    if dist < closest_dist {
                        nearest = a_seg.nearest_point_seg(b_seg);
                        closest_dist = dist;
                    }

                    if closest_dist == 0 {
                        break 'outer;
                    }

                    // NOTE(kicad parity): the C++ `break` only exits the inner
                    // loop here; we mirror that.
                    if !want_actual {
                        break;
                    }
                }
            }
        }
    }

    if (!want_actual && !want_location) || closest_dist > 0 {
        // Collide the arcs of either chain against the other shape as a whole
        let chains = [a.as_line_chain(), b.as_line_chain()];

        for (ii, chain_opt) in chains.iter().enumerate() {
            let chain = match chain_opt {
                Some(c) => *c,
                None => continue,
            };

            let other: &dyn LineChainBase = if ii == 0 { b } else { a };

            for jj in 0..chain.arc_count() {
                let arc = chain.arc(jj);

                if collide_arc_chain_base_dispatch(arc, other, clearance, None, None) {
                    return true;
                }
            }
        }
    }

    if closest_dist == 0 || closest_dist < clearance {
        if let Some(loc) = location {
            *loc = nearest;
        }

        if let Some(act) = actual {
            *act = closest_dist;
        }

        return true;
    }

    false
}

/// Helper: arc vs generic chain-base, choosing the arc-aware chain overload when
/// the other shape is a real `SHAPE_LINE_CHAIN` (mirrors `arc.Collide( SHAPE* )`).
fn collide_arc_chain_base_dispatch(
    arc: &ShapeArc,
    other: &dyn LineChainBase,
    clearance: i32,
    actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
) -> bool {
    match other.as_line_chain() {
        Some(chain) => collide_arc_chain(arc, chain, clearance, actual, location, None),
        None => collide_arc_chain_base(arc, other, clearance, actual, location, None),
    }
}

/// `Collide( SHAPE_RECT, SHAPE_LINE_CHAIN_BASE, ... )`
fn collide_rect_chain_base(
    a: &ShapeRect,
    b: &dyn LineChainBase,
    clearance: i32,
    actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    mtv: Option<&mut Vector2I>,
) -> bool {
    if a.get_radius() > 0 {
        let outline = a.outline();
        return collide_chain_base_chain_base(&outline, b, clearance, actual, location, mtv);
    }

    let mut closest_dist = i32::MAX;
    let mut nearest = Vector2I::default();

    let want_actual = actual.is_some();
    let want_location = location.is_some();

    let centre = a.bbox(0).centre();

    if b.is_closed_chain() && b.point_inside(centre, 0, false) {
        nearest = centre;
        closest_dist = 0;
    } else {
        for s in 0..b.get_segment_count() {
            let mut collision_dist = 0;
            let mut pn = Vector2I::default();

            if a.collide_seg(
                &b.get_segment(s as i32),
                clearance,
                if want_actual || want_location {
                    Some(&mut collision_dist)
                } else {
                    None
                },
                if want_location { Some(&mut pn) } else { None },
            ) {
                if collision_dist < closest_dist {
                    nearest = pn;
                    closest_dist = collision_dist;
                }

                if closest_dist == 0 {
                    break;
                }

                if !want_actual {
                    break;
                }
            }
        }
    }

    if closest_dist == 0 || closest_dist < clearance {
        if let Some(loc) = location {
            *loc = nearest;
        }

        if let Some(act) = actual {
            *act = closest_dist;
        }

        return true;
    }

    false
}

/// `Collide( SHAPE_SEGMENT, SHAPE_SEGMENT, ... )`
fn collide_segment_segment(
    a: &ShapeSegment,
    b: &ShapeSegment,
    clearance: i32,
    mut actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    _mtv: Option<&mut Vector2I>,
) -> bool {
    let rv = a.collide_seg(
        b.get_seg(),
        clearance + b.get_width() / 2,
        actual.as_deref_mut(),
        location,
    );

    if rv {
        if let Some(act) = actual {
            *act = 0.max(*act - b.get_width() / 2);
        }
    }

    rv
}

/// `Collide( SHAPE_LINE_CHAIN_BASE, SHAPE_SEGMENT, ... )`
fn collide_chain_base_segment(
    a: &dyn LineChainBase,
    b: &ShapeSegment,
    clearance: i32,
    mut actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    _mtv: Option<&mut Vector2I>,
) -> bool {
    // SHAPE_LINE_CHAIN has an arc-aware Collide( SEG ) override
    let rv = match a.as_line_chain() {
        Some(chain) => chain.collide_seg(
            b.get_seg(),
            clearance + b.get_width() / 2,
            actual.as_deref_mut(),
            location,
        ),
        None => a.collide_seg_base(
            b.get_seg(),
            clearance + b.get_width() / 2,
            actual.as_deref_mut(),
            location,
        ),
    };

    if rv {
        if let Some(act) = actual {
            *act = 0.max(*act - b.get_width() / 2);
        }
    }

    rv
}

/// `Collide( SHAPE_RECT, SHAPE_SEGMENT, ... )`
fn collide_rect_segment(
    a: &ShapeRect,
    b: &ShapeSegment,
    clearance: i32,
    mut actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    mtv: Option<&mut Vector2I>,
) -> bool {
    if a.get_radius() > 0 {
        let outline = a.outline();
        return collide_chain_base_segment(&outline, b, clearance, actual, location, mtv);
    }

    let rv = a.collide_seg(
        b.get_seg(),
        clearance + b.get_width() / 2,
        actual.as_deref_mut(),
        location,
    );

    if rv {
        if let Some(act) = actual {
            *act = 0.max(*act - b.get_width() / 2);
        }
    }

    rv
}

/// `Collide( SHAPE_RECT, SHAPE_RECT, ... )`
fn collide_rect_rect(
    a: &ShapeRect,
    b: &ShapeRect,
    clearance: i32,
    actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    mtv: Option<&mut Vector2I>,
) -> bool {
    if clearance != 0
        || actual.is_some()
        || location.is_some()
        || mtv.is_some()
        || a.get_radius() > 0
        || b.get_radius() > 0
    {
        let oa = a.outline();
        let ob = b.outline();
        collide_chain_base_chain_base(&oa, &ob, clearance, actual, location, mtv)
    } else {
        let bboxa = a.bbox(0);
        let bboxb = b.bbox(0);

        bboxa.intersects(&bboxb)
    }
}

/// `Collide( SHAPE_ARC, SHAPE_CIRCLE, ... )`
fn collide_arc_circle(
    a: &ShapeArc,
    b: &ShapeCircle,
    clearance: i32,
    actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    mtv: Option<&mut Vector2I>,
) -> bool {
    if a.is_effective_line() {
        let tmp = ShapeSegment::new(a.get_p0(), a.get_p1(), a.get_width());
        let mut mtv = mtv;
        let retval =
            collide_circle_segment(b, &tmp, clearance, actual, location, mtv.as_deref_mut());

        if retval {
            if let Some(mtv_out) = mtv {
                // already filled by collide_circle_segment; negate
                *mtv_out = -*mtv_out;
            }
        }

        return retval;
    }

    let (pt_a, pt_b, dist_sq) = a.nearest_points_circle(b);

    if dist_sq == 0 || dist_sq < Seg::square(clearance) {
        if let Some(loc) = location {
            *loc = (pt_a + pt_b) / 2.0;
        }

        if let Some(act) = actual {
            *act = 0.max(kiround_i32((dist_sq as f64).sqrt()));
        }

        if let Some(mtv_out) = mtv {
            let delta = pt_b - pt_a;
            *mtv_out = delta.resize((clearance as f64 - (dist_sq as f64).sqrt() + 3.0) as i32);
        }

        return true;
    }

    false
}

/// `Collide( SHAPE_ARC, SHAPE_LINE_CHAIN, ... )`
fn collide_arc_chain(
    a: &ShapeArc,
    b: &ShapeLineChain,
    clearance: i32,
    actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    _mtv: Option<&mut Vector2I>,
) -> bool {
    let mut closest_dist = i32::MAX;
    let mut nearest = Vector2I::default();

    let want_actual = actual.is_some();
    let want_location = location.is_some();

    if b.is_closed() && b.point_inside_chain(a.get_p0(), 0, false) {
        closest_dist = 0;
        nearest = a.get_p0();
    } else {
        let mut collision_dist = 0;
        let mut pn = Vector2I::default();

        for i in 0..b.segment_count() {
            // ignore arcs - we will collide these separately
            if b.is_arc_segment(i) {
                continue;
            }

            if a.collide_seg(
                &b.csegment(i),
                clearance,
                if want_actual || want_location {
                    Some(&mut collision_dist)
                } else {
                    None
                },
                if want_location { Some(&mut pn) } else { None },
            ) {
                if collision_dist < closest_dist {
                    nearest = pn;
                    closest_dist = collision_dist;
                }

                if closest_dist == 0 {
                    break;
                }

                if !want_actual {
                    break;
                }
            }
        }

        for i in 0..b.arc_count() {
            let arc = b.arc(i);

            if collide_arc_arc(
                a,
                arc,
                clearance,
                if want_actual || want_location {
                    Some(&mut collision_dist)
                } else {
                    None
                },
                if want_location { Some(&mut pn) } else { None },
                None,
            ) {
                if collision_dist < closest_dist {
                    nearest = pn;
                    closest_dist = collision_dist;
                }

                if closest_dist == 0 {
                    break;
                }

                if !want_actual {
                    break;
                }
            }
        }
    }

    if closest_dist == 0 || closest_dist < clearance {
        if let Some(loc) = location {
            *loc = nearest;
        }

        if let Some(act) = actual {
            *act = closest_dist;
        }

        return true;
    }

    false
}

/// `Collide( SHAPE_ARC, SHAPE_RECT, ... )`
fn collide_arc_rect(
    a: &ShapeArc,
    b: &ShapeRect,
    clearance: i32,
    actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    mtv: Option<&mut Vector2I>,
) -> bool {
    if b.get_radius() > 0 {
        let outline = b.outline();
        return collide_arc_chain(a, &outline, clearance, actual, location, mtv);
    }

    if a.is_effective_line() {
        let tmp = ShapeSegment::new(a.get_p0(), a.get_p1(), a.get_width());
        let mut mtv = mtv;
        let retval =
            collide_rect_segment(b, &tmp, clearance, actual, location, mtv.as_deref_mut());

        if retval {
            if let Some(mtv_out) = mtv {
                *mtv_out = -*mtv_out;
            }
        }

        return retval;
    }

    // SHAPE_ARC::NearestPoints( SHAPE_RECT ): nearest points between the rect
    // outline (4 segments) and the arc.
    let outline = b.outline();
    let mut dist_sq = i64::MAX;
    let mut pt_a = Vector2I::default();
    let mut pt_b = Vector2I::default();

    for i in 0..outline.segment_count() {
        let (ta, tb, d) = a.nearest_points_seg(&outline.csegment(i));

        if d < dist_sq {
            dist_sq = d;
            pt_a = ta;
            pt_b = tb;
        }
    }

    if dist_sq == 0 || dist_sq < Seg::square(clearance) {
        if let Some(loc) = location {
            *loc = (pt_a + pt_b) / 2.0;
        }

        if let Some(act) = actual {
            *act = 0.max(kiround_i32((dist_sq as f64).sqrt()));
        }

        if let Some(mtv_out) = mtv {
            let delta = pt_b - pt_a;
            *mtv_out = delta.resize((clearance as f64 - (dist_sq as f64).sqrt() + 3.0) as i32);
        }

        return true;
    }

    false
}

/// `Collide( SHAPE_ARC, SHAPE_SEGMENT, ... )`
fn collide_arc_segment(
    a: &ShapeArc,
    b: &ShapeSegment,
    clearance: i32,
    mut actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    mtv: Option<&mut Vector2I>,
) -> bool {
    // If the arc radius is too large, it is effectively a line segment
    if a.is_effective_line() {
        let tmp = ShapeSegment::new(a.get_p0(), a.get_p1(), a.get_width());
        return collide_segment_segment(&tmp, b, clearance, actual, location, mtv);
    }

    let rv = a.collide_seg(
        b.get_seg(),
        clearance + b.get_width() / 2,
        actual.as_deref_mut(),
        location,
    );

    if rv {
        if let Some(act) = actual {
            *act = 0.max(*act - b.get_width() / 2);
        }
    }

    rv
}

/// `Collide( SHAPE_ARC, SHAPE_LINE_CHAIN_BASE, ... )`
fn collide_arc_chain_base(
    a: &ShapeArc,
    b: &dyn LineChainBase,
    clearance: i32,
    actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    mtv: Option<&mut Vector2I>,
) -> bool {
    // If the arc radius is too large, it is effectively a line segment
    if a.is_effective_line() {
        let tmp = ShapeSegment::new(a.get_p0(), a.get_p1(), a.get_width());
        return collide_chain_base_segment(b, &tmp, clearance, actual, location, mtv);
    }

    let mut closest_dist = i32::MAX;
    let mut nearest = Vector2I::default();

    let want_actual = actual.is_some();
    let want_location = location.is_some();

    if b.is_closed_chain() && b.point_inside(a.get_p0(), 0, false) {
        closest_dist = 0;
        nearest = a.get_p0();
    } else {
        for i in 0..b.get_segment_count() {
            let mut collision_dist = 0;
            let mut pn = Vector2I::default();

            if a.collide_seg(
                &b.get_segment(i as i32),
                clearance,
                if want_actual || want_location {
                    Some(&mut collision_dist)
                } else {
                    None
                },
                if want_location { Some(&mut pn) } else { None },
            ) {
                if collision_dist < closest_dist {
                    nearest = pn;
                    closest_dist = collision_dist;
                }

                if closest_dist == 0 {
                    break;
                }

                if !want_actual {
                    break;
                }
            }
        }
    }

    if closest_dist == 0 || closest_dist < clearance {
        if let Some(loc) = location {
            *loc = nearest;
        }

        if let Some(act) = actual {
            *act = closest_dist;
        }

        return true;
    }

    false
}

/// `Collide( SHAPE_ARC, SHAPE_ARC, ... )`
fn collide_arc_arc(
    a: &ShapeArc,
    b: &ShapeArc,
    clearance: i32,
    actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    mtv: Option<&mut Vector2I>,
) -> bool {
    if a.is_effective_line() {
        let tmp = ShapeSegment::new(a.get_p0(), a.get_p1(), a.get_width());
        let mut mtv = mtv;
        let retval =
            collide_arc_segment(b, &tmp, clearance, actual, location, mtv.as_deref_mut());

        if retval {
            if let Some(mtv_out) = mtv {
                *mtv_out = -*mtv_out;
            }
        }

        return retval;
    }

    if b.is_effective_line() {
        let tmp = ShapeSegment::new(b.get_p0(), b.get_p1(), b.get_width());
        return collide_arc_segment(a, &tmp, clearance, actual, location, mtv);
    }

    let (pt_a, pt_b, dist_sq) = a.nearest_points_arc(b);

    if dist_sq == 0 || dist_sq < Seg::square(clearance) {
        if let Some(loc) = location {
            *loc = (pt_a + pt_b) / 2.0;
        }

        if let Some(act) = actual {
            *act = 0.max(kiround_i32((dist_sq as f64).sqrt()));
        }

        if let Some(mtv_out) = mtv {
            let delta = pt_b - pt_a;
            *mtv_out = delta.resize((clearance as f64 - (dist_sq as f64).sqrt() + 3.0) as i32);
        }

        return true;
    }

    false
}

// ----------------------------------------------------------------------
// SHAPE_POLY_SET dispatch (SHAPE_POLY_SET::Collide( const SHAPE* ))
// ----------------------------------------------------------------------

/// `SHAPE_POLY_SET::Collide( const SHAPE*, ... )`
pub fn collide_polyset_shape(
    polyset: &ShapePolySet,
    shape: &ShapeRef,
    clearance: i32,
    mut actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
) -> bool {
    // A couple of simple cases are worth trying before we fall back on
    // triangulation.
    if let ShapeRef::Segment(segment) = shape {
        let extra = segment.get_width() / 2;

        if polyset.collide_seg(
            segment.get_seg(),
            clearance + extra,
            actual.as_deref_mut(),
            location,
        ) {
            if let Some(act) = actual {
                *act = 0.max(*act - extra);
            }

            return true;
        }

        return false;
    }

    if let ShapeRef::Circle(circle) = shape {
        let extra = circle.get_radius();

        if polyset.collide_point(
            circle.get_center(),
            clearance + extra,
            actual.as_deref_mut(),
            location,
        ) {
            if let Some(act) = actual {
                *act = 0.max(*act - extra);
            }

            return true;
        }

        return false;
    }

    // Triangulation fallback.  The C++ caches via CacheTriangulation() (a
    // const_cast); here we use the cached triangulation when valid, otherwise
    // compute a temporary one (NOTE: perf-only deviation, results identical).
    let use_cached = polyset.is_triangulation_up_to_date();
    let temp: Vec<crate::shape_poly_set::TriangulatedPolygon> = if use_cached {
        Vec::new()
    } else {
        polyset.build_triangulation(false).0
    };

    let mut best_actual = i32::MAX;
    let mut best_location = Vector2I::default();

    let want_detail = actual.is_some() || location.is_some();

    // Exact triangle pre-filter (perf only): a triangle whose bbox is at least
    // `clearance` away from the shape's bbox along an axis cannot collide.
    // KiCad's DRC reaches the same triangles through the zone R-tree
    // (`m_CopperZoneRTreeCache`); without it every pad tested against a pour
    // walked the whole fill's triangulation.
    let shape_bbox = polygonal_bbox(shape);
    let out_of_reach = |tri: &TriRef| -> bool {
        let Some((x0, y0, x1, y1)) = shape_bbox else { return false };
        let tx0 = tri.a.x.min(tri.b.x).min(tri.c.x) as i64;
        let ty0 = tri.a.y.min(tri.b.y).min(tri.c.y) as i64;
        let tx1 = tri.a.x.max(tri.b.x).max(tri.c.x) as i64;
        let ty1 = tri.a.y.max(tri.b.y).max(tri.c.y) as i64;
        let gap = (tx0 - x1).max(x0 - tx1).max(ty0 - y1).max(y0 - ty1);
        gap > 0 && gap >= clearance as i64
    };

    let mut check_tri = |tri: TriRef| -> Option<bool> {
        if out_of_reach(&tri) {
            return None;
        }
        if want_detail {
            let mut tri_actual = 0;
            let mut tri_location = Vector2I::default();

            if collide_shapes(
                shape,
                &ShapeRef::Triangle(&tri),
                clearance,
                Some(&mut tri_actual),
                Some(&mut tri_location),
                None,
            ) && tri_actual < best_actual
            {
                best_actual = tri_actual;
                best_location = tri_location;
            }

            None
        } else {
            // A much faster version of above
            if collide_shapes(shape, &ShapeRef::Triangle(&tri), clearance, None, None, None) {
                Some(true)
            } else {
                None
            }
        }
    };

    if use_cached {
        for i in 0..polyset.triangulated_poly_count() {
            let tpoly = polyset.triangulated_polygon(i);

            for t in 0..tpoly.get_triangle_count() {
                if let Some(result) = check_tri(tpoly.triangle(t)) {
                    return result;
                }
            }
        }
    } else {
        for tpoly in &temp {
            for t in 0..tpoly.get_triangle_count() {
                if let Some(result) = check_tri(tpoly.triangle(t)) {
                    return result;
                }
            }
        }
    }

    if best_actual < i32::MAX {
        if let Some(act) = actual {
            *act = 0.max(best_actual);
        }

        if let Some(loc) = location {
            *loc = best_location;
        }

        return true;
    }

    false
}

// ----------------------------------------------------------------------
// Top-level dispatch (collideSingleShapes / collideShapes)
// ----------------------------------------------------------------------

fn collide_single_shapes(
    a: &ShapeRef,
    b: &ShapeRef,
    clearance: i32,
    actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    mtv: Option<&mut Vector2I>,
) -> bool {
    if let ShapeRef::PolySet(poly_set_a) = a {
        return collide_polyset_shape(poly_set_a, b, clearance, actual, location);
    } else if let ShapeRef::PolySet(poly_set_b) = b {
        return collide_polyset_shape(poly_set_b, a, clearance, actual, location);
    }

    // Reversed dispatch helper: negate the MTV afterwards.
    macro_rules! reversed {
        ($f:expr) => {{
            let mut local_mtv = Vector2I::default();
            let want_mtv = mtv.is_some();
            let rv = $f(
                clearance,
                actual,
                location,
                if want_mtv { Some(&mut local_mtv) } else { None },
            );

            if rv {
                if let Some(mtv_out) = mtv {
                    *mtv_out = -local_mtv;
                }
            }

            rv
        }};
    }

    match (a, b) {
        (ShapeRef::Null, _) | (_, ShapeRef::Null) => false,

        // ---- RECT as A
        (ShapeRef::Rect(ra), ShapeRef::Rect(rb)) => {
            collide_rect_rect(ra, rb, clearance, actual, location, mtv)
        }
        (ShapeRef::Rect(ra), ShapeRef::Circle(cb)) => {
            collide_rect_circle(ra, cb, clearance, actual, location, mtv)
        }
        (ShapeRef::Rect(ra), ShapeRef::LineChain(cb)) => {
            collide_rect_chain_base(ra, *cb, clearance, actual, location, mtv)
        }
        (ShapeRef::Rect(ra), ShapeRef::Segment(sb)) => {
            collide_rect_segment(ra, sb, clearance, actual, location, mtv)
        }
        (ShapeRef::Rect(ra), ShapeRef::Simple(pb)) => {
            collide_rect_chain_base(ra, *pb, clearance, actual, location, mtv)
        }
        (ShapeRef::Rect(ra), ShapeRef::Triangle(tb)) => {
            collide_rect_chain_base(ra, *tb, clearance, actual, location, mtv)
        }
        (ShapeRef::Rect(ra), ShapeRef::Arc(ab)) => {
            reversed!(|cl, act, loc, m| collide_arc_rect(ab, ra, cl, act, loc, m))
        }

        // ---- CIRCLE as A
        (ShapeRef::Circle(ca), ShapeRef::Rect(rb)) => {
            reversed!(|cl, act, loc, m| collide_rect_circle(rb, ca, cl, act, loc, m))
        }
        (ShapeRef::Circle(ca), ShapeRef::Circle(cb)) => {
            collide_circle_circle(ca, cb, clearance, actual, location, mtv)
        }
        (ShapeRef::Circle(ca), ShapeRef::LineChain(cb)) => {
            collide_circle_chain_base(ca, *cb, clearance, actual, location, mtv)
        }
        (ShapeRef::Circle(ca), ShapeRef::Segment(sb)) => {
            collide_circle_segment(ca, sb, clearance, actual, location, mtv)
        }
        (ShapeRef::Circle(ca), ShapeRef::Simple(pb)) => {
            collide_circle_chain_base(ca, *pb, clearance, actual, location, mtv)
        }
        (ShapeRef::Circle(ca), ShapeRef::Triangle(tb)) => {
            collide_circle_chain_base(ca, *tb, clearance, actual, location, mtv)
        }
        (ShapeRef::Circle(ca), ShapeRef::Arc(ab)) => {
            reversed!(|cl, act, loc, m| collide_arc_circle(ab, ca, cl, act, loc, m))
        }

        // ---- LINE CHAIN as A
        (ShapeRef::LineChain(ca), ShapeRef::Rect(rb)) => {
            collide_rect_chain_base(rb, *ca, clearance, actual, location, mtv)
        }
        (ShapeRef::LineChain(ca), ShapeRef::Circle(cb)) => {
            collide_circle_chain_base(cb, *ca, clearance, actual, location, mtv)
        }
        (ShapeRef::LineChain(ca), ShapeRef::LineChain(cb)) => {
            collide_chain_base_chain_base(*ca, *cb, clearance, actual, location, mtv)
        }
        (ShapeRef::LineChain(ca), ShapeRef::Segment(sb)) => {
            collide_chain_base_segment(*ca, sb, clearance, actual, location, mtv)
        }
        (ShapeRef::LineChain(ca), ShapeRef::Simple(pb)) => {
            collide_chain_base_chain_base(*ca, *pb, clearance, actual, location, mtv)
        }
        (ShapeRef::LineChain(ca), ShapeRef::Triangle(tb)) => {
            collide_chain_base_chain_base(*ca, *tb, clearance, actual, location, mtv)
        }
        (ShapeRef::LineChain(ca), ShapeRef::Arc(ab)) => {
            reversed!(|cl, act, loc, m| collide_arc_chain(ab, ca, cl, act, loc, m))
        }

        // ---- SEGMENT as A
        (ShapeRef::Segment(sa), ShapeRef::Rect(rb)) => {
            collide_rect_segment(rb, sa, clearance, actual, location, mtv)
        }
        (ShapeRef::Segment(sa), ShapeRef::Circle(cb)) => {
            reversed!(|cl, act, loc, m| collide_circle_segment(cb, sa, cl, act, loc, m))
        }
        (ShapeRef::Segment(sa), ShapeRef::LineChain(cb)) => {
            collide_chain_base_segment(*cb, sa, clearance, actual, location, mtv)
        }
        (ShapeRef::Segment(sa), ShapeRef::Segment(sb)) => {
            collide_segment_segment(sa, sb, clearance, actual, location, mtv)
        }
        (ShapeRef::Segment(sa), ShapeRef::Simple(pb)) => {
            collide_chain_base_segment(*pb, sa, clearance, actual, location, mtv)
        }
        (ShapeRef::Segment(sa), ShapeRef::Triangle(tb)) => {
            collide_chain_base_segment(*tb, sa, clearance, actual, location, mtv)
        }
        (ShapeRef::Segment(sa), ShapeRef::Arc(ab)) => {
            reversed!(|cl, act, loc, m| collide_arc_segment(ab, sa, cl, act, loc, m))
        }

        // ---- SIMPLE / TRIANGLE as A
        (ShapeRef::Simple(_) | ShapeRef::Triangle(_), _) => {
            let pa = a.as_chain_base().unwrap();

            match b {
                ShapeRef::Rect(rb) => {
                    collide_rect_chain_base(rb, pa, clearance, actual, location, mtv)
                }
                ShapeRef::Circle(cb) => {
                    collide_circle_chain_base(cb, pa, clearance, actual, location, mtv)
                }
                ShapeRef::LineChain(cb) => {
                    collide_chain_base_chain_base(*cb, pa, clearance, actual, location, mtv)
                }
                ShapeRef::Segment(sb) => {
                    collide_chain_base_segment(pa, sb, clearance, actual, location, mtv)
                }
                ShapeRef::Simple(pb) => {
                    collide_chain_base_chain_base(pa, *pb, clearance, actual, location, mtv)
                }
                ShapeRef::Triangle(tb) => {
                    collide_chain_base_chain_base(pa, *tb, clearance, actual, location, mtv)
                }
                ShapeRef::Arc(ab) => {
                    reversed!(|cl, act, loc, m| collide_arc_chain_base(ab, pa, cl, act, loc, m))
                }
                _ => false,
            }
        }

        // ---- ARC as A
        (ShapeRef::Arc(aa), ShapeRef::Rect(rb)) => {
            collide_arc_rect(aa, rb, clearance, actual, location, mtv)
        }
        (ShapeRef::Arc(aa), ShapeRef::Circle(cb)) => {
            collide_arc_circle(aa, cb, clearance, actual, location, mtv)
        }
        (ShapeRef::Arc(aa), ShapeRef::LineChain(cb)) => {
            collide_arc_chain(aa, cb, clearance, actual, location, mtv)
        }
        (ShapeRef::Arc(aa), ShapeRef::Segment(sb)) => {
            collide_arc_segment(aa, sb, clearance, actual, location, mtv)
        }
        (ShapeRef::Arc(aa), ShapeRef::Simple(pb)) => {
            collide_arc_chain_base(aa, *pb, clearance, actual, location, mtv)
        }
        (ShapeRef::Arc(aa), ShapeRef::Triangle(tb)) => {
            collide_arc_chain_base(aa, *tb, clearance, actual, location, mtv)
        }
        (ShapeRef::Arc(aa), ShapeRef::Arc(ab)) => {
            collide_arc_arc(aa, ab, clearance, actual, location, mtv)
        }

        _ => false,
    }
}

/// `collideShapes`: the public entry point, with `SHAPE_COMPOUND` handling.
pub fn collide_shapes(
    a: &ShapeRef,
    b: &ShapeRef,
    clearance: i32,
    actual: Option<&mut i32>,
    location: Option<&mut Vector2I>,
    mtv: Option<&mut Vector2I>,
) -> bool {
    let mut current_actual = i32::MAX;
    let mut current_location = Vector2I::default();
    let mut current_mtv = Vector2I::new(0, 0);
    let mut colliding = false;

    let want_actual = actual.is_some();
    let want_location = location.is_some();
    let want_mtv = mtv.is_some();

    let can_exit = |colliding: bool, current_actual: i32| -> bool {
        if !colliding {
            return false;
        }

        if want_actual && current_actual > 0 {
            return false;
        }

        if want_mtv {
            return false;
        }

        true
    };

    let collide_compound_subshapes = |elem_a: &ShapeRef,
                                          elem_b: &ShapeRef,
                                          current_actual: &mut i32,
                                          current_location: &mut Vector2I,
                                          current_mtv: &mut Vector2I|
     -> bool {
        let mut sub_actual = 0;
        let mut sub_location = Vector2I::default();
        let mut sub_mtv = Vector2I::default();

        if collide_single_shapes(
            elem_a,
            elem_b,
            clearance,
            if want_actual || want_location {
                Some(&mut sub_actual)
            } else {
                None
            },
            if want_location {
                Some(&mut sub_location)
            } else {
                None
            },
            if want_mtv { Some(&mut sub_mtv) } else { None },
        ) {
            if sub_actual < *current_actual {
                *current_actual = sub_actual;
                *current_location = sub_location;
            }

            if want_mtv
                && Vector2L::from(sub_mtv).squared_euclidean_norm()
                    > Vector2L::from(*current_mtv).squared_euclidean_norm()
            {
                *current_mtv = sub_mtv;
            }

            return true;
        }

        false
    };

    match (a, b) {
        (ShapeRef::Compound(cmp_a), ShapeRef::Compound(cmp_b)) => {
            'outer: for elem_a in cmp_a.shapes() {
                for elem_b in cmp_b.shapes() {
                    if collide_compound_subshapes(
                        &elem_a.as_shape_ref(),
                        &elem_b.as_shape_ref(),
                        &mut current_actual,
                        &mut current_location,
                        &mut current_mtv,
                    ) {
                        colliding = true;

                        if can_exit(colliding, current_actual) {
                            break 'outer;
                        }
                    }
                }

                if can_exit(colliding, current_actual) {
                    break;
                }
            }
        }
        (ShapeRef::Compound(cmp_a), _) => {
            for elem_a in cmp_a.shapes() {
                if collide_compound_subshapes(
                    &elem_a.as_shape_ref(),
                    b,
                    &mut current_actual,
                    &mut current_location,
                    &mut current_mtv,
                ) {
                    colliding = true;

                    if can_exit(colliding, current_actual) {
                        break;
                    }
                }
            }
        }
        (_, ShapeRef::Compound(cmp_b)) => {
            for elem_b in cmp_b.shapes() {
                if collide_compound_subshapes(
                    a,
                    &elem_b.as_shape_ref(),
                    &mut current_actual,
                    &mut current_location,
                    &mut current_mtv,
                ) {
                    colliding = true;

                    if can_exit(colliding, current_actual) {
                        break;
                    }
                }
            }
        }
        _ => {
            return collide_single_shapes(a, b, clearance, actual, location, mtv);
        }
    }

    if colliding {
        if let Some(loc) = location {
            *loc = current_location;
        }

        if let Some(act) = actual {
            *act = current_actual;
        }

        if let Some(m) = mtv {
            *m = current_mtv;
        }
    }

    colliding
}
