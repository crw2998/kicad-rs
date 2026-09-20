//! Board loading + coordinates + ref.pin → pad resolution.

use kicad_connectivity::BoardItemRef;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::Board;
use kicad_pcb::parse_board_bytes;

/// Read + parse a board. Every command loads its board here, so this is also
/// where R3-23's staleness detection starts: the exact bytes read are recorded
/// ([`crate::state_tag::note_loaded`]) so a later write can refuse if the file
/// changed underneath this process. (Recording is in-memory only: no lock, no
/// file write — read-only commands are never slowed or blocked by it.)
pub fn load(path: &str) -> Board {
    let bytes = std::fs::read(path).unwrap_or_else(|e| die(&format!("read {path}: {e}")));
    let board =
        parse_board_bytes(&bytes, path).unwrap_or_else(|e| die(&format!("parse {path}: {e:?}")));
    crate::state_tag::note_loaded(path, &bytes);
    board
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

// ---------------------------------------------------------------------------
// Pad addressing (H3.1)
// ---------------------------------------------------------------------------
//
// Real footprints carry SEVERAL pads sharing one number: a SOT-223's tab and
// pin 2 are both `2`, a USB-C receptacle has four shield pads named `S1`, a
// tact switch has two `1`s and two `2`s. `find_pad` used to take the FIRST
// match silently, so `route --to U2.2` could pick the pad 11 mm away instead of
// the one 4 mm away and still report a clean `connected` — the agent then built
// its next ten decisions on a pad it never touched.
//
// A pad reference is therefore `REF.PIN` plus an optional DISAMBIGUATOR:
//
//   `J1.S1`            — the pad numbered S1; ambiguous when there are several
//                        (resolves to #1 and WARNS, naming every candidate).
//   `J1.S1#2`          — the 2nd pad numbered S1, 1-based, in board (file) order.
//   `J1.S1@3.25,20.68` — the pad numbered S1 nearest (3.25, 20.68) mm — the form
//                        `locate` / `ratsnest` print, so a coordinate read off
//                        one of those reports can be pasted straight back in.
//
// The suffix is only interpreted when it PARSES (a positive integer after `#`,
// two numbers after `@`), so a pad whose number genuinely contains `#`/`@`
// still resolves by its literal name.

/// How a pad reference picks among the pads sharing its number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PadSelect {
    /// No disambiguator: the first pad with that number (and a warning when
    /// there is more than one).
    First,
    /// `#N` — the N-th pad with that number, 1-based, in board order.
    Index(usize),
    /// `@x,y` — the pad with that number nearest this mm coordinate.
    Near(f64, f64),
}

/// `"R1.2"` → ("R1", "2"). The pin token may still carry a `#N` / `@x,y`
/// disambiguator — [`split_pad_selector`] strips that.
///
/// The split is the LAST `.` before any `#`/`@` selector, so a coordinate
/// selector's own decimal points (`J1.S1@3.25,20.68`) never get mistaken for the
/// refdes/pin separator. With no selector this is exactly `rsplit_once('.')`.
pub fn split_ref_pin(s: &str) -> Option<(&str, &str)> {
    let cut = s.find(['#', '@']).unwrap_or(s.len());
    let dot = s[..cut].rfind('.')?;
    Some((&s[..dot], &s[dot + 1..]))
}

/// Split a pin token into the pad NUMBER and its selector:
/// `"S1"` → ("S1", First), `"S1#2"` → ("S1", Index(2)),
/// `"S1@3.25,20.68"` → ("S1", Near(3.25, 20.68)).
///
/// A suffix that does not parse is left as part of the number, so a literal pad
/// name containing `#`/`@` keeps working.
pub fn split_pad_selector(pin: &str) -> (&str, PadSelect) {
    if let Some((num, idx)) = pin.rsplit_once('#') {
        if let Ok(n) = idx.parse::<usize>() {
            if n >= 1 {
                return (num, PadSelect::Index(n));
            }
        }
    }
    if let Some((num, at)) = pin.rsplit_once('@') {
        if let Some((x, y)) = at.split_once(',') {
            if let (Ok(x), Ok(y)) = (x.trim().parse::<f64>(), y.trim().parse::<f64>()) {
                return (num, PadSelect::Near(x, y));
            }
        }
    }
    (pin, PadSelect::First)
}

/// The footprint index for a refdes.
pub fn find_footprint(board: &Board, refdes: &str) -> Option<usize> {
    board.footprints.iter().position(|fp| fp.reference() == refdes)
}

/// EVERY pad index in `refdes` whose number is `number` (the literal number —
/// pass the output of [`split_pad_selector`], not the raw pin token), in board
/// order. The 1-based position in this list is the `#N` suffix.
pub fn find_pads(board: &Board, refdes: &str, number: &str) -> Vec<usize> {
    let Some(f) = find_footprint(board, refdes) else { return Vec::new() };
    board.footprints[f]
        .pads
        .iter()
        .enumerate()
        .filter(|(_, pd)| pd.number == number)
        .map(|(i, _)| i)
        .collect()
}

/// Locate a pad by refdes + pin token → (footprint index, pad index). The pin
/// token may carry a `#N` / `@x,y` disambiguator (see [`split_pad_selector`]);
/// without one this is the historic "first pad with that number".
pub fn find_pad(board: &Board, refdes: &str, pin: &str) -> Option<(usize, usize)> {
    let f = find_footprint(board, refdes)?;
    let (number, select) = split_pad_selector(pin);
    let cands = find_pads(board, refdes, number);
    let p = match select {
        PadSelect::First => cands.first().copied()?,
        PadSelect::Index(n) => cands.get(n - 1).copied()?,
        PadSelect::Near(x, y) => *cands.iter().min_by(|&&a, &&b| {
            let d = |p: usize| {
                let q = pad_pos(board, f, p);
                (iu_mm(q.x) - x).hypot(iu_mm(q.y) - y)
            };
            d(a).total_cmp(&d(b))
        })?,
    };
    Some((f, p))
}

/// The UNIQUE pin token for a pad: its number when that number is unique inside
/// the footprint, `number#N` when it is not (and `""` for an unnumbered pad).
/// Round-trips through [`find_pad`], so anything that reports a pad this way can
/// be handed straight back to `route --from/--to`.
pub fn pad_pin_token(board: &Board, f: usize, p: usize) -> String {
    let number = board.footprints[f].pads[p].number.clone();
    if number.is_empty() {
        return number;
    }
    let refdes = board.footprints[f].reference().to_string();
    let cands = find_pads(board, &refdes, &number);
    if cands.len() <= 1 {
        return number;
    }
    let n = cands.iter().position(|&i| i == p).map(|i| i + 1).unwrap_or(1);
    format!("{number}#{n}")
}

/// The UNIQUE reference for a pad: `J1.S1` when the number is unique inside the
/// footprint, `J1.S1#2` when it is not. This is the form `route --from/--to`
/// accepts, so a pad printed by `locate` / `ratsnest` can be pasted straight
/// into a route. An unnumbered pad (no copper reference) prints `J1.(unnumbered)`.
pub fn pad_ref_string(board: &Board, f: usize, p: usize) -> String {
    let refdes = board.footprints[f].reference().to_string();
    let token = pad_pin_token(board, f, p);
    if token.is_empty() {
        return format!("{refdes}.(unnumbered)");
    }
    format!("{refdes}.{token}")
}

/// H3.1 — a pad reference that matches SEVERAL pads must never resolve silently.
/// When `spec` (a full `REF.PIN…` token) carries no disambiguator and its number
/// matches more than one pad, print a WARNING naming the pad that was chosen and
/// every alternative, with the exact `#N` / `@x,y` spellings that name them.
/// Returns true when it warned.
pub fn warn_if_ambiguous(board: &Board, what: &str, spec: &str) -> bool {
    let Some((refdes, pin)) = split_ref_pin(spec) else { return false };
    let (number, select) = split_pad_selector(pin);
    if select != PadSelect::First || number.is_empty() {
        return false;
    }
    let cands = find_pads(board, refdes, number);
    if cands.len() < 2 {
        return false;
    }
    let Some(f) = find_footprint(board, refdes) else { return false };
    let at = |p: usize| {
        let q = pad_pos(board, f, p);
        (iu_mm(q.x), iu_mm(q.y))
    };
    let (cx, cy) = at(cands[0]);
    let others: Vec<String> = cands
        .iter()
        .enumerate()
        .skip(1)
        .map(|(i, &p)| {
            let (x, y) = at(p);
            format!("{refdes}.{number}#{} ({x:.3}, {y:.3})", i + 1)
        })
        .collect();
    eprintln!(
        "pcbr: WARNING {what} {spec} matches {} pads of {refdes} numbered '{number}'; \
         chose {refdes}.{number}#1 at ({cx:.3}, {cy:.3}) mm. Others: {}. Name one exactly \
         with '{refdes}.{number}#N' or '{refdes}.{number}@x,y' (see `locate --ref {refdes}`).",
        cands.len(),
        others.join(", ")
    );
    true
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
