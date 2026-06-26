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

/// The board's PHYSICAL ratsnest: one edge per still-needed connection, where
/// "connected" means joined by copper the router laid (tracks/vias) or a FILLED
/// zone island a pad physically sits in (KiCad cluster connectivity). Used by the
/// router/autoroute AND by `status`/`drc` alike — so a pad the pour does NOT
/// physically reach (a boxed-in / knocked-out island) is honestly reported open,
/// never masked. (An earlier "pour-aware completion" variant that counted a pad
/// connected merely for sitting inside a zone OUTLINE was removed: it hid
/// genuinely-floating pads such as a stranded GND, which `status` must surface.)
pub fn ratsnest(board: &Board) -> Vec<RatEdge> {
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
        let clusters = cluster_pads(&mut data, pads);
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
