//! `orcadpcb2` netlist (`netlist_exporter_orcadpcb2.cpp`).

use kicad_sch::sch_screen::SchItem;
use kicad_sch::template_fieldnames::FieldT;
use kicad_sch_conn::connection_graph::ConnectionGraph;
use kicad_sch_conn::string_utils::unescape_string;

use crate::model::path_as_string;
use crate::text_common::{create_pin_list, pin_net_names, walk_symbols_by_uuid};

const NETLIST_HEAD_STRING: &str = "EESchema Netlist Version 1.1";

/// Serialize the orcadpcb2 netlist.
pub fn write(graph: &ConnectionGraph<'_>, date: &str) -> String {
    let sch = graph.sch;
    let net_names = pin_net_names(graph);
    let mut out = String::new();

    out.push_str(&format!("( {{ {} created  {} }}\n", NETLIST_HEAD_STRING, date));

    for sym in walk_symbols_by_uuid(graph, true) {
        let screen = &sch.screens[sym.screen];
        let entry = &screen.symbols[sym.entry_idx];
        let SchItem::Symbol(symbol) = &screen.file.items[entry.item_idx] else {
            continue;
        };

        let pins = create_pin_list(graph, &net_names, &sym);

        // footprint: GetFootprintFieldText(true), spaces -> '_', empty ->
        // "$noname".
        let mut footprint = unescape_string(
            &symbol
                .field(FieldT::Footprint)
                .map(|f| f.text.text.clone())
                .unwrap_or_default(),
        );
        footprint = footprint.replace(' ', "_");
        if footprint.is_empty() {
            footprint = "$noname".to_owned();
        }

        let tstamps = format!("{}{}", path_as_string(sym.sheet), symbol.common.uuid.as_string());

        let mut value = sch.symbol_value(sym.screen, entry, sym.sheet);
        value = value.replace(' ', "_");

        out.push_str(&format!(" ( {} {}", tstamps, footprint));
        out.push_str(&format!("  {}", sym.reference));
        out.push_str(&format!(" {}", value));
        out.push('\n');

        for pin in &pins {
            if pin.num.is_empty() {
                continue;
            }
            let net_name = pin.net_name.replace(' ', "_");
            out.push_str(&format!("  ( {:>4} {} )\n", pin.num, net_name));
        }

        out.push_str(" )\n");
    }

    out.push_str(")\n*\n");
    out
}
