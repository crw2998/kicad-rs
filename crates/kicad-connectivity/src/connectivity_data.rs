//! `CONNECTIVITY_DATA`: the public connectivity API.
//!
//! Port of `pcbnew/connectivity/connectivity_data.cpp` (the parts that don't
//! require an editable board). Builds the algo, propagates nets, computes the
//! ratsnest, and exposes queries.

use std::collections::HashMap;

use kicad_pcb::board::Board;
use kicad_pcb::layer_ids::PcbLayerId;

use crate::board_index::{BoardItemRef, ItemKind};
use crate::cluster::CnCluster;
use crate::connectivity_algo::{ClusterSearchMode, ConnectivityAlgo, IsolatedIslands};
use crate::connectivity_items::CnItemId;
use crate::ratsnest_data::RnNet;

/// Flags for `GetConnectedItems`.
pub const IGNORE_NETS: i32 = 0x0001;
pub const EXCLUDE_ZONES: i32 = 0x0002;

pub struct ConnectivityData<'b> {
    algo: ConnectivityAlgo<'b>,
    nets: Vec<RnNet>,
    netcode_map: HashMap<i32, String>,
    /// Has the per-net ratsnest (`m_nets`) been computed? Always `true` after
    /// [`ConnectivityData::build`]; `false` after
    /// [`ConnectivityData::build_without_ratsnest`] until
    /// [`ConnectivityData::ensure_ratsnest`].
    ratsnest_built: bool,
}

impl<'b> ConnectivityData<'b> {
    /// `CONNECTIVITY_DATA::Build`: connection search, net propagation and the
    /// full ratsnest (one `RN_NET` MST per net).
    pub fn build(board: &'b Board) -> Self {
        let t0 = std::time::Instant::now();
        let mut data = Self::new_unbuilt(board);
        let t1 = std::time::Instant::now();
        data.algo.propagate_nets();
        let t2 = std::time::Instant::now();
        data.update_ratsnest();
        trace_build(&data, "full", [t0, t1, t2]);
        data
    }

    /// `Build` without the ratsnest: the connection search and net
    /// propagation (`PropagateNets`) run exactly as in
    /// [`ConnectivityData::build`], but the per-net `RN_NET` construction
    /// (delaunay + Kruskal MST over every net's cluster anchors) is skipped.
    ///
    /// Everything that reads the connection graph or the propagated nets —
    /// [`connected_items`](Self::connected_items),
    /// [`resolved_net`](Self::resolved_net),
    /// [`is_connected_on_layer`](Self::is_connected_on_layer),
    /// [`fill_isolated_islands`](Self::fill_isolated_islands),
    /// [`test_track_endpoint_dangling`](Self::test_track_endpoint_dangling),
    /// [`algo`](Self::algo) — answers exactly as after `build`. The ratsnest
    /// queries ([`ratsnest_for_net`](Self::ratsnest_for_net),
    /// [`unconnected_count`](Self::unconnected_count),
    /// [`node_count`](Self::node_count)) panic until
    /// [`ensure_ratsnest`](Self::ensure_ratsnest) has run; calling it yields
    /// the same ratsnest `build` would have (the ratsnest is a pure function
    /// of the propagated graph, which none of the queries above changes —
    /// only direct [`algo_mut`](Self::algo_mut) edits could).
    ///
    /// Not in KiCad (its `CONNECTIVITY_DATA` is long-lived and updated
    /// incrementally); this port rebuilds per query, so callers that only ask
    /// "are these connected?" should not pay for every net's MST.
    pub fn build_without_ratsnest(board: &'b Board) -> Self {
        let t0 = std::time::Instant::now();
        let mut data = Self::new_unbuilt(board);
        let t1 = std::time::Instant::now();
        data.algo.propagate_nets();
        let t2 = std::time::Instant::now();
        trace_build(&data, "no-ratsnest", [t0, t1, t2]);
        data
    }

    fn new_unbuilt(board: &'b Board) -> Self {
        let algo = ConnectivityAlgo::build(board);
        let mut data = ConnectivityData {
            algo,
            nets: Vec::new(),
            netcode_map: HashMap::new(),
            ratsnest_built: false,
        };
        data.refresh_netcode_map(board);
        data
    }

    /// Compute the ratsnest if this instance came from
    /// [`ConnectivityData::build_without_ratsnest`] (no-op otherwise).
    pub fn ensure_ratsnest(&mut self) {
        if !self.ratsnest_built {
            self.update_ratsnest();
        }
    }

    fn assert_ratsnest(&self) {
        assert!(
            self.ratsnest_built,
            "ConnectivityData ratsnest queried but not built: use \
             ConnectivityData::build or call ensure_ratsnest() first"
        );
    }

    fn refresh_netcode_map(&mut self, board: &Board) {
        self.netcode_map.clear();
        for net in board.net_info.iter() {
            self.netcode_map
                .insert(net.net_code, net.net_name.clone());
        }
    }

    /// `internalRecalculateRatsnest`.
    pub fn recalculate_ratsnest(&mut self) {
        self.algo.propagate_nets();
        self.update_ratsnest();
    }

    /// The ratsnest half of `internalRecalculateRatsnest` (everything after
    /// `PropagateNets`).
    fn update_ratsnest(&mut self) {
        let last_net = self.algo.net_count();
        if last_net >= self.nets.len() {
            let prev = self.nets.len();
            self.nets.resize_with(last_net + 1, RnNet::new);
            for n in &mut self.nets[prev..] {
                *n = RnNet::new();
            }
        } else {
            for n in &mut self.nets[last_net..] {
                n.clear();
            }
        }

        // Snapshot clusters (ratsnest mode) then add to nets.
        let clusters: Vec<CnCluster> = self
            .algo
            .search_clusters(ClusterSearchMode::Ratsnest, false, -1);

        for net in 0..last_net {
            if self.algo.is_net_dirty(net as i32) {
                if let Some(rn) = self.nets.get_mut(net) {
                    rn.clear();
                }
            }
        }

        for c in &clusters {
            let net = c.origin_net;
            if net < 0 {
                continue;
            }
            // Don't add intentionally-kept single-island orphans.
            if c.is_orphaned() && c.size() == 1 {
                let only = c.items[0];
                if self.algo.list.items[only].kind == ItemKind::Zone {
                    continue;
                }
            }
            if self.algo.is_net_dirty(net) {
                self.add_ratsnest_cluster(net as usize, c);
            }
        }

        self.algo.clear_dirty_flags();

        // Update ratsnest for nets 1.. with nodes.
        for net in &mut self.nets {
            if net.dirty && net.node_count() > 0 {
                net.update_net();
            }
        }
        self.ratsnest_built = true;
    }

    fn add_ratsnest_cluster(&mut self, net: usize, cluster: &CnCluster) {
        // Build the per-cluster anchor list (mirror RN_NET::AddCluster: zone
        // items contribute 1 anchor, others contribute all anchors).
        let cluster_id = net * 1_000_003 + cluster.items.first().copied().unwrap_or(0);
        let mut anchors: Vec<(kicad_math::vector2d::Vector2I, bool)> = Vec::new();
        for &id in &cluster.items {
            let it = &self.algo.list.items[id];
            let n_anchors = if it.zone.is_some() {
                1.min(it.anchors.len())
            } else {
                it.anchors.len()
            };
            for &a in it.anchors.iter().take(n_anchors) {
                let anchor = &self.algo.list.anchors[a];
                anchors.push((anchor.pos, anchor.no_line));
            }
        }
        if let Some(rn) = self.nets.get_mut(net) {
            rn.add_cluster_nodes(&anchors, cluster_id);
        }
    }

    // ----- queries -----

    /// `GetNetCount`.
    pub fn net_count(&self) -> usize {
        self.algo.net_count()
    }

    /// `GetRatsnestForNet`.
    pub fn ratsnest_for_net(&self, net: i32) -> Option<&RnNet> {
        self.assert_ratsnest();
        if net < 0 {
            return None;
        }
        self.nets.get(net as usize)
    }

    /// `GetUnconnectedCount`.
    pub fn unconnected_count(&self, visible_only: bool) -> usize {
        self.assert_ratsnest();
        let mut count = 0;
        for net in &self.nets {
            for e in &net.rn_edges {
                if e.visible || !visible_only {
                    count += 1;
                }
            }
        }
        count
    }

    /// `GetNodeCount`.
    pub fn node_count(&self, net: i32) -> usize {
        self.assert_ratsnest();
        if net < 0 {
            self.nets.iter().map(|n| n.node_count()).sum()
        } else {
            self.nets.get(net as usize).map(|n| n.node_count()).unwrap_or(0)
        }
    }

    /// `HasNetNameForNetCode` / `GetNetNameForNetCode`.
    pub fn net_name_for_code(&self, code: i32) -> Option<&str> {
        self.netcode_map.get(&code).map(|s| s.as_str())
    }

    /// Resolved (propagated) net of a board item.
    pub fn resolved_net(&self, item: BoardItemRef) -> Option<i32> {
        let ids = self.algo.item_map.get(&item)?;
        ids.first().map(|&id| self.algo.list.net_of[id])
    }

    /// `GetConnectedItems`.
    pub fn connected_items(&mut self, item: BoardItemRef, flags: i32) -> Vec<BoardItemRef> {
        let mode = if flags & IGNORE_NETS != 0 {
            ClusterSearchMode::Propagate
        } else {
            ClusterSearchMode::ConnectivityCheck
        };
        let single_net = if flags & IGNORE_NETS != 0 {
            -1
        } else {
            self.algo.access.net_code(item)
        };
        let clusters =
            self.algo
                .search_clusters(mode, flags & EXCLUDE_ZONES != 0, single_net);

        let target_ids: Vec<CnItemId> = self
            .algo
            .item_map
            .get(&item)
            .cloned()
            .unwrap_or_default();

        let mut out: Vec<BoardItemRef> = Vec::new();
        for cl in &clusters {
            if cl.items.iter().any(|id| target_ids.contains(id)) {
                for &id in &cl.items {
                    if self.algo.list.items[id].valid {
                        out.push(self.algo.list.items[id].parent);
                    }
                }
            }
        }
        out
    }

    /// `IsConnectedOnLayer` (simplified: any same-net connected item present on
    /// `layer`, excluding self/footprint-internal). Returns whether the item is
    /// connected to anything else on that layer.
    pub fn is_connected_on_layer(&self, item: BoardItemRef, layer: PcbLayerId) -> bool {
        let ids = match self.algo.item_map.get(&item) {
            Some(v) => v,
            None => return false,
        };
        let li = if layer == PcbLayerId::BCu {
            i32::MAX
        } else {
            layer.as_i32()
        };
        let net = self.algo.access.net_code(item);
        for &cid in ids {
            for &conn in &self.algo.list.items[cid].connected {
                let c = &self.algo.list.items[conn];
                if c.valid
                    && c.start_layer <= li
                    && c.end_layer >= li
                    && self.algo.list.net(conn) == net
                    && c.parent != item
                {
                    return true;
                }
            }
        }
        false
    }

    /// `FillIsolatedIslandsMap`.
    pub fn fill_isolated_islands(&mut self) -> HashMap<(usize, PcbLayerId), IsolatedIslands> {
        self.algo.fill_isolated_islands()
    }

    /// `CONNECTIVITY_DATA::TestTrackEndpointDangling` — `Some(pos)` if the
    /// track/arc/via has a dangling (unconnected) endpoint.
    pub fn test_track_endpoint_dangling(
        &mut self,
        item: BoardItemRef,
        ignore_tracks_in_pads: bool,
    ) -> Option<kicad_math::vector2d::Vector2I> {
        self.algo
            .test_track_endpoint_dangling(item, ignore_tracks_in_pads)
    }

    /// Borrow the underlying algo (for from-to cache / advanced queries).
    pub fn algo(&self) -> &ConnectivityAlgo<'b> {
        &self.algo
    }

    pub fn algo_mut(&mut self) -> &mut ConnectivityAlgo<'b> {
        &mut self.algo
    }
}

/// `KICAD_RS_CONN_TRACE=1`: one stderr line per `ConnectivityData` build —
/// constructor kind, item count and the time spent creating the items, in the
/// connection search + net propagation, and in the ratsnest. Diagnostics only
/// (used to count and time builds per command); never changes a result.
fn trace_build(data: &ConnectivityData, kind: &str, [t0, t1, t2]: [std::time::Instant; 3]) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var_os("KICAD_RS_CONN_TRACE").is_some_and(|v| v != "0")) {
        return;
    }
    let t3 = std::time::Instant::now();
    eprintln!(
        "[conn-trace] ConnectivityData::build {kind}: {} items, items {:.3}s, search+propagate {:.3}s, ratsnest {:.3}s",
        data.algo.list.items.len(),
        (t1 - t0).as_secs_f64(),
        (t2 - t1).as_secs_f64(),
        (t3 - t2).as_secs_f64(),
    );
}
