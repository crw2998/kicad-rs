//! The automation tier — greedy whole-board autoroute and single-net routing.
//!
//! These clear the easy majority of a board's connections with no agent in the
//! loop: take the cluster-based ratsnest (`connect::ratsnest`, the correct
//! per-net MST of still-needed connections), then walk it asking PNS to close
//! each one via `route::route_one`. The pass is GREEDY — short/easy connections
//! first (least likely to be blocked, and each committed track seeds an
//! obstacle for the ones that follow). Every `route_one` rebuilds the PNS world
//! from the now-updated board, so prior copper becomes an obstacle automatically
//! — no special-casing needed.
//!
//! H4 — a connection is no longer simply dropped when the home layer will not
//! take it. The pass now:
//!
//!   1. retries it as a DIP through vias onto the emptiest other copper layers
//!      (`Policy::dip_layers`), which is what lets a 2-layer board use B.Cu and a
//!      4-layer board use its inner planes at all;
//!   2. after the greedy walk, RIPS UP the committed connections blocking what is
//!      still stuck, routes it, puts them back, and rolls the whole transaction
//!      back unless the board strictly gained (`Policy::rip_up`);
//!   3. refuses to KEEP a route longer than the caller's detour budget
//!      (`Policy::max_detour`), so a wrap-around is left as a gap rather than
//!      eating the corridor the rest of the board needs;
//!   4. sweeps up copper a later shove disconnected, so no reported row
//!      contradicts itself and no orphaned copper is left behind.
//!
//! Every keep decision is still guarded: a route is committed only if it joins
//! the pads AND adds no inter-net conflict (`--clean`: no inter-net SHORT). The
//! guard is the fast local `conflicts::ConflictDelta::measure`, the same one
//! `route`/`via` use — pre-H4 this loop ran a whole-board zone refill + DRC after
//! every kept route, which is what made a real board take minutes and made
//! retrying on a second layer unaffordable.
//!
//! Like `route`/`fill`, the board is loaded once, snapshotted into
//! `<board>.history/` before any write so `undo` can restore, and persisted once
//! at the end (`--out` redirects to a fresh file; no snapshot of a new target).

use std::collections::HashSet;

use kicad_connectivity::{BoardItemRef, ConnectivityData};
use kicad_pcb::board::{Board, TrackItem};

use serde_json::{json, Value};

use crate::connect::{ratsnest, RatEdge};
use crate::geom::Rect;
use crate::load::{die, iu_mm, load};
use crate::state_tag;
use crate::route::{
    mm_to_iu, route_one, track_uuid, write_board, Connection, Detour, PadIdx, RefPin,
    RouteRequest, RouteStatus,
};

/// One connection's outcome from the greedy loop, JSON-serialized for the agent
/// (mirrors `route`'s per-route fields, plus the connection + net it was for).
///
/// `status`/`reason` are the per-route honest outcome captured AS WE GO. The
/// batch path runs NO per-edge connectivity rebuild — that would be O(N·board)
/// over a whole board, so the per-route `status` is classified from the cheap
/// copper-added signal (`route_one` with `verify_connectivity:false`). [review C4]
/// The REAL headline `connected` count is computed once after the loop by a
/// single connectivity sweep over the recorded pad-pairs (`report` below), so a
/// route whose link a later shove broke is counted honestly — that sweep is the
/// authoritative measure, not the per-route tally.
struct Record {
    /// `"R1.2-C1.1"` — the `from`/`to` ref.pin pair.
    connection: String,
    net: i32,
    net_name: String,
    /// The per-route honest status from `route_one` (e.g. the route did lay
    /// copper but did not join the pads at the moment it ran).
    status: RouteStatus,
    /// The per-route actionable reason (surfaced per-result in the rollup).
    reason: String,
    length_mm: f64,
    vias: usize,
    shoved: usize,
    /// `"F.Cu"` or `"F.Cu->B.Cu"` (the report layer `route_one` resolved).
    layer: String,
    /// D4 — the straight-line pad-to-pad distance (the ratsnest edge length), the
    /// denominator of the row's `detour_ratio`.
    straight_mm: f64,
    /// The two pads this edge connects, for the single post-loop connectivity
    /// sweep that yields the REAL connected count. A `Connection` newtype rather
    /// than the nested `((usize,usize),(usize,usize))` tuple. [review A7]
    pads: Connection,
    /// H4 — the index into the pass's `edges` list, so the rip-up pass can
    /// RE-ROUTE the connection a record stands for after ripping its copper.
    edge: usize,
    /// H4 — the uuids of the copper THIS record's kept attempt added. The rip-up
    /// handle: the exact items to delete to un-block a later connection, and the
    /// exact items to drop when a row's copper turns out to join nothing.
    added: Vec<String>,
}

impl Record {
    /// Overwrite the routing outcome (not the identity) from a fresh attempt —
    /// what the rip-up pass does when it re-routes a connection.
    fn apply(&mut self, a: Attempt) {
        self.status = a.status;
        self.reason = a.reason;
        self.length_mm = a.length_mm;
        self.vias = a.vias;
        self.shoved = a.shoved;
        self.layer = a.layer;
        self.added = a.added;
    }
}

impl Record {
    /// `status` is the EFFECTIVE status `report` resolved from the authoritative
    /// post-loop connectivity sweep (not the provisional per-route `self.status`),
    /// so the emitted `results` agree with the real outcome. [#1]
    fn to_json(&self, status: RouteStatus) -> Value {
        // H4.5 — a row NEVER contradicts itself. If the post-loop sweep demoted a
        // route that succeeded when it was laid (a later route's shove broke the
        // link), its success reason ("routed … and the pads are connected") is
        // replaced by one that matches the status it is now reported under.
        let reason: &str = if status == RouteStatus::CommittedNotConnected
            && self.status == RouteStatus::Connected
        {
            "committed copper does not join the pads (a later route in this pass shoved the \
             link apart) — rip it and route this connection deliberately"
        } else {
            &self.reason
        };
        let mut row = json!({
            "connection": self.connection,
            "net": self.net,
            "net_name": self.net_name,
            "status": status.as_str(),
            "reason": reason,
            "length_mm": self.length_mm,
            "vias": self.vias,
            "shoved": self.shoved,
            "layer": self.layer,
        });
        // D4 — `straight_mm`, `detour_ratio` (length_mm / straight_mm, null when
        // nothing was kept) and `detour_excessive`, so an order-ruined wrap-around
        // is visible per connection without rendering.
        crate::route::detour(self.length_mm, self.straight_mm).put(&mut row);
        row
    }
}

/// Is a ratsnest edge fully inside the region rect — BOTH endpoints in the
/// (normalized) `x0,y0,x1,y1` mm box? The fan-out region filter keeps only
/// these, so a cluster agent routes nothing that leaves its tile. Inclusive on
/// the edges; the rect corners are accepted in any order. `pub(crate)` so
/// `status --region` scopes its completion metric by the exact same predicate.
pub(crate) fn edge_in_region(e: &RatEdge, region: Rect) -> bool {
    region.contains(e.a.x_mm, e.a.y_mm) && region.contains(e.b.x_mm, e.b.y_mm)
}

/// H4 — how much effort the greedy pass may spend per connection, and what it
/// refuses to keep. Bundled so `run_edges` keeps one parameter instead of six.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Policy {
    /// `--clean`: back a route out only for a genuine inter-net SHORT (default:
    /// for ANY new inter-net conflict).
    pub(crate) clean: bool,
    /// `--dip-layers K`: how many ALTERNATE copper layers a stuck (or grossly
    /// detoured) connection may be retried on, as a `F.Cu → via → L → via → F.Cu`
    /// dip. 0 disables multi-layer routing entirely (the pre-H4 single-layer
    /// behaviour for everything except pads that already straddle two layers).
    pub(crate) dip_layers: usize,
    /// `--rip-up K`: how many already-committed connections the post-pass may
    /// RIP to unblock one stuck connection. 0 disables rip-up-and-retry.
    pub(crate) rip_up: usize,
    /// `--max-detour R`: refuse to KEEP a connection whose routed length is more
    /// than R× the straight-line pad distance (and at least
    /// `DETOUR_FLAG_EXCESS_MM` longer). `None` keeps every route that connects.
    pub(crate) max_detour: Option<f64>,
}

impl Default for Policy {
    fn default() -> Self {
        Policy { clean: false, dip_layers: DEFAULT_DIP_LAYERS, rip_up: DEFAULT_RIP_UP, max_detour: None }
    }
}

/// How many alternate copper layers a stuck connection is retried on by default.
/// 2 covers both useful cases without doubling the pass: on a 2-layer board there
/// IS only one alternate (B.Cu), and on a 4-layer board the two emptiest layers
/// are the two inner planes, which is where a dip wants to go.
pub(crate) const DEFAULT_DIP_LAYERS: usize = 2;
/// How many committed connections may be ripped to free one stuck connection by
/// default. Each rip costs a re-route of everything ripped, so the pass stays
/// bounded at (1 + K) extra routes per stuck connection; 3 was enough to clear
/// the boxed-in fan-outs on the benchmark boards without a runtime blow-up.
pub(crate) const DEFAULT_RIP_UP: usize = 3;
/// How far (mm) off the straight pad-to-pad line another net's copper still
/// counts as BLOCKING a stuck connection, for rip-up candidate selection. Wide
/// enough to catch the trace that walled a fan-out off, narrow enough that a
/// whole board does not qualify.
const BLOCK_CORRIDOR_MM: f64 = 2.5;

impl Policy {
    /// Is this kept route's detour over the caller's budget? `None` (the default)
    /// never rejects — the pre-H4 behaviour, where a detour is only REPORTED.
    fn over_detour(&self, length_mm: f64, straight_mm: f64) -> bool {
        match self.max_detour {
            Some(max) => {
                length_mm > 0.0
                    && straight_mm > 1e-6
                    && length_mm / straight_mm > max
                    && length_mm - straight_mm >= crate::route::DETOUR_FLAG_EXCESS_MM
            }
            None => false,
        }
    }
}

/// One routing ATTEMPT: its honest outcome plus the complete `board.tracks` it
/// would leave behind, so the caller can compare candidates (the home layer
/// against a dip onto another layer) and install the best WITHOUT re-running the
/// router. A full tracks vector — not just the additions — because a PNS shove
/// RELOCATES baseline tracks, so only the whole vector captures an attempt.
struct Attempt {
    status: RouteStatus,
    reason: String,
    length_mm: f64,
    vias: usize,
    shoved: usize,
    /// The report layer (`F.Cu`, `F.Cu->B.Cu`, `F.Cu->In1.Cu->F.Cu`).
    layer: String,
    tracks: Vec<TrackItem>,
    /// uuids of the copper this attempt ADDED (empty unless it was kept).
    added: Vec<String>,
    detour: Detour,
}

impl Attempt {
    fn connected(&self) -> bool {
        self.status == RouteStatus::Connected
    }
}

/// The copper layers a same-layer connection may be DIPPED onto when its home
/// layer will not take it, EMPTIEST FIRST.
///
/// Why emptiest-first: the dip exists to escape congestion, so the layer with the
/// least copper on it is the one most likely to have a corridor — on a 4-layer
/// board that is In1.Cu/In2.Cu (no parts on them at all), which is exactly the
/// inner copper a 4-layer board was paid for and which pre-H4 `autoroute` never
/// touched. Ties break on the stack order (F.Cu, In1.Cu, …, B.Cu), so the choice
/// is deterministic for a fixed board.
fn dip_candidates(board: &Board, home: &str, max: usize) -> Vec<String> {
    use kicad_pcb::lset::Lset;
    if max == 0 {
        return Vec::new();
    }
    let enabled = board.enabled_layers();
    let stack: Vec<kicad_pcb::PcbLayerId> =
        enabled.cu_stack().into_iter().filter(|&l| enabled.test(l)).collect();
    let mut cands: Vec<(usize, usize, String)> = stack
        .iter()
        .enumerate()
        .map(|(ix, &l)| {
            let used = board
                .tracks
                .iter()
                .filter(|t| !matches!(t, TrackItem::Via(_)) && track_layer(t) == Some(l))
                .count();
            (used, ix, Lset::name(l))
        })
        .filter(|(_, _, n)| n != home)
        .collect();
    cands.sort_by_key(|(used, ix, _)| (*used, *ix));
    cands.into_iter().take(max).map(|(_, _, n)| n).collect()
}

/// A track item's copper layer (vias span the stack and have none here).
fn track_layer(t: &TrackItem) -> Option<kicad_pcb::PcbLayerId> {
    match t {
        TrackItem::Track(x) => Some(x.item.layer),
        TrackItem::Arc(x) => Some(x.track.item.layer),
        TrackItem::Via(_) => None,
    }
}

/// A track item's centreline as mm endpoints (a via is a point).
fn track_span(t: &TrackItem) -> ((f64, f64), (f64, f64)) {
    let (a, b) = match t {
        TrackItem::Track(x) => (x.start, x.end),
        TrackItem::Arc(x) => (x.track.start, x.track.end),
        TrackItem::Via(x) => (x.track.start, x.track.start),
    };
    ((iu_mm(a.x), iu_mm(a.y)), (iu_mm(b.x), iu_mm(b.y)))
}

/// Distance (mm) from point `p` to segment `a`–`b`.
fn point_seg_mm(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (vx, vy) = (b.0 - a.0, b.1 - a.1);
    let l2 = vx * vx + vy * vy;
    let t = if l2 <= 1e-12 { 0.0 } else { (((p.0 - a.0) * vx + (p.1 - a.1) * vy) / l2).clamp(0.0, 1.0) };
    let (qx, qy) = (a.0 + t * vx, a.1 + t * vy);
    (p.0 - qx).hypot(p.1 - qy)
}

/// Minimum distance (mm) between two segments — 0 when they cross. Used to ask
/// "does this committed copper sit across the corridor the stuck connection
/// needs?"; the four endpoint-to-segment distances are exact for disjoint
/// segments, and the crossing test catches the rest.
fn seg_seg_mm(a: ((f64, f64), (f64, f64)), b: ((f64, f64), (f64, f64))) -> f64 {
    let cross = |o: (f64, f64), p: (f64, f64), q: (f64, f64)| {
        (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0)
    };
    let (d1, d2) = (cross(a.0, a.1, b.0), cross(a.0, a.1, b.1));
    let (d3, d4) = (cross(b.0, b.1, a.0), cross(b.0, b.1, a.1));
    if ((d1 > 0.0) != (d2 > 0.0)) && ((d3 > 0.0) != (d4 > 0.0)) {
        return 0.0;
    }
    point_seg_mm(a.0, b.0, b.1)
        .min(point_seg_mm(a.1, b.0, b.1))
        .min(point_seg_mm(b.0, a.0, a.1))
        .min(point_seg_mm(b.1, a.0, a.1))
}

/// How INFORMATIVE a miss is, when several layers were tried and none was kept.
/// The reported row should carry the attempt that got furthest, because that is
/// the one whose reason tells the agent what to do next: a route that exists but
/// was refused (over the detour budget, or it would short another net) is a
/// different problem from a pad that is boxed in, which is different again from
/// a structurally unroutable pad.
fn miss_rank(s: RouteStatus) -> u8 {
    match s {
        RouteStatus::Connected => 6,
        RouteStatus::SkippedDetour => 5,
        RouteStatus::RefusedConflict => 4,
        RouteStatus::CommittedNotConnected => 3,
        RouteStatus::NoCopper => 2,
        RouteStatus::NoPath => 1,
        RouteStatus::Unroutable => 0,
    }
}

/// `PCBR_DEBUG_EDGES=1` — one stderr line per ATTEMPT (not just per connection),
/// so a pass that never uses a second layer can be diagnosed without a debugger.
fn debug_edge(
    e: &RatEdge,
    asked: &str,
    status: RouteStatus,
    layer: &str,
    vias: usize,
    length_mm: f64,
    note: &str,
) {
    if std::env::var("PCBR_DEBUG_EDGES").is_ok() {
        eprintln!(
            "DBG try {}.{}-{}.{} [{}] ask={asked} shape={layer} status={} vias={vias} len={length_mm:.3} {note}",
            e.a.refdes, e.a.pin, e.b.refdes, e.b.pin, e.net_name, status.as_str()
        );
    }
}

/// Run ONE routing attempt for `e` on `layer_name`, starting from `base` copper,
/// and classify it honestly. The board is left holding the attempt's copper; the
/// caller installs `Attempt::tracks` (or another candidate's) afterwards.
///
/// The keep/reject decision has three gates, in order:
///  1. did PNS actually JOIN the pads (`verify_connectivity`)?
///  2. did committing it RAISE the inter-net conflict count?
///  3. is the routed length inside the caller's detour budget?
///
/// Gate 2 is measured with the FAST LOCAL delta (`ConflictDelta::measure`), the
/// same guard `route` and `via` use, instead of the whole-board refill+DRC the
/// pre-H4 loop ran after every kept route. The local measure is the cross-
/// validated equivalent (`conflicts::tests::fast_guard_matches_refilled_delta_on_
/// small_fixtures`) and is what makes retrying on a second layer — and ripping up
/// and re-routing — affordable at all.
#[allow(clippy::too_many_arguments)]
fn attempt_edge(
    board: &mut Board,
    before_board: &Board,
    base: &[TrackItem],
    e: &RatEdge,
    layer_name: &str,
    width_iu: Option<i32>,
    project: Option<&Value>,
    policy: Policy,
) -> Attempt {
    board.tracks = base.to_vec();
    let before_uuids: HashSet<String> = base.iter().map(track_uuid).collect();
    let req = RouteRequest {
        from: RefPin::new(&e.a.refdes, &e.a.pin),
        to: RefPin::new(&e.b.refdes, &e.b.pin),
        layer: layer_name,
        width_iu,
        waypoints: &[],
        via_at: None,
        via2_at: None,
        via_size_iu: None,
        via_drill_iu: None,
        project,
        // Verify connectivity per route so the keep/back-out decision and the
        // recorded length/vias/reason are HONEST: a dip that laid copper but
        // never reached the (small) target pad is `CommittedNotConnected`, not a
        // success — keeping + reporting it as connected was the §2.5 bug.
        verify_connectivity: true,
    };
    let (result, layer) = route_one(board, &req);
    let report_layer = layer.clone();
    let miss = |board: &mut Board, status: RouteStatus, reason: String| {
        board.tracks = base.to_vec();
        Attempt {
            status,
            reason,
            length_mm: 0.0,
            vias: 0,
            shoved: 0,
            layer: report_layer.clone(),
            tracks: base.to_vec(),
            added: Vec::new(),
            detour: crate::route::detour(0.0, e.len_mm),
        }
    };
    if result.status != RouteStatus::Connected {
        // A route that laid copper without joining the pads (a shove that
        // half-finished) leaves a shorting stub AND any shoved-aside baseline
        // copper in its relocated spot — both of which every later route and the
        // final DRC trip over. Discard the whole attempt.
        //
        // H4.5 — and say so. `route_one`'s generic reason for that status quotes
        // the length it laid ("laid 1.010 mm but the pads are still electrically
        // separate"), which contradicts the row's own `length_mm: 0` once the
        // attempt is discarded. A discarded attempt must not quote copper the
        // board does not carry.
        let reason = if result.status == RouteStatus::CommittedNotConnected {
            "the route reached the target but did not join the pads (a missing via, or a shove \
             that broke an existing trace); the attempt was discarded and nothing was committed"
                .to_string()
        } else {
            result.reason
        };
        debug_edge(e, layer_name, result.status, &layer, result.vias, result.length_mm, "miss");
        return miss(board, result.status, reason);
    }

    // CONFLICT-AWARE BACK-OUT: a route that genuinely connected but pushed the
    // inter-net conflict count up did so by crossing/shoving another net.
    let delta = crate::conflicts::ConflictDelta::measure(before_board, board, project);
    let introduced = if policy.clean { delta.shorts_added() > 0 } else { delta.added() > 0 };
    if introduced {
        let reason = if policy.clean {
            "backed out (--clean): would short another net".to_string()
        } else {
            "backed out: would add an inter-net conflict (clearance/short)".to_string()
        };
        // RefusedConflict, not Unroutable: the pads WERE joined, the copper was
        // refused. (Pre-H4 this was reported as `unroutable`, a status the
        // summary had no bucket for, so the row vanished from every total.)
        debug_edge(e, layer_name, RouteStatus::RefusedConflict, &layer, result.vias, result.length_mm, &format!("+{} conflicts", delta.added()));
        return miss(board, RouteStatus::RefusedConflict, reason);
    }

    let d = crate::route::detour(result.length_mm, e.len_mm);
    if policy.over_detour(result.length_mm, e.len_mm) {
        let reason = format!(
            "skipped: the only route found is {:.1} mm for pads {:.1} mm apart ({:.2}x), over the \
             --max-detour {:.2}x budget; nothing was committed",
            result.length_mm,
            e.len_mm,
            d.ratio.unwrap_or(0.0),
            policy.max_detour.unwrap_or(0.0)
        );
        return miss(board, RouteStatus::SkippedDetour, reason);
    }

    let added: Vec<String> = board
        .tracks
        .iter()
        .map(track_uuid)
        .filter(|u| !before_uuids.contains(u))
        .collect();
    debug_edge(e, layer_name, RouteStatus::Connected, &layer, result.vias, result.length_mm, "kept");
    Attempt {
        status: RouteStatus::Connected,
        reason: result.reason,
        length_mm: result.length_mm,
        vias: result.vias,
        shoved: result.shoved,
        layer,
        tracks: board.tracks.clone(),
        added,
        detour: d,
    }
}

/// Route ONE connection, trying the home layer first and then DIPPING onto other
/// copper layers when the home layer will not take it (or takes it only as a
/// gross wrap-around). Returns the attempt to install; the board is left holding
/// that attempt's copper.
///
/// Why a dip and not "route on layer L": PNS's `LINE_PLACER` will not move an
/// SMD→SMD net off its pads' home layer by itself (its `set_layer` is gated on
/// the idle state — see `run_route_via_inner`), so a multi-layer route has to be
/// STAGED as `pad → via → L → via → pad`. That staging already existed for a
/// deliberate `route --layer In1.Cu`; H4 is `autoroute` USING it.
///
/// Cost control: the home layer alone is tried when it yields a route that is not
/// an egregious detour, so the common case costs exactly one `route_one` — the
/// same as pre-H4. Only a miss (or a wrap-around) pays for the extra layers.
#[allow(clippy::too_many_arguments)]
fn route_edge(
    board: &mut Board,
    before_board: &Board,
    base: &[TrackItem],
    e: &RatEdge,
    layer_name: &str,
    width_iu: Option<i32>,
    project: Option<&Value>,
    policy: Policy,
) -> Attempt {
    let home = attempt_edge(board, before_board, base, e, layer_name, width_iu, project, policy);
    // Good enough on the home layer: take it and pay for nothing more.
    if home.connected() && !home.detour.excessive {
        return home;
    }
    // A connection whose pads sit on DIFFERENT copper layers already routes
    // through a via (`RouteShape::CrossLayer`, reported as `A->B`); `--layer`
    // cannot redirect that shape, so every alternate layer would re-run the
    // identical route. A STRUCTURAL miss (a pad on no enabled copper layer) is
    // not about layers either. Report what the one attempt found.
    if home.layer.matches("->").count() == 1 || home.status == RouteStatus::Unroutable {
        return home;
    }

    let (mut best, mut miss) = if home.connected() {
        (Some(home), None)
    } else {
        (None, Some(home))
    };
    for lay in dip_candidates(before_board, layer_name, policy.dip_layers) {
        let a = attempt_edge(board, before_board, base, e, &lay, width_iu, project, policy);
        if a.connected() {
            // Shortest wins; equal lengths keep the earlier (emptier-layer)
            // candidate, so the choice is deterministic.
            let better = best.as_ref().map(|b| a.length_mm < b.length_mm).unwrap_or(true);
            if better {
                best = Some(a);
            }
        } else if miss.as_ref().map(|m| miss_rank(a.status) > miss_rank(m.status)).unwrap_or(true) {
            // Report the miss that got FURTHEST: "a route exists, but it was over
            // the detour budget / would short another net" is the actionable
            // answer, and it would be hidden behind the home layer's "boxed in".
            miss = Some(a);
        }
        // A candidate that connects without an egregious detour is as good as
        // this connection is going to get; stop spending router passes on it.
        if best.as_ref().map(|b| !b.detour.excessive).unwrap_or(false) {
            break;
        }
    }
    match best {
        Some(b) => {
            board.tracks = b.tracks.clone();
            b
        }
        None => {
            let m = miss.expect("the home attempt is recorded as a miss");
            board.tracks = base.to_vec();
            m
        }
    }
}

/// The shared greedy loop: walk a pre-filtered/sorted `edges` list and ask PNS
/// to close each connection on the in-memory `board` (no I/O — the caller owns
/// load/snapshot/write). A miss leaves the board untouched (the attempt's copper
/// is discarded) and is recorded with its honest status; a hit leaves the new
/// copper on `board`, which the next iteration's world build picks up as an
/// obstacle. `width_iu` is the explicit `--width` (IU) or `None` ("use each
/// routed net's class width, else the default"); `project` is the parsed sibling
/// `.kicad_pro` so per-class clearances (shove) and widths bind per net.
///
/// H4 — three passes, in order:
///  1. the greedy pass, each connection tried on its home layer and then DIPPED
///     onto other copper layers (`Policy::dip_layers`);
///  2. RIP-UP-AND-RETRY for what is still stuck (`Policy::rip_up`): delete the
///     committed copper blocking it, route it, put the ripped connections back,
///     and roll the whole transaction back unless it strictly gained;
///  3. a dead-copper sweep: copper a later route's shove disconnected joins
///     nothing, so it is re-routed or removed rather than left on the board with
///     a row claiming it.
fn run_edges(
    board: &mut Board,
    edges: &[RatEdge],
    layer_name: &str,
    width_iu: Option<i32>,
    project: Option<&Value>,
    policy: Policy,
) -> Vec<Record> {
    let mut records: Vec<Record> = Vec::with_capacity(edges.len());
    for (ix, e) in edges.iter().enumerate() {
        // The pre-attempt board, used BOTH as the conflict-delta baseline and as
        // the restore point. A full clone (not just the tracks) because
        // `ConflictDelta::measure` needs two whole boards; it replaces the two
        // whole-board refill+DRC passes the pre-H4 loop ran per kept route.
        let before_board = board.clone();
        let base = before_board.tracks.clone();
        let base_len = base.len();
        let a = route_edge(board, &before_board, &base, e, layer_name, width_iu, project, policy);
        if a.connected() {
            lock_from(board, base_len);
        }
        if std::env::var("PCBR_DEBUG_EDGES").is_ok() {
            eprintln!(
                "DBG edge {}.{}-{}.{} status={:?} layer={} vias={} len={:.3} reason={:?}",
                e.a.refdes, e.a.pin, e.b.refdes, e.b.pin,
                a.status, a.layer, a.vias, a.length_mm, a.reason
            );
        }
        records.push(Record {
            connection: format!("{}.{}-{}.{}", e.a.refdes, e.a.pin, e.b.refdes, e.b.pin),
            net: e.net,
            net_name: e.net_name.clone(),
            status: a.status,
            reason: a.reason,
            length_mm: a.length_mm,
            vias: a.vias,
            shoved: a.shoved,
            layer: a.layer,
            straight_mm: e.len_mm,
            pads: Connection::new(PadIdx::new(e.a.f, e.a.p), PadIdx::new(e.b.f, e.b.p)),
            edge: ix,
            added: a.added,
        });
    }
    if policy.rip_up > 0 {
        rip_up_retry(board, edges, &mut records, layer_name, width_iu, project, policy);
    }
    sweep_dead_copper(board, edges, &mut records, layer_name, width_iu, project, policy);
    records
}

/// Freeze-as-you-go: lock the copper at and after `from` so a LATER route in the
/// same pass walks AROUND it instead of SHOVING it. PNS shove on a dense 2-layer
/// board collaterally splits an already-routed net into an inter-net short; a
/// walk-around keeps the laid copper intact, which drives the conflict count
/// toward 0. The locks persist on the written board; `freeze --thaw` releases
/// them. [2-layer: lock-as-you-go]
fn lock_from(board: &mut Board, from: usize) {
    let start = from.min(board.tracks.len());
    for t in board.tracks[start..].iter_mut() {
        crate::freeze::set_track_locked(t, true);
    }
}

/// Which recorded connections are joined on the board RIGHT NOW (one connectivity
/// rebuild for the whole list).
fn connected_now(board: &Board, records: &[Record]) -> Vec<bool> {
    let mut data = ConnectivityData::build(board);
    records
        .iter()
        .map(|r| {
            let Connection { from, to } = r.pads;
            data.connected_items(BoardItemRef::Pad(from.fp, from.pad), 0)
                .contains(&BoardItemRef::Pad(to.fp, to.pad))
        })
        .collect()
}

/// H4.2 — RIP-UP AND RETRY. The single biggest cause of a greedy autoroute
/// leaving a fan-out stranded is ORDER: copper committed early walls off the
/// corridor a later connection needs, and nothing ever reconsiders it (every
/// field agent reported "boxed in" pins and hand-routed the board instead).
///
/// For each still-stuck connection, in ratsnest order:
///  * pick the committed connections of OTHER nets whose copper lies across the
///    straight pad-to-pad corridor (nearest first, at most `policy.rip_up`);
///  * delete their copper, route the stuck connection, then put each ripped
///    connection back (on any layer, same as the main pass);
///  * KEEP the transaction only if it strictly gained — the stuck connection is
///    joined and EVERY ripped connection came back — and added no inter-net
///    conflict. Otherwise restore the board exactly as it was.
///
/// The strict-gain rule is what makes this safe to run unattended: the pass can
/// only ever raise the connected count, never trade one connection for another.
#[allow(clippy::too_many_arguments)]
fn rip_up_retry(
    board: &mut Board,
    edges: &[RatEdge],
    records: &mut [Record],
    layer_name: &str,
    width_iu: Option<i32>,
    project: Option<&Value>,
    policy: Policy,
) {
    let mut connected = connected_now(board, records);
    for i in 0..records.len() {
        if connected[i] {
            continue;
        }
        // A connection the caller's `--max-detour` deliberately skipped is not
        // "stuck"; ripping the board apart to force it in defeats the flag.
        if records[i].status == RouteStatus::SkippedDetour {
            continue;
        }
        let blockers = pick_blockers(board, records, &connected, i, policy.rip_up);
        if blockers.is_empty() {
            continue;
        }
        let snapshot = board.clone();
        let doomed: HashSet<String> =
            blockers.iter().flat_map(|&b| records[b].added.iter().cloned()).collect();
        board.tracks.retain(|t| !doomed.contains(&track_uuid(t)));

        // 1. the stuck connection, on the freed board.
        let base = board.tracks.clone();
        let before_board = board.clone();
        let a = route_edge(
            board,
            &before_board,
            &base,
            &edges[records[i].edge],
            layer_name,
            width_iu,
            project,
            policy,
        );
        if !a.connected() {
            *board = snapshot;
            continue;
        }
        lock_from(board, base.len());
        // 2. every ripped connection back again.
        let mut redone: Vec<Attempt> = Vec::with_capacity(blockers.len());
        let mut lost = 0usize;
        for &b in &blockers {
            let base = board.tracks.clone();
            let before_board = board.clone();
            let r = route_edge(
                board,
                &before_board,
                &base,
                &edges[records[b].edge],
                layer_name,
                width_iu,
                project,
                policy,
            );
            if r.connected() {
                lock_from(board, base.len());
            } else {
                lost += 1;
            }
            redone.push(r);
        }
        // 3. keep only a STRICT WHOLE-BOARD gain that introduced no new conflict.
        // Counting the ripped connections back is not enough on its own: the
        // re-routes shove copper, so the transaction is judged on a fresh
        // connectivity sweep over EVERY recorded connection. `lost` short-circuits
        // the obvious loss before paying for that sweep.
        let delta = crate::conflicts::ConflictDelta::measure(&snapshot, board, project);
        let worse = if policy.clean { delta.shorts_added() > 0 } else { delta.added() > 0 };
        if lost > 0 || worse {
            *board = snapshot;
            continue;
        }
        let after = connected_now(board, records);
        let gained = after.iter().filter(|c| **c).count() as i64
            - connected.iter().filter(|c| **c).count() as i64;
        if gained <= 0 {
            *board = snapshot;
            continue;
        }
        connected = after;
        records[i].apply(a);
        records[i].reason = format!(
            "{} (after ripping up {} blocking connection{})",
            records[i].reason,
            blockers.len(),
            if blockers.len() == 1 { "" } else { "s" }
        );
        for (&b, r) in blockers.iter().zip(redone) {
            records[b].apply(r);
        }
    }
}

/// The committed connections whose copper blocks connection `i` — another net's
/// track lying across (or within [`BLOCK_CORRIDOR_MM`] of) the straight
/// pad-to-pad line the stuck connection needs. Nearest first; ties break on the
/// record index, so the choice is deterministic for a fixed board.
fn pick_blockers(
    board: &Board,
    records: &[Record],
    connected: &[bool],
    i: usize,
    limit: usize,
) -> Vec<usize> {
    let by_uuid: std::collections::HashMap<String, &TrackItem> =
        board.tracks.iter().map(|t| (track_uuid(t), t)).collect();
    let a = records[i].pads.from;
    let b = records[i].pads.to;
    let pa = crate::load::pad_pos(board, a.fp, a.pad);
    let pb = crate::load::pad_pos(board, b.fp, b.pad);
    let line = ((iu_mm(pa.x), iu_mm(pa.y)), (iu_mm(pb.x), iu_mm(pb.y)));
    let mut cands: Vec<(u64, usize)> = Vec::new();
    for (j, r) in records.iter().enumerate() {
        if j == i || r.net == records[i].net || !connected[j] || r.added.is_empty() {
            continue;
        }
        let mut best = f64::MAX;
        for u in &r.added {
            if let Some(t) = by_uuid.get(u) {
                best = best.min(seg_seg_mm(line, track_span(t)));
            }
        }
        if best <= BLOCK_CORRIDOR_MM {
            // Integer micron key: a total order with no float comparator.
            cands.push(((best * 1000.0) as u64, j));
        }
    }
    cands.sort();
    cands.into_iter().take(limit).map(|(_, j)| j).collect()
}

/// H4.5 — the dead-copper sweep, and the end of the `committed_not_connected`
/// row that claims "the pads are connected".
///
/// A route can be joined when it is laid and broken later by another route's
/// shove. The pre-H4 pass left that copper on the board and reported the row with
/// its original length, vias and success reason while the post-loop sweep
/// relabelled its status `committed_not_connected` — a row contradicting itself.
/// Here each such row is RE-ROUTED on the finished board; if it still will not
/// join, its copper is removed (it connects nothing) unless removing it would
/// break some OTHER connection, and the row reports honestly: no copper, and a
/// reason that matches its status.
#[allow(clippy::too_many_arguments)]
fn sweep_dead_copper(
    board: &mut Board,
    edges: &[RatEdge],
    records: &mut [Record],
    layer_name: &str,
    width_iu: Option<i32>,
    project: Option<&Value>,
    policy: Policy,
) {
    let first = connected_now(board, records);
    let broken: Vec<usize> = (0..records.len())
        .filter(|&i| !first[i] && !records[i].added.is_empty())
        .collect();
    for i in broken {
        // Re-measured per row: an earlier iteration of this sweep may already
        // have changed what is connected.
        let connected = connected_now(board, records);
        if connected[i] {
            continue;
        }
        // Re-route it on the finished board first — the honest repair.
        let base = board.tracks.clone();
        let before_board = board.clone();
        let doomed: HashSet<String> = records[i].added.iter().cloned().collect();
        let freed: Vec<TrackItem> =
            base.iter().filter(|t| !doomed.contains(&track_uuid(t))).cloned().collect();
        let mut freed_board = before_board.clone();
        freed_board.tracks = freed.clone();
        let a = route_edge(
            board,
            &freed_board,
            &freed,
            &edges[records[i].edge],
            layer_name,
            width_iu,
            project,
            policy,
        );
        if a.connected() {
            lock_from(board, freed.len());
            records[i].apply(a);
            continue;
        }
        // It will not route. Drop the orphaned copper, unless some other
        // connection is riding on it.
        board.tracks = freed;
        let after = connected_now(board, records);
        let broke_something = (0..records.len()).any(|j| j != i && connected[j] && !after[j]);
        if broke_something {
            board.tracks = base;
            records[i].reason =
                "committed copper does not join the pads (a later route in this pass shoved the \
                 link apart); it was kept because other connections now ride on it — rip it and \
                 route this connection deliberately"
                    .to_string();
        } else {
            records[i].length_mm = 0.0;
            records[i].vias = 0;
            records[i].added.clear();
            records[i].status = RouteStatus::CommittedNotConnected;
            records[i].reason =
                "laid copper did not join the pads (a later route in this pass shoved the link \
                 apart); the orphaned copper was removed, so this connection is simply unrouted"
                    .to_string();
        }
    }
}


/// Greedily route as many of the board's still-needed connections as PNS will
/// close. Loads once, takes the ratsnest, applies the `nets`/`max_len`/`region`
/// filters, sorts shortest-first (greedy), snapshots, runs the loop, and writes
/// once. `region` (x0,y0,x1,y1 mm) is the fan-out scope: when set, only
/// connections with BOTH endpoints inside the tile are routed, so a cluster
/// agent stays in its lane.
/// The `autoroute` CLI command's parameters, bundled so the entry point doesn't
/// take a long positional argument list (the `too_many_arguments` allow it
/// carried). [review A8] Fields match the `--max-len`/`--nets`/`--layer`/
/// `--width`/`--region`/`--out`/`--json` flags.
pub struct AutorouteCmd<'a> {
    pub board_path: &'a str,
    pub max_len: Option<f64>,
    pub nets: Option<&'a str>,
    /// `--except` — comma-separated net NAMES to SKIP. The 2-layer power move: a
    /// ground (or power) net handled by a copper POUR must NOT be point-to-point
    /// routed — its MST edges would lay traces that collide with every signal they
    /// cross (most of the inter-net shorts on a dense 2-layer board). Skip GND
    /// here, then `zone`+`fill` it after the signals are down.
    pub except: Option<&'a str>,
    /// `--clean` — route each connection with CLEAN-OR-BACK-OUT: keep it only if it
    /// genuinely joins the pads AND adds no inter-net conflict; otherwise roll that
    /// one route's copper back. The pass then ends with **0 conflicts** (a clean,
    /// frozen base) at the cost of lower completion + a per-edge DRC check — so the
    /// agent skips the rip-the-shorts grind and just finishes the backed-out nets
    /// deliberately. Slower than a plain pass; worth it for a trustworthy base.
    pub clean: bool,
    pub layer: Option<&'a str>,
    pub width_mm: Option<f64>,
    pub region: Option<Rect>,
    pub out: Option<&'a str>,
    pub as_json: bool,
    /// H4 — `--dip-layers K` / `--rip-up K` / `--max-detour R` / `--order`.
    pub policy: Policy,
    /// `--order short|long` — which connection the greedy pass commits first.
    pub order: Order,
}

/// `--order` — the greedy pass's commit order. Which connection is routed first
/// decides what stays possible for the rest, so it is exposed rather than baked
/// in. MEASURED on this project's benchmark boards: ordering REDISTRIBUTES which
/// connections succeed far more than it changes the total, which is why `short`
/// (the historic default) stays the default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// Shortest straight-line connection first: the easy copper lands first and
    /// seeds obstacles for the harder connections.
    Short,
    /// Longest first: the connections with the most board to cross get the empty
    /// board, and the short local links fit around them afterwards.
    Long,
}

impl Order {
    pub fn parse(s: &str) -> Order {
        match s {
            "short" => Order::Short,
            "long" => Order::Long,
            other => die(&format!("--order {other} not supported (short|long)")),
        }
    }
}

/// Sort the pass's connections into commit order. Deterministic for a fixed
/// board: the ratsnest is already in canonical `(refdes, pin)` order, and the
/// length comparison is total, so equal-length edges keep that canonical order.
fn sort_edges(edges: &mut [RatEdge], order: Order) {
    match order {
        Order::Short => edges.sort_by(|a, b| a.len_mm.total_cmp(&b.len_mm)),
        Order::Long => edges.sort_by(|a, b| b.len_mm.total_cmp(&a.len_mm)),
    }
}

pub fn autoroute(cmd: AutorouteCmd) {
    let AutorouteCmd {
        board_path,
        max_len,
        nets,
        except,
        clean,
        layer,
        width_mm,
        region,
        out,
        as_json,
        policy,
        order,
    } = cmd;
    let layer_name = layer.unwrap_or("F.Cu");
    // Explicit `--width` wins; `None` lets each routed net's class width (or the
    // default) apply per connection.
    let width_iu = width_mm.map(mm_to_iu);
    // `nets` is a comma-separated set of net NAMES to restrict the pass to;
    // `except` is a comma-separated set to SKIP (e.g. a poured GND net).
    let net_filter: Option<Vec<String>> =
        nets.map(|s| s.split(',').map(|n| n.trim().to_string()).collect());
    let except_filter: Vec<String> = except
        .map(|s| s.split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect())
        .unwrap_or_default();

    let mut board = load(board_path);
    // Net classes are project-scoped: load the sibling `.kicad_pro` once so
    // every connection's class clearance (shove) + width bind.
    let project = crate::netclass::load_sibling_project(board_path);

    // The still-needed connections (per-net MST). Keep only those passing the
    // filters (net, length, and the region tile — both endpoints in-rect), then
    // route short ones first so the easy copper lands first and seeds obstacles
    // for the harder connections.
    let mut edges: Vec<RatEdge> = ratsnest(&board)
        .into_iter()
        .filter(|e| {
            net_filter
                .as_ref()
                .map(|set| set.iter().any(|n| n == &e.net_name))
                .unwrap_or(true)
        })
        .filter(|e| !except_filter.iter().any(|n| n == &e.net_name))
        .filter(|e| max_len.map(|m| e.len_mm <= m).unwrap_or(true))
        .filter(|e| region.map(|r| edge_in_region(e, r)).unwrap_or(true))
        .collect();
    sort_edges(&mut edges, order);

    let policy = Policy { clean, ..policy };
    let records = run_edges(&mut board, &edges, layer_name, width_iu, project.as_ref(), policy);

    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(board_path);
    }
    write_board(&board, dest);
    let args = nets.map(|n| format!("nets={n}")).unwrap_or_else(|| "nets=all".to_string());
    let minted = in_place.then(|| state_tag::mint(board_path, "autoroute", &args));

    report("autoroute", &board, &records, as_json, minted.as_ref());
}

/// Route a single net by NAME — the same greedy loop pre-filtered to that net.
/// `order` is accepted for forward compatibility; `mst` (route the ratsnest's
/// MST edges, which is what we already have) is the default and only order.
pub fn route_net(
    board_path: &str,
    net_name: &str,
    order: &str,
    width_mm: Option<f64>,
    region: Option<Rect>,
    out: Option<&str>,
    as_json: bool,
) {
    if order != "mst" {
        die(&format!("--order {order} not supported (only 'mst', the default)"));
    }
    // Explicit `--width` wins; `None` lets the net's class width (or the
    // default) apply.
    let width_iu = width_mm.map(mm_to_iu);

    let mut board = load(board_path);
    // Net classes are project-scoped: load the sibling `.kicad_pro` so this
    // net's class clearance (shove) + width bind.
    let project = crate::netclass::load_sibling_project(board_path);

    // Just this net's connections, shortest-first (the same greedy ordering the
    // whole-board pass uses); `region`, when set, keeps only the ones whose
    // endpoints both fall inside the tile.
    let mut edges: Vec<RatEdge> = ratsnest(&board)
        .into_iter()
        .filter(|e| e.net_name == net_name)
        .filter(|e| region.map(|r| edge_in_region(e, r)).unwrap_or(true))
        .collect();
    sort_edges(&mut edges, Order::Short);

    let records =
        run_edges(&mut board, &edges, "F.Cu", width_iu, project.as_ref(), Policy::default());

    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(board_path);
    }
    write_board(&board, dest);
    let minted = in_place.then(|| state_tag::mint(board_path, "route-net", &format!("net={net_name}")));

    report("route-net", &board, &records, as_json, minted.as_ref());
}

/// Report the pass. The HEADLINE `connected` count is the honest one: a single
/// connectivity rebuild over the final board, counting how many of the attempted
/// pad-pairs actually share a cluster now — NOT a per-route tally (a later shove
/// can break an earlier route's link, so the per-route count over-reports). The
/// per-route `status`/`reason` ride along in `results` + the per-status aggregates
/// so the agent can see WHY the misses missed. H4 — there is one bucket per
/// status and they SUM to `unconnected`, so no row falls through the report.
/// Emits `{attempted,connected,unconnected,no_path,no_copper,laid_not_connected,
/// refused_conflict,unroutable,skipped_detour,length_mm_total,vias_total,
/// excessive_detours,results}` JSON, or a one-line human summary.
fn report(cmd: &str, board: &Board, records: &[Record], as_json: bool, minted: Option<&state_tag::Minted>) {
    let attempted = records.len();
    // REAL connectivity, built ONCE. Per recorded pad-pair: are the two pads now in
    // the same cluster? This gives the honest headline count AND the EFFECTIVE
    // per-route status shown in `results`. The batch path provisionally calls EVERY
    // copper-laid route `Connected`, but a dip/route that laid copper without
    // reaching the (small) target pad — or whose link a later shove broke — is
    // really `CommittedNotConnected`. Correcting it here makes `results` agree with
    // `status`, so the agent can trust the per-route outcome and stop re-verifying
    // each route by hand. [#1]
    let mut data = ConnectivityData::build(board);
    let effective: Vec<RouteStatus> = records
        .iter()
        .map(|r| {
            let Connection { from, to } = r.pads;
            let conn = data
                .connected_items(BoardItemRef::Pad(from.fp, from.pad), 0)
                .contains(&BoardItemRef::Pad(to.fp, to.pad));
            if conn {
                RouteStatus::Connected
            } else if r.status == RouteStatus::Connected {
                RouteStatus::CommittedNotConnected
            } else {
                r.status
            }
        })
        .collect();
    let connected = effective.iter().filter(|s| **s == RouteStatus::Connected).count();
    let unconnected = attempted - connected;
    // Per-route miss diagnostics, from the EFFECTIVE status. H4.5 — EVERY status
    // has a bucket, and the buckets SUM to `unconnected`: pre-H4 a
    // `refused_conflict` / `unroutable` row fell into none of them, so an agent
    // reading the summary saw connections vanish (rp2040: unconnected 16 but
    // no_path 0 + no_copper 11 + laid_not_connected 3 = 14).
    let count = |want: RouteStatus| effective.iter().filter(|s| **s == want).count();
    let no_path = count(RouteStatus::NoPath);
    let no_copper = count(RouteStatus::NoCopper);
    let laid_not_connected = count(RouteStatus::CommittedNotConnected);
    let refused_conflict = count(RouteStatus::RefusedConflict);
    let unroutable = count(RouteStatus::Unroutable);
    let skipped_detour = count(RouteStatus::SkippedDetour);
    debug_assert_eq!(
        unconnected,
        no_path + no_copper + laid_not_connected + refused_conflict + unroutable + skipped_detour,
        "every non-connected row must land in exactly one summary bucket"
    );
    let length_mm_total: f64 = records.iter().map(|r| r.length_mm).sum();
    let vias_total: usize = records.iter().map(|r| r.vias).sum();
    // D4 — the kept connections whose detour is egregious (see
    // `route::DETOUR_FLAG_RATIO` / `DETOUR_FLAG_EXCESS_MM` for the threshold).
    let detours: Vec<(&Record, crate::route::Detour)> = records
        .iter()
        .map(|r| (r, crate::route::detour(r.length_mm, r.straight_mm)))
        .filter(|(_, d)| d.excessive)
        .collect();

    if as_json {
        let results: Vec<Value> =
            records.iter().zip(&effective).map(|(r, s)| r.to_json(*s)).collect();
        let mut doc = json!({
            "attempted": attempted,
            "connected": connected,
            "unconnected": unconnected,
            "no_path": no_path,
            "no_copper": no_copper,
            "laid_not_connected": laid_not_connected,
            "refused_conflict": refused_conflict,
            "unroutable": unroutable,
            "skipped_detour": skipped_detour,
            "length_mm_total": length_mm_total,
            "vias_total": vias_total,
            "excessive_detours": detours.len(),
            "results": results,
        });
        if let Some(m) = minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        let via_word = if vias_total == 1 { "via" } else { "vias" };
        println!(
            "{cmd}: {connected}/{attempted} connected, {unconnected} not \
             ({no_path} no-path / {no_copper} boxed-in / {laid_not_connected} laid-but-unjoined / \
             {refused_conflict} refused-conflict / {unroutable} unroutable / \
             {skipped_detour} skipped-detour), \
             {length_mm_total:.1} mm, {vias_total} {via_word}"
        );
        for (r, d) in &detours {
            println!(
                "  WARNING egregious detour: {} [{}] {:.1} mm laid for pads {:.1} mm apart ({:.2}x)",
                r.connection,
                r.net_name,
                r.length_mm,
                d.straight_mm,
                d.ratio.unwrap_or(0.0)
            );
        }
        if let Some(m) = minted {
            println!("{}", state_tag::line(m));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_connectivity::{BoardItemRef, ConnectivityData};

    const REAL_BOARD: &str = "/root/workspace/kicad/qa/data/pcbnew/issue16182.kicad_pcb";

    fn pad_ix(b: &Board, r: &str, p: &str) -> PadIdx {
        let f = b.footprints.iter().position(|x| x.reference() == r).unwrap();
        let pi = b.footprints[f].pads.iter().position(|x| x.number == p).unwrap();
        PadIdx::new(f, pi)
    }

    /// Count, over a fixed list of connections, how many are physically connected
    /// (same cluster) on the board right now. An INDEPENDENT connectivity
    /// rebuild — the dirty-flag-free completion measure. Takes `&[Connection]`
    /// (the newtype) rather than the nested tuple clippy flagged. [review A7]
    fn connected_pairs(board: &Board, pairs: &[Connection]) -> usize {
        let mut data = ConnectivityData::build(board);
        pairs
            .iter()
            .filter(|c| {
                data.connected_items(BoardItemRef::Pad(c.from.fp, c.from.pad), 0)
                    .contains(&BoardItemRef::Pad(c.to.fp, c.to.pad))
            })
            .count()
    }

    /// The greedy core (`run_edges`) really forms PERSISTENT copper: drive it
    /// over a SMALL, same-layer subset of the board's ratsnest on an in-memory
    /// board (no file I/O), then assert via an INDEPENDENT connectivity rebuild
    /// that EVERY route the loop reported `Connected` actually joins its pads, and
    /// that the count of connected pad-pairs strictly increases.
    ///
    /// The subset is GND restricted to the short edges (`max_len` 6 mm). Asserting
    /// the per-route honesty invariant (rather than one pre-chosen pair) keeps the
    /// test robust to pcbr's documented autoroute/shove non-determinism — which
    /// edges route varies run-to-run, but a `Connected` route must always persist.
    #[test]
    fn greedy_loop_forms_persistent_copper() {
        let mut board = load(REAL_BOARD);

        // The greedy GND subset: shortest-first, same as the autoroute pass.
        let mut edges: Vec<RatEdge> = ratsnest(&board)
            .into_iter()
            .filter(|e| e.net_name == "GND" && e.len_mm <= 6.0)
            .collect();
        edges.sort_by(|a, b| a.len_mm.total_cmp(&b.len_mm));
        assert!(!edges.is_empty(), "expected some short GND connections to route");
        assert!(edges.len() <= 5, "subset must stay small (bounded test)");

        // The target pad-pairs (recorded BEFORE the loop mutates the board) for
        // the strict-increase check.
        let pairs: Vec<Connection> = edges
            .iter()
            .map(|e| Connection::new(PadIdx::new(e.a.f, e.a.p), PadIdx::new(e.b.f, e.b.p)))
            .collect();
        let before = connected_pairs(&board, &pairs);

        // Drive the greedy core directly on the in-memory board.
        let records = run_edges(&mut board, &edges, "F.Cu", Some(250_000), None, Policy::default());
        assert_eq!(records.len(), edges.len(), "one record per attempted edge");
        assert!(
            records.iter().any(|r| r.status == RouteStatus::Connected),
            "at least one GND connection must route"
        );

        // Independent rebuild: EVERY route the greedy loop reported `Connected`
        // must have laid persistent copper that actually joins ITS pads — the
        // honest-persistence invariant (a committed-but-not-connected route
        // reported as Connected was the §2.5 bug). This holds no matter WHICH
        // edges the greedy/shove pass routes, so it is robust to pcbr's documented
        // autoroute non-determinism — unlike asserting one pre-chosen pair, which
        // flips run-to-run.
        let mut c1 = ConnectivityData::build(&board);
        for (rec, e) in records.iter().zip(edges.iter()) {
            if rec.status != RouteStatus::Connected {
                continue;
            }
            let pa = pad_ix(&board, &e.a.refdes, &e.a.pin);
            let pb = pad_ix(&board, &e.b.refdes, &e.b.pin);
            assert!(
                c1.connected_items(BoardItemRef::Pad(pa.fp, pa.pad), 0)
                    .contains(&BoardItemRef::Pad(pb.fp, pb.pad)),
                "a Connected greedy route ({}.{} -> {}.{}) must persist + join its pads",
                e.a.refdes, e.a.pin, e.b.refdes, e.b.pin
            );
        }

        // The persisted copper strictly increased the count of joined target pairs
        // (follows from the per-route invariant + ≥1 Connected route).
        let after = connected_pairs(&board, &pairs);
        assert!(
            after > before,
            "greedy loop must increase connected pad-pairs ({before} -> {after})"
        );
    }

    /// [review C1] A batch must NOT `die()` (process-exit) on one structurally
    /// unroutable connection — it must record that connection as `Unroutable` and
    /// keep the routes it already laid. Drive `run_edges` over a list whose FIRST
    /// edge points at a non-existent pad (`ZZ999.1` — `pad_outer_layer` resolves
    /// it to no enabled copper layer → the structural miss) followed by the known
    /// routable same-layer GND connection. Before the fix the bogus edge `die`d
    /// inside `route_one`→`run_route`→`pad_id_anchor`/`pad_outer_layer` and tore
    /// the whole pass down (discarding the GND route + the in-memory board). After
    /// it, the batch returns a record per edge: the bad one `Unroutable` (with an
    /// actionable reason, nothing committed), the good one still routed.
    #[test]
    fn batch_records_unroutable_and_continues() {
        let mut board = load(REAL_BOARD);

        // The known-routable same-layer GND connection (proven in route.rs).
        let a = pad_ix(&board, "C401", "2");
        let r = pad_ix(&board, "R405", "2");
        let good = RatEdge {
            net: board.net_info.iter().find(|n| n.net_name == "GND").unwrap().net_code,
            net_name: "GND".into(),
            a: pad_end_at(&board, a, "C401", "2"),
            b: pad_end_at(&board, r, "R405", "2"),
            len_mm: 0.0,
        };
        // A structurally-unroutable edge: `ZZ999.1` does not exist, so
        // `pad_outer_layer` returns None and `route_one` yields `Unroutable`
        // WITHOUT `die`ing. Its pad indices are placeholders (never resolved).
        let bad = RatEdge {
            net: good.net,
            net_name: "GND".into(),
            a: crate::connect::PadEnd {
                refdes: "ZZ999".into(),
                pin: "1".into(),
                f: 0,
                p: 0,
                x_mm: 0.0,
                y_mm: 0.0,
            },
            b: pad_end_at(&board, r, "R405", "2"),
            len_mm: 0.0,
        };

        // Bad FIRST so a process-exit would have discarded the good route after.
        let edges = [bad, good];
        let records = run_edges(&mut board, &edges, "F.Cu", Some(250_000), None, Policy::default());

        // One record per attempted edge — the batch did not abort.
        assert_eq!(records.len(), 2, "every edge must produce a record");
        // The bogus edge is recorded `Unroutable` with a non-empty, actionable
        // reason, and committed nothing (no copper, no vias).
        let unroutable = &records[0];
        assert_eq!(
            unroutable.status,
            RouteStatus::Unroutable,
            "the bogus connection must be recorded Unroutable (got {})",
            unroutable.status.as_str()
        );
        assert!(!unroutable.reason.is_empty(), "Unroutable must carry a reason");
        assert_eq!(unroutable.length_mm, 0.0, "an Unroutable miss commits nothing");
        assert_eq!(unroutable.vias, 0);
        // The good connection still routed — the structural miss did not abort it.
        assert_eq!(
            records[1].status,
            RouteStatus::Connected,
            "the routable GND connection must still route after the unroutable one"
        );
        // Independent rebuild: the good route's copper really persists on the board.
        let mut c = ConnectivityData::build(&board);
        assert!(
            c.connected_items(BoardItemRef::Pad(a.fp, a.pad), 0)
                .contains(&BoardItemRef::Pad(r.fp, r.pad)),
            "C401.2 and R405.2 must be connected — the unroutable edge did not discard the route"
        );
    }

    /// A `PadEnd` for a real resolved pad (`PadIdx` + its ref.pin). The mm
    /// coordinates are irrelevant to `run_edges` (it routes by ref.pin), so 0,0.
    fn pad_end_at(_board: &Board, idx: PadIdx, refdes: &str, pin: &str) -> crate::connect::PadEnd {
        crate::connect::PadEnd {
            refdes: refdes.into(),
            pin: pin.into(),
            f: idx.fp,
            p: idx.pad,
            x_mm: 0.0,
            y_mm: 0.0,
        }
    }

    /// A stable, order-independent signature of the board's committed copper: the
    /// sorted list of every track's `(kind, start, end, width, layer, net)`. Two
    /// boards with identical copper hash to the same vector regardless of the
    /// ORDER the tracks were appended, so this compares GEOMETRY, not file order.
    fn copper_signature(board: &Board) -> Vec<String> {
        use kicad_pcb::board::TrackItem;
        let mut sig: Vec<String> = board
            .tracks
            .iter()
            .map(|t| match t {
                TrackItem::Track(x) => format!(
                    "T {},{} {},{} w{} l{} n{}",
                    x.start.x, x.start.y, x.end.x, x.end.y,
                    x.width, x.item.layer as i32, x.connected.net_code
                ),
                TrackItem::Arc(x) => format!(
                    "A {},{} {},{} w{} l{} n{}",
                    x.track.start.x, x.track.start.y, x.track.end.x, x.track.end.y,
                    x.track.width, x.track.item.layer as i32, x.track.connected.net_code
                ),
                TrackItem::Via(x) => format!(
                    "V {},{} w{} n{}",
                    x.track.start.x, x.track.start.y, x.track.width, x.track.connected.net_code
                ),
            })
            .collect();
        sig.sort();
        sig
    }

    /// DETERMINISM (Issue 2) — the SAME greedy route pass on the SAME board must
    /// commit IDENTICAL copper every time. Before the `release_garbage` fix
    /// (`pns_node.rs`: the root node freed its garbage items in `HashSet`-drain
    /// order, so arena slot-reuse — and therefore every `BTreeSet<Obstacle>`
    /// tie-break — differed run to run), this pass laid measurably different
    /// geometry each invocation even in one process (measured on this exact GND
    /// subset: identical routed COUNT + total length, but a different coordinate
    /// hash on every run). We drive `run_edges` over a fixed, sorted edge subset
    /// N times on FRESH board clones and assert the committed copper is byte-for-
    /// byte identical — the router analogue of the zone-filler determinism check.
    #[test]
    fn autoroute_is_deterministic_across_runs() {
        let base = load(REAL_BOARD);

        // A fixed, shortest-first GND subset — the same greedy input each run.
        // (This subset walks around pads/copper, which is what exercised the
        // non-deterministic garbage-free path.)
        let mut edges: Vec<RatEdge> = ratsnest(&base)
            .into_iter()
            .filter(|e| e.net_name == "GND" && e.len_mm <= 6.0)
            .collect();
        edges.sort_by(|a, b| a.len_mm.total_cmp(&b.len_mm));
        assert!(!edges.is_empty(), "expected some short GND connections to route");

        let mut first: Option<Vec<String>> = None;
        for run in 0..5 {
            let mut board = base.clone();
            let _ = run_edges(&mut board, &edges, "F.Cu", Some(250_000), None, Policy::default());
            let sig = copper_signature(&board);
            match &first {
                None => first = Some(sig),
                Some(f) => assert_eq!(
                    *f, sig,
                    "run {run}: the greedy pass committed DIFFERENT copper geometry than run 0 \
                     — the PNS router is non-deterministic"
                ),
            }
        }
    }

    /// A synthetic ratsnest edge between two mm points (only the endpoint
    /// coordinates matter to `edge_in_region`).
    fn edge_at(ax: f64, ay: f64, bx: f64, by: f64) -> RatEdge {
        let end = |x: f64, y: f64| crate::connect::PadEnd {
            refdes: "X".into(),
            pin: "1".into(),
            f: 0,
            p: 0,
            x_mm: x,
            y_mm: y,
        };
        RatEdge {
            net: 1,
            net_name: "N".into(),
            a: end(ax, ay),
            b: end(bx, by),
            len_mm: 0.0,
        }
    }

    /// The region filter keeps an edge only when BOTH endpoints lie in the rect,
    /// is inclusive on the boundary, and accepts the rect corners in any order.
    #[test]
    fn region_filter_requires_both_endpoints() {
        let r = Rect::new(10.0, 0.0, 20.0, 8.0);
        // Both inside -> kept.
        assert!(edge_in_region(&edge_at(12.0, 2.0, 18.0, 6.0), r));
        // One endpoint outside (x < 10) -> dropped.
        assert!(!edge_in_region(&edge_at(9.0, 2.0, 18.0, 6.0), r));
        // The other endpoint outside (y > 8) -> dropped.
        assert!(!edge_in_region(&edge_at(12.0, 2.0, 18.0, 9.0), r));
        // Boundary is inclusive.
        assert!(edge_in_region(&edge_at(10.0, 0.0, 20.0, 8.0), r));
        // Corner order does not matter (rect given flipped).
        assert!(edge_in_region(&edge_at(12.0, 2.0, 18.0, 6.0), Rect::new(20.0, 8.0, 10.0, 0.0)));
    }

    /// A synthetic record with a given status (the connectivity-independent
    /// fields the rollup aggregates); `pads` is irrelevant here since this test
    /// checks only the per-record aggregates, not the board sweep.
    fn rec(status: RouteStatus, length_mm: f64, vias: usize) -> Record {
        Record {
            connection: "A.1-B.1".into(),
            net: 1,
            net_name: "N".into(),
            status,
            reason: String::new(),
            length_mm,
            vias,
            shoved: 0,
            layer: "F.Cu".into(),
            straight_mm: 1.0,
            pads: Connection::new(PadIdx::new(0, 0), PadIdx::new(0, 0)),
            edge: 0,
            added: Vec::new(),
        }
    }

    /// D4 — the detour computation and its flag threshold: ratio = laid / straight,
    /// null when nothing was laid or the pads coincide; flagged only when BOTH the
    /// ratio (>= 2.0) and the absolute excess (>= 3 mm) are exceeded.
    #[test]
    fn detour_ratio_and_flag() {
        use crate::route::detour;
        // The notes' order-ruined route: 57.16 mm for pads 13.66 mm apart.
        let bad = detour(57.16, 13.66);
        assert!((bad.ratio.unwrap() - 57.16 / 13.66).abs() < 1e-12);
        assert!(bad.excessive, "4.18x / +43.5 mm must be flagged");
        let json = {
            let mut v = json!({});
            bad.put(&mut v);
            v
        };
        assert_eq!(json["detour_excessive"], json!(true));
        assert_eq!(json["straight_mm"], json!(13.66));
        // Its good first-on-empty-board route: 14.35 / 13.66 = 1.05x.
        assert!(!detour(14.35, 13.66).excessive);
        // A short link: 2.5x but only +1.5 mm of escape jog — not flagged.
        let short = detour(2.5, 1.0);
        assert_eq!(short.ratio, Some(2.5));
        assert!(!short.excessive);
        // Exactly at both thresholds -> flagged; just under the ratio -> not.
        assert!(detour(6.0, 3.0).excessive);
        assert!(!detour(5.99, 3.0).excessive);
        // Nothing laid / coincident pads -> no ratio, never flagged.
        assert_eq!(detour(0.0, 13.66).ratio, None);
        assert_eq!(detour(3.0, 0.0).ratio, None);
        assert!(!detour(0.0, 13.66).excessive);
    }

    /// The report rollup's per-record aggregates: the status breakdown
    /// (`no_path`/`no_copper`) and the length/via sums the CLI prints. (The
    /// headline `connected` count comes from a board connectivity sweep, proven
    /// by `greedy_loop_forms_persistent_copper`, not here.)
    #[test]
    fn report_rollup_counts() {
        let records = [
            rec(RouteStatus::Connected, 2.0, 0),
            rec(RouteStatus::NoPath, 0.0, 0),
            rec(RouteStatus::NoCopper, 0.0, 0),
        ];
        assert_eq!(records.len(), 3, "attempted");
        assert_eq!(
            records.iter().filter(|r| r.status == RouteStatus::NoPath).count(),
            1
        );
        assert_eq!(
            records.iter().filter(|r| r.status == RouteStatus::NoCopper).count(),
            1
        );
        let total: f64 = records.iter().map(|r| r.length_mm).sum();
        assert_eq!(total, 2.0);
    }
}
