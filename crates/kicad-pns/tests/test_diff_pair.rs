//! Unit tests for `pns_diff_pair.rs` — the `DIFF_PAIR` geometry machinery.
//!
//! Hand-derived cases for `commonParallelProjection`, gateway generation, the
//! coupled-segment / gap / skew math. There is no dedicated C++ QA suite for
//! `pns_diff_pair`; these exercise the ported formulas against values computed
//! by hand from the C++ in `pcbnew/router/pns_diff_pair.cpp`.

use kicad_math::{Seg, ShapeLineChain, Vector2I};
use kicad_pns::pns_diff_pair::{
    common_parallel_projection, DiffPair, DpGateways, DpPrimKind, DpPrimitivePair, RangedNum,
};

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

// ---------------------------------------------------------------------------
// commonParallelProjection
// ---------------------------------------------------------------------------

#[test]
fn common_parallel_projection_full_overlap() {
    // Two horizontal segments, n directly below p, fully overlapping in x.
    // p: (0,0)->(1000,0)   n: (0,100)->(1000,100)
    // The projection of n onto p's line is (0,0)->(1000,0); the common
    // overlap clip is the whole of p.
    let p = Seg::new(v(0, 0), v(1000, 0));
    let n = Seg::new(v(0, 100), v(1000, 100));

    let (p_clip, n_clip) = common_parallel_projection(p, n).expect("overlap");

    assert_eq!(p_clip.a, v(0, 0));
    assert_eq!(p_clip.b, v(1000, 0));
    // n_clip is p_clip projected back onto n's line (y = 100).
    assert_eq!(n_clip.a, v(0, 100));
    assert_eq!(n_clip.b, v(1000, 100));
}

#[test]
fn common_parallel_projection_partial_overlap() {
    // p: (0,0)->(1000,0)   n shifted right: (400,50)->(1400,50)
    // overlap in x is [400,1000].
    let p = Seg::new(v(0, 0), v(1000, 0));
    let n = Seg::new(v(400, 50), v(1400, 50));

    let (p_clip, n_clip) = common_parallel_projection(p, n).expect("overlap");

    assert_eq!(p_clip.a, v(400, 0));
    assert_eq!(p_clip.b, v(1000, 0));
    assert_eq!(n_clip.a, v(400, 50));
    assert_eq!(n_clip.b, v(1000, 50));
}

#[test]
fn common_parallel_projection_no_overlap() {
    // n is entirely to the right of p: x in [1500,2500], p in [0,1000].
    let p = Seg::new(v(0, 0), v(1000, 0));
    let n = Seg::new(v(1500, 50), v(2500, 50));

    assert!(common_parallel_projection(p, n).is_none());
}

#[test]
fn common_parallel_projection_touching_is_no_overlap() {
    // n starts exactly at p's end: overlap is a single point -> the C++
    // `t_b <= tproj_a` / `t_a >= tproj_b` guards reject zero-length overlaps.
    let p = Seg::new(v(0, 0), v(1000, 0));
    let n = Seg::new(v(1000, 50), v(2000, 50));

    assert!(common_parallel_projection(p, n).is_none());
}

// ---------------------------------------------------------------------------
// RangedNum (RANGED_NUM<int>)
// ---------------------------------------------------------------------------

#[test]
fn ranged_num_matches() {
    let r = RangedNum::new(100, 10, 5);
    assert!(r.matches(100));
    assert!(r.matches(110)); // value + tol_plus
    assert!(r.matches(95)); // value - tol_minus
    assert!(!r.matches(111));
    assert!(!r.matches(94));
}

// ---------------------------------------------------------------------------
// DP_GATEWAYS::BuildForCursor
// ---------------------------------------------------------------------------

#[test]
fn build_for_cursor_non_via_count() {
    // With fit_vias disabled, BuildForCursor emits exactly one gateway per
    // (diagonal, i) pair: 2 * 4 = 8 gateways (C++ pushes back one each).
    let mut g = DpGateways::new(200_000);
    g.set_fit_vias(false, 0, -1);
    g.build_for_cursor(v(0, 0));
    assert_eq!(g.gateways().len(), 8);
}

#[test]
fn build_for_cursor_gateways_have_correct_gap() {
    // The straight (non-diagonal) gateways place anchorP/anchorN at
    // cursor +/- dir, where |dir| ~ gap/2 so anchor-to-anchor ~ gap.
    let gap = 200_000;
    let mut g = DpGateways::new(gap);
    g.set_fit_vias(false, 0, -1);
    g.build_for_cursor(v(0, 0));

    for gw in g.gateways() {
        let sep = (gw.anchor_p() - gw.anchor_n()).euclidean_norm();
        // Separation should be on the order of gap (within rounding); never zero.
        assert!(sep > 0);
        assert!(sep <= gap + 10, "sep {sep} > gap {gap}");
    }
}

// ---------------------------------------------------------------------------
// DP_GATEWAYS::BuildFromPrimitivePair (anchors-only -> BuildGeneric)
// ---------------------------------------------------------------------------

#[test]
fn build_from_anchor_pair_produces_gateways() {
    // Two pads on the same vertical line, gap 200um apart -> BuildGeneric
    // should emit several gateways (mid-exit + diagonal/straight intersections).
    let mut g = DpGateways::new(200_000);
    let pair = DpPrimitivePair::from_anchors(v(0, -100_000), v(0, 100_000));
    g.build_from_primitive_pair(&pair, false);
    assert!(!g.gateways().is_empty());

    // Every generated gateway should have entry lines built (aBuildEntries=true).
    for gw in g.gateways() {
        assert!(gw.has_entry_lines());
    }
}

#[test]
fn build_dp_continuation_segment_pair() {
    // Two parallel horizontal segments (directional) -> buildDpContinuation:
    // 1 base gateway (priority 100) plus, since the pair is axis-aligned,
    // angled gateways at +/- 22.5 and 23.5 degrees (2 each side, x2 priorities).
    let mut g = DpGateways::new(200_000);
    let pair = DpPrimitivePair::from_primitives(
        DpPrimKind::Segment,
        (v(-1000, 0), v(0, 0)), // ends; anchor defaults to ends.0
        DpPrimKind::Segment,
        (v(-1000, 200_000), v(0, 200_000)),
    );
    g.build_from_primitive_pair(&pair, false);

    // base + 4 angled (2 priorities * 2 lines)
    assert_eq!(g.gateways().len(), 1 + 4);
    // The first gateway is the priority-100 continuation gateway.
    assert_eq!(g.gateways()[0].priority(), 100);
}

// ---------------------------------------------------------------------------
// DIFF_PAIR coupled segments / skew / total length
// ---------------------------------------------------------------------------

fn coupled_pair() -> DiffPair {
    // p and n: two horizontal parallel lines, width 100000, gap 100000 (so
    // edge-to-edge distance - width matches a gap constraint of 100000).
    let p = ShapeLineChain::from_points(&[v(0, 0), v(1_000_000, 0)], false);
    let n = ShapeLineChain::from_points(&[v(0, 200_000), v(1_000_000, 200_000)], false);
    let mut dp = DiffPair::from_chains(p, n, 0);
    dp.set_width(100_000);
    // center-to-center 200000, minus width 100000 => gap 100000.
    dp.set_gap(100_000);
    dp
}

#[test]
fn coupled_segment_pairs_detects_parallel_run() {
    let dp = coupled_pair();
    let pairs = dp.coupled_segment_pairs();
    assert_eq!(pairs.len(), 1, "one coupled segment pair");
    // The coupled clip spans the full overlap (whole length).
    assert_eq!(pairs[0].coupled_p.length(), 1_000_000);
}

#[test]
fn coupled_length_equals_run_length() {
    let dp = coupled_pair();
    let cl = dp.coupled_length();
    assert!((cl - 1_000_000.0).abs() < 1.0, "coupled length {cl}");
    // Fully coupled -> factor ~ 1.0.
    assert!((dp.coupled_length_factor() - 1.0).abs() < 1e-6);
}

#[test]
fn skew_is_length_difference() {
    // p length 1_000_000, n length 800_000 -> skew = 200_000.
    let p = ShapeLineChain::from_points(&[v(0, 0), v(1_000_000, 0)], false);
    let n = ShapeLineChain::from_points(&[v(0, 200_000), v(800_000, 200_000)], false);
    let dp = DiffPair::from_chains(p, n, 0);
    assert!((dp.skew() - 200_000.0).abs() < 1.0);
}

#[test]
fn total_length_is_average() {
    let p = ShapeLineChain::from_points(&[v(0, 0), v(1_000_000, 0)], false);
    let n = ShapeLineChain::from_points(&[v(0, 200_000), v(800_000, 200_000)], false);
    let dp = DiffPair::from_chains(p, n, 0);
    // (1_000_000 + 800_000) / 2 = 900_000
    assert!((dp.total_length() - 900_000.0).abs() < 1.0);
}

#[test]
fn uncoupled_far_apart_segments_not_coupled() {
    // n far below p (center-to-center 2mm) -> gap (2mm - width) far outside the
    // constraint -> no coupled pairs.
    let p = ShapeLineChain::from_points(&[v(0, 0), v(1_000_000, 0)], false);
    let n = ShapeLineChain::from_points(&[v(0, 2_000_000), v(1_000_000, 2_000_000)], false);
    let mut dp = DiffPair::from_chains(p, n, 0);
    dp.set_width(100_000);
    dp.set_gap(100_000);
    assert_eq!(dp.coupled_segment_pairs().len(), 0);
}

// ---------------------------------------------------------------------------
// DP_PRIMITIVE_PAIR cursor orientation / directional
// ---------------------------------------------------------------------------

#[test]
fn primitive_pair_directional() {
    let seg = DpPrimitivePair::from_primitives(
        DpPrimKind::Segment,
        (v(0, 0), v(100, 0)),
        DpPrimKind::Segment,
        (v(0, 200), v(100, 200)),
    );
    assert!(seg.directional());

    let pads = DpPrimitivePair::from_anchors(v(0, 0), v(0, 200));
    assert!(!pads.directional());
}

#[test]
fn cursor_orientation_parallel_segments() {
    // Two parallel horizontal segments; cursor above. Direction follows the
    // segment direction (+x), resized to the anchor separation.
    let pair = DpPrimitivePair::from_primitives(
        DpPrimKind::Segment,
        (v(0, 0), v(1000, 0)),
        DpPrimKind::Segment,
        (v(0, 400), v(1000, 400)),
    );
    let (midpoint, dir) = pair.cursor_orientation(v(500, 5000));
    // anchors are ends.1 = (1000,0) and (1000,400); midpoint = (1000,200).
    assert_eq!(midpoint, v(1000, 200));
    // direction is +x resized to |aP - aN| = 400.
    assert_eq!(dir, v(400, 0));
}
