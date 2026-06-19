//! Board loading + coordinates + ref.pin → pad resolution.

use kicad_connectivity::BoardItemRef;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::Board;
use kicad_pcb::parse_board_bytes;

pub fn load(path: &str) -> Board {
    let bytes = std::fs::read(path).unwrap_or_else(|e| die(&format!("read {path}: {e}")));
    parse_board_bytes(&bytes, path).unwrap_or_else(|e| die(&format!("parse {path}: {e:?}")))
}

pub fn die(msg: &str) -> ! {
    eprintln!("pcbr: {msg}");
    std::process::exit(2);
}

/// PCB internal units are nm (1 mm = 1e6 IU).
pub fn iu_mm(iu: i32) -> f64 {
    iu as f64 / 1_000_000.0
}

// A coordinate-conversion helper kept on the shared `load` surface for later
// phases; no current caller. [review A9]
#[allow(dead_code)]
pub fn xy_mm(p: Vector2I) -> (f64, f64) {
    (iu_mm(p.x), iu_mm(p.y))
}

/// `"R1.2"` → ("R1", "2").
pub fn split_ref_pin(s: &str) -> Option<(&str, &str)> {
    s.rsplit_once('.')
}

/// Locate a pad by refdes + pin number → (footprint index, pad index).
pub fn find_pad(board: &Board, refdes: &str, pin: &str) -> Option<(usize, usize)> {
    let f = board.footprints.iter().position(|fp| fp.reference() == refdes)?;
    let p = board.footprints[f].pads.iter().position(|pd| pd.number == pin)?;
    Some((f, p))
}

// Resolves a ref.pin straight to a `BoardItemRef::Pad` — a convenience over
// `find_pad` for the connectivity helpers; no current caller. [review A9]
#[allow(dead_code)]
pub fn pad_ref(board: &Board, refdes: &str, pin: &str) -> Option<BoardItemRef> {
    find_pad(board, refdes, pin).map(|(f, p)| BoardItemRef::Pad(f, p))
}

/// Absolute pad position (the parser bakes the footprint transform into pad.pos).
pub fn pad_pos(board: &Board, f: usize, p: usize) -> Vector2I {
    board.footprints[f].pads[p].pos
}
