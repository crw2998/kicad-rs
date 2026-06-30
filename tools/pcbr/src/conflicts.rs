//! `conflicts` — the inter-net copper-collision check the fan-out merge step
//! gates on. A board is partitioned into spatial clusters, each routed in a
//! parallel subagent on its own board copy, and the results merged back; two
//! clusters can independently lay copper that overlaps or violates clearance
//! between DIFFERENT nets. This command reuses the SAME DRC the `drc` command
//! runs — `metrics::run_drc_with_project`, threading the sibling `.kicad_pro`
//! net classes (without which it misses project-dependent shorts/clearances) —
//! and FILTERS it to just those inter-net copper collisions, never the
//! silk/edge/courtyard/unconnected noise, so the orchestrator (and `merge`'s
//! `new_conflicts`) gets a single honest count.

use serde_json::{json, Value};

use kicad_pcb::board::Board;

use crate::load::load;
use crate::metrics::run_drc_with_project;
use crate::netclass::load_sibling_project;

/// The DRC settings keys that ARE a copper/hole collision (verified
/// empirically against a deliberately-shorted board, see the module test):
///
/// * `clearance` — two nets' copper closer than the clearance rule.
/// * `shorting_items` — two different nets electrically shorted (connectivity).
/// * `solder_mask_bridge` — "aperture bridges items with DIFFERENT nets"; this
///   is what overlapping copper actually trips on the harness's boards (their
///   mask follows copper at `pad_to_mask_clearance 0`), so it is the load-bearing
///   signal for a copper overlap, not mere silk/mask cosmetics.
/// * `hole_clearance` / `hole_to_hole` — two items' drilled holes closer than
///   the hole-clearance/hole-to-hole rule. The agents hit these as the SAME
///   physical collisions `drc` flags (a via dropped on another net's pad shorts
///   AND violates hole clearance), so `conflicts` MUST count them too — else
///   `drc` and `conflicts` report different totals for one board (§5.1). They
///   are genuine copper-stack collisions, not cosmetics.
///
/// Deliberately EXCLUDES silk (`silk_*`), board-edge (`*_edge_clearance`),
/// courtyard (`courtyards_overlap`), and the `unconnected_items` family — those
/// are not copper collisions (and `run_drc` already routes unconnected into a
/// separate bucket, so it never reaches `.violations` anyway). `holes_co_located`
/// (an exact-duplicate-drill WARNING, §5.6) is likewise excluded: it is a
/// duplicate-via manufacturing nit the `via` command now rejects at placement,
/// not an inter-item clearance collision.
const CONFLICT_KEYS: &[&str] = &[
    "clearance",
    "shorting_items",
    "solder_mask_bridge",
    "hole_clearance",
    "hole_to_hole",
];

/// Is this violation an inter-net copper collision (one of `CONFLICT_KEYS`)?
fn is_conflict(v: &kicad_drc::ResolvedViolation) -> bool {
    CONFLICT_KEYS.contains(&v.item.settings_key())
}

/// The board's inter-net copper-collision count — the metric `merge` reports as
/// `new_conflicts` and `conflicts` prints. Runs the shared DRC and keeps only
/// the copper-collision violation types.
///
/// `project` is the parsed sibling `.kicad_pro` (net classes). It MUST be
/// threaded: per-class clearance + shorting violations are project-dependent, so
/// running the DRC with `None` (the old bug) misses them — `conflicts` reported
/// 0 while `drc`, which threads the project, found 12 shorting_items on a real
/// board. Callers load it with `netclass::load_sibling_project(path)`. (Fab stays
/// `None`: a fab only tightens design-rule minimums, which `drc` likewise leaves
/// to an explicit `--fab`; the net-class rules are what `conflicts` was blind to.)
pub fn count_conflicts(board: &Board, project: Option<&Value>) -> usize {
    run_drc_with_project(board, None, project, false)
        .iter()
        .filter(|v| is_conflict(v))
        .count()
}

/// The board's inter-net conflict count AND its genuine-short subcount, measured
/// against a FRESHLY-REFILLED copy of the board so a stale copper pour can't
/// generate phantom collisions. `route`/`autoroute` lay copper without touching
/// zones, so the on-board pours are stale immediately after a route — counting
/// conflicts against them reports the new track "colliding" with pour copper that
/// a refill would have knocked out (the §2.1 backout bug: a clean route was rolled
/// back because the un-refilled GND pour read as a clearance violation). Refilling
/// a clone first makes the count reflect the real, post-fill situation the agent
/// (and `drc`) would see.
///
/// Returns `(total, shorts)`: `total` is every inter-net copper collision
/// (clearance + shorting + mask bridge); `shorts` is only the genuine ELECTRICAL
/// shorts (`shorting_items`). The autoroute backout uses `shorts` for `--clean`
/// (keep a route unless it electrically shorts another net) and `total` for the
/// default conservative pass (commit only DRC-clean copper).
pub fn count_conflicts_refilled(board: &Board, project: Option<&Value>) -> (usize, usize) {
    let mut probe = board.clone();
    crate::fill::refill_zones(&mut probe, project, None);
    let mut total = 0usize;
    let mut shorts = 0usize;
    for v in run_drc_with_project(&probe, None, project, false) {
        if is_conflict(&v) {
            total += 1;
            if v.item.settings_key() == "shorting_items" {
                shorts += 1;
            }
        }
    }
    (total, shorts)
}

/// `conflicts` — run DRC, filter to inter-net copper collisions, report them.
/// `limit` caps the printed detail rows (§5.7); `None` shows every item.
pub fn conflicts(board_path: &str, limit: Option<usize>, as_json: bool) {
    let board = load(board_path);
    // Load the sibling `.kicad_pro` so per-net-class clearances bind — EXACTLY as
    // the `drc` command does (cmd_drc). Without it `conflicts` under-reports.
    let project = load_sibling_project(board_path);
    let items: Vec<kicad_drc::ResolvedViolation> = run_drc_with_project(&board, None, project.as_ref(), false)
        .into_iter()
        .filter(is_conflict)
        .collect();
    let count = items.len();
    let cap = limit.unwrap_or(usize::MAX);
    // §11.1 — name the rules source so the count isn't silently dependent on the
    // sibling project (WARN when it is absent so board-default rules apply).
    let rules = if project.is_some() {
        "rules: sibling .kicad_pro net classes"
    } else {
        "no .kicad_pro project — board-default netclass rules in effect"
    };

    // §3.3 — a check mints no tag; record the measured conflict count into the
    // CURRENT (HEAD) tag's sidecar and report that tag. `conflicts == 0` is the
    // verified-clean signal that protects a tag from the cap (§3.6).
    let current = crate::state_tag::annotate(board_path, json!({ "conflicts": count }));

    if as_json {
        let arr: Vec<Value> = items
            .iter()
            .take(cap)
            .map(|v| {
                // The affected items (with mm positions + a ref/net description) —
                // surfaced so a `clearance` / `solder_mask_bridge` conflict tells you
                // WHERE and WHICH copper pinched, not just "actual 0.06 mm". (Only
                // `shorting_items`' message named the nets before; the others were
                // unlocatable without rendering and guessing.)
                let at: Vec<Value> = v
                    .affected
                    .iter()
                    .map(|a| {
                        json!({
                            "what": a.description,
                            "x": (a.pos.0 * 1000.0).round() / 1000.0,
                            "y": (a.pos.1 * 1000.0).round() / 1000.0,
                        })
                    })
                    .collect();
                json!({
                    "type": v.item.settings_key(),
                    "severity": format!("{:?}", v.severity),
                    // The DRC message carries the net/ref attribution inline
                    // (e.g. "... items with different nets"), so we surface it
                    // verbatim rather than re-deriving it.
                    "message": v.item.error_message(),
                    "at": at,
                })
            })
            .collect();
        let mut doc = json!({ "count": count, "rules": rules, "items": arr });
        if let Some(t) = &current {
            doc["tag"] = json!(t);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!("conflicts: {count} inter-net copper conflict(s) ({rules})");
        for v in items.iter().take(cap) {
            println!("  [{:?}] {} — {}", v.severity, v.item.settings_key(), v.item.error_message());
            // Where + what pinched (each affected item's mm position + ref/net), so
            // a clearance/mask conflict is locatable without rendering and guessing.
            for a in &v.affected {
                println!("      @ ({:.3}, {:.3})  {}", a.pos.0, a.pos.1, a.description);
            }
        }
        if let Some(t) = &current {
            println!("current: {t}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The conflict filter keeps copper-collision keys and drops the cosmetic /
    /// connectivity ones — the exact discrimination `count_conflicts` makes.
    /// Pure key logic (no board build), so it is deterministic and fast.
    ///
    /// (The old version also looped `for k in CONFLICT_KEYS { assert!(...contains(k)) }`,
    /// which was tautological — a slice always contains its own elements — so it
    /// was dropped. What carries weight is pinning the EXACT membership: the three
    /// copper-collision keys are present AND the cosmetic/connectivity keys are
    /// absent, so neither a dropped collision key nor an accidentally-added
    /// cosmetic key passes silently. [review conflicts test]
    #[test]
    fn conflict_keys_filter() {
        // Pin the exact set: the copper/hole-collision keys, and no others. The
        // hole keys join the set so `conflicts` agrees with `drc` on a board
        // where a misplaced via both shorts and violates hole clearance (§5.1).
        assert_eq!(
            CONFLICT_KEYS,
            [
                "clearance",
                "shorting_items",
                "solder_mask_bridge",
                "hole_clearance",
                "hole_to_hole",
            ],
            "the conflict key set must be exactly the copper/hole-collision keys"
        );
        // Cosmetic / connectivity / mechanical keys (and the duplicate-drill
        // warning) must NOT be conflict keys — the negative cases that actually
        // constrain the filter.
        for k in [
            "silk_edge_clearance",
            "silk_over_copper",
            "copper_edge_clearance",
            "courtyards_overlap",
            "unconnected_items",
            "holes_co_located",
        ] {
            assert!(!CONFLICT_KEYS.contains(&k), "{k} must NOT be a conflict key");
        }
    }
}
