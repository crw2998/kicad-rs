//! pcbnew 9.0.2 python refill oracle: for old-format boards (version <=
//! 20241229), refill with the system `pcbnew` (KiCad 9.0.2) via python,
//! re-parse the saved board, refill the same board with our filler, and
//! compare per-zone-per-layer (same EXACT / MICRO / STRUCT classification as
//! the stored-fill differential).
//!
//! Our filler ports KiCad *master*; differences caused by master-vs-9.0.2
//! algorithm changes are expected on some boards and are characterized in
//! COVERAGE.md (the test prints the classification table; it gates on the
//! oracle pipeline working, not on exact parity).
//!
//! Temp files are deleted per board. Run with `--test-threads=1`.

use std::collections::BTreeMap;
use std::process::Command;

use kicad_math::shape_poly_set::ShapePolySet;
use kicad_pcb::board::Board;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_zone_filler::zone_filler::FillOptions;
use kicad_zone_filler::ZoneFiller;

const KICAD: &str = "/root/workspace/kicad";

/// Old-format corpus boards (file version <= 20241229) with zones.
/// Kept small (the 1.9 GiB container OOMs when the pcbnew python process and
/// a large in-memory refill coexist).
const BOARDS: &[&str] = &[
    "demos/ecc83/ecc83-pp.kicad_pcb",
    "qa/data/pcbnew/issue12609.kicad_pcb",
    "qa/data/pcbnew/issue12831.kicad_pcb",
    "qa/data/pcbnew/issue12964/issue12964.kicad_pcb",
    "qa/data/pcbnew/issue1358.kicad_pcb",
    "qa/data/pcbnew/issue14130.kicad_pcb",
    "qa/data/pcbnew/issue14334.kicad_pcb",
    "qa/data/pcbnew/issue15280.kicad_pcb",
    "qa/data/pcbnew/issue16182.kicad_pcb",
    "qa/data/pcbnew/issue18142.kicad_pcb",
    "qa/data/pcbnew/issue19090/issue19090.kicad_pcb",
    "qa/data/pcbnew/issue19956/issue19956.kicad_pcb",
    "qa/data/pcbnew/fill_bad.kicad_pcb",
    "qa/data/pcbnew/intersectingzones.kicad_pcb",
];

fn parse_board(path: &str) -> Board {
    let pcb = std::fs::read(path).expect("board file");
    kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&pcb, path)
        .unwrap_or_else(|e| panic!("parse {path}: {e:?}"))
}

fn project_for(path: &str) -> Option<serde_json::Value> {
    let pro = path.replace(".kicad_pcb", ".kicad_pro");
    std::fs::read_to_string(pro).ok().and_then(|t| serde_json::from_str(&t).ok())
}

fn dru_for(path: &str) -> Option<String> {
    let dru = path.replace(".kicad_pcb", ".kicad_dru");
    std::fs::read_to_string(dru).ok()
}

/// Refill all zones with our filler.
///
/// 9.0.2 has no iterative-refill cache (issue 21746 landed later), so the
/// comparison runs with `iterative_refill: false`.
fn our_refill(path: &str) -> Board {
    let mut board = parse_board(path);
    let prepared = kicad_drc::board_adapter::prepare_drc(
        &board,
        project_for(path).as_ref(),
        dru_for(path).as_deref(),
        true,
    )
    .unwrap_or_else(|e| panic!("prepare {path}: {e:?}"));

    let zone_idx: Vec<usize> = (0..board.zones.len()).collect();
    let mut filler = ZoneFiller::new(
        &mut board,
        &prepared.engine,
        prepared.snapshot.clone(),
        FillOptions { iterative_refill: false },
    );
    filler.fill(&zone_idx, false);
    drop(filler);
    board
}

/// C++ 9.0.2 refill via the python bindings; returns the saved board path.
fn oracle_refill(path: &str, tmp: &str) -> Result<(), String> {
    let script = format!(
        r#"
import pcbnew
b = pcbnew.LoadBoard({path:?})
filler = pcbnew.ZONE_FILLER(b)
filler.Fill(b.Zones())
pcbnew.SaveBoard({tmp:?}, b)
"#
    );

    let out = Command::new("python3")
        .arg("-c")
        .arg(&script)
        .output()
        .map_err(|e| format!("spawn python: {e}"))?;

    if !out.status.success() {
        return Err(format!(
            "oracle failed for {path}: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }

    Ok(())
}

// --- classification (same as stored_fill_differential) ---

fn canonicalize(poly: &ShapePolySet) -> Vec<Vec<Vec<(i32, i32)>>> {
    fn canon_chain(points: Vec<(i32, i32)>) -> Vec<(i32, i32)> {
        if points.is_empty() {
            return points;
        }
        let min_idx =
            points.iter().enumerate().min_by_key(|(_, p)| **p).map(|(i, _)| i).unwrap_or(0);
        let mut out = Vec::with_capacity(points.len());
        out.extend_from_slice(&points[min_idx..]);
        out.extend_from_slice(&points[..min_idx]);
        out
    }

    let mut polys = Vec::new();

    for oi in 0..poly.outline_count() {
        let mut contours = Vec::new();

        let chain = poly.outline(oi);
        let pts: Vec<(i32, i32)> =
            (0..chain.point_count()).map(|i| (chain.cpoint(i).x, chain.cpoint(i).y)).collect();
        contours.push(canon_chain(pts));

        let mut holes = Vec::new();
        for hi in 0..poly.hole_count(oi) {
            let chain = poly.hole(oi, hi);
            let pts: Vec<(i32, i32)> =
                (0..chain.point_count()).map(|i| (chain.cpoint(i).x, chain.cpoint(i).y)).collect();
            holes.push(canon_chain(pts));
        }
        holes.sort();
        contours.extend(holes);

        polys.push(contours);
    }

    polys.sort();
    polys
}

fn perimeter(chain: &kicad_math::shape_line_chain::ShapeLineChain) -> f64 {
    let n = chain.point_count();
    let mut len = 0.0;
    for i in 0..n {
        let a = chain.cpoint(i);
        let b = chain.cpoint((i + 1) % n);
        let dx = (b.x - a.x) as f64;
        let dy = (b.y - a.y) as f64;
        len += (dx * dx + dy * dy).sqrt();
    }
    len
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Exact,
    Micro,
    /// Boundary slivers only: every XOR fragment is a sliver no wider than
    /// ~2*ARC_HIGH_DEF (10 µm) and the relative area delta is < 1e-3 —
    /// i_overlay-vs-Clipper2 round-join / arc vertex placement, within the
    /// fill's own approximation tolerance.
    Sliver,
    Structural,
}

fn classify(oracle: &ShapePolySet, ours: &ShapePolySet) -> (Class, f64, f64) {
    if canonicalize(oracle) == canonicalize(ours) {
        return (Class::Exact, 0.0, 0.0);
    }

    let oracle_area = oracle.area().abs();
    let our_area = ours.area().abs();
    let rel_delta = if oracle_area > 0.0 {
        (oracle_area - our_area).abs() / oracle_area
    } else if our_area > 0.0 {
        1.0
    } else {
        0.0
    };

    let mut xor = oracle.clone_drop_triangulation();
    xor.boolean_xor(ours);

    let mut xor_area = 0.0;
    let mut all_2nm = true;
    let mut all_tol = true;

    for oi in 0..xor.outline_count() {
        let chain = xor.outline(oi);
        let area = chain.area(true).abs();
        xor_area += area;

        let per = perimeter(chain);

        // Mean width <= 2*2nm → all vertices within ~2 nm.
        if area > per * 2.0 {
            all_2nm = false;
        }

        // Mean width <= 2*10µm → within fill approximation tolerance.
        if area > per * 10_000.0 {
            all_tol = false;
        }
    }

    if rel_delta < 1e-6 && all_2nm {
        (Class::Micro, rel_delta, xor_area)
    } else if rel_delta < 1e-3 && all_tol {
        (Class::Sliver, rel_delta, xor_area)
    } else {
        (Class::Structural, rel_delta, xor_area)
    }
}

#[test]
fn oracle_refill_differential() {
    let mut total_exact = 0usize;
    let mut total_micro = 0usize;
    let mut total_sliver = 0usize;
    let mut total_struct = 0usize;
    let mut boards_ok = 0usize;

    println!("| board | exact | micro | sliver | structural |");
    println!("|---|---|---|---|---|");

    for rel in BOARDS {
        let path = format!("{KICAD}/{rel}");
        let tmp = format!(
            "/tmp/oracle_refill_{}.kicad_pcb",
            rel.replace(['/', ' '], "_")
        );

        if let Err(e) = oracle_refill(&path, &tmp) {
            println!("| {rel} | ORACLE-SKIP: {e} |");
            let _ = std::fs::remove_file(&tmp);
            continue;
        }

        // oracle fills, keyed by (zone uuid, layer): the 9.0.2 save can
        // reorder zones, so index keying is not stable here. (All oracle
        // boards carry explicit tstamps.)
        let mut oracle_fills: BTreeMap<(String, PcbLayerId), ShapePolySet> = BTreeMap::new();
        {
            let oracle_board = parse_board(&tmp);
            for zone in &oracle_board.zones {
                for (layer, fill) in &zone.filled_polys_list {
                    if fill.outline_count() > 0 {
                        oracle_fills.insert((zone.item.uuid.as_string(), *layer), fill.clone());
                    }
                }
            }
        }
        let _ = std::fs::remove_file(&tmp);

        let ours = our_refill(&path);

        let mut exact = 0;
        let mut micro = 0;
        let mut sliver = 0;
        let mut structural = 0;
        let empty = ShapePolySet::new();
        let mut seen: std::collections::BTreeSet<(String, PcbLayerId)> = Default::default();

        for zone in &ours.zones {
            for (layer, fill) in &zone.filled_polys_list {
                let key = (zone.item.uuid.as_string(), *layer);
                seen.insert(key.clone());

                let oracle = oracle_fills.get(&key).unwrap_or(&empty);

                if oracle.outline_count() == 0 && fill.outline_count() == 0 {
                    continue;
                }

                let (class, rel_delta, xor_area) = classify(oracle, fill);

                match class {
                    Class::Exact => exact += 1,
                    Class::Micro => micro += 1,
                    Class::Sliver => sliver += 1,
                    Class::Structural => {
                        structural += 1;
                        println!(
                            "    STRUCT {rel}: zone {} layer {:?}: oracle_outlines={} \
                             our_outlines={} rel_area_delta={rel_delta:.3e} \
                             xor_area={xor_area:.3e}",
                            &key.0[..8],
                            layer,
                            oracle.outline_count(),
                            fill.outline_count(),
                        );
                    }
                }
            }
        }

        for (key, oracle) in &oracle_fills {
            if !seen.contains(key) && oracle.outline_count() > 0 {
                structural += 1;
                println!(
                    "    STRUCT {rel}: zone {} layer {:?}: oracle fill present, ours absent",
                    &key.0[..8],
                    key.1
                );
            }
        }

        println!("| {rel} | {exact} | {micro} | {sliver} | {structural} |");

        total_exact += exact;
        total_micro += micro;
        total_sliver += sliver;
        total_struct += structural;
        boards_ok += 1;
    }

    println!(
        "ORACLE TOTAL over {boards_ok} boards: exact={total_exact} micro={total_micro} \
         sliver={total_sliver} structural={total_struct}"
    );

    assert!(boards_ok >= 10, "oracle pipeline only processed {boards_ok} boards (need >= 10)");
    assert!(total_exact + total_micro + total_sliver + total_struct > 0);
}
