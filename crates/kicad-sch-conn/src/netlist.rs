//! The net-membership view of the graph, mirroring
//! `NETLIST_EXPORTER_XML::makeListOfNets( GNL_OPT_KICAD )`
//! (`eeschema/netlist_exporters/netlist_exporter_xml.cpp:1115`) — used by
//! the oracle comparison against `kicad-cli sch export netlist`.

use std::collections::BTreeSet;

use kicad_sch::sch_screen::SchItem;

use crate::connection_graph::{ConnectionGraph, ItemKind};
use crate::string_utils::str_num_cmp;

/// One `<node>`: (reference, pin number).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct NetNode {
    pub reference: String,
    pub pin: String,
}

/// One `<net>`: name + nodes.
#[derive(Debug, Clone)]
pub struct NetRecord {
    pub name: String,
    pub nodes: Vec<NetNode>,
}

/// `makeListOfNets` with `GNL_OPT_KICAD` (the `kicadsexpr` netlist):
/// - net names stay escaped;
/// - pins of symbols excluded from board (or on excluded sheets) skipped;
/// - power/virtual symbols (`#` references) skipped;
/// - duplicate (ref, pin-number) nodes removed;
/// - nets that end up with no nodes are dropped.
pub fn netlist_nets(graph: &ConnectionGraph<'_>) -> Vec<NetRecord> {
    let sch = graph.sch;
    let mut nets: Vec<NetRecord> = Vec::new();

    for ((net_name, _code), subgraphs) in graph.net_map() {
        if subgraphs.is_empty() {
            continue;
        }

        let mut nodes: BTreeSet<NetNode> = BTreeSet::new();

        for &sg in subgraphs {
            let subgraph = &graph.subgraphs[sg];
            let sheet = &graph.sheet_list.paths[subgraph.sheet];

            // Sheets excluded from board exclude all their pins.
            let sheet_excluded = sheet.nodes.iter().any(|node| {
                sch.sheet_item(node)
                    .map(|s| s.excluded_from_board)
                    .unwrap_or(false)
            });

            for &item in &subgraph.items {
                let ItemKind::SymbolPin { symbol, pin } = graph.arena[item].kind else {
                    continue;
                };

                let data = &graph.arena[item];
                let screen = &sch.screens[data.screen];
                let entry = &screen.symbols[symbol];
                let SchItem::Symbol(sym) = &screen.file.items[entry.item_idx] else {
                    continue;
                };

                if sheet_excluded || sym.symbol.excluded_from_board {
                    continue;
                }

                let reference = sch.symbol_ref(data.screen, entry, sheet, false);

                // Skip power symbols and virtual symbols.
                if reference.starts_with('#') {
                    continue;
                }

                nodes.insert(NetNode {
                    reference,
                    pin: entry.pins[pin].number.clone(),
                });
            }
        }

        if nodes.is_empty() {
            continue;
        }

        nets.push(NetRecord {
            name: net_name.clone(),
            nodes: nodes.into_iter().collect(),
        });
    }

    // Netlist ordering: net name (StrNumCmp), then nodes (already sorted).
    nets.sort_by(|a, b| str_num_cmp(&a.name, &b.name));
    nets
}
