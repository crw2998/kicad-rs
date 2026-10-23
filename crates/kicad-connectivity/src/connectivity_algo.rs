//! `CN_CONNECTIVITY_ALGO` + `CN_VISITOR`.
//!
//! Port of `pcbnew/connectivity/connectivity_algo.{h,cpp}`. The board is
//! immutable here; propagation writes resolved nets into [`CnList::net_of`]
//! rather than mutating the board (documented deviation).

use std::collections::HashMap;
use std::sync::OnceLock;

use kicad_math::box2::Box2I;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::vector2d::Vector2I;

use kicad_pcb::board::Board;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;

use crate::board_index::{BoardAccess, BoardItemRef, ItemKind};
use crate::cluster::CnCluster;
use crate::connectivity_items::{cn_layer, CnItem, CnItemId, CnList, ZoneLayerData};
use crate::connectivity_rtree::CnRtree;
use crate::effective_shape::{
    arc_effective_shape, pad_effective_shape, pcb_shape_effective_shape, track_effective_shape,
    via_effective_shape, EffectiveShape,
};

/// Cluster search modes (mirror `CN_CONNECTIVITY_ALGO::CLUSTER_SEARCH_MODE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClusterSearchMode {
    Propagate,
    ConnectivityCheck,
    Ratsnest,
}

/// Per-zone-layer isolated-island result (mirror `ISOLATED_ISLANDS`).
#[derive(Debug, Clone, Default)]
pub struct IsolatedIslands {
    pub isolated_outlines: Vec<i32>,
    pub single_connection_outlines: Vec<i32>,
}

pub struct ConnectivityAlgo<'b> {
    pub access: BoardAccess<'b>,
    pub list: CnList,
    /// Map BoardItemRef -> list of CN_ITEM ids (zones have many).
    pub item_map: HashMap<BoardItemRef, Vec<CnItemId>>,
    /// Effective shapes cache, per CN_ITEM, per layer (lazy).
    shape_cache: HashMap<(CnItemId, i32), EffectiveShape>,
    pub dirty_nets: Vec<bool>,
    /// Result of the last `Propagate` search (used by propagate_connections).
    conn_clusters: Vec<CnCluster>,
    /// Result of the last `Ratsnest` search.
    ratsnest_clusters: Vec<CnCluster>,
    /// Use the spatial indexes (`CN_RTREE` for candidate discovery,
    /// `CN_ZONE_LAYER::m_rTree` for zone predicates). `false` only for
    /// [`ConnectivityAlgo::build_reference`], the linear-scan build the
    /// equivalence tests compare against.
    accelerated: bool,
}

impl<'b> ConnectivityAlgo<'b> {
    pub fn build(board: &'b Board) -> Self {
        Self::build_with(board, true)
    }

    /// The same build with every spatial index disabled: candidate discovery
    /// scans all items and zone predicates walk whole islands (the engine as
    /// it was before the indexes). Results must be identical to
    /// [`ConnectivityAlgo::build`]; exists for the equivalence tests.
    #[doc(hidden)]
    pub fn build_reference(board: &'b Board) -> Self {
        Self::build_with(board, false)
    }

    fn build_with(board: &'b Board, accelerated: bool) -> Self {
        let mut algo = ConnectivityAlgo {
            access: BoardAccess::new(board),
            list: CnList::new(),
            item_map: HashMap::new(),
            shape_cache: HashMap::new(),
            dirty_nets: Vec::new(),
            conn_clusters: Vec::new(),
            ratsnest_clusters: Vec::new(),
            accelerated,
        };
        algo.build_items();
        algo.list.dirty = true;
        algo
    }

    fn mark_net_dirty(&mut self, net: i32) {
        if net < 0 {
            return;
        }
        let net = net as usize;
        if self.dirty_nets.len() <= net {
            self.dirty_nets.resize(net + 1, true);
        }
        self.dirty_nets[net] = true;
    }

    pub fn net_count(&self) -> usize {
        self.dirty_nets.len()
    }

    pub fn is_net_dirty(&self, net: i32) -> bool {
        if net < 0 {
            return false;
        }
        self.dirty_nets.get(net as usize).copied().unwrap_or(false)
    }

    pub fn clear_dirty_flags(&mut self) {
        self.dirty_nets.fill(false);
    }

    fn new_item(
        &mut self,
        parent: BoardItemRef,
        can_change_net: bool,
        start_layer: i32,
        end_layer: i32,
        bbox: Box2I,
    ) -> CnItemId {
        let id = self.list.items.len();
        let board_net = self.access.net_code(parent);
        // Mirror `CN_CONNECTIVITY_ALGO::Add` -> `markItemNetAsDirty`: every added
        // connected item marks its net dirty (connectivity_algo.cpp:233). The
        // Rust port previously only marked zone nets, which left `m_dirtyNets`
        // (→ `net_count()`) covering only the lowest nets, so the per-net
        // ratsnest (`RN_NET`) was never built for higher-numbered nets and
        // `UNCONNECTED_ITEMS` under-fired. This only affects the ratsnest/dirty
        // bookkeeping; it does not change `search_clusters`/`connected_items`
        // (the router's cluster path).
        self.mark_net_dirty(board_net);
        self.list.items.push(CnItem {
            parent,
            kind: parent.kind(),
            board_net,
            can_change_net,
            valid: true,
            dirty: true,
            start_layer,
            end_layer,
            bbox,
            anchors: Vec::new(),
            connected: Vec::new(),
            zone: None,
        });
        self.list.net_of.push(board_net);
        self.item_map.entry(parent).or_default().push(id);
        id
    }

    /// Build all CN_ITEMs from the board (mirror `CN_CONNECTIVITY_ALGO::Build`
    /// + `CN_LIST::Add` overloads).
    fn build_items(&mut self) {
        let board = self.access.board;
        let enabled = board.enabled_layers();

        // Zones first (mirror C++ ordering: zone islands, tracks, pads, shapes).
        for (zi, zone) in board.zones.iter().enumerate() {
            if !zone.is_on_copper_layer() {
                continue;
            }
            self.mark_net_dirty(zone.connected.net_code);
            let layerset = and_lsets(&and_lsets(&enabled, &zone.layer_set), &Lset::all_cu());
            for layer in layers_of(&layerset) {
                let filled = match zone.filled_polys_list.get(&layer) {
                    Some(f) => f,
                    None => continue,
                };
                let n = filled.outline_count();
                for j in 0..n {
                    self.add_zone_layer(zi, layer, j, zone.is_teardrop_area(), filled);
                }
            }
        }

        // Tracks / arcs / vias.
        let ntracks = board.tracks.len();
        for i in 0..ntracks {
            self.add_track_item(i);
        }

        // Pads.
        let nfp = board.footprints.len();
        for f in 0..nfp {
            let np = board.footprints[f].pads.len();
            for p in 0..np {
                self.add_pad(f, p);
            }
        }

        // Board copper shapes.
        let nd = board.drawings.len();
        for d in 0..nd {
            if let Some(s) = self.access.shape(d) {
                if s.item.layer.is_copper() {
                    self.add_shape(d);
                }
            }
        }
    }

    fn add_zone_layer(
        &mut self,
        zone: usize,
        layer: PcbLayerId,
        subpoly: i32,
        is_teardrop: bool,
        filled: &ShapePolySet,
    ) {
        let poly = filled.polygon(subpoly);
        if poly.is_empty() {
            return;
        }
        let outline = poly[0].clone();
        let island = ShapePolySet::from_polygon(poly);
        let bbox = outline.bbox(0);
        let cl = cn_layer(layer);
        let net = self.access.zone(zone).connected.net_code;
        let id = self.new_item(BoardItemRef::Zone(zone), false, cl, cl, bbox);
        self.list.items[id].board_net = net;
        self.list.net_of[id] = net;
        self.list.items[id].zone = Some(ZoneLayerData {
            zone,
            subpoly_index: subpoly,
            layer,
            outline: outline.clone(),
            island,
            is_teardrop,
            index: OnceLock::new(),
        });
        // Anchors: every point of the island outline (mirror CN_LIST::Add(ZONE)).
        let pts: Vec<Vector2I> = outline.cpoints().to_vec();
        for pt in pts {
            self.list.add_anchor(id, pt);
        }
    }

    fn add_track_item(&mut self, i: usize) {
        let board = self.access.board;
        use kicad_pcb::board::TrackItem;
        match &board.tracks[i] {
            TrackItem::Track(t) => {
                if !t.item.layer.is_copper() {
                    return;
                }
                let cl = cn_layer(t.item.layer);
                let bbox = seg_bbox(t.start, t.end, t.width);
                let id = self.new_item(BoardItemRef::Track(i), true, cl, cl, bbox);
                self.list.add_anchor(id, t.start);
                self.list.add_anchor(id, t.end);
            }
            TrackItem::Arc(a) => {
                let cl = cn_layer(a.track.item.layer);
                let mut bbox = seg_bbox(a.track.start, a.track.end, a.track.width);
                bbox.merge_point(a.mid);
                let id = self.new_item(BoardItemRef::Arc(i), true, cl, cl, bbox);
                self.list.add_anchor(id, a.track.start);
                self.list.add_anchor(id, a.track.end);
            }
            TrackItem::Via(v) => {
                let (top, bot) = v.layer_pair();
                let start = top
                    .map(cn_layer)
                    .unwrap_or_else(|| cn_layer(PcbLayerId::FCu));
                let end = bot.map(cn_layer).unwrap_or(i32::MAX);
                let w = v.width(top.unwrap_or(PcbLayerId::FCu));
                let bbox = circle_bbox(v.track.start, w / 2);
                let can_change = !v.is_free;
                let id = self.new_item(BoardItemRef::Via(i), can_change, start, end, bbox);
                self.list.add_anchor(id, v.track.start);
            }
        }
    }

    fn add_pad(&mut self, f: usize, p: usize) {
        let pad = self.access.pad(f, p);
        if !pad_is_on_copper(pad) {
            return;
        }
        // Anchors: ShapePos for each unique padstack layer.
        let mut anchor_pts: Vec<Vector2I> = Vec::new();
        for layer in pad.padstack.unique_layers() {
            let sp = crate::effective_shape::pad_shape_pos(pad, layer);
            if !anchor_pts.contains(&sp) {
                anchor_pts.push(sp);
            }
        }
        // Default: pads span F_Cu..B_Cu (mirror CN_LIST::Add(PAD)).
        let mut start = cn_layer(PcbLayerId::FCu);
        let mut end = cn_layer(PcbLayerId::BCu);
        use kicad_pcb::padstack::PadAttrib;
        match pad.attribute {
            PadAttrib::Smd | PadAttrib::Npth | PadAttrib::Conn => {
                let stack = pad.padstack.layer_set.cu_stack();
                if let Some(front) = stack.first() {
                    let cl = cn_layer(*front);
                    start = cl;
                    end = cl;
                }
            }
            _ => {}
        }
        // BBox from anchors + size (approximate, inflated by max dim).
        let bbox = pad_bbox(pad);
        let id = self.new_item(BoardItemRef::Pad(f, p), false, start, end, bbox);
        for pt in anchor_pts {
            self.list.add_anchor(id, pt);
        }
    }

    fn add_shape(&mut self, d: usize) {
        let s = self.access.shape(d).unwrap();
        let cl = cn_layer(s.item.layer);
        let pts = shape_connection_points(s);
        // CN_ITEM bbox = the shape's own bounding box (the C++ CN_ITEM stores
        // the parent's `GetBoundingBox()`), NOT the anchor set: a solid-filled
        // shape anchors at a single centroid, so a pts-derived box would
        // collapse to a point and miss the coarse collision filter.
        let bbox = shape_bounding_box(s);
        let id = self.new_item(BoardItemRef::Shape(d), true, cl, cl, bbox);
        for pt in pts {
            self.list.add_anchor(id, pt);
        }
    }

    // ----- effective shapes (cached) -----

    fn effective_shape(&mut self, id: CnItemId, layer: PcbLayerId) -> &EffectiveShape {
        let key = (id, layer.as_i32());
        if !self.shape_cache.contains_key(&key) {
            let shp = self.compute_effective_shape(id, layer);
            self.shape_cache.insert(key, shp);
        }
        self.shape_cache.get(&key).unwrap()
    }

    fn compute_effective_shape(&self, id: CnItemId, layer: PcbLayerId) -> EffectiveShape {
        let it = &self.list.items[id];
        match it.parent {
            BoardItemRef::Track(i) => track_effective_shape(self.access.track(i)),
            BoardItemRef::Arc(i) => arc_effective_shape(self.access.arc(i).unwrap()),
            BoardItemRef::Via(i) => via_effective_shape(self.access.via(i).unwrap(), layer),
            BoardItemRef::Pad(f, p) => pad_effective_shape(self.access.pad(f, p), layer),
            BoardItemRef::Shape(d) => pcb_shape_effective_shape(self.access.shape(d).unwrap()),
            BoardItemRef::Zone(_) => EffectiveShape::default(),
        }
    }

    // ----- connection search -----

    /// Sequential port of `searchConnections` (the C++ parallel zone-layer
    /// search). NOTE(rayon): the per-item loop is embarrassingly parallel and
    /// is structured to stay rayon-friendly for a later phase.
    pub fn search_connections(&mut self) {
        if !self.list.dirty {
            return;
        }
        let n = self.list.items.len();
        // Deferred via-zone net changes (mirror C++ deferredNetCodes).
        let mut deferred: Vec<(CnItemId, i32)> = Vec::new();

        // `CN_LIST::m_index`: bulk-loaded once — no items are added during
        // the search.
        let rtree = if self.accelerated {
            Some(CnRtree::build(&self.list.items))
        } else {
            None
        };
        let mut candidates: Vec<CnItemId> = Vec::new();

        for i in 0..n {
            if !self.list.items[i].dirty || !self.list.items[i].valid {
                continue;
            }
            match &rtree {
                Some(tree) => tree.query(&self.list.items[i].bbox, &mut candidates),
                None => {
                    candidates.clear();
                    candidates.extend(0..n);
                }
            }
            self.visit_item(i, &candidates, &mut deferred);
        }

        // Apply deferred zone-net changes for vias with no non-zone connections.
        deferred.sort_by_key(|(id, _)| *id);
        let mut last: Option<CnItemId> = None;
        for (cn_item, net_code) in deferred {
            if Some(cn_item) == last {
                continue;
            }
            last = Some(cn_item);
            let has_non_zone = self.list.items[cn_item]
                .connected
                .iter()
                .any(|&c| self.list.items[c].kind != ItemKind::Zone);
            if !has_non_zone {
                self.list.net_of[cn_item] = net_code;
            }
        }

        for it in &mut self.list.items {
            it.dirty = false;
        }
        self.list.dirty = false;
    }

    /// `CN_LIST::FindNearby` + `CN_VISITOR`: one dirty item against its
    /// spatial candidates. `candidates` must be ascending item ids (the R-tree
    /// hits for the item's bbox, or every id for the reference build); the
    /// bbox + layer-range overlap test below is applied either way, so both
    /// sources visit exactly the same pairs in the same order.
    fn visit_item(
        &mut self,
        item: CnItemId,
        candidates: &[CnItemId],
        deferred: &mut Vec<(CnItemId, i32)>,
    ) {
        let (bbox, slayer, elayer) = {
            let it = &self.list.items[item];
            (it.bbox, it.start_layer, it.end_layer)
        };
        for &cand in candidates {
            if cand == item {
                continue;
            }
            let c = &self.list.items[cand];
            if !c.valid {
                continue;
            }
            // Layer range overlap.
            if c.end_layer < slayer || c.start_layer > elayer {
                continue;
            }
            if !c.bbox.intersects(&bbox) {
                continue;
            }
            self.visit_pair(item, cand, deferred);
        }
    }

    /// `CN_VISITOR::operator()` — m_item == `item`, candidate == `cand`.
    fn visit_pair(&mut self, item: CnItemId, cand: CnItemId, deferred: &mut Vec<(CnItemId, i32)>) {
        let (parent_a, valid_a, can_a, net_a, dirty_a) = {
            let c = &self.list.items[cand];
            (c.parent, c.valid, c.can_change_net, self.list.net(cand), c.dirty)
        };
        let (parent_b, valid_b, can_b, net_b) = {
            let m = &self.list.items[item];
            (m.parent, m.valid, m.can_change_net, self.list.net(item))
        };

        if !valid_a || !valid_b {
            return;
        }
        if parent_a == parent_b {
            return;
        }
        // Don't connect different fixed nets.
        if !can_a && !can_b && net_a != net_b {
            return;
        }
        // Reciprocal de-duplication of the expensive search.
        if dirty_a && cand < item {
            return;
        }

        let ka = parent_a.kind();
        let kb = parent_b.kind();

        if ka == ItemKind::Zone && kb == ItemKind::Zone {
            self.check_zone_zone(item, cand);
            return;
        }
        if ka == ItemKind::Zone {
            self.check_zone_item(cand, item, deferred);
            return;
        }
        if kb == ItemKind::Zone {
            self.check_zone_item(item, cand, deferred);
            return;
        }

        // Non-zone vs non-zone: collide effective shapes on common layers.
        let board = self.access.board;
        let mut common = and_lsets(
            &self.access.layer_set(parent_a),
            &self.access.layer_set(parent_b),
        );
        common = and_lsets(&common, &board.enabled_layers());

        for layer in layers_of(&common) {
            // Flashing: pads/vias that are conditionally flashed on this layer
            // contribute no annular copper (NEVER_FLASHED) — mirror CN_VISITOR's
            // flashingA/flashingB computation.
            if self.never_flashed(item, layer) || self.never_flashed(cand, layer) {
                continue;
            }
            let sa = self.effective_shape(item, layer).clone();
            let sb = self.effective_shape(cand, layer).clone();
            if sa.collide(&sb, 0) {
                self.list.connect(item, cand);
                return;
            }
        }
    }

    /// True if a pad/via is conditionally flashed on `layer` (so the connectivity
    /// search uses `FLASHING::NEVER_FLASHED`, i.e. no flashed copper there).
    fn never_flashed(&self, id: CnItemId, layer: PcbLayerId) -> bool {
        match self.list.items[id].parent {
            BoardItemRef::Pad(f, p) => crate::effective_shape::pad_conditionally_flashed(
                self.access.pad(f, p),
                layer,
            ),
            BoardItemRef::Via(i) => crate::effective_shape::via_conditionally_flashed(
                self.access.via(i).unwrap(),
                layer,
            ),
            _ => false,
        }
    }

    /// `CN_VISITOR::checkZoneItemConnection`: zone_layer (CN_ZONE_LAYER) vs item.
    fn check_zone_item(
        &mut self,
        zone_layer: CnItemId,
        item: CnItemId,
        deferred: &mut Vec<(CnItemId, i32)>,
    ) {
        let layer = self.list.items[zone_layer].zone.as_ref().unwrap().layer;
        let parent = self.list.items[item].parent;

        if !self.access.is_on_layer(parent, layer) {
            return;
        }

        // Pad/via zone-layer override: FORCE_NO_ZONE_CONNECTION blocks.
        match parent {
            BoardItemRef::Pad(f, p) => {
                use kicad_pcb::pcb_track::ZoneLayerOverride;
                let pad = self.access.pad(f, p);
                if let Some(ZoneLayerOverride::ForceNoZoneConnection) =
                    pad.zone_layer_overrides.get(&layer)
                {
                    return;
                }
            }
            BoardItemRef::Via(i) => {
                use kicad_pcb::pcb_track::ZoneLayerOverride;
                let via = self.access.via(i).unwrap();
                if let Some(ZoneLayerOverride::ForceNoZoneConnection) =
                    via.zone_layer_overrides.get(&layer)
                {
                    return;
                }
            }
            _ => {}
        }

        // Anchor containment first.
        let anchors: Vec<Vector2I> = {
            let it = &self.list.items[item];
            let count = it.anchor_count();
            it.anchors
                .iter()
                .take(count)
                .map(|&a| self.list.anchors[a].pos)
                .collect()
        };
        for a in &anchors {
            if self.zone_contains_point(zone_layer, *a) {
                self.do_zone_connect(zone_layer, item, deferred);
                return;
            }
        }
        // Every anchor is now known to be outside the island outline — a fact
        // the effective-shape test below may reuse instead of re-deriving.
        let outside = &anchors;

        // Effective-shape fallback.
        let parent_kind = parent.kind();
        if parent_kind == ItemKind::Via || parent_kind == ItemKind::Pad {
            let shp = self.effective_shape(item, layer).clone();
            if self.zone_collide_shape(zone_layer, &shp, outside) {
                self.do_zone_connect(zone_layer, item, deferred);
            }
            return;
        }

        let shp = self.effective_shape(item, layer).clone();
        if self.zone_collide_shape(zone_layer, &shp, outside) {
            self.do_zone_connect(zone_layer, item, deferred);
        }
    }

    fn do_zone_connect(
        &mut self,
        zone_layer: CnItemId,
        item: CnItemId,
        deferred: &mut Vec<(CnItemId, i32)>,
    ) {
        // Defer via-net change (zones don't propagate nets).
        if self.list.items[item].kind == ItemKind::Via && self.list.items[item].can_change_net {
            let znet = self.list.net(zone_layer);
            deferred.push((item, znet));
        }
        self.list.connect(zone_layer, item);
    }

    /// `CN_VISITOR::checkZoneZoneConnection`.
    fn check_zone_zone(&mut self, a: CnItemId, b: CnItemId) {
        let (za, zb) = (
            self.list.items[a].zone.as_ref().unwrap(),
            self.list.items[b].zone.as_ref().unwrap(),
        );
        if za.outline.point_count() == 0 || zb.outline.point_count() == 0 {
            return;
        }
        if za.layer != zb.layer {
            return;
        }
        let (boxa, boxb) = (self.list.items[a].bbox, self.list.items[b].bbox);
        if !boxa.intersects(&boxb) {
            return;
        }

        let pts_a: Vec<Vector2I> = self.list.items[a]
            .zone
            .as_ref()
            .unwrap()
            .outline
            .cpoints()
            .to_vec();
        for pt in &pts_a {
            if boxb.contains(*pt) && self.zone_contains_point(b, *pt) {
                self.list.connect(a, b);
                return;
            }
        }
        let pts_b: Vec<Vector2I> = self.list.items[b]
            .zone
            .as_ref()
            .unwrap()
            .outline
            .cpoints()
            .to_vec();
        for pt in &pts_b {
            if boxa.contains(*pt) && self.zone_contains_point(a, *pt) {
                self.list.connect(a, b);
                return;
            }
        }
    }

    /// The island's spatial index, unless this is the reference build.
    fn island_index<'z>(
        &self,
        z: &'z ZoneLayerData,
    ) -> Option<&'z crate::zone_layer_index::IslandIndex> {
        if self.accelerated {
            z.island_index()
        } else {
            None
        }
    }

    /// `CN_ZONE_LAYER::ContainsPoint`.
    fn zone_contains_point(&self, zone_layer: CnItemId, p: Vector2I) -> bool {
        let z = self.list.items[zone_layer].zone.as_ref().unwrap();
        if z.outline.point_count() == 0 {
            return false;
        }
        if z.is_teardrop {
            // teardrop: collide against the outline (point-on-edge / inside) —
            // mirrors `CN_ZONE_LAYER::ContainsPoint` -> `m_outline.Collide(p)`.
            return z.outline.collide_point(p, 0, None, None);
        }
        // NOTE(kicad parity): KiCad searches the island's triangle R-tree;
        // this port has always used outline parity (`SHAPE_POLY_SET::
        // PointInside`). The index evaluates that same parity over only the
        // edges the +x ray can cross.
        match self.island_index(z) {
            Some(index) => index.point_inside(p),
            None => z.island.point_inside(p, 0, false),
        }
    }

    /// `CN_ZONE_LAYER::Collide` for an effective shape (any sub-shape).
    ///
    /// `outside` lists points already shown to lie outside the island outline
    /// (`zone_contains_point` was false for them on a non-teardrop island);
    /// the indexed path skips re-testing their containment. The answer never
    /// depends on it.
    fn zone_collide_shape(
        &self,
        zone_layer: CnItemId,
        shp: &EffectiveShape,
        outside: &[Vector2I],
    ) -> bool {
        use kicad_math::shape_collisions::{collide_shapes, ShapeRef};
        let z = self.list.items[zone_layer].zone.as_ref().unwrap();
        if z.outline.point_count() == 0 {
            return false;
        }
        // Only a non-teardrop `zone_contains_point` is the island parity.
        let outside: &[Vector2I] = if z.is_teardrop { &[] } else { outside };
        let index = self.island_index(z);
        // Collide each sub-shape against the island poly set
        // (`SHAPE_POLY_SET::Collide( SHAPE*, 0 )`).
        for owned in shp.shapes() {
            let r = owned.as_shape_ref();
            let hit = match (index, &r) {
                // `collide_polyset_shape`'s segment case:
                // `Collide( SEG, 0 + width / 2 )`.
                (Some(ix), ShapeRef::Segment(s)) => {
                    ix.collide_seg_hinted(s.get_seg(), s.get_width() / 2, outside)
                }
                // Circle case: `Collide( center, 0 + radius )`.
                (Some(ix), ShapeRef::Circle(c)) => {
                    ix.collide_point_hinted(c.get_center(), c.get_radius(), outside)
                }
                // Everything else: the triangulated fallback.
                (Some(ix), _) => ix.collide_triangulated(&z.island, &r),
                (None, _) => collide_shapes(&r, &ShapeRef::PolySet(&z.island), 0, None, None, None),
            };
            if hit {
                return true;
            }
        }
        false
    }

    /// Equivalence check for the zone-island indexes (tests only). For every
    /// zone island and every item (or other island) the connection search
    /// could pair it with — overlapping layer range and bbox — evaluate each
    /// zone predicate through the index and by brute force at a set of probe
    /// points / shapes: the other item's anchors, a sample of the island's own
    /// boundary vertices and edge midpoints (the parity / distance edge
    /// cases), its edges as zero-width segments, and the other item's
    /// effective shape on the zone layer (with and without the
    /// known-outside hint). Returns the number of comparisons, or a
    /// description of the first disagreement.
    #[doc(hidden)]
    pub fn verify_zone_index(&mut self) -> Result<usize, String> {
        let saved = self.accelerated;
        let result = self.verify_zone_index_inner();
        self.accelerated = saved;
        result
    }

    fn verify_zone_index_inner(&mut self) -> Result<usize, String> {
        const RADII: [i32; 4] = [0, 1, 5_000, 250_000];
        let n = self.list.items.len();
        let mut compared = 0usize;
        // Evaluate `f` both ways and compare.
        macro_rules! both {
            ($what:expr, $e:expr) => {{
                self.accelerated = true;
                let fast = $e;
                self.accelerated = false;
                let slow = $e;
                compared += 1;
                if fast != slow {
                    return Err(format!("{}: index={fast} brute-force={slow}", $what));
                }
                fast
            }};
        }
        let zones: Vec<CnItemId> = (0..n).filter(|&i| self.list.items[i].zone.is_some()).collect();
        for &z in &zones {
            // The island's own boundary: vertices and edge midpoints (sampled).
            let own: Vec<Vector2I> = {
                let zd = self.list.items[z].zone.as_ref().unwrap();
                let mut pts = Vec::new();
                for chain in zd.island.polygon(0) {
                    let cp = chain.cpoints();
                    let step = (cp.len() / 48).max(1);
                    for i in (0..cp.len()).step_by(step) {
                        let a = cp[i];
                        let b = cp[(i + 1) % cp.len()];
                        pts.push(a);
                        pts.push(Vector2I::new(
                            ((a.x as i64 + b.x as i64) / 2) as i32,
                            ((a.y as i64 + b.y as i64) / 2) as i32,
                        ));
                    }
                }
                pts
            };
            for &p in &own {
                both!(format!("island {z} contains {p:?}"), self.zone_contains_point(z, p));
                for r in RADII {
                    both!(
                        format!("island {z} circle {p:?} r={r}"),
                        self.zone_collide_circle(z, p, r)
                    );
                }
            }
            for w in own.windows(2) {
                let seg = kicad_math::shape_segment::ShapeSegment::new(w[0], w[1], 0);
                let shp = EffectiveShape::from_shapes(vec![
                    kicad_math::shape_collisions::OwnedShape::Segment(seg),
                ]);
                both!(
                    format!("island {z} boundary seg {:?}-{:?}", w[0], w[1]),
                    self.zone_collide_shape(z, &shp, &[])
                );
            }

            let (zb, zs, ze, zlayer) = {
                let it = &self.list.items[z];
                (it.bbox, it.start_layer, it.end_layer, it.zone.as_ref().unwrap().layer)
            };
            for other in 0..n {
                if other == z {
                    continue;
                }
                let (ob, os, oe, is_zone, parent) = {
                    let o = &self.list.items[other];
                    (o.bbox, o.start_layer, o.end_layer, o.zone.is_some(), o.parent)
                };
                if oe < zs || os > ze || !ob.intersects(&zb) {
                    continue;
                }
                let probes: Vec<Vector2I> = if is_zone {
                    let cp = self.list.items[other].zone.as_ref().unwrap().outline.cpoints();
                    let step = (cp.len() / 32).max(1);
                    cp.iter().step_by(step).copied().collect()
                } else {
                    self.list.items[other]
                        .anchors
                        .iter()
                        .map(|&a| self.list.anchors[a].pos)
                        .collect()
                };
                let mut outside = Vec::new();
                for &p in &probes {
                    if !both!(format!("island {z} contains {p:?} (item {other})"), self.zone_contains_point(z, p)) {
                        outside.push(p);
                    }
                    for r in RADII {
                        both!(
                            format!("island {z} circle {p:?} r={r} (item {other})"),
                            self.zone_collide_circle(z, p, r)
                        );
                    }
                }
                if is_zone || !self.access.is_on_layer(parent, zlayer) {
                    continue;
                }
                let shp = self.effective_shape(other, zlayer).clone();
                both!(
                    format!("island {z} vs item {other} effective shape"),
                    self.zone_collide_shape(z, &shp, &[])
                );
                // The hinted call (accelerated) against the unhinted brute force.
                self.accelerated = true;
                let hinted = self.zone_collide_shape(z, &shp, &outside);
                self.accelerated = false;
                let slow = self.zone_collide_shape(z, &shp, &[]);
                compared += 1;
                if hinted != slow {
                    return Err(format!(
                        "island {z} vs item {other} effective shape (hinted): index={hinted} brute-force={slow}"
                    ));
                }
            }
        }
        Ok(compared)
    }

    // ----- clustering -----

    /// `CN_CONNECTIVITY_ALGO::SearchClusters`.
    pub fn search_clusters(
        &mut self,
        mode: ClusterSearchMode,
        exclude_zones: bool,
        single_net: i32,
    ) -> Vec<CnCluster> {
        let within_any_net = mode != ClusterSearchMode::Propagate;

        if self.list.dirty {
            self.search_connections();
        }

        let n = self.list.items.len();
        let mut in_set = vec![false; n];
        let mut order: Vec<CnItemId> = Vec::new();
        for (id, slot) in in_set.iter_mut().enumerate() {
            let it = &self.list.items[id];
            let net = self.list.net(id);
            if within_any_net && net <= 0 {
                continue;
            }
            if !it.valid {
                continue;
            }
            if single_net >= 0 && net != single_net {
                continue;
            }
            if exclude_zones && it.kind == ItemKind::Zone {
                continue;
            }
            *slot = true;
            order.push(id);
        }

        let mut visited = vec![false; n];
        let mut clusters: Vec<CnCluster> = Vec::new();

        for &root in &order {
            if visited[root] || !in_set[root] {
                continue;
            }
            let mut cluster = CnCluster::new();
            let root_net = self.list.net(root);
            let mut queue = vec![root];
            visited[root] = true;
            while let Some(current) = queue.pop() {
                cluster.add(current, &self.list, &self.access);
                let neigh: Vec<CnItemId> = self.list.items[current].connected.clone();
                for nb in neigh {
                    if within_any_net && self.list.net(nb) != root_net {
                        continue;
                    }
                    if exclude_zones && self.list.items[nb].kind == ItemKind::Zone {
                        continue;
                    }
                    if !visited[nb] && self.list.items[nb].valid {
                        visited[nb] = true;
                        queue.push(nb);
                    }
                }
            }
            clusters.push(cluster);
        }

        clusters.sort_by_key(|c| c.origin_net);
        clusters
    }

    pub fn search_clusters_default(&mut self, mode: ClusterSearchMode) -> Vec<CnCluster> {
        self.search_clusters(mode, mode == ClusterSearchMode::Propagate, -1)
    }

    /// `CN_CONNECTIVITY_ALGO::PropagateNets` (writes net_of, not the board).
    pub fn propagate_nets(&mut self) {
        self.update_jumper_pads();
        self.conn_clusters = self.search_clusters_default(ClusterSearchMode::Propagate);
        self.propagate_connections();
    }

    fn propagate_connections(&mut self) {
        let clusters = std::mem::take(&mut self.conn_clusters);
        for cluster in &clusters {
            if cluster.is_conflicting() {
                continue;
            }
            if cluster.has_valid_net() {
                for &id in &cluster.items {
                    let it = &self.list.items[id];
                    if it.valid && it.can_change_net && self.list.net_of[id] != cluster.origin_net {
                        self.mark_net_dirty(self.list.net_of[id]);
                        self.mark_net_dirty(cluster.origin_net);
                        self.list.net_of[id] = cluster.origin_net;
                    }
                }
            }
        }
        self.conn_clusters = clusters;
    }

    /// `CN_CONNECTIVITY_ALGO::GetClusters` (ratsnest mode).
    pub fn get_ratsnest_clusters(&mut self) -> &[CnCluster] {
        self.ratsnest_clusters = self.search_clusters_default(ClusterSearchMode::Ratsnest);
        &self.ratsnest_clusters
    }

    /// `CN_CONNECTIVITY_ALGO::updateJumperPads`.
    fn update_jumper_pads(&mut self) {
        // Map footprint -> pad number -> CN_ITEM ids.
        let mut by_fp: HashMap<usize, HashMap<String, Vec<CnItemId>>> = HashMap::new();
        for id in 0..self.list.items.len() {
            let it = &self.list.items[id];
            if !it.valid || it.kind != ItemKind::Pad {
                continue;
            }
            if let BoardItemRef::Pad(f, p) = it.parent {
                let num = self.access.pad(f, p).number.clone();
                by_fp.entry(f).or_default().entry(num).or_default().push(id);
            }
        }

        let board = self.access.board;
        for (f, pads_map) in &by_fp {
            let fp = &board.footprints[*f];
            if fp.duplicate_pad_numbers_are_jumpers {
                for pads_list in pads_map.values() {
                    connect_all(&mut self.list, pads_list);
                }
            }
            for group in &fp.jumper_pad_groups {
                let mut to_connect: Vec<CnItemId> = Vec::new();
                for num in group {
                    if let Some(v) = pads_map.get(num) {
                        to_connect.extend_from_slice(v);
                    }
                }
                connect_all(&mut self.list, &to_connect);
            }
        }
    }

    /// `CN_CONNECTIVITY_ALGO::FillIsolatedIslandsMap`.
    pub fn fill_isolated_islands(&mut self) -> HashMap<(usize, PcbLayerId), IsolatedIslands> {
        let clusters = self.search_clusters_default(ClusterSearchMode::ConnectivityCheck);

        let mut result: HashMap<(usize, PcbLayerId), IsolatedIslands> = HashMap::new();
        // Build zone/layer set we should examine (all zone-layer items present).
        let mut zone_layers: Vec<(usize, PcbLayerId)> = Vec::new();
        for it in &self.list.items {
            if let Some(z) = &it.zone {
                let key = (z.zone, z.layer);
                if !zone_layers.contains(&key) {
                    zone_layers.push(key);
                }
            }
        }

        for (zone, layer) in zone_layers {
            let entry = result.entry((zone, layer)).or_default();
            let mut not_in_conn = true;
            for cluster in &clusters {
                for &id in &cluster.items {
                    let it = &self.list.items[id];
                    if let Some(z) = &it.zone {
                        if z.zone == zone && z.layer == layer {
                            not_in_conn = false;
                            if cluster.is_orphaned() {
                                entry.isolated_outlines.push(z.subpoly_index);
                            } else if zone_has_single_connection(&self.list, id) {
                                entry.single_connection_outlines.push(z.subpoly_index);
                            }
                        }
                    }
                }
            }
            if not_in_conn && layer.is_copper() {
                entry.isolated_outlines.push(0);
            }
        }
        result
    }

    // ----- dangling endpoint test -----

    /// Port of `CONNECTIVITY_DATA::TestTrackEndpointDangling`
    /// (`connectivity_data.cpp:780`).
    ///
    /// Returns `Some(pos)` if `track` has a dangling endpoint (the position is
    /// the unconnected end). Returns `None` if the item is fully connected, is
    /// not in the connectivity system, or is not a track/arc/via.
    ///
    /// Read-only against the already-built connection graph (`connected`); it
    /// never mutates the cluster/net state the router consumes.
    pub fn test_track_endpoint_dangling(
        &mut self,
        track: BoardItemRef,
        ignore_tracks_in_pads: bool,
    ) -> Option<Vector2I> {
        let citem = *self.item_map.get(&track)?.first()?;
        if !self.list.items[citem].valid {
            return None;
        }

        match track {
            BoardItemRef::Track(_) | BoardItemRef::Arc(_) => {
                self.test_trace_dangling(citem, track, ignore_tracks_in_pads)
            }
            BoardItemRef::Via(i) => self.test_via_dangling(citem, i),
            _ => None,
        }
    }

    /// Trace/arc branch of `TestTrackEndpointDangling`.
    fn test_trace_dangling(
        &mut self,
        citem: CnItemId,
        track: BoardItemRef,
        ignore_tracks_in_pads: bool,
    ) -> Option<Vector2I> {
        let (start, end, width, layer) = match track {
            BoardItemRef::Track(i) => {
                let t = self.access.track(i);
                (t.start, t.end, t.width, t.item.layer)
            }
            BoardItemRef::Arc(i) => {
                let a = self.access.arc(i).unwrap();
                (a.track.start, a.track.end, a.track.width, a.track.item.layer)
            }
            _ => return None,
        };

        // NB: short segments can connect to the *same* other item on each end;
        // if that's their only connection they're still dangling (C++ comment).
        let accuracy = ((width as f64) / 2.0).round() as i32;
        let mut start_count = 0;
        let mut end_count = 0;

        let connected: Vec<CnItemId> = self.list.items[citem].connected.clone();
        for c in connected {
            if !self.list.items[c].valid {
                continue;
            }
            let kind = self.list.items[c].kind;
            let is_zone = kind == ItemKind::Zone;

            let (hit_start, hit_end) = if is_zone {
                (
                    self.zone_collide_circle(c, start, accuracy),
                    self.zone_collide_circle(c, end, accuracy),
                )
            } else {
                let shp = self.effective_shape(c, layer).clone();
                (
                    shp.collide_point(start, accuracy),
                    shp.collide_point(end, accuracy),
                )
            };

            if hit_start && hit_end {
                if is_zone {
                    // Both ends in a zone: may be redundant, but not dangling.
                    return None;
                } else if kind == ItemKind::Pad || kind == ItemKind::Via {
                    // Both ends under a pad/via: honour the caller's request.
                    if ignore_tracks_in_pads {
                        return None;
                    }
                }

                let parent = self.list.items[c].parent;
                if self.get_min_dist(parent, start) < self.get_min_dist(parent, end) {
                    start_count += 1;
                } else {
                    end_count += 1;
                }
            } else if hit_start {
                start_count += 1;
            } else if hit_end {
                end_count += 1;
            }

            if start_count > 0 && end_count > 0 {
                return None;
            }
        }

        Some(if start_count == 0 { start } else { end })
    }

    /// Via branch of `TestTrackEndpointDangling`: a via is dangling if it has
    /// no connections (and a real net) or is connected only on a single layer.
    fn test_via_dangling(&mut self, citem: CnItemId, via_idx: usize) -> Option<Vector2I> {
        let via = self.access.via(via_idx).unwrap();
        let pos = via.track.start;

        let connected: Vec<CnItemId> = self.list.items[citem].connected.clone();

        if connected.is_empty() {
            // No connections AND no-net is not an error.
            if self.list.net(citem) <= 0 {
                return None;
            }
            return Some(pos);
        }

        // Connected only to items on a single layer? -> dangling.
        let mut first_layer: Option<i32> = None;
        for c in connected {
            if !self.list.items[c].valid {
                continue;
            }
            let layer = self.list.items[c].start_layer;
            match first_layer {
                None => first_layer = Some(layer),
                Some(fl) if layer != fl => return None,
                _ => {}
            }
        }

        Some(pos)
    }

    /// `getMinDist` (`connectivity_data.cpp:762`): min endpoint distance for a
    /// track/arc, else distance to the item's position.
    fn get_min_dist(&self, item: BoardItemRef, point: Vector2I) -> f64 {
        let dist = |a: Vector2I| -> f64 {
            let dx = (a.x - point.x) as f64;
            let dy = (a.y - point.y) as f64;
            (dx * dx + dy * dy).sqrt()
        };
        match item {
            BoardItemRef::Track(i) => {
                let t = self.access.track(i);
                dist(t.start).min(dist(t.end))
            }
            BoardItemRef::Arc(i) => {
                let a = self.access.arc(i).unwrap();
                dist(a.track.start).min(dist(a.track.end))
            }
            BoardItemRef::Via(i) => dist(self.access.via(i).unwrap().track.start),
            BoardItemRef::Pad(f, p) => dist(self.access.pad(f, p).pos),
            BoardItemRef::Shape(d) => dist(
                self.access
                    .shape(d)
                    .map(|s| s.shape.start)
                    .unwrap_or_default(),
            ),
            // Unreachable: getMinDist is only invoked for non-zone connected
            // items (the both-ends-in-zone case returns early as not-dangling).
            BoardItemRef::Zone(_) => f64::MAX,
        }
    }

    /// Collide a probe circle (`SHAPE_CIRCLE(center, radius)`) against a zone
    /// island — the Rust stand-in for the C++ copper-zone RTree query used in
    /// the dangling test.
    fn zone_collide_circle(&self, zone_layer: CnItemId, center: Vector2I, radius: i32) -> bool {
        let z = match self.list.items[zone_layer].zone.as_ref() {
            Some(z) => z,
            None => return false,
        };
        if z.outline.point_count() == 0 {
            return false;
        }
        let circle = kicad_math::shape_circle::ShapeCircle::new(center, radius);
        if let Some(index) = self.island_index(z) {
            // `collide_polyset_shape`'s circle case: `Collide( center, 0 + r )`.
            return index.collide_point_hinted(circle.get_center(), circle.get_radius(), &[]);
        }
        let circle_ref = kicad_math::shape_collisions::ShapeRef::Circle(&circle);
        let poly_ref = kicad_math::shape_collisions::ShapeRef::PolySet(&z.island);
        kicad_math::shape_collisions::collide_shapes(&circle_ref, &poly_ref, 0, None, None, None)
    }
}

fn zone_has_single_connection(list: &CnList, id: CnItemId) -> bool {
    let mut count = 0;
    for &c in &list.items[id].connected {
        if list.items[c].valid {
            count += 1;
        }
        if count > 1 {
            break;
        }
    }
    count == 1
}

fn connect_all(list: &mut CnList, ids: &[CnItemId]) {
    for i in 0..ids.len() {
        for j in 1..ids.len() {
            list.connect(ids[i], ids[j]);
        }
    }
}

// ----- geometry / layer helpers -----

fn and_lsets(a: &Lset, b: &Lset) -> Lset {
    *a & *b
}

fn layers_of(set: &Lset) -> Vec<PcbLayerId> {
    set.iter().collect()
}

fn seg_bbox(a: Vector2I, b: Vector2I, width: i32) -> Box2I {
    let mut bb = Box2I::default();
    bb.merge_point(a);
    bb.merge_point(b);
    bb.inflate((width / 2).max(0));
    bb
}

fn circle_bbox(c: Vector2I, r: i32) -> Box2I {
    let mut bb = Box2I::default();
    bb.merge_point(c);
    bb.inflate(r.max(0));
    bb
}

fn pad_bbox(pad: &kicad_pcb::pad::Pad) -> Box2I {
    let mut bb = Box2I::default();
    // Union of per-unique-layer shape positions inflated by the max half-dim.
    let mut max_half = 0;
    for layer in pad.padstack.unique_layers() {
        let size = pad.padstack.size(layer);
        max_half = max_half.max(size.x / 2).max(size.y / 2);
        let sp = crate::effective_shape::pad_shape_pos(pad, layer);
        bb.merge_point(sp);
    }
    bb.inflate(max_half.max(1));
    bb
}

fn pad_is_on_copper(pad: &kicad_pcb::pad::Pad) -> bool {
    let cu = pad.padstack.layer_set & Lset::all_cu();
    !cu.is_empty()
}

/// `PCB_SHAPE::GetConnectionPoints()` (pcb_shape.cpp:273, 9.0.2/master).
fn shape_connection_points(shape: &kicad_pcb::pcb_shape::PcbShape) -> Vec<Vector2I> {
    use kicad_eda::eda_shape::ShapeT;
    let s = &shape.shape;

    // "For filled shapes, we may as well use a centroid." `IsSolidFill()` is
    // every non-`NO_FILL`/non-hatch mode; kicad-eda's `FillT` has no hatch
    // variant, so `is_filled()` == `IsSolidFill()` here. Without this a filled
    // polygon (whose `m_start`/`m_end` are unset = 0,0 — the geometry lives in
    // `m_poly`) would emit phantom (0,0) anchors and cluster off-net.
    if s.is_filled() {
        return vec![eda_shape_center(s)];
    }

    match s.shape {
        // ARC falls through to add its endpoints after the mid.
        ShapeT::Arc => vec![s.get_arc_mid(), s.start, s.end],
        ShapeT::Segment | ShapeT::Bezier => vec![s.start, s.end],
        ShapeT::Poly => {
            let mut pts = Vec::new();
            for oi in 0..s.poly.outline_count() {
                pts.extend_from_slice(s.poly.outline(oi).cpoints());
            }
            if pts.is_empty() {
                vec![eda_shape_center(s)]
            } else {
                pts
            }
        }
        // `GetRectCorners()` (eda_shape.cpp): TL, TR, BR, BL.
        ShapeT::Rectangle => rect_corners(s.start, s.end),
        // CIRCLE (key points) / ELLIPSE are not exercised by any copper-shape
        // in the corpus; the centre is a safe, non-degenerate fallback (and
        // matches the pre-fix behavior for circles).
        _ => vec![eda_shape_center(s)],
    }
}

/// `EDA_SHAPE::getCenter()` (eda_shape.cpp) — bbox centre for poly/rect/bezier,
/// else the type-specific centre. (kicad-eda's `get_center` returns (0,0) for
/// poly/rect, so the bbox centre is computed here.)
fn eda_shape_center(s: &kicad_eda::eda_shape::EdaShape) -> Vector2I {
    use kicad_eda::eda_shape::ShapeT;
    match s.shape {
        ShapeT::Poly | ShapeT::Rectangle | ShapeT::Bezier => shape_bbox_of(s).centre(),
        _ => s.get_center(),
    }
}

/// TL, TR, BR, BL corners of an axis-aligned rectangle shape.
fn rect_corners(start: Vector2I, end: Vector2I) -> Vec<Vector2I> {
    vec![
        start,
        Vector2I::new(end.x, start.y),
        end,
        Vector2I::new(start.x, end.y),
    ]
}

/// `PCB_SHAPE::GetBoundingBox()` (geometry extent only; the CN_ITEM coarse
/// collision box). Line-width inflation is irrelevant to clustering.
fn shape_bounding_box(shape: &kicad_pcb::pcb_shape::PcbShape) -> Box2I {
    shape_bbox_of(&shape.shape)
}

fn shape_bbox_of(s: &kicad_eda::eda_shape::EdaShape) -> Box2I {
    use kicad_eda::eda_shape::ShapeT;
    let mut bbox = Box2I::default();
    match s.shape {
        ShapeT::Poly => {
            for oi in 0..s.poly.outline_count() {
                for p in s.poly.outline(oi).cpoints() {
                    bbox.merge_point(*p);
                }
            }
        }
        ShapeT::Arc => {
            bbox.merge_point(s.start);
            bbox.merge_point(s.end);
            bbox.merge_point(s.get_arc_mid());
        }
        ShapeT::Circle => {
            let c = s.get_center();
            let r = s.get_radius();
            bbox.merge_point(Vector2I::new(c.x - r, c.y - r));
            bbox.merge_point(Vector2I::new(c.x + r, c.y + r));
        }
        // Segment / rectangle / bezier: bounded by the defining points.
        _ => {
            bbox.merge_point(s.start);
            bbox.merge_point(s.end);
        }
    }
    bbox
}
