//! `PadPointIndex::any_pad_at` (the track-angle test's `board->GetPad( p,
//! layer )`) must answer exactly what the exhaustive scan over every snapshot
//! pad answered. Probed at track endpoints, pad positions and points around
//! them on every copper layer of two demo boards.

use std::path::Path;
use std::rc::Rc;

use kicad_drc::board_adapter::{prepare_drc, shapes_collide_point, BoardSnapshot, PadPointIndex};
use kicad_drc::KicadT;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::layer_ids::PcbLayerId;

/// The pre-index `pad_at` closure body from `run_all::run_tier_a`.
fn reference(snap: &BoardSnapshot, p: Vector2I, layer: PcbLayerId) -> bool {
    snap.items.iter().any(|it| {
        it.kind == KicadT::Pad && it.flash_layer(layer) && shapes_collide_point(it.shape(layer), p, 0)
    })
}

fn check_board(path: &str) {
    if !Path::new(path).exists() {
        eprintln!("C++ tree not available; skipping {path}");
        return;
    }
    let bytes = std::fs::read(path).expect("read board");
    let board = kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&bytes, path).expect("parse board");
    let prepared = prepare_drc(&board, None, None, true).expect("prepare_drc");
    let snap: Rc<BoardSnapshot> = prepared.snapshot.clone();
    let index = PadPointIndex::new(snap.clone());

    let mut points: Vec<Vector2I> = Vec::new();
    for it in &snap.items {
        if let Some((a, b)) = it.track_seg {
            points.push(a);
            points.push(b);
        }
        if it.kind == KicadT::Pad {
            let c = it.position;
            for (dx, dy) in [(0, 0), (1, 0), (0, -1), (250_000, 0), (0, 400_000), (-700_000, 300_000)] {
                points.push(Vector2I::new(c.x + dx, c.y + dy));
            }
            // Just inside / outside the pad's bbox corners.
            let b = it.bbox;
            for (x, y) in [
                (b.get_left(), b.get_top()),
                (b.get_right(), b.get_bottom()),
                (b.get_left() - 1, b.get_top()),
                (b.get_right() + 1, b.get_bottom() + 1),
            ] {
                points.push(Vector2I::new(x, y));
            }
        }
    }

    let layers: Vec<PcbLayerId> = snap.board_copper_layers.iter().collect();
    let mut hits = 0usize;
    for &p in &points {
        for &layer in &layers {
            let want = reference(&snap, p, layer);
            assert_eq!(index.any_pad_at(p, layer), want, "{path}: point {p:?} layer {layer:?}");
            hits += want as usize;
        }
    }
    eprintln!("{path}: {} probes, {hits} on a pad", points.len() * layers.len());
    assert!(hits > 0, "{path}: no probe hit a pad");
}

#[test]
fn pad_point_index_matches_scan_pic_programmer() {
    check_board("/root/workspace/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
}

#[test]
fn pad_point_index_matches_scan_interf_u() {
    check_board("/root/workspace/kicad/demos/interf_u/interf_u.kicad_pcb");
}
