//! Legacy `.brd` reader (`PCB_IO_KICAD_LEGACY`) corpus + round-trip tests.
//!
//! 1. Every KiCad legacy `.brd` under the tree (header `PCBNEW-BOARD`) loads.
//! 2. Model round-trip: `parse_sexpr(save(load(F)))` deep-equals `load(F)`
//!    after the standard `save_util` normalization — the legacy model goes
//!    through our writer and comes back unchanged.

use std::path::PathBuf;

mod save_util;
use save_util::*;

use kicad_pcb::pcb_io_kicad_legacy::{is_legacy_board, parse_legacy_board_bytes};
use kicad_pcb::pcb_io_kicad_sexpr::save_board_to_string;

const ROOTS: &[&str] = &["/root/workspace/kicad/qa/data", "/root/workspace/kicad/demos"];

/// All `.brd` files whose header marks them as KiCad legacy boards (Eagle and
/// Allegro `.brd` files in the corpus are excluded — different format).
fn legacy_brd_corpus() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in ROOTS {
        collect(std::path::Path::new(root), "brd", &mut out);
    }
    out.retain(|p| {
        std::fs::read(p)
            .map(|d| is_legacy_board(&d))
            .unwrap_or(false)
    });
    out.sort();
    out
}

#[test]
fn legacy_corpus_loads() {
    let files = legacy_brd_corpus();
    assert!(!files.is_empty(), "no legacy .brd files found");

    let mut failures = Vec::new();
    for f in &files {
        let data = match std::fs::read(f) {
            Ok(d) => d,
            Err(e) => {
                failures.push(format!("{}: read {e}", f.display()));
                continue;
            }
        };
        if let Err(e) = parse_legacy_board_bytes(&data, &f.to_string_lossy()) {
            failures.push(format!("{}: {e}", f.display()));
        }
    }

    assert!(
        failures.is_empty(),
        "{} of {} legacy boards failed to load:\n{}",
        failures.len(),
        files.len(),
        failures.join("\n")
    );

    println!("loaded {} legacy .brd boards", files.len());
}

/// `FOOTPRINT::FixUpPadsForBoard` (`footprint.cpp:4905`): the s-expression
/// parser runs this on load, expanding every PTH pad to span all board copper
/// layers. The legacy reader (like C++) does NOT, so a legacy board's PTH pads
/// keep their `At`-mask copper layers. Apply the fix-up to both sides so the
/// load-only expansion the resave introduces doesn't show as a diff.
fn fix_up_pads_for_board(b: &mut kicad_pcb::board::Board) {
    use kicad_pcb::footprint::FootprintStackup;
    use kicad_pcb::lset::Lset;
    use kicad_pcb::padstack::PadAttrib;
    let board_copper = Lset::all_cu_mask(b.copper_layer_count());
    for fp in &mut b.footprints {
        if fp.stackup_mode != FootprintStackup::ExpandInnerLayers {
            continue;
        }
        for pad in &mut fp.pads {
            if pad.attribute == PadAttrib::Pth {
                pad.padstack.layer_set |= board_copper;
            }
        }
    }
}

/// Mirror the writer's drill-omission for zero-drill pads: when both drill
/// dimensions and the shape offset are zero, the `(drill)` token is dropped
/// and reloaded as the PAD ctor default `(1, 1)`.
fn normalize_zero_drill(b: &mut kicad_pcb::board::Board) {
    use kicad_math::vector2d::Vector2I;
    use kicad_pcb::padstack::ALL_LAYERS;
    for fp in &mut b.footprints {
        for pad in &mut fp.pads {
            let offset = pad.padstack.copper_layer(ALL_LAYERS).shape.offset;
            let d = pad.padstack.drill.size;
            if d.x <= 0 && d.y <= 0 && offset.x == 0 && offset.y == 0 {
                pad.padstack.drill.size = Vector2I::new(1, 1);
            }
        }
    }
}

/// Legacy `$CZONE_OUTLINE` corner lists explicitly repeat the first corner to
/// close each contour (the C++ `AppendCorner` keeps it). The s-expression
/// writer drops that redundant closing vertex, so a reload has one fewer
/// point per contour. Remove trailing vertices equal to the contour's first
/// point on both sides so the load-only redundancy doesn't show as a diff.
fn dedup_zone_closing_vertices(b: &mut kicad_pcb::board::Board) {
    for z in &mut b.zones {
        let n = z.poly.outline_count();
        for oi in 0..n {
            let chain = z.poly.outline_mut(oi);
            while chain.point_count() > 1 {
                let last = chain.cpoint(chain.point_count() - 1);
                let first = chain.cpoint(0);
                if last == first {
                    let idx = chain.point_count() - 1;
                    chain.remove(idx, idx);
                } else {
                    break;
                }
            }
        }
    }
}

/// `ZONE::IsIsland()` / the writer's island marking (`pcb_io_kicad_sexpr.cpp`
/// `:2976`): every filled outline of a zone with net code < 1 is written with
/// `(island)`, which the parser records in `insulated_islands`. The computed
/// `insulated_islands` set is otherwise not serialized, so recompute it the
/// same way on both sides (idempotent on the resaved side).
fn recompute_zone_islands(b: &mut kicad_pcb::board::Board) {
    use std::collections::BTreeSet;
    for z in &mut b.zones {
        z.insulated_islands.clear();
        if z.connected.net_code < 1 {
            for (layer, polys) in &z.filled_polys_list {
                let set: BTreeSet<i32> = (0..polys.outline_count()).collect();
                if !set.is_empty() {
                    z.insulated_islands.insert(*layer, set);
                }
            }
        }
    }
}

#[test]
fn legacy_round_trip() {
    let files = legacy_brd_corpus();
    let mut failures = Vec::new();
    let mut checked = 0usize;

    for f in &files {
        let name = f.to_string_lossy().into_owned();
        let data = std::fs::read(f).unwrap();

        let mut original = match parse_legacy_board_bytes(&data, &name) {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("{name}: load {e}"));
                continue;
            }
        };

        // Save through our writer, reparse with the s-expression parser.
        let saved = save_board_to_string(&original);
        let mut reparsed = match parse_board_bytes(saved.as_bytes(), &name) {
            Ok(b) => *b,
            Err(e) => {
                failures.push(format!("{name}: reparse {e}"));
                continue;
            }
        };

        // A zero-drill pad (SMD) is written with the `(drill ...)` token
        // omitted; the parser then restores the PAD ctor default of (1,1)
        // (sexpr pad.rs:42). Apply that writer-omit/reparse transform to the
        // freshly-loaded legacy board too (idempotent on the resaved side).
        fix_up_pads_for_board(&mut original);
        fix_up_pads_for_board(&mut reparsed);
        normalize_zero_drill(&mut original);
        normalize_zero_drill(&mut reparsed);
        dedup_zone_closing_vertices(&mut original);
        dedup_zone_closing_vertices(&mut reparsed);
        recompute_zone_islands(&mut original);
        recompute_zone_islands(&mut reparsed);

        normalize_board(&mut original);
        normalize_board(&mut reparsed);

        if let Some(diff) = board_model_diff(&original, &reparsed) {
            failures.push(format!("{name}: {diff}"));
        } else {
            checked += 1;
        }
    }

    assert!(
        failures.is_empty(),
        "{} of {} legacy round-trips failed:\n{}",
        failures.len(),
        files.len(),
        failures[..failures.len().min(8)].join("\n----\n")
    );

    println!("legacy round-trip verified on {checked} boards");
}
