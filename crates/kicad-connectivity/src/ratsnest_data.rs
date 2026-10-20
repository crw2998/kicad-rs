//! `RN_NET`: per-net ratsnest via Delaunay triangulation + Kruskal MST.
//!
//! Port of `pcbnew/ratsnest/ratsnest_data.cpp`. Uses the `delaunator` crate
//! (the C++ also uses delaunator). Anchors are referenced by index into a
//! flat node table built from the cluster anchors.

use kicad_math::vector2d::Vector2I;

/// A ratsnest node: a position plus the cluster it belongs to (for weighting).
#[derive(Debug, Clone)]
pub struct RnNode {
    pub pos: Vector2I,
    /// Cluster id (used to weight chain edges and detect already-connected).
    pub cluster: usize,
    /// True if this node may not be a ratsnest target.
    pub no_line: bool,
    pub tag: i32,
}

/// A ratsnest edge between two node indices.
#[derive(Debug, Clone)]
pub struct RnEdge {
    pub source: usize,
    pub target: usize,
    pub weight: u32,
    pub visible: bool,
}

impl RnEdge {
    fn new(source: usize, target: usize, weight: u32) -> Self {
        RnEdge {
            source,
            target,
            weight,
            visible: true,
        }
    }
}

/// `RN_NET` — the ratsnest for a single net.
#[derive(Debug, Default)]
pub struct RnNet {
    pub nodes: Vec<RnNode>,
    /// Pre-defined zero-weight edges within a cluster (board edges).
    pub board_edges: Vec<RnEdge>,
    /// The computed ratsnest edges (unconnected links).
    pub rn_edges: Vec<RnEdge>,
    pub dirty: bool,
}

impl RnNet {
    pub fn new() -> Self {
        RnNet {
            dirty: true,
            ..Default::default()
        }
    }

    pub fn clear(&mut self) {
        self.nodes.clear();
        self.board_edges.clear();
        self.rn_edges.clear();
        self.dirty = true;
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// `RN_NET::AddCluster` — add anchors of a cluster as nodes, with intra-
    /// cluster zero-weight board edges linking them.
    pub fn add_cluster_nodes(&mut self, anchors: &[(Vector2I, bool)], cluster_id: usize) {
        let mut first: Option<usize> = None;
        for &(pos, no_line) in anchors {
            let idx = self.nodes.len();
            self.nodes.push(RnNode {
                pos,
                cluster: cluster_id,
                no_line,
                tag: -1,
            });
            match first {
                Some(f) => {
                    if self.nodes[f].pos != pos {
                        self.board_edges.push(RnEdge::new(f, idx, 0));
                    }
                }
                None => first = Some(idx),
            }
        }
    }

    /// `RN_NET::UpdateNet` -> `compute`.
    pub fn update_net(&mut self) {
        self.compute();
        self.dirty = false;
    }

    fn compute(&mut self) {
        let n = self.nodes.len();
        if n <= 2 {
            self.rn_edges.clear();
            if self.board_edges.is_empty() && n == 2 {
                self.nodes[0].tag = 0;
                self.nodes[1].tag = 1;
                self.rn_edges.push(RnEdge::new(0, 1, 0));
            } else {
                for node in &mut self.nodes {
                    node.tag = 0;
                }
            }
            return;
        }

        let mut tri_edges = self.triangulate();
        for e in &self.board_edges {
            tri_edges.push(e.clone());
        }
        // Sort by weight (mirror std::sort with operator< on weight).
        tri_edges.sort_by_key(|e| e.weight);
        self.kruskal_mst(&tri_edges);
    }

    /// Mirror `TRIANGULATOR_STATE::Triangulate`.
    fn triangulate(&self) -> Vec<RnEdge> {
        let mut edges: Vec<RnEdge> = Vec::new();

        // Build a stable, position-sorted list of nodes (mirror the multiset
        // ordered by CN_PTR_CMP: x then y). Keep all duplicates for chains.
        let mut order: Vec<usize> = (0..self.nodes.len()).collect();
        order.sort_by(|&a, &b| {
            let pa = self.nodes[a].pos;
            let pb = self.nodes[b].pos;
            (pa.x, pa.y).cmp(&(pb.x, pb.y))
        });

        // Deduplicate positions into `anchors`; remember chains of coincident
        // nodes for the per-position zero/one weight links.
        let mut anchors: Vec<usize> = Vec::new();
        let mut chains: Vec<Vec<usize>> = Vec::new();
        let mut prev_pos: Option<Vector2I> = None;
        for &idx in &order {
            let pos = self.nodes[idx].pos;
            if prev_pos != Some(pos) {
                anchors.push(idx);
                chains.push(Vec::new());
                prev_pos = Some(pos);
            }
            chains.last_mut().unwrap().push(idx);
        }

        let add_edge = |edges: &mut Vec<RnEdge>, a: usize, b: usize| {
            let pa = self.nodes[a].pos;
            let pb = self.nodes[b].pos;
            let dx = (pa.x - pb.x) as i64;
            let dy = (pa.y - pb.y) as i64;
            let w = (((dx * dx + dy * dy) as f64).sqrt()).round() as u32;
            edges.push(RnEdge::new(a, b, w));
        };

        if anchors.is_empty() {
            return edges;
        } else if anchors.len() == 1 {
            // All same position; nothing to triangulate. (Layer-aware linking is
            // dropped: in a single net the cluster board-edges already connect.)
            return edges;
        } else if are_collinear(&anchors, &self.nodes) {
            for i in 0..anchors.len() - 1 {
                add_edge(&mut edges, anchors[i], anchors[i + 1]);
            }
        } else {
            let mut coords: Vec<f64> = Vec::with_capacity(anchors.len() * 2);
            for &a in &anchors {
                coords.push(self.nodes[a].pos.x as f64);
                coords.push(self.nodes[a].pos.y as f64);
            }
            let tri = delaunator::triangulate(&to_points(&coords));
            let t = &tri.triangles;
            let mut i = 0;
            while i < t.len() {
                add_edge(&mut edges, anchors[t[i]], anchors[t[i + 1]]);
                add_edge(&mut edges, anchors[t[i + 1]], anchors[t[i + 2]]);
                add_edge(&mut edges, anchors[t[i + 2]], anchors[t[i]]);
                i += 3;
            }
            for (i, &he) in tri.halfedges.iter().enumerate() {
                if he == delaunator::EMPTY {
                    continue;
                }
                add_edge(&mut edges, anchors[t[i]], anchors[t[he]]);
            }
        }

        // Per-position chains: connect coincident nodes weighted by cluster.
        for chain in &chains {
            if chain.len() < 2 {
                continue;
            }
            let mut sorted = chain.clone();
            sorted.sort_by_key(|&n| self.nodes[n].cluster);
            for j in 1..sorted.len() {
                let prev = sorted[j - 1];
                let cur = sorted[j];
                let weight = if self.nodes[prev].cluster != self.nodes[cur].cluster {
                    1
                } else {
                    0
                };
                edges.push(RnEdge::new(prev, cur, weight));
            }
        }

        edges
    }

    /// `RN_NET::kruskalMST`.
    fn kruskal_mst(&mut self, edges: &[RnEdge]) {
        let mut dset = DisjointSet::new(self.nodes.len());
        self.rn_edges.clear();
        for (i, node) in self.nodes.iter_mut().enumerate() {
            node.tag = i as i32;
        }
        for e in edges {
            if dset.unite(e.source, e.target) && e.weight > 0 {
                self.rn_edges.push(e.clone());
            }
        }
    }
}

fn to_points(coords: &[f64]) -> Vec<delaunator::Point> {
    coords
        .as_chunks::<2>().0.iter()
        .map(|c| delaunator::Point { x: c[0], y: c[1] })
        .collect()
}

fn are_collinear(anchors: &[usize], nodes: &[RnNode]) -> bool {
    if anchors.len() <= 2 {
        return true;
    }
    let p0 = nodes[anchors[0]].pos;
    let v0 = Vector2I::new(nodes[anchors[1]].pos.x - p0.x, nodes[anchors[1]].pos.y - p0.y);
    for &a in &anchors[2..] {
        let p = nodes[a].pos;
        let v1x = (p.x - p0.x) as i64;
        let v1y = (p.y - p0.y) as i64;
        let cross = (v0.x as i64) * v1y - (v0.y as i64) * v1x;
        if cross != 0 {
            return false;
        }
    }
    true
}

struct DisjointSet {
    data: Vec<usize>,
    depth: Vec<u32>,
}

impl DisjointSet {
    fn new(size: usize) -> Self {
        DisjointSet {
            data: (0..size).collect(),
            depth: vec![0; size],
        }
    }

    fn find(&mut self, mut v: usize) -> usize {
        let mut root = v;
        while self.data[root] != root {
            root = self.data[root];
        }
        while self.data[v] != v {
            let next = self.data[v];
            self.data[v] = root;
            v = next;
        }
        root
    }

    fn unite(&mut self, a: usize, b: usize) -> bool {
        let a = self.find(a);
        let b = self.find(b);
        if a == b {
            return false;
        }
        if self.depth[a] < self.depth[b] {
            self.data[a] = b;
        } else {
            self.data[b] = a;
            if self.depth[a] == self.depth[b] {
                self.depth[a] += 1;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(x: i32, y: i32, cluster: usize) -> RnNode {
        RnNode {
            pos: Vector2I::new(x, y),
            cluster,
            no_line: false,
            tag: -1,
        }
    }

    #[test]
    fn two_node_net_yields_single_edge() {
        // Mirror RN_NET::compute special-case n==2 with no board edges.
        let mut net = RnNet::new();
        net.nodes.push(node(0, 0, 0));
        net.nodes.push(node(1000, 0, 1));
        net.update_net();
        assert_eq!(net.rn_edges.len(), 1, "exactly one ratsnest link expected");
    }

    #[test]
    fn fully_connected_cluster_has_no_ratsnest() {
        // A single cluster: all nodes share cluster id, board edges link them,
        // so the MST yields no positive-weight (visible) ratsnest edges.
        let mut net = RnNet::new();
        let anchors = [
            (Vector2I::new(0, 0), false),
            (Vector2I::new(1000, 0), false),
            (Vector2I::new(0, 1000), false),
            (Vector2I::new(1000, 1000), false),
        ];
        net.add_cluster_nodes(&anchors, 0);
        net.update_net();
        assert_eq!(
            net.rn_edges.len(),
            0,
            "single fully-connected cluster has no unconnected links"
        );
    }

    #[test]
    fn two_clusters_yield_one_ratsnest_edge() {
        // Two clusters of the same net should produce exactly one link.
        let mut net = RnNet::new();
        net.add_cluster_nodes(
            &[
                (Vector2I::new(0, 0), false),
                (Vector2I::new(1000, 0), false),
            ],
            0,
        );
        net.add_cluster_nodes(
            &[
                (Vector2I::new(0, 5000), false),
                (Vector2I::new(1000, 5000), false),
            ],
            1,
        );
        net.update_net();
        assert_eq!(
            net.rn_edges.len(),
            1,
            "two clusters of one net => one ratsnest link"
        );
    }

    #[test]
    fn collinear_nodes_chain_without_panic() {
        // The Delaunay degenerate (collinear) path must not panic and must
        // connect the chain.
        let mut net = RnNet::new();
        for k in 0..5 {
            net.nodes.push(node(k * 1000, 0, k as usize));
        }
        net.update_net();
        // 5 distinct clusters in a line => 4 links.
        assert_eq!(net.rn_edges.len(), 4);
    }
}
