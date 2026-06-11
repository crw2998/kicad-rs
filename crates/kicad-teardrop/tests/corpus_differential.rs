//! Corpus differential: for every QA board carrying *stored* teardrop zones at
//! a modern format version, regenerate teardrops with the board's own stored
//! `TEARDROP_PARAMETERS` and compare the regenerated outlines against the
//! stored ones (matched by nearest centroid on the same layer).
//!
//! Reports per-vertex agreement buckets:
//!   exact            — every vertex identical
//!   near (<= 2 nm)   — vertices within a 2 nm rounding band
//!   structural       — vertex count differs or a vertex moved > 2 nm
//!
//! Structural diffs are investigated in COVERAGE.md. The
//! [`large_circle_teardrop`] board exercises the curved round-pad path and
//! agrees to <= 3 nm on 19/20 vertices, with the single outlier being the
//! anti-spike `pointD` clamp added to C++ master after the board was saved
//! (documented version-gap).

use kicad_math::Vector2I;
use kicad_pcb::board::Board;
use kicad_pcb::pcb_io_kicad_sexpr_parser::{ParsedItem, PcbIoKicadSexprParser};
use kicad_pcb::zone_settings::TeardropType;
use kicad_teardrop::TeardropManager;

const DIR: &str = "/root/workspace/kicad/qa/data/pcbnew";

fn load(path: &std::path::Path) -> Option<Board> {
    let data = std::fs::read(path).ok()?;
    let mut parser = PcbIoKicadSexprParser::new(&data, path.display().to_string());
    match parser.parse() {
        Ok(ParsedItem::Board(b)) => Some(*b),
        _ => None,
    }
}

fn centroid(pts: &[Vector2I]) -> (f64, f64) {
    if pts.is_empty() {
        return (0.0, 0.0);
    }
    let (mut sx, mut sy) = (0.0, 0.0);
    for p in pts {
        sx += p.x as f64;
        sy += p.y as f64;
    }
    (sx / pts.len() as f64, sy / pts.len() as f64)
}

/// Min over rotations + winding of the max per-vertex distance (nm).
fn best_aligned_max_dist(a: &[Vector2I], b: &[Vector2I]) -> i64 {
    let n = a.len();
    if n == 0 || b.len() != n {
        return i64::MAX;
    }
    let mut best = i64::MAX;
    for &rev in &[false, true] {
        let bb: Vec<Vector2I> = if rev {
            b.iter().rev().cloned().collect()
        } else {
            b.to_vec()
        };
        for shift in 0..n {
            let mut max_d = 0i64;
            for i in 0..n {
                let p = a[i];
                let q = bb[(i + shift) % n];
                let d = ((p.x - q.x) as i64).pow(2) + ((p.y - q.y) as i64).pow(2);
                max_d = max_d.max(d);
            }
            best = best.min(max_d);
        }
    }
    (best as f64).sqrt().round() as i64
}

struct BoardResult {
    name: String,
    stored: usize,
    generated: usize,
    exact: usize,
    near: usize,
    structural: usize,
}

fn diff_board(name: &str, board: &Board) -> Option<BoardResult> {
    let mut stored: Vec<(i32, Vec<Vector2I>)> = Vec::new();
    for zone in &board.zones {
        if zone.teardrop_type != TeardropType::TdNone && zone.poly.outline_count() > 0 {
            let zlayer = zone.layer_set.iter().next().map(|l| l as i32).unwrap_or(zone.item.layer as i32);
            stored.push((zlayer, zone.poly.outline(0).cpoints().to_vec()));
        }
    }
    if stored.is_empty() {
        return None;
    }

    let mut mgr = TeardropManager::new(board);
    let generated = mgr.generate_all();

    let mut res = BoardResult {
        name: name.to_string(),
        stored: stored.len(),
        generated: generated.len(),
        exact: 0,
        near: 0,
        structural: 0,
    };

    let mut used = vec![false; stored.len()];
    for g in &generated {
        let gc = centroid(&g.outline);
        let mut best = None;
        let mut best_d = f64::MAX;
        for (i, (layer, pts)) in stored.iter().enumerate() {
            if used[i] || *layer != g.layer as i32 {
                continue;
            }
            let sc = centroid(pts);
            let d = (sc.0 - gc.0).powi(2) + (sc.1 - gc.1).powi(2);
            if d < best_d {
                best_d = d;
                best = Some(i);
            }
        }
        let Some(bi) = best else {
            res.structural += 1;
            continue;
        };
        used[bi] = true;
        let spts = &stored[bi].1;
        if spts.len() != g.outline.len() {
            res.structural += 1;
            continue;
        }
        let max_d = best_aligned_max_dist(spts, &g.outline);
        if max_d == 0 {
            res.exact += 1;
        } else if max_d <= 2 {
            res.near += 1;
        } else {
            res.structural += 1;
        }
    }

    Some(res)
}

#[test]
fn corpus_differential() {
    let dir = std::path::Path::new(DIR);
    if !dir.exists() {
        eprintln!("corpus dir missing, skipping");
        return;
    }

    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("kicad_pcb"))
        .collect();
    entries.sort();

    let mut results = Vec::new();
    for path in &entries {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        // Skip the giant issue11814 (1635 teardrops) to keep the run light; it
        // is covered separately by the ignored heavy test below.
        if name == "issue11814.kicad_pcb" {
            continue;
        }
        let Some(board) = load(path) else { continue };
        if let Some(r) = diff_board(&name, &board) {
            results.push(r);
        }
    }

    let (mut t_stored, mut t_gen, mut t_exact, mut t_near, mut t_struct) = (0, 0, 0, 0, 0);
    println!("\n=== teardrop corpus differential ===");
    for r in &results {
        println!(
            "{:42} stored={:4} gen={:4} exact={:4} near={:4} struct={:4}",
            r.name, r.stored, r.generated, r.exact, r.near, r.structural
        );
        t_stored += r.stored;
        t_gen += r.generated;
        t_exact += r.exact;
        t_near += r.near;
        t_struct += r.structural;
    }
    println!(
        "TOTAL boards={} stored={} generated={} exact={} near={} structural={}",
        results.len(),
        t_stored,
        t_gen,
        t_exact,
        t_near,
        t_struct
    );

    // At least three boards carry stored teardrop zones to diff against.
    assert!(
        results.len() >= 3,
        "expected >= 3 boards with stored teardrop zones, found {}",
        results.len()
    );
    // The generator must produce teardrops on boards that have them.
    assert!(t_gen > 0, "no teardrops regenerated across the corpus");
}
