//! Eeschema connectivity (`eeschema/connection_graph.cpp` and friends),
//! ported for full-rebuild net calculation over a loaded hierarchy.
//!
//! Module map (Rust ← C++ source of truth):
//! - [`schematic`]        ← `eeschema/schematic.cpp` (hierarchy container,
//!   loader-side fixups from `eeschema_helpers.cpp`, `SCH_SYMBOL::UpdatePins`,
//!   `LIB_SYMBOL::Flatten`).
//! - [`sch_sheet_path`]   ← `eeschema/sch_sheet_path.cpp`.
//! - [`sch_connection`]   ← `eeschema/sch_connection.cpp`.
//! - [`connection_graph`] ← `eeschema/connection_graph.cpp`.
//! - [`net_settings`]     ← `common/project/net_settings.cpp`
//!   (`ParseBusVector` / `ParseBusGroup`).
//! - [`string_utils`]     ← `common/string_utils.cpp` (netname escaping,
//!   stacked-pin notation, `StrNumCmp`).
//! - [`netlist`]          ← `eeschema/netlist_exporters/netlist_exporter_xml.cpp`
//!   (`makeListOfNets`, net-membership view only).

#![forbid(unsafe_code)]

pub mod connection_graph;
pub mod net_settings;
pub mod netlist;
pub mod sch_connection;
pub mod sch_sheet_path;
pub mod schematic;
pub mod string_utils;

pub use connection_graph::{ConnectionGraph, ItemKind, Priority, SgId, Subgraph};
pub use net_settings::{parse_bus_group, parse_bus_vector};
pub use netlist::{netlist_nets, NetNode, NetRecord};
pub use sch_connection::{
    is_bus_label, might_be_bus_label, ConnId, ConnectionType, ItemId, SchConnection, SheetKey,
};
pub use sch_sheet_path::{compare_page_num, SheetList, SheetNode, SheetPath};
pub use schematic::{
    EffectivePin, LoadError, Schematic, Screen, SheetReader, StdFsReader, SymbolEntry,
};
