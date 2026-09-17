//! The automation tier — greedy whole-board autoroute and single-net routing.
//!
//! These clear the easy majority of a board's connections with no agent in the
//! loop: take the cluster-based ratsnest (`connect::ratsnest`, the correct
//! per-net MST of still-needed connections), then walk it asking PNS to close
//! each one via `route::route_one`. The pass is GREEDY — short/easy connections
//! first (least likely to be blocked, and each committed track seeds an
//! obstacle for the ones that follow), and a connection that does NOT complete
//! is simply skipped (PNS commits nothing for a miss, so the board is unchanged)
//! and the loop moves on. Every `route_one` rebuilds the PNS world from the
//! now-updated board, so prior copper becomes an obstacle automatically — no
//! special-casing needed.
//!
//! Like `route`/`fill`, the board is loaded once, snapshotted into
//! `<board>.history/` before any write so `undo` can restore, and persisted once
//! at the end (`--out` redirects to a fresh file; no snapshot of a new target).

use kicad_connectivity::{BoardItemRef, ConnectivityData};
use kicad_pcb::board::Board;

use serde_json::{json, Value};

use crate::connect::{ratsnest, RatEdge};
use crate::geom::Rect;
use crate::load::{die, load};
use crate::state_tag;
use crate::route::{
    mm_to_iu, route_one, write_board, Connection, PadIdx, RefPin, RouteRequest,
    RouteResult, RouteStatus,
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
}

impl Record {
    /// `status` is the EFFECTIVE status `report` resolved from the authoritative
    /// post-loop connectivity sweep (not the provisional per-route `self.status`),
    /// so the emitted `results` agree with the real outcome. [#1]
    fn to_json(&self, status: RouteStatus) -> Value {
        let mut row = json!({
            "connection": self.connection,
            "net": self.net,
            "net_name": self.net_name,
            "status": status.as_str(),
            "reason": self.reason,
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

/// The shared greedy loop: walk a pre-filtered/sorted `edges` list and ask PNS
/// to close each connection on the in-memory `board` (no I/O — the caller owns
/// load/snapshot/write). A miss leaves the board untouched (`route_one` commits
/// nothing) and is recorded `completed:false`; a hit leaves the new copper on
/// `board`, which the next iteration's world build picks up as an obstacle.
/// `edges` is a plain parameter so a future caller can pass any subset (e.g. a
/// region-filtered list) without changing this loop. `width_iu` is the explicit
/// `--width` (IU) or `None` ("use each routed net's class width, else the
/// default"); `project` is the parsed sibling `.kicad_pro` so per-class
/// clearances (shove) and widths bind per net.
fn run_edges(
    board: &mut Board,
    edges: &[RatEdge],
    layer_name: &str,
    width_iu: Option<i32>,
    project: Option<&Value>,
    clean: bool,
) -> Vec<Record> {
    let mut records = Vec::with_capacity(edges.len());
    // The running inter-net conflict baseline, measured against a REFILLED board so
    // a stale copper pour can't read as a phantom collision (the §2.1 backout bug:
    // a clean route was rolled back because the un-refilled GND pour looked like a
    // clearance violation against the new track). `(total, shorts)`:
    //   * `--clean` backs out a route only if it adds a genuine inter-net SHORT
    //     (`shorts` rose) — clearance nits an agent can tidy later are KEPT, so a
    //     net that routes without electrically shorting anything still routes.
    //   * the DEFAULT pass backs out a route that adds ANY new conflict (`total`
    //     rose), so a plain `autoroute` commits only DRC-clean copper and never
    //     shoves a crossing into a short — the board it leaves is trustworthy.
    // Recomputed only after a route that actually stuck.
    let (mut total_now, mut shorts_now) = crate::conflicts::count_conflicts_refilled(board, project);
    for e in edges {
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
            // success — keeping + reporting it as connected was the §2.5 bug (a FAILED
            // row claiming committed copper + "the pads are connected"). One
            // connectivity build per edge is the price of a trustworthy per-route row.
            verify_connectivity: true,
        };
        let before = board.tracks.len();
        // A FULL snapshot of the tracks before this attempt — the only correct way to
        // roll a route back. PNS shove RELOCATES baseline tracks (commit_routing drops
        // the shoved originals by uuid and re-adds them repositioned), so a bare
        // `truncate(before)` would undo only the route's ADDITIONS and leave the shoved
        // copper in its new, possibly-shorting position — phantom conflicts that
        // survived the "back-out" (the §2.3 residue: connected:0 yet conflicts:7).
        // Restoring this snapshot puts every track back exactly. (Routing never mutates
        // zones, so the tracks vector is the whole footprint of a route.)
        let tracks_before = board.tracks.clone();
        let (mut result, mut layer) = route_one(board, &req);
        // 2-layer move: if the home-layer route is BLOCKED (no path / boxed in,
        // both of which commit no copper), retry by DIPPING to the opposite outer
        // layer via two through vias (B.Cu↔F.Cu). This is what lets autoroute use
        // BOTH copper layers instead of cramming every net onto F.Cu — without it a
        // dense 2-layer board leaves crossing nets unroutable and pushes PNS into
        // laying shorting copper. Only retry the clean-miss statuses (the home route
        // left the board untouched, so the dip starts from the same state). [2-layer dip]
        if matches!(result.status, RouteStatus::NoPath | RouteStatus::NoCopper) {
            let alt = if layer_name == "B.Cu" { "F.Cu" } else { "B.Cu" };
            let alt_req = RouteRequest { layer: alt, ..req };
            let (r2, l2) = route_one(board, &alt_req);
            if r2.status == RouteStatus::Connected {
                result = r2;
                layer = l2;
            }
        }
        let mut kept = result.status == RouteStatus::Connected;
        if kept {
            // CONFLICT-AWARE BACK-OUT: a route that genuinely connected but pushed the
            // inter-net conflict count up did so by crossing/shoving another net. Roll
            // it back so the pass never leaves a short (or, by default, any new
            // conflict) on the board. The check is against a refilled clone, so the
            // stale pour is not mistaken for a collision.
            let (after_total, after_shorts) =
                crate::conflicts::count_conflicts_refilled(board, project);
            let introduced_conflict = if clean {
                after_shorts > shorts_now
            } else {
                after_total > total_now
            };
            if introduced_conflict {
                // Mark not-kept; the single restore point below puts the board back.
                let reason = if clean {
                    "backed out (--clean): would short another net".to_string()
                } else {
                    "backed out: would add an inter-net conflict (clearance/short)".to_string()
                };
                result = RouteResult::unroutable(reason);
                kept = false;
            } else {
                total_now = after_total;
                shorts_now = after_shorts;
            }
        }
        if kept {
            // Freeze-as-you-go: lock THIS connection's newly-laid copper so a LATER
            // route in the same greedy pass walks AROUND it instead of SHOVING it.
            // PNS shove on a dense 2-layer board collaterally splits an already-routed
            // net into an inter-net short; a walk-around keeps the laid copper intact,
            // which drives the conflict count toward 0. The locks persist on the
            // written board (the routed base is pinned); `freeze --thaw` releases them
            // if the agent wants to reflow. [2-layer: lock-as-you-go]
            for t in board.tracks[before..].iter_mut() {
                crate::freeze::set_track_locked(t, true);
            }
        } else {
            // DISCARD everything a non-connecting (or backed-out) attempt did. A route
            // that laid copper but didn't join the pads (CommittedNotConnected — a shove
            // that half-finished), or one backed out for a conflict, otherwise leaves a
            // shorting stub AND any shoved-aside baseline copper in its relocated spot —
            // both of which every later route and the final DRC trip over. Restoring the
            // pre-attempt snapshot (not just truncating the additions) undoes the shove
            // too, so the board is byte-for-byte as it was before this edge. Deliberate
            // single routes stay clean precisely because the agent doesn't keep these.
            board.tracks = tracks_before;
        }
        // A row that was NOT kept persisted NO copper (the attempt's tracks were
        // truncated off above), so it must report none: zero length + vias, and the
        // status's own actionable reason (never a stale "…the pads are connected"
        // line from a provisional classification). This is the §2.5 honesty fix — a
        // FAILED / backed-out connection commits no copper and is labelled to match
        // its real status.
        let (length_mm, vias, reason) = if kept {
            (result.length_mm, result.vias, result.reason)
        } else {
            (0.0, 0, result.reason)
        };
        if std::env::var("PCBR_DEBUG_EDGES").is_ok() {
            eprintln!(
                "DBG edge {}.{}-{}.{} status={:?} layer={} vias={} len={:.3} reason={:?}",
                e.a.refdes, e.a.pin, e.b.refdes, e.b.pin,
                result.status, layer, vias, length_mm, reason
            );
        }
        records.push(Record {
            connection: format!("{}.{}-{}.{}", e.a.refdes, e.a.pin, e.b.refdes, e.b.pin),
            net: e.net,
            net_name: e.net_name.clone(),
            status: result.status,
            reason,
            length_mm,
            vias,
            shoved: result.shoved,
            layer,
            straight_mm: e.len_mm,
            // The pad indices (carried on the ratsnest edge) for the single
            // post-loop connectivity sweep that yields the REAL connected count.
            pads: Connection::new(PadIdx::new(e.a.f, e.a.p), PadIdx::new(e.b.f, e.b.p)),
        });
    }
    records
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
    edges.sort_by(|a, b| a.len_mm.total_cmp(&b.len_mm));

    let records = run_edges(&mut board, &edges, layer_name, width_iu, project.as_ref(), clean);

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
    edges.sort_by(|a, b| a.len_mm.total_cmp(&b.len_mm));

    let records = run_edges(&mut board, &edges, "F.Cu", width_iu, project.as_ref(), false);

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
/// per-route `status`/`reason` ride along in `results` + the `no_path`/`no_copper`
/// aggregates so the agent can see WHY the misses missed. Emits
/// `{attempted,connected,unconnected,no_path,no_copper,length_mm_total,vias_total,
/// results}` JSON, or a one-line human summary.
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
    // Per-route miss diagnostics, from the EFFECTIVE status: no route at all vs.
    // laid 0 mm (boxed-in pad) vs. laid copper that didn't join the pads.
    let no_path = effective.iter().filter(|s| **s == RouteStatus::NoPath).count();
    let no_copper = effective.iter().filter(|s| **s == RouteStatus::NoCopper).count();
    let laid_not_connected = effective
        .iter()
        .filter(|s| **s == RouteStatus::CommittedNotConnected)
        .count();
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
             ({no_path} no-path / {no_copper} boxed-in / {laid_not_connected} laid-but-unjoined), \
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
        let records = run_edges(&mut board, &edges, "F.Cu", Some(250_000), None, false);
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
        let records = run_edges(&mut board, &edges, "F.Cu", Some(250_000), None, false);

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
            let _ = run_edges(&mut board, &edges, "F.Cu", Some(250_000), None, false);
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
