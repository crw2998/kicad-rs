//! Cluster-based connectivity — the ratsnest + completion metrics.
//!
//! Per the Phase 0 finding (spec v3.1): the ratsnest's `unconnected_count`
//! misses pads-only nets (pads have `can_change_net=false`, so a pads-only net
//! is never marked dirty and never enters the ratsnest). So we measure
//! connectivity by CLUSTER membership via `connected_items`, which is
//! dirty-flag-independent: a net's pads are grouped into the clusters they
//! physically form, and an unconnected net is one with >1 cluster.

use std::collections::HashSet;

use kicad_connectivity::{BoardItemRef, ConnectivityData};
use kicad_pcb::board::Board;

use crate::load::{iu_mm, pad_pos};
use crate::netindex::NetIndex;

/// Index pair `(footprint_index, pad_index)` identifying a pad on the board.
type PadIx = (usize, usize);
/// A closest-pair result: the two pad indices and their distance in mm.
type PadPairDist = (PadIx, PadIx, f64);

#[derive(Clone)]
pub struct PadEnd {
    pub refdes: String,
    pub pin: String,
    pub f: usize,
    pub p: usize,
    pub x_mm: f64,
    pub y_mm: f64,
}

pub struct RatEdge {
    pub net: i32,
    pub net_name: String,
    pub a: PadEnd,
    pub b: PadEnd,
    pub len_mm: f64,
}

fn pad_end(board: &Board, f: usize, p: usize) -> PadEnd {
    let pos = pad_pos(board, f, p);
    PadEnd {
        refdes: board.footprints[f].reference().to_string(),
        pin: board.footprints[f].pads[p].number.clone(),
        f,
        p,
        x_mm: iu_mm(pos.x),
        y_mm: iu_mm(pos.y),
    }
}

/// Group a net's pads into the clusters they physically form (copper-connected).
fn cluster_pads(
    data: &mut ConnectivityData,
    pads: &[(usize, usize)],
) -> Vec<Vec<(usize, usize)>> {
    let mut remaining: HashSet<(usize, usize)> = pads.iter().copied().collect();
    let mut clusters = Vec::new();
    while let Some(&seed) = remaining.iter().next() {
        let conn = data.connected_items(BoardItemRef::Pad(seed.0, seed.1), 0);
        let in_cluster: Vec<(usize, usize)> = pads
            .iter()
            .copied()
            .filter(|&(f, p)| (f, p) == seed || conn.contains(&BoardItemRef::Pad(f, p)))
            .collect();
        for fp in &in_cluster {
            remaining.remove(fp);
        }
        clusters.push(in_cluster);
    }
    clusters
}

/// The closest pad-pair between two clusters (for a short ratsnest line).
fn closest_pair(
    board: &Board,
    a: &[PadIx],
    b: &[PadIx],
) -> PadPairDist {
    let mut best = (a[0], b[0], f64::INFINITY);
    for &pa in a {
        let pca = pad_pos(board, pa.0, pa.1);
        for &pb in b {
            let pcb = pad_pos(board, pb.0, pb.1);
            let dx = iu_mm(pca.x - pcb.x);
            let dy = iu_mm(pca.y - pcb.y);
            let d = (dx * dx + dy * dy).sqrt();
            if d < best.2 {
                best = (pa, pb, d);
            }
        }
    }
    best
}

/// Prim's MST over clusters (closest-pair distance), one ratsnest edge per
/// tree edge — the minimal set of connections that would join the net.
fn mst_edges(board: &Board, net: i32, name: &str, clusters: &[Vec<(usize, usize)>]) -> Vec<RatEdge> {
    let n = clusters.len();
    let mut in_tree = vec![false; n];
    in_tree[0] = true;
    let mut edges = Vec::new();
    for _ in 1..n {
        let mut best: Option<PadPairDist> = None;
        let mut best_j = 0;
        for i in 0..n {
            if !in_tree[i] {
                continue;
            }
            for (j, item) in in_tree.iter().enumerate() {
                if *item {
                    continue;
                }
                let (pa, pb, d) = closest_pair(board, &clusters[i], &clusters[j]);
                if best.map(|b| d < b.2).unwrap_or(true) {
                    best = Some((pa, pb, d));
                    best_j = j;
                }
            }
        }
        if let Some((pa, pb, d)) = best {
            in_tree[best_j] = true;
            edges.push(RatEdge {
                net,
                net_name: name.to_string(),
                a: pad_end(board, pa.0, pa.1),
                b: pad_end(board, pb.0, pb.1),
                len_mm: d,
            });
        }
    }
    edges
}

/// Is pad `(f, p)` tied into net `net`'s copper POUR — i.e. is the pad covered by
/// a zone on that net, on a copper layer the pad is on?
///
/// This is the zone-pad tie KiCad's connectivity makes, but applied across ALL
/// of a zone's coverage at once: KiCad clusters per filled island (two disjoint
/// islands of one zone are separate clusters, so a pad in a side-island — or in
/// a clearance void the fill couldn't carve copper into — reads as unconnected
/// even though it sits in the same GND pour region). pcbr's completion metric
/// instead treats a net's whole pour as ONE electrical node: a pad the pour is
/// meant to cover is "connected to the pour", so a pour that ties a pad in is
/// counted as a made connection (§6.1/§6.2).
///
/// We accept the pad when, on a layer the pad is on (KiCad's `IsOnLayer` guard —
/// an F.Cu-only pad never ties to a B.Cu pour), EITHER:
///   * its center sits in a FILLED island of the zone (a genuine copper tie), OR
///   * the zone is FILLED on that layer and the pad center sits within the
///     zone's OUTLINE — the pour region nominally covers the pad even where the
///     fill could not carve copper all the way to a boxed-in pad (the clearance
///     void around a pad pinched by neighbouring nets). The pad's own net must
///     match the zone, so a signal pad sitting over the GND pour is never
///     mis-counted — only the zone's own net is tied.
fn pad_in_net_pour(board: &Board, f: usize, p: usize, net: i32) -> bool {
    use kicad_math::shape_poly_set::ShapePolySet;
    let pad = &board.footprints[f].pads[p];
    let pt = pad_pos(board, f, p); // absolute IU
    let pad_ls = &pad.padstack.layer_set;
    for zone in &board.zones {
        if zone.connected.net_code != net {
            continue;
        }
        for (&layer, filled) in &zone.filled_polys_list {
            // The pad must be present on this poured copper layer (IsOnLayer).
            if !pad_ls.test(layer) {
                continue;
            }
            // A genuine copper tie: the pad center is in a filled island.
            for i in 0..filled.outline_count() {
                let island = ShapePolySet::from_polygon(filled.polygon(i));
                if island.point_inside(pt, 0, false) {
                    return true;
                }
            }
            // The pour covers the pad's location (zone outline) even though the
            // fill left a clearance void around this boxed-in pad — the pour is
            // meant to tie it, so the completion metric counts it tied.
            if zone.layer_set.test(layer) && zone.poly.point_inside(pt, 0, false) {
                return true;
            }
        }
    }
    false
}

/// Collapse every cluster whose pads are tied into net `net`'s pour into ONE
/// cluster — so all pour-connected pads count as a single connected node. A
/// cluster qualifies if ANY of its pads sits in the net's pour (so a cluster
/// already joined by tracks/vias to a poured pad rides along too). Clusters with
/// no pour tie are left as-is. Returns the merged cluster list.
fn merge_pour_clusters(
    board: &Board,
    net: i32,
    clusters: Vec<Vec<(usize, usize)>>,
) -> Vec<Vec<(usize, usize)>> {
    let mut poured: Vec<(usize, usize)> = Vec::new();
    let mut rest: Vec<Vec<(usize, usize)>> = Vec::new();
    for cluster in clusters {
        let tied = cluster
            .iter()
            .any(|&(f, p)| pad_in_net_pour(board, f, p, net));
        if tied {
            poured.extend(cluster);
        } else {
            rest.push(cluster);
        }
    }
    if !poured.is_empty() {
        rest.push(poured);
    }
    rest
}

/// The board's PHYSICAL ratsnest: one edge per still-needed connection, where
/// "connected" means joined by copper the router laid (tracks/vias) or a zone
/// island a pad physically sits in. This is the view the ROUTER and autoroute
/// consume — it must reflect real copper so they know what work remains.
///
/// For the agent-facing COMPLETION metric (does the board read as done?), the
/// pour-aware variant [`ratsnest_completion`] additionally treats a net's whole
/// pour as one node (§6.1/§6.2); `status` uses that.
pub fn ratsnest(board: &Board) -> Vec<RatEdge> {
    ratsnest_inner(board, false)
}

/// The pour-aware ratsnest used by the completion metric: like [`ratsnest`] but
/// every pad tied into its net's POUR collapses to one node, so a net held
/// together by its pour (even across disjoint islands / clearance voids) shows
/// no ratsnest edges. `status`/`net_unconnected` report this so a pour-connected
/// pad counts as connected (§6.1/§6.2).
pub fn ratsnest_completion(board: &Board) -> Vec<RatEdge> {
    ratsnest_inner(board, true)
}

fn ratsnest_inner(board: &Board, merge_pour: bool) -> Vec<RatEdge> {
    let mut data = ConnectivityData::build(board);
    // The shared real-net pad grouping (was the local `pads_by_net`). [review A4]
    let index = NetIndex::build(board);
    let mut nets: Vec<(i32, &Vec<(usize, usize)>)> =
        index.pads_by_net().iter().map(|(&n, pads)| (n, pads)).collect();
    nets.sort_by_key(|(n, _)| *n);
    let mut out = Vec::new();
    for (net, pads) in nets {
        if pads.len() < 2 {
            continue;
        }
        let mut clusters = cluster_pads(&mut data, pads);
        if merge_pour {
            // Collapse all pour-tied clusters into one: a net held together by
            // its pour (even across disjoint islands) is electrically complete.
            clusters = merge_pour_clusters(board, net, clusters);
        }
        if clusters.len() < 2 {
            continue;
        }
        out.extend(mst_edges(board, net, &index.code_name(net), &clusters));
    }
    out
}

/// Are two pads physically connected (same cluster)?
// Part of the connectivity helper surface for later harness phases (inspect /
// per-pad queries); not yet wired to a command. [review A9]
#[allow(dead_code)]
pub fn connected(board: &Board, a: BoardItemRef, b: BoardItemRef) -> bool {
    let mut data = ConnectivityData::build(board);
    data.connected_items(a, 0).contains(&b)
}
