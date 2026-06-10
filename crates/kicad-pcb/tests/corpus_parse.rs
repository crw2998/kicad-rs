//! Corpus test: every `.kicad_pcb` and `.kicad_mod` under the KiCad source
//! tree's `qa/data` and `demos` directories must parse.
//!
//! Boards are streamed one at a time (never more than one in memory).

use std::path::{Path, PathBuf};

use kicad_pcb::pcb_io_kicad_sexpr_parser::{ParsedItem, PcbIoKicadSexprParser};

const ROOTS: [&str; 2] = ["/root/workspace/kicad/qa/data", "/root/workspace/kicad/demos"];

/// The ~85 MB jetson board, parsed by its own (memory-heavy) test.
const BIG_BOARD: &str = "jetson-agx-thor-baseboard/jetson-agx-thor-baseboard.kicad_pcb";

fn collect(root: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, ext, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some(ext) {
            out.push(path);
        }
    }
}

fn parse_one(path: &Path) -> Result<ParsedItem, String> {
    let data = std::fs::read(path).map_err(|e| format!("read error: {e}"))?;
    let mut parser = PcbIoKicadSexprParser::new(&data, path.display().to_string());
    parser.parse().map_err(|e| e.to_string())
}

#[test]
fn parse_all_corpus_boards() {
    let mut boards = Vec::new();
    for root in ROOTS {
        collect(Path::new(root), "kicad_pcb", &mut boards);
    }
    boards.sort();

    assert!(
        boards.len() >= 270,
        "expected the full corpus, found {} boards",
        boards.len()
    );

    let mut failures = Vec::new();
    let mut parsed = 0usize;

    for path in &boards {
        if path.ends_with(BIG_BOARD) {
            continue; // see parse_big_board
        }

        // qa/data/pcbnew/plugins/fakeboard.kicad_pcb is deliberately not a
        // board (an IO-manager CanReadBoard fixture); the C++ parser rejects
        // it too. Assert the failure.
        if path.ends_with("plugins/fakeboard.kicad_pcb") {
            assert!(
                parse_one(path).is_err(),
                "fakeboard fixture unexpectedly parsed"
            );
            continue;
        }

        match parse_one(path) {
            Ok(ParsedItem::Board(_)) => parsed += 1,
            Ok(ParsedItem::Footprint(_)) => {
                failures.push(format!("{}: parsed as footprint", path.display()))
            }
            Err(e) => failures.push(format!("{}: {e}", path.display())),
        }
    }

    assert!(
        failures.is_empty(),
        "{} of {} boards failed:\n{}",
        failures.len(),
        parsed + failures.len(),
        failures.join("\n")
    );

    println!("parsed {parsed} boards");
}

/// The 85 MB board gets its own test so its memory use doesn't stack on top
/// of the rest of the corpus run.
#[test]
fn parse_big_board() {
    let path = Path::new("/root/workspace/kicad/demos").join(BIG_BOARD);

    if !path.exists() {
        eprintln!("big board not present; skipping");
        return;
    }

    match parse_one(&path) {
        Ok(ParsedItem::Board(board)) => {
            assert!(!board.footprints.is_empty());
        }
        other => panic!("big board failed: {other:?}"),
    }
}

#[test]
fn parse_all_corpus_footprints() {
    let mut mods = Vec::new();
    for root in ROOTS {
        collect(Path::new(root), "kicad_mod", &mut mods);
    }
    mods.sort();

    assert!(
        mods.len() >= 370,
        "expected the full corpus, found {} footprints",
        mods.len()
    );

    let mut failures = Vec::new();
    let mut parsed = 0usize;

    for path in &mods {
        match parse_one(path) {
            Ok(ParsedItem::Footprint(_)) => parsed += 1,
            Ok(ParsedItem::Board(_)) => {
                failures.push(format!("{}: parsed as board", path.display()))
            }
            Err(e) => failures.push(format!("{}: {e}", path.display())),
        }
    }

    assert!(
        failures.is_empty(),
        "{} of {} footprints failed:\n{}",
        failures.len(),
        parsed + failures.len(),
        failures.join("\n")
    );

    println!("parsed {parsed} footprints");
}

/// The two royalblue54L_feather NFC-antenna footprints are flagged as
/// paren-damaged in the corpus notes. Their parens actually balance (the
/// quotes hide the suspicious-looking ones), and the per-document C++ parser
/// loads them; assert the observed behavior: they parse as footprints.
#[test]
fn royalblue_feather_footprints_parse() {
    let dir = "/root/workspace/kicad/demos/royalblue54L_feather/nfc_antenna/\
               RoyalBlue54L-NFC-Antenna/RoyalBlue54L-NFC-Antenna_Connector_FPC.pretty";

    for name in ["0.5mm-2p.kicad_mod", "Untitled.kicad_mod"] {
        let path = Path::new(dir).join(name);

        if !path.exists() {
            eprintln!("{} not present; skipping", path.display());
            continue;
        }

        match parse_one(&path) {
            Ok(ParsedItem::Footprint(fp)) => {
                assert!(!fp.pads.is_empty(), "{name}: expected pads");
            }
            other => panic!("{name}: {other:?}"),
        }
    }
}
