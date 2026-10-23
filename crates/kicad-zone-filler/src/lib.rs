//! Port of KiCad's zone filler (`pcbnew/zone_filler.cpp/.h`) plus the
//! supporting geometry it needs from `pcbnew`:
//!
//! * `convert_shapes` — the remainder of
//!   `libs/kimath/src/convert_basic_shapes_to_polygon.cpp` not already ported
//!   elsewhere (circle / oval / arc / ring / trapezoid / round-chamfered-rect
//!   transforms).
//! * `item_transforms` — `<ITEM>::TransformShapeToPolygon` for every board
//!   item the filler knocks out (from
//!   `pcbnew/board_items_to_polygon_shape_transform.cpp`, `pad.cpp`,
//!   `pcb_track.cpp`, `pcb_text.cpp`, …).
//! * `board_outline` — `BuildBoardPolygonOutlines`
//!   (`pcbnew/convert_shape_list_to_polygon.cpp`).
//! * `smoothed_poly` — `ZONE::BuildSmoothedPoly` (`pcbnew/zone.cpp`).
//! * `vertex_set` — the `VERTEX_CONNECTOR` used by `connect_nearby_polys`.
//! * `zone_filler` — the `ZONE_FILLER` itself.
//!
//! Parallelism: the optional `parallel` feature (default OFF) uses rayon for
//! the engine-free, `Sync`-safe loops (the O(N²) fill-dependency DAG build and
//! the conditional pad/via flashing passes), via the order-preserving helpers
//! in `par`. The per-zone fill *wave* stays sequential — see the NOTE(rayon)
//! block at the top of `zone_filler.rs` for why (the DRC engine/snapshot graph
//! it threads through is `!Sync`). Progress reporting and the GUI `COMMIT`
//! machinery are not ported.

#![forbid(unsafe_code)]

pub mod board_outline;
pub mod convert_shapes;
pub mod item_transforms;
pub(crate) mod par;
pub mod smoothed_poly;
pub mod vertex_set;
pub mod zone_filler;

pub use zone_filler::{ZoneFiller, ZoneRuleResolver};
