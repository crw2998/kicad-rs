#![forbid(unsafe_code)]
//! # kicad-pns — the PNS (push & shove) router world model
//!
//! Port of the foundation layer of `pcbnew/router/` (the "world model"):
//! items, the NODE overlay world, the spatial index, joints, lines, hulls
//! and the routing settings — plus the first router algorithms built on it:
//! [`pns_walkaround`], [`pns_topology`], [`pns_mouse_trail_tracer`] and the
//! SHOVE engine ([`pns_shove`], with `VIA::PushoutForce` in [`pns_via`]).
//! The remaining algorithms (optimizer, placers, draggers) build on top of
//! this crate.
//!
//! ## Architecture (read this before porting more of the router)
//!
//! The C++ router relies on three idioms that do not translate literally:
//! raw-pointer identity (`ITEM*` keys in sets, `OBSTACLE` members), intrusive
//! ownership (`NODE` owns items; branches share their parents' items;
//! `VIA`/`SOLID` own their `HOLE`s) and runtime downcasts over the
//! `ITEM::PnsKind` bitmask. The Rust equivalents are:
//!
//! * **Arena + handles** — all storable items (`SOLID`, `SEGMENT`, `ARC`,
//!   `VIA`, `HOLE`) live in a generational [`pns_node::Arena`] as
//!   [`pns_item::ItemData`] enum values; [`pns_item::ItemId`] replaces
//!   `ITEM*` (identity, ordering and map keys). Items are never moved or
//!   freed while any node still references them, which preserves C++
//!   pointer-stability semantics; freeing follows the same garbage rules as
//!   the C++ (`m_garbageItems`, branch destructors).
//! * **One `World`, many `NodeId`s** — the C++ `NODE*` tree (root + branch
//!   overlays) becomes a single [`pns_node::World`] owning the arena and all
//!   node data; every `NODE` method is a `World` method taking a
//!   [`pns_node::NodeId`]. This sidesteps `Rc<RefCell<NODE>>` cycles while
//!   keeping the exact branch/commit/restore overlay semantics:
//!   * a branch of the **root** starts empty; a branch of a **branch** deep
//!     copies index/joints/overrides (C++ `NODE::Branch`);
//!   * removing a root-owned item in a branch only records it in the
//!     branch's `overrides` set; queries on a branch search the local index
//!     first, then the root index minus the overridden items;
//!   * `World::commit` replays the child's overrides as removals, re-adds
//!     and re-owns the child's items, kills all children and releases
//!     garbage; `World::kill_children` frees branch-owned items leaving the
//!     parent untouched.
//! * **Enum + views instead of downcasts** — `ITEM::Kind()` checks map to
//!   the [`pns_item::ItemData`]/[`pns_item::ItemView`] enums (kind bitmask
//!   constants are preserved for mask-based APIs). Collision operands that
//!   are *not* arena residents (the routing head `LINE`, its attached `VIA`,
//!   their holes) are passed as borrowed [`pns_item::ItemView`]s tagged with
//!   an [`pns_item::ItemHandle`] provenance
//!   (`World(id)`/`Head`/`HeadVia`/`HeadHole`/`HeadViaHole`), which replaces
//!   pointer identity inside `collideSimple` and in
//!   [`pns_node::Obstacle`].
//! * **`RULE_RESOLVER` is a trait** ([`pns_node::RuleResolver`]) taking
//!   `&self` (use interior mutability for caches) and shared via
//!   `Rc<dyn RuleResolver>` stored on the `World` (the C++ stores the same
//!   resolver pointer on every node). `ROUTER_IFACE::IsFlashedOnLayer` —
//!   accessed through the `ROUTER` singleton in C++ — is folded into the
//!   trait with a `true` default; the board-backed resolver
//!   (`pns_kicad_iface`, later agent) implements it for real.
//! * **No singletons** — `ROUTER::GetInstance()` uses (settings corner mode
//!   in `NearestObstacle`, debug decorators) become explicit state on
//!   `World` ([`pns_routing_settings::RoutingSettings`]) or are dropped
//!   (logging).
//!
//! `LINE` ([`pns_line::Line`]) and `JOINT` ([`pns_joint::Joint`]) are plain
//! values, exactly as in C++ (never stored in the node tree). A `LINE`'s
//! optional end-via is either an owned copy or a linked arena id
//! ([`pns_line::LineVia`]), mirroring the C++ `m_via` ownership dance.
//!
//! Module names mirror the C++ files (`pns_node.rs` ← `pns_node.cpp`, ...).
//! `pns_segment.h`, `pns_linked_item.h` and `pns_link_holder.h` fold into
//! `pns_segment.rs`/`pns_item.rs`/`pns_line.rs`; `ITEM::collideSimple` from
//! `pns_item.cpp` lives in `pns_node.rs` (it needs the whole world).
//! `DIRECTION_45` (kimath) is ported here as [`direction45`] because it is
//! router-specific and kicad-math does not provide it.

pub mod direction45;
pub mod pns_algo_base;
pub mod pns_arc;
pub mod pns_board_edges;
pub mod pns_board_iface;
pub mod pns_diff_pair;
pub mod pns_dragger;
pub mod pns_hole;
pub mod pns_index;
pub mod pns_item;
pub mod pns_itemset;
pub mod pns_joint;
pub mod pns_layerset;
pub mod pns_line;
pub mod pns_meander;
pub mod pns_mouse_trail_tracer;
pub mod pns_helpers;
pub mod pns_line_placer;
pub mod pns_logger;
pub mod pns_node;
pub mod pns_optimizer;
pub mod pns_router;
pub mod pns_routing_settings;
pub mod pns_segment;
pub mod pns_shove;
pub mod pns_sizes_settings;
pub mod pns_solid;
pub mod pns_topology;
pub mod pns_utils;
pub mod pns_via;
pub mod pns_walkaround;
pub mod time_limit;

pub use direction45::{CornerMode, Direction, Direction45};
pub use pns_algo_base::{AlgoBase, DebugDecorator, Logger, NullDebugDecorator, NullLogger};
pub use pns_arc::Arc;
pub use pns_board_edges::{board_edge_model, BoardEdgeItem, BoardEdgeModel};
pub use pns_diff_pair::{
    common_parallel_projection, CoupledSegments, DiffPair, DpGateway, DpGateways, DpPrimKind,
    DpPrimitivePair, RangedNum, DP_PARALLELITY_THRESHOLD,
};
pub use pns_meander::{
    BasicMeanderConfig, MeanderConfig, MeanderShape, MeanderSettings, MeanderSide, MeanderStyle,
    MeanderType, MeanderedLine, OwnedMeander,
};
pub use pns_mouse_trail_tracer::MouseTrailTracer;
pub use pns_topology::{Cluster, NullRouterIface, RouterIface, Topology};
pub use pns_walkaround::{Status, Walkaround, WalkaroundResult, WalkPolicy};
pub use time_limit::TimeLimit;
pub use pns_hole::Hole;
pub use pns_index::Index;
pub use pns_item::{
    BoardItemRef, ItemBase, ItemData, ItemHandle, ItemId, ItemView, Kind, NetHandle, Owner,
    PnsShape,
};
pub use pns_itemset::{ItemSet, SetEntry};
pub use pns_joint::{Joint, JointTag};
pub use pns_layerset::LayerRange;
pub use pns_line::{Line, LineVia};
pub use pns_node::{
    Arena, CollisionSearchOptions, Constraint, ConstraintType, HoleRef, MinOptMax, NodeId,
    Obstacle, Obstacles, QueryHead, RuleResolver, World,
};
pub use pns_helpers::{get_snapped_start_point, PickedStartItem};
pub use pns_dragger::Dragger;
pub use pns_line_placer::LinePlacer;
pub use pns_logger::{
    format_event_as_json, format_log_file_as_json, format_sizes_as_json, vector_from_json,
    vector_to_json, EventEntry, EventType, LogData, Logger as EventLogger, TestCaseType,
};
pub use pns_optimizer::{optimize_line, CostEstimator, Optimizer};
pub use pns_router::{
    drag_mode, make_via, BoardRouterIface, DragAlgo, DragMode, PlacementAlgo, Router, RouterMode,
    RouterState,
};
pub use pns_routing_settings::{OptimizationEffort, PnsMode, RoutingSettings};
pub use pns_segment::Segment;
pub use pns_shove::{
    Shove, ShoveStatus, SHP_DEFAULT, SHP_DONT_LOCK_ENDPOINTS, SHP_DONT_OPTIMIZE, SHP_IGNORE,
    SHP_REVERSED, SHP_SHOVE, SHP_WALK_BACK, SHP_WALK_FORWARD,
};
pub use pns_sizes_settings::SizesSettings;
pub use pns_solid::Solid;
pub use pns_via::{StackMode, UnconnectedLayerMode, Via, ViaHandle, ViaType};
