//! Port of `pcbnew/drc/drc_test_provider_diff_pair_coupling.cpp`.
//!
//! Emits:
//! - `DRCE_DIFF_PAIR_GAP_OUT_OF_RANGE`
//! - `DRCE_DIFF_PAIR_UNCOUPLED_LENGTH_TOO_LONG`
//!
//! ## What is ported
//! * The straight-segment differential-pair coupling geometry:
//!   [`common_parallel_projection`] (the C++ static `commonParallelProjection`)
//!   and [`coupled_gap`] (the `NearestPoints` + half-width gap computation).
//! * The gap and uncoupled-length **comparison logic**
//!   ([`check_gap`], [`check_uncoupled`]) mirroring the C++ `couplingFailMin/Max`
//!   and `totalUncoupled > Max()` tests, including the design-rule `epsilon`
//!   tolerance and the `>= 0` "constraint set" guards.
//!
//! ## What is deferred (documented)
//! * **Arc coupling** (`PCB_ARC::commonParallelProjection`) — needs the arc
//!   angular-overlap clipping (`SHAPE_ARC` rotation/normalisation). The straight
//!   segment path is ported; arc segments are documented as deferred.
//! * **RTREE obstruction check** (`m_CopperItemRTreeCache->CheckColliding`) —
//!   the C++ rejects a coupled pair if another copper item blocks the gap. The
//!   Rust port has no board copper R-tree; we conservatively *accept* the pair
//!   (never suppress), matching the C++ when nothing obstructs. Documented.
//! * Identifying the P/N nets via `DRC_ENGINE::IsNetADiffPair` and grouping by
//!   `DIFF_PAIR_KEY` is the provider's board wiring; the testable, ported core
//!   is the segment-coupling geometry plus the gap/uncoupled comparison logic
//!   in this module (the grouping uses `crate::engine::match_dp_suffix`).

use kicad_core::math_util::rescale_i64;
use kicad_math::seg::Seg;
use kicad_math::vector2d::Vector2I;

use crate::drc_item::{DrcCode, DrcItem};

/// `commonParallelProjection`: project N onto P's line, clip both to the
/// overlapping interval. Returns the clipped (P, N) segment pair, or `None`
/// when the projections don't overlap.
pub fn common_parallel_projection(p: Seg, n: Seg) -> Option<(Seg, Seg)> {
    let n_proj_p = Seg::new(p.line_project(n.a), p.line_project(n.b));

    let mut t_a: i64 = 0;
    let mut t_b: i64 = p.t_coef(p.b);

    let mut tproj_a = p.t_coef(n_proj_p.a);
    let mut tproj_b = p.t_coef(n_proj_p.b);

    if t_b < t_a {
        std::mem::swap(&mut t_b, &mut t_a);
    }
    if tproj_b < tproj_a {
        std::mem::swap(&mut tproj_b, &mut tproj_a);
    }

    if t_b <= tproj_a {
        return None;
    }
    if t_a >= tproj_b {
        return None;
    }

    let mut tv = [0i64, p.t_coef(p.b), p.t_coef(n_proj_p.a), p.t_coef(n_proj_p.b)];
    tv.sort_unstable();

    let p_len_sq = p.squared_length();
    let dp = Vector2I::new(p.b.x - p.a.x, p.b.y - p.a.y);

    let p_clip_a = Vector2I::new(
        p.a.x + rescale_i64(dp.x as i64, tv[1], p_len_sq) as i32,
        p.a.y + rescale_i64(dp.y as i64, tv[1], p_len_sq) as i32,
    );
    let p_clip_b = Vector2I::new(
        p.a.x + rescale_i64(dp.x as i64, tv[2], p_len_sq) as i32,
        p.a.y + rescale_i64(dp.y as i64, tv[2], p_len_sq) as i32,
    );
    let p_clip = Seg::new(p_clip_a, p_clip_b);

    let n_clip = Seg::new(n.line_project(p_clip_a), n.line_project(p_clip_b));

    Some((p_clip, n_clip))
}

/// The edge-to-edge gap between the coupled segments: distance between the
/// nearest points minus the average half-width
/// (`sqrt(NearestPoints) - (widthP + widthN)/2`).
pub fn coupled_gap(coupled_p: &Seg, coupled_n: &Seg, width_p: i32, width_n: i32) -> i64 {
    let (_np, _nn, dist_sq) = coupled_p.nearest_points(coupled_n);
    let dist = (dist_sq as f64).sqrt();
    let gap = dist - ((width_p + width_n) / 2) as f64;
    gap.round() as i64
}

/// `key.gapConstraint` view: a min/max gap range (IU), or `None` for an unset
/// bound. `< 0` means "not set" in the C++ (`Min() >= 0` guard).
#[derive(Debug, Clone, Copy, Default)]
pub struct GapRange {
    pub min: Option<i32>,
    pub max: Option<i32>,
}

/// Result of the gap test for one coupled segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GapResult {
    Ok,
    FailMin,
    FailMax,
}

/// `check gap` for one coupled segment, with the design-rule `epsilon`
/// tolerance (`computedGap < Min - epsilon` / `> Max + epsilon`). Mirrors
/// lines 633–647.
pub fn check_gap(range: &GapRange, computed_gap: i64, epsilon: i64) -> GapResult {
    if let Some(min) = range.min {
        if min >= 0 && computed_gap < min as i64 - epsilon {
            return GapResult::FailMin;
        }
    }
    if let Some(max) = range.max {
        if max >= 0 && computed_gap > max as i64 + epsilon {
            return GapResult::FailMax;
        }
    }
    GapResult::Ok
}

/// `checkUncoupled`: total uncoupled length = max(lenP, lenN) - coupledLen; a
/// `DRCE_DIFF_PAIR_UNCOUPLED_LENGTH_TOO_LONG` fires when it exceeds the max.
/// Returns the violation (with message) if any. Mirrors lines 654–703.
pub fn check_uncoupled(
    max_uncoupled: Option<i32>,
    rule_name: &str,
    total_len_p: i64,
    total_len_n: i64,
    total_coupled: i64,
    item_ids: &[String],
) -> Option<DrcItem> {
    let max = max_uncoupled?;
    if max < 0 {
        return None;
    }
    let total_len = total_len_p.max(total_len_n);
    let total_uncoupled = total_len - total_coupled;

    if total_uncoupled > max as i64 {
        let mut item = DrcItem::create(DrcCode::DiffPairUncoupledLengthTooLong);
        item.error_message = format!(
            "({rule_name} maximum uncoupled length {max}; actual {total_uncoupled})"
        );
        item.set_items(item_ids.to_vec());
        item.set_violating_rule(rule_name.to_string());
        Some(item)
    } else {
        None
    }
}

/// Build a `DRCE_DIFF_PAIR_GAP_OUT_OF_RANGE` for a failing coupled segment.
pub fn gap_violation(
    result: GapResult,
    range: &GapRange,
    rule_name: &str,
    computed_gap: i64,
    parent_ids: &[String],
) -> Option<DrcItem> {
    let detail = match result {
        GapResult::FailMin => format!(
            "({rule_name} minimum gap {}; actual {computed_gap})",
            range.min.unwrap_or(0)
        ),
        GapResult::FailMax => format!(
            "({rule_name} maximum gap {}; actual {computed_gap})",
            range.max.unwrap_or(0)
        ),
        GapResult::Ok => return None,
    };
    let mut item = DrcItem::create(DrcCode::DiffPairGapOutOfRange);
    item.error_message = detail;
    item.set_items(parent_ids.to_vec());
    item.set_violating_rule(rule_name.to_string());
    Some(item)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_projection_overlap() {
        // Two parallel horizontal segments, P from (0,0)-(100,0), N from
        // (20,10)-(80,10). The projection of N onto P overlaps in [20,80].
        let p = Seg::new(Vector2I::new(0, 0), Vector2I::new(100, 0));
        let n = Seg::new(Vector2I::new(20, 10), Vector2I::new(80, 10));
        let (pc, nc) = common_parallel_projection(p, n).expect("should overlap");
        assert_eq!(pc.a, Vector2I::new(20, 0));
        assert_eq!(pc.b, Vector2I::new(80, 0));
        assert_eq!(nc.a, Vector2I::new(20, 10));
        assert_eq!(nc.b, Vector2I::new(80, 10));
    }

    #[test]
    fn parallel_projection_no_overlap() {
        let p = Seg::new(Vector2I::new(0, 0), Vector2I::new(100, 0));
        let n = Seg::new(Vector2I::new(200, 10), Vector2I::new(300, 10));
        assert!(common_parallel_projection(p, n).is_none());
    }

    #[test]
    fn gap_computation() {
        // Coupled P at y=0, N at y=100, both width 20. Center distance 100,
        // minus half-widths (20) → gap 80.
        let p = Seg::new(Vector2I::new(0, 0), Vector2I::new(100, 0));
        let n = Seg::new(Vector2I::new(0, 100), Vector2I::new(100, 100));
        assert_eq!(coupled_gap(&p, &n, 20, 20), 80);
    }

    #[test]
    fn gap_check_min_max() {
        let range = GapRange { min: Some(50), max: Some(150) };
        assert_eq!(check_gap(&range, 80, 0), GapResult::Ok);
        assert_eq!(check_gap(&range, 40, 0), GapResult::FailMin);
        assert_eq!(check_gap(&range, 200, 0), GapResult::FailMax);
        // epsilon tolerance: 45 with epsilon 10 → within [40,160], ok.
        assert_eq!(check_gap(&range, 45, 10), GapResult::Ok);
    }

    #[test]
    fn uncoupled_length() {
        // lenP=1000, lenN=900, coupled=600 → uncoupled = 1000-600 = 400.
        let ids = vec!["a".to_string()];
        assert!(check_uncoupled(Some(300), "dp", 1000, 900, 600, &ids).is_some());
        assert!(check_uncoupled(Some(500), "dp", 1000, 900, 600, &ids).is_none());
        assert!(check_uncoupled(None, "dp", 1000, 900, 600, &ids).is_none());
    }
}
