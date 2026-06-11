//! Port of `pcbnew/router/pns_optimizer.{h,cpp}` — the OPTIMIZER and its
//! cost estimator + constraints.
//!
//! The C++ class keeps a pointer-keyed collision cache (`SHAPE_INDEX_LIST`
//! plus `m_cacheTags`) purely as a query accelerator: `checkColliding(ITEM*)`
//! delegates straight to `m_world->CheckColliding`, and `cacheAdd`/
//! `removeCachedSegments`/`ClearCache` only mutate the cache. Since our
//! `World::check_colliding` is already index-backed, the cache is a no-op
//! here and is dropped (the behaviour — "does this candidate path collide?" —
//! is identical). See COVERAGE.md.
//!
//! `ROUTER::GetInstance()->Settings().GetCornerMode()` becomes
//! `World::settings.corner_mode` (the project convention, see the crate doc).

use kicad_math::trigo::{rotate_point, rotate_point_about};
use kicad_math::{
    Box2I, Seg, ShapeLineChain, ShapeRef, Vector2I, ANGLE_0, ANGLE_360, ANGLE_45, ANGLE_90,
};

use crate::direction45::{
    CornerMode, Direction45, ANG_ACUTE, ANG_HALF_FULL, ANG_OBTUSE, ANG_RIGHT, ANG_STRAIGHT,
    ANG_UNDEFINED,
};
use crate::pns_item::{ItemView, Kind, NetHandle, PnsShape};
use crate::pns_line::Line;
use crate::pns_node::{NodeId, World};
use crate::pns_utils::approximate_segment_as_rect;

/// `OPTIMIZER::OptimizationEffort` (the effort/flag bitmask).
pub const MERGE_SEGMENTS: i32 = 0x01;
pub const SMART_PADS: i32 = 0x02;
pub const MERGE_OBTUSE: i32 = 0x04;
pub const FANOUT_CLEANUP: i32 = 0x08;
pub const KEEP_TOPOLOGY: i32 = 0x10;
pub const PRESERVE_VERTEX: i32 = 0x20;
pub const RESTRICT_VERTEX_RANGE: i32 = 0x40;
pub const MERGE_COLINEAR: i32 = 0x80;
pub const RESTRICT_AREA: i32 = 0x100;
pub const LIMIT_CORNER_COUNT: i32 = 0x200;

const ITEM_ANY_T: i32 = crate::pns_item::ANY_T;

// ---------------------------------------------------------------------------
// COST_ESTIMATOR
// ---------------------------------------------------------------------------

/// `PNS::COST_ESTIMATOR`.
#[derive(Clone, Default)]
pub struct CostEstimator {
    length_cost: f64,
    corner_cost: i32,
}

impl CostEstimator {
    pub fn new() -> Self {
        CostEstimator::default()
    }

    /// `COST_ESTIMATOR::CornerCost( const SEG&, const SEG& )`.
    pub fn corner_cost_segs(a: &Seg, b: &Seg) -> i32 {
        let dir_a = Direction45::from_seg(a, false);
        let dir_b = Direction45::from_seg(b, false);

        match dir_a.angle(&dir_b) {
            x if x == ANG_OBTUSE => 10,
            x if x == ANG_STRAIGHT => 5,
            x if x == ANG_ACUTE => 50,
            x if x == ANG_RIGHT => 30,
            x if x == ANG_HALF_FULL => 60,
            _ => 100,
        }
    }

    /// `COST_ESTIMATOR::CornerCost( const SHAPE_LINE_CHAIN& )`.
    pub fn corner_cost_chain(line: &ShapeLineChain) -> i32 {
        let mut total = 0;

        for i in 0..line.segment_count() - 1 {
            total += Self::corner_cost_segs(&line.csegment(i), &line.csegment(i + 1));
        }

        total
    }

    /// `COST_ESTIMATOR::CornerCost( const LINE& )`.
    pub fn corner_cost_line(line: &Line) -> i32 {
        Self::corner_cost_chain(line.cline())
    }

    pub fn add(&mut self, line: &Line) {
        self.length_cost += line.cline().length() as f64;
        self.corner_cost += Self::corner_cost_line(line);
    }

    pub fn remove(&mut self, line: &Line) {
        self.length_cost -= line.cline().length() as f64;
        self.corner_cost -= Self::corner_cost_line(line);
    }

    pub fn replace(&mut self, old_line: &Line, new_line: &Line) {
        self.length_cost -= old_line.cline().length() as f64;
        self.corner_cost -= Self::corner_cost_line(old_line);
        self.length_cost += new_line.cline().length() as f64;
        self.corner_cost += Self::corner_cost_line(new_line);
    }

    pub fn is_better(&self, other: &CostEstimator, length_tol: f64, corner_tol: f64) -> bool {
        if (other.corner_cost as f64) < self.corner_cost as f64
            && other.length_cost < self.length_cost
        {
            true
        } else {
            (other.corner_cost as f64) < self.corner_cost as f64 * corner_tol
                && other.length_cost < self.length_cost * length_tol
        }
    }

    pub fn length_cost(&self) -> f64 {
        self.length_cost
    }

    pub fn corner_cost(&self) -> i32 {
        self.corner_cost
    }
}

// ---------------------------------------------------------------------------
// Constraints
// ---------------------------------------------------------------------------

/// `PNS::OPT_CONSTRAINT` — the constraint trait. `Check` returns true if the
/// proposed `replacement` of the slice `[vertex1, vertex2]` of `current_path`
/// is acceptable.
trait OptConstraint {
    #[allow(clippy::too_many_arguments)]
    fn check(
        &self,
        world: &World,
        node: NodeId,
        vertex1: i32,
        vertex2: i32,
        origin_line: &Line,
        current_path: &ShapeLineChain,
        replacement: &ShapeLineChain,
    ) -> bool;
}

/// `PNS::AREA_CONSTRAINT`.
struct AreaConstraint {
    allowed_area: Box2I,
}

impl OptConstraint for AreaConstraint {
    fn check(
        &self,
        _world: &World,
        _node: NodeId,
        vertex1: i32,
        vertex2: i32,
        _origin_line: &Line,
        current_path: &ShapeLineChain,
        replacement: &ShapeLineChain,
    ) -> bool {
        let p1 = current_path.cpoint(vertex1);
        let p2 = current_path.cpoint(vertex2);

        let p1_in = self.allowed_area.contains(p1);
        let p2_in = self.allowed_area.contains(p2);

        if p1_in && p2_in {
            return true;
        }

        if vertex1 < current_path.point_count() - 1
            && !p1_in
            && p2_in
            && self.allowed_area.contains(current_path.cpoint(vertex1 + 1))
        {
            return replacement
                .csegment(0)
                .angle(&current_path.csegment(vertex1))
                .is_horizontal();
        }

        if p1_in && !p2_in && self.allowed_area.contains(current_path.cpoint(vertex2 - 1)) {
            return replacement
                .csegment(-1)
                .angle(&current_path.csegment(vertex2 - 1))
                .is_horizontal();
        }

        false
    }
}

/// `PNS::PRESERVE_VERTEX_CONSTRAINT`.
struct PreserveVertexConstraint {
    v: Vector2I,
}

impl OptConstraint for PreserveVertexConstraint {
    fn check(
        &self,
        _world: &World,
        _node: NodeId,
        vertex1: i32,
        vertex2: i32,
        _origin_line: &Line,
        current_path: &ShapeLineChain,
        replacement: &ShapeLineChain,
    ) -> bool {
        let mut cv = false;

        for i in vertex1..vertex2 {
            if current_path.csegment(i).squared_distance(self.v) <= 1 {
                cv = true;
                break;
            }
        }

        if !cv {
            return true;
        }

        for i in 0..replacement.segment_count() {
            if replacement.csegment(i).squared_distance(self.v) <= 1 {
                return true;
            }
        }

        false
    }
}

/// `PNS::RESTRICT_VERTEX_RANGE_CONSTRAINT` — C++ body always returns true.
struct RestrictVertexRangeConstraint;

impl OptConstraint for RestrictVertexRangeConstraint {
    fn check(
        &self,
        _world: &World,
        _node: NodeId,
        _vertex1: i32,
        _vertex2: i32,
        _origin_line: &Line,
        _current_path: &ShapeLineChain,
        _replacement: &ShapeLineChain,
    ) -> bool {
        true
    }
}

/// `PNS::CORNER_COUNT_LIMIT_CONSTRAINT`.
struct CornerCountLimitConstraint {
    min_corners: i32,
    angle_mask: i32,
}

impl OptConstraint for CornerCountLimitConstraint {
    fn check(
        &self,
        _world: &World,
        _node: NodeId,
        vertex1: i32,
        vertex2: i32,
        origin_line: &Line,
        current_path: &ShapeLineChain,
        replacement: &ShapeLineChain,
    ) -> bool {
        let mut new_path = Line::with_shape(origin_line, current_path.clone());
        new_path
            .line_mut()
            .replace_chain(vertex1, vertex2, replacement);
        new_path.line_mut().simplify2(false);
        let cc = new_path.count_corners(self.angle_mask);

        if cc >= self.min_corners {
            return true;
        }

        // NOTE(kicad parity): the C++ has a fixme that the max-corner test is
        // disabled, so this also always returns true after the min check.
        true
    }
}

/// `pointInside2` (file-static helper used by KEEP_TOPOLOGY).
fn point_inside2(l: &ShapeLineChain, p: Vector2I) -> bool {
    if !l.is_closed() || l.segment_count() < 3 {
        return false;
    }

    let mut result = 0;
    let cnt = l.point_count();

    let mut ip = l.cpoint(0);

    for i in 1..=cnt {
        let ip_next = if i == cnt { l.cpoint(0) } else { l.cpoint(i) };

        if ip_next.y == p.y
            && ((ip_next.x == p.x) || (ip.y == p.y && ((ip_next.x > p.x) == (ip.x < p.x))))
        {
            return true;
        }

        if (ip.y < p.y) != (ip_next.y < p.y) {
            if ip.x >= p.x {
                if ip_next.x > p.x {
                    result = 1 - result;
                } else {
                    let d = (ip.x - p.x) as f64 * (ip_next.y - p.y) as f64
                        - (ip_next.x - p.x) as f64 * (ip.y - p.y) as f64;

                    if d == 0.0 {
                        return true;
                    }

                    if (d > 0.0) == (ip_next.y > ip.y) {
                        result = 1 - result;
                    }
                }
            } else if ip_next.x > p.x {
                let d = (ip.x - p.x) as f64 * (ip_next.y - p.y) as f64
                    - (ip_next.x - p.x) as f64 * (ip.y - p.y) as f64;

                if d == 0.0 {
                    return true;
                }

                if (d > 0.0) == (ip_next.y > ip.y) {
                    result = 1 - result;
                }
            }
        }

        ip = ip_next;
    }

    result > 0
}

/// `PNS::KEEP_TOPOLOGY_CONSTRAINT`.
struct KeepTopologyConstraint;

impl OptConstraint for KeepTopologyConstraint {
    fn check(
        &self,
        world: &World,
        node: NodeId,
        vertex1: i32,
        vertex2: i32,
        origin_line: &Line,
        _current_path: &ShapeLineChain,
        replacement: &ShapeLineChain,
    ) -> bool {
        let mut enc_poly = origin_line.cline().slice(vertex1, vertex2);

        enc_poly.append_chain(&replacement.reverse());
        enc_poly.set_closed(true);

        let bb = enc_poly.bbox(0);
        let joints = world.query_joints(node, &bb, origin_line.base.layers, Kind::Solid as i32);

        if joints.is_empty() {
            return true;
        }

        for j in &joints {
            if j.net() == origin_line.base.net {
                continue;
            }

            if point_inside2(&enc_poly, j.pos()) {
                let mut false_positive = false;

                for k in 0..enc_poly.point_count() {
                    if enc_poly.cpoint(k) == j.pos() {
                        false_positive = true;
                        break;
                    }
                }

                if !false_positive {
                    return false;
                }
            }
        }

        true
    }
}

// ---------------------------------------------------------------------------
// OPTIMIZER
// ---------------------------------------------------------------------------

type BreakoutList = Vec<ShapeLineChain>;

/// `PNS::OPTIMIZER`.
pub struct Optimizer<'a> {
    world: &'a mut World,
    node: NodeId,
    collision_kind_mask: i32,
    effort_level: i32,
    preserved_vertex: Vector2I,
    restricted_vertex_range: (i32, i32),
    restrict_area: Box2I,
    restrict_area_is_strict: bool,
    constraints: Vec<Box<dyn OptConstraint>>,
}

impl<'a> Optimizer<'a> {
    /// `OPTIMIZER::OPTIMIZER( NODE* )`.
    pub fn new(world: &'a mut World, node: NodeId) -> Self {
        Optimizer {
            world,
            node,
            collision_kind_mask: ITEM_ANY_T,
            effort_level: MERGE_SEGMENTS,
            preserved_vertex: Vector2I::new(0, 0),
            restricted_vertex_range: (-1, -1),
            restrict_area: Box2I::default(),
            restrict_area_is_strict: false,
            constraints: Vec::new(),
        }
    }

    pub fn set_collision_mask(&mut self, mask: i32) {
        self.collision_kind_mask = mask;
    }

    pub fn set_effort_level(&mut self, effort: i32) {
        self.effort_level = effort;
    }

    pub fn set_preserve_vertex(&mut self, v: Vector2I) {
        self.preserved_vertex = v;
        self.effort_level |= PRESERVE_VERTEX;
    }

    pub fn set_restrict_vertex_range(&mut self, start: i32, end: i32) {
        self.restricted_vertex_range = (start, end);
        self.effort_level |= RESTRICT_VERTEX_RANGE;
    }

    pub fn set_restrict_area(&mut self, area: Box2I, strict: bool) {
        self.restrict_area = area;
        self.restrict_area_is_strict = strict;
        self.effort_level |= RESTRICT_AREA;
    }

    fn corner_mode(&self) -> CornerMode {
        self.world.settings.corner_mode
    }

    /// `OPTIMIZER::checkColliding( ITEM* )` — delegates to the world.
    fn check_colliding_line(&self, line: &Line) -> bool {
        self.world
            .check_colliding(
                self.node,
                &crate::pns_node::QueryHead::Line(line),
                self.collision_kind_mask,
            )
            .is_some()
    }

    /// `OPTIMIZER::checkColliding( LINE*, const SHAPE_LINE_CHAIN& )`.
    fn check_colliding_path(&self, line: &Line, opt_path: &ShapeLineChain) -> bool {
        let tmp = Line::with_shape(line, opt_path.clone());
        self.check_colliding_line(&tmp)
    }

    /// `OPTIMIZER::checkConstraints`.
    fn check_constraints(
        &self,
        vertex1: i32,
        vertex2: i32,
        origin_line: &Line,
        current_path: &ShapeLineChain,
        replacement: &ShapeLineChain,
    ) -> bool {
        for c in &self.constraints {
            if !c.check(
                self.world,
                self.node,
                vertex1,
                vertex2,
                origin_line,
                current_path,
                replacement,
            ) {
                return false;
            }
        }

        true
    }

    // ----- mergeObtuse ------------------------------------------------------

    /// `OPTIMIZER::mergeObtuse`.
    fn merge_obtuse(&mut self, line: &mut Line) -> bool {
        let mut step = line.point_count() - 3;
        let segs_pre = line.segment_count();

        if step < 0 {
            return false;
        }

        let mut current_path = line.cline().clone();

        loop {
            let mut n_segs = current_path.segment_count();
            let max_step = n_segs - 2;

            if step > max_step {
                step = max_step;
            }

            if step < 2 {
                line.set_shape(current_path);
                return line.segment_count() < segs_pre;
            }

            let mut found_anything = false;

            for n in 0..n_segs - step {
                let s1 = current_path.csegment(n);
                let s2 = current_path.csegment(n + step);

                let d1 = Direction45::from_seg(&s1, false);
                let d2 = Direction45::from_seg(&s2, false);

                if d1.is_obtuse(&d2) {
                    let Some(ip) = s1.intersect_lines(&s2) else {
                        continue;
                    };

                    let s1opt = Seg::new(s1.a, ip);
                    let s2opt = Seg::new(ip, s2.b);

                    let d1o = Direction45::from_seg(&s1opt, false);
                    let d2o = Direction45::from_seg(&s2opt, false);

                    if d1o.is_obtuse(&d2o) {
                        let mut opt_path = ShapeLineChain::new();
                        opt_path.append(s1opt.a);
                        opt_path.append(s1opt.b);
                        opt_path.append(s2opt.b);

                        let opt_track = Line::with_shape(line, opt_path);

                        if !self.check_colliding_line(&opt_track) {
                            current_path.replace(s1.index() + 1, s2.index(), ip);
                            n_segs = current_path.segment_count();
                            found_anything = true;
                            break;
                        }
                    }
                }
            }

            if !found_anything {
                if step <= 2 {
                    line.set_shape(current_path);
                    return line.segment_count() < segs_pre;
                }

                step -= 1;
            }
        }
    }

    // ----- mergeFull / mergeStep -------------------------------------------

    /// `OPTIMIZER::mergeFull`.
    fn merge_full(&mut self, line: &mut Line) -> bool {
        let mut step = line.segment_count() - 1;
        let segs_pre = line.segment_count();

        line.line_mut().simplify2(false);

        if step < 0 {
            return false;
        }

        let mut current_path = line.cline().clone();

        loop {
            let n_segs = current_path.segment_count();
            let max_step = n_segs - 2;

            if step > max_step {
                step = max_step;
            }

            if step < 1 {
                break;
            }

            let found_anything = self.merge_step(line, &mut current_path, step);

            if !found_anything {
                step -= 1;
            }

            if step == 0 {
                break;
            }
        }

        let result = current_path.segment_count() < segs_pre;
        line.set_shape(current_path);
        result
    }

    /// `OPTIMIZER::mergeStep`.
    fn merge_step(&self, line: &Line, current_path: &mut ShapeLineChain, step: i32) -> bool {
        let mut n_segs = current_path.segment_count();
        let cost_orig = CostEstimator::corner_cost_chain(current_path);

        if line.segment_count() < 2 {
            return false;
        }

        let corner_mode = self.corner_mode();

        for n in 0..n_segs - step {
            // Do not attempt to merge false segments that are part of an arc.
            if current_path.is_arc_segment(n) || current_path.is_arc_segment(n + step) {
                continue;
            }

            let s1 = current_path.csegment(n);
            let s2 = current_path.csegment(n + step);

            let mut path: [ShapeLineChain; 2] =
                [ShapeLineChain::new(), ShapeLineChain::new()];
            let mut cost = [i32::MAX, i32::MAX];

            for i in 0..2 {
                let bypass =
                    Direction45::default().build_initial_trace(s1.a, s2.b, i != 0, corner_mode);

                let mut ok = false;

                if !self.check_colliding_path(line, &bypass) {
                    ok = self.check_constraints(n, n + step + 1, line, current_path, &bypass);
                }

                if ok {
                    path[i] = current_path.clone();
                    path[i].replace_chain(s1.index(), s2.index(), &bypass);
                    path[i].simplify2(false);
                    cost[i] = CostEstimator::corner_cost_chain(&path[i]);
                }
            }

            let picked: Option<usize> = if cost[0] < cost_orig && cost[0] < cost[1] {
                Some(0)
            } else if cost[1] < cost_orig {
                Some(1)
            } else {
                None
            };

            if let Some(idx) = picked {
                n_segs = current_path.segment_count();
                let _ = n_segs;
                *current_path = std::mem::take(&mut path[idx]);
                return true;
            }
        }

        false
    }

    // ----- mergeColinear ----------------------------------------------------

    /// `OPTIMIZER::mergeColinear`.
    fn merge_colinear(&self, line: &mut Line) -> bool {
        let n_segs = line.segment_count();

        let mut seg_idx = 0;
        while seg_idx < line.line_mut().segment_count() - 1 {
            let s1 = line.cline().csegment(seg_idx);
            let s2 = line.cline().csegment(seg_idx + 1);

            // Skip zero-length segs caused by abutting arcs.
            if s1.squared_length() == 0 || s2.squared_length() == 0 {
                seg_idx += 1;
                continue;
            }

            if s1.collinear(&s2) && !line.cline().is_pt_on_arc(seg_idx + 1) {
                line.line_mut().remove_one(seg_idx + 1);
            }

            seg_idx += 1;
        }

        line.segment_count() < n_segs
    }

    // ----- breakouts (smartPads / fanout) ----------------------------------

    /// `OPTIMIZER::circleBreakouts`.
    fn circle_breakouts(&self, center: Vector2I, radius: i32) -> BreakoutList {
        let mut breakouts = BreakoutList::new();

        let mut angle = ANGLE_0;
        while angle < ANGLE_360 {
            let mut l = ShapeLineChain::new();
            let p0 = center;
            let mut v0 = Vector2I::new((radius as f64 * std::f64::consts::SQRT_2) as i32, 0);

            rotate_point(&mut v0, -angle);

            l.append(p0);
            l.append(p0 + v0);
            breakouts.push(l);

            angle += ANGLE_45;
        }

        breakouts
    }

    /// `OPTIMIZER::rectBreakouts`.
    fn rect_breakouts(
        &self,
        width: i32,
        pos: Vector2I,
        size: Vector2I,
        permit_diagonal: bool,
    ) -> BreakoutList {
        let s = size;
        let c = pos + Vector2I::new(s.x / 2, s.y / 2);

        let mut breakouts = BreakoutList::new();

        let mut d_offset = Vector2I::new(0, 0);
        d_offset.x = if s.x > s.y { (s.x - s.y) / 2 } else { 0 };
        d_offset.y = if s.x < s.y { (s.y - s.x) / 2 } else { 0 };

        let d_vert = Vector2I::new(0, s.y / 2 + width);
        let d_horiz = Vector2I::new(s.x / 2 + width, 0);

        breakouts.push(ShapeLineChain::from_points(&[c, c + d_horiz], false));
        breakouts.push(ShapeLineChain::from_points(&[c, c - d_horiz], false));
        breakouts.push(ShapeLineChain::from_points(&[c, c + d_vert], false));
        breakouts.push(ShapeLineChain::from_points(&[c, c - d_vert], false));

        if permit_diagonal {
            let l = width + std::cmp::min(s.x, s.y) / 2;

            if s.x >= s.y {
                breakouts.push(ShapeLineChain::from_points(
                    &[c, c + d_offset, c + d_offset + Vector2I::new(l, l)],
                    false,
                ));
                breakouts.push(ShapeLineChain::from_points(
                    &[c, c + d_offset, c + d_offset - Vector2I::new(-l, l)],
                    false,
                ));
                breakouts.push(ShapeLineChain::from_points(
                    &[c, c - d_offset, c - d_offset + Vector2I::new(-l, l)],
                    false,
                ));
                breakouts.push(ShapeLineChain::from_points(
                    &[c, c - d_offset, c - d_offset - Vector2I::new(l, l)],
                    false,
                ));
            } else {
                breakouts.push(ShapeLineChain::from_points(
                    &[c, c + d_offset, c + d_offset + Vector2I::new(l, l)],
                    false,
                ));
                breakouts.push(ShapeLineChain::from_points(
                    &[c, c - d_offset, c - d_offset - Vector2I::new(-l, l)],
                    false,
                ));
                breakouts.push(ShapeLineChain::from_points(
                    &[c, c + d_offset, c + d_offset + Vector2I::new(-l, l)],
                    false,
                ));
                breakouts.push(ShapeLineChain::from_points(
                    &[c, c - d_offset, c - d_offset - Vector2I::new(l, l)],
                    false,
                ));
            }
        }

        breakouts
    }

    /// `OPTIMIZER::customBreakouts` (SH_SIMPLE pads).
    ///
    /// NOTE(kicad parity): the C++ uses `convex->Vertices().Intersect( SEG,
    /// INTERSECTIONS )` and takes `intersections[0]`. We sweep the convex
    /// polygon's segments and pick the first segment intersection along the
    /// outward ray — the same "breakout right on the polygon edge" result.
    fn custom_breakouts(
        &self,
        item: &ItemView,
        permit_diagonal: bool,
    ) -> BreakoutList {
        let mut breakouts = BreakoutList::new();

        let Some(ShapeRef::Simple(convex)) = item.shape(-1) else {
            return breakouts;
        };

        let bbox = convex.bbox(0);
        let p0 = match item {
            ItemView::Solid(s) => s.pos,
            _ => return breakouts,
        };
        let length = (std::cmp::max(bbox.get_width(), bbox.get_height()) / 2 + 5) as i32;
        let increment = if permit_diagonal { ANGLE_45 } else { ANGLE_90 };

        let vertices = convex.vertices();

        let mut angle = ANGLE_0;
        while angle < ANGLE_360 {
            let mut v0 = p0 + Vector2I::new(length, 0);
            rotate_point_about(&mut v0, p0, -angle);

            let ray = Seg::new(p0, v0);

            // Find the first segment intersection point along the ray.
            let mut hit: Option<Vector2I> = None;
            for i in 0..vertices.segment_count() {
                let edge = vertices.csegment(i);
                if let Some(ip) = ray.intersect(&edge, false, false) {
                    hit = Some(ip);
                    break;
                }
            }

            if let Some(ip) = hit {
                let mut l = ShapeLineChain::new();
                l.append(p0);
                l.append(ip);
                breakouts.push(l);
            }

            angle += increment;
        }

        breakouts
    }

    /// `OPTIMIZER::computeBreakouts`.
    fn compute_breakouts(
        &self,
        width: i32,
        item: &ItemView,
        permit_diagonal: bool,
    ) -> BreakoutList {
        match item {
            ItemView::Via(via) => {
                // TODO(JE) padstacks -- computeBreakouts needs a layer arg.
                if let Some(ShapeRef::Circle(cir)) = via.shape(0) {
                    self.circle_breakouts(cir.get_center(), cir.get_radius())
                } else {
                    BreakoutList::new()
                }
            }
            ItemView::Solid(solid) => {
                let Some(shape) = &solid.shape else {
                    return BreakoutList::new();
                };

                match shape {
                    PnsShape::Primitive(p) => match p.as_shape_ref() {
                        ShapeRef::Rect(rect) => self.rect_breakouts(
                            width,
                            rect.get_position(),
                            rect.get_size(),
                            permit_diagonal,
                        ),
                        ShapeRef::Segment(seg) => {
                            let rect = approximate_segment_as_rect(seg);
                            self.rect_breakouts(
                                width,
                                rect.get_position(),
                                rect.get_size(),
                                permit_diagonal,
                            )
                        }
                        ShapeRef::Circle(cir) => {
                            self.circle_breakouts(cir.get_center(), cir.get_radius())
                        }
                        ShapeRef::Simple(_) => self.custom_breakouts(item, permit_diagonal),
                        _ => BreakoutList::new(),
                    },
                    PnsShape::Compound(_) => BreakoutList::new(),
                }
            }
            _ => BreakoutList::new(),
        }
    }

    /// `OPTIMIZER::findPadOrVia` — returns the item id of the pad/via anchored
    /// at `p` on `layer`/`net`.
    fn find_pad_or_via(
        &self,
        layer: i32,
        net: Option<NetHandle>,
        p: Vector2I,
    ) -> Option<crate::pns_item::ItemId> {
        let jt = self.world.find_joint(self.node, p, layer, net)?;

        for item in jt.link_list() {
            let view = self.world.arena().view(item);
            if view.of_kind(Kind::Via as i32 | Kind::Solid as i32) {
                return Some(item);
            }
        }

        None
    }

    // ----- smartPads --------------------------------------------------------

    /// `OPTIMIZER::smartPadsSingle`.
    fn smart_pads_single(
        &self,
        line: &mut Line,
        pad_id: crate::pns_item::ItemId,
        end: bool,
        end_vertex: i32,
    ) -> i32 {
        const FORBIDDEN_ANGLES: i32 = ANG_ACUTE | ANG_RIGHT | ANG_HALF_FULL | ANG_UNDEFINED;

        let pad_view = self.world.arena().view(pad_id);

        // don't do optimized connections for offset pads
        if let ItemView::Solid(s) = &pad_view {
            if s.offset != Vector2I::new(0, 0) {
                return -1;
            }
        }

        // don't optimize via exits
        if matches!(pad_view, ItemView::Via(_)) {
            return -1;
        }

        let breakouts = self.compute_breakouts(line.width(), &pad_view, true);
        let chain = if end {
            line.cline().reverse()
        } else {
            line.cline().clone()
        };
        let p_end = std::cmp::min(end_vertex, std::cmp::min(3, chain.point_count() - 1));

        // (p, breakout_length, candidate chain)
        let mut variants: Vec<(i32, i64, ShapeLineChain)> = Vec::new();

        // Start at 1 to find a potentially better breakout (0 is the pad).
        for p in 1..=p_end {
            // If the line is contained inside the pad, don't optimize.
            if let ItemView::Solid(_) = &pad_view {
                if let Some(shape) = pad_view.shape(-1) {
                    let seg = Seg::new(chain.cpoint(0), chain.cpoint(p));
                    if !shape_collide_seg(&shape, &seg, line.width() / 2) {
                        continue;
                    }
                }
            }

            for breakout in &breakouts {
                for diag in 0..2 {
                    let connect = Direction45::default().build_initial_trace(
                        breakout.clast_point(),
                        chain.cpoint(p),
                        diag == 0,
                        CornerMode::Mitered45,
                    );

                    let dir_bkout = Direction45::from_seg(&breakout.csegment(-1), false);

                    if connect.segment_count() == 0 {
                        continue;
                    }

                    let ang1 = dir_bkout.angle(&Direction45::from_seg(&connect.csegment(0), false));

                    if ang1 & FORBIDDEN_ANGLES != 0 {
                        continue;
                    }

                    if breakout.length() > chain.length() {
                        continue;
                    }

                    let mut v = breakout.clone();
                    v.append_chain(&connect);

                    for i in p + 1..chain.point_count() {
                        v.append(chain.cpoint(i));
                    }

                    let tmp = Line::with_shape(line, v.clone());
                    let cc = tmp.count_corners(FORBIDDEN_ANGLES);

                    if cc == 0 {
                        let mut stored = if end { v.reverse() } else { v };
                        stored.simplify2(false);
                        variants.push((p, breakout.length(), stored));
                    }
                }
            }
        }

        // Minimize corner cost; ties broken by the longer pad exit.
        let mut min_cost = CostEstimator::corner_cost_line(line);
        let mut max_length: i64 = 0;
        let mut found = false;
        let mut p_best = -1;
        let mut l_best = ShapeLineChain::new();

        for (p, len, chain_v) in &variants {
            let tmp = Line::with_shape(line, chain_v.clone());
            let cost = CostEstimator::corner_cost_chain(chain_v);

            if !self.check_colliding_line(&tmp)
                && (cost < min_cost || (cost == min_cost && *len > max_length))
            {
                l_best = chain_v.clone();
                p_best = *p;
                found = true;

                if cost <= min_cost {
                    max_length = std::cmp::max(*len, max_length);
                }

                min_cost = std::cmp::min(cost, min_cost);
            }
        }

        if found {
            line.set_shape(l_best);
            return p_best;
        }

        -1
    }

    /// `OPTIMIZER::runSmartPads`.
    fn run_smart_pads(&mut self, line: &mut Line) -> bool {
        if line.point_count() < 3 {
            return false;
        }

        let p_start = line.cline().cpoint(0);
        let p_end = line.cline().clast_point();

        let layer = line.base.layers.start();
        let net = line.base.net;

        let start_pad = self.find_pad_or_via(layer, net, p_start);
        let end_pad = self.find_pad_or_via(layer, net, p_end);

        let mut vtx = -1;

        if let Some(sp) = start_pad {
            vtx = self.smart_pads_single(line, sp, false, 3);
        }

        if let Some(ep) = end_pad {
            let ev = if vtx < 0 {
                line.point_count() - 1
            } else {
                line.point_count() - 1 - vtx
            };
            self.smart_pads_single(line, ep, true, ev);
        }

        line.line_mut().simplify2(false);

        true
    }

    // ----- fanoutCleanup ----------------------------------------------------

    /// `OPTIMIZER::fanoutCleanup`.
    fn fanout_cleanup(&mut self, line: &mut Line) -> bool {
        if line.point_count() < 3 {
            return false;
        }

        let corner_mode = self.corner_mode();

        let p_start = line.cline().cpoint(0);
        let p_end = line.cline().clast_point();

        let layer = line.base.layers.start();
        let net = line.base.net;

        let start_pad = self.find_pad_or_via(layer, net, p_start);
        let end_pad = self.find_pad_or_via(layer, net, p_end);

        let thr = line.width() * 10;
        let len = line.cline().length();

        let Some(start_pad) = start_pad else {
            return false;
        };

        let start_match = self
            .world
            .arena()
            .view(start_pad)
            .of_kind(Kind::Via as i32 | Kind::Solid as i32);

        let end_match = if let Some(ep) = end_pad {
            self.world
                .arena()
                .view(ep)
                .of_kind(Kind::Via as i32 | Kind::Solid as i32)
        } else {
            line.ends_with_via()
        };

        if start_match && end_match && (len as i32) < thr {
            for i in 0..2 {
                let l2 =
                    Direction45::default().build_initial_trace(p_start, p_end, i != 0, corner_mode);
                let repl = Line::with_shape(line, l2);

                if self
                    .world
                    .check_colliding(self.node, &crate::pns_node::QueryHead::Line(&repl), ITEM_ANY_T)
                    .is_none()
                {
                    line.set_shape(repl.cline().clone());
                    return true;
                }
            }
        }

        false
    }

    // ----- Optimize ---------------------------------------------------------

    /// `OPTIMIZER::Optimize( const LINE*, LINE*, LINE* )`.
    ///
    /// Returns `(changed, result_line)`. `root` (if given) is the pre-shove
    /// root line used by the LIMIT_CORNER_COUNT constraint.
    pub fn optimize(&mut self, line: &Line, root: Option<&Line>) -> (bool, Line) {
        let mut result = line.clone_item(self.world.arena());
        result.clear_links();

        let has_arcs = line.arc_count() != 0;
        let mut rv = false;

        self.constraints.clear();

        if (self.effort_level & LIMIT_CORNER_COUNT) != 0 {
            if let Some(root) = root {
                let angle_mask = ANG_OBTUSE;
                let root_obtuse_corners = root.count_corners(angle_mask);
                self.constraints.push(Box::new(CornerCountLimitConstraint {
                    min_corners: root_obtuse_corners,
                    angle_mask,
                }));
            }
        }

        if (self.effort_level & PRESERVE_VERTEX) != 0 {
            self.constraints.push(Box::new(PreserveVertexConstraint {
                v: self.preserved_vertex,
            }));
        }

        if (self.effort_level & RESTRICT_VERTEX_RANGE) != 0 {
            self.constraints
                .push(Box::new(RestrictVertexRangeConstraint));
        }

        if (self.effort_level & RESTRICT_AREA) != 0 {
            self.constraints.push(Box::new(AreaConstraint {
                allowed_area: self.restrict_area,
            }));
        }

        if (self.effort_level & KEEP_TOPOLOGY) != 0 {
            self.constraints.push(Box::new(KeepTopologyConstraint));
        }

        // TODO: Fix for arcs
        if !has_arcs && (self.effort_level & MERGE_SEGMENTS) != 0 {
            rv |= self.merge_full(&mut result);
        }

        if !has_arcs && (self.effort_level & MERGE_OBTUSE) != 0 {
            rv |= self.merge_obtuse(&mut result);
        }

        if (self.effort_level & MERGE_COLINEAR) != 0 {
            rv |= self.merge_colinear(&mut result);
        }

        if !has_arcs && (self.effort_level & SMART_PADS) != 0 {
            rv |= self.run_smart_pads(&mut result);
        }

        if !has_arcs && (self.effort_level & FANOUT_CLEANUP) != 0 {
            rv |= self.fanout_cleanup(&mut result);
        }

        (rv, result)
    }
}

/// `OPTIMIZER::Optimize( LINE*, int, NODE*, const VECTOR2I& )` — the static
/// shortcut. Optimizes `line` in place, returning whether it changed.
pub fn optimize_line(
    line: &mut Line,
    effort_level: i32,
    world: &mut World,
    node: NodeId,
    v: Vector2I,
) -> bool {
    let mut opt = Optimizer::new(world, node);
    opt.set_effort_level(effort_level);
    opt.set_collision_mask(-1);

    if (effort_level & PRESERVE_VERTEX) != 0 {
        opt.set_preserve_vertex(v);
    }

    let input = line.clone_item(opt.world.arena());
    let (rv, result) = opt.optimize(&input, None);
    *line = result;
    rv
}

/// Helper: collide a `ShapeRef` against a segment with a clearance (mirrors
/// `SHAPE::Collide( const SEG&, int )`), used by smartPadsSingle's
/// "line contained inside the pad" test.
fn shape_collide_seg(shape: &ShapeRef, seg: &Seg, clearance: i32) -> bool {
    let other = kicad_math::ShapeSegment::new(seg.a, seg.b, 0);
    kicad_math::collide_shapes(
        shape,
        &ShapeRef::Segment(&other),
        clearance,
        None,
        None,
        None,
    )
}
