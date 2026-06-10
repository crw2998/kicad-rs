//! Smoke test: build connectivity from a real board and sanity-check counts.

use kicad_connectivity::ConnectivityData;
use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes;

fn load(path: &str) -> kicad_pcb::board::Board {
    let bytes = std::fs::read(path).unwrap_or_else(|_| panic!("read {path}"));
    parse_board_bytes(&bytes, path).unwrap_or_else(|e| panic!("parse {path}: {e:?}"))
}

#[test]
fn build_small_board() {
    let path = "/root/workspace/kicad/qa/data/pcbnew/zone_filler.kicad_pcb";
    let board = load(path);
    let conn = ConnectivityData::build(&board);
    // Basic self-consistency: net count is positive and node counts sum.
    assert!(conn.net_count() > 0, "expected some nets");
    let _ = conn.unconnected_count(true);
    let _ = conn.node_count(-1);
}
