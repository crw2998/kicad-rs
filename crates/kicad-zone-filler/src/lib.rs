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
//! Deliberately deferred (documented in COVERAGE.md): thread-pool parallelism
//! (NOTE(rayon): every fill wave is a sequential loop here), progress
//! reporting, and the GUI `COMMIT` machinery.

#![forbid(unsafe_code)]

pub mod board_outline;
pub mod convert_shapes;
pub mod item_transforms;
pub mod smoothed_poly;
pub mod vertex_set;
pub mod zone_filler;

pub use zone_filler::ZoneFiller;
