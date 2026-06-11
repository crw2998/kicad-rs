//! `kicad-erc` — Electrical Rules Check, ported from `eeschema/erc/`
//! (`erc.cpp` `ERC_TESTER`, `erc_item.cpp`, `erc_settings.cpp`,
//! `erc_report.cpp`) plus the connection-graph ERC checks
//! (`connection_graph.cpp` `ercCheck*` / `RunERC`).
//!
//! Entry point: build a [`kicad_sch_conn::ConnectionGraph`] over a loaded
//! schematic, then call [`run_erc`].

#![forbid(unsafe_code)]

pub mod dangling;
pub mod erc;
pub mod erc_item;
pub mod erc_report;
pub mod erc_settings;

pub use erc::{ErcRunner, Violation};
pub use erc_report::ErcReport;
pub use erc_settings::{ErceT, ErcSettings, PinError, Severity};

use kicad_sch_conn::connection_graph::ConnectionGraph;

/// Run all ported headless ERC checks against a built connection graph,
/// returning the violations (mirrors `ERC_TESTER::RunTests` +
/// `CONNECTION_GRAPH::RunERC`).
pub fn run_erc(
    graph: &ConnectionGraph,
    settings: &ErcSettings,
    show_all_errors: bool,
) -> Vec<Violation> {
    ErcRunner::new(graph, settings, show_all_errors).run()
}
