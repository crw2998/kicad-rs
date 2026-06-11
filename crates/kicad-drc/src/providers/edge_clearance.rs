//! Port of `drc_test_provider_edge_clearance.cpp`.
//!
//! Board edge clearance: all items against Edge.Cuts / Margin edges (incl.
//! NPTH slot holes as milled edges and castellated-pad exemptions). Errors
//! generated: `DRCE_EDGE_CLEARANCE`, `DRCE_SILK_EDGE_CLEARANCE`.
//!
//! NOTE(rayon): single-threaded port of the work-unit loop.
//!
//! Known gaps (see COVERAGE.md): `resolveSilkDisposition`'s CROSSES_EDGE
//! detection (compound silk straddling the outline without touching an edge
//! within clearance) needs the chained board outline, which is not built here;
//! rounded-rectangle Edge.Cuts shapes are decomposed without the corner-radius
//! special case.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use kicad_math::box2::Box2I;
use kicad_math::shape_collisions::OwnedShape;
use kicad_math::shape_segment::ShapeSegment;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::padstack::{PadAttrib, PadProp};

use crate::board_adapter::{collide_shape_lists, shapes_collide_point, BoardSnapshot, RunState};
use crate::drc_item::DrcCode;
use crate::drc_rule::{DrcConstraintType, Severity};
use crate::item::KicadT;
use crate::test_provider::{DrcTestContext, DrcTestProvider};

use super::clearance_common::ClearanceRun;
use super::format_msg_distance;

/// One edge entry: a decomposed Edge.Cuts / Margin primitive.
struct Edge {
    /// Snapshot item the edge came from (PCB_SHAPE or NPTH pad; NPTH slot
    /// pads contribute their *hole* shape).
    src_item: usize,
    shape: OwnedShape,
    bbox: Box2I,
    on_edge_cuts: bool,
    on_margin: bool,
}

/// `DRC_TEST_PROVIDER_EDGE_CLEARANCE`.
pub struct EdgeClearanceProvider {
    run: ClearanceRun,
}

impl EdgeClearanceProvider {
    pub fn new(snap: Rc<BoardSnapshot>, state: Rc<RefCell<RunState>>) -> Self {
        EdgeClearanceProvider { run: ClearanceRun::new(snap, state) }
    }
}

fn shape_bbox(shape: &OwnedShape) -> Box2I {
    let mut compound = kicad_math::shape_collisions::ShapeCompound::new();
    compound.add_shape(shape.clone());
    compound.bbox(0)
}

/// Decompose an Edge.Cuts/Margin PCB_SHAPE item into edge primitives. Edge.Cuts
/// strokes are forced to width 0; closed polygons (the effective-shape `Simple`
/// of rect/poly shapes) become their boundary segments.
fn decompose_edges(snap: &BoardSnapshot, item_id: usize, edges: &mut Vec<Edge>) {
    let item = &snap.items[item_id];
    let on_edge_cuts = item.layer_set.test(PcbLayerId::EdgeCuts);
    let on_margin = item.layer_set.test(PcbLayerId::Margin);
    let force_zero = on_edge_cuts;

    let mut push = |shape: OwnedShape| {
        edges.push(Edge {
            src_item: item_id,
            bbox: shape_bbox(&shape),
            shape,
            on_edge_cuts,
            on_margin,
        });
    };

    for s in item.default_shapes.iter() {
        match s {
            OwnedShape::Segment(seg) => {
                let width = if force_zero { 0 } else { seg.get_width() };
                push(OwnedShape::Segment(ShapeSegment::new(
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
                push(OwnedShape::Arc(a));
            }
            OwnedShape::Circle(c) => {
                // NOTE(kicad parity): the C++ keeps the unfilled circle as a
                // ring; the effective-shape port yields a disk. Distances for
                // items outside the circle are identical.
                push(OwnedShape::Circle(*c));
            }
            OwnedShape::Simple(simple) => {
                // Rect / poly: convert boundary to segments so a single board
                // rectangle doesn't behave as a filled plate.
                let chain = simple.vertices();
                for i in 0..chain.segment_count() {
                    let seg = chain.segment(i);
                    // NOTE(kicad parity): poly/rect boundary edges keep the
                    // stroke width 0 (matches the C++ converted edges, whose
                    // Edge.Cuts stroke is forced to 0).
                    push(OwnedShape::Segment(ShapeSegment::new(seg.a, seg.b, 0)));
                }
            }
            OwnedShape::LineChain(chain) => {
                for i in 0..chain.segment_count() {
                    let seg = chain.segment(i);
                    push(OwnedShape::Segment(ShapeSegment::new(seg.a, seg.b, 0)));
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
                    push(OwnedShape::Segment(ShapeSegment::new(pts[i], pts[(i + 1) % 4], 0)));
                }
            }
        }
    }
}

impl DrcTestProvider for EdgeClearanceProvider {
    fn name(&self) -> &str {
        "edge_clearance"
    }

    #[allow(clippy::too_many_lines)]
    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        let r = &self.run;
        let snap = r.snap.clone();
        let start = r.state.borrow().violations.len();

        if r.limit_exceeded(DrcCode::EdgeClearance)
            && r.limit_exceeded(DrcCode::SilkEdgeClearance)
        {
            return true; // continue with other tests
        }

        let largest = crate::board_adapter::worst_constraint_min(
            ctx.engine,
            DrcConstraintType::EdgeClearance,
            false,
        )
        .unwrap_or(0);

        // Build the edges list.
        let mut edges: Vec<Edge> = Vec::new();
        let mut castellated_pads: Vec<usize> = Vec::new();

        for item in &snap.items {
            if item.kind == KicadT::Shape
                && (item.layer_set.test(PcbLayerId::EdgeCuts)
                    || item.layer_set.test(PcbLayerId::Margin))
            {
                decompose_edges(&snap, item.id, &mut edges);
            }

            if item.kind == KicadT::Pad {
                let pad = item.pad.as_ref().expect("pad");
                if pad.attribute == PadAttrib::Npth && item.has_hole {
                    // Slotted NPTH holes are milled: treat as edges.
                    if pad.drill.x != pad.drill.y {
                        if let Some(hole) = &item.hole {
                            edges.push(Edge {
                                src_item: item.id,
                                bbox: hole.bbox(0),
                                shape: OwnedShape::Segment(hole.clone()),
                                on_edge_cuts: true,
                                on_margin: false,
                            });
                        }
                    }
                }
                if pad.property == PadProp::Castellated {
                    castellated_pads.push(item.id);
                }
            }
        }

        let mut emitted: HashSet<(String, String, (i32, i32))> = HashSet::new();

        // Work units: (item, shape layer).
        for item in &snap.items {
            let test_copper = !r.limit_exceeded(DrcCode::EdgeClearance);
            let test_silk = !r.limit_exceeded(DrcCode::SilkEdgeClearance);
            if !test_copper && !test_silk {
                break;
            }

            if item.kind == KicadT::Zone {
                let is_rule_area = snap.zone_of(item.id).map(|z| z.is_rule_area).unwrap_or(false);
                if is_rule_area {
                    continue;
                }
            }

            if item.kind == KicadT::Pad {
                let pad = item.pad.as_ref().expect("pad");
                if pad.property == PadProp::Castellated || pad.attribute == PadAttrib::Conn {
                    continue;
                }
            }

            let layers_to_test: Vec<PcbLayerId> = match item.kind {
                KicadT::Pad | KicadT::Via => {
                    (item.layer_set & snap.board_copper_layers).iter().collect()
                }
                KicadT::Zone => item.layer_set.iter().collect(),
                _ => vec![PcbLayerId::UndefinedLayer],
            };

            let is_on_copper = (item.layer_set & kicad_pcb::lset::Lset::all_cu()).count() > 0;
            let is_on_silk = item.layer_set.test(PcbLayerId::FSilkS)
                || item.layer_set.test(PcbLayerId::BSilkS);

            for shape_layer in layers_to_test {
                // Item shape on this work-unit layer.
                let item_shapes: Vec<OwnedShape> = if item.kind == KicadT::Zone {
                    // Zone fill boundary handled as polyset elsewhere; for
                    // edge clearance use the fill converted via its outline
                    // segments — approximate with the outline chain.
                    let Some(zone) = snap.zone_of(item.id) else { continue };
                    let Some(fill) = zone.fills.get(&shape_layer) else { continue };
                    let mut shapes = Vec::new();
                    for oi in 0..fill.outline_count() {
                        shapes.push(OwnedShape::Simple(
                            kicad_math::shape_simple::ShapeSimple::from_chain(fill.outline(oi)),
                        ));
                    }
                    shapes
                } else {
                    item.shape(shape_layer).as_ref().clone()
                };

                if item_shapes.is_empty() {
                    continue;
                }

                if test_copper && is_on_copper {
                    test_item_against_edges(
                        r,
                        ctx,
                        item.id,
                        &item_shapes,
                        shape_layer,
                        &edges,
                        &castellated_pads,
                        largest,
                        DrcConstraintType::EdgeClearance,
                        DrcCode::EdgeClearance,
                        &mut emitted,
                    );
                }

                if test_silk && is_on_silk {
                    test_item_against_edges(
                        r,
                        ctx,
                        item.id,
                        &item_shapes,
                        shape_layer,
                        &edges,
                        &castellated_pads,
                        largest,
                        DrcConstraintType::SilkClearance,
                        DrcCode::SilkEdgeClearance,
                        &mut emitted,
                    );
                }
            }
        }

        r.flush_into(ctx, start);
        true
    }
}

/// The query + `testAgainstEdge` loop for one (item, layer) work unit.
#[allow(clippy::too_many_arguments)]
fn test_item_against_edges(
    r: &ClearanceRun,
    ctx: &mut DrcTestContext,
    item_id: usize,
    item_shapes: &[OwnedShape],
    shape_layer: PcbLayerId,
    edges: &[Edge],
    castellated_pads: &[usize],
    largest_clearance: i32,
    constraint_type: DrcConstraintType,
    error_code: DrcCode,
    emitted: &mut HashSet<(String, String, (i32, i32))>,
) {
    let snap = &r.snap;
    let item = &snap.items[item_id];
    let mut query_bbox = item.bbox;
    query_bbox.inflate(largest_clearance.max(0));

    let is_track = matches!(item.kind, KicadT::Trace | KicadT::Arc);

    for edge in edges {
        if !edge.on_edge_cuts && !edge.on_margin {
            continue;
        }
        if edge.src_item == item_id {
            continue;
        }
        if !query_bbox.intersects(&edge.bbox) {
            continue;
        }

        let constraint = ctx.engine.eval_rules(
            constraint_type,
            Some(&snap.items[edge.src_item].drc),
            Some(&item.drc),
            PcbLayerId::UndefinedLayer,
        );
        let min_clearance = constraint.value().min();

        if constraint.severity() == Severity::Ignore || min_clearance < 0 {
            continue;
        }

        let edge_shape = std::slice::from_ref(&edge.shape);

        if let Some((actual, pos)) = collide_shape_lists(
            item_shapes,
            edge_shape,
            0.max(min_clearance - snap.drc_epsilon),
        ) {
            // Castellated-pad hole exemption for tracks.
            if is_track {
                let mut allowed = false;
                for &pad_id in castellated_pads {
                    if let Some(hole) = &snap.items[pad_id].hole {
                        let hole_shapes = [OwnedShape::Segment(hole.clone())];
                        if shapes_collide_point(&hole_shapes, pos, 0) {
                            allowed = true;
                            break;
                        }
                    }
                }
                if allowed {
                    continue;
                }
            }

            // Dedup (item, edge source, pos) across per-layer work units.
            let key = (
                item.uuid.clone(),
                snap.items[edge.src_item].uuid.clone(),
                (pos.x, pos.y),
            );
            if !emitted.insert(key) {
                if is_track && r.report_all_track_errors() {
                    continue;
                }
                return;
            }

            let detail = if min_clearance > 0 {
                Some(format_msg_distance(
                    "({} clearance {}; actual {})",
                    &constraint.name(),
                    min_clearance,
                    actual,
                ))
            } else {
                None
            };

            r.report(
                error_code,
                detail,
                None,
                &[edge.src_item, item_id],
                Some(&constraint),
                pos,
                shape_layer,
            );

            if is_track && r.report_all_track_errors() {
                continue;
            }
            return; // one edge violation per item is enough
        }
    }
}
