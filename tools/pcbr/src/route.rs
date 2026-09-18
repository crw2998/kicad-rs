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

fn class_sizes_for_net(board: &Board, project: Option<&Value>, net_code: i32) -> ClassSizes {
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
            RouteStatus::CommittedNotConnected => "committed_not_connected",
            RouteStatus::Unroutable => "unroutable",
            RouteStatus::RefusedConflict => "refused_conflict",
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
        }
    }
}

/// A fixed precedence over route outcomes, highest = best, used to make a route
/// DIRECTION-INDEPENDENT (§1.4): both pad orders evaluate the same two attempts and
/// report the higher-ranked one, so `A→B` and `B→A` always agree. `Connected` wins
/// (a real success); among the misses, the ones that got FURTHER outrank the ones
/// that got nowhere — `CommittedNotConnected` (laid copper, just unjoined) >
/// `NoCopper` (reached the target, laid nothing) > `NoPath` (no route at all) >
/// `Unroutable` (structural — never even attempted).
fn route_status_rank(s: RouteStatus) -> u8 {
    match s {
        RouteStatus::Connected => 4,
        RouteStatus::CommittedNotConnected => 3,
        RouteStatus::NoCopper => 2,
        RouteStatus::NoPath => 1,
        RouteStatus::Unroutable => 0,
        // Only produced by the post-selection conflict guard in `route`, never by
        // `route_one`, so it never takes part in the direction comparison.
        RouteStatus::RefusedConflict => 0,
        // Only produced by `autoroute`'s detour budget, never by `route_one`.
        RouteStatus::SkippedDetour => 0,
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
fn pads_connected(board: &Board, from: PadIdx, to: PadIdx) -> bool {
    use kicad_connectivity::{BoardItemRef, ConnectivityData};
    let mut data = ConnectivityData::build(board);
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
}

impl RouteCtx {
    /// Stand up the PNS world for `req`'s two pads and the routed net's class
    /// sizes. Returns `Err(RouteResult::unroutable(..))` for a structural pad miss
    /// (no copper anchor) so the batch records and continues instead of `die`ing
    /// the whole pass. [review C1]
    fn new(board: &mut Board, req: &RouteRequest) -> Result<RouteCtx, RouteResult> {
        let prepared = prepare_drc_with_project(board, req.project);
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
        let net_code = from_pad_net(board, req.from);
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
        })
    }

    /// Drive ONE fixed route leg: install a fresh placer, switch to `pns_layer`,
    /// `start_routing` from (`start_anchor`, `start_id`), thread the `waypoints`
    /// as intermediate (non-committing) fix hints, then `move` + final `fix_route`
    /// to (`end`, `end_id`). Returns `Err(RouteResult::failed())` (a `NoPath`
    /// result) if PNS will not start or close the leg. The single shared body of
    /// every leg in all three paths. [review A6]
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

    // Via location: explicit `--via-at`, else a short hop off the target pad
    // toward the source (keeps the hole out of the SMD pad copper).
    let via_pt = match req.via_at {
        Some((x, y)) => Vector2I::new(mm_to_iu(x), mm_to_iu(y)),
        // beside `to`, toward `from` — at the nearest point that does not short.
        None => clear_via_point(
            board,
            req.project,
            from_pad_net(board, req.from),
            ctx.to_anchor,
            ctx.from_anchor,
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
            let mut with_via1 = board.clone();
            with_via1.tracks.push(TrackItem::Via(Box::new(through_via(
                net_for_vias,
                iu_mm(via1_pt.x),
                iu_mm(via1_pt.y),
                ctx.via_diameter,
                ctx.via_drill,
            ))));
            clear_via_point(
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
        let push_escape = |board: &mut Board, a: Vector2I, b: Vector2I| -> f64 {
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
            iu_mm(b.x - a.x).hypot(iu_mm(b.y - a.y))
        };
        // (from-side, to-side) — cheapest repair first, both sides last.
        for (do_from, do_to) in [(true, false), (false, true), (true, true)] {
            let mut extra_len = 0.0;
            let mut n = 0usize;
            if do_from {
                extra_len += push_escape(board, from_anchor, via1_pt); // from → via1
                n += 1;
            }
            if do_to {
                extra_len += push_escape(board, via2_pt, to_anchor); // via2 → to
                n += 1;
            }
            if pads_connected(board, from_ix, to_ix) {
                // Re-account so the report reflects the added escape segment(s).
                let mut repaired = RouteResult::new(
                    RouteStatus::Connected,
                    result.length_mm + extra_len,
                    result.segments + n,
                    result.vias,
                    result.shoved,
                );
                repaired.vias_reused = result.vias_reused;
                return repaired;
            }
            // This combination did not close it — drop the speculative segments.
            for _ in 0..n {
                board.tracks.pop();
            }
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
fn clear_via_point(
    board: &Board,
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
    // ONE probe board, reused: the candidate via is the last track item and only
    // its position moves between candidates. Cloning the whole board per
    // candidate is the kind of cost that turns a retry into a runtime problem.
    let mut probe = board.clone();
    probe.tracks.push(TrackItem::Via(Box::new(through_via(
        net_code, 0.0, 0.0, diameter, drill,
    ))));
    let via_ix = probe.tracks.len() - 1;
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
            if let TrackItem::Via(v) = &mut probe.tracks[via_ix] {
                v.track.start = p;
                v.track.end = p;
            }
            if !crate::conflicts::ConflictDelta::measure(board, &probe, project).increased() {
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

    let before = board.clone();
    board.tracks.push(TrackItem::Via(Box::new(via)));
    let delta = crate::conflicts::ConflictDelta::measure(&before, &board, project.as_ref());
    drop(before);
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
fn point_seg_dist_mm(x: f64, y: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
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
fn track_geometry(t: &TrackItem) -> Option<(Vec<(f64, f64)>, f64, PcbLayerId, i32)> {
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

    let mut best: Option<(usize, f64)> = None;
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
        if d <= tol && best.map(|b| d < b.1).unwrap_or(true) {
            best = Some((i, d));
        }
    }

    let Some((idx_rm, dist)) = best else {
        die(&format!(
            "remove-track: no track/arc segment at ({x:.3}, {y:.3}){}{} (the point must lie ON \
             the copper — `pcbr dump --net N` lists every segment's endpoints)",
            layer.map(|l| format!(" on {l}")).unwrap_or_default(),
            net.map(|n| format!(" on net '{n}'")).unwrap_or_default(),
        ));
    };

    let (pts, width, lay, code) = track_geometry(&board.tracks[idx_rm]).unwrap();
    let length: f64 = pts.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum();
    let removed_net = crate::netindex::NetIndex::build(&board).code_name(code);
    let layer_name = kicad_pcb::lset::Lset::name(lay);
    let kind = if matches!(board.tracks[idx_rm], TrackItem::Arc(_)) { "arc" } else { "segment" };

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

    let result = match &shape {
        // Same home pads, dipped middle leg: home → via → req.layer → via → home.
        RouteShape::Dip { outer, inner } => run_route_via_inner(board, req, outer, inner),
        // Cross-layer: route both sides and drop a through via to bridge them.
        RouteShape::CrossLayer { from, to } => run_route_cross_layer(board, req, from, to),
        // Same-layer: the original single-layer path, unchanged. (Both pads
        // expose it; it may differ from `req.layer` if neither pad was on the
        // requested side.)
        RouteShape::SameLayer { layer } => run_route(board, req, layer),
    };

    (result, shape.report_layer())
}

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

/// The detour of one routed connection: `ratio = length_mm / straight_mm` (the
/// routed length as reported in `length_mm`, over the straight-line pad-centre
/// distance), `None` when nothing was laid or the pads coincide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Detour {
    pub(crate) straight_mm: f64,
    pub(crate) ratio: Option<f64>,
    pub(crate) excessive: bool,
}

pub(crate) fn detour(length_mm: f64, straight_mm: f64) -> Detour {
    let ratio = (length_mm > 0.0 && straight_mm > 1e-6).then(|| length_mm / straight_mm);
    let excessive = ratio
        .map(|r| r >= DETOUR_FLAG_RATIO && length_mm - straight_mm >= DETOUR_FLAG_EXCESS_MM)
        .unwrap_or(false);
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

    /// The text flag for an egregious detour (None when not excessive).
    pub(crate) fn warning(&self, length_mm: f64) -> Option<String> {
        let r = self.ratio?;
        self.excessive.then(|| {
            format!(
                "EGREGIOUS DETOUR: {length_mm:.3} mm laid for pads {:.3} mm apart ({r:.2}x, +{:.3} mm; \
                 flagged at >= {DETOUR_FLAG_RATIO}x and >= +{DETOUR_FLAG_EXCESS_MM} mm) — the path wraps far \
                 around the direct line (copper laid earlier walling off the corridor, or a waypoint); \
                 check it before building on it",
                self.straight_mm,
                length_mm - self.straight_mm
            )
        })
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
) -> Vec<WaypointVisit> {
    waypoints
        .iter()
        .map(|&Waypoint { x, y, leg }| {
            let layer_name = shape
                .leg_layer(leg)
                .unwrap_or_else(|| shape.leg_layer(shape.default_waypoint_leg()).unwrap_or("F.Cu"))
                .to_string();
            let want = kicad_pcb::lset::Lset::name_to_layer(&layer_name);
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
    } = cmd;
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
    let requested_leg = match waypoint_leg {
        Some(s) => Some(RouteLeg::parse(s).unwrap_or_else(|| {
            die(&format!("bad --waypoint-leg '{s}' (want from, middle or to)"))
        })),
        None => None,
    };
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
    let suggested: Vec<(f64, f64)> = if suggest {
        // The hint is single-layer; steer on the from-pad's routing layer.
        let from_layer =
            pad_outer_layer(&board, from, layer_name).unwrap_or_else(|| layer_name.to_string());
        let net_code = from_pad_net(&board, from);
        suggest::suggest_waypoints(
            &board,
            (from.refdes, from.pin),
            (to.refdes, to.pin),
            &from_layer,
            net_code,
        )
    } else {
        Vec::new()
    };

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
    // reverse retry / before reporting a non-persisted miss.
    let pristine = board.clone();
    let (fwd_result, fwd_layer) = route_one(&mut board, &req);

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
        let fwd_board = std::mem::replace(&mut board, pristine.clone());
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
        let (rev_result, rev_layer) = route_one(&mut board, &rev_req);
        // Pick the higher-precedence outcome; on a tie keep the forward direction.
        if route_status_rank(rev_result.status) > route_status_rank(result.status) {
            result = rev_result;
            report_layer = rev_layer;
            // `board` already holds the reverse attempt's state.
        } else {
            board = fwd_board;
        }
        // Whichever we picked, if it did not complete nothing should persist — drop
        // back to the pristine board so a non-persisted miss leaves the file untouched.
        if !result.completed {
            board = pristine.clone();
        }
    }

    if !result.completed {
        // Do not write anything; report and exit non-zero (no tag — no write).
        let path = PathReport { detour: straight_mm.map(|s| detour(0.0, s)), waypoints: Vec::new() };
        report_route(&result, &report_layer, dry_run, as_json, suggest, &suggested, None, None, &path);
        std::process::exit(1);
    }

    // D3d / D4 — measure the path the route actually laid (still in memory, also
    // under --dry-run): did it pass through each requested waypoint, and how long
    // is it against the straight line? A waypoint PNS abandoned used to be dropped
    // silently behind a plain `connected`.
    let path = {
        let before_uuids: std::collections::HashSet<String> =
            pristine.tracks.iter().map(track_uuid).collect();
        let waypoints = if wps.is_empty() {
            Vec::new()
        } else {
            waypoint_visits(&board, &before_uuids, from_pad_net(&board, from), &wps, &shape)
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
    let delta = crate::conflicts::ConflictDelta::measure(&pristine, &board, project.as_ref());
    drop(pristine);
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
        report_route(&result, &report_layer, dry_run, as_json, suggest, &suggested, None, Some(&delta), &path);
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
    );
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
            // The proposed corridor (empty ⇒ a direct route was suggested).
            doc["suggested_waypoints"] = Value::Array(
                suggested
                    .iter()
                    .map(|&(x, y)| json!([x, y]))
                    .collect(),
            );
        }
        if let Some(d) = conflicts {
            d.put(&mut doc);
        }
        if let Some(m) = minted {
            state_tag::put(&mut doc, m);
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
                "route: {} — {} ({:.3} mm, {} seg, {} via laid, not persisted; layer {layer})",
                r.status.as_str().to_uppercase(),
                r.reason,
                r.length_mm,
                r.segments,
                r.vias,
            );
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
pub fn rip(
    mut board: Board,
    board_path: &str,
    net_code: i32,
    net_label: &str,
    include_vias: bool,
    out: Option<&str>,
    as_json: bool,
) {
    let counts = rip_net(&mut board, net_code, include_vias);
    let removed = counts.tracks_removed + counts.vias_removed;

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
fn cleanup_orphans(board: &mut Board, net: i32, freed: &[(f64, f64)]) -> usize {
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
    let mut removed = 0usize;
    loop {
        // Every endpoint of the copper still on the board, by item.
        let ends: Vec<Vec<(f64, f64)>> = board.tracks.iter().map(track_ends_mm).collect();
        // Same-net track BODIES, so an end that lands mid-trace (a T junction,
        // which KiCad's connectivity joins) is not mistaken for dangling.
        let bodies: Vec<Option<(Vec<(f64, f64)>, f64, PcbLayerId)>> = board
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
        board.tracks.remove(i);
        removed += 1;
    }
    removed
}

pub fn rip_connection(
    mut board: Board,
    board_path: &str,
    from: RefPin,
    to: RefPin,
    keep_orphans: bool,
    out: Option<&str>,
    as_json: bool,
) {
    use kicad_connectivity::{BoardItemRef, ConnectivityData, FromToCache};

    // Resolve the two pads (they must exist) — used only to confirm the connection
    // and for the report; the path query keys on the `<ref>-<pin>` endpoint names.
    let _ = pad_idx(&board, from);
    let _ = pad_idx(&board, to);
    let from_name = format!("{}-{}", from.refdes, from.pin);
    let to_name = format!("{}-{}", to.refdes, to.pin);

    // Identify the track indices on the A↔B path. `is_on_from_to_path` answers, per
    // item, "does this lie on the unique path between the From and To pads?" — so we
    // ask it of every track/arc/via and collect the ones it claims.
    let remove: Vec<usize> = {
        let mut conn = ConnectivityData::build(&board);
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
    };

    let net_label = {
        let (f, p) = find_pad(&board, from.refdes, from.pin)
            .unwrap_or_else(|| die(&format!("no pad {from}")));
        let code = board.footprints[f].pads[p].connected.net_code;
        crate::netindex::NetIndex::build(&board).code_name(code)
    };

    let removed = remove.len();
    let vias_removed = remove
        .iter()
        .filter(|&&i| matches!(board.tracks[i], TrackItem::Via(_)))
        .count();
    let tracks_removed = removed - vias_removed;
    // The endpoints this rip is about to free — the anchor for the orphan sweep.
    let freed: Vec<(f64, f64)> = remove
        .iter()
        .flat_map(|&i| track_ends_mm(&board.tracks[i]))
        .collect();
    let net_code = remove
        .first()
        .map(|&i| track_net(&board.tracks[i]))
        .unwrap_or(0);
    // Remove by descending index so earlier indices stay valid as we delete.
    let mut remove_sorted = remove;
    remove_sorted.sort_unstable_by(|a, b| b.cmp(a));
    for i in remove_sorted {
        board.tracks.remove(i);
    }

    // §H1.3 — sweep up the fragments the rip just orphaned (opt out with
    // --keep-orphans).
    let orphans_removed = if keep_orphans || net_code <= 0 {
        0
    } else {
        cleanup_orphans(&mut board, net_code, &freed)
    };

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
        let mk = || {
            let mut b = Board::default();
            b.tracks = vec![seg(1), via(1), seg(1), via(1), seg(2), via(2)];
            b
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

        let mid = waypoint_visits(&board, &before, net, &wp(RouteLeg::Middle), &shape);
        assert_eq!(mid[0].layer, "B.Cu", "the dip leg runs on B.Cu");
        assert_eq!(mid[0].leg, "middle");
        assert!(
            !mid[0].visited,
            "an F.Cu trace passing UNDER a B.Cu waypoint is not a visit; got {mid:?}"
        );

        let outer = waypoint_visits(&board, &before, net, &wp(RouteLeg::From), &shape);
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
}
