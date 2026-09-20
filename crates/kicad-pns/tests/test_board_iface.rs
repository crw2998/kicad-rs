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

/// R4/J1 (round-3 finding R3-24) — the board OUTLINE is part of the routing
/// world. `tests/data/edge_escape.kicad_pcb` is a 20 x 12 mm rectangle drawn as
/// four `Edge.Cuts` lines around two VBUS pads and a GND connector pad; before
/// the fix `SyncWorld` skipped every graphic, the router saw no edge at all, and
/// `pcbr autoroute` walked VBUS round the connector on the OUTSIDE of the board.
#[test]
fn board_outline_is_synced_as_edge_clearance_obstacles() {
    use kicad_pns::pns_item::Kind;

    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/edge_escape.kicad_pcb");
    let bytes = std::fs::read(&path).expect("read board");
    let board = parse_board_bytes(&bytes, "edge_escape.kicad_pcb").expect("parse board");
    let prepared =
        kicad_drc::board_adapter::prepare_drc(&board, None, None, false).expect("prepare drc");
    let (bw, _iface) = build_from_board(&board, prepared);
    let arena = bw.world.arena();

    let is_edge = |id: &kicad_pns::ItemId| {
        arena.view(*id).base().parent.map(|p| p.on_edge_cuts).unwrap_or(false)
    };
    let edges: Vec<_> = bw.synced_ids.iter().filter(|id| is_edge(id)).copied().collect();
    assert_eq!(edges.len(), 4, "one edge SOLID per Edge.Cuts line");
    for id in &edges {
        let v = arena.view(*id);
        assert_eq!(v.kind(), Kind::Solid);
        assert!(!v.base().routable, "an edge must never be a routing anchor / shoveable");
        assert!(v.base().net.is_none(), "an edge has no net (so it can never be same-net)");
        let l = v.base().layers;
        assert_eq!((l.start(), l.end()), (0, bw.copper_layer_count - 1), "edges cut every layer");
    }

    // The resolver answers an edge pair with EDGE_CLEARANCE (the board's 0.5 mm
    // `copper_edge_clearance` — the rule `drc` reports `copper_edge_clearance`
    // against), NOT with the 0.2 mm copper CLEARANCE it gives two copper items.
    let resolver = bw.world.rule_resolver().expect("resolver installed").clone();
    let pads: Vec<_> = bw
        .synced_ids
        .iter()
        .copied()
        .filter(|id| !is_edge(id) && arena.view(*id).kind() == Kind::Solid)
        .collect();
    assert!(pads.len() >= 2, "setup: the fixture has three pads");
    let e = arena.view(edges[0]);
    let p = arena.view(pads[0]);
    let q = arena.view(pads[1]);
    assert_eq!(resolver.clearance(&e, Some(&p), false), 500_000, "edge -> pad");
    assert_eq!(resolver.clearance(&p, Some(&e), false), 500_000, "pad -> edge (symmetric)");
    assert_ne!(
        resolver.clearance(&p, Some(&q), false),
        500_000,
        "a copper pair must still resolve through CLEARANCE, not the edge rule"
    );
    let e2 = arena.view(edges[1]);
    assert_eq!(resolver.clearance(&e, Some(&e2), false), -1, "two edges never collide");

    // The shared model the pcbr commit guard uses sees the same four primitives.
    let model = kicad_pns::board_edge_model(&board);
    assert_eq!(model.items.iter().map(|i| i.shapes.len()).sum::<usize>(), 4);
}
