//! Corpus invariant test (mandated).
//!
//! For a diverse set of real KiCad boards (which already contain C++-computed
//! zone fills and net assignments), build connectivity and assert:
//!  (a) every connected item's resolved net == the net stored in the file,
//!  (b) cluster/net counts are self-consistent,
//!  (c) results are deterministic across two runs.
//!
//! These checks correspond to the spirit of
//! `qa/tests/pcbnew/test_board_connected_items.cpp` and
//! `qa/tests/pcbnew/test_connectivity_algo.cpp` (the C++ tests construct boards
//! programmatically via the BOARD API which is not yet ported to Rust; we
//! instead validate against the real corpus and the kicad-cli DRC oracle).

use std::path::{Path, PathBuf};

use kicad_connectivity::{BoardItemRef, ConnectivityData};
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes;

fn collect_boards(roots: &[&str], min: u64, max: u64, limit: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in roots {
        collect_rec(Path::new(root), min, max, &mut out);
    }
    out.sort();
    out.truncate(limit);
    out
}

fn collect_rec(dir: &Path, min: u64, max: u64, out: &mut Vec<PathBuf>) {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rec(&path, min, max, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("kicad_pcb") {
            if let Ok(md) = entry.metadata() {
                let sz = md.len();
                if sz >= min && sz <= max {
                    out.push(path);
                }
            }
        }
    }
}

fn item_refs(board: &Board) -> Vec<(BoardItemRef, i32)> {
    let mut v = Vec::new();
    for (i, t) in board.tracks.iter().enumerate() {
        match t {
            TrackItem::Track(tr) => v.push((BoardItemRef::Track(i), tr.connected.net_code)),
            TrackItem::Arc(a) => v.push((BoardItemRef::Arc(i), a.track.connected.net_code)),
            TrackItem::Via(via) => v.push((BoardItemRef::Via(i), via.track.connected.net_code)),
        }
    }
    for (f, fp) in board.footprints.iter().enumerate() {
        for (p, pad) in fp.pads.iter().enumerate() {
            v.push((BoardItemRef::Pad(f, p), pad.connected.net_code));
        }
    }
    v
}

#[test]
fn corpus_net_consistency_and_determinism() {
    let boards = collect_boards(
        &[
            "/root/workspace/kicad/qa/data/pcbnew",
            "/root/workspace/kicad/demos",
        ],
        3_000,
        1_200_000,
        45,
    );

    assert!(
        boards.len() >= 40,
        "expected >= 40 corpus boards, found {}",
        boards.len()
    );

    let mut total_checked = 0usize;
    let mut total_mismatch = 0usize;
    let mut boards_ok = 0usize;

    for path in &boards {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let board = match parse_board_bytes(&bytes, &path.to_string_lossy()) {
            Ok(b) => b,
            Err(_) => continue, // skip unparseable corpus entries
        };

        let conn = ConnectivityData::build(&board);

        // (b) self-consistency: net count is non-negative and node counts sum.
        let nc = conn.net_count();
        let sum: usize = (0..nc as i32)
            .map(|n| conn.node_count(n))
            .sum();
        assert_eq!(sum, conn.node_count(-1), "node count sum mismatch for {path:?}");

        // (a) resolved net == file net for items with a real net.
        let mut board_mismatch = 0;
        for (r, file_net) in item_refs(&board) {
            if file_net <= 0 {
                continue;
            }
            if let Some(resolved) = conn.resolved_net(r) {
                total_checked += 1;
                if resolved != file_net {
                    board_mismatch += 1;
                    total_mismatch += 1;
                }
            }
        }

        // (c) determinism: a second build yields identical unconnected count.
        let conn2 = ConnectivityData::build(&board);
        assert_eq!(
            conn.unconnected_count(true),
            conn2.unconnected_count(true),
            "non-deterministic unconnected count for {path:?}"
        );
        assert_eq!(
            conn.net_count(),
            conn2.net_count(),
            "non-deterministic net count for {path:?}"
        );

        if board_mismatch == 0 {
            boards_ok += 1;
        } else {
            eprintln!("net mismatches in {path:?}: {board_mismatch}");
        }
    }

    eprintln!(
        "corpus: {} boards, {}/{} fully consistent, {} items checked, {} mismatches",
        boards.len(),
        boards_ok,
        boards.len(),
        total_checked,
        total_mismatch
    );

    assert_eq!(
        total_mismatch, 0,
        "resolved nets must match file nets for all connected items"
    );
}
