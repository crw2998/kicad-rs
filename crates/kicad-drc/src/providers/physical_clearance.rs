//! Port of `drc_test_provider_physical_clearance.cpp`.
//!
//! Physical (mechanical) clearance tests, driven by `physical_clearance` /
//! `physical_hole_clearance` rules. Errors generated: `DRCE_CLEARANCE`,
//! `DRCE_HOLE_CLEARANCE` (the same codes the C++ emits for physical rules).
//!
//! NOTE(rayon): single-threaded port. The C++ DRC_RTREE pair iteration is
//! replaced by a bbox-filtered pairwise sweep over the expanded layer sets
//! (identical pair coverage; the provider only runs when physical-clearance
//! rules exist, which keeps the candidate set small).
//!
//! Known gaps (see COVERAGE.md): footprint courtyard entries (PCB_FOOTPRINT_T
//! itemTree inserts) and bezier internal self-clearance are not modeled.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use kicad_math::shape_collisions::{collide_shapes, OwnedShape, ShapeRef};
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;

use crate::board_adapter::{
    collide_shape_lists, collide_shapes_with_polyset, BoardSnapshot, RunState,
    SLIVER_ANGLE_TOLERANCE,
};
use crate::drc_item::DrcCode;
use crate::drc_rule::{DrcConstraint, DrcConstraintType, Severity};
use crate::item::KicadT;
use crate::test_provider::{DrcTestContext, DrcTestProvider};

use super::clearance_common::ClearanceRun;
use super::format_msg_distance;

/// `DRC_TEST_PROVIDER_PHYSICAL_CLEARANCE`.
pub struct PhysicalClearanceProvider {
    run: ClearanceRun,
}

impl PhysicalClearanceProvider {
    pub fn new(snap: Rc<BoardSnapshot>, state: Rc<RefCell<RunState>>) -> Self {
        PhysicalClearanceProvider { run: ClearanceRun::new(snap, state) }
    }
}

/// The layer set under which an item is registered in the physical item tree
/// (holes pierce all physical layers; Edge.Cuts pierce everything).
fn expanded_layers(snap: &BoardSnapshot, item_id: usize) -> Lset {
    let item = &snap.items[item_id];
    let mut layers = item.layer_set;
    let board_copper = snap.board_copper_layers;

    if item.has_hole {
        if layers.test(PcbLayerId::FCu) {
            let mut front = Lset::front_board_tech_mask();
            front.set(PcbLayerId::FCrtYd);
            layers |= front;
        }
        if layers.test(PcbLayerId::BCu) {
            let mut back = Lset::back_board_tech_mask();
            back.set(PcbLayerId::BCrtYd);
            layers |= back;
        }
        if layers.test(PcbLayerId::FCu) && layers.test(PcbLayerId::BCu) {
            layers |= board_copper;
        }
    } else if item.layer_set.test(PcbLayerId::EdgeCuts) {
        let mut phys = Lset::front_board_tech_mask() | Lset::back_board_tech_mask() | board_copper;
        phys.set(PcbLayerId::FCrtYd);
        phys.set(PcbLayerId::BCrtYd);
        layers |= phys;
    }

    layers
}

impl DrcTestProvider for PhysicalClearanceProvider {
    fn name(&self) -> &str {
        "physical_clearance"
    }

    #[allow(clippy::too_many_lines)]
    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        let r = &self.run;
        let snap = r.snap.clone();
        let start = r.state.borrow().violations.len();

        if snap.drc_max_physical_clearance <= 0 {
            return true; // no physical clearance constraints
        }

        // Items participating in the tree (zones excluded; they are handled
        // by testItemAgainstZones / testZoneLayer).
        let tree_items: Vec<usize> = snap
            .items
            .iter()
            .filter(|i| i.kind != KicadT::Zone)
            .map(|i| i.id)
            .collect();

        //
        // Clearance checks between items.
        //
        if !r.limit_exceeded(DrcCode::Clearance) || !r.limit_exceeded(DrcCode::HoleClearance) {
            let mut checked_pairs: HashMap<(usize, usize), HashSet<PcbLayerId>> = HashMap::new();

            for &item_id in &tree_items {
                let item = &snap.items[item_id];

                for layer in item.layer_set.iter() {
                    let item_shapes = item.shape(layer).clone();

                    for &other_id in &tree_items {
                        if other_id == item_id {
                            continue;
                        }
                        let other = &snap.items[other_id];

                        if !expanded_layers(&snap, other_id).test(layer) {
                            continue;
                        }

                        let mut bbox = item.bbox;
                        bbox.inflate(snap.drc_max_physical_clearance);
                        if !bbox.intersects(&other.bbox) {
                            continue;
                        }

                        let key = (item_id.min(other_id), item_id.max(other_id));
                        let layers = checked_pairs.entry(key).or_default();
                        if !layers.insert(layer) {
                            continue;
                        }

                        if test_item_against_item(
                            r,
                            ctx,
                            item_id,
                            &item_shapes,
                            layer,
                            other_id,
                        ) > 0
                        {
                            // One physical-clearance violation per pair.
                            for l in Lset::all_layers_mask().iter() {
                                layers.insert(l);
                            }
                        }
                    }

                    test_item_against_zones(r, ctx, item_id, layer);
                }
            }
        }

        //
        // Clearance checks within polygonal items (zones + shapes on copper).
        //
        for item in &snap.items {
            let is_zone = item.kind == KicadT::Zone;
            let is_shape = item.kind == KicadT::Shape;
            if !is_zone && !is_shape {
                continue;
            }
            if is_zone && snap.zone_of(item.id).map(|z| z.is_rule_area).unwrap_or(true) {
                continue;
            }

            for layer in item.layer_set.iter() {
                if !layer.is_copper() {
                    continue;
                }

                let constraint = ctx.engine.eval_rules(
                    DrcConstraintType::PhysicalClearance,
                    Some(&item.drc),
                    None,
                    layer,
                );

                if is_shape {
                    // Internal self-clearance: POLY outlines and ARCs only
                    // (simple shapes can't self-intersect).
                    if let Some(chain) = &item.poly_chain {
                        test_shape_line_chain(
                            r,
                            chain,
                            item.track_width,
                            layer,
                            item.id,
                            &constraint,
                        );
                    } else {
                        for s in item.default_shapes.iter() {
                            if let OwnedShape::Arc(arc) = s {
                                let pts = arc.convert_to_polyline(snap.max_error, None);
                                let chain = ShapeLineChain::from_points(&pts, false);
                                test_shape_line_chain(
                                    r,
                                    &chain,
                                    arc.get_width(),
                                    layer,
                                    item.id,
                                    &constraint,
                                );
                            }
                        }
                    }
                }

                if is_zone {
                    test_zone_layer(r, item.id, layer, &constraint);
                }
            }
        }

        r.flush_into(ctx, start);
        true
    }
}

/// `testItemAgainstItem` (physical). Returns the number of violations.
fn test_item_against_item(
    r: &ClearanceRun,
    ctx: &mut DrcTestContext,
    item_id: usize,
    item_shapes: &[OwnedShape],
    layer: PcbLayerId,
    other_id: usize,
) -> i32 {
    let snap = &r.snap;
    let test_clearance = !r.limit_exceeded(DrcCode::Clearance);
    let test_holes = !r.limit_exceeded(DrcCode::HoleClearance);
    let mut violations = 0;

    let other_shapes = snap.items[other_id].shape(layer).clone();

    let mut constraint = DrcConstraint::default();
    let mut clearance = 0;

    if test_clearance {
        constraint = ctx.engine.eval_rules(
            DrcConstraintType::PhysicalClearance,
            Some(&snap.items[item_id].drc),
            Some(&snap.items[other_id].drc),
            layer,
        );
        clearance = constraint.value().min();
    }

    if constraint.severity() != Severity::Ignore && clearance > 0 {
        let (a_id, b_id) = r.ordered_pair(item_id, other_id);
        let (a_shapes, b_shapes): (&[OwnedShape], &[OwnedShape]) = if a_id == item_id {
            (item_shapes, &other_shapes)
        } else {
            (&other_shapes, item_shapes)
        };

        if let Some((actual, pos)) = collide_shape_lists(a_shapes, b_shapes, clearance) {
            let detail = format_msg_distance(
                "({} clearance {}; actual {})",
                &constraint.name(),
                clearance,
                actual,
            );
            r.report(DrcCode::Clearance, Some(detail), None, &[a_id, b_id], Some(&constraint), pos, layer);
            violations += 1;
        }
    }

    if test_holes {
        let item_hole = snap.items[item_id].hole.clone();
        let other_hole = snap.items[other_id].hole.clone();

        if item_hole.is_some() || other_hole.is_some() {
            let constraint = ctx.engine.eval_rules(
                DrcConstraintType::PhysicalHoleClearance,
                Some(&snap.items[other_id].drc),
                Some(&snap.items[item_id].drc),
                layer,
            );
            let clearance = constraint.value().min();

            if constraint.severity() != Severity::Ignore && clearance > 0 {
                if let Some(hole) = &item_hole {
                    let hole_shapes = [OwnedShape::Segment(hole.clone())];
                    if let Some((actual, pos)) =
                        collide_shape_lists(&hole_shapes, &other_shapes, clearance)
                    {
                        let detail = format_msg_distance(
                            "({} clearance {}; actual {})",
                            &constraint.name(),
                            clearance,
                            actual,
                        );
                        r.report(
                            DrcCode::HoleClearance,
                            Some(detail),
                            None,
                            &[item_id, other_id],
                            Some(&constraint),
                            pos,
                            layer,
                        );
                        violations += 1;
                    }
                }

                if let Some(hole) = &other_hole {
                    let hole_shapes = [OwnedShape::Segment(hole.clone())];
                    if let Some((actual, pos)) =
                        collide_shape_lists(&hole_shapes, item_shapes, clearance)
                    {
                        let detail = format_msg_distance(
                            "({} clearance {}; actual {})",
                            &constraint.name(),
                            clearance,
                            actual,
                        );
                        r.report(
                            DrcCode::HoleClearance,
                            Some(detail),
                            None,
                            &[item_id, other_id],
                            Some(&constraint),
                            pos,
                            layer,
                        );
                        violations += 1;
                    }
                }
            }
        }
    }

    violations
}

/// `testItemAgainstZones` (physical).
fn test_item_against_zones(
    r: &ClearanceRun,
    ctx: &mut DrcTestContext,
    item_id: usize,
    layer: PcbLayerId,
) {
    let snap = &r.snap;
    let item = &snap.items[item_id];

    for &zone_item in &snap.drc_zones {
        let Some(zone_idx) = snap.items[zone_item].zone_idx else { continue };
        let zone = &snap.zones[zone_idx];

        if !zone.layer_set.test(layer) {
            continue;
        }

        let mut worst = item.bbox;
        worst.inflate(snap.drc_max_clearance);
        if !worst.intersects(&zone.bbox) {
            continue;
        }

        let test_clearance = !r.limit_exceeded(DrcCode::Clearance);
        let test_holes = !r.limit_exceeded(DrcCode::HoleClearance);
        if !test_clearance && !test_holes {
            return;
        }

        let mut constraint = DrcConstraint::default();
        let mut clearance = -1;

        if test_clearance {
            constraint = ctx.engine.eval_rules(
                DrcConstraintType::PhysicalClearance,
                Some(&item.drc),
                Some(&snap.items[zone_item].drc),
                layer,
            );
            clearance = constraint.value().min();
        }

        if constraint.severity() != Severity::Ignore && clearance > 0 {
            // Unflashed pads contribute their hole.
            let item_shapes: Vec<OwnedShape> = if item.kind == KicadT::Pad
                && !item.flash_layer(layer)
            {
                let pad = item.pad.as_ref().expect("pad");
                if pad.drill.x == 0 && pad.drill.y == 0 {
                    continue;
                }
                item.hole.clone().map(|h| vec![OwnedShape::Segment(h)]).unwrap_or_default()
            } else {
                item.shape(layer).as_ref().clone()
            };

            let target = if layer.is_copper() {
                zone.fills.get(&layer)
            } else {
                Some(&zone.outline)
            };

            if let Some(poly) = target {
                if let Some((actual, pos)) =
                    collide_shapes_with_polyset(&item_shapes, poly, clearance)
                {
                    let detail = format_msg_distance(
                        "({} clearance {}; actual {})",
                        &constraint.name(),
                        clearance,
                        actual,
                    );
                    r.report(
                        DrcCode::Clearance,
                        Some(detail),
                        None,
                        &[item_id, zone_item],
                        Some(&constraint),
                        pos,
                        layer,
                    );
                }
            }
        }

        if test_holes {
            let hole = if item.kind == KicadT::Via {
                item.layer_set.test(layer).then(|| item.hole.clone()).flatten()
            } else {
                item.hole.clone()
            };

            if let Some(hole) = hole {
                let constraint = ctx.engine.eval_rules(
                    DrcConstraintType::PhysicalHoleClearance,
                    Some(&item.drc),
                    Some(&snap.items[zone_item].drc),
                    layer,
                );
                let clearance = constraint.value().min();

                if constraint.severity() != Severity::Ignore && clearance > 0 {
                    let hole_shapes = [OwnedShape::Segment(hole)];
                    let target = if layer.is_copper() {
                        zone.fills.get(&layer)
                    } else {
                        Some(&zone.outline)
                    };
                    if let Some(poly) = target {
                        if let Some((actual, pos)) =
                            collide_shapes_with_polyset(&hole_shapes, poly, clearance)
                        {
                            let detail = format_msg_distance(
                                "({} clearance {}; actual {})",
                                &constraint.name(),
                                clearance,
                                actual,
                            );
                            r.report(
                                DrcCode::HoleClearance,
                                Some(detail),
                                None,
                                &[item_id, zone_item],
                                Some(&constraint),
                                pos,
                                layer,
                            );
                        }
                    }
                }
            }
        }
    }
}

/// `testShapeLineChain`: clearance violations within a single outline.
fn test_shape_line_chain(
    r: &ClearanceRun,
    outline: &ShapeLineChain,
    line_width: i32,
    layer: PcbLayerId,
    parent_item: usize,
    constraint: &DrcConstraint,
) {
    let snap = &r.snap;
    let angle_tolerance = (180.0 - SLIVER_ANGLE_TOLERANCE).to_radians();
    let epsilon = snap.drc_epsilon;
    let count = outline.segment_count();
    let clearance = constraint.value().min();

    if constraint.severity() == Severity::Ignore || clearance - epsilon <= 0 {
        return;
    }

    let angle_diff = |a: f64, b: f64| -> f64 {
        let (a, b) = if a > b { (b, a) } else { (a, b) };
        let diff = b - a;
        if diff > std::f64::consts::PI {
            2.0 * std::f64::consts::PI - diff
        } else {
            diff
        }
    };

    // Cache seg angles; very short segments inherit a neighbour's angle.
    let mut angles: Vec<f64> = Vec::with_capacity(count.max(0) as usize);
    let eps2 = (epsilon as i64 * 2) * (epsilon as i64 * 2);

    for ii in 0..count {
        let seg = outline.segment(ii);
        if seg.squared_length() > eps2 {
            let d = seg.b - seg.a;
            angles.push((d.y as f64).atan2(d.x as f64));
        } else if ii > 0 {
            let last = *angles.last().unwrap_or(&0.0);
            angles.push(last);
        } else {
            let mut pushed = false;
            for jj in 1..count {
                let following = outline.segment(jj);
                if following.squared_length() > eps2 || jj == count - 1 {
                    let d = following.b - following.a;
                    angles.push((d.y as f64).atan2(d.x as f64));
                    pushed = true;
                    break;
                }
            }
            if !pushed {
                angles.push(0.0);
            }
        }
    }

    let mut collisions: Vec<(Vector2I, i32)> = Vec::new();

    for ii in 0..count {
        let seg = outline.segment(ii);
        let seg_angle = angles[ii as usize];

        let mut first_candidate = ii + 1;
        let mut last_candidate = count - 1;

        while first_candidate < count {
            if angle_diff(seg_angle, angles[first_candidate as usize]) < angle_tolerance {
                first_candidate += 1;
            } else {
                break;
            }
        }

        if outline.is_closed() {
            if ii > 0 {
                last_candidate = ii - 1;
            }
            while last_candidate != first_candidate.min(count - 1) {
                if angle_diff(seg_angle, angles[last_candidate as usize]) < angle_tolerance {
                    last_candidate = if last_candidate == 0 { count - 1 } else { last_candidate - 1 };
                } else {
                    break;
                }
            }
        }

        if last_candidate < ii {
            last_candidate = count - 1;
        }

        for jj in first_candidate..=last_candidate.max(first_candidate - 1) {
            if jj >= count {
                break;
            }
            let candidate = outline.segment(jj);
            let mut actual = 0;

            if seg.collide(&candidate, clearance + line_width - epsilon, Some(&mut actual)) {
                let first_point = seg.nearest_point_seg(&candidate);
                let second_point = candidate.nearest_point_seg(&seg);
                let pos = Vector2I::new(
                    (first_point.x + second_point.x) / 2,
                    (first_point.y + second_point.y) / 2,
                );

                if let Some(last) = collisions.last_mut() {
                    let d = pos - last.0;
                    let dist = ((d.x as f64).hypot(d.y as f64)) as i32;
                    if dist < clearance * 2 {
                        if actual < last.1 {
                            last.0 = pos;
                            last.1 = actual;
                        }
                        continue;
                    }
                }

                collisions.push((pos, actual));
            }
        }
    }

    for (pos, actual) in collisions {
        let msg = format_msg_distance(
            "Internal clearance violation ({} clearance {}; actual {})",
            &constraint.name(),
            clearance,
            actual,
        );
        r.report(DrcCode::Clearance, None, Some(msg), &[parent_item], Some(constraint), pos, layer);
    }
}

/// `testZoneLayer`: physical clearance within a zone's filled polygons.
fn test_zone_layer(
    r: &ClearanceRun,
    zone_item: usize,
    layer: PcbLayerId,
    constraint: &DrcConstraint,
) {
    let snap = &r.snap;
    let epsilon = snap.drc_epsilon;
    let clearance = constraint.value().min();

    if constraint.severity() == Severity::Ignore || clearance - epsilon <= 0 {
        return;
    }

    let Some(zone) = snap.zone_of(zone_item) else { return };
    let Some(fill) = zone.fills.get(&layer) else { return };

    let mut fill = fill.clone_drop_triangulation();
    fill.simplify();

    for outline_idx in 0..fill.outline_count() {
        let first_outline = fill.outline(outline_idx);

        // Step one: outline-to-outline clearance violations.
        for ii in (outline_idx + 1)..fill.outline_count() {
            let second_outline = fill.outline(ii);
            for jj in 0..second_outline.segment_count() {
                let second_seg = second_outline.segment(jj);
                let seg_shape = kicad_math::shape_segment::ShapeSegment::new(
                    second_seg.a,
                    second_seg.b,
                    0,
                );
                let mut actual = 0;
                let mut pos = Vector2I::default();
                if collide_shapes(
                    &ShapeRef::LineChain(first_outline),
                    &ShapeRef::Segment(&seg_shape),
                    clearance - epsilon,
                    Some(&mut actual),
                    Some(&mut pos),
                    None,
                ) {
                    let detail = format_msg_distance(
                        "({} clearance {}; actual {})",
                        &constraint.name(),
                        clearance,
                        actual,
                    );
                    r.report(
                        DrcCode::Clearance,
                        Some(detail),
                        None,
                        &[zone_item],
                        Some(constraint),
                        pos,
                        layer,
                    );
                }
            }
        }

        // Step two: interior hole clearance violations.
        for hole_idx in 0..fill.hole_count(outline_idx) {
            test_shape_line_chain(
                r,
                fill.hole(outline_idx, hole_idx),
                0,
                layer,
                zone_item,
                constraint,
            );
        }
    }
}
