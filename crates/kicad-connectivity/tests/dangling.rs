//! Focused tests for `ConnectivityData::test_track_endpoint_dangling`
//! (port of `CONNECTIVITY_DATA::TestTrackEndpointDangling`).
//!
//! Uses a tiny synthetic board (inline s-expr) so the via-dangling branches
//! that the real trail-cam board does not exercise (single-layer via,
//! unconnected via) are covered, alongside the trace branch.

use kicad_connectivity::{BoardItemRef, ConnectivityData};
use kicad_pcb::board::TrackItem;
use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes;

/// Synthetic board:
/// * Via A @(50,50): connected to one F.Cu track only -> DANGLING (single layer).
/// * Via B @(80,80): connected to an F.Cu track and a B.Cu track -> NOT dangling.
/// * Via C @(10,10): no copper touches it, net > 0 -> DANGLING (no connection).
/// * T1 F.Cu (50,50)-(60,50): start on via A, far end free -> DANGLING track.
/// * T2 F.Cu (80,80)-(90,80): start on via B, far end free -> DANGLING track.
/// * T3 B.Cu (80,80)-(70,80): start on via B, far end free -> DANGLING track.
const BOARD: &str = r#"(kicad_pcb (version 20240108) (generator "pcbnew")
  (general (thickness 1.6))
  (paper "A4")
  (layers
    (0 "F.Cu" signal)
    (31 "B.Cu" signal)
    (44 "Edge.Cuts" user)
  )
  (setup (pad_to_mask_clearance 0))
  (net 0 "")
  (net 1 "N1")
  (net_class "Default" ""
    (clearance 0.1) (trace_width 0.254)
    (via_dia 0.6) (via_drill 0.3) (uvia_dia 0.3) (uvia_drill 0.1))
  (via (at 50 50) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1)
    (uuid "00000000-0000-0000-0000-0000000000a1"))
  (via (at 80 80) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1)
    (uuid "00000000-0000-0000-0000-0000000000b1"))
  (via (at 10 10) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1)
    (uuid "00000000-0000-0000-0000-0000000000c1"))
  (segment (start 50 50) (end 60 50) (width 0.254) (layer "F.Cu") (net 1)
    (uuid "00000000-0000-0000-0000-0000000000t1"))
  (segment (start 80 80) (end 90 80) (width 0.254) (layer "F.Cu") (net 1)
    (uuid "00000000-0000-0000-0000-0000000000t2"))
  (segment (start 80 80) (end 70 80) (width 0.254) (layer "B.Cu") (net 1)
    (uuid "00000000-0000-0000-0000-0000000000t3"))
)
"#;

fn counts(board: &kicad_pcb::board::Board) -> (usize, usize) {
    let mut data = ConnectivityData::build(board);
    let mut track_d = 0usize;
    let mut via_d = 0usize;
    for i in 0..board.tracks.len() {
        let (is_via, r) = match &board.tracks[i] {
            TrackItem::Track(_) => (false, BoardItemRef::Track(i)),
            TrackItem::Arc(_) => (false, BoardItemRef::Arc(i)),
            TrackItem::Via(_) => (true, BoardItemRef::Via(i)),
        };
        if data.test_track_endpoint_dangling(r, true).is_some() {
            if is_via {
                via_d += 1;
            } else {
                track_d += 1;
            }
        }
    }
    (track_d, via_d)
}

#[test]
fn synthetic_via_and_track_dangling() {
    let board = parse_board_bytes(BOARD.as_bytes(), "synthetic.kicad_pcb").expect("parse");
    let (track_d, via_d) = counts(&board);
    // Via A (single layer) + Via C (no connection) dangle; Via B (two layers) does not.
    assert_eq!(via_d, 2, "via_dangling");
    // T1, T2, T3 each have one free end.
    assert_eq!(track_d, 3, "track_dangling");
}

/// Regression against the real trail-cam board: the oracle (KiCad 9.0.2) reports
/// exactly 6 dangling tracks and 0 dangling vias.
#[test]
fn trailcam_dangling_matches_oracle() {
    let path = "/root/workspace/scratch/route-jlc/rvD/trailcam.kicad_pcb";
    if !std::path::Path::new(path).exists() {
        eprintln!("skip: trail-cam board missing");
        return;
    }
    let bytes = std::fs::read(path).expect("read");
    let board = parse_board_bytes(&bytes, path).expect("parse");
    let (track_d, via_d) = counts(&board);
    assert_eq!(track_d, 6, "track_dangling");
    assert_eq!(via_d, 0, "via_dangling");
}

/// Part-2 regression: every connected item marks its net dirty (mirroring
/// `CN_CONNECTIVITY_ALGO::Add` -> `markItemNetAsDirty`), so the per-net ratsnest
/// is built for *all* nets — not just the lowest ones. On the trail-cam board
/// KiCad 9.0.2 reports exactly 2 unconnected items, both on net SD_D1 (a tangle
/// of rip-stub fragments). Before the fix `net_count()` was 2 and SD_D1's
/// ratsnest was never built, so `unconnected_count` was 0.
#[test]
fn trailcam_unconnected_matches_oracle() {
    let path = "/root/workspace/scratch/route-jlc/rvD/trailcam.kicad_pcb";
    if !std::path::Path::new(path).exists() {
        eprintln!("skip: trail-cam board missing");
        return;
    }
    let bytes = std::fs::read(path).expect("read");
    let board = parse_board_bytes(&bytes, path).expect("parse");

    // The ratsnest must cover every net in the board, not just nets 0..1.
    assert_eq!(
        board.net_info.net_count(),
        45,
        "trail-cam board net count"
    );
    let data = ConnectivityData::build(&board);
    assert!(
        data.net_count() >= board.net_info.net_count(),
        "dirty-net coverage must span all nets (net_count={})",
        data.net_count()
    );
    assert_eq!(data.unconnected_count(false), 2, "unconnected_items");

    // Both unconnected edges are on SD_D1.
    let sd = board.net_info.net_by_name("SD_D1").unwrap().net_code;
    assert_eq!(
        data.ratsnest_for_net(sd).map(|r| r.rn_edges.len()),
        Some(2),
        "SD_D1 ratsnest edges"
    );
}
