//! Stored-fill differential: refill every modern-format corpus board (file
//! version >= 20250000, i.e. saved by KiCad master with Clipper2 fills) with
//! the board's own settings and compare our per-zone-per-layer fills against
//! the stored ones.
//!
//! Classification per (zone, layer):
//!  * EXACT  — canonicalized vertex lists identical.
//!  * MICRO  — relative area delta < 1e-6 AND every XOR fragment is a sliver
//!    no wider than ~2 nm (area <= perimeter * 2nm), i.e. all vertices moved
//!    by <= 2 nm.
//!  * STRUCT — anything else.
//!
//! The per-board tables printed by this test (run with `--nocapture`) feed
//! COVERAGE.md. The test gates only on harness health (boards parsed, fills
//! produced) plus the invariants:
//!  * fills stay inside the board outline,
//!  * same-net zones of different priority do not overlap,
//!  * refilling twice is deterministic.
//!
//! Memory note: boards are processed strictly one at a time (run this suite
//! with `--test-threads=1`).

use std::collections::BTreeMap;

use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::Board;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_zone_filler::zone_filler::FillOptions;
use kicad_zone_filler::ZoneFiller;

const KICAD: &str = "/root/workspace/kicad";

/// Modern-format corpus boards (version >= 20250000) with stored fills.
/// (qa/data/fuzz StickHub is a byte-identical duplicate of demos/stickhub and
/// is skipped.)
const BOARDS: &[&str] = &[
    "demos/cm5_minima/CM5_MINIMA_3.kicad_pcb",
    "demos/pic_programmer/pic_programmer.kicad_pcb",
    "demos/stickhub/StickHub.kicad_pcb",
    "qa/data/pcbnew/api_kitchen_sink.kicad_pcb",
    "qa/data/pcbnew/connect/connect.kicad_pcb",
    "qa/data/pcbnew/hatch_thermal_connectivity/hatch_thermal_connectivity.kicad_pcb",
    "qa/data/pcbnew/issue11814.kicad_pcb",
    "qa/data/pcbnew/issue14008.kicad_pcb",
    "qa/data/pcbnew/issue17429.kicad_pcb",
    "qa/data/pcbnew/issue22826/issue22826.kicad_pcb",
    "qa/data/pcbnew/issue22983/issue22983.kicad_pcb",
    "qa/data/pcbnew/issue23053/issue23053.kicad_pcb",
    "qa/data/pcbnew/issue23418/testing.kicad_pcb",
    "qa/data/pcbnew/issue23469/issue23469.kicad_pcb",
    "qa/data/pcbnew/issue23851/issue23851.kicad_pcb",
    "qa/data/pcbnew/issue24211/issue24211.kicad_pcb",
    "qa/data/pcbnew/issue24474/issue24474.kicad_pcb",
    "qa/data/pcbnew/keepout_no_clearance/keepout_no_clearance.kicad_pcb",
    "qa/data/pcbnew/large_circle_teardrop.kicad_pcb",
    "qa/data/pcbnew/npth_mask_bridge_test.kicad_pcb",
    "qa/data/pcbnew/pns_regressions/boards/backspace1.kicad_pcb",
    "qa/data/pcbnew/pns_regressions/boards/dp_test.kicad_pcb",
    "qa/data/pcbnew/pns_regressions/boards/pic_programmer.kicad_pcb",
    "qa/data/pcbnew/pns_regressions/boards/stickhub-extra-via.kicad_pcb",
    "qa/data/pcbnew/pns_regressions/boards/ultrasound.kicad_pcb",
    "qa/data/pcbnew/pns_regressions/boards/video-v10.kicad_pcb",
    "qa/data/pcbnew/teardrop_spike.kicad_pcb",
    "qa/data/pcbnew/two_segment_teardrop.kicad_pcb",
    "qa/data/pcbnew/zone_filler.kicad_pcb",
    "qa/data/pcbnew/zone_refill_cascading_islands.kicad_pcb",
    "qa/data/pcbnew/zone_refill_convergence_limit.kicad_pcb",
    "qa/data/pcbnew/zone_thieving_track_bisection.kicad_pcb",
];

fn load_board(rel: &str) -> Board {
    let path = format!("{KICAD}/{rel}");
    let pcb = std::fs::read(&path).expect("board file");
    kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&pcb, rel)
        .unwrap_or_else(|e| panic!("parse {rel}: {e:?}"))
}

fn project_for(rel: &str) -> Option<serde_json::Value> {
    let pro = format!("{KICAD}/{}", rel.replace(".kicad_pcb", ".kicad_pro"));
    std::fs::read_to_string(pro).ok().and_then(|t| serde_json::from_str(&t).ok())
}

fn dru_for(rel: &str) -> Option<String> {
    let dru = format!("{KICAD}/{}", rel.replace(".kicad_pcb", ".kicad_dru"));
    std::fs::read_to_string(dru).ok()
}

/// Refill all zones; returns the refilled board.
fn refill(rel: &str) -> Board {
    let mut board = load_board(rel);
    let prepared = kicad_drc::board_adapter::prepare_drc(
        &board,
        project_for(rel).as_ref(),
        dru_for(rel).as_deref(),
        true,
    )
    .unwrap_or_else(|e| panic!("prepare {rel}: {e:?}"));

    let zone_idx: Vec<usize> = (0..board.zones.len()).collect();
    let mut filler = ZoneFiller::new(
        &mut board,
        &prepared.engine,
        prepared.snapshot.clone(),
        FillOptions::default(),
    );
    filler.fill(&zone_idx, false);
    drop(filler);
    board
}

/// Canonical form of a polyset: per polygon (outline + holes), each chain
/// rotated so the lexicographically smallest vertex is first; polygons and
/// holes sorted.
fn canonicalize(poly: &ShapePolySet) -> Vec<Vec<Vec<(i32, i32)>>> {
    fn canon_chain(points: Vec<(i32, i32)>) -> Vec<(i32, i32)> {
        if points.is_empty() {
            return points;
        }
        let min_idx = points
            .iter()
            .enumerate()
            .min_by_key(|(_, p)| **p)
            .map(|(i, _)| i)
            .unwrap_or(0);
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

fn total_area(poly: &ShapePolySet) -> f64 {
    poly.area().abs()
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

/// Classify the difference between a stored fill and our refill.
fn classify(stored: &ShapePolySet, ours: &ShapePolySet) -> (Class, f64, f64) {
    if canonicalize(stored) == canonicalize(ours) {
        return (Class::Exact, 0.0, 0.0);
    }

    let stored_area = total_area(stored);
    let our_area = total_area(ours);
    let rel_delta = if stored_area > 0.0 {
        (stored_area - our_area).abs() / stored_area
    } else if our_area > 0.0 {
        1.0
    } else {
        0.0
    };

    let mut xor = stored.clone_drop_triangulation();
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

struct BoardStats {
    exact: usize,
    micro: usize,
    sliver: usize,
    structural: usize,
    structural_details: Vec<String>,
}

fn diff_board(rel: &str) -> BoardStats {
    let stored_board = load_board(rel);

    // (zone index, layer) -> stored fill. Keyed by index because zones
    // without a file uuid get a random one on every parse.
    let mut stored_fills: BTreeMap<(usize, PcbLayerId), ShapePolySet> = BTreeMap::new();

    for (zi, zone) in stored_board.zones.iter().enumerate() {
        for (layer, fill) in &zone.filled_polys_list {
            if fill.outline_count() > 0 {
                stored_fills.insert((zi, *layer), fill.clone());
            }
        }
    }

    drop(stored_board);

    let refilled = refill(rel);
    check_invariants(rel, &refilled);

    let mut stats = BoardStats {
        exact: 0,
        micro: 0,
        sliver: 0,
        structural: 0,
        structural_details: Vec::new(),
    };

    let empty = ShapePolySet::new();

    let mut seen: std::collections::BTreeSet<(usize, PcbLayerId)> = Default::default();

    for (zi, zone) in refilled.zones.iter().enumerate() {
        for (layer, ours) in &zone.filled_polys_list {
            let key = (zi, *layer);
            seen.insert(key);

            let stored = stored_fills.get(&key).unwrap_or(&empty);

            if stored.outline_count() == 0 && ours.outline_count() == 0 {
                continue;
            }

            let (class, rel_delta, xor_area) = classify(stored, ours);

            match class {
                Class::Exact => stats.exact += 1,
                Class::Micro => stats.micro += 1,
                Class::Sliver => stats.sliver += 1,
                Class::Structural => {
                    stats.structural += 1;
                    let zone_id = format!("{}#{}", zone.zone_name, key.0);
                    stats.structural_details.push(format!(
                        "zone {zone_id} layer {:?}: stored_outlines={} our_outlines={} \
                         rel_area_delta={rel_delta:.3e} xor_area={xor_area:.3e}",
                        layer,
                        stored.outline_count(),
                        ours.outline_count(),
                    ));
                }
            }
        }
    }

    // Stored fills our refill produced nothing for.
    for (key, stored) in &stored_fills {
        if !seen.contains(key) && stored.outline_count() > 0 {
            stats.structural += 1;
            stats.structural_details.push(format!(
                "zone {} layer {:?}: stored fill present, refill produced none",
                key.0,
                key.1
            ));
        }
    }

    stats
}

/// Invariants on a refilled board: fills inside the board outline; same-net
/// different-priority zones don't overlap.
fn check_invariants(rel: &str, board: &Board) {
    let mut outline = ShapePolySet::new();
    let outline_valid =
        kicad_zone_filler::board_outline::board_polygon_outlines(board, &mut outline);

    if outline_valid {
        for zone in &board.zones {
            if zone.is_rule_area {
                continue;
            }
            for (layer, fill) in &zone.filled_polys_list {
                if !layer.is_copper() {
                    continue;
                }
                let mut outside = fill.clone_drop_triangulation();
                outside.boolean_subtract(&outline);
                let area = outside.area().abs();
                // Tolerance: integer-rounded boundary clipping can leave
                // degenerate slivers along the outline (sub-µm² scale).
                assert!(
                    area < 1e6,
                    "{rel}: zone {} fill on {:?} extends {area} nm² outside the board outline",
                    zone.item.uuid.as_string(),
                    layer
                );
            }
        }
    }

    // Same-net zones with different priorities must not overlap on a layer.
    for (a_idx, a) in board.zones.iter().enumerate() {
        if a.is_rule_area {
            continue;
        }
        for b in board.zones.iter().skip(a_idx + 1) {
            if b.is_rule_area
                || a.connected.net_code != b.connected.net_code
                || a.priority == b.priority
                // Teardrop areas legitimately merge with same-net copper
                // (subtractHigherPriorityZones skips them, zone_filler.cpp:2595).
                || a.is_teardrop_area()
                || b.is_teardrop_area()
            {
                continue;
            }

            for (layer, fill_a) in &a.filled_polys_list {
                let Some(fill_b) = b.filled_polys_list.get(layer) else { continue };

                let mut overlap = fill_a.clone_drop_triangulation();
                overlap.boolean_intersection(fill_b);
                let area = overlap.area().abs();

                assert!(
                    area < 1e6,
                    "{rel}: same-net zones with priorities {} and {} overlap by {area} nm² \
                     on {:?}",
                    a.priority,
                    b.priority,
                    layer
                );
            }
        }
    }

    let _ = Vector2I::new(0, 0);
}

fn run_differential(boards: &[&str]) {
    let mut total_exact = 0;
    let mut total_micro = 0;
    let mut total_sliver = 0;
    let mut total_struct = 0;

    println!("| board | exact | micro | sliver | structural |");
    println!("|---|---|---|---|---|");

    for rel in boards {
        let stats = diff_board(rel);
        println!(
            "| {rel} | {} | {} | {} | {} |",
            stats.exact, stats.micro, stats.sliver, stats.structural
        );

        for d in &stats.structural_details {
            println!("    STRUCT {rel}: {d}");
        }

        total_exact += stats.exact;
        total_micro += stats.micro;
        total_sliver += stats.sliver;
        total_struct += stats.structural;
    }

    println!(
        "TOTAL: exact={total_exact} micro={total_micro} sliver={total_sliver} \
         structural={total_struct} (zone-layer fills)"
    );

    // Harness-health gate: we must have compared a meaningful number of fills.
    assert!(
        total_exact + total_micro + total_sliver + total_struct > 0,
        "differential compared no fills at all"
    );
}

#[test]
fn stored_fill_differential_small_boards() {
    let small: Vec<&str> = BOARDS
        .iter()
        .copied()
        .filter(|b| std::fs::metadata(format!("{KICAD}/{b}")).map(|m| m.len()).unwrap_or(0) < 500_000)
        .collect();
    run_differential(&small);
}

// The large boards are split into separate #[test]s; run them as separate
// `cargo test <name>` invocations (separate processes) on memory-constrained
// hosts — allocator high-water marks accumulate across boards otherwise.

// NOTE: the large-board groups are `#[ignore]`d in the default run and are
// executed individually (`cargo test --test stored_fill_differential --
// --ignored --exact <name>`): running them all in one process exceeds the
// 1.9 GiB container limit (allocator high-water accumulates across boards).

#[test]
#[ignore = "memory-heavy: run individually"]
fn stored_fill_differential_large_a() {
    run_differential(&[
        "demos/cm5_minima/CM5_MINIMA_3.kicad_pcb",
        "demos/pic_programmer/pic_programmer.kicad_pcb",
        "demos/stickhub/StickHub.kicad_pcb",
        "qa/data/pcbnew/connect/connect.kicad_pcb",
    ]);
}

#[test]
#[ignore = "memory-heavy: run individually"]
fn stored_fill_differential_large_b() {
    run_differential(&[
        "qa/data/pcbnew/issue11814.kicad_pcb",
        "qa/data/pcbnew/issue22826/issue22826.kicad_pcb",
    ]);
}

// Formerly a KNOWN FAILURE: refilling issue7325 zone 3 on B.Cu made stock
// i_overlay 7.0.0 grow a contour Vec without bound (~2 GB) inside
// `OverlayGraph::extract::find_contour` during `ShapePolySet::boolean_subtract`
// (fill minus clearance knockouts). Fixed by the vendored
// `third_party/i_overlay` (workspace `[patch.crates-io]`; root cause and the
// upstreamable diff are documented in crates/kicad-math/COVERAGE.md). The
// kicad-math-level minimal repro is
// crates/kicad-math/tests/test_boolean_issue7325_regression.rs; the focused
// fill sanity test is tests/debug_clearance.rs
// (`issue7325_zone3_bcu_fill_completes_and_is_sane`).
#[test]
fn stored_fill_differential_issue7325() {
    run_differential(&["qa/data/pcbnew/issue7325.kicad_pcb"]);
}

#[test]
#[ignore = "memory-heavy: run individually"]
fn stored_fill_differential_large_c() {
    run_differential(&[
        "qa/data/pcbnew/pns_regressions/boards/pic_programmer.kicad_pcb",
        "qa/data/pcbnew/pns_regressions/boards/stickhub-extra-via.kicad_pcb",
        "qa/data/pcbnew/pns_regressions/boards/ultrasound.kicad_pcb",
    ]);
}

#[test]
#[ignore = "memory-heavy: run individually"]
fn stored_fill_differential_large_d() {
    run_differential(&["qa/data/pcbnew/pns_regressions/boards/video-v10.kicad_pcb"]);
}

#[test]
fn refill_invariants_and_determinism() {
    // Determinism + invariants on a representative subset (kept small to
    // bound runtime; every board still gets invariant-checked once).
    let determinism_set = [
        "qa/data/pcbnew/zone_filler.kicad_pcb",
        "qa/data/pcbnew/issue23053/issue23053.kicad_pcb",
        "qa/data/pcbnew/issue17429.kicad_pcb",
        "demos/stickhub/StickHub.kicad_pcb",
        "qa/data/pcbnew/hatch_thermal_connectivity/hatch_thermal_connectivity.kicad_pcb",
        "qa/data/pcbnew/zone_refill_cascading_islands.kicad_pcb",
    ];

    for rel in determinism_set {
        let board_a = refill(rel);
        check_invariants(rel, &board_a);

        let canon_a: Vec<_> = board_a
            .zones
            .iter()
            .flat_map(|z| z.filled_polys_list.values().map(canonicalize))
            .collect();
        drop(board_a);

        let board_b = refill(rel);
        let canon_b: Vec<_> = board_b
            .zones
            .iter()
            .flat_map(|z| z.filled_polys_list.values().map(canonicalize))
            .collect();

        assert_eq!(canon_a, canon_b, "{rel}: refill is not deterministic");
    }
}
