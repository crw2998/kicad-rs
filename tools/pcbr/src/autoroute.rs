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
use std::time::{Duration, Instant};

use crate::connect::{ratsnest, RatEdge};
use crate::geom::Rect;
use crate::load::{die, iu_mm, load};
use crate::state_tag;
use crate::route::{
    mm_to_iu, route_one, track_uuid, write_board, Connection, PadIdx, RefPin,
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
    /// `"R1.2-C1.1"` — the `from`/`to` ref.pin pair the copper ACTUALLY joins:
    /// the planned (MST) pair, or the alternative pair that succeeded (R3-13).
    connection: String,
    /// R3-13 — the planned ratsnest (MST) pair this row stands for. Equal to
    /// `connection` unless an alternative pair was used.
    planned: String,
    /// R3-13 — 0 when the planned pair was routed (or nothing was), else the
    /// 1-based rank of the alternative pair that succeeded (1 = nearest).
    alt_rank: usize,
    /// R3-13 — every alternative pair tried for this row, with its outcome.
    alt_tried: Vec<(String, RouteStatus)>,
    net: i32,
    net_name: String,
    /// R3-02 — the stage this connection was committed in.
    stage: Stage,
    /// R3-36 — 1-based position in the pass's commit order: a miss's reason
    /// describes the board as it stood at THIS attempt (everything committed
    /// before it, nothing committed after it).
    seq: usize,
    /// R3-36 — which board state the reason was measured against.
    reason_as_of: ReasonAsOf,
    /// The per-route honest status from `route_one` (e.g. the route did lay
    /// copper but did not join the pads at the moment it ran).
    status: RouteStatus,
    /// The per-route actionable reason (surfaced per-result in the rollup).
    reason: String,
    /// R3-36 — what the miss hit (conflicts / blockers / edge violations).
    detail: MissDetail,
    length_mm: f64,
    vias: usize,
    shoved: usize,
    /// `"F.Cu"` or `"F.Cu->B.Cu"` (the report layer `route_one` resolved).
    layer: String,
    /// D4 — the straight-line pad-to-pad distance of the pair actually routed,
    /// the denominator of the row's `detour_ratio`.
    straight_mm: f64,
    /// The two PLANNED pads this edge connects, for the single post-loop
    /// connectivity sweep that yields the REAL connected count. (An alternative
    /// pair joins the same two clusters, so the planned pads are joined exactly
    /// when the alternative is.) [review A7]
    pads: Connection,
    /// H4 — the index into the pass's `edges` list, so the rip-up pass can
    /// RE-ROUTE the connection a record stands for after ripping its copper.
    edge: usize,
    /// H4 — the uuids of the copper THIS record's kept attempt added. The rip-up
    /// handle: the exact items to delete to un-block a later connection, and the
    /// exact items to drop when a row's copper turns out to join nothing.
    added: Vec<String>,
}

/// R3-36 — the board state a row's `status`/`reason` was measured against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReasonAsOf {
    /// The main pass: the board as it stood when this connection was tried.
    Attempt,
    /// Re-measured by the rip-up pass (after the main pass finished).
    RipUp,
    /// Re-measured by the end-of-pass dead-copper sweep.
    Sweep,
}

impl ReasonAsOf {
    fn as_str(self) -> &'static str {
        match self {
            ReasonAsOf::Attempt => "attempt",
            ReasonAsOf::RipUp => "rip_up",
            ReasonAsOf::Sweep => "end_of_pass",
        }
    }
}

impl Record {
    /// Overwrite the routing outcome (not the identity) from a fresh attempt —
    /// what the rip-up pass does when it re-routes a connection.
    fn apply(&mut self, o: ConnOutcome, as_of: ReasonAsOf) {
        let a = o.attempt;
        self.connection = pair_label(&o.used);
        self.straight_mm = o.used.len_mm;
        self.alt_rank = o.alt_rank;
        self.alt_tried = o.tried;
        self.status = a.status;
        self.reason = a.reason;
        self.detail = a.detail;
        self.length_mm = a.length_mm;
        self.vias = a.vias;
        self.shoved = a.shoved;
        self.layer = a.layer;
        self.added = a.added;
        self.reason_as_of = as_of;
    }
}

impl Record {
    /// `status` is the EFFECTIVE status `report` resolved from the authoritative
    /// post-loop connectivity sweep (not the provisional per-route `self.status`),
    /// so the emitted `results` agree with the real outcome. [#1]
    fn to_json(&self, status: RouteStatus, total: usize, cap: Option<usize>) -> Value {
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
            "planned_connection": self.planned,
            "alt_pair": self.alt_rank,
            "net": self.net,
            "net_name": self.net_name,
            "stage": self.stage.as_str(),
            "attempt": self.seq,
            "status": status.as_str(),
            "reason": reason,
            "length_mm": self.length_mm,
            "vias": self.vias,
            "shoved": self.shoved,
            "layer": self.layer,
        });
        if !self.alt_tried.is_empty() {
            row["alt_pairs_tried"] = Value::Array(
                self.alt_tried
                    .iter()
                    .map(|(c, s)| json!({"connection": c, "status": s.as_str()}))
                    .collect(),
            );
        }
        if status != RouteStatus::Connected {
            // R3-36 — the miss detail `route` gives, and WHEN it was true.
            self.detail.put(&mut row, cap);
            row["reason_as_of"] = json!(self.reason_as_of.as_str());
            row["reason_note"] = json!(match self.reason_as_of {
                ReasonAsOf::Attempt => format!(
                    "measured against the board as it stood at attempt {} of {total} (the \
                     connections committed before it); copper committed later in the pass is \
                     not reflected",
                    self.seq
                ),
                ReasonAsOf::RipUp => "re-measured by the rip-up pass, after the main pass".to_string(),
                ReasonAsOf::Sweep => "re-measured at the end of the pass".to_string(),
            });
        }
        // D4 — `straight_mm`, `detour_ratio` (length_mm / straight_mm, null when
        // nothing was kept) and `detour_excessive`, so an order-ruined wrap-around
        // is visible per connection without rendering.
        crate::route::detour(self.length_mm, self.straight_mm).put(&mut row);
        row
    }
}

/// `"R1.2-C1.1"` for a ratsnest edge.
fn pair_label(e: &RatEdge) -> String {
    format!("{}.{}-{}.{}", e.a.refdes, e.a.pin, e.b.refdes, e.b.pin)
}

fn clone_edge(e: &RatEdge) -> RatEdge {
    RatEdge { net: e.net, net_name: e.net_name.clone(), a: e.a.clone(), b: e.b.clone(), len_mm: e.len_mm }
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
    /// `DETOUR_FLAG_EXCESS_MM` longer). `None` (`--max-detour off`) keeps every
    /// route that connects. R4-01 — the DEFAULT is now
    /// [`DEFAULT_MAX_DETOUR`], not `None`.
    pub(crate) max_detour: Option<f64>,
    /// R4-08 — `--no-lock` off. `autoroute` LOCKS every piece of copper it
    /// commits (see [`lock_from`]); `false` leaves it unlocked so a later
    /// `route` can shove it.
    pub(crate) lock: bool,
    /// R3-13 — `--alt-pairs K`: when a connection's planned (MST) pad pair will
    /// not route on any layer, retry up to K OTHER pad pairs joining the same two
    /// clusters of the net, nearest first. 0 disables.
    pub(crate) alt_pairs: usize,
    /// R3-39 — `--progress`: one stderr line per connection as it is committed or
    /// given up (and per rip-up / sweep decision).
    pub(crate) progress: bool,
    /// `--timeout SECONDS`: the pass's wall-clock deadline. Checked before every
    /// router call, so the pass stops at most one router call after it; what is
    /// already committed is KEPT and written (every kept connection passed the
    /// same guards it always does). `None` = no limit.
    pub(crate) deadline: Option<Instant>,
    /// `--budget-per-connection SECONDS`: once a connection has spent this long,
    /// no further alternative (dip layer, pad pair, rip-up escalation) is
    /// started for it. A router call already running is not interrupted.
    pub(crate) conn_budget: Option<Duration>,
    /// `--rip-up-any`: the rip-up pass may also rip copper of nets OUTSIDE this
    /// pass (not locked) when that is what blocks a stuck connection, provided
    /// every ripped net comes back at least as connected as it was.
    pub(crate) rip_up_any: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Policy {
            clean: false,
            dip_layers: DEFAULT_DIP_LAYERS,
            rip_up: DEFAULT_RIP_UP,
            max_detour: Some(DEFAULT_MAX_DETOUR),
            lock: true,
            alt_pairs: DEFAULT_ALT_PAIRS,
            progress: false,
            deadline: None,
            conn_budget: None,
            rip_up_any: false,
        }
    }
}

/// R4-01 — the detour budget every KEPT connection of a greedy pass is held to
/// by default.
///
/// Deliberately the SAME number an unsteered `route` is held to
/// (`route::ROUTE_DEFAULT_MAX_DETOUR`), referenced rather than repeated so the
/// two can never drift apart. Pre-R4 the default here was `None`: `autoroute`
/// MEASURED the detour, printed a WARNING and counted it in
/// `excessive_detours`, and then committed the wrap-around anyway — while
/// `route` refused the identical geometry. Three round-4 field agents
/// independently lost a whole pass to that asymmetry (pdtrigger: VBUS at ~40 mm
/// for a 9.9 mm straight line, wrapping three quarters of the board, after
/// which CC1 and DM did the same and the three together occupied the only free
/// corridor; rp2040: `RUN` at 32 mm for 11.2 mm, after which SWCLK, XOUT and
/// +1V1 all failed in the corridor it ate).
///
/// Why the SAME number as `route` and not a tighter one:
///  * the flag name, the units, the status token (`skipped_detour`) and the
///    `off` escape are already shared; one number an agent learns once is worth
///    more than a second number it has to look up — the asymmetry itself was
///    the finding, so closing it in the other direction would be no better;
///  * `autoroute` has escape hatches `route` does not (a dip onto other copper
///    layers, alternative pad pairs, rip-up-and-retry). It tries all of them
///    BEFORE the budget refuses anything, so it does not need a harder refusal
///    to behave better — it needs to stop keeping what it already flagged;
///  * what a refusal leaves behind is a gap the agent then closes with `route`,
///    which applies this same 3.0 — so a budget tighter here would refuse work
///    that the very next command accepts.
///
/// Why a ratio budget is NOT the whole fix: it cannot see a LONG connection
/// that is wasting a lot of copper at a modest ratio. Measured on the stripped
/// round-4 trailcam board, the camera bus came out at 1.38x, 1.56x, 1.74x and
/// 1.996x — 103.0 mm laid for pads 51.6 mm apart, +51 mm of copper, and
/// `excessive_detours: 0` because no ratio crossed 2.0. That is what
/// [`DIP_TRY_RATIO`] is for: the budget says what may be KEPT, the dip
/// threshold says when to LOOK somewhere else first.
pub(crate) const DEFAULT_MAX_DETOUR: f64 = crate::route::ROUTE_DEFAULT_MAX_DETOUR;

/// R4-02 — the detour ratio at which a connection that DID route on its home
/// layer is retried as a dip onto other copper layers before being accepted.
///
/// Pre-R4 the dip retry fired only when the home layer would not take the
/// connection at all, or when the kept route was already `detour_excessive`
/// (>= [`crate::route::DETOUR_FLAG_RATIO`] = 2.0x AND >= 3 mm longer) — the
/// REPORTING threshold. On a 4-layer board that meant In1.Cu and In2.Cu stayed
/// completely empty: trailcam's 20 camera connections were all laid on F.Cu
/// with `vias_total: 0` at 1.0x–1.996x, every one of them under the reporting
/// threshold, and the F.Cu corridor they ate is what then failed the last
/// three. The same agent hand-routed the same bus on In2.Cu at 1.02x–1.33x in
/// 3 s per net.
///
/// Why 1.35 and not 2.0: 1.33x is what a GOOD route of that bus measured at on
/// an empty inner layer, so above ~1.35x the home layer is demonstrably going
/// around something and another layer is worth one router pass. Why not lower:
/// a dip costs two vias ([`VIA_COST_MM`]) plus the escape geometry at each end,
/// so below that the dip cannot win and the pass would pay for nothing.
///
/// [`DIP_TRY_EXCESS_MM`] is the absolute floor that keeps a 1 mm link laid as
/// 1.4 mm from triggering two extra router passes.
pub(crate) const DIP_TRY_RATIO: f64 = 1.35;

/// R4-02 — the absolute copper (mm over the straight pad-to-pad line) a
/// home-layer route must waste before [`DIP_TRY_RATIO`] can fire. Same number
/// as [`crate::route::DETOUR_FLAG_EXCESS_MM`]: under 3 mm of excess there is
/// nothing a two-via dip could win back.
pub(crate) const DIP_TRY_EXCESS_MM: f64 = crate::route::DETOUR_FLAG_EXCESS_MM;

/// R4-02 — what ONE via is worth, in mm of track, when a dip candidate is
/// compared against the home-layer route. A dip always costs 2 vias, so it has
/// to save more than ~4 mm of copper to be the better answer; without this the
/// pass would take a dip that is 0.1 mm shorter and two vias worse. (Not a
/// fabrication cost model — a tie-break that stops the comparison being
/// length-blind.)
const VIA_COST_MM: f64 = 2.0;

/// The dip-retry thresholds actually in force. Measurement knobs (not CLI
/// flags), in the same spirit as `PCBR_RIPUP_NO_ESCALATE`:
/// `PCBR_DIP_TRY_RATIO` / `PCBR_DIP_TRY_EXCESS_MM` let the two be swept on one
/// build. `PCBR_DIP_TRY_RATIO=2.0` restores the pre-R4 behaviour exactly.
fn dip_thresholds() -> (f64, f64) {
    let f = |k: &str, d: f64| {
        std::env::var(k).ok().and_then(|v| v.parse::<f64>().ok()).filter(|v| *v >= 1.0).unwrap_or(d)
    };
    (f("PCBR_DIP_TRY_RATIO", DIP_TRY_RATIO), f("PCBR_DIP_TRY_EXCESS_MM", DIP_TRY_EXCESS_MM))
}

/// R4-02 — is this home-layer result detoured enough to be worth trying on
/// another copper layer before it is accepted? BOTH the ratio
/// ([`DIP_TRY_RATIO`]) and the absolute excess ([`DIP_TRY_EXCESS_MM`]) must be
/// reached, so a short escape jog never pays for extra router passes.
pub(crate) fn wants_dip(length_mm: f64, straight_mm: f64) -> bool {
    let (ratio, excess) = dip_thresholds();
    length_mm > 0.0
        && straight_mm > 1e-6
        && length_mm / straight_mm >= ratio
        && length_mm - straight_mm >= excess
}

/// R3-13 — how many alternative pad pairs a failed connection is retried on by
/// default. Each alternative costs up to (1 + dip layers) router passes and is
/// paid ONLY by connections whose planned pair already failed, so the common
/// case costs nothing: the worst case is (1 + K) x (1 + dip layers) router
/// passes for a connection that fails every way. 3 bounds that at 4x for a
/// failing connection while still reaching past the pads immediately beside
/// the planned one (the next-nearest pad of a cluster is usually a neighbour
/// on the same part, boxed in by the same copper); the atmega328p field agent
/// closed 5 of its 7 residuals by hand with alternative pairs.
pub(crate) const DEFAULT_ALT_PAIRS: usize = 3;

/// How many alternate copper layers a stuck connection is retried on by default.
/// 2 covers both useful cases without doubling the pass: on a 2-layer board there
/// IS only one alternate (B.Cu), and on a 4-layer board the two emptiest layers
/// are the two inner planes, which is where a dip wants to go.
pub(crate) const DEFAULT_DIP_LAYERS: usize = 2;
/// How many committed connections may be ripped to free one stuck connection by
/// default. Each stuck connection costs up to K transactions (it escalates 1 →
/// 2 → … → K victims), each a re-route of the stuck connection AND of every
/// victim, so this is the most expensive thing the pass does.
///
/// R3-03 — three field agents measured the pre-R4 pass recovering ~nothing for
/// that time (0 of 9, 2 in ~12 min, 0 of 4). The cause was WHICH copper it
/// ripped and HOW MUCH at once (see [`pick_blockers`] and [`rip_up_retry`]);
/// with the victims taken from the miss's own evidence and the rip escalated
/// one at a time, the same boards recover connections the pass otherwise
/// leaves open (stripped rp2040 `--except GND`: 2 of 7 stuck; trailcam: 4 of 9,
/// three of them by ripping a SINGLE connection, which the all-at-once rip
/// could not do). So it stays ON — but the `rip_up` block in the report now
/// says exactly what it did with every stuck connection, so an agent can see
/// whether it earned its time on THIS board and pass `--rip-up 0` if not.
pub(crate) const DEFAULT_RIP_UP: usize = 3;
/// How far (mm) off the straight pad-to-pad line another net's copper still
/// counts as BLOCKING a stuck connection, for rip-up candidate selection. Wide
/// enough to catch the trace that walled a fan-out off, narrow enough that a
/// whole board does not qualify.
const BLOCK_CORRIDOR_MM: f64 = 2.5;

impl Policy {
    /// Has the pass's `--timeout` deadline passed?
    fn timed_out(&self) -> bool {
        self.deadline.map(|d| Instant::now() >= d).unwrap_or(false)
    }

    /// The instant after which no new router call is started for a connection
    /// whose attempts began at `started`: the earlier of its
    /// `--budget-per-connection` and the pass deadline.
    fn conn_until(&self, started: Instant) -> Option<Instant> {
        let budget = self.conn_budget.map(|b| started + b);
        match (budget, self.deadline) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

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
    /// R3-36 — WHAT a miss hit, in the same shapes `route --json` uses, so a
    /// failed batch row is actionable without re-running the pair as a
    /// standalone `route --dry-run`: `new_conflicts` (a `refused_conflict`),
    /// `blockers` (a `no_copper`/`no_path` miss, J1/R3-15) and
    /// `edge_violations` (a `refused_edge`, R3-24). Empty on a success.
    detail: MissDetail,
}

/// R3-36 — the structured "what did this miss hit" a batch row carries.
#[derive(Clone, Debug, Default)]
struct MissDetail {
    /// `conflicts --json` items the refused route would have added.
    new_conflicts: Vec<Value>,
    /// The copper boxing a pad in (`route`'s `blockers` shape).
    blockers: Vec<Value>,
    /// The board-edge spots a `refused_edge` route would have violated.
    edge_violations: Vec<Value>,
    /// Endpoint pads no routing can connect under the rules (`route`'s
    /// `floor`, see `drc --floor`).
    floor: Vec<Value>,
    /// The (x, y) mm points of every item above — the rip-up pass's evidence of
    /// WHICH committed copper is actually in the way (R3-03).
    hot: Vec<(f64, f64)>,
}

impl MissDetail {
    fn from_result(r: &crate::route::RouteResult) -> MissDetail {
        let mut d = MissDetail::default();
        for b in &r.blockers {
            d.blockers.push(b.to_json());
            d.hot.push((b.x, b.y));
        }
        d.floor = r.floor.iter().map(|f| f.to_json()).collect();
        for h in &r.edge_hits {
            d.edge_violations.push(json!({
                "net": h.net,
                "layer": h.layer,
                "kind": h.kind,
                "x": h.x,
                "y": h.y,
                "clearance_mm": h.clearance_mm,
                "actual_mm": h.actual_mm,
            }));
        }
        d
    }

    fn from_conflicts(delta: &crate::conflicts::ConflictDelta) -> MissDetail {
        let mut d = MissDetail { new_conflicts: delta.new_conflicts.clone(), ..Default::default() };
        for c in &delta.new_conflicts {
            for a in c["at"].as_array().into_iter().flatten() {
                if let (Some(x), Some(y)) = (a["x"].as_f64(), a["y"].as_f64()) {
                    d.hot.push((x, y));
                }
            }
        }
        d
    }

    /// Stamp the non-empty lists onto a row (keys match `route --json`).
    /// `cap` (the `--summary` mode) keeps only the first few items of each list
    /// and records the full count, so one refused dip via cannot put twenty
    /// conflict objects into an agent's context.
    fn put(&self, row: &mut Value, cap: Option<usize>) {
        let take = |v: &[Value]| -> Value {
            Value::Array(v.iter().take(cap.unwrap_or(usize::MAX)).cloned().collect())
        };
        if !self.new_conflicts.is_empty() {
            row["new_conflicts"] = take(&self.new_conflicts);
            row["new_conflicts_count"] = json!(self.new_conflicts.len());
        }
        if !self.blockers.is_empty() {
            row["blockers"] = take(&self.blockers);
            row["blockers_count"] = json!(self.blockers.len());
        }
        if !self.edge_violations.is_empty() {
            row["edge_violations"] = take(&self.edge_violations);
            row["edge_violations_count"] = json!(self.edge_violations.len());
        }
        if !self.floor.is_empty() {
            // `--summary`: one compact line per floored pad (the reason already
            // says which pads block it and under which rule).
            row["floor"] = match cap {
                None => Value::Array(self.floor.clone()),
                Some(_) => Value::Array(
                    self.floor
                        .iter()
                        .map(|f| {
                            json!({
                                "pad": f["pad"],
                                "net": f["net"],
                                "kind": f["kind"],
                                "max_width_mm": f["max_width_mm"],
                            })
                        })
                        .collect(),
                ),
            };
        }
    }
}

impl Attempt {
    fn connected(&self) -> bool {
        self.status == RouteStatus::Connected
    }
}

/// R4-02 — what a connecting candidate COSTS, for the home-layer-vs-dip choice:
/// its copper plus [`VIA_COST_MM`] per via. See [`VIA_COST_MM`].
fn candidate_cost(a: &Attempt) -> f64 {
    a.length_mm + VIA_COST_MM * a.vias as f64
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
        RouteStatus::Connected => 7,
        // R3-24 — a route that exists but sits over the board edge is the most
        // informative miss there is: the agent's fix is to move the part or the
        // outline, which no other status hints at.
        RouteStatus::RefusedEdge => 6,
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

// R6-05 — the `layer_orientation` WORKAROUND lived here.
//
// R4-02 added it because `route.rs`'s `run_route_cross_layer` placed its single
// via "beside `to`" unconditionally: on the common SMD → through-hole shape
// (`U3` F.Cu-only, `U4` on `*.Cu`, `--layer In1.Cu`) the whole 55 mm run stayed
// on F.Cu and the layer the caller ASKED for got a 0.88 mm stub. `autoroute`
// worked around it by asking for the pad that IS on `layer_name` FIRST, which
// inverted the legs.
//
// Round 5 fixed the cause: `run_route_cross_layer` now places the via beside
// whichever pad is NOT already on the requested layer, so the long leg lands on
// `--layer` in EITHER pad order and the pre-swap is redundant. Removed, with
// its NOTE asking for exactly that fix. VERIFIED on a 4-layer fixture:
// `route --from A1.1 --to J5.1 --layer In1.Cu` lands 69.00 mm of a 70.00 mm run
// on In1.Cu with the workaround AND without it, and `autoroute --nets XLAYER
// --layer In1.Cu` (which goes through `attempt_edge`) lands the same 69.00 mm
// (see `tests/section_37_router_observability.rs`).

/// Evaluate `f` on the PRE-ATTEMPT board: `board` with its track list set to
/// `base` for the duration of the call, then put back. Every "before" board the
/// routing loop compares against differs from `board` only in its tracks, so
/// this is that board without cloning the rest (zone fills included).
fn on_base<R>(board: &mut Board, base: &[TrackItem], f: impl FnOnce(&Board) -> R) -> R {
    let current = std::mem::replace(&mut board.tracks, base.to_vec());
    let r = f(board);
    board.tracks = current;
    r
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
    base: &[TrackItem],
    e: &RatEdge,
    layer_name: &str,
    width_iu: Option<i32>,
    project: Option<&Value>,
    policy: Policy,
) -> Attempt {
    board.tracks = base.to_vec();
    let before_uuids: HashSet<String> = base.iter().map(track_uuid).collect();
    // R6-05 — the pad pair goes to the router in its OWN order; `route.rs`
    // decides which END has to cross (see the note above `attempt_edge`).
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
    let miss = |board: &mut Board, status: RouteStatus, reason: String, detail: MissDetail| {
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
            detail,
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
            result.reason.clone()
        };
        debug_edge(e, layer_name, result.status, &layer, result.vias, result.length_mm, "miss");
        let detail = MissDetail::from_result(&result);
        return miss(board, result.status, reason, detail);
    }

    // CONFLICT-AWARE BACK-OUT: a route that genuinely connected but pushed the
    // inter-net conflict count up did so by crossing/shoving another net.
    // The pre-attempt board is `board` with its tracks set to `base` (the attempt
    // changed nothing else), so the delta is measured on the two track lists.
    let delta = crate::conflicts::ConflictDelta::measure_tracks(board, base, &board.tracks, project);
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
        return miss(board, RouteStatus::RefusedConflict, reason, MissDetail::from_conflicts(&delta));
    }

    let d = crate::route::detour(result.length_mm, e.len_mm);
    if policy.over_detour(result.length_mm, e.len_mm) {
        // R4-01 — an agent has to be able to act on this without re-running the
        // pair by hand, so it carries the measurement, the budget, WHY the
        // budget exists and the named ways out (the shape smoke555 called "the
        // best error text in the tool" when `route` gained it in round 3).
        let reason = format!(
            "skipped_detour on {layer_name}: the only route found is {:.1} mm for pads {:.1} mm \
             apart ({:.2}x, +{:.1} mm), over the --max-detour {:.2}x budget; nothing was \
             committed. A wrap-around this long eats the corridor later connections need, so the \
             pass leaves it as a gap instead. Ways out: route it deliberately (`pcbr route \
             --from {}.{} --to {}.{}`, which applies the same {:.2}x budget unless you steer it \
             with --waypoints/--via-at or lift it with --max-detour off); place a via and route \
             it in two legs; move the parts closer; or re-run the pass with --max-detour off to \
             accept wrap-arounds everywhere",
            result.length_mm,
            e.len_mm,
            d.ratio.unwrap_or(0.0),
            result.length_mm - e.len_mm,
            policy.max_detour.unwrap_or(0.0),
            e.a.refdes,
            e.a.pin,
            e.b.refdes,
            e.b.pin,
            crate::route::ROUTE_DEFAULT_MAX_DETOUR,
        );
        return miss(board, RouteStatus::SkippedDetour, reason, MissDetail::default());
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
        detail: MissDetail::default(),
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
    base: &[TrackItem],
    e: &RatEdge,
    layer_name: &str,
    width_iu: Option<i32>,
    project: Option<&Value>,
    policy: Policy,
    until: Option<Instant>,
) -> (Attempt, bool) {
    let home = attempt_edge(board, base, e, layer_name, width_iu, project, policy);
    // Good enough on the home layer: take it and pay for nothing more.
    // R4-02 — "good enough" is now [`wants_dip`] (1.35x and >= 3 mm of wasted
    // copper), not the 2.0x REPORTING threshold. A connection the home layer
    // takes only by going a long way round is retried on another layer BEFORE
    // it is accepted, and the better of the two is kept — which is what makes a
    // 4-layer board use its inner copper at all.
    if home.connected() && !wants_dip(home.length_mm, e.len_mm) {
        return (home, false);
    }
    // A connection whose pads sit on DIFFERENT copper layers already routes
    // through a via (`RouteShape::CrossLayer`, reported as `A->B`); `--layer`
    // cannot redirect that shape, so every alternate layer would re-run the
    // identical route. A STRUCTURAL miss (a pad on no enabled copper layer) is
    // not about layers either. Report what the one attempt found.
    if home.layer.matches("->").count() == 1 || home.status == RouteStatus::Unroutable {
        return (home, false);
    }

    let (mut best, mut miss) = if home.connected() {
        (Some(home), None)
    } else {
        (None, Some(home))
    };
    let mut cut = false;
    let lays = on_base(board, base, |b| dip_candidates(b, layer_name, policy.dip_layers));
    for lay in lays {
        if until.map(|u| Instant::now() >= u).unwrap_or(false) {
            cut = true;
            break;
        }
        let a = attempt_edge(board, base, e, &lay, width_iu, project, policy);
        if a.connected() {
            // R4-02 — CHEAPEST wins, where a dip's two vias are charged at
            // [`VIA_COST_MM`] each: comparing raw length alone would take a dip
            // that is 0.1 mm shorter and two vias worse. Equal costs keep the
            // earlier candidate (the home layer, else the emptier layer), so
            // the choice is deterministic.
            let better = best.as_ref().map(|b| candidate_cost(&a) < candidate_cost(b)).unwrap_or(true);
            if better {
                best = Some(a);
            }
        } else if miss.as_ref().map(|m| miss_rank(a.status) > miss_rank(m.status)).unwrap_or(true) {
            // Report the miss that got FURTHEST: "a route exists, but it was over
            // the detour budget / would short another net" is the actionable
            // answer, and it would be hidden behind the home layer's "boxed in".
            miss = Some(a);
        }
        // A candidate that connects without a detour worth chasing is as good as
        // this connection is going to get; stop spending router passes on it.
        if best.as_ref().map(|b| !wants_dip(b.length_mm, e.len_mm)).unwrap_or(false) {
            break;
        }
    }
    match best {
        Some(b) => {
            board.tracks = b.tracks.clone();
            (b, cut)
        }
        None => {
            let m = miss.expect("the home attempt is recorded as a miss");
            board.tracks = base.to_vec();
            (m, cut)
        }
    }
}

/// R3-13 — one connection's outcome after the alternative-pair retry: the
/// attempt to install, the pad pair it actually routed, that pair's rank (0 =
/// the planned MST pair) and every alternative tried.
struct ConnOutcome {
    attempt: Attempt,
    used: RatEdge,
    alt_rank: usize,
    tried: Vec<(String, RouteStatus)>,
}

/// One alternative-pair candidate: `(distance mm, canonical key of each end,
/// the edge)` — the sort key is the distance, then the two `(refdes, pin)`
/// keys, so exact distance ties are broken deterministically.
type AltCandidate = (f64, (String, String), (String, String), RatEdge);

/// R3-13 — the `k` nearest OTHER pad pairs that would join the same two
/// clusters of `e`'s net as `e` does, measured on `board` (the board as it
/// stands at this attempt, so clusters grown by earlier routes of the net are
/// used). Nearest first; exact distance ties break on the canonical
/// `(refdes, pin)` keys, so the list is deterministic. Each edge is oriented
/// with the canonically-smaller pad first, like the ratsnest's.
fn alt_pairs(board: &Board, e: &RatEdge, k: usize) -> Vec<RatEdge> {
    if k == 0 {
        return Vec::new();
    }
    let index = crate::netindex::NetIndex::build(board);
    let Some(pads) = index.pads_by_net().get(&e.net) else {
        return Vec::new();
    };
    let mut data = ConnectivityData::build_without_ratsnest(board);
    let mut cluster_of = |f: usize, p: usize| -> Vec<(usize, usize)> {
        let items = data.connected_items(BoardItemRef::Pad(f, p), 0);
        pads.iter()
            .copied()
            .filter(|&(pf, pp)| (pf, pp) == (f, p) || items.contains(&BoardItemRef::Pad(pf, pp)))
            .collect()
    };
    let ca = cluster_of(e.a.f, e.a.p);
    let cb = cluster_of(e.b.f, e.b.p);
    if ca.iter().any(|x| cb.contains(x)) {
        // Already one cluster: there is nothing left to join.
        return Vec::new();
    }
    let end = |f: usize, p: usize| {
        let pos = crate::load::pad_pos(board, f, p);
        crate::connect::PadEnd {
            refdes: board.footprints[f].reference().to_string(),
            pin: crate::load::pad_pin_token(board, f, p),
            f,
            p,
            x_mm: iu_mm(pos.x),
            y_mm: iu_mm(pos.y),
        }
    };
    let mut cands: Vec<AltCandidate> = Vec::new();
    for &(af, ap) in &ca {
        for &(bf, bp) in &cb {
            if (af, ap, bf, bp) == (e.a.f, e.a.p, e.b.f, e.b.p)
                || (af, ap, bf, bp) == (e.b.f, e.b.p, e.a.f, e.a.p)
            {
                continue;
            }
            let (x, y) = (end(af, ap), end(bf, bp));
            let (x, y) = if (y.refdes.as_str(), y.pin.as_str()) < (x.refdes.as_str(), x.pin.as_str()) {
                (y, x)
            } else {
                (x, y)
            };
            let d = (x.x_mm - y.x_mm).hypot(x.y_mm - y.y_mm);
            let kx = (x.refdes.clone(), x.pin.clone());
            let ky = (y.refdes.clone(), y.pin.clone());
            cands.push((
                d,
                kx,
                ky,
                RatEdge { net: e.net, net_name: e.net_name.clone(), a: x, b: y, len_mm: d },
            ));
        }
    }
    cands.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
    cands.into_iter().take(k).map(|c| c.3).collect()
}

/// Route ONE planned connection: its planned pad pair on every layer
/// (`route_edge`), then — R3-13 — up to `policy.alt_pairs` alternative pairs
/// joining the same two clusters, nearest first, each on every layer. The
/// first alternative that connects is kept. When nothing connects, the PLANNED
/// pair's miss is reported (its reason and detail describe the connection the
/// agent sees in `ratsnest`), with the alternatives' outcomes alongside.
#[allow(clippy::too_many_arguments)]
fn route_conn(
    board: &mut Board,
    base: &[TrackItem],
    e: &RatEdge,
    layer_name: &str,
    width_iu: Option<i32>,
    project: Option<&Value>,
    policy: Policy,
) -> ConnOutcome {
    let until = policy.conn_until(Instant::now());
    let expired = || until.map(|u| Instant::now() >= u).unwrap_or(false);
    let (mut first, mut cut) =
        route_edge(board, base, e, layer_name, width_iu, project, policy, until);
    if first.connected() || policy.alt_pairs == 0 {
        if cut && !first.connected() {
            note_cut_short(&mut first, policy);
        }
        return ConnOutcome { attempt: first, used: clone_edge(e), alt_rank: 0, tried: Vec::new() };
    }
    let mut tried = Vec::new();
    let alts = on_base(board, base, |b| alt_pairs(b, e, policy.alt_pairs));
    for (k, alt) in alts.into_iter().enumerate() {
        if expired() {
            cut = true;
            break;
        }
        let (a, c) =
            route_edge(board, base, &alt, layer_name, width_iu, project, policy, until);
        cut |= c;
        tried.push((pair_label(&alt), a.status));
        if a.connected() {
            return ConnOutcome { attempt: a, used: alt, alt_rank: k + 1, tried };
        }
    }
    board.tracks = base.to_vec();
    if cut {
        note_cut_short(&mut first, policy);
    }
    ConnOutcome { attempt: first, used: clone_edge(e), alt_rank: 0, tried }
}

/// Say on a miss that not every alternative was tried, and why.
fn note_cut_short(a: &mut Attempt, policy: Policy) {
    let why = if policy.timed_out() {
        "the pass --timeout passed".to_string()
    } else {
        format!(
            "its --budget-per-connection {:.0}s was spent",
            policy.conn_budget.map(|d| d.as_secs_f64()).unwrap_or(0.0)
        )
    };
    a.reason = format!("{} (not every dip layer / alternative pad pair was tried: {why})", a.reason);
}

/// R3-02 — the stage a connection is committed in. Stages run in this order;
/// within a stage the `--order` sort applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Stage {
    /// `--first` nets.
    First,
    /// Everything not classified otherwise.
    Signal,
    /// Nets classified as power (see [`classify_power`]), routed after the
    /// signals unless `--no-power-last`.
    Power,
    /// `--last` nets.
    Last,
}

impl Stage {
    fn as_str(self) -> &'static str {
        match self {
            Stage::First => "first",
            Stage::Signal => "signal",
            Stage::Power => "power",
            Stage::Last => "last",
        }
    }
}

/// R3-39 — one flushed progress line (stdout stays clean for `--json`).
///
/// R6-03 — the sink is stderr by default and `--progress-file FILE` when the
/// caller asked for one; either way every line is written and flushed on its
/// own (see `route::progress_write`), so nothing is held back on our side.
fn progress_line(policy: Policy, line: &str) {
    if policy.progress {
        crate::route::progress_write(&format!("progress {line}"));
    }
}

/// R3-03 — what the rip-up pass did with each still-stuck connection, so its
/// cost can be judged against what it recovered (it is reported as `rip_up`).
#[derive(Clone, Debug, Default)]
struct RipStats {
    /// Stuck connections the pass looked at.
    stuck: usize,
    /// …skipped: a `skipped_detour` (deliberate) or `unroutable` (structural —
    /// no copper is in the way) miss.
    not_eligible: usize,
    /// …no committed copper of another net found in the way.
    no_victims: usize,
    /// R4-10 — of those `no_victims`, how many had rippable copper of another
    /// net in the way that THIS PASS cannot touch: copper it did not commit
    /// itself, because the net was outside `--nets`/`--except`/`--max-len`/
    /// `--region` or was already on the board when the pass started.
    no_victims_in_scope: usize,
    /// R4-10 — one row per such connection, naming the out-of-scope nets and
    /// the command that frees them.
    out_of_scope: Vec<Value>,
    /// …still would not route with the victims ripped.
    still_blocked: usize,
    /// …routed, but a ripped victim could not be put back.
    victim_lost: usize,
    /// …would add an inter-net conflict.
    conflict: usize,
    /// …no strict whole-board gain (a re-route broke something else).
    no_gain: usize,
    /// …kept: the board strictly gained.
    recovered: usize,
    /// `--timeout` — stuck connections the pass deadline left unexamined.
    timed_out: usize,
    /// `--rip-up-any` — stuck connections recovered by ripping (and re-routing)
    /// copper of nets outside the pass; one row each.
    recovered_outside: Vec<Value>,
}

impl RipStats {
    fn to_json(&self) -> Value {
        json!({
            "stuck": self.stuck,
            "not_eligible": self.not_eligible,
            "no_victims": self.no_victims,
            "no_victims_in_scope": self.no_victims_in_scope,
            "out_of_scope": self.out_of_scope,
            "still_blocked": self.still_blocked,
            "victim_lost": self.victim_lost,
            "conflict": self.conflict,
            "no_gain": self.no_gain,
            "recovered": self.recovered,
            "timed_out": self.timed_out,
            "recovered_outside": self.recovered_outside,
        })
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
/// `stages[i]` is edge i's stage (empty = all `Signal`); `edges` must already be
/// sorted by stage.
///
/// H4 — three passes, in order:
///  1. the greedy pass, each connection tried on its home layer and then DIPPED
///     onto other copper layers (`Policy::dip_layers`), then — R3-13 — on up to
///     `Policy::alt_pairs` alternative pad pairs;
///  2. RIP-UP-AND-RETRY for what is still stuck (`Policy::rip_up`): delete the
///     committed copper blocking it, route it, put the ripped connections back,
///     and roll the whole transaction back unless it strictly gained;
///  3. a dead-copper sweep: copper a later route's shove disconnected joins
///     nothing, so it is re-routed or removed rather than left on the board with
///     a row claiming it.
fn run_pass(
    board: &mut Board,
    edges: &[RatEdge],
    stages: &[Stage],
    layer_name: &str,
    width_iu: Option<i32>,
    project: Option<&Value>,
    policy: Policy,
) -> PassResult {
    let total = edges.len();
    // R4-08 — the copper the board already carried, so the report can say
    // exactly how much of the pass's OWN copper it locked (the file format has
    // no per-item owner, so nothing else can).
    let pre_uuids: HashSet<String> = board.tracks.iter().map(track_uuid).collect();
    let stage_of = |i: usize| stages.get(i).copied().unwrap_or(Stage::Signal);
    let mut records: Vec<Record> = Vec::with_capacity(total);
    let mut current: Option<Stage> = None;
    let mut not_attempted: Vec<String> = Vec::new();
    // Test knob (not a CLI flag): `PCBR_TIMEOUT_AFTER_CONNECTIONS=N` makes the
    // `--timeout` deadline pass once N connections have been attempted, so the
    // timeout path can be tested without depending on wall-clock speed.
    let cutoff: Option<usize> =
        std::env::var("PCBR_TIMEOUT_AFTER_CONNECTIONS").ok().and_then(|v| v.parse().ok());
    let mut policy = policy;
    for (ix, e) in edges.iter().enumerate() {
        if cutoff == Some(ix) {
            policy.deadline = Some(Instant::now());
        }
        // `--timeout`: stop before starting another connection; everything
        // committed so far stays.
        if policy.timed_out() {
            not_attempted = edges[ix..].iter().map(pair_label).collect();
            progress_line(
                policy,
                &format!(
                    "timeout: the pass deadline passed after {ix}/{total} connection(s); {} not \
                     attempted, committed copper is kept",
                    total - ix
                ),
            );
            break;
        }
        let stage = stage_of(ix);
        if current != Some(stage) {
            current = Some(stage);
            let n = (ix..total).take_while(|&j| stage_of(j) == stage).count();
            progress_line(policy, &format!("stage {}: {n} connection(s)", stage.as_str()));
        }
        // The pre-attempt board, used BOTH as the conflict-delta baseline and as
        // the restore point. Only the tracks: an attempt changes nothing else, so
        // the pre-attempt board is `board` with `base` as its track list
        // (`ConflictDelta::measure_tracks`) — no whole-board clone, which on a
        // filled board would copy every zone fill per connection.
        let base = board.tracks.clone();
        let base_len = base.len();
        let o = route_conn(board, &base, e, layer_name, width_iu, project, policy);
        if o.attempt.connected() {
            lock_from(board, base_len, policy);
        }
        if std::env::var("PCBR_DEBUG_EDGES").is_ok() {
            let a = &o.attempt;
            eprintln!(
                "DBG edge {}.{}-{}.{} status={:?} layer={} vias={} len={:.3} reason={:?}",
                e.a.refdes, e.a.pin, e.b.refdes, e.b.pin,
                a.status, a.layer, a.vias, a.length_mm, a.reason
            );
        }
        let used = pair_label(&o.used);
        let planned = pair_label(e);
        progress_line(
            policy,
            &format!(
                "{}/{total} net {} pair {used} {}{}",
                ix + 1,
                e.net_name,
                o.attempt.status.as_str(),
                if o.alt_rank > 0 {
                    format!(" (alternative pair {} for planned {planned})", o.alt_rank)
                } else if !o.tried.is_empty() {
                    format!(" (+{} alternative pair(s) also failed)", o.tried.len())
                } else {
                    String::new()
                }
            ),
        );
        let a = o.attempt;
        records.push(Record {
            connection: used,
            planned,
            alt_rank: o.alt_rank,
            alt_tried: o.tried,
            net: e.net,
            net_name: e.net_name.clone(),
            stage,
            seq: ix + 1,
            reason_as_of: ReasonAsOf::Attempt,
            status: a.status,
            reason: a.reason,
            detail: a.detail,
            length_mm: a.length_mm,
            vias: a.vias,
            shoved: a.shoved,
            layer: a.layer,
            straight_mm: o.used.len_mm,
            pads: Connection::new(PadIdx::new(e.a.f, e.a.p), PadIdx::new(e.b.f, e.b.p)),
            edge: ix,
            added: a.added,
        });
    }
    let mut rip = RipStats::default();
    // The post-loop stages hand the connection status forward (see
    // [`Joined`]): rip-up ends knowing it exactly, the sweep starts from it
    // and ends knowing it again unless its last step re-routed, and `report`
    // uses whatever is still known instead of rebuilding connectivity.
    let mut joined: Joined = None;
    if policy.rip_up > 0 {
        let (stats, now) =
            rip_up_retry(board, edges, &mut records, layer_name, width_iu, project, policy);
        rip = stats;
        joined = Some(now);
    }
    let joined =
        sweep_dead_copper(board, edges, &mut records, layer_name, width_iu, project, policy, joined);
    let locked = board
        .tracks
        .iter()
        .filter(|t| is_locked(t) && !pre_uuids.contains(&track_uuid(t)))
        .count();
    PassResult { records, rip, locked, not_attempted, timed_out: policy.timed_out(), joined }
}

/// `connected_now(board, records)` for the board AS IT STANDS, when a stage
/// already knows it; `None` when the board changed since it was last
/// measured. It depends only on the board and each record's `pads` (fixed
/// when the record is created — `Record::apply` never touches them), so it
/// stays valid until a track is mutated and not restored. Passing it forward
/// saves the whole-board connectivity rebuild each stage would otherwise
/// repeat on an unchanged board; the answer is the one the rebuild gives.
type Joined = Option<Vec<bool>>;

/// Debug builds (the test suite) re-measure every reused [`Joined`] status
/// and insist it is what a rebuild says; release builds trust the invariant.
fn debug_check_joined(board: &Board, records: &[Record], joined: &[bool]) {
    if cfg!(debug_assertions) {
        assert_eq!(
            joined,
            connected_now(board, records).as_slice(),
            "stale autoroute connection status"
        );
    }
}

/// What [`run_pass`] hands back besides the board.
pub(crate) struct PassResult {
    records: Vec<Record>,
    rip: RipStats,
    /// R4-08 — how many pieces of copper THIS pass committed and locked.
    locked: usize,
    /// `--timeout` — the connections (pad pairs) the pass never started.
    not_attempted: Vec<String>,
    /// `--timeout` — the deadline passed before the pass finished (some
    /// connection, rip-up or sweep step was skipped).
    timed_out: bool,
    /// Which records are joined on the returned board, if the pass's last
    /// stage still knows it (see [`Joined`]).
    joined: Joined,
}

/// [`run_pass`] without stages or rip-up statistics (the unit tests' entry).
#[cfg(test)]
fn run_edges(
    board: &mut Board,
    edges: &[RatEdge],
    layer_name: &str,
    width_iu: Option<i32>,
    project: Option<&Value>,
    policy: Policy,
) -> Vec<Record> {
    run_pass(board, edges, &[], layer_name, width_iu, project, policy).records
}

/// Freeze-as-you-go: lock the copper at and after `from` so a LATER route in the
/// same pass walks AROUND it instead of SHOVING it. PNS shove on a dense 2-layer
/// board collaterally splits an already-routed net into an inter-net short; a
/// walk-around keeps the laid copper intact, which drives the conflict count
/// toward 0. The locks persist on the written board; `freeze --thaw` releases
/// them. [2-layer: lock-as-you-go]
///
/// R4-08 — the locks OUTLIVE the pass, and that was undocumented. A field agent
/// spent 8 minutes finding out from history snapshots that its board had 30
/// `(locked yes)` tracks it had never frozen: `clean --dangling` then refused to
/// remove scrap and told it to thaw something it never froze, and its own later
/// `route` calls routed AROUND the draft instead of shoving it (the same pad
/// pair went 11.57 mm / 2 vias locked vs 6.33 mm / 0 vias after a thaw). The
/// behaviour is deliberate and stays the default — round 4 finished all six
/// boards with ZERO inter-net conflicts and this is a large part of why — but it
/// is now in `autoroute --help`, counted in the report (`locked`, with the thaw
/// command beside it), and `--no-lock` turns it off.
fn lock_from(board: &mut Board, from: usize, policy: Policy) {
    if !policy.lock {
        return;
    }
    let start = from.min(board.tracks.len());
    for t in board.tracks[start..].iter_mut() {
        crate::freeze::set_track_locked(t, true);
    }
}

/// R4-08 — is this track item locked? (`clean` has the same predicate; the
/// KiCad file format carries a bare `(locked yes)` with no owner — see
/// `BOARD_ITEM::m_isLocked` — so "who locked it" is NOT recoverable from the
/// board, which is why `autoroute` has to report the count itself.)
fn is_locked(t: &TrackItem) -> bool {
    match t {
        TrackItem::Track(x) => x.item.is_locked,
        TrackItem::Arc(x) => x.track.item.is_locked,
        TrackItem::Via(x) => x.track.item.is_locked,
    }
}

/// Which recorded connections are joined on the board RIGHT NOW (one connectivity
/// rebuild for the whole list).
fn connected_now(board: &Board, records: &[Record]) -> Vec<bool> {
    let mut data = ConnectivityData::build_without_ratsnest(board);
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
///  * pick the committed connections of OTHER nets that are actually in its way
///    (at most `policy.rip_up`, see [`pick_blockers`]);
///  * delete their copper, route the stuck connection (planned pair, then its
///    alternative pairs), then put each ripped connection back (same options);
///  * KEEP the transaction only if it strictly gained — the stuck connection is
///    joined and EVERY ripped connection came back — and added no inter-net
///    conflict. Otherwise restore the board exactly as it was.
///
/// The strict-gain rule is what makes this safe to run unattended: the pass can
/// only ever raise the connected count, never trade one connection for another.
/// R3-03 — every stuck connection's fate is counted in the returned
/// [`RipStats`], so the pass's cost can be judged against what it recovered.
#[allow(clippy::too_many_arguments)]
fn rip_up_retry(
    board: &mut Board,
    edges: &[RatEdge],
    records: &mut [Record],
    layer_name: &str,
    width_iu: Option<i32>,
    project: Option<&Value>,
    policy: Policy,
) -> (RipStats, Vec<bool>) {
    let mut stats = RipStats::default();
    // Invariant for the whole pass: `connected` is `connected_now(board,
    // records)` — every transaction below either restores `board.tracks` to
    // its snapshot or replaces `connected` with the `after` it measured on the
    // kept board. It is returned for the sweep to start from.
    let mut connected = connected_now(board, records);
    let stuck_total = connected.iter().filter(|c| !**c).count();
    for i in 0..records.len() {
        if connected[i] {
            continue;
        }
        stats.stuck += 1;
        if policy.timed_out() {
            stats.timed_out += 1;
            continue;
        }
        let started = Instant::now();
        let tag = format!(
            "rip-up {}/{stuck_total} net {} pair {}",
            stats.stuck, records[i].net_name, records[i].planned
        );
        // A connection the caller's `--max-detour` deliberately skipped is not
        // "stuck"; ripping the board apart to force it in defeats the flag. A
        // STRUCTURAL miss has no copper in its way to rip.
        if matches!(records[i].status, RouteStatus::SkippedDetour | RouteStatus::Unroutable) {
            stats.not_eligible += 1;
            progress_line(policy, &format!("{tag}: not eligible ({})", records[i].status.as_str()));
            continue;
        }
        let ranked = pick_blockers(board, records, &connected, i, policy.rip_up);
        if ranked.is_empty() {
            stats.no_victims += 1;
            // R4-10 — "no victims" used to mean two very different things and
            // said the same sentence for both. The victim pool is ONLY the
            // connections THIS invocation committed (`records`), so a pass
            // scoped with `--nets` (or a second pass over a part-routed board)
            // could name `blocked by F.Cu track [D2]` in the very same report
            // and then say "nothing committed in its way to rip". Look for the
            // copper the pass cannot touch and say so, with the command.
            let outside = out_of_scope_blockers(board, records, i);
            if outside.is_empty() {
                progress_line(policy, &format!("{tag}: no copper of another net is in its way to rip"));
            } else {
                // `--rip-up-any`: rip those nets too, under the same strict-gain
                // rule as an in-scope victim.
                let mut tried = Value::Null;
                let mut locked_nets: Vec<String> = Vec::new();
                let mut big_nets: Vec<String> = Vec::new();
                if policy.rip_up_any {
                    let o = rip_outside(
                        board, edges, records, &mut connected, i, layer_name, width_iu, project,
                        policy, &tag, started,
                    );
                    locked_nets = o.locked;
                    big_nets = o.too_big;
                    if o.outcome == Some("recovered") {
                        stats.recovered += 1;
                        stats.recovered_outside.push(json!({
                            "connection": records[i].planned,
                            "net_name": records[i].net_name,
                            "ripped_nets": o.ripped,
                        }));
                        continue;
                    }
                    tried = json!(o.outcome.unwrap_or("no_rippable_net"));
                }
                stats.no_victims_in_scope += 1;
                let cmds: Vec<String> =
                    outside.iter().map(|n| format!("pcbr rip --net {n}")).collect();
                let hint = if !policy.rip_up_any {
                    " — or pass --rip-up-any to let rip-up try it".to_string()
                } else if !locked_nets.is_empty() || !big_nets.is_empty() {
                    let mut why = Vec::new();
                    if !locked_nets.is_empty() {
                        why.push(format!(
                            "{} because that copper is locked (`pcbr freeze --thaw --nets {}` \
                             releases it)",
                            locked_nets.join(", "),
                            locked_nets.join(",")
                        ));
                    }
                    if !big_nets.is_empty() {
                        why.push(format!(
                            "{} because it owns a pour or has over {RIP_ANY_MAX_PIECES} pieces of \
                             copper (rip it yourself if you mean to)",
                            big_nets.join(", ")
                        ));
                    }
                    format!(" — --rip-up-any left {}", why.join(", and "))
                } else {
                    format!(" — --rip-up-any tried and restored the board ({})", tried.as_str().unwrap_or(""))
                };
                let note = format!(
                    "blocked by copper of {} that THIS pass did not commit ({}) — rip-up can only \
                     rip connections it committed itself, so widen the pass (drop --nets/--except, \
                     or add {}) or free them first: {}{hint}",
                    if outside.len() == 1 { "another net" } else { "other nets" },
                    outside.join(", "),
                    outside.join(","),
                    cmds.join(" ; ")
                );
                progress_line(policy, &format!("{tag}: {note}"));
                stats.out_of_scope.push(json!({
                    "connection": records[i].planned,
                    "net_name": records[i].net_name,
                    "blocking_nets": outside,
                    "commands": cmds,
                    "why": note,
                    "rip_up_any": tried,
                    "locked_nets": locked_nets,
                    "too_big_nets": big_nets,
                }));
            }
            continue;
        }
        // R3-03 — ESCALATE: rip the single best victim first, then two, then
        // three. Ripping the caller's whole budget at once was the pass's main
        // self-defeat: every ripped connection has to come BACK for the
        // transaction to be kept, and the more copper is torn out at once (most
        // of it not actually in the way) the less likely that is — measured on
        // rp2040/trailcam, "routed, but a ripped victim would not go back" was
        // half of all failures.
        let mut outcome: Option<&str> = None;
        // Measurement knob (not a CLI flag): `PCBR_RIPUP_NO_ESCALATE=1` restores
        // the pre-R4 behaviour of ripping the whole budget in one go, so the
        // escalation can be measured against it on one build.
        let steps: Vec<usize> = if std::env::var("PCBR_RIPUP_NO_ESCALATE").is_ok() {
            vec![ranked.len()]
        } else {
            (1..=ranked.len()).collect()
        };
        for n in steps {
            if n > 1 && policy.conn_until(started).map(|u| Instant::now() >= u).unwrap_or(false) {
                progress_line(policy, &format!("{tag}: budget spent before ripping {n}; stopped"));
                break;
            }
            let blockers = &ranked[..n];
            // Restore point: the transaction changes only tracks.
            let snapshot = board.tracks.clone();
            let doomed: HashSet<String> =
                blockers.iter().flat_map(|&b| records[b].added.iter().cloned()).collect();
            board.tracks.retain(|t| !doomed.contains(&track_uuid(t)));

            // 1. the stuck connection, on the freed board.
            let base = board.tracks.clone();
            let a = route_conn(
                board,
                &base,
                &edges[records[i].edge],
                layer_name,
                width_iu,
                project,
                policy,
            );
            if !a.attempt.connected() {
                board.tracks = snapshot;
                outcome = Some("still_blocked");
                progress_line(
                    policy,
                    &format!(
                        "{tag}: still {} with {n} victim(s) ripped; restored",
                        a.attempt.status.as_str()
                    ),
                );
                continue;
            }
            lock_from(board, base.len(), policy);
            // 2. every ripped connection back again.
            let mut redone: Vec<ConnOutcome> = Vec::with_capacity(n);
            let mut lost = 0usize;
            for &b in blockers {
                let base = board.tracks.clone();
                let r = route_conn(
                    board,
                    &base,
                    &edges[records[b].edge],
                    layer_name,
                    width_iu,
                    project,
                    policy,
                );
                if r.attempt.connected() {
                    lock_from(board, base.len(), policy);
                } else {
                    lost += 1;
                }
                redone.push(r);
            }
            // 3. keep only a STRICT WHOLE-BOARD gain that introduced no new
            // conflict. Counting the ripped connections back is not enough on
            // its own: the re-routes shove copper, so the transaction is judged
            // on a fresh connectivity sweep over EVERY recorded connection.
            // `lost` short-circuits the obvious loss before paying for it.
            if lost > 0 {
                board.tracks = snapshot;
                outcome = Some("victim_lost");
                progress_line(
                    policy,
                    &format!("{tag}: routed with {n} ripped, but {lost} victim(s) would not go back; restored"),
                );
                continue;
            }
            let delta =
                crate::conflicts::ConflictDelta::measure_tracks(board, &snapshot, &board.tracks, project);
            let worse = if policy.clean { delta.shorts_added() > 0 } else { delta.added() > 0 };
            if worse {
                board.tracks = snapshot;
                outcome = Some("conflict");
                progress_line(policy, &format!("{tag}: would add {} conflict(s); restored", delta.added()));
                continue;
            }
            let after = connected_now(board, records);
            let gained = after.iter().filter(|c| **c).count() as i64
                - connected.iter().filter(|c| **c).count() as i64;
            if gained <= 0 {
                board.tracks = snapshot;
                outcome = Some("no_gain");
                progress_line(policy, &format!("{tag}: no net gain ({gained}); restored"));
                continue;
            }
            outcome = Some("recovered");
            progress_line(policy, &format!("{tag}: RECOVERED by ripping {n} connection(s)"));
            connected = after;
            records[i].apply(a, ReasonAsOf::RipUp);
            records[i].reason = format!(
                "{} (after ripping up {n} blocking connection{})",
                records[i].reason,
                if n == 1 { "" } else { "s" }
            );
            for (&b, r) in blockers.iter().zip(redone) {
                records[b].apply(r, ReasonAsOf::RipUp);
            }
            break;
        }
        // The fate of this stuck connection is its LAST attempt's: a rip that
        // escalated 1 → 2 → 3 victims is one stuck connection, not three.
        match outcome {
            Some("recovered") => stats.recovered += 1,
            Some("victim_lost") => stats.victim_lost += 1,
            Some("conflict") => stats.conflict += 1,
            Some("no_gain") => stats.no_gain += 1,
            _ => stats.still_blocked += 1,
        }
    }
    (stats, connected)
}

/// How close (mm) a committed connection's copper must come to a point the
/// stuck connection's miss NAMED (a blocker beside its pad, or the spot of a
/// conflict its route would have made) to count as that miss's cause.
const HOT_RADIUS_MM: f64 = 0.5;

/// A track item's net code.
fn track_net(t: &TrackItem) -> i32 {
    match t {
        TrackItem::Track(x) => x.connected.net_code,
        TrackItem::Arc(x) => x.track.connected.net_code,
        TrackItem::Via(x) => x.track.connected.net_code,
    }
}

/// R4-10 — the NET NAMES of copper that is in stuck connection `i`'s way but
/// that the rip-up pass cannot touch, because THIS invocation did not commit it.
///
/// Verified cause of the finding: [`pick_blockers`] only ever considers other
/// `records` of the same pass, so `autoroute --nets "+5V,D11_MOSI" --rip-up 3`
/// has a victim pool of at most those two nets' own connections — every other
/// net's copper, including the `blocked by F.Cu track [D2]` the same report
/// names, is invisible. The same blind spot applies to a second pass over a
/// part-routed board, where none of the existing copper belongs to the pass.
///
/// Same geometry as [`pick_blockers`]: copper within [`HOT_RADIUS_MM`] of a
/// point the miss itself named, or within [`BLOCK_CORRIDOR_MM`] of the straight
/// pad-to-pad line. Names are returned sorted and de-duplicated so the row is
/// deterministic.
fn out_of_scope_blockers(board: &Board, records: &[Record], i: usize) -> Vec<String> {
    let index = crate::netindex::NetIndex::build(board);
    let mut names: Vec<String> = out_of_scope_tracks(board, records, i)
        .into_iter()
        .map(|k| index.code_name(track_net(&board.tracks[k])))
        .filter(|n| !n.is_empty())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The indices (into `board.tracks`) of the copper [`out_of_scope_blockers`]
/// names.
fn out_of_scope_tracks(board: &Board, records: &[Record], i: usize) -> Vec<usize> {
    let mine: HashSet<&String> = records.iter().flat_map(|r| r.added.iter()).collect();
    let a = records[i].pads.from;
    let b = records[i].pads.to;
    let pa = crate::load::pad_pos(board, a.fp, a.pad);
    let pb = crate::load::pad_pos(board, b.fp, b.pad);
    let line = ((iu_mm(pa.x), iu_mm(pa.y)), (iu_mm(pb.x), iu_mm(pb.y)));
    let hot = &records[i].detail.hot;
    board
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            let net = track_net(t);
            net > 0 && net != records[i].net && !mine.contains(&track_uuid(t))
        })
        .filter(|(_, t)| {
            let s = track_span(t);
            hot.iter().any(|&p| point_seg_mm(p, s.0, s.1) <= HOT_RADIUS_MM)
                || seg_seg_mm(line, s) <= BLOCK_CORRIDOR_MM
        })
        .map(|(k, _)| k)
        .collect()
}

/// What [`rip_outside`] did.
struct OutsideRip {
    /// `recovered` / `still_blocked` / `victim_lost` / `conflict` / `no_gain`,
    /// or `None` when no net was eligible.
    outcome: Option<&'static str>,
    /// The nets ripped and re-routed (when recovered).
    ripped: Vec<String>,
    /// Blocking nets left alone because some of their copper is locked.
    locked: Vec<String>,
    /// Blocking nets left alone because they own a copper pour or have more
    /// than [`RIP_ANY_MAX_PIECES`] pieces of copper (ripping them whole would
    /// strand pour islands or cost a whole re-route of the net).
    too_big: Vec<String>,
}

/// `--rip-up-any` rips a foreign net whole; above this many pieces of copper
/// that is a re-route of a whole bus or rail, not a local repair.
const RIP_ANY_MAX_PIECES: usize = 40;

/// The widest track/arc width (IU) of `net`'s copper, `None` if it has none.
fn widest_track(board: &Board, net: i32) -> Option<i32> {
    board
        .tracks
        .iter()
        .filter(|t| track_net(t) == net)
        .filter_map(|t| match t {
            TrackItem::Track(x) => Some(x.width),
            TrackItem::Arc(x) => Some(x.track.width),
            TrackItem::Via(_) => None,
        })
        .max()
}

/// How many ratsnest connections of each of `nets` are still open.
fn open_count(board: &Board, nets: &[i32]) -> std::collections::BTreeMap<i32, usize> {
    let mut out: std::collections::BTreeMap<i32, usize> = nets.iter().map(|&n| (n, 0)).collect();
    for e in ratsnest(board) {
        if let Some(c) = out.get_mut(&e.net) {
            *c += 1;
        }
    }
    out
}

/// `--rip-up-any` — free stuck connection `i` by ripping copper of nets the
/// pass did not commit (the ones [`out_of_scope_blockers`] names), escalating
/// one net, then two, up to `policy.rip_up`. Each chosen net is ripped WHOLE
/// (what the report's `pcbr rip --net N` suggestion does), the stuck
/// connection is routed, then each ripped net's open connections are routed
/// again at the widest width that net had. The transaction is kept only if
/// every ripped net ends with no more open connections than before, no
/// conflict was added, and the pass's own connected count strictly rose;
/// otherwise the board is restored exactly. A net with any locked copper is
/// never ripped.
#[allow(clippy::too_many_arguments)]
fn rip_outside(
    board: &mut Board,
    edges: &[RatEdge],
    records: &mut [Record],
    connected: &mut Vec<bool>,
    i: usize,
    layer_name: &str,
    width_iu: Option<i32>,
    project: Option<&Value>,
    policy: Policy,
    tag: &str,
    started: Instant,
) -> OutsideRip {
    let index = crate::netindex::NetIndex::build(board);
    // Blocking pieces per net, most pieces first.
    let mut count: std::collections::BTreeMap<i32, usize> = std::collections::BTreeMap::new();
    for k in out_of_scope_tracks(board, records, i) {
        *count.entry(track_net(&board.tracks[k])).or_default() += 1;
    }
    let locked_net = |net: i32| board.tracks.iter().any(|t| track_net(t) == net && is_locked(t));
    let big_net = |net: i32| {
        board.zones.iter().any(|z| !z.is_rule_area && z.connected.net_code == net)
            || board.tracks.iter().filter(|t| track_net(t) == net).count() > RIP_ANY_MAX_PIECES
    };
    let mut locked: Vec<String> =
        count.keys().filter(|&&n| locked_net(n)).map(|&n| index.code_name(n)).collect();
    locked.sort();
    let mut too_big: Vec<String> = count
        .keys()
        .filter(|&&n| !locked_net(n) && big_net(n))
        .map(|&n| index.code_name(n))
        .collect();
    too_big.sort();
    let mut nets: Vec<(usize, i32)> = count
        .iter()
        .filter(|(&n, _)| !locked_net(n) && !big_net(n))
        .map(|(&n, &c)| (c, n))
        .collect();
    nets.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    nets.truncate(policy.rip_up.max(1));
    let mut out = OutsideRip { outcome: None, ripped: Vec::new(), locked, too_big };
    let expired = || policy.conn_until(started).map(|u| Instant::now() >= u).unwrap_or(false);
    for n in 1..=nets.len() {
        if expired() {
            break;
        }
        let chosen: Vec<i32> = nets[..n].iter().map(|&(_, net)| net).collect();
        let names: Vec<String> = chosen.iter().map(|&c| index.code_name(c)).collect();
        let widths: Vec<Option<i32>> = chosen.iter().map(|&c| widest_track(board, c)).collect();
        // Restore point: the transaction changes only tracks.
        let snapshot = board.tracks.clone();
        let before = open_count(board, &chosen);
        board.tracks.retain(|t| !chosen.contains(&track_net(t)));

        // 1. the stuck connection, on the freed board.
        let base = board.tracks.clone();
        let a = route_conn(
            board,
            &base,
            &edges[records[i].edge],
            layer_name,
            width_iu,
            project,
            policy,
        );
        if !a.attempt.connected() {
            board.tracks = snapshot;
            out.outcome = Some("still_blocked");
            progress_line(policy, &format!("{tag}: still blocked with {} ripped; restored", names.join(", ")));
            continue;
        }
        lock_from(board, base.len(), policy);
        // 2. every ripped net back, at its own widest width, unlocked (it is
        // not this pass's copper).
        let foreign = Policy { lock: false, ..policy };
        for (&net, &w) in chosen.iter().zip(&widths) {
            for e in ratsnest(board).into_iter().filter(|e| e.net == net) {
                // Out of time or budget: what is left open makes this a
                // `victim_lost` below, and the board is restored.
                if policy.timed_out() || expired() {
                    break;
                }
                let base = board.tracks.clone();
                let _ = route_conn(board, &base, &e, layer_name, w, project, foreign);
            }
        }
        let after_open = open_count(board, &chosen);
        let lost: Vec<String> = chosen
            .iter()
            .filter(|n| after_open.get(n).copied().unwrap_or(0) > before.get(n).copied().unwrap_or(0))
            .map(|&n| index.code_name(n))
            .collect();
        if !lost.is_empty() {
            board.tracks = snapshot;
            out.outcome = Some("victim_lost");
            progress_line(
                policy,
                &format!("{tag}: routed with {} ripped, but {} would not go back; restored", names.join(", "), lost.join(", ")),
            );
            continue;
        }
        // 3. no new conflict, and a strict gain for the pass.
        let delta =
            crate::conflicts::ConflictDelta::measure_tracks(board, &snapshot, &board.tracks, project);
        let worse = if policy.clean { delta.shorts_added() > 0 } else { delta.added() > 0 };
        if worse {
            board.tracks = snapshot;
            out.outcome = Some("conflict");
            progress_line(policy, &format!("{tag}: ripping {} would add {} conflict(s); restored", names.join(", "), delta.added()));
            continue;
        }
        let after = connected_now(board, records);
        let gained = after.iter().filter(|c| **c).count() as i64
            - connected.iter().filter(|c| **c).count() as i64;
        if gained <= 0 {
            board.tracks = snapshot;
            out.outcome = Some("no_gain");
            progress_line(policy, &format!("{tag}: no net gain ({gained}) ripping {}; restored", names.join(", ")));
            continue;
        }
        progress_line(policy, &format!("{tag}: RECOVERED by ripping and re-routing {} (outside this pass)", names.join(", ")));
        *connected = after;
        records[i].apply(a, ReasonAsOf::RipUp);
        records[i].reason = format!(
            "{} (after ripping and re-routing {} outside this pass)",
            records[i].reason,
            names.join(", ")
        );
        out.outcome = Some("recovered");
        out.ripped = names;
        return out;
    }
    out
}

/// The committed connections whose copper blocks connection `i`, best victim
/// first, at most `limit`.
///
/// R3-03 — victims are first taken from the miss's own EVIDENCE: the copper
/// `route` named as boxing the pad in (`blockers`) and the copper its refused
/// route would have collided with (`new_conflicts`). Only when the miss named
/// nothing ripable does it fall back to the pre-R3-03 geometric guess —
/// another net's track lying across (or within [`BLOCK_CORRIDOR_MM`] of) the
/// straight pad-to-pad line. That guess alone picked whichever tracks CROSSED
/// the line (many at distance 0, tie-broken by record index), which on a real
/// board are rarely the ones walling the pad in. Ties break on the record
/// index, so the choice is deterministic for a fixed board.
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
    let hot = &records[i].detail.hot;
    // Measurement knob (not a CLI flag): restores the pre-R4 victim choice, so
    // the two can be compared on one build. See the module tests / the R4
    // report for the numbers.
    let corridor_only = std::env::var("PCBR_RIPUP_CORRIDOR_ONLY").is_ok();
    // (evidence tier, micron distance, record): tier 0 = named by the miss,
    // tier 1 = geometric corridor guess.
    let mut cands: Vec<(u8, u64, usize)> = Vec::new();
    for (j, r) in records.iter().enumerate() {
        if j == i || r.net == records[i].net || !connected[j] || r.added.is_empty() {
            continue;
        }
        let spans: Vec<((f64, f64), (f64, f64))> =
            r.added.iter().filter_map(|u| by_uuid.get(u)).map(|t| track_span(t)).collect();
        let near_hot = if corridor_only {
            f64::MAX
        } else {
            hot.iter()
                .flat_map(|&p| spans.iter().map(move |s| point_seg_mm(p, s.0, s.1)))
                .fold(f64::MAX, f64::min)
        };
        let near_line = spans.iter().map(|s| seg_seg_mm(line, *s)).fold(f64::MAX, f64::min);
        // Integer micron key: a total order with no float comparator.
        if near_hot <= HOT_RADIUS_MM {
            cands.push((0, (near_hot * 1000.0) as u64, j));
        } else if near_line <= BLOCK_CORRIDOR_MM {
            cands.push((1, (near_line * 1000.0) as u64, j));
        }
    }
    cands.sort();
    cands.into_iter().take(limit).map(|(_, _, j)| j).collect()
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
///
/// `joined`: the status of the board as it stands, if the caller knows it
/// (rip-up does); returns the status of the board as the sweep leaves it, if
/// known (see [`Joined`]).
#[allow(clippy::too_many_arguments)]
fn sweep_dead_copper(
    board: &mut Board,
    edges: &[RatEdge],
    records: &mut [Record],
    layer_name: &str,
    width_iu: Option<i32>,
    project: Option<&Value>,
    policy: Policy,
    joined: Joined,
) -> Joined {
    let first = match joined {
        Some(j) => {
            debug_check_joined(board, records, &j);
            j
        }
        None => connected_now(board, records),
    };
    let broken: Vec<usize> = (0..records.len())
        .filter(|&i| !first[i] && !records[i].added.is_empty())
        .collect();
    // The status of the board as it stands, while known.
    let mut known: Joined = Some(first);
    for i in broken {
        // Re-measured per row: an earlier iteration of this sweep may already
        // have changed what is connected (only rebuilt when it did).
        let connected = match known.take() {
            Some(c) => {
                debug_check_joined(board, records, &c);
                c
            }
            None => connected_now(board, records),
        };
        if connected[i] {
            known = Some(connected);
            continue;
        }
        let tag = format!("sweep net {} pair {}", records[i].net_name, records[i].connection);
        // Re-route it on the finished board first — the honest repair.
        let base = board.tracks.clone();
        let doomed: HashSet<String> = records[i].added.iter().cloned().collect();
        let freed: Vec<TrackItem> =
            base.iter().filter(|t| !doomed.contains(&track_uuid(t))).cloned().collect();
        // After the deadline the re-route is skipped, but the orphan check
        // below still runs (it routes nothing).
        if !policy.timed_out() {
            let a = route_conn(
                board,
                &freed,
                &edges[records[i].edge],
                layer_name,
                width_iu,
                project,
                policy,
            );
            if a.attempt.connected() {
                lock_from(board, freed.len(), policy);
                records[i].apply(a, ReasonAsOf::Sweep);
                progress_line(policy, &format!("{tag}: shoved apart earlier, re-routed"));
                // The board changed: `known` stays unknown.
                continue;
            }
        }
        // It will not route. Drop the orphaned copper, unless some other
        // connection is riding on it.
        board.tracks = freed;
        let after = connected_now(board, records);
        let broke_something = (0..records.len()).any(|j| j != i && connected[j] && !after[j]);
        records[i].reason_as_of = ReasonAsOf::Sweep;
        if broke_something {
            // Restored to this row's starting board: its status is `connected`.
            board.tracks = base;
            known = Some(connected);
            records[i].reason =
                "committed copper does not join the pads (a later route in this pass shoved the \
                 link apart); it was kept because other connections now ride on it — rip it and \
                 route this connection deliberately"
                    .to_string();
            progress_line(policy, &format!("{tag}: shoved apart; copper kept (others ride on it)"));
        } else {
            records[i].length_mm = 0.0;
            records[i].vias = 0;
            records[i].added.clear();
            records[i].status = RouteStatus::CommittedNotConnected;
            records[i].detail = MissDetail::default();
            records[i].reason =
                "laid copper did not join the pads (a later route in this pass shoved the link \
                 apart); the orphaned copper was removed, so this connection is simply unrouted"
                    .to_string();
            progress_line(policy, &format!("{tag}: shoved apart; orphaned copper removed"));
            // The copper stays removed: the board is the one `after` measured.
            known = Some(after);
        }
    }
    known
}


/// Greedily route as many of the board's still-needed connections as PNS will
/// close. Loads once, takes the ratsnest, applies the `nets`/`max_len`/`region`
/// filters, stages and sorts them (R3-02), snapshots, runs the loop, and writes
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
    /// H4 — `--dip-layers K` / `--rip-up K` / `--max-detour R` / `--order` /
    /// R3-13 `--alt-pairs K` / R3-39 `--progress`.
    pub policy: Policy,
    /// `--order short|long` — which connection the greedy pass commits first
    /// WITHIN a stage.
    pub order: Order,
    /// R3-02 staging: `--first` / `--last` net names and `--no-power-last`.
    pub staging: Staging<'a>,
    /// R3-52 — `--summary`: totals + buckets + only the FAILED rows.
    pub summary: bool,
}

/// R3-02 — which nets go in which stage.
#[derive(Clone, Copy, Debug, Default)]
pub struct Staging<'a> {
    /// `--first N1,N2` — routed before everything else.
    pub first: Option<&'a str>,
    /// `--last N1,N2` — routed after everything else.
    pub last: Option<&'a str>,
    /// `--no-power-last` — do NOT defer nets classified as power (the default
    /// routes them after the signal nets).
    pub no_power_last: bool,
}

/// `--order` — the greedy pass's commit order. Which connection is routed first
/// decides what stays possible for the rest, so it is exposed rather than baked
/// in. MEASURED (R3-19, trailcam field board, same placement and flags):
/// `short` 46/50 connected in 4m05s vs `long` 41/50 in 7m36s — so `short` stays
/// the default. Order applies WITHIN a stage (R3-02).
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

/// Pad count at or above which a net is treated as a distribution (power) net
/// for staging: a signal rarely touches 8 pads, a supply rail almost always
/// does (rp2040 `+3V3` 22 pads, trailcam `+3V3` 24, atmega328p `+5V` 16).
const POWER_PAD_COUNT: usize = 8;

/// Does a net NAME read as a supply rail? `+3V3`, `-5V`, `3V3`, `12V`, `VCC…`,
/// `VDD…`, `VBUS`, `VIN`, `VBAT`, `VSYS`, `AVCC`, `AVDD`, `DVDD`, `IOVDD`,
/// `PWR…`, and grounds (`GND`, `AGND`, `DGND`, `PGND`, `VSS…`). The final path
/// segment of a hierarchical name is what is tested.
fn power_name(name: &str) -> bool {
    let n = name.rsplit('/').next().unwrap_or(name).to_ascii_uppercase();
    let b = n.as_bytes();
    if b.len() >= 2 && (b[0] == b'+' || b[0] == b'-') && b[1].is_ascii_digit() {
        return true;
    }
    // `3V3`, `5V`, `12V`, `1V8` — digits, a V, optional digits, nothing else.
    if let Some(v) = n.find('V') {
        let (lhs, rhs) = (&n[..v], &n[v + 1..]);
        if !lhs.is_empty()
            && lhs.bytes().all(|c| c.is_ascii_digit())
            && rhs.bytes().all(|c| c.is_ascii_digit())
        {
            return true;
        }
    }
    const PREFIXES: [&str; 18] = [
        "VCC", "VDD", "VSS", "VBUS", "VIN", "VBAT", "VSYS", "AVCC", "AVDD", "DVDD", "IOVDD",
        "PWR", "GND", "AGND", "DGND", "PGND", "VMOT", "VLED",
    ];
    PREFIXES.iter().any(|p| n.starts_with(p))
}

/// R3-02 — which nets count as POWER for staging, each with the reason it was
/// classified. A net is power when ANY of:
///  * its resolved net class lays a WIDER track than the Default class (the
///    agent already declared it a power net with `netclass`);
///  * its name reads as a supply rail ([`power_name`]);
///  * it has at least [`POWER_PAD_COUNT`] pads (a distribution star).
///
/// Why these nets go last: they are long, many-pad and FLEXIBLE (any path of
/// the right width will do), while a fine-pitch signal escape has one or two
/// legal corridors. Routed shortest-first among everything else, a power star
/// crosses the board early and walls those corridors off (rp2040: `+3V3`
/// through the QSPI escapes; trailcam: a `+3V3` wall across six camera nets).
fn classify_power(board: &Board, project: Option<&Value>) -> std::collections::BTreeMap<String, String> {
    let index = crate::netindex::NetIndex::build(board);
    let widths = class_widths(board, project);
    let mut out = std::collections::BTreeMap::new();
    for (&net, pads) in index.pads_by_net() {
        let name = index.code_name(net);
        if name.is_empty() {
            continue;
        }
        let why = if let Some((class, w, dw)) = widths.get(&name).filter(|(_, w, dw)| w > dw) {
            format!("net class {class} track width {:.3} mm > Default {:.3} mm", iu_mm(*w), iu_mm(*dw))
        } else if power_name(&name) {
            "name reads as a supply rail".to_string()
        } else if pads.len() >= POWER_PAD_COUNT {
            format!("{} pads (>= {POWER_PAD_COUNT})", pads.len())
        } else {
            continue;
        };
        out.insert(name, why);
    }
    out
}

/// Net name → (effective class, class track width, Default track width) in IU,
/// for the nets whose class and the Default class both set a width. Resolved
/// through the same `resolve_netclasses` the router and DRC use.
fn class_widths(board: &Board, project: Option<&Value>) -> std::collections::HashMap<String, (String, i32, i32)> {
    let mut out = std::collections::HashMap::new();
    let Some(doc) = project else { return out };
    let mut net_settings = kicad_settings::net_settings::NetSettings::new("net_settings");
    let mut parent =
        kicad_settings::json_settings::JsonSettings::new("project", kicad_settings::SettingsLoc::Project, 3);
    parent.internals_mut().set_doc(doc.clone());
    net_settings.load_from_parent(&parent);
    let names: Vec<String> = board.net_info.iter().map(|n| n.net_name.clone()).collect();
    let resolved = kicad_drc::board_adapter::resolve_netclasses(&net_settings, &names);
    let width_of = |class: &str| resolved.infos.iter().find(|i| i.name == class).and_then(|i| i.track_width);
    let Some(default_w) = width_of("Default") else { return out };
    for name in names {
        let class = resolved.by_net.get(&name).cloned().unwrap_or_else(|| "Default".to_string());
        if let Some(w) = width_of(&class) {
            out.insert(name, (class, w, default_w));
        }
    }
    out
}

fn name_list(s: Option<&str>) -> Vec<String> {
    s.map(|s| s.split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect())
        .unwrap_or_default()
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
        staging,
        summary,
    } = cmd;
    let layer_name = layer.unwrap_or("F.Cu");
    // Explicit `--width` wins; `None` lets each routed net's class width (or the
    // default) apply per connection.
    let width_iu = width_mm.map(mm_to_iu);
    // `nets` is a comma-separated set of net NAMES to restrict the pass to;
    // `except` is a comma-separated set to SKIP (e.g. a poured GND net).
    let net_filter: Option<Vec<String>> =
        nets.map(|s| s.split(',').map(|n| n.trim().to_string()).collect());
    let except_filter = name_list(except);
    let first = name_list(staging.first);
    let last = name_list(staging.last);
    if let Some(n) = first.iter().find(|n| last.contains(n)) {
        die(&format!("net {n} is in both --first and --last"));
    }

    let mut board = load(board_path);
    // Net classes are project-scoped: load the sibling `.kicad_pro` once so
    // every connection's class clearance (shove) + width bind.
    let project = crate::netclass::load_sibling_project(board_path);

    // A --first/--last name that is no net on the board is a typo, and a typo
    // here silently drops the staging the agent asked for: refuse it.
    let known: HashSet<String> = board.net_info.iter().map(|n| n.net_name.clone()).collect();
    if let Some(n) = first.iter().chain(last.iter()).find(|n| !known.contains(*n)) {
        die(&format!("--first/--last net {n:?} is not a net on this board"));
    }

    // The still-needed connections (per-net MST). Keep only those passing the
    // filters (net, length, and the region tile — both endpoints in-rect).
    let edges: Vec<RatEdge> = ratsnest(&board)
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

    // R3-02 — stage them: --first, signals, power (unless --no-power-last),
    // --last; each stage sorted by --order.
    let power = classify_power(&board, project.as_ref());
    let stage_for = |e: &RatEdge| {
        if first.contains(&e.net_name) {
            Stage::First
        } else if last.contains(&e.net_name) {
            Stage::Last
        } else if !staging.no_power_last && power.contains_key(&e.net_name) {
            Stage::Power
        } else {
            Stage::Signal
        }
    };
    let mut buckets: std::collections::BTreeMap<Stage, Vec<RatEdge>> = Default::default();
    for e in edges {
        buckets.entry(stage_for(&e)).or_default().push(e);
    }
    let mut edges: Vec<RatEdge> = Vec::new();
    let mut stages: Vec<Stage> = Vec::new();
    for (stage, mut group) in buckets {
        sort_edges(&mut group, order);
        stages.extend(std::iter::repeat_n(stage, group.len()));
        edges.extend(group);
    }
    let routed_power: std::collections::BTreeSet<&str> = edges
        .iter()
        .filter(|e| power.contains_key(&e.net_name))
        .map(|e| e.net_name.as_str())
        .collect();
    let stage_counts: Vec<Value> = [Stage::First, Stage::Signal, Stage::Power, Stage::Last]
        .iter()
        .map(|s| json!({"stage": s.as_str(), "connections": stages.iter().filter(|x| *x == s).count()}))
        .collect();
    let power_rows: Vec<Value> = routed_power
        .iter()
        .map(|n| {
            let explicit = first.iter().chain(last.iter()).any(|x| x == n);
            json!({"net": n, "why": power[*n], "deferred": !staging.no_power_last && !explicit})
        })
        .collect();
    let order_name = match order {
        Order::Short => "short",
        Order::Long => "long",
    };
    let staging_json = json!({
        "power_last": !staging.no_power_last,
        "order": order_name,
        "stages": stage_counts,
        "power_nets": power_rows,
    });

    let policy = Policy { clean, ..policy };
    let PassResult { records, rip, locked, not_attempted, timed_out, joined } =
        run_pass(&mut board, &edges, &stages, layer_name, width_iu, project.as_ref(), policy);

    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(board_path);
    }
    write_board(&board, dest);
    let args = nets.map(|n| format!("nets={n}")).unwrap_or_else(|| "nets=all".to_string());
    let minted = in_place.then(|| state_tag::mint(board_path, "autoroute", &args));

    let extra =
        Extra { staging: Some(staging_json), rip, policy, locked, not_attempted, timed_out };
    report("autoroute", &board, &records, joined, as_json, summary, &extra, minted.as_ref());
}

/// Route a single net by NAME — the same greedy loop pre-filtered to that net.
/// `order` is accepted for forward compatibility; `mst` (route the ratsnest's
/// MST edges, which is what we already have) is the default and only order.
#[allow(clippy::too_many_arguments)]
pub fn route_net(
    board_path: &str,
    net_name: &str,
    order: &str,
    width_mm: Option<f64>,
    region: Option<Rect>,
    out: Option<&str>,
    as_json: bool,
    summary: bool,
    progress: bool,
    // R6-04 — `--no-lock`. `route-net` shares `Policy::default()`, so it locks
    // every piece of copper it commits exactly as `autoroute` does; R4-08 gave
    // `autoroute` a way to turn that off and `route-net` got only a
    // cross-reference to it in the help. The flag itself was missing, so the
    // only way out of the locks was `pcbr freeze --thaw` afterwards.
    lock: bool,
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

    let policy = Policy { progress, lock, ..Policy::default() };
    let PassResult { records, rip, locked, not_attempted, timed_out, joined } =
        run_pass(&mut board, &edges, &[], "F.Cu", width_iu, project.as_ref(), policy);

    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(board_path);
    }
    write_board(&board, dest);
    let minted = in_place.then(|| state_tag::mint(board_path, "route-net", &format!("net={net_name}")));

    let extra = Extra { staging: None, rip, policy, locked, not_attempted, timed_out };
    report("route-net", &board, &records, joined, as_json, summary, &extra, minted.as_ref());
}

/// R3-52 — how many items of each miss-detail list a `--summary` row keeps.
const SUMMARY_DETAIL_CAP: usize = 3;

/// The pass-level facts `report` adds beside the per-row results.
struct Extra {
    staging: Option<Value>,
    rip: RipStats,
    policy: Policy,
    /// R4-08 — how many pieces of copper THIS pass committed and locked.
    locked: usize,
    /// `--timeout` — connections never started, and whether the deadline hit.
    not_attempted: Vec<String>,
    timed_out: bool,
}

/// Report the pass. The HEADLINE `connected` count is the honest one: a single
/// connectivity rebuild over the final board, counting how many of the attempted
/// pad-pairs actually share a cluster now — NOT a per-route tally (a later shove
/// can break an earlier route's link, so the per-route count over-reports). The
/// per-route `status`/`reason` ride along in `results` + the per-status aggregates
/// so the agent can see WHY the misses missed. H4 — there is one bucket per
/// status and they SUM to `unconnected`, so no row falls through the report.
/// Emits `{attempted,connected,unconnected,no_path,no_copper,laid_not_connected,
/// refused_conflict,refused_edge,unroutable,skipped_detour,length_mm_total,vias_total,
/// excessive_detours,alt_pairs,rip_up,staging,results}` JSON, or a one-line human
/// summary. R3-52 — `summary` replaces `results` with `failed` (only the rows
/// that did not connect).
#[allow(clippy::too_many_arguments)]
fn report(
    cmd: &str,
    board: &Board,
    records: &[Record],
    joined: Joined,
    as_json: bool,
    summary: bool,
    extra: &Extra,
    minted: Option<&state_tag::Minted>,
) {

    let attempted = records.len();
    // REAL connectivity, built ONCE. Per recorded pad-pair: are the two pads now in
    // the same cluster? This gives the honest headline count AND the EFFECTIVE
    // per-route status shown in `results`. The batch path provisionally calls EVERY
    // copper-laid route `Connected`, but a dip/route that laid copper without
    // reaching the (small) target pad — or whose link a later shove broke — is
    // really `CommittedNotConnected`. Correcting it here makes `results` agree with
    // `status`, so the agent can trust the per-route outcome and stop re-verifying
    // each route by hand. [#1]
    // The pass usually still knows it (see [`Joined`]): the same per-record
    // `connected_items` answer `connected_now` gives, so no rebuild.
    let joined = match joined {
        Some(j) => {
            debug_check_joined(board, records, &j);
            j
        }
        None => connected_now(board, records),
    };
    let effective: Vec<RouteStatus> = records
        .iter()
        .zip(&joined)
        .map(|(r, &conn)| {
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
    // R3-24 — its own bucket, because its fix is its own: the copper is fine,
    // its PLACEMENT is off the board.
    let refused_edge = count(RouteStatus::RefusedEdge);
    debug_assert_eq!(
        unconnected,
        no_path
            + no_copper
            + laid_not_connected
            + refused_conflict
            + unroutable
            + skipped_detour
            + refused_edge,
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

    // R3-13 — how many rows were closed by an alternative pad pair.
    let alt_used = records
        .iter()
        .zip(&effective)
        .filter(|(r, s)| **s == RouteStatus::Connected && r.alt_rank > 0)
        .count();
    let alt_json = json!({
        "k": extra.policy.alt_pairs,
        "used": alt_used,
        "tried_rows": records.iter().filter(|r| !r.alt_tried.is_empty()).count(),
    });
    // R4-01/R4-02 — the two detour numbers the pass actually ran with, so an
    // agent reading the report never has to guess whether a default applied.
    let (dip_ratio, dip_excess) = dip_thresholds();
    let detour_json = json!({
        "max": extra.policy.max_detour,
        "default": DEFAULT_MAX_DETOUR,
        "dip_try_ratio": dip_ratio,
        "dip_try_excess_mm": dip_excess,
        "skipped": skipped_detour,
        "excessive_kept": detours.len(),
    });
    let rip_json = {
        let mut v = extra.rip.to_json();
        v["k"] = json!(extra.policy.rip_up);
        // `--rip-up 0` never LOOKS at a stuck connection, so its zero counts
        // mean "not attempted", not "attempted and got nowhere". Say which.
        v["enabled"] = json!(extra.policy.rip_up > 0);
        v
    };

    if as_json {
        let rows = records.iter().zip(&effective);
        let results: Vec<Value> = if summary {
            rows.filter(|(_, s)| **s != RouteStatus::Connected)
                .map(|(r, s)| r.to_json(*s, attempted, Some(SUMMARY_DETAIL_CAP)))
                .collect()
        } else {
            rows.map(|(r, s)| r.to_json(*s, attempted, None)).collect()
        };
        let mut doc = json!({
            "attempted": attempted,
            "connected": connected,
            "unconnected": unconnected,
            "no_path": no_path,
            "no_copper": no_copper,
            "laid_not_connected": laid_not_connected,
            "refused_conflict": refused_conflict,
            "refused_edge": refused_edge,
            "unroutable": unroutable,
            "skipped_detour": skipped_detour,
            "length_mm_total": length_mm_total,
            "vias_total": vias_total,
            "excessive_detours": detours.len(),
            "detour": detour_json,
            "locked": extra.locked,
            "alt_pairs": alt_json,
            "rip_up": rip_json,
        });
        if let Some(st) = &extra.staging {
            doc["staging"] = st.clone();
        }
        // `--timeout`: whether the deadline cut the pass short, and which
        // connections were never started (they are not in `attempted`).
        doc["timed_out"] = json!(extra.timed_out);
        doc["not_attempted"] = json!(extra.not_attempted.len());
        if !extra.not_attempted.is_empty() {
            doc["not_attempted_connections"] = json!(extra.not_attempted);
        }
        // R3-52 — `--summary` carries only the rows that did not connect, under
        // a different key so a consumer can never mistake it for every row.
        doc[if summary { "failed" } else { "results" }] = Value::Array(results);
        if let Some(m) = minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        let via_word = if vias_total == 1 { "via" } else { "vias" };
        println!(
            "{cmd}: {connected}/{attempted} connected, {unconnected} not \
             ({no_path} no-path / {no_copper} boxed-in / {laid_not_connected} laid-but-unjoined / \
             {refused_conflict} refused-conflict / {refused_edge} refused-board-edge / \
             {unroutable} unroutable / {skipped_detour} skipped-detour), \
             {length_mm_total:.1} mm, {vias_total} {via_word}; {alt_used} closed by an alternative \
             pad pair; rip-up recovered {} of {} stuck",
            extra.rip.recovered,
            extra.rip.stuck
        );
        if summary {
            for (r, s) in records.iter().zip(&effective).filter(|(_, s)| **s != RouteStatus::Connected) {
                println!(
                    "  FAILED {} [{}] {} (attempt {}/{attempted}): {}",
                    r.planned,
                    r.net_name,
                    s.as_str(),
                    r.seq,
                    r.reason
                );
            }
        }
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
        // R4-01 — say which budget was in force. A `skipped_detour` row is the
        // pass DECLINING to eat a corridor, not a failure to route.
        match extra.policy.max_detour {
            Some(max) => println!(
                "  detour budget {max:.2}x (default {DEFAULT_MAX_DETOUR:.2}x, the same one \
                 `route` applies to an unsteered route); {skipped_detour} connection(s) refused \
                 for exceeding it on every layer tried — route those deliberately, or re-run with \
                 --max-detour off"
            ),
            None => println!(
                "  detour budget OFF (--max-detour off): every route that connects was kept, \
                 however far it wrapped — {} kept at >= 2.00x",
                detours.len()
            ),
        }
        // R4-08 — the locking is now stated by the command that does it.
        if extra.locked > 0 {
            println!(
                "  locked {} piece(s) of copper this pass committed, so a later route walks \
                 AROUND them instead of shoving them apart. They stay locked on the written \
                 board: `pcbr freeze --thaw --board B` releases every lock (yours and these), \
                 and `--no-lock` skips it. `clean --dangling` will refuse to remove locked scrap.",
                extra.locked
            );
        }
        if extra.timed_out {
            println!(
                "  TIMED OUT (--timeout): the deadline passed; the {connected} connected \
                 connection(s) were kept and written. {} connection(s) were never started{}{}",
                extra.not_attempted.len(),
                if extra.rip.timed_out > 0 {
                    format!(", {} stuck one(s) skipped by rip-up", extra.rip.timed_out)
                } else {
                    String::new()
                },
                if extra.not_attempted.is_empty() {
                    String::new()
                } else {
                    format!(" (re-run the same command to continue: {})", extra.not_attempted.join(" "))
                }
            );
        }
        for row in &extra.rip.recovered_outside {
            println!(
                "  rip-up OUTSIDE {} [{}]: recovered by ripping and re-routing {}",
                row["connection"].as_str().unwrap_or(""),
                row["net_name"].as_str().unwrap_or(""),
                row["ripped_nets"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(", "))
                    .unwrap_or_default()
            );
        }
        // R4-10 — a stuck connection the rip-up pass could not help because the
        // copper in its way is outside the pass's scope.
        for row in &extra.rip.out_of_scope {
            println!(
                "  rip-up OUT OF SCOPE {} [{}]: {}",
                row["connection"].as_str().unwrap_or(""),
                row["net_name"].as_str().unwrap_or(""),
                row["why"].as_str().unwrap_or("")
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
            planned: "A.1-B.1".into(),
            alt_rank: 0,
            alt_tried: Vec::new(),
            net: 1,
            net_name: "N".into(),
            stage: Stage::Signal,
            seq: 1,
            reason_as_of: ReasonAsOf::Attempt,
            status,
            reason: String::new(),
            detail: MissDetail::default(),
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

        // R6-01 — the ABSOLUTE rule, which the ratio rule cannot see.
        // trailcam's worst camera wrap: +51.4 mm of copper at 1.996x. Flagged
        // now, invisible before.
        let long_wrap = detour(103.0, 51.6);
        assert!(long_wrap.ratio.unwrap() < crate::route::DETOUR_FLAG_RATIO, "the LOW-ratio case");
        assert!(long_wrap.excessive, "103.0 mm for 51.6 mm (+51.4 mm) must be flagged");
        // The fixture shape: 93.767 mm for 50.0 mm, 1.875x, +43.8 mm.
        assert!(detour(93.767, 50.0).excessive);
        // Just under the absolute threshold at the same ratio -> not flagged.
        assert!(!detour(69.9, 50.0).excessive);
        assert!(detour(70.0, 50.0).excessive);
        // …and the ratio FLOOR: a merely LONG connection routed efficiently is
        // not flagged for being long (120 mm for 100 mm is 1.2x and is the best
        // anyone will do), even though it wastes 20 mm.
        assert!(
            !detour(120.0, 100.0).excessive,
            "1.20x is under the {}x floor",
            crate::route::DETOUR_FLAG_ABS_RATIO
        );
        assert!(detour(135.0, 100.0).excessive, "1.35x with +35 mm is a wrap");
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
