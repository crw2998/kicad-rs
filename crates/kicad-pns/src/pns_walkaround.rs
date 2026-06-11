//! Port of `pns_walkaround.h/.cpp` — `WALKAROUND`, the iterative hull-following
//! router head. Given an initial `LINE` and a [`World`]/[`NodeId`], it walks the
//! line around every obstacle cluster on its path, producing up to three
//! candidate routes (clockwise, counter-clockwise, shortest).
//!
//! Mirrors the C++ exactly: the per-policy `ST_IN_PROGRESS`/`ST_DONE`/
//! `ST_STUCK`/`ST_ALMOST_DONE` status machine, the cluster assembly + hull walk
//! in `singleStep`, the shortest-path collision/length arbitration, the
//! iteration limit, the length-expansion early-out, and the post-walk
//! start/end-point policy fixups. `// NOTE(kicad parity)` flags the few spots
//! where the no-`ROUTER`/no-debug architecture changes the shape but not the
//! behaviour.

use std::collections::HashSet;

use kicad_math::ShapeLineChain;

use crate::direction45::CornerMode;
use crate::pns_item::{ItemId, ItemView, ANY_T, SOLID_T};
use crate::pns_line::Line;
use crate::pns_node::{CollisionSearchOptions, NodeId, Obstacle, Obstacles, QueryHead, World};
use crate::pns_topology::{Cluster, Topology};

const MAX_WALK_POLICIES: usize = 3;

/// `WALKAROUND::STATUS`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// `ST_IN_PROGRESS`
    InProgress,
    /// `ST_ALMOST_DONE`
    AlmostDone,
    /// `ST_DONE`
    Done,
    /// `ST_STUCK`
    Stuck,
    /// `ST_NONE`
    None,
}

/// `WALKAROUND::WALK_POLICY`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WalkPolicy {
    /// `WP_CW`
    Cw = 0,
    /// `WP_CCW`
    Ccw = 1,
    /// `WP_SHORTEST`
    Shortest = 2,
}

/// `WALKAROUND::RESULT`
#[derive(Clone)]
pub struct WalkaroundResult {
    pub status: [Status; MAX_WALK_POLICIES],
    pub lines: [Line; MAX_WALK_POLICIES],
}

impl WalkaroundResult {
    fn new() -> Self {
        WalkaroundResult {
            status: [Status::None; MAX_WALK_POLICIES],
            lines: [Line::new(), Line::new(), Line::new()],
        }
    }

    /// Convenience: the line/status for a given policy.
    pub fn line(&self, policy: WalkPolicy) -> &Line {
        &self.lines[policy as usize]
    }

    pub fn status(&self, policy: WalkPolicy) -> Status {
        self.status[policy as usize]
    }
}

/// `PNS::WALKAROUND`
pub struct Walkaround {
    iteration: i32,
    iteration_limit: i32,
    item_mask: i32,
    force_winding: bool,
    force_cw: bool,
    restricted_set: HashSet<ItemId>,
    restricted_vertices: Vec<kicad_math::Vector2I>,
    length_limit_on: bool,
    use_shortest_path: bool,
    length_expansion_factor: f64,
    enabled_policies: [bool; MAX_WALK_POLICIES],
    processed_items: HashSet<ItemId>,
    current_result: WalkaroundResult,
    initial_length: f64,
}

impl Walkaround {
    /// `WALKAROUND( aWorld, aRouter )` — settings come from the world.
    pub fn new(world: &World) -> Self {
        Walkaround {
            iteration: 0,
            iteration_limit: world.settings.walkaround_iteration_limit,
            item_mask: ANY_T,
            force_winding: false,
            force_cw: false,
            restricted_set: HashSet::new(),
            restricted_vertices: Vec::new(),
            length_limit_on: true,
            use_shortest_path: false,
            length_expansion_factor: 10.0,
            // C++ default-enables all three policies via SetAllowedPolicies;
            // callers normally set this. We default to all-on so a bare Route
            // produces every policy, matching the RESULT shape.
            enabled_policies: [true; MAX_WALK_POLICIES],
            processed_items: HashSet::new(),
            current_result: WalkaroundResult::new(),
            initial_length: 0.0,
        }
    }

    /// `SetIterationLimit`
    pub fn set_iteration_limit(&mut self, limit: i32) {
        self.iteration_limit = limit;
    }

    /// `SetSolidsOnly`
    pub fn set_solids_only(&mut self, solids_only: bool) {
        self.item_mask = if solids_only { SOLID_T } else { ANY_T };
    }

    /// `SetItemMask`
    pub fn set_item_mask(&mut self, mask: i32) {
        self.item_mask = mask;
    }

    /// `SetForceWinding`
    pub fn set_force_winding(&mut self, enabled: bool, cw: bool) {
        self.force_cw = cw;
        self.force_winding = enabled;
    }

    /// `SetPickShortestPath`
    pub fn set_pick_shortest_path(&mut self, enabled: bool) {
        self.use_shortest_path = enabled;
    }

    /// `SetLengthLimit`
    pub fn set_length_limit(&mut self, enable: bool, factor: f64) {
        self.length_limit_on = enable;
        self.length_expansion_factor = factor;
    }

    /// `SetAllowedPolicies`
    pub fn set_allowed_policies(&mut self, policies: &[WalkPolicy]) {
        self.enabled_policies = [false; MAX_WALK_POLICIES];
        for p in policies {
            self.enabled_policies[*p as usize] = true;
        }
    }

    /// `RestrictToCluster`
    pub fn restrict_to_cluster(&mut self, world: &World, enabled: bool, cluster: &Cluster) {
        self.restricted_vertices.clear();
        self.restricted_set.clear();

        if enabled {
            for item in &cluster.items {
                self.restricted_set.insert(*item);
                // HasHole() -> also restrict the hole. Holes live inline in the
                // parent in this port; nothing extra to insert.
            }
        }

        for item in &cluster.items {
            if let ItemView::Solid(s) = world.arena().view(*item) {
                self.restricted_vertices.push(s.anchor(0));
            }
        }
    }

    // ---- internals --------------------------------------------------------

    /// `start( aInitialPath )`
    fn start(&mut self, initial_path: &Line, arena: &crate::Arena) {
        self.iteration = 0;
        for pol in 0..MAX_WALK_POLICIES {
            self.current_result.status[pol] = Status::InProgress;
            self.current_result.lines[pol] = initial_path.clone_item(arena);
            self.current_result.lines[pol].clear_links();
        }
    }

    /// `nearestObstacle( aPath )`
    fn nearest_obstacle(&self, world: &World, node: NodeId, path: &Line) -> Option<Obstacle> {
        let restricted = &self.restricted_set;
        let filter_closure;
        let filter: Option<&dyn Fn(ItemId) -> bool> = if restricted.is_empty() {
            None
        } else {
            filter_closure = move |item: ItemId| restricted.contains(&item);
            Some(&filter_closure)
        };

        let opts = CollisionSearchOptions {
            kind_mask: self.item_mask,
            use_clearance_epsilon: true,
            filter,
            ..Default::default()
        };

        world.nearest_obstacle(node, path, &opts)
    }

    /// `singleStep()` — advance every enabled policy one obstacle.
    fn single_step(&mut self, world: &World, node: NodeId) {
        let topo = Topology::new(world, node);
        let mut pending_clusters: [Cluster; MAX_WALK_POLICIES] = Default::default();

        // Index loop: parallel per-policy arrays (status/lines/clusters/enabled).
        #[allow(clippy::needless_range_loop)]
        for i in 0..MAX_WALK_POLICIES {
            if !self.enabled_policies[i] {
                continue;
            }
            if self.current_result.status[i] != Status::InProgress {
                continue;
            }

            let line = &self.current_result.lines[i];
            let obstacle = self.nearest_obstacle(world, node, line);

            match obstacle {
                None => {
                    self.current_result.status[i] = Status::Done;
                }
                Some(obs) => {
                    if let crate::ItemHandle::World(obs_id) = obs.item {
                        pending_clusters[i] = topo.assemble_cluster(
                            obs_id,
                            line.base.layers.start(),
                            0.0,
                            line.base.net,
                        );
                    }
                }
            }
        }

        let corner_mode = world.settings.corner_mode;

        // processCluster: walk one line around every item of a cluster.
        let process_cluster = |cluster: &Cluster, line: &mut Line, cw: bool| -> bool {
            for cl_item in &cluster.items {
                let item_view = world.arena().view(*cl_item);
                let clearance = world.get_clearance(&item_view, Some(&ItemView::Line(line)), false);

                let cached_hull = match world.rule_resolver() {
                    Some(r) => r.hull_cache(&item_view, clearance, line.width(), line.base.layers.start()),
                    None => item_view.hull(clearance, line.width(), line.base.layers.start()),
                };

                let hull = if corner_mode == CornerMode::Mitered90
                    || corner_mode == CornerMode::Rounded90
                {
                    let bbox = cached_hull.bbox(0);
                    let mut h = ShapeLineChain::new();
                    h.append_xy(bbox.get_left(), bbox.get_top());
                    h.append_xy(bbox.get_right(), bbox.get_top());
                    h.append_xy(bbox.get_right(), bbox.get_bottom());
                    h.append_xy(bbox.get_left(), bbox.get_bottom());
                    h
                } else {
                    cached_hull
                };

                let tmp = line.clone_item(world.arena());
                line.line_mut().simplify2(false);

                let mut tmp_line = tmp.cline().clone();
                let stat = line.walkaround(&hull, &mut tmp_line, cw);

                if !stat {
                    return false;
                }

                line.set_shape(tmp_line);
            }

            true
        };

        if self.enabled_policies[WalkPolicy::Cw as usize] {
            let mut line = self.current_result.lines[WalkPolicy::Cw as usize].clone_item(world.arena());
            let stat = process_cluster(&pending_clusters[WalkPolicy::Cw as usize], &mut line, true);
            self.current_result.lines[WalkPolicy::Cw as usize] = line;
            if !stat {
                self.current_result.status[WalkPolicy::Cw as usize] = Status::Stuck;
            }
        }

        if self.enabled_policies[WalkPolicy::Ccw as usize] {
            let mut line =
                self.current_result.lines[WalkPolicy::Ccw as usize].clone_item(world.arena());
            let stat = process_cluster(&pending_clusters[WalkPolicy::Ccw as usize], &mut line, false);
            self.current_result.lines[WalkPolicy::Ccw as usize] = line;
            if !stat {
                self.current_result.status[WalkPolicy::Ccw as usize] = Status::Stuck;
            }
        }

        if self.enabled_policies[WalkPolicy::Shortest as usize] {
            let line = &self.current_result.lines[WalkPolicy::Shortest as usize];
            let mut path_cw = line.clone_item(world.arena());
            let mut path_ccw = line.clone_item(world.arena());

            let st_cw =
                process_cluster(&pending_clusters[WalkPolicy::Shortest as usize], &mut path_cw, true);
            let st_ccw = process_cluster(
                &pending_clusters[WalkPolicy::Shortest as usize],
                &mut path_ccw,
                false,
            );

            let cw_coll = if st_cw {
                world.check_colliding(node, &QueryHead::Line(&path_cw), ANY_T).is_some()
            } else {
                false
            };
            let ccw_coll = if st_ccw {
                world.check_colliding(node, &QueryHead::Line(&path_ccw), ANY_T).is_some()
            } else {
                false
            };

            let mut shortest: Option<Line> = None;
            let mut shortest_alt: Option<Line> = None;

            if st_cw && st_ccw {
                if (!cw_coll && !ccw_coll) || (cw_coll && ccw_coll) {
                    if path_cw.cline().length() > path_ccw.cline().length() {
                        shortest = Some(path_ccw.clone_item(world.arena()));
                        shortest_alt = Some(path_cw.clone_item(world.arena()));
                    } else {
                        shortest = Some(path_cw.clone_item(world.arena()));
                        shortest_alt = Some(path_ccw.clone_item(world.arena()));
                    }
                } else if !cw_coll {
                    shortest = Some(path_cw.clone_item(world.arena()));
                } else if !ccw_coll {
                    shortest = Some(path_ccw.clone_item(world.arena()));
                }
            } else if st_ccw {
                shortest = Some(path_ccw.clone_item(world.arena()));
            } else if st_cw {
                shortest = Some(path_cw.clone_item(world.arena()));
            }

            let mut any_colliding = false;

            if let Some(s) = &shortest {
                // check-back: does the chosen path collide with anything we've
                // already walked past?
                let opts = CollisionSearchOptions { kind_mask: ANY_T, ..Default::default() };
                let mut obstacles = Obstacles::new();
                world.query_colliding(node, &QueryHead::Line(s), &mut obstacles, &opts);

                for item in &self.processed_items {
                    if obstacles.iter().any(|o| o.item == crate::ItemHandle::World(*item)) {
                        any_colliding = true;
                        break;
                    }
                }
            }

            if any_colliding {
                shortest = shortest_alt;
            }

            match shortest {
                None => {
                    self.current_result.status[WalkPolicy::Shortest as usize] = Status::Stuck;
                }
                Some(s) => {
                    self.current_result.lines[WalkPolicy::Shortest as usize] = s;
                }
            }

            for item in &pending_clusters[WalkPolicy::Shortest as usize].items {
                self.processed_items.insert(*item);
            }
        }
    }

    /// `Route( aInitialPath )` — the full multi-policy walk.
    pub fn route(&mut self, world: &World, node: NodeId, initial_path: &Line) -> WalkaroundResult {
        self.initial_length = initial_path.cline().length() as f64;

        self.start(initial_path, world.arena());
        self.processed_items.clear();

        while self.iteration < self.iteration_limit {
            self.single_step(world, node);

            let mut still_in_progress = false;

            for pol in 0..MAX_WALK_POLICIES {
                if !self.enabled_policies[pol] {
                    continue;
                }

                let length_factor = self.current_result.lines[pol].cline().length() as f64
                    / initial_path.cline().length() as f64;

                if self.length_limit_on
                    && self.current_result.status[pol] != Status::Done
                    && length_factor > self.length_expansion_factor
                {
                    self.current_result.status[pol] = Status::AlmostDone;
                }

                if self.current_result.status[pol] == Status::InProgress {
                    still_in_progress = true;
                }
            }

            if !still_in_progress {
                break;
            }

            self.iteration += 1;
        }

        for pol in 0..MAX_WALK_POLICIES {
            self.current_result.lines[pol].clear_links();

            if self.current_result.status[pol] == Status::InProgress {
                self.current_result.status[pol] = Status::AlmostDone;
            }

            let ln = self.current_result.lines[pol].cline().clone();

            if ln.segment_count() < 1 || ln.cpoint(0) != initial_path.cpoint(0) {
                self.current_result.status[pol] = Status::Stuck;
            }

            if ln.point_count() > 0 && ln.clast_point() != initial_path.clast_point() {
                self.current_result.status[pol] = Status::AlmostDone;
            }
        }

        self.current_result.clone()
    }

    /// `STATUS Route( aInitialPath, aWalkPath, aOptimize )` — single-policy
    /// convenience that runs only the winding the caller forced (or CW) and
    /// returns the resulting line.
    ///
    /// NOTE(kicad parity): the C++ `Route(LINE&,LINE&,bool)` overload also
    /// optimizes the result through `OPTIMIZER`; optimization is a later agent,
    /// so `aOptimize` is accepted but unused here.
    pub fn route_single(
        &mut self,
        world: &World,
        node: NodeId,
        initial_path: &Line,
        out: &mut Line,
        _optimize: bool,
    ) -> Status {
        let policy = if self.force_winding {
            if self.force_cw {
                WalkPolicy::Cw
            } else {
                WalkPolicy::Ccw
            }
        } else if self.use_shortest_path {
            WalkPolicy::Shortest
        } else {
            WalkPolicy::Cw
        };

        self.set_allowed_policies(&[policy]);
        let result = self.route(world, node, initial_path);
        *out = result.lines[policy as usize].clone_item(world.arena());
        result.status[policy as usize]
    }
}
