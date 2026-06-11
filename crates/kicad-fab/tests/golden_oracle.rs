//! Golden-file integration test: the IPC-D-356 output of a real corpus board
//! must byte-match a golden captured from (and verified against) `kicad-cli`
//! 9.0.2. IPC-D-356 has no volatile timestamp, so this is an exact compare.
//!
//! The test is skipped when the KiCad corpus is not present (CI without the
//! C++ tree).

use std::path::Path;

use kicad_fab::export_d356::Ipc356dWriter;
use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes;

const BOARD: &str = "/root/workspace/kicad/qa/data/pcbnew/issue12609.kicad_pcb";
const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/issue12609.d356");

#[test]
fn ipc_d356_matches_oracle_golden() {
    if !Path::new(BOARD).exists() {
        eprintln!("corpus board missing, skipping: {BOARD}");
        return;
    }

    let bytes = std::fs::read(BOARD).expect("read board");
    let mut board = parse_board_bytes(&bytes, BOARD).expect("parse board");
    board.file_name = BOARD.to_string();

    let writer = Ipc356dWriter::new(&board);
    let produced = writer.write();

    let golden = std::fs::read_to_string(GOLDEN).expect("read golden");
    assert_eq!(produced, golden, "IPC-D-356 output drifted from oracle golden");
}
