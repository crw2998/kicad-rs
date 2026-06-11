//! `cadstar` netlist (`netlist_exporter_cadstar.cpp`).

use kicad_sch::sch_screen::SchItem;
use kicad_sch::template_fieldnames::FieldT;
use kicad_sch_conn::connection_graph::ConnectionGraph;
use kicad_sch_conn::string_utils::unescape_string;

use crate::text_common::{net_terminals, walk_symbols_by_uuid};

/// Serialize the cadstar netlist.
pub fn write(graph: &ConnectionGraph<'_>, date: &str, tool: &str) -> String {
    let sch = graph.sch;
    let mut out = String::new();

    out.push_str(".HEA\n");
    out.push_str(&format!(".TIM {}\n", date));
    out.push_str(&format!(".APP \"{}\"\n", tool));
    out.push_str(".TYP FULL\n\n");

    // Footprints section.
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
        if footprint.is_empty() {
            footprint = "$noname".to_owned();
        }

        let mut value = sch.symbol_value(sym.screen, entry, sym.sheet);
        value = value.replace(' ', "_");

        out.push_str(".ADD_COM     ");
        out.push_str(&sym.reference);
        out.push_str(&format!("     \"{}\"", value));
        out.push_str(&format!("     \"{}\"", footprint));
        out.push('\n');
    }

    out.push('\n');

    // Nets section.
    write_list_of_nets(graph, &mut out);

    out.push_str("\n.END\n");
    out
}

fn write_list_of_nets(graph: &ConnectionGraph<'_>, out: &mut String) {
    for net in net_terminals(graph) {
        let net_name = format!("\"{}\"", net.name);
        let mut print_ter = 0;
        let mut init_line = String::new();

        for (reference, pin) in &net.terminals {
            if reference.starts_with('#') {
                continue;
            }
            match print_ter {
                0 => {
                    init_line = format!(
                        "\n.ADD_TER   {}   {}     {}",
                        reference, pin, net_name
                    );
                    print_ter += 1;
                }
                1 => {
                    out.push_str(&init_line);
                    out.push('\n');
                    out.push_str(&format!(".TER       {}   {}\n", reference, pin));
                    print_ter += 1;
                }
                _ => {
                    out.push_str(&format!("            {}   {}\n", reference, pin));
                }
            }
        }
    }
}
