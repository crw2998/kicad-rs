//! `kicadsexpr` netlist (`netlist_exporter_kicad.cpp`): the same XNODE tree as
//! the XML exporter, serialized as an s-expression (`XNODE::Format`).

use crate::exporter_xml::make_root;
use crate::model::NetlistModel;

/// Serialize the `kicadsexpr` netlist (no trailing newline, matching
/// `PRETTIFIED_FILE_OUTPUTFORMATTER`).
pub fn write(model: &NetlistModel, date: &str, tool: &str) -> String {
    let root = make_root(model, date, tool, true);
    root.to_sexpr()
}
