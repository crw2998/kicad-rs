//! Helper: prints "UNCONNECTED <n>" for the board in CONN_BOARD.
use kicad_connectivity::ConnectivityData;
use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes;

#[test]
#[ignore]
fn print_unconnected() {
    let path = std::env::var("CONN_BOARD").unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let board = parse_board_bytes(&bytes, &path).unwrap();
    let conn = ConnectivityData::build(&board);
    println!("UNCONNECTED {}", conn.unconnected_count(true));
}
