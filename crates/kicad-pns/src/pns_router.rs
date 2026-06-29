//! Ported from `pcbnew/router/pns_router.h/.cpp` — the `PNS::ROUTER` façade,
//! the `ROUTER_MODE`/`DRAG_MODE` enums and the `ROUTER_IFACE` boundary.
//!
//! ## What lives here
//!
//! * [`RouterMode`] ← `ROUTER_MODE` and [`DragMode`] ← `DRAG_MODE`.
//! * [`RouterState`] ← `ROUTER::RouterState`.
//! * [`BoardRouterIface`] ← `PNS::ROUTER_IFACE` — the full board boundary
//!   (PNS↔board layer mapping, `makeVia` sizing inputs, net handles,
//!   `IsFlashedOnLayer`, stackup height, commit). The narrow optimizer-trim
//!   [`crate::pns_topology::RouterIface`] folds in as the trimming half;
//!   [`BoardRouterIface`] is its superset for the placers/draggers/`makeVia`.
//! * [`PlacementAlgo`] ← `PNS::PLACEMENT_ALGO` and [`DragAlgo`] ←
//!   `PNS::DRAG_ALGO` — the abstract sub-tool interfaces the router drives.
//! * [`Router`] ← `PNS::ROUTER` — the routing/drag lifecycle façade
//!   (`StartRouting`/`Move`/`FixRoute`/`UndoLastSegment`/`CommitRouting`/
//!   `StopRouting`, placer selection by mode, settings/sizes access).
//!
//! ## Headless design
//!
//! The C++ `ROUTER` is a process-wide singleton wired to a `ROUTER_IFACE`
//! that talks to the GUI/board. Headless, the [`Router`] owns its [`World`]
//! and a boxed `dyn `[`BoardRouterIface`] supplied by the board adapter
//! (`pns_board_iface`, the board agent). The placer/dragger sub-tools borrow
//! the world through the lifecycle calls rather than holding a back-pointer
//! to a singleton, so the algorithms are testable in isolation.
//!
//! NOTE(kicad parity): the GUI side-channels (`DisplayItem`/`DisplayRatline`/
//! `EraseView`/`updateView`/`markViolations`/preview groups) are dropped — a
//! headless router has no view. The data those produced (updated/added/removed
//! item sets) is exposed directly through [`Router::get_updated_items`].

use std::rc::Rc;

use kicad_math::Vector2I;

use crate::pns_item::{ItemId, NetHandle};
use crate::pns_itemset::ItemSet;
use crate::pns_layerset::LayerRange;
use crate::pns_node::{NodeId, RuleResolver, World};
use crate::pns_routing_settings::RoutingSettings;
use crate::pns_sizes_settings::SizesSettings;
use crate::pns_via::{Via, ViaType};

/// `PNS::ROUTER_MODE`. NOTE(kicad parity): the on-disk log encodes these as
/// `PNS_MODE_ROUTE_SINGLE = 1` … `PNS_MODE_TUNE_DIFF_PAIR_SKEW = 5`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouterMode {
    /// `PNS_MODE_ROUTE_SINGLE`.
    RouteSingle = 1,
    /// `PNS_MODE_ROUTE_DIFF_PAIR`.
    RouteDiffPair = 2,
    /// `PNS_MODE_TUNE_SINGLE`.
    TuneSingle = 3,
    /// `PNS_MODE_TUNE_DIFF_PAIR`.
    TuneDiffPair = 4,
    /// `PNS_MODE_TUNE_DIFF_PAIR_SKEW`.
    TuneDiffPairSkew = 5,
}

impl RouterMode {
    /// Decode the on-disk integer.
    pub fn from_i32(v: i32) -> Option<RouterMode> {
        match v {
            1 => Some(RouterMode::RouteSingle),
            2 => Some(RouterMode::RouteDiffPair),
            3 => Some(RouterMode::TuneSingle),
            4 => Some(RouterMode::TuneDiffPair),
            5 => Some(RouterMode::TuneDiffPairSkew),
            _ => None,
        }
    }
}

/// `PNS::DRAG_MODE` bitmask.
pub mod drag_mode {
    /// `DM_CORNER`.
    pub const CORNER: i32 = 0x1;
    /// `DM_SEGMENT`.
    pub const SEGMENT: i32 = 0x2;
    /// `DM_VIA`.
    pub const VIA: i32 = 0x4;
    /// `DM_FREE_ANGLE`.
    pub const FREE_ANGLE: i32 = 0x8;
    /// `DM_ARC`.
    pub const ARC: i32 = 0x10;
    /// `DM_ANY`.
    pub const ANY: i32 = 0x17;
    /// `DM_COMPONENT`.
    pub const COMPONENT: i32 = 0x20;
}

/// A typed view of [`drag_mode`] for sub-tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DragMode(pub i32);

/// `ROUTER::RouterState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouterState {
    /// `IDLE`.
    Idle,
    /// `DRAG_SEGMENT`.
    DragSegment,
    /// `DRAG_COMPONENT`.
    DragComponent,
    /// `ROUTE_TRACK`.
    RouteTrack,
}

/// `PNS::ROUTER_IFACE` — the full board boundary used by the placers/draggers.
///
/// The headless board adapter (`pns_board_iface`) implements this; the parts
/// the already-ported algorithms need (`makeVia` layer mapping, net handles,
/// flashed-layer test, stackup height) are required, the GUI display methods
/// are dropped. Net names / path-length / delay calculations have defaulted
/// implementations so a minimal (test) iface is trivial to provide.
pub trait BoardRouterIface {
    /// `IsAnyLayerVisible` — headless default: always visible.
    fn is_any_layer_visible(&self, _layer: &LayerRange) -> bool {
        true
    }

    /// `IsItemVisible` — headless default: always visible.
    fn is_item_visible(&self, _item: ItemId) -> bool {
        true
    }

    /// `IsFlashedOnLayer( item, layer )`.
    fn is_flashed_on_layer(&self, _item: ItemId, _layer: i32) -> bool {
        true
    }

    /// `IsFlashedOnLayer( item, range )`.
    fn is_flashed_on_layer_range(&self, _item: ItemId, _range: &LayerRange) -> bool {
        true
    }

    /// `IsPNSCopperLayer`.
    fn is_pns_copper_layer(&self, _pns_layer: i32) -> bool {
        true
    }

    /// `GetPNSLayerFromBoardLayer( PCB_LAYER_ID )`.
    fn pns_layer_from_board_layer(&self, board_layer: i32) -> i32;

    /// `GetBoardLayerFromPNSLayer( int )`.
    fn board_layer_from_pns_layer(&self, pns_layer: i32) -> i32;

    /// `GetNetCode( NET_HANDLE )`.
    fn net_code(&self, net: NetHandle) -> i32;

    /// `GetNetName( NET_HANDLE )`.
    fn net_name(&self, _net: NetHandle) -> String {
        String::new()
    }

    /// `GetOrphanedNetHandle` — the net used for net-less starts.
    fn orphaned_net_handle(&self) -> NetHandle {
        NetHandle(0)
    }

    /// `StackupHeight( first, second )` — used by tuning/length calcs.
    fn stackup_height(&self, _first_layer: i32, _second_layer: i32) -> i32 {
        0
    }

    /// `GetRuleResolver` — the board-backed clearance/constraint resolver.
    fn rule_resolver(&self) -> Rc<dyn RuleResolver>;

    /// `GetNetBoardLength` — pre-existing copper length of a net (tuning).
    fn net_board_length(&self, _net: NetHandle) -> i64 {
        0
    }
}

/// `PNS::PLACEMENT_ALGO` — the abstract single/diff-pair/tuning placer.
///
/// Every method takes `&mut World` because the headless world is owned by the
/// [`Router`] rather than reached through a singleton (the C++ sub-tool holds
/// a `Router()` back-pointer to the same world).
pub trait PlacementAlgo {
    /// `Start( p, startItem )`.
    fn start(&mut self, world: &mut World, p: Vector2I, start_item: Option<ItemId>) -> bool;

    /// `Move( p, endItem )`.
    fn r#move(&mut self, world: &mut World, p: Vector2I, end_item: Option<ItemId>) -> bool;

    /// `FixRoute( p, endItem, forceFinish )`.
    fn fix_route(
        &mut self,
        world: &mut World,
        p: Vector2I,
        end_item: Option<ItemId>,
        force_finish: bool,
    ) -> bool;

    /// `UnfixRoute` — pop the last fixed stage; returns the new start point.
    fn unfix_route(&mut self, _world: &mut World) -> Option<Vector2I> {
        None
    }

    /// `CommitPlacement`.
    fn commit_placement(&mut self, _world: &mut World) -> bool {
        false
    }

    /// `AbortPlacement`.
    fn abort_placement(&mut self, _world: &mut World) -> bool {
        false
    }

    /// `HasPlacedAnything`.
    fn has_placed_anything(&self) -> bool {
        false
    }

    /// `ToggleVia`.
    fn toggle_via(&mut self, _enabled: bool) -> bool {
        false
    }

    /// `IsPlacingVia`.
    fn is_placing_via(&self) -> bool {
        false
    }

    /// `SetLayer`.
    fn set_layer(&mut self, _world: &mut World, _layer: i32) -> bool {
        false
    }

    /// `Traces` — the routed/tuned trace(s) for inspection/commit.
    fn traces(&mut self, world: &World) -> ItemSet;

    /// `CurrentStart`.
    fn current_start(&self) -> Vector2I;

    /// `CurrentEnd`.
    fn current_end(&self) -> Vector2I;

    /// `CurrentNets`.
    fn current_nets(&self) -> Vec<NetHandle>;

    /// `CurrentLayer`.
    fn current_layer(&self) -> i32;

    /// `CurrentNode( loopsRemoved )` — the most recent world node.
    fn current_node(&self, loops_removed: bool) -> NodeId;

    /// `FlipPosture`.
    fn flip_posture(&mut self) {}

    /// `UpdateSizes`.
    fn update_sizes(&mut self, _sizes: &SizesSettings) {}

    /// `SetOrthoMode`.
    fn set_ortho_mode(&mut self, _enabled: bool) {}

    /// `GetModifiedNets`.
    fn modified_nets(&self) -> Vec<NetHandle> {
        Vec::new()
    }
}

/// `PNS::DRAG_ALGO` — the abstract segment/corner/via/component dragger.
pub trait DragAlgo {
    /// `Start( p, primitives )`.
    fn start(&mut self, world: &mut World, p: Vector2I, primitives: &ItemSet) -> bool;

    /// `Drag( p )`.
    fn drag(&mut self, world: &mut World, p: Vector2I) -> bool;

    /// `FixRoute( forceCommit )`.
    fn fix_route(&mut self, world: &mut World, force_commit: bool) -> bool;

    /// `CurrentNode`.
    fn current_node(&self) -> NodeId;

    /// `CurrentNets`.
    fn current_nets(&self) -> Vec<NetHandle>;

    /// `CurrentLayer`.
    fn current_layer(&self) -> i32;

    /// `Traces`.
    fn traces(&mut self, world: &World) -> ItemSet;

    /// `Mode`.
    fn mode(&self) -> DragMode;

    /// `SetMode`.
    fn set_mode(&mut self, _mode: DragMode) {}
}

/// Build the `VIA` a placer would attach at the head, mirroring
/// `LINE_PLACER::makeVia`. Pulled up to the façade because it is the one piece
/// of `makeVia` that genuinely depends on the iface (layer mapping).
///
/// ```text
/// start = THROUGH ? PNS(F_Cu) : sizes.LayerTop()
/// end   = THROUGH ? PNS(B_Cu) : sizes.LayerBottom()
/// VIA( p, [start,end], ViaDiameter, ViaDrill, type )
/// ```
pub fn make_via(iface: &dyn BoardRouterIface, sizes: &SizesSettings, p: Vector2I) -> Via {
    // PCB_LAYER_ID F_Cu = 0, B_Cu = 2 (layer_ids.h).
    const F_CU: i32 = 0;
    const B_CU: i32 = 2;

    let (start, end) = if sizes.via_type == ViaType::Through {
        (
            iface.pns_layer_from_board_layer(F_CU),
            iface.pns_layer_from_board_layer(B_CU),
        )
    } else {
        (sizes.layer_top(), sizes.layer_bottom())
    };

    let layers = LayerRange::new(start, end);
    Via::new(
        p,
        layers,
        sizes.via_diameter,
        sizes.via_drill,
        None,
        sizes.via_type,
    )
}

/// `PNS::ROUTER` — the headless routing/drag lifecycle façade.
///
/// Owns the [`World`] and the active sub-tool. The sub-tool ([`PlacementAlgo`]
/// or [`DragAlgo`]) is supplied by the caller (the placer/dragger agent wires
/// the concrete `LINE_PLACER`/`DRAGGER` in; the board agent supplies the
/// [`BoardRouterIface`]). The façade itself owns the mode/settings/sizes and
/// the state machine, exactly as `PNS::ROUTER` does.
pub struct Router {
    world: World,
    iface: Box<dyn BoardRouterIface>,
    settings: RoutingSettings,
    sizes: SizesSettings,
    mode: RouterMode,
    state: RouterState,
    iter_limit: i32,
    failure_reason: Option<String>,

    placer: Option<Box<dyn PlacementAlgo>>,
    dragger: Option<Box<dyn DragAlgo>>,
}

impl Router {
    /// Create a router over the given world + board boundary
    /// (`ROUTER::ROUTER` + `SetInterface`).
    pub fn new(world: World, iface: Box<dyn BoardRouterIface>) -> Router {
        Router {
            world,
            iface,
            settings: RoutingSettings::default(),
            sizes: SizesSettings::default(),
            mode: RouterMode::RouteSingle,
            state: RouterState::Idle,
            iter_limit: 10,
            failure_reason: None,
            placer: None,
            dragger: None,
        }
    }

    /// `SetMode` / `Mode`.
    pub fn set_mode(&mut self, mode: RouterMode) {
        self.mode = mode;
    }

    /// `Mode`.
    pub fn mode(&self) -> RouterMode {
        self.mode
    }

    /// `GetState`.
    pub fn state(&self) -> RouterState {
        self.state
    }

    /// `RoutingInProgress`.
    pub fn routing_in_progress(&self) -> bool {
        self.state != RouterState::Idle
    }

    /// `Settings()` (mutable).
    pub fn settings(&mut self) -> &mut RoutingSettings {
        &mut self.settings
    }

    /// Immutable settings access.
    pub fn settings_ref(&self) -> &RoutingSettings {
        &self.settings
    }

    /// `Sizes()` (mutable).
    pub fn sizes(&mut self) -> &mut SizesSettings {
        &mut self.sizes
    }

    /// `UpdateSizes`.
    pub fn update_sizes(&mut self, sizes: SizesSettings) {
        self.sizes = sizes.clone();
        if let Some(p) = self.placer.as_mut() {
            p.update_sizes(&sizes);
        }
    }

    /// `GetInterface`.
    pub fn interface(&self) -> &dyn BoardRouterIface {
        self.iface.as_ref()
    }

    /// `GetWorld` (mutable, headless: the façade owns it).
    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    /// `GetWorld`.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// `SetIterLimit` / `GetIterLimit`.
    pub fn set_iter_limit(&mut self, x: i32) {
        self.iter_limit = x;
    }

    /// `GetIterLimit`.
    pub fn iter_limit(&self) -> i32 {
        self.iter_limit
    }

    /// `SetFailureReason` / `FailureReason`.
    pub fn set_failure_reason(&mut self, reason: impl Into<String>) {
        self.failure_reason = Some(reason.into());
    }

    /// `FailureReason`.
    pub fn failure_reason(&self) -> Option<&str> {
        self.failure_reason.as_deref()
    }

    /// Install the concrete placer for the current [`RouterMode`]. Provided by
    /// the placer agent; the façade selects which one to install in
    /// `StartRouting` (here the caller injects it so the crate stays free of a
    /// concrete placer dependency cycle).
    pub fn set_placer(&mut self, placer: Box<dyn PlacementAlgo>) {
        self.placer = Some(placer);
    }

    /// Install the concrete dragger (supplied by the dragger agent).
    pub fn set_dragger(&mut self, dragger: Box<dyn DragAlgo>) {
        self.dragger = Some(dragger);
    }

    /// The active placer, if any.
    pub fn placer(&mut self) -> Option<&mut (dyn PlacementAlgo + 'static)> {
        self.placer.as_deref_mut()
    }

    /// `SwitchLayer( layer )` — set the active routing layer on the installed
    /// placer (e.g. to continue routing on the far side of a freshly-placed
    /// via). Returns false if there is no placer or it rejected the change
    /// (the `LINE_PLACER` only accepts a layer switch while idle, i.e. before
    /// `StartRouting`). Mirrors `PNS::ROUTER::SwitchLayer`.
    pub fn switch_layer(&mut self, layer: i32) -> bool {
        let Some(mut placer) = self.placer.take() else {
            return false;
        };
        let ok = placer.set_layer(&mut self.world, layer);
        self.placer = Some(placer);
        ok
    }

    /// The active dragger, if any.
    pub fn dragger(&mut self) -> Option<&mut (dyn DragAlgo + 'static)> {
        self.dragger.as_deref_mut()
    }

    /// `StartRouting( p, item, layer )`.
    ///
    /// Requires a placer to have been installed via [`Router::set_placer`].
    pub fn start_routing(&mut self, p: Vector2I, item: Option<ItemId>, _layer: i32) -> bool {
        let Some(mut placer) = self.placer.take() else {
            self.set_failure_reason("no placer installed");
            return false;
        };

        // `ROUTER::StartRouting` pushes the router's current sizes into the
        // placer (`m_placer->UpdateSizes( m_sizes )`) *before* `m_placer->Start`.
        // Without this the placer keeps its own `SizesSettings::default()`
        // track width (0.155 mm) and lays geometry at the wrong width, ignoring
        // any `router.sizes().track_width` the caller configured.
        let sizes = self.sizes.clone();
        placer.update_sizes(&sizes);

        let ok = placer.start(&mut self.world, p, item);
        self.placer = Some(placer);

        if ok {
            self.state = RouterState::RouteTrack;
        } else {
            self.state = RouterState::Idle;
        }
        ok
    }

    /// `Move( p, item )` — dispatches to the placer (routing) or dragger.
    pub fn r#move(&mut self, p: Vector2I, item: Option<ItemId>) -> bool {
        match self.state {
            RouterState::RouteTrack => {
                let Some(mut placer) = self.placer.take() else {
                    return false;
                };
                let ok = placer.r#move(&mut self.world, p, item);
                self.placer = Some(placer);
                ok
            }
            RouterState::DragSegment | RouterState::DragComponent => {
                let Some(mut dragger) = self.dragger.take() else {
                    return false;
                };
                let ok = dragger.drag(&mut self.world, p);
                self.dragger = Some(dragger);
                ok
            }
            RouterState::Idle => false,
        }
    }

    /// `FixRoute( p, item, forceFinish, forceCommit )`.
    pub fn fix_route(
        &mut self,
        p: Vector2I,
        item: Option<ItemId>,
        force_finish: bool,
        force_commit: bool,
    ) -> bool {
        match self.state {
            RouterState::RouteTrack => {
                let Some(mut placer) = self.placer.take() else {
                    return false;
                };
                let fixed = placer.fix_route(&mut self.world, p, item, force_finish);
                if fixed {
                    // The placer adds the committed geometry to its
                    // post-processed (loops-removed) node; commit that.
                    let node = placer.current_node(true);
                    self.commit_routing(node);

                    if !placer.has_placed_anything() || force_commit {
                        self.placer = Some(placer);
                        self.stop_routing();
                        return true;
                    }
                }
                self.placer = Some(placer);
                fixed
            }
            RouterState::DragSegment | RouterState::DragComponent => {
                let Some(mut dragger) = self.dragger.take() else {
                    return false;
                };
                let fixed = dragger.fix_route(&mut self.world, force_commit);
                if fixed {
                    let node = dragger.current_node();
                    self.commit_routing(node);
                }
                self.dragger = Some(dragger);
                self.stop_routing();
                fixed
            }
            RouterState::Idle => false,
        }
    }

    /// `UndoLastSegment` — pop the last fixed stage off the placer.
    pub fn undo_last_segment(&mut self) -> Option<Vector2I> {
        let mut placer = self.placer.take()?;
        let r = placer.unfix_route(&mut self.world);
        self.placer = Some(placer);
        r
    }

    /// `CommitRouting( node )` — fold the speculative node into the world root.
    pub fn commit_routing(&mut self, node: NodeId) {
        let root = self.world.root();
        if node != root {
            self.world.commit(root, node);
        }
    }

    /// `StopRouting` — tear down the sub-tool and return to IDLE.
    pub fn stop_routing(&mut self) {
        self.placer = None;
        self.dragger = None;
        let root = self.world.root();
        self.world.kill_children(root);
        self.state = RouterState::Idle;
    }

    /// `StartDragging( p, items, dragMode )` — requires a dragger installed.
    pub fn start_dragging(&mut self, p: Vector2I, items: &ItemSet, drag_mode: i32) -> bool {
        let Some(mut dragger) = self.dragger.take() else {
            return false;
        };
        dragger.set_mode(DragMode(drag_mode));
        let ok = dragger.start(&mut self.world, p, items);
        self.dragger = Some(dragger);
        if ok {
            // Component drags carry only SOLIDs; the façade can't tell here
            // without the items' kinds, so the caller selects via drag_mode.
            self.state = if drag_mode & drag_mode::COMPONENT != 0 {
                RouterState::DragComponent
            } else {
                RouterState::DragSegment
            };
        } else {
            self.state = RouterState::Idle;
        }
        ok
    }

    /// `GetUpdatedItems` — the removed/added items between the world root and
    /// the placer/dragger's current node (headless replacement for the GUI
    /// `updateView`). Returns `(removed, added)` as arena ids.
    pub fn get_updated_items(&self) -> (Vec<ItemId>, Vec<ItemId>) {
        let node = if let Some(p) = self.placer.as_ref() {
            p.current_node(true)
        } else if let Some(d) = self.dragger.as_ref() {
            d.current_node()
        } else {
            return (Vec::new(), Vec::new());
        };
        self.world.get_updated_items(node)
    }
}
