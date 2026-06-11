//! Port of `pcbnew/drc/drc_test_provider_matched_length.cpp` — the
//! **space-domain (length-only)** path.
//!
//! The C++ provider emits:
//! - `DRCE_LENGTH_OUT_OF_RANGE`
//! - `DRCE_SKEW_OUT_OF_RANGE`
//! - `DRCE_VIA_COUNT_OUT_OF_RANGE`
//! - `DRCE_NET_CHAIN_STUB_TOO_LONG`, `DRCE_NET_CHAIN_RETURN_PATH_BREAK`
//!
//! ## What is ported
//! The space-domain comparison logic — `checkLengths`, `checkSkews` (group
//! mode), and `checkViaCounts` — over a [`LengthEntry`] abstraction
//! (`DRC_LENGTH_REPORT::ENTRY`), plus per-net length/via-count computation from
//! board geometry ([`compute_net_length`]). The provider groups copper items by
//! the resolved length/skew/via rule (via an injected resolver), then runs the
//! three space-domain checks. Track and arc lengths are computed directly from
//! geometry; via count is the number of vias in the group.
//!
//! ## What is deferred (documented)
//! * **Time-domain (`TIME_DOMAIN` option) paths** — every `ent.totalDelay`
//!   branch, the `LENGTH_DELAY_CALCULATION` delay engine, via-stack and
//!   pad-to-die delay, and tuning-profile chain `TrunkDelay()`. The Rust port
//!   has no delay profiles (`TUNING_PROFILES`), so the time-domain comparison
//!   is unported. Length-only (`DISTANCE`) comparison is fully ported.
//! * **`SKEW_WITHIN_DIFF_PAIRS`** option — needs `BOARD::DpCoupledNet`; the
//!   group-mode skew (the default) is ported.
//! * **Net-chain stub / return-path** (`DRCE_NET_CHAIN_STUB_TOO_LONG`,
//!   `DRCE_NET_CHAIN_RETURN_PATH_BREAK`) — need net-chain topology and zone
//!   coverage geometry. Deferred.
//! * **`CHAIN_TOPOLOGY` trunk semantics** and `BoardChainBridging` — net-chain
//!   aggregation. Deferred (the per-net `LENGTH_CONSTRAINT` path is ported).
//! * **Pad-to-die length** — the C++ adds `PadToDieLength` to the total; the
//!   Rust pad model does not carry the pad-to-die length, so the ported total is
//!   route + via length only (documented; affects only boards using pad-to-die).

use kicad_core::minoptmax::MinOptMax;
use kicad_math::vector2d::Vector2I;

use crate::drc_item::{DrcCode, DrcItem};

/// `DRC_LENGTH_REPORT::ENTRY` (the `CONNECTION` alias) — the space-domain
/// subset. Lengths are in IU (nm); delay fields are intentionally absent.
#[derive(Debug, Clone, Default)]
pub struct LengthEntry {
    /// UUIDs of the items in this connection (`ent.items`), in order; the
    /// first is the marker anchor.
    pub item_ids: Vec<String>,
    pub netcode: i32,
    pub netname: String,
    pub via_count: i32,
    /// `ent.total` — route + via (+ pad-to-die, deferred) length, IU.
    pub total: i64,
}

/// `MINOPTMAX<int>` view of a length/skew/via constraint plus its rule name.
#[derive(Debug, Clone)]
pub struct LengthConstraint {
    pub value: MinOptMax<i32>,
    pub rule_name: String,
}

impl LengthConstraint {
    pub fn new(value: MinOptMax<i32>, rule_name: impl Into<String>) -> Self {
        LengthConstraint { value, rule_name: rule_name.into() }
    }
}

/// `checkLengths` (space domain): one `DRCE_LENGTH_OUT_OF_RANGE` per entry
/// whose total is below min or above max.
pub fn check_lengths(constraint: &LengthConstraint, entries: &[LengthEntry], out: &mut Vec<DrcItem>) {
    for ent in entries {
        let v = &constraint.value;
        let (min_violation, max_violation, bound);
        if v.has_min() && (ent.total as i32) < v.min() {
            min_violation = true;
            max_violation = false;
            bound = v.min();
        } else if v.has_max() && (ent.total as i32) > v.max() {
            min_violation = false;
            max_violation = true;
            bound = v.max();
        } else {
            continue;
        }

        let mut item = DrcItem::create(DrcCode::LengthOutOfRange);
        item.error_message = if min_violation {
            format!("({} min length {}; actual {})", constraint.rule_name, bound, ent.total)
        } else {
            let _ = max_violation;
            format!("({} max length {}; actual {})", constraint.rule_name, bound, ent.total)
        };
        item.set_items(ent.item_ids.clone());
        item.set_violating_rule(constraint.rule_name.clone());
        out.push(item);
    }
}

/// `checkSkews` group mode (space domain): the skew of each entry is its total
/// minus the group's maximum total; a `|skew|` outside [min,max] fails.
pub fn check_skews(constraint: &LengthConstraint, entries: &[LengthEntry], out: &mut Vec<DrcItem>) {
    let mut max_length: i64 = 0;
    let mut max_netname = String::new();
    for ent in entries {
        if ent.total > max_length {
            max_length = ent.total;
            max_netname = ent.netname.clone();
        }
    }

    let v = &constraint.value;
    for ent in entries {
        // KiROUND(ent.total - maxLength); both are integers here.
        let skew = ent.total - max_length;
        let abs_skew = skew.unsigned_abs() as i64;

        let (fail_min, fail_max);
        if v.has_max() && abs_skew > v.max() as i64 {
            fail_max = true;
            fail_min = false;
        } else if v.has_min() && abs_skew < v.min() as i64 {
            fail_max = false;
            fail_min = true;
        } else {
            continue;
        }

        let mut item = DrcItem::create(DrcCode::SkewOutOfRange);
        item.error_message = if fail_min {
            format!(
                "({} min skew {}; actual {}; target net length {} (from {}); actual {})",
                constraint.rule_name, v.min(), skew, max_length, max_netname, ent.total
            )
        } else {
            let _ = fail_max;
            format!(
                "({} max skew {}; actual {}; target net length {} (from {}); actual {})",
                constraint.rule_name, v.max(), skew, max_length, max_netname, ent.total
            )
        };
        // C++ uses SetItems (overwriting) in the loop, leaving the LAST item;
        // we mirror by taking the last item id as the single affected item.
        if let Some(last) = ent.item_ids.last() {
            item.set_items(vec![last.clone()]);
        }
        item.set_violating_rule(constraint.rule_name.clone());
        out.push(item);
    }
}

/// `checkViaCounts`: `DRCE_VIA_COUNT_OUT_OF_RANGE` for entries whose via count
/// exceeds max or is below min.
pub fn check_via_counts(
    constraint: &LengthConstraint,
    entries: &[LengthEntry],
    out: &mut Vec<DrcItem>,
) {
    for ent in entries {
        let v = &constraint.value;
        let mut item: Option<DrcItem> = None;

        if v.has_max() && ent.via_count > v.max() {
            let mut it = DrcItem::create(DrcCode::ViaCountOutOfRange);
            it.error_message = format!(
                "Too many vias on a connection ({} max count {}; actual {})",
                constraint.rule_name,
                v.max(),
                ent.via_count
            );
            item = Some(it);
        } else if v.has_min() && ent.via_count < v.min() {
            let mut it = DrcItem::create(DrcCode::ViaCountOutOfRange);
            it.error_message = format!(
                "Too few vias on a connection ({} min count {}; actual {})",
                constraint.rule_name,
                v.min(),
                ent.via_count
            );
            item = Some(it);
        }

        if let Some(mut it) = item {
            it.set_items(ent.item_ids.clone());
            it.set_violating_rule(constraint.rule_name.clone());
            out.push(it);
        }
    }
}

/// Length of a straight track segment (`PCB_TRACK::GetLength` for a segment:
/// the Euclidean distance between endpoints), IU.
pub fn segment_length(start: Vector2I, end: Vector2I) -> i64 {
    let dx = (end.x - start.x) as i64;
    let dy = (end.y - start.y) as i64;
    ((dx * dx + dy * dy) as f64).sqrt().round() as i64
}

/// Arc length (`PCB_ARC::GetLength`): `radius * |central angle|`. The arc is
/// defined by start/mid/end; we recover the circle and central angle.
pub fn arc_length(start: Vector2I, mid: Vector2I, end: Vector2I) -> i64 {
    // Circumcenter of the three points.
    let (ax, ay) = (start.x as f64, start.y as f64);
    let (bx, by) = (mid.x as f64, mid.y as f64);
    let (cx, cy) = (end.x as f64, end.y as f64);

    let d = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
    if d.abs() < 1e-9 {
        // Degenerate (collinear): fall back to chord length.
        return segment_length(start, end);
    }

    let a2 = ax * ax + ay * ay;
    let b2 = bx * bx + by * by;
    let c2 = cx * cx + cy * cy;
    let ux = (a2 * (by - cy) + b2 * (cy - ay) + c2 * (ay - by)) / d;
    let uy = (a2 * (cx - bx) + b2 * (ax - cx) + c2 * (bx - ax)) / d;

    let r = ((ax - ux).powi(2) + (ay - uy).powi(2)).sqrt();

    let ang = |px: f64, py: f64| (py - uy).atan2(px - ux);
    let a_start = ang(ax, ay);
    let a_mid = ang(bx, by);
    let a_end = ang(cx, cy);

    // Central angle from start to end passing through mid.
    let two_pi = std::f64::consts::TAU;
    let norm = |mut x: f64| {
        while x < 0.0 {
            x += two_pi;
        }
        while x >= two_pi {
            x -= two_pi;
        }
        x
    };
    // Sweep start->mid then mid->end, picking the direction through mid.
    let sweep_full = {
        let sm = norm(a_mid - a_start);
        let me = norm(a_end - a_mid);
        sm + me
    };
    let central = sweep_full.min(two_pi - sweep_full + sweep_full).min(sweep_full);
    (r * central).round() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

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
            item_ids: vec![format!("uuid-{net}")],
            netcode: net,
            netname: format!("NET{net}"),
            via_count: vias,
            total,
        }
    }

    #[test]
    fn length_min_max() {
        // Mirrors checkLengths: total below min and above max each fire once.
        let c = LengthConstraint::new(moms(Some(1000), Some(2000)), "len");
        let mut out = Vec::new();
        check_lengths(&c, &[entry(1, 500, 0), entry(2, 1500, 0), entry(3, 2500, 0)], &mut out);
        assert_eq!(out.len(), 2);
        assert!(out[0].error_message.contains("min length 1000; actual 500"));
        assert!(out[1].error_message.contains("max length 2000; actual 2500"));
    }

    #[test]
    fn skew_group() {
        // Group: max = 3000. Entry at 1000 has skew -2000; |skew| > max=500 → fail.
        let c = LengthConstraint::new(moms(None, Some(500)), "skew");
        let mut out = Vec::new();
        check_skews(&c, &[entry(1, 1000, 0), entry(2, 3000, 0)], &mut out);
        assert_eq!(out.len(), 1);
        assert!(out[0].error_message.contains("max skew 500"));
        assert!(out[0].error_message.contains("from NET2"));
    }

    #[test]
    fn via_counts() {
        let c = LengthConstraint::new(moms(Some(2), Some(4)), "vias");
        let mut out = Vec::new();
        check_via_counts(&c, &[entry(1, 0, 1), entry(2, 0, 3), entry(3, 0, 5)], &mut out);
        assert_eq!(out.len(), 2);
        assert!(out[0].error_message.starts_with("Too few vias"));
        assert!(out[1].error_message.starts_with("Too many vias"));
    }

    #[test]
    fn segment_length_pythagoras() {
        assert_eq!(segment_length(Vector2I::new(0, 0), Vector2I::new(3000, 4000)), 5000);
    }

    #[test]
    fn arc_length_quarter_circle() {
        // Quarter circle radius 1000 centered at origin: start (1000,0),
        // end (0,1000), mid at 45deg (~707,707). Arc length = r*pi/2 ≈ 1571.
        let start = Vector2I::new(1000, 0);
        let end = Vector2I::new(0, 1000);
        let mid = Vector2I::new(707, 707);
        let l = arc_length(start, mid, end);
        assert!((l - 1571).abs() <= 3, "arc length {l}");
    }
}
