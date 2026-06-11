//! Board-iface sync smoke test: load a real `pns_regressions` board, prepare
//! the DRC engine, build the PNS world, and assert the sync produced sane
//! copper geometry + a working DRC-backed resolver.

use std::path::PathBuf;

use kicad_pcb::parse_board_bytes;
use kicad_pns::pns_board_iface::{build_from_board, pns_layer_from_board_layer};

fn boards_dir() -> PathBuf {
    PathBuf::from("/root/workspace/kicad/qa/data/pcbnew/pns_regressions/boards")
}

#[test]
fn layer_mapping_roundtrip() {
    // 2-layer board: F_Cu(0)->0, B_Cu(2)->1.
    assert_eq!(pns_layer_from_board_layer(0, 2), 0);
    assert_eq!(pns_layer_from_board_layer(2, 2), 1);
    // 4-layer board: F_Cu->0, In1_Cu(4)->1, In2_Cu(6)->2, B_Cu->3.
    assert_eq!(pns_layer_from_board_layer(0, 4), 0);
    assert_eq!(pns_layer_from_board_layer(4, 4), 1);
    assert_eq!(pns_layer_from_board_layer(6, 4), 2);
    assert_eq!(pns_layer_from_board_layer(2, 4), 3);
}

#[test]
fn sync_simple_board() {
    let path = boards_dir().join("simple.kicad_pcb");
    if !path.exists() {
        eprintln!("fixture missing, skipping");
        return;
    }
    let bytes = std::fs::read(&path).expect("read board");
    let board = parse_board_bytes(&bytes, "simple.kicad_pcb").expect("parse board");

    let prepared = kicad_drc::board_adapter::prepare_drc(&board, None, None, false)
        .expect("prepare drc");

    let (bw, _iface) = build_from_board(&board, prepared);

    // The board has copper geometry; the sync must produce items.
    assert!(
        !bw.synced_ids.is_empty(),
        "sync produced no items for simple.kicad_pcb"
    );
    assert!(bw.copper_layer_count >= 2);

    // The resolver answers a clearance query between two synced items without
    // panicking (exercises the DRC eval path).
    let root = bw.world.root();
    let ids = &bw.synced_ids;
    if ids.len() >= 2 {
        let a = bw.world.arena().view(ids[0]);
        let b = bw.world.arena().view(ids[1]);
        let resolver = bw.world.rule_resolver().expect("resolver installed").clone();
        let _ = resolver.clearance(&a, Some(&b), false);
    }
    let _ = root;
}
