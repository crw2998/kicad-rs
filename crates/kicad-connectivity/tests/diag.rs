//! Diagnostic harness (ignored by default): prints connectivity stats for a
//! board path supplied via the CONN_BOARD env var. Run with:
//!   CONN_BOARD=/path/to/board.kicad_pcb cargo test -p kicad-connectivity \
//!       --test diag -- --ignored --nocapture

use kicad_connectivity::{BoardItemRef, ConnectivityData};
use kicad_pcb::board::TrackItem;
use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes;

#[test]
#[ignore]
fn diag() {
    let path = std::env::var("CONN_BOARD").expect("set CONN_BOARD");
    let bytes = std::fs::read(&path).unwrap();
    let board = parse_board_bytes(&bytes, &path).unwrap();
    let conn = ConnectivityData::build(&board);

    println!("board: {path}");
    println!("  zones={} tracks={} footprints={}",
        board.zones.len(), board.tracks.len(), board.footprints.len());
    println!("  net_count={}", conn.net_count());
    println!("  unconnected(visible)={}", conn.unconnected_count(true));
    println!("  unconnected(all)={}", conn.unconnected_count(false));
    println!("  node_count(all)={}", conn.node_count(-1));

    // Net-consistency: every connected track's resolved net == file net.
    let mut mismatch = 0;
    let mut checked = 0;
    for (i, t) in board.tracks.iter().enumerate() {
        let (r, file_net) = match t {
            TrackItem::Track(tr) => (BoardItemRef::Track(i), tr.connected.net_code),
            TrackItem::Arc(a) => (BoardItemRef::Arc(i), a.track.connected.net_code),
            TrackItem::Via(v) => (BoardItemRef::Via(i), v.track.connected.net_code),
        };
        if file_net <= 0 {
            continue;
        }
        if let Some(resolved) = conn.resolved_net(r) {
            checked += 1;
            if resolved != file_net {
                mismatch += 1;
                if mismatch <= 10 {
                    println!("  MISMATCH track[{i}] file={file_net} resolved={resolved}");
                }
            }
        }
    }
    println!("  track net check: {checked} checked, {mismatch} mismatched");
}
