//! `score` — a single rollup for comparing routing candidates.
//!
//! Bundles the headline numbers an agent (or a human diffing two attempts)
//! cares about: how complete the routing is, how much copper / how many vias it
//! took, and whether it's DRC-clean — plus a composite `quality` so candidates
//! sort. Reuses `connect::ratsnest` (the cluster-based completion measure) and
//! the same DRC engine the `drc` command runs.
//!
//! `quality` is a deliberately simple, documented composite (NOT a KiCad
//! concept): start from completion %, then subtract penalties for the *cost*
//! axes completion doesn't already capture — DRC errors, vias, and track
//! length. (Unconnected nets are deliberately NOT penalised again: they are
//! already what drives completion_pct down, so double-counting them would
//! saturate the score to 0 for any partly-routed board.) It is a heuristic for
//! *ranking* candidates, not an absolute grade.
//!
//!   quality = completion_pct                       (0..100, the dominant term)
//!             − 10.0 * drc_errors                  (an error board is near-useless)
//!             − 0.5  * vias                        (vias add cost / reliability risk)
//!             − 0.02 * track_len_mm                (shorter routing is preferred)
//!   (clamped to ≥ 0; a fully-routed, DRC-clean, via-free, copper-light board
//!   approaches 100. Two candidates that both route everything then sort by the
//!   DRC/via/length penalties — i.e. the tidier layout wins.)

use serde_json::json;

use kicad_pcb::board::{Board, TrackItem};

use crate::connect::ratsnest;
use crate::load::{iu_mm, load};

/// Total routed copper length (mm), summing every straight + arc segment.
fn track_len_mm(board: &Board) -> f64 {
    let mut total = 0.0;
    for t in &board.tracks {
        let seg = match t {
            TrackItem::Track(x) => Some((x.start, x.end)),
            TrackItem::Arc(x) => Some((x.track.start, x.track.end)),
            TrackItem::Via(_) => None,
        };
        if let Some((a, b)) = seg {
            let dx = iu_mm(a.x - b.x);
            let dy = iu_mm(a.y - b.y);
            total += (dx * dx + dy * dy).sqrt();
        }
    }
    total
}

fn via_count(board: &Board) -> usize {
    board
        .tracks
        .iter()
        .filter(|t| matches!(t, TrackItem::Via(_)))
        .count()
}

/// Connections needed = Σ max(0, pads_on_net − 1) over real nets.
fn connections_needed(board: &Board) -> usize {
    use std::collections::BTreeMap;
    let mut counts: BTreeMap<i32, usize> = BTreeMap::new();
    for fp in &board.footprints {
        for pad in &fp.pads {
            if pad.connected.net_code > 0 {
                *counts.entry(pad.connected.net_code).or_default() += 1;
            }
        }
    }
    counts.values().map(|&n| n.saturating_sub(1)).sum()
}

/// Error-severity DRC violation count (the exact DRC the `drc`/`status`
/// commands run, including the `--fab` profile gate and the board's sibling
/// `.kicad_pro` net classes via `metrics::run_drc_with_project`).
fn drc_error_count(board: &Board, fab: Option<&str>, project: Option<&serde_json::Value>) -> usize {
    use kicad_drc::drc_rule::Severity;
    crate::metrics::run_drc_with_project(board, fab, project)
        .iter()
        .filter(|v| v.severity == Severity::Error)
        .count()
}

/// `score --board B [--fab PROFILE] [--json]`.
pub fn score(board_path: &str, fab: Option<&str>, as_json: bool) {
    let board = load(board_path);
    // Net classes are project-scoped: score against the same per-class rules
    // `drc`/`status` honor, from the board's sibling `.kicad_pro`.
    let project = crate::netclass::load_sibling_project(board_path);

    let connections = connections_needed(&board);
    let unconnected = ratsnest(&board).len();
    let routed = connections.saturating_sub(unconnected);
    let completion_pct = if connections == 0 {
        100.0
    } else {
        routed as f64 / connections as f64 * 100.0
    };
    let drc_errors = drc_error_count(&board, fab, project.as_ref());
    let track_len = track_len_mm(&board);
    let vias = via_count(&board);

    // Composite (see module docs). Clamp to ≥ 0. Unconnected is intentionally
    // not a separate penalty — it already lowers completion_pct.
    let quality = (completion_pct
        - 10.0 * drc_errors as f64
        - 0.5 * vias as f64
        - 0.02 * track_len)
        .max(0.0);

    if as_json {
        let doc = json!({
            "completion_pct": completion_pct,
            "unconnected": unconnected,
            "drc_errors": drc_errors,
            "track_len_mm": track_len,
            "vias": vias,
            "quality": quality,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "score: {completion_pct:.1}% complete ({routed}/{connections}), \
             {unconnected} unconnected, {drc_errors} DRC errors, \
             {track_len:.2} mm track, {vias} vias  →  quality {quality:.1}",
        );
    }
}
