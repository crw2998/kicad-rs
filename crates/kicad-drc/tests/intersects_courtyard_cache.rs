//! `intersectsCourtyard` acceleration (selector memo, bounding-box reject,
//! per-(item, layer, footprint, side) memo) must answer exactly what the
//! original per-call scan answered: every footprint whose reference matches
//! the `arg` wildcard (or whose UUID equals `arg`), front/back courtyard
//! collided with `collide_shapes_with_polyset( item.shape( layer ), …, 0 )`.
//!
//! The reference below is that original loop, verbatim, evaluated against the
//! same snapshot. Each query is asked twice so the second answer comes from
//! the memo.

use std::path::Path;

use kicad_drc::board_adapter::{
    collide_shapes_with_polyset, prepare_drc, wildcard_match, BoardSnapshot,
};
use kicad_pcb::layer_ids::PcbLayerId;

/// The pre-cache `SnapshotGeometry::intersects_courtyard` body.
fn reference(snap: &BoardSnapshot, id: usize, layer: PcbLayerId, arg: &str, side: Option<bool>) -> bool {
    let shapes = snap.items[id].shape(layer);

    for fp in &snap.footprints {
        let matches = wildcard_match(arg, &fp.reference) || fp.uuid == arg;
        if !matches {
            continue;
        }

        let test_front = side != Some(false);
        let test_back = side != Some(true);

        if test_front
            && !fp.courtyard_front.is_empty()
            && collide_shapes_with_polyset(shapes, &fp.courtyard_front, 0).is_some()
        {
            return true;
        }
        if test_back
            && !fp.courtyard_back.is_empty()
            && collide_shapes_with_polyset(shapes, &fp.courtyard_back, 0).is_some()
        {
            return true;
        }
    }
    false
}

fn check_board(path: &str) {
    if !Path::new(path).exists() {
        eprintln!("C++ tree not available; skipping {path}");
        return;
    }
    let bytes = std::fs::read(path).expect("read board");
    let board = kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&bytes, path).expect("parse board");
    let prepared = prepare_drc(&board, None, None, true).expect("prepare_drc");
    let snap = &prepared.snapshot;

    let mut args: Vec<String> = snap.footprints.iter().map(|fp| fp.reference.clone()).collect();
    args.sort();
    args.dedup();
    let wild: Vec<String> = ["*", "U*", "R?", "?1*", "C*1", "J1", "NOPE*", "nonexistent"]
        .iter()
        .map(|s| s.to_string())
        .chain(snap.footprints.first().map(|fp| fp.uuid.clone()))
        .collect();

    let (mut hits, mut queries) = (0usize, 0usize);
    for (id, item) in snap.items.iter().enumerate() {
        let mut layers = vec![item.layer];
        if id % 5 == 0 {
            layers.push(PcbLayerId::UndefinedLayer);
            layers.push(PcbLayerId::BCu);
        }
        for &layer in &layers {
            for (k, arg) in args.iter().chain(wild.iter()).enumerate() {
                // Every argument with side `None`; the front/back variants on
                // a rotating subset to bound the debug-build run time.
                let sides: &[Option<bool>] =
                    if (id + k) % 4 == 0 { &[None, Some(true), Some(false)] } else { &[None] };
                for &side in sides {
                    let want = reference(snap, id, layer, arg, side);
                    for _ in 0..2 {
                        let got = snap.intersects_courtyard_impl(id, layer, arg, side);
                        assert_eq!(
                            got, want,
                            "{path}: item {id} ({:?} {}) layer {layer:?} arg {arg:?} side {side:?}",
                            item.kind, item.uuid
                        );
                    }
                    queries += 1;
                    hits += want as usize;
                }
            }
        }
    }
    eprintln!("{path}: {queries} queries, {hits} true");
    assert!(hits > 0, "{path}: no courtyard hit exercised");
}

#[test]
fn courtyard_memo_matches_uncached_scan_pic_programmer() {
    check_board("/root/workspace/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
}

#[test]
fn courtyard_memo_matches_uncached_scan_interf_u() {
    check_board("/root/workspace/kicad/demos/interf_u/interf_u.kicad_pcb");
}
