//! The metric surface an agent queries between routing moves: completion
//! status, the ratsnest as data, pad location lookups, and DRC. Every query
//! prints a one-line human summary by default and a JSON document with
//! `--json` (built with `serde_json`).

use serde_json::{json, Value};

use kicad_pcb::board::{Board, TrackItem};

use crate::autoroute::edge_in_region;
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

/// Is a pad's mm position inside the (normalized) region rect? Used to scope
/// `status --region` to the cluster agent's tile.
fn pad_in_region(board: &Board, f: usize, p: usize, region: (f64, f64, f64, f64)) -> bool {
    let (x0, y0, x1, y1) = region;
    let (xlo, xhi) = (x0.min(x1), x0.max(x1));
    let (ylo, yhi) = (y0.min(y1), y0.max(y1));
    let pos = pad_pos(board, f, p);
    let (x, y) = (iu_mm(pos.x), iu_mm(pos.y));
    x >= xlo && x <= xhi && y >= ylo && y <= yhi
}

/// Pad counts per real net (net_code > 0), sorted by net code. With `region`
/// set, only pads whose position falls inside the rect are counted (so the
/// region's connection denominator, Σ max(0, pads-1), is tile-local).
fn pad_counts(board: &Board, region: Option<(f64, f64, f64, f64)>) -> Vec<(i32, usize)> {
    use std::collections::BTreeMap;
    let mut counts: BTreeMap<i32, usize> = BTreeMap::new();
    for (f, fp) in board.footprints.iter().enumerate() {
        for (p, pad) in fp.pads.iter().enumerate() {
            if pad.connected.net_code > 0
                && region.map(|r| pad_in_region(board, f, p, r)).unwrap_or(true)
            {
                *counts.entry(pad.connected.net_code).or_default() += 1;
            }
        }
    }
    counts.into_iter().collect()
}

/// `status` — completion + per-net breakdown. With `region` (x0,y0,x1,y1 mm)
/// set, the metric is scoped to the cluster agent's tile: only ratsnest edges
/// with BOTH endpoints in-rect count as unconnected, and only in-rect pads
/// feed the connection denominator + `by_net`. This is the cheap "is my tile
/// done?" self-check; with no region it is the full-board status.
#[allow(clippy::too_many_arguments)]
pub fn status(
    board: &Board,
    region: Option<(f64, f64, f64, f64)>,
    fab: Option<&str>,
    project: Option<&Value>,
    as_json: bool,
) {
    // The still-needed connections, region-scoped to those fully inside the
    // tile (both endpoints in-rect) when a region is given.
    let rats: Vec<RatEdge> = ratsnest(board)
        .into_iter()
        .filter(|e| region.map(|r| edge_in_region(e, r)).unwrap_or(true))
        .collect();
    let unconnected = rats.len();

    // Ratsnest edges per net (for the per-net "unconnected" column).
    use std::collections::BTreeMap;
    let mut rats_per_net: BTreeMap<i32, usize> = BTreeMap::new();
    for e in &rats {
        *rats_per_net.entry(e.net).or_default() += 1;
    }

    let counts = pad_counts(board, region);
    // Connections needed = Σ max(0, pads_on_net - 1).
    let connections: usize = counts
        .iter()
        .map(|&(_, n)| n.saturating_sub(1))
        .sum();
    let routed = connections.saturating_sub(unconnected);
    // Copper/DRC totals stay board-wide (a track's geometry is not cleanly
    // "in-rect"); only the connection/unconnected completion metric is scoped.
    let len = track_len_mm(board);
    let vias = via_count(board);
    let drc_errors = drc_error_count(board, fab, project);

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
        let mut doc = json!({
            "connections": connections,
            "routed": routed,
            "unconnected": unconnected,
            "track_len_mm": len,
            "vias": vias,
            "drc_errors": drc_errors,
            "by_net": by_net,
        });
        // Surface the tile when scoped so the agent sees its self-check is local
        // (and that the copper/DRC totals above remain board-wide).
        if let Some((x0, y0, x1, y1)) = region {
            doc["region"] = json!([x0, y0, x1, y1]);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        let scope = if region.is_some() { " (region)" } else { "" };
        println!(
            "status{scope}: {routed}/{connections} routed, {unconnected} unconnected, \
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
///
/// `fab` (the `--fab` value, e.g. `"jlcpcb"`) gates DRC against a fabrication
/// profile: a CLONE of the board is made, its `design_settings` minimums are
/// overwritten from the `FabProfile`, and DRC runs on the clone — the caller's
/// board is never mutated. With `fab` = `None` this is exactly the board-default
/// DRC.
///
/// The `board`-path overload [`run_drc`] additionally loads the board's sibling
/// `.kicad_pro` and passes it through so per-net-class clearance rules
/// (`NET_SETTINGS`) bind. This bare-board entry keeps `None` project (used by
/// `conflicts`, an inter-net collision check that needs no class context).
pub(crate) fn run_drc(board: &Board, fab: Option<&str>) -> Vec<kicad_drc::ResolvedViolation> {
    run_drc_with_project(board, fab, None)
}

/// `run_drc` plus an explicit project JSON (the parsed `.kicad_pro`). The
/// project carries the net classes the DRC engine resolves per-net clearance
/// from — so a track legal under the board default class can violate under a
/// tighter per-net class. The `fab` profile (B1) and the project compose: fab
/// overrides the board's design-settings minimums on the clone first; the
/// project's `net_settings` then supplies the per-class rules (a minimal
/// `.kicad_pro` carries only `net_settings`, so it never clobbers the fab mins).
pub(crate) fn run_drc_with_project(
    board: &Board,
    fab: Option<&str>,
    project: Option<&Value>,
) -> Vec<kicad_drc::ResolvedViolation> {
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
    // Apply a fab profile to a clone so the on-disk board keeps its own mins.
    let storage;
    let target: &Board = match fab {
        Some(name) => {
            let mut b = board.clone();
            crate::fab_profiles::FabProfile::from_name(name).apply_to(&mut b.design_settings);
            storage = b;
            &storage
        }
        None => board,
    };
    let result = run_all_drc(target, project, None, &options).expect("drc");
    result.violations
}

/// Number of `Error`-severity violations (for the status summary).
fn drc_error_count(board: &Board, fab: Option<&str>, project: Option<&Value>) -> usize {
    use kicad_drc::drc_rule::Severity;
    run_drc_with_project(board, fab, project)
        .iter()
        .filter(|v| v.severity == Severity::Error)
        .count()
}

/// Does a resolved violation touch the region rect — does ANY of its affected
/// items sit inside the (normalized) `x0,y0,x1,y1` mm box? `ResolvedViolation`
/// carries `affected: Vec<AffectedItem{ pos: (f64,f64) }>` (mm marker
/// positions), so `drc --region` is genuinely position-filterable: a violation
/// with no affected item in-tile is another cluster's problem.
fn violation_in_region(
    v: &kicad_drc::ResolvedViolation,
    region: (f64, f64, f64, f64),
) -> bool {
    let (x0, y0, x1, y1) = region;
    let (xlo, xhi) = (x0.min(x1), x0.max(x1));
    let (ylo, yhi) = (y0.min(y1), y0.max(y1));
    v.affected.iter().any(|a| {
        let (x, y) = a.pos;
        x >= xlo && x <= xhi && y >= ylo && y <= yhi
    })
}

/// `drc` — run DRC and report the violations (top ~50). With `region`
/// (x0,y0,x1,y1 mm) set, only violations whose marker position falls inside the
/// tile are reported — the cluster agent's local DRC self-check. With `fab`
/// (`--fab jlcpcb`) the board's mins are overridden by the fabrication profile
/// (on a clone) before DRC, so the report reflects the fab gate.
#[allow(clippy::too_many_arguments)]
pub fn drc(
    board: &Board,
    region: Option<(f64, f64, f64, f64)>,
    fab: Option<&str>,
    project: Option<&Value>,
    as_json: bool,
) {
    let all = run_drc_with_project(board, fab, project);
    let violations: Vec<&kicad_drc::ResolvedViolation> = all
        .iter()
        .filter(|v| region.map(|r| violation_in_region(v, r)).unwrap_or(true))
        .collect();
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
        let mut doc = json!({ "count": count, "violations": arr });
        if let Some((x0, y0, x1, y1)) = region {
            doc["region"] = json!([x0, y0, x1, y1]);
        }
        if let Some(name) = fab {
            doc["fab"] = json!(name);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        let scope = if region.is_some() { " (region)" } else { "" };
        let gate = fab.map(|f| format!(" [fab: {f}]")).unwrap_or_default();
        println!("drc{scope}{gate}: {count} violation(s)");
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

#[cfg(test)]
mod tests {
    use super::*;

    /// `close_nets.kicad_pcb`: two pads on different nets with a 0.1 mm gap —
    /// legal at the board default (clearance 0) but a JLCPCB-class clearance
    /// (0.127 mm) flags it. Exercises the full `run_drc(board, fab)` path.
    fn close_nets() -> Board {
        let path =
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/close_nets.kicad_pcb");
        let bytes = std::fs::read(path).expect("close_nets fixture");
        kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&bytes, path)
            .expect("parse close_nets")
    }

    fn clearance_count(v: &[kicad_drc::ResolvedViolation]) -> usize {
        v.iter().filter(|x| x.item.settings_key() == "clearance").count()
    }

    #[test]
    fn fab_gate_tightens_clearance() {
        let board = close_nets();

        // Board defaults: the 0.1 mm gap is legal.
        assert_eq!(
            clearance_count(&run_drc(&board, None)),
            0,
            "board-default DRC must pass the 0.1 mm two-net gap"
        );

        // --fab jlcpcb (clearance 0.127 mm): the gap now violates.
        assert_eq!(
            clearance_count(&run_drc(&board, Some("jlcpcb"))),
            1,
            "--fab jlcpcb must flag the 0.1 mm two-net gap"
        );

        // --fab standard equals the board defaults -> still clean.
        assert_eq!(
            clearance_count(&run_drc(&board, Some("standard"))),
            0,
            "--fab standard must match board defaults (no extra violations)"
        );
    }

    #[test]
    fn fab_gate_does_not_mutate_caller_board() {
        let board = close_nets();
        let before = board.design_settings.min_clearance;
        let _ = run_drc(&board, Some("jlcpcb"));
        assert_eq!(
            board.design_settings.min_clearance, before,
            "run_drc(--fab) must not mutate the caller's board (it clones)"
        );
    }

    /// A project JSON carrying a Power class (clearance 0.3 mm) assigned to N1
    /// and N2. Built via the same `kicad-settings::NetSettings` serializer that
    /// `netclass::netclass` writes to `.kicad_pro`, so this exercises the exact
    /// project format pcbr produces.
    fn power_project_json() -> Value {
        use kicad_settings::json_settings::{JsonSettings, SettingsLoc};
        use kicad_settings::net_settings::{NetClass, NetSettings};
        let mut parent = JsonSettings::new("proj", SettingsLoc::Project, 3);
        parent.load_from_string(r#"{"meta":{"version":3}}"#).unwrap();
        let mut ns = NetSettings::new("net_settings");
        ns.load_from_parent(&parent);
        let mut power = NetClass::new("Power");
        power.priority = 0;
        power.track_width = Some(0.4);
        power.clearance = Some(0.3);
        ns.netclasses.update(|m| {
            m.insert("Power".to_string(), power);
        });
        ns.netclass_label_assignments.update(|m| {
            m.entry("N1".to_string()).or_default().insert("Power".to_string());
            m.entry("N2".to_string()).or_default().insert("Power".to_string());
        });
        ns.save_to_parent(&mut parent, true);
        let text = parent.save_to_string(true).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    /// B2: a copper pair (N1/N2, 0.1 mm gap) that is LEGAL under the board
    /// default class VIOLATES once both nets are in a Power class with a 0.3 mm
    /// clearance — the project JSON binds in DRC via `run_all_drc(.., Some(..))`.
    #[test]
    fn netclass_clearance_binds_in_drc() {
        let board = close_nets();
        let project = power_project_json();

        // No project: the 0.1 mm gap is legal (board default clearance 0).
        assert_eq!(
            clearance_count(&run_drc_with_project(&board, None, None)),
            0,
            "board-default DRC must pass the 0.1 mm two-net gap"
        );

        // Power class (0.3 mm clearance) on N1+N2: the gap now violates.
        assert_eq!(
            clearance_count(&run_drc_with_project(&board, None, Some(&project))),
            1,
            "the Power-class 0.3 mm clearance must flag the 0.1 mm gap"
        );
    }

    /// B2 control: a net NOT in the tighter class stays clean. We assign only N1
    /// (not N2) to Power, so the pair-clearance between N1 and N2 is governed by
    /// the WORSE of the two nets' classes — which is still Power (0.3 mm), so it
    /// flags. To get a true negative control we use a project where the Power
    /// class exists but neither close net is assigned to it: the pair stays on
    /// the project's Default class (clearance 0.2 mm > 0.1 mm gap → still flags).
    /// So the meaningful "control" is the board-DEFAULT path (no project), which
    /// the test above already asserts stays clean. Here we additionally confirm
    /// the default class in a written project (0.2 mm) is itself enforced — i.e.
    /// the project path is not silently no-op'ing clearances.
    #[test]
    fn default_class_in_project_is_enforced() {
        use kicad_settings::json_settings::{JsonSettings, SettingsLoc};
        use kicad_settings::net_settings::NetSettings;
        let board = close_nets();
        // A project with ONLY the default class (0.2 mm) and no assignments.
        let mut parent = JsonSettings::new("proj", SettingsLoc::Project, 3);
        parent.load_from_string(r#"{"meta":{"version":3}}"#).unwrap();
        let mut ns = NetSettings::new("net_settings");
        ns.load_from_parent(&parent);
        ns.save_to_parent(&mut parent, true);
        let project: Value =
            serde_json::from_str(&parent.save_to_string(true).unwrap()).unwrap();

        // The default class clearance (0.2 mm) > the 0.1 mm gap → one violation.
        assert_eq!(
            clearance_count(&run_drc_with_project(&board, None, Some(&project))),
            1,
            "the project Default class (0.2 mm) must enforce its clearance"
        );
    }

    /// REGRESSION: `conflicts` (`count_conflicts`) MUST thread the sibling
    /// project's net classes, exactly like `drc`. The bug shipped a shorted board
    /// because `conflicts` ran the DRC with `None` and so missed every
    /// project-dependent inter-net copper collision — it reported 0 while `drc`,
    /// which threads the project, found the violation. Same close-nets fixture as
    /// the clearance tests: a 0.1 mm two-net gap, legal at the board default but
    /// flagged by the project's 0.3 mm Power-class clearance.
    #[test]
    fn conflicts_count_threads_project_netclasses() {
        let board = close_nets();
        let project = power_project_json();
        // OLD behaviour (no project): the project-dependent collision is INVISIBLE.
        assert_eq!(
            crate::conflicts::count_conflicts(&board, None),
            0,
            "no project: the 0.1 mm two-net gap is legal at the board default"
        );
        // FIXED: with the project threaded, the Power-class 0.3 mm clearance flags
        // it — `conflicts` now agrees with `drc`. (With the old `run_drc(_, None)`
        // this returns 0, the exact bug this test guards.)
        assert_eq!(
            crate::conflicts::count_conflicts(&board, Some(&project)),
            1,
            "conflicts MUST honor the project net classes (the bug: it passed None)"
        );
    }
}
