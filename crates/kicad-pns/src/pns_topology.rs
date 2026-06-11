//! Port of `pns_topology.h/.cpp` — `TOPOLOGY`, the connectivity/topology
//! helpers used by the placers, the tuner and the walkaround.
//!
//! In C++ `TOPOLOGY` wraps a `NODE*`; here it borrows a [`World`] + a
//! [`NodeId`]. Methods that need to branch the world (e.g.
//! [`Topology::nearest_unconnected_anchor_point`]) take `&mut World`; the
//! read-only walkers take `&World`.
//!
//! ## Board-dependent pieces (documented gaps)
//!
//! `AssembleTuningPath`'s pad-exit / via-clip trimming and `findLinesFromVia`'s
//! "anchor inside via pad" test call into `LENGTH_DELAY_CALCULATION`
//! (`OptimiseTraceInPad`/`OptimiseTraceInVia`/`IsPointInsideViaPad`) and need a
//! `ROUTER_IFACE` for PNS→board layer mapping. Those live behind the
//! [`RouterIface`] trait; its default implementation performs **no** trimming
//! (returning the geometry unchanged), so the path-assembly structure — the DFS
//! over vias, the gap-removal bookkeeping, the intermediate-pad scan — is
//! ported and exercised, while the actual clip geometry is supplied by the
//! board-backed iface in a later agent. `// NOTE(kicad parity)` markers flag
//! each spot.
//!
//! `AssembleDiffPair` needs `commonParallelProjection` (in `pns_diff_pair.cpp`,
//! not yet ported) and arc parallelism helpers; only the [`DiffPair`] result
//! aggregate is provided here. The full algorithm is deferred to the diff-pair
//! placer agent.

use std::collections::{HashSet, VecDeque};

use kicad_math::{ShapeLineChain, Vector2I};

use crate::pns_item::{ItemId, ARC_T, SEGMENT_T, VIA_T};
use crate::pns_itemset::{ItemSet, SetEntry};
use crate::pns_joint::Joint;
use crate::pns_layerset::LayerRange;
use crate::pns_line::Line;
use crate::pns_node::{CollisionSearchOptions, NodeId, Obstacles, QueryHead, World};
use crate::Kind;

/// `ROUTER_IFACE` surface needed by [`Topology::assemble_tuning_path`].
///
/// The board-backed implementation maps PNS layers to board layers and clips
/// traces inside pads/vias for length-tuning. The default does nothing (no
/// board): trimming is a no-op, which preserves topology while leaving the
/// geometry untouched.
pub trait RouterIface {
    /// `OptimiseTraceInPad`: trim the part of `slc` that runs inside the pad
    /// hit at `pad_anchor` (the SOLID's anchor), replacing it with a straight
    /// run to the pad anchor. Default: no-op.
    fn optimise_trace_in_pad(&self, _slc: &mut ShapeLineChain, _pad_anchor: Vector2I, _layer: i32) {}

    /// `OptimiseTraceInVia`: trim the in-via portion of `slc` toward
    /// `via_center`. Default: no-op.
    fn optimise_trace_in_via(&self, _slc: &mut ShapeLineChain, _via_center: Vector2I, _layer: i32) {}

    /// `IsPointInsideViaPad`: whether `p` lies inside the via's pad on the
    /// trace's layer. Default uses the via's PNS shape (the C++ fallback path).
    fn is_point_inside_via_pad(&self, _p: Vector2I, _via_center: Vector2I, _via_radius: i32) -> bool {
        false
    }
}

/// A `RouterIface` that performs no board-backed trimming.
#[derive(Default, Clone, Copy)]
pub struct NullRouterIface;

impl RouterIface for NullRouterIface {}

/// `TOPOLOGY::CLUSTER`
#[derive(Default, Clone)]
pub struct Cluster {
    /// `m_key`
    pub key: Option<ItemId>,
    /// `m_items`
    pub items: Vec<ItemId>,
}

/// `PNS::TOPOLOGY`
pub struct Topology<'a> {
    world: &'a World,
    node: NodeId,
}

/// `TOPOLOGY::PATH_RESULT`
#[derive(Default)]
struct PathResult {
    items: ItemSet,
    end: Option<Joint>,
    length: i64,
}

/// `TOPOLOGY::WALK_RESULT`
#[derive(Default)]
struct WalkResult {
    items: ItemSet,
    /// `m_endPad`
    end_pad: Option<ItemId>,
    /// `m_length` (the C++ initialises this to -1).
    length: i64,
}

impl<'a> Topology<'a> {
    pub fn new(world: &'a World, node: NodeId) -> Self {
        Topology { world, node }
    }

    // ---- connectivity -----------------------------------------------------

    /// `ConnectedJoints( aStart )` — BFS over segment-linked joints.
    pub fn connected_joints(&self, start: &Joint) -> Vec<Joint> {
        let mut search_queue: VecDeque<Joint> = VecDeque::new();
        // C++ uses a `std::set<const JOINT*>`; we key processed joints by
        // (pos, net) which is the joint's identity (JointTag) plus layers.
        let mut processed: Vec<Joint> = Vec::new();

        search_queue.push_back(start.clone());
        processed.push(start.clone());

        while let Some(current) = search_queue.pop_front() {
            for item in current.link_list() {
                let view = self.world.arena().view(item);
                if !view.of_kind(SEGMENT_T) {
                    continue;
                }

                let a = self.world.find_joint_for_item(self.node, view.anchor(0), item).cloned();
                let b = self.world.find_joint_for_item(self.node, view.anchor(1), item).cloned();

                let (Some(a), Some(b)) = (a, b) else { continue };

                let next = if joint_eq(&a, &current) { b } else { a };

                if !processed.iter().any(|j| joint_eq(j, &next)) {
                    processed.push(next.clone());
                    search_queue.push_back(next);
                }
            }
        }

        processed
    }

    /// `NearestUnconnectedItem( aStart, aAnchor, aKindMask )`
    pub fn nearest_unconnected_item(
        &self,
        start: &Joint,
        anchor_out: Option<&mut i32>,
        kind_mask: i32,
    ) -> Option<ItemId> {
        let net = start.net()?;
        let mut disconnected: HashSet<ItemId> = self
            .world
            .all_items_in_net(self.node, net, crate::pns_item::ANY_T)
            .into_iter()
            .collect();

        for jt in self.connected_joints(start) {
            for link in jt.link_list() {
                disconnected.remove(&link);
            }
        }

        // Deterministic iteration (C++ is heap-pointer-ordered).
        let mut sorted: Vec<ItemId> = disconnected.into_iter().collect();
        sorted.sort();

        let mut best_dist = i64::MAX;
        let mut best: Option<ItemId> = None;
        let mut best_anchor = 0;

        for item in sorted {
            let view = self.world.arena().view(item);
            if !view.of_kind(kind_mask) {
                continue;
            }

            for i in 0..view.anchor_count() {
                let p = view.anchor(i);
                let d = (p - start.pos()).euclidean_norm() as i64;

                if d < best_dist {
                    best_dist = d;
                    best = Some(item);
                    best_anchor = i;
                }
            }
        }

        if let Some(a) = anchor_out {
            *a = best_anchor;
        }

        best
    }

    /// `NearestUnconnectedAnchorPoint( aTrack, aPoint, aLayers, aItem )` —
    /// needs to branch the world to add the temp track.
    #[allow(clippy::type_complexity)]
    pub fn nearest_unconnected_anchor_point(
        world: &mut World,
        node: NodeId,
        track: &Line,
    ) -> Option<(Vector2I, LayerRange, ItemId)> {
        if track.point_count() == 0 {
            return None;
        }

        let tmp = world.branch(node);

        let mut track_copy = track.clone_item(world.arena());
        track_copy.clear_links();
        world.add_line(tmp, &mut track_copy, false);

        let last = track_copy.clast_point();
        let jt = world.find_joint_for_line(tmp, last, &track_copy).cloned();

        let result = (|| {
            let jt = jt?;

            let net_code = world
                .rule_resolver()
                .map(|r| r.net_code(jt.net()))
                .unwrap_or(-1);

            if net_code <= 0 {
                return None;
            }

            let link_count = jt.link_list().len();

            if (!track_copy.ends_with_via() && link_count >= 2)
                || (track_copy.ends_with_via() && link_count >= 3)
            {
                // we got something connected
                let end = jt.pos();
                let layers = jt.layers();
                let item = *jt.link_list().first()?;
                Some((end, layers, item))
            } else {
                let topo = Topology::new(world, tmp);
                let mut anchor = 0;
                let it = topo.nearest_unconnected_item(&jt, Some(&mut anchor), crate::pns_item::ANY_T)?;
                let view = world.arena().view(it);
                let end = view.anchor(anchor);
                let layers = view.layers();
                Some((end, layers, it))
            }
        })();

        world.kill_children(node);
        result
    }

    /// `LeadingRatLine( aTrack, aRatLine )`
    pub fn leading_rat_line(world: &mut World, node: NodeId, track: &Line) -> Option<ShapeLineChain> {
        let (end, _layers, _item) =
            Topology::nearest_unconnected_anchor_point(world, node, track)?;

        let mut rat = ShapeLineChain::new();
        rat.append(track.clast_point());
        rat.append(end);
        Some(rat)
    }

    // ---- SimplifyLine -----------------------------------------------------

    /// `SimplifyLine( aLine )` — removes redundant vertices from a linked
    /// line, replacing it in the world if it actually simplified.
    pub fn simplify_line(world: &mut World, node: NodeId, line: &Line) -> bool {
        if !line.is_linked() || line.segment_count() == 0 {
            return false;
        }

        let Some(root) = line.get_link(0) else { return false };

        let mut l = world.assemble_line(node, root, None, false, false, false);
        let mut simplified = l.cline().clone();
        simplified.simplify2(false);

        if simplified.point_count() != l.point_count() {
            world.remove_line(node, &mut l);
            let mut lnew = l.clone_item(world.arena());
            lnew.set_shape(simplified);
            world.add_line(node, &mut lnew, false);
            return true;
        }

        false
    }

    // ---- AssembleTrivialPath ----------------------------------------------

    /// `followBranch` — iterative DFS that finds the *longest* dangling branch
    /// from `start_joint`, ignoring the item `prev` and everything in
    /// `visited`. Returns the accumulated path items and the terminal joint.
    fn follow_branch(
        &self,
        start_joint: &Joint,
        prev: Option<ItemId>,
        visited: &HashSet<ItemId>,
        follow_locked_segments: bool,
    ) -> PathResult {
        let mut best = PathResult { end: Some(start_joint.clone()), ..Default::default() };

        struct State {
            joint: Joint,
            prev: Option<ItemId>,
            path_items: ItemSet,
            path_length: i64,
            visited_joints: Vec<Joint>,
        }

        let mut stack: Vec<State> = Vec::new();
        stack.push(State {
            joint: start_joint.clone(),
            prev,
            path_items: ItemSet::new(),
            path_length: 0,
            visited_joints: vec![start_joint.clone()],
        });

        while let Some(current) = stack.pop() {
            let joint = current.joint;
            let links = joint.link_list();

            // Check for a via at this joint (added to the branch path).
            let via = links.iter().copied().find(|link| {
                self.world.arena().view(*link).of_kind(VIA_T) && !visited.contains(link)
            });

            let mut found_branch = false;

            for link in &links {
                let view = self.world.arena().view(*link);
                if !view.of_kind(SEGMENT_T | ARC_T) {
                    continue;
                }
                if Some(*link) == current.prev {
                    continue;
                }
                if visited.contains(link) {
                    continue;
                }

                let mut l =
                    self.world
                        .assemble_line(self.node, *link, None, false, follow_locked_segments, false);

                if l.cpoint(0) != joint.pos() {
                    l.reverse();
                }

                let Some(next_joint) =
                    self.world.find_joint_for_line(self.node, l.clast_point(), &l).cloned()
                else {
                    continue;
                };

                if current.visited_joints.iter().any(|j| joint_eq(j, &next_joint)) {
                    continue;
                }

                found_branch = true;

                let mut next_path = current.path_items.clone();
                if let Some(v) = via {
                    next_path.add(v);
                }
                next_path.add_line(&l, self.world.arena());

                let mut next_visited = current.visited_joints.clone();
                next_visited.push(next_joint.clone());

                stack.push(State {
                    joint: next_joint,
                    prev: l.links().last().copied(),
                    path_items: next_path,
                    path_length: current.path_length + l.cline().length(),
                    visited_joints: next_visited,
                });
            }

            if !found_branch && current.path_length > best.length {
                best.length = current.path_length;
                best.end = Some(joint);
                best.items = current.path_items;
            }
        }

        best
    }

    /// `followTrivialPath` — assembles the longest path through `line` by
    /// walking both ends, returning the items in order and the terminal joints.
    #[allow(clippy::type_complexity)]
    fn follow_trivial_path(
        &self,
        line: &Line,
        follow_locked_segments: bool,
    ) -> (ItemSet, Option<Joint>, Option<Joint>) {
        let mut path = ItemSet::new();
        path.add_line(line, self.world.arena());

        let mut visited: HashSet<ItemId> = HashSet::new();
        for link in line.links() {
            visited.insert(*link);
        }

        let jt_a = self.world.find_joint_for_line(self.node, line.cpoint(0), line).cloned();
        let jt_b =
            self.world.find_joint_for_line(self.node, line.clast_point(), line).cloned();

        let left = match &jt_a {
            Some(j) => self.follow_branch(j, line.links().first().copied(), &visited, follow_locked_segments),
            None => PathResult::default(),
        };
        let right = match &jt_b {
            Some(j) => self.follow_branch(j, line.links().last().copied(), &visited, follow_locked_segments),
            None => PathResult::default(),
        };

        let term_a = left.end.clone();
        let term_b = right.end.clone();

        // Prepend the left branch (in C++ each item is prepended in order).
        for entry in left.items.items() {
            prepend_entry(&mut path, entry);
        }

        for entry in right.items.items() {
            add_entry(&mut path, entry);
        }

        (path, term_a, term_b)
    }

    /// `AssembleTrivialPath( aStart, aTerminalJoints, aFollowLockedSegments )`
    #[allow(clippy::type_complexity)]
    pub fn assemble_trivial_path(
        &self,
        start: ItemId,
        follow_locked_segments: bool,
    ) -> (ItemSet, Option<Joint>, Option<Joint>) {
        let start_view = self.world.arena().view(start);
        let mut seg: Option<ItemId> = None;

        if start_view.kind() == Kind::Via {
            let pos = start_view.anchor(0);
            let jt = self.world.find_joint_for_item(self.node, pos, start);

            match jt {
                Some(jt) if jt.is_non_fanout_via(self.world.arena()) => {
                    for item in jt.link_list() {
                        if self.world.arena().view(item).of_kind(SEGMENT_T | ARC_T) {
                            seg = Some(item);
                            break;
                        }
                    }
                }
                _ => return (ItemSet::new(), None, None),
            }
        } else if start_view.of_kind(SEGMENT_T | ARC_T) {
            seg = Some(start);
        }

        let Some(seg) = seg else {
            return (ItemSet::new(), None, None);
        };

        let l = self.world.assemble_line(self.node, seg, None, false, follow_locked_segments, false);

        self.follow_trivial_path(&l, follow_locked_segments)
    }

    // ---- AssembleTuningPath -----------------------------------------------

    /// `findLinesFromVia` — assemble the lines hanging off a via, keeping only
    /// those with at least one anchor inside the via pad.
    ///
    /// NOTE(kicad parity): without a `PCB_VIA` parent the C++ falls back to the
    /// via's PNS shape collision (`shape->Collide(anchor, 0)`); a via shape is a
    /// circle so we test the centre distance against the radius. The board-aware
    /// `IsPointInsideViaPad` path lands with the board iface.
    fn find_lines_from_via(&self, via: ItemId, visited: &HashSet<ItemId>) -> Vec<Line> {
        let mut result = Vec::new();

        let via_view = self.world.arena().view(via);
        let crate::ItemView::Via(v) = via_view else { return result };
        let net = v.base.net;
        let via_pos = v.pos();
        let via_radius = v.diameter(v.base.layers.start()) / 2;

        let opts = CollisionSearchOptions {
            different_nets_only: false,
            override_clearance: 0,
            kind_mask: SEGMENT_T | ARC_T,
            ..Default::default()
        };

        let mut obstacles = Obstacles::new();
        self.world.query_colliding(self.node, &QueryHead::Via(v), &mut obstacles, &opts);

        let mut assembled: HashSet<ItemId> = HashSet::new();

        // Deterministic order (C++ iterates an OBSTACLE set keyed by pointers).
        let mut obs_items: Vec<ItemId> = obstacles
            .iter()
            .filter_map(|o| match o.item {
                crate::ItemHandle::World(id) => Some(id),
                _ => None,
            })
            .collect();
        obs_items.sort();

        for linked in obs_items {
            let lv = self.world.arena().view(linked);
            if lv.net() != net {
                continue;
            }
            if visited.contains(&linked) || assembled.contains(&linked) {
                continue;
            }

            let anchor0 = lv.anchor(0);
            let anchor1 = lv.anchor(1);

            let inside = |p: Vector2I| (p - via_pos).euclidean_norm() <= via_radius;

            if !inside(anchor0) && !inside(anchor1) {
                continue;
            }

            let l = self.world.assemble_line(self.node, linked, None, false, true, false);
            for link in l.links() {
                assembled.insert(*link);
            }
            result.push(l);
        }

        result
    }

    /// `walkTuningPath` — iterative DFS that hops across vias collecting the
    /// longest path that ends at a pad (the meander-tuning length walk).
    fn walk_tuning_path(
        &self,
        iface: &dyn RouterIface,
        start_line: &Line,
        start_from_back: bool,
        visited: &HashSet<ItemId>,
    ) -> WalkResult {
        // NOTE(kicad parity): WALK_RESULT::m_length starts at -1, so even a
        // zero-length walk (pad immediately at the endpoint) registers.
        let mut best = WalkResult { length: -1, ..Default::default() };
        let net = start_line.base.net;

        struct State {
            endpoint: Vector2I,
            path_items: ItemSet,
            path_length: i64,
            visited: HashSet<ItemId>,
        }

        let mut stack: Vec<State> = Vec::new();
        stack.push(State {
            endpoint: if start_from_back { start_line.clast_point() } else { start_line.cpoint(0) },
            path_items: ItemSet::new(),
            path_length: 0,
            visited: visited.clone(),
        });

        while let Some(mut current) = stack.pop() {
            let hits = self.world.hit_test(self.node, current.endpoint);

            // Pad terminates the walk.
            let mut pad: Option<ItemId> = None;
            for id in hits.ids() {
                let v = self.world.arena().view(id);
                if v.kind() == Kind::Solid && v.net() == net && !current.visited.contains(&id) {
                    pad = Some(id);
                    break;
                }
            }

            if let Some(pad) = pad {
                if current.path_length > best.length {
                    best.length = current.path_length;
                    best.items = current.path_items;
                    best.end_pad = Some(pad);
                }
                continue;
            }

            // Otherwise look for a via to hop across.
            let mut via: Option<ItemId> = None;
            for id in hits.ids() {
                let v = self.world.arena().view(id);
                if v.kind() == Kind::Via
                    && v.net() == net
                    && !v.is_virtual()
                    && !current.visited.contains(&id)
                {
                    via = Some(id);
                    break;
                }
            }

            if let Some(via) = via {
                current.visited.insert(via);

                let continuations = self.find_lines_from_via(via, &current.visited);

                let via_center = match self.world.arena().view(via) {
                    crate::ItemView::Via(vv) => vv.pos(),
                    _ => current.endpoint,
                };

                for cont_line in &continuations {
                    let ep = current.endpoint;
                    let start_near_via = (cont_line.cpoint(0) - ep).squared_euclidean_norm()
                        <= (cont_line.clast_point() - ep).squared_euclidean_norm();

                    let forward_endpoint =
                        if start_near_via { cont_line.clast_point() } else { cont_line.cpoint(0) };

                    // NOTE(kicad parity): board path clips the in-via portion to
                    // recompute the length; the iface default leaves it as-is.
                    let mut clipped = cont_line.cline().clone();
                    iface.optimise_trace_in_via(&mut clipped, via_center, cont_line.base.layers.start());
                    let cont_length = clipped.length();

                    let mut next_items = current.path_items.clone();
                    next_items.add(via);
                    next_items.add_line(cont_line, self.world.arena());

                    let mut next_visited = current.visited.clone();
                    for link in cont_line.links() {
                        next_visited.insert(*link);
                    }

                    stack.push(State {
                        endpoint: forward_endpoint,
                        path_items: next_items,
                        path_length: current.path_length + cont_length,
                        visited: next_visited,
                    });
                }

                if continuations.is_empty() && current.path_length > best.length {
                    best.length = current.path_length;
                    best.items = current.path_items;
                    best.items.add(via);
                    best.end_pad = None;
                }
            } else if current.path_length > best.length {
                best.length = current.path_length;
                best.items = current.path_items;
                best.end_pad = None;
            }
        }

        best
    }

    /// `AssembleTuningPath( aRouterIface, aStart, aStartPad, aEndPad )`
    ///
    /// Like [`Self::assemble_trivial_path`] but follows the track-length
    /// algorithm: it walks across vias collecting the full electrical path and
    /// trims the portions that run inside pads/vias (via `iface`). Returns the
    /// ordered path plus the start/end pad solids if found.
    #[allow(clippy::type_complexity)]
    pub fn assemble_tuning_path(
        &self,
        iface: &dyn RouterIface,
        start: ItemId,
    ) -> (ItemSet, Option<ItemId>, Option<ItemId>) {
        let start_view = self.world.arena().view(start);
        let mut seg: Option<ItemId> = None;

        if start_view.kind() == Kind::Via {
            let pos = start_view.anchor(0);
            let jt = self.world.find_joint_for_item(self.node, pos, start);

            if let Some(jt) = jt {
                if jt.is_non_fanout_via(self.world.arena()) {
                    for item in jt.link_list() {
                        if self.world.arena().view(item).of_kind(SEGMENT_T | ARC_T) {
                            seg = Some(item);
                            break;
                        }
                    }
                }
            }

            if seg.is_none() {
                let continuations = self.find_lines_from_via(start, &HashSet::new());
                if continuations.is_empty() {
                    return (ItemSet::new(), None, None);
                }
                for link in continuations[0].links() {
                    if self.world.arena().view(*link).of_kind(SEGMENT_T | ARC_T) {
                        seg = Some(*link);
                        break;
                    }
                }
            }
        } else if start_view.of_kind(SEGMENT_T | ARC_T) {
            seg = Some(start);
        }

        let Some(seg) = seg else {
            return (ItemSet::new(), None, None);
        };

        let l = self.world.assemble_line(self.node, seg, None, false, true, false);

        let mut visited: HashSet<ItemId> = HashSet::new();
        for link in l.links() {
            visited.insert(*link);
        }

        let left = self.walk_tuning_path(iface, &l, false, &visited);
        let right = self.walk_tuning_path(iface, &l, true, &visited);

        let mut path = ItemSet::new();
        for entry in left.items.items() {
            prepend_entry(&mut path, entry);
        }
        path.add_line(&l, self.world.arena());
        for entry in right.items.items() {
            add_entry(&mut path, entry);
        }

        // Pad-exit trimming. The C++ keys pads by `PAD*`; here by SOLID id.
        let pad_a = left.end_pad.filter(|id| self.world.arena().view(*id).kind() == Kind::Solid);
        let pad_b = right.end_pad.filter(|id| self.world.arena().view(*id).kind() == Kind::Solid);

        if pad_a.is_none() && pad_b.is_none() {
            return (path, None, None);
        }

        let process_pad = |path: &mut ItemSet, pad: ItemId| {
            let anchor = self.world.arena().view(pad).anchor(0);
            for entry in path.items_mut() {
                if let SetEntry::Line(line) = entry {
                    let layer = line.base.layers.start();
                    iface.optimise_trace_in_pad(line.line_mut(), anchor, layer);
                }
            }
        };

        if let Some(pad) = pad_a {
            process_pad(&mut path, pad);
        }
        if let Some(pad) = pad_b {
            process_pad(&mut path, pad);
        }

        let mut processed_pads: HashSet<ItemId> = HashSet::new();
        if let Some(p) = pad_a {
            processed_pads.insert(p);
        }
        if let Some(p) = pad_b {
            processed_pads.insert(p);
        }

        // Intermediate-pad scan: trim every other pad a line endpoint sits on.
        let endpoints: Vec<(Vector2I, Option<crate::NetHandle>)> = path
            .items()
            .iter()
            .filter_map(|e| match e {
                SetEntry::Line(l) => Some(vec![
                    (l.cpoint(0), l.base.net),
                    (l.clast_point(), l.base.net),
                ]),
                _ => None,
            })
            .flatten()
            .collect();

        for (pt, line_net) in endpoints {
            let hits = self.world.hit_test(self.node, pt);
            for id in hits.ids() {
                let v = self.world.arena().view(id);
                if v.kind() == Kind::Solid && v.net() == line_net {
                    if !processed_pads.contains(&id) {
                        process_pad(&mut path, id);
                        processed_pads.insert(id);
                    }
                    break;
                }
            }
        }

        (path, pad_a, pad_b)
    }

    // ---- AssembleCluster --------------------------------------------------

    /// `AssembleCluster( aStart, aLayer, aAreaExpansionLimit, aExcludedNet )`
    pub fn assemble_cluster(
        &self,
        start: ItemId,
        layer: i32,
        area_expansion_limit: f64,
        excluded_net: Option<crate::NetHandle>,
    ) -> Cluster {
        let mut cluster = Cluster { key: Some(start), items: Vec::new() };
        let mut pending: VecDeque<ItemId> = VecDeque::new();

        let opts = CollisionSearchOptions {
            different_nets_only: false,
            override_clearance: 0,
            ..Default::default()
        };

        pending.push_back(start);

        let mut cluster_bbox = match self.world.arena().view(start).shape(layer) {
            Some(s) => crate::pns_index::shape_ref_bbox(&s, 0),
            None => return cluster,
        };
        let initial_area = cluster_bbox.get_area();
        let mut processed: HashSet<ItemId> = HashSet::new();

        while let Some(top) = pending.pop_front() {
            if !processed.contains(&top) {
                cluster.items.push(top);
            }
            processed.insert(top);

            let mut obstacles = Obstacles::new();
            self.world.query_colliding(self.node, &QueryHead::Item(top), &mut obstacles, &opts);

            let top_view = self.world.arena().view(top);
            let top_net = top_view.net();

            for obs in &obstacles {
                let crate::ItemHandle::World(obs_id) = obs.item else { continue };
                let obs_view = self.world.arena().view(obs_id);

                let track_on_track = obs_view.net() != top_net
                    && obs_view.of_kind(SEGMENT_T)
                    && top_view.of_kind(SEGMENT_T);

                if track_on_track {
                    continue;
                }

                if excluded_net.is_some() && obs_view.net() == excluded_net {
                    continue;
                }

                if obs_view.of_kind(SEGMENT_T | ARC_T) && obs_view.layers().overlaps_layer(layer) {
                    let line = self.world.assemble_line(self.node, obs_id, None, false, false, false);
                    cluster_bbox.merge(&line.cline().bbox(0));
                } else if let Some(s) = obs_view.shape(layer) {
                    cluster_bbox.merge(&crate::pns_index::shape_ref_bbox(&s, 0));
                }

                let current_area = cluster_bbox.get_area();
                let area_ratio = current_area as f64 / (initial_area as f64 + 1.0);

                if area_expansion_limit > 0.0 && area_ratio > area_expansion_limit {
                    break;
                }

                let head_marker = obs_view.marker_simple() & crate::pns_item::MK_HEAD != 0;

                if !processed.contains(&obs_id)
                    && obs_view.layers().overlaps_layer(layer)
                    && !head_marker
                {
                    processed.insert(obs_id);
                    cluster.items.push(obs_id);
                    pending.push_back(obs_id);
                }
            }
        }

        cluster
    }

    /// `bool TOPOLOGY::AssembleDiffPair( ITEM* aStart, DIFF_PAIR& aPair )`
    ///
    /// Identifies the coupled net for `start`, finds the closest parallel
    /// same-layer/same-width item on it, assembles both P/N lines, computes the
    /// pair gap and fills `aPair`. Returns `None` when no coupled net or no
    /// coupled item can be found. Mirrors `pns_topology.cpp` (uses
    /// [`crate::pns_diff_pair::common_parallel_projection`]).
    pub fn assemble_diff_pair(&self, start: ItemId) -> Option<crate::pns_diff_pair::DiffPair> {
        use crate::pns_diff_pair::{common_parallel_projection, DiffPair, DP_PARALLELITY_THRESHOLD};

        let start_view = self.world.arena().view(start);
        let ref_net = start_view.net();
        let resolver = self.world.rule_resolver()?;
        let coupled_net = resolver.dp_coupled_net(ref_net)?;

        // Only LINKED_ITEMs (segment/arc/via) can start a DP; segments/arcs are
        // what we follow.
        if !start_view.of_kind(SEGMENT_T | ARC_T) {
            return None;
        }

        let start_layers = start_view.layers();
        let lp = self.world.assemble_line(self.node, start, None, false, true, false);

        // P-side items: the assembled line's links on the start layer.
        let mut p_items: Vec<ItemId> = Vec::new();
        for &item in lp.links() {
            let v = self.world.arena().view(item);
            if v.of_kind(SEGMENT_T | ARC_T) && layers_eq(v.layers(), start_layers) {
                p_items.push(item);
            }
        }

        // N-side candidate items: all coupled-net items on the start layer.
        let mut n_items: Vec<ItemId> = Vec::new();
        for item in self.world.all_items_in_net(self.node, coupled_net, crate::pns_item::ANY_T) {
            let v = self.world.arena().view(item);
            if v.of_kind(SEGMENT_T | ARC_T) && layers_eq(v.layers(), start_layers) {
                n_items.push(item);
            }
        }
        n_items.sort();

        // `aStart->Shape(-1)->Centre()`
        let target_point = match start_view.shape(-1) {
            Some(s) => crate::pns_index::shape_ref_bbox(&s, 0).get_center(),
            None => start_view.anchor(0),
        };

        let mut ref_item: Option<ItemId> = None;
        let mut coupled_item: Option<ItemId> = None;
        let mut min_dist_sq: i64 = i64::MAX;
        let mut min_dist_target_sq: i64 = i64::MAX;

        let find_n_item = |p_item: ItemId,
                               ref_item: &mut Option<ItemId>,
                               coupled_item: &mut Option<ItemId>,
                               min_dist_sq: &mut i64,
                               min_dist_target_sq: &mut i64| {
            let p_view = self.world.arena().view(p_item);
            for &n_item in &n_items {
                let n_view = self.world.arena().view(n_item);
                let mut dist_sq = i64::MAX;

                if n_view.kind() != p_view.kind() {
                    continue;
                }

                if p_view.kind() == Kind::Segment {
                    if n_view.width() != p_view.width() {
                        continue;
                    }
                    let (Some(p_seg), Some(n_seg)) =
                        (seg_of(&p_view), seg_of(&n_view))
                    else {
                        continue;
                    };

                    if !p_seg.approx_parallel(&n_seg, DP_PARALLELITY_THRESHOLD) {
                        continue;
                    }
                    if common_parallel_projection(p_seg, n_seg).is_none() {
                        continue;
                    }
                    dist_sq = n_seg.squared_distance_seg(&p_seg);
                } else if p_view.kind() == Kind::Arc {
                    if n_view.width() != p_view.width() {
                        continue;
                    }
                    let (Some((pc, pr)), Some((nc, nr))) =
                        (arc_center_radius(&p_view), arc_center_radius(&n_view))
                    else {
                        continue;
                    };
                    let center_diff = nc - pc;
                    let center_dist_sq = center_diff.squared_euclidean_norm();
                    if center_dist_sq > kicad_math::Seg::square(DP_PARALLELITY_THRESHOLD) {
                        continue;
                    }
                    let dr = pr - nr;
                    dist_sq = (dr * dr) as i64;
                }

                if dist_sq <= *min_dist_sq {
                    let dist_target_sq = match n_view.shape(-1) {
                        Some(s) => {
                            let c = crate::pns_index::shape_ref_bbox(&s, 0).get_center();
                            (c - target_point).squared_euclidean_norm()
                        }
                        None => i64::MAX,
                    };
                    if dist_target_sq < *min_dist_target_sq {
                        *min_dist_target_sq = dist_target_sq;
                        *min_dist_sq = dist_sq;
                        *ref_item = Some(p_item);
                        *coupled_item = Some(n_item);
                    }
                }
            }
        };

        find_n_item(
            start,
            &mut ref_item,
            &mut coupled_item,
            &mut min_dist_sq,
            &mut min_dist_target_sq,
        );

        // Fallback: scan items linked at the start item's joints.
        if coupled_item.is_none() {
            let mut links_to_test: Vec<ItemId> = Vec::new();
            let sv = self.world.arena().view(start);
            for i in 0..sv.anchor_count() {
                if let Some(jt) = self.world.find_joint_for_item(self.node, sv.anchor(i), start) {
                    for link in jt.link_list() {
                        if link != start && !links_to_test.contains(&link) {
                            links_to_test.push(link);
                        }
                    }
                }
            }
            links_to_test.sort();
            for link in links_to_test {
                find_n_item(
                    link,
                    &mut ref_item,
                    &mut coupled_item,
                    &mut min_dist_sq,
                    &mut min_dist_target_sq,
                );
            }
        }

        let coupled_item = coupled_item?;
        let _ = p_items;

        let mut ln = self.world.assemble_line(self.node, coupled_item, None, false, true, false);
        let mut lp = lp;

        if resolver.dp_net_polarity(ref_net) < 0 {
            std::mem::swap(&mut lp, &mut ln);
        }

        let mut gap = -1;

        if let Some(ref_id) = ref_item {
            let rv = self.world.arena().view(ref_id);
            let cv = self.world.arena().view(coupled_item);
            if rv.kind() == Kind::Segment {
                let ref_dir = rv.anchor(1) - rv.anchor(0);
                let displacement = rv.anchor(1) - cv.anchor(1);
                let cross = ref_dir.cross(displacement);
                let norm = ref_dir.euclidean_norm() as i64;
                if norm != 0 {
                    gap = (cross.unsigned_abs() / norm as u64) as i32 - lp.width();
                }
            } else if rv.kind() == Kind::Arc {
                if let (Some((_, rr)), Some((_, cr))) =
                    (arc_center_radius(&rv), arc_center_radius(&cv))
                {
                    let dr = rr - cr;
                    gap = dr.abs() as i32 - lp.width();
                }
            }
        }

        let width = lp.width();
        let layers = lp.base.layers;
        let mut pair = DiffPair::new(lp, ln);
        pair.set_width(width);
        pair.set_layers(layers);
        pair.set_gap(gap);

        Some(pair)
    }
}

/// `LAYER_RANGE` equality used by `AssembleDiffPair` (`Layers() == ...`).
fn layers_eq(a: LayerRange, b: LayerRange) -> bool {
    a.start() == b.start() && a.end() == b.end()
}

/// `SEGMENT::Seg()` via the view's effective shape.
fn seg_of(v: &crate::ItemView) -> Option<kicad_math::Seg> {
    match v.shape(-1)? {
        kicad_math::ShapeRef::Segment(s) => Some(*s.get_seg()),
        _ => None,
    }
}

/// `ARC::CArc().GetCenter()/GetRadius()` via the view's effective shape.
fn arc_center_radius(v: &crate::ItemView) -> Option<(Vector2I, f64)> {
    match v.shape(-1)? {
        kicad_math::ShapeRef::Arc(a) => Some((a.get_center(), a.get_radius())),
        _ => None,
    }
}

/// Joint identity (C++ compares `JOINT*`; here `(pos, net)` is the tag and
/// layers must overlap to be the *same* joint within a layer span).
fn joint_eq(a: &Joint, b: &Joint) -> bool {
    a.pos() == b.pos() && a.net() == b.net() && a.layers().overlaps(&b.layers())
}

fn prepend_entry(set: &mut ItemSet, entry: &SetEntry) {
    match entry {
        SetEntry::Item(id) => set.prepend(*id),
        SetEntry::Line(l) => set.items_mut().insert(0, SetEntry::Line(l.clone())),
    }
}

fn add_entry(set: &mut ItemSet, entry: &SetEntry) {
    match entry {
        SetEntry::Item(id) => set.add(*id),
        SetEntry::Line(l) => set.items_mut().push(SetEntry::Line(l.clone())),
    }
}
