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
//!             − 10.0 * non-connectivity DRC errors (an error board is near-useless;
//!                                                   `unconnected_items` is excluded
//!                                                   here — completion_pct already
//!                                                   carries it. The REPORTED
//!                                                   `drc_errors` still folds it in,
//!                                                   so it equals what `drc` and
//!                                                   `status` say.)
//!             − 0.5  * vias                        (vias add cost / reliability risk)
//!             − 0.02 * track_len_mm                (shorter routing is preferred)
//!   (clamped to ≥ 0; a fully-routed, DRC-clean, via-free, copper-light board
//!   approaches 100. Two candidates that both route everything then sort by the
//!   DRC/via/length penalties — i.e. the tidier layout wins.)

use serde_json::json;

use kicad_pcb::board::{Board, TrackItem};

use crate::connect::ratsnest;
use crate::load::load;

/// Total routed copper length (mm) — straight + arc. Delegates to the canonical
/// per-item `route::track_len_mm`, shared so `status`/`score`/`route` agree. [C2]
fn track_len_mm(board: &Board) -> f64 {
    board.tracks.iter().map(crate::route::track_len_mm).sum()
}

fn via_count(board: &Board) -> usize {
    board
        .tracks
        .iter()
        .filter(|t| matches!(t, TrackItem::Via(_)))
        .count()
}


/// `score --board B [--fab PROFILE] [--json]`.
pub fn score(board_path: &str, fab: Option<&str>, as_json: bool) {
    let board = load(board_path);
    // Net classes are project-scoped: score against the same per-class rules
    // `drc`/`status` honor, from the board's sibling `.kicad_pro`.
    let project = crate::netclass::load_sibling_project(board_path);

    // Connections needed = Σ max(0, pads-1) over real nets, via the shared index. [review A4]
    let connections = crate::netindex::NetIndex::build(&board).connections_needed();
    let unconnected = ratsnest(&board).len();
    let routed = connections.saturating_sub(unconnected);
    let completion_pct = if connections == 0 {
        100.0
    } else {
        routed as f64 / connections as f64 * 100.0
    };
    // Error-severity DRC violation count (the exact DRC the `drc`/`status`
    // commands run, including the `--fab` profile gate and the board's sibling
    // `.kicad_pro` net classes via `metrics::run_drc_with_project`).
    // R4-T4.1 — `drc_errors` MEANS what `drc` means by an error. `run_drc_with_project`
    // returns only the `violations` section; `unconnected_items` lives in the separate
    // `unconnected` section (mirroring the C++ PCB_MARKER split) and `drc` folds it in
    // for its own count. `status` was fixed to fold it too, so `score` must agree or the
    // same board reads a different `drc_errors` from three commands.
    let drc_run = crate::metrics::run_drc_result_with_project(&board, fab, project.as_ref(), false);
    let violations: Vec<kicad_drc::ResolvedViolation> = drc_run
        .violations
        .iter()
        .chain(drc_run.unconnected.iter())
        .cloned()
        .collect();
    let drc_errors = violations
        .iter()
        .filter(|v| v.severity == kicad_drc::drc_rule::Severity::Error)
        .count();
    // The sibling `status` reports. A `via_dangling` is a WARNING and it is still real
    // copper on the finished board, so a gate that only ever saw `drc_errors` was told
    // "fine" about a board with a floating via.
    let drc_warnings = violations
        .iter()
        .filter(|v| v.severity == kicad_drc::drc_rule::Severity::Warning)
        .count();
    // ...but `quality` must NOT double-count connectivity. `completion_pct` already
    // carries every open connection, and each one also raises an `unconnected_items`
    // error — so scoring the folded count would penalise the same defect twice. The
    // composite therefore uses the non-connectivity errors only, while the REPORTED
    // `drc_errors` above stays truthful and equal to `drc`'s.
    let drc_errors_scored = violations
        .iter()
        .filter(|v| {
            v.severity == kicad_drc::drc_rule::Severity::Error
                && v.item.settings_key() != "unconnected_items"
        })
        .count();
    // [R3-44] Declared board-edge parts and the DRC errors on them. They stay
    // in `drc_errors` (and in `quality` where they are non-connectivity errors):
    // the decision is shown, not scored away.
    let (offboard_rows, offboard_errors) =
        crate::outline::offboard_decisions_json(&board, &violations);
    let track_len = track_len_mm(&board);
    let vias = via_count(&board);

    // Composite (see module docs). Clamp to ≥ 0. Unconnected is intentionally
    // not a separate penalty — it already lowers completion_pct.
    let quality = (completion_pct
        - 10.0 * drc_errors_scored as f64
        - 0.5 * vias as f64
        - 0.02 * track_len)
        .max(0.0);

    if as_json {
        let doc = json!({
            "completion_pct": completion_pct,
            "unconnected": unconnected,
            "drc_errors": drc_errors,
            "drc_warnings": drc_warnings,
            "track_len_mm": track_len,
            "vias": vias,
            "quality": quality,
            "offboard_decisions": offboard_rows,
            "drc_errors_on_declared_offboard": offboard_errors,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "score: {completion_pct:.1}% complete ({routed}/{connections}), \
             {unconnected} unconnected, {drc_errors} DRC errors, \
             {track_len:.2} mm track, {vias} vias  →  quality {quality:.1}",
        );
        if let Some(line) = crate::outline::offboard_decisions_line(&offboard_rows) {
            println!("{line}");
        }
    }
}
