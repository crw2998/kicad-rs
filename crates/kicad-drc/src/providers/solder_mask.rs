//! Port of `drc_test_provider_solder_mask.cpp`.
//!
//! Solder mask tests: silkscreen clipped by mask apertures and mask apertures
//! bridging items with different nets. Errors generated:
//! `DRCE_SILK_MASK_CLEARANCE`, `DRCE_SOLDERMASK_BRIDGE`.
//!
//! NOTE(rayon): single-threaded port; the deferred mask-aperture collision
//! list is processed after the (sequential) item loop exactly as the C++
//! processes it after the thread pool drains.
//!
//! Known gaps (see COVERAGE.md): `FOOTPRINT::GetNetTieCache` is approximated
//! by the set of net codes on the footprint's net-tie pad groups; free pads
//! are not modeled.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use kicad_math::shape_poly_set::{CornerStrategy, ShapePolySet};
use kicad_math::vector2d::Vector2I;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::padstack::PadAttrib;

use crate::board_adapter::{
    append_shape_outlines, collide_shape_lists, collide_shapes_with_polyset, BoardSnapshot,
    RunState,
};
use crate::drc_item::{DrcCode, DrcItem as DrcViolation};
use crate::drc_rule::{DrcConstraintType, Severity};
use crate::item::KicadT;
use crate::test_provider::{DrcTestContext, DrcTestProvider};

use super::clearance_common::ClearanceRun;
use super::format_msg_distance;

/// `DRC_TEST_PROVIDER_SOLDER_MASK`.
pub struct SolderMaskProvider {
    run: ClearanceRun,
}

impl SolderMaskProvider {
    pub fn new(snap: Rc<BoardSnapshot>, state: Rc<RefCell<RunState>>) -> Self {
        SolderMaskProvider { run: ClearanceRun::new(snap, state) }
    }
}

const BRIDGE_RULE_NAME: &str = "board setup solder mask min width";

struct MaskState<'a> {
    r: &'a ClearanceRun,
    web_width: i32,
    largest_clearance: i32,
    /// Accumulated mask aperture polys per side.
    mask_fill: HashMap<PcbLayerId, ShapePolySet>,
    /// Item ids participating in the mask item tree per side.
    mask_items: HashMap<PcbLayerId, Vec<usize>>,
    checked_pairs: HashSet<(usize, usize, PcbLayerId)>,
    /// (aperture item, mask layer) → first (item, net).
    aperture_net_map: HashMap<(usize, PcbLayerId), (usize, i32)>,
    /// (aperture item, mask layer) → all (item, net).
    aperture_net_map_all: HashMap<(usize, PcbLayerId), Vec<(usize, i32)>>,
    /// Deferred (aperture, colliding item, colliding net, pos, layer).
    pending: Vec<(usize, usize, i32, Vector2I, PcbLayerId)>,
}

/// `isNPTHPadWithNoCopper`.
fn is_npth_no_copper(snap: &BoardSnapshot, id: usize) -> bool {
    snap.items[id]
        .pad
        .as_ref()
        .map(|p| p.attribute == PadAttrib::Npth && p.npth_with_no_copper)
        .unwrap_or(false)
}

/// `isMaskAperture`: on a mask layer with no copper layers.
fn is_mask_aperture(snap: &BoardSnapshot, id: usize) -> bool {
    let item = &snap.items[id];
    let mask = Lset::from_layers(&[PcbLayerId::FMask, PcbLayerId::BMask]);
    let mask_layers = item.layer_set & mask;
    let copper_layers = item.layer_set & Lset::all_cu();
    mask_layers.count() > 0 && copper_layers.count() == 0
}

/// `Get*SolderMaskExpansion` for the bridge tests.
fn mask_expansion(snap: &BoardSnapshot, id: usize, layer: PcbLayerId) -> i32 {
    let item = &snap.items[id];
    match item.kind {
        KicadT::Pad => {
            if item.layer_set.test(if layer_is_front(layer) {
                PcbLayerId::FMask
            } else {
                PcbLayerId::BMask
            }) {
                item.pad.as_ref().map(|p| p.mask_expansion.0).unwrap_or(0)
            } else {
                0
            }
        }
        KicadT::Via => {
            let via = item.via.as_ref().expect("via");
            let tented =
                if layer_is_front(layer) { via.is_tented_front } else { via.is_tented_back };
            if tented {
                0
            } else if via.mask_expansion != 0 {
                via.mask_expansion
            } else {
                snap.solder_mask_expansion
            }
        }
        KicadT::Shape
            if item.has_solder_mask => {
                if item.solder_mask_margin != 0 {
                    item.solder_mask_margin
                } else {
                    snap.solder_mask_expansion
                }
            }
        _ => 0,
    }
}

fn layer_is_front(layer: PcbLayerId) -> bool {
    matches!(layer, PcbLayerId::FMask | PcbLayerId::FCu)
        || (layer != PcbLayerId::BMask && layer != PcbLayerId::BCu && layer == PcbLayerId::FCu)
}

/// `FOOTPRINT::GetNetTieCache( item )` (precomputed on the snapshot).
fn net_tie_cache(snap: &BoardSnapshot, id: usize) -> HashSet<i32> {
    snap.net_tie_cache
        .get(&id)
        .map(|s| s.iter().copied().collect())
        .unwrap_or_default()
}

impl DrcTestProvider for SolderMaskProvider {
    fn name(&self) -> &str {
        "solder_mask_issues"
    }

    #[allow(clippy::too_many_lines)]
    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        let r = &self.run;
        let snap = r.snap.clone();
        let start = r.state.borrow().violations.len();

        if r.limit_exceeded(DrcCode::SilkMaskClearance)
            && r.limit_exceeded(DrcCode::SoldermaskBridge)
        {
            return true;
        }

        let web_width = snap.solder_mask_min_width;
        let max_error = snap.max_error;

        // largestClearance: max mask expansion over pads / shapes / tracks…
        let mut largest = 0;
        for item in &snap.items {
            match item.kind {
                KicadT::Pad => {
                    largest =
                        largest.max(item.pad.as_ref().map(|p| p.mask_expansion.0).unwrap_or(0));
                }
                KicadT::Shape | KicadT::Trace | KicadT::Arc | KicadT::Via => {
                    largest = largest.max(item.solder_mask_margin);
                }
                _ => {}
            }
        }
        // Order matters: web width added in before maxing with constraints.
        largest = largest + largest + web_width;
        largest = largest.max(snap.solder_mask_to_copper_clearance);
        if let Some(worst) = crate::board_adapter::worst_constraint_min(
            ctx.engine,
            DrcConstraintType::SilkClearance,
            false,
        ) {
            largest = largest.max(worst);
        }

        let mut state = MaskState {
            r,
            web_width,
            largest_clearance: largest,
            mask_fill: HashMap::new(),
            mask_items: HashMap::new(),
            checked_pairs: HashSet::new(),
            aperture_net_map: HashMap::new(),
            aperture_net_map_all: HashMap::new(),
            pending: Vec::new(),
        };

        // buildRTrees: accumulate the mask polys + item tree.
        for layer in [PcbLayerId::FMask, PcbLayerId::BMask] {
            state.mask_fill.insert(layer, ShapePolySet::new());
            state.mask_items.insert(layer, Vec::new());
        }

        for item in &snap.items {
            // Rule areas contribute nothing.
            if item.kind == KicadT::Zone
                && snap.zone_of(item.id).map(|z| z.is_rule_area).unwrap_or(false)
            {
                continue;
            }

            for layer in [PcbLayerId::FMask, PcbLayerId::BMask] {
                if !item.layer_set.test(layer) {
                    continue;
                }

                if item.kind == KicadT::Zone {
                    if let Some(fill) =
                        snap.zone_of(item.id).and_then(|z| z.fills.get(&layer))
                    {
                        state.mask_fill.get_mut(&layer).unwrap().append_set(fill);
                    }
                } else {
                    let clearance = web_width / 2 + mask_expansion(&snap, item.id, layer);
                    let poly = state.mask_fill.get_mut(&layer).unwrap();
                    // `TransformShapeToPolygon` appends; the single
                    // `Simplify()` below unions the whole layer at once.
                    for s in item.shape(layer).iter() {
                        append_shape_outlines(poly, s, clearance);
                    }
                    state.mask_items.get_mut(&layer).unwrap().push(item.id);
                }
            }
        }

        for layer in [PcbLayerId::FMask, PcbLayerId::BMask] {
            let poly = state.mask_fill.get_mut(&layer).unwrap();
            poly.simplify();
            if web_width > 0 {
                poly.deflate(web_width / 2, CornerStrategy::ChamferAllCorners, max_error);
            }
        }

        test_silk_to_mask_clearance(&mut state, ctx);
        test_mask_bridges(&mut state, ctx);
        process_pending_collisions(&mut state, ctx);

        r.release_fill_indexes();
        r.flush_into(ctx, start);
        true
    }
}

/// `testSilkToMaskClearance`.
fn test_silk_to_mask_clearance(state: &mut MaskState, ctx: &mut DrcTestContext) {
    let r = state.r;
    let snap = r.snap.clone();

    // No min web width: the silk checker does object-to-object testing.
    if state.web_width <= 0 {
        return;
    }

    for item in &snap.items {
        if r.limit_exceeded(DrcCode::SilkMaskClearance) {
            return;
        }

        for layer in [PcbLayerId::FSilkS, PcbLayerId::BSilkS] {
            if !item.layer_set.test(layer) {
                continue;
            }

            let mask_layer =
                if layer == PcbLayerId::FSilkS { PcbLayerId::FMask } else { PcbLayerId::BMask };

            let constraint = ctx.engine.eval_rules(
                DrcConstraintType::SilkClearance,
                Some(&item.drc),
                None,
                mask_layer,
            );
            let clearance = constraint.value().min();

            if constraint.severity() == Severity::Ignore || clearance < 0 {
                break;
            }

            let mask = &state.mask_fill[&mask_layer];
            if let Some((actual, pos)) =
                collide_shapes_with_polyset(item.shape(layer), mask, clearance)
            {
                let detail = if clearance > 0 {
                    Some(format_msg_distance(
                        "({} clearance {}; actual {})",
                        &constraint.name(),
                        clearance,
                        actual,
                    ))
                } else {
                    None
                };
                r.report(
                    DrcCode::SilkMaskClearance,
                    detail,
                    None,
                    &[item.id],
                    Some(&constraint),
                    pos,
                    layer,
                );
            }
        }
    }
}

/// `checkMaskAperture`. Returns `Some(colliding_item)` when the aperture
/// bridges two different (real) nets.
fn check_mask_aperture(
    state: &mut MaskState,
    mask_item: usize,
    test_item: usize,
    test_layer: PcbLayerId,
    test_net: i32,
) -> Option<usize> {
    let snap = &state.r.snap;

    if test_layer == PcbLayerId::FMask && !snap.items[test_item].layer_set.test(PcbLayerId::FCu)
    {
        return None;
    }
    if test_layer == PcbLayerId::BMask && !snap.items[test_item].layer_set.test(PcbLayerId::BCu)
    {
        return None;
    }

    let mask_layer =
        if layer_is_front(test_layer) { PcbLayerId::FMask } else { PcbLayerId::BMask };

    // Mask apertures in bridge-allowing footprints are ignored entirely.
    if let Some(fp) = snap.parent_footprint(mask_item) {
        if fp.allow_solder_mask_bridges {
            return None;
        }
    }

    let key = (mask_item, mask_layer);

    let (already_item, already_net) = match state.aperture_net_map.get(&key) {
        None => {
            state.aperture_net_map.insert(key, (test_item, test_net));
            state.aperture_net_map_all.entry(key).or_default().push((test_item, test_net));
            return None; // first net; no bridge yet
        }
        Some(&(item, net)) => (item, net),
    };

    state.aperture_net_map_all.entry(key).or_default().push((test_item, test_net));

    if already_net == test_net {
        return None;
    }
    if test_net <= 0 {
        return None;
    }
    if already_net <= 0 {
        // Replace the no-net placeholder with this real net.
        state.aperture_net_map.insert(key, (test_item, test_net));
        return None;
    }

    // Same-footprint logical / net-tie exemptions.
    if let Some(fp_idx) = snap.items[mask_item].parent_fp {
        if snap.items[test_item].parent_fp == Some(fp_idx) {
            let fp = &snap.footprints[fp_idx];
            let pad_a = snap.items[already_item].pad.as_ref();
            let pad_b = snap.items[test_item].pad.as_ref();

            if let (Some(pa), Some(pb)) = (pad_a, pad_b) {
                let same_logical = !pa.number.is_empty()
                    && pa.number == pb.number
                    && snap.items[already_item].parent_fp == snap.items[test_item].parent_fp;
                let shares_group = fp.is_net_tie
                    && fp.net_tie_groups.get(&pa.number).copied().unwrap_or(-1) >= 0
                    && fp.net_tie_groups.get(&pa.number) == fp.net_tie_groups.get(&pb.number);
                if same_logical || shares_group {
                    return None;
                }
            } else if let Some(pa) = pad_a {
                if snap.items[test_item].kind == KicadT::Shape
                    && fp.net_tie_groups.contains_key(&pa.number)
                {
                    return None;
                }
            } else if let Some(pb) = pad_b {
                if snap.items[already_item].kind == KicadT::Shape
                    && fp.net_tie_groups.contains_key(&pb.number)
                {
                    return None;
                }
            }
        }
    }

    Some(already_item)
}

/// `checkItemMask`.
fn check_item_mask(snap: &BoardSnapshot, item: usize, test_net: i32) -> bool {
    if let Some(fp) = snap.parent_footprint(item) {
        if fp.allow_solder_mask_bridges {
            return false;
        }

        if snap.items[item].kind == KicadT::Pad && fp.is_net_tie {
            let pad = snap.items[item].pad.as_ref().expect("pad");
            let group = fp.net_tie_groups.get(&pad.number).copied().unwrap_or(-1);
            if group >= 0 {
                if test_net < 0 {
                    return false;
                }
                if snap.items[item].net_code == test_net {
                    return false;
                }
                for &other_id in &fp.pad_items {
                    let o = &snap.items[other_id];
                    let og = o
                        .pad
                        .as_ref()
                        .and_then(|p| fp.net_tie_groups.get(&p.number).copied())
                        .unwrap_or(-1);
                    if og == group && o.net_code == test_net {
                        return false;
                    }
                }
            }
        }
    }
    true
}

/// `testItemAgainstItems`.
fn test_item_against_items(
    state: &mut MaskState,
    ctx: &mut DrcTestContext,
    item_id: usize,
    ref_layer: PcbLayerId,
    target_layer: PcbLayerId,
) {
    let r = state.r;
    let snap = r.snap.clone();
    let item = &snap.items[item_id];
    let item_net = if item.is_connected { item.net_code } else { -1 };

    let item_shapes = item.shape(ref_layer).clone();
    let mut query_bbox = item.bbox;
    query_bbox.inflate(state.largest_clearance.max(0));

    let candidates: Vec<usize> = state
        .mask_items
        .get(&if target_layer == PcbLayerId::FMask || target_layer == PcbLayerId::FCu {
            PcbLayerId::FMask
        } else {
            PcbLayerId::BMask
        })
        .cloned()
        .unwrap_or_default();

    for other_id in candidates {
        if other_id == item_id {
            continue;
        }
        let other = &snap.items[other_id];

        if !other.layer_set.test(target_layer) && target_layer != PcbLayerId::FCu {
            // mask tree entries are on mask layers; for copper targets the
            // C++ inserts items on both mask + copper, filtered by IsOnLayer.
        }

        if !query_bbox.intersects(&other.bbox) {
            continue;
        }

        // Filter.
        let other_net = if other.is_connected { other.net_code } else { -1 };
        if other_net > 0 && other_net == item_net {
            continue;
        }
        if is_npth_no_copper(&snap, other_id) {
            continue;
        }

        if item.parent_fp.is_some() && item.parent_fp == other.parent_fp {
            if snap.allow_soldermask_bridges_in_fps {
                continue;
            }
            if snap.parent_footprint(item_id).map(|f| f.allow_solder_mask_bridges).unwrap_or(false)
            {
                continue;
            }
        }

        if let (Some(pa), Some(pb)) = (&item.pad, &other.pad) {
            let same_fp = item.parent_fp == other.parent_fp && item.parent_fp.is_some();
            if same_fp && !pa.number.is_empty() && pa.number == pb.number {
                continue;
            }
            if same_fp {
                if let Some(fp) = snap.parent_footprint(item_id) {
                    if fp.is_net_tie {
                        let ga = fp.net_tie_groups.get(&pa.number).copied().unwrap_or(-1);
                        let gb = fp.net_tie_groups.get(&pb.number).copied().unwrap_or(-1);
                        if ga >= 0 && ga == gb {
                            continue;
                        }
                    }
                }
            }
        }

        if snap.parent_footprint(item_id).map(|f| f.is_net_tie).unwrap_or(false) {
            let nets = net_tie_cache(&snap, item_id);
            if other_net < 0 || nets.contains(&other_net) {
                continue;
            }
        }
        if snap.parent_footprint(other_id).map(|f| f.is_net_tie).unwrap_or(false) {
            let nets = net_tie_cache(&snap, other_id);
            if item_net < 0 || nets.contains(&item_net) {
                continue;
            }
        }

        let key = (item_id.min(other_id), item_id.max(other_id), target_layer);
        if !state.checked_pairs.insert(key) {
            continue;
        }

        // Visitor.
        let other_shapes = other.shape(target_layer).clone();

        let mut clearance = if ref_layer == PcbLayerId::FMask || ref_layer == PcbLayerId::BMask {
            state.web_width
        } else {
            snap.solder_mask_to_copper_clearance
        };

        clearance += mask_expansion(&snap, item_id, ref_layer);
        clearance += mask_expansion(&snap, other_id, target_layer);

        if let Some((_actual, pos)) =
            collide_shape_lists(&item_shapes, &other_shapes, clearance)
        {
            let item_constraint = ctx.engine.eval_rules(
                DrcConstraintType::BridgedMask,
                Some(&item.drc),
                None,
                ref_layer,
            );
            let other_constraint = ctx.engine.eval_rules(
                DrcConstraintType::BridgedMask,
                Some(&other.drc),
                None,
                target_layer,
            );

            let item_ignored = item_constraint.severity() == Severity::Ignore;
            let other_ignored = other_constraint.severity() == Severity::Ignore;

            if (is_mask_aperture(&snap, item_id) && item_ignored)
                || (is_mask_aperture(&snap, other_id) && other_ignored)
                || (item_ignored && other_ignored)
            {
                continue;
            }

            let msg = if target_layer == PcbLayerId::FMask {
                "Front solder mask aperture bridges items with different nets"
            } else {
                "Rear solder mask aperture bridges items with different nets"
            };

            if is_mask_aperture(&snap, item_id) {
                if check_mask_aperture(state, item_id, other_id, ref_layer, other_net).is_some()
                {
                    state.pending.push((item_id, other_id, other_net, pos, target_layer));
                }
            } else if is_mask_aperture(&snap, other_id) {
                if check_mask_aperture(state, other_id, item_id, ref_layer, item_net).is_some()
                {
                    state.pending.push((other_id, item_id, item_net, pos, target_layer));
                }
            } else if check_item_mask(&snap, other_id, item_net) {
                report_bridge(r, msg, &[item_id, other_id], pos, target_layer);
            }
        }
    }
}

/// `testMaskItemAgainstZones`.
fn test_mask_item_against_zones(
    state: &mut MaskState,
    _ctx: &mut DrcTestContext,
    item_id: usize,
    mask_layer: PcbLayerId,
    target_layer: PcbLayerId,
) {
    let r = state.r;
    let snap = r.snap.clone();
    let item = &snap.items[item_id];

    for &zone_item in &snap.drc_copper_zones {
        let Some(zone_idx) = snap.items[zone_item].zone_idx else { continue };
        let zone = &snap.zones[zone_idx];

        if !zone.layer_set.test(target_layer) {
            continue;
        }

        let zone_net = zone.net_code;
        if item.is_connected && zone_net == item.net_code && zone_net > 0 {
            continue;
        }

        let clearance =
            snap.solder_mask_to_copper_clearance + mask_expansion(&snap, item_id, target_layer);

        let mut inflated = item.bbox;
        inflated.inflate(clearance);
        if !inflated.intersects(&zone.bbox) {
            continue;
        }

        // Same polygon as `zone.fills[target_layer]`, triangulated once and
        // indexed (perf only; see `ClearanceRun::indexed_fill`): the same
        // answer as `collide_shapes_with_polyset( item_shapes, fill, … )`.
        let Some(fill) = r.indexed_fill(zone_idx, target_layer) else { continue };
        let item_shapes = item.shape(mask_layer);

        if let Some((_actual, pos)) = fill.collide_shapes(item_shapes, clearance) {
            let msg = if mask_layer == PcbLayerId::FMask {
                "Front solder mask aperture bridges items with different nets"
            } else {
                "Rear solder mask aperture bridges items with different nets"
            };

            if is_mask_aperture(&snap, item_id) && zone_net >= 0 {
                if let Some(colliding) =
                    check_mask_aperture(state, item_id, zone_item, target_layer, zone_net)
                {
                    report_bridge(r, msg, &[item_id, colliding, zone_item], pos, target_layer);
                }
            } else {
                report_bridge(r, msg, &[item_id, zone_item], pos, target_layer);
            }
        }
    }
}

fn report_bridge(
    r: &ClearanceRun,
    msg: &str,
    item_ids: &[usize],
    pos: Vector2I,
    layer: PcbLayerId,
) {
    let mut violation = DrcViolation::create(DrcCode::SoldermaskBridge);
    violation.error_message = msg.to_string();
    violation.ids = item_ids.iter().map(|&id| r.snap.items[id].uuid.clone()).collect();
    violation.set_violating_rule(BRIDGE_RULE_NAME);
    r.state.borrow_mut().report_violation(violation, pos, layer, Severity::Undefined);
}

/// `testMaskBridges`.
fn test_mask_bridges(state: &mut MaskState, ctx: &mut DrcTestContext) {
    let snap = state.r.snap.clone();

    let test_ids: Vec<usize> = snap
        .items
        .iter()
        .filter(|i| {
            i.kind != KicadT::Zone
                && (i.layer_set.test(PcbLayerId::FMask)
                    || i.layer_set.test(PcbLayerId::BMask)
                    || i.layer_set.test(PcbLayerId::FCu)
                    || i.layer_set.test(PcbLayerId::BCu))
        })
        .map(|i| i.id)
        .collect();

    for item_id in test_ids {
        if state.r.limit_exceeded(DrcCode::SoldermaskBridge) {
            return;
        }

        let item = &snap.items[item_id];

        if item.layer_set.test(PcbLayerId::FMask) && !is_npth_no_copper(&snap, item_id) {
            test_item_against_items(state, ctx, item_id, PcbLayerId::FMask, PcbLayerId::FMask);
            test_mask_item_against_zones(state, ctx, item_id, PcbLayerId::FMask, PcbLayerId::FCu);
        } else if item.layer_set.test(PcbLayerId::FCu) {
            test_item_against_items(state, ctx, item_id, PcbLayerId::FCu, PcbLayerId::FMask);
        }

        if item.layer_set.test(PcbLayerId::BMask) && !is_npth_no_copper(&snap, item_id) {
            test_item_against_items(state, ctx, item_id, PcbLayerId::BMask, PcbLayerId::BMask);
            test_mask_item_against_zones(state, ctx, item_id, PcbLayerId::BMask, PcbLayerId::BCu);
        } else if item.layer_set.test(PcbLayerId::BCu) {
            test_item_against_items(state, ctx, item_id, PcbLayerId::BCu, PcbLayerId::BMask);
        }
    }
}

/// Deferred mask-aperture violation processing.
fn process_pending_collisions(state: &mut MaskState, _ctx: &mut DrcTestContext) {
    let r = state.r;
    let snap = r.snap.clone();
    let mut reported: HashSet<(usize, usize, usize)> = HashSet::new();

    let pending = std::mem::take(&mut state.pending);

    for (aperture, colliding_item, colliding_net, pos, layer) in pending {
        if r.limit_exceeded(DrcCode::SoldermaskBridge) {
            break;
        }

        let mask_layer =
            if layer_is_front(layer) { PcbLayerId::FMask } else { PcbLayerId::BMask };
        let key = (aperture, mask_layer);

        let items_in_aperture =
            state.aperture_net_map_all.get(&key).cloned().unwrap_or_default();

        let msg = if layer == PcbLayerId::FMask {
            "Front solder mask aperture bridges items with different nets"
        } else {
            "Rear solder mask aperture bridges items with different nets"
        };

        let mut reported_any_track = false;

        for (first_item, first_net) in items_in_aperture {
            if first_net == colliding_net {
                continue;
            }
            if first_net <= 0 {
                continue;
            }

            if !reported.insert((aperture, first_item, colliding_item)) {
                continue;
            }
            reported.insert((aperture, colliding_item, first_item));

            let first_is_track =
                matches!(snap.items[first_item].kind, KicadT::Trace | KicadT::Arc);

            if first_is_track {
                if r.report_all_track_errors() || !reported_any_track {
                    report_bridge(r, msg, &[aperture, first_item, colliding_item], pos, layer);
                    reported_any_track = true;
                }
            } else {
                report_bridge(r, msg, &[aperture, first_item, colliding_item], pos, layer);
            }
        }
    }
}
