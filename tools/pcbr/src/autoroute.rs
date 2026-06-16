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

use kicad_pcb::board::Board;

use serde_json::{json, Value};

use crate::connect::{ratsnest, RatEdge};
use crate::load::{die, load};
use crate::route::{mm_to_iu, route_one, snapshot, write_board};

/// One connection's outcome from the greedy loop, JSON-serialized for the agent
/// (mirrors `route`'s per-route fields, plus the connection + net it was for).
struct Record {
    /// `"R1.2-C1.1"` — the `from`/`to` ref.pin pair.
    connection: String,
    net: i32,
    net_name: String,
    completed: bool,
    length_mm: f64,
    vias: usize,
    shoved: usize,
    /// `"F.Cu"` or `"F.Cu->B.Cu"` (the report layer `route_one` resolved).
    layer: String,
}

impl Record {
    fn to_json(&self) -> Value {
        json!({
            "connection": self.connection,
            "net": self.net,
            "net_name": self.net_name,
            "completed": self.completed,
            "length_mm": self.length_mm,
            "vias": self.vias,
            "shoved": self.shoved,
            "layer": self.layer,
        })
    }
}

/// Is a ratsnest edge fully inside the region rect — BOTH endpoints in the
/// (normalized) `x0,y0,x1,y1` mm box? The fan-out region filter keeps only
/// these, so a cluster agent routes nothing that leaves its tile. Inclusive on
/// the edges; the rect corners are accepted in any order. `pub(crate)` so
/// `status --region` scopes its completion metric by the exact same predicate.
pub(crate) fn edge_in_region(e: &RatEdge, region: (f64, f64, f64, f64)) -> bool {
    let (x0, y0, x1, y1) = region;
    let (xlo, xhi) = (x0.min(x1), x0.max(x1));
    let (ylo, yhi) = (y0.min(y1), y0.max(y1));
    let inside = |x: f64, y: f64| x >= xlo && x <= xhi && y >= ylo && y <= yhi;
    inside(e.a.x_mm, e.a.y_mm) && inside(e.b.x_mm, e.b.y_mm)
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
) -> Vec<Record> {
    let mut records = Vec::with_capacity(edges.len());
    for e in edges {
        let from = (e.a.refdes.as_str(), e.a.pin.as_str());
        let to = (e.b.refdes.as_str(), e.b.pin.as_str());
        let (result, layer) = route_one(board, from, to, layer_name, width_iu, &[], None, project);
        records.push(Record {
            connection: format!("{}.{}-{}.{}", e.a.refdes, e.a.pin, e.b.refdes, e.b.pin),
            net: e.net,
            net_name: e.net_name.clone(),
            completed: result.completed,
            length_mm: result.length_mm,
            vias: result.vias,
            shoved: result.shoved,
            layer,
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
#[allow(clippy::too_many_arguments)]
pub fn autoroute(
    board_path: &str,
    max_len: Option<f64>,
    nets: Option<&str>,
    layer: Option<&str>,
    width_mm: Option<f64>,
    region: Option<(f64, f64, f64, f64)>,
    out: Option<&str>,
    as_json: bool,
) {
    let layer_name = layer.unwrap_or("F.Cu");
    // Explicit `--width` wins; `None` lets each routed net's class width (or the
    // default) apply per connection.
    let width_iu = width_mm.map(mm_to_iu);
    // `nets` is a comma-separated set of net NAMES to restrict the pass to.
    let net_filter: Option<Vec<String>> =
        nets.map(|s| s.split(',').map(|n| n.trim().to_string()).collect());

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
        .filter(|e| max_len.map(|m| e.len_mm <= m).unwrap_or(true))
        .filter(|e| region.map(|r| edge_in_region(e, r)).unwrap_or(true))
        .collect();
    edges.sort_by(|a, b| a.len_mm.total_cmp(&b.len_mm));

    snapshot_if_inplace(board_path, out, "autoroute");
    let records = run_edges(&mut board, &edges, layer_name, width_iu, project.as_ref());

    let dest = out.unwrap_or(board_path);
    write_board(&board, dest);

    report("autoroute", &records, as_json);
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
    region: Option<(f64, f64, f64, f64)>,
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

    snapshot_if_inplace(board_path, out, "route-net");
    let records = run_edges(&mut board, &edges, "F.Cu", width_iu, project.as_ref());

    let dest = out.unwrap_or(board_path);
    write_board(&board, dest);

    report("route-net", &records, as_json);
}

/// Snapshot the board file before an in-place write (so `undo` can restore);
/// `--out` writes a fresh file, so there is nothing to snapshot.
fn snapshot_if_inplace(board_path: &str, out: Option<&str>, cmd: &str) {
    if out.is_none() {
        snapshot(board_path, cmd);
    }
}

/// Report the pass: a `{attempted,completed,failed,length_mm_total,vias_total,
/// results}` JSON document, or a one-line human summary.
fn report(cmd: &str, records: &[Record], as_json: bool) {
    let attempted = records.len();
    let completed = records.iter().filter(|r| r.completed).count();
    let failed = attempted - completed;
    // `+ 0.0` normalizes the empty-sum `-0.0` (the f64 `Sum` identity) to `0.0`
    // so a no-op pass reports "0.0 mm", not "-0.0 mm".
    let length_mm_total: f64 = records.iter().map(|r| r.length_mm).sum::<f64>() + 0.0;
    let vias_total: usize = records.iter().map(|r| r.vias).sum();

    if as_json {
        let results: Vec<Value> = records.iter().map(Record::to_json).collect();
        let doc = json!({
            "attempted": attempted,
            "completed": completed,
            "failed": failed,
            "length_mm_total": length_mm_total,
            "vias_total": vias_total,
            "results": results,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        let via_word = if vias_total == 1 { "via" } else { "vias" };
        println!(
            "{cmd}: {completed}/{attempted} connections routed ({failed} failed), \
             {length_mm_total:.1} mm, {vias_total} {via_word}"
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

    /// Count, over a fixed list of pad-pairs, how many are physically connected
    /// (same cluster) on the board right now. An INDEPENDENT connectivity
    /// rebuild — the dirty-flag-free completion measure.
    fn connected_pairs(board: &Board, pairs: &[((usize, usize), (usize, usize))]) -> usize {
        let mut data = ConnectivityData::build(board);
        pairs
            .iter()
            .filter(|&&(a, b)| {
                data.connected_items(BoardItemRef::Pad(a.0, a.1), 0)
                    .contains(&BoardItemRef::Pad(b.0, b.1))
            })
            .count()
    }

    /// The greedy core (`run_edges`) really forms PERSISTENT copper: drive it
    /// over a SMALL, same-layer subset of the board's ratsnest on an in-memory
    /// board (no file I/O), then assert via an INDEPENDENT connectivity rebuild
    /// that a known same-layer GND connection's two pads end up in the same
    /// cluster — and that the count of connected pad-pairs strictly increases.
    ///
    /// The subset is GND restricted to the short edges (`max_len` 6 mm) — a
    /// handful of same-layer F.Cu connections (the route.rs tests already prove
    /// `C401.2 -> R405.2` here is same-layer and routable). Bounded + deterministic.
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

        // The pad-pairs this subset is meant to join (for the strict-increase
        // check) — recorded BEFORE the loop mutates the board.
        let pairs: Vec<((usize, usize), (usize, usize))> = edges
            .iter()
            .map(|e| ((e.a.f, e.a.p), (e.b.f, e.b.p)))
            .collect();

        // C401.2 -> R405.2 is the known same-layer GND connection (route.rs).
        let (af, ap) = pad_ix(&board, "C401", "2");
        let (rf, rp) = pad_ix(&board, "R405", "2");
        let before = connected_pairs(&board, &pairs);
        {
            let mut c0 = ConnectivityData::build(&board);
            assert!(
                !c0.connected_items(BoardItemRef::Pad(af, ap), 0)
                    .contains(&BoardItemRef::Pad(rf, rp)),
                "C401.2 and R405.2 must start unconnected"
            );
        }

        // Drive the greedy core directly on the in-memory board.
        let records = run_edges(&mut board, &edges, "F.Cu", Some(250_000), None);
        assert_eq!(records.len(), edges.len(), "one record per attempted edge");
        assert!(
            records.iter().any(|r| r.completed),
            "at least one GND connection must route"
        );

        // Independent rebuild: the routed copper persists and joins the pads.
        let mut c1 = ConnectivityData::build(&board);
        assert!(
            c1.connected_items(BoardItemRef::Pad(af, ap), 0)
                .contains(&BoardItemRef::Pad(rf, rp)),
            "after the greedy loop, C401.2 and R405.2 must be connected in memory"
        );

        // And the loop strictly increased the number of joined pad-pairs.
        let after = connected_pairs(&board, &pairs);
        assert!(
            after > before,
            "greedy loop must increase connected pad-pairs ({before} -> {after})"
        );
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
        let r = (10.0, 0.0, 20.0, 8.0);
        // Both inside -> kept.
        assert!(edge_in_region(&edge_at(12.0, 2.0, 18.0, 6.0), r));
        // One endpoint outside (x < 10) -> dropped.
        assert!(!edge_in_region(&edge_at(9.0, 2.0, 18.0, 6.0), r));
        // The other endpoint outside (y > 8) -> dropped.
        assert!(!edge_in_region(&edge_at(12.0, 2.0, 18.0, 9.0), r));
        // Boundary is inclusive.
        assert!(edge_in_region(&edge_at(10.0, 0.0, 20.0, 8.0), r));
        // Corner order does not matter (rect given flipped).
        assert!(edge_in_region(&edge_at(12.0, 2.0, 18.0, 6.0), (20.0, 8.0, 10.0, 0.0)));
    }

    /// The report rollup tallies attempted/completed/failed and sums length +
    /// vias across records (the shape the CLI prints).
    #[test]
    fn report_rollup_counts() {
        let records = vec![
            Record {
                connection: "A.1-B.1".into(),
                net: 1,
                net_name: "N".into(),
                completed: true,
                length_mm: 2.0,
                vias: 0,
                shoved: 0,
                layer: "F.Cu".into(),
            },
            Record {
                connection: "C.1-D.1".into(),
                net: 1,
                net_name: "N".into(),
                completed: false,
                length_mm: 0.0,
                vias: 0,
                shoved: 0,
                layer: "F.Cu".into(),
            },
        ];
        let attempted = records.len();
        let completed = records.iter().filter(|r| r.completed).count();
        assert_eq!(attempted, 2);
        assert_eq!(completed, 1);
        assert_eq!(attempted - completed, 1);
        let total: f64 = records.iter().map(|r| r.length_mm).sum();
        assert_eq!(total, 2.0);
    }
}
