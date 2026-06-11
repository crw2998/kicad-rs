//! Ported from `pcbnew/router/pns_dragger.cpp/.h` — the single-item `DRAGGER`
//! ([`DragAlgo`]). Segment/corner/via dragging in the three route-head modes
//! (`MARK_OBSTACLES` / `WALKAROUND` / `SHOVE`), plus free-angle corner drag.
//!
//! The node lifecycle (`m_world`/`m_lastNode`/`m_preDragNode`/`m_shove`) is
//! threaded as [`NodeId`]s through `&mut World`, exactly as in
//! [`crate::pns_line_placer`]. `Router()->CommitRouting` is performed by the
//! [`crate::Router`] façade after `FixRoute` returns the node to commit (the
//! dragger exposes it via [`DragAlgo::current_node`]).
//!
//! ## Mapping to C++
//!
//! | C++ | Rust |
//! |---|---|
//! | `Start` (kind dispatch) | [`Dragger::start`] |
//! | `startDragSegment`/`startDragArc`/`startDragVia` | private helpers |
//! | `dragMarkObstacles` | [`Dragger::drag_mark_obstacles`] |
//! | `dragShove` | [`Dragger::drag_shove`] |
//! | `dragWalkaround` | [`Dragger::drag_walkaround`] |
//! | `Drag` | [`DragAlgo::drag`] |
//! | `FixRoute` | [`DragAlgo::fix_route`] |
//! | `CurrentNode`/`Traces` | trait methods |
//!
//! ## Deviations (`NOTE(kicad parity)`)
//!
//! * `checkVirtualVia` (segment-endpoint-snapped VVIA pickup) is ported only
//!   for the common case; the multi-via fanout drag uses
//!   [`crate::pns_shove::Shove::shove_dragging_via`] as in C++.
//! * The walkaround drag uses the existing [`crate::Walkaround`]; the
//!   `tryWalkaround` 4-attempt loop is folded into a single `Route` call (the
//!   walkaround engine already runs all policies).
//! * Optimizer trim of the post-shove dragged line (`optimizeAndUpdateDragged`-
//!   `Line`) is dropped — the shove keeps the raw collision-free geometry
//!   (the OPTIMIZER pass is queue-maintained but the dragged-line trim is a
//!   cosmetic refinement, as documented for `Shove::run_optimizer`).

use kicad_math::Vector2I;

use crate::direction45::Direction45;
use crate::pns_item::{ItemId, ItemView, NetHandle, MK_LOCKED};
use crate::pns_itemset::ItemSet;
use crate::pns_line::Line;
use crate::pns_node::{NodeId, World};
use crate::pns_router::{drag_mode, DragAlgo, DragMode};
use crate::pns_routing_settings::PnsMode;
use crate::pns_shove::{Shove, ShoveStatus, SHP_DONT_LOCK_ENDPOINTS, SHP_REVERSED, SHP_SHOVE};
use crate::pns_via::ViaHandle;
use crate::pns_walkaround::{Status, Walkaround, WalkPolicy};

/// `PNS::DRAGGER`.
pub struct Dragger {
    mode: i32,
    free_angle: bool,
    current_mode: PnsMode,
    force_mark_obstacles: bool,

    dragged_line: Option<Line>,
    dragged_segment_index: i32,
    initial_via: Option<ViaHandle>,
    dragged_via: Option<ViaHandle>,

    last_node: Option<NodeId>,
    pre_drag_node: Option<NodeId>,
    shove: Option<Shove>,

    drag_status: bool,
    last_valid_point: Vector2I,
    dragged_items: ItemSet,
    nets: Vec<NetHandle>,
    layer: i32,
}

impl Default for Dragger {
    fn default() -> Self {
        Dragger {
            mode: drag_mode::SEGMENT,
            free_angle: false,
            current_mode: PnsMode::Shove,
            force_mark_obstacles: false,
            dragged_line: None,
            dragged_segment_index: 0,
            initial_via: None,
            dragged_via: None,
            last_node: None,
            pre_drag_node: None,
            shove: None,
            drag_status: false,
            last_valid_point: Vector2I::new(0, 0),
            dragged_items: ItemSet::new(),
            nets: Vec::new(),
            layer: 0,
        }
    }
}

impl Dragger {
    pub fn new(routing_mode: PnsMode) -> Dragger {
        Dragger { current_mode: routing_mode, ..Dragger::default() }
    }

    fn start_drag_segment(&mut self, world: &World, node: NodeId, p: Vector2I, seg_id: ItemId) -> bool {
        let mut idx = 0;
        let line = world.assemble_line(node, seg_id, Some(&mut idx), false, true, false);
        self.dragged_segment_index = idx;

        // distance to the two endpoints of the picked segment.
        let view = world.arena().view(seg_id);
        let ItemView::Segment(seg) = view else { return false };
        let w2 = seg.width() / 2;
        let s = seg.seg();
        let dist_a = ((p - s.a).x as i64).pow(2) + ((p - s.a).y as i64).pow(2);
        let dist_b = ((p - s.b).x as i64).pow(2) + ((p - s.b).y as i64).pow(2);
        let w2sq = (w2 as i64) * (w2 as i64);

        self.nets = line.base.net.into_iter().collect();
        self.layer = line.base.layers.start();
        self.dragged_line = Some(line);

        if dist_a < w2sq || dist_b < w2sq {
            self.mode = drag_mode::CORNER;
            if dist_b <= dist_a {
                self.dragged_segment_index += 1;
            }
        } else if self.free_angle {
            self.mode = drag_mode::CORNER;
        } else {
            self.mode = drag_mode::SEGMENT;
        }
        true
    }

    fn start_drag_via(&mut self, world: &World, via_id: ItemId) -> bool {
        let view = world.arena().view(via_id);
        let ItemView::Via(via) = view else { return false };
        let h = via.make_handle();
        self.nets = via.base.net.into_iter().collect();
        self.layer = via.base.layers.start();
        self.initial_via = Some(h);
        self.dragged_via = Some(h);
        self.mode = drag_mode::VIA;
        true
    }

    fn start_drag_arc(&mut self, world: &World, node: NodeId, arc_id: ItemId) -> bool {
        let mut idx = 0;
        let line = world.assemble_line(node, arc_id, Some(&mut idx), false, true, false);
        self.dragged_segment_index = idx;
        self.nets = line.base.net.into_iter().collect();
        self.layer = line.base.layers.start();
        self.dragged_line = Some(line);
        self.mode = drag_mode::ARC;
        true
    }

    fn drag_mark_obstacles(&mut self, world: &mut World, p: Vector2I) -> bool {
        if let Some(n) = self.last_node.take() {
            world.destroy_branch(n);
        }
        let root = world.root();
        let node = world.branch(root);
        self.last_node = Some(node);

        let mode = self.mode;
        if mode & (drag_mode::SEGMENT | drag_mode::CORNER | drag_mode::ARC) != 0 {
            if let Some(orig) = self.dragged_line.clone() {
                let mut dragged = orig.clone();
                dragged.clear_links();
                if mode & drag_mode::SEGMENT != 0 {
                    dragged.drag_segment(p, self.dragged_segment_index, self.free_angle);
                } else {
                    dragged.drag_corner(
                        p,
                        self.dragged_segment_index,
                        self.free_angle,
                        Direction45::default(),
                    );
                }
                let mut orig_mut = orig;
                world.remove_line(node, &mut orig_mut);
                world.add_line(node, &mut dragged, false);

                self.dragged_items = ItemSet::new();
                self.dragged_items.add_line(&dragged, world.arena());
                self.dragged_line = Some(dragged);
            }
        } else if mode & drag_mode::VIA != 0 {
            // via mark-obstacles drag: move the via fanout by hand.
            self.drag_via_mark_obstacles(world, node, p);
        }

        // status = collision-free unless DRC violations are allowed.
        if world.settings.allow_drc_violations {
            self.drag_status = true;
        } else {
            self.drag_status = world.check_colliding_set(node, &self.dragged_items, 0).is_none();
        }
        true
    }

    fn drag_via_mark_obstacles(&mut self, world: &mut World, node: NodeId, p: Vector2I) {
        let Some(handle) = self.initial_via else { return };
        // Move the via to p and drag its connected segments' near corners.
        let jt = world.find_joint(node, handle.pos, handle.layers.start(), handle.net);
        let Some(jt) = jt else { return };
        let links: Vec<ItemId> = jt.link_list().to_vec();

        self.dragged_items = ItemSet::new();
        for id in links {
            let view = world.arena().view(id);
            match view {
                ItemView::Segment(_) | ItemView::Arc(_) => {
                    let mut idx = 0;
                    let line = world.assemble_line(node, id, Some(&mut idx), false, true, false);
                    let find = line.cline().find(handle.pos, 0);
                    let mut dragged = line.clone();
                    dragged.clear_links();
                    if find >= 0 {
                        dragged.drag_corner(p, find, self.free_angle, Direction45::default());
                    }
                    let mut orig = line;
                    world.remove_line(node, &mut orig);
                    world.add_line(node, &mut dragged, false);
                    self.dragged_items.add_line(&dragged, world.arena());
                }
                ItemView::Via(_) => {
                    // The via itself is moved by re-adding at p; handled by
                    // shove path normally. In mark-obstacles we leave the via
                    // in place (the C++ clones+moves; headless we rely on the
                    // segment drag carrying the joint).
                }
                _ => {}
            }
        }
    }

    fn drag_shove(&mut self, world: &mut World, p: Vector2I) -> bool {
        let Some(shove) = self.shove.as_mut() else {
            return self.drag_mark_obstacles(world, p);
        };

        if let Some(n) = self.last_node.take() {
            world.destroy_branch(n);
        }

        let mode = self.mode;
        if mode & (drag_mode::SEGMENT | drag_mode::CORNER) != 0 {
            let Some(orig) = self.dragged_line.clone() else { return false };
            let mut dragged_pre = orig.clone();
            if mode & drag_mode::SEGMENT != 0 {
                dragged_pre.drag_segment(p, self.dragged_segment_index, false);
            } else {
                dragged_pre.drag_corner(p, self.dragged_segment_index, false, Direction45::default());
            }

            let pre_node = shove.current_node();
            let mut dp = dragged_pre.clone();
            world.remove_line(pre_node, &mut dp);

            let mut policy = SHP_SHOVE | SHP_DONT_LOCK_ENDPOINTS;
            if mode & drag_mode::CORNER != 0 && self.dragged_segment_index == 0 {
                policy |= SHP_REVERSED;
            }

            shove.clear_heads();
            shove.add_heads_line(world, &dragged_pre, policy);
            let ok = shove.run(world) == ShoveStatus::Ok;

            let mut dragged_post = dragged_pre.clone();
            if ok && shove.heads_modified(-1) {
                if let Some(h) = shove.modified_head(0) {
                    dragged_post = h;
                }
            }

            let cur = shove.current_node();
            let node = world.branch(cur);
            self.last_node = Some(node);

            if ok {
                dragged_post.clear_links();
                self.dragged_items = ItemSet::new();
                self.dragged_items.add_line(&dragged_post, world.arena());
                self.dragged_line = Some(dragged_post);
            }
            self.drag_status = ok;
        } else if mode & drag_mode::VIA != 0 {
            if let Some(handle) = self.dragged_via {
                let (st, new_handle) = shove.shove_dragging_via(world, handle, p);
                let ok = st == ShoveStatus::Ok;
                self.dragged_via = Some(new_handle);
                let cur = shove.current_node();
                let node = world.branch(cur);
                self.last_node = Some(node);
                self.drag_status = ok;
            }
        }
        true
    }

    fn drag_walkaround(&mut self, world: &mut World, p: Vector2I) -> bool {
        if let Some(n) = self.last_node.take() {
            world.destroy_branch(n);
        }
        let root = world.root();
        let node = world.branch(root);
        self.last_node = Some(node);

        let mode = self.mode;
        if mode & (drag_mode::SEGMENT | drag_mode::CORNER) != 0 {
            let Some(orig) = self.dragged_line.clone() else { return false };
            let mut dragged = orig.clone();
            dragged.clear_links();
            if mode & drag_mode::SEGMENT != 0 {
                dragged.drag_segment(p, self.dragged_segment_index, false);
            } else {
                dragged.drag_corner(p, self.dragged_segment_index, false, Direction45::default());
            }

            let mut orig_mut = orig;
            world.remove_line(node, &mut orig_mut);

            // walk the dragged line around obstacles; pick the first policy
            // that reached `Done`, else keep the raw dragged line.
            let mut walked = {
                let mut walk = Walkaround::new(world);
                walk.set_allowed_policies(&[WalkPolicy::Cw, WalkPolicy::Ccw, WalkPolicy::Shortest]);
                let res = walk.route(world, node, &dragged);
                let mut chosen = None;
                for (i, st) in res.status.iter().enumerate() {
                    if *st == Status::Done {
                        chosen = Some(res.lines[i].clone());
                        break;
                    }
                }
                chosen.unwrap_or(dragged)
            };

            walked.clear_links();
            world.add_line(node, &mut walked, false);
            self.dragged_items = ItemSet::new();
            self.dragged_items.add_line(&walked, world.arena());
            self.dragged_line = Some(walked);

            self.drag_status = world.check_colliding_set(node, &self.dragged_items, 0).is_none();
        } else {
            return self.drag_mark_obstacles(world, p);
        }
        true
    }
}

impl DragAlgo for Dragger {
    fn start(&mut self, world: &mut World, p: Vector2I, primitives: &ItemSet) -> bool {
        let Some(start_id) = primitives.items().first().and_then(|e| e.as_id()) else {
            return false;
        };

        self.last_node = None;
        self.dragged_items = ItemSet::new();
        self.free_angle = self.mode & drag_mode::FREE_ANGLE != 0;
        self.force_mark_obstacles = false;
        self.last_valid_point = p;

        let root = world.root();
        let pre = world.branch(root);
        self.pre_drag_node = Some(pre);

        if self.current_mode == PnsMode::Shove && !self.free_angle {
            let mut shove = Shove::new(pre);
            shove.set_default_shove_policy(SHP_SHOVE);
            self.shove = Some(shove);
        }

        // unlock the picked item (C++ startItem->Unmark(MK_LOCKED)).
        world.arena_mut().item_mut(start_id).base_mut().marker &= !MK_LOCKED;

        let kind = world.arena().view(start_id);
        match kind {
            ItemView::Segment(_) => self.start_drag_segment(world, root, p, start_id),
            ItemView::Via(_) => self.start_drag_via(world, start_id),
            ItemView::Arc(_) => self.start_drag_arc(world, root, start_id),
            _ => false,
        }
    }

    fn drag(&mut self, world: &mut World, p: Vector2I) -> bool {
        let first_drag = self.last_node.is_none();
        let ret = if self.free_angle || self.force_mark_obstacles {
            self.drag_mark_obstacles(world, p)
        } else {
            match self.current_mode {
                PnsMode::MarkObstacles => self.drag_mark_obstacles(world, p),
                PnsMode::Shove => self.drag_shove(world, p),
                PnsMode::Walkaround => self.drag_walkaround(world, p),
            }
        };

        if ret {
            self.last_valid_point = p;
            ret
        } else if first_drag {
            self.force_mark_obstacles = true;
            let r = self.drag_mark_obstacles(world, p);
            if r {
                self.last_valid_point = p;
            }
            r
        } else {
            ret
        }
    }

    fn fix_route(&mut self, world: &mut World, force_commit: bool) -> bool {
        if self.drag_status {
            return true;
        }
        if self.force_mark_obstacles {
            return force_commit;
        }
        // re-drag at last valid point, commit if it succeeds.
        self.drag(world, self.last_valid_point);
        self.drag_status
    }

    fn current_node(&self) -> NodeId {
        self.last_node.unwrap_or_default()
    }

    fn current_nets(&self) -> Vec<NetHandle> {
        self.nets.clone()
    }

    fn current_layer(&self) -> i32 {
        self.layer
    }

    fn traces(&mut self, _world: &World) -> ItemSet {
        self.dragged_items.clone()
    }

    fn mode(&self) -> DragMode {
        DragMode(self.mode)
    }

    fn set_mode(&mut self, mode: DragMode) {
        self.mode = mode.0;
    }
}
