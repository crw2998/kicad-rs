//! Debug helper: dump computed nets for a schematic.
use kicad_sch_conn::{netlist_nets, ConnectionGraph, Schematic};

fn main() {
    let path = std::env::args().nth(1).expect("usage: dump_nets <file.kicad_sch>");
    let sch = Schematic::load(std::path::Path::new(&path)).expect("load");
    let graph = ConnectionGraph::calculate(&sch);

    for net in netlist_nets(&graph) {
        let nodes: Vec<String> = net
            .nodes
            .iter()
            .map(|n| format!("{}:{}", n.reference, n.pin))
            .collect();
        println!("{} => {}", net.name, nodes.join(" "));
    }
}
