#![forbid(unsafe_code)]

//! KiCad board connectivity + ratsnest engine.
//!
//! Port of `pcbnew/connectivity/` (connectivity_data, connectivity_algo,
//! connectivity_items, from_to_cache) and `pcbnew/ratsnest/ratsnest_data.cpp`
//! into Rust. See `COVERAGE.md` for the C++ source mapping and deviations.

pub mod board_index;
pub mod cluster;
pub mod connectivity_algo;
pub mod connectivity_data;
pub mod connectivity_items;
pub mod connectivity_rtree;
pub mod effective_shape;
pub mod error;
pub mod from_to_cache;
pub mod ratsnest_data;
pub mod zone_layer_index;

pub use board_index::{BoardAccess, BoardItemRef, ItemKind};
pub use cluster::CnCluster;
pub use connectivity_algo::{ClusterSearchMode, ConnectivityAlgo, IsolatedIslands};
pub use connectivity_data::{ConnectivityData, EXCLUDE_ZONES, IGNORE_NETS};
pub use error::ConnectivityError;
pub use from_to_cache::FromToCache;
pub use ratsnest_data::{RnEdge, RnNet, RnNode};
