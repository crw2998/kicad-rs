//! `IndexedFill` (the per-(zone, layer) edge / triangle index the copper
//! clearance and solder-mask item-vs-zone tests collide through) must return
//! exactly what the unindexed `collide_shapes_with_polyset` /
//! `collide_polyset_shape` return — the same hit / miss, the same `actual`
//! and the same location — for every snapshot item shape against every zone
//! fill of a few demo boards, at several clearances, plus point and segment
//! probes placed on, next to and between the fills' own vertices (where the
//! containment parity and the first-minimum tie-breaking are decided).

use std::path::Path;
use std::rc::Rc;

use kicad_drc::board_adapter::{collide_shapes_with_polyset, prepare_drc, BoardSnapshot};
use kicad_drc::providers::fill_index::IndexedFill;
use kicad_math::shape_circle::ShapeCircle;
use kicad_math::shape_collisions::{collide_polyset_shape, OwnedShape};
use kicad_math::shape_rect::ShapeRect;
use kicad_math::shape_segment::ShapeSegment;
use kicad_math::vector2d::Vector2I;

const CLEARANCES: [i32; 5] = [0, 1, 50_000, 200_000, 3_000_000];

fn reference_one(fill: &kicad_math::shape_poly_set::ShapePolySet, s: &OwnedShape, cl: i32) -> Option<(i32, Vector2I)> {
    let mut actual = 0;
    let mut pos = Vector2I::default();
    collide_polyset_shape(fill, &s.as_shape_ref(), cl, Some(&mut actual), Some(&mut pos))
        .then_some((actual, pos))
}

/// Probe shapes around the fill's own geometry: zero-radius circles at
/// vertices / one IU off them / edge midpoints, small circles, segments
/// along and across edges, and rectangles straddling vertices.
fn probes(fill: &kicad_math::shape_poly_set::ShapePolySet, step: usize) -> Vec<OwnedShape> {
    let mut out = Vec::new();
    let mut k = 0usize;
    for p in 0..fill.outline_count() {
        let chains = fill.polygon(p);
        for chain in chains.iter() {
            let pts = chain.cpoints();
            let n = pts.len();
            for i in 0..n {
                k += 1;
                if !k.is_multiple_of(step) {
                    continue;
                }
                let a = pts[i];
                let b = pts[(i + 1) % n];
                let mid = Vector2I::new(((a.x as i64 + b.x as i64) / 2) as i32, ((a.y as i64 + b.y as i64) / 2) as i32);
                for (dx, dy) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1), (1, 1)] {
                    out.push(OwnedShape::Circle(ShapeCircle::new(Vector2I::new(a.x + dx, a.y + dy), 0)));
                }
                out.push(OwnedShape::Circle(ShapeCircle::new(mid, 0)));
                out.push(OwnedShape::Circle(ShapeCircle::new(mid, 120_000)));
                out.push(OwnedShape::Segment(ShapeSegment::new(a, b, 0)));
                out.push(OwnedShape::Segment(ShapeSegment::new(a, mid, 150_000)));
                out.push(OwnedShape::Segment(ShapeSegment::new(
                    Vector2I::new(mid.x - 300_000, mid.y - 200_000),
                    Vector2I::new(mid.x + 300_000, mid.y + 200_000),
                    100_000,
                )));
                // Horizontal / vertical probes through a vertex (row/column
                // degeneracies of the crossing test).
                out.push(OwnedShape::Segment(ShapeSegment::new(
                    Vector2I::new(a.x - 400_000, a.y),
                    Vector2I::new(a.x + 400_000, a.y),
                    0,
                )));
                out.push(OwnedShape::Segment(ShapeSegment::new(
                    Vector2I::new(a.x, a.y - 400_000),
                    Vector2I::new(a.x, a.y + 400_000),
                    20_000,
                )));
                out.push(OwnedShape::Rect(ShapeRect::from_pos_wh(
                    Vector2I::new(a.x - 150_000, a.y - 100_000),
                    300_000,
                    200_000,
                )));
            }
        }
    }
    out
}

/// `max_lists`: at most this many shape lists per fill (an even sample of
/// the item shapes, then of the probes).
fn check_board(path: &str, probe_step: usize, max_lists: usize) {
    if !Path::new(path).exists() {
        eprintln!("C++ tree not available; skipping {path}");
        return;
    }
    let bytes = std::fs::read(path).expect("read board");
    let board = kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&bytes, path).expect("parse board");
    let prepared = prepare_drc(&board, None, None, true).expect("prepare_drc");
    let snap: Rc<BoardSnapshot> = prepared.snapshot.clone();

    let mut queries = 0usize;
    let mut hits = 0usize;

    for (zone_idx, zone) in snap.zones.iter().enumerate() {
        for &layer in zone.fills.keys() {
            let Some(fill) = snap.collision_fill(zone_idx, layer) else { continue };
            let indexed = IndexedFill::new(fill.clone());

            let mut shape_lists: Vec<Vec<OwnedShape>> = Vec::new();
            for item in &snap.items {
                let shapes = item.shape(layer);
                if !shapes.is_empty() {
                    shape_lists.push(shapes.as_ref().clone());
                }
                if let Some(hole) = &item.hole {
                    shape_lists.push(vec![OwnedShape::Segment(hole.clone())]);
                }
            }
            let probe_lists: Vec<Vec<OwnedShape>> =
                probes(&fill, probe_step).into_iter().map(|s| vec![s]).collect();
            let sample = |lists: Vec<Vec<OwnedShape>>| -> Vec<Vec<OwnedShape>> {
                let stride = lists.len().div_ceil(max_lists / 2).max(1);
                lists.into_iter().step_by(stride).collect()
            };
            let mut shape_lists = sample(shape_lists);
            shape_lists.extend(sample(probe_lists));

            for shapes in &shape_lists {
                for cl in CLEARANCES {
                    let want = collide_shapes_with_polyset(shapes, &fill, cl);
                    let got = indexed.collide_shapes(shapes, cl);
                    assert_eq!(got, want, "{path}: zone {zone_idx} {layer:?} clearance {cl} shapes {shapes:?}");
                    for s in shapes {
                        assert_eq!(
                            indexed.collide_shape(&s.as_shape_ref(), cl),
                            reference_one(&fill, s, cl),
                            "{path}: zone {zone_idx} {layer:?} clearance {cl} shape {s:?}"
                        );
                    }
                    queries += 1;
                    hits += want.is_some() as usize;
                }
            }
        }
    }

    eprintln!("{path}: {queries} queries, {hits} hits");
    assert!(hits > 0 && hits < queries, "{path}: degenerate probe set");
}

const BOARDS: [&str; 4] = [
    "/root/workspace/kicad/demos/pic_programmer/pic_programmer.kicad_pcb",
    "/root/workspace/kicad/demos/interf_u/interf_u.kicad_pcb",
    "/root/workspace/kicad/demos/video/video.kicad_pcb",
    "/root/workspace/kicad/demos/kit-dev-coldfire-xilinx_5213/kit-dev-coldfire-xilinx_5213.kicad_pcb",
];

/// Sampled (fast enough for a debug build).
#[test]
fn fill_index_matches_polyset_collide() {
    for path in BOARDS {
        check_board(path, 5, 80);
    }
}

/// A much denser sample (up to 4000 shape lists per fill). Slow without
/// optimisation: `cargo test --release -p kicad-drc --test fill_index -- --ignored`.
#[test]
#[ignore]
fn fill_index_matches_polyset_collide_dense() {
    for path in BOARDS {
        check_board(path, 2, 4000);
    }
}
