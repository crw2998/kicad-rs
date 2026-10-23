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
        // H3.1 — the UNIQUE pin token (`S1#2` when the footprint has four pads
        // numbered `S1`), not the bare number. The ratsnest and `autoroute`
        // resolve an edge's ends through `find_pad(refdes, pin)`, which used to
        // land on the FIRST pad with that number whichever end the edge named —
        // so a batch could route the wrong shield pad and report success. This
        // token round-trips through `find_pad` and is exactly what
        // `route --from/--to` accepts.
        pin: crate::load::pad_pin_token(board, f, p),
        f,
        p,
        x_mm: iu_mm(pos.x),
        y_mm: iu_mm(pos.y),
    }
}

/// A pad's CANONICAL identity key — `(refdes, pin)` — the stable order every
/// ratsnest tie-break and edge orientation is keyed on (D1c). File order and hash
/// order both vary for the same electrical board; the ref.pin names do not. It is
/// the same `(refdes, pin)` lexicographic order `route` canonicalises a plain
/// `--from/--to` pair by, so an emitted edge `a -> b` is already in `route`'s
/// canonical direction.
fn pad_key(board: &Board, (f, p): PadIx) -> (&str, &str) {
    (board.footprints[f].reference(), board.footprints[f].pads[p].number.as_str())
}

/// Group a net's pads into the clusters they physically form (copper-connected).
///
/// DETERMINISM (D1c): the seed of each cluster used to come from
/// `HashSet::iter().next()`, whose order is randomised per process, so the
/// CLUSTER ORDER — and through Prim's root + first-wins ties, the chosen edges and
/// their a/b orientation — changed between identical read-only calls. Seeds are
/// now taken in canonical pad-key order (and each cluster's pads are kept in that
/// order), so the clusters come out in a fixed order that depends only on the
/// board's electrical content.
fn cluster_pads(
    board: &Board,
    data: &mut ConnectivityData,
    pads: &[(usize, usize)],
) -> Vec<Vec<(usize, usize)>> {
    let mut ordered: Vec<PadIx> = pads.to_vec();
    ordered.sort_by(|&x, &y| pad_key(board, x).cmp(&pad_key(board, y)).then(x.cmp(&y)));
    let mut assigned: HashSet<PadIx> = HashSet::with_capacity(ordered.len());
    let mut clusters = Vec::new();
    for &seed in &ordered {
        if assigned.contains(&seed) {
            continue;
        }
        let conn = data.connected_items(BoardItemRef::Pad(seed.0, seed.1), 0);
        let in_cluster: Vec<PadIx> = ordered
            .iter()
            .copied()
            .filter(|&(f, p)| {
                !assigned.contains(&(f, p))
                    && ((f, p) == seed || conn.contains(&BoardItemRef::Pad(f, p)))
            })
            .collect();
        assigned.extend(in_cluster.iter().copied());
        clusters.push(in_cluster);
    }
    clusters
}

/// Is candidate `(d, a, b)` strictly better than the incumbent `best`? Shorter
/// distance wins; an EXACT distance tie (common on symmetric placements — the
/// IU→mm conversion is exact for equal integer deltas) is broken by the canonical
/// pad keys of the candidate pair (smaller key first, then the other end), never
/// by iteration order. [D1c]
fn better_pair(board: &Board, d: f64, a: PadIx, b: PadIx, best: Option<PadPairDist>) -> bool {
    let Some((ba, bb, bd)) = best else { return true };
    if d != bd {
        return d < bd;
    }
    let canon = |x: PadIx, y: PadIx| {
        let (kx, ky) = (pad_key(board, x), pad_key(board, y));
        if kx <= ky { (kx, ky) } else { (ky, kx) }
    };
    canon(a, b) < canon(ba, bb)
}

/// The closest pad-pair between two clusters (for a short ratsnest line).
fn closest_pair(
    board: &Board,
    a: &[PadIx],
    b: &[PadIx],
) -> PadPairDist {
    let mut best: Option<PadPairDist> = None;
    for &pa in a {
        let pca = pad_pos(board, pa.0, pa.1);
        for &pb in b {
            let pcb = pad_pos(board, pb.0, pb.1);
            let dx = iu_mm(pca.x - pcb.x);
            let dy = iu_mm(pca.y - pcb.y);
            let d = (dx * dx + dy * dy).sqrt();
            if better_pair(board, d, pa, pb, best) {
                best = Some((pa, pb, d));
            }
        }
    }
    best.unwrap_or((a[0], b[0], f64::INFINITY))
}

/// Prim's MST over clusters (closest-pair distance), one ratsnest edge per
/// tree edge — the minimal set of connections that would join the net.
///
/// Deterministic (D1c): the root is `clusters[0]`, which `cluster_pads` makes
/// the cluster holding the canonically-smallest pad; ties between candidate tree
/// edges are broken by the canonical pad keys (`better_pair`), and each emitted
/// edge is ORIENTED so `a` is the canonically-smaller pad. The edge set and every
/// edge's direction therefore depend only on the board, not on hash or file order.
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
                if better_pair(board, d, pa, pb, best) {
                    best = Some((pa, pb, d));
                    best_j = j;
                }
            }
        }
        if let Some((pa, pb, d)) = best {
            in_tree[best_j] = true;
            let (pa, pb) = if pad_key(board, pb) < pad_key(board, pa) { (pb, pa) } else { (pa, pb) };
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
    let mut data = ConnectivityData::build_without_ratsnest(board);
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
        let clusters = cluster_pads(board, &mut data, pads);
        if clusters.len() < 2 {
            continue;
        }
        out.extend(mst_edges(board, net, &index.code_name(net), &clusters));
    }
    out
}

/// [R3-48] Every multi-pad net's ELECTRICALLY SEPARATE pieces: net code →
/// the pad clusters it physically forms (the same `cluster_pads` grouping the
/// ratsnest is built from, so the two can never disagree). Each cluster lists
/// its pads as `REF.PIN` tokens (the unique form `route` accepts); clusters are
/// ordered LARGEST first (ties: canonical pad order), so cluster 0 is the net's
/// main body and the rest are the pieces that still have to be joined to it.
/// Nets already in one piece are included with a single cluster.
pub fn net_clusters(board: &Board) -> std::collections::BTreeMap<i32, Vec<Vec<String>>> {
    let mut data = ConnectivityData::build_without_ratsnest(board);
    let index = NetIndex::build(board);
    let mut out = std::collections::BTreeMap::new();
    for (&net, pads) in index.pads_by_net().iter() {
        if pads.len() < 2 {
            continue;
        }
        let mut clusters: Vec<Vec<String>> = cluster_pads(board, &mut data, pads)
            .into_iter()
            .map(|c| {
                c.into_iter()
                    .map(|(f, p)| {
                        format!(
                            "{}.{}",
                            board.footprints[f].reference(),
                            crate::load::pad_pin_token(board, f, p)
                        )
                    })
                    .collect()
            })
            .collect();
        // Stable: equal-size clusters keep `cluster_pads`' canonical order.
        clusters.sort_by_key(|c| std::cmp::Reverse(c.len()));
        out.insert(net, clusters);
    }
    out
}

/// Are two pads physically connected (same cluster)?
// Part of the connectivity helper surface for later harness phases (inspect /
// per-pad queries); not yet wired to a command. [review A9]
#[allow(dead_code)]
pub fn connected(board: &Board, a: BoardItemRef, b: BoardItemRef) -> bool {
    let mut data = ConnectivityData::build_without_ratsnest(board);
    data.connected_items(a, 0).contains(&b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Board {
        let path = format!("{}/tests/fixtures/{name}.kicad_pcb", env!("CARGO_MANIFEST_DIR"));
        let bytes = std::fs::read(&path).expect("fixture");
        kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&bytes, &path).expect("parse fixture")
    }

    /// `(net, a ref.pin, b ref.pin, len)` — an edge's identity, independent of
    /// footprint indices.
    fn sig(edges: &[RatEdge]) -> Vec<(String, String, String, String)> {
        edges
            .iter()
            .map(|e| {
                (
                    e.net_name.clone(),
                    format!("{}.{}", e.a.refdes, e.a.pin),
                    format!("{}.{}", e.b.refdes, e.b.pin),
                    format!("{:.6}", e.len_mm),
                )
            })
            .collect()
    }

    /// D1c — the ratsnest depends only on the board's electrical content: the
    /// same board with its footprints stored in REVERSE file order yields the same
    /// edges, in the same order, with the same a/b orientation; repeated calls are
    /// identical; and every edge is oriented canonically (a < b by ref.pin). Before
    /// the fix cluster seeds came from `HashSet` iteration order, so neither held.
    #[test]
    fn ratsnest_is_canonical_and_file_order_independent() {
        let board = fixture("partial");
        let first = sig(&ratsnest(&board));
        assert!(first.len() >= 10, "fixture sanity: partial has open connections ({})", first.len());
        for _ in 0..5 {
            assert_eq!(sig(&ratsnest(&board)), first, "repeated ratsnest calls must be identical");
        }
        let mut reversed = board.clone();
        reversed.footprints.reverse();
        assert_eq!(
            sig(&ratsnest(&reversed)),
            first,
            "footprint file order must not change the ratsnest edges, order or orientation"
        );
        let edges = ratsnest(&board);
        for e in &edges {
            assert!(
                (e.a.refdes.as_str(), e.a.pin.as_str()) < (e.b.refdes.as_str(), e.b.pin.as_str()),
                "edge must be oriented a < b: {}.{} -> {}.{}",
                e.a.refdes, e.a.pin, e.b.refdes, e.b.pin
            );
        }
    }
}
