//! `pads` netlist (`netlist_exporter_pads.cpp`).
//!
//! NOTE(kicad parity / 9.0.2): the 9.0.2 pads exporter iterates the net map in
//! `std::unordered_map` (hash) order and does NOT sort the nets — so the net
//! ordering it emits is implementation-defined and cannot be reproduced
//! byte-for-byte from a different standard library.  Master sorts the nets by
//! name; we follow master (deterministic, sorted) here.  The oracle comparison
//! therefore normalizes pads output by sorting the `*SIGNAL*` blocks (see
//! COVERAGE.md).

use kicad_sch::sch_screen::SchItem;
use kicad_sch::template_fieldnames::FieldT;
use kicad_sch_conn::connection_graph::ConnectionGraph;
use kicad_sch_conn::string_utils::unescape_string;

use crate::text_common::{net_terminals, walk_symbols_by_uuid};

/// Serialize the pads netlist (nets sorted by name).
pub fn write(graph: &ConnectionGraph<'_>) -> String {
    let sch = graph.sch;
    let mut out = String::new();

    out.push_str("*PADS-PCB*\n");
    out.push_str("*PART*\n");

    for sym in walk_symbols_by_uuid(graph, true) {
        let screen = &sch.screens[sym.screen];
        let entry = &screen.symbols[sym.entry_idx];
        let SchItem::Symbol(symbol) = &screen.file.items[entry.item_idx] else {
            continue;
        };

        let mut footprint = unescape_string(
            &symbol
                .field(FieldT::Footprint)
                .map(|f| f.text.text.clone())
                .unwrap_or_default(),
        );
        footprint = footprint.trim().to_owned().replace(' ', "_");

        if footprint.is_empty() {
            footprint = sch.symbol_value(sym.screen, entry, sym.sheet);
            footprint = footprint.replace(' ', "_").trim().to_owned();
        }

        out.push_str(&format!("{:<16} {}\n", sym.reference, footprint));
    }

    out.push('\n');
    write_list_of_nets(graph, &mut out);
    out
}

fn write_list_of_nets(graph: &ConnectionGraph<'_>, out: &mut String) {
    out.push_str("*NET*\n");

    for net in net_terminals(graph) {
        let mut conns: Vec<String> = Vec::new();
        for (reference, pin) in &net.terminals {
            if reference.starts_with('#') {
                continue;
            }
            conns.push(format!("{}.{}", reference, pin));
        }

        if conns.len() > 1 {
            out.push_str(&format!("*SIGNAL* {}\n", net.name));
            for (cnt, conn) in conns.iter().enumerate() {
                out.push_str(conn);
                if cnt != 0 && cnt % 6 == 0 {
                    out.push('\n');
                } else {
                    out.push(' ');
                }
            }
            out.push('\n');
        }
    }

    out.push_str("*END*\n");
}
