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

use std::rc::Rc;

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_drc::board_adapter::{prepare_drc, resolve_netclasses, ResolvedNetclasses};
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
use crate::state_tag;
use crate::suggest;

// ---------------------------------------------------------------------------
// Self-documenting newtypes for the route/autoroute cluster. [review A7]
//
// The routing core used to pass `(usize,usize)` for a pad index, `(&str,&str)`
// for a (refdes,pin), and `((usize,usize),(usize,usize))` for a connection —
// positional tuples whose meaning lived only in argument names and which made
// `route_one`/`run_route*` signatures read as a wall of anonymous pairs (and
// tripped clippy's `type_complexity`). These newtypes name the parts, so a
// signature says WHAT it takes, and a `.fp`/`.refdes` access can't be silently
// swapped with its sibling. They are deliberately thin (and `Copy` where the
// payload is) so the call sites stay terse.
// ---------------------------------------------------------------------------

/// A pad's position on the board: `(footprint index, pad index)`. Replaces the
/// bare `(usize,usize)` that every connectivity/`find_pad` call used to pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PadIdx {
    pub(crate) fp: usize,
    pub(crate) pad: usize,
}

impl PadIdx {
    pub(crate) fn new(fp: usize, pad: usize) -> PadIdx {
        PadIdx { fp, pad }
    }
}

/// A pad addressed by `refdes` + `pin` (e.g. `R1.2`) — the form an agent / the
/// CLI speaks before it is resolved to a `PadIdx`. Borrowed (`&str`) because the
/// strings live on the board / the parsed CLI args; nothing here owns them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RefPin<'a> {
    pub(crate) refdes: &'a str,
    pub(crate) pin: &'a str,
}

impl<'a> RefPin<'a> {
    pub(crate) fn new(refdes: &'a str, pin: &'a str) -> RefPin<'a> {
        RefPin { refdes, pin }
    }
}

impl std::fmt::Display for RefPin<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.refdes, self.pin)
    }
}

/// The two pads a connection joins — replaces the nested
/// `((usize,usize),(usize,usize))` pair (which clippy flagged as a complex type
/// at `autoroute.rs`). Carried on a route record for the single post-loop
/// connectivity sweep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Connection {
    pub(crate) from: PadIdx,
    pub(crate) to: PadIdx,
}

/// H3.2 — which LEG of a route a `--waypoints` hint steers.
///
/// A route is one, two or three fixed legs depending on its shape (see
/// [`RouteShape`]), and a waypoint can only steer ONE of them. Before this the
/// choice was implicit and undocumented — the FROM-side leg for a cross-layer
/// route, the MIDDLE leg for a dip — so an agent that meant "run the B.Cu leg
/// round this obstacle" got a doubled-back spur on the F.Cu source leg instead,
/// reported as `connected` with `waypoints_dropped: 0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RouteLeg {
    /// The leg that starts at the `--from` pad (the ONLY leg of a same-layer route).
    From,
    /// The between-the-vias leg of a dip route (`--layer` naming a layer neither
    /// pad exposes). Does not exist on same-layer or cross-layer routes.
    Middle,
    /// The leg that ends at the `--to` pad. Does not exist on a same-layer route.
    To,
}

impl RouteLeg {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            RouteLeg::From => "from",
            RouteLeg::Middle => "middle",
            RouteLeg::To => "to",
        }
    }

    /// Parse a `--waypoint-leg` value.
    pub(crate) fn parse(s: &str) -> Option<RouteLeg> {
        match s {
            "from" | "source" => Some(RouteLeg::From),
            "middle" | "mid" | "dip" => Some(RouteLeg::Middle),
            "to" | "target" => Some(RouteLeg::To),
            _ => None,
        }
    }

    /// The mirrored leg for the reversed (`to`→`from`) retry.
    fn reversed(self) -> RouteLeg {
        match self {
            RouteLeg::From => RouteLeg::To,
            RouteLeg::Middle => RouteLeg::Middle,
            RouteLeg::To => RouteLeg::From,
        }
    }
}

/// One `--waypoints` hint: a mm point plus the leg it steers (resolved from
/// `--waypoint-leg`, else the route shape's documented default).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Waypoint {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) leg: RouteLeg,
}

impl Connection {
    pub(crate) fn new(from: PadIdx, to: PadIdx) -> Connection {
        Connection { from, to }
    }
}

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
///
/// Returns `Err(reason)` for the two STRUCTURAL misses — the pad does not exist,
/// or it was not synced into the PNS world (no copper anchor) — instead of
/// `die`ing the whole process. The caller turns a miss into an `Unroutable`
/// `RouteResult` so a batch (`autoroute`/`route-net`) records this one connection
/// and keeps the routes it already computed, rather than aborting before the
/// write. [review C1]
fn pad_id_anchor(
    board: &Board,
    bw: &BoardWorld,
    pad: RefPin,
) -> Result<(ItemId, Vector2I), String> {
    let (f, p) = find_pad(board, pad.refdes, pad.pin)
        .ok_or_else(|| format!("no pad {pad}"))?;
    let uuid = board.footprints[f].pads[p].item.uuid.as_string();
    let id = *bw.uuid_to_item.get(&uuid).ok_or_else(|| {
        format!("pad {pad} was not synced into the PNS world (no copper anchor)")
    })?;
    let anchor = bw.world.arena().view(id).anchor(0);
    Ok((id, anchor))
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

pub(crate) fn track_uuid(t: &TrackItem) -> String {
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
    prepare_drc(board, project, crate::netclass::rules_text(project), false)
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

/// Build the project's resolved netclasses for this board's nets (sizes in IU),
/// or `None` when there is no project. Shared by [`class_sizes_for_net`] and the
/// Default-class lookup in [`resolve_via_size`] so the net's own class and the
/// Default class are read from the SAME resolution the DRC/clearance path uses.
fn resolve_board_netclasses(
    board: &Board,
    project: Option<&Value>,
) -> Option<ResolvedNetclasses> {
    let doc = project?;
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
    Some(resolve_netclasses(&net_settings, &net_names))
}

/// The IU sizes of a resolved class by name (all-`None` when the class is absent).
fn class_sizes_named(resolved: &ResolvedNetclasses, name: &str) -> ClassSizes {
    match resolved.infos.iter().find(|i| i.name == name) {
        Some(info) => ClassSizes {
            track_width: info.track_width,
            via_diameter: info.via_diameter,
            via_drill: info.via_drill,
        },
        None => ClassSizes::default(),
    }
}

/// The effective class name for a board net code (the net's own assignment, else
/// `Default`), or `None` when the code resolves to no net name.
fn effective_class_for_net(
    board: &Board,
    resolved: &ResolvedNetclasses,
    net_code: i32,
) -> Option<String> {
    // Code→name via the shared index (was an inline `net_info` scan). [review A4]
    let net_name = crate::netindex::NetIndex::build(board).code_name(net_code);
    if net_name.is_empty() {
        return None;
    }
    Some(
        resolved
            .by_net
            .get(&net_name)
            .cloned()
            .unwrap_or_else(|| "Default".to_string()),
    )
}

pub(crate) fn class_sizes_for_net(board: &Board, project: Option<&Value>, net_code: i32) -> ClassSizes {
    let Some(resolved) = resolve_board_netclasses(board, project) else {
        return ClassSizes::default();
    };
    match effective_class_for_net(board, &resolved, net_code) {
        Some(effective) => class_sizes_named(&resolved, &effective),
        None => ClassSizes::default(),
    }
}

/// Apply a net's class `track_width` onto `sizes` (so committed copper is the
/// class width); a field the class does not set is left untouched (keeps the
/// CLI/board value). Via geometry is NOT applied here — it is owned solely by
/// [`resolve_via_size`], the single via-sizing authority (see §3.1).
fn apply_class_sizes(sizes: &mut SizesSettings, cs: &ClassSizes) {
    if let Some(w) = cs.track_width {
        sizes.track_width = w;
    }
}

/// The board's "current via size"/drill — `BOARD_DESIGN_SETTINGS::GetCurrentVia
/// Size()`/`GetCurrentViaDrill()`. pcbr's operational via lives in
/// `custom_via_size` (seeded fab-legal in-memory by `init --fab`); when unset it
/// falls back to the KiCad board default 0.5/0.3 mm. (The board file does not
/// serialize via sizing — the durable seed is the sibling project's net class,
/// resolved via the net-class branch of `resolve_via_size`.)
fn board_current_via(board: &Board) -> (i32, i32) {
    let dim = board.design_settings.custom_via_size;
    let diameter = if dim.diameter > 0 { dim.diameter } else { mm_to_iu(0.6) };
    let drill = if dim.drill > 0 { dim.drill } else { mm_to_iu(0.25) };
    (diameter, drill)
}

/// The single via-sizing authority, shared by BOTH `route` and the standalone
/// `via` command — the declarative resolution KiCad performs in
/// `PNS_KICAD_IFACE::ComputeSizes` (`pns_kicad_iface.cpp:1199`) +
/// `PCB_EDIT_FRAME::SetTrackSegmentWidth`:
///
/// * a per-op **override** (`--via-size`/`--via-drill`, the equivalent of KiCad's
///   "current via size" pick for one operation) wins outright;
/// * else the net's **own net-class via** if its class defines one
///   (`UseNetClassVia` branch);
/// * else the **Default** class's via if it defines one — KiCad's `NETCLASS` via
///   inheritance: a class that does not override the via inherits the Default
///   class's via (this is where the durable fab seed lands, since `init --fab`
///   writes the Default class via into the sibling `.kicad_pro`, so EVERY net —
///   including Power-class nets like GND that set no via of their own — resolves
///   a fab-legal via);
/// * else the board's **current via size** (`GetCurrentViaSize`/`Drill`).
///
/// This retires the old `SizesSettings`-vs-`custom_via_size` divergence (route
/// read one field, `via` another, and `via` ignored net class entirely): a via's
/// size now comes from the same place no matter which command laid it.
pub(crate) fn resolve_via_size(
    board: &Board,
    project: Option<&Value>,
    net_code: i32,
    override_diameter: Option<i32>,
    override_drill: Option<i32>,
) -> (i32, i32) {
    let (mut diameter, mut drill) = board_current_via(board);

    // Net-class via resolution against the project's resolved netclasses, applied
    // low-to-high precedence: Default-class via first (the inherited fallback),
    // then the net's OWN class via (overrides per axis). A class that sets only
    // the diameter (or only the drill) overrides just that axis.
    if let Some(resolved) = resolve_board_netclasses(board, project) {
        // Default-class via inheritance — covers every net whose own class does
        // not set a via (e.g. a Power class with `via_diameter = None`).
        let default_class = class_sizes_named(&resolved, "Default");
        if let Some(d) = default_class.via_diameter {
            diameter = d;
        }
        if let Some(dr) = default_class.via_drill {
            drill = dr;
        }

        // The net's own class via (the UseNetClassVia branch), if it sets one.
        if let Some(effective) = effective_class_for_net(board, &resolved, net_code) {
            let class = class_sizes_named(&resolved, &effective);
            if let Some(d) = class.via_diameter {
                diameter = d;
            }
            if let Some(dr) = class.via_drill {
                drill = dr;
            }
        }
    }

    // Per-op override (KiCad's "current via size" pick for one operation).
    if let Some(d) = override_diameter {
        diameter = d;
    }
    if let Some(dr) = override_drill {
        drill = dr;
    }
    (diameter, drill)
}

// ---------------------------------------------------------------------------
// Board write
// ---------------------------------------------------------------------------
//
// State history (per-write result tags + checkpoint/restore) lives in
// `crate::state_tag`: a write calls `state_tag::seed_baseline` BEFORE its
// in-place write and `state_tag::mint` AFTER, capturing the EXACT post-write
// bytes as a randomly-named tag. (This replaced the old count-based
// pre-mutation snapshots; see STATE_TAGGING_PLAN.md.)

/// Write the board to `path` (the `save_board_to_string` text form).
///
/// Every pcbr board write funnels through here, so this is where the via
/// integrity guard lives (notes.md E1): a board carrying a via with no annular
/// ring (size 0 / diameter <= drill) is REFUSED (exit 2, file untouched).
pub(crate) fn write_board(board: &Board, path: &str) {
    crate::vias::refuse_degenerate_vias(board, path);
    let text = save_board_to_string(board);
    // R6-02 — `std::fs::write` truncates first, so a `--timeout` watchdog that
    // fired in the middle of it would leave a HALF-WRITTEN board. Take the
    // commit guard before the write and never give it back: the watchdog takes
    // the same lock, so it either fires cleanly before any bytes are committed
    // or finds the latch set and stands down. (No-op for every command that
    // never arms a watchdog.)
    let mut committing = COMMIT_GUARD.lock().unwrap_or_else(|e| e.into_inner());
    *committing = true;
    std::fs::write(path, text).unwrap_or_else(|e| die(&format!("write {path}: {e}")));
    // Deliberately dropped only here: the latch stays set, so a watchdog that
    // wakes during the state-tag mint that follows a write does not kill the
    // process between the board and its tag.
    drop(committing);
}

/// R6-02 — `true` once a board write has STARTED. Held for the duration of the
/// write so `--timeout` cannot truncate a board (see `write_board`).
static COMMIT_GUARD: std::sync::Mutex<bool> = std::sync::Mutex::new(false);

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
    /// A STRUCTURAL miss that PNS never even got to attempt: a pad resolves to no
    /// PNS copper anchor (`pad_id_anchor`) or to no enabled copper layer
    /// (`pad_outer_layer`). Previously these `die`d mid-loop and discarded every
    /// route already computed in the batch; now they ride back as a result so the
    /// batch records the bad connection and continues. The `reason` carries the
    /// specific structural cause. [review C1]
    Unroutable,
    /// The route CONNECTED the pads, but committing it would have RAISED the
    /// board's inter-net conflict count (a short or clearance violation against
    /// another net's copper, including no-net pads). Like KiCad's PNS in walkaround
    /// / shove mode (`LINE_PLACER::FixRoute` refuses a colliding line unless
    /// `ROUTING_SETTINGS::AllowDRCViolations()` — mark-obstacles mode + the explicit
    /// "allow DRC violations" option), the single `route` command does not commit
    /// it; `--allow-conflicts` is the explicit opt-in. Nothing is persisted.
    RefusedConflict,
    /// R3-24 — the route joined its pads, but the copper it laid (or the copper
    /// it SHOVED aside to get there) would sit outside the board outline, or
    /// closer to it than the `copper_edge_clearance` rule allows. The board is
    /// milled along `Edge.Cuts`: copper past that line does not exist on the
    /// finished part, and copper inside the clearance band is a fab reject. Like
    /// [`RouteStatus::RefusedConflict`], nothing is persisted — but unlike it
    /// there is no `--allow-…` opt-in, because there is no legitimate use for
    /// copper off the edge of the board that the castellated-pad exemption does
    /// not already cover. Produced by BOTH `route` and `autoroute`.
    RefusedEdge,
    /// H4 — the batch DID find a route that joins the pads, but its length
    /// exceeded the caller's `autoroute --max-detour RATIO` budget on every layer
    /// tried, so the copper was rolled back and the connection left for the agent
    /// to route deliberately. A gross detour is worse than a gap: it eats the
    /// corridor every later connection needs and is the copper agents ripped out
    /// by hand. Nothing is persisted; only `autoroute` can produce it.
    SkippedDetour,
}

impl RouteStatus {
    /// The stable lowercase token surfaced in JSON / human reports.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            RouteStatus::Connected => "connected",
            RouteStatus::NoPath => "no_path",
            RouteStatus::NoCopper => "no_copper",
            // R3-30 — ONE name for one state. The per-row token used to be
            // `committed_not_connected` while `autoroute`'s summary bucket for
            // the same rows was `laid_not_connected`, so a scripted consumer had
            // to know both. `laid_not_connected` wins: it is the name the
            // aggregate report already used, and nothing is ever *committed* in
            // this state (both `route` and `autoroute` roll the copper back).
            // `committed_not_connected` is the documented OLD name; nothing in
            // the tool parses either token back, so there is no alias to keep.
            RouteStatus::CommittedNotConnected => "laid_not_connected",
            RouteStatus::Unroutable => "unroutable",
            RouteStatus::RefusedConflict => "refused_conflict",
            RouteStatus::RefusedEdge => "refused_edge",
            RouteStatus::SkippedDetour => "skipped_detour",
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
    /// H3.4 — vias this route would have STACKED on an existing same-net via at
    /// the same point, and which were dropped in favour of reusing that via
    /// (0 for a route that planted only fresh holes).
    pub(crate) vias_reused: usize,
    /// A short, ACTIONABLE explanation matched to `status` (what the agent
    /// should try next). Empty only for a fresh `Connected`-via-`new` result
    /// before `with_reason` runs, which never escapes this module.
    pub(crate) reason: String,
    /// R3-24 — the board-edge violations that made this a `RefusedEdge`, worst
    /// (tightest gap) first. Empty for every other status.
    pub(crate) edge_hits: Vec<EdgeHitReport>,
    /// R3-15 — for a `no_copper`/`no_path` miss, the copper actually in the
    /// way: net, layer, kind, position, gap and side, nearest first. Empty for
    /// every other status.
    pub(crate) blockers: Vec<Blocker>,
    /// R3-27 — the shortest pad-to-pad path through this connection's own new
    /// copper (`None` when the route missed, or the new copper alone does not
    /// join the pads). Waypoint visits are measured against THIS, not against
    /// every scrap of copper the attempt laid.
    pub(crate) path: Option<crate::route_path::ConnPath>,
    /// R3-27 — copper the attempt laid OFF the connecting path (a spur to an
    /// abandoned waypoint, the far side of a copper ring) that was trimmed away
    /// before anything was committed.
    pub(crate) trimmed: crate::route_path::Trimmed,
    /// R4-12 — for a `laid_not_connected` miss: where the two halves stopped
    /// and how far apart they are (`{gap_mm, from_at:[x,y], to_at:[x,y],
    /// side}`). `None` for every other status.
    pub(crate) unjoined: Option<Value>,
    /// R4-12 — pads sitting ON the straight line between the two pads (nearest
    /// first). A pad of one endpoint's OWN part in that corridor is the
    /// signature of a placement error (the part faces the wrong way), so each
    /// row carries `same_part_as`. Empty for every other status.
    pub(crate) corridor_pads: Vec<Value>,
    /// For a miss: the layers the attempt used at each pad (`{shape, from:
    /// {pad, layer}, to: {pad, layer}, via_layer}`). `None` for every other
    /// status.
    pub(crate) attempted: Option<Value>,
    /// For a miss: whether each endpoint pad has ANY legal track start on the
    /// layer the attempt left it on (the "failed at a pad or in between?"
    /// answer). Empty for every other status.
    pub(crate) escape: Vec<crate::rule_probe::PadEscape>,
    /// For a miss: endpoint pads no routing can connect under the rules (the
    /// package floor, see `drc --floor`). Empty for every other status.
    pub(crate) floor: Vec<crate::rule_probe::FloorRow>,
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
            vias_reused: 0,
            reason: reason_for(status, length_mm),
            edge_hits: Vec::new(),
            blockers: Vec::new(),
            path: None,
            trimmed: Default::default(),
            unjoined: None,
            corridor_pads: Vec::new(),
            attempted: None,
            escape: Vec::new(),
            floor: Vec::new(),
        }
    }

    /// A `no_path` route: PNS found no route, so nothing was committed.
    fn failed() -> RouteResult {
        RouteResult::new(RouteStatus::NoPath, 0.0, 0, 0, 0)
    }

    /// A STRUCTURAL miss (`Unroutable`): a pad has no PNS copper anchor or no
    /// enabled copper layer, so PNS could never attempt this connection. Nothing
    /// is committed; `reason` carries the specific cause so a batch's record (and
    /// the single `route` command's exit message) is actionable. [review C1]
    pub(crate) fn unroutable(reason: String) -> RouteResult {
        RouteResult {
            status: RouteStatus::Unroutable,
            completed: false,
            copper_added: false,
            connected: false,
            length_mm: 0.0,
            segments: 0,
            vias: 0,
            shoved: 0,
            vias_reused: 0,
            reason,
            edge_hits: Vec::new(),
            blockers: Vec::new(),
            path: None,
            trimmed: Default::default(),
            unjoined: None,
            corridor_pads: Vec::new(),
            attempted: None,
            escape: Vec::new(),
            floor: Vec::new(),
        }
    }
}

/// A fixed precedence over route outcomes, highest = best, used to make a route
/// DIRECTION-INDEPENDENT (§1.4): both pad orders evaluate the same two attempts and
/// report the higher-ranked one, so `A→B` and `B→A` always agree. `Connected` wins
/// (a real success); among the misses, the ones that got FURTHER outrank the ones
/// that got nowhere — `CommittedNotConnected` (laid copper, just unjoined) >
/// `NoCopper` (reached the target, laid nothing) > `NoPath` (no route at all) >
/// `Unroutable` (structural — never even attempted). `RefusedEdge` sits just
/// under `Connected`: a route WAS found, only its placement is illegal.
fn route_status_rank(s: RouteStatus) -> u8 {
    match s {
        RouteStatus::Connected => 5,
        RouteStatus::CommittedNotConnected => 3,
        RouteStatus::NoCopper => 2,
        RouteStatus::NoPath => 1,
        RouteStatus::Unroutable => 0,
        // Only produced by the post-selection conflict guard in `route`, never by
        // `route_one`, so it never takes part in the direction comparison.
        RouteStatus::RefusedConflict => 0,
        // Only produced by `autoroute`'s detour budget, never by `route_one`.
        RouteStatus::SkippedDetour => 0,
        // R3-24 — produced INSIDE `route_one` (the board-edge guard in
        // `RouteCtx::finish`), so it DOES take part in the direction
        // comparison: it outranks every other miss because it means a route
        // exists and only its placement is illegal, but it must never beat a
        // clean `Connected` attempt in the other direction.
        RouteStatus::RefusedEdge => 4,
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
        RouteStatus::NoCopper => "PNS reached the target but laid 0 mm — existing copper is in \
             the way, at a pad or along the corridor (the verdict below says which). Route from \
             the less-congested pad, rip an adjacent net, or open a corridor."
            .to_string(),
        // R3-29 — this reason used to say "laid 6.809 mm" in the same JSON object
        // whose `length_mm` was 0.0, because the copper is ROLLED BACK when the
        // route does not connect. State both numbers explicitly instead: the
        // committed length is zero (that is what `length_mm` reports) and the
        // attempt's length rides in `attempt_length_mm`.
        RouteStatus::CommittedNotConnected => format!(
            "the attempt reached {length_mm:.3} mm of copper (attempt_length_mm) but the pads \
             stayed electrically separate, so it was ROLLED BACK — length_mm is 0 because \
             nothing was committed. Likely a missing via (pads on different copper layers) or \
             a shove that broke an existing trace."
        ),
        // `Unroutable` reasons are structural and pad-specific, so they are built
        // at the miss site (`RouteResult::unroutable`) — this generic fallback is
        // only here to keep `reason_for` total and never actually escapes.
        RouteStatus::Unroutable => "the connection is structurally unroutable \
             (a pad has no copper anchor or is on no enabled copper layer)."
            .to_string(),
        // Built at the guard with the measured delta; generic fallback only.
        RouteStatus::RefusedConflict => "the route would add an inter-net conflict \
             (short/clearance) — not committed."
            .to_string(),
        // Built at the `autoroute` detour guard with the measured ratio; generic
        // fallback only.
        RouteStatus::SkippedDetour => "a route exists but is longer than the \
             --max-detour budget — not committed; route it deliberately."
            .to_string(),
        // Built at the board-edge guard with the measured gap; generic fallback
        // only (see `edge_refusal_reason`).
        RouteStatus::RefusedEdge => "the route would lay copper outside the board \
             outline (or inside its edge-clearance band) — not committed."
            .to_string(),
    }
}

// ---------------------------------------------------------------------------
// R3-24 — the board-edge guard.
//
// The router itself now knows the outline: `kicad-pns`'s `sync_board_edges`
// plants a non-routable, net-less SOLID for every `Edge.Cuts`/`Margin`
// primitive, so the line placer walks AROUND the board edge instead of around
// the outside of the board. That is the fix. This is the guarantee.
//
// PNS can still land copper over an edge by paths the placer never evaluated as
// a head: a shove that relocates someone else's track, the post-processing
// optimizer straightening a corner, a leg fixed through a waypoint. Since the
// whole point of the harness is to hand an agent copper it can manufacture, the
// commit tail re-checks every NEW or MOVED track item against the SAME outline
// decomposition and the SAME `EDGE_CLEARANCE` rule kicad-drc's
// `copper_edge_clearance` test uses (`kicad_pns::pns_board_edges`) — one
// implementation, so the router and the DRC can never disagree about where the
// edge is. A hit rolls the whole attempt back.
// ---------------------------------------------------------------------------

/// One spot where a route's copper would break board-edge clearance, in the
/// agent-facing mm/name form (the IU form is `kicad_pns::pns_board_edges::EdgeHit`).
#[derive(Clone, Debug)]
pub(crate) struct EdgeHitReport {
    pub(crate) net: String,
    pub(crate) layer: String,
    /// `track` / `arc` / `via`.
    pub(crate) kind: &'static str,
    pub(crate) x: f64,
    pub(crate) y: f64,
    /// The rule value the DRC would demand here.
    pub(crate) clearance_mm: f64,
    /// The gap actually left (0.000 for copper on or past the outline).
    pub(crate) actual_mm: f64,
}

impl EdgeHitReport {
    fn to_json(&self) -> Value {
        json!({
            "net": self.net,
            "layer": self.layer,
            "kind": self.kind,
            "x": self.x,
            "y": self.y,
            "clearance_mm": self.clearance_mm,
            "actual_mm": self.actual_mm,
        })
    }

    fn one_line(&self) -> String {
        format!(
            "{} {} [{}] at ({:.3}, {:.3}): {:.3} mm from Edge.Cuts, needs {:.3} mm",
            self.layer, self.kind, self.net, self.x, self.y, self.actual_mm, self.clearance_mm
        )
    }
}

/// `TrackItem` identity for the "did this route touch it?" test: uuid AND
/// geometry, so a track PNS shoved (uuid survives, position moves) counts as
/// new copper the route is answerable for. Same identity `conflicts` uses.
fn track_identity(t: &TrackItem) -> String {
    format!("{t:?}")
}

fn track_kind_str(t: &TrackItem) -> &'static str {
    match t {
        TrackItem::Track(_) => "track",
        TrackItem::Arc(_) => "arc",
        TrackItem::Via(_) => "via",
    }
}

fn track_layer_name(board: &Board, t: &TrackItem) -> String {
    let layer = match t {
        TrackItem::Track(x) => x.item.layer,
        TrackItem::Arc(x) => x.track.item.layer,
        // A through via spans the stack; name the layer it starts on.
        TrackItem::Via(x) => x.track.item.layer,
    };
    board.layer_name(layer)
}

/// Every board-edge violation the copper added/moved since `before` would
/// introduce. Empty when the board has no outline (nothing to violate).
fn edge_hits(
    board: &Board,
    before: &std::collections::HashSet<String>,
    edges: &kicad_pns::pns_board_edges::ResolvedBoardEdges,
) -> Vec<EdgeHitReport> {
    if edges.is_empty() {
        return Vec::new();
    }
    let names = crate::netindex::NetIndex::build(board);
    let mut out = Vec::new();
    for t in &board.tracks {
        if before.contains(&track_identity(t)) {
            continue;
        }
        let Some(hit) = edges.check(t) else { continue };
        let net = names.code_name(track_net(t));
        out.push(EdgeHitReport {
            net: if net.is_empty() { "<no net>".to_string() } else { net },
            layer: track_layer_name(board, t),
            kind: track_kind_str(t),
            x: iu_mm(hit.pos.x),
            y: iu_mm(hit.pos.y),
            clearance_mm: iu_mm(hit.clearance_iu),
            actual_mm: iu_mm(hit.actual_iu),
        });
    }
    // Worst (tightest) first, so the one-line summary names the real offender.
    out.sort_by(|a, b| a.actual_mm.partial_cmp(&b.actual_mm).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// The actionable refusal text for a board-edge miss.
fn edge_refusal_reason(hits: &[EdgeHitReport]) -> String {
    let worst = hits.first().map(|h| h.one_line()).unwrap_or_default();
    format!(
        "the route reaches the target but would put copper outside the board outline (or inside \
         its edge-clearance band) at {} spot(s) — worst: {worst}. NOT committed: the board is \
         milled along Edge.Cuts, so that copper would not exist on the finished part and \
         `drc` would report it as copper_edge_clearance. Move the part inboard, enlarge the \
         Edge.Cuts outline, steer the route with --waypoints that stay inside the board, or \
         route it on another --layer.",
        hits.len()
    )
}


// ---------------------------------------------------------------------------
// R3-15 — "boxed in by existing copper": say by WHAT, and on which SIDE.
//
// The old `no_copper` / `no_path` reasons told an agent to "rip an adjacent net"
// without naming one, and to unblock a pad without saying which side was
// blocked. Two round-3 agents independently asked for this, and both paid for it
// with ~100-call `locate --at` occupancy sweeps. So when a route misses, we
// sweep the neighbourhood of each pad ONCE and name the nearest foreign copper:
// its net, layer, item kind, position, the gap it leaves, and the compass side
// it sits on. The board OUTLINE counts as a blocker too — after R3-24 it really
// is one.
//
// Compass convention (stated in the message, once): north is toward SMALLER y,
// i.e. UP in `pcbr render` and in KiCad, east is toward larger x.
// ---------------------------------------------------------------------------

/// How far around a pad to look for whatever is boxing it in. Generous enough
/// to catch the copper one clearance + one track width away (what actually
/// blocks an escape) without dragging in the whole board.
const BLOCKER_PROBE_MM: f64 = 2.0;

/// How many blockers to name per pad. Enough to describe a corridor (two walls)
/// or a corner, few enough to stay one readable line.
const BLOCKER_MAX: usize = 4;

/// R4-12 — at or below this many pads, a part whose OWN pad sits on the
/// straight line between the two pads being routed is a PLACEMENT signal (a
/// two-terminal part turned the wrong way round). Above it, the same geometry
/// is ordinary fine-pitch pin spacing and gets no diagnosis. Four covers the
/// two-terminal parts plus SOT-23 / SOT-323 three-and-four-pin packages.
const SMALL_PART_PADS: u64 = 4;

/// One piece of foreign copper (or the board edge) standing in a pad's way.
#[derive(Clone, Debug)]
pub(crate) struct Blocker {
    /// The pad this blocks, e.g. `U1.1`.
    pub(crate) pad: String,
    /// Net name of the blocking copper (`<no net>` for net 0, `<board edge>`
    /// for the outline).
    pub(crate) net: String,
    /// The copper layer it blocks on (for a via: the layer of the pad it was
    /// measured against).
    pub(crate) layer: String,
    /// `track` / `arc` / `via` / `pad` / `zone` / `board_edge`.
    pub(crate) kind: &'static str,
    /// The blocking item's own reference, when it has one (`R3.1` for a pad).
    pub(crate) reference: String,
    /// The point ON the blocker nearest the pad centre (mm) — a point that
    /// `pcbr locate --at x,y` resolves to this very item.
    pub(crate) x: f64,
    pub(crate) y: f64,
    /// Edge-to-edge gap between the pad's copper and the blocker, in mm.
    pub(crate) gap_mm: f64,
    /// Which side of the pad centre the blocker lies on (`north`/`northeast`/…).
    /// North is toward smaller y — up in `render`.
    pub(crate) side: &'static str,
    /// TRUE when the blocker is on a layer the pad is NOT on, but where the
    /// route planted an escape via next to the pad (the inner layer of a dip).
    pub(crate) via_landing: bool,
    /// The clearance a track of the routed net needs from this item, and the
    /// rule that sets it (filled in by `annotate_blockers`; `None` elsewhere).
    pub(crate) required_mm: Option<f64>,
    pub(crate) rule: Option<String>,
    /// Whether a track of the routed width cannot pass between it and the
    /// pad under that rule (`None` when the rule is unknown).
    pub(crate) binding: Option<bool>,
    /// The blocker's board uuid (for the rule lookup; not reported).
    uuid: String,
}

impl Blocker {
    pub(crate) fn to_json(&self) -> Value {
        let mut v = json!({
            "pad": self.pad,
            "net": self.net,
            "layer": self.layer,
            "kind": self.kind,
            "ref": self.reference,
            "x": self.x,
            "y": self.y,
            "gap_mm": self.gap_mm,
            "side": self.side,
            "via_landing": self.via_landing,
        });
        if let Some(r) = self.required_mm {
            v["required_mm"] = json!(r);
        }
        if let Some(r) = &self.rule {
            v["rule"] = json!(r);
        }
        if let Some(b) = self.binding {
            v["binding"] = json!(b);
        }
        v
    }

    fn one_line(&self) -> String {
        let what = if self.reference.is_empty() {
            format!("{} {} [{}]", self.layer, self.kind, self.net)
        } else {
            format!("{} {} {} [{}]", self.layer, self.kind, self.reference, self.net)
        };
        let landing = if self.via_landing { " (where its escape via lands)" } else { "" };
        let rule = match (self.required_mm, &self.rule) {
            (Some(req), Some(rule)) => format!(", {rule} needs {req:.3} mm"),
            _ => String::new(),
        };
        format!(
            "{what}{landing} on the {} side, {:.3} mm away at ({:.3}, {:.3}){rule}",
            self.side, self.gap_mm, self.x, self.y
        )
    }
}

/// The compass side of `p` relative to `centre`. North = smaller y (up in
/// `render` and in KiCad), east = larger x. The diagonal names are used only
/// when both components are comparable (within 2.5x), so "east" really means
/// east and not "east-ish".
fn compass(centre: Vector2I, p: Vector2I) -> &'static str {
    let dx = (p.x - centre.x) as f64;
    let dy = (p.y - centre.y) as f64;
    let (ax, ay) = (dx.abs(), dy.abs());
    let diagonal = ax > 0.0 && ay > 0.0 && ax < ay * 2.5 && ay < ax * 2.5;
    match (dx >= 0.0, dy >= 0.0, diagonal) {
        (_, _, false) if ax >= ay => {
            if dx >= 0.0 {
                "east"
            } else {
                "west"
            }
        }
        (_, _, false) => {
            if dy >= 0.0 {
                "south"
            } else {
                "north"
            }
        }
        (true, true, true) => "southeast",
        (true, false, true) => "northeast",
        (false, true, true) => "southwest",
        (false, false, true) => "northwest",
    }
}

/// The point on `shapes` nearest `p`, for the primitive kinds whose nearest
/// point is exact and cheap (segments, arcs, circles — i.e. every track, via and
/// board-edge primitive). `None` for anything else, where the caller falls back
/// to the collision contact point.
///
/// This, and not the collision contact point, drives `side`: `collide_shapes`
/// reports its contact on the PAD's outline, which for a rectangular pad is a
/// corner — so a wall due north of a pad read as "northwest" and "northeast".
fn nearest_point_on(shapes: &[kicad_math::OwnedShape], p: Vector2I) -> Option<Vector2I> {
    use kicad_math::OwnedShape;
    let mut best: Option<(i64, Vector2I)> = None;
    for s in shapes {
        let q = match s {
            OwnedShape::Segment(seg) => seg.get_seg().nearest_point(p),
            OwnedShape::Arc(arc) => arc.nearest_point(p),
            OwnedShape::Circle(c) => c.get_center(),
            _ => continue,
        };
        let d = (q.x as i64 - p.x as i64).pow(2) + (q.y as i64 - p.y as i64).pow(2);
        if best.map(|(bd, _)| d < bd).unwrap_or(true) {
            best = Some((d, q));
        }
    }
    best.map(|(_, q)| q)
}

/// The collision shapes of a pad across every copper layer it sits on.
fn pad_shapes_all_layers(pad: &kicad_pcb::pad::Pad) -> Vec<kicad_math::OwnedShape> {
    let mut out = Vec::new();
    for layer in pad.padstack.layer_set.iter().filter(|l| l.is_copper()) {
        out.extend(
            kicad_connectivity::effective_shape::pad_effective_shape(pad, layer)
                .shapes()
                .iter()
                .cloned(),
        );
    }
    out
}

/// Is track item `t` copper on `layer`? (A via: anywhere in its drill span.)
fn track_on_layer(board: &Board, t: &TrackItem, layer: PcbLayerId) -> bool {
    match t {
        TrackItem::Track(x) => x.item.layer == layer,
        TrackItem::Arc(x) => x.track.item.layer == layer,
        TrackItem::Via(v) => {
            let stack = board.enabled_layers().cu_stack();
            let pos = |l: Option<PcbLayerId>| l.and_then(|l| stack.iter().position(|&s| s == l));
            let (a, b) = v.layer_pair();
            match (pos(a), pos(b), stack.iter().position(|&s| s == layer)) {
                (Some(a), Some(b), Some(l)) => a.min(b) <= l && l <= a.max(b),
                // An unresolvable span: treat it as a through via.
                _ => true,
            }
        }
    }
}

/// Which copper a blocker sweep compares the pad against.
#[derive(Clone, Copy)]
pub(crate) enum BlockerScope<'a> {
    /// Every layer at once, the pad's copper on all its layers against copper
    /// on any layer. What the escape-spot ranking uses: an escape via spans
    /// the stack.
    AnyLayer,
    /// The pad's copper on each of `pad` against copper on that same layer,
    /// plus, for each of `via`, the pad's outline against that layer's copper
    /// (where an escape via next to the pad lands; reported `via_landing`).
    Layers { pad: &'a [PcbLayerId], via: &'a [PcbLayerId] },
}

/// Name whatever is boxing `pad_ix` in: the nearest foreign-net copper (tracks,
/// arcs, vias, other pads, poured zones) and the board outline, within
/// [`BLOCKER_PROBE_MM`] of the pad's own copper.
///
/// With [`BlockerScope::Layers`] only copper on a layer the route actually
/// used at this pad counts. An F.Cu pad is not blocked by a B.Cu pour under
/// it; listing that (at 0.000 mm, since it overlaps the pad in plan view) sent
/// agents to rip inner planes that could not be what stopped an F.Cu track.
fn blockers_around(
    board: &Board,
    pad_ix: PadIdx,
    pad_label: &str,
    scope: BlockerScope,
) -> Vec<Blocker> {
    let pad = &board.footprints[pad_ix.fp].pads[pad_ix.pad];
    let net = pad.connected.net_code;
    let centre = pad.pos;
    let probe = mm_to_iu(BLOCKER_PROBE_MM);
    let pad_on = |l: PcbLayerId| pad.padstack.layer_set.test(l) && board.enabled_layers().test(l);
    let shapes_on = |l: PcbLayerId| -> Vec<kicad_math::OwnedShape> {
        kicad_connectivity::effective_shape::pad_effective_shape(pad, l).shapes().to_vec()
    };
    // (layer filter, the pad copper to measure from, via landing?)
    let mut sweeps: Vec<(Option<PcbLayerId>, Vec<kicad_math::OwnedShape>, bool)> = Vec::new();
    match scope {
        BlockerScope::AnyLayer => sweeps.push((None, pad_shapes_all_layers(pad), false)),
        BlockerScope::Layers { pad: pad_layers, via } => {
            for &l in pad_layers.iter().filter(|&&l| pad_on(l)) {
                sweeps.push((Some(l), shapes_on(l), false));
            }
            // The via lands beside the pad; measure from the pad's outline on
            // the layer it was routed on.
            if let Some(&home) = pad_layers.iter().find(|&&l| pad_on(l)) {
                for &l in via.iter().filter(|l| !pad_layers.contains(l)) {
                    sweeps.push((Some(l), shapes_on(home), true));
                }
            }
        }
    }
    sweeps.retain(|s| !s.1.is_empty());
    if sweeps.is_empty() {
        return Vec::new();
    }
    let names = crate::netindex::NetIndex::build(board);
    let net_label = |code: i32| {
        let n = names.code_name(code);
        if n.is_empty() {
            "<no net>".to_string()
        } else {
            n
        }
    };

    let mut out: Vec<Blocker> = Vec::new();
    for (only, pad_shapes, via_landing) in &sweeps {
        let (only, via_landing) = (*only, *via_landing);
        let layer_label = |fallback: String| only.map(kicad_pcb::lset::Lset::name).unwrap_or(fallback);
        // `shapes` is the blocker's own geometry (for the nearest-point anchor);
        // `hit` is the measured (gap, contact) from the collision query.
        let mut push = |kind: &'static str,
                        net_code: i32,
                        layer: String,
                        reference: String,
                        uuid: String,
                        shapes: &[kicad_math::OwnedShape],
                        hit: Option<(i32, Vector2I)>| {
            let Some((actual, contact)) = hit else { return };
            let at = nearest_point_on(shapes, centre).unwrap_or(contact);
            out.push(Blocker {
                pad: pad_label.to_string(),
                net: if kind == "board_edge" { "<board edge>".to_string() } else { net_label(net_code) },
                layer,
                kind,
                reference,
                x: iu_mm(at.x),
                y: iu_mm(at.y),
                gap_mm: iu_mm(actual),
                side: compass(centre, at),
                via_landing: via_landing && kind != "board_edge",
                required_mm: None,
                rule: None,
                binding: None,
                uuid,
            });
        };

        // Tracks / arcs / vias on another net.
        for t in &board.tracks {
            if track_net(t) == net {
                continue;
            }
            if let Some(l) = only {
                if !track_on_layer(board, t, l) {
                    continue;
                }
            }
            let shapes = kicad_pns::pns_board_edges::track_item_shapes(t);
            let hit = kicad_drc::board_adapter::collide_shape_lists(pad_shapes, &shapes, probe);
            push(
                track_kind_str(t),
                track_net(t),
                layer_label(track_layer_name(board, t)),
                String::new(),
                track_uuid(t),
                &shapes,
                hit,
            );
        }

        // Other pads on another net (a neighbouring part's pad is just as much
        // a wall as a track, and `locate --at` was how agents found them by
        // hand).
        for (fi, fp) in board.footprints.iter().enumerate() {
            for (pi, other) in fp.pads.iter().enumerate() {
                if fi == pad_ix.fp && pi == pad_ix.pad {
                    continue;
                }
                if other.connected.net_code == net {
                    continue;
                }
                let shapes = match only {
                    Some(l) if !other.padstack.layer_set.test(l) => continue,
                    Some(l) => kicad_connectivity::effective_shape::pad_effective_shape(other, l)
                        .shapes()
                        .to_vec(),
                    None => pad_shapes_all_layers(other),
                };
                if shapes.is_empty() {
                    continue;
                }
                let hit = kicad_drc::board_adapter::collide_shape_lists(pad_shapes, &shapes, probe);
                push(
                    "pad",
                    other.connected.net_code,
                    layer_label(board.layer_name(other.item.layer)),
                    format!("{}.{}", fp.reference(), other.number),
                    other.item.uuid.as_string(),
                    // Anchor a pad blocker at the pad's own centre — what
                    // `locate` reports for it — rather than on its outline.
                    &[kicad_math::OwnedShape::Circle(
                        kicad_math::shape_circle::ShapeCircle::new(other.pos, 0),
                    )],
                    hit,
                );
            }
        }

        // Poured copper zones on another net — the classic "the GND pour
        // closed around this pad" case. Only for the escape-spot ranking
        // (`AnyLayer`): the router does not treat pours as obstacles (PNS syncs
        // only rule-area keepouts, as KiCad does — `fill` knocks a pour back
        // around new copper), so in a refusal a pour is never what stopped the
        // route, and naming one sent agents to rip planes.
        for zone in &board.zones {
            if zone.is_rule_area || zone.connected.net_code == net || only.is_some() {
                continue;
            }
            for (layer, fill) in zone.filled_polys_list.iter() {
                if only.map(|l| l != *layer).unwrap_or(false) {
                    continue;
                }
                let hit = kicad_drc::board_adapter::collide_shapes_with_polyset(pad_shapes, fill, probe);
                push(
                    "zone",
                    zone.connected.net_code,
                    board.layer_name(*layer),
                    String::new(),
                    zone.item.uuid.as_string(),
                    &[],
                    hit,
                );
            }
        }

        // The board outline (R3-24 made this a real obstacle, so it is a real
        // answer to "what is boxing this pad in?").
        for item in &kicad_pns::board_edge_model(board).items {
            let hit = kicad_drc::board_adapter::collide_shape_lists(pad_shapes, &item.shapes, probe);
            push(
                "board_edge",
                0,
                "Edge.Cuts".to_string(),
                String::new(),
                String::new(),
                &item.shapes,
                hit,
            );
        }
    }

    out.sort_by(|a, b| a.gap_mm.partial_cmp(&b.gap_mm).unwrap_or(std::cmp::Ordering::Equal));
    // One entry per (kind, net, layer, side): a 12-segment GND fan-out
    // otherwise fills the whole list with the same wall.
    let mut seen: std::collections::HashSet<(&str, String, String, &str)> =
        std::collections::HashSet::new();
    out.retain(|b| seen.insert((b.kind, b.net.clone(), b.layer.clone(), b.side)));
    out.truncate(BLOCKER_MAX);
    out
}

/// R4-12 — every representative point of a board item, for the gap measurement
/// (track/arc ends, a via centre, a pad centre).
fn item_points(board: &Board, item: kicad_connectivity::BoardItemRef) -> Vec<(f64, f64)> {
    use kicad_connectivity::BoardItemRef as R;
    match item {
        R::Track(i) | R::Arc(i) | R::Via(i) => board
            .tracks
            .get(i)
            .map(track_ends_mm)
            .unwrap_or_default(),
        R::Pad(f, p) => board
            .footprints
            .get(f)
            .and_then(|fp| fp.pads.get(p))
            .map(|pad| vec![(iu_mm(pad.pos.x), iu_mm(pad.pos.y))])
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// R4-12 — a `laid_not_connected` route left TWO electrically separate halves.
/// Measure the gap between them: the closest pair of representative points
/// (track ends / via centres / pad centres) between the cluster that holds
/// `from` and the cluster that holds `to`. That is the "how much further did it
/// need to go, and in which direction" an agent had to find with `dump` by hand.
fn unjoined_gap(board: &Board, from: PadIdx, to: PadIdx) -> Option<Value> {
    use kicad_connectivity::{BoardItemRef, ConnectivityData};
    let mut data = ConnectivityData::build_without_ratsnest(board);
    let a: Vec<(f64, f64)> = data
        .connected_items(BoardItemRef::Pad(from.fp, from.pad), 0)
        .into_iter()
        .flat_map(|i| item_points(board, i))
        .collect();
    let b: Vec<(f64, f64)> = data
        .connected_items(BoardItemRef::Pad(to.fp, to.pad), 0)
        .into_iter()
        .flat_map(|i| item_points(board, i))
        .collect();
    if a.is_empty() || b.is_empty() {
        return None;
    }
    // Nearest pair of representative points, tracked as three plain values (a
    // single `Option<(f64, (f64, f64), (f64, f64))>` trips clippy's
    // `type_complexity`).
    let mut d = f64::INFINITY;
    let (mut p, mut q) = ((0.0, 0.0), (0.0, 0.0));
    for &pa in &a {
        for &qb in &b {
            let dist = (pa.0 - qb.0).hypot(pa.1 - qb.1);
            if dist < d {
                d = dist;
                p = pa;
                q = qb;
            }
        }
    }
    if !d.is_finite() {
        return None;
    }
    Some(json!({
        "gap_mm": d,
        "from_at": [p.0, p.1],
        "to_at": [q.0, q.1],
        "side": compass(Vector2I::new(mm_to_iu(p.0), mm_to_iu(p.1)),
                        Vector2I::new(mm_to_iu(q.0), mm_to_iu(q.1))),
    }))
}

/// R4-12 — pads that sit ON the straight line between the two pads being
/// routed, nearest the line first.
///
/// One of the atmega328p misses was a PLACEMENT error, not a routing one: an
/// SS34 whose cathode faced away from the jack, so the direct line ran straight
/// through the diode's other pad. No report said so — the agent found it with
/// `locate --ref` + `dump`. A pad of an endpoint's OWN part in the corridor is
/// exactly that signature, so each row says which end it belongs to.
fn corridor_pads(board: &Board, from: PadIdx, to: PadIdx) -> Vec<Value> {
    let a = crate::load::pad_pos(board, from.fp, from.pad);
    let b = crate::load::pad_pos(board, to.fp, to.pad);
    let (ax, ay, bx, by) = (iu_mm(a.x), iu_mm(a.y), iu_mm(b.x), iu_mm(b.y));
    let net = board.footprints[from.fp].pads[from.pad].connected.net_code;
    let names = crate::netindex::NetIndex::build(board);
    let mut out: Vec<Value> = Vec::new();
    for (fi, fp) in board.footprints.iter().enumerate() {
        for (pi, pad) in fp.pads.iter().enumerate() {
            if (fi == from.fp && pi == from.pad) || (fi == to.fp && pi == to.pad) {
                continue;
            }
            if pad.connected.net_code == net {
                continue;
            }
            let (px, py) = (iu_mm(pad.pos.x), iu_mm(pad.pos.y));
            let d = point_seg_dist_mm(px, py, ax, ay, bx, by);
            // "On the line" = the straight line actually clips this pad's own
            // copper, so the nearest point of the line to the pad is INSIDE it
            // (`pad_contains_mm`, the same containment `locate --at` uses).
            let (qx, qy) = {
                let (vx, vy) = (bx - ax, by - ay);
                let l2 = vx * vx + vy * vy;
                let t = if l2 <= f64::EPSILON {
                    0.0
                } else {
                    (((px - ax) * vx + (py - ay) * vy) / l2).clamp(0.0, 1.0)
                };
                (ax + t * vx, ay + t * vy)
            };
            if !crate::place::pad_contains_mm(pad, qx, qy) {
                continue;
            }
            let same = if fi == from.fp {
                "from"
            } else if fi == to.fp {
                "to"
            } else {
                ""
            };
            out.push(json!({
                "pad": format!("{}.{}", fp.reference(), pad.number),
                "net": names.code_name(pad.connected.net_code),
                "at": [px, py],
                "distance_mm": d,
                "same_part_as": same,
                // How many pads that part has. A 2-3 pad part (a diode, a
                // resistor, a SOT-23) whose OWN other pad sits on the line is
                // the placement signature; on a 32-pad QFN the same geometry is
                // just pin pitch, so the two get different advice.
                "part_pads": fp.pads.len(),
            }));
        }
    }
    out.sort_by(|x, y| {
        let d = |v: &Value| v["distance_mm"].as_f64().unwrap_or(0.0);
        d(x).partial_cmp(&d(y)).unwrap_or(std::cmp::Ordering::Equal)
    });
    out.truncate(BLOCKER_MAX);
    out
}

/// R3-15 — turn a bare miss into an actionable one by naming the copper that is
/// in the way, for BOTH pads. Applied to the statuses where an agent's next move
/// is "clear something out of the way": `no_copper` (boxed in), `no_path`, and
/// (R4-12) `laid_not_connected` — which laid metal, stopped short, and used to
/// name no obstacle at all while `no_copper` named net, side, gap and the next
/// three commands.
fn annotate_blockers(board: &Board, req: &RouteRequest, shape: &RouteShape, r: &mut RouteResult) {
    if !matches!(
        r.status,
        RouteStatus::NoCopper | RouteStatus::NoPath | RouteStatus::CommittedNotConnected
    ) {
        return;
    }
    // R4-12 — a `laid_not_connected` route left two halves on the board: say
    // where they stopped, how far apart they are, and whether a pad sits on the
    // straight line between them (the placement-error signature).
    if r.status == RouteStatus::CommittedNotConnected {
        if let (Some((ff, fp)), Some((tf, tp))) = (
            find_pad(board, req.from.refdes, req.from.pin),
            find_pad(board, req.to.refdes, req.to.pin),
        ) {
            let (a, b) = (PadIdx::new(ff, fp), PadIdx::new(tf, tp));
            r.unjoined = unjoined_gap(board, a, b);
            r.corridor_pads = corridor_pads(board, a, b);
        }
    }
    // R4-12 — the prose for a `laid_not_connected` miss: the gap, then the pads
    // on the straight line (a placement error reads as "a pad of the part you
    // are routing to sits between the two pads").
    let mut gap_prose = String::new();
    if let Some(u) = &r.unjoined {
        gap_prose = format!(
            " The two halves stop {:.3} mm apart: the FROM half ends at ({:.3}, {:.3}) and the \
             TO half at ({:.3}, {:.3}), which lies {} of it (north = smaller y). \
             `pcbr dump --net` lists both halves; `pcbr route --waypoints \"{:.3},{:.3}\"` \
             steers the next attempt through the gap.",
            u["gap_mm"].as_f64().unwrap_or(0.0),
            u["from_at"][0].as_f64().unwrap_or(0.0),
            u["from_at"][1].as_f64().unwrap_or(0.0),
            u["to_at"][0].as_f64().unwrap_or(0.0),
            u["to_at"][1].as_f64().unwrap_or(0.0),
            u["side"].as_str().unwrap_or(""),
            (u["from_at"][0].as_f64().unwrap_or(0.0) + u["to_at"][0].as_f64().unwrap_or(0.0)) / 2.0,
            (u["from_at"][1].as_f64().unwrap_or(0.0) + u["to_at"][1].as_f64().unwrap_or(0.0)) / 2.0,
        );
    }
    // A pad of an ENDPOINT'S OWN part sitting on the straight line means the
    // route has to go the long way round that part's body. On a small part
    // (<= SMALL_PART_PADS pads: a diode, a resistor, a SOT-23) that is the
    // signature of a placement/rotation error — the atmega328p SS34 that faced
    // away from the jack. On a fine-pitch part it is just pin pitch, so say the
    // fact without the diagnosis.
    if let Some(own) = r
        .corridor_pads
        .iter()
        .find(|c| !c["same_part_as"].as_str().unwrap_or("").is_empty())
    {
        let end = own["same_part_as"].as_str().unwrap_or("");
        let refdes = own["pad"].as_str().unwrap_or("").split('.').next().unwrap_or("");
        let pads = own["part_pads"].as_u64().unwrap_or(0);
        gap_prose = if pads <= SMALL_PART_PADS {
            format!(
                "{gap_prose} PLACEMENT: the straight line between the two pads runs through {} \
                 [{}], another pad of {refdes} — the {pads}-pad part you are routing {end} — so \
                 the route has to go the long way round its own body. On a part this small that \
                 is usually a placement/rotation error, not a routing one: check \
                 `pcbr locate --ref {refdes}` (it prints the rotation and every pad position) \
                 and re-place it (`pcbr place --ref {refdes} --at X,Y --rot DEG`) before \
                 routing again.",
                own["pad"].as_str().unwrap_or(""),
                own["net"].as_str().unwrap_or(""),
            )
        } else {
            format!(
                "{gap_prose} The straight line between the two pads clips {} [{}], another pad \
                 of the {pads}-pad part you are routing {end}, so the approach has to thread \
                 past its own pins — come in from an open side (`pcbr locate --ref {refdes}`) \
                 or steer it with --waypoints.",
                own["pad"].as_str().unwrap_or(""),
                own["net"].as_str().unwrap_or(""),
            )
        };
    } else if let Some(other) = r.corridor_pads.first() {
        gap_prose = format!(
            "{gap_prose} On the straight line between the pads: {} [{}] at ({:.3}, {:.3}).",
            other["pad"].as_str().unwrap_or(""),
            other["net"].as_str().unwrap_or(""),
            other["at"][0].as_f64().unwrap_or(0.0),
            other["at"][1].as_f64().unwrap_or(0.0),
        );
    }

    // Which layers the attempt used at each pad, from the route's shape.
    let pad_layer = |name: &str| kicad_pcb::lset::Lset::name_to_layer(name).filter(|l| l.is_copper());
    let (from_layer, to_layer, via_layer) = match shape {
        RouteShape::SameLayer { layer } => (pad_layer(layer), pad_layer(layer), None),
        RouteShape::CrossLayer { from, to } => (pad_layer(from), pad_layer(to), None),
        RouteShape::Dip { outer, inner } => (pad_layer(outer), pad_layer(outer), pad_layer(inner)),
    };
    let from_ix = find_pad(board, req.from.refdes, req.from.pin).map(|(f, p)| PadIdx::new(f, p));
    let to_ix = find_pad(board, req.to.refdes, req.to.pin).map(|(f, p)| PadIdx::new(f, p));
    let lname = |l: Option<PcbLayerId>| l.map(kicad_pcb::lset::Lset::name).unwrap_or_default();
    r.attempted = Some(json!({
        "shape": shape.report_layer(),
        "from": { "pad": req.from.to_string(), "layer": lname(from_layer) },
        "to": { "pad": req.to.to_string(), "layer": lname(to_layer) },
        "via_layer": via_layer.map(kicad_pcb::lset::Lset::name),
    }));
    let attempt_prose = match shape {
        RouteShape::SameLayer { layer } => {
            format!(" This attempt ran on {layer} only (no via).")
        }
        RouteShape::CrossLayer { from, to } => format!(
            " This attempt ran {} on {from}, one through via, then {} on {to}.",
            req.from, req.to
        ),
        RouteShape::Dip { outer, inner } => format!(
            " This attempt ran {outer} -> via -> {inner} -> via -> {outer}; blockers marked \
             (where its escape via lands) are {inner} copper beside a pad."
        ),
    };

    let mut all = Vec::new();
    for (spec, ix, layer) in
        [(req.from.to_string(), from_ix, from_layer), (req.to.to_string(), to_ix, to_layer)]
    {
        let (Some(ix), Some(layer)) = (ix, layer) else { continue };
        let via: Vec<PcbLayerId> = via_layer.into_iter().collect();
        all.extend(blockers_around(
            board,
            ix,
            &spec,
            BlockerScope::Layers { pad: &[layer], via: &via },
        ));
    }

    // The rule each blocker is held to, whether each pad can be left at all
    // on its layer, and whether the rules make that impossible (the package
    // floor) — all from the same DRC engine the router uses.
    let net = from_pad_net(board, req.from);
    let width = req
        .width_iu
        .or_else(|| class_sizes_for_net(board, req.project, net).track_width)
        .unwrap_or(DEFAULT_WIDTH_IU);
    let names = crate::netindex::NetIndex::build(board);
    let at = from_ix.map(|ix| board.footprints[ix.fp].pads[ix.pad].pos).unwrap_or_default();
    let probes: Vec<(i32, PcbLayerId, Vector2I)> =
        board.enabled_layers().cu_stack().into_iter().map(|l| (net, l, at)).collect();
    let mut where_prose = String::new();
    let mut floored = false;
    if let Some(probe) = crate::rule_probe::RuleProbe::build(board, req.project, &probes, width) {
        for b in all.iter_mut() {
            // A board-edge blocker reports `Edge.Cuts`; judge it on the pad's layer.
            let home = if b.pad == req.from.to_string() { from_layer } else { to_layer };
            let Some(l) = pad_layer(&b.layer).or(home) else { continue };
            let rule = if b.kind == "board_edge" {
                probe.edge_clearance(net, l)
            } else {
                probe.item_id(&b.uuid).and_then(|id| probe.clearance(net, l, id))
            };
            if let Some(rule) = rule {
                b.required_mm = Some(iu_mm(rule.min_iu));
                b.rule = Some(rule.name);
            }
        }
        // The narrowest track the board allows, for telling a PACKAGE floor
        // (no width can leave the pad) from a WIDTH floor (this width cannot).
        let min_width = {
            let mut bds = board.design_settings.clone();
            if let Some(doc) = req.project {
                kicad_drc::board_adapter::apply_project_design_settings(&mut bds, doc);
            }
            bds.track_min_width.clamp(0, width)
        };
        for (ix, layer, other) in [(from_ix, from_layer, to_ix), (to_ix, to_layer, from_ix)] {
            let (Some(ix), Some(layer)) = (ix, layer) else { continue };
            if let Some(mut row) = crate::rule_probe::floor_for_pad(board, &probe, &names, ix, width) {
                if min_width < width
                    && crate::rule_probe::floor_for_pad(board, &probe, &names, ix, min_width).is_none()
                {
                    let w = crate::rule_probe::widest_exit(board, &probe, &names, ix, min_width, width);
                    row.max_width_mm = Some(iu_mm(w));
                }
                r.floor.push(row);
            }
            if let Some(e) = crate::rule_probe::pad_escape(board, &probe, &names, ix, layer, width, other) {
                r.escape.push(e);
            }
        }
        if !r.floor.is_empty() {
            floored = true;
            let rows: Vec<String> = r
                .floor
                .iter()
                .map(|f| match f.max_width_mm {
                    Some(w) => format!(
                        "WIDTH FLOOR: {}; a track of at most {w:.3} mm can leave it — re-run with \
                         --width {w:.3}",
                        f.one_line()
                    ),
                    None => format!(
                        "PACKAGE FLOOR: {}. No track of any width can leave it: the clearance is to \
                         a pad of its own part, so ripping other nets will not help — change the \
                         footprint, the rule or the net (`pcbr drc --floor` lists every such pad)",
                        f.one_line()
                    ),
                })
                .collect();
            where_prose = format!(" {}.", rows.join(". "));
        } else if let Some(e) = r.escape.iter().find(|e| e.free == 0 && e.samples > 0) {
            let tight = e
                .blocked_by
                .first()
                .map(|b| {
                    format!(
                        "; worst: {} [{}], {:.3} mm from the pad, where {} needs {:.3} mm",
                        b.what, b.net, b.gap_mm, b.rule, b.required_mm
                    )
                })
                .unwrap_or_default();
            where_prose = format!(
                " The failure is AT {}: none of its {} sample points on {} can start a \
                 {:.3} mm track without breaking clearance{tight}.",
                e.pad,
                e.samples,
                e.layer,
                iu_mm(width)
            );
        } else if let Some(e) = r.escape.iter().find(|e| e.escapes == Some(false)) {
            // Track starts exist, but every legal centreline from them is
            // fenced in: the classic boxed-in pad.
            let walls: Vec<String> = e.walls.iter().map(|b| b.one_line()).collect();
            where_prose = format!(
                " The failure is AT {}: a {:.3} mm track can start on it ({} of {} points) \
                 but cannot get {:.1} mm away on {} — it is walled in by {}.",
                e.pad,
                iu_mm(width),
                e.free,
                e.samples,
                e.reach_mm,
                e.layer,
                if walls.is_empty() { "copper".to_string() } else { walls.join("; ") }
            );
        } else if r.escape.len() == 2 && r.escape.iter().all(|e| e.escapes == Some(true)) {
            where_prose = format!(
                " Both pads can be left: a {:.3} mm track gets {:.1} mm clear of {} on {} and of \
                 {} on {}, so the obstruction is BETWEEN them, not at a pad.",
                iu_mm(width),
                r.escape[0].reach_mm.min(r.escape[1].reach_mm),
                r.escape[0].pad,
                r.escape[0].layer,
                r.escape[1].pad,
                r.escape[1].layer,
            );
        }

    }
    gap_prose = format!("{attempt_prose}{where_prose}{gap_prose}");

    // Rank by how much room each blocker leaves under its rule, not by raw
    // gap: copper 1.8 mm away under a 2.5 mm rule matters more than copper
    // 0.13 mm away under a 0.127 mm one. A blocker is BINDING when a track of
    // this width cannot pass between it and the pad.
    for b in all.iter_mut() {
        b.binding = b.required_mm.map(|req| b.gap_mm < req + iu_mm(width));
    }
    let slack = |b: &Blocker| b.gap_mm - b.required_mm.unwrap_or(0.0);
    all.sort_by(|a, b| {
        let key = |x: &Blocker| u8::from(x.binding != Some(true));
        key(a).cmp(&key(b)).then(slack(a).total_cmp(&slack(b)))
    });

    if all.is_empty() {
        r.reason = format!(
            "{}{gap_prose} Nothing within {BLOCKER_PROBE_MM:.1} mm of either pad blocks it on the \
             layers the attempt used, so the obstruction is further out along the corridor — \
             try --suggest, or route a different pad pair on the same net.",
            r.reason
        );
        return;
    }
    // Prose names the three tightest; `blockers` in --json carries them all.
    let named: Vec<String> =
        all.iter().take(3).map(|b| format!("{} blocked by {}", b.pad, b.one_line())).collect();
    let more = all.len().saturating_sub(named.len());
    // Only copper `rip` can remove (tracks, arcs, vias), and only
    // blockers that actually leave no room, are worth ripping. A blocker whose
    // rule is unknown keeps the old benefit of the doubt.
    let rippable: Vec<String> = {
        let mut nets: Vec<String> = Vec::new();
        for b in all.iter().filter(|b| {
            !matches!(b.kind, "board_edge" | "pad" | "zone")
                && !b.net.starts_with('<')
                && b.binding != Some(false)
        }) {
            if !nets.contains(&b.net) {
                nets.push(b.net.clone());
            }
        }
        // The copper that walls a pad in is worth ripping even when a track
        // fits between it and the pad: there is no way past it.
        for w in r.escape.iter().flat_map(|e| &e.walls) {
            let rippable_kind =
                !w.what.contains(" pad ") && w.what != "board edge" && !w.what.ends_with("zone");
            if rippable_kind && !w.net.starts_with('<') && !nets.contains(&w.net) {
                nets.push(w.net.clone());
            }
        }
        nets.truncate(3);
        nets
    };
    let edge_binding = all.iter().any(|b| b.kind == "board_edge" && b.binding != Some(false));
    // R4-06 — WHERE DOES COPPER ACTUALLY FIT? `locate --grid` answers exactly
    // that (a cell-by-cell legality map judged by this same DRC engine), and it
    // was the most-praised command in the round-4 field reports — but nothing
    // pointed at it from the moment an agent most needs it, which is this
    // message. Aim it at a ~4 mm box around the pad whose blocker is tightest.
    let grid_hint = {
        // The pad the verdict blames, else the one with the tightest blocker.
        let tight = r
            .escape
            .iter()
            .find(|e| e.free == 0 || e.escapes == Some(false))
            .map(|e| e.pad.clone())
            .unwrap_or_else(|| all[0].pad.clone());
        let anchor = [req.from, req.to]
            .into_iter()
            .find(|p| p.to_string() == tight)
            .unwrap_or(req.from);
        find_pad(board, anchor.refdes, anchor.pin)
            .map(|(f, p)| {
                let c = crate::load::pad_pos(board, f, p);
                let (x, y) = (iu_mm(c.x), iu_mm(c.y));
                let probe = match req.width_iu {
                    Some(w) => format!(
                        " --width {:.3} --layer {}",
                        iu_mm(w),
                        req.layer
                    ),
                    None => String::new(),
                };
                let net = crate::netindex::NetIndex::build(board)
                    .code_name(from_pad_net(board, req.from));
                format!(
                    " Before nudging a coordinate, ask where copper actually fits: \
                     `pcbr locate --region {:.3},{:.3},{:.3},{:.3} --grid 0.25 --net {net}{probe}` \
                     prints a cell-by-cell legality map of that box — `.` = the probe (a via of \
                     this net's class, or a track of --width W) may be centred here, `#` \
                     other-net clearance, `h` hole, `E` board edge, `K` keepout — judged by this \
                     same DRC engine, and lists the free points nearest the centre. Feed one \
                     straight into --via-at x,y or --waypoints.",
                    x - 2.0,
                    y - 2.0,
                    x + 2.0,
                    y + 2.0,
                )
            })
            .unwrap_or_default()
    };

    // The next move depends on WHAT is in the way: copper can be ripped, the
    // board outline cannot.
    let advice = if floored {
        String::new()
    } else if rippable.is_empty() && !edge_binding {
        format!(
            "None of the rippable copper near the pads leaves less room than a {:.3} mm track \
             needs, so ripping a neighbour is unlikely to help — steer with --waypoints, try \
             another --layer, or move a part.",
            iu_mm(width)
        )
    } else if rippable.is_empty() {
        "The board OUTLINE is what is in the way here — copper must stay \
         copper_edge_clearance inside Edge.Cuts. Move the part inboard, enlarge the outline, \
         or route a different pad pair on the same net."
            .to_string()
    } else {
        format!(
            "Rip one of those nets (`pcbr rip --net {}`), route a different pad pair on the \
             same net, or open a corridor with --waypoints.",
            rippable.join("` / `pcbr rip --net ")
        )
    };
    // R4-06 — the `locate --grid` pointer goes on the two statuses whose next
    // move is "find a spot": a boxed-in pad (`no_copper`) and an unreachable
    // target (`no_path`). A `laid_not_connected` miss already gets a concrete
    // `--waypoints` point through the gap it left, so it is not repeated there.
    let grid_hint = match r.status {
        RouteStatus::NoCopper | RouteStatus::NoPath => grid_hint,
        _ => String::new(),
    };
    r.reason = format!(
        "{}{gap_prose} Blocked by: {}{} (north = smaller y, i.e. up in `render`).{}{grid_hint}",
        r.reason,
        named.join("; "),
        if more > 0 { format!("; … {more} more in --json `blockers`") } else { String::new() },
        if advice.is_empty() { String::new() } else { format!(" {advice}") }
    );

    r.blockers = all;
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
fn pads_connected(board: &Board, from: PadIdx, to: PadIdx) -> bool {
    use kicad_connectivity::{BoardItemRef, ConnectivityData};
    let mut data = ConnectivityData::build_without_ratsnest(board);
    data.connected_items(BoardItemRef::Pad(from.fp, from.pad), 0)
        .contains(&BoardItemRef::Pad(to.fp, to.pad))
}

// ---------------------------------------------------------------------------
// Shared routing scaffold — `RouteRequest` / `RouteCtx` / `route_leg`. [review A6, A8]
//
// The three `run_route*` functions (same-layer, cross-layer-via, inner-dip) were
// ~250 lines of near-identical boilerplate: prepare_drc + build_from_board +
// ccount, `pad_id_anchor`×2, the same class-sizes + width-default block, make_
// router + baseline, the `shoved` set diff, the `before_uuids` snapshot,
// commit_routing + account_additions, and the find_pad + classify + RouteResult
// tail — three copies each. That obscured what the three paths actually ARE: one
// fixed leg / two legs + a via / three legs + two vias. This scaffold factors the
// shared parts out so each path reads as exactly that.
//   * `RouteRequest` bundles the call params (was `#[allow(too_many_arguments)]`).
//   * `RouteCtx` is built ONCE: it resolves the pads, applies the class sizes,
//     and stands up the router + baseline. Structural pad misses surface as an
//     `Unroutable` `RouteResult` (not a `die`). [review C1]
//   * `route_leg` drives one fixed route leg (install placer, switch layer,
//     start, waypoints, move, fix_route) — a leg that PNS won't close returns a
//     `NoPath` result via `Err`.
//   * `finish` is the shared commit + honest-classification tail.
// ---------------------------------------------------------------------------

/// The parameters of one routing attempt, bundled so the route fns don't carry a
/// long positional argument list (which clippy flagged `too_many_arguments`).
/// [review A8] `from`/`to` name the pads; `layer` is the requested side;
/// `width_iu` is the explicit `--width` (IU) or `None` ("use the routed net's
/// class width, else the 0.25 mm default"); `waypoints` (mm) steer the route;
/// `via_at` overrides the default cross-layer via location; `project` is the
/// parsed sibling `.kicad_pro` whose net classes bind clearance (shove) + width.
pub(crate) struct RouteRequest<'a> {
    pub(crate) from: RefPin<'a>,
    pub(crate) to: RefPin<'a>,
    pub(crate) layer: &'a str,
    pub(crate) width_iu: Option<i32>,
    /// `--waypoints`, each already assigned to the leg it steers (H3.2). Each
    /// `run_route*` path hands a leg only the waypoints tagged for it.
    pub(crate) waypoints: &'a [Waypoint],
    pub(crate) via_at: Option<(f64, f64)>,
    /// `--via2-at`: pins the TO-side dip via (via2) in the [via-at dip] path, the
    /// companion to `via_at` (which pins the FROM-side via1). Lets a congested
    /// crossing pin BOTH dip vias clear — e.g. a camera bus whose FFC escape AND
    /// whose landing on the destination pad row are each fine-pitch.
    pub(crate) via2_at: Option<(f64, f64)>,
    /// `--via-size`/`--via-drill` (IU): a per-op via override. `None` defers to the
    /// declarative size (`resolve_via_size`: net-class via, else board-current).
    pub(crate) via_size_iu: Option<i32>,
    pub(crate) via_drill_iu: Option<i32>,
    pub(crate) project: Option<&'a Value>,
    /// TRUE for the single `route` command (classify by an exact per-route
    /// connectivity rebuild); FALSE for the batch (`autoroute`/`route-net`) path,
    /// where we classify from the cheap copper-added signal and let the report's
    /// single post-loop connectivity sweep own the authoritative `connected`
    /// count — so an N-connection pass does NOT do N full board rebuilds in the
    /// loop. [review C4]
    pub(crate) verify_connectivity: bool,
}

/// Everything a `run_route*` leg needs that is computed ONCE before any leg runs:
/// the router (world + iface), the resolved pad anchors/ids, the net's effective
/// sizes (width + via geometry), the copper-layer count, the via geometry, and
/// the pre-route baseline. Built by `RouteCtx::new`, which converts a structural
/// pad miss into an `Unroutable` result rather than `die`ing. [review A6, C1]
struct RouteCtx {
    router: Router,
    /// The net's effective sizes (track width + via geometry) — what each leg's
    /// placer and any planted via use; resolved once from the class/board/CLI.
    sizes: SizesSettings,
    ccount: i32,
    uuid_map: std::collections::HashMap<String, ItemId>,
    /// World root items BEFORE routing — the diff anchor for `commit_routing` and
    /// the `shoved` count.
    baseline: Vec<ItemId>,
    from_id: ItemId,
    from_anchor: Vector2I,
    to_id: ItemId,
    to_anchor: Vector2I,
    /// The via geometry (IU) for any through via this route plants (cross-layer
    /// and inner-dip); resolved from the same class/board sizes as the track.
    via_diameter: i32,
    via_drill: i32,
    /// R3-24 — the board outline with `EDGE_CLEARANCE` already resolved for this
    /// net, built from the SAME `PreparedDrc` the router's clearance resolver
    /// uses (and BEFORE `build_from_board` consumes it), so the commit guard and
    /// the router cannot disagree about the rule.
    edges: kicad_pns::pns_board_edges::ResolvedBoardEdges,
}

impl RouteCtx {
    /// Stand up the PNS world for `req`'s two pads and the routed net's class
    /// sizes. Returns `Err(RouteResult::unroutable(..))` for a structural pad miss
    /// (no copper anchor) so the batch records and continues instead of `die`ing
    /// the whole pass. [review C1]
    // The `Err` variant is deliberately a whole `RouteResult`: a structural miss
    // rides back to the caller as the connection's RESULT (so a batch records it
    // and continues) rather than as an error code, and R4/J2 added the path /
    // trim facts to that result. clippy measures the variant, not the intent.
    #[allow(clippy::result_large_err)]
    fn new(board: &mut Board, req: &RouteRequest) -> Result<RouteCtx, RouteResult> {
        let prepared = prepare_drc_with_project(board, req.project);
        // R3-24 — resolve the outline against THIS net before `prepared` is
        // handed to the router (it takes ownership of the DRC engine).
        let routed_net = from_pad_net(board, req.from);
        let edges = kicad_pns::pns_board_edges::resolve_board_edges(board, &prepared, routed_net);
        let (bw, iface) = build_from_board(board, prepared);
        let ccount = bw.copper_layer_count;

        let (from_id, from_anchor) =
            pad_id_anchor(board, &bw, req.from).map_err(RouteResult::unroutable)?;
        let (to_id, to_anchor) =
            pad_id_anchor(board, &bw, req.to).map_err(RouteResult::unroutable)?;
        let uuid_map = bw.uuid_to_item.clone();

        // The routed net's class sizes (width + via geometry). Explicit `--width`
        // always wins; otherwise the class width (if any) is the default, falling
        // back to the 0.25 mm CLI default when the class sets no width.
        let net_code = routed_net;
        let class = class_sizes_for_net(board, req.project, net_code);
        let mut sizes = import_sizes(board);
        apply_class_sizes(&mut sizes, &class);
        if let Some(w) = req.width_iu {
            sizes.track_width = w;
        } else if class.track_width.is_none() {
            sizes.track_width = DEFAULT_WIDTH_IU;
        }
        // Via geometry comes from the single declarative authority (net-class via,
        // else board-current, with the per-op `--via-size`/`--via-drill` override),
        // so a route lays the SAME via the standalone `via` command would. [§3.1]
        let (via_diameter, via_drill) =
            resolve_via_size(board, req.project, net_code, req.via_size_iu, req.via_drill_iu);
        sizes.via_diameter = via_diameter;
        sizes.via_drill = via_drill;

        let router = make_router(bw, iface, &sizes);
        // Baseline: world root items BEFORE routing. (`install_placer` only sets
        // a placer + sizes on the router; it adds nothing to the root, so taking
        // the baseline here — before any leg installs its placer — is identical to
        // the historic "install then snapshot" order in the same-layer path.)
        let baseline: Vec<ItemId> = {
            let w = router.world();
            w.index_items(w.root())
        };

        Ok(RouteCtx {
            router,
            sizes,
            ccount,
            uuid_map,
            baseline,
            from_id,
            from_anchor,
            to_id,
            to_anchor,
            via_diameter,
            via_drill,
            edges,
        })
    }

    /// Drive ONE fixed route leg: install a fresh placer, switch to `pns_layer`,
    /// `start_routing` from (`start_anchor`, `start_id`), thread the `waypoints`
    /// as intermediate (non-committing) fix hints, then `move` + final `fix_route`
    /// to (`end`, `end_id`). Returns `Err(RouteResult::failed())` (a `NoPath`
    /// result) if PNS will not start or close the leg. The single shared body of
    /// every leg in all three paths. [review A6]
    #[allow(clippy::result_large_err)] // see `RouteCtx::new` — Err IS the result
    fn route_leg(
        &mut self,
        pns_layer: i32,
        start_anchor: Vector2I,
        start_id: ItemId,
        waypoints_mm: &[Waypoint],
        end: Vector2I,
        end_id: Option<ItemId>,
    ) -> Result<(), RouteResult> {
        let sizes = self.sizes.clone();
        install_placer(&mut self.router, &sizes, self.ccount);
        // `start_routing`'s layer arg is ignored by the placer (it takes its layer
        // from `current_layer`, which a fresh placer sets to F.Cu), so set the
        // active routing layer explicitly. For an F.Cu leg this is a no-op against
        // the placer default — so 2-layer F.Cu routing is unchanged (B3).
        self.router.switch_layer(pns_layer);
        if !self.router.start_routing(start_anchor, Some(start_id), pns_layer) {
            return Err(RouteResult::failed());
        }
        // Waypoints steer the route: move to each, then an intermediate (non-final,
        // non-committing) fix_route to plant the head there as a hint.
        for w in waypoints_mm {
            let wp = Vector2I::new(mm_to_iu(w.x), mm_to_iu(w.y));
            self.router.r#move(wp, None);
            self.router.fix_route(wp, None, false, false);
        }
        self.router.r#move(end, end_id);
        if !self.router.fix_route(end, end_id, true, true) {
            return Err(RouteResult::failed());
        }
        Ok(())
    }

    /// Plant a through via at `pt` on the connection's net into the shared world
    /// root and return its arena id, so the next leg can start ON it (inheriting
    /// the net) and `commit_routing` lands it with the legs. The connection's net
    /// is `from`'s; PNS handles encode `board_net_code + 1` (handle 0 is the
    /// orphan sentinel).
    fn plant_via(&mut self, board: &Board, from: RefPin, pt: Vector2I) -> ItemId {
        let (ff, fp) = find_pad(board, from.refdes, from.pin)
            .unwrap_or_else(|| die(&format!("no pad {from}")));
        let net = board.footprints[ff].pads[fp].connected.net_code;
        let sizes = self.sizes.clone();
        let mut via = make_via(self.router.interface(), &sizes, pt);
        via.base.net = Some(NetHandle((net as u64) + 1));
        let root = self.router.world().root();
        self.router.world_mut().add_via(root, via)
    }

    /// The shared commit + honest-classification tail. `commit_routing` diffs the
    /// post-route world against the baseline and lands the new copper (+ vias); if
    /// `finalize_vias` the just-added vias are stamped to real DRC-legal through
    /// holes. Then tally the additions and classify: copper-added crossed with
    /// whether the two pads now share a cluster — but skip the per-route
    /// connectivity rebuild when `req.verify_connectivity` is FALSE (the batch
    /// path, where `report`'s single sweep is authoritative). [review A6, C4]
    fn finish(self, board: &mut Board, req: &RouteRequest, finalize_vias: bool) -> RouteResult {
        // `shoved` = baseline world items now absent from the root.
        let shoved = {
            let w = self.router.world();
            let now: std::collections::HashSet<ItemId> =
                w.index_items(w.root()).into_iter().collect();
            self.baseline.iter().filter(|id| !now.contains(id)).count()
        };

        // Snapshot the board's existing tracks so we can attribute the additions
        // (commit_routing only returns a total count).
        let before_uuids: std::collections::HashSet<String> =
            board.tracks.iter().map(track_uuid).collect();
        // R3-24 — the rollback point for the board-edge guard, plus the
        // geometry-aware identity set it diffs against (a SHOVED track keeps
        // its uuid but moves, and copper this route pushed over the edge is
        // still copper this route is answerable for).
        let tracks_before: Vec<TrackItem> = board.tracks.clone();
        let before_identities: std::collections::HashSet<String> =
            tracks_before.iter().map(track_identity).collect();

        commit_routing(board, self.router.world(), &self.baseline, &self.uuid_map, self.ccount);
        if finalize_vias {
            finalize_added_vias(board, &before_uuids, self.via_diameter, self.via_drill);
        }
        // H3.4 — never STACK a drill. Routing a second dip into an existing
        // same-net via (or pinning `--via2-at` on a spot that already carries
        // one) used to add a second via at the identical coordinate: an
        // unmanufacturable duplicate drill that `conflicts` cannot see (the pair
        // is same-net, so the clearance/hole checks short-circuit) and that
        // nothing warned about. The existing via is REUSED instead — it is the
        // same net at the same point with the same span, so dropping the
        // newcomer changes no connectivity — and the count is reported.
        let vias_reused = drop_stacked_vias(board, &before_uuids);

        // R3-24 — BOARD-EDGE GUARD. Before anything downstream can see (let
        // alone persist) this copper, check every new/moved track item against
        // the outline. A hit rolls the ENTIRE attempt back — including the
        // shoves — and reports `refused_edge` with the offending spots, so the
        // agent gets the same kind of actionable refusal `route` already gives
        // for inter-net conflicts instead of a silently-unmanufacturable board
        // and ten `copper_edge_clearance` errors at `drc` time.
        let hits = edge_hits(board, &before_identities, &self.edges);
        if !hits.is_empty() {
            board.tracks = tracks_before;
            let mut r = RouteResult::new(RouteStatus::RefusedEdge, 0.0, 0, 0, 0);
            r.reason = edge_refusal_reason(&hits);
            r.edge_hits = hits;
            return r;
        }

        let (length_mm, segments, vias) = account_additions(board, &before_uuids);
        let copper_added = segments > 0 || vias > 0;

        // The HONEST outcome: did the route lay copper, and are the two pads now in
        // the same cluster? The `route` command verifies connectivity per route
        // (an exact, cluster-correct classification). The batch path does NOT —
        // running `ConnectivityData::build` per edge over the whole board is
        // O(N·board); `report`'s single post-loop sweep is the authoritative
        // `connected` count there. So for the batch we classify from the cheap
        // copper-added signal: laid copper ⇒ `Connected` (provisionally),
        // 0 mm ⇒ `NoCopper`. [review C4]
        let status = if req.verify_connectivity {
            let from_ix = pad_idx(board, req.from);
            let to_ix = pad_idx(board, req.to);
            classify_committed(copper_added, pads_connected(board, from_ix, to_ix))
        } else if copper_added {
            RouteStatus::Connected
        } else {
            RouteStatus::NoCopper
        };
        let mut r = RouteResult::new(status, length_mm, segments, vias, shoved);
        r.vias_reused = vias_reused;
        r
    }
}

/// Resolve a `RefPin` to its `PadIdx` on the committed board (it must exist — the
/// pad was already resolved when the world was built).
fn pad_idx(board: &Board, p: RefPin) -> PadIdx {
    let (f, pi) = find_pad(board, p.refdes, p.pin)
        .unwrap_or_else(|| die(&format!("no pad {p}")));
    PadIdx::new(f, pi)
}

/// Split a cross-layer route's waypoints into (source-side leg, target-side leg).
/// `Middle` cannot occur (`route` refuses it for this shape) but is folded into
/// the source leg rather than dropped, so nothing is ever silently discarded.
fn split_waypoints_two(wps: &[Waypoint]) -> (Vec<Waypoint>, Vec<Waypoint>) {
    let mut a = Vec::new();
    let mut b = Vec::new();
    for &w in wps {
        match w.leg {
            RouteLeg::To => b.push(w),
            _ => a.push(w),
        }
    }
    (a, b)
}

/// Split a dip route's waypoints into (from-side outer, middle/dip, to-side outer).
fn split_waypoints_three(wps: &[Waypoint]) -> (Vec<Waypoint>, Vec<Waypoint>, Vec<Waypoint>) {
    let (mut a, mut m, mut b) = (Vec::new(), Vec::new(), Vec::new());
    for &w in wps {
        match w.leg {
            RouteLeg::From => a.push(w),
            RouteLeg::Middle => m.push(w),
            RouteLeg::To => b.push(w),
        }
    }
    (a, m, b)
}

/// Route a SAME-LAYER connection: both pads expose `layer` (the resolved routing
/// side, which may differ from `req.layer` when neither pad is on the requested
/// side but they share another), so it is one fixed leg `from` → `to`. The
/// minimal path — no via. [review A6]
fn run_route(board: &mut Board, req: &RouteRequest, layer: &str) -> RouteResult {
    let mut ctx = match RouteCtx::new(board, req) {
        Ok(c) => c,
        Err(unroutable) => return unroutable,
    };
    let pns_layer = pns_layer_for(layer, ctx.ccount);

    // One leg: from pad -> to pad on the requested layer. A same-layer route has
    // exactly ONE leg, so every waypoint steers it whatever leg it was tagged
    // with (`route` refuses a `--waypoint-leg` that names a leg this shape does
    // not have, so nothing can be silently dropped here). [H3.2]
    if let Err(no_path) = ctx.route_leg(
        pns_layer,
        ctx.from_anchor,
        ctx.from_id,
        req.waypoints,
        ctx.to_anchor,
        Some(ctx.to_id),
    ) {
        return no_path;
    }
    ctx.finish(board, req, false)
}

/// H3.4 — how close two vias must be to count as the SAME hole (0.001 mm, i.e.
/// 1000 IU). `--via-at`/`--via2-at` are given in mm with 3-decimal precision and
/// the placer rounds to IU, so an exact `==` would miss a re-pin of the same
/// point; anything further apart is a deliberate second hole (and would show up
/// as a `hole_to_hole` conflict if it were too close to drill).
const VIA_SAME_POINT_IU: i32 = 1_000;

/// H3.4 — remove every via this route ADDED that lands on an already-present via
/// of the SAME net at the same point (and any duplicate among the route's own new
/// vias), and return how many were dropped. Electrically a no-op — both are
/// through vias on one net at one coordinate — so connectivity is unchanged while
/// the board keeps ONE drill. A coincident via on ANOTHER net is left alone: that
/// is a genuine clearance/hole violation and belongs to the conflict guard, which
/// refuses the route and says why.
fn drop_stacked_vias(
    board: &mut Board,
    before_uuids: &std::collections::HashSet<String>,
) -> usize {
    // Existing (pre-route) vias, as (net, position).
    let mut kept: Vec<(i32, Vector2I)> = board
        .tracks
        .iter()
        .filter_map(|t| match t {
            TrackItem::Via(v) if before_uuids.contains(&track_uuid(t)) => {
                Some((v.track.connected.net_code, v.track.start))
            }
            _ => None,
        })
        .collect();

    let same = |a: Vector2I, b: Vector2I| {
        (a.x - b.x).abs() <= VIA_SAME_POINT_IU && (a.y - b.y).abs() <= VIA_SAME_POINT_IU
    };
    let mut dropped = 0usize;
    let all = std::mem::take(&mut board.tracks);
    let mut out: Vec<TrackItem> = Vec::with_capacity(all.len());
    for t in all {
        let is_new_via = matches!(&t, TrackItem::Via(_)) && !before_uuids.contains(&track_uuid(&t));
        if is_new_via {
            let TrackItem::Via(v) = &t else { unreachable!() };
            let (net, pos) = (v.track.connected.net_code, v.track.start);
            if kept.iter().any(|&(n, p)| n == net && same(p, pos)) {
                dropped += 1;
                continue;
            }
            kept.push((net, pos));
        }
        out.push(t);
    }
    board.tracks = out;
    dropped
}

/// `commit_routing` used to materialize new vias as `PcbVia::default()` —
/// through type, but with an *undefined* drill and a zero diameter (the PNS
/// via's size never made the trip; it now does, see `board_via_from_pns`). This
/// is kept as a belt-and-braces backstop: any via the commit added WITHOUT
/// geometry (identified as the board vias not present `before`) is stamped with
/// the chosen diameter/drill/span; vias that already carry geometry are left as
/// PNS produced them. Through vias span F.Cu → B.Cu, which connects ANY two copper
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
        // `commit_routing` now carries each PNS via's own geometry onto the board
        // via (notes.md E1). A via that already has a real diameter + drill is
        // either the one this route planted (already at `diameter`/`drill` — it
        // was built from the same resolved sizes) or an EXISTING via PNS shoved
        // (a relocated clone, possibly on another net/class): stamping it would
        // rewrite a shoved Power via to this net's size. Only stamp a via that
        // arrived without geometry.
        if via.width(PcbLayerId::FCu) > 0 && via.padstack.drill.size.x > 0 {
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

/// R4-09 — every net's copper on `board`, keyed by net code:
/// `(length_mm, segments, vias)`. Summed with [`track_len_mm`], the per-item
/// length `dump --net` prints, so a report built from this and a `dump` sum can
/// never disagree.
pub(crate) fn copper_by_net(tracks: &[TrackItem]) -> std::collections::HashMap<i32, (f64, usize, usize)> {
    let mut out: std::collections::HashMap<i32, (f64, usize, usize)> =
        std::collections::HashMap::new();
    for t in tracks {
        let e = out.entry(track_net(t)).or_insert((0.0, 0, 0));
        match t {
            TrackItem::Via(_) => e.2 += 1,
            _ => {
                e.1 += 1;
                e.0 += track_len_mm(t);
            }
        }
    }
    out
}

/// R4-09 — the routed net's TOTAL copper in a board's track list (not just
/// what this connection added): `(length_mm, segments, vias)`.
pub(crate) fn net_total(tracks: &[TrackItem], net: i32) -> (f64, usize, usize) {
    copper_by_net(tracks).remove(&net).unwrap_or((0.0, 0, 0))
}

/// R4-09 — the nets OTHER than `routed` whose copper this edit MOVED, measured
/// on the board (before vs after), not in the router's world.
///
/// `shoved` counts world items the router replaced, which names no net, no
/// amount and no direction — an agent watching a committed net grow 3.7x across
/// six later routes could not tell from any report that it was happening. This
/// is the board-side truth: for every other net whose length or item count
/// changed, what it was and what it now is. A route that disturbs nothing
/// returns an empty list, so the ordinary case stays silent.
/// `before` is the track list of the pre-edit board (which differs from
/// `after` only in its tracks).
fn shoved_nets(before: &[TrackItem], after: &Board, routed: i32) -> Vec<Value> {
    // A length difference below this (1 nm-ish) is float residue, not a shove.
    const EPS_MM: f64 = 1e-6;
    let (a, b) = (copper_by_net(before), copper_by_net(&after.tracks));
    let names = crate::netindex::NetIndex::build(after);
    let mut codes: Vec<i32> = a.keys().chain(b.keys()).copied().collect();
    codes.sort_unstable();
    codes.dedup();
    let mut out = Vec::new();
    for code in codes {
        if code == routed || code <= 0 {
            continue;
        }
        let (l0, s0, v0) = a.get(&code).copied().unwrap_or((0.0, 0, 0));
        let (l1, s1, v1) = b.get(&code).copied().unwrap_or((0.0, 0, 0));
        if (l1 - l0).abs() <= EPS_MM && s1 == s0 && v1 == v0 {
            continue;
        }
        out.push(json!({
            "net": names.code_name(code),
            "code": code,
            "length_before_mm": l0,
            "length_after_mm": l1,
            "delta_mm": l1 - l0,
            "segments_before": s0,
            "segments_after": s1,
            "vias_before": v0,
            "vias_after": v1,
        }));
    }
    // Biggest disturbance first.
    out.sort_by(|x, y| {
        let d = |v: &Value| v["delta_mm"].as_f64().unwrap_or(0.0).abs();
        d(y).partial_cmp(&d(x)).unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

/// R4-09 — `(net name, total length_mm, segments, vias)` for `net` on the
/// board state `board` with track list `tracks` (the name comes from the
/// board's net list, which no routing edit changes).
fn net_facts(board: &Board, tracks: &[TrackItem], net: i32) -> (String, f64, usize, usize) {
    let name = crate::netindex::NetIndex::build(board).code_name(net);
    let (l, s, v) = net_total(tracks, net);
    (name, l, s, v)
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
fn run_route_cross_layer(
    board: &mut Board,
    req: &RouteRequest,
    from_layer: &str,
    to_layer: &str,
) -> RouteResult {
    let mut ctx = match RouteCtx::new(board, req) {
        Ok(c) => c,
        Err(unroutable) => return unroutable,
    };
    let from_pns = pns_layer_for(from_layer, ctx.ccount);
    let to_pns = pns_layer_for(to_layer, ctx.ccount);

    // Which END has to cross? Leg 1 runs on `from_layer` (pad -> via) and leg 2
    // on `to_layer` (via -> pad), so the via's position decides which layer
    // carries the BULK of the connection: put it beside `to` and leg 1 is the
    // long one, beside `from` and leg 2 is.
    //
    // K1a/R4 — this used to be "beside `to`" unconditionally, which is right
    // only when the FROM pad is the one already on `--layer`. For the common
    // SMD -> through-hole shape on a 4-layer board (`U3` F.Cu-only, `U4` on
    // `*.Cu`, `--layer In1.Cu`) `route_shape` resolves CrossLayer{from: F.Cu,
    // to: In1.Cu} — so the via landed at the far end, the whole 56 mm run
    // stayed on F.Cu and the layer the agent ASKED for got a 0.88 mm stub.
    // Place it beside whichever pad is NOT already on the requested layer: the
    // end that actually has to cross. (`--via-at` still pins it explicitly, and
    // when neither pad exposes `--layer` the historic "beside `to`" stands.)
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let cross_at_from = same(to_layer, req.layer) && !same(from_layer, req.layer);
    let (via_beside, via_toward) = if cross_at_from {
        (ctx.from_anchor, ctx.to_anchor)
    } else {
        (ctx.to_anchor, ctx.from_anchor)
    };

    // Via location: explicit `--via-at`, else a short hop off that pad toward
    // the other one (keeps the hole out of the SMD pad copper).
    let via_pt = match req.via_at {
        Some((x, y)) => Vector2I::new(mm_to_iu(x), mm_to_iu(y)),
        // beside the crossing pad — at the nearest point that does not short.
        None => clear_via_point(
            board,
            &board.tracks,
            req.project,
            from_pad_net(board, req.from),
            via_beside,
            via_toward,
            ctx.via_diameter,
            ctx.via_drill,
        ),
    };

    // Two legs joined by a via: from pad -> via point (source layer), plant a
    // through via, via point -> to pad (target layer). Switching the active layer
    // to the target side before leg 2 keeps it off F.Cu (the placer's layer is
    // otherwise sticky at F.Cu, which would leave the B.Cu pad unconnected).
    //
    // H3.2 — waypoints steer the leg they were tagged for: `--waypoint-leg from`
    // (the DEFAULT here) the source-side leg, `--waypoint-leg to` the post-via
    // target-side leg. Before this every waypoint went to the source leg, so a
    // hint meant for the B.Cu half became a doubled-back F.Cu spur.
    let (wp_from, wp_to) = split_waypoints_two(req.waypoints);
    // H4 — the via is planted BEFORE the first leg so that leg ends on a real
    // item rather than a bare coordinate (see `run_route_via_inner`).
    let via_id = ctx.plant_via(board, req.from, via_pt);
    if let Err(no_path) = ctx.route_leg(
        from_pns,
        ctx.from_anchor,
        ctx.from_id,
        &wp_from,
        via_pt,
        Some(via_id),
    ) {
        return no_path;
    }
    if let Err(no_path) =
        ctx.route_leg(to_pns, via_pt, via_id, &wp_to, ctx.to_anchor, Some(ctx.to_id))
    {
        return no_path;
    }

    // NOTE: `route` lays copper ONLY — it does NOT mutate zones. The new via +
    // target-layer copper land inside the board's (now stale) copper pours, so
    // they read as zone-clearance violations until the pours are refilled. The
    // explicit `fill` command is the refill step (`fill::refill_zones`); this
    // keeps the same-layer and cross-layer paths consistent (neither touches
    // zones). Run `pcbr fill` after a cross-layer route to clear the pours.
    ctx.finish(board, req, true)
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
fn run_route_via_inner(
    board: &mut Board,
    req: &RouteRequest,
    outer_layer: &str,
    inner_layer: &str,
) -> RouteResult {
    let mut ctx = match RouteCtx::new(board, req) {
        Ok(c) => c,
        Err(unroutable) => return unroutable,
    };
    let outer_pns = pns_layer_for(outer_layer, ctx.ccount);
    let inner_pns = pns_layer_for(inner_layer, ctx.ccount);

    // A via just off each pad (toward the other), so the holes sit beside the SMD
    // pads, not in them; the inner leg runs between the two vias.
    // `via_near_target(a, b)` returns a point beside `b` (the SECOND arg, the
    // target), hopped ~1 mm toward `a`. via1 anchors leg1 (`from` → via1), so it
    // must sit beside `from`; via2 anchors leg3 (via2 → `to`), so it must sit beside
    // `to`. (Previously these were swapped: via1 was computed beside `to` and via2
    // beside `from`. With `--via-at` pinning only via1, the auto via2 then also
    // landed beside `from`, leaving BOTH vias next to the source pad — so leg3's
    // `via2 → to` had to span the whole gap on the OUTER layer and the route failed
    // to connect. The no-via-at case happened to survive the swap because the long
    // span fell on the B.Cu middle leg, but `--via-at` exposed the bug.) [via-at dip]
    // `--via-at` pins the FROM-side via (via1) — route FROM the congested pad and
    // drop its dip via into an open gap, instead of the default 1 mm hop that can
    // wedge it between fine-pitch pads (e.g. an FFC's 0.5 mm pad row).
    let net_for_vias = from_pad_net(board, req.from);
    let via1_pt = match req.via_at {
        Some((x, y)) => Vector2I::new(mm_to_iu(x), mm_to_iu(y)),
        // beside `from`, toward `to` — at the nearest point that does not short.
        None => clear_via_point(
            board,
            &board.tracks,
            req.project,
            net_for_vias,
            ctx.from_anchor,
            ctx.to_anchor,
            ctx.via_diameter,
            ctx.via_drill,
        ),
    };
    // via2 (the TO-side via) defaults to a short hop off `to`; `--via2-at` pins it,
    // so a congested LANDING (e.g. the destination pad sits in a fine-pitch row, or
    // under a crossing trace) can be escaped exactly like the FROM side. Both vias
    // can now be pinned independently.
    let via2_pt = match req.via2_at {
        Some((x, y)) => Vector2I::new(mm_to_iu(x), mm_to_iu(y)),
        // beside `to`, toward `from` — tested against a board that ALREADY holds
        // via1, so the two dip vias never land on top of each other.
        None => {
            let mut with_via1 = board.tracks.clone();
            with_via1.push(TrackItem::Via(Box::new(through_via(
                net_for_vias,
                iu_mm(via1_pt.x),
                iu_mm(via1_pt.y),
                ctx.via_diameter,
                ctx.via_drill,
            ))));
            clear_via_point(
                board,
                &with_via1,
                req.project,
                net_for_vias,
                ctx.to_anchor,
                ctx.from_anchor,
                ctx.via_diameter,
                ctx.via_drill,
            )
        }
    };

    // Three legs joined by two through vias: from pad -> via1 (outer), via1 ->
    // via2 (the decongesting INNER leg; `--waypoints` apply here), via2 -> to pad
    // (outer). Each leg starts ON the prior via, inheriting the connection's net.
    // H3.2 — a dip has THREE legs; a waypoint steers the one it was tagged for.
    // `--waypoint-leg middle` (the DEFAULT here) is the between-the-vias dip leg,
    // `from` / `to` the two outer pad-escape legs.
    let (wp_from, wp_mid, wp_to) = split_waypoints_three(req.waypoints);
    // H4 — plant BOTH vias into the world BEFORE routing any leg, so every leg
    // ends ON A REAL ITEM (`end_id = Some(via)`) instead of at a bare coordinate.
    // Routing to a bare point lets the placer stop short of it — `fix_route`
    // still returns true, the commit lands a stub that never reaches the hole,
    // and the dip reports `committed_not_connected` with copper on the board.
    // That was the automatic dip's dominant failure mode, and therefore why
    // `autoroute`'s layer retry produced nothing. The vias are on the route's own
    // net, so they are a connectable target for the placer, not an obstacle.
    let via1_id = ctx.plant_via(board, req.from, via1_pt);
    let via2_id = ctx.plant_via(board, req.from, via2_pt);
    if let Err(no_path) =
        ctx.route_leg(outer_pns, ctx.from_anchor, ctx.from_id, &wp_from, via1_pt, Some(via1_id))
    {
        return no_path;
    }
    if let Err(no_path) =
        ctx.route_leg(inner_pns, via1_pt, via1_id, &wp_mid, via2_pt, Some(via2_id))
    {
        return no_path;
    }
    if let Err(no_path) =
        ctx.route_leg(outer_pns, via2_pt, via2_id, &wp_to, ctx.to_anchor, Some(ctx.to_id))
    {
        return no_path;
    }

    // Capture the geometry we need for a possible escape repair BEFORE `finish`
    // consumes `ctx`. With `--via-at`/`--via2-at`, a dip via can be pinned several
    // mm off its pad (e.g. dropped clear below a fine-pitch FFC pad row, or out from
    // under a crossing trace). The PNS line placer, started ON a pad, will not walk a
    // long OUTER-layer stub straight through the surrounding pad row to that far
    // point — the leg commits only a short stub inside the pad keep-in, so the pad
    // never reaches the pinned via and the route reads as not-connected. We detect
    // that after commit and lay the escape as a direct outer-layer segment between
    // the pad and the pinned via.
    let from_anchor = ctx.from_anchor;
    let to_anchor = ctx.to_anchor;
    let via_width = ctx.sizes.track_width;
    let outer_layer_id = kicad_pcb::lset::Lset::name_to_layer(outer_layer).unwrap_or(PcbLayerId::FCu);
    let net_code = from_pad_net(board, req.from);
    // R3-28 — the escape repair below lays copper AFTER `finish` ran its
    // board-edge guard, so it must run that guard itself (it used not to).
    let edges = ctx.edges.clone();

    let result = ctx.finish(board, req, true);

    // Escape repair: only when the route laid copper but the two pads are not yet
    // connected. A dip via can sit far enough off its pad that the placer's in-pad
    // stub did not reach it — with `--via-at`/`--via2-at` because the agent pinned
    // it several mm away, and (H4) with the AUTO 1 mm hop because the pad is boxed
    // in and the placer would only walk a stub inside the pad keep-in. Lay a direct
    // outer-layer segment for the side(s) that fell short, so connectivity chains
    // pad → escape → via1 → inner → via2 → escape → pad.
    //
    // H4 — the repair used to be gated on the via having been PINNED, so the whole
    // automatic dip path (every `autoroute` retry) could only ever report
    // `committed_not_connected` when a pad escape fell short: that is exactly why
    // `autoroute` laid 0 vias on a 2-layer board and no inner copper on a 4-layer
    // one. It now tries the from-side escape, the to-side escape, then both, and
    // keeps the FIRST combination that actually joins the pads — the cheapest
    // repair, never more copper than the connection needs. Nothing is kept unless
    // connectivity says it worked, and the caller's conflict guard (`route`'s
    // `--allow-conflicts` gate, `autoroute`'s per-connection back-out) still
    // refuses an escape that would collide with another net.
    if matches!(result.status, RouteStatus::CommittedNotConnected) {
        let from_ix = pad_idx(board, req.from);
        let to_ix = pad_idx(board, req.to);
        let push_escape = |board: &mut Board, a: Vector2I, b: Vector2I| {
            let mut seg = kicad_pcb::pcb_track::PcbTrack {
                start: a,
                end: b,
                width: via_width,
                ..Default::default()
            };
            seg.item.layer = outer_layer_id;
            seg.item.uuid = kicad_core::kiid::Kiid::new();
            seg.connected.net_code = net_code;
            board.tracks.push(TrackItem::Track(seg));
        };
        // (from-side, to-side) — cheapest repair first, both sides last.
        //
        // R3-28 — each speculative combination is laid on a SNAPSHOT of the
        // track list and rolled back by restoring that snapshot, not by
        // `pop()`ing N times (which silently assumed the pushed segments were
        // still the last N items). Its length is no longer `result.length_mm +
        // extra_len` either: `route_one` re-measures the committed copper once,
        // for every path, the way `dump` does.
        let snapshot = board.tracks.clone();
        let identities: std::collections::HashSet<String> =
            snapshot.iter().map(track_identity).collect();
        for (do_from, do_to) in [(true, false), (false, true), (true, true)] {
            if do_from {
                push_escape(board, from_anchor, via1_pt); // from → via1
            }
            if do_to {
                push_escape(board, via2_pt, to_anchor); // via2 → to
            }
            // The escape is held to the same board-edge guard as routed copper.
            let edge_ok = edge_hits(board, &identities, &edges).is_empty();
            if edge_ok && pads_connected(board, from_ix, to_ix) {
                let mut repaired = RouteResult::new(
                    RouteStatus::Connected,
                    result.length_mm,
                    result.segments,
                    result.vias,
                    result.shoved,
                );
                repaired.vias_reused = result.vias_reused;
                return repaired;
            }
            // This combination did not close it — restore the snapshot.
            board.tracks = snapshot.clone();
        }
    }

    result
}

/// H4 — pick a CLEAR landing spot for an automatically-placed dip/cross-layer
/// via: a point beside `anchor`, hopped toward `toward`, at which dropping the
/// via adds NO inter-net conflict.
///
/// Why this exists: the fixed "1 mm toward the other pad" hop
/// ([`via_near_target`]) lands inside the neighbouring pad row of any fine-pitch
/// part (a USB-C receptacle, a QFN, an FFC), so the dip connected the pads but
/// the via shorted or violated clearance — and every guarded caller then threw
/// the whole route away. On the H4 benchmark that was the single largest cause
/// of `autoroute` never using a second layer: on pdtrigger 14 of the 21 dip
/// attempts connected and were refused purely for via-placement conflicts.
///
/// The search is a small deterministic lattice — hops of 1.0/1.75/2.5 mm along
/// the line, each with 0/±0.9 mm of perpendicular offset, nearest-and-straightest
/// first — tested with the same fast local guard `via` and `route` use. The first
/// clean point wins; if none is clean the historic 1 mm hop is returned unchanged,
/// so a caller that tolerates conflicts behaves exactly as before. Candidates
/// past half the pad-to-pad span are skipped so the via never lands beyond the
/// midpoint.
// `board` + `tracks` are one board state (its non-track fields + its track
// list), split so a caller probing a hypothetical track list need not clone the
// board; the rest are the search inputs.
#[allow(clippy::too_many_arguments)]
fn clear_via_point(
    board: &Board,
    tracks: &[TrackItem],
    project: Option<&Value>,
    net_code: i32,
    anchor: Vector2I,
    toward: Vector2I,
    diameter: i32,
    drill: i32,
) -> Vector2I {
    let fallback = via_near_target(toward, anchor);
    let dx = (toward.x - anchor.x) as f64;
    let dy = (toward.y - anchor.y) as f64;
    let span = (dx * dx + dy * dy).sqrt();
    if span < 1.0 {
        return fallback;
    }
    let (ux, uy) = (dx / span, dy / span);
    let (nx, ny) = (-uy, ux);
    // ONE probe track list, reused: the candidate via is the last track item and
    // only its position moves between candidates. Cloning the whole board (zone
    // fills included) per candidate is the kind of cost that turns a retry into
    // a runtime problem; only the tracks differ, so only they are copied.
    let mut probe = tracks.to_vec();
    probe.push(TrackItem::Via(Box::new(through_via(
        net_code, 0.0, 0.0, diameter, drill,
    ))));
    let via_ix = probe.len() - 1;
    for hop_mm in [1.0_f64, 1.75, 2.5] {
        let hop = mm_to_iu(hop_mm) as f64;
        if hop > span * 0.5 {
            break;
        }
        for perp_mm in [0.0_f64, 0.9, -0.9] {
            let perp = mm_to_iu(perp_mm) as f64;
            let p = Vector2I::new(
                anchor.x + (ux * hop + nx * perp) as i32,
                anchor.y + (uy * hop + ny * perp) as i32,
            );
            if let TrackItem::Via(v) = &mut probe[via_ix] {
                v.track.start = p;
                v.track.end = p;
            }
            if !crate::conflicts::ConflictDelta::measure_tracks(board, tracks, &probe, project)
                .increased()
            {
                return p;
            }
        }
    }
    fallback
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

/// `via` — drop ONE through via at `(x,y)` mm carrying net `net` (a net NAME or a
/// numeric code). A deterministic STITCH primitive: `route` lays NOTHING between
/// two pads already on the same net (e.g. two GND pads under a filled pour), so it
/// can't tie an ISLANDED GND pad down to the B.Cu ground plane — this commits the
/// via regardless of connectivity (subject only to the conflict guard below).
/// Place it ON an islanded pad (or over two pours), then `fill`:
/// the through via bridges F.Cu↔B.Cu, joining the island to the plane. The via
/// size comes from the single declarative authority [`resolve_via_size`]
/// (net-class via, else board-current), so a stitch matches what `route` lays —
/// fab-legal by construction after `init --fab`. `--via-size`/`--via-drill` (mm)
/// override for this one via. Snapshots before the in-place write.
///
/// D1d — CONFLICT GUARD: a via dropped on ANOTHER net's copper (a track running
/// under a stranded pad, a neighbouring pad) shorts / violates hole clearance.
/// The via is added in memory only and the inter-net conflict count around it is
/// measured before and after (`ConflictDelta::measure`, the fast local form of
/// the refilled delta `autoroute` uses); if it RISES the via is refused: nothing written, no snapshot/tag, exit 1.
/// `allow_conflicts` (`--allow-conflicts`) places it anyway with a warning.
pub fn place_via(
    board_path: &str,
    at: &str,
    net: &str,
    via_size_mm: Option<f64>,
    via_drill_mm: Option<f64>,
    allow_conflicts: bool,
    as_json: bool,
) {
    let mut board = load(board_path);
    let (x, y) = at
        .split_once(',')
        .and_then(|(a, b)| Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?)))
        .unwrap_or_else(|| die("via --at wants X,Y in mm"));
    // net: a NAME, else a numeric code.
    let code = board
        .net_info
        .net_by_name(net)
        .map(|n| n.net_code)
        .or_else(|| net.parse::<i32>().ok())
        .unwrap_or_else(|| die(&format!("via: unknown net '{net}' (give a net NAME or numeric code)")));
    // Same declarative resolution `route` uses: the stitched net's class via (the
    // durable fab seed) if set, else the board-current via, with the per-op
    // override winning. Reads the sibling project so a GND stitch on a fab board
    // lands a fab-legal hole.
    let project = crate::netclass::load_sibling_project(board_path);
    let (diameter, drill) = resolve_via_size(
        &board,
        project.as_ref(),
        code,
        via_size_mm.map(mm_to_iu),
        via_drill_mm.map(mm_to_iu),
    );

    let via = through_via(code, x, y, diameter, drill);

    // Only the track list changes, so snapshot just that (not the whole board,
    // zone fills included) as the conflict-delta baseline.
    let before_tracks = board.tracks.clone();
    board.tracks.push(TrackItem::Via(Box::new(via)));
    let delta = crate::conflicts::ConflictDelta::measure_tracks(
        &board,
        &before_tracks,
        &board.tracks,
        project.as_ref(),
    );
    drop(before_tracks);
    if delta.increased() && !allow_conflicts {
        let reason = format!(
            "a via on net '{net}' at ({x:.3}, {y:.3}) would add {} inter-net conflict(s) \
             ({}) — it lands on or too close to another net's copper; NOT placed. Move it \
             clear of other nets' tracks/pads/vias (`pcbr locate --at {x:.3},{y:.3}` shows \
             the occupant), or pass --allow-conflicts to place it anyway.",
            delta.added(),
            delta.summary()
        );
        if as_json {
            let mut doc = json!({
                "placed": false,
                "status": "refused_conflict",
                "reason": reason,
                "net": net, "code": code, "at": [x, y],
                "diameter_mm": iu_mm(diameter), "drill_mm": iu_mm(drill),
            });
            delta.put(&mut doc);
            println!("{}", serde_json::to_string_pretty(&doc).unwrap());
        } else {
            println!("via: REFUSED_CONFLICT — {reason}");
        }
        std::process::exit(1);
    }
    if delta.increased() {
        eprintln!(
            "via: WARNING --allow-conflicts: placing a via that adds {} inter-net conflict(s) \
             ({}); run `pcbr conflicts` to see them",
            delta.added(),
            delta.summary()
        );
    }

    state_tag::seed_baseline(board_path);
    write_board(&board, board_path);
    let minted = state_tag::mint(board_path, "via", &format!("net={net} at={x:.3},{y:.3}"));

    if as_json {
        let mut doc = json!({
            "placed": true,
            "status": "placed",
            "net": net, "code": code, "at": [x, y],
            "diameter_mm": iu_mm(diameter), "drill_mm": iu_mm(drill),
        });
        delta.put(&mut doc);
        state_tag::put(&mut doc, &minted);
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "via: through via on net '{net}' at ({x:.3}, {y:.3}) — run `pcbr fill` to tie it into the pours"
        );
        println!("{}", state_tag::line(&minted));
    }
}

/// A THROUGH via (F.Cu→B.Cu) at `(x, y)` mm on net `code` with the given
/// diameter / drill (IU) and a fresh uuid — the item `place_via` commits (shared
/// with the conflict-guard cross-validation tests).
pub(crate) fn through_via(code: i32, x: f64, y: f64, diameter: i32, drill: i32) -> kicad_pcb::pcb_track::PcbVia {
    use kicad_core::kiid::Kiid;
    use kicad_pcb::pcb_track::PcbVia;
    let pt = Vector2I::new(mm_to_iu(x), mm_to_iu(y));
    // `PcbVia::default()` is already a THROUGH via (F.Cu→B.Cu drill); stamp the
    // location, net, fresh uuid, and the resolved diameter/drill onto it.
    let mut via = PcbVia::default();
    via.track.start = pt;
    via.track.end = pt;
    via.track.connected.net_code = code;
    via.track.item.uuid = Kiid::new();
    via.track.width = diameter;
    via.padstack.drill.start = Some(PcbLayerId::FCu);
    via.padstack.drill.end = Some(PcbLayerId::BCu);
    via.padstack.drill.size = Vector2I::new(drill, drill);
    via.padstack.copper_layer_mut(PcbLayerId::FCu).shape.size = Vector2I::new(diameter, diameter);
    via
}

/// §8.7/§12 — remove the SINGLE via nearest a coordinate (the inverse of
/// `place_via`), so an agent can dedup a co-located via or delete a stray one
/// WITHOUT `rip --net`'s whole-net wipe. Picks the closest via to (x, y); with
/// `net` set, only vias on that net are considered (so a coincident other-net
/// via is never deleted by accident). The via must lie within a small tolerance
/// of the point (its own radius, min 0.5 mm) so a far-away click is a no-op
/// error rather than removing an unrelated via. Snapshots before the write.
pub fn remove_via(board_path: &str, at: &str, net: Option<&str>, as_json: bool) {
    let mut board = load(board_path);
    let (x, y) = at
        .split_once(',')
        .and_then(|(a, b)| Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?)))
        .unwrap_or_else(|| die("--at wants X,Y in mm"));

    // Optional net filter → code.
    let want_code = net.map(|n| {
        let idx = crate::netindex::NetIndex::build(&board);
        idx.resolve(n)
    });

    // Find the closest via (optionally net-filtered) to the point.
    let mut best: Option<(usize, f64)> = None;
    for (i, t) in board.tracks.iter().enumerate() {
        let TrackItem::Via(v) = t else { continue };
        if let Some(code) = want_code {
            if v.track.connected.net_code != code {
                continue;
            }
        }
        let c = v.track.start;
        let d = ((iu_mm(c.x) - x).powi(2) + (iu_mm(c.y) - y).powi(2)).sqrt();
        // Tolerance: the via's own radius, but at least 0.5 mm so a click that
        // is "on" the via (within its footprint) always matches.
        let tol = (iu_mm(v.track.width).max(0.0) / 2.0).max(0.5);
        if d <= tol && best.map(|b| d < b.1).unwrap_or(true) {
            best = Some((i, d));
        }
    }

    let Some((idx_rm, dist)) = best else {
        die(&format!(
            "remove-via: no via at ({x:.3}, {y:.3}){} (within tolerance)",
            net.map(|n| format!(" on net '{n}'")).unwrap_or_default()
        ));
    };
    let removed_code = match &board.tracks[idx_rm] {
        TrackItem::Via(v) => v.track.connected.net_code,
        _ => 0,
    };
    let removed_net = crate::netindex::NetIndex::build(&board).code_name(removed_code);

    state_tag::seed_baseline(board_path);
    board.tracks.remove(idx_rm);
    write_board(&board, board_path);
    let minted = state_tag::mint(board_path, "remove-via", &format!("net={removed_net} at={x:.3},{y:.3}"));

    if as_json {
        let mut doc = json!({
            "removed": 1,
            "at": [x, y],
            "net": removed_net,
            "code": removed_code,
            "dist_mm": dist,
        });
        state_tag::put(&mut doc, &minted);
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "remove-via: removed 1 via on net '{removed_net}' near ({x:.3}, {y:.3}) ({dist:.3} mm away) — run `pcbr fill` to re-pour"
        );
        println!("{}", state_tag::line(&minted));
    }
}

// ---------------------------------------------------------------------------
// remove-track [H1.3] — deleting ONE segment
// ---------------------------------------------------------------------------

/// Perpendicular distance (mm) from `(x, y)` to the segment `a`–`b` (mm).
pub(crate) fn point_seg_dist_mm(x: f64, y: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= f64::EPSILON {
        0.0
    } else {
        (((x - ax) * dx + (y - ay) * dy) / len2).clamp(0.0, 1.0)
    };
    (x - (ax + t * dx)).hypot(y - (ay + t * dy))
}

/// The geometry of a track/arc for the point query: `(start, end, width, layer)`
/// in mm/IU. An arc is approximated by its start→mid→end chord pair (the query
/// only needs "is the click on this item").
/// `(polyline points mm, width mm, layer, net code)` of one track item.
type TrackGeometry = (Vec<(f64, f64)>, f64, PcbLayerId, i32);

fn track_geometry(t: &TrackItem) -> Option<TrackGeometry> {
    match t {
        TrackItem::Track(x) => Some((
            vec![
                (iu_mm(x.start.x), iu_mm(x.start.y)),
                (iu_mm(x.end.x), iu_mm(x.end.y)),
            ],
            iu_mm(x.width),
            x.item.layer,
            x.connected.net_code,
        )),
        TrackItem::Arc(x) => Some((
            vec![
                (iu_mm(x.track.start.x), iu_mm(x.track.start.y)),
                (iu_mm(x.mid.x), iu_mm(x.mid.y)),
                (iu_mm(x.track.end.x), iu_mm(x.track.end.y)),
            ],
            iu_mm(x.track.width),
            x.track.item.layer,
            x.track.connected.net_code,
        )),
        // Vias are `remove-via`'s business, not `remove-track`'s.
        TrackItem::Via(_) => None,
    }
}

/// §H1.3 — remove the SINGLE track/arc segment under a point, the `remove-via`
/// precedent applied to the other half of the copper.
///
/// `rip --connection` can leave orphan fragments (agents saw a 0.127 mm and a
/// 0.07 mm stub inside a pad); a leftover stub is a DRC `unconnected_items`
/// error while `status` reports 0 unconnected, and with no command to delete one
/// segment an agent had to hand-edit the `.kicad_pcb`. This deletes exactly one:
/// the segment whose body is nearest `(x, y)`, optionally filtered by `--layer`
/// (so two stacked segments on F.Cu/B.Cu are distinguishable) and `--net`.
/// Ties resolve to the lowest track index, so repeated calls are deterministic.
/// The point must be within the segment's own half-width (min 0.1 mm) — a click
/// off the copper is an error, never a guess. Snapshots before the write.
pub fn remove_track(
    board_path: &str,
    at: &str,
    layer: Option<&str>,
    net: Option<&str>,
    dry_run: bool,
    force: bool,
    as_json: bool,
) {
    let mut board = load(board_path);
    let (x, y) = at
        .split_once(',')
        .and_then(|(a, b)| Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?)))
        .unwrap_or_else(|| die("--at wants X,Y in mm"));

    let want_layer = layer.map(|name| {
        kicad_pcb::lset::Lset::name_to_layer(name)
            .filter(|l| l.as_i32() >= 0)
            .unwrap_or_else(|| die(&format!("--layer {name}: unknown layer")))
    });
    let want_code = net.map(|n| crate::netindex::NetIndex::build(&board).resolve(n));

    // R3-33 — collect EVERY candidate under the point, not just the winner: the
    // agent that deleted a live 20.9 mm +3V3 trace had a 0.026 mm stub and that
    // trace both under the same point, and no way to see the second one coming.
    let names = crate::netindex::NetIndex::build(&board);
    let mut cands: Vec<(usize, f64, f64)> = Vec::new(); // (index, distance, length)
    for (i, t) in board.tracks.iter().enumerate() {
        let Some((pts, width, lay, code)) = track_geometry(t) else { continue };
        if want_layer.map(|l| l != lay).unwrap_or(false) {
            continue;
        }
        if want_code.map(|c| c != code).unwrap_or(false) {
            continue;
        }
        let d = pts
            .windows(2)
            .map(|w| point_seg_dist_mm(x, y, w[0].0, w[0].1, w[1].0, w[1].1))
            .fold(f64::INFINITY, f64::min);
        let tol = (width / 2.0).max(0.1);
        if d <= tol {
            let len: f64 = pts.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum();
            cands.push((i, d, len));
        }
    }
    // Nearest first; on a near-tie (both under the point) the SHORTER one wins —
    // that is the orphan stub this command exists to clear, and it is what an
    // agent clicking the same point twice expects to go first.
    cands.sort_by(|a, b| {
        if (a.1 - b.1).abs() <= 0.01 {
            a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal)
        } else {
            a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal)
        }
    });

    let Some(&(idx_rm, dist, length)) = cands.first() else {
        die(&format!(
            "remove-track: no track/arc segment at ({x:.3}, {y:.3}){}{} (the point must lie ON \
             the copper — `pcbr dump --net N` lists every segment's endpoints)",
            layer.map(|l| format!(" on {l}")).unwrap_or_default(),
            net.map(|n| format!(" on net '{n}'")).unwrap_or_default(),
        ));
    };

    let (pts, width, lay, code) = track_geometry(&board.tracks[idx_rm]).unwrap();
    let removed_net = names.code_name(code);
    let layer_name = kicad_pcb::lset::Lset::name(lay);
    let kind = if matches!(board.tracks[idx_rm], TrackItem::Arc(_)) { "arc" } else { "segment" };
    let describe = |i: usize, d: f64, l: f64| {
        let (p, w, la, c) = track_geometry(&board.tracks[i]).unwrap();
        json!({
            "kind": if matches!(board.tracks[i], TrackItem::Arc(_)) { "arc" } else { "segment" },
            "net": names.code_name(c),
            "code": c,
            "layer": kicad_pcb::lset::Lset::name(la),
            "width_mm": w,
            "length_mm": l,
            "start": [p[0].0, p[0].1],
            "end": [p[p.len() - 1].0, p[p.len() - 1].1],
            "dist_mm": d,
        })
    };
    let candidates: Vec<Value> = cands.iter().map(|&(i, d, l)| describe(i, d, l)).collect();
    let ambiguous = cands.len() > 1;
    // GENUINELY ambiguous: a second candidate is just as near AND of comparable
    // length, so "the nearest" does not identify one piece of copper. (A stub
    // sitting on top of a long trace is NOT this case — that is what the
    // shortest-wins tie-break above is for, and refusing it would have made the
    // trailcam agent pass --force on the very call that was correct.)
    let ambiguous_pick = cands
        .get(1)
        .map(|&(_, d2, l2)| (d2 - dist).abs() <= 0.01 && l2 <= length * 1.5)
        .unwrap_or(false);

    // R3-33 — REFUSE a cut that is not a stub unless the caller says so.
    //
    // Why 1.0 mm: this command exists to clear the fragments `rip` orphans —
    // the ones agents measured were 0.026, 0.07 and 0.127 mm, and a pad-escape
    // stub is well under a millimetre at any normal pitch. A candidate longer
    // than that is a real conductor, and deleting one by accident (the trailcam
    // incident) costs more than one extra call. `--dry-run` shows what would go;
    // `--force` deletes it anyway.
    let too_long = length > STUB_MAX_MM;
    if (too_long || ambiguous_pick) && !force && !dry_run {
        let reason = if too_long {
            format!(
                "the nearest copper at ({x:.3}, {y:.3}) is a {length:.3} mm {kind} on net \
                 '{removed_net}' [{layer_name}] — that is a CONDUCTOR, not the sub-{STUB_MAX_MM:.1} mm \
                 orphan stub `remove-track` is for{}. NOT removed. Run with --dry-run to see exactly \
                 what would go, narrow it with --net/--layer, or pass --force to delete it anyway \
                 (`undo` restores the previous state).",
                if ambiguous {
                    format!(", and {} candidate(s) lie under that point", cands.len())
                } else {
                    String::new()
                }
            )
        } else {
            format!(
                "{} candidate(s) lie under ({x:.3}, {y:.3}) and the nearest two are equally close \
                 and of comparable length, so the point does not identify ONE piece of copper. \
                 NOT removed. Narrow it with --net/--layer, pick a point that is only on the \
                 segment you mean (`pcbr dump --net N` lists every endpoint), use --dry-run to \
                 see the candidates, or pass --force to delete the nearest anyway.",
                cands.len()
            )
        };
        if as_json {
            let doc = json!({
                "removed": 0,
                "status": if too_long { "refused_not_a_stub" } else { "refused_ambiguous" },
                "reason": reason,
                "at": [x, y],
                "ambiguous": ambiguous,
                "would_remove": describe(idx_rm, dist, length),
                "candidates": candidates,
            });
            println!("{}", serde_json::to_string_pretty(&doc).unwrap());
        } else {
            println!(
                "remove-track: {} — {reason}",
                if too_long { "REFUSED_NOT_A_STUB" } else { "REFUSED_AMBIGUOUS" }
            );
            for c in &candidates {
                println!("  candidate: {c}");
            }
        }
        std::process::exit(2);
    }

    if dry_run {
        // R3-33 — say exactly what WOULD be removed, before anything is cut.
        if as_json {
            let doc = json!({
                "removed": 0,
                "dry_run": true,
                "status": if too_long {
                    "would_refuse_not_a_stub"
                } else if ambiguous_pick {
                    "would_refuse_ambiguous"
                } else {
                    "would_remove"
                },
                "at": [x, y],
                "ambiguous": ambiguous,
                "ambiguous_pick": ambiguous_pick,
                "would_remove": describe(idx_rm, dist, length),
                "candidates": candidates,
                "reason": if too_long {
                    format!(
                        "this {length:.3} mm {kind} is longer than the {STUB_MAX_MM:.1} mm stub \
                         threshold — without --dry-run this command would REFUSE it; pass --force \
                         to remove it."
                    )
                } else {
                    format!("would remove 1 {kind}, {length:.3} mm on net '{removed_net}'.")
                },
            });
            println!("{}", serde_json::to_string_pretty(&doc).unwrap());
        } else {
            println!(
                "remove-track: [dry-run] would remove 1 {kind} on net '{removed_net}' \
                 [{layer_name}] ({:.3},{:.3})->({:.3},{:.3}) len={length:.3} mm w={width:.3} mm \
                 ({dist:.3} mm from the point); nothing was deleted",
                pts[0].0,
                pts[0].1,
                pts[pts.len() - 1].0,
                pts[pts.len() - 1].1,
            );
            if ambiguous {
                println!(
                    "  {} candidate(s) lie under that point — narrow with --net/--layer:",
                    cands.len()
                );
                for c in &candidates {
                    println!("  candidate: {c}");
                }
            }
            if too_long {
                println!(
                    "  NOTE: at {length:.3} mm this is not a stub; the real run would REFUSE it \
                     (pass --force)"
                );
            }
        }
        return;
    }

    state_tag::seed_baseline(board_path);
    board.tracks.remove(idx_rm);
    write_board(&board, board_path);
    let minted = state_tag::mint(
        board_path,
        "remove-track",
        &format!("net={removed_net} at={x:.3},{y:.3}"),
    );

    if as_json {
        let mut doc = json!({
            "removed": 1,
            "kind": kind,
            "at": [x, y],
            "net": removed_net,
            "code": code,
            "layer": layer_name,
            "width_mm": width,
            "length_mm": length,
            "start": [pts[0].0, pts[0].1],
            "end": [pts[pts.len() - 1].0, pts[pts.len() - 1].1],
            "dist_mm": dist,
            "ambiguous": ambiguous,
            "candidates": candidates,
            "forced": force && too_long,
        });
        state_tag::put(&mut doc, &minted);
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "remove-track: removed 1 {kind} on net '{removed_net}' [{layer_name}] \
             ({:.3},{:.3})->({:.3},{:.3}) len={length:.3} mm w={width:.3} mm \
             ({dist:.3} mm from the point)",
            pts[0].0,
            pts[0].1,
            pts[pts.len() - 1].0,
            pts[pts.len() - 1].1,
        );
        println!("{}", state_tag::line(&minted));
    }
}

/// R3-33 — the longest copper `remove-track` will delete without `--force`.
/// `remove-track` is the orphan-stub tool (`rip`'s leftovers measured 0.026 to
/// 0.127 mm); anything longer is a conductor and gets an explicit refusal.
pub(crate) const STUB_MAX_MM: f64 = 1.0;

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
/// pad does not exist OR is on no enabled copper layer at all — a STRUCTURAL miss
/// the caller turns into an `Unroutable` result (not a `die`) so a batch keeps
/// going. [review C1]
///
/// Preference order: `wanted` if exposed; else F.Cu, then B.Cu, then the first
/// enabled inner copper layer the pad is on. On a 2-layer board only F.Cu/B.Cu
/// can be enabled, so this reduces to the historic F.Cu/B.Cu behaviour exactly.
fn pad_outer_layer(board: &Board, p: RefPin, wanted: &str) -> Option<String> {
    let (f, pi) = find_pad(board, p.refdes, p.pin)?;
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
/// outer layer (preferring `req.layer`), dispatches same-layer vs cross-layer
/// (via) vs inner-dip, and returns the result plus a human report-layer string
/// ("F.Cu" or "F.Cu->B.Cu"). On success `board` carries the committed copper.
///
/// A STRUCTURAL miss — a pad on no enabled copper layer (here) or with no PNS
/// copper anchor (inside `RouteCtx::new`) — returns an `Unroutable` result rather
/// than `die`ing, so a batch caller (`autoroute`/`route-net`) records this one
/// connection and keeps the routes it already laid. [review C1]
pub(crate) fn route_one(board: &mut Board, req: &RouteRequest) -> (RouteResult, String) {
    let shape = match route_shape(board, req.from, req.to, req.layer) {
        Ok(s) => s,
        Err(reason) => return (RouteResult::unroutable(reason), req.layer.to_string()),
    };

    // R3-28 — the uuids on the board BEFORE this attempt. Everything the attempt
    // is answerable for is measured against this ONE snapshot, at the ONE place
    // every routing path funnels through, so the three `run_route*` paths (and
    // the dip's escape repair) can never report their copper differently.
    let before_uuids: std::collections::HashSet<String> =
        board.tracks.iter().map(track_uuid).collect();
    let net = from_pad_net(board, req.from);

    let mut result = match &shape {
        // Same home pads, dipped middle leg: home → via → req.layer → via → home.
        RouteShape::Dip { outer, inner } => run_route_via_inner(board, req, outer, inner),
        // Cross-layer: route both sides and drop a through via to bridge them.
        RouteShape::CrossLayer { from, to } => run_route_cross_layer(board, req, from, to),
        // Same-layer: the original single-layer path, unchanged. (Both pads
        // expose it; it may differ from `req.layer` if neither pad was on the
        // requested side.)
        RouteShape::SameLayer { layer } => run_route(board, req, layer),
    };

    // R3-27 / R3-28 — the honest accounting tail, run once for every path.
    //
    // R3-27: take the shortest pad-to-pad path through the copper THIS attempt
    // added on THIS net, and trim whatever hangs off it (a spur out to an
    // abandoned waypoint, the redundant half of a closed copper ring) before
    // anything downstream can see it. Trimming only ever REMOVES copper, so it
    // cannot introduce a conflict or an edge violation; connectivity is
    // re-verified and the untrimmed copper restored if the trim broke it.
    //
    // R3-28: then re-measure `length_mm`/`segments`/`vias` from the copper the
    // board actually carries on this net — the same items, summed the same way,
    // that `dump --net` lists. (`account_additions` counted every new track item
    // regardless of net, and `commit_routing` re-adds each SHOVED item under a
    // fresh uuid, so a neighbour's shoved copper was billed to this connection.)
    if matches!(
        result.status,
        RouteStatus::Connected | RouteStatus::CommittedNotConnected | RouteStatus::NoCopper
    ) {
        let from_ix = pad_idx(board, req.from);
        let to_ix = pad_idx(board, req.to);
        let mut path = crate::route_path::connection_path(board, &before_uuids, net, from_ix, to_ix);
        if req.verify_connectivity && result.status == RouteStatus::Connected {
            if let Some(p) = &path {
                let laid = crate::route_path::net_copper(board, &before_uuids, net).0;
                if laid > p.length_mm + STRAY_COPPER_MM {
                    let snapshot = board.tracks.clone();
                    let trimmed = crate::route_path::trim_to_path(board, p);
                    if pads_connected(board, from_ix, to_ix) {
                        result.trimmed = trimmed;
                        // The path indices refer to the pre-trim track list —
                        // re-derive it over the trimmed copper.
                        path = crate::route_path::connection_path(
                            board,
                            &before_uuids,
                            net,
                            from_ix,
                            to_ix,
                        );
                    } else {
                        board.tracks = snapshot;
                    }
                }
            }
        }
        let (length_mm, segments, vias) =
            crate::route_path::net_copper(board, &before_uuids, net);
        result.length_mm = length_mm;
        result.segments = segments;
        result.vias = vias;
        result.copper_added = segments > 0 || vias > 0;
        result.path = path;
        // The reason quotes the length, so rebuild it from the honest number.
        if matches!(
            result.status,
            RouteStatus::Connected | RouteStatus::CommittedNotConnected
        ) {
            result.reason = reason_for(result.status, result.length_mm);
        }
        // Copper that measured as nothing is a `no_copper` miss, whatever the
        // pre-measurement classification said. (In the batch path `Connected` is
        // provisional — it was derived from the old any-net copper tally, so a
        // connection whose "copper" was really a neighbour's shove reported as a
        // success. Only the per-route verified `Connected` is authoritative.)
        if (result.status == RouteStatus::CommittedNotConnected
            || (result.status == RouteStatus::Connected && !req.verify_connectivity))
            && !result.copper_added
        {
            result.status = RouteStatus::NoCopper;
            result.reason = reason_for(RouteStatus::NoCopper, 0.0);
        }
    }

    // R3-15 — the ONE choke point every routing path funnels through, so a miss
    // is named here once instead of at each of the three `run_route*` tails.
    annotate_blockers(board, req, &shape, &mut result);

    (result, shape.report_layer())
}

/// R3-27 — how much copper off the connecting path is worth trimming. Below
/// this (1 µm) the difference is the floating-point residue of measuring the
/// same copper two ways, not a spur.
const STRAY_COPPER_MM: f64 = 0.001;

/// H3.2 / H3.3 — the SHAPE a `route` request resolves to: how many legs it has,
/// which layer each runs on, and therefore how many vias it plants and which
/// via-position flags can apply. `route_one` dispatches on it and the `route`
/// command validates the CLI flags against it BEFORE anything is committed, so a
/// `--via-at` / `--via2-at` / `--waypoint-leg` that cannot apply is refused with
/// a reason instead of being silently ignored.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RouteShape {
    /// Both pads expose one copper layer and that is where the route runs: ONE
    /// leg, NO via.
    SameLayer { layer: String },
    /// The pads are on different copper layers: TWO legs joined by ONE through
    /// via (`--via-at` pins it; there is no second via to pin).
    CrossLayer { from: String, to: String },
    /// Both pads share an outer layer but `--layer` names a different enabled
    /// copper layer: THREE legs joined by TWO through vias (`--via-at` pins the
    /// from-side via1, `--via2-at` the to-side via2).
    Dip { outer: String, inner: String },
}

impl RouteShape {
    /// The human report string (`F.Cu`, `F.Cu->B.Cu`, `F.Cu->In1.Cu->F.Cu`).
    fn report_layer(&self) -> String {
        match self {
            RouteShape::SameLayer { layer } => layer.clone(),
            RouteShape::CrossLayer { from, to } => format!("{from}->{to}"),
            RouteShape::Dip { outer, inner } => format!("{outer}->{inner}->{outer}"),
        }
    }

    /// How many through vias this shape plants.
    pub(crate) fn via_count(&self) -> usize {
        match self {
            RouteShape::SameLayer { .. } => 0,
            RouteShape::CrossLayer { .. } => 1,
            RouteShape::Dip { .. } => 2,
        }
    }

    /// The leg an unqualified `--waypoints` hint steers, and the layer that leg
    /// runs on. DOCUMENTED CONTRACT (H3.2):
    ///
    /// * same-layer — the only leg, on the routed layer;
    /// * cross-layer — the FROM-side leg, on the from-pad's layer (pass
    ///   `--waypoint-leg to` for the post-via leg);
    /// * dip — the MIDDLE (between-the-vias) leg, on the dip layer (pass
    ///   `--waypoint-leg from`/`to` for the outer pad-escape legs).
    pub(crate) fn default_waypoint_leg(&self) -> RouteLeg {
        match self {
            RouteShape::SameLayer { .. } => RouteLeg::From,
            RouteShape::CrossLayer { .. } => RouteLeg::From,
            RouteShape::Dip { .. } => RouteLeg::Middle,
        }
    }

    /// The copper layer a given leg runs on, or `None` when this shape has no
    /// such leg.
    pub(crate) fn leg_layer(&self, leg: RouteLeg) -> Option<&str> {
        match (self, leg) {
            (RouteShape::SameLayer { layer }, RouteLeg::From) => Some(layer),
            (RouteShape::SameLayer { .. }, _) => None,
            (RouteShape::CrossLayer { from, .. }, RouteLeg::From) => Some(from),
            (RouteShape::CrossLayer { to, .. }, RouteLeg::To) => Some(to),
            (RouteShape::CrossLayer { .. }, RouteLeg::Middle) => None,
            (RouteShape::Dip { outer, .. }, RouteLeg::From | RouteLeg::To) => Some(outer),
            (RouteShape::Dip { inner, .. }, RouteLeg::Middle) => Some(inner),
        }
    }
}

/// Resolve the [`RouteShape`] of a connection without routing it: which copper
/// layer each pad is reachable on (preferring `req_layer`) and whether that makes
/// the route a single leg, a cross-layer via bridge, or a dip. `Err` carries the
/// STRUCTURAL miss message (a pad on no enabled copper layer / no such pad).
pub(crate) fn route_shape(
    board: &Board,
    from: RefPin,
    to: RefPin,
    req_layer: &str,
) -> Result<RouteShape, String> {
    // Resolve each pad to the outer copper layer we'll route it on. `req_layer`
    // is the preferred side; a pad that doesn't expose it falls back to the
    // side it IS on (which is what triggers a cross-layer route + via). A pad on
    // no enabled copper layer (or that doesn't exist) is structurally unroutable.
    let from_layer = pad_outer_layer(board, from, req_layer)
        .ok_or_else(|| format!("pad {from} is on no enabled copper layer; cannot route it"))?;
    let to_layer = pad_outer_layer(board, to, req_layer)
        .ok_or_else(|| format!("pad {to} is on no enabled copper layer; cannot route it"))?;

    if from_layer != to_layer {
        return Ok(RouteShape::CrossLayer { from: from_layer, to: to_layer });
    }
    // Dip: both pads sit on the SAME home layer, but the agent asked to route on a
    // DIFFERENT enabled copper layer (which neither SMD pad exposes, so
    // `pad_outer_layer` fell back to the home layer). Drop two through vias and run
    // the middle leg on the requested layer rather than mazing on the congested
    // home layer — the PNS placer won't move an SMD→SMD net off its home layer on
    // its own. This covers BOTH an INNER layer (4-layer In{n}.Cu) AND B.Cu (the
    // 2-layer SMD→SMD crossing: F.Cu → via → B.Cu → via → F.Cu), which is what lets
    // a 2-layer board route the connections that won't fit on F.Cu.
    let req_layer_enabled = kicad_pcb::lset::Lset::name_to_layer(req_layer)
        .map(|l| l.is_copper() && board.enabled_layers().test(l))
        .unwrap_or(false);
    if req_layer_enabled && from_layer != req_layer {
        return Ok(RouteShape::Dip { outer: from_layer, inner: req_layer.to_string() });
    }
    Ok(RouteShape::SameLayer { layer: from_layer })
}

// ---------------------------------------------------------------------------
// Path-quality reporting: detour ratio (D4) and waypoint visits (D3d)
// ---------------------------------------------------------------------------

/// D4 — a connection is flagged as an EGREGIOUS detour when its routed length is
/// at least this multiple of the straight-line pad-to-pad distance …
///
/// Why 2.0: octilinear (0/45/90°) routing between two points costs at most
/// 1/cos(22.5°) ≈ 1.08× the straight line, and walking around a single
/// obstacle typically adds well under 50 %; the notes' measured good route was
/// 14.35 mm for pads 13.66 mm apart (1.05×). At 2× the path is at least as long
/// as a full out-and-back past the target — it went AROUND something big (the
/// notes' order-ruined route was 57.16 / 13.66 = 4.18×).
pub(crate) const DETOUR_FLAG_RATIO: f64 = 2.0;
/// … AND the excess (routed − straight) is at least this many mm. A ratio alone
/// over-flags very short links, where the fixed pad-escape jog dominates (a
/// 1 mm link laid as 2.5 mm is 2.5× but perfectly normal); 3 mm of excess is more
/// than a pad escape on both ends at typical 0.5–1.27 mm pitches.
pub(crate) const DETOUR_FLAG_EXCESS_MM: f64 = 3.0;

/// R6-01 — the SECOND way in: the absolute copper (routed − straight, mm) at
/// which a connection is flagged whatever its ratio.
///
/// A ratio-only flag is blind on exactly the connections where wrapping costs
/// the most. The ratio is scale-free, so a LONG connection can waste an
/// enormous amount of copper and stay under 2.0x: the round-5 autoroute agent
/// measured the round-4 trailcam camera bus at 103.0 mm laid for pads 51.6 mm
/// apart — **+51.4 mm of copper, 1.996x** — and the pass reported
/// `excessive_detours: 0`. An agent gating on that counter would have passed a
/// board full of wraps.
///
/// Why 20 mm, and why with a ratio floor — MEASURED over 98 real routed
/// connections (the round-5 agent's two full trailcam `autoroute` passes, its
/// good inner-layer re-route of the 20-connection camera bus, and the finished
/// round-4 smoke555 board measured connection-by-connection with
/// `rip --connection --dry-run`). Sweeping the threshold over those 98, counting
/// rows the 2.0x rule does NOT already flag:
///
/// ```text
///                 +5mm  +10mm  +15mm  +20mm  +25mm  +30mm
///   no floor       11      6      2      2      2      0
///   >= 1.35x        2      2      2      2      2      0
/// ```
///
///  * **30 mm is too high**: it flags nothing at all on the only boards that
///    have wraps — the two real ones are +25.9 mm (1.98x) and +25.4 mm (1.80x),
///    both on trailcam's SD bus, and both are genuine wraps worth a look;
///  * **15–25 mm all behave identically**, so 20 is the middle of a plateau
///    rather than a number balanced on a data point (25 would flag/unflag those
///    two rows on a 0.5 mm wobble);
///  * the verified motivating case — 103.0 mm for 51.6 mm, +51.4 mm at 1.996x —
///    is caught with room to spare;
///  * **without the ratio floor, 10 mm would flag 6 of 98**, including
///    CAM_PCLK (71.2 mm for 57.6 mm, 1.24x), CAM_HREF (1.18x) and CAM_D4
///    (1.32x) — all from the agent's own GOOD hand-route of that bus. That is
///    the "fires on every board" failure mode, and it is why
///    [`DETOUR_FLAG_ABS_RATIO`] exists.
pub(crate) const DETOUR_FLAG_ABS_EXCESS_MM: f64 = 20.0;
/// R6-01 — … AND a modest ratio floor for that absolute rule, so a connection
/// that is merely LONG is not flagged for being routed efficiently: a 100 mm
/// straight run laid as 120 mm is 1.2x and is the best anyone will do.
///
/// Same number as [`crate::autoroute::DIP_TRY_RATIO`] and for the same measured
/// reason: a good route of the trailcam camera bus on an empty layer measured
/// 1.02x–1.33x, so at 1.35x the path is demonstrably going around something.
/// Below this floor the excess is the price of the distance, not of a wrap.
pub(crate) const DETOUR_FLAG_ABS_RATIO: f64 = crate::autoroute::DIP_TRY_RATIO;

/// The detour of one routed connection: `ratio = length_mm / straight_mm` (the
/// routed length as reported in `length_mm`, over the straight-line pad-centre
/// distance), `None` when nothing was laid or the pads coincide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Detour {
    pub(crate) straight_mm: f64,
    pub(crate) ratio: Option<f64>,
    pub(crate) excessive: bool,
}

/// Which of the two flag rules fired (for the text warning).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DetourRule {
    /// >= [`DETOUR_FLAG_RATIO`] AND >= [`DETOUR_FLAG_EXCESS_MM`] of excess.
    Ratio,
    /// >= [`DETOUR_FLAG_ABS_EXCESS_MM`] of excess at >= [`DETOUR_FLAG_ABS_RATIO`].
    Absolute,
}

/// R6-01 — the flag is now a disjunction: the historic RATIO rule, OR the
/// absolute-excess rule that sees a long, low-ratio wrap. `None` = not flagged.
fn detour_rule(length_mm: f64, straight_mm: f64, ratio: Option<f64>) -> Option<DetourRule> {
    let r = ratio?;
    let excess = length_mm - straight_mm;
    if r >= DETOUR_FLAG_RATIO && excess >= DETOUR_FLAG_EXCESS_MM {
        Some(DetourRule::Ratio)
    } else if excess >= DETOUR_FLAG_ABS_EXCESS_MM && r >= DETOUR_FLAG_ABS_RATIO {
        Some(DetourRule::Absolute)
    } else {
        None
    }
}

pub(crate) fn detour(length_mm: f64, straight_mm: f64) -> Detour {
    let ratio = (length_mm > 0.0 && straight_mm > 1e-6).then(|| length_mm / straight_mm);
    let excessive = detour_rule(length_mm, straight_mm, ratio).is_some();
    Detour { straight_mm, ratio, excessive }
}

impl Detour {
    /// Insert `straight_mm` / `detour_ratio` (null when nothing was laid) /
    /// `detour_excessive` into a JSON report object.
    pub(crate) fn put(&self, doc: &mut Value) {
        doc["straight_mm"] = json!(self.straight_mm);
        doc["detour_ratio"] = json!(self.ratio);
        doc["detour_excessive"] = json!(self.excessive);
    }

    /// The text flag for an egregious detour (None when not excessive). R6-01 —
    /// it names WHICH rule fired, because the two mean different things: the
    /// ratio rule is a short link that went round the houses, the absolute rule
    /// is a long link quietly wasting tens of mm of copper at a modest ratio.
    pub(crate) fn warning(&self, length_mm: f64) -> Option<String> {
        let r = self.ratio?;
        let rule = detour_rule(length_mm, self.straight_mm, self.ratio)?;
        let flagged_at = match rule {
            DetourRule::Ratio => format!(
                "flagged at >= {DETOUR_FLAG_RATIO}x and >= +{DETOUR_FLAG_EXCESS_MM} mm"
            ),
            DetourRule::Absolute => format!(
                "flagged at >= +{DETOUR_FLAG_ABS_EXCESS_MM} mm of copper (>= {DETOUR_FLAG_ABS_RATIO}x) \
                 REGARDLESS of ratio — a long connection wastes a lot of copper well under \
                 {DETOUR_FLAG_RATIO}x"
            ),
        };
        Some(format!(
            "EGREGIOUS DETOUR: {length_mm:.3} mm laid for pads {:.3} mm apart ({r:.2}x, +{:.3} mm; \
             {flagged_at}) — the path wraps far \
             around the direct line (copper laid earlier walling off the corridor, or a waypoint); \
             check it before building on it",
            self.straight_mm,
            length_mm - self.straight_mm
        ))
    }
}

/// D3d — whether the COMMITTED path actually passed through one requested
/// waypoint. `distance_mm` is the distance from the waypoint to the nearest
/// centreline of the copper this route added on the connection's net (`None` if
/// it added none); `visited` is `distance_mm <= tolerance_mm`, where the tolerance
/// is that nearest item's own width (a via: its diameter).
///
/// Why one track width: an honoured waypoint becomes a vertex of the PNS head, so
/// it is measured at exactly 0.000 mm (notes.md D3d: both segment endpoints at
/// (22.0, 26.0)); within w/2 the point is under the laid copper, and the extra w/2
/// absorbs the optimizer chamfering a corner next to the vertex. A hint PNS
/// abandoned is millimetres away (5.225 mm for a waypoint in the ESP32 antenna
/// keepout, 20x the 0.25 mm tolerance), so the call is not borderline.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WaypointVisit {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) distance_mm: Option<f64>,
    pub(crate) tolerance_mm: f64,
    pub(crate) visited: bool,
    /// H3.2 — the leg this hint steered (`from` / `middle` / `to`).
    pub(crate) leg: &'static str,
    /// H3.2 — the copper layer that leg runs on. `visited` is measured ONLY
    /// against copper on this layer: a trace passing UNDER the waypoint on the
    /// other side of the board is not a visit, and reporting it as one is how a
    /// doubled-back spur came back as `waypoints_dropped: 0`.
    pub(crate) layer: String,
}

/// Distance (mm) from `(x, y)` to the segment `a`→`b` (IU endpoints).
fn dist_to_seg_mm(a: Vector2I, b: Vector2I, x: f64, y: f64) -> f64 {
    let (ax, ay, bx, by) = (iu_mm(a.x), iu_mm(a.y), iu_mm(b.x), iu_mm(b.y));
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= f64::EPSILON { 0.0 } else { (((x - ax) * dx + (y - ay) * dy) / len2).clamp(0.0, 1.0) };
    ((x - (ax + t * dx)).powi(2) + (y - (ay + t * dy)).powi(2)).sqrt()
}

/// Measure each waypoint against the copper `board` holds on `net` that is NOT in
/// `before_uuids` (i.e. what this route added; shoved other-net copper is ignored).
/// Arcs are measured against their start→mid→end polyline.
///
/// H3.2 — the measurement is now LAYER-AWARE: each waypoint carries the leg it
/// steered, and only copper on THAT leg's layer counts. A track running under the
/// waypoint on the other side of the board is not a visit; reporting it as one is
/// exactly how a route that laid a doubled-back spur on the wrong leg came back
/// as `connected` with `waypoints_dropped: 0`. A VIA counts on every layer it
/// spans, because it genuinely is copper on the leg's layer.
pub(crate) fn waypoint_visits(
    board: &Board,
    before_uuids: &std::collections::HashSet<String>,
    net: i32,
    waypoints: &[Waypoint],
    shape: &RouteShape,
    path: Option<&crate::route_path::ConnPath>,
) -> Vec<WaypointVisit> {
    waypoints
        .iter()
        .map(|&Waypoint { x, y, leg }| {
            let layer_name = shape
                .leg_layer(leg)
                .unwrap_or_else(|| shape.leg_layer(shape.default_waypoint_leg()).unwrap_or("F.Cu"))
                .to_string();
            let want = kicad_pcb::lset::Lset::name_to_layer(&layer_name);
            // R3-27 — measure against the CONNECTING path when we have one: a
            // waypoint that only a spur (or one side of a copper ring) reaches
            // was never honoured, and reporting it as visited is exactly how a
            // 13-segment loop came back as `waypoints_dropped: 0`.
            if let Some(p) = path {
                let hit = crate::route_path::distance_to_path(board, p, want, x, y);
                return WaypointVisit {
                    x,
                    y,
                    distance_mm: hit.map(|(d, _)| d),
                    tolerance_mm: hit.map(|(_, t)| t).unwrap_or(0.0),
                    visited: hit.map(|(d, t)| d <= t).unwrap_or(false),
                    leg: leg.as_str(),
                    layer: layer_name,
                };
            }
            let mut best: Option<(f64, f64)> = None; // (distance, tolerance)
            for t in &board.tracks {
                if track_net(t) != net || before_uuids.contains(&track_uuid(t)) {
                    continue;
                }
                let (d, tol) = match t {
                    TrackItem::Track(seg) => {
                        if want.is_some_and(|l| seg.item.layer != l) {
                            continue;
                        }
                        (dist_to_seg_mm(seg.start, seg.end, x, y), iu_mm(seg.width))
                    }
                    TrackItem::Arc(a) => {
                        if want.is_some_and(|l| a.track.item.layer != l) {
                            continue;
                        }
                        (
                            dist_to_seg_mm(a.track.start, a.mid, x, y)
                                .min(dist_to_seg_mm(a.mid, a.track.end, x, y)),
                            iu_mm(a.track.width),
                        )
                    }
                    TrackItem::Via(v) => {
                        // A THROUGH via (the only kind `route` plants) is copper
                        // on every copper layer, so it counts for any leg.
                        let c = v.track.start;
                        (((iu_mm(c.x) - x).powi(2) + (iu_mm(c.y) - y).powi(2)).sqrt(), iu_mm(v.track.width))
                    }
                };
                if best.map(|(bd, _)| d < bd).unwrap_or(true) {
                    best = Some((d, tol));
                }
            }
            let tolerance_mm = best.map(|(_, t)| t).unwrap_or(0.0);
            WaypointVisit {
                x,
                y,
                distance_mm: best.map(|(d, _)| d),
                tolerance_mm,
                visited: best.map(|(d, t)| d <= t).unwrap_or(false),
                leg: leg.as_str(),
                layer: layer_name,
            }
        })
        .collect()
}

/// The path-quality facts `report_route` adds to a route report: the detour
/// (always, once the pads resolve) and the per-waypoint visits (when the route
/// was steered by `--waypoints` or `--suggest`).
pub(crate) struct PathReport {
    pub(crate) detour: Option<Detour>,
    pub(crate) waypoints: Vec<WaypointVisit>,
}

/// The `route` CLI command's parameters, bundled so the entry point doesn't take
/// a long positional argument list (the `too_many_arguments` allow it carried).
/// [review A8] `cmd_route` fills this from the parsed args; the field meanings
/// match the `--from`/`--to`/`--layer`/`--width`/`--waypoints`/`--via-at`/
/// `--dry-run`/`--out`/`--json`/`--suggest` flags.
pub struct RouteCmd<'a> {
    pub board_path: &'a str,
    pub from_spec: &'a str,
    pub to_spec: &'a str,
    pub layer: Option<&'a str>,
    pub width_mm: Option<f64>,
    pub waypoints: Option<&'a str>,
    pub via_at: Option<&'a str>,
    /// `--via2-at "x,y"` pins the TO-side dip via (via2). Only meaningful for a
    /// same-layer B.Cu/inner dip (the [via-at dip] path), where the route drops a
    /// via near `from`, runs on the dip layer, and lands a second via near `to`.
    pub via2_at: Option<&'a str>,
    /// `--via-size`/`--via-drill` (mm): per-op via override. `None` uses the
    /// declarative size (net-class via, else board-current).
    pub via_size_mm: Option<f64>,
    pub via_drill_mm: Option<f64>,
    pub dry_run: bool,
    pub out: Option<&'a str>,
    pub as_json: bool,
    pub suggest: bool,
    /// `--waypoint-leg from|middle|to` (H3.2): which LEG of a multi-leg route the
    /// `--waypoints` hints steer. `None` uses the route shape's documented
    /// default ([`RouteShape::default_waypoint_leg`]).
    pub waypoint_leg: Option<&'a str>,
    /// `--allow-conflicts`: commit a connecting route even if it RAISES the
    /// board's inter-net conflict count (the explicit opt-in, mirroring KiCad's
    /// mark-obstacles + "allow DRC violations"). The delta is still measured and
    /// reported as a warning.
    pub allow_conflicts: bool,
    /// R3-11 — `--max-detour R`: refuse to COMMIT a route longer than R x the
    /// straight-line pad distance (and >= 3 mm longer). Same flag name and
    /// semantics as `autoroute --max-detour`. `off`/`none` lifts the default
    /// budget ([`ROUTE_DEFAULT_MAX_DETOUR`], applied to unsteered routes).
    pub max_detour: Option<&'a str>,
    /// R3-16 — `--parallel`: lay an ADDITIONAL conductor between two pads that
    /// are ALREADY on the same connected net (a deliberate redundant path for
    /// current capacity). Without it, an already-connected pair is reported as
    /// `already_connected` and nothing is laid.
    pub parallel: bool,
    /// R3-14 — `--no-retry`: do not try alternative pad escapes when the route
    /// misses (the bounded retry is on by default).
    pub no_retry: bool,
    /// R6-02 — `--progress`: one flushed line per routing ATTEMPT (the forward
    /// pass, the reverse retry, each bounded escape candidate) so a slow single
    /// route can be told from a hung one. `autoroute` has had this since R3-39;
    /// `route` had nothing, and a single `route` can now be slow for a good
    /// reason (the R3-14 escape retry costs up to 6 extra PNS attempts on a
    /// miss). Goes to the progress sink (stderr, or `--progress-file`).
    pub progress: bool,
    /// R6-02 — `--timeout SECONDS`: give up on a route that has not finished in
    /// that long, rather than making the caller wrap the command in an external
    /// `timeout`. Nothing is written (the board is written only at the very end
    /// of a successful route), the message names what was still running, and the
    /// exit code is 124 — the same code `timeout(1)` uses. `None` = no limit.
    pub timeout_s: Option<f64>,
}

// ---------------------------------------------------------------------------
// R6-02 / R6-03 — the progress sink.
//
// `--progress` lines are written UNBUFFERED, one `write` + `flush` per line:
// Rust's `std::io::Stderr` does no buffering of its own, so nothing is held
// back on OUR side. What a round-4 agent hit was the CONSUMER: piping
// `2>&1 | python3 -c 'json.load(sys.stdin)…'` hands the progress lines to a
// process that reads stdin to EOF before printing anything, so a 13-minute
// pass shows nothing until it ends. `--progress-file FILE` is the way out:
// progress goes to its own file, which `tail -f` shows live and which cannot
// collide with `--json` on stdout or with a merged `2>&1`.
// ---------------------------------------------------------------------------

/// Where `--progress` lines go. Unset = stderr.
static PROGRESS_SINK: std::sync::OnceLock<std::sync::Mutex<std::fs::File>> =
    std::sync::OnceLock::new();

/// `--progress-file FILE`: send progress lines there instead of stderr. The file
/// is TRUNCATED and opened up front, so an unwritable path fails before any
/// routing happens rather than after it.
pub fn set_progress_file(path: &str) {
    match std::fs::File::create(path) {
        Ok(f) => {
            let _ = PROGRESS_SINK.set(std::sync::Mutex::new(f));
        }
        Err(e) => die(&format!("--progress-file {path}: cannot open for writing ({e})")),
    }
}

/// Write one progress line to the sink and FLUSH it. Never panics: progress is
/// observability, it may not take a command down.
pub(crate) fn progress_write(line: &str) {
    use std::io::Write;
    if let Some(sink) = PROGRESS_SINK.get() {
        if let Ok(mut f) = sink.lock() {
            let _ = writeln!(f, "{line}");
            let _ = f.flush();
            return;
        }
    }
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "{line}");
    let _ = err.flush();
}

/// R6-03 — a one-off banner line on the progress sink (no `progress ` prefix):
/// "the pass has started", printed before the batch so a backgrounded run is
/// observable before its first connection finishes.
pub fn progress_banner(line: &str) {
    progress_write(line);
}

/// R6-02 — arm the `--timeout` watchdog.
///
/// A PNS pass cannot be interrupted mid-flight, so the watchdog is a thread that
/// exits the PROCESS when the clock runs out. That is safe here because `route`
/// writes the board exactly once, at the very end of a successful route: a
/// process killed before that point has changed nothing on disk. The message
/// goes to stderr (and the progress sink) in both text and `--json` modes, so a
/// JSON consumer sees a parseable object on stdout too.
fn arm_timeout(seconds: f64, as_json: bool, what: String) {
    if !(seconds.is_finite() && seconds > 0.0) {
        die("--timeout wants a positive number of SECONDS (e.g. --timeout 90)");
    }
    let dur = std::time::Duration::from_secs_f64(seconds);
    std::thread::spawn(move || {
        std::thread::sleep(dur);
        // If the board is being (or has been) written, the route is past the
        // point where killing it is safe OR useful — stand down.
        let committing = COMMIT_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        if *committing {
            return;
        }
        let msg = format!(
            "route: TIMED OUT after {seconds}s ({what}). Nothing was written — `route` \
             commits the board only when the route completes, so the board on disk is \
             unchanged. A single route can legitimately take this long: the bounded escape \
             retry (R3-14) costs up to {MAX_ESCAPE_ATTEMPTS} extra router passes on a miss. \
             Re-run with --progress (and --progress-file FILE) to see which attempt it is on, \
             --no-retry to skip the escape retries, or a larger --timeout."
        );
        // Only duplicate onto a progress FILE (someone is tailing it); on
        // stderr the message below is already the line they will see.
        if PROGRESS_SINK.get().is_some() {
            progress_write(&format!("progress timeout after {seconds}s ({what})"));
        }
        eprintln!("{msg}");
        if as_json {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "status": "timeout",
                    "completed": false,
                    "connected": false,
                    "copper_added": false,
                    "timeout_s": seconds,
                    "reason": msg,
                }))
                .unwrap_or_default()
            );
        }
        // 124 — the exit code `timeout(1)` uses, which is what agents were
        // wrapping this command in before the flag existed.
        std::process::exit(124);
    });
}

pub fn route(cmd: RouteCmd) {
    let RouteCmd {
        board_path,
        from_spec,
        to_spec,
        layer,
        width_mm,
        waypoints,
        via_at,
        via2_at,
        via_size_mm,
        via_drill_mm,
        dry_run,
        out,
        as_json,
        suggest,
        waypoint_leg,
        allow_conflicts,
        max_detour,
        parallel,
        no_retry,
        progress,
        timeout_s,
    } = cmd;
    // R6-02 — the watchdog is armed FIRST, so a route that hangs in load/parse
    // (or anywhere else) is still bounded. Nothing has been written at this
    // point, and nothing will be until the route completes.
    if let Some(s) = timeout_s {
        arm_timeout(s, as_json, format!("{from_spec} -> {to_spec} on {}", layer.unwrap_or("F.Cu")));
    }
    let say = |line: &str| {
        if progress {
            progress_write(&format!("progress {line}"));
        }
    };
    say(&format!(
        "route {from_spec} -> {to_spec} on {} starting",
        layer.unwrap_or("F.Cu")
    ));
    let (from_ref, from_pin) = split_ref_pin(from_spec)
        .unwrap_or_else(|| die(&format!("bad --from ref.pin: {from_spec}")));
    let (to_ref, to_pin) =
        split_ref_pin(to_spec).unwrap_or_else(|| die(&format!("bad --to ref.pin: {to_spec}")));
    // F1 — `--suggest --out X.png` renders AFTER the route is committed; without
    // a rasteriser that used to commit the copper, write a stray .svg and then exit
    // non-zero. Check up front instead, before anything is loaded or written.
    if suggest && out.is_some_and(|p| p.ends_with(".png")) {
        crate::require_png_rasteriser(out.unwrap());
    }
    let from = RefPin::new(from_ref, from_pin);
    let to = RefPin::new(to_ref, to_pin);
    let layer_name = layer.unwrap_or("F.Cu");
    let requested_leg = waypoint_leg.map(|s| {
        RouteLeg::parse(s).unwrap_or_else(|| {
            die(&format!("bad --waypoint-leg '{s}' (want from, middle or to)"))
        })
    });
    // An explicit `--width` wins; `None` lets the routed net's class width (or
    // the 0.25 mm default) apply inside `route_one`.
    let width_iu = width_mm.map(mm_to_iu);
    let explicit_wps = waypoints.map(parse_waypoints).unwrap_or_default();
    let via_at_mm = via_at.map(parse_via_at);
    let via2_at_mm = via2_at.map(parse_via_at);
    let via_size_iu = via_size_mm.map(mm_to_iu);
    let via_drill_iu = via_drill_mm.map(mm_to_iu);

    // §1.4 / Issue 2 — a PLAIN route (no direction-specific hint) is UNDIRECTED,
    // so canonicalise the pad order: always route the lexicographically-smaller
    // ref.pin first. Combined with the now-deterministic PNS core, this makes
    // `route --from A --to B` and `route --from B --to A` issue the IDENTICAL PNS
    // call and lay byte-identical copper (not merely the same status the
    // reverse-retry below already guarantees). We keep the user's order whenever a
    // direction-specific hint is present — `--via-at`/`--via2-at` pin a SPECIFIC
    // side, `--waypoints` steer FROM→TO, and `--suggest` computes a corridor for
    // the given direction — so canonicalising would silently move the pin/corridor.
    let plain = via_at_mm.is_none()
        && via2_at_mm.is_none()
        && explicit_wps.is_empty()
        && !suggest;
    let (from, to) = if plain && (to.refdes, to.pin) < (from.refdes, from.pin) {
        (to, from)
    } else {
        (from, to)
    };

    let mut board = load(board_path);

    // H3.1 — a `ref.pin` that matches SEVERAL pads (a SOT-223's tab and pin 2 are
    // both `2`, a USB-C's four shields are all `S1`, a tact switch has two `1`s)
    // used to resolve to the first one silently, so an agent could route 11 mm to
    // the wrong pad and read a clean `connected`. Say which pad was chosen and
    // what the alternatives are; `J1.S1#2` / `J1.S1@3.25,20.68` name one exactly.
    crate::load::warn_if_ambiguous(&board, "--from", from_spec);
    crate::load::warn_if_ambiguous(&board, "--to", to_spec);

    // D3c — a route from a pad to ITSELF is not a connection: PNS "reaches" the
    // target instantly, lays 0 mm, and the pads are trivially "connected", which
    // used to come back as `status: connected`, exit 0 (and even minted a tag) —
    // an agent looping on exit codes saw a success for doing nothing. Reject it,
    // before anything is written.
    //
    // H3.1 — the test is now on the RESOLVED pads, not the spec strings: two pads
    // that merely SHARE a number (`SW2.1#1` and `SW2.1#2`, the two halves of a
    // tact switch that the ratsnest and DRC require to be joined) are two
    // different pads and route normally.
    let from_ix = find_pad(&board, from.refdes, from.pin);
    let to_ix = find_pad(&board, to.refdes, to.pin);
    if from_ix.is_some() && from_ix == to_ix {
        let refdes = from.refdes;
        let (number, _) = crate::load::split_pad_selector(from.pin);
        let n = crate::load::find_pads(&board, refdes, number).len();
        let hint = if n > 1 {
            format!(
                " ({refdes} has {n} pads numbered '{number}' — address them separately as \
                 '{refdes}.{number}#1' … '{refdes}.{number}#{n}', or by coordinate with \
                 '{refdes}.{number}@x,y'; `locate --ref {refdes}` lists them.)"
            )
        } else {
            String::new()
        };
        die(&format!(
            "route: --from and --to resolve to the same pad ({from_spec} == {to_spec}); \
             a route needs two different pads.{hint}"
        ));
    }

    // Net classes are project-scoped — load the sibling `.kicad_pro` so the
    // routed net's class clearance (shove) and width bind.
    let project = crate::netclass::load_sibling_project(board_path);

    // H3.2 / H3.3 — resolve the route's SHAPE (how many legs, which layers, how
    // many vias) BEFORE committing anything, so a via-position or waypoint-leg
    // flag that cannot apply to this shape is refused with a reason instead of
    // being silently ignored. A structural pad miss is left to `route_one`, which
    // reports it as `unroutable`.
    // A pad that does not resolve leaves the shape unknown: fall back to the
    // requested layer and SKIP the flag validation, so `route_one` gets to report
    // the structural miss (`unroutable`) rather than a confusing flag refusal.
    let resolved_shape = route_shape(&board, from, to, layer_name);
    let shape = resolved_shape
        .clone()
        .unwrap_or(RouteShape::SameLayer { layer: layer_name.to_string() });
    if resolved_shape.is_ok() {
        validate_via_flags(&shape, via_at.is_some(), via2_at.is_some(), layer_name);
    }
    let wp_leg = match requested_leg {
        Some(l) if resolved_shape.is_ok() => {
            if shape.leg_layer(l).is_none() {
                die(&format!(
                    "route: --waypoint-leg {} does not apply to this route: it is a {} \
                     ({}), whose leg(s) are {}. Waypoints with no --waypoint-leg steer the \
                     '{}' leg.",
                    l.as_str(),
                    shape_name(&shape),
                    shape.report_layer(),
                    legs_of(&shape),
                    shape.default_waypoint_leg().as_str(),
                ));
            }
            l
        }
        Some(l) => l,
        None => shape.default_waypoint_leg(),
    };

    // R3-16 — ARE THEY ALREADY CONNECTED? `route` lays nothing between two pads
    // that already share a cluster (PNS "reaches" a same-net target at once), and
    // it used to report that as a plain `connected` with `length_mm: 0` — so an
    // agent routing the second of a connector's two VBUS contacts got a silent
    // no-op and "would have silently shipped half the connector's current
    // rating". Say it instead, and offer the explicit opt-in.
    let net_code = from_pad_net(&board, from);
    let pre_connected = match (find_pad(&board, from.refdes, from.pin), find_pad(&board, to.refdes, to.pin)) {
        (Some((ff, fp)), Some((tf, tp))) => {
            pads_connected(&board, PadIdx::new(ff, fp), PadIdx::new(tf, tp))
        }
        _ => false,
    };
    if pre_connected && !parallel {
        report_already_connected(from_spec, to_spec, &board, net_code, dry_run, as_json);
        return;
    }
    // `--parallel` on an already-connected pair: hide the net's existing copper
    // for the routing pass so PNS has a pad-to-pad job to do, then put it back.
    // (The pads, pours and every other net stay in place, so the new conductor is
    // still routed against the real board.) The copper it lays is a genuine
    // second path: `route_one` classifies it on the board WITHOUT the old copper,
    // so `connected` means this conductor joins the pads by itself.
    //
    // Every board state this command compares or restores differs from the
    // loaded board ONLY in its track list (`route_one` and the `--parallel` hide
    // touch nothing else), so those states are kept as track-list snapshots, not
    // whole-board clones: on a filled board a clone copies every zone fill.
    let original_tracks: Vec<TrackItem> = board.tracks.clone();
    let hidden: Vec<TrackItem> = if pre_connected && parallel {
        let (mine, rest): (Vec<TrackItem>, Vec<TrackItem>) = std::mem::take(&mut board.tracks)
            .into_iter()
            .partition(|t| track_net(t) == net_code);
        board.tracks = rest;
        mine
    } else {
        Vec::new()
    };

    // D4 — the straight-line pad-centre distance the detour ratio is measured
    // against (None if a pad does not resolve; `route_one` reports that miss).
    let straight_mm: Option<f64> = match (find_pad(&board, from.refdes, from.pin), find_pad(&board, to.refdes, to.pin)) {
        (Some((ff, fp)), Some((tf, tp))) => {
            let (a, b) = (crate::load::pad_pos(&board, ff, fp), crate::load::pad_pos(&board, tf, tp));
            Some((iu_mm(a.x) - iu_mm(b.x)).hypot(iu_mm(a.y) - iu_mm(b.y)))
        }
        _ => None,
    };

    // `--suggest`: run the cheap grid A* to propose waypoints. We always compute
    // (and report) the suggestion when asked, but explicit `--waypoints` win for
    // the actual route — the suggestion is then printed only for comparison. The
    // obstacle map needs the connection's net (the from-pad's), so foreign
    // copper blocks while our own net does not.
    // R3-04 — the suggestion now carries its OUTCOME (`corridor` / `direct` /
    // `no_corridor` / …), because an empty list used to mean two opposite things.
    let suggestion: Option<suggest::Suggestion> = if suggest {
        // The hint is single-layer; steer on the from-pad's routing layer.
        let from_layer =
            pad_outer_layer(&board, from, layer_name).unwrap_or_else(|| layer_name.to_string());
        let net_code = from_pad_net(&board, from);
        Some(suggest::suggest(
            &board,
            (from.refdes, from.pin),
            (to.refdes, to.pin),
            &from_layer,
            net_code,
        ))
    } else {
        None
    };
    let suggested: Vec<(f64, f64)> =
        suggestion.as_ref().map(|s| s.waypoints.clone()).unwrap_or_default();

    // The route uses explicit waypoints if given, else the suggested ones. Each
    // one is tagged with the leg it steers (H3.2): `--waypoint-leg` when given,
    // else this shape's documented default — which is the leg the corridor used
    // to land on, so `--suggest` behaves exactly as before.
    let wps: Vec<Waypoint> = if !explicit_wps.is_empty() {
        explicit_wps.iter().map(|&(x, y)| Waypoint { x, y, leg: wp_leg }).collect()
    } else {
        suggested.iter().map(|&(x, y)| Waypoint { x, y, leg: wp_leg }).collect()
    };

    let req = RouteRequest {
        from,
        to,
        layer: layer_name,
        width_iu,
        waypoints: &wps,
        via_at: via_at_mm,
        via2_at: via2_at_mm,
        via_size_iu,
        via_drill_iu,
        project: project.as_ref(),
        // The single `route` command keeps the exact per-route connectivity
        // classification (a cluster-correct status for the one connection). [review C4]
        verify_connectivity: true,
    };
    // `route_one` mutates `board` in place (it commits the computed copper even on a
    // not-connected result), so keep a pristine copy to fall back to before the
    // reverse retry / before reporting a non-persisted miss. (`route_one` changes
    // only `board.tracks`, so the pristine copy is that list.)
    let pristine_tracks: Vec<TrackItem> = board.tracks.clone();
    say(&format!("attempt forward ({}) …", shape_name(&shape)));
    let (fwd_result, fwd_layer) = route_one(&mut board, &req);
    say(&format!(
        "attempt forward {} ({:.3} mm, {} via(s))",
        fwd_result.status.as_str(),
        fwd_result.length_mm,
        fwd_result.vias
    ));

    // §1.4 — a route between two pads is UNDIRECTED, so its outcome must not depend
    // on pad order. PNS's source/target handling is asymmetric (one pad may be the
    // less-congested place to start), so always also evaluate `to → from` and report
    // the BETTER of the two outcomes by a fixed precedence — that makes both pad
    // orders converge on the same status (e.g. one order's `no_path` and the other's
    // `committed_not_connected` both report `committed_not_connected`). The reversed
    // request swaps the pinned via sides (via-at pins the FROM side, via2-at the TO
    // side) and reverses the waypoint order so the pinning still means the same thing.
    // Skip the reverse only when the forward order already CONNECTED (best possible).
    let (mut result, mut report_layer) = (fwd_result, fwd_layer);
    if !result.completed {
        let fwd_tracks = std::mem::replace(&mut board.tracks, pristine_tracks.clone());
        // The reversed attempt swaps the two ends, so a waypoint's leg mirrors
        // with them (`from`↔`to`, `middle` stays put) and the order reverses —
        // the hint keeps meaning the same thing. [H3.2]
        let rev_wps: Vec<Waypoint> = wps
            .iter()
            .rev()
            .map(|w| Waypoint { leg: w.leg.reversed(), ..*w })
            .collect();
        let rev_req = RouteRequest {
            from: to,
            to: from,
            layer: layer_name,
            width_iu,
            waypoints: &rev_wps,
            via_at: via2_at_mm,
            via2_at: via_at_mm,
            via_size_iu,
            via_drill_iu,
            project: project.as_ref(),
            verify_connectivity: true,
        };
        say("attempt reverse (pad order swapped) …");
        let (rev_result, rev_layer) = route_one(&mut board, &rev_req);
        say(&format!(
            "attempt reverse {} ({:.3} mm, {} via(s))",
            rev_result.status.as_str(),
            rev_result.length_mm,
            rev_result.vias
        ));
        // Pick the higher-precedence outcome; on a tie keep the forward direction.
        if route_status_rank(rev_result.status) > route_status_rank(result.status) {
            result = rev_result;
            report_layer = rev_layer;
            // `board` already holds the reverse attempt's state.
        } else {
            board.tracks = fwd_tracks;
        }
        // Whichever we picked, if it did not complete nothing should persist — drop
        // back to the pristine board so a non-persisted miss leaves the file untouched.
        if !result.completed {
            board.tracks = pristine_tracks.clone();
        }
    }

    // R3-11 — the detour budget this route is held to: `--max-detour R`, else
    // the default for an UNSTEERED route (a hint the agent gave is a detour it
    // asked for), else none.
    // "Steered" = the agent gave the router geometry of its own: waypoints it is
    // actually using (explicit, or a corridor `--suggest` found) or a pinned via.
    // A `--suggest` that found NO corridor steers nothing, so it stays unsteered
    // — that is precisely the case where the escape retry earns its keep.
    let steered = !wps.is_empty() || via_at_mm.is_some() || via2_at_mm.is_some();
    let detour_budget: Option<f64> = match max_detour {
        Some("off") | Some("none") | Some("0") => None,
        Some(v) => {
            let r = v.parse::<f64>().unwrap_or_else(|_| {
                die("bad --max-detour (want a RATIO >= 1.0, or 'off')")
            });
            if r < 1.0 {
                die("--max-detour must be >= 1.0 (a ratio of routed length to straight-line distance)");
            }
            Some(r)
        }
        None if steered => None,
        None => Some(ROUTE_DEFAULT_MAX_DETOUR),
    };

    // R3-14 — the bounded escape retry. The normal path (both directions) missed;
    // before reporting that, try a few alternative ways OUT of the boxed-in pad:
    // a via dip off a clear side, or a same-layer escape past it. Skipped when the
    // agent pinned the geometry itself (--via-at/--via2-at/--waypoints), and with
    // --no-retry.
    //
    // A route that CONNECTS but would add an inter-net conflict counts as a miss
    // here: that is the other half of the trailcam symptom ("when it dipped,
    // refused_conflict with the new copper crossing three other nets"), and an
    // escape off a different side is exactly the answer. The real conflict guard
    // below is still the authority — this is only the decision to look further.
    let mut escape_attempts: Vec<Value> = Vec::new();
    let mut escape_used: Option<Value> = None;
    // The conflict delta between `pristine_tracks` and the track list `board`
    // will carry into the final guard below, when one has already been measured
    // (the guard is a pure function of the two lists; the rest of the board is
    // fixed for the whole command). Set here for the routed state and by a
    // successful escape for its state; the final guard reuses it instead of
    // re-running both local DRCs on the identical pair.
    let mut guard_delta: Option<crate::conflicts::ConflictDelta> = None;
    let conflicted = result.completed && !allow_conflicts && {
        let d = crate::conflicts::ConflictDelta::measure_tracks(
            &board,
            &pristine_tracks,
            &board.tracks,
            project.as_ref(),
        );
        let increased = d.increased();
        guard_delta = Some(d);
        increased
    };
    if (!result.completed || conflicted)
        && !no_retry
        && result.status != RouteStatus::Unroutable
        && !steered
    {
        // What the normal path selected, to fall back to if no retry is better.
        // From here `board` holds the pristine state: the candidates are ranked
        // on it and every retry starts from it.
        let selected_tracks = std::mem::replace(&mut board.tracks, pristine_tracks.clone());
        let selected_delta = guard_delta.take();
        let cands = escape_candidates(&board, &req, &shape, project.as_ref());
        say(&format!(
            "escape retry: {} candidate(s) to try (R3-14; --no-retry skips this)",
            cands.len()
        ));
        for (n, c) in cands.iter().enumerate() {
            say(&format!(
                "escape {}/{} kind={} pad={} side={} at={:.3},{:.3} layer={} …",
                n + 1,
                cands.len(),
                c.kind,
                c.pad,
                c.side,
                c.at.0,
                c.at.1,
                c.layer
            ));
            // This retry's probe state: the pristine board (only its tracks
            // can differ from it, after an earlier failed retry).
            board.tracks = pristine_tracks.clone();
            let wps2: Vec<Waypoint> = if c.kind == "waypoint" {
                let leg = if c.on_from { RouteLeg::From } else { RouteLeg::To };
                let leg = if shape.leg_layer(leg).is_some() { leg } else { RouteLeg::From };
                vec![Waypoint { x: c.at.0, y: c.at.1, leg }]
            } else {
                Vec::new()
            };
            let (v1, v2) = if c.kind == "waypoint" {
                (None, None)
            } else if c.on_from || matches!(shape, RouteShape::CrossLayer { .. }) {
                (Some(c.at), None)
            } else {
                (None, Some(c.at))
            };
            let req2 = RouteRequest {
                from,
                to,
                layer: &c.layer,
                width_iu,
                waypoints: &wps2,
                via_at: v1,
                via2_at: v2,
                via_size_iu,
                via_drill_iu,
                project: project.as_ref(),
                verify_connectivity: true,
            };
            let (r2, layer2) = route_one(&mut board, &req2);
            // A retry must clear EVERY guard a normal route clears: the board-edge
            // guard (inside `route_one`), the inter-net conflict guard, and the
            // detour budget. `--allow-conflicts` deliberately does NOT relax the
            // retry: an escape the agent did not ask for may not add conflicts.
            let mut verdict = r2.status.as_str().to_string();
            let mut ok = r2.status == RouteStatus::Connected;
            let mut retry_delta = None;
            if ok {
                let d = crate::conflicts::ConflictDelta::measure_tracks(
                    &board,
                    &pristine_tracks,
                    &board.tracks,
                    project.as_ref(),
                );
                if d.increased() {
                    ok = false;
                    verdict = "refused_conflict".to_string();
                } else {
                    retry_delta = Some(d);
                }
            }
            if ok {
                if let (Some(max), Some(st)) = (detour_budget, straight_mm) {
                    if over_detour(r2.length_mm, st, max) {
                        ok = false;
                        verdict = "skipped_detour".to_string();
                    }
                }
            }
            let row = json!({
                "attempt": n + 1,
                "kind": c.kind,
                "pad": c.pad,
                "side": c.side,
                "at": [c.at.0, c.at.1],
                "layer": c.layer,
                "status": verdict,
                "length_mm": if ok { r2.length_mm } else { 0.0 },
                "vias": if ok { r2.vias } else { 0 },
            });
            escape_attempts.push(row.clone());
            say(&format!(
                "escape {}/{} {} ({:.3} mm, {} via(s))",
                n + 1,
                cands.len(),
                verdict,
                if ok { r2.length_mm } else { 0.0 },
                if ok { r2.vias } else { 0 }
            ));
            if ok {
                // `board` already holds this retry's state, and `retry_delta` is
                // its guard delta.
                guard_delta = retry_delta;
                result = r2;
                report_layer = layer2;
                escape_used = Some(row);
                break;
            }
        }
        if escape_used.is_none() {
            // Nothing better: put back exactly what the normal path selected (for
            // a miss that is the pristine board, since a miss persists nothing),
            // and with it the guard delta measured for that state.
            board.tracks = selected_tracks;
            guard_delta = selected_delta;
            // The reason describes the normal attempt; say the retries failed too.
            if !escape_attempts.is_empty() && !result.completed {
                let dips = escape_attempts.iter().filter(|a| a["kind"] == "via_dip").count();
                result.reason = format!(
                    "{} The {} escape retr{} after it ({dips} via dip(s)) also failed — see \
                     escape_attempts.",
                    result.reason,
                    escape_attempts.len(),
                    if escape_attempts.len() == 1 { "y" } else { "ies" }
                );
            }
        }
    }

    say(&format!("done: {}", result.status.as_str()));
    if !result.completed {
        // Do not write anything; report and exit non-zero (no tag — no write).
        let path = PathReport { detour: straight_mm.map(|s| detour(0.0, s)), waypoints: Vec::new() };
        let extras = RouteExtras {
            suggestion: suggestion.as_ref(),
            attempt_length_mm: result.length_mm,
            trimmed: result.trimmed,
            escape_attempts: &escape_attempts,
            escape_used: escape_used.as_ref(),
            parallel: parallel && pre_connected,
            parallel_overlap_mm: 0.0,
            // R4-09 — nothing was written, so the net's total is what it was.
            net_total: net_facts(&board, &original_tracks, net_code),
            shoved_nets: Vec::new(),
        };
        report_route(&result, &report_layer, dry_run, as_json, suggest, &suggested, None, None, &path, &extras);
        std::process::exit(1);
    }

    // D3d / D4 — measure the path the route actually laid (still in memory, also
    // under --dry-run): did it pass through each requested waypoint, and how long
    // is it against the straight line? A waypoint PNS abandoned used to be dropped
    // silently behind a plain `connected`.
    let path = {
        let before_uuids: std::collections::HashSet<String> =
            pristine_tracks.iter().map(track_uuid).collect();
        let waypoints = if wps.is_empty() {
            Vec::new()
        } else {
            waypoint_visits(
                &board,
                &before_uuids,
                from_pad_net(&board, from),
                &wps,
                &shape,
                result.path.as_ref(),
            )
        };
        PathReport { detour: straight_mm.map(|s| detour(result.length_mm, s)), waypoints }
    };

    // D1b — CONFLICT GUARD (the same one `autoroute` runs per connection): a route
    // that connects its pads can still have done so by laying copper against
    // ANOTHER net's copper (a no-net pad it squeezed past, a shoved neighbour).
    // Measure the inter-net conflict count around the changed copper before
    // (pristine) and after (routed) — `ConflictDelta::measure`, the fast local
    // form of the refilled whole-board delta — and refuse the route if it RAISED it — a delta, so conflicts the
    // board already carried never block an unrelated route. Refusal commits
    // nothing (no write, no snapshot, no tag), reports `refused_conflict`, and
    // exits non-zero. `--allow-conflicts` commits anyway, with a warning. Applied
    // to `--dry-run` too, so a dry run predicts the real outcome.
    // R3-16 — `--parallel`: put the net's existing copper back before anything is
    // measured or written, so the board keeps BOTH conductors.
    let parallel_used = parallel && pre_connected;
    let mut parallel_overlap = 0.0;
    if parallel_used {
        let before_uuids: std::collections::HashSet<String> =
            pristine_tracks.iter().map(track_uuid).collect();
        parallel_overlap = parallel_overlap_mm(&board, &before_uuids, net_code, &hidden);
        board.tracks.extend(hidden.iter().cloned());
        // H3.4 still holds across the merge: the conductor we put back may
        // already carry a via at the exact point the new one drilled (the dip
        // via-point search is deterministic, so the second conductor tends to
        // pick the same spot). Reuse it instead of stacking two drills.
        let orig_uuids: std::collections::HashSet<String> =
            original_tracks.iter().map(track_uuid).collect();
        let reused = drop_stacked_vias(&mut board, &orig_uuids);
        result.vias_reused += reused;
        result.vias = result.vias.saturating_sub(reused);
    }
    drop(pristine_tracks);
    // The conflict guard measures against the ORIGINAL board — for a --parallel
    // route that is the board including the copper we hid, so the new conductor
    // is checked against everything that is really there.
    let baseline = &original_tracks;

    // R3-11 — the detour guard: a route that CONNECTS but wanders is refused
    // before it is written, the same way `autoroute --max-detour` refuses one.
    if let (Some(max), Some(st)) = (detour_budget, straight_mm) {
        if over_detour(result.length_mm, st, max) {
            let ratio = result.length_mm / st;
            let defaulted = max_detour.is_none();
            result.status = RouteStatus::SkippedDetour;
            result.completed = false;
            result.connected = false;
            result.copper_added = false;
            result.reason = format!(
                "a route EXISTS but it is a {ratio:.2}x detour ({:.3} mm laid for pads {st:.3} mm \
                 apart), over the --max-detour {max:.2} budget{} — NOT committed. A gross detour \
                 eats the corridor later connections need. Raise the budget (--max-detour {:.1}), \
                 lift it (--max-detour off), steer it with --waypoints/--suggest, route it on \
                 another --layer, or clear the obstacle it is walking around.",
                result.length_mm,
                if defaulted {
                    " (the default for an unsteered route; `--max-detour off` lifts it)"
                } else {
                    ""
                },
                (ratio + 0.5).ceil()
            );
            let extras = RouteExtras {
                suggestion: suggestion.as_ref(),
                attempt_length_mm: result.length_mm,
                trimmed: result.trimmed,
                escape_attempts: &escape_attempts,
                escape_used: escape_used.as_ref(),
                parallel: parallel_used,
                parallel_overlap_mm: parallel_overlap,
                // R4-09 — refused, so nothing was written: the net is as it was.
                net_total: net_facts(&board, &original_tracks, net_code),
                shoved_nets: Vec::new(),
            };
            report_route(&result, &report_layer, dry_run, as_json, suggest, &suggested, None, None, &path, &extras);
            std::process::exit(1);
        }
    }

    // Reuse the delta already measured for exactly this pair of track lists:
    // without `--parallel` the baseline IS the pristine list, and `board.tracks`
    // has not changed since `guard_delta` was measured against it (the escape
    // block keeps the two in step). `--parallel` put copper back since, so it
    // measures afresh.
    let delta = match guard_delta.take() {
        Some(d) if !parallel_used => d,
        _ => crate::conflicts::ConflictDelta::measure_tracks(
            &board,
            baseline,
            &board.tracks,
            project.as_ref(),
        ),
    };
    if delta.increased() && !allow_conflicts {
        result.status = RouteStatus::RefusedConflict;
        result.completed = false;
        result.connected = false;
        result.copper_added = false;
        result.reason = format!(
            "the route connects the pads but would add {} inter-net conflict(s) \
             ({}) — short/clearance against another net's copper (incl. no-net pads); \
             NOT committed. Steer it with --waypoints/--suggest, route on another \
             --layer, move the obstacle, or pass --allow-conflicts to commit it anyway.",
            delta.added(),
            delta.summary()
        );
        let extras = RouteExtras {
            suggestion: suggestion.as_ref(),
            attempt_length_mm: result.length_mm,
            trimmed: result.trimmed,
            escape_attempts: &escape_attempts,
            escape_used: escape_used.as_ref(),
            parallel: parallel_used,
            parallel_overlap_mm: parallel_overlap,
            // R4-09 — refused, so nothing was written: the net is as it was.
            net_total: net_facts(&board, &original_tracks, net_code),
            shoved_nets: Vec::new(),
        };
        report_route(&result, &report_layer, dry_run, as_json, suggest, &suggested, None, Some(&delta), &path, &extras);
        std::process::exit(1);
    }
    if delta.increased() {
        eprintln!(
            "route: WARNING --allow-conflicts: committing a route that adds {} inter-net \
             conflict(s) ({}); run `pcbr conflicts` to see them",
            delta.added(),
            delta.summary()
        );
    }

    // When `--suggest` is on and `--out` names an IMAGE (.png/.svg), `--out` is
    // the overlay-image destination, NOT a board file. The routed board then
    // persists in-place (snapshot board_path). Otherwise `--out` is the usual
    // board destination.
    let img_out = suggest
        && out
            .map(|p| p.ends_with(".png") || p.ends_with(".svg"))
            .unwrap_or(false);

    // The result tag minted for an in-place write (None for a dry-run or a board
    // `--out` to a separate file — those don't change `board_path`).
    let mut minted: Option<state_tag::Minted> = None;
    if !dry_run {
        // Persist. In-place writes (or an image `--out`) seed a baseline first and
        // mint a result tag after; a board `--out` writes a fresh file untagged.
        let in_place = out.is_none() || img_out;
        let dest = if img_out { board_path } else { out.unwrap_or(board_path) };
        if in_place {
            state_tag::seed_baseline(board_path);
        }
        write_board(&board, dest);
        if in_place {
            minted = Some(state_tag::mint(board_path, "route", &format!("{from_spec}->{to_spec}")));
        }
    }

    // `--suggest --out FILE.png|svg`: render the board with the proposed
    // corridor overlaid to the image, so the suggestion is eyeballable.
    if img_out {
        render_suggestion(&board, &suggested, out.unwrap());
    }

    // R4-09 — what the board now carries on this net IN TOTAL, and every other
    // net this route moved. `length_mm` above is only what THIS connection
    // added; an agent watching for its neighbours being serpentined by later
    // routes had no number to watch. Measured on the board that persists (under
    // --dry-run: the board that WOULD persist), so it agrees with `dump --net`.
    let extras = RouteExtras {
        suggestion: suggestion.as_ref(),
        attempt_length_mm: result.length_mm,
        trimmed: result.trimmed,
        escape_attempts: &escape_attempts,
        escape_used: escape_used.as_ref(),
        parallel: parallel_used,
        parallel_overlap_mm: parallel_overlap,
        net_total: net_facts(&board, &board.tracks, net_code),
        shoved_nets: shoved_nets(&original_tracks, &board, net_code),
    };
    report_route(
        &result,
        &report_layer,
        dry_run,
        as_json,
        suggest,
        &suggested,
        minted.as_ref(),
        Some(&delta),
        &path,
        &extras,
    );
}

/// R3-16 — how much of the copper a `--parallel` route laid runs ON TOP of the
/// conductor it was meant to double (mm, sampled at 20 points per segment).
///
/// The point of `--parallel` is a SECOND conductor: two paths carrying the
/// current, not one trace drawn twice. PNS, routing on a board where we hid the
/// first conductor, can pick exactly the same corridor — so measure it and say
/// so, rather than letting an agent believe it doubled the ampacity.
fn parallel_overlap_mm(
    board: &Board,
    before: &std::collections::HashSet<String>,
    net: i32,
    hidden: &[TrackItem],
) -> f64 {
    let mut overlap = 0.0;
    for t in &board.tracks {
        if track_net(t) != net || before.contains(&track_uuid(t)) {
            continue;
        }
        let TrackItem::Track(seg) = t else { continue };
        let (a, b) = (seg.start, seg.end);
        let len = track_len_mm(t);
        if len <= 0.0 {
            continue;
        }
        const N: usize = 20;
        let mut hits = 0usize;
        for i in 0..N {
            let f = (i as f64 + 0.5) / N as f64;
            let x = iu_mm(a.x) + (iu_mm(b.x) - iu_mm(a.x)) * f;
            let y = iu_mm(a.y) + (iu_mm(b.y) - iu_mm(a.y)) * f;
            let near = hidden.iter().any(|o| {
                let Some((pts, w, layer, _)) = track_geometry(o) else { return false };
                layer == seg.item.layer
                    && pts.windows(2).any(|s| {
                        point_seg_dist_mm(x, y, s[0].0, s[0].1, s[1].0, s[1].1)
                            <= (w / 2.0 + iu_mm(seg.width) / 2.0).max(0.05)
                    })
            });
            if near {
                hits += 1;
            }
        }
        overlap += len * hits as f64 / N as f64;
    }
    overlap
}

/// R3-16 — the honest answer when the two pads are ALREADY on the same
/// connected net: nothing was laid, and that is not a failure. (It used to come
/// back as `status: connected, length_mm: 0.0`, indistinguishable from a route
/// that actually did something.)
fn report_already_connected(
    from_spec: &str,
    to_spec: &str,
    board: &Board,
    net_code: i32,
    dry_run: bool,
    as_json: bool,
) {
    let net = crate::netindex::NetIndex::build(board).code_name(net_code);
    let reason = format!(
        "{from_spec} and {to_spec} are ALREADY electrically connected on net '{net}' — nothing \
         was laid and nothing was written. This is a no-op, not a route: pass --parallel to lay \
         an ADDITIONAL conductor anyway (a deliberate redundant path for current capacity), or \
         `pcbr rip --connection {from_spec}-{to_spec}` first to re-route the existing one."
    );
    if as_json {
        let doc = json!({
            "status": "already_connected",
            "completed": true,
            "connected": true,
            "copper_added": false,
            "reason": reason,
            "length_mm": 0.0,
            "segments": 0,
            "vias": 0,
            "shoved": 0,
            "net": net,
            "dry_run": dry_run,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!("route: ALREADY_CONNECTED — {reason}");
    }
}

/// The R4/J2 additions a route report carries beyond the historic fields,
/// bundled so `report_route` does not grow another six positional arguments.
struct RouteExtras<'a> {
    /// R3-04 — the `--suggest` outcome (status + why), not just its waypoints.
    suggestion: Option<&'a suggest::Suggestion>,
    /// R3-29 — what the ATTEMPT laid, for a result whose copper was rolled back
    /// (`length_mm` reports the COMMITTED copper, which is then 0).
    attempt_length_mm: f64,
    /// R3-27 — copper trimmed off the connecting path before committing.
    trimmed: crate::route_path::Trimmed,
    /// R3-14 — the alternative escapes tried, in order.
    escape_attempts: &'a [Value],
    /// R3-14 — the retry that succeeded, if any.
    escape_used: Option<&'a Value>,
    /// R3-16 — TRUE when this route laid a deliberate parallel conductor.
    parallel: bool,
    /// R3-16 — mm of that conductor that runs on top of the copper it doubles
    /// (0.0 when it took an independent corridor).
    parallel_overlap_mm: f64,
    /// R4-09 — the routed net's TOTAL copper on the board this command leaves
    /// behind (`length_mm` is only what THIS connection added), as
    /// `(net_name, length_mm, segments, vias)`.
    net_total: (String, f64, usize, usize),
    /// R4-09 — every OTHER net whose copper this command moved, before vs after.
    /// Empty for the ordinary route that disturbs nothing.
    shoved_nets: Vec<Value>,
}

/// A human name for a route shape, for the refusal messages.
fn shape_name(shape: &RouteShape) -> &'static str {
    match shape {
        RouteShape::SameLayer { .. } => "same-layer route (one leg, no via)",
        RouteShape::CrossLayer { .. } => "cross-layer route (two legs, ONE through via)",
        RouteShape::Dip { .. } => "dip route (three legs, TWO through vias)",
    }
}

/// The legs a shape has, for the refusal messages.
fn legs_of(shape: &RouteShape) -> &'static str {
    match shape {
        RouteShape::SameLayer { .. } => "'from' only",
        RouteShape::CrossLayer { .. } => "'from' and 'to'",
        RouteShape::Dip { .. } => "'from', 'middle' and 'to'",
    }
}

/// H3.3 — a via-position flag that cannot apply to this route's SHAPE is refused
/// with the reason and what to do instead, never ignored.
///
/// `--via-at` pins the ONE via of a cross-layer route, or the FROM-side via of a
/// dip; `--via2-at` pins the TO-side via of a dip. A same-layer route plants no
/// via at all and a cross-layer route plants exactly one, so those flags used to
/// be read, dropped on the floor, and the route reported `connected` with `vias:
/// 0` and no warning — an agent that pinned an escape hole had no way to tell it
/// never happened.
fn validate_via_flags(shape: &RouteShape, via_at: bool, via2_at: bool, req_layer: &str) {
    let n = shape.via_count();
    if via_at && n == 0 {
        let RouteShape::SameLayer { layer } = shape else { unreachable!() };
        die(&format!(
            "route: --via-at cannot apply to this route: both pads expose {layer}, so it is a \
             same-layer route that plants NO via (--layer {req_layer}). To force a via, dip \
             onto another copper layer with `--layer <other>` (then --via-at pins the \
             from-side via and --via2-at the to-side via), or place a standalone via with \
             `pcbr via --at x,y --net N`."
        ));
    }
    if via2_at && n < 2 {
        let extra = match shape {
            RouteShape::CrossLayer { from, to } => format!(
                "the pads are on different layers ({from} → {to}), so the route plants exactly \
                 ONE through via — --via-at pins it"
            ),
            _ => "this route plants NO via".to_string(),
        };
        die(&format!(
            "route: --via2-at cannot apply to this route: {extra}. --via2-at pins the TO-side \
             via of a DIP route (both pads on one layer, --layer naming a different enabled \
             copper layer, which plants two vias)."
        ));
    }
}

/// The from-pad's board net code (the connection's net), for the suggest
/// obstacle map. Resolved via `find_pad` on the loaded board.
fn from_pad_net(board: &Board, from: RefPin) -> i32 {
    let (f, p) = find_pad(board, from.refdes, from.pin)
        .unwrap_or_else(|| die(&format!("no pad {from}")));
    board.footprints[f].pads[p].connected.net_code
}

/// Render the board with the suggested waypoint corridor overlaid to `path`
/// (.png via cairosvg, or .svg). Reuses the shared `crate::write_render` SVG→PNG
/// path (its PNG rasteriser was already required at the top of `route`).
/// Best-effort: the overlay is a visual aid, so a render hiccup must not fail
/// the (already-committed) route.
fn render_suggestion(board: &Board, waypoints: &[(f64, f64)], path: &str) {
    let opts = crate::render::RenderOpts {
        ratsnest: true,
        waypoints: waypoints.to_vec(),
        ..Default::default()
    };
    let svg = crate::render::render_svg(board, &opts);
    crate::write_render(&svg, path);
}

// ---------------------------------------------------------------------------
// R3-11 — a detour budget for the single `route` command.
//
// `autoroute --max-detour R` existed; `route` had nothing, so an agent could not
// say "refuse a route this bad" for one connection. Same flag name, same
// semantics (ratio over the straight-line pad distance AND at least
// DETOUR_FLAG_EXCESS_MM longer), same status token (`skipped_detour`).
// ---------------------------------------------------------------------------

/// The DEFAULT budget an UNSTEERED `route` is held to.
///
/// Why a default at all: pdtrigger committed a 3.18x route that ran between a
/// capacitor's two pads and through a 0.75 mm channel beside a thermal pad, and
/// only found out by reading `dump` afterwards — "no human would ship it, and
/// `status` would have called the board 100 % routed". The detour was already
/// REPORTED (`detour_excessive`), and reporting was not enough.
///
/// Why 3.0 and not the 2.0 report threshold: 2x with 3 mm of excess is a
/// wrap-around worth LOOKING at, but it is still routinely the only way round a
/// connector; 3x is where the path has gone somewhere else entirely. Measured on
/// the round-3 trailcam board, the worst of its 17 routable connections was
/// 2.05x, so this default refuses none of them.
///
/// Why only when UNSTEERED: `--waypoints` / `--suggest` / `--via-at` are the
/// agent deliberately making the path longer than the straight line, so a budget
/// it did not ask for would fight its own hint. Pass `--max-detour R` to set
/// one anyway, or `--max-detour off` to lift it.
pub(crate) const ROUTE_DEFAULT_MAX_DETOUR: f64 = 3.0;

/// Is this route longer than the budget allows? Mirrors `autoroute`'s
/// `Policy::over_detour` exactly (ratio strictly over `max`, and at least
/// [`DETOUR_FLAG_EXCESS_MM`] of excess so a 1 mm link laid as 2.5 mm is not
/// refused for being 2.5x).
pub(crate) fn over_detour(length_mm: f64, straight_mm: f64, max: f64) -> bool {
    length_mm > 0.0
        && straight_mm > 1e-6
        && length_mm / straight_mm > max
        && length_mm - straight_mm >= DETOUR_FLAG_EXCESS_MM
}

// ---------------------------------------------------------------------------
// R3-14 — try the pad's OTHER sides (and one via down) before giving up.
//
// trailcam lost ~1.5 h — its single biggest cost — to this shape: `route` came
// back `no_copper` ("the source/target pad is boxed in"), `locate --at` then
// found empty board 2 mm the OTHER way, and `--layer In2.Cu --via-at 39,36.45`
// connected instantly. It did that by hand seven times. So on a miss we now do
// it ourselves: a small, ranked, bounded set of alternative escapes, each one
// run through the SAME `route_one` (board-edge guard included) and then held to
// the SAME conflict and detour guards as a normal route, so a retry can never
// commit something the normal path would have refused.
// ---------------------------------------------------------------------------

/// How many alternative escapes to try before giving up. Six covers "two spots
/// on each pad, each as a via dip and as a same-layer escape" for the more
/// boxed-in pad plus one spot on the other.
const MAX_ESCAPE_ATTEMPTS: usize = 6;

/// How far outside a blocked pad an escape spot may sit (mm beyond the pad
/// edge). The first ring is just clear of the pad; the others step out past a
/// neighbouring track or pad row. (trailcam's hand-found escapes sat 1.0–1.5 mm
/// beyond the pad edge.)
const ESCAPE_RINGS_MM: [f64; 3] = [0.45, 1.05, 1.95];

/// How many escape spots to consider per pad before interleaving the two pads'
/// lists. Both pads must get a turn: the pad that is boxed in is not always the
/// one the ranking likes.
const ESCAPES_PER_PAD: usize = 3;

/// One alternative escape to try.
#[derive(Clone, Debug)]
struct EscapeCandidate {
    /// `via_dip` (drop a via at the spot and route the bulk on another layer)
    /// or `waypoint` (stay on the layer, but leave the pad via the spot).
    kind: &'static str,
    /// The pad this escape is for (`U3.11`).
    pad: String,
    /// Which side of that pad the spot sits on.
    side: &'static str,
    at: (f64, f64),
    /// The `--layer` the retry runs with.
    layer: String,
    /// TRUE when the pad is the request's `from` pad.
    on_from: bool,
    /// Ranking key (lower is better).
    score: f64,
}

/// The copper layer with the least track copper on it, other than `home` —
/// where an escape is most likely to find a corridor. (Same reasoning as
/// `autoroute`'s dip-layer choice, computed locally so this does not reach into
/// a module another agent owns.)
fn emptiest_other_layer(board: &Board, home: &str) -> Option<String> {
    let enabled = board.enabled_layers();
    let mut best: Option<(f64, i32, String)> = None;
    for l in enabled.cu_stack() {
        let name = kicad_pcb::lset::Lset::name(l);
        if name == home {
            continue;
        }
        let len: f64 = board
            .tracks
            .iter()
            .filter(|t| match t {
                TrackItem::Track(x) => x.item.layer == l,
                TrackItem::Arc(x) => x.track.item.layer == l,
                TrackItem::Via(_) => false,
            })
            .map(track_len_mm)
            .sum();
        let key = (len, l as i32, name);
        if best.as_ref().map(|b| (key.0, key.1) < (b.0, b.1)).unwrap_or(true) {
            best = Some(key);
        }
    }
    best.map(|(_, _, n)| n)
}

/// Rank alternative escape spots around the two pads: points just off each pad,
/// on sides that nothing is blocking, where a via can actually be dropped
/// without adding a conflict (the same local guard `via --at` uses).
fn escape_candidates(
    board: &Board,
    req: &RouteRequest,
    shape: &RouteShape,
    project: Option<&Value>,
) -> Vec<EscapeCandidate> {
    // The eight compass directions as unit vectors (north = smaller y, the
    // convention the blocker list already uses).
    const D: f64 = std::f64::consts::FRAC_1_SQRT_2;
    let compass8: [(&str, f64, f64); 8] = [
        ("east", 1.0, 0.0),
        ("west", -1.0, 0.0),
        ("north", 0.0, -1.0),
        ("south", 0.0, 1.0),
        ("northeast", D, -D),
        ("northwest", -D, -D),
        ("southeast", D, D),
        ("southwest", -D, D),
    ];
    // One list per pad, so the more boxed-in pad is guaranteed its turns.
    let mut per_pad: Vec<(f64, Vec<EscapeCandidate>)> = Vec::new();
    let net = from_pad_net(board, req.from);
    let (via_d, via_dr) =
        resolve_via_size(board, project, net, req.via_size_iu, req.via_drill_iu);
    let via_r_mm = iu_mm(via_d) / 2.0;

    for (on_from, pin) in [(true, req.from), (false, req.to)] {
        let Some((f, p)) = find_pad(board, pin.refdes, pin.pin) else { continue };
        let pad_ix = PadIdx::new(f, p);
        let label = pin.to_string();
        let pad = &board.footprints[f].pads[p];
        let (cx, cy) = (iu_mm(pad.pos.x), iu_mm(pad.pos.y));
        let props = pad.padstack.copper_layer(kicad_pcb::padstack::ALL_LAYERS);
        let reach = (iu_mm(props.shape.size.x).max(iu_mm(props.shape.size.y))) / 2.0;
        let blockers = blockers_around(board, pad_ix, &label, BlockerScope::AnyLayer);
        // How boxed in is this pad? (The tightest gap any blocker leaves.)
        let tightest = blockers.iter().map(|b| b.gap_mm).fold(f64::INFINITY, f64::min);
        let mut mine: Vec<EscapeCandidate> = Vec::new();
        // The other pad, for the "does this spot head the right way?" tiebreak.
        let other = match find_pad(board, req.to.refdes, req.to.pin) {
            Some((of, op)) if on_from => {
                let q = board.footprints[of].pads[op].pos;
                (iu_mm(q.x), iu_mm(q.y))
            }
            _ => match find_pad(board, req.from.refdes, req.from.pin) {
                Some((of, op)) => {
                    let q = board.footprints[of].pads[op].pos;
                    (iu_mm(q.x), iu_mm(q.y))
                }
                None => (cx, cy),
            },
        };
        // The dip layer for this pad's escape: the emptiest OTHER copper layer.
        let home = shape.leg_layer(if on_from { RouteLeg::From } else { RouteLeg::To })
            .unwrap_or(req.layer)
            .to_string();
        let dip_layer = match shape {
            // A dip was already requested — keep the agent's layer.
            RouteShape::Dip { inner, .. } => inner.clone(),
            _ => match emptiest_other_layer(board, &home) {
                Some(l) => l,
                None => continue,
            },
        };

        // One probe track list, reused: only the candidate via's position
        // changes (and only the tracks differ from `board`, so the zone fills
        // are never copied).
        let mut probe = board.tracks.clone();
        probe.push(TrackItem::Via(Box::new(through_via(net, 0.0, 0.0, via_d, via_dr))));
        let via_ix = probe.len() - 1;

        for ring in ESCAPE_RINGS_MM {
            for (side, ux, uy) in compass8 {
                let d = reach + via_r_mm + ring;
                let (x, y) = (cx + ux * d, cy + uy * d);
                if let TrackItem::Via(v) = &mut probe[via_ix] {
                    v.track.start = Vector2I::new(mm_to_iu(x), mm_to_iu(y));
                    v.track.end = v.track.start;
                }
                if crate::conflicts::ConflictDelta::measure_tracks(board, &board.tracks, &probe, project)
                    .increased()
                {
                    continue; // a via cannot even sit here
                }
                // Prefer sides nothing is blocking, then spots that head toward
                // the other pad, then the inner ring.
                let blocked = blockers
                    .iter()
                    .any(|b| b.side == side && b.gap_mm <= reach + ring + 0.5);
                let toward = (x - other.0).hypot(y - other.1);
                let score = if blocked { 1000.0 } else { 0.0 } + toward + ring;
                mine.push(EscapeCandidate {
                    kind: "via_dip",
                    pad: label.clone(),
                    side,
                    at: (x, y),
                    layer: dip_layer.clone(),
                    on_from,
                    score,
                });
                mine.push(EscapeCandidate {
                    kind: "waypoint",
                    pad: label.clone(),
                    side,
                    at: (x, y),
                    layer: home.clone(),
                    on_from,
                    // A same-layer escape past the spot is cheaper (no via), but
                    // it is the thing that already failed, so it ranks second.
                    score: score + 0.25,
                });
            }
        }
        mine.sort_by(|a, b| a.score.partial_cmp(&b.score).unwrap_or(std::cmp::Ordering::Equal));
        // One try per (kind, side) for this pad — the rings of one side are the
        // same idea at two distances, and the probe already dropped the ones a
        // via cannot sit on.
        let mut seen: std::collections::HashSet<(&str, &str)> = std::collections::HashSet::new();
        mine.retain(|c| seen.insert((c.kind, c.side)));
        mine.truncate(ESCAPES_PER_PAD);
        per_pad.push((tightest, mine));
    }
    // Interleave the two pads' shortlists, the more boxed-in pad first: an
    // escape is only worth trying on the side of the pad that is actually
    // walled in, and ranking the two pads against each other used to let the
    // (roomier) pad nearest the target take every slot.
    per_pad.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut out: Vec<EscapeCandidate> = Vec::new();
    for i in 0..ESCAPES_PER_PAD {
        for (_, list) in per_pad.iter() {
            if let Some(c) = list.get(i) {
                out.push(c.clone());
            }
        }
    }
    out.truncate(MAX_ESCAPE_ATTEMPTS);
    out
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

#[allow(clippy::too_many_arguments)]
fn report_route(
    r: &RouteResult,
    layer: &str,
    dry_run: bool,
    as_json: bool,
    suggest: bool,
    suggested: &[(f64, f64)],
    minted: Option<&state_tag::Minted>,
    conflicts: Option<&crate::conflicts::ConflictDelta>,
    path: &PathReport,
    extras: &RouteExtras,
) {
    // Did this command actually WRITE the copper it computed? A `--dry-run` never
    // does, and a non-completing route exits without persisting — in BOTH cases the
    // board is byte-identical afterwards, so the report must not advertise copper it
    // did not lay (§1.1, §1.11). When nothing was persisted, the copper-claim fields
    // (`copper_added`/`length_mm`/`segments`/`vias`) are reported as ZERO; `status`
    // + `reason` still explain WHAT the attempt found, so the result stays
    // actionable without lying about what is on the board.
    //
    // D3b — a `--dry-run` of a route that COMPLETES reports the computed route's
    // real `length_mm`/`segments`/`vias` (what the same command without --dry-run
    // would commit — "what would this cost me?" is the point of a dry run), while
    // `copper_added` stays false because nothing was written. It used to zero them
    // while `reason` said "routed 21.597 mm".
    let persisted = r.completed && !dry_run;
    let copper_added = persisted && r.copper_added;
    let (length_mm, segments, vias) = if r.completed {
        (r.length_mm, r.segments, r.vias)
    } else {
        (0.0, 0, 0)
    };
    // The detour is re-derived from the REPORTED length, so it is null whenever
    // the report says nothing was laid (a miss / refused route).
    let det = path.detour.map(|d| detour(length_mm, d.straight_mm));
    let dropped = path.waypoints.iter().filter(|w| !w.visited).count();
    if as_json {
        let mut doc = json!({
            // `status` is the headline truth; `completed`/`connected`/
            // `copper_added` + `reason` make it actionable. `completed` is kept
            // for back-compat (== status connected).
            "status": r.status.as_str(),
            "completed": r.completed,
            "connected": r.connected,
            "copper_added": copper_added,
            "reason": r.reason,
            "length_mm": length_mm,
            "segments": segments,
            "vias": vias,
            "shoved": r.shoved,
            "layer": layer,
            // R4-09 — the routed net's TOTAL copper on the board after this
            // command (`length_mm` is only what this connection added). For the
            // first connection of a net the two agree; when they differ, the
            // difference is the net's other legs plus anything a later route
            // has already moved.
            "net_length_mm": extras.net_total.1,
            "net_segments": extras.net_total.2,
            "net_vias": extras.net_total.3,
            "dry_run": dry_run,
            // H3.4 — vias this route would have stacked on an existing same-net
            // via at the same point and reused instead of drilling twice.
            "vias_reused": if r.completed { r.vias_reused } else { 0 },
        });
        if let Some(d) = det {
            d.put(&mut doc);
        }
        if !path.waypoints.is_empty() {
            doc["waypoints"] = json!(path
                .waypoints
                .iter()
                .map(|w| json!({
                    "x": w.x,
                    "y": w.y,
                    "visited": w.visited,
                    "distance_mm": w.distance_mm,
                    "tolerance_mm": w.tolerance_mm,
                    // H3.2 — which leg this hint steered and on which layer the
                    // visit was measured, so "visited" can be checked.
                    "leg": w.leg,
                    "layer": w.layer,
                }))
                .collect::<Vec<_>>());
            doc["waypoints_dropped"] = json!(dropped);
        }
        if suggest {
            // The proposed corridor. R3-04 — an EMPTY list no longer has to be
            // read as two opposite things: `suggest_status` says which.
            doc["suggested_waypoints"] = Value::Array(
                suggested
                    .iter()
                    .map(|&(x, y)| json!([x, y]))
                    .collect(),
            );
            if let Some(sg) = extras.suggestion {
                doc["suggest_status"] = json!(sg.status.as_str());
                doc["suggest_reason"] = json!(sg.reason);
                doc["suggest_layer"] = json!(sg.layer);
                // When there is NO corridor, the copper in the way is the
                // actionable part of the answer (R3-15's blockers list).
                if sg.status == suggest::SuggestStatus::NoCorridor && !r.blockers.is_empty() {
                    doc["suggest_blockers"] =
                        Value::Array(r.blockers.iter().map(Blocker::to_json).collect());
                }
            }
        }
        // R3-29 — a result whose copper was rolled back reports `length_mm: 0`
        // (nothing is on the board); the attempt's own length rides here, so the
        // object never contradicts its own `reason`.
        if !r.completed && extras.attempt_length_mm > 0.0 {
            doc["attempt_length_mm"] = json!(extras.attempt_length_mm);
        }
        // R3-27 — copper the attempt laid off the connecting path (a spur to an
        // abandoned waypoint, one side of a ring) and that was trimmed away.
        if extras.trimmed.items_removed > 0 {
            doc["trimmed_mm"] = json!(extras.trimmed.length_mm);
            doc["trimmed_items"] = json!(extras.trimmed.items_removed);
        }
        if let Some(p) = &r.path {
            doc["path_length_mm"] = json!(p.length_mm);
        }
        // R3-14 — which alternative escape closed it (and what else was tried).
        if !extras.escape_attempts.is_empty() {
            doc["escape_attempts"] = Value::Array(extras.escape_attempts.to_vec());
            doc["escape_retry"] = match extras.escape_used {
                Some(u) => (*u).clone(),
                None => Value::Null,
            };
        }
        if extras.parallel {
            doc["parallel"] = json!(true);
            doc["parallel_overlap_mm"] = json!(extras.parallel_overlap_mm);
        }
        if let Some(d) = conflicts {
            d.put(&mut doc);
        }
        // R3-24 — the board-edge spots that refused this route, worst first, in
        // the same `{what, x, y}`-ish shape as `new_conflicts` so one parser
        // handles both refusals.
        if !r.edge_hits.is_empty() {
            doc["edge_violations"] =
                Value::Array(r.edge_hits.iter().map(EdgeHitReport::to_json).collect());
        }
        // R3-15 — the copper boxing the pads in, structured so an agent can act
        // on it without re-parsing the prose reason.
        if !r.blockers.is_empty() {
            doc["blockers"] = Value::Array(r.blockers.iter().map(Blocker::to_json).collect());
        }
        if let Some(a) = &r.attempted {
            doc["attempted"] = a.clone();
        }
        if !r.escape.is_empty() {
            doc["escape"] = Value::Array(r.escape.iter().map(|e| e.to_json()).collect());
        }
        if !r.floor.is_empty() {
            doc["floor"] = Value::Array(r.floor.iter().map(|f| f.to_json()).collect());
        }
        // R4-12 — a `laid_not_connected` miss: where the two halves stopped and
        // what sits on the straight line between the pads.
        if let Some(u) = &r.unjoined {
            doc["unjoined"] = u.clone();
        }
        if !r.corridor_pads.is_empty() {
            doc["corridor_pads"] = Value::Array(r.corridor_pads.clone());
        }
        // R4-09 — the nets this route MOVED, before vs after, measured on the
        // board. `shoved` counts world items and names nobody; this names them.
        // Absent (not an empty array) when nothing else moved, so the ordinary
        // route's report is unchanged in shape.
        if !extras.shoved_nets.is_empty() {
            doc["shoved_nets"] = Value::Array(extras.shoved_nets.clone());
            doc["shoved_length_mm"] = json!(extras
                .shoved_nets
                .iter()
                .map(|n| n["delta_mm"].as_f64().unwrap_or(0.0))
                .sum::<f64>());
        }
        if let Some(m) = minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        if suggest {
            report_suggestion(suggested, extras.suggestion);
        }
        if let Some(u) = extras.escape_used {
            println!(
                "route: escape retry {} of {} succeeded: {} off {} on the {} side at ({:.3}, {:.3}) \
                 [layer {}] — the direct escape was blocked (R3-14)",
                u["attempt"], extras.escape_attempts.len(), u["kind"].as_str().unwrap_or(""),
                u["pad"].as_str().unwrap_or(""), u["side"].as_str().unwrap_or(""),
                u["at"][0].as_f64().unwrap_or(0.0), u["at"][1].as_f64().unwrap_or(0.0),
                u["layer"].as_str().unwrap_or(""),
            );
        } else if !extras.escape_attempts.is_empty() {
            println!(
                "route: tried {} alternative pad escape(s) (other sides / a via dip); none \
                 connected cleanly — see escape_attempts in --json",
                extras.escape_attempts.len()
            );
        }
        if extras.parallel {
            println!(
                "route: --parallel — the pads were already connected; this is an ADDITIONAL \
                 conductor laid alongside the existing copper"
            );
            if extras.parallel_overlap_mm > 0.05 {
                println!(
                    "route: WARNING {:.3} mm of it runs ON TOP of the copper it doubles — that \
                     is one wider trace, not two paths; steer it with --waypoints or route it \
                     on another --layer if you meant to double the current capacity",
                    extras.parallel_overlap_mm
                );
            }
        }
        if extras.trimmed.items_removed > 0 {
            println!(
                "route: trimmed {:.3} mm ({} item(s)) of copper that hung off the connecting \
                 path (spur / loop) before committing",
                extras.trimmed.length_mm, extras.trimmed.items_removed
            );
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
            // R4-09 — the net's copper IN TOTAL after this write, not just this
            // connection's share, so an agent can watch a net it already
            // committed without re-`dump`ing and hand-summing it.
            println!(
                "  net [{}] {} {:.3} mm, {} seg, {} via in total ({})",
                extras.net_total.0,
                // A dry run wrote nothing, so the total is what it WOULD be.
                if dry_run { "would hold" } else { "now holds" },
                extras.net_total.1,
                extras.net_total.2,
                extras.net_total.3,
                if (extras.net_total.1 - r.length_mm).abs() <= 1e-6
                    && extras.net_total.2 == r.segments
                {
                    "all of it laid by this route".to_string()
                } else {
                    format!("{:.3} mm of it laid by this route", r.length_mm)
                },
            );
            if r.vias_reused > 0 {
                println!(
                    "  reused {} existing same-net via(s) at the requested point(s) instead of \
                     stacking a duplicate drill",
                    r.vias_reused
                );
            }
            if let Some(d) = det {
                if let Some(ratio) = d.ratio {
                    println!("  detour: {ratio:.2}x ({:.3} mm laid / {:.3} mm straight)", length_mm, d.straight_mm);
                }
                if let Some(w) = d.warning(length_mm) {
                    println!("route: WARNING {w}");
                }
            }
        } else {
            // Honest failure: state the status + the actionable reason, plus the
            // copper actually laid (so an agent sees a `committed_not_connected`
            // route DID lay metal but did not join the pads).
            println!(
                "route: {} — {} ({:.3} mm, {} seg, {} via attempted, NOT persisted; layer {layer})",
                r.status.as_str().to_uppercase(),
                r.reason,
                r.length_mm,
                r.segments,
                r.vias,
            );
            // R3-24 — name every offending spot, not just the worst one in the
            // reason line: an agent fixing an edge refusal needs to know whether
            // it is one corner or the whole escape.
            // R4-12 — the gap and the corridor pads, in the same one-line
            // shape as the blockers below them.
            if let Some(u) = &r.unjoined {
                println!(
                    "  unjoined: {:.3} mm gap — ({:.3}, {:.3}) to ({:.3}, {:.3}), {} side",
                    u["gap_mm"].as_f64().unwrap_or(0.0),
                    u["from_at"][0].as_f64().unwrap_or(0.0),
                    u["from_at"][1].as_f64().unwrap_or(0.0),
                    u["to_at"][0].as_f64().unwrap_or(0.0),
                    u["to_at"][1].as_f64().unwrap_or(0.0),
                    u["side"].as_str().unwrap_or(""),
                );
            }
            for c in r.corridor_pads.iter().take(4) {
                println!(
                    "  on the straight line: {} [{}] at ({:.3}, {:.3}), {:.3} mm off it{}",
                    c["pad"].as_str().unwrap_or(""),
                    c["net"].as_str().unwrap_or(""),
                    c["at"][0].as_f64().unwrap_or(0.0),
                    c["at"][1].as_f64().unwrap_or(0.0),
                    c["distance_mm"].as_f64().unwrap_or(0.0),
                    match (
                        c["same_part_as"].as_str().unwrap_or(""),
                        c["part_pads"].as_u64().unwrap_or(0),
                    ) {
                        ("", _) => String::new(),
                        (end, n) if n <= SMALL_PART_PADS => format!(
                            " — a pad of the {n}-pad part you are routing {end} (PLACEMENT: \
                             check its rotation)"
                        ),
                        (end, n) => format!(" — a pad of the same {n}-pad part as the {end} pad"),
                    },
                );
            }
            for b in &r.blockers {
                println!("  blocked: {} by {}", b.pad, b.one_line());
            }
            for h in r.edge_hits.iter().take(8) {
                println!("  board edge: {}", h.one_line());
            }
            if r.edge_hits.len() > 8 {
                println!("  board edge: … {} more", r.edge_hits.len() - 8);
            }
        }
        // R4-09 — say WHICH neighbours this route moved and by how much. The
        // committing route's own report is never revised, so the only place an
        // agent can learn that an earlier net just grew is the report of the
        // route that grew it.
        if !extras.shoved_nets.is_empty() {
            println!(
                "route: NOTE this route moved {} other net(s)' copper (PNS shove); their \
                 committed reports are now out of date:",
                extras.shoved_nets.len()
            );
            for n in extras.shoved_nets.iter().take(8) {
                println!(
                    "  shoved [{}] {:.3} -> {:.3} mm ({:+.3}), {} -> {} seg, {} -> {} via",
                    n["net"].as_str().unwrap_or(""),
                    n["length_before_mm"].as_f64().unwrap_or(0.0),
                    n["length_after_mm"].as_f64().unwrap_or(0.0),
                    n["delta_mm"].as_f64().unwrap_or(0.0),
                    n["segments_before"].as_u64().unwrap_or(0),
                    n["segments_after"].as_u64().unwrap_or(0),
                    n["vias_before"].as_u64().unwrap_or(0),
                    n["vias_after"].as_u64().unwrap_or(0),
                );
            }
            if extras.shoved_nets.len() > 8 {
                println!("  … {} more in --json `shoved_nets`", extras.shoved_nets.len() - 8);
            }
        }
        for (i, w) in path.waypoints.iter().enumerate() {
            match w.distance_mm {
                Some(d) if w.visited => println!(
                    "  waypoint {} ({:.3}, {:.3}) [{} leg, {}]: visited ({d:.3} mm from the laid path, tolerance {:.3} mm)",
                    i + 1, w.x, w.y, w.leg, w.layer, w.tolerance_mm
                ),
                Some(d) => println!(
                    "  waypoint {} ({:.3}, {:.3}) [{} leg, {}]: NOT VISITED — the laid path passes {d:.3} mm away \
                     (tolerance {:.3} mm); the router dropped this hint",
                    i + 1, w.x, w.y, w.leg, w.layer, w.tolerance_mm
                ),
                None => println!(
                    "  waypoint {} ({:.3}, {:.3}) [{} leg, {}]: NOT VISITED — the route laid no copper \
                     on the net on that layer",
                    i + 1, w.x, w.y, w.leg, w.layer
                ),
            }
        }
        if dropped > 0 && r.connected {
            println!("route: WARNING {dropped} of {} waypoint(s) not visited", path.waypoints.len());
        }
        if let Some(m) = minted {
            println!("{}", state_tag::line(m));
        }
    }
}

/// Print the suggested-waypoint line for the human report: the corridor, or a
/// note that a direct route needs no detour.
fn report_suggestion(suggested: &[(f64, f64)], outcome: Option<&suggest::Suggestion>) {
    if let Some(sg) = outcome {
        println!("suggest: {} — {}", sg.status.as_str(), sg.reason);
    }
    if suggested.is_empty() {
        if outcome.is_none() {
            println!("suggest: no detour needed (direct)");
        }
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

/// What `rip --net` removed (and deliberately kept), counted SEPARATELY so a
/// via loss is never hidden inside one "track item(s)" total (E9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct RipCounts {
    /// Segments + arcs removed.
    tracks_removed: usize,
    /// Vias removed (only with `include_vias`).
    vias_removed: usize,
    /// The net's vias left in place (without `include_vias`).
    vias_kept: usize,
}

/// Remove the segments and arcs carrying `net_code`; its VIAS are removed only
/// when `include_vias` is set, otherwise they are kept and counted (E9). A net's
/// vias are often hand-placed GND stitches (the `islands` → `via` → `fill` loop)
/// that a "re-route this net" rip must not silently destroy.
fn rip_net(board: &mut Board, net_code: i32, include_vias: bool) -> RipCounts {
    let mut c = RipCounts::default();
    board.tracks.retain(|t| {
        if track_net(t) != net_code {
            return true;
        }
        match t {
            TrackItem::Via(_) if include_vias => {
                c.vias_removed += 1;
                false
            }
            TrackItem::Via(_) => {
                c.vias_kept += 1;
                true
            }
            TrackItem::Track(_) | TrackItem::Arc(_) => {
                c.tracks_removed += 1;
                false
            }
        }
    });
    c
}

/// Remove every track/arc on `net_code` (and its vias only with `include_vias`)
/// and persist. Takes the ALREADY-LOADED board (the caller resolved the net code
/// from it) plus `board_path` for the snapshot / write target — so the file is
/// parsed once, not twice. [review cmd_rip double-parse]
#[allow(clippy::too_many_arguments)]
pub fn rip(
    mut board: Board,
    board_path: &str,
    net_code: i32,
    net_label: &str,
    include_vias: bool,
    dry_run: bool,
    out: Option<&str>,
    as_json: bool,
) {
    // R3-37 — what exactly is about to go (and, with --dry-run, what WOULD go).
    let doomed: Vec<Value> = (0..board.tracks.len())
        .filter(|&i| {
            track_net(&board.tracks[i]) == net_code
                && (include_vias || !matches!(board.tracks[i], TrackItem::Via(_)))
        })
        .map(|i| describe_track(&board, i))
        .collect();
    let removed_length: f64 = doomed
        .iter()
        .map(|d| d["length_mm"].as_f64().unwrap_or(0.0))
        .sum();
    let counts = rip_net(&mut board, net_code, include_vias);
    let removed = counts.tracks_removed + counts.vias_removed;

    if dry_run {
        if as_json {
            let doc = json!({
                "dry_run": true,
                "net": net_code,
                "net_label": net_label,
                // R4 tier-4 — `removed` is documented as the TOTAL, and a gate
                // written `if removed == 0: nothing to do` skipped a real rip
                // because a dry run pinned it to 0. It is now the true total
                // either way; `dry_run: true` (and the text form) says nothing
                // was written. `would_remove` stays as the explicit alias.
                "removed": removed,
                "would_remove": removed,
                "tracks_removed": counts.tracks_removed,
                "vias_removed": counts.vias_removed,
                "vias_kept": counts.vias_kept,
                "length_mm": removed_length,
                "items": doomed,
                "include_vias": include_vias,
            });
            println!("{}", serde_json::to_string_pretty(&doc).unwrap());
        } else {
            println!(
                "rip: [dry-run] would remove {} track/arc segment(s) and {} via(s) \
                 ({removed_length:.3} mm) on net {net_code} [{net_label}]; nothing was written",
                counts.tracks_removed, counts.vias_removed
            );
            for d in &doomed {
                println!("  would remove: {d}");
            }
        }
        return;
    }

    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(board_path);
    }
    write_board(&board, dest);
    let minted = in_place
        .then(|| state_tag::mint(board_path, "rip", &format!("net={net_label}")));

    if as_json {
        let mut doc: Value = json!({
            "net": net_code,
            "net_label": net_label,
            // `removed` stays the total of items deleted (back-compat); the split
            // below says WHAT went, and `vias_kept` what deliberately stayed.
            "removed": removed,
            "tracks_removed": counts.tracks_removed,
            "vias_removed": counts.vias_removed,
            "vias_kept": counts.vias_kept,
            "include_vias": include_vias,
            "length_mm": removed_length,
            "items": doomed,
        });
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "rip: removed {} track/arc segment(s) and {} via(s) on net {net_code} [{net_label}]",
            counts.tracks_removed, counts.vias_removed
        );
        if counts.vias_kept > 0 {
            println!(
                "rip: kept {} via(s) on [{net_label}] (pass --include-vias to remove them too)",
                counts.vias_kept
            );
        }
        if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        }
    }
}

/// §8.3 — `rip --connection A-B` removes ONLY the copper on the A↔B leg, not the
/// whole net. ESP_EN may span four pads / many sub-routes; ripping one connection
/// must leave the others intact. We use KiCad's own from/to path primitive
/// (`FromToCache::is_on_from_to_path`, the length-matching path finder): build
/// connectivity, then keep only the track/arc/via items that lie on the unique
/// electrical path between the two named pads and delete just those.
///
/// `from`/`to` are `ref.pin` (e.g. `C8.1`); the from/to cache names pads
/// `<ref>-<pin>` (e.g. `C8-1`). If the two pads share no unique path (they are
/// already unconnected, or a loop makes the path ambiguous), nothing is removed and
/// the caller is told — that is safer than falling back to a whole-net wipe (the
/// very bug this fixes).
/// Endpoints (mm) of a track/arc/via — a via contributes its centre once.
fn track_ends_mm(t: &TrackItem) -> Vec<(f64, f64)> {
    match t {
        TrackItem::Track(x) => vec![
            (iu_mm(x.start.x), iu_mm(x.start.y)),
            (iu_mm(x.end.x), iu_mm(x.end.y)),
        ],
        TrackItem::Arc(x) => vec![
            (iu_mm(x.track.start.x), iu_mm(x.track.start.y)),
            (iu_mm(x.track.end.x), iu_mm(x.track.end.y)),
        ],
        TrackItem::Via(x) => vec![(iu_mm(x.track.start.x), iu_mm(x.track.start.y))],
    }
}

/// §H1.3 — clean up the fragments a `rip --connection` just orphaned.
///
/// The from/to path query deletes the items ON the path; what can survive is a
/// stub whose neighbour was on it — agents saw a 0.127 mm and a 0.07 mm leftover
/// inside a pad, each a DRC `unconnected_items` error that `status` reported as
/// 0 unconnected.
///
/// Scope is deliberately tight, so this can NEVER eat copper the rip did not
/// touch: a remaining track/arc is removed only when (1) it is on the ripped
/// `net`, (2) one of its ends is FREE — it is not inside a pad of that net, no
/// other remaining item ENDS within tolerance of it, and it does not land on a
/// same-net same-layer track's BODY (a T junction, which KiCad's connectivity
/// joins) — and (3) that same free end coincides with an end of something this
/// rip removed (the `freed` set). A track that was already dangling before the
/// rip (e.g. copper that ends inside a pour) fails (3) and stays. Removals feed
/// back into `freed`, so a chain of stubs unwinds; the loop is bounded by the
/// track count.
///
/// Returns the number of orphans removed.
fn cleanup_orphans(board: &mut Board, net: i32, freed: &[(f64, f64)]) -> Vec<Value> {
    // Tolerance: a tenth of a mm covers KiCad's endpoint snapping without
    // reaching a neighbouring feature.
    const TOL: f64 = 0.01;
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1) <= TOL;

    // Pads on this net (a track ending on one of them is anchored, not dangling).
    // Cloned up front so the sweep below can mutate `board.tracks`.
    let pads: Vec<kicad_pcb::pad::Pad> = board
        .footprints
        .iter()
        .flat_map(|fp| fp.pads.iter())
        .filter(|pad| pad.connected.net_code == net)
        .cloned()
        .collect();
    let on_pad = |p: (f64, f64)| {
        pads.iter()
            .any(|pad| crate::place::pad_contains_mm(pad, p.0, p.1))
    };

    let mut freed: Vec<(f64, f64)> = freed.to_vec();
    // R3-37 — WHAT the sweep took, not just how many: an agent saw
    // `orphans_removed: 2` and only found out from the next `islands` run that
    // the sweep had re-stranded two pads and floated a via.
    let mut removed: Vec<Value> = Vec::new();
    loop {
        // Every endpoint of the copper still on the board, by item.
        let ends: Vec<Vec<(f64, f64)>> = board.tracks.iter().map(track_ends_mm).collect();
        // Same-net track BODIES, so an end that lands mid-trace (a T junction,
        // which KiCad's connectivity joins) is not mistaken for dangling.
        type Body = (Vec<(f64, f64)>, f64, PcbLayerId);
        let bodies: Vec<Option<Body>> = board
            .tracks
            .iter()
            .map(|t| {
                track_geometry(t)
                    .filter(|(_, _, _, code)| *code == net)
                    .map(|(pts, w, layer, _)| (pts, w, layer))
            })
            .collect();
        let mut victim = None;
        for (i, t) in board.tracks.iter().enumerate() {
            if matches!(t, TrackItem::Via(_)) || track_net(t) != net {
                continue;
            }
            let my_layer = bodies[i].as_ref().map(|(_, _, l)| *l);
            for &e in &ends[i] {
                if on_pad(e) {
                    continue;
                }
                let at_node = ends
                    .iter()
                    .enumerate()
                    .any(|(j, other)| j != i && other.iter().any(|&o| near(o, e)));
                let mid_trace = bodies.iter().enumerate().any(|(j, b)| {
                    let Some((pts, w, layer)) = b else { return false };
                    j != i
                        && my_layer.map(|l| l == *layer).unwrap_or(false)
                        && pts.windows(2).any(|s| {
                            point_seg_dist_mm(e.0, e.1, s[0].0, s[0].1, s[1].0, s[1].1)
                                <= (w / 2.0).max(TOL)
                        })
                });
                if at_node || mid_trace || !freed.iter().any(|&f| near(f, e)) {
                    continue;
                }
                victim = Some(i);
                break;
            }
            if victim.is_some() {
                break;
            }
        }
        let Some(i) = victim else { break };
        for e in track_ends_mm(&board.tracks[i]) {
            freed.push(e);
        }
        removed.push(describe_track(board, i));
        board.tracks.remove(i);
    }
    removed
}

/// One track item as an agent-facing row: what it is, where it is, how long.
/// Shared by `rip`'s removal lists (R3-37).
fn describe_track(board: &Board, i: usize) -> Value {
    let t = &board.tracks[i];
    let names = crate::netindex::NetIndex::build(board);
    let ends = track_ends_mm(t);
    json!({
        "kind": track_kind_str(t),
        "net": names.code_name(track_net(t)),
        "code": track_net(t),
        "layer": track_layer_name(board, t),
        "start": [ends[0].0, ends[0].1],
        "end": [ends[ends.len() - 1].0, ends[ends.len() - 1].1],
        "length_mm": track_len_mm(t),
    })
}

/// R3-37 — the pads this edit STRANDED: pads on the net (other than the two the
/// caller named) that lost an electrical partner. `rip --connection` walks the
/// from/to path, and a trunk segment on that path can be the only link a third
/// pad had, so the reach of a rip is genuinely wider than "the A-B leg".
fn stranded_pads(before: &Board, after: &Board, net: i32, skip: &[String]) -> Vec<Value> {
    use kicad_connectivity::{BoardItemRef, ConnectivityData};
    let pads: Vec<(usize, usize, String)> = before
        .footprints
        .iter()
        .enumerate()
        .flat_map(|(fi, fp)| {
            fp.pads
                .iter()
                .enumerate()
                .filter(move |(_, pad)| pad.connected.net_code == net)
                .map(move |(pi, pad)| (fi, pi, format!("{}.{}", fp.reference(), pad.number)))
        })
        .collect();
    if pads.is_empty() {
        return Vec::new();
    }
    let count = |b: &Board, fi: usize, pi: usize| {
        let mut data = ConnectivityData::build_without_ratsnest(b);
        data.connected_items(BoardItemRef::Pad(fi, pi), 0)
            .iter()
            .filter(|r| matches!(r, BoardItemRef::Pad(..)))
            .count()
    };
    let mut out = Vec::new();
    for (fi, pi, label) in pads {
        if skip.contains(&label) {
            continue;
        }
        let (b, a) = (count(before, fi, pi), count(after, fi, pi));
        if a < b {
            out.push(json!({ "pad": label, "partners_before": b, "partners_after": a }));
        }
    }
    out
}

/// R3-37 / R4-11 — vias on the net that this edit left DANGLING, by the same
/// test `drc` uses.
///
/// The old test here was "no track end inside the via's own radius, and not in
/// a pad". A via whose only remaining copper is a stub on ONE layer passes that
/// test and fails DRC's: smoke555 saw `rip --connection` report
/// `floating_vias: []` and `drc --quick` report `via_dangling: 1` one command
/// later, for the same via. Round 3 already made `clean --dangling` use
/// `ConnectivityData::test_track_endpoint_dangling` (the port of
/// `CONNECTIVITY_DATA::TestTrackEndpointDangling`, which calls a via dangling
/// when it has no connections at all OR every connection is on a single layer —
/// i.e. the hole bridges nothing). Use the same one here, so rip and DRC can
/// never disagree.
///
/// `before` is the pre-edit board: a via that was ALREADY dangling is still
/// listed (DRC will report it) but flagged `pre_existing`, so the reach of THIS
/// edit stays readable.
fn floating_vias(board: &Board, before: &Board, net: i32) -> Vec<Value> {
    use kicad_connectivity::{BoardItemRef, ConnectivityData};
    let dangling_at = |b: &Board| -> Vec<(f64, f64)> {
        let mut conn = ConnectivityData::build_without_ratsnest(b);
        b.tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| matches!(t, TrackItem::Via(_)) && track_net(t) == net)
            .filter(|(i, _)| conn.test_track_endpoint_dangling(BoardItemRef::Via(*i), true).is_some())
            .map(|(_, t)| track_ends_mm(t)[0])
            .collect()
    };
    let was = dangling_at(before);
    let names = crate::netindex::NetIndex::build(board);
    let now: Vec<(f64, f64)> = dangling_at(board);
    let mut out = Vec::new();
    for t in board.tracks.iter() {
        let TrackItem::Via(v) = t else { continue };
        if v.track.connected.net_code != net {
            continue;
        }
        let c = (iu_mm(v.track.start.x), iu_mm(v.track.start.y));
        if !now.iter().any(|&p| (p.0 - c.0).hypot(p.1 - c.1) <= 1e-6) {
            continue;
        }
        let pre = was.iter().any(|&p| (p.0 - c.0).hypot(p.1 - c.1) <= 1e-6);
        out.push(json!({
            "at": [c.0, c.1],
            // The PADSTACK copper diameter `dump`/`locate` report, not the
            // via's track width (which is not what an agent sees anywhere else).
            "diameter_mm": crate::query::ViaGeometry::of(v).diameter_mm,
            "net": names.code_name(net),
            // The same finding `drc` reports for this via.
            "drc": "via_dangling",
            "pre_existing": pre,
        }));
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub fn rip_connection(
    mut board: Board,
    board_path: &str,
    from: RefPin,
    to: RefPin,
    keep_orphans: bool,
    dry_run: bool,
    out: Option<&str>,
    as_json: bool,
) {
    use kicad_connectivity::{BoardItemRef, ConnectivityData, FromToCache};

    // Resolve the two pads (they must exist) — the path query keys on them, and
    // on the `<ref>-<pin>` endpoint names for the from/to fallback.
    let from_ix = pad_idx(&board, from);
    let to_ix = pad_idx(&board, to);
    let from_name = format!("{}-{}", from.refdes, from.pin);
    let to_name = format!("{}-{}", to.refdes, to.pin);
    let pad_net = board.footprints[from_ix.fp].pads[from_ix.pad].connected.net_code;

    // R4-11 — WHICH copper is the A↔B leg?
    //
    // This used to be KiCad's from/to primitive alone (`is_on_from_to_path`,
    // the length-matching path finder). Its `uniquePathBetweenNodes` is a
    // path-ENUMERATING BFS that does not stop at the target: when more than one
    // path reaches it — which happens for something as ordinary as two
    // collinear segments meeting inside a pad — it records the LAST one found
    // and reports MULTIPLE_PATHS, and `cacheFromToPaths` caches that path's
    // items anyway. On smoke555, `rip --connection J1.1-U1.4` then claimed
    // U1.4's stub out to the U1.4↔U1.8 dip via (and the via), the orphan sweep
    // unwound the rest of that dip, and a separate connection lost its copper:
    // `tracks_removed: 8, length_mm: 24.917` for an 18.723 mm connection. On
    // the `routed` fixture the same over-reach stranded R11.1 when ripping
    // U3.35-U4.5.
    //
    // So take the leg the way `route` measures the copper it lays (R3-27): the
    // SHORTEST pad-to-pad path through the net's own copper
    // ([`route_path::connection_path`], with an empty `before` set so ALL of the
    // net's copper is in the graph). The result is a genuine electrical path
    // between exactly these two pads, so the rip can no longer take a branch
    // that serves a third one. The from/to primitive stays as the fallback for
    // the cases the contact graph cannot answer (the pads joined only through a
    // pour, or through copper this graph does not model).
    let remove: Vec<usize> = {
        let all = std::collections::HashSet::new();
        match crate::route_path::connection_path(&board, &all, pad_net, from_ix, to_ix) {
            Some(path) => {
                let mut v: Vec<usize> = path.pieces.iter().map(|p| p.item).collect();
                v.sort_unstable();
                v.dedup();
                v
            }
            None => {
                let mut conn = ConnectivityData::build_without_ratsnest(&board);
                let mut cache = FromToCache::new();
                cache.rebuild(&board);
                (0..board.tracks.len())
                    .filter(|&i| {
                        let item = match &board.tracks[i] {
                            TrackItem::Track(_) => BoardItemRef::Track(i),
                            TrackItem::Arc(_) => BoardItemRef::Arc(i),
                            TrackItem::Via(_) => BoardItemRef::Via(i),
                        };
                        cache.is_on_from_to_path(item, &from_name, &to_name, &mut conn)
                    })
                    .collect()
            }
        }
    };

    let net_label = crate::netindex::NetIndex::build(&board).code_name(pad_net);

    let removed = remove.len();
    let vias_removed = remove
        .iter()
        .filter(|&&i| matches!(board.tracks[i], TrackItem::Via(_)))
        .count();
    let tracks_removed = removed - vias_removed;
    // R3-37 — name what goes: the path items here, the swept orphans below.
    let removed_items: Vec<Value> = remove.iter().map(|&i| describe_track(&board, i)).collect();
    let before_board = board.clone();
    // The endpoints this rip is about to free — the anchor for the orphan sweep.
    let freed: Vec<(f64, f64)> = remove
        .iter()
        .flat_map(|&i| track_ends_mm(&board.tracks[i]))
        .collect();
    // The net the sweep and the reach report are scoped to: the PADS' net (it
    // is the same net the removed items carry, and it is still right when the
    // path is empty because the pads were already unconnected).
    let net_code = pad_net;
    // Remove by descending index so earlier indices stay valid as we delete.
    let mut remove_sorted = remove;
    remove_sorted.sort_unstable_by(|a, b| b.cmp(a));
    for i in remove_sorted {
        board.tracks.remove(i);
    }

    // §H1.3 — sweep up the fragments the rip just orphaned (opt out with
    // --keep-orphans).
    let orphans: Vec<Value> = if keep_orphans || net_code <= 0 {
        Vec::new()
    } else {
        cleanup_orphans(&mut board, net_code, &freed)
    };
    let orphans_removed = orphans.len();
    // R3-37 — the REACH of the rip: pads it stranded, vias it left floating.
    let skip = vec![format!("{from}"), format!("{to}")];
    let stranded = stranded_pads(&before_board, &board, net_code, &skip);
    let floating = floating_vias(&board, &before_board, net_code);
    let removed_length: f64 = removed_items
        .iter()
        .chain(orphans.iter())
        .map(|d| d["length_mm"].as_f64().unwrap_or(0.0))
        .sum();

    if dry_run {
        if as_json {
            let doc = json!({
                "dry_run": true,
                "connection": format!("{from_name}-{to_name}"),
                "net_label": net_label,
                // R4 tier-4 — the true total (see the note in `rip`); nothing
                // is written, which `dry_run: true` says.
                "removed": removed,
                "would_remove": removed,
                "tracks_removed": tracks_removed,
                "vias_removed": vias_removed,
                "orphans_removed": orphans_removed,
                "length_mm": removed_length,
                "items": removed_items,
                "orphans": orphans,
                "stranded_pads": stranded,
                "floating_vias": floating,
            });
            println!("{}", serde_json::to_string_pretty(&doc).unwrap());
        } else {
            println!(
                "rip: [dry-run] would remove {tracks_removed} track/arc segment(s), \
                 {vias_removed} via(s) and sweep {orphans_removed} orphan(s) \
                 ({removed_length:.3} mm) on connection {from}-{to} [{net_label}]; \
                 nothing was written"
            );
            for d in removed_items.iter() {
                println!("  would remove: {d}");
            }
            for d in orphans.iter() {
                println!("  would sweep (orphan): {d}");
            }
            for d in stranded.iter() {
                println!("  would strand: {d}");
            }
            for d in floating.iter() {
                println!("  would float a via: {d}");
            }
        }
        return;
    }

    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(board_path);
    }
    write_board(&board, dest);
    let minted = in_place
        .then(|| state_tag::mint(board_path, "rip", &format!("connection={from_name}-{to_name}")));

    if as_json {
        let mut doc: Value = json!({
            "connection": format!("{from_name}-{to_name}"),
            "net_label": net_label,
            "removed": removed,
            "tracks_removed": tracks_removed,
            "vias_removed": vias_removed,
            "orphans_removed": orphans_removed,
            "length_mm": removed_length,
            // R3-37 — WHICH items went, so `orphans_removed: 2` is actionable.
            "items": removed_items,
            "orphans": orphans,
            "stranded_pads": stranded,
            "floating_vias": floating,
        });
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        if orphans_removed > 0 {
            println!(
                "rip: swept up {orphans_removed} orphaned fragment(s) the rip left dangling \
                 (pass --keep-orphans to leave them)"
            );
            for d in orphans.iter() {
                println!("  orphan removed: {d}");
            }
        }
        for d in stranded.iter() {
            println!("  WARNING stranded by this rip: {d}");
        }
        for d in floating.iter() {
            println!("  WARNING via left floating (nothing attached): {d}");
        }
        if removed == 0 {
            println!(
                "rip: no copper on the {from}-{to} connection (the pads are already \
                 unconnected, or the path is ambiguous); removed 0 items [{net_label}]"
            );
        } else {
            println!(
                "rip: removed {tracks_removed} track/arc segment(s) and {vias_removed} via(s) \
                 on connection {from}-{to} [{net_label}]"
            );
        }
        if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_connectivity::{BoardItemRef, ConnectivityData};

    const REAL_BOARD: &str = "/root/workspace/kicad/qa/data/pcbnew/issue16182.kicad_pcb";

    /// E9 — `rip_net` removes a net's segments but KEEPS its vias unless
    /// `include_vias`, never touches another net's copper, and counts tracks and
    /// vias separately. (The old `rip_net` removed every `TrackItem` on the net,
    /// vias included, and returned one lumped count.)
    #[test]
    fn rip_net_keeps_vias_unless_included() {
        use kicad_pcb::pcb_track::{PcbTrack, PcbVia};
        let seg = |code: i32| {
            let mut t = PcbTrack::default();
            t.connected.net_code = code;
            TrackItem::Track(t)
        };
        let via = |code: i32| {
            let mut v = PcbVia::default();
            v.track.connected.net_code = code;
            TrackItem::Via(Box::new(v))
        };
        let mk = || Board {
            tracks: vec![seg(1), via(1), seg(1), via(1), seg(2), via(2)],
            ..Default::default()
        };

        let mut b = mk();
        let c = rip_net(&mut b, 1, false);
        assert_eq!(c, RipCounts { tracks_removed: 2, vias_removed: 0, vias_kept: 2 });
        assert_eq!(b.tracks.iter().filter(|t| matches!(t, TrackItem::Via(_))).count(), 3);
        assert_eq!(b.tracks.iter().filter(|t| track_net(t) == 1).count(), 2, "net 1's vias stay");
        assert_eq!(b.tracks.iter().filter(|t| track_net(t) == 2).count(), 2, "net 2 untouched");

        let mut b = mk();
        let c = rip_net(&mut b, 1, true);
        assert_eq!(c, RipCounts { tracks_removed: 2, vias_removed: 2, vias_kept: 0 });
        assert!(b.tracks.iter().all(|t| track_net(t) == 2), "only net 2 copper remains");
        assert_eq!(b.tracks.len(), 2);
    }

    /// The single declarative via-sizing authority (§3.1): board-current when no
    /// class via, the net-class via (the durable fab seed) when set, and the
    /// per-op override on top — the same resolution `route` and `via` both use.
    #[test]
    fn resolve_via_size_is_declarative() {
        use crate::fab_profiles::FabProfile;
        use kicad_pcb::netinfo::NetinfoItem;

        // 1) No project, fresh board → board-current (KiCad default 0.5/0.3).
        let board = Board::default();
        assert_eq!(
            resolve_via_size(&board, None, 0, None, None),
            (mm_to_iu(0.5), mm_to_iu(0.3))
        );

        // 2) Sibling project Default class via 0.6/0.3 (what `init --fab` seeds) →
        //    the net-class via, fab-legal by construction (annular 0.15 >= 0.13).
        let dir = std::env::temp_dir().join(format!("pcbr_rvs_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bp = dir.join("b.kicad_pcb");
        std::fs::write(&bp, "(kicad_pcb)").unwrap();
        crate::netclass::seed_default_class_via(bp.to_str().unwrap(), 0.6, 0.3);
        let project = crate::netclass::load_sibling_project(bp.to_str().unwrap());

        let mut b = Board::default();
        b.net_info.append_net(NetinfoItem::new("GND", 1));
        let (d, dr) = resolve_via_size(&b, project.as_ref(), 1, None, None);
        assert_eq!((d, dr), (mm_to_iu(0.6), mm_to_iu(0.3)));
        assert!(
            (d - dr) / 2 >= FabProfile::jlcpcb().annular_min,
            "resolved via is fab-legal (no 0.5 mm / 0.10 mm-annular via)"
        );

        // 3) The per-op override (`--via-size`/`--via-drill`) wins over the class.
        let over = resolve_via_size(&b, project.as_ref(), 1, Some(mm_to_iu(0.8)), Some(mm_to_iu(0.4)));
        assert_eq!(over, (mm_to_iu(0.8), mm_to_iu(0.4)));

        std::fs::remove_dir_all(&dir).ok();
    }

    /// KiCad's `NETCLASS` via inheritance: a net assigned to a class that sets NO
    /// via of its own (e.g. a `Power` class with `via_diameter = None`, like GND on
    /// the trail-cam board) inherits the **Default** class's via — it must NOT fall
    /// through to the 0.5/0.3 board-current default and produce a sub-fab via. This
    /// is the regression guard for Bug 2.
    #[test]
    fn resolve_via_size_inherits_default_class_via_for_no_via_class() {
        use kicad_pcb::netinfo::NetinfoItem;
        use serde_json::json;

        // Default class via 0.6/0.3; a sibling `Power` class with NO via override;
        // GND assigned to `Power` (the trail-cam shape exactly).
        let project = json!({
            "meta": { "version": 5 },
            "net_settings": {
                "meta": { "version": 5 },
                "classes": [
                    { "name": "Default", "priority": 2147483647,
                      "clearance": 0.2, "track_width": 0.2,
                      "via_diameter": 0.6, "via_drill": 0.3 },
                    { "name": "Power", "priority": 0, "track_width": 0.4 }
                ],
                "netclass_assignments": { "GND": ["Power"] },
                "netclass_patterns": []
            }
        });

        let mut b = Board::default();
        b.net_info.append_net(NetinfoItem::new("GND", 1));

        // GND -> Power (via = None) -> inherits Default's 0.6/0.3, NOT 0.5/0.3.
        let (d, dr) = resolve_via_size(&b, Some(&project), 1, None, None);
        assert_eq!(
            (d, dr),
            (mm_to_iu(0.6), mm_to_iu(0.3)),
            "Power-class net inherits the Default class via (not the 0.5 board default)"
        );

        // A class that DOES set its own via still overrides the inherited Default.
        let project2 = json!({
            "meta": { "version": 5 },
            "net_settings": {
                "meta": { "version": 5 },
                "classes": [
                    { "name": "Default", "priority": 2147483647,
                      "via_diameter": 0.6, "via_drill": 0.3 },
                    { "name": "Fat", "priority": 0, "via_diameter": 0.8, "via_drill": 0.4 }
                ],
                "netclass_assignments": { "GND": ["Fat"] },
                "netclass_patterns": []
            }
        });
        let (d2, dr2) = resolve_via_size(&b, Some(&project2), 1, None, None);
        assert_eq!(
            (d2, dr2),
            (mm_to_iu(0.8), mm_to_iu(0.4)),
            "a class with its own via overrides the inherited Default via"
        );
    }

    fn pad_ix(b: &Board, r: &str, p: &str) -> (usize, usize) {
        let f = b.footprints.iter().position(|x| x.reference() == r).unwrap();
        let pi = b.footprints[f].pads.iter().position(|x| x.number == p).unwrap();
        (f, pi)
    }

    /// Build a `RouteRequest` for a test, verifying connectivity per route (the
    /// single-`route`-command behavior the per-route classification tests rely on
    /// — e.g. asserting `CommittedNotConnected`).
    fn req<'a>(
        from: (&'a str, &'a str),
        to: (&'a str, &'a str),
        layer: &'a str,
        width_iu: Option<i32>,
        waypoints: &'a [Waypoint],
        via_at: Option<(f64, f64)>,
        project: Option<&'a Value>,
    ) -> RouteRequest<'a> {
        RouteRequest {
            from: RefPin::new(from.0, from.1),
            to: RefPin::new(to.0, to.1),
            layer,
            width_iu,
            waypoints,
            via_at,
            via2_at: None,
            via_size_iu: None,
            via_drill_iu: None,
            project,
            verify_connectivity: true,
        }
    }

    /// Same-layer route, test shape (old positional signature) — routes on the
    /// requested `layer` (both pads expose it).
    fn run_route_t(
        board: &mut Board,
        from: (&str, &str),
        to: (&str, &str),
        layer: &str,
        width_iu: Option<i32>,
        waypoints: &[Waypoint],
        project: Option<&Value>,
    ) -> RouteResult {
        let r = req(from, to, layer, width_iu, waypoints, None, project);
        run_route(board, &r, layer)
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
        let r = run_route_t(&mut board, ("P1", "1"), ("P2", "1"), "F.Cu", None, &[], Some(&project));
        assert!(r.completed, "PWR route must complete");
        let pwr_widths = track_widths_on_net(&board, pwr);
        assert!(!pwr_widths.is_empty(), "PWR must have committed copper");
        assert!(
            pwr_widths.iter().all(|&w| w == 400_000),
            "PWR copper must be the Power class width 0.4 mm (got {pwr_widths:?})"
        );

        // Control: route SIG (default class) on the same board → 0.2 mm (the
        // project's Default class width), distinctly NOT the Power width.
        let r2 = run_route_t(&mut board, ("S1", "1"), ("S2", "1"), "F.Cu", None, &[], Some(&project));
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
        let r = run_route_t(&mut board, ("P1", "1"), ("P2", "1"), "F.Cu", None, &[], None);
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
        let mut obstacle = PcbTrack {
            start: Vector2I::new(mm_to_iu(110.0), mm_to_iu(98.0)),
            end: Vector2I::new(mm_to_iu(110.0), mm_to_iu(102.0)),
            width: mm_to_iu(0.2),
            ..Default::default()
        };
        obstacle.item.layer = PcbLayerId::FCu;
        obstacle.connected.net_code = sig;
        board.tracks.push(TrackItem::Track(obstacle));

        let r = run_route_t(&mut board, ("P1", "1"), ("P2", "1"), "F.Cu", None, &[], Some(&project));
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
        let clearance = crate::metrics::run_drc_with_project(&board, None, Some(&project), false)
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

        let r = run_route_t(&mut board, ("C401", "2"), ("R405", "2"), "F.Cu", Some(250_000), &[], None);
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

        let r = run_route_t(&mut board, ("R202", "1"), ("SW201", "2"), "F.Cu", Some(250_000), &[], None);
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

        let rq = req(("R202", "1"), ("SW201", "2"), "F.Cu", Some(250_000), &[], None, None);
        let r = run_route_cross_layer(&mut board, &rq, "F.Cu", "B.Cu");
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

    /// H3.2 — a waypoint is "visited" only by copper on ITS OWN LEG'S LAYER. The
    /// old measurement took the nearest copper on ANY layer, so a trace running
    /// under the point on the other side of the board counted as a visit — which
    /// is how a route that laid a doubled-back spur on the wrong leg still
    /// reported `waypoints_dropped: 0`.
    ///
    /// Here one F.Cu segment passes exactly through (110, 100) and nothing is on
    /// B.Cu. A waypoint on the B.Cu (dip) leg must read NOT visited; the same
    /// point on an F.Cu leg must read visited.
    #[test]
    fn a_waypoint_is_not_visited_by_copper_on_another_layer() {
        use kicad_core::kiid::Kiid;
        use kicad_pcb::pcb_track::PcbTrack;

        let mut board = power_route_board();
        let net = 1;
        let before: std::collections::HashSet<String> =
            board.tracks.iter().map(track_uuid).collect();
        let mut seg = PcbTrack {
            start: Vector2I::new(mm_to_iu(100.0), mm_to_iu(100.0)),
            end: Vector2I::new(mm_to_iu(120.0), mm_to_iu(100.0)),
            width: mm_to_iu(0.25),
            ..Default::default()
        };
        seg.item.layer = PcbLayerId::FCu;
        seg.item.uuid = Kiid::new();
        seg.connected.net_code = net;
        board.tracks.push(TrackItem::Track(seg));

        let shape = RouteShape::Dip { outer: "F.Cu".into(), inner: "B.Cu".into() };
        let wp = |leg| vec![Waypoint { x: 110.0, y: 100.0, leg }];

        let mid = waypoint_visits(&board, &before, net, &wp(RouteLeg::Middle), &shape, None);
        assert_eq!(mid[0].layer, "B.Cu", "the dip leg runs on B.Cu");
        assert_eq!(mid[0].leg, "middle");
        assert!(
            !mid[0].visited,
            "an F.Cu trace passing UNDER a B.Cu waypoint is not a visit; got {mid:?}"
        );

        let outer = waypoint_visits(&board, &before, net, &wp(RouteLeg::From), &shape, None);
        assert_eq!(outer[0].layer, "F.Cu");
        assert!(outer[0].visited, "the same point on the F.Cu leg IS visited; got {outer:?}");
        assert_eq!(outer[0].distance_mm, Some(0.0));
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
        let r = run_route_t(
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
        let clearance = crate::metrics::run_drc_with_project(&board, None, None, false)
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
        let rq = req(("P1", "1"), ("P2", "1"), "In1.Cu", Some(250_000), &[], None, None);
        let (r, layer) = route_one(&mut board, &rq);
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

    /// 2-layer analog of the inner-dip: two F.Cu SMD pads routed with `--layer B.Cu`
    /// get JOINED by dipping onto the BACK layer through two through vias
    /// (F.Cu → via → B.Cu → via → F.Cu). On a 2-layer board B.Cu is the only "other"
    /// layer to decongest onto; before the fix `route_one` only dipped to INNER
    /// layers (`l != B.Cu`), so a 2-layer board could NEVER move an SMD→SMD net off
    /// F.Cu — the gap that left the trail-camera autoroute cramming every net onto
    /// one layer (0 vias, shorts). Now `route_one` dips to any enabled layer the
    /// pads don't expose, including B.Cu. [2-layer dip]
    #[test]
    fn bcu_dip_connects_two_smd_pads_on_two_layer_board() {
        let mut board = power_route_board(); // a plain 2-copper-layer board (F.Cu/B.Cu)
        let (af, ap) = pad_ix(&board, "P1", "1");
        let (bf, bp) = pad_ix(&board, "P2", "1");
        // Both pads are plain F.Cu SMD — start unconnected.
        {
            let mut c0 = ConnectivityData::build(&board);
            assert!(!c0
                .connected_items(BoardItemRef::Pad(af, ap), 0)
                .contains(&BoardItemRef::Pad(bf, bp)));
        }

        // Request B.Cu: neither F.Cu pad exposes it, so route_one takes the dip path.
        let rq = req(("P1", "1"), ("P2", "1"), "B.Cu", Some(250_000), &[], None, None);
        let (r, layer) = route_one(&mut board, &rq);
        assert_eq!(layer, "F.Cu->B.Cu->F.Cu", "must take the B.Cu-dip path");
        assert_eq!(
            r.status,
            RouteStatus::Connected,
            "B.Cu-dip must JOIN the two SMD pads (got {}: {})",
            r.status.as_str(),
            r.reason
        );
        assert_eq!(r.vias, 2, "two through vias: down to B.Cu and back up");

        let mut c1 = ConnectivityData::build(&board);
        assert!(
            c1.connected_items(BoardItemRef::Pad(af, ap), 0)
                .contains(&BoardItemRef::Pad(bf, bp)),
            "P1.1 and P2.1 must be connected after the B.Cu-dip"
        );

        // The decongesting middle leg landed on B.Cu, not F.Cu.
        let pwr = board.net_info.iter().find(|n| n.net_name == "PWR").unwrap().net_code;
        let on_bcu = board.tracks.iter().any(|t| {
            matches!(t, TrackItem::Track(x) if track_net(t) == pwr && x.item.layer == PcbLayerId::BCu)
        });
        assert!(on_bcu, "the B.Cu-dip's middle leg must be on B.Cu");
    }

    /// `--via-at` pins the DIP's from-side via at a chosen point, instead of the
    /// default ~1 mm hop off the pad. This is what lets a route drop its dip via
    /// into an open gap (away from a fine-pitch pad row) rather than wedged beside
    /// the source pad. Route P1→P2 dipping to B.Cu with the via pinned well off the
    /// default location, and assert a via actually lands there. [via-at dip]
    #[test]
    fn dip_via_at_pins_the_from_side_via() {
        let mut board = power_route_board(); // P1 at (100,100), P2 at (120,100)
        let (vx, vy) = (104.0, 103.0); // off the default via1 (~101,100), in open space

        let rq = req(("P1", "1"), ("P2", "1"), "B.Cu", Some(250_000), &[], Some((vx, vy)), None);
        let (r, layer) = route_one(&mut board, &rq);
        assert_eq!(layer, "F.Cu->B.Cu->F.Cu", "must take the B.Cu-dip path");
        assert_eq!(
            r.status,
            RouteStatus::Connected,
            "dip with --via-at must still connect (got {}: {})",
            r.status.as_str(),
            r.reason
        );
        // A via must sit at the pinned point — proving via-at controlled via1, not
        // the default hop (which would be ~1 mm off P1 at ~(101, 100)).
        let pinned = board.tracks.iter().any(|t| {
            matches!(t, TrackItem::Via(v)
                if (iu_mm(v.track.start.x) - vx).abs() < 0.05
                && (iu_mm(v.track.start.y) - vy).abs() < 0.05)
        });
        assert!(pinned, "a via must land at the --via-at point ({vx}, {vy})");
    }

    /// REGRESSION: in the B.Cu/inner dip the two through vias must straddle the
    /// connection — via1 (anchoring leg1 `from`→via1) beside `from`, and the AUTO
    /// via2 (anchoring leg3 via2→`to`) beside `to`. A previous bug computed them
    /// SWAPPED (via1 beside `to`, via2 beside `from`). The no-via-at case survived
    /// the swap because its long span fell on the B.Cu middle leg, but pinning via1
    /// with `--via-at` left BOTH vias next to `from`, so leg3 had to span the whole
    /// gap on the outer layer and the route never connected. Assert the two vias sit
    /// on OPPOSITE ends (near `from` and near `to`) of an asymmetric `--via-at` dip,
    /// and that it connects. [via-at dip]
    #[test]
    fn dip_via_at_via2_lands_beside_the_to_pad() {
        let mut board = power_route_board(); // P1(from) at (100,100), P2(to) at (120,100)
        // Pin via1 a touch off P1 toward P2 but clearly on the `from` side.
        let (vx, vy) = (102.0, 100.0);

        let rq = req(("P1", "1"), ("P2", "1"), "B.Cu", Some(250_000), &[], Some((vx, vy)), None);
        let (r, _layer) = route_one(&mut board, &rq);
        assert_eq!(
            r.status,
            RouteStatus::Connected,
            "via-at dip must connect — a swapped via2 leaves both vias beside `from` and never closes (got {}: {})",
            r.status.as_str(),
            r.reason
        );

        // Collect the dip's two through-via x positions. via1 is the pinned one
        // (x≈102, the `from` side). via2 (auto) MUST be on the `to` side (x near
        // P2≈120, well past the board midpoint x=110) — never back beside `from`.
        let mid_x = 110.0; // midpoint of P1(100) and P2(120)
        let via_xs: Vec<f64> = board
            .tracks
            .iter()
            .filter_map(|t| match t {
                TrackItem::Via(v) => Some(iu_mm(v.track.start.x)),
                _ => None,
            })
            .collect();
        assert!(
            via_xs.iter().any(|&x| (x - vx).abs() < 0.05),
            "via1 must stay pinned near `from` at x≈{vx}; vias at {via_xs:?}"
        );
        assert!(
            via_xs.iter().any(|&x| x > mid_x),
            "the AUTO via2 must land on the `to` side (x>{mid_x}, near P2 at 120); \
             a swapped via2 sits beside `from` (x≈101). vias at {via_xs:?}"
        );
    }

    /// REGRESSION: a `--via-at` via1 pinned several mm off `from` must still connect.
    /// The PNS line placer, started ON the source pad and aimed at a far point, can
    /// commit only a short stub and leave `from` electrically separate from the
    /// pinned via (acute on a real board where a fine-pitch pad row boxes the pad
    /// in). `run_route_via_inner` repairs that by laying a direct outer-layer escape
    /// segment `from`→via1 when the routed copper did not reach the via. Pin via1 a
    /// healthy 4 mm below P1 and assert (a) the route connects, (b) a via sits at the
    /// pinned point, and (c) `from`'s pad is electrically tied to that via. [via-at dip escape]
    #[test]
    fn dip_via_at_far_pin_connects_via_escape() {
        let mut board = power_route_board(); // P1(from) at (100,100), P2(to) at (120,100)
        let (vx, vy) = (100.0, 104.0); // 4 mm straight below P1, in the open gap

        let rq = req(("P1", "1"), ("P2", "1"), "B.Cu", Some(250_000), &[], Some((vx, vy)), None);
        let (r, _layer) = route_one(&mut board, &rq);
        assert_eq!(
            r.status,
            RouteStatus::Connected,
            "a far-pinned via-at dip must connect (escape repair); got {}: {}",
            r.status.as_str(),
            r.reason
        );

        // via1 landed at the pinned point.
        let (af, ap) = pad_ix(&board, "P1", "1");
        let (bf, bp) = pad_ix(&board, "P2", "1");
        let pinned = board.tracks.iter().any(|t| {
            matches!(t, TrackItem::Via(v)
                if (iu_mm(v.track.start.x) - vx).abs() < 0.05
                && (iu_mm(v.track.start.y) - vy).abs() < 0.05)
        });
        assert!(pinned, "a via must land at the far --via-at point ({vx}, {vy})");

        // The two pads are genuinely in one connected cluster (escape segment + vias).
        let mut c = ConnectivityData::build(&board);
        assert!(
            c.connected_items(BoardItemRef::Pad(af, ap), 0)
                .contains(&BoardItemRef::Pad(bf, bp)),
            "P1.1 and P2.1 must be electrically connected through the far-pinned via"
        );
    }

    /// `--via2-at` pins the TO-side dip via (via2), the companion to `--via-at`
    /// (via1). Pin BOTH dip vias of a B.Cu dip at chosen points and assert (a) the
    /// route connects, and (b) a via lands at EACH pinned point — so a congested
    /// fan-out whose source AND destination are each fine-pitch can escape both
    /// ends. [via-at dip]
    #[test]
    fn dip_via2_at_pins_the_to_side_via() {
        let mut board = power_route_board(); // P1(from) at (100,100), P2(to) at (120,100)
        let (v1x, v1y) = (102.0, 100.0); // via1 beside P1
        let (v2x, v2y) = (118.0, 102.0); // via2 pinned beside P2, nudged off the default

        let rq = RouteRequest {
            from: RefPin::new("P1", "1"),
            to: RefPin::new("P2", "1"),
            layer: "B.Cu",
            width_iu: Some(250_000),
            waypoints: &[],
            via_at: Some((v1x, v1y)),
            via2_at: Some((v2x, v2y)),
            via_size_iu: None,
            via_drill_iu: None,
            project: None,
            verify_connectivity: true,
        };
        let (r, _layer) = route_one(&mut board, &rq);
        assert_eq!(
            r.status,
            RouteStatus::Connected,
            "a dip with BOTH vias pinned must connect; got {}: {}",
            r.status.as_str(),
            r.reason
        );
        let via_at = |x: f64, y: f64| {
            board.tracks.iter().any(|t| {
                matches!(t, TrackItem::Via(v)
                    if (iu_mm(v.track.start.x) - x).abs() < 0.05
                    && (iu_mm(v.track.start.y) - y).abs() < 0.05)
            })
        };
        assert!(via_at(v1x, v1y), "via1 must land at the --via-at point ({v1x}, {v1y})");
        assert!(via_at(v2x, v2y), "via2 must land at the --via2-at point ({v2x}, {v2y})");
    }

    /// R3-24 — the commit-time board-edge GUARD, exercised directly. With the
    /// outline synced into the PNS world the router no longer produces off-board
    /// copper on the `edge_escape` fixture, so the integration tests
    /// (`section_22_board_edge`) cannot reach the guard's refusal path; this pins
    /// it: a VBUS track laid exactly where the edge-blind router put it (y =
    /// 12.125 on a 0..12 board) is flagged with the DRC's own 0.5 mm rule, the
    /// same track 1 mm inside the band-free interior is not, and copper the route
    /// did NOT add (already in `before`) is never blamed on it.
    #[test]
    fn edge_guard_flags_new_copper_over_the_outline_only() {
        use kicad_pcb::pcb_track::PcbTrack;
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/edge_escape.kicad_pcb");
        let mut board = crate::load::load(path);
        let vbus = board.net_info.iter().find(|n| n.net_name == "VBUS").unwrap().net_code;
        let prepared = prepare_drc_with_project(&board, None);
        let edges = kicad_pns::pns_board_edges::resolve_board_edges(&board, &prepared, vbus);
        assert!(!edges.is_empty(), "the fixture outline must resolve to edge primitives");
        assert!(
            edges.items.iter().all(|i| i.track_clearance == 500_000),
            "EDGE_CLEARANCE must resolve to the board's 0.5 mm copper_edge_clearance"
        );

        let before: std::collections::HashSet<String> =
            board.tracks.iter().map(track_identity).collect();
        let track = |y: f64| {
            let mut t = PcbTrack {
                start: Vector2I::new(mm_to_iu(5.125), mm_to_iu(y)),
                end: Vector2I::new(mm_to_iu(14.875), mm_to_iu(y)),
                width: mm_to_iu(0.25),
                ..Default::default()
            };
            t.item.layer = PcbLayerId::FCu;
            t.connected.net_code = vbus;
            TrackItem::Track(t)
        };

        // Off the board: flagged, gap 0, against the 0.5 mm rule.
        board.tracks.push(track(12.125));
        let hits = edge_hits(&board, &before, &edges);
        assert_eq!(hits.len(), 1, "the off-board track must be flagged once: {hits:?}");
        assert_eq!(hits[0].net, "VBUS");
        assert_eq!(hits[0].layer, "F.Cu");
        assert_eq!(hits[0].actual_mm, 0.0);
        assert!((hits[0].clearance_mm - 0.5).abs() < 1e-9);
        assert!(edge_refusal_reason(&hits).contains("NOT committed"));

        // Pre-existing copper is not this route's fault.
        let before_with: std::collections::HashSet<String> =
            board.tracks.iter().map(track_identity).collect();
        assert!(edge_hits(&board, &before_with, &edges).is_empty());

        // Inside the band (0.3 mm from the edge < 0.5 mm): still flagged.
        board.tracks.pop();
        board.tracks.push(track(11.575));
        assert_eq!(edge_hits(&board, &before, &edges).len(), 1, "inside the clearance band");

        // Well inside the board: clean.
        board.tracks.pop();
        board.tracks.push(track(8.0));
        assert!(edge_hits(&board, &before, &edges).is_empty(), "interior copper is legal");
    }
}
