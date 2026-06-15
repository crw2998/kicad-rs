//! The metric surface an agent queries between routing moves: completion
//! status, the ratsnest as data, pad location lookups, and DRC. Every query
//! prints a one-line human summary by default and a JSON document with
//! `--json` (built with `serde_json`).

use serde_json::{json, Value};

use kicad_pcb::board::{Board, TrackItem};

use crate::connect::{ratsnest, RatEdge};
use crate::load::{die, find_pad, iu_mm, pad_pos};

/// Euclidean distance (mm) between two IU points.
fn seg_len_mm(ax: i32, ay: i32, bx: i32, by: i32) -> f64 {
    let dx = iu_mm(ax - bx);
    let dy = iu_mm(ay - by);
    (dx * dx + dy * dy).sqrt()
}

/// Total routed copper length (mm), summing every `Track` segment.
fn track_len_mm(board: &Board) -> f64 {
    let mut total = 0.0;
    for t in &board.tracks {
        if let TrackItem::Track(tr) = t {
            total += seg_len_mm(tr.start.x, tr.start.y, tr.end.x, tr.end.y);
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

fn net_name(board: &Board, net: i32) -> String {
    board
        .net_info
        .iter()
        .find(|n| n.net_code == net)
        .map(|n| n.net_name.clone())
        .unwrap_or_default()
}

/// Pad counts per real net (net_code > 0), sorted by net code.
fn pad_counts(board: &Board) -> Vec<(i32, usize)> {
    use std::collections::BTreeMap;
    let mut counts: BTreeMap<i32, usize> = BTreeMap::new();
    for fp in &board.footprints {
        for pad in &fp.pads {
            if pad.connected.net_code > 0 {
                *counts.entry(pad.connected.net_code).or_default() += 1;
            }
        }
    }
    counts.into_iter().collect()
}

/// `status` — board-wide completion + per-net breakdown.
pub fn status(board: &Board, as_json: bool) {
    let rats = ratsnest(board);
    let unconnected = rats.len();

    // Ratsnest edges per net (for the per-net "unconnected" column).
    use std::collections::BTreeMap;
    let mut rats_per_net: BTreeMap<i32, usize> = BTreeMap::new();
    for e in &rats {
        *rats_per_net.entry(e.net).or_default() += 1;
    }

    let counts = pad_counts(board);
    // Connections needed = Σ max(0, pads_on_net - 1).
    let connections: usize = counts
        .iter()
        .map(|&(_, n)| n.saturating_sub(1))
        .sum();
    let routed = connections.saturating_sub(unconnected);
    let len = track_len_mm(board);
    let vias = via_count(board);
    let drc_errors = drc_error_count(board);

    let by_net: Vec<Value> = counts
        .iter()
        .map(|&(net, pads)| {
            json!({
                "net": net,
                "name": net_name(board, net),
                "pads": pads,
                "unconnected": rats_per_net.get(&net).copied().unwrap_or(0),
            })
        })
        .collect();

    if as_json {
        let doc = json!({
            "connections": connections,
            "routed": routed,
            "unconnected": unconnected,
            "track_len_mm": len,
            "vias": vias,
            "drc_errors": drc_errors,
            "by_net": by_net,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "status: {routed}/{connections} routed, {unconnected} unconnected, \
             {len:.2} mm track, {vias} vias, {drc_errors} DRC errors",
            len = len
        );
    }
}

/// A ratsnest edge as a JSON value (`{net,name,a,b,len_mm}`).
fn edge_json(e: &RatEdge) -> Value {
    json!({
        "net": e.net,
        "name": e.net_name,
        "a": { "ref": e.a.refdes, "pad": e.a.pin, "x": e.a.x_mm, "y": e.a.y_mm },
        "b": { "ref": e.b.refdes, "pad": e.b.pin, "x": e.b.x_mm, "y": e.b.y_mm },
        "len_mm": e.len_mm,
    })
}

/// `ratsnest` — the still-needed connections, optionally filtered to one net.
pub fn ratsnest_json(board: &Board, net_filter: Option<i32>, as_json: bool) {
    let edges: Vec<RatEdge> = ratsnest(board)
        .into_iter()
        .filter(|e| net_filter.map(|n| e.net == n).unwrap_or(true))
        .collect();

    if as_json {
        let arr: Vec<Value> = edges.iter().map(edge_json).collect();
        println!("{}", serde_json::to_string_pretty(&Value::Array(arr)).unwrap());
    } else {
        println!("ratsnest: {} unconnected connection(s)", edges.len());
        for e in &edges {
            println!(
                "  {} [{}]  {}.{} ({:.2},{:.2}) -> {}.{} ({:.2},{:.2})  {:.2} mm",
                e.net,
                e.net_name,
                e.a.refdes,
                e.a.pin,
                e.a.x_mm,
                e.a.y_mm,
                e.b.refdes,
                e.b.pin,
                e.b.x_mm,
                e.b.y_mm,
                e.len_mm
            );
        }
    }
}

/// `locate --ref R.1` — resolve a ref.pin to its mm position.
pub fn locate_ref(board: &Board, refdes: &str, pin: &str, as_json: bool) {
    let (f, p) = find_pad(board, refdes, pin)
        .unwrap_or_else(|| die(&format!("no pad {refdes}.{pin}")));
    let pos = pad_pos(board, f, p);
    let (x, y) = (iu_mm(pos.x), iu_mm(pos.y));
    if as_json {
        let doc = json!({ "ref": refdes, "pin": pin, "x": x, "y": y });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!("{refdes}.{pin} at ({x:.3}, {y:.3}) mm");
    }
}

/// `locate --at x,y` — the nearest pad to a mm coordinate.
pub fn locate_at(board: &Board, x: f64, y: f64, as_json: bool) {
    let mut best: Option<(usize, usize, f64)> = None;
    for (f, fp) in board.footprints.iter().enumerate() {
        for (p, _) in fp.pads.iter().enumerate() {
            let pos = pad_pos(board, f, p);
            let dx = iu_mm(pos.x) - x;
            let dy = iu_mm(pos.y) - y;
            let d = (dx * dx + dy * dy).sqrt();
            if best.map(|b| d < b.2).unwrap_or(true) {
                best = Some((f, p, d));
            }
        }
    }
    let (f, p, dist) = best.unwrap_or_else(|| die("board has no pads"));
    let refdes = board.footprints[f].reference().to_string();
    let pin = board.footprints[f].pads[p].number.clone();
    let pos = pad_pos(board, f, p);
    let (px, py) = (iu_mm(pos.x), iu_mm(pos.y));
    if as_json {
        let doc = json!({
            "ref": refdes, "pin": pin, "x": px, "y": py, "dist_mm": dist,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "nearest pad to ({x:.3}, {y:.3}): {refdes}.{pin} at ({px:.3}, {py:.3}) mm, {dist:.3} mm away"
        );
    }
}

/// Shared DRC invocation — returns the resolved (marker) violations. `conflicts`
/// reuses this so an inter-net copper collision is judged by the exact same DRC
/// the `drc`/`status` commands report.
pub(crate) fn run_drc(board: &Board) -> Vec<kicad_drc::ResolvedViolation> {
    use kicad_drc::drc_rule::Severity;
    use kicad_drc::run_all::{run_all_drc, DrcRunOptions, DrcUnits};
    let mask = Severity::Error as u32 | Severity::Warning as u32 | Severity::Exclusion as u32;
    let options = DrcRunOptions {
        units: DrcUnits::Mm,
        report_all_track_errors: true,
        check_parity: false,
        board_path: None,
        severity_mask: mask,
    };
    let result = run_all_drc(board, None, None, &options).expect("drc");
    result.violations
}

/// Number of `Error`-severity violations (for the status summary).
fn drc_error_count(board: &Board) -> usize {
    use kicad_drc::drc_rule::Severity;
    run_drc(board)
        .iter()
        .filter(|v| v.severity == Severity::Error)
        .count()
}

/// `drc` — run DRC and report the violations (top ~50).
pub fn drc(board: &Board, as_json: bool) {
    let violations = run_drc(board);
    let count = violations.len();
    let shown = violations.iter().take(50);

    if as_json {
        let arr: Vec<Value> = shown
            .map(|v| {
                // `comment` is the spec'd field (the user's exclusion note,
                // empty for fresh violations); `type`/`message` carry the
                // actually-informative DRC text from the item.
                json!({
                    "severity": format!("{:?}", v.severity),
                    "comment": v.comment,
                    "type": v.item.settings_key(),
                    "message": v.item.error_message(),
                })
            })
            .collect();
        let doc = json!({ "count": count, "violations": arr });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!("drc: {count} violation(s)");
        for v in shown {
            let msg = if v.comment.is_empty() {
                v.item.error_message()
            } else {
                v.comment.clone()
            };
            println!("  [{:?}] {} — {}", v.severity, v.item.settings_key(), msg);
        }
    }
}
