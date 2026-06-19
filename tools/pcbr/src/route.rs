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
use kicad_drc::board_adapter::{prepare_drc, resolve_netclasses};
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::pcb_io_kicad_sexpr::save_board_to_string;
use kicad_pcb::PcbLayerId;
use kicad_pns::pns_board_iface::{
    board_layer_from_pns_layer, build_from_board, commit_routing, import_sizes,
    pns_layer_from_board_layer, BoardIface, BoardWorld,
};
use kicad_pns::pns_line_placer::LinePlacer;
use kicad_pns::pns_node::RuleResolver;
use kicad_pns::pns_routing_settings::PnsMode;
use kicad_pns::pns_sizes_settings::SizesSettings;
use kicad_pns::{make_via, BoardRouterIface, ItemId, NetHandle, Router, RouterMode};

use serde_json::{json, Value};

use crate::load::{die, find_pad, iu_mm, load, split_ref_pin};
use crate::suggest;

// ---------------------------------------------------------------------------
// PNS driving boilerplate (ported verbatim from the Phase 0 keystone test).
// ---------------------------------------------------------------------------

/// The board-side router interface PNS calls back into. The layer map is the
/// REAL ported `pns_layer_from_board_layer(l, copper_layer_count)` /
/// `board_layer_from_pns_layer` (B3) so it is correct for any layer count, not
/// just 2 by accident. The PNS engine only ever invokes these on this iface from
/// `make_via` — mapping board F.Cu(0)→PNS top and B.Cu(2)→PNS bottom for a
/// Through via's span — so threading the board's `copper_layer_count` here makes
/// a 4-layer Through via span the full 0..ccount-1 stack. For a 2-layer board
/// this yields the identical via span [0,1] the engine's own `BoardIface`
/// produces, so 2-layer routing is unchanged. `net_code` unwraps the handle.
struct PlacerIface {
    resolver: Rc<dyn RuleResolver>,
    copper_layer_count: i32,
}

impl BoardRouterIface for PlacerIface {
    fn pns_layer_from_board_layer(&self, l: i32) -> i32 {
        pns_layer_from_board_layer(l, self.copper_layer_count)
    }
    fn board_layer_from_pns_layer(&self, l: i32) -> i32 {
        board_layer_from_pns_layer(l, self.copper_layer_count)
    }
    fn net_code(&self, net: NetHandle) -> i32 {
        net.0 as i32
    }
    fn rule_resolver(&self) -> Rc<dyn RuleResolver> {
        self.resolver.clone()
    }
}

/// Build a shove-mode single-track router over the world, with a line placer.
/// `sizes` carries the track width (set by the caller for `--width`) and the
/// via geometry (used by PNS `makeVia` when via placement is toggled on for a
/// cross-layer route).
fn make_router(bw: BoardWorld, iface: BoardIface, sizes: &SizesSettings) -> Router {
    let mut world = bw.world;
    world.settings.routing_mode = PnsMode::Shove;
    world.settings.follow_mouse = true;
    let mut router = Router::new(world, Box::new(iface));
    router.set_mode(RouterMode::RouteSingle);
    router.settings().routing_mode = PnsMode::Shove;
    router.settings().follow_mouse = true;
    router.update_sizes(sizes.clone());
    router
}

/// Install a fresh `LINE_PLACER` on the router (the placer is consumed by
/// `stop_routing` at the end of every fixed route, so a multi-segment
/// cross-layer route re-installs it before each segment), then push the
/// router's current sizes into it (a freshly-built placer starts on defaults).
/// `ccount` is the board's copper layer count, threaded into the placer's
/// `PlacerIface` so its (via-span) layer map matches the board.
fn install_placer(router: &mut Router, sizes: &SizesSettings, ccount: i32) {
    let resolver = router.world().rule_resolver().unwrap().clone();
    let placer = LinePlacer::new(
        Rc::new(PlacerIface {
            resolver: resolver.clone(),
            copper_layer_count: ccount,
        }),
        resolver,
        router.settings_ref().clone(),
    );
    router.set_placer(Box::new(placer));
    router.update_sizes(sizes.clone());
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
pub(crate) fn mm_to_iu(mm: f64) -> i32 {
    PCB_IU_SCALE.mm_to_iu(mm)
}

/// The default routed track width (0.25 mm) used when neither an explicit
/// `--width` nor a net-class `track_width` applies. Mirrors the historic
/// `route`/`autoroute`/`route-net` default.
pub(crate) const DEFAULT_WIDTH_IU: i32 = 250_000;

// ---------------------------------------------------------------------------
// Track helpers (for length/segment/via accounting and net-based ripping).
// ---------------------------------------------------------------------------

pub(crate) fn track_net(t: &TrackItem) -> i32 {
    match t {
        TrackItem::Track(x) => x.connected.net_code,
        TrackItem::Arc(x) => x.track.connected.net_code,
        TrackItem::Via(x) => x.track.connected.net_code,
    }
}

/// Set a track item's net code (the setter mirroring `track_net`). `merge` uses
/// it to re-key a cloned add-track onto the base board's code for its net NAME.
pub(crate) fn set_track_net(t: &mut TrackItem, code: i32) {
    match t {
        TrackItem::Track(x) => x.connected.net_code = code,
        TrackItem::Arc(x) => x.track.connected.net_code = code,
        TrackItem::Via(x) => x.track.connected.net_code = code,
    }
}

fn track_uuid(t: &TrackItem) -> String {
    match t {
        TrackItem::Track(x) => x.item.uuid.as_string(),
        TrackItem::Arc(x) => x.track.item.uuid.as_string(),
        TrackItem::Via(x) => x.track.item.uuid.as_string(),
    }
}

/// Copper length (mm) of a single track item (vias contribute 0). The canonical
/// per-item length — `status` and `score` sum THIS, so they never disagree about
/// a board's track length (status previously ignored arcs). [review C2]
pub(crate) fn track_len_mm(t: &TrackItem) -> f64 {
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

/// Map a board copper-layer NAME (F.Cu, B.Cu, In1.Cu, …) to its PNS layer index
/// via the real ported `pns_layer_from_board_layer`. F.Cu→0, B.Cu→ccount-1,
/// In{n}.Cu→n. Rejects a non-copper name or a copper layer not enabled on a
/// board with this `copper_layer_count` (e.g. In1.Cu on a 2-layer board), so we
/// never silently route on a layer the board does not have.
fn pns_layer_for(name: &str, copper_layer_count: i32) -> i32 {
    let layer = kicad_pcb::lset::Lset::name_to_layer(name)
        .filter(|l| l.is_copper())
        .unwrap_or_else(|| die(&format!("--layer {name} is not a copper layer")));
    let pns = pns_layer_from_board_layer(layer as i32, copper_layer_count);
    if pns < 0 || pns >= copper_layer_count {
        die(&format!(
            "--layer {name} is not enabled on this {copper_layer_count}-layer board"
        ));
    }
    pns
}

// ---------------------------------------------------------------------------
// Net classes (project-scoped). The router must honor a routed net's class both
// for CLEARANCE (the DRC-backed resolver shoves to keep it — bound by threading
// the project JSON into `prepare_drc`, whose snapshot the PNS records backfill
// reads) and for WIDTH (the committed copper width comes from `SizesSettings`,
// not the resolver — so we resolve the class `track_width` here and stamp it).
// ---------------------------------------------------------------------------

/// `prepare_drc` over the board with the board's sibling-project net classes
/// (and any project design-rule overrides) applied. `project` is the parsed
/// `.kicad_pro` (or `None`, the board-default behavior). The PNS clearance
/// resolver reads its per-class rules from this prepared snapshot via the
/// `build_from_board` netclass backfill, so class clearances genuinely bind in
/// the router.
fn prepare_drc_with_project(
    board: &Board,
    project: Option<&Value>,
) -> kicad_drc::board_adapter::PreparedDrc {
    prepare_drc(board, project, None, false)
        .unwrap_or_else(|e| die(&format!("prepare_drc: {e:?}")))
}

/// The class width/via geometry (IU) effective for a board net code, resolved
/// from the project's `NET_SETTINGS` exactly as the DRC/clearance path does
/// (`resolve_netclasses`), so the laid WIDTH and the enforced CLEARANCE come
/// from the same class. Returns all-`None` when there is no project or the net
/// resolves to a class without an explicit value (the caller then keeps its CLI
/// default / the board `SizesSettings`).
#[derive(Default, Clone, Copy)]
pub(crate) struct ClassSizes {
    pub(crate) track_width: Option<i32>,
    pub(crate) via_diameter: Option<i32>,
    pub(crate) via_drill: Option<i32>,
}

fn class_sizes_for_net(board: &Board, project: Option<&Value>, net_code: i32) -> ClassSizes {
    let Some(doc) = project else {
        return ClassSizes::default();
    };
    let net_name = board
        .net_info
        .iter()
        .find(|n| n.net_code == net_code)
        .map(|n| n.net_name.clone())
        .unwrap_or_default();
    if net_name.is_empty() {
        return ClassSizes::default();
    }

    // Build NetSettings from the project doc (same path as kicad-drc::prepare_drc).
    let mut net_settings = kicad_settings::net_settings::NetSettings::new("net_settings");
    let mut parent = kicad_settings::json_settings::JsonSettings::new(
        "project",
        kicad_settings::SettingsLoc::Project,
        3,
    );
    parent.internals_mut().set_doc(doc.clone());
    net_settings.load_from_parent(&parent);

    let net_names: Vec<String> = board.net_info.iter().map(|n| n.net_name.clone()).collect();
    let resolved = resolve_netclasses(&net_settings, &net_names);

    let effective = resolved
        .by_net
        .get(&net_name)
        .cloned()
        .unwrap_or_else(|| "Default".to_string());
    match resolved.infos.iter().find(|i| i.name == effective) {
        Some(info) => ClassSizes {
            track_width: info.track_width,
            via_diameter: info.via_diameter,
            via_drill: info.via_drill,
        },
        None => ClassSizes::default(),
    }
}

/// Apply a net's class sizes onto `sizes`: the class `track_width` overrides the
/// width (so committed copper is the class width), and the class via geometry
/// overrides the via diameter/drill when present. Any field the class does not
/// set is left untouched (keeps the CLI/board value).
fn apply_class_sizes(sizes: &mut SizesSettings, cs: &ClassSizes) {
    if let Some(w) = cs.track_width {
        sizes.track_width = w;
    }
    if let Some(d) = cs.via_diameter {
        sizes.via_diameter = d;
    }
    if let Some(dr) = cs.via_drill {
        sizes.via_drill = dr;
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
pub(crate) fn snapshot(board_path: &str, cmd: &str) {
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
pub(crate) fn write_board(board: &Board, path: &str) {
    let text = save_board_to_string(board);
    std::fs::write(path, text).unwrap_or_else(|e| die(&format!("write {path}: {e}")));
}

// ---------------------------------------------------------------------------
// route
// ---------------------------------------------------------------------------

/// The TRUTHFUL outcome of a routing attempt. `route`/`autoroute` are driven by
/// LLM routing agents, so a bare `completed:true` after `commit_routing` (which
/// PNS returns even when it laid 0 mm or never actually joined the pads) misled
/// them badly. This enum is the honest signal: only `Connected` is a real
/// success (copper laid AND the two pads end up in the same connectivity
/// cluster); every other variant carries WHY it is not, so the agent can act.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RouteStatus {
    /// Copper was added AND the two pads are in the same connectivity cluster
    /// post-commit. The only real success.
    Connected,
    /// PNS `fix_route` returned false: no route found at all.
    NoPath,
    /// `fix_route` returned true but `account_additions` added 0 segments/vias —
    /// PNS "reached the target geometry" but laid nothing (a boxed-in pad).
    NoCopper,
    /// Copper was added but the pads are still in DIFFERENT clusters (e.g. a
    /// cross-layer route with no via, or a shove that broke an existing link).
    CommittedNotConnected,
}

impl RouteStatus {
    /// The stable lowercase token surfaced in JSON / human reports.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            RouteStatus::Connected => "connected",
            RouteStatus::NoPath => "no_path",
            RouteStatus::NoCopper => "no_copper",
            RouteStatus::CommittedNotConnected => "committed_not_connected",
        }
    }
}

/// Outcome of a routing attempt, JSON-serialized for the agent. Fields are
/// `pub(crate)` so sibling modules (e.g. `autoroute`) can read the per-route
/// counts + status off the `route_one` result.
pub(crate) struct RouteResult {
    /// The honest status. `completed` (below) is derived from this.
    pub(crate) status: RouteStatus,
    /// Real success: `status == Connected`. Kept under the historic name because
    /// downstream code + tests read it; it now means "the pads are actually
    /// joined", NOT "PNS returned from fix_route".
    pub(crate) completed: bool,
    /// Whether any copper (segment or via) was committed by this attempt.
    pub(crate) copper_added: bool,
    /// Whether the two pads are in the same connectivity cluster post-commit
    /// (== `status == Connected`).
    pub(crate) connected: bool,
    pub(crate) length_mm: f64,
    pub(crate) segments: usize,
    pub(crate) vias: usize,
    /// Count of synced (baseline) world items the router shoved aside, i.e.
    /// baseline items no longer present at the post-route world root.
    pub(crate) shoved: usize,
    /// A short, ACTIONABLE explanation matched to `status` (what the agent
    /// should try next). Empty only for a fresh `Connected`-via-`new` result
    /// before `with_reason` runs, which never escapes this module.
    pub(crate) reason: String,
}

impl RouteResult {
    /// Build a result from the honest status + counts, filling `completed`,
    /// `connected`, `copper_added` and the actionable `reason` consistently so
    /// no caller can set a misleading combination.
    fn new(
        status: RouteStatus,
        length_mm: f64,
        segments: usize,
        vias: usize,
        shoved: usize,
    ) -> RouteResult {
        let copper_added = segments > 0 || vias > 0;
        RouteResult {
            status,
            completed: status == RouteStatus::Connected,
            copper_added,
            connected: status == RouteStatus::Connected,
            length_mm,
            segments,
            vias,
            shoved,
            reason: reason_for(status, length_mm),
        }
    }

    /// A `no_path` route: PNS found no route, so nothing was committed.
    fn failed() -> RouteResult {
        RouteResult::new(RouteStatus::NoPath, 0.0, 0, 0, 0)
    }
}

/// The actionable explanation for a status — what the agent should try next.
/// Kept terse (one line) since it is surfaced verbatim in the human report and
/// the JSON `reason` field.
fn reason_for(status: RouteStatus, length_mm: f64) -> String {
    match status {
        RouteStatus::Connected => format!("routed {length_mm:.3} mm and the pads are connected"),
        RouteStatus::NoPath => "PNS found no route (target unreachable / too congested) — \
             try --suggest, rip a neighbouring net, or a different layer."
            .to_string(),
        RouteStatus::NoCopper => "PNS reached the target but laid 0 mm — the source/target pad is \
             boxed in by existing copper. Route from the less-congested pad, rip an adjacent net, \
             or open a corridor."
            .to_string(),
        RouteStatus::CommittedNotConnected => format!(
            "laid {length_mm:.3} mm but the pads are still electrically separate — likely a \
             missing via (pads on different copper layers) or a shove that broke an existing trace."
        ),
    }
}

/// Classify a committed route from what it actually achieved: copper-added (from
/// the additions tally) crossed with whether the two pads now share a
/// connectivity cluster. Called once per route after `commit_routing`, on the
/// final board, with connectivity built ONCE.
fn classify_committed(copper_added: bool, pads_connected: bool) -> RouteStatus {
    match (copper_added, pads_connected) {
        (_, true) => RouteStatus::Connected,
        (false, false) => RouteStatus::NoCopper,
        (true, false) => RouteStatus::CommittedNotConnected,
    }
}

/// Are the two pad refs in the same connectivity cluster on `board` right now?
/// Builds `ConnectivityData` ONCE (cheap for a single route) and asks whether
/// `to` is reachable from `from`. This is the SAME API the route tests use.
fn pads_connected(
    board: &Board,
    from: (usize, usize),
    to: (usize, usize),
) -> bool {
    use kicad_connectivity::{BoardItemRef, ConnectivityData};
    let mut data = ConnectivityData::build(board);
    data.connected_items(BoardItemRef::Pad(from.0, from.1), 0)
        .contains(&BoardItemRef::Pad(to.0, to.1))
}

/// Run a single route from `from` (refdes,pin) to `to` (refdes,pin), through
/// optional waypoints (mm), on `layer_name`. Returns the diff counts; on
/// success `board` carries the committed copper (caller persists).
///
/// `width_iu` is the explicit `--width` (IU) when the caller passed one; `None`
/// means "use the routed net's class width if it has one, else the board/CLI
/// default". `project` is the parsed sibling `.kicad_pro` (net classes); it is
/// threaded into `prepare_drc` so the router's clearance resolver shoves to keep
/// the routed net's CLASS clearance (the netclass backfill in `build_from_board`
/// reads the prepared snapshot), and it supplies the class WIDTH stamped onto
/// `SizesSettings` below.
fn run_route(
    board: &mut Board,
    from: (&str, &str),
    to: (&str, &str),
    layer_name: &str,
    width_iu: Option<i32>,
    waypoints_mm: &[(f64, f64)],
    project: Option<&Value>,
) -> RouteResult {
    let prepared = prepare_drc_with_project(board, project);
    let (bw, iface) = build_from_board(board, prepared);
    let ccount = bw.copper_layer_count;
    let pns_layer = pns_layer_for(layer_name, ccount);

    let (from_id, from_anchor) = pad_id_anchor(board, &bw, from.0, from.1);
    let (to_id, to_anchor) = pad_id_anchor(board, &bw, to.0, to.1);
    let uuid_map = bw.uuid_to_item.clone();

    // The routed net's class sizes (width + via geometry). Explicit `--width`
    // always wins; otherwise the class width (if any) is the default.
    let net_code = from_pad_net(board, from);
    let class = class_sizes_for_net(board, project, net_code);
    let mut sizes = import_sizes(board);
    apply_class_sizes(&mut sizes, &class);
    if let Some(w) = width_iu {
        sizes.track_width = w;
    } else if class.track_width.is_none() {
        sizes.track_width = DEFAULT_WIDTH_IU;
    }
    let mut router = make_router(bw, iface, &sizes);
    install_placer(&mut router, &sizes, ccount);
    // Baseline: world items at the root BEFORE routing (the diff anchor for
    // commit_routing and the `shoved` count).
    let baseline: Vec<ItemId> = {
        let w = router.world();
        w.index_items(w.root())
    };

    // `start_routing`'s layer arg is ignored by the placer (the stage takes its
    // layer from the placer's `current_layer`, which a fresh placer sets to 0 =
    // F.Cu). Set the active routing layer explicitly so an inner-layer route
    // (`--layer In1.Cu`) actually lands on In1.Cu. For F.Cu this is pns_layer=0,
    // i.e. a no-op against the placer default — so 2-layer F.Cu routing is
    // unchanged (B3). (The cross-layer path already does this per segment.)
    router.switch_layer(pns_layer);
    if !router.start_routing(from_anchor, Some(from_id), pns_layer) {
        return RouteResult::failed();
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
        return RouteResult::failed();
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

    commit_routing(board, router.world(), &baseline, &uuid_map, ccount);

    let (length_mm, segments, vias) = account_additions(board, &before_uuids);
    // The HONEST outcome: PNS returned from fix_route, but did it actually lay
    // copper, and are the two pads now in the same cluster? Resolve the pad
    // indices on the (committed) board and build connectivity ONCE.
    let copper_added = segments > 0 || vias > 0;
    let from_ix = find_pad(board, from.0, from.1)
        .unwrap_or_else(|| die(&format!("no pad {}.{}", from.0, from.1)));
    let to_ix = find_pad(board, to.0, to.1)
        .unwrap_or_else(|| die(&format!("no pad {}.{}", to.0, to.1)));
    let status = classify_committed(copper_added, pads_connected(board, from_ix, to_ix));
    RouteResult::new(status, length_mm, segments, vias, shoved)
}

/// `commit_routing` materializes new vias as `PcbVia::default()` — through
/// type, but with an *undefined* drill and a zero diameter (the PNS via's
/// size never makes the trip). For a cross-layer route the via has to be a
/// real, DRC-legal hole, so we stamp the chosen diameter/drill/span onto every
/// via the commit just added (identified as the board vias not present
/// `before`). Through vias span F.Cu → B.Cu, which connects ANY two copper
/// layers (a through via crosses the whole stack), so this F.Cu→B.Cu span is
/// correct for a 4-layer board as well as a 2-layer one — inner-layer routing
/// (In1.Cu/In2.Cu) is reachable via through vias with no change here. (B3 MVP:
/// blind/buried vias would only be needed to AVOID spanning the full stack; not
/// required to route inner layers, so they are a documented follow-up.)
fn finalize_added_vias(
    board: &mut Board,
    before_uuids: &std::collections::HashSet<String>,
    diameter: i32,
    drill: i32,
) {
    for t in board.tracks.iter_mut() {
        let TrackItem::Via(via) = t else { continue };
        if before_uuids.contains(&via.track.item.uuid.as_string()) {
            continue;
        }
        via.via_type = kicad_pcb::pcb_track::ViaType::Through;
        via.padstack.drill.start = Some(PcbLayerId::FCu);
        via.padstack.drill.end = Some(PcbLayerId::BCu);
        via.padstack.drill.size = Vector2I::new(drill, drill);
        via.track.width = diameter;
        // The via diameter for the saved `(size ...)` comes from the padstack
        // copper-layer shape size, read via `PcbVia::width(layer)`.
        via.padstack.copper_layer_mut(PcbLayerId::FCu).shape.size = Vector2I::new(diameter, diameter);
    }
}

/// Tally the new copper (segments + length + vias) the route added to the
/// board, by diffing against the track uuids present `before`.
fn account_additions(
    board: &Board,
    before_uuids: &std::collections::HashSet<String>,
) -> (f64, usize, usize) {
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
    (length_mm, segments, vias)
}

/// Route a CROSS-LAYER connection (the `from` pad on one outer copper layer,
/// the `to` pad on the other) by dropping a through via.
///
/// PNS's `LINE_PLACER` does not auto-switch the active layer after a via the
/// way KiCad's GUI tool does (its `set_layer` is gated on the idle state), so
/// we drive the two layer segments as two consecutive fixed routes joined by a
/// via we plant into the shared world:
///
///   1. route `from` → via point on the source layer (net taken from `from`),
///   2. add a through via at the via point (same net) into the world root,
///   3. route via point → `to` on the target layer (net taken from the via).
///
/// A single `commit_routing` at the end diffs the whole post-route world
/// against the pre-route baseline, so both segments and the via land on the
/// board together. The via point defaults to a short hop off the target pad
/// (toward the source) to avoid dropping a hole directly in the SMD pad;
/// `--via-at` overrides it.
#[allow(clippy::too_many_arguments)]
fn run_route_cross_layer(
    board: &mut Board,
    from: (&str, &str),
    to: (&str, &str),
    from_layer: &str,
    to_layer: &str,
    width_iu: Option<i32>,
    via_at_mm: Option<(f64, f64)>,
    waypoints_mm: &[(f64, f64)],
    project: Option<&Value>,
) -> RouteResult {
    let prepared = prepare_drc_with_project(board, project);
    let (bw, iface) = build_from_board(board, prepared);
    let ccount = bw.copper_layer_count;
    let from_pns = pns_layer_for(from_layer, ccount);
    let to_pns = pns_layer_for(to_layer, ccount);

    let (from_id, from_anchor) = pad_id_anchor(board, &bw, from.0, from.1);
    let (to_id, to_anchor) = pad_id_anchor(board, &bw, to.0, to.1);
    let uuid_map = bw.uuid_to_item.clone();

    // Via location: explicit `--via-at`, else a short hop off the target pad
    // toward the source (keeps the hole out of the SMD pad copper).
    let via_pt = match via_at_mm {
        Some((x, y)) => Vector2I::new(mm_to_iu(x), mm_to_iu(y)),
        None => via_near_target(from_anchor, to_anchor),
    };

    // The routed net's class sizes: class width + via geometry (explicit
    // `--width` wins for width; the class via diameter/drill apply to the
    // bridging through via).
    let net_code = from_pad_net(board, from);
    let class = class_sizes_for_net(board, project, net_code);
    let mut sizes = import_sizes(board);
    apply_class_sizes(&mut sizes, &class);
    if let Some(w) = width_iu {
        sizes.track_width = w;
    } else if class.track_width.is_none() {
        sizes.track_width = DEFAULT_WIDTH_IU;
    }
    let via_diameter = sizes.via_diameter;
    let via_drill = sizes.via_drill;

    let mut router = make_router(bw, iface, &sizes);
    let baseline: Vec<ItemId> = {
        let w = router.world();
        w.index_items(w.root())
    };

    // --- segment 1: from pad -> via point, on the source layer --------------
    install_placer(&mut router, &sizes, ccount);
    // `start_routing`'s layer arg is ignored by the placer; set the active
    // routing layer explicitly (the fresh placer is idle, so this takes).
    router.switch_layer(from_pns);
    if !router.start_routing(from_anchor, Some(from_id), from_pns) {
        return RouteResult::failed();
    }
    for &(x, y) in waypoints_mm {
        let wp = Vector2I::new(mm_to_iu(x), mm_to_iu(y));
        router.r#move(wp, None);
        router.fix_route(wp, None, false, false);
    }
    router.r#move(via_pt, None);
    if !router.fix_route(via_pt, None, true, true) {
        return RouteResult::failed();
    }

    // --- the bridging through via at the via point (carried on the net) ------
    let (ff, fp) = find_pad(board, from.0, from.1)
        .unwrap_or_else(|| die(&format!("no pad {}.{}", from.0, from.1)));
    let net = board.footprints[ff].pads[fp].connected.net_code;
    let via_id = {
        let mut via = make_via(router.interface(), &sizes, via_pt);
        // PNS net handles encode `board_net_code + 1` (NetHandle(0) is the
        // orphan/unconnected sentinel). Set the via's handle so it commits back
        // to the right board net AND so segment 2 — which inherits its net from
        // this via as its start item — routes on the connection's net.
        via.base.net = Some(NetHandle((net as u64) + 1));
        let root = router.world().root();
        router.world_mut().add_via(root, via)
    };

    // --- segment 2: via point -> to pad, on the target layer ----------------
    install_placer(&mut router, &sizes, ccount);
    // Switch the active layer to the target side BEFORE starting (the placer's
    // layer is otherwise sticky at F.Cu and segment 2 would land on F.Cu,
    // leaving the B.Cu pad unconnected).
    router.switch_layer(to_pns);
    if !router.start_routing(via_pt, Some(via_id), to_pns) {
        return RouteResult::failed();
    }
    router.r#move(to_anchor, Some(to_id));
    if !router.fix_route(to_anchor, Some(to_id), true, true) {
        return RouteResult::failed();
    }

    let shoved = {
        let w = router.world();
        let now: std::collections::HashSet<ItemId> =
            w.index_items(w.root()).into_iter().collect();
        baseline.iter().filter(|id| !now.contains(id)).count()
    };

    let before_uuids: std::collections::HashSet<String> =
        board.tracks.iter().map(track_uuid).collect();

    commit_routing(board, router.world(), &baseline, &uuid_map, ccount);
    finalize_added_vias(board, &before_uuids, via_diameter, via_drill);

    // NOTE: `route` lays copper ONLY — it does NOT mutate zones. The new via +
    // target-layer copper land inside the board's (now stale) copper pours, so
    // they read as zone-clearance violations until the pours are refilled. The
    // explicit `fill` command is the refill step (`fill::refill_zones`); this
    // keeps the same-layer and cross-layer paths consistent (neither touches
    // zones). Run `pcbr fill` after a cross-layer route to clear the pours.

    let (length_mm, segments, vias) = account_additions(board, &before_uuids);
    // Honest outcome (same as the same-layer path): copper-added crossed with
    // whether the pads now share a cluster. A cross-layer route that laid both
    // segments but no working via reads as `committed_not_connected`.
    let copper_added = segments > 0 || vias > 0;
    let from_ix = find_pad(board, from.0, from.1)
        .unwrap_or_else(|| die(&format!("no pad {}.{}", from.0, from.1)));
    let to_ix = find_pad(board, to.0, to.1)
        .unwrap_or_else(|| die(&format!("no pad {}.{}", to.0, to.1)));
    let status = classify_committed(copper_added, pads_connected(board, from_ix, to_ix));
    RouteResult::new(status, length_mm, segments, vias, shoved)
}

/// Route a connection whose BOTH pads sit on the same OUTER copper layer
/// (typically two F.Cu SMD pads) by DIPPING onto an inner layer: drop a through
/// via off each pad, route the bulk of the connection on the requested inner
/// layer (In1.Cu/In2.Cu), and come back up. This is what lets a congested board
/// use the layers it paid for — the PNS line placer will not move an SMD→SMD net
/// onto an inner layer by itself, so we stage it as THREE fixed routes joined by
/// TWO through vias, exactly like `run_route_cross_layer` but with an inner
/// middle leg:
///
///   1. `from` pad → via1 (a short hop off `from`) on the outer layer,
///   2. via1 → via2 on the INNER layer (the long leg; `--waypoints` apply here),
///   3. via2 → `to` pad on the outer layer.
///
/// Both vias are through vias spanning the whole stack, so connectivity chains
/// outer-pad → via → inner-trace → via → outer-pad. A single `commit_routing`
/// lands all three legs + both vias together; run `pcbr fill` to refill pours.
#[allow(clippy::too_many_arguments)]
fn run_route_via_inner(
    board: &mut Board,
    from: (&str, &str),
    to: (&str, &str),
    outer_layer: &str,
    inner_layer: &str,
    width_iu: Option<i32>,
    waypoints_mm: &[(f64, f64)],
    project: Option<&Value>,
) -> RouteResult {
    let prepared = prepare_drc_with_project(board, project);
    let (bw, iface) = build_from_board(board, prepared);
    let ccount = bw.copper_layer_count;
    let outer_pns = pns_layer_for(outer_layer, ccount);
    let inner_pns = pns_layer_for(inner_layer, ccount);

    let (from_id, from_anchor) = pad_id_anchor(board, &bw, from.0, from.1);
    let (to_id, to_anchor) = pad_id_anchor(board, &bw, to.0, to.1);
    let uuid_map = bw.uuid_to_item.clone();

    // A via just off each pad (toward the other), so the holes sit beside the SMD
    // pads, not in them; the inner leg runs between the two vias.
    // `via_near_target(a, b)` hops off `a` toward `b`.
    let via1_pt = via_near_target(from_anchor, to_anchor); // beside `from`, toward `to`
    let via2_pt = via_near_target(to_anchor, from_anchor); // beside `to`,   toward `from`

    // The routed net's class sizes (width + via geometry); explicit `--width` wins.
    let net_code = from_pad_net(board, from);
    let class = class_sizes_for_net(board, project, net_code);
    let mut sizes = import_sizes(board);
    apply_class_sizes(&mut sizes, &class);
    if let Some(w) = width_iu {
        sizes.track_width = w;
    } else if class.track_width.is_none() {
        sizes.track_width = DEFAULT_WIDTH_IU;
    }
    let via_diameter = sizes.via_diameter;
    let via_drill = sizes.via_drill;

    let mut router = make_router(bw, iface, &sizes);
    let baseline: Vec<ItemId> = {
        let w = router.world();
        w.index_items(w.root())
    };

    let (ff, fp) = find_pad(board, from.0, from.1)
        .unwrap_or_else(|| die(&format!("no pad {}.{}", from.0, from.1)));
    let net = board.footprints[ff].pads[fp].connected.net_code;
    // PNS net handles encode `board_net_code + 1` (NetHandle(0) is the orphan
    // sentinel); set it on each planted via so the via commits to the right net
    // AND so the leg starting from it inherits the connection's net.
    let net_handle = NetHandle((net as u64) + 1);

    // --- leg 1: from pad -> via1, on the outer layer ------------------------
    install_placer(&mut router, &sizes, ccount);
    router.switch_layer(outer_pns);
    if !router.start_routing(from_anchor, Some(from_id), outer_pns) {
        return RouteResult::failed();
    }
    router.r#move(via1_pt, None);
    if !router.fix_route(via1_pt, None, true, true) {
        return RouteResult::failed();
    }
    let via1_id = {
        let mut via = make_via(router.interface(), &sizes, via1_pt);
        via.base.net = Some(net_handle);
        let root = router.world().root();
        router.world_mut().add_via(root, via)
    };

    // --- leg 2: via1 -> via2, on the INNER layer (the decongesting leg) ------
    install_placer(&mut router, &sizes, ccount);
    router.switch_layer(inner_pns);
    if !router.start_routing(via1_pt, Some(via1_id), inner_pns) {
        return RouteResult::failed();
    }
    for &(x, y) in waypoints_mm {
        let wp = Vector2I::new(mm_to_iu(x), mm_to_iu(y));
        router.r#move(wp, None);
        router.fix_route(wp, None, false, false);
    }
    router.r#move(via2_pt, None);
    if !router.fix_route(via2_pt, None, true, true) {
        return RouteResult::failed();
    }
    let via2_id = {
        let mut via = make_via(router.interface(), &sizes, via2_pt);
        via.base.net = Some(net_handle);
        let root = router.world().root();
        router.world_mut().add_via(root, via)
    };

    // --- leg 3: via2 -> to pad, on the outer layer --------------------------
    install_placer(&mut router, &sizes, ccount);
    router.switch_layer(outer_pns);
    if !router.start_routing(via2_pt, Some(via2_id), outer_pns) {
        return RouteResult::failed();
    }
    router.r#move(to_anchor, Some(to_id));
    if !router.fix_route(to_anchor, Some(to_id), true, true) {
        return RouteResult::failed();
    }

    let shoved = {
        let w = router.world();
        let now: std::collections::HashSet<ItemId> =
            w.index_items(w.root()).into_iter().collect();
        baseline.iter().filter(|id| !now.contains(id)).count()
    };

    let before_uuids: std::collections::HashSet<String> =
        board.tracks.iter().map(track_uuid).collect();
    commit_routing(board, router.world(), &baseline, &uuid_map, ccount);
    finalize_added_vias(board, &before_uuids, via_diameter, via_drill);

    let (length_mm, segments, vias) = account_additions(board, &before_uuids);
    let copper_added = segments > 0 || vias > 0;
    let from_ix = find_pad(board, from.0, from.1)
        .unwrap_or_else(|| die(&format!("no pad {}.{}", from.0, from.1)));
    let to_ix = find_pad(board, to.0, to.1)
        .unwrap_or_else(|| die(&format!("no pad {}.{}", to.0, to.1)));
    let status = classify_committed(copper_added, pads_connected(board, from_ix, to_ix));
    RouteResult::new(status, length_mm, segments, vias, shoved)
}

/// Default via location for a cross-layer route: a short hop (~1 mm, but no
/// more than half the span) off the target pad back toward the source, so the
/// hole sits next to the SMD pad rather than inside it.
fn via_near_target(from: Vector2I, to: Vector2I) -> Vector2I {
    let dx = (from.x - to.x) as f64;
    let dy = (from.y - to.y) as f64;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1.0 {
        return to;
    }
    let hop = mm_to_iu(1.0).min((len * 0.5) as i32) as f64;
    let ux = dx / len;
    let uy = dy / len;
    Vector2I::new(to.x + (ux * hop) as i32, to.y + (uy * hop) as i32)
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

/// Which copper layer should we route a given pad on, preferring `wanted` if
/// the pad exposes it (and that layer is enabled on the board). Searches ALL
/// enabled copper layers — F.Cu, B.Cu and any inner In{n}.Cu — so an inner-only
/// pad on a 4-layer board is reachable. Returns the layer NAME, or `None` if the
/// pad is on no enabled copper layer at all.
///
/// Preference order: `wanted` if exposed; else F.Cu, then B.Cu, then the first
/// enabled inner copper layer the pad is on. On a 2-layer board only F.Cu/B.Cu
/// can be enabled, so this reduces to the historic F.Cu/B.Cu behaviour exactly.
fn pad_outer_layer(board: &Board, p: (&str, &str), wanted: &str) -> Option<String> {
    let (f, pi) = find_pad(board, p.0, p.1)
        .unwrap_or_else(|| die(&format!("no pad {}.{}", p.0, p.1)));
    let ls = &board.footprints[f].pads[pi].padstack.layer_set;
    // The board's enabled copper stack, front-to-back (F.Cu, In1.Cu, …, B.Cu).
    let enabled = board.enabled_layers();
    let on = |layer: PcbLayerId| enabled.test(layer) && ls.test(layer);

    // 1) the requested layer, if the pad exposes it and it's enabled.
    if let Some(w) = kicad_pcb::lset::Lset::name_to_layer(wanted).filter(|l| l.is_copper()) {
        if on(w) {
            return Some(kicad_pcb::lset::Lset::name(w));
        }
    }
    // 2) prefer the outer layers (F.Cu then B.Cu) — the 2-layer behaviour.
    if on(PcbLayerId::FCu) {
        return Some("F.Cu".to_string());
    }
    if on(PcbLayerId::BCu) {
        return Some("B.Cu".to_string());
    }
    // 3) any enabled inner copper layer the pad is on (4-layer inner-only pads).
    enabled
        .cu_stack()
        .into_iter()
        .find(|&l| on(l))
        .map(kicad_pcb::lset::Lset::name)
}

/// Route ONE connection on an in-memory board (no I/O). Resolves each pad's
/// outer layer (preferring `layer_name`), dispatches same-layer vs cross-layer
/// (via), and returns the result plus a human report-layer string
/// ("F.Cu" or "F.Cu->B.Cu"). On success `board` carries the committed copper.
///
/// `width_iu` is the explicit `--width` (IU) or `None` ("use class / default");
/// `project` is the parsed sibling `.kicad_pro` so the routed net's CLASS
/// clearance binds (shove) and its class width is laid.
#[allow(clippy::too_many_arguments)]
pub(crate) fn route_one(
    board: &mut Board,
    from: (&str, &str),
    to: (&str, &str),
    layer_name: &str,
    width_iu: Option<i32>,
    waypoints_mm: &[(f64, f64)],
    via_at_mm: Option<(f64, f64)>,
    project: Option<&Value>,
) -> (RouteResult, String) {
    // Resolve each pad to the outer copper layer we'll route it on. `layer_name`
    // is the preferred side; a pad that doesn't expose it falls back to the
    // side it IS on (which is what triggers a cross-layer route + via).
    let from_layer = pad_outer_layer(board, from, layer_name).unwrap_or_else(|| {
        die(&format!(
            "pad {}.{} is on no enabled copper layer; cannot route it",
            from.0, from.1
        ))
    });
    let to_layer = pad_outer_layer(board, to, layer_name).unwrap_or_else(|| {
        die(&format!(
            "pad {}.{} is on no enabled copper layer; cannot route it",
            to.0, to.1
        ))
    });

    let cross_layer = from_layer != to_layer;
    // Inner-dip: both pads sit on the SAME outer layer, but the agent asked to
    // route on an INNER layer (which neither SMD pad exposes, so `pad_outer_layer`
    // fell back to the outer side). Dip onto the inner layer with two through
    // vias instead of mazing on the congested outer layer — the PNS placer won't
    // move an SMD→SMD net onto an inner layer on its own.
    let wants_inner = kicad_pcb::lset::Lset::name_to_layer(layer_name)
        .map(|l| l.is_copper() && l != PcbLayerId::FCu && l != PcbLayerId::BCu)
        .unwrap_or(false);
    let inner_dip = !cross_layer && wants_inner && from_layer != layer_name;

    let result = if inner_dip {
        // Same outer pads, inner middle leg: F.Cu → via → In{n}.Cu → via → F.Cu.
        run_route_via_inner(
            board, from, to, &from_layer, layer_name, width_iu, waypoints_mm, project,
        )
    } else if cross_layer {
        // Cross-layer: route both sides and drop a through via to bridge them.
        run_route_cross_layer(
            board, from, to, &from_layer, &to_layer, width_iu, via_at_mm, waypoints_mm, project,
        )
    } else {
        // Same-layer: the original single-layer path, unchanged. (`from_layer`
        // == `to_layer`; both pads expose it.)
        run_route(board, from, to, &from_layer, width_iu, waypoints_mm, project)
    };

    let report_layer = if inner_dip {
        format!("{from_layer}->{layer_name}->{from_layer}")
    } else if cross_layer {
        format!("{from_layer}->{to_layer}")
    } else {
        from_layer.to_string()
    };

    (result, report_layer)
}

#[allow(clippy::too_many_arguments)]
pub fn route(
    board_path: &str,
    from_spec: &str,
    to_spec: &str,
    layer: Option<&str>,
    width_mm: Option<f64>,
    waypoints: Option<&str>,
    via_at: Option<&str>,
    dry_run: bool,
    out: Option<&str>,
    as_json: bool,
    suggest: bool,
) {
    let from = split_ref_pin(from_spec)
        .unwrap_or_else(|| die(&format!("bad --from ref.pin: {from_spec}")));
    let to =
        split_ref_pin(to_spec).unwrap_or_else(|| die(&format!("bad --to ref.pin: {to_spec}")));
    let layer_name = layer.unwrap_or("F.Cu");
    // An explicit `--width` wins; `None` lets the routed net's class width (or
    // the 0.25 mm default) apply inside `route_one`.
    let width_iu = width_mm.map(mm_to_iu);
    let explicit_wps = waypoints.map(parse_waypoints).unwrap_or_default();
    let via_at_mm = via_at.map(parse_via_at);

    let mut board = load(board_path);
    // Net classes are project-scoped — load the sibling `.kicad_pro` so the
    // routed net's class clearance (shove) and width bind.
    let project = crate::netclass::load_sibling_project(board_path);

    // `--suggest`: run the cheap grid A* to propose waypoints. We always compute
    // (and report) the suggestion when asked, but explicit `--waypoints` win for
    // the actual route — the suggestion is then printed only for comparison. The
    // obstacle map needs the connection's net (the from-pad's), so foreign
    // copper blocks while our own net does not.
    let suggested: Vec<(f64, f64)> = if suggest {
        // The hint is single-layer; steer on the from-pad's routing layer.
        let from_layer =
            pad_outer_layer(&board, from, layer_name).unwrap_or_else(|| layer_name.to_string());
        let net_code = from_pad_net(&board, from);
        suggest::suggest_waypoints(&board, from, to, &from_layer, net_code)
    } else {
        Vec::new()
    };

    // The route uses explicit waypoints if given, else the suggested ones.
    let wps: Vec<(f64, f64)> = if !explicit_wps.is_empty() {
        explicit_wps.clone()
    } else {
        suggested.clone()
    };

    let (result, report_layer) = route_one(
        &mut board,
        from,
        to,
        layer_name,
        width_iu,
        &wps,
        via_at_mm,
        project.as_ref(),
    );

    if !result.completed {
        // Do not write anything; report and exit non-zero.
        report_route(&result, &report_layer, dry_run, as_json, suggest, &suggested);
        std::process::exit(1);
    }

    // When `--suggest` is on and `--out` names an IMAGE (.png/.svg), `--out` is
    // the overlay-image destination, NOT a board file. The routed board then
    // persists in-place (snapshot board_path). Otherwise `--out` is the usual
    // board destination.
    let img_out = suggest
        && out
            .map(|p| p.ends_with(".png") || p.ends_with(".svg"))
            .unwrap_or(false);

    if !dry_run {
        // Persist. In-place writes (or an image `--out`) snapshot first; a board
        // `--out` writes a fresh file (no snapshot of a possibly-absent target).
        let dest = if img_out { board_path } else { out.unwrap_or(board_path) };
        if out.is_none() || img_out {
            snapshot(board_path, "route");
        }
        write_board(&board, dest);
    }

    // `--suggest --out FILE.png|svg`: render the board with the proposed
    // corridor overlaid to the image, so the suggestion is eyeballable.
    if img_out {
        render_suggestion(&board, &suggested, out.unwrap());
    }

    report_route(&result, &report_layer, dry_run, as_json, suggest, &suggested);
}

/// The from-pad's board net code (the connection's net), for the suggest
/// obstacle map. Resolved via `find_pad` on the loaded board.
fn from_pad_net(board: &Board, from: (&str, &str)) -> i32 {
    let (f, p) = find_pad(board, from.0, from.1)
        .unwrap_or_else(|| die(&format!("no pad {}.{}", from.0, from.1)));
    board.footprints[f].pads[p].connected.net_code
}

/// Render the board with the suggested waypoint corridor overlaid to `path`
/// (.png via cairosvg, or .svg). Reuses the shared `crate::write_render` SVG→PNG
/// path. Best-effort: the overlay is a visual aid, so a render hiccup must not
/// fail the (already-committed) route.
fn render_suggestion(board: &Board, waypoints: &[(f64, f64)], path: &str) {
    let opts = crate::render::RenderOpts {
        ratsnest: true,
        waypoints: waypoints.to_vec(),
        ..Default::default()
    };
    let svg = crate::render::render_svg(board, &opts);
    crate::write_render(&svg, path);
}

/// `--via-at "x,y"` → (x, y) in mm.
fn parse_via_at(s: &str) -> (f64, f64) {
    let (x, y) = s
        .split_once(',')
        .unwrap_or_else(|| die(&format!("bad --via-at '{s}' (want x,y in mm)")));
    let x = x
        .trim()
        .parse::<f64>()
        .unwrap_or_else(|_| die(&format!("bad --via-at x in '{s}'")));
    let y = y
        .trim()
        .parse::<f64>()
        .unwrap_or_else(|_| die(&format!("bad --via-at y in '{s}'")));
    (x, y)
}

fn report_route(
    r: &RouteResult,
    layer: &str,
    dry_run: bool,
    as_json: bool,
    suggest: bool,
    suggested: &[(f64, f64)],
) {
    if as_json {
        let mut doc = json!({
            // `status` is the headline truth; `completed`/`connected`/
            // `copper_added` + `reason` make it actionable. `completed` is kept
            // for back-compat (== status connected).
            "status": r.status.as_str(),
            "completed": r.completed,
            "connected": r.connected,
            "copper_added": r.copper_added,
            "reason": r.reason,
            "length_mm": r.length_mm,
            "segments": r.segments,
            "vias": r.vias,
            "shoved": r.shoved,
            "layer": layer,
            "dry_run": dry_run,
        });
        if suggest {
            // The proposed corridor (empty ⇒ a direct route was suggested).
            doc["suggested_waypoints"] = Value::Array(
                suggested
                    .iter()
                    .map(|&(x, y)| json!([x, y]))
                    .collect(),
            );
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        if suggest {
            report_suggestion(suggested);
        }
        if r.connected {
            println!(
                "route: CONNECTED{} — {:.3} mm, {} seg, {} via, {} shoved (layer {layer})",
                if dry_run { " [dry-run]" } else { "" },
                r.length_mm,
                r.segments,
                r.vias,
                r.shoved,
            );
        } else {
            // Honest failure: state the status + the actionable reason, plus the
            // copper actually laid (so an agent sees a `committed_not_connected`
            // route DID lay metal but did not join the pads).
            println!(
                "route: {} — {} ({:.3} mm, {} seg, {} via laid, not persisted; layer {layer})",
                r.status.as_str().to_uppercase(),
                r.reason,
                r.length_mm,
                r.segments,
                r.vias,
            );
        }
    }
}

/// Print the suggested-waypoint line for the human report: the corridor, or a
/// note that a direct route needs no detour.
fn report_suggestion(suggested: &[(f64, f64)]) {
    if suggested.is_empty() {
        println!("suggest: no detour needed (direct)");
    } else {
        let pts: Vec<String> = suggested
            .iter()
            .map(|(x, y)| format!("({x:.3},{y:.3})"))
            .collect();
        println!(
            "suggest: {} waypoints: {}",
            suggested.len(),
            pts.join("; ")
        );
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

    // ---- B2: net-class width + clearance binding in the router ----

    fn power_route_board() -> Board {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/power_route.kicad_pcb");
        let bytes = std::fs::read(path).expect("power_route fixture");
        kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&bytes, path)
            .expect("parse power_route")
    }

    /// A project JSON with a Power class (width 0.4 mm, clearance 0.3 mm)
    /// assigned to net PWR, built via the same `NetSettings` serializer the
    /// `netclass` command writes. SIG is left on the default class.
    fn power_project() -> Value {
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
            m.entry("PWR".to_string()).or_default().insert("Power".to_string());
        });
        ns.save_to_parent(&mut parent, true);
        serde_json::from_str(&parent.save_to_string(true).unwrap()).unwrap()
    }

    /// The widths (IU) of every routed `Track` on a given net code.
    fn track_widths_on_net(board: &Board, net: i32) -> Vec<i32> {
        board
            .tracks
            .iter()
            .filter_map(|t| match t {
                TrackItem::Track(x) if x.connected.net_code == net => Some(x.width),
                _ => None,
            })
            .collect()
    }

    /// B2 width binding: routing the PWR net with its Power class (track_width
    /// 0.4 mm) and NO explicit `--width` lays 0.4 mm copper — the class width is
    /// committed, not the 0.25 mm CLI default. A default-class control (SIG)
    /// routed on the SAME board (same project) lays the project's Default-class
    /// width (0.2 mm), proving the binding is per-net.
    #[test]
    fn netclass_width_binds_in_router() {
        let mut board = power_route_board();
        let project = power_project();

        // PWR net code is 1, SIG is 2 (per the fixture net table).
        let pwr = board.net_info.iter().find(|n| n.net_name == "PWR").unwrap().net_code;
        let sig = board.net_info.iter().find(|n| n.net_name == "SIG").unwrap().net_code;

        // Route PWR with no explicit width → class width (0.4 mm) applies.
        let r = run_route(&mut board, ("P1", "1"), ("P2", "1"), "F.Cu", None, &[], Some(&project));
        assert!(r.completed, "PWR route must complete");
        let pwr_widths = track_widths_on_net(&board, pwr);
        assert!(!pwr_widths.is_empty(), "PWR must have committed copper");
        assert!(
            pwr_widths.iter().all(|&w| w == 400_000),
            "PWR copper must be the Power class width 0.4 mm (got {pwr_widths:?})"
        );

        // Control: route SIG (default class) on the same board → 0.2 mm (the
        // project's Default class width), distinctly NOT the Power width.
        let r2 = run_route(&mut board, ("S1", "1"), ("S2", "1"), "F.Cu", None, &[], Some(&project));
        assert!(r2.completed, "SIG route must complete");
        let sig_widths = track_widths_on_net(&board, sig);
        assert!(!sig_widths.is_empty(), "SIG must have committed copper");
        assert!(
            sig_widths.iter().all(|&w| w == 200_000),
            "SIG (default class) copper must be 0.2 mm, not the Power width (got {sig_widths:?})"
        );
    }

    /// B2 width binding, no-project regression: with NO project JSON the routed
    /// width falls back to the 0.25 mm CLI default (today's behavior) — the
    /// class path must not change the default-route width.
    #[test]
    fn no_project_route_uses_cli_default_width() {
        let mut board = power_route_board();
        let pwr = board.net_info.iter().find(|n| n.net_name == "PWR").unwrap().net_code;
        let r = run_route(&mut board, ("P1", "1"), ("P2", "1"), "F.Cu", None, &[], None);
        assert!(r.completed);
        let widths = track_widths_on_net(&board, pwr);
        assert!(
            widths.iter().all(|&w| w == DEFAULT_WIDTH_IU),
            "with no project, routed width must be the 0.25 mm default (got {widths:?})"
        );
    }

    /// B2 clearance binding (shove): with the Power class clearance (0.3 mm) and
    /// width (0.4 mm) active, routing the PWR net past a SIG obstacle track that
    /// crosses the straight path forces the router to SHOVE the obstacle aside
    /// and lay copper that still honors 0.3 mm. The observable contract is that
    /// the committed result — the wide 0.4 mm PWR copper plus the shoved SIG
    /// track — is DRC-clean of clearance under the same project: a router that
    /// ignored the class clearance would leave the 0.4 mm copper inside 0.3 mm
    /// of the SIG track and land a clearance violation.
    #[test]
    fn netclass_clearance_binds_in_router() {
        let mut board = power_route_board();
        let project = power_project();

        // A SIG obstacle track crossing the PWR straight path (the PWR pads are
        // at y = 100; this segment runs vertically through (110, 98)→(110, 102)).
        // In shove mode the router must push it clear to fit the 0.4 mm PWR
        // copper with 0.3 mm clearance.
        use kicad_pcb::pcb_track::PcbTrack;
        let sig = board.net_info.iter().find(|n| n.net_name == "SIG").unwrap().net_code;
        let mut obstacle = PcbTrack::default();
        obstacle.start = Vector2I::new(mm_to_iu(110.0), mm_to_iu(98.0));
        obstacle.end = Vector2I::new(mm_to_iu(110.0), mm_to_iu(102.0));
        obstacle.width = mm_to_iu(0.2);
        obstacle.item.layer = PcbLayerId::FCu;
        obstacle.connected.net_code = sig;
        board.tracks.push(TrackItem::Track(obstacle));

        let r = run_route(&mut board, ("P1", "1"), ("P2", "1"), "F.Cu", None, &[], Some(&project));
        assert!(r.completed, "PWR route must complete");
        assert!(
            r.shoved >= 1,
            "the crossing SIG obstacle must be shoved aside (shoved={})",
            r.shoved
        );

        // The PWR copper that landed is the class width (0.4 mm).
        let pwr = board.net_info.iter().find(|n| n.net_name == "PWR").unwrap().net_code;
        assert!(
            track_widths_on_net(&board, pwr).iter().all(|&w| w == 400_000),
            "shoved Power route must still be 0.4 mm"
        );

        // The committed board (wide PWR copper + shoved SIG track) is free of
        // clearance violations under the Power project — the router honored the
        // 0.3 mm class clearance.
        let clearance = crate::metrics::run_drc_with_project(&board, None, Some(&project))
            .iter()
            .filter(|v| v.item.settings_key() == "clearance")
            .count();
        assert_eq!(
            clearance, 0,
            "router must honor the Power class 0.3 mm clearance (committed copper has {clearance} clearance violation(s))"
        );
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

        let r = run_route(&mut board, ("C401", "2"), ("R405", "2"), "F.Cu", Some(250_000), &[], None);
        assert!(r.completed, "route must complete");
        assert!(r.segments >= 1, "route must add copper");

        let mut c1 = ConnectivityData::build(&board);
        assert!(
            c1.connected_items(BoardItemRef::Pad(af, ap), 0)
                .contains(&BoardItemRef::Pad(bf, bp)),
            "after routing a same-layer connection, the pads must be connected in memory"
        );
    }

    /// A single-layer route between an F.Cu pad and a B.Cu-only pad does NOT
    /// connect them (the copper lands on one layer; the far pad is on the
    /// other). This is why such a pair needs the via path; it justifies the
    /// `from_layer != to_layer` dispatch in `route()`.
    #[test]
    fn single_layer_route_cannot_bridge_layers() {
        let mut board = load(REAL_BOARD);
        let (af, ap) = pad_ix(&board, "R202", "1"); // F.Cu
        let (bf, bp) = pad_ix(&board, "SW201", "2"); // B.Cu
        assert!(board.footprints[af].pads[ap].padstack.layer_set.test(kicad_pcb::PcbLayerId::FCu));
        assert!(board.footprints[bf].pads[bp].padstack.layer_set.test(kicad_pcb::PcbLayerId::BCu));

        let r = run_route(&mut board, ("R202", "1"), ("SW201", "2"), "F.Cu", Some(250_000), &[], None);
        // HONEST feedback (the enriched RouteResult): PNS "reached the target
        // geometry" and laid F.Cu copper, but an F.Cu pad and a B.Cu-only pad are
        // NOT joined without a via — so this is committed_not_connected, NOT a
        // success. This is exactly the dead-copper false-positive the fix catches
        // (the old behaviour asserted r.completed here — "PNS still completes the
        // geometry" — which is precisely the lie we removed).
        assert!(!r.completed, "an unbridged cross-layer route must NOT report success");
        assert!(!r.connected);
        assert!(r.copper_added, "F.Cu copper WAS laid, just not connected through");
        assert_eq!(r.status, RouteStatus::CommittedNotConnected);

        let mut c = ConnectivityData::build(&board);
        assert!(
            !c.connected_items(BoardItemRef::Pad(af, ap), 0)
                .contains(&BoardItemRef::Pad(bf, bp)),
            "an F.Cu-only route cannot connect an F.Cu pad to a B.Cu-only pad (needs a via)"
        );
    }

    /// The cross-layer route (F.Cu pad -> B.Cu pad) DOES connect the two pads
    /// once it bridges them with a through via: route the source side on F.Cu,
    /// drop a via, route the target side on B.Cu. Mirrors the same-layer test —
    /// asserts connectivity IN MEMORY right after commit (and a real via was
    /// placed on the connection's net).
    ///
    /// Connection: net R202-Pad1, R202.1 (F.Cu SMD) -> SW201.2 (B.Cu SMD).
    #[test]
    fn cross_layer_route_connects_via_via() {
        let mut board = load(REAL_BOARD);
        let (af, ap) = pad_ix(&board, "R202", "1"); // F.Cu
        let (bf, bp) = pad_ix(&board, "SW201", "2"); // B.Cu
        assert!(board.footprints[af].pads[ap].padstack.layer_set.test(kicad_pcb::PcbLayerId::FCu));
        assert!(board.footprints[bf].pads[bp].padstack.layer_set.test(kicad_pcb::PcbLayerId::BCu));

        let mut c0 = ConnectivityData::build(&board);
        assert!(
            !c0.connected_items(BoardItemRef::Pad(af, ap), 0)
                .contains(&BoardItemRef::Pad(bf, bp)),
            "pads must start unconnected"
        );

        let net = board.footprints[af].pads[ap].connected.net_code;

        let r = run_route_cross_layer(
            &mut board,
            ("R202", "1"),
            ("SW201", "2"),
            "F.Cu",
            "B.Cu",
            Some(250_000),
            None,
            &[],
            None,
        );
        assert!(r.completed, "cross-layer route must complete");
        assert!(r.vias >= 1, "cross-layer route must place a via (got {})", r.vias);
        assert!(r.segments >= 2, "cross-layer route must add copper on both layers");

        // A real through via on the connection's net landed on the board.
        let via_on_net = board.tracks.iter().any(|t| matches!(
            t, TrackItem::Via(v) if v.track.connected.net_code == net
        ));
        assert!(via_on_net, "a via carrying net {net} must be present");

        let mut c1 = ConnectivityData::build(&board);
        assert!(
            c1.connected_items(BoardItemRef::Pad(af, ap), 0)
                .contains(&BoardItemRef::Pad(bf, bp)),
            "after the cross-layer (via) route, the F.Cu and B.Cu pads must be connected"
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

    // ---- B3: N-layer support (inner-layer routing) ----

    /// `pns_layer_for` maps copper-layer NAMES to PNS indices generally. On a
    /// 4-layer board F.Cu→0, In1.Cu→1, In2.Cu→2, B.Cu→3 (the dense PNS stack).
    /// On a 2-layer board only F.Cu/B.Cu resolve (F.Cu→0, B.Cu→1); an inner
    /// layer that isn't enabled there is rejected — so the historic F.Cu/B.Cu
    /// behaviour is unchanged while inner layers become addressable at N=4.
    #[test]
    fn pns_layer_for_resolves_inner_layers_on_4layer() {
        assert_eq!(pns_layer_for("F.Cu", 4), 0);
        assert_eq!(pns_layer_for("In1.Cu", 4), 1);
        assert_eq!(pns_layer_for("In2.Cu", 4), 2);
        assert_eq!(pns_layer_for("B.Cu", 4), 3);
        // 2-layer: outer layers only, exactly as before.
        assert_eq!(pns_layer_for("F.Cu", 2), 0);
        assert_eq!(pns_layer_for("B.Cu", 2), 1);
    }

    /// A 4-layer board (escalated from the 2-layer fixture) routes a connection
    /// on the INNER layer In1.Cu: the committed copper lands on In1.Cu (layer id
    /// 4), and the result is DRC-clean of clearance. This exercises the B3 path
    /// end to end — the generalized `pns_layer_for` (In1.Cu→PNS 1), the
    /// `switch_layer` that makes `run_route` honour a non-F.Cu layer, the real
    /// PlacerIface layer map, and `commit_routing`'s `board_layer_from_pns_layer(
    /// 1, 4)=In1.Cu`. (We assert on the committed COPPER LAYER + DRC, not on
    /// pad-to-track connectivity: the fixture pads are surface SMD, so connecting
    /// an inner-layer track to them would itself need a via — out of scope for
    /// the "route lands on In1.Cu, clean" claim.)
    #[test]
    fn route_on_inner_layer_4layer_commits_and_drc_clean() {
        let mut board = power_route_board();
        // Escalate to 4 copper layers (In1.Cu/In2.Cu enabled) + rebuild stackup.
        crate::relayer::apply_layer_count(&mut board, 4);
        assert_eq!(board.copper_layer_count(), 4);

        // Expose the two PWR pads (net 1) on In1.Cu so the inner-layer route has
        // copper anchors on In1.Cu to start/end on (the fixture pads are F.Cu
        // SMD; a real inner route would use through-hole or via-fed pads).
        let (af, ap) = pad_ix(&board, "P1", "1");
        let (bf, bp) = pad_ix(&board, "P2", "1");
        board.footprints[af].pads[ap].padstack.layer_set.set(PcbLayerId::In1Cu);
        board.footprints[bf].pads[bp].padstack.layer_set.set(PcbLayerId::In1Cu);

        // Route the connection on In1.Cu (no project, explicit width).
        let r = run_route(
            &mut board, ("P1", "1"), ("P2", "1"), "In1.Cu", Some(250_000), &[], None,
        );
        // HONEST result (the enriched RouteResult): the route laid In1.Cu copper,
        // but the fixture pads are surface SMD exposed on In1.Cu only by a
        // layer_set hack — connectivity tracks the pad's real (F.Cu) copper, so
        // with no via feeding them it (correctly) does NOT join them. The honest
        // status is `committed_not_connected`, NOT a real connection. (A genuine
        // SMD->inner route needs via drops — see `run_route_via_inner`.) This test
        // asserts the copper LANDED on In1.Cu + is DRC-clean, which is its claim.
        assert!(r.copper_added, "inner-layer route must add copper");
        assert!(r.segments >= 1, "inner-layer route must add copper");
        assert!(!r.connected, "an SMD pad needs a via to connect to an inner-layer track");

        // Every committed track on net 1 is on In1.Cu (layer id 4) — the route
        // really landed on the inner layer, not F.Cu/B.Cu.
        let pwr = board.net_info.iter().find(|n| n.net_name == "PWR").unwrap().net_code;
        let inner_tracks: Vec<&TrackItem> = board
            .tracks
            .iter()
            .filter(|t| track_net(t) == pwr && matches!(t, TrackItem::Track(_)))
            .collect();
        assert!(!inner_tracks.is_empty(), "PWR must have committed copper");
        assert!(
            inner_tracks.iter().all(|t| matches!(
                t, TrackItem::Track(x) if x.item.layer == PcbLayerId::In1Cu
            )),
            "all committed PWR copper must be on In1.Cu (id {})",
            PcbLayerId::In1Cu as i32
        );

        // DRC-clean of clearance on the 4-layer board.
        let clearance = crate::metrics::run_drc_with_project(&board, None, None)
            .iter()
            .filter(|v| v.item.settings_key() == "clearance")
            .count();
        assert_eq!(clearance, 0, "inner-layer route must be clearance-clean");
    }

    /// #4 inner-dip: two F.Cu SMD pads (NO layer_set hack — the real situation)
    /// routed with `--layer In1.Cu` actually get JOINED, by dipping onto In1.Cu
    /// through two through vias (F.Cu → via → In1.Cu → via → F.Cu). The PNS placer
    /// will not move an SMD→SMD net to an inner layer on its own; `route_one`
    /// dispatches to `run_route_via_inner` when the agent requests an inner layer.
    /// Asserts the pads END UP CONNECTED (the honest RouteResult), with 2 vias and
    /// the decongesting middle leg on In1.Cu — the capability the trail-camera run
    /// found missing.
    #[test]
    fn inner_dip_connects_two_smd_pads_via_inner_layer() {
        let mut board = power_route_board();
        crate::relayer::apply_layer_count(&mut board, 4);

        let (af, ap) = pad_ix(&board, "P1", "1");
        let (bf, bp) = pad_ix(&board, "P2", "1");
        // Both pads are plain F.Cu SMD (no In1.Cu exposure) — start unconnected.
        {
            let mut c0 = ConnectivityData::build(&board);
            assert!(!c0
                .connected_items(BoardItemRef::Pad(af, ap), 0)
                .contains(&BoardItemRef::Pad(bf, bp)));
        }

        // Request In1.Cu: route_one takes the inner-dip path (neither pad exposes it).
        let (r, layer) = route_one(
            &mut board, ("P1", "1"), ("P2", "1"), "In1.Cu", Some(250_000), &[], None, None,
        );
        assert_eq!(layer, "F.Cu->In1.Cu->F.Cu", "must take the inner-dip path");
        assert_eq!(
            r.status,
            RouteStatus::Connected,
            "inner-dip must actually JOIN the two SMD pads (got {}: {})",
            r.status.as_str(),
            r.reason
        );
        assert!(r.connected);
        assert_eq!(r.vias, 2, "two through vias: down to In1.Cu and back up");

        // Independent rebuild: the pads are genuinely in one cluster now.
        let mut c1 = ConnectivityData::build(&board);
        assert!(
            c1.connected_items(BoardItemRef::Pad(af, ap), 0)
                .contains(&BoardItemRef::Pad(bf, bp)),
            "P1.1 and P2.1 must be connected after the inner-dip"
        );

        // The decongesting middle leg landed on In1.Cu (id 4), not F.Cu.
        let pwr = board.net_info.iter().find(|n| n.net_name == "PWR").unwrap().net_code;
        let on_in1 = board.tracks.iter().any(|t| {
            matches!(t, TrackItem::Track(x) if track_net(t) == pwr && x.item.layer == PcbLayerId::In1Cu)
        });
        assert!(on_in1, "the inner-dip's middle leg must be on In1.Cu");
    }
}
