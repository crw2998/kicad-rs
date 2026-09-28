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
pub mod footprint_link_issues;
pub mod lib_symbol_issues;

pub use erc::{ErcRunner, Violation};
pub use erc_report::ErcReport;
pub use erc_settings::{erc_exclusions, ErceT, ErcSettings, PinError, Severity};

use std::path::Path;

/// Build [`ErcSettings`] for a schematic, applying the sibling `.kicad_pro`
/// project's `erc` block (`rule_severities` + `pin_map`) if present — the
/// `SCHEMATIC::ErcSettings()` / `PROJECT_FILE` load the C++ `kicad-cli`
/// performs before running ERC. Returns the settings plus the project's
/// `erc_exclusions` (serialized marker strings).
pub fn load_settings_for_schematic(sch_path: &Path) -> (ErcSettings, Vec<String>) {
    let mut settings = ErcSettings::new();
    let mut exclusions = Vec::new();

    let pro_path = sch_path.with_extension("kicad_pro");
    if let Ok(text) = std::fs::read_to_string(&pro_path) {
        if let Ok(doc) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(erc) = doc.get("erc") {
                settings.apply_project_json(erc);
                exclusions = erc_exclusions(erc);
            }
        }
    }

    (settings, exclusions)
}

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
