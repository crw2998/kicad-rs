//! The routing commands — the heart of the harness. These drive the PNS
//! (push & shove) engine to form copper between two pads, commit the result
//! into the board model, and persist it. The PNS-driving loop is a direct port
//! of the proven Phase 0 keystone test
//! (`kicad-pns/tests/test_route_commit_roundtrip.rs`): build a world from the
//! board, resolve pads to arena `ItemId`s + anchors, `start_routing` →
//! `r#move` → `fix_route`, then `commit_routing` to diff the post-route world
//! against the pre-route baseline (additions = new copper; baseline items now
//! gone = shoved tracks, removed by uuid).
//!
//! Mutating commands (`route` without `--dry-run`, `rip`) snapshot the board
//! file into `<board>.history/NNNN-<cmd>.kicad_pcb` before writing, so `undo`
//! can restore the previous state.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_drc::board_adapter::prepare_drc;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::pcb_io_kicad_sexpr::save_board_to_string;
use kicad_pns::pns_board_iface::{build_from_board, commit_routing, BoardIface, BoardWorld};
use kicad_pns::pns_line_placer::LinePlacer;
use kicad_pns::pns_node::RuleResolver;
use kicad_pns::pns_routing_settings::PnsMode;
use kicad_pns::{BoardRouterIface, ItemId, NetHandle, Router, RouterMode};

use serde_json::{json, Value};

use crate::load::{die, find_pad, iu_mm, load, split_ref_pin};

// ---------------------------------------------------------------------------
// PNS driving boilerplate (ported verbatim from the Phase 0 keystone test).
// ---------------------------------------------------------------------------

/// The board-side router interface PNS calls back into. F.Cu↔0 here is an
/// identity map (board copper layers are already PNS layer indices for the
/// boards we route); `net_code` unwraps the handle.
struct PlacerIface {
    resolver: Rc<dyn RuleResolver>,
}

impl BoardRouterIface for PlacerIface {
    fn pns_layer_from_board_layer(&self, l: i32) -> i32 {
        l
    }
    fn board_layer_from_pns_layer(&self, l: i32) -> i32 {
        l
    }
    fn net_code(&self, net: NetHandle) -> i32 {
        net.0 as i32
    }
    fn rule_resolver(&self) -> Rc<dyn RuleResolver> {
        self.resolver.clone()
    }
}

/// Build a shove-mode single-track router over the world, with a line placer.
/// `track_width` is in IU (set by the caller for `--width`).
fn make_router(bw: BoardWorld, iface: BoardIface, track_width_iu: i32) -> Router {
    let resolver = bw.world.rule_resolver().unwrap().clone();
    let mut world = bw.world;
    world.settings.routing_mode = PnsMode::Shove;
    world.settings.follow_mouse = true;
    let mut router = Router::new(world, Box::new(iface));
    router.set_mode(RouterMode::RouteSingle);
    router.settings().routing_mode = PnsMode::Shove;
    router.settings().follow_mouse = true;
    router.sizes().track_width = track_width_iu;
    let placer = LinePlacer::new(
        Rc::new(PlacerIface {
            resolver: resolver.clone(),
        }),
        router.world().rule_resolver().unwrap().clone(),
        router.settings_ref().clone(),
    );
    router.set_placer(Box::new(placer));
    router
}

/// `ref.pin` → (arena ItemId, anchor point) via the pad UUID → `uuid_to_item`
/// map (PNS only exposes UUID→ItemId). Mirrors `pad()` in the keystone test.
fn pad_id_anchor(
    board: &Board,
    bw: &BoardWorld,
    refdes: &str,
    pin: &str,
) -> (ItemId, Vector2I) {
    let (f, p) = find_pad(board, refdes, pin)
        .unwrap_or_else(|| die(&format!("no pad {refdes}.{pin}")));
    let uuid = board.footprints[f].pads[p].item.uuid.as_string();
    let id = *bw.uuid_to_item.get(&uuid).unwrap_or_else(|| {
        die(&format!(
            "pad {refdes}.{pin} was not synced into the PNS world (no copper anchor)"
        ))
    });
    let anchor = bw.world.arena().view(id).anchor(0);
    (id, anchor)
}

/// mm → PCB internal units (nm).
fn mm_to_iu(mm: f64) -> i32 {
    PCB_IU_SCALE.mm_to_iu(mm)
}

/// Refuse to route on `layer_name` unless `(refdes,pin)` actually exposes that
/// copper layer — otherwise the committed copper connects nothing (we do not
/// insert vias). Through-hole pads pass for any copper layer.
fn require_pad_on_layer(board: &Board, p: (&str, &str), layer_name: &str) {
    let (f, pi) = find_pad(board, p.0, p.1)
        .unwrap_or_else(|| die(&format!("no pad {}.{}", p.0, p.1)));
    let ls = &board.footprints[f].pads[pi].padstack.layer_set;
    let on = match layer_name {
        "F.Cu" => ls.test(kicad_pcb::PcbLayerId::FCu),
        "B.Cu" => ls.test(kicad_pcb::PcbLayerId::BCu),
        _ => true,
    };
    if !on {
        let side = if ls.test(kicad_pcb::PcbLayerId::FCu) {
            "F.Cu"
        } else if ls.test(kicad_pcb::PcbLayerId::BCu) {
            "B.Cu"
        } else {
            "neither side"
        };
        die(&format!(
            "pad {}.{} is not on {layer_name} (it is on {side}); a single-layer \
             route cannot connect across layers (no via insertion) — route on \
             {side} or pick a connection whose pads share a layer",
            p.0, p.1
        ));
    }
}

// ---------------------------------------------------------------------------
// Track helpers (for length/segment/via accounting and net-based ripping).
// ---------------------------------------------------------------------------

fn track_net(t: &TrackItem) -> i32 {
    match t {
        TrackItem::Track(x) => x.connected.net_code,
        TrackItem::Arc(x) => x.track.connected.net_code,
        TrackItem::Via(x) => x.track.connected.net_code,
    }
}

fn track_uuid(t: &TrackItem) -> String {
    match t {
        TrackItem::Track(x) => x.item.uuid.as_string(),
        TrackItem::Arc(x) => x.track.item.uuid.as_string(),
        TrackItem::Via(x) => x.track.item.uuid.as_string(),
    }
}

/// Copper length (mm) of a single track item (vias contribute 0).
fn track_len_mm(t: &TrackItem) -> f64 {
    let seg = match t {
        TrackItem::Track(x) => Some((x.start, x.end)),
        TrackItem::Arc(x) => Some((x.track.start, x.track.end)),
        TrackItem::Via(_) => None,
    };
    match seg {
        Some((a, b)) => {
            let dx = iu_mm(a.x - b.x);
            let dy = iu_mm(a.y - b.y);
            (dx * dx + dy * dy).sqrt()
        }
        None => 0.0,
    }
}

// ---------------------------------------------------------------------------
// Layer mapping.
// ---------------------------------------------------------------------------

/// Map a board copper-layer name to its PNS layer index. F.Cu→0, B.Cu→last.
/// We only need F.Cu/B.Cu for the single-layer routes here; anything else is
/// rejected so we never silently route on the wrong layer.
fn pns_layer_for(name: &str, copper_layer_count: i32) -> i32 {
    match name {
        "F.Cu" => 0,
        "B.Cu" => (copper_layer_count - 1).max(0),
        other => die(&format!(
            "--layer {other} not supported (use F.Cu or B.Cu)"
        )),
    }
}

// ---------------------------------------------------------------------------
// Snapshots + undo.
// ---------------------------------------------------------------------------

/// `<board>.history/` — where pre-mutation snapshots live.
fn history_dir(board_path: &str) -> PathBuf {
    PathBuf::from(format!("{board_path}.history"))
}

/// Snapshot the current board file into `<board>.history/NNNN-<cmd>.kicad_pcb`
/// (zero-padded, incrementing). Done BEFORE any mutating write so `undo` can
/// restore. No-op-safe if the board file does not yet exist on disk.
fn snapshot(board_path: &str, cmd: &str) {
    let dir = history_dir(board_path);
    std::fs::create_dir_all(&dir)
        .unwrap_or_else(|e| die(&format!("create {}: {e}", dir.display())));
    let n = next_snapshot_index(&dir);
    let name = format!("{n:04}-{cmd}.kicad_pcb");
    let dest = dir.join(&name);
    std::fs::copy(board_path, &dest).unwrap_or_else(|e| {
        die(&format!(
            "snapshot {board_path} -> {}: {e}",
            dest.display()
        ))
    });
}

/// The next NNNN for a new snapshot = highest existing index + 1.
fn next_snapshot_index(dir: &Path) -> u32 {
    let mut max = None;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for ent in rd.flatten() {
            if let Some(n) = parse_snapshot_index(&ent.file_name().to_string_lossy()) {
                max = Some(max.map_or(n, |m: u32| m.max(n)));
            }
        }
    }
    max.map_or(0, |m| m + 1)
}

/// The latest snapshot path (highest NNNN) in the history dir, if any.
fn latest_snapshot(dir: &Path) -> Option<PathBuf> {
    let mut best: Option<(u32, PathBuf)> = None;
    let rd = std::fs::read_dir(dir).ok()?;
    for ent in rd.flatten() {
        let fname = ent.file_name().to_string_lossy().to_string();
        if let Some(n) = parse_snapshot_index(&fname) {
            if best.as_ref().is_none_or(|(m, _)| n >= *m) {
                best = Some((n, ent.path()));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// `0007-route.kicad_pcb` → Some(7). Only `.kicad_pcb` snapshots count.
fn parse_snapshot_index(fname: &str) -> Option<u32> {
    if !fname.ends_with(".kicad_pcb") {
        return None;
    }
    let head = fname.split('-').next()?;
    head.parse::<u32>().ok()
}

/// Write the board to `path` (the `save_board_to_string` text form).
fn write_board(board: &Board, path: &str) {
    let text = save_board_to_string(board);
    std::fs::write(path, text).unwrap_or_else(|e| die(&format!("write {path}: {e}")));
}

// ---------------------------------------------------------------------------
// route
// ---------------------------------------------------------------------------

/// Outcome of a routing attempt, JSON-serialized for the agent.
struct RouteResult {
    completed: bool,
    length_mm: f64,
    segments: usize,
    vias: usize,
    /// Count of synced (baseline) world items the router shoved aside, i.e.
    /// baseline items no longer present at the post-route world root.
    shoved: usize,
}

/// Run a single route from `from` (refdes,pin) to `to` (refdes,pin), through
/// optional waypoints (mm), on `layer_name` at `width_iu`. Returns the diff
/// counts; on success `board` carries the committed copper (caller persists).
fn run_route(
    board: &mut Board,
    from: (&str, &str),
    to: (&str, &str),
    layer_name: &str,
    width_iu: i32,
    waypoints_mm: &[(f64, f64)],
) -> RouteResult {
    let prepared = prepare_drc(board, None, None, false)
        .unwrap_or_else(|e| die(&format!("prepare_drc: {e:?}")));
    let (bw, iface) = build_from_board(board, prepared);
    let ccount = bw.copper_layer_count;
    let pns_layer = pns_layer_for(layer_name, ccount);

    let (from_id, from_anchor) = pad_id_anchor(board, &bw, from.0, from.1);
    let (to_id, to_anchor) = pad_id_anchor(board, &bw, to.0, to.1);
    let uuid_map = bw.uuid_to_item.clone();

    let mut router = make_router(bw, iface, width_iu);
    // Baseline: world items at the root BEFORE routing (the diff anchor for
    // commit_routing and the `shoved` count).
    let baseline: Vec<ItemId> = {
        let w = router.world();
        w.index_items(w.root())
    };

    if !router.start_routing(from_anchor, Some(from_id), pns_layer) {
        return RouteResult {
            completed: false,
            length_mm: 0.0,
            segments: 0,
            vias: 0,
            shoved: 0,
        };
    }

    // Waypoints steer the route: move to each, then an intermediate (non-final,
    // non-committing) fix_route to plant the head there as a hint.
    for &(x, y) in waypoints_mm {
        let wp = Vector2I::new(mm_to_iu(x), mm_to_iu(y));
        router.r#move(wp, None);
        router.fix_route(wp, None, false, false);
    }

    router.r#move(to_anchor, Some(to_id));
    let fixed = router.fix_route(to_anchor, Some(to_id), true, true);
    if !fixed {
        return RouteResult {
            completed: false,
            length_mm: 0.0,
            segments: 0,
            vias: 0,
            shoved: 0,
        };
    }

    // `shoved` = baseline world items now absent from the root.
    let shoved = {
        let w = router.world();
        let now: std::collections::HashSet<ItemId> =
            w.index_items(w.root()).into_iter().collect();
        baseline.iter().filter(|id| !now.contains(id)).count()
    };

    // Snapshot the board's existing tracks so we can attribute the additions
    // (commit_routing only returns a total count).
    let before_uuids: std::collections::HashSet<String> =
        board.tracks.iter().map(track_uuid).collect();

    let added = commit_routing(board, router.world(), &baseline, &uuid_map, ccount);
    let _ = added;

    let mut length_mm = 0.0;
    let mut segments = 0;
    let mut vias = 0;
    for t in &board.tracks {
        if before_uuids.contains(&track_uuid(t)) {
            continue;
        }
        match t {
            TrackItem::Via(_) => vias += 1,
            _ => {
                segments += 1;
                length_mm += track_len_mm(t);
            }
        }
    }

    RouteResult {
        completed: true,
        length_mm,
        segments,
        vias,
        shoved,
    }
}

/// `--waypoints "x,y;x,y"` → [(x,y), ...] in mm.
fn parse_waypoints(s: &str) -> Vec<(f64, f64)> {
    s.split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (x, y) = p
                .split_once(',')
                .unwrap_or_else(|| die(&format!("bad waypoint '{p}' (want x,y)")));
            let x = x
                .trim()
                .parse::<f64>()
                .unwrap_or_else(|_| die(&format!("bad waypoint x in '{p}'")));
            let y = y
                .trim()
                .parse::<f64>()
                .unwrap_or_else(|_| die(&format!("bad waypoint y in '{p}'")));
            (x, y)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub fn route(
    board_path: &str,
    from_spec: &str,
    to_spec: &str,
    layer: Option<&str>,
    width_mm: Option<f64>,
    waypoints: Option<&str>,
    dry_run: bool,
    out: Option<&str>,
    as_json: bool,
) {
    let from = split_ref_pin(from_spec)
        .unwrap_or_else(|| die(&format!("bad --from ref.pin: {from_spec}")));
    let to =
        split_ref_pin(to_spec).unwrap_or_else(|| die(&format!("bad --to ref.pin: {to_spec}")));
    let layer_name = layer.unwrap_or("F.Cu");
    let width_iu = width_mm.map(mm_to_iu).unwrap_or(250_000); // 0.25 mm default
    let wps = waypoints.map(parse_waypoints).unwrap_or_default();

    let mut board = load(board_path);

    // Guard against electrically-dead routes: a single-layer route only forms a
    // connection if BOTH endpoint pads expose the chosen copper layer. PNS will
    // happily "complete" the geometry to a pad that lives on the other side
    // (the head reaches the XY), but the committed copper then connects
    // nothing. We have no via insertion, so refuse rather than write dead
    // copper. (Discovered on issue16182: R202.1 is F.Cu SMD, SW201.2 is B.Cu
    // SMD — an F.Cu route between them completes but does not connect.)
    require_pad_on_layer(&board, from, layer_name);
    require_pad_on_layer(&board, to, layer_name);

    let result = run_route(&mut board, from, to, layer_name, width_iu, &wps);

    if !result.completed {
        // Do not write anything; report and exit non-zero.
        report_route(&result, layer_name, dry_run, as_json);
        std::process::exit(1);
    }

    if !dry_run {
        // Persist. In-place writes snapshot first; `--out` writes a fresh file
        // (no snapshot of a possibly-nonexistent target).
        let dest = out.unwrap_or(board_path);
        if out.is_none() {
            snapshot(board_path, "route");
        }
        write_board(&board, dest);
    }

    report_route(&result, layer_name, dry_run, as_json);
}

fn report_route(r: &RouteResult, layer: &str, dry_run: bool, as_json: bool) {
    if as_json {
        let doc = json!({
            "completed": r.completed,
            "length_mm": r.length_mm,
            "segments": r.segments,
            "vias": r.vias,
            "shoved": r.shoved,
            "layer": layer,
            "dry_run": dry_run,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else if r.completed {
        println!(
            "route: completed{} — {:.3} mm, {} seg, {} via, {} shoved (layer {layer})",
            if dry_run { " [dry-run]" } else { "" },
            r.length_mm,
            r.segments,
            r.vias,
            r.shoved,
        );
    } else {
        println!("route: did NOT complete (no copper written)");
    }
}

// ---------------------------------------------------------------------------
// rip
// ---------------------------------------------------------------------------

/// Remove all board tracks (segments, arcs, vias) carrying `net_code`. Returns
/// the number removed.
fn rip_net(board: &mut Board, net_code: i32) -> usize {
    let before = board.tracks.len();
    board.tracks.retain(|t| track_net(t) != net_code);
    before - board.tracks.len()
}

pub fn rip(
    board_path: &str,
    net_code: i32,
    net_label: &str,
    out: Option<&str>,
    as_json: bool,
) {
    let mut board = load(board_path);
    let removed = rip_net(&mut board, net_code);

    let dest = out.unwrap_or(board_path);
    if out.is_none() {
        snapshot(board_path, "rip");
    }
    write_board(&board, dest);

    if as_json {
        let doc: Value = json!({
            "net": net_code,
            "net_label": net_label,
            "removed": removed,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!("rip: removed {removed} track item(s) on net {net_code} [{net_label}]");
    }
}

// ---------------------------------------------------------------------------
// undo
// ---------------------------------------------------------------------------

/// Restore the board from its latest history snapshot and consume (delete) it.
pub fn undo(board_path: &str, as_json: bool) {
    let dir = history_dir(board_path);
    let Some(snap) = latest_snapshot(&dir) else {
        die(&format!(
            "no snapshots to undo in {} (nothing to restore)",
            dir.display()
        ));
    };
    std::fs::copy(&snap, board_path).unwrap_or_else(|e| {
        die(&format!(
            "restore {} -> {board_path}: {e}",
            snap.display()
        ))
    });
    std::fs::remove_file(&snap)
        .unwrap_or_else(|e| die(&format!("remove snapshot {}: {e}", snap.display())));

    let restored = snap.file_name().map(|s| s.to_string_lossy().to_string());
    if as_json {
        let doc = json!({ "restored_from": restored, "board": board_path });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "undo: restored {board_path} from {}",
            restored.unwrap_or_default()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_connectivity::{BoardItemRef, ConnectivityData};

    const REAL_BOARD: &str = "/root/workspace/kicad/qa/data/pcbnew/issue16182.kicad_pcb";

    fn pad_ix(b: &Board, r: &str, p: &str) -> (usize, usize) {
        let f = b.footprints.iter().position(|x| x.reference() == r).unwrap();
        let pi = b.footprints[f].pads.iter().position(|x| x.number == p).unwrap();
        (f, pi)
    }

    /// Routing a SAME-LAYER (both pads on F.Cu) connection must connect the two
    /// pads IN MEMORY, immediately after `commit_routing` (before any disk
    /// save). This proves the PNS-drive + commit path forms real copper; it
    /// deliberately avoids the lossy save/reload round-trip so it isolates
    /// routing correctness from the serializer's net-table omission.
    ///
    /// Connection: net GND C401.2 -> R405.2, both SMD on F.Cu.
    #[test]
    fn same_layer_route_connects_in_memory() {
        let mut board = load(REAL_BOARD);
        let (af, ap) = pad_ix(&board, "C401", "2");
        let (bf, bp) = pad_ix(&board, "R405", "2");
        // Both endpoints really are on F.Cu (the precondition the route relies on).
        assert!(board.footprints[af].pads[ap].padstack.layer_set.test(kicad_pcb::PcbLayerId::FCu));
        assert!(board.footprints[bf].pads[bp].padstack.layer_set.test(kicad_pcb::PcbLayerId::FCu));

        let mut c0 = ConnectivityData::build(&board);
        assert!(
            !c0.connected_items(BoardItemRef::Pad(af, ap), 0)
                .contains(&BoardItemRef::Pad(bf, bp)),
            "pads must start unconnected"
        );

        let r = run_route(&mut board, ("C401", "2"), ("R405", "2"), "F.Cu", 250_000, &[]);
        assert!(r.completed, "route must complete");
        assert!(r.segments >= 1, "route must add copper");

        let mut c1 = ConnectivityData::build(&board);
        assert!(
            c1.connected_items(BoardItemRef::Pad(af, ap), 0)
                .contains(&BoardItemRef::Pad(bf, bp)),
            "after routing a same-layer connection, the pads must be connected in memory"
        );
    }

    /// A cross-layer connection (F.Cu pad -> B.Cu pad) routed on a single layer
    /// without a via does NOT electrically connect: PNS reaches the target XY
    /// and `fix_route` reports success, but the copper sits on the wrong layer
    /// for one endpoint. This documents the known limitation (single-layer
    /// routing only; no automatic via insertion).
    #[test]
    fn cross_layer_route_does_not_connect() {
        let mut board = load(REAL_BOARD);
        let (af, ap) = pad_ix(&board, "R202", "1"); // F.Cu
        let (bf, bp) = pad_ix(&board, "SW201", "2"); // B.Cu
        assert!(board.footprints[af].pads[ap].padstack.layer_set.test(kicad_pcb::PcbLayerId::FCu));
        assert!(board.footprints[bf].pads[bp].padstack.layer_set.test(kicad_pcb::PcbLayerId::BCu));

        let r = run_route(&mut board, ("R202", "1"), ("SW201", "2"), "F.Cu", 250_000, &[]);
        assert!(r.completed, "PNS still 'completes' the geometry");

        let mut c = ConnectivityData::build(&board);
        assert!(
            !c.connected_items(BoardItemRef::Pad(af, ap), 0)
                .contains(&BoardItemRef::Pad(bf, bp)),
            "an F.Cu route cannot connect an F.Cu pad to a B.Cu-only pad (needs a via)"
        );
    }

    #[test]
    fn waypoints_parse() {
        assert_eq!(parse_waypoints("1.5,2;3,4.25"), vec![(1.5, 2.0), (3.0, 4.25)]);
        assert!(parse_waypoints("").is_empty());
    }

    #[test]
    fn snapshot_index_parsing() {
        assert_eq!(parse_snapshot_index("0007-route.kicad_pcb"), Some(7));
        assert_eq!(parse_snapshot_index("0012-rip.kicad_pcb"), Some(12));
        assert_eq!(parse_snapshot_index("notes.txt"), None);
    }
}
