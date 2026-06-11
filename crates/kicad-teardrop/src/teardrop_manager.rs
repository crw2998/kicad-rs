//! `TEARDROP_MANAGER` (`pcbnew/teardrop/teardrop.cpp`, `teardrop_utils.cpp`).
//!
//! Outline generation only: each viable joint produces a [`GeneratedTeardrop`]
//! carrying the polygon the C++ would store as the teardrop zone's outline,
//! plus the zone metadata the C++ `createTeardrop` sets (layer, net, type,
//! min-thickness, island-removal, priority, name template, deterministic UUID).
//! Filling is delegated to the zone filler.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_core::kiid::Kiid;
use kicad_core::math_util::kiround;
use kicad_math::{EdaAngle, Intersection, Seg, ShapeArc, ShapeLineChain, ShapePolySet, Vector2I};
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::pad::Pad;
use kicad_pcb::pcb_track::{PcbArc, PcbTrack, PcbVia};
use kicad_pcb::teardrop_parameters::{TargetTd, TeardropParameters};

use crate::bezier::BezierPoly;
use crate::geom::{
    convex_hull, is_point_on_ends, item_is_round, item_outline_polygon, item_width, pad_hit_test,
    point_distance, round_rect_corner_radius, track_hit_test, track_length, via_hit_test,
    AnchorItem, ENDPOINT, STARTPOINT,
};
use kicad_pcb::padstack::PadShape;

/// `MAGIC_TEARDROP_ZONE_ID` (`teardrop.cpp:44`).
const MAGIC_TEARDROP_ZONE_ID: i32 = 30000;

/// `TEARDROP_MANAGER::TEARDROP_VARIANT` (`teardrop.h:98`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeardropVariant {
    /// `TD_TYPE_PADVIA`.
    PadVia,
    /// `TD_TYPE_TRACKEND`.
    TrackEnd,
}

/// A generated teardrop zone (outline + the metadata `createTeardrop` sets).
#[derive(Debug, Clone)]
pub struct GeneratedTeardrop {
    pub variant: TeardropVariant,
    /// Copper layer (track's layer).
    pub layer: PcbLayerId,
    /// Net code (track's net).
    pub net_code: i32,
    /// `td_*` zone name template: `$teardrop_padvia$` / `$teardrop_trackend$`.
    pub name: String,
    /// Min zone thickness in IU (`0.0254 mm`).
    pub min_thickness: i32,
    /// Deterministic UUID `KIID::Combine(track, candidate)`.
    pub uuid: Kiid,
    /// Polygon outline points (the zone outline the C++ stores).
    pub outline: Vec<Vector2I>,
    /// Priority, assigned by `setTeardropPriorities` after all are built.
    pub priority: i32,
    /// Outline area (set during priority assignment); used for sorting.
    pub outline_area: f64,
}

/// `TEARDROP_MANAGER`.
pub struct TeardropManager<'a> {
    board: &'a Board,
    max_error: i32,
    tolerance: i32,
    created: Vec<GeneratedTeardrop>,
}

/// Result of `is_point_on_ends`-style matching: which endpoint matched.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MatchType {
    None,
    Start,
    End,
}

/// Connected `(footprint, pad)` indices and via indices for a single track.
type ConnEntry = (Vec<(usize, usize)>, Vec<usize>);

/// Per-track cache of net-cluster-connected pads/vias (indices into the board).
#[derive(Default)]
struct ConnectivityMap {
    /// track index -> connected pads/vias.
    tracks: std::collections::HashMap<usize, ConnEntry>,
}

impl<'a> TeardropManager<'a> {
    /// `TEARDROP_MANAGER::TEARDROP_MANAGER` (`teardrop.cpp:47`).
    pub fn new(board: &'a Board) -> Self {
        TeardropManager {
            board,
            max_error: board.design_settings.max_error,
            // `UpdateTeardrops` sets `m_tolerance = mmToIU(0.01)` before doing work.
            tolerance: PCB_IU_SCALE.mm_to_iu(0.01),
            created: Vec::new(),
        }
    }

    /// Full teardrop regeneration (`UpdateTeardrops(... aForceFullUpdate=true)`).
    ///
    /// Uses the board's stored per-item `TeardropParameters` and the
    /// board-level `TeardropParametersList`. Returns the generated teardrops in
    /// priority-assigned order.
    pub fn generate_all(&mut self) -> Vec<GeneratedTeardrop> {
        self.created.clear();

        if self.board.legacy_teardrops {
            return Vec::new();
        }

        // `self.board` is `&'a Board`; copy it to a local so iteration borrows
        // the board (lifetime 'a) and not `self`, leaving `self` free to mutate.
        let board = self.board;
        let track_enabled = board.design_settings.teardrop_params_list.params[TargetTd::Track as usize].enabled;

        // Build connectivity once so we discover pads/vias by net-cluster
        // membership (mirroring `CONNECTIVITY_DATA::GetConnectedPadsAndVias`)
        // rather than by loose geometric touch.
        let conn = self.build_connectivity_map();

        // Iterate over all tracks (PCB_TRACE_T / PCB_ARC_T), find connected
        // pads/vias and build teardrops.
        for (idx, ti) in board.tracks.iter().enumerate() {
            let (track, arc): (&PcbTrack, Option<&PcbArc>) = match ti {
                TrackItem::Track(t) => (t, None),
                TrackItem::Arc(a) => (&a.track, Some(a)),
                TrackItem::Via(_) => continue,
            };

            let (connected_pads, connected_vias) = self.connected_pads_and_vias(track, idx, &conn);

            for pad in &connected_pads {
                self.try_pad_teardrops(track, arc, pad);
            }

            for via in &connected_vias {
                self.try_via_teardrops(track, arc, via);
            }
        }

        // Track-to-track teardrops.
        if track_enabled {
            self.add_teardrops_on_tracks(&conn);
        }

        self.set_teardrop_priorities();
        self.created.clone()
    }

    /// Build the pad-side teardrops for one (track, pad) pair, mirroring the
    /// pad branch of `UpdateTeardrops` (`teardrop.cpp:268`).
    fn try_pad_teardrops(&mut self, track: &PcbTrack, arc: Option<&PcbArc>, pad: &Pad) {
        let td_params = pad.connected.teardrop_params.clone();
        let layer = track.item.layer;
        let pad_size = pad.padstack.size(layer);
        let annular_width = pad_size.x.min(pad_size.y);

        if !td_params.enabled {
            return;
        }

        if track.width >= td_params.td_max_width
            || (track.width as f64) >= annular_width as f64 * td_params.best_width_ratio
            || (track.width as f64) >= annular_width as f64 * td_params.width_to_size_filter_ratio
        {
            return;
        }

        let start_hits = pad_hit_test(pad, track.start, 0, layer, self.max_error);
        let end_hits = pad_hit_test(pad, track.end, 0, layer, self.max_error);

        if start_hits && end_hits {
            return;
        }

        let item = AnchorItem::Pad(pad);

        if start_hits != end_hits
            && self.compute_emerging_track_length(track, arc, &item, layer) < track.width
        {
            return;
        }

        if !td_params.td_on_pads_in_zones && self.are_items_in_same_zone(pad.pos, track) {
            return;
        }

        self.try_create_track_teardrop(
            &td_params,
            TeardropVariant::PadVia,
            track,
            arc,
            &item,
            pad.pos,
        );

        // Crossing case: two teardrops from a track that crosses the pad.
        if !start_hits && !end_hits && track_hit_test(track, pad.pos, 0) {
            let mut reversed = track.clone();
            reversed.start = track.end;
            reversed.end = pad.pos;
            self.try_create_track_teardrop(
                &td_params,
                TeardropVariant::PadVia,
                &reversed,
                None,
                &item,
                pad.pos,
            );
            reversed.start = track.start;
            self.try_create_track_teardrop(
                &td_params,
                TeardropVariant::PadVia,
                &reversed,
                None,
                &item,
                pad.pos,
            );
        }
    }

    /// Via branch of `UpdateTeardrops` (`teardrop.cpp:328`).
    fn try_via_teardrops(&mut self, track: &PcbTrack, arc: Option<&PcbArc>, via: &PcbVia) {
        let td_params = via.track.connected.teardrop_params.clone();
        let layer = track.item.layer;
        let annular_width = via.width(layer);

        if !td_params.enabled {
            return;
        }

        if track.width >= td_params.td_max_width
            || (track.width as f64) >= annular_width as f64 * td_params.best_width_ratio
            || (track.width as f64) >= annular_width as f64 * td_params.width_to_size_filter_ratio
        {
            return;
        }

        let via_pos = via.track.start;
        let start_hits = via_hit_test(via, track.start, 0, layer);
        let end_hits = via_hit_test(via, track.end, 0, layer);

        if start_hits && end_hits {
            return;
        }

        let item = AnchorItem::Via(via);

        if start_hits != end_hits
            && self.compute_emerging_track_length(track, arc, &item, layer) < track.width
        {
            return;
        }

        self.try_create_track_teardrop(
            &td_params,
            TeardropVariant::PadVia,
            track,
            arc,
            &item,
            via_pos,
        );

        if !start_hits && !end_hits && track_hit_test(track, via_pos, 0) {
            let mut reversed = track.clone();
            reversed.start = track.end;
            reversed.end = via_pos;
            self.try_create_track_teardrop(
                &td_params,
                TeardropVariant::PadVia,
                &reversed,
                None,
                &item,
                via_pos,
            );
            reversed.start = track.start;
            self.try_create_track_teardrop(
                &td_params,
                TeardropVariant::PadVia,
                &reversed,
                None,
                &item,
                via_pos,
            );
        }
    }

    /// `tryCreateTrackTeardrop` + `createAndAddTeardropWithMask` (`teardrop.cpp:166,146`).
    /// (We don't generate the solder-mask zone here; outline generation is the
    /// scope and the mask zone has the same outline.)
    #[allow(clippy::too_many_arguments)]
    fn try_create_track_teardrop(
        &mut self,
        params: &TeardropParameters,
        variant: TeardropVariant,
        track: &PcbTrack,
        arc: Option<&PcbArc>,
        other: &AnchorItem,
        other_pos: Vector2I,
    ) -> bool {
        if let Some(points) = self.compute_teardrop_polygon(params, track, arc, other, other_pos) {
            let candidate_uuid = self.anchor_uuid(other);
            let uuid = Kiid::combine(&track.item.uuid, &candidate_uuid);
            self.created.push(GeneratedTeardrop {
                variant,
                layer: track.item.layer,
                net_code: track.connected.net_code,
                name: match variant {
                    TeardropVariant::PadVia => "$teardrop_padvia$".to_string(),
                    TeardropVariant::TrackEnd => "$teardrop_trackend$".to_string(),
                },
                min_thickness: PCB_IU_SCALE.mm_to_iu(0.0254),
                uuid,
                outline: points,
                priority: MAGIC_TEARDROP_ZONE_ID,
                outline_area: 0.0,
            });
            return true;
        }
        false
    }

    fn anchor_uuid(&self, other: &AnchorItem) -> Kiid {
        match other {
            AnchorItem::Pad(p) => p.item.uuid,
            AnchorItem::Via(v) => v.track.item.uuid,
            AnchorItem::Track(t) => t.item.uuid,
            AnchorItem::Arc(a) => a.track.item.uuid,
        }
    }

    // ---------------------------------------------------------------------
    // Connectivity helpers
    // ---------------------------------------------------------------------

    /// Pads and vias whose copper touches the given track on its layer.
    ///
    /// This mirrors `CONNECTIVITY_DATA::GetConnectedPadsAndVias(track, ...)`:
    /// same net and physical contact. We compute it directly from geometry so
    /// the teardrop crate doesn't have to mutably own a `ConnectivityData`.
    /// Build a per-track map of net-cluster-connected pads and vias, using the
    /// real `CONNECTIVITY_DATA`. Key: `board.tracks` index; value: connected
    /// `(footprint, pad)` indices and via indices.
    fn build_connectivity_map(&self) -> ConnectivityMap {
        use kicad_connectivity::board_index::BoardItemRef;
        use kicad_connectivity::connectivity_data::ConnectivityData;

        let mut conn = ConnectivityData::build(self.board);
        let mut map = ConnectivityMap::default();

        for (idx, ti) in self.board.tracks.iter().enumerate() {
            let item_ref = match ti {
                TrackItem::Track(_) => BoardItemRef::Track(idx),
                TrackItem::Arc(_) => BoardItemRef::Arc(idx),
                TrackItem::Via(_) => continue,
            };

            let connected = conn.connected_items(item_ref, 0);
            let mut pads = Vec::new();
            let mut vias = Vec::new();
            for r in connected {
                match r {
                    BoardItemRef::Pad(f, p) => pads.push((f, p)),
                    BoardItemRef::Via(v) => vias.push(v),
                    _ => {}
                }
            }
            map.tracks.insert(idx, (pads, vias));
        }

        map
    }

    /// `CONNECTIVITY_DATA::GetConnectedPadsAndVias(track, ...)`: pads/vias on the
    /// track's net cluster that physically touch the track on its layer.
    fn connected_pads_and_vias(
        &self,
        track: &PcbTrack,
        track_idx: usize,
        conn: &ConnectivityMap,
    ) -> (Vec<Pad>, Vec<PcbVia>) {
        let layer = track.item.layer;
        let mut pads = Vec::new();
        let mut vias = Vec::new();

        let Some((pad_refs, via_refs)) = conn.tracks.get(&track_idx) else {
            return (pads, vias);
        };

        for &(f, p) in pad_refs {
            let pad = &self.board.footprints[f].pads[p];
            if !pad_on_layer(pad, layer) {
                continue;
            }
            if pad_hit_test(pad, track.start, 0, layer, self.max_error)
                || pad_hit_test(pad, track.end, 0, layer, self.max_error)
                || track_hit_test(track, pad.pos, 0)
            {
                pads.push(pad.clone());
            }
        }

        for &v in via_refs {
            if let TrackItem::Via(via) = &self.board.tracks[v] {
                if !via_on_layer(via, layer) {
                    continue;
                }
                let vp = via.track.start;
                if via_hit_test(via, track.start, 0, layer)
                    || via_hit_test(via, track.end, 0, layer)
                    || track_hit_test(track, vp, 0)
                {
                    vias.push((**via).clone());
                }
            }
        }

        (pads, vias)
    }

    /// `areItemsInSameZone` (`teardrop_utils.cpp:119`).
    fn are_items_in_same_zone(&self, pad_or_via_pos: Vector2I, track: &PcbTrack) -> bool {
        let layer = track.item.layer;

        for zone in &self.board.zones {
            if zone.is_teardrop_area() {
                continue;
            }
            if !zone.layer_set.test(layer) {
                continue;
            }
            if zone.connected.net_code != track.connected.net_code {
                continue;
            }

            let Some(fill) = zone.filled_polys_list.get(&layer) else {
                continue;
            };
            if fill.is_empty() {
                continue;
            }
            if !fill.contains(pad_or_via_pos, -1, 0, false) {
                continue;
            }
            if !fill.contains(track.start, -1, 0, false) && !fill.contains(track.end, -1, 0, false) {
                continue;
            }

            // NOTE(kicad parity): the C++ additionally checks pad zone-connection
            // overrides; we treat a present, containing fill as connected. Pad
            // override modelling is incomplete on the Rust model, so we mirror
            // the common path (zone connects) and leave the NONE-override escape
            // as a known gap (documented in COVERAGE.md).
            return true;
        }

        false
    }

    // ---------------------------------------------------------------------
    // computeEmergingTrackLength (teardrop_utils.cpp:176)
    // ---------------------------------------------------------------------
    fn compute_emerging_track_length(
        &self,
        track: &PcbTrack,
        arc: Option<&PcbArc>,
        other: &AnchorItem,
        layer: PcbLayerId,
    ) -> i32 {
        let mut start = track.start;
        let mut end = track.end;
        let start_inside = self.item_hit_test(other, start, layer);
        let end_inside = self.item_hit_test(other, end, layer);

        if start_inside && end_inside {
            return 0;
        }

        if !start_inside && !end_inside {
            return kiround(Seg::new(start, end).length() as f64);
        }

        if start_inside {
            std::mem::swap(&mut start, &mut end);
        }

        let mut shapebuffer = item_outline_polygon(other, layer, self.max_error);
        let outline = shapebuffer.outline_mut(0);
        outline.set_closed(true);

        let mut pts: Vec<Intersection> = Vec::new();
        let pt_count = if let Some(a) = arc {
            let sa = ShapeArc::from_three_points(a.track.start, a.mid, a.track.end, a.track.width);
            let poly = ShapeLineChain::from_points(&sa.convert_to_polyline(self.max_error, None), false);
            outline.intersect_chain(&poly, &mut pts, false)
        } else {
            outline.intersect_seg(&Seg::new(start, end), &mut pts)
        };

        if pt_count < 1 {
            return 0;
        }

        let mut min_dist = f64::MAX;
        for hit in &pts {
            let d = point_distance(hit.p, start);
            if d < min_dist {
                min_dist = d;
            }
        }

        kiround(min_dist)
    }

    fn item_hit_test(&self, item: &AnchorItem, pos: Vector2I, layer: PcbLayerId) -> bool {
        match item {
            AnchorItem::Pad(p) => pad_hit_test(p, pos, 0, layer, self.max_error),
            AnchorItem::Via(v) => via_hit_test(v, pos, 0, layer),
            AnchorItem::Track(t) => track_hit_test(t, pos, 0),
            AnchorItem::Arc(a) => track_hit_test(&a.track, pos, 0),
        }
    }

    // ---------------------------------------------------------------------
    // computeTeardropPolygon (teardrop_utils.cpp:1068)
    // ---------------------------------------------------------------------
    fn compute_teardrop_polygon(
        &self,
        params: &TeardropParameters,
        track: &PcbTrack,
        arc: Option<&PcbArc>,
        other: &AnchorItem,
        other_pos: Vector2I,
    ) -> Option<Vec<Vector2I>> {
        let mut cur_track = track.clone();
        let mut cur_arc = arc.cloned();

        let mut start = Vector2I::new(0, 0);
        let mut end = Vector2I::new(0, 0);
        let mut intersection = Vector2I::new(0, 0);
        let mut track_stub_len = 0;
        let mut switched_track = false;

        if !self.find_anchor_points_on_track(
            params,
            &mut start,
            &mut end,
            &mut intersection,
            &mut cur_track,
            &mut cur_arc,
            &mut switched_track,
            other,
            other_pos,
            &mut track_stub_len,
        ) {
            return None;
        }

        if start == end {
            return None;
        }

        let vec_t = normalize_vector(end - start);

        // twoSegments: aTrack changed pointer (we model that with switched_track,
        // which is true only when findTouchingTrack replaced the track and NOT
        // for arc refinement).
        let two_segments = switched_track;

        let mut vec_via = vec_t;
        if two_segments && start != intersection {
            vec_via = normalize_vector(start - intersection);
        }

        let track_halfwidth = cur_track.width / 2;
        let layer = cur_track.item.layer;

        let point_b = start
            + Vector2I::new(
                kiround(vec_t.0 * track_stub_len as f64 + vec_t.1 * track_halfwidth as f64),
                kiround(vec_t.1 * track_stub_len as f64 - vec_t.0 * track_halfwidth as f64),
            );
        let point_a = start
            + Vector2I::new(
                kiround(vec_t.0 * track_stub_len as f64 - vec_t.1 * track_halfwidth as f64),
                kiround(vec_t.1 * track_stub_len as f64 + vec_t.0 * track_halfwidth as f64),
            );

        // pointA/B must be outside the pad for non-round pads.
        if !item_is_round(other, layer) {
            if let AnchorItem::Pad(pad) = other {
                if pad_hit_test(pad, point_a, 0, layer, self.max_error) {
                    return None;
                }
                if pad_hit_test(pad, point_b, 0, layer, self.max_error) {
                    return None;
                }
            }
        }

        // pointD: the back point of the teardrop behind the pad/via centre.
        let pad_radius = item_width(other, layer) / 2;
        let int_to_pad = (
            (other_pos.x - intersection.x) as f64,
            (other_pos.y - intersection.y) as f64,
        );
        let proj_on_track = -(int_to_pad.0 * vec_via.0 + int_to_pad.1 * vec_via.1);
        let mut effective_dist = proj_on_track.max(pad_radius as f64);
        let offset = PCB_IU_SCALE.mm_to_iu(0.001);

        if !item_is_round(other, layer) {
            if let AnchorItem::Pad(pad) = other {
                let mut pad_poly = crate::geom::pad_transform_shape_to_polygon(pad, layer, self.max_error);
                let pad_outline = pad_poly.outline_mut(0);
                pad_outline.set_closed(true);

                let reach = effective_dist + 2.0 * pad_radius as f64 + offset as f64;
                let ray_end = intersection
                    + Vector2I::new(kiround(-vec_via.0 * reach), kiround(-vec_via.1 * reach));

                let mut hits: Vec<Intersection> = Vec::new();
                pad_outline.intersect_seg(&Seg::new(intersection, ray_end), &mut hits);

                let mut far_edge = 0.0_f64;
                for hit in &hits {
                    let d = point_distance(hit.p, intersection);
                    if d > offset as f64 {
                        far_edge = far_edge.max(d);
                    }
                }
                effective_dist = effective_dist.min((far_edge - 2.0 * offset as f64).max(0.0));
            }
        } else {
            let r = pad_radius as f64;
            let cx = int_to_pad.0;
            let cy = int_to_pad.1;
            let dist_center_sq = cx * cx + cy * cy;
            let disc = proj_on_track * proj_on_track - (dist_center_sq - r * r);
            if disc >= 0.0 {
                let far_edge = proj_on_track + disc.sqrt();
                let max_allowed = (far_edge - 2.0 * offset as f64).max(0.0);
                if effective_dist > max_allowed {
                    effective_dist = max_allowed;
                }
            }
        }

        let point_d = intersection
            + Vector2I::new(
                kiround(-vec_via.0 * (effective_dist + offset as f64)),
                kiround(-vec_via.1 * (effective_dist + offset as f64)),
            );

        // Junction edge points for two-segment teardrops.
        let (mut junction_b_seg2, mut junction_a_seg2) =
            (Vector2I::new(0, 0), Vector2I::new(0, 0));
        let (mut junction_b_seg1, mut junction_a_seg1) =
            (Vector2I::new(0, 0), Vector2I::new(0, 0));

        if two_segments {
            junction_b_seg2 = start
                + Vector2I::new(
                    kiround(vec_t.1 * track_halfwidth as f64),
                    kiround(-vec_t.0 * track_halfwidth as f64),
                );
            junction_a_seg2 = start
                + Vector2I::new(
                    kiround(-vec_t.1 * track_halfwidth as f64),
                    kiround(vec_t.0 * track_halfwidth as f64),
                );
            junction_b_seg1 = start
                + Vector2I::new(
                    kiround(vec_via.1 * track_halfwidth as f64),
                    kiround(-vec_via.0 * track_halfwidth as f64),
                );
            junction_a_seg1 = start
                + Vector2I::new(
                    kiround(-vec_via.1 * track_halfwidth as f64),
                    kiround(vec_via.0 * track_halfwidth as f64),
                );
        }

        let mut skip_junction_a = false;
        let mut skip_junction_b = false;
        if two_segments {
            let trans_a = (
                (junction_a_seg2.x - junction_a_seg1.x) as f64,
                (junction_a_seg2.y - junction_a_seg1.y) as f64,
            );
            let anchor_dir_a = (
                (point_a.x - junction_a_seg1.x) as f64,
                (point_a.y - junction_a_seg1.y) as f64,
            );
            skip_junction_a = trans_a.0 * anchor_dir_a.0 + trans_a.1 * anchor_dir_a.1 < 0.0;

            let trans_b = (
                (junction_b_seg2.x - junction_b_seg1.x) as f64,
                (junction_b_seg2.y - junction_b_seg1.y) as f64,
            );
            let anchor_dir_b = (
                (point_b.x - junction_b_seg1.x) as f64,
                (point_b.y - junction_b_seg1.y) as f64,
            );
            skip_junction_b = trans_b.0 * anchor_dir_b.0 + trans_b.1 * anchor_dir_b.1 < 0.0;
        }

        let anchor_a = if two_segments { junction_a_seg1 } else { point_a };
        let anchor_b = if two_segments { junction_b_seg1 } else { point_b };

        // pts = [A, B, C, D, E]: A/B on track, C/E on pad (filled by
        // computeAnchorPoints), D behind the pad centre.
        let zero = Vector2I::new(0, 0);
        let mut pts = vec![anchor_a, anchor_b, zero, point_d, zero];

        if !self.compute_anchor_points(params, layer, other, other_pos, &mut pts) {
            return None;
        }

        // Off-center symmetric adjustment (round shapes).
        if item_is_round(other, layer) {
            self.symmetric_adjust(params, other, layer, other_pos, intersection, vec_via,
                pad_radius, track_halfwidth, &mut pts);
        }

        let mut corners: Vec<Vector2I> = Vec::new();

        if !params.curved_edges {
            if two_segments {
                corners.push(point_a);
                corners.push(point_b);
                if !skip_junction_b {
                    corners.push(junction_b_seg2);
                }
                corners.push(pts[1]); // junctionB_seg1
                corners.push(pts[2]); // C
                corners.push(pts[3]); // D
                corners.push(pts[4]); // E
                corners.push(pts[0]); // junctionA_seg1
                if !skip_junction_a {
                    corners.push(junction_a_seg2);
                }
            } else {
                corners = pts.clone();
            }
            return Some(corners);
        }

        // Curved teardrop.
        if item_is_round(other, layer) {
            if two_segments {
                let curve_poly = self.compute_curved_for_round_shape(
                    params, layer, track_halfwidth, vec_via, other, other_pos, &mut pts,
                );
                corners.push(point_b);
                if !skip_junction_b {
                    corners.push(junction_b_seg2);
                }
                corners.extend(curve_poly);
                if !skip_junction_a {
                    corners.push(junction_a_seg2);
                }
                corners.push(point_a);
            } else {
                let curve_poly = self.compute_curved_for_round_shape(
                    params, layer, track_halfwidth, vec_t, other, other_pos, &mut pts,
                );
                corners = curve_poly;
            }
        } else {
            let mut td_width = kiround(item_width(other, layer) as f64 * params.best_width_ratio);
            if params.td_max_width > 0 && params.td_max_width < td_width {
                td_width = params.td_max_width;
            }

            if two_segments {
                let curve_poly = self.compute_curved_for_rect_shape(
                    params, td_width, track_halfwidth, &pts, intersection, other, other_pos, layer,
                );
                corners.push(point_b);
                if !skip_junction_b {
                    corners.push(junction_b_seg2);
                }
                corners.extend(curve_poly);
                if !skip_junction_a {
                    corners.push(junction_a_seg2);
                }
                corners.push(point_a);
            } else {
                let curve_poly = self.compute_curved_for_rect_shape(
                    params, td_width, track_halfwidth, &pts, intersection, other, other_pos, layer,
                );
                corners = curve_poly;
            }
        }

        Some(corners)
    }

    // ---------------------------------------------------------------------
    // findAnchorPointsOnTrack (teardrop_utils.cpp:861)
    // ---------------------------------------------------------------------
    #[allow(clippy::too_many_arguments)]
    fn find_anchor_points_on_track(
        &self,
        params: &TeardropParameters,
        a_start: &mut Vector2I,
        a_end: &mut Vector2I,
        a_intersection: &mut Vector2I,
        track: &mut PcbTrack,
        arc: &mut Option<PcbArc>,
        switched_track: &mut bool,
        other: &AnchorItem,
        other_pos: Vector2I,
        effective_td_len: &mut i32,
    ) -> bool {
        let mut start = track.start;
        let mut end = track.end;
        let layer = track.item.layer;
        let radius = item_width(other, layer) / 2;

        let mut target_length = kiround(item_width(other, layer) as f64 * params.best_length_ratio);
        if params.td_max_len > 0 {
            target_length = params.td_max_len.min(target_length);
        }

        let mut need_swap = false;
        if !self.item_hit_test(other, start, layer) {
            std::mem::swap(&mut start, &mut end);
            need_swap = true;
        }

        // C++ builds the shape at `aOtherPos` (`teardrop_utils.cpp:894`).
        let mut shapebuffer = if item_is_round(other, layer) {
            crate::geom::round_item_polygon(other_pos, radius, self.max_error)
        } else {
            item_outline_polygon(other, layer, self.max_error)
        };
        let outline = shapebuffer.outline_mut(0);
        outline.set_closed(true);

        let mut pts: Vec<Intersection> = Vec::new();
        let pt_count = if let Some(a) = arc.as_ref() {
            let sa = ShapeArc::from_three_points(a.track.start, a.mid, a.track.end, a.track.width);
            let poly = ShapeLineChain::from_points(&sa.convert_to_polyline(self.max_error, None), false);
            outline.intersect_chain(&poly, &mut pts, false)
        } else {
            outline.intersect_seg(&Seg::new(start, end), &mut pts)
        };

        if pt_count < 1 {
            return false;
        }

        *a_intersection = pts[0].p;
        start = *a_intersection;

        let seg_len = Seg::new(start, end).length();
        let mut actual_td_len = target_length.min(seg_len);
        let ref_length_point = start;

        if actual_td_len < target_length && params.allow_use_two_tracks {
            let mut consumed = 0;
            // NOTE(kicad parity): the C++ `while` body unconditionally `break`s at
            // the end (only one connected segment is ever followed).
            #[allow(clippy::never_loop)]
            while actual_td_len + consumed < target_length {
                let (connected, match_type) = self.find_touching_track(track, end);
                let Some(connected) = connected else { break };

                const K_MIN_COS: f64 = 0.5;
                let first_dir = normalize_vector(end - ref_length_point);
                let second_dir = if match_type == MatchType::Start {
                    normalize_vector(connected.end - connected.start)
                } else {
                    normalize_vector(connected.start - connected.end)
                };
                let cos_angle = first_dir.0 * second_dir.0 + first_dir.1 * second_dir.1;
                if cos_angle < K_MIN_COS {
                    break;
                }

                consumed += actual_td_len;
                actual_td_len = (target_length - consumed).min(track_length(&connected) as i32);
                *track = connected.clone();
                *arc = None;
                *switched_track = true;
                end = connected.end;
                start = connected.start;
                need_swap = false;
                if match_type != MatchType::Start {
                    std::mem::swap(&mut start, &mut end);
                    need_swap = true;
                }
                break;
            }
        }

        // Arc refinement.
        if let Some(a) = arc.as_ref() {
            let mut sa =
                ShapeArc::from_three_points(a.track.start, a.mid, a.track.end, a.track.width);
            if need_swap {
                sa.reverse();
            }
            let poly = sa.convert_to_polyline(self.max_error, None);
            if poly.len() as i32 > 2 {
                for ii in (0..poly.len() as i32).rev() {
                    let dist_from_start = (poly[ii as usize] - start).euclidean_norm();
                    if dist_from_start < actual_td_len || ii == 0 {
                        start = poly[ii as usize];
                        if ii < poly.len() as i32 - 1 {
                            end = poly[(ii + 1) as usize];
                        }
                        actual_td_len -= (start - ref_length_point).euclidean_norm();
                        if actual_td_len < 0 {
                            actual_td_len = 0;
                        }
                        actual_td_len = actual_td_len.min((end - start).euclidean_norm());
                        break;
                    }
                }
            }
        }

        *a_start = start;
        *a_end = end;
        *effective_td_len = actual_td_len;
        true
    }

    /// `findTouchingTrack` (`teardrop_utils.cpp:247`).
    fn find_touching_track(&self, track_ref: &PcbTrack, end_point: Vector2I) -> (Option<PcbTrack>, MatchType) {
        let mut matches = 0;
        let mut candidate: Option<PcbTrack> = None;
        let mut match_type = MatchType::None;
        let layer = track_ref.item.layer;

        for ti in &self.board.tracks {
            let cur: &PcbTrack = match ti {
                TrackItem::Track(t) => t,
                TrackItem::Arc(a) => &a.track,
                TrackItem::Via(_) => continue,
            };
            if cur.item.layer != layer {
                continue;
            }
            // Skip the reference track itself (compare by uuid).
            if cur.item.uuid == track_ref.item.uuid {
                continue;
            }
            let m = is_point_on_ends(cur, end_point, self.tolerance);
            if m != 0 {
                matches += 1;
                if matches > 1 {
                    if let Some(prev) = &candidate {
                        let previous_len = track_length(prev);
                        let curr_len = track_length(cur);
                        if previous_len >= curr_len {
                            continue;
                        }
                    }
                }
                match_type = if m & STARTPOINT != 0 && m & ENDPOINT != 0 {
                    // both bits — C++ stores last-set match; STARTPOINT|ENDPOINT
                    // is treated by the consumer as "not STARTPOINT-only".
                    MatchType::End
                } else if m & STARTPOINT != 0 {
                    MatchType::Start
                } else {
                    MatchType::End
                };
                candidate = Some(cur.clone());
            }
        }

        (candidate, match_type)
    }

    // ---------------------------------------------------------------------
    // computeAnchorPoints (teardrop_utils.cpp:675)
    // ---------------------------------------------------------------------
    fn compute_anchor_points(
        &self,
        params: &TeardropParameters,
        layer: PcbLayerId,
        item: &AnchorItem,
        pos: Vector2I,
        pts: &mut [Vector2I],
    ) -> bool {
        let mut preferred_width =
            kiround(item_width(item, layer) as f64 * params.best_width_ratio);
        let mut force_clip = params.best_width_ratio < 1.0;

        let mut c_buffer = if item_is_round(item, layer) {
            crate::geom::round_item_polygon(pos, item_width(item, layer) / 2, self.max_error)
        } else if let AnchorItem::Pad(pad) = item {
            force_clip = true;
            preferred_width = kiround(item_width(item, layer) as f64 * params.best_width_ratio);
            crate::geom::pad_transform_shape_to_polygon(pad, layer, self.max_error)
        } else {
            crate::geom::round_item_polygon(pos, item_width(item, layer) / 2, self.max_error)
        };

        if force_clip || (params.td_max_width > 0 && params.td_max_width < preferred_width) {
            let halfsize = params.td_max_width.min(preferred_width) / 2;
            let ref_on_track = (pts[0] + pts[1]) / 2.0;
            let teardrop_axis = pts[3] - ref_on_track;
            let orient = EdaAngle::from_vector(teardrop_axis);
            let len = teardrop_axis.euclidean_norm();

            let mut clipping_rect = ShapePolySet::new();
            clipping_rect.new_outline();
            clipping_rect.append(Vector2I::new(0, -halfsize));
            clipping_rect.append(Vector2I::new(0, halfsize));
            clipping_rect.append(Vector2I::new(len, halfsize));
            clipping_rect.append(Vector2I::new(len, -halfsize));

            clipping_rect.rotate(-orient, Vector2I::new(0, 0));
            clipping_rect.move_by(ref_on_track);

            c_buffer.boolean_intersection(&clipping_rect);
        }

        if c_buffer.outline_count() == 0 {
            return false;
        }

        let padpoly = c_buffer.outline(0);
        let points: Vec<Vector2I> = padpoly.cpoints().to_vec();

        let mut initial_points = vec![pts[0], pts[1]];
        for pt in &points {
            initial_points.push(*pt);
        }

        let hull = convex_hull(&initial_points);

        let mut point_c = Vector2I::new(0, 0);
        let mut point_e = Vector2I::new(0, 0);
        let mut found_start: i32 = -1;
        let mut found_end: i32 = -1;
        let start = pts[0];
        let pend = pts[1];
        let hlen = hull.len();

        if hlen == 0 {
            return false;
        }

        for ii in 0..hlen {
            let next = if ii + 1 >= hlen { 0 } else { ii + 1 };
            let prev = if ii == 0 { hlen - 1 } else { ii - 1 };

            if hull[ii] == start {
                point_e = if hull[next] != pend { hull[next] } else { hull[prev] };
                found_start = ii as i32;
            }
            if hull[ii] == pend {
                point_c = if hull[next] != start { hull[next] } else { hull[prev] };
                found_end = ii as i32;
            }
        }

        if found_start < 0 {
            let mut ii = found_end - 1;
            if ii < 0 {
                ii = hlen as i32 - 1;
            }
            point_e = hull[ii as usize];
        }
        if found_end < 0 {
            let mut ii = found_start - 1;
            if ii < 0 {
                ii = hlen as i32 - 1;
            }
            point_c = hull[ii as usize];
        }

        pts[2] = point_c;
        pts[4] = point_e;

        let area1 = ShapeLineChain::from_points(pts, true).area(true);
        pts.swap(2, 4);
        let area2 = ShapeLineChain::from_points(pts, true).area(true);
        if area1 > area2 {
            pts.swap(2, 4);
        }

        true
    }

    // ---------------------------------------------------------------------
    // Off-center symmetric adjustment (computeTeardropPolygon round branch)
    // ---------------------------------------------------------------------
    #[allow(clippy::too_many_arguments)]
    fn symmetric_adjust(
        &self,
        params: &TeardropParameters,
        other: &AnchorItem,
        layer: PcbLayerId,
        other_pos: Vector2I,
        intersection: Vector2I,
        vec_via: (f64, f64),
        pad_radius: i32,
        track_halfwidth: i32,
        pts: &mut [Vector2I],
    ) {
        let perp_via = (-vec_via.1, vec_via.0);
        let pad_offset = (
            (other_pos.x - intersection.x) as f64,
            (other_pos.y - intersection.y) as f64,
        );
        let perp_dist_to_center = pad_offset.0 * perp_via.0 + pad_offset.1 * perp_via.1;

        if perp_dist_to_center.abs() <= pad_radius as f64 * 0.1 {
            return;
        }
        let d = perp_dist_to_center.abs();
        if d >= pad_radius as f64 {
            return;
        }

        let max_symmetric = pad_radius as f64 - d;
        let preferred_width = kiround(item_width(other, layer) as f64 * params.best_width_ratio);
        let mut max_half_width = preferred_width / 2;
        if params.td_max_width > 0 {
            max_half_width = max_half_width.min(params.td_max_width / 2);
        }
        let sym_half_width = max_symmetric.min(max_half_width as f64);
        if sym_half_width <= track_halfwidth as f64 {
            return;
        }

        let center = (other_pos.x as f64, other_pos.y as f64);
        let r = pad_radius as f64;
        let proj_along_track = pad_offset.0 * vec_via.0 + pad_offset.1 * vec_via.1;

        let find = |perp_dist: f64| -> Vector2I {
            let line_origin = (
                intersection.x as f64 + vec_via.0 * proj_along_track + perp_via.0 * perp_dist,
                intersection.y as f64 + vec_via.1 * proj_along_track + perp_via.1 * perp_dist,
            );
            let oc = (line_origin.0 - center.0, line_origin.1 - center.1);
            let b_coeff = oc.0 * vec_via.0 + oc.1 * vec_via.1;
            let c_coeff = oc.0 * oc.0 + oc.1 * oc.1 - r * r;
            let disc = b_coeff * b_coeff - c_coeff;
            if disc < 0.0 {
                return Vector2I::new(kiround(line_origin.0), kiround(line_origin.1));
            }
            let sqrt_disc = disc.sqrt();
            let t1 = -b_coeff - sqrt_disc;
            let t2 = -b_coeff + sqrt_disc;
            let p1 = (line_origin.0 + vec_via.0 * t1, line_origin.1 + vec_via.1 * t1);
            let p2 = (line_origin.0 + vec_via.0 * t2, line_origin.1 + vec_via.1 * t2);
            let int_pt = (intersection.x as f64, intersection.y as f64);
            let d1 = ((p1.0 - int_pt.0).powi(2) + (p1.1 - int_pt.1).powi(2)).sqrt();
            let d2 = ((p2.0 - int_pt.0).powi(2) + (p2.1 - int_pt.1).powi(2)).sqrt();
            if d1 < d2 {
                Vector2I::new(kiround(p1.0), kiround(p1.1))
            } else {
                Vector2I::new(kiround(p2.0), kiround(p2.1))
            }
        };

        pts[2] = find(-sym_half_width);
        pts[4] = find(sym_half_width);
    }

    // ---------------------------------------------------------------------
    // computeCurvedForRoundShape (teardrop_utils.cpp:310)
    // ---------------------------------------------------------------------
    #[allow(clippy::too_many_arguments)]
    fn compute_curved_for_round_shape(
        &self,
        params: &TeardropParameters,
        layer: PcbLayerId,
        track_halfwidth: i32,
        track_dir: (f64, f64),
        other: &AnchorItem,
        other_pos: Vector2I,
        pts: &mut [Vector2I],
    ) -> Vec<Vector2I> {
        let max_error = self.max_error;

        let mut vpercent = params.best_width_ratio;
        let td_height = kiround(item_width(other, layer) as f64 * vpercent);
        if params.td_max_width > 0 && params.td_max_width < td_height {
            vpercent *= params.td_max_width as f64 / td_height as f64;
        }

        let mut radius = item_width(other, layer) / 2;
        if radius == 0 {
            radius = 1;
        }

        let min_vpercent = track_halfwidth as f64 / radius as f64;
        let weaken = (vpercent - min_vpercent) / (1.0 - min_vpercent) / radius as f64;

        // Project pts[2], pts[4] to circle edge if off.
        let mut vec_c = pts[2] - other_pos;
        let dist_c = vec_c.euclidean_norm() as f64;
        if dist_c > 0.0 && (dist_c - radius as f64).abs() > max_error as f64 {
            pts[2] = other_pos + vec_c.resize(radius);
            vec_c = pts[2] - other_pos;
        }
        let mut vec_e = pts[4] - other_pos;
        let dist_e = vec_e.euclidean_norm() as f64;
        if dist_e > 0.0 && (dist_e - radius as f64).abs() > max_error as f64 {
            pts[4] = other_pos + vec_e.resize(radius);
            vec_e = pts[4] - other_pos;
        }

        let bias_bc = 0.5 * Seg::new(pts[1], pts[2]).length() as f64;
        let bias_ae = 0.5 * Seg::new(pts[4], pts[0]).length() as f64;

        let tangent_c = Vector2I::new(
            kiround(pts[2].x as f64 - vec_c.y as f64 * bias_bc * weaken),
            kiround(pts[2].y as f64 + vec_c.x as f64 * bias_bc * weaken),
        );
        let tangent_e = Vector2I::new(
            kiround(pts[4].x as f64 + vec_e.y as f64 * bias_ae * weaken),
            kiround(pts[4].y as f64 - vec_e.x as f64 * bias_ae * weaken),
        );
        let tangent_b = Vector2I::new(
            kiround(pts[1].x as f64 - track_dir.0 * bias_bc),
            kiround(pts[1].y as f64 - track_dir.1 * bias_bc),
        );
        let tangent_a = Vector2I::new(
            kiround(pts[0].x as f64 - track_dir.0 * bias_ae),
            kiround(pts[0].y as f64 - track_dir.1 * bias_ae),
        );

        let mut poly = Vec::new();
        let curve1 = BezierPoly::cubic(pts[1], tangent_b, tangent_c, pts[2]).get_poly(max_error);
        poly.extend(curve1);
        poly.push(pts[3]);
        let curve2 = BezierPoly::cubic(pts[4], tangent_e, tangent_a, pts[0]).get_poly(max_error);
        poly.extend(curve2);

        poly
    }

    // ---------------------------------------------------------------------
    // computeCurvedForRectShape (teardrop_utils.cpp:543)
    // ---------------------------------------------------------------------
    #[allow(clippy::too_many_arguments)]
    fn compute_curved_for_rect_shape(
        &self,
        _params: &TeardropParameters,
        _td_width: i32,
        _track_halfwidth: i32,
        pts: &[Vector2I],
        intersection: Vector2I,
        other: &AnchorItem,
        other_pos: Vector2I,
        layer: PcbLayerId,
    ) -> Vec<Vector2I> {
        let max_error = self.max_error;

        let side1 = pts[2] - pts[1];
        let side2 = pts[4] - pts[0];
        let track_dir = intersection - (pts[0] + pts[1]) / 2.0;

        let mut is_round_rect = false;
        let mut is_oval = false;
        let mut corner_radius = 0;
        let mut pad_size = Vector2I::new(0, 0);
        let mut pad_rotation = EdaAngle::from_degrees(0.0);

        if let AnchorItem::Pad(pad) = other {
            let shape = pad.padstack.shape(layer);
            if shape == PadShape::Roundrect {
                is_round_rect = true;
                corner_radius = round_rect_corner_radius(pad, layer);
                pad_size = pad.padstack.size(layer);
                pad_rotation = pad.padstack.orientation;
            } else if shape == PadShape::Oval {
                is_oval = true;
                pad_size = pad.padstack.size(layer);
                pad_rotation = pad.padstack.orientation;
            }
        }

        let mut poly = Vec::new();

        // First Bezier: track B -> pad C.
        let ctrl1 = pts[1] + track_dir.resize(kiround(side1.euclidean_norm() as f64 / 4.0));
        let toward_track = -track_dir;
        let mut ctrl2 = (pts[2] + intersection) / 2.0;

        if is_round_rect && corner_radius > 0 {
            if let Some(corner_center) =
                is_point_on_rounded_corner(pts[2], other_pos, pad_size, corner_radius, pad_rotation)
            {
                let bias = 0.5 * side1.euclidean_norm() as f64;
                ctrl2 = compute_corner_tangent_control_point(pts[2], corner_center, bias, toward_track);
            }
        } else if is_oval {
            if let Some(arc_center) = is_point_on_oval_end(pts[2], other_pos, pad_size, pad_rotation) {
                let bias = 0.5 * side1.euclidean_norm() as f64;
                ctrl2 = compute_corner_tangent_control_point(pts[2], arc_center, bias, toward_track);
            }
        }

        let curve1 = BezierPoly::cubic(pts[1], ctrl1, ctrl2, pts[2]).get_poly(max_error);
        poly.extend(curve1);
        poly.push(pts[3]);

        // Second Bezier: pad E -> track A.
        let mut ctrl1b = (pts[4] + intersection) / 2.0;
        if is_round_rect && corner_radius > 0 {
            if let Some(corner_center) =
                is_point_on_rounded_corner(pts[4], other_pos, pad_size, corner_radius, pad_rotation)
            {
                let bias = 0.5 * side2.euclidean_norm() as f64;
                ctrl1b = compute_corner_tangent_control_point(pts[4], corner_center, bias, toward_track);
            }
        } else if is_oval {
            if let Some(arc_center) = is_point_on_oval_end(pts[4], other_pos, pad_size, pad_rotation) {
                let bias = 0.5 * side2.euclidean_norm() as f64;
                ctrl1b = compute_corner_tangent_control_point(pts[4], arc_center, bias, toward_track);
            }
        }

        let ctrl2b = pts[0] + track_dir.resize(kiround(side2.euclidean_norm() as f64 / 4.0));
        let curve2 = BezierPoly::cubic(pts[4], ctrl1b, ctrl2b, pts[0]).get_poly(max_error);
        poly.extend(curve2);

        poly
    }

    // ---------------------------------------------------------------------
    // AddTeardropsOnTracks (teardrop.cpp:450)
    // ---------------------------------------------------------------------
    fn add_teardrops_on_tracks(&mut self, conn: &ConnectivityMap) {
        let mut params = self.board.design_settings.teardrop_params_list.params[TargetTd::Track as usize].clone();

        // Group tracks (PCB_TRACE_T / PCB_ARC_T) by (layer, netcode). Keep the
        // board index alongside each track for connectivity lookups.
        use std::collections::BTreeMap;
        let mut groups: BTreeMap<(PcbLayerId, i32), Vec<(usize, PcbTrack)>> = BTreeMap::new();
        for (idx, ti) in self.board.tracks.iter().enumerate() {
            let t: &PcbTrack = match ti {
                TrackItem::Track(t) => t,
                TrackItem::Arc(a) => &a.track,
                TrackItem::Via(_) => continue,
            };
            groups
                .entry((t.item.layer, t.connected.net_code))
                .or_default()
                .push((idx, t.clone()));
        }

        for (_key, sublist) in groups.iter_mut() {
            if sublist.len() <= 1 {
                continue;
            }
            sublist.sort_by_key(|(_, t)| t.width);
            let min_w = sublist.first().unwrap().1.width;
            let max_w = sublist.last().unwrap().1.width;
            if max_w == min_w {
                continue;
            }

            for ii in 0..sublist.len() - 1 {
                let (track_idx, track) = sublist[ii].clone();
                let track_len = track_length(&track) as i32;
                let mut min_width = track.width;

                params.width_to_size_filter_ratio = params.width_to_size_filter_ratio.max(0.1);
                let th = 1.0 / params.width_to_size_filter_ratio;
                min_width = kiround(min_width as f64 * th);

                #[allow(clippy::needless_range_loop)]
                for jj in ii + 1..sublist.len() {
                    let candidate = sublist[jj].1.clone();
                    if min_width >= candidate.width {
                        continue;
                    }
                    if track_len <= candidate.width / 2 {
                        continue;
                    }

                    let mut pos = candidate.start;
                    let mut match_points = is_point_on_ends(&track, pos, self.tolerance);
                    if match_points == 0 {
                        pos = candidate.end;
                        match_points = is_point_on_ends(&track, pos, self.tolerance);
                    }
                    if match_points == 0 {
                        continue;
                    }

                    // Pads/vias have priority — skip if one is at this position.
                    let (cpads, cvias) = self.connected_pads_and_vias(&track, track_idx, conn);
                    let mut existing = false;
                    for pad in &cpads {
                        if pad_hit_test(pad, pos, 0, track.item.layer, self.max_error) {
                            existing = true;
                        }
                    }
                    for via in &cvias {
                        if via_hit_test(via, pos, 0, track.item.layer) {
                            existing = true;
                        }
                    }
                    if existing {
                        continue;
                    }

                    let cand_item = AnchorItem::Track(&candidate);
                    self.try_create_track_teardrop(
                        &params,
                        TeardropVariant::TrackEnd,
                        &track,
                        None,
                        &cand_item,
                        pos,
                    );
                }
            }
        }
    }

    // ---------------------------------------------------------------------
    // setTeardropPriorities (teardrop.cpp:406)
    // ---------------------------------------------------------------------
    fn set_teardrop_priorities(&mut self) {
        for td in self.created.iter_mut() {
            td.outline_area = outline_area(&td.outline);
        }

        self.created.sort_by(|a, b| {
            if a.layer == b.layer {
                if a.outline_area != b.outline_area {
                    b.outline_area
                        .partial_cmp(&a.outline_area)
                        .unwrap_or(std::cmp::Ordering::Equal)
                } else {
                    a.uuid.as_string().cmp(&b.uuid.as_string())
                }
            } else {
                (a.layer as i32).cmp(&(b.layer as i32))
            }
        });

        let mut curr_layer = -1i32;
        let mut priority_base = MAGIC_TEARDROP_ZONE_ID;
        for td in self.created.iter_mut() {
            if (td.layer as i32) != curr_layer {
                curr_layer = td.layer as i32;
                priority_base = MAGIC_TEARDROP_ZONE_ID;
            }
            td.priority = priority_base;
            priority_base += 1;
        }
    }
}

// -------------------------------------------------------------------------
// Free helpers
// -------------------------------------------------------------------------

/// `NormalizeVector` (`teardrop_utils.cpp:294`).
fn normalize_vector(v: Vector2I) -> (f64, f64) {
    let x = v.x as f64;
    let y = v.y as f64;
    let norm = (x * x + y * y).sqrt();
    (x / norm, y / norm)
}

/// `computeCornerTangentControlPoint` (`teardrop_utils.cpp:401`).
fn compute_corner_tangent_control_point(
    anchor: Vector2I,
    corner_center: Vector2I,
    bias: f64,
    desired_dir: Vector2I,
) -> Vector2I {
    let radial = anchor - corner_center;
    if radial.euclidean_norm() == 0 {
        return anchor;
    }
    let tangent1 = Vector2I::new(radial.y, -radial.x);
    let tangent2 = Vector2I::new(-radial.y, radial.x);
    let dot1 = (tangent1.x as i64) * (desired_dir.x as i64) + (tangent1.y as i64) * (desired_dir.y as i64);
    let dot2 = (tangent2.x as i64) * (desired_dir.x as i64) + (tangent2.y as i64) * (desired_dir.y as i64);
    let tangent = if dot1 > dot2 { tangent1 } else { tangent2 };
    anchor + tangent.resize(kiround(bias))
}

/// `isPointOnRoundedCorner` (`teardrop_utils.cpp:503`).
fn is_point_on_rounded_corner(
    point: Vector2I,
    pad_pos: Vector2I,
    pad_size: Vector2I,
    corner_radius: i32,
    rotation: EdaAngle,
) -> Option<Vector2I> {
    let mut local_pt = point - pad_pos;
    kicad_math::trigo::rotate_point(&mut local_pt, rotation);

    let half_w = pad_size.x / 2;
    let half_h = pad_size.y / 2;
    let inner_half_w = half_w - corner_radius;
    let inner_half_h = half_h - corner_radius;

    let in_corner_x = local_pt.x.abs() > inner_half_w;
    let in_corner_y = local_pt.y.abs() > inner_half_h;
    if !in_corner_x || !in_corner_y {
        return None;
    }

    let corner_x = if local_pt.x > 0 { inner_half_w } else { -inner_half_w };
    let corner_y = if local_pt.y > 0 { inner_half_h } else { -inner_half_h };
    let mut corner_center = Vector2I::new(corner_x, corner_y);
    kicad_math::trigo::rotate_point(&mut corner_center, -rotation);
    corner_center += pad_pos;
    Some(corner_center)
}

/// `isPointOnOvalEnd` (`teardrop_utils.cpp:440`).
fn is_point_on_oval_end(
    point: Vector2I,
    pad_pos: Vector2I,
    pad_size: Vector2I,
    rotation: EdaAngle,
) -> Option<Vector2I> {
    let mut local_pt = point - pad_pos;
    kicad_math::trigo::rotate_point(&mut local_pt, rotation);

    let half_w = pad_size.x / 2;
    let half_h = pad_size.y / 2;
    let radius = half_w.min(half_h);
    let is_horizontal = half_w > half_h;

    let mut arc_center;
    if is_horizontal {
        let center_offset = half_w - radius;
        if local_pt.x.abs() <= center_offset {
            return None;
        }
        let center_x = if local_pt.x > 0 { center_offset } else { -center_offset };
        arc_center = Vector2I::new(center_x, 0);
    } else {
        let center_offset = half_h - radius;
        if local_pt.y.abs() <= center_offset {
            return None;
        }
        let center_y = if local_pt.y > 0 { center_offset } else { -center_offset };
        arc_center = Vector2I::new(0, center_y);
    }

    kicad_math::trigo::rotate_point(&mut arc_center, -rotation);
    arc_center += pad_pos;
    Some(arc_center)
}

/// Outline area (closed polygon, absolute) used by priority sorting
/// (`ZONE::GetOutlineArea` via `SHAPE_LINE_CHAIN::Area`).
fn outline_area(pts: &[Vector2I]) -> f64 {
    ShapeLineChain::from_points(pts, true).area(true)
}

/// True if a pad is on the given copper layer.
fn pad_on_layer(pad: &Pad, layer: PcbLayerId) -> bool {
    pad.padstack.layer_set.test(layer)
}

/// True if a via spans the given copper layer.
fn via_on_layer(via: &PcbVia, layer: PcbLayerId) -> bool {
    // Through vias span all copper; for simplicity (and matching the common
    // case) we treat the via as present on the track's copper layer.
    let _ = via;
    layer.is_copper()
}
