//! Ported from `pcbnew/router/pns_line_placer.h/.cpp` — `PNS::LINE_PLACER`
//! and `PNS::FIXED_TAIL`, the interactive single-track placement algorithm.
//!
//! The placer routes a track from a start point to the moving cursor,
//! splitting it into a fixed **tail** and a volatile **head**, and re-routing
//! the head each `Move` using one of three route-head strategies selected by
//! [`crate::pns_routing_settings::PnsMode`]:
//!
//! * `rhMarkObstacles` — snap the straight initial trace to the nearest
//!   obstacle hull (the manual mode);
//! * `rhWalkOnly` — walk around solid + movable obstacles
//!   ([`crate::pns_walkaround::Walkaround`]);
//! * `rhShoveOnly` — shove movable obstacles aside
//!   ([`crate::pns_shove::Shove`]), falling back to walk on failure.
//!
//! Implements [`PlacementAlgo`] so it plugs straight into the [`Router`]
//! façade. The C++ holds raw `NODE*` pointers and a back-pointer to the
//! `ROUTER`; headless, this port threads `&mut World` through every method
//! (the lifecycle nodes are tracked as [`NodeId`]s) and takes a
//! [`BoardRouterIface`] for the bits of `makeVia`/net handling that genuinely
//! need the board boundary.
//!
//! ## Coverage / parity
//!
//! The head/tail split-merge machinery (`handleSelfIntersections`,
//! `handlePullback`, `mergeHead`, `reduceTail`, `optimizeTailHeadTransition`,
//! `splitHeadTail`), `buildInitialLine` (incl. via pushout), `routeStep`,
//! `Trace`, `SplitAdjacentSegments`, `removeLoops`, the `FIXED_TAIL` stage
//! stack, posture seeding and `FixRoute`/`UnfixRoute`/`CommitPlacement` are
//! ported. The GUI side-channels (`updateLeadingRatLine` display call, debug
//! decorator groups) are dropped.
//!
//! NOTE(kicad parity): `simplifyNewLine` (the post-fix colinear cleanup) and
//! `SplitAdjacentArcs` are not ported in this slice — the former is a
//! cosmetic optimizer pass on the committed node; the latter mirrors
//! `SplitAdjacentSegments` for arc start/end items (rare). Both are listed in
//! COVERAGE.md as partial gaps.
//!
//! NOTE(kicad parity): in the C++, `Move` deletes and re-branches `m_lastNode`
//! each call; headless we mirror that by destroying the previous branch and
//! re-branching, so node ids do not leak.

use std::rc::Rc;

use kicad_math::{ShapeLineChain, Vector2I};

use crate::direction45::{
    Direction, Direction45, ANG_ACUTE, ANG_HALF_FULL, ANG_RIGHT, ANG_UNDEFINED,
};
use crate::pns_item::{ItemData, ItemId, ItemView, Kind, NetHandle};
use crate::pns_itemset::ItemSet;
use crate::pns_line::Line;
use crate::pns_mouse_trail_tracer::MouseTrailTracer;
use crate::pns_node::{CollisionSearchOptions, NodeId, QueryHead, RuleResolver, World};
use crate::pns_optimizer::optimize_line;
use crate::pns_router::{make_via, BoardRouterIface, PlacementAlgo};
use crate::pns_routing_settings::{OptimizationEffort, PnsMode, RoutingSettings};
use crate::pns_segment::Segment;
use crate::pns_shove::{Shove, ShoveStatus, SHP_SHOVE};
use crate::pns_sizes_settings::SizesSettings;
use crate::pns_via::Via;
use crate::pns_walkaround::{Status as WalkStatus, Walkaround, WalkPolicy};

/// Optimizer effort flags (`OPTIMIZER::MERGE_SEGMENTS` etc.). Mirrors the
/// values in `pns_optimizer.rs`.
const OPT_MERGE_SEGMENTS: i32 = 0x01;
const OPT_SMART_PADS: i32 = 0x04;
const OPT_FANOUT_CLEANUP: i32 = 0x08;

const ITEM_ANY_T: i32 = -1;
const ITEM_SOLID_T: i32 = Kind::Solid as i32;

/// `FIXED_TAIL::FIX_POINT`.
#[derive(Clone)]
struct FixPoint {
    layer: i32,
    placing_vias: bool,
    p: Vector2I,
    direction: Direction45,
}

/// `FIXED_TAIL::STAGE`.
#[derive(Clone)]
struct Stage {
    commit: NodeId,
    pts: Vec<FixPoint>,
}

/// `PNS::FIXED_TAIL` — the stack of fixed routing stages for undo.
#[derive(Default)]
struct FixedTail {
    stages: Vec<Stage>,
}

impl FixedTail {
    fn clear(&mut self) {
        self.stages.clear();
    }

    fn add_stage(
        &mut self,
        start: Vector2I,
        layer: i32,
        placing_vias: bool,
        direction: Direction45,
        node: NodeId,
    ) {
        self.stages.push(Stage {
            commit: node,
            pts: vec![FixPoint {
                p: start,
                layer,
                direction,
                placing_vias,
            }],
        });
    }

    /// `PopStage` — keeps the bottom stage in place (C++ `size() > 1`).
    fn pop_stage(&mut self) -> Option<Stage> {
        if self.stages.is_empty() {
            return None;
        }
        let top = self.stages.last().cloned();
        if self.stages.len() > 1 {
            self.stages.pop();
        }
        top
    }

    fn stage_count(&self) -> i32 {
        self.stages.len() as i32
    }
}

/// `PNS::LINE_PLACER`.
pub struct LinePlacer {
    iface: Rc<dyn BoardRouterIface>,
    resolver: Rc<dyn RuleResolver>,
    settings: RoutingSettings,

    direction: Direction45,
    initial_direction: Direction45,

    head: Line,
    tail: Line,

    world: NodeId,
    p_start: Vector2I,
    fix_start: Vector2I,
    last_p_end: Option<Vector2I>,

    shove: Option<Shove>,

    current_node: NodeId,
    last_node: Option<NodeId>,

    sizes: SizesSettings,
    placing_via: bool,

    current_net: NetHandle,
    current_layer: i32,

    current_end: Vector2I,
    current_start: Vector2I,
    current_trace: Line,

    start_item: Option<ItemId>,
    end_item: Option<ItemId>,

    idle: bool,
    chained_placement: bool,
    ortho_mode: bool,
    placement_correct: bool,

    fixed_tail: FixedTail,
    mouse_trail: MouseTrailTracer,
}

impl LinePlacer {
    /// Create a placer over a board boundary + clearance resolver + settings.
    pub fn new(
        iface: Rc<dyn BoardRouterIface>,
        resolver: Rc<dyn RuleResolver>,
        settings: RoutingSettings,
    ) -> LinePlacer {
        LinePlacer {
            iface,
            resolver,
            settings,
            direction: Direction45::new(Direction::N),
            initial_direction: Direction45::new(Direction::N),
            head: Line::new(),
            tail: Line::new(),
            world: NodeId::default(),
            p_start: Vector2I::new(0, 0),
            fix_start: Vector2I::new(0, 0),
            last_p_end: None,
            shove: None,
            current_node: NodeId::default(),
            last_node: None,
            sizes: SizesSettings::default(),
            placing_via: false,
            current_net: NetHandle(0),
            current_layer: 0,
            current_end: Vector2I::new(0, 0),
            current_start: Vector2I::new(0, 0),
            current_trace: Line::new(),
            start_item: None,
            end_item: None,
            idle: true,
            chained_placement: false,
            ortho_mode: false,
            placement_correct: false,
            fixed_tail: FixedTail::default(),
            mouse_trail: MouseTrailTracer::new(),
        }
    }

    /// Update the live sizes (track width / via geometry) — `UpdateSizes`.
    pub fn set_sizes(&mut self, sizes: SizesSettings) {
        self.sizes = sizes;
    }

    fn mode(&self) -> PnsMode {
        self.settings.routing_mode
    }

    // --- makeVia ------------------------------------------------------------

    fn make_via(&self, p: Vector2I) -> Via {
        make_via(self.iface.as_ref(), &self.sizes, p)
    }

    // --- direction seeding --------------------------------------------------

    fn set_initial_direction(&mut self, dir: Direction45) {
        self.initial_direction = dir;
        if self.tail.segment_count() == 0 {
            self.direction = dir;
        }
    }

    // --- head/tail split-merge ---------------------------------------------

    /// `handleSelfIntersections`.
    fn handle_self_intersections(&mut self) -> bool {
        if self.tail.point_count() < 2 || self.head.point_count() < 2 {
            return false;
        }

        if self.tail.cpoint(0) == self.head.cpoint(0) {
            self.direction = self.initial_direction;
            self.tail.line_mut().clear();
            return true;
        }

        let mut ips = Vec::new();
        let head_chain = self.head.cline().clone();
        self.tail.cline().intersect_chain(&head_chain, &mut ips, false);

        if ips.is_empty() {
            return false;
        }

        let mut n = i32::MAX;
        let mut ipoint = Vector2I::new(0, 0);
        for i in &ips {
            if i.index_our < n {
                n = i.index_our;
                ipoint = i.p;
            }
        }

        if ipoint == self.head.cpoint(0) || ipoint == self.tail.clast_point() {
            return false;
        }

        if n < 2 {
            self.direction = self.initial_direction;
            self.tail.line_mut().clear();
            self.head.line_mut().clear();
            true
        } else {
            let last = self.tail.cline().csegment(n - 1);
            self.direction = Direction45::from_seg(&last, false);
            self.tail.line_mut().remove(n, -1);
            true
        }
    }

    /// `handlePullback`.
    fn handle_pullback(&mut self) -> bool {
        if self.head.point_count() < 2 {
            return false;
        }

        let n = self.tail.point_count();
        if n == 0 {
            return false;
        } else if n == 1 {
            self.tail.line_mut().clear();
            return true;
        }

        let first_head = self.seg_dir(&self.head, 0);
        let last_tail_idx = self.tail.point_count() - 2;
        let last_tail = self.seg_dir(&self.tail, last_tail_idx);

        let angle = first_head.angle(&last_tail);

        let pullback = angle == ANG_RIGHT || angle == ANG_ACUTE;

        if pullback {
            let seg = self.tail.cline().csegment(last_tail_idx);
            self.direction = Direction45::from_seg(&seg, false);

            if n < 2 {
                self.tail.line_mut().clear();
            } else {
                self.tail.line_mut().remove_shape(-1);
            }

            if self.tail.segment_count() == 0 {
                self.direction = self.initial_direction;
            }
            return true;
        }
        false
    }

    /// Direction of segment `idx` in a line, handling the arc case as a
    /// straight chord (the port's `DIRECTION_45( arc )` analogue).
    fn seg_dir(&self, line: &Line, idx: i32) -> Direction45 {
        let seg = line.cline().csegment(idx);
        Direction45::from_seg(&seg, false)
    }

    /// `reduceTail`.
    fn reduce_tail(&mut self, world: &mut World, end: Vector2I) -> bool {
        let n = self.tail.segment_count();
        if self.head.segment_count() < 1 || n < 2 {
            return false;
        }

        // NOTE(kicad parity): the C++ also records `new_start` and rebuilds a
        // `reducedLine` for a debug overlay, but only `new_direction` + the
        // tail `Remove` below affect the result — so we drop the unused start.
        let mut new_direction = Direction45::default();
        let mut reduce_index = -1;

        for i in (0..self.tail.segment_count()).rev() {
            let s = self.tail.cline().csegment(i);
            let dir = Direction45::from_seg(&s, false);
            let replacement = dir.build_initial_trace(s.a, end, false, self.settings.corner_mode);

            if replacement.segment_count() < 1 {
                continue;
            }

            let tmp = Line::with_shape(&self.tail, replacement.clone());

            if world
                .check_colliding(self.current_node, &QueryHead::Line(&tmp), ITEM_ANY_T)
                .is_some()
            {
                break;
            }

            if Direction45::from_seg(&replacement.csegment(0), false) == dir {
                new_direction = dir;
                reduce_index = i;
            }
        }

        if reduce_index >= 0 {
            self.direction = new_direction;
            self.tail.line_mut().remove(reduce_index + 1, -1);
            self.head.line_mut().clear();
            return true;
        }

        if self.tail.segment_count() == 0 {
            self.direction = self.initial_direction;
        }
        false
    }

    /// `mergeHead`.
    fn merge_head(&mut self) -> bool {
        let forbidden = ANG_ACUTE | ANG_HALF_FULL | ANG_UNDEFINED;

        self.head.line_mut().simplify2(true);
        self.tail.line_mut().simplify2(true);

        let n_head = self.head.shape_count();
        let n_tail = self.tail.shape_count();

        if n_head < 3 {
            return false;
        }

        if n_tail != 0 && self.head.cpoint(0) != self.tail.clast_point() {
            return false;
        }

        if self.head.count_corners(forbidden) != 0 {
            return false;
        }

        let dir_head = self.seg_dir(&self.head, 0);

        if n_tail != 0 {
            let last_seg_idx = self.tail.point_count() - 2;
            let dir_tail = self.seg_dir(&self.tail, last_seg_idx);
            if dir_head.angle(&dir_tail) & forbidden != 0 {
                return false;
            }
        }

        let head_chain = self.head.cline().clone();
        self.tail.line_mut().append_chain(&head_chain);
        self.tail.line_mut().simplify2(true);

        let last_idx = self.tail.point_count() - 2;
        self.direction = self.seg_dir(&self.tail, last_idx);

        self.head.line_mut().remove(0, -1);
        self.head.line_mut().simplify2(true);
        self.tail.line_mut().simplify2(true);

        true
    }

    /// `splitHeadTail` — reconstruct head/tail from a walked/shoved line.
    fn split_head_tail(
        &self,
        new_line: &Line,
        old_tail: &Line,
        new_head: &mut Line,
        new_tail: &mut Line,
    ) -> bool {
        let mut nt = old_tail.clone();
        let mut nh = old_tail.clone();
        let mut l2 = new_line.clone();

        nt.remove_via();
        nh.clear();

        let n = l2.point_count();

        if n > 1 && old_tail.point_count() > 1 {
            // C++ guards with PointOnEdge; split_at is a no-op if the point is
            // not on the chain, so call it unconditionally (parity preserved).
            l2.line_mut().split_at(old_tail.clast_point(), false);

            let mut i = 0i32;
            let mut found = false;
            while i < old_tail.point_count() {
                if l2.cline().find(old_tail.cpoint(i), 0) < 0 {
                    found = true;
                    break;
                }
                i += 1;
            }

            if !found {
                i -= 1;
            }
            if i >= l2.point_count() {
                i = l2.point_count() - 1;
            }

            nh.clear();
            if i == 0 {
                nt.clear();
            } else {
                nt.set_shape(l2.cline().slice(0, i));
            }
            nh.set_shape(l2.cline().slice(i, -1));
        } else {
            nt.clear();
            nh = l2;
        }

        *new_head = nh;
        *new_tail = nt;
        true
    }

    // --- route-head strategies ---------------------------------------------

    fn opt_effort(&self) -> i32 {
        match self.settings.optimizer_effort {
            OptimizationEffort::Low => 0,
            OptimizationEffort::Medium | OptimizationEffort::Full => OPT_MERGE_SEGMENTS,
        }
    }

    fn smart_pad_effort(&self, base: i32) -> i32 {
        use crate::direction45::CornerMode;
        let cm = self.settings.corner_mode;
        if self.settings.smart_pads
            && (cm == CornerMode::Mitered45 || cm == CornerMode::Rounded45)
            && !self.mouse_trail.is_manually_forced()
        {
            base | OPT_SMART_PADS
        } else {
            base
        }
    }

    /// `rhMarkObstacles`.
    fn rh_mark_obstacles(
        &mut self,
        world: &mut World,
        p: Vector2I,
        new_head: &mut Line,
        new_tail: &mut Line,
    ) -> bool {
        let mut head = self.head.clone();
        self.build_initial_line(world, p, &mut head, PnsMode::MarkObstacles, false);
        head.blocking_obstacle = None;

        let opts = CollisionSearchOptions::default();
        if let Some(obs) = world.nearest_obstacle(self.current_node, &head, &opts) {
            let crate::pns_item::ItemHandle::World(obs_id) = obs.item else {
                self.head = head;
                *new_head = self.head.clone();
                *new_tail = self.tail.clone();
                return true;
            };
            let clearance = {
                let view = world.arena().view(obs_id);
                let head_view = ItemView::Line(&head);
                world.get_clearance(&view, Some(&head_view), false)
            };
            let layer = head.base.layers.start();
            let hull = {
                let view = world.arena().view(obs_id);
                self.resolver
                    .hull_cache(&view, clearance, head.width(), layer)
            };

            use crate::direction45::CornerMode;
            let nearest = if self.settings.corner_mode == CornerMode::Mitered90
                || self.settings.corner_mode == CornerMode::Rounded90
            {
                hull.bbox(0).nearest_point(p)
            } else {
                hull.nearest_point(p, false)
            };

            let dx = (nearest.x - p.x) as i64;
            let dy = (nearest.y - p.y) as i64;
            let dist2 = dx * dx + dy * dy;
            let half_w = (head.width() / 2) as i64;
            if dist2 < half_w * half_w {
                self.build_initial_line(world, nearest, &mut head, PnsMode::MarkObstacles, false);
            }
        }

        self.head = head;
        *new_head = self.head.clone();
        *new_tail = self.tail.clone();
        true
    }

    /// `rhWalkBase` — the shared walkaround driver (single-round, no via
    /// re-attempt loop; the C++ `m_placingVia` re-round is taken when a via is
    /// being placed). Returns the walked full line in `walk_line`.
    fn rh_walk_base(
        &mut self,
        world: &mut World,
        p: Vector2I,
        walk_line: &mut Line,
        collision_mask: i32,
        mode: PnsMode,
    ) -> (bool, bool) {
        let mut walk_full = self.head.clone();
        let mut via_ok = false;
        let mut l1 = self.head.clone();
        let mut walk_p = p;

        let rounds = if self.placing_via { 2 } else { 1 };

        for round in 0..rounds {
            l1.clear();
            via_ok = self.build_initial_line(world, walk_p, &mut l1, mode, round == 0);

            let mut init_track = self.tail.clone();
            let l1_chain = l1.cline().clone();
            init_track.line_mut().append_chain(&l1_chain);
            init_track.line_mut().simplify2(true);

            let initial_length = init_track.cline().length() as f64;
            let hug_threshold = initial_length * self.settings.walkaround_hug_length_threshold;
            let hug_threshold_complete = 2.0 * hug_threshold;

            let mut walk = Walkaround::new(world);
            walk.set_solids_only(false);
            walk.set_iteration_limit(self.settings.walkaround_iteration_limit);
            walk.set_item_mask(collision_mask);
            walk.set_allowed_policies(&[WalkPolicy::Ccw, WalkPolicy::Cw]);

            let wr = walk.route(world, self.current_node, &init_track);

            let mut best_line: Option<Line> = None;
            let mut len_cw = if wr.status[WalkPolicy::Cw as usize] != WalkStatus::Stuck {
                wr.lines[WalkPolicy::Cw as usize].cline().length()
            } else {
                i64::MAX
            };
            let mut len_ccw = if wr.status[WalkPolicy::Ccw as usize] != WalkStatus::Stuck {
                wr.lines[WalkPolicy::Ccw as usize].cline().length()
            } else {
                i64::MAX
            };

            if wr.status[WalkPolicy::Cw as usize] == WalkStatus::Done {
                let mut line = wr.lines[WalkPolicy::Cw as usize].clone();
                optimize_line(&mut line, OPT_MERGE_SEGMENTS, world, self.current_node, Vector2I::new(0, 0));
                len_cw = line.cline().length();
                best_line = Some(line);
            }

            if wr.status[WalkPolicy::Ccw as usize] == WalkStatus::Done {
                let mut line = wr.lines[WalkPolicy::Ccw as usize].clone();
                optimize_line(&mut line, OPT_MERGE_SEGMENTS, world, self.current_node, Vector2I::new(0, 0));
                len_ccw = line.cline().length();
                if len_ccw < len_cw {
                    best_line = Some(line);
                }
            }

            let best_length = len_cw.min(len_ccw);

            if let Some(bl) = best_line.filter(|_| (best_length as f64) < hug_threshold_complete) {
                walk_full.set_shape(bl.cline().clone());
                walk_p = walk_full.clast_point();
                continue;
            }

            // Fall back: pick whichever non-stuck policy gets closest to the
            // cursor via cursorDistMinimum, then commit it.
            let mut chosen: Option<ShapeLineChain> = None;
            let mut chosen_dist = i64::MAX;

            for pol in [WalkPolicy::Cw, WalkPolicy::Ccw] {
                if wr.status[pol as usize] == WalkStatus::Stuck {
                    continue;
                }
                if let Some(out) =
                    self.cursor_dist_minimum(world, wr.lines[pol as usize].cline(), p, hug_threshold)
                {
                    let last = out.clast_point();
                    let dx = (p.x - last.x) as i64;
                    let dy = (p.y - last.y) as i64;
                    let d = dx * dx + dy * dy;
                    if d < chosen_dist {
                        chosen_dist = d;
                        chosen = Some(out);
                    }
                }
            }

            match chosen {
                Some(out) => {
                    walk_p = out.clast_point();
                    walk_full.set_shape(out);
                }
                None => return (false, via_ok),
            }
        }

        if l1.ends_with_via() {
            if let Some(via_view) = l1.via_owned() {
                let mut v = via_view.clone_item();
                v.set_pos(walk_full.clast_point());
                walk_full.append_via(&v);
            }
        }

        *walk_line = walk_full.clone();
        (!walk_full.ends_with_via() || via_ok, via_ok)
    }

    /// `clipAndCheckCollisions` collapsed into `cursorDistMinimum`'s global
    /// minimum pick — returns the clipped line if collision-free.
    fn cursor_dist_minimum(
        &self,
        world: &mut World,
        l: &ShapeLineChain,
        cursor: Vector2I,
        _length_threshold: f64,
    ) -> Option<ShapeLineChain> {
        if l.point_count() == 0 {
            return None;
        }

        // Global minimum-distance vertex (C++ enables the global pick).
        let mut best_pt = l.cpoint(0);
        let mut best_d = i64::MAX;
        for i in 0..l.point_count() {
            let pt = l.cpoint(i);
            let dx = (cursor.x - pt.x) as i64;
            let dy = (cursor.y - pt.y) as i64;
            let d = dx * dx + dy * dy;
            if d < best_d {
                best_d = d;
                best_pt = pt;
            }
        }

        let mut chain = l.clone();
        let idx = chain.split_at(best_pt, false);
        if idx < 0 {
            return None;
        }
        let sliced = chain.slice(0, idx);
        let ctest = Line::with_shape(&self.head, sliced.clone());
        if world
            .check_colliding(self.current_node, &QueryHead::Line(&ctest), ITEM_ANY_T)
            .is_some()
        {
            return None;
        }
        Some(sliced)
    }

    /// `rhWalkOnly`.
    fn rh_walk_only(
        &mut self,
        world: &mut World,
        p: Vector2I,
        new_head: &mut Line,
        new_tail: &mut Line,
    ) -> bool {
        let mut walk_full = Line::new();
        let (ok, via_ok) =
            self.rh_walk_base(world, p, &mut walk_full, ITEM_ANY_T, PnsMode::Walkaround);
        if !ok {
            return false;
        }

        let effort = self.smart_pad_effort(self.opt_effort());

        if world
            .check_colliding(self.current_node, &QueryHead::Line(&walk_full), ITEM_ANY_T)
            .is_some()
        {
            return false;
        }

        let tail = self.tail.clone();
        if !self.split_head_tail(&walk_full, &tail, new_head, new_tail) {
            return false;
        }

        if self.placing_via && via_ok {
            let via = self.make_via(new_head.clast_point());
            new_head.append_via(&via);
        }

        optimize_line(new_head, effort, world, self.current_node, Vector2I::new(0, 0));
        true
    }

    /// `rhShoveOnly`.
    fn rh_shove_only(
        &mut self,
        world: &mut World,
        p: Vector2I,
        new_head: &mut Line,
        new_tail: &mut Line,
    ) -> bool {
        let mut walk_solids = Line::new();
        let (ok, via_ok) =
            self.rh_walk_base(world, p, &mut walk_solids, ITEM_SOLID_T, PnsMode::Shove);
        if !ok {
            return false;
        }

        let Some(mut shove) = self.shove.take() else {
            return false;
        };

        self.current_node = shove.current_node();

        if let Some(end) = self.end_item {
            if let Some(owner) = world.owner_node_of(end) {
                shove.set_springback_do_not_touch_node(Some(owner));
            }
        }

        let mut head = walk_solids.clone();
        if self.placing_via && via_ok {
            let via = self.make_via(head.clast_point());
            head.append_via(&via);
        }

        shove.clear_heads();
        shove.add_heads_line(world, &head, SHP_SHOVE);
        let shove_ok = shove.run(world) == ShoveStatus::Ok;
        self.current_node = shove.current_node();

        let effort = self.smart_pad_effort(self.opt_effort());

        if shove_ok {
            let result_head = if shove.heads_modified(-1) {
                shove.modified_head(0).unwrap_or(head)
            } else {
                head
            };

            let tail = self.tail.clone();
            if !self.split_head_tail(&result_head, &tail, new_head, new_tail) {
                self.shove = Some(shove);
                return false;
            }

            if let Some(v) = result_head.via_owned() {
                new_head.append_via(v);
            }

            optimize_line(new_head, effort, world, self.current_node, Vector2I::new(0, 0));
            self.shove = Some(shove);
            true
        } else {
            self.shove = Some(shove);
            self.rh_walk_only(world, p, new_head, new_tail)
        }
    }

    /// `routeHead` dispatch.
    fn route_head(
        &mut self,
        world: &mut World,
        p: Vector2I,
        new_head: &mut Line,
        new_tail: &mut Line,
    ) -> bool {
        match self.mode() {
            PnsMode::MarkObstacles => self.rh_mark_obstacles(world, p, new_head, new_tail),
            PnsMode::Walkaround => self.rh_walk_only(world, p, new_head, new_tail),
            PnsMode::Shove => self.rh_shove_only(world, p, new_head, new_tail),
        }
    }

    /// `optimizeTailHeadTransition` (the MERGE_SEGMENTS branch; FANOUT_CLEANUP
    /// pre-pass mirrored).
    fn optimize_tail_head_transition(&mut self, world: &mut World) -> bool {
        let mut linetmp = self.trace();
        if !self.mouse_trail.is_manually_forced()
            && optimize_line(
                &mut linetmp,
                OPT_FANOUT_CLEANUP,
                world,
                self.current_node,
                Vector2I::new(0, 0),
            )
        {
            if linetmp.segment_count() < 1 {
                return false;
            }
            self.direction = Direction45::from_seg(&linetmp.cline().csegment(0), false);
            self.head = linetmp;
            self.tail.line_mut().clear();
            return true;
        }

        let tail_lookback = 3;
        let threshold = self.tail.point_count().min(tail_lookback + 1);

        if self.tail.shape_count() < 3 {
            return false;
        }

        let mut opt_line = self.tail.cline().slice(-threshold, -1);
        let end = 2.min(self.head.point_count() - 1);
        let head_slice = self.head.cline().slice(0, end);
        opt_line.append_chain(&head_slice);

        let mut new_head = Line::with_shape(&self.tail, opt_line.clone());

        if optimize_line(
            &mut new_head,
            OPT_MERGE_SEGMENTS,
            world,
            self.current_node,
            Vector2I::new(0, 0),
        ) {
            self.head.line_mut().clear();
            let nh_chain = new_head.cline().clone();
            self.tail.line_mut().replace_chain(-threshold, -1, &nh_chain);
            self.tail.line_mut().simplify2(true);
            self.direction = Direction45::from_seg(&new_head.cline().csegment(-1), false);
            return true;
        }
        false
    }

    fn update_p_start(&mut self) {
        if self.tail.cline().point_count() != 0 {
            self.p_start = self.tail.clast_point();
        } else {
            self.p_start = self.current_start;
        }
    }

    /// `routeStep`.
    fn route_step(&mut self, world: &mut World, p: Vector2I) {
        let mut fail = false;
        let mut go_back = false;
        let mut n_iter = 1;
        let mut i = 0;

        while i < n_iter {
            let prev_tail = self.tail.clone();
            let prev_head = self.head.clone();
            let mut new_head = Line::new();
            let mut new_tail = Line::new();

            if !go_back && self.settings.follow_mouse() {
                self.reduce_tail(world, p);
            }
            go_back = false;
            self.update_p_start();

            if !self.route_head(world, p, &mut new_head, &mut new_tail) {
                self.tail = prev_tail;
                self.head = prev_head;

                if self.tail.point_count() == 0 {
                    self.tail.line_mut().append(self.p_start);
                    self.tail.line_mut().append_with_duplication(self.p_start, true);
                }
                fail = true;
            }

            self.update_p_start();

            if fail {
                break;
            }

            self.head = new_head;
            self.tail = new_tail;

            if self.handle_self_intersections() {
                n_iter += 1;
                go_back = true;
            }

            if !go_back && self.handle_pullback() {
                n_iter += 1;
                self.head.line_mut().clear();
                go_back = true;
            }

            i += 1;
        }

        if !fail && self.settings.follow_mouse() && !self.optimize_tail_head_transition(world) {
            self.merge_head();
        }

        self.last_p_end = Some(p);
    }

    /// `route`.
    fn route(&mut self, world: &mut World, p: Vector2I) -> bool {
        self.route_step(world, p);
        if self.head.point_count() == 0 {
            return false;
        }
        self.head.clast_point() == p
    }

    /// `Trace`.
    fn trace(&self) -> Line {
        let mut l = self.tail.cline().clone();
        l.append_chain(self.head.cline());
        if l.point_count() > 2 {
            l.simplify2(true);
        }
        let mut tmp = self.head.clone();
        tmp.set_shape(l);
        tmp
    }

    /// `buildInitialLine`.
    fn build_initial_line(
        &mut self,
        world: &mut World,
        p: Vector2I,
        head: &mut Line,
        mode: PnsMode,
        force_no_via: bool,
    ) -> bool {
        use crate::direction45::CornerMode;

        let guessed_dir = self.mouse_trail.get_posture(p);
        let mut corner_mode = self.settings.corner_mode;
        if self.ortho_mode {
            corner_mode = CornerMode::Mitered45;
        }

        let mut l;
        if self.p_start == p {
            l = ShapeLineChain::new();
        } else if self.settings.free_angle_mode && mode == PnsMode::MarkObstacles {
            l = ShapeLineChain::new();
            l.append(self.p_start);
            l.append(p);
        } else {
            if self.tail.point_count() == 0 {
                l = guessed_dir.build_initial_trace(self.p_start, p, false, corner_mode);
            } else {
                l = self.direction.build_initial_trace(self.p_start, p, false, corner_mode);
            }

            if l.segment_count() > 1 && self.ortho_mode {
                let new_last = l.csegment(0).line_project(l.clast_point());
                l.remove(-1, -1);
                l.set_point(1, new_last);
            }
        }

        head.base.set_layer(self.current_layer);
        head.set_shape(l);

        if !self.placing_via || force_no_via {
            return true;
        }

        let mut v = self.make_via(p);
        v.base.net = head.base.net;

        if mode == PnsMode::MarkObstacles {
            head.append_via(&v);
            return true;
        }

        let coll_mask = if mode == PnsMode::Walkaround {
            ITEM_ANY_T
        } else {
            ITEM_SOLID_T
        };
        let iter_limit = self.settings.via_force_prop_iteration_limit;

        for attempt in 0..2 {
            let mut lead = p - self.p_start;
            if attempt == 1 {
                if let Some(lpe) = self.last_p_end {
                    lead = p - lpe;
                }
            }

            let mut force = Vector2I::new(0, 0);
            if v.pushout_force(world, self.current_node, lead, &mut force, coll_mask, iter_limit) {
                let line = guessed_dir.build_initial_trace(
                    self.p_start,
                    p + force,
                    false,
                    corner_mode,
                );
                *head = Line::with_shape(head, line);
                v.set_pos(v.pos() + force);
                head.append_via(&v);
                return true;
            }
        }

        false
    }

    // --- topology edits -----------------------------------------------------

    /// `SplitAdjacentSegments`.
    pub fn split_adjacent_segments(
        &self,
        world: &mut World,
        node: NodeId,
        seg: Option<ItemId>,
        p: Vector2I,
    ) -> bool {
        let Some(seg_id) = seg else {
            return false;
        };
        let (a, b, base) = match world.arena().get(seg_id) {
            Some(ItemData::Segment(s)) => (s.seg().a, s.seg().b, s.clone_item()),
            _ => return false,
        };

        let joint = world.find_joint_for_item(node, p, seg_id).cloned();
        if let Some(jt) = joint {
            if jt.link_count(-1, world.arena()) >= 1 {
                return false;
            }
        }

        let mut s0 = base.clone_item();
        let mut s1 = base;
        s0.set_ends(a, p);
        s1.set_ends(p, b);

        world.remove_item(node, seg_id);
        world.add_segment(node, s0, true);
        world.add_segment(node, s1, true);
        true
    }
}

impl PlacementAlgo for LinePlacer {
    fn start(&mut self, world: &mut World, p: Vector2I, start_item: Option<ItemId>) -> bool {
        self.placement_correct = false;
        self.current_start = p;
        self.fix_start = p;
        self.current_end = p;
        self.current_net = match start_item {
            Some(id) => world.arena().view(id).net().unwrap_or(NetHandle(0)),
            None => self.iface.orphaned_net_handle(),
        };
        self.start_item = start_item;
        self.placing_via = false;
        self.chained_placement = false;
        self.fixed_tail.clear();
        self.end_item = None;

        self.set_initial_direction(self.settings.initial_direction());

        self.init_placement(world);

        let mut last_seg_dir = Direction45::default();
        if let Some(id) = start_item {
            if let Some(ItemData::Segment(s)) = world.arena().get(id) {
                let seg = s.seg();
                if p == seg.a {
                    last_seg_dir = Direction45::from_seg(&seg.reversed(), false);
                } else if p == seg.b {
                    last_seg_dir = Direction45::from_seg(&seg, false);
                }
            }
        }

        self.mouse_trail.clear();
        self.mouse_trail.add_trail_point(p);
        self.mouse_trail.set_tolerance(self.head.width());
        self.mouse_trail
            .set_default_directions(self.initial_direction, Direction45::default());
        self.mouse_trail
            .set_mouse_disabled(!self.settings.auto_posture);
        let _ = last_seg_dir;

        let n = if self.mode() == PnsMode::Shove {
            self.shove.as_ref().map(|s| s.current_node()).unwrap_or(self.current_node)
        } else {
            self.current_node
        };
        self.fixed_tail
            .add_stage(self.fix_start, self.current_layer, self.placing_via, self.direction, n);

        true
    }

    fn r#move(&mut self, world: &mut World, p: Vector2I, end_item: Option<ItemId>) -> bool {
        let ei_depth = end_item
            .and_then(|id| world.owner_node_of(id))
            .map(|n| world.depth(n))
            .unwrap_or(-1);

        if let Some(ln) = self.last_node.take() {
            world.destroy_branch(ln);
        }

        self.end_item = end_item;

        let reaches_end = self.route(world, p);

        if self.placing_via && p == self.p_start && !self.head.ends_with_via() {
            let mut fallback = self.make_via(p);
            fallback.base.net = Some(self.current_net);
            self.head.append_via(&fallback);
        }

        let mut current = self.trace();
        let split_point = if current.point_count() != 0 {
            current.clast_point()
        } else {
            self.p_start
        };

        if current.point_count() == 0 {
            self.current_end = self.p_start;
        } else {
            self.current_end = split_point;
        }

        let latest_node = self.current_node;
        let last = world.branch(latest_node);
        self.last_node = Some(last);

        if reaches_end && ei_depth >= 0 && end_item.is_some() && world.depth(latest_node) >= ei_depth
            && current.segment_count() != 0
        {
            if let Some(end) = end_item {
                if world.arena().view(end).net() == Some(self.current_net) {
                    self.split_adjacent_segments(world, last, Some(end), split_point);
                }
            }
            if self.settings.remove_loops {
                self.remove_loops(world, last, &mut current);
            }
        }

        self.mouse_trail.add_trail_point(p);
        true
    }

    fn fix_route(
        &mut self,
        world: &mut World,
        _p: Vector2I,
        end_item: Option<ItemId>,
        force_finish: bool,
    ) -> bool {
        let mut fix_all = self.settings.fix_all_segments;
        let mut real_end = false;

        let pl = self.trace();

        // Collision gate.
        if !self.settings.allow_drc_violations() {
            let check_node = if self.mode() == PnsMode::Shove {
                self.shove.as_ref().map(|s| s.current_node()).unwrap_or(self.current_node)
            } else {
                self.current_node
            };
            if let Some(obs) =
                world.check_colliding(check_node, &QueryHead::Line(&pl), ITEM_ANY_T)
            {
                let is_solid = match obs.item {
                    crate::pns_item::ItemHandle::World(id) => {
                        matches!(world.arena().get(id), Some(ItemData::Solid(_)))
                    }
                    _ => false,
                };
                if self.mode() != PnsMode::Shove || is_solid {
                    return false;
                }
            }
        }

        let l = pl.cline().clone();
        if l.segment_count() == 0 {
            // Empty line: only a via to commit.
            if !pl.ends_with_via() {
                return false;
            }
            if let Some(last) = self.last_node {
                if let Some(v) = pl.via_owned() {
                    let mut nv = v.clone_item();
                    nv.uid = crate::pns_segment::gen_next_uid();
                    world.add_via(last, nv);
                    if let Some(s) = self.shove.as_mut() {
                        s.add_locked_springback_node(last);
                    }
                }
            }
            self.idle = true;
            self.placement_correct = true;
            return true;
        }

        let p_last = l.clast_point();
        let mut p_pre_last = p_last;
        if l.point_count() > 2 {
            p_pre_last = l.cpoint(l.point_count() - 2);
        }

        if let Some(end) = end_item {
            if world.arena().view(end).net() == Some(self.current_net) {
                real_end = true;
            }
        }
        if force_finish {
            real_end = true;
        }

        if !fix_all && l.arc_count() > 0 {
            fix_all = true;
        }

        let last_dir_seg = if !fix_all && l.segment_count() > 1 {
            l.csegment(-2)
        } else {
            l.csegment(-1)
        };
        let d_last = Direction45::from_seg(&last_dir_seg, false);

        let last_v = if real_end || self.placing_via || fix_all {
            l.segment_count()
        } else {
            1.max(l.segment_count() - 1)
        };

        let last = match self.last_node {
            Some(n) => n,
            None => return false,
        };

        for i in 0..last_v {
            let mut seg = Segment::from_line(&pl, pl.cline().csegment(i));
            seg.set_width(pl.width());
            seg.base.set_layer(self.current_layer);
            seg.base.net = Some(self.current_net);
            world.add_segment(last, seg, false);
        }

        if pl.ends_with_via() {
            if let Some(v) = pl.via_owned() {
                let mut nv = v.clone_item();
                nv.uid = crate::pns_segment::gen_next_uid();
                world.add_via(last, nv);
            }
        }

        if !real_end {
            self.set_initial_direction(d_last);
            self.current_start = if self.placing_via || fix_all { p_last } else { p_pre_last };
            self.fixed_tail.add_stage(
                self.fix_start,
                self.current_layer,
                self.placing_via,
                self.direction,
                self.current_node,
            );
            self.fix_start = self.current_start;
            self.start_item = None;
            self.placing_via = false;
            self.chained_placement = !pl.ends_with_via();
            self.p_start = self.current_start;
            self.direction = self.initial_direction;
            self.head.line_mut().clear();
            self.tail.line_mut().clear();
            self.head.remove_via();
            self.tail.remove_via();
            self.current_node = last;
            self.last_node = Some(world.branch(last));

            if let Some(s) = self.shove.as_mut() {
                s.add_locked_springback_node(self.current_node);
            }

            let last_seg_dir = if pl.ends_with_via() {
                Direction45::default()
            } else {
                d_last
            };
            self.mouse_trail.clear();
            self.mouse_trail.set_tolerance(self.head.width());
            self.mouse_trail.add_trail_point(self.current_start);
            self.mouse_trail
                .set_default_directions(last_seg_dir, Direction45::default());
            self.placement_correct = true;
        } else {
            if let Some(s) = self.shove.as_mut() {
                if let Some(ln) = self.last_node {
                    s.add_locked_springback_node(ln);
                }
            }
            self.placement_correct = true;
            self.idle = true;
        }

        real_end
    }

    fn unfix_route(&mut self, world: &mut World) -> Option<Vector2I> {
        let st = self.fixed_tail.pop_stage()?;
        let mut ret = None;
        if self.head.point_count() != 0 {
            ret = Some(self.head.cpoint(0));
        }

        self.head.line_mut().clear();
        self.tail.line_mut().clear();
        self.start_item = None;
        self.p_start = st.pts[0].p;
        self.fix_start = self.p_start;
        self.direction = st.pts[0].direction;
        self.placing_via = st.pts[0].placing_vias;
        self.current_node = st.commit;
        self.current_layer = st.pts[0].layer;
        self.current_start = self.p_start;
        self.head.base.set_layer(self.current_layer);
        self.tail.base.set_layer(self.current_layer);
        self.head.remove_via();
        self.tail.remove_via();

        self.mouse_trail.clear();
        self.mouse_trail
            .set_default_directions(self.initial_direction, self.direction);
        self.mouse_trail.add_trail_point(self.p_start);

        if let Some(s) = self.shove.as_mut() {
            s.rewind_springback_to(world, self.current_node);
            s.unlock_springback_node(self.current_node);
        }

        if self.mode() == PnsMode::Shove {
            if let Some(s) = self.shove.as_ref() {
                self.current_node = s.current_node();
            }
            world.kill_children(self.current_node);
        }

        self.last_node = Some(world.branch(self.current_node));
        ret
    }

    fn has_placed_anything(&self) -> bool {
        self.placement_correct || self.fixed_tail.stage_count() > 1
    }

    fn commit_placement(&mut self, _world: &mut World) -> bool {
        // Returns the node the Router should commit (CurrentNode handles it).
        self.last_node = None;
        true
    }

    fn abort_placement(&mut self, world: &mut World) -> bool {
        world.kill_children(self.world);
        self.last_node = None;
        true
    }

    fn toggle_via(&mut self, enabled: bool) -> bool {
        self.placing_via = enabled;
        if !enabled {
            self.head.remove_via();
        }
        true
    }

    fn is_placing_via(&self) -> bool {
        self.placing_via
    }

    fn set_layer(&mut self, _world: &mut World, layer: i32) -> bool {
        if self.idle {
            self.current_layer = layer;
            true
        } else {
            false
        }
    }

    fn traces(&mut self, world: &World) -> ItemSet {
        self.current_trace = self.trace();
        let mut set = ItemSet::new();
        set.add_line(&self.current_trace, world.arena());
        set
    }

    fn current_start(&self) -> Vector2I {
        self.current_start
    }

    fn current_end(&self) -> Vector2I {
        self.current_end
    }

    fn current_nets(&self) -> Vec<NetHandle> {
        vec![self.current_net]
    }

    fn current_layer(&self) -> i32 {
        self.current_layer
    }

    fn current_node(&self, loops_removed: bool) -> NodeId {
        if loops_removed {
            if let Some(ln) = self.last_node {
                return ln;
            }
        }
        self.current_node
    }

    fn flip_posture(&mut self) {
        self.mouse_trail.flip_posture();
    }

    fn update_sizes(&mut self, sizes: &SizesSettings) {
        self.sizes = sizes.clone();
    }

    fn set_ortho_mode(&mut self, enabled: bool) {
        self.ortho_mode = enabled;
    }

    fn modified_nets(&self) -> Vec<NetHandle> {
        vec![self.current_net]
    }
}

impl LinePlacer {
    /// `initPlacement`.
    fn init_placement(&mut self, world: &mut World) {
        self.idle = false;
        self.head.line_mut().clear();
        self.tail.line_mut().clear();
        self.head.base.net = Some(self.current_net);
        self.tail.base.net = Some(self.current_net);
        self.head.base.set_layer(self.current_layer);
        self.tail.base.set_layer(self.current_layer);
        self.head.set_width(self.sizes.track_width);
        self.tail.set_width(self.sizes.track_width);
        self.head.remove_via();
        self.tail.remove_via();

        self.last_p_end = None;
        self.p_start = self.current_start;
        self.direction = self.initial_direction;

        let root = world.root();
        world.kill_children(root);
        let root_node = world.branch(root);

        self.split_adjacent_segments(world, root_node, self.start_item, self.current_start);

        self.world = root_node;
        self.last_node = None;
        self.current_node = root_node;

        let shove_node = world.branch(root_node);
        self.shove = Some(Shove::new(shove_node));
    }

    /// `removeLoops` — simplified port: assemble the latest line, find lines
    /// between its joints, and remove non-locked concurrent lines.
    fn remove_loops(&mut self, world: &mut World, node: NodeId, latest: &mut Line) {
        if latest.segment_count() == 0 {
            return;
        }
        if latest.cline().cpoint(0) == latest.cline().clast_point() {
            return;
        }
        latest.clear_links();
        world.add_line(node, latest, true);

        let mut to_erase: Vec<ItemId> = Vec::new();

        for s in 0..latest.link_count() {
            let Some(seg) = latest.get_link(s) else {
                continue;
            };
            let our_line = world.assemble_line(node, seg, None, false, false, false);
            let (mut a, mut b) = world.find_line_ends(node, &our_line);
            let same = match (&a, &b) {
                (Some(ja), Some(jb)) => ja.tag() == jb.tag(),
                _ => false,
            };
            if same {
                let (a2, b2) = world.find_line_ends(node, latest);
                a = a2;
                b = b2;
            }
            let (Some(ja), Some(jb)) = (a, b) else {
                continue;
            };
            let lines = world.find_lines_between_joints(node, &ja, &jb);

            for line in &lines {
                if !line.contains_link(seg) && line.segment_count() != 0 {
                    if line.has_locked_segments(world.arena()) {
                        continue;
                    }
                    for ss in line.links() {
                        to_erase.push(*ss);
                    }
                }
            }
        }

        for s in to_erase {
            world.remove_item(node, s);
        }
        world.remove_line(node, latest);
    }
}
