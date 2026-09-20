//! R4 / J2 — what copper did ONE connection actually commit, and which part of
//! it is the path that JOINS the two pads?
//!
//! Two round-3 findings share this root:
//!
//! * **R3-28** — `route` summed EVERY track item whose uuid was not on the board
//!   before the commit. `commit_routing` deletes each item PNS shoved and
//!   re-adds it under a fresh uuid, so a neighbour net's shoved copper (and its
//!   vias) was billed to this connection: on the `via_shove` fixture a route
//!   that committed 3.524 mm / 4 segments / 0 vias on its own net reported
//!   9.109 mm / 13 segments / 1 via. The fix is to measure only the connection's
//!   own net ([`net_copper`]), the same items `dump --net` lists.
//! * **R3-27** — a `--waypoints` hint counted as "visited" whenever ANY new
//!   copper passed it, so a spur that went out to the waypoint and dead-ended
//!   (or one side of a closed copper ring) satisfied it. A waypoint only means
//!   something if the CONNECTING path between the pads passes it. So we build a
//!   small contact graph over the connection's new copper plus its two pads
//!   ([`connection_path`]), take the shortest pad-to-pad path through it, and
//!   measure waypoints against THAT. Copper hanging off the path (spurs) and
//!   redundant branches (a closed loop) are then trimmed by the caller
//!   ([`trim_to_path`]), so no route commits a copper ring on one connection.
//!
//! Scope is deliberately narrow: only copper this attempt ADDED (uuid not on the
//! board before) on the connection's net is ever considered, and only the
//! contact component that holds the pad-to-pad path is ever trimmed. Copper
//! that existed before the route — including same-net copper the route merely
//! touches — is never analysed or removed.

use std::collections::{BinaryHeap, HashMap, HashSet};

use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::PcbLayerId;

use crate::load::iu_mm;
use crate::route::{track_len_mm, track_net, track_uuid, PadIdx};

/// The copper a connection holds on its own net that was not on the board
/// `before`: `(length_mm, segments, vias)`. Length is summed with
/// [`track_len_mm`] — the per-item length `dump`, `status` and `score` use — so
/// the reported number and a `dump --net` sum can never disagree.
pub(crate) fn net_copper(board: &Board, before: &HashSet<String>, net: i32) -> (f64, usize, usize) {
    let mut len = 0.0;
    let (mut segs, mut vias) = (0usize, 0usize);
    for t in &board.tracks {
        if track_net(t) != net || before.contains(&track_uuid(t)) {
            continue;
        }
        match t {
            TrackItem::Via(_) => vias += 1,
            _ => {
                segs += 1;
                len += track_len_mm(t);
            }
        }
    }
    (len, segs, vias)
}

/// One piece of the connecting path: the part `t0..t1` (0 = start, 1 = end) of
/// track item `item`, or a whole via (`t0 == t1 == 0`).
#[derive(Clone, Debug)]
pub(crate) struct PathPiece {
    pub(crate) item: usize,
    pub(crate) t0: f64,
    pub(crate) t1: f64,
}

/// The shortest pad-to-pad path through the connection's new copper.
#[derive(Clone, Debug)]
pub(crate) struct ConnPath {
    pub(crate) pieces: Vec<PathPiece>,
    /// Copper length along the path (mm).
    pub(crate) length_mm: f64,
    /// Every new same-net item in the contact component that holds the path —
    /// the only items [`trim_to_path`] may touch.
    pub(crate) component: Vec<usize>,
    /// Items that land on a same-net pad OTHER than this connection's two.
    /// Never trimmed: copper that reaches a third pad of the net is somebody
    /// else's connection, not this one's spur.
    pub(crate) protects: Vec<usize>,
}

/// A track item reduced to what the graph needs: a centreline (one chord, or
/// two for an arc), a width, a layer (`None` = a through via, every layer).
struct Geo {
    pts: Vec<(f64, f64)>,
    half_w: f64,
    layer: Option<PcbLayerId>,
    is_via: bool,
}

fn geo(t: &TrackItem) -> Geo {
    let p = |v: Vector2I| (iu_mm(v.x), iu_mm(v.y));
    match t {
        TrackItem::Track(x) => Geo {
            pts: vec![p(x.start), p(x.end)],
            half_w: iu_mm(x.width) / 2.0,
            layer: Some(x.item.layer),
            is_via: false,
        },
        TrackItem::Arc(x) => Geo {
            pts: vec![p(x.track.start), p(x.mid), p(x.track.end)],
            half_w: iu_mm(x.track.width) / 2.0,
            layer: Some(x.track.item.layer),
            is_via: false,
        },
        TrackItem::Via(v) => {
            let d = v.width(PcbLayerId::FCu).max(v.track.width);
            Geo { pts: vec![p(v.track.start)], half_w: iu_mm(d) / 2.0, layer: None, is_via: true }
        }
    }
}

/// Parameter along a polyline (0..1 by arc length) of the point nearest `q`,
/// with that point and its distance.
fn nearest_on(pts: &[(f64, f64)], q: (f64, f64)) -> (f64, (f64, f64), f64) {
    if pts.len() == 1 {
        let d = (pts[0].0 - q.0).hypot(pts[0].1 - q.1);
        return (0.0, pts[0], d);
    }
    let lens: Vec<f64> = pts.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).collect();
    let total: f64 = lens.iter().sum::<f64>().max(1e-12);
    let mut best = (0.0, pts[0], f64::INFINITY);
    let mut acc = 0.0;
    for (k, w) in pts.windows(2).enumerate() {
        let (a, b) = (w[0], w[1]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l2 = dx * dx + dy * dy;
        let s = if l2 <= 1e-18 { 0.0 } else { (((q.0 - a.0) * dx + (q.1 - a.1) * dy) / l2).clamp(0.0, 1.0) };
        let c = (a.0 + s * dx, a.1 + s * dy);
        let d = (c.0 - q.0).hypot(c.1 - q.1);
        if d < best.2 {
            best = ((acc + s * lens[k]) / total, c, d);
        }
        acc += lens[k];
    }
    best
}

/// The point at parameter `t` along a polyline.
fn point_at(pts: &[(f64, f64)], t: f64) -> (f64, f64) {
    if pts.len() == 1 {
        return pts[0];
    }
    let lens: Vec<f64> = pts.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).collect();
    let total: f64 = lens.iter().sum();
    let mut want = t.clamp(0.0, 1.0) * total;
    for (k, w) in pts.windows(2).enumerate() {
        if want <= lens[k] || k == lens.len() - 1 {
            let s = if lens[k] <= 1e-12 { 0.0 } else { (want / lens[k]).clamp(0.0, 1.0) };
            return (w[0].0 + s * (w[1].0 - w[0].0), w[0].1 + s * (w[1].1 - w[0].1));
        }
        want -= lens[k];
    }
    *pts.last().unwrap()
}

fn poly_len(pts: &[(f64, f64)]) -> f64 {
    pts.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum()
}

/// Closest pair of points between two polylines: `(t_a, t_b, distance)`.
/// Brute force over the chord pairs, sampling each chord's endpoints against
/// the other and solving the chord-chord closest points exactly.
fn closest_between(a: &[(f64, f64)], b: &[(f64, f64)]) -> (f64, f64, f64) {
    // Candidate points: every vertex of each against the other, plus proper
    // chord-chord intersections.
    let mut best = (0.0, 0.0, f64::INFINITY);
    for &p in a {
        let (tb, _, d) = nearest_on(b, p);
        if d < best.2 {
            let (ta, _, _) = nearest_on(a, p);
            best = (ta, tb, d);
        }
    }
    for &p in b {
        let (ta, _, d) = nearest_on(a, p);
        if d < best.2 {
            let (tb, _, _) = nearest_on(b, p);
            best = (ta, tb, d);
        }
    }
    // Proper crossings (an X between two chords): distance 0 mid-chord, which
    // the vertex tests above cannot see.
    for wa in a.windows(2) {
        for wb in b.windows(2) {
            if let Some(x) = seg_intersection(wa[0], wa[1], wb[0], wb[1]) {
                let (ta, _, _) = nearest_on(a, x);
                let (tb, _, _) = nearest_on(b, x);
                return (ta, tb, 0.0);
            }
        }
    }
    best
}

fn seg_intersection(p: (f64, f64), p2: (f64, f64), q: (f64, f64), q2: (f64, f64)) -> Option<(f64, f64)> {
    let r = (p2.0 - p.0, p2.1 - p.1);
    let s = (q2.0 - q.0, q2.1 - q.1);
    let den = r.0 * s.1 - r.1 * s.0;
    if den.abs() < 1e-15 {
        return None;
    }
    let qp = (q.0 - p.0, q.1 - p.1);
    let t = (qp.0 * s.1 - qp.1 * s.0) / den;
    let u = (qp.0 * r.1 - qp.1 * r.0) / den;
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u))
        .then_some((p.0 + t * r.0, p.1 + t * r.1))
}

/// Do the copper of `a` and `b` share a layer?
fn share_layer(a: &Geo, b: &Geo) -> bool {
    match (a.layer, b.layer) {
        (Some(x), Some(y)) => x == y,
        _ => true, // a through via is on every copper layer
    }
}

/// Build the contact graph over the new same-net copper plus the two pads and
/// return the shortest pad-to-pad path, or `None` if the new copper alone does
/// not join them (e.g. the route landed on pre-existing same-net copper).
pub(crate) fn connection_path(
    board: &Board,
    before: &HashSet<String>,
    net: i32,
    from: PadIdx,
    to: PadIdx,
) -> Option<ConnPath> {
    let items: Vec<usize> = board
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| track_net(t) == net && !before.contains(&track_uuid(t)))
        .map(|(i, _)| i)
        .collect();
    if items.is_empty() {
        return None;
    }
    let geos: Vec<Geo> = items.iter().map(|&i| geo(&board.tracks[i])).collect();

    // Nodes: per item, a sorted list of (t, node id). Node 0 = FROM, 1 = TO.
    let mut next = 2usize;
    let mut marks: Vec<Vec<(f64, usize)>> = vec![Vec::new(); items.len()];
    let mut add_mark = |marks: &mut Vec<Vec<(f64, usize)>>, k: usize, t: f64| -> usize {
        // Reuse a node already at (almost) this parameter.
        if let Some(&(_, id)) = marks[k].iter().find(|(tt, _)| (tt - t).abs() < 1e-9) {
            return id;
        }
        let id = next;
        next += 1;
        marks[k].push((t, id));
        id
    };
    let mut edges: Vec<(usize, usize, f64)> = Vec::new();
    for (k, g) in geos.iter().enumerate() {
        add_mark(&mut marks, k, 0.0);
        if !g.is_via {
            add_mark(&mut marks, k, 1.0);
        }
    }

    // Item-item contacts: centrelines within the sum of half-widths.
    const EPS: f64 = 1e-6;
    for a in 0..geos.len() {
        for b in (a + 1)..geos.len() {
            if !share_layer(&geos[a], &geos[b]) {
                continue;
            }
            let (ta, tb, d) = closest_between(&geos[a].pts, &geos[b].pts);
            if d <= geos[a].half_w + geos[b].half_w + EPS {
                let na = add_mark(&mut marks, a, ta);
                let nb = add_mark(&mut marks, b, tb);
                edges.push((na, nb, d));
            }
        }
    }

    // Pad contacts: the point of the item nearest the pad centre lies ON the pad.
    for (pad_node, pix) in [(0usize, from), (1usize, to)] {
        let pad = &board.footprints[pix.fp].pads[pix.pad];
        let c = (iu_mm(pad.pos.x), iu_mm(pad.pos.y));
        for (k, g) in geos.iter().enumerate() {
            if let Some(l) = g.layer {
                if !pad.padstack.layer_set.test(l) {
                    continue;
                }
            }
            let (t, p, _) = nearest_on(&g.pts, c);
            if crate::place::pad_contains_mm(pad, p.0, p.1) {
                let n = add_mark(&mut marks, k, t);
                edges.push((pad_node, n, 0.0));
            }
        }
    }

    // Along-item edges between consecutive marks, weighted by copper length.
    // `along` remembers which item/parameter span each such edge covers.
    let mut along: HashMap<(usize, usize), (usize, f64, f64)> = HashMap::new();
    for (k, g) in geos.iter().enumerate() {
        let mut m = marks[k].clone();
        m.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap_or(std::cmp::Ordering::Equal));
        let l = poly_len(&g.pts);
        for w in m.windows(2) {
            let (t0, n0) = w[0];
            let (t1, n1) = w[1];
            let wlen = (t1 - t0) * l;
            edges.push((n0, n1, wlen));
            along.insert((n0.min(n1), n0.max(n1)), (k, t0, t1));
        }
    }

    // Dijkstra FROM (0) -> TO (1).
    let mut adj: Vec<Vec<(usize, f64)>> = vec![Vec::new(); next];
    for &(a, b, w) in &edges {
        adj[a].push((b, w));
        adj[b].push((a, w));
    }
    #[derive(PartialEq)]
    struct St(f64, usize);
    impl Eq for St {}
    impl PartialOrd for St {
        fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(o))
        }
    }
    impl Ord for St {
        fn cmp(&self, o: &Self) -> std::cmp::Ordering {
            o.0.partial_cmp(&self.0).unwrap_or(std::cmp::Ordering::Equal).then(o.1.cmp(&self.1))
        }
    }
    let mut dist = vec![f64::INFINITY; next];
    let mut prev = vec![usize::MAX; next];
    let mut heap = BinaryHeap::new();
    dist[0] = 0.0;
    heap.push(St(0.0, 0));
    while let Some(St(d, u)) = heap.pop() {
        if d > dist[u] {
            continue;
        }
        if u == 1 {
            break;
        }
        for &(v, w) in &adj[u] {
            let nd = d + w;
            if nd < dist[v] {
                dist[v] = nd;
                prev[v] = u;
                heap.push(St(nd, v));
            }
        }
    }
    if !dist[1].is_finite() {
        return None;
    }

    // Walk back, collecting the along-item spans (and vias passed through).
    let mut pieces: Vec<PathPiece> = Vec::new();
    let mut length_mm = 0.0;
    let mut on_path_nodes: HashSet<usize> = HashSet::new();
    let mut u = 1usize;
    while u != 0 {
        let p = prev[u];
        if p == usize::MAX {
            // Defensive: a finite distance always has a predecessor chain back to
            // the source, but never index on the sentinel.
            break;
        }
        on_path_nodes.insert(u);
        if let Some(&(k, t0, t1)) = along.get(&(u.min(p), u.max(p))) {
            length_mm += (t1 - t0) * poly_len(&geos[k].pts);
            pieces.push(PathPiece { item: items[k], t0, t1 });
        }
        u = p;
    }
    // A via on the path has a single node; include it as a whole piece.
    for (k, g) in geos.iter().enumerate() {
        if g.is_via && marks[k].iter().any(|(_, id)| on_path_nodes.contains(id)) {
            pieces.push(PathPiece { item: items[k], t0: 0.0, t1: 0.0 });
        }
    }

    // The contact component holding the path (BFS from FROM over all edges).
    let mut seen = vec![false; next];
    let mut stack = vec![0usize];
    seen[0] = true;
    while let Some(u) = stack.pop() {
        for &(v, _) in &adj[u] {
            if !seen[v] {
                seen[v] = true;
                stack.push(v);
            }
        }
    }
    let component: Vec<usize> = (0..geos.len())
        .filter(|&k| marks[k].iter().any(|(_, id)| seen[*id]))
        .map(|k| items[k])
        .collect();

    // Copper that reaches a THIRD pad of this net is not a spur of this
    // connection — leave it alone whatever the path says.
    let mut protects: Vec<usize> = Vec::new();
    for (k, g) in geos.iter().enumerate() {
        let mut hit = false;
        for (fi, fp) in board.footprints.iter().enumerate() {
            for (pi, pad) in fp.pads.iter().enumerate() {
                if pad.connected.net_code != net
                    || (fi == from.fp && pi == from.pad)
                    || (fi == to.fp && pi == to.pad)
                {
                    continue;
                }
                if let Some(l) = g.layer {
                    if !pad.padstack.layer_set.test(l) {
                        continue;
                    }
                }
                let c = (iu_mm(pad.pos.x), iu_mm(pad.pos.y));
                let (_, p, _) = nearest_on(&g.pts, c);
                if crate::place::pad_contains_mm(pad, p.0, p.1) {
                    hit = true;
                    break;
                }
            }
            if hit {
                break;
            }
        }
        if hit {
            protects.push(items[k]);
        }
    }

    Some(ConnPath { pieces, length_mm, component, protects })
}

/// Distance (mm) from `(x, y)` to the connecting path's copper on `layer`
/// (`None` = any layer), and the width-based tolerance of the nearest piece.
pub(crate) fn distance_to_path(
    board: &Board,
    path: &ConnPath,
    layer: Option<PcbLayerId>,
    x: f64,
    y: f64,
) -> Option<(f64, f64)> {
    let mut best: Option<(f64, f64)> = None;
    for piece in &path.pieces {
        let g = geo(&board.tracks[piece.item]);
        if let (Some(want), Some(l)) = (layer, g.layer) {
            if want != l {
                continue;
            }
        }
        let d = if g.is_via {
            (g.pts[0].0 - x).hypot(g.pts[0].1 - y)
        } else {
            let a = point_at(&g.pts, piece.t0);
            let b = point_at(&g.pts, piece.t1);
            crate::route::point_seg_dist_mm(x, y, a.0, a.1, b.0, b.1)
        };
        let tol = g.half_w * 2.0;
        if best.map(|(bd, _)| d < bd).unwrap_or(true) {
            best = Some((d, tol));
        }
    }
    best
}

/// What [`trim_to_path`] removed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Trimmed {
    pub(crate) items_removed: usize,
    pub(crate) length_mm: f64,
}

/// Cut the connection's new copper down to the pad-to-pad path: every item in
/// the path's contact component keeps only the spans the path uses; anything
/// left hanging (a spur to an abandoned waypoint, the far side of a copper
/// ring) is removed. Items outside that component are never touched. The
/// caller MUST re-verify connectivity and restore on failure.
pub(crate) fn trim_to_path(board: &mut Board, path: &ConnPath) -> Trimmed {
    let comp: HashSet<usize> = path.component.iter().copied().collect();
    let protects: HashSet<usize> = path.protects.iter().copied().collect();
    let mut keep: HashMap<usize, Vec<(f64, f64)>> = HashMap::new();
    for p in &path.pieces {
        keep.entry(p.item).or_default().push((p.t0.min(p.t1), p.t0.max(p.t1)));
    }
    let mut out: Vec<TrackItem> = Vec::with_capacity(board.tracks.len());
    let mut trimmed = Trimmed::default();
    let old = std::mem::take(&mut board.tracks);
    for (i, t) in old.into_iter().enumerate() {
        if !comp.contains(&i) || protects.contains(&i) {
            out.push(t);
            continue;
        }
        let Some(spans) = keep.get(&i) else {
            trimmed.items_removed += 1;
            trimmed.length_mm += track_len_mm(&t);
            continue;
        };
        match &t {
            // Vias and arcs are atomic: on the path means kept whole.
            TrackItem::Via(_) | TrackItem::Arc(_) => out.push(t),
            TrackItem::Track(seg) => {
                // Merge the kept spans.
                let mut s = spans.clone();
                s.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                let mut merged: Vec<(f64, f64)> = Vec::new();
                for (a, b) in s {
                    match merged.last_mut() {
                        Some(last) if a <= last.1 + 1e-9 => last.1 = last.1.max(b),
                        _ => merged.push((a, b)),
                    }
                }
                let full = merged.len() == 1 && merged[0].0 <= 1e-9 && merged[0].1 >= 1.0 - 1e-9;
                if full {
                    out.push(t);
                    continue;
                }
                let total = track_len_mm(&t);
                let lerp = |f: f64| {
                    Vector2I::new(
                        seg.start.x + ((seg.end.x - seg.start.x) as f64 * f).round() as i32,
                        seg.start.y + ((seg.end.y - seg.start.y) as f64 * f).round() as i32,
                    )
                };
                let mut kept_len = 0.0;
                for (a, b) in merged {
                    if (b - a) * total < 1e-6 {
                        continue;
                    }
                    let mut piece = seg.clone();
                    piece.start = lerp(a);
                    piece.end = lerp(b);
                    piece.item.uuid = kicad_core::kiid::Kiid::new();
                    kept_len += (b - a) * total;
                    out.push(TrackItem::Track(piece));
                }
                trimmed.length_mm += (total - kept_len).max(0.0);
            }
        }
    }
    board.tracks = out;
    trimmed
}
