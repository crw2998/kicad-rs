//! Netlist exporters (`eeschema/netlist_exporters/`), ported to operate over a
//! resolved [`kicad_sch_conn::ConnectionGraph`].
//!
//! Module map (Rust ← C++ source of truth):
//! - [`model`] ← `netlist_exporter_base.cpp` + the data-gathering half of
//!   `netlist_exporter_xml.cpp` (field resolution, footprint/value lookups,
//!   symbol filtering, pin collation, net membership).
//! - [`xnode`] ← `common/xnode.cpp` + the wx XML writer: the `XNODE` tree and
//!   its two serializers (s-expression for `kicadsexpr`, XML for `kicadxml`).
//! - [`exporter_xml`]       ← `netlist_exporter_xml.cpp` (`kicadxml`).
//! - [`exporter_kicad`]     ← `netlist_exporter_kicad.cpp` (`kicadsexpr`).
//! - [`exporter_orcadpcb2`] ← `netlist_exporter_orcadpcb2.cpp`.
//! - [`exporter_cadstar`]   ← `netlist_exporter_cadstar.cpp`.
//! - [`exporter_pads`]      ← `netlist_exporter_pads.cpp`.
//! - [`exporter_allegro`]   ← `netlist_exporter_allegro.cpp`.
//!
//! The SPICE exporters (`netlist_exporter_spice*.cpp`) are deliberately not
//! ported — they require the `eeschema/sim` `SIM_MODEL` library, which is out
//! of scope for this wave (see COVERAGE.md).

#![forbid(unsafe_code)]

pub mod exporter_allegro;
pub mod exporter_cadstar;
pub mod exporter_kicad;
pub mod exporter_orcadpcb2;
pub mod exporter_pads;
pub mod exporter_xml;
pub mod model;
pub mod netclass;
pub mod text_common;
pub mod xnode;

pub use model::NetlistModel;

use kicad_sch_conn::ConnectionGraph;

/// The tool string emitted in headers (`Eeschema <version>`).
pub const TOOL_NAME: &str = "Eeschema 9.0.2";

/// Convenience: build the s-expression (`kicadsexpr`) netlist for a graph.
pub fn export_kicadsexpr(graph: &ConnectionGraph<'_>, date: &str, tool: &str) -> String {
    exporter_kicad::write(&NetlistModel::build(graph), date, tool)
}

/// Convenience: build the generic XML (`kicadxml`) netlist for a graph.
pub fn export_kicadxml(graph: &ConnectionGraph<'_>, date: &str, tool: &str) -> String {
    exporter_xml::write(&NetlistModel::build(graph), date, tool)
}

/// Convenience: build the orcadpcb2 netlist for a graph.
pub fn export_orcadpcb2(graph: &ConnectionGraph<'_>, date: &str) -> String {
    exporter_orcadpcb2::write(graph, date)
}

/// Convenience: build the cadstar netlist for a graph.
pub fn export_cadstar(graph: &ConnectionGraph<'_>, date: &str, tool: &str) -> String {
    exporter_cadstar::write(graph, date, tool)
}

/// Convenience: build the pads netlist for a graph.
pub fn export_pads(graph: &ConnectionGraph<'_>) -> String {
    exporter_pads::write(graph)
}

/// Convenience: build the allegro netlist for a graph.
pub fn export_allegro(graph: &ConnectionGraph<'_>, date: &str) -> String {
    exporter_allegro::write(graph, date)
}
