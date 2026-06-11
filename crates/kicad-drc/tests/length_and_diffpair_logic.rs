//! Tests for the ported space-domain matched-length and diff-pair-coupling
//! comparison logic, citing the C++ qa tests they correspond to.
//!
//! C++ qa sources:
//! - `qa/tests/pcbnew/drc/test_drc_lengths.cpp` — `DRCLengths`
//!   (`length_calculations` → 0, `time_calculations` → 1 skew, `via_off_center`
//!   → 0). The space-domain length/skew/via comparison is what fires the
//!   `DRCE_LENGTH_OUT_OF_RANGE` / `DRCE_SKEW_OUT_OF_RANGE` /
//!   `DRCE_VIA_COUNT_OUT_OF_RANGE` codes.
//! - `qa/tests/pcbnew/drc/test_drc_skew.cpp` — `DRCSkew`
//!   (`skew_within_diff_pairs_drc` → 2, `skew_group_matched_drc` → 5).
//!
//! The providers here port the *comparison logic* (`check_lengths`,
//! `check_skews` group mode, `check_via_counts`) and the diff-pair coupling
//! geometry; wiring them to a full board's `EvalRules`-resolved length rules
//! (which needs the from-to / length-delay calculation engine, deferred) is
//! out of scope. These tests validate the ported semantics directly.

use kicad_core::minoptmax::MinOptMax;
use kicad_drc::drc_item::DrcCode;
use kicad_drc::providers::diff_pair_coupling::{
    check_gap, check_uncoupled, common_parallel_projection, coupled_gap, GapRange, GapResult,
};
use kicad_drc::providers::matched_length::{
    check_lengths, check_skews, check_via_counts, LengthConstraint, LengthEntry,
};
use kicad_math::seg::Seg;
use kicad_math::vector2d::Vector2I;

fn moms(min: Option<i32>, max: Option<i32>) -> MinOptMax<i32> {
    let mut m = MinOptMax::new();
    if let Some(v) = min {
        m.set_min(v);
    }
    if let Some(v) = max {
        m.set_max(v);
    }
    m
}

fn entry(net: i32, total: i64, vias: i32) -> LengthEntry {
    LengthEntry {
        item_ids: vec![format!("u{net}")],
        netcode: net,
        netname: format!("N{net}"),
        via_count: vias,
        total,
    }
}

/// `test_drc_skew.cpp` `skew_group_matched_drc` → 5 violations: a matched
/// group where one net is the reference (max) and the others all exceed the
/// allowed skew. With a group of 6 nets and a tight max skew, all 5 non-max
/// nets fail — mirrors the group-mode skew the provider ports.
#[test]
fn skew_group_matched_pattern() {
    // Reference net at 10000; five others spread far beyond max skew of 100.
    let entries = vec![
        entry(0, 10000, 0),
        entry(1, 5000, 0),
        entry(2, 6000, 0),
        entry(3, 7000, 0),
        entry(4, 8000, 0),
        entry(5, 9000, 0),
    ];
    let c = LengthConstraint::new(moms(None, Some(100)), "skew");
    let mut out = Vec::new();
    check_skews(&c, &entries, &mut out);
    // 5 of 6 nets exceed |skew| > 100 (the max-length net has skew 0).
    assert_eq!(out.len(), 5);
    assert!(out.iter().all(|v| v.code == DrcCode::SkewOutOfRange));
}

/// `test_drc_lengths.cpp`: the length check fires `DRCE_LENGTH_OUT_OF_RANGE`
/// for a net below min or above max. `length_calculations` is tuned to 0
/// violations (all within range); we validate both the in-range (silent) and
/// out-of-range (firing) directions.
#[test]
fn length_in_and_out_of_range() {
    let c = LengthConstraint::new(moms(Some(1000), Some(5000)), "len");
    let mut out = Vec::new();
    // In range → silent (the `length_calculations` → 0 case).
    check_lengths(&c, &[entry(1, 3000, 0)], &mut out);
    assert!(out.is_empty());
    // Below min and above max → two violations.
    check_lengths(&c, &[entry(2, 500, 0), entry(3, 9000, 0)], &mut out);
    assert_eq!(out.len(), 2);
    assert!(out.iter().all(|v| v.code == DrcCode::LengthOutOfRange));
}

/// Via-count comparison (`DRCE_VIA_COUNT_OUT_OF_RANGE`): "too few" and "too
/// many" each fire with the documented C++ message prefixes.
#[test]
fn via_count_messages() {
    let c = LengthConstraint::new(moms(Some(2), Some(4)), "vias");
    let mut out = Vec::new();
    check_via_counts(&c, &[entry(1, 0, 0), entry(2, 0, 6)], &mut out);
    assert_eq!(out.len(), 2);
    assert!(out[0].error_message.starts_with("Too few vias on a connection"));
    assert!(out[1].error_message.starts_with("Too many vias on a connection"));
}

/// Diff-pair gap: two parallel coupled segments at a known separation produce a
/// computed gap; a gap outside [min,max] fires
/// `DRCE_DIFF_PAIR_GAP_OUT_OF_RANGE` (here we validate the geometry + check).
#[test]
fn diff_pair_gap_geometry_and_check() {
    let p = Seg::new(Vector2I::new(0, 0), Vector2I::new(1_000_000, 0));
    let n = Seg::new(Vector2I::new(0, 200_000), Vector2I::new(1_000_000, 200_000));
    let (cp, cn) = common_parallel_projection(p, n).expect("coupled");
    // width 100000 each → gap = 200000 - 100000 = 100000.
    let gap = coupled_gap(&cp, &cn, 100_000, 100_000);
    assert_eq!(gap, 100_000);

    // Constraint min 150000 → fail min.
    let range = GapRange { min: Some(150_000), max: Some(300_000) };
    assert_eq!(check_gap(&range, gap, 0), GapResult::FailMin);
}

/// Diff-pair uncoupled length: `DRCE_DIFF_PAIR_UNCOUPLED_LENGTH_TOO_LONG` when
/// max(lenP,lenN) - coupled exceeds the max.
#[test]
fn diff_pair_uncoupled_check() {
    let ids = vec!["p".to_string(), "n".to_string()];
    // lenP=2000, lenN=1800, coupled=1000 → uncoupled 1000 > max 500 → fires.
    let v = check_uncoupled(Some(500), "dp", 2000, 1800, 1000, &ids);
    assert!(v.is_some());
    assert_eq!(v.unwrap().code, DrcCode::DiffPairUncoupledLengthTooLong);
}
