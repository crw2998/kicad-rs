//! Board-edge (`Edge.Cuts` / `Margin`) geometry for the router.
//!
//! Until R4 the PNS world knew nothing about the board outline: `SyncWorld`
//! walked pads/tracks/vias/rule-areas only, so the router happily walked a line
//! *around the outside of the board* to dodge an obstacle and committed it.
//! `pcbr drc` then reported a pile of `copper_edge_clearance` errors that no
//! cheap in-loop gate (`conflicts`, `status`) could see — round-3 finding R3-24.
//!
//! This module is the ONE decomposition of the board outline, shared by:
//!
//! 1. [`crate::pns_board_iface::BoardWorld::sync`], which turns each primitive
//!    into a non-routable, net-less `SOLID` spanning every copper layer, so the
//!    router treats the outline as an obstacle while it is placing a line; and
//! 2. `pcbr`'s post-route commit gate, which re-checks the copper a route
//!    actually laid against the same primitives before persisting it.
//!
//! Sharing it matters: a router that avoids a *different* edge from the one the
//! DRC checks is just a new bug. The decomposition therefore mirrors
//! `kicad-drc`'s `drc_test_provider_edge_clearance.cpp` port
//! (`crates/kicad-drc/src/providers/edge_clearance.rs::decompose_edges`)
//! primitive for primitive.
//!
//! All C++ line references below are at the pinned corpus commit
//! `87de73b20bb971b71dcf7f67d54867249acbeb98` (also checked against tag
//! `9.0.2`, where every cited construct is byte-identical — see COVERAGE.md).
//!
//! * every `PCB_SHAPE` on `Edge.Cuts` or `Margin` (board drawings *and*
//!   footprint drawings) is expanded with the same
//!   [`pcb_shape_collision_shapes`] the DRC snapshot uses.
//!   `drc_test_provider_edge_clearance.cpp:307`
//!   (`forEachGeometryItem( { PCB_SHAPE_T }, LSET( { Edge_Cuts, Margin } ), … )`);
//!   PNS agrees — `pns_kicad_iface.cpp:2023` (`syncGraphicalItem`, the
//!   `Edge_Cuts || Margin` arm) and `:2359`/`:2284` for footprint vs. board
//!   drawings;
//! * `Edge.Cuts` strokes are forced to width 0 (`force_zero`), `Margin` strokes
//!   keep their width. `drc_test_provider_edge_clearance.cpp:313`
//!   (`if( item->IsOnLayer( Edge_Cuts ) ) stroke.SetWidth( 0 );`) and the
//!   identical `Edge_Cuts`-only rule in `pns_kicad_iface.cpp:2044`;
//! * closed outlines (`Simple`/`LineChain`/`Rect`) become their boundary
//!   segments, so a one-piece board rectangle behaves as an outline and not as
//!   a filled plate that swallows the whole board.
//!   `drc_test_provider_edge_clearance.cpp:316`
//!   (`SHAPE_T::RECTANGLE && !shape->IsSolidFill()` → one `PCB_SHAPE` per
//!   boundary segment, "a single rectangle for the board would defeat the
//!   RTree"). NOTE(kicad parity / deviation): the C++ gates this on
//!   `!IsSolidFill()` and applies it to `RECTANGLE` only; we apply it to every
//!   closed primitive unconditionally. Only a *solid-filled* outline shape can
//!   tell the difference, which no manufacturable board carries;
//! * a slotted NPTH pad hole (`drill.x != drill.y`) is a milled edge and counts
//!   as one. `drc_test_provider_edge_clearance.cpp:404-409`
//!   ("edge-clearances are for milling tolerances"); PNS reaches the same
//!   constraint through `PNS_PCBNEW_RULE_RESOLVER::IsNonPlatedSlot`
//!   (`pns_kicad_iface.cpp:478-497`, the same `NPTH && DrillSizeX != DrillSizeY`
//!   test) rather than through the outline sync;
//! * castellated pads' holes are collected separately: they are the documented
//!   *exemption* — copper is allowed to cross the outline inside a castellation.
//!   DRC: collected at `drc_test_provider_edge_clearance.cpp:412-413`, skipped
//!   at `:217-225`. PNS: `pns_kicad_iface.cpp:2342-2346`
//!   (`pad->GetProperty() == PAD_PROP::CASTELLATED` →
//!   `aWorld->AddEdgeExclusion( pad->GetEffectiveHoleShape()->Clone() )`),
//!   stored by `NODE::AddEdgeExclusion` (`pns_node.cpp:791`) and consumed by
//!   `NODE::QueryEdgeExclusions` (`pns_node.cpp:797`) from
//!   `ITEM::collideSimple` (`pns_item.cpp:229`, `:251`).
//!
//! Known gaps, inherited from the DRC port itself: the rounded-rectangle
//! corner-radius special case, and `Circle` outlines modelled as disks rather
//! than rings (identical for anything outside the circle, which is where copper
//! sits on a round board).

use kicad_connectivity::effective_shape::{
    arc_effective_shape, track_effective_shape, via_effective_shape,
};
use kicad_drc::board_adapter::{
    collide_shape_lists, pcb_shape_collision_shapes, shapes_collide_point, PreparedDrc,
};
use kicad_drc::drc_rule::{DrcConstraintType, Severity};
use kicad_drc::item::{DrcItem, KicadT, ViaKind};
use kicad_math::{OwnedShape, ShapeSegment, Vector2I};
use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::footprint::FootprintGraphicItem;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pad::Pad;
use kicad_pcb::padstack::{PadAttrib, PadProp};
use kicad_pcb::pcb_shape::PcbShape;

/// One board-edge source item (a `PCB_SHAPE` on `Edge.Cuts`/`Margin`, or a
/// slotted NPTH hole) plus the primitives it decomposes into.
///
/// The primitives are grouped per source item so the router can allocate ONE
/// board-item record (and therefore one clearance-cache key and one reported
/// identity) per outline shape, exactly as the DRC reports one violation per
/// (item, edge source, position).
#[derive(Clone, Debug)]
pub struct BoardEdgeItem {
    /// The source board item's KIID string.
    pub uuid: String,
    /// The DRC snapshot item the `EDGE_CLEARANCE` rule is evaluated against.
    pub drc: DrcItem,
    /// The decomposed collision primitives (zero-width for `Edge.Cuts`).
    pub shapes: Vec<OwnedShape>,
}

/// Everything the router and the commit gate need to know about the outline.
#[derive(Clone, Debug, Default)]
pub struct BoardEdgeModel {
    pub items: Vec<BoardEdgeItem>,
    /// Castellated pads' hole shapes: copper crossing the outline *here* is
    /// legal and neither the router nor the gate may flag it.
    pub castellation_holes: Vec<OwnedShape>,
}

impl BoardEdgeModel {
    /// Does the board carry any outline at all? A board with no `Edge.Cuts`
    /// (several harness fixtures, and any board before `init` draws one) has no
    /// edge to respect, and both the router and the gate become no-ops.
    pub fn is_empty(&self) -> bool {
        self.items.iter().all(|i| i.shapes.is_empty())
    }
}

/// Is this layer a board-edge layer for clearance purposes?
fn is_edge_layer(layer: PcbLayerId) -> bool {
    layer == PcbLayerId::EdgeCuts || layer == PcbLayerId::Margin
}

fn lset_single(layer: PcbLayerId) -> Lset {
    let mut s = Lset::new();
    s.set(layer);
    s
}

/// The DRC snapshot item for an outline `PCB_SHAPE`, mirroring
/// `BoardSnapshot::push_shape` for the fields `EvalRules` reads (type, layer,
/// layer set, stroke width, position, uuid). An `Edge.Cuts`/`Margin` shape is
/// never on copper and never connected, so `is_connected` / `on_copper_layer`
/// are false and it carries no netclass.
fn drc_for_edge_shape(s: &PcbShape) -> DrcItem {
    DrcItem {
        kicad_type: Some(KicadT::Shape),
        layer: Some(s.item.layer),
        layer_set: lset_single(s.item.layer),
        net_code: Some(s.connected.net_code),
        width: Some(s.shape.stroke.width.max(0)),
        position: Some((s.shape.start.x, s.shape.start.y)),
        is_connected: false,
        on_copper_layer: false,
        uuid: Some(s.item.uuid.as_string()),
        ..Default::default()
    }
}

/// The DRC snapshot item for a slotted NPTH pad acting as a milled edge.
fn drc_for_slot_pad(pad: &Pad) -> DrcItem {
    DrcItem {
        kicad_type: Some(KicadT::Pad),
        layer: Some(pad.item.layer),
        layer_set: pad.padstack.layer_set,
        net_code: Some(pad.connected.net_code),
        pad_kind: Some(kicad_drc::item::PadKind::Npth),
        has_hole: true,
        is_connected: true,
        on_copper_layer: true,
        uuid: Some(pad.item.uuid.as_string()),
        ..Default::default()
    }
}

/// Decompose one outline `PCB_SHAPE` into edge primitives.
///
/// Mirrors `edge_clearance.rs::decompose_edges`: `Edge.Cuts` strokes are forced
/// to width 0, closed boundaries become segments.
fn decompose(s: &PcbShape) -> Vec<OwnedShape> {
    let force_zero = s.item.layer == PcbLayerId::EdgeCuts;
    let mut out: Vec<OwnedShape> = Vec::new();

    for shape in pcb_shape_collision_shapes(s) {
        match shape {
            OwnedShape::Segment(seg) => {
                let width = if force_zero { 0 } else { seg.get_width() };
                out.push(OwnedShape::Segment(ShapeSegment::new(
                    seg.get_seg().a,
                    seg.get_seg().b,
                    width,
                )));
            }
            OwnedShape::Arc(arc) => {
                let mut a = arc.clone();
                if force_zero {
                    a.set_width(0);
                }
                out.push(OwnedShape::Arc(a));
            }
            OwnedShape::Circle(c) => out.push(OwnedShape::Circle(c)),
            OwnedShape::Simple(simple) => {
                let chain = simple.vertices();
                for i in 0..chain.segment_count() {
                    let seg = chain.segment(i);
                    out.push(OwnedShape::Segment(ShapeSegment::new(seg.a, seg.b, 0)));
                }
            }
            OwnedShape::LineChain(chain) => {
                for i in 0..chain.segment_count() {
                    let seg = chain.segment(i);
                    out.push(OwnedShape::Segment(ShapeSegment::new(seg.a, seg.b, 0)));
                }
            }
            OwnedShape::Rect(rect) => {
                let bb = rect.bbox(0);
                let pts = [
                    Vector2I::new(bb.get_left(), bb.get_top()),
                    Vector2I::new(bb.get_right(), bb.get_top()),
                    Vector2I::new(bb.get_right(), bb.get_bottom()),
                    Vector2I::new(bb.get_left(), bb.get_bottom()),
                ];
                for i in 0..4 {
                    out.push(OwnedShape::Segment(ShapeSegment::new(
                        pts[i],
                        pts[(i + 1) % 4],
                        0,
                    )));
                }
            }
        }
    }
    out
}

/// The oblong hole of a slotted pad, as `ShapeSegment` (same construction the
/// DRC snapshot and `pns_board_iface::make_pad_hole` use).
fn pad_hole_shape(pad: &Pad) -> Option<OwnedShape> {
    let d = pad.padstack.drill.size;
    if d.x <= 0 {
        return None;
    }
    let (a, b) = if d.x == d.y || d.y <= 0 {
        (pad.pos, pad.pos)
    } else if d.x > d.y {
        (
            Vector2I::new(pad.pos.x - (d.x - d.y) / 2, pad.pos.y),
            Vector2I::new(pad.pos.x + (d.x - d.y) / 2, pad.pos.y),
        )
    } else {
        (
            Vector2I::new(pad.pos.x, pad.pos.y - (d.y - d.x) / 2),
            Vector2I::new(pad.pos.x, pad.pos.y + (d.y - d.x) / 2),
        )
    };
    let width = d.x.min(if d.y > 0 { d.y } else { d.x });
    Some(OwnedShape::Segment(ShapeSegment::new(a, b, width)))
}

/// Build the shared board-edge model for a board.
pub fn board_edge_model(board: &Board) -> BoardEdgeModel {
    let mut model = BoardEdgeModel::default();

    let push_shape = |s: &PcbShape, model: &mut BoardEdgeModel| {
        if !is_edge_layer(s.item.layer) {
            return;
        }
        let shapes = decompose(s);
        if shapes.is_empty() {
            return;
        }
        model.items.push(BoardEdgeItem {
            uuid: s.item.uuid.as_string(),
            drc: drc_for_edge_shape(s),
            shapes,
        });
    };

    for d in &board.drawings {
        if let BoardDrawingItem::Shape(s) = d {
            push_shape(s, &mut model);
        }
    }
    for fp in &board.footprints {
        for d in &fp.drawings {
            if let FootprintGraphicItem::Shape(s) = d {
                push_shape(s, &mut model);
            }
        }
    }

    for fp in &board.footprints {
        for pad in &fp.pads {
            let drill = pad.padstack.drill.size;
            if pad.attribute == PadAttrib::Npth && drill.x > 0 && drill.x != drill.y {
                // A slotted NPTH hole is milled, i.e. a board edge.
                if let Some(hole) = pad_hole_shape(pad) {
                    model.items.push(BoardEdgeItem {
                        uuid: pad.item.uuid.as_string(),
                        drc: drc_for_slot_pad(pad),
                        shapes: vec![hole],
                    });
                }
            }
            if pad.property == PadProp::Castellated {
                if let Some(hole) = pad_hole_shape(pad) {
                    model.castellation_holes.push(hole);
                }
            }
        }
    }

    model
}

// ---------------------------------------------------------------------------
// The commit-time guard: "does this copper break board-edge clearance?"
// ---------------------------------------------------------------------------
//
// The router avoiding the outline (the SOLIDs `sync_board_edges` plants) is the
// fix; this is the GUARANTEE. PNS can still put copper over an edge by routes
// the placer never saw as a head — a shove that relocates a neighbour, the
// post-processing optimizer straightening a corner — and a harness whose whole
// job is to hand an agent copper it can manufacture must not persist that.
// Callers (`pcbr route`/`autoroute`) roll the attempt back and say why.

/// A board edge with the `EDGE_CLEARANCE` value already resolved for the net
/// being routed, so the check itself needs no DRC engine.
#[derive(Clone, Debug)]
pub struct ResolvedEdgeItem {
    pub uuid: String,
    pub shapes: Vec<OwnedShape>,
    /// Minimum clearance (IU) for a TRACE/ARC against this edge; `-1` when the
    /// rule is ignored or absent here.
    pub track_clearance: i32,
    /// Minimum clearance (IU) for a VIA against this edge.
    pub via_clearance: i32,
}

/// [`board_edge_model`] with every clearance resolved against one net.
#[derive(Clone, Debug, Default)]
pub struct ResolvedBoardEdges {
    pub items: Vec<ResolvedEdgeItem>,
    pub castellation_holes: Vec<OwnedShape>,
    /// `BoardSnapshot::drc_epsilon` — the same slack the DRC subtracts before
    /// it calls a near-miss a violation, so the guard and `pcbr drc` agree on
    /// the boundary case instead of disagreeing by one nanometre.
    pub epsilon: i32,
}

/// One piece of copper that is too close to (or outside) the board outline.
#[derive(Clone, Debug)]
pub struct EdgeHit {
    /// The offending edge item's KIID.
    pub edge_uuid: String,
    pub clearance_iu: i32,
    pub actual_iu: i32,
    pub pos: Vector2I,
}

/// The DRC probe item for copper of `net_code` on `layer`, attributed with the
/// same netclass names the DRC snapshot gave that net so net-class-conditional
/// `edge_clearance` rules resolve identically.
fn probe_item(
    prepared: &PreparedDrc,
    net_code: i32,
    kind: KicadT,
    layer: PcbLayerId,
) -> DrcItem {
    let snapshot = &prepared.snapshot;
    let mut netclass_names: Vec<String> = Vec::new();
    let mut net_name: Option<String> = None;
    for item in &snapshot.items {
        if item.net_code == net_code && item.drc.is_connected {
            if netclass_names.is_empty() {
                netclass_names = item.drc.netclass_names.clone();
            }
            if net_name.is_none() {
                net_name = item.drc.net_name.clone();
            }
            if !netclass_names.is_empty() && net_name.is_some() {
                break;
            }
        }
    }
    DrcItem {
        kicad_type: Some(kind),
        layer: Some(layer),
        layer_set: lset_single(layer),
        net_code: Some(net_code),
        net_name,
        netclass_names,
        via_kind: (kind == KicadT::Via).then_some(ViaKind::Through),
        has_hole: kind == KicadT::Via,
        is_connected: true,
        on_copper_layer: true,
        ..Default::default()
    }
}

/// Resolve every outline primitive's `EDGE_CLEARANCE` for one net.
///
/// The rule is evaluated exactly as `drc_test_provider_edge_clearance` does it:
/// constraint `EDGE_CLEARANCE`, edge item first, on `UndefinedLayer` (the edge
/// test is not a per-layer work unit). Verified:
/// `drc_test_provider_edge_clearance.cpp:208`
/// — `m_drcEngine->EvalRules( aConstraintType, edge, item, UNDEFINED_LAYER )`
/// — and the class comment at `:92-96` says so in as many words ("For edge
/// clearance, EvalRules is layer-agnostic (UNDEFINED_LAYER), so per-layer
/// reports for the same (item, edge, pos) are redundant"). That is also why a
/// single resolution per net is faithful rather than an approximation: the DRC
/// itself never varies this constraint by copper layer.
///
/// The skip conditions mirror `:213` /
/// `constraint.GetSeverity() != RPT_SEVERITY_IGNORE && minClearance >= 0`.
pub fn resolve_board_edges(
    board: &Board,
    prepared: &PreparedDrc,
    net_code: i32,
) -> ResolvedBoardEdges {
    let model = board_edge_model(board);
    let track_probe = probe_item(prepared, net_code, KicadT::Trace, PcbLayerId::FCu);
    let via_probe = probe_item(prepared, net_code, KicadT::Via, PcbLayerId::FCu);

    let resolve = |edge: &DrcItem, other: &DrcItem| -> i32 {
        let c = prepared.engine.eval_rules(
            DrcConstraintType::EdgeClearance,
            Some(edge),
            Some(other),
            PcbLayerId::UndefinedLayer,
        );
        if c.severity() == Severity::Ignore {
            -1
        } else {
            c.value().min()
        }
    };

    ResolvedBoardEdges {
        items: model
            .items
            .iter()
            .map(|i| ResolvedEdgeItem {
                uuid: i.uuid.clone(),
                shapes: i.shapes.clone(),
                track_clearance: resolve(&i.drc, &track_probe),
                via_clearance: resolve(&i.drc, &via_probe),
            })
            .collect(),
        castellation_holes: model.castellation_holes,
        epsilon: prepared.snapshot.drc_epsilon,
    }
}

/// The collision shapes of one committed track item (segment / arc / via).
pub fn track_item_shapes(t: &TrackItem) -> Vec<OwnedShape> {
    match t {
        TrackItem::Track(tr) => track_effective_shape(tr).shapes().to_vec(),
        TrackItem::Arc(a) => arc_effective_shape(a).shapes().to_vec(),
        // A through via is the same circle on every copper layer; the edge test
        // is layer-agnostic, so one layer's shape is the whole story.
        TrackItem::Via(v) => via_effective_shape(v, PcbLayerId::FCu).shapes().to_vec(),
    }
}

impl ResolvedBoardEdges {
    pub fn is_empty(&self) -> bool {
        self.items.iter().all(|i| i.shapes.is_empty())
    }

    /// Does `item` violate board-edge clearance? Returns the worst (closest)
    /// hit, or `None`.
    ///
    /// Castellated pads are the one legal way for copper to reach the outline:
    /// a hit whose contact point falls inside a castellation hole is skipped,
    /// mirroring the DRC provider's exemption (which, like this, applies to
    /// TRACKS and ARCS only, never to vias).
    ///
    /// Verified at `drc_test_provider_edge_clearance.cpp:217-225`: the loop
    /// over `m_castellatedPads` is guarded by
    /// `item->Type() == PCB_TRACE_T || item->Type() == PCB_ARC_T`, so a via
    /// inside a castellation hole *is* reported. Note that the DRC applies the
    /// exemption whatever layer the offending edge is on — `testAgainstEdge` is
    /// called for edges on both `Edge_Cuts` and `Margin` (`:513`) and the
    /// exemption does not look at the edge's layer. PNS is narrower here; see
    /// the version note on `sync_board_edges` in `pns_board_iface.rs`.
    ///
    /// The collision test itself is `:215`,
    /// `itemShape->Collide( shape, std::max( 0, minClearance - m_epsilon ), … )`
    /// — hence `(clearance - epsilon).max(0)` below.
    pub fn check(&self, item: &TrackItem) -> Option<EdgeHit> {
        let (clearance_of, is_track): (fn(&ResolvedEdgeItem) -> i32, bool) = match item {
            TrackItem::Via(_) => ((|i| i.via_clearance) as fn(&ResolvedEdgeItem) -> i32, false),
            _ => ((|i| i.track_clearance) as fn(&ResolvedEdgeItem) -> i32, true),
        };
        let shapes = track_item_shapes(item);
        if shapes.is_empty() {
            return None;
        }
        let mut worst: Option<EdgeHit> = None;
        for edge in &self.items {
            let clearance = clearance_of(edge);
            if clearance < 0 || edge.shapes.is_empty() {
                continue;
            }
            let Some((actual, pos)) =
                collide_shape_lists(&shapes, &edge.shapes, (clearance - self.epsilon).max(0))
            else {
                continue;
            };
            if is_track && shapes_collide_point(&self.castellation_holes, pos, 0) {
                continue;
            }
            let hit = EdgeHit {
                edge_uuid: edge.uuid.clone(),
                clearance_iu: clearance,
                actual_iu: actual,
                pos,
            };
            if worst.as_ref().map(|w| hit.actual_iu < w.actual_iu).unwrap_or(true) {
                worst = Some(hit);
            }
        }
        worst
    }
}
