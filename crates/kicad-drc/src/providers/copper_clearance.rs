//! Port of `drc_test_provider_copper_clearance.cpp`.
//!
//! Copper clearance test: checks all copper items (pads, vias, tracks,
//! drawings, zones) for their electrical clearance. Errors generated:
//! `DRCE_CLEARANCE`, `DRCE_HOLE_CLEARANCE`, `DRCE_TRACKS_CROSSING`,
//! `DRCE_ZONES_INTERSECT`, `DRCE_SHORTING_ITEMS`.
//!
//! NOTE(rayon): the C++ runs `testTrack` / `fp_check` / graphic / zone loops
//! on the KiCad thread pool; this port runs them single-threaded in the same
//! iteration order, with the pointer-order pair dedup replaced by item-index
//! order (violation pairs are canonically ordered by UUID before reporting in
//! both implementations, so results are identical).

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use kicad_math::shape_collisions::{collide_shapes, OwnedShape, ShapeRef};
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::padstack::PadAttrib;

use crate::board_adapter::{
    collide_shape_lists, collide_shapes_with_polyset, shape_lists_collide, BoardSnapshot,
    RunState,
};
use crate::drc_item::DrcCode;
use crate::drc_rule::{DrcConstraintType, Severity};
use crate::item::KicadT;
use crate::test_provider::{DrcTestContext, DrcTestProvider};

use super::clearance_common::ClearanceRun;
use super::format_msg_distance;

/// `DRC_TEST_PROVIDER_COPPER_CLEARANCE`.
pub struct CopperClearanceProvider {
    run: ClearanceRun,
}

impl CopperClearanceProvider {
    pub fn new(snap: Rc<BoardSnapshot>, state: Rc<RefCell<RunState>>) -> Self {
        CopperClearanceProvider { run: ClearanceRun::new(snap, state) }
    }
}

impl DrcTestProvider for CopperClearanceProvider {
    fn name(&self) -> &str {
        "clearance"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        let start = self.run.state.borrow().violations.len();
        let r = &self.run;

        if r.snap.drc_max_clearance <= 0 {
            // "No Clearance constraints found. Tests not run."
            return true;
        }

        if !r.limit_exceeded(DrcCode::Clearance) || !r.limit_exceeded(DrcCode::HoleClearance) {
            test_track_clearances(r, ctx);
        }

        if !r.limit_exceeded(DrcCode::Clearance)
            || !r.limit_exceeded(DrcCode::ShortingItems)
            || !r.limit_exceeded(DrcCode::HoleClearance)
        {
            test_pad_clearances(r, ctx);
        }

        if !r.limit_exceeded(DrcCode::Clearance) || !r.limit_exceeded(DrcCode::HoleClearance) {
            test_graphic_clearances(r, ctx);
        }

        // The fill indexes serve the item-vs-zone collides above only (zone vs
        // zone and teardrop vs zone collide whole poly sets): free them before
        // the zone-to-zone pass builds its own segment trees.
        self.run.release_fill_indexes();

        if !r.limit_exceeded(DrcCode::Clearance) {
            test_zones_to_zones(r, ctx);
            test_teardrop_clearances(r, ctx);
        } else if !r.limit_exceeded(DrcCode::ZonesIntersect) {
            test_zones_to_zones(r, ctx);
        }

        self.run.flush_into(ctx, start);
        true
    }
}

/// The "other" item's collision shape on `layer`, honouring the unflashed
/// pad/via hole substitution of `testSingleLayerItemAgainstItem`.
/// Returns `(shapes, suppress_clearance_and_shorting_for_npth)`. The item's
/// own shape list is borrowed; only the hole substitution allocates.
fn other_shape_for(
    snap: &BoardSnapshot,
    other: usize,
    layer: PcbLayerId,
) -> (Cow<'_, [OwnedShape]>, bool) {
    let o = &snap.items[other];

    if o.kind == KicadT::Pad && !o.flash_layer(layer) {
        let npth = o.pad.as_ref().map(|p| p.attribute == PadAttrib::Npth).unwrap_or(false);
        if let Some(hole) = &o.hole {
            return (Cow::Owned(vec![OwnedShape::Segment(hole.clone())]), npth);
        }
        return (Cow::Borrowed(o.shape(layer).as_slice()), npth);
    }

    if o.kind == KicadT::Via && !o.flash_layer(layer) {
        if let Some(hole) = &o.hole {
            return (Cow::Owned(vec![OwnedShape::Segment(hole.clone())]), false);
        }
    }

    (Cow::Borrowed(o.shape(layer).as_slice()), false)
}

/// `testSingleLayerItemAgainstItem`. Returns `false` when a violation was
/// reported (mirroring the C++ early-out contract).
fn test_single_layer_item_against_item(
    r: &ClearanceRun,
    _ctx: &mut DrcTestContext,
    engine: &crate::engine::DrcEngine,
    item_id: usize,
    item_shapes: &[OwnedShape],
    layer: PcbLayerId,
    other_id: usize,
) -> bool {
    let snap = &r.snap;
    let mut test_clearance = !r.limit_exceeded(DrcCode::Clearance);
    let mut test_shorting = !r.limit_exceeded(DrcCode::ShortingItems);
    let test_holes = !r.limit_exceeded(DrcCode::HoleClearance);
    let mut has_error = false;

    let item_net: Option<i32> =
        snap.items[item_id].is_connected.then(|| snap.items[item_id].net_code);
    let other_net: Option<i32> =
        snap.items[other_id].is_connected.then(|| snap.items[other_id].net_code);

    if item_net == other_net {
        test_clearance = false;
        test_shorting = false;
    }

    let (other_shapes, npth_unflashed) = other_shape_for(snap, other_id, layer);
    if npth_unflashed {
        test_clearance = false;
        test_shorting = false;
    }

    // Canonical order so exclusion checking matches previously-generated
    // violations.
    let (mut a_id, mut b_id) = (item_id, other_id);
    let mut a_shapes: &[OwnedShape] = item_shapes;
    let mut b_shapes: &[OwnedShape] = &other_shapes;
    let (mut a_net, mut b_net) = (item_net, other_net);
    if snap.items[a_id].uuid > snap.items[b_id].uuid {
        std::mem::swap(&mut a_id, &mut b_id);
        std::mem::swap(&mut a_shapes, &mut b_shapes);
        std::mem::swap(&mut a_net, &mut b_net);
    }

    let mut constraint = crate::drc_rule::DrcConstraint::default();
    let mut clearance = -1;

    if test_clearance || test_shorting {
        constraint = engine.eval_rules(
            DrcConstraintType::Clearance,
            Some(&snap.items[a_id].drc),
            Some(&snap.items[b_id].drc),
            layer,
        );
        clearance = constraint.value().min();
    }

    if constraint.severity() != Severity::Ignore && clearance > 0 {
        // Special processing for track:track intersections.
        if snap.items[a_id].kind == KicadT::Trace && snap.items[b_id].kind == KicadT::Trace {
            if let (Some((sa, ea)), Some((sb, eb))) =
                (snap.items[a_id].track_seg, snap.items[b_id].track_seg)
            {
                let seg_a = kicad_math::seg::Seg::new(sa, ea);
                let seg_b = kicad_math::seg::Seg::new(sb, eb);
                if let Some(intersection) = seg_a.intersect(&seg_b, false, false) {
                    r.report(
                        DrcCode::TracksCrossing,
                        None,
                        None,
                        &[a_id, b_id],
                        Some(&constraint),
                        intersection,
                        layer,
                    );
                    return false;
                }
            }
        }

        if let Some((actual, pos)) =
            collide_shape_lists(a_shapes, b_shapes, r.sub_e(clearance))
        {
            let a_netcode = a_net.unwrap_or(0);
            if a_net.is_some() && snap.is_net_tie_exclusion(a_netcode, layer, pos, b_id) {
                // Collision as a track was entering a net-tie pad: allowed.
            } else if actual == 0 && b_net.is_some() && test_shorting {
                let detail = format!(
                    "(nets {} and {})",
                    a_net.map(|n| snap.net_name(n)).unwrap_or_else(|| "<no net>".into()),
                    b_net.map(|n| snap.net_name(n)).unwrap_or_else(|| "<no net>".into()),
                );
                r.report(DrcCode::ShortingItems, Some(detail), None, &[a_id, b_id], None, pos, layer);
                has_error = true;
                if !r.report_all_track_errors() {
                    return false;
                }
            } else if test_clearance {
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
                    &[a_id, b_id],
                    Some(&constraint),
                    pos,
                    layer,
                );
                has_error = true;
                if !r.report_all_track_errors() {
                    return false;
                }
            }
        }
    }

    if test_holes && (snap.items[a_id].has_hole || snap.items[b_id].has_hole) {
        let pairs = [(a_id, b_id, b_net, a_shapes), (b_id, a_id, a_net, b_shapes)];

        for (aa, bb, bb_net, aa_shapes) in pairs {
            let b_item = &snap.items[bb];

            let hole = if b_item.kind == KicadT::Via {
                if b_item.layer_set.test(layer) {
                    b_item.hole.clone()
                } else {
                    continue;
                }
            } else if b_item.has_hole {
                b_item.hole.clone()
            } else {
                continue;
            };
            let Some(hole) = hole else { continue };

            let netcode = bb_net.unwrap_or(0);
            if netcode != 0
                && snap.is_net_tie_exclusion(netcode, layer, hole.get_seg().center(), aa)
            {
                continue;
            }

            let constraint = engine.eval_rules(
                DrcConstraintType::HoleClearance,
                Some(&snap.items[bb].drc),
                Some(&snap.items[aa].drc),
                layer,
            );
            let clearance = constraint.value().min();

            // Test even when clearance is 0: the item cannot be inside the hole.
            if constraint.severity() != Severity::Ignore {
                let hole_shapes = [OwnedShape::Segment(hole)];
                if let Some((actual, pos)) =
                    collide_shape_lists(aa_shapes, &hole_shapes, r.sub_e(clearance))
                {
                    let fmt = if clearance != 0 {
                        "({} clearance {}; actual {})"
                    } else {
                        // NOTE(kicad parity): the C++ formats the "actual < 0"
                        // variant with the same 3 arguments; the third is
                        // unused by the format string.
                        "({} clearance {}; actual < 0)"
                    };
                    let detail =
                        format_msg_distance(fmt, &constraint.name(), clearance, actual);
                    r.report(
                        DrcCode::HoleClearance,
                        Some(detail),
                        None,
                        &[aa, bb],
                        Some(&constraint),
                        pos,
                        layer,
                    );
                    return false;
                }
            }
        }
    }

    !has_error
}

/// `testItemAgainstZone`.
fn test_item_against_zone(
    r: &ClearanceRun,
    engine: &crate::engine::DrcEngine,
    item_id: usize,
    zone_item_id: usize,
    layer: PcbLayerId,
) {
    let snap = &r.snap;
    let item = &snap.items[item_id];
    let Some(zone_idx) = snap.items[zone_item_id].zone_idx else { return };
    let zone = &snap.zones[zone_idx];

    if !zone.layer_set.test(layer) {
        return;
    }

    if zone.net_code != 0 && item.is_connected && zone.net_code == item.net_code {
        return;
    }

    let item_bbox = item.bbox;
    let mut worst_case_bbox = item_bbox;
    worst_case_bbox.inflate(snap.drc_max_clearance);

    if !worst_case_bbox.intersects(&zone.bbox) {
        return;
    }

    // Net-tie graphics exemption.
    if let Some(fp) = snap.parent_footprint(item_id) {
        if fp.is_net_tie && item.kind == KicadT::Shape {
            let mut allowed_pads: Vec<usize> = Vec::new();

            for &pad_id in &fp.pad_items {
                let pad_item = &snap.items[pad_id];
                if pad_item.net_code == zone.net_code && zone.net_code != 0 {
                    if pad_item.layer_set.test(layer) {
                        allowed_pads.push(pad_id);
                    }
                    // Other pads in the same net-tie group, on the layer.
                    let group = pad_item
                        .pad
                        .as_ref()
                        .and_then(|p| fp.net_tie_groups.get(&p.number).copied())
                        .unwrap_or(-1);
                    if group >= 0 {
                        for &other_id in &fp.pad_items {
                            let o = &snap.items[other_id];
                            let og = o
                                .pad
                                .as_ref()
                                .and_then(|p| fp.net_tie_groups.get(&p.number).copied())
                                .unwrap_or(-1);
                            if og == group && o.layer_set.test(layer) {
                                allowed_pads.push(other_id);
                            }
                        }
                    }
                }
            }

            if !allowed_pads.is_empty() {
                let item_shapes = item.shape(item.layer);
                for pad_id in allowed_pads {
                    let pad_item = &snap.items[pad_id];
                    if pad_item.bbox.intersects(&item_bbox)
                        && shape_lists_collide(pad_item.shape(layer), item_shapes, 0)
                    {
                        return;
                    }
                }
            }
        }
    }

    let mut test_clearance = !r.limit_exceeded(DrcCode::Clearance);
    let test_holes = !r.limit_exceeded(DrcCode::HoleClearance);

    if !test_clearance && !test_holes {
        return;
    }

    // Same polygon as `zone.fills[layer]`, triangulated once (perf only; see
    // `BoardSnapshot::collision_fill`); the item collides below go through its
    // index (`ClearanceRun::indexed_fill`).
    let Some(fill) = snap.collision_fill(zone_idx, layer) else { return };
    let fill = &*fill;

    if item.kind == KicadT::Pad {
        let flashed = item.flash_layer(layer);
        let plated_hole = item.has_hole
            && item.pad.as_ref().map(|p| p.attribute == PadAttrib::Pth).unwrap_or(false);
        if !flashed && !plated_hole {
            test_clearance = false;
        }
    }

    let mut constraint = crate::drc_rule::DrcConstraint::default();
    let mut clearance = -1;

    if test_clearance {
        constraint = engine.eval_rules(
            DrcConstraintType::Clearance,
            Some(&item.drc),
            Some(&snap.items[zone_item_id].drc),
            layer,
        );
        clearance = constraint.value().min();
    }

    if constraint.severity() != Severity::Ignore && clearance > 0 {
        // GetEffectiveShape( layer, FLASHING::DEFAULT ): unflashed pads/vias
        // contribute their hole.
        let item_shapes: Cow<[OwnedShape]> = if (item.kind == KicadT::Pad
            || item.kind == KicadT::Via)
            && !item.flash_layer(layer)
        {
            Cow::Owned(item.hole.clone().map(|h| vec![OwnedShape::Segment(h)]).unwrap_or_default())
        } else if item.kind == KicadT::Zone {
            Cow::Borrowed(&[]) // teardrop zones handled below via fills
        } else {
            Cow::Borrowed(item.shape(layer).as_slice())
        };

        let collision = if item.kind == KicadT::Zone {
            // Teardrop-zone-as-track: collide its fill with the zone fill.
            snap.zone_of(item_id)
                .and_then(|z| z.fills.get(&layer))
                .and_then(|item_fill| {
                    let mut actual = 0;
                    let mut pos = Vector2I::default();
                    collide_shapes(
                        &ShapeRef::PolySet(item_fill),
                        &ShapeRef::PolySet(fill),
                        r.sub_e(clearance),
                        Some(&mut actual),
                        Some(&mut pos),
                        None,
                    )
                    .then_some((actual.max(0), pos))
                })
        } else {
            // `zoneTree->QueryColliding( itemBBox, itemShape, … )`: through the
            // fill's index (same answer as `collide_shapes_with_polyset`).
            r.indexed_fill(zone_idx, layer)
                .and_then(|indexed| indexed.collide_shapes(&item_shapes, r.sub_e(clearance)))
        };

        if let Some((actual, pos)) = collision {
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
                &[item_id, zone_item_id],
                Some(&constraint),
                pos,
                layer,
            );
        }
    }

    if test_holes && item.has_hole {
        let hole = if item.kind == KicadT::Via {
            if item.layer_set.test(layer) {
                item.hole.clone()
            } else {
                None
            }
        } else {
            item.hole.clone()
        };

        if let Some(hole) = hole {
            let constraint = engine.eval_rules(
                DrcConstraintType::HoleClearance,
                Some(&item.drc),
                Some(&snap.items[zone_item_id].drc),
                layer,
            );
            let clearance = constraint.value().min();

            if constraint.severity() != Severity::Ignore && clearance > 0 {
                let hole_shapes = [OwnedShape::Segment(hole)];
                if let Some((actual, pos)) = r
                    .indexed_fill(zone_idx, layer)
                    .and_then(|indexed| indexed.collide_shapes(&hole_shapes, r.sub_e(clearance)))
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
                        &[item_id, zone_item_id],
                        Some(&constraint),
                        pos,
                        layer,
                    );
                }
            }
        }
    }
}

/// `testKnockoutTextAgainstZone`: knockout text presumed knocked out of one
/// zone; colliding with a second zone of a different net is a short.
fn test_knockout_text_against_zone(
    r: &ClearanceRun,
    engine: &crate::engine::DrcEngine,
    text_id: usize,
    inherited_net: &mut Option<i32>,
    zone_item_id: usize,
) {
    let snap = &r.snap;
    let test_clearance = !r.limit_exceeded(DrcCode::Clearance);
    let test_shorts = !r.limit_exceeded(DrcCode::ShortingItems);

    if !test_clearance && !test_shorts {
        return;
    }

    let text = &snap.items[text_id];
    let layer = text.layer;
    let Some(zone_idx) = snap.items[zone_item_id].zone_idx else { return };
    let zone = &snap.zones[zone_idx];

    if !zone.layer_set.test(layer) {
        return;
    }

    let item_bbox = text.bbox;
    let mut worst = item_bbox;
    worst.inflate(snap.drc_max_clearance);
    if !worst.intersects(&zone.bbox) {
        return;
    }

    let Some(fill) = zone.fills.get(&layer) else { return };
    let item_shapes = text.shape(layer);

    if inherited_net.is_none()
        && collide_shapes_with_polyset(item_shapes, fill, 0).is_some()
    {
        *inherited_net = Some(zone.net_code);
    }

    if *inherited_net == Some(zone.net_code) {
        return;
    }

    let constraint = engine.eval_rules(
        DrcConstraintType::Clearance,
        Some(&text.drc),
        Some(&snap.items[zone_item_id].drc),
        layer,
    );
    let clearance = constraint.value().min();

    if constraint.severity() != Severity::Ignore && clearance >= 0 {
        if let Some((actual, pos)) =
            collide_shapes_with_polyset(item_shapes, fill, r.sub_e(clearance))
        {
            if test_shorts && actual == 0 && inherited_net.is_some() {
                let detail = format!(
                    "(nets {} and {})",
                    snap.net_name(inherited_net.unwrap()),
                    snap.net_name(zone.net_code)
                );
                r.report(
                    DrcCode::ShortingItems,
                    Some(detail),
                    None,
                    &[text_id, zone_item_id],
                    None,
                    pos,
                    layer,
                );
            } else {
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
                    &[text_id, zone_item_id],
                    Some(&constraint),
                    pos,
                    layer,
                );
            }
        }
    }
}

/// `testTrackClearances`.
fn test_track_clearances(r: &ClearanceRun, ctx: &mut DrcTestContext) {
    let snap = r.snap.clone();
    let engine = ctx.engine;
    let board_copper = snap.board_copper_layers;

    let track_ids: Vec<usize> = snap
        .items
        .iter()
        .filter(|i| matches!(i.kind, KicadT::Trace | KicadT::Arc | KicadT::Via))
        .map(|i| i.id)
        .collect();

    for &track_id in &track_ids {
        let track = &snap.items[track_id];

        for layer in (track.layer_set & board_copper).iter() {
            let track_shapes = track.shape(layer).clone();

            let candidates =
                snap.copper_tree.query(layer, &track.bbox, snap.drc_max_clearance);

            for other_id in candidates {
                if other_id == track_id {
                    continue;
                }
                let other = &snap.items[other_id];

                // Filter.
                if other.is_connected && other.net_code == track.net_code {
                    continue;
                }
                if matches!(other.kind, KicadT::Trace | KicadT::Arc | KicadT::Via)
                    && track_id > other_id
                {
                    continue;
                }

                // (Free-pad usage map: free pads are not modeled; see
                // COVERAGE.md.)

                if !test_single_layer_item_against_item(
                    r,
                    ctx,
                    engine,
                    track_id,
                    &track_shapes,
                    layer,
                    other_id,
                ) && !r.report_all_track_errors()
                {
                    break;
                }
            }

            if let Some(zones) = snap.copper_zones_by_layer.get(&layer) {
                for &zone_item in zones {
                    test_item_against_zone(r, engine, track_id, zone_item, layer);
                }
            }
        }
    }
}

/// `testPadAgainstItem`. Returns `false` when a violation was reported.
#[allow(clippy::too_many_lines)]
fn test_pad_against_item(
    r: &ClearanceRun,
    engine: &crate::engine::DrcEngine,
    pad_id: usize,
    pad_shapes: &[OwnedShape],
    layer: PcbLayerId,
    other_id: usize,
) -> bool {
    let snap = &r.snap;
    let pad_item = &snap.items[pad_id];
    let other = &snap.items[other_id];
    let pad_meta = pad_item.pad.as_ref().expect("pad item");

    let mut test_clearance = !r.limit_exceeded(DrcCode::Clearance);
    let mut test_shorting = !r.limit_exceeded(DrcCode::ShortingItems);
    let mut test_holes = !r.limit_exceeded(DrcCode::HoleClearance);

    // Net-tie exemptions within the same footprint.
    if other.parent_fp.is_some() && other.parent_fp == pad_item.parent_fp {
        let fp = snap.parent_footprint(pad_id).expect("parent fp");
        let pad_group = fp.net_tie_groups.get(&pad_meta.number).copied().unwrap_or(-1);

        if other.kind == KicadT::Pad {
            let other_meta = other.pad.as_ref().expect("pad");
            let other_group =
                fp.net_tie_groups.get(&other_meta.number).copied().unwrap_or(-1);
            if pad_group >= 0 && pad_group == other_group {
                test_clearance = false;
                test_shorting = false;
            }
            if same_logical_pad(snap, pad_id, other_id) {
                test_holes = false;
            }
        }

        if other.kind == KicadT::Shape && pad_group >= 0 {
            test_clearance = false;
            test_shorting = false;
        }
    }

    let other_pad = (other.kind == KicadT::Pad).then(|| other.pad.as_ref().unwrap());
    let other_via = (other.kind == KicadT::Via).then(|| other.via.as_ref().unwrap());

    if !layer.is_copper() {
        test_clearance = false;
        test_shorting = false;
    }

    // NPTH pads may still have pads on some layers.
    if pad_meta.attribute == PadAttrib::Npth && !pad_item.flash_layer(layer) {
        test_clearance = false;
        test_shorting = false;
    }

    if let Some(op) = other_pad {
        if op.attribute == PadAttrib::Npth && !other.flash_layer(layer) {
            test_clearance = false;
            test_shorting = false;
        }
    }

    // Track clearances are tested in testTrackClearances().
    if matches!(other.kind, KicadT::Trace | KicadT::Arc | KicadT::Via) {
        test_clearance = false;
        test_shorting = false;
    }

    // Graphic clearances are tested in testGraphicClearances().
    if matches!(other.kind, KicadT::Shape | KicadT::TextBox) {
        test_clearance = false;
        test_shorting = false;
    }

    let pad_net = pad_item.net_code;
    let other_net = if other.is_connected { other.net_code } else { 0 };

    // Same (defined) net: waiver on clearance and hole tests.
    if other_net != 0 && other_net == pad_net {
        test_clearance = false;
        test_shorting = false;
        test_holes = false;
    }

    let pad_has_drill = pad_meta.drill.x > 0;
    let other_pad_drill = other_pad.map(|p| p.drill.x > 0).unwrap_or(false);
    let other_via_drill = other_via.map(|v| v.drill > 0).unwrap_or(false);

    if !pad_has_drill && !other_pad_drill && !other_via_drill {
        test_holes = false;
    }

    if !test_clearance && !test_shorting && !test_holes {
        return true;
    }

    let other_shapes = other.shape(layer).clone();
    let mut has_error = false;

    if other_pad.is_some() && same_logical_pad(snap, pad_id, other_id) {
        // Same logical pads must be the same net.
        if test_shorting {
            if pad_net == 0 || pad_net == other_net {
                return true;
            }

            let pad_full = snap.net_name(pad_net);
            let other_full = snap.net_name(other_net);
            let pad_short = short_netname(&pad_full);
            let other_short = short_netname(&other_full);
            if pad_short.starts_with("unconnected-(") && other_short.starts_with("unconnected-(")
            {
                return true;
            }

            let detail = format!(
                "(nets {} and {})",
                snap.net_name(pad_net),
                snap.net_name(other_net)
            );
            let (a, b) = (pad_id, other_id);
            r.report(
                DrcCode::ShortingItems,
                Some(detail),
                None,
                &[a, b],
                None,
                other.position,
                layer,
            );
            has_error = true;
        }

        return !has_error;
    }

    let mut constraint = crate::drc_rule::DrcConstraint::default();
    if test_clearance || test_shorting {
        constraint = engine.eval_rules(
            DrcConstraintType::Clearance,
            Some(&pad_item.drc),
            Some(&other.drc),
            layer,
        );
        let clearance = constraint.value().min();

        if constraint.severity() != Severity::Ignore && clearance > 0 {
            if let Some((actual, pos)) =
                collide_shape_lists(pad_shapes, &other_shapes, r.sub_e(clearance))
            {
                if snap.is_net_tie_exclusion(pad_net, layer, pos, other_id) {
                    // Allowed to collide with net-tie footprint graphics.
                } else if actual == 0 && pad_net != 0 && other_net != 0 && test_shorting {
                    let detail = format!(
                        "(nets {} and {})",
                        snap.net_name(pad_net),
                        snap.net_name(other_net)
                    );
                    let (a, b) = r.ordered_pair(pad_id, other_id);
                    r.report(DrcCode::ShortingItems, Some(detail), None, &[a, b], None, pos, layer);
                    has_error = true;
                    test_holes = false;
                } else if test_clearance {
                    let detail = format_msg_distance(
                        "({} clearance {}; actual {})",
                        &constraint.name(),
                        clearance,
                        actual,
                    );
                    let (a, b) = r.ordered_pair(pad_id, other_id);
                    r.report(
                        DrcCode::Clearance,
                        Some(detail),
                        None,
                        &[a, b],
                        Some(&constraint),
                        pos,
                        layer,
                    );
                    has_error = true;
                    test_holes = false;
                }
            }
        }
    }

    if test_holes {
        constraint = engine.eval_rules(
            DrcConstraintType::HoleClearance,
            Some(&pad_item.drc),
            Some(&other.drc),
            layer,
        );
        if constraint.severity() == Severity::Ignore {
            test_holes = false;
        }
    }

    let do_test_hole = |item_id: usize,
                            shapes: &[OwnedShape],
                            other_item: usize,
                            other_shapes: &[OwnedShape],
                            clearance: i32,
                            test_holes: &mut bool,
                            has_error: &mut bool| {
        if let Some((actual, pos)) =
            collide_shape_lists(shapes, other_shapes, r.sub_e(clearance))
        {
            let detail = format_msg_distance(
                "({} clearance {}; actual {})",
                &constraint.name(),
                clearance,
                actual,
            );
            let (a, b) = (item_id, other_item);
            r.report(
                DrcCode::HoleClearance,
                Some(detail),
                None,
                &[a, b],
                Some(&constraint),
                pos,
                layer,
            );
            *has_error = true;
            *test_holes = false;
        }
    };

    if test_holes {
        if let Some(op) = other_pad {
            if op.drill.x > 0 && pad_item.flash_layer(layer) {
                let clearance = constraint.value().min();
                if clearance > 0 {
                    if let Some(hole) = &other.hole {
                        let hole_shapes = [OwnedShape::Segment(hole.clone())];
                        do_test_hole(
                            pad_id,
                            pad_shapes,
                            other_id,
                            &hole_shapes,
                            clearance,
                            &mut test_holes,
                            &mut has_error,
                        );
                    }
                }
            }
        }
    }

    // Swapped direction (pad pairs are deduplicated by index order).
    if test_holes && pad_has_drill && other_pad.is_some() && other.flash_layer(layer) {
        let clearance = constraint.value().min();
        if clearance > 0 {
            if let Some(hole) = &pad_item.hole {
                let hole_shapes = [OwnedShape::Segment(hole.clone())];
                do_test_hole(
                    other_id,
                    &other_shapes,
                    pad_id,
                    &hole_shapes,
                    clearance,
                    &mut test_holes,
                    &mut has_error,
                );
            }
        }
    }

    if test_holes && other_via.is_some() && other.has_hole {
        let mut clearance = constraint.value().min();
        if !other.layer_set.test(layer) {
            clearance = 0;
        }
        if clearance > 0 {
            if let Some(hole) = &other.hole {
                let hole_shapes = [OwnedShape::Segment(hole.clone())];
                do_test_hole(
                    pad_id,
                    pad_shapes,
                    other_id,
                    &hole_shapes,
                    clearance,
                    &mut test_holes,
                    &mut has_error,
                );
            }
        }
    }

    !has_error
}

fn same_logical_pad(snap: &BoardSnapshot, a: usize, b: usize) -> bool {
    let ia = &snap.items[a];
    let ib = &snap.items[b];
    if ia.parent_fp.is_none() || ia.parent_fp != ib.parent_fp {
        return false;
    }
    match (&ia.pad, &ib.pad) {
        (Some(pa), Some(pb)) => !pa.number.is_empty() && pa.number == pb.number,
        _ => false,
    }
}

/// `GetShortNetname`: portion after the last '/'.
fn short_netname(net: &str) -> &str {
    net.rsplit('/').next().unwrap_or(net)
}

/// `testPadClearances`.
fn test_pad_clearances(r: &ClearanceRun, ctx: &mut DrcTestContext) {
    let snap = r.snap.clone();
    let engine = ctx.engine;
    let board_copper = snap.board_copper_layers;

    for fp in &snap.footprints {
        for &pad_id in &fp.pad_items {
            let pad_item = &snap.items[pad_id];

            for layer in (pad_item.layer_set & board_copper).iter() {
                let pad_shapes = pad_item.shape(layer).clone();

                let candidates =
                    snap.copper_tree.query(layer, &pad_item.bbox, snap.drc_max_clearance);

                for other_id in candidates {
                    if other_id == pad_id {
                        continue;
                    }
                    // Pad-vs-pad dedup by index order.
                    if snap.items[other_id].kind == KicadT::Pad && pad_id > other_id {
                        continue;
                    }
                    test_pad_against_item(r, engine, pad_id, &pad_shapes, layer, other_id);
                }

                if let Some(zones) = snap.copper_zones_by_layer.get(&layer) {
                    for &zone_item in zones {
                        test_item_against_zone(r, engine, pad_id, zone_item, layer);
                    }
                }
            }
        }
    }
}

/// `testGraphicClearances`.
fn test_graphic_clearances(r: &ClearanceRun, ctx: &mut DrcTestContext) {
    let snap = r.snap.clone();
    let engine = ctx.engine;

    let graphic_ids: Vec<usize> = snap
        .items
        .iter()
        .filter(|i| {
            matches!(i.kind, KicadT::Shape | KicadT::Text | KicadT::TextBox | KicadT::Field)
        })
        .map(|i| i.id)
        .collect();

    for &item_id in &graphic_ids {
        let item = &snap.items[item_id];

        // testGraphicAgainstZone.
        if item.layer.is_copper() {
            let mut inherited_net: Option<i32> = None;
            let layer = item.layer;
            if let Some(zones) = snap.copper_zones_by_layer.get(&layer) {
                for &zone_item in zones {
                    if item.is_knockout && matches!(item.kind, KicadT::Text | KicadT::Field) {
                        test_knockout_text_against_zone(
                            r,
                            engine,
                            item_id,
                            &mut inherited_net,
                            zone_item,
                        );
                    } else {
                        test_item_against_zone(r, engine, item_id, zone_item, layer);
                    }
                }
            }
        }

        // testCopperGraphic (shapes only; barcodes not modeled).
        if item.kind == KicadT::Shape && item.layer.is_copper() {
            let layer = item.layer;
            let shapes = item.default_shapes.clone();

            let candidates = snap.copper_tree.query(layer, &item.bbox, snap.drc_max_clearance);

            for other_id in candidates {
                if other_id == item_id {
                    continue;
                }
                let other = &snap.items[other_id];

                // Compound footprint graphics: skip same-footprint shapes.
                if item.kind == KicadT::Shape
                    && other.kind == KicadT::Shape
                    && item.parent_fp.is_some()
                    && item.parent_fp == other.parent_fp
                {
                    continue;
                }

                // Track clearances are tested in testTrackClearances().
                if matches!(other.kind, KicadT::Trace | KicadT::Arc | KicadT::Via) {
                    continue;
                }

                let graphic_net = if item.is_connected { item.net_code } else { 0 };
                let other_net = if other.is_connected { other.net_code } else { 0 };
                if graphic_net != 0 && graphic_net == other_net {
                    continue;
                }

                // Graphic-graphic dedup by index order.
                if matches!(other.kind, KicadT::Shape | KicadT::TextBox) && item_id > other_id {
                    continue;
                }

                test_single_layer_item_against_item(
                    r, ctx, engine, item_id, &shapes, layer, other_id,
                );
            }
        }
    }
}

/// `testTeardropClearances`.
fn test_teardrop_clearances(r: &ClearanceRun, ctx: &mut DrcTestContext) {
    let snap = r.snap.clone();
    let engine = ctx.engine;
    let board_copper = snap.board_copper_layers;

    for &teardrop_item in &snap.drc_copper_zones {
        let Some(td_idx) = snap.items[teardrop_item].zone_idx else { continue };
        if !snap.zones[td_idx].is_teardrop {
            continue;
        }

        for layer in (snap.zones[td_idx].layer_set & board_copper).iter() {
            let Some(zones) = snap.copper_zones_by_layer.get(&layer) else { continue };

            for &zone_item in zones {
                if zone_item == teardrop_item {
                    continue;
                }
                let Some(z_idx) = snap.items[zone_item].zone_idx else { continue };

                // Teardrop-vs-teardrop pair dedup by index order.
                if snap.zones[z_idx].is_teardrop && zone_item < teardrop_item {
                    continue;
                }

                test_item_against_zone(r, engine, teardrop_item, zone_item, layer);
            }
        }
    }
}

/// `testZonesToZones`.
fn test_zones_to_zones(r: &ClearanceRun, ctx: &mut DrcTestContext) {
    let snap = r.snap.clone();
    let engine = ctx.engine;
    let test_clearance = !r.limit_exceeded(DrcCode::Clearance);
    let test_intersects = !r.limit_exceeded(DrcCode::ZonesIntersect);

    // Pre-sort zones into layers (teardrops are tested as tracks).
    let mut zone_items_by_layer: std::collections::BTreeMap<PcbLayerId, Vec<usize>> =
        std::collections::BTreeMap::new();

    for &zone_item in &snap.drc_copper_zones {
        let Some(z_idx) = snap.items[zone_item].zone_idx else { continue };
        let zone = &snap.zones[z_idx];
        if zone.is_teardrop {
            continue;
        }
        for layer in zone.layer_set.iter() {
            if layer.is_copper() {
                zone_items_by_layer.entry(layer).or_default().push(zone_item);
            }
        }
    }

    // Each zone fill's segments + R-tree, built once per (zone, layer) on
    // first use like the C++ `poly_segments` / `seg_rtrees` (perf only: the
    // same segments in the same order give the same tree and query order).
    let mut seg_indexes: HashMap<(usize, PcbLayerId), ZoneSegIndex> = HashMap::new();

    for (&layer, zone_items) in &zone_items_by_layer {
        if !snap.enabled_layers.test(layer) {
            continue;
        }

        for (i, &zone_a_item) in zone_items.iter().enumerate() {
            let za_idx = snap.items[zone_a_item].zone_idx.unwrap();
            let zone_a = &snap.zones[za_idx];

            for &zone_b_item in &zone_items[i + 1..] {
                let zb_idx = snap.items[zone_b_item].zone_idx.unwrap();
                let zone_b = &snap.zones[zb_idx];

                let same_net =
                    zone_a.net_code == zone_b.net_code && zone_a.net_code >= 0;

                if same_net && zone_a.priority != zone_b.priority {
                    continue;
                }

                // Rule areas may overlap at will.
                if zone_a.is_rule_area || zone_b.is_rule_area {
                    continue;
                }

                let (poly_a, poly_b): (Option<&ShapePolySet>, Option<&ShapePolySet>) =
                    if same_net {
                        (Some(&zone_a.outline), Some(&zone_b.outline))
                    } else {
                        (zone_a.fills.get(&layer), zone_b.fills.get(&layer))
                    };

                let (Some(poly_a), Some(poly_b)) = (poly_a, poly_b) else { continue };
                if !poly_a.bbox(0).intersects(&poly_b.bbox(0)) {
                    continue;
                }

                check_zones(
                    r,
                    engine,
                    zone_a_item,
                    zone_b_item,
                    poly_a,
                    poly_b,
                    same_net,
                    test_clearance,
                    test_intersects,
                    layer,
                    &mut seg_indexes,
                );
            }
        }
    }
    let _ = ctx;
}

/// R-tree entry of [`ZoneSegIndex`]: one fill segment's bbox.
struct SegEntry {
    env: rstar::AABB<[i64; 2]>,
    idx: usize,
}

impl rstar::RTreeObject for SegEntry {
    type Envelope = rstar::AABB<[i64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.env
    }
}

/// One zone fill's segments (`IterateSegmentsWithHoles`, each oriented with
/// `A.x <= B.x`) and their R-tree: the C++ `poly_segments[zone][layer]` /
/// `seg_rtrees[zone][layer]` of `testZonesToZones`.
struct ZoneSegIndex {
    segments: Vec<kicad_math::seg::Seg>,
    tree: rstar::RTree<SegEntry>,
}

impl ZoneSegIndex {
    fn new(poly: &ShapePolySet) -> Self {
        let mut segments: Vec<kicad_math::seg::Seg> = Vec::new();
        let mut it = poly.iterate_segments_with_holes();
        while it.valid() {
            let mut seg = it.get();
            if seg.a.x > seg.b.x {
                seg.reverse();
            }
            segments.push(seg);
            it.advance();
        }

        let tree = rstar::RTree::bulk_load(
            segments
                .iter()
                .enumerate()
                .map(|(idx, s)| SegEntry {
                    env: rstar::AABB::from_corners(
                        [s.a.x.min(s.b.x) as i64, s.a.y.min(s.b.y) as i64],
                        [s.a.x.max(s.b.x) as i64, s.a.y.max(s.b.y) as i64],
                    ),
                    idx,
                })
                .collect(),
        );

        ZoneSegIndex { segments, tree }
    }
}

/// `checkZones` body. `seg_indexes` caches the [`ZoneSegIndex`] of each
/// (zone item, layer) fill for the provider run.
#[allow(clippy::too_many_arguments)]
fn check_zones(
    r: &ClearanceRun,
    engine: &crate::engine::DrcEngine,
    zone_a_item: usize,
    zone_b_item: usize,
    poly_a: &ShapePolySet,
    poly_b: &ShapePolySet,
    same_net: bool,
    test_clearance: bool,
    test_intersects: bool,
    layer: PcbLayerId,
    seg_indexes: &mut HashMap<(usize, PcbLayerId), ZoneSegIndex>,
) {
    let snap = &r.snap;

    if same_net && test_intersects {
        let mut actual = 0;
        let mut pt = Vector2I::default();
        if collide_shapes(
            &ShapeRef::PolySet(poly_a),
            &ShapeRef::PolySet(poly_b),
            0,
            Some(&mut actual),
            Some(&mut pt),
            None,
        ) {
            r.report(
                DrcCode::ZonesIntersect,
                Some("(intersecting zones must have distinct priorities)".to_string()),
                None,
                &[zone_a_item, zone_b_item],
                None,
                pt,
                layer,
            );
        }
    } else if !same_net && test_clearance {
        let constraint = engine.eval_rules(
            DrcConstraintType::Clearance,
            Some(&snap.items[zone_a_item].drc),
            Some(&snap.items[zone_b_item].drc),
            layer,
        );
        let clearance = constraint.value().min();

        if constraint.severity() != Severity::Ignore && clearance > 0 {
            // Segment sweep: A's fill segments vs an R-tree of B's fill
            // segments (the C++ PACKED_RTREE; here rstar). `poly_b` is zone B's
            // fill on `layer` (different nets), so the index is per (B, layer).
            let b_index = seg_indexes
                .entry((zone_b_item, layer))
                .or_insert_with(|| ZoneSegIndex::new(poly_b));
            let b_segments = &b_index.segments;
            let tree = &b_index.tree;

            let mut a_it = poly_a.iterate_segments_with_holes();
            while a_it.valid() {
                let mut ref_seg = a_it.get();
                a_it.advance();
                if ref_seg.a.x > ref_seg.b.x {
                    ref_seg.reverse();
                }

                let query = rstar::AABB::from_corners(
                    [
                        (ref_seg.a.x.min(ref_seg.b.x) - clearance) as i64,
                        (ref_seg.a.y.min(ref_seg.b.y) - clearance) as i64,
                    ],
                    [
                        (ref_seg.a.x.max(ref_seg.b.x) + clearance) as i64,
                        (ref_seg.a.y.max(ref_seg.b.y) + clearance) as i64,
                    ],
                );

                let mut best: Option<(i32, Vector2I)> = None;

                for entry in tree.locate_in_envelope_intersecting(query) {
                    let test_seg = &b_segments[entry.idx];
                    let (pt_a, _pt_b, dist_sq) = ref_seg.nearest_points(test_seg);
                    let actual = ((dist_sq as f64).sqrt() + 0.5).floor() as i32;

                    if actual < clearance && best.map(|(ba, _)| actual < ba).unwrap_or(true) {
                        best = Some((actual, pt_a));
                        if actual == 0 {
                            break;
                        }
                    }
                }

                if let Some((actual, pt)) = best {
                    let detail = format_msg_distance(
                        "({} clearance {}; actual {})",
                        &constraint.name(),
                        clearance,
                        actual.max(0),
                    );
                    r.report(
                        DrcCode::Clearance,
                        Some(detail),
                        None,
                        &[zone_a_item, zone_b_item],
                        Some(&constraint),
                        pt,
                        layer,
                    );
                    return;
                }
            }
        }
    }
}
