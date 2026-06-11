//! Port of `drc_test_provider_hole_to_hole.cpp`.
//!
//! Drilled hole-to-hole clearance: pad and via holes against their mechanical
//! clearances. Errors generated: `DRCE_DRILLED_HOLES_TOO_CLOSE`,
//! `DRCE_DRILLED_HOLES_COLOCATED`.
//!
//! NOTE(rayon): single-threaded port of the (already sequential) C++ loops.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use kicad_math::shape_segment::ShapeSegment;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pcb_track::ViaType;

use crate::board_adapter::{worst_constraint_min, BoardSnapshot, DrcRtree, RunState};
use crate::drc_item::DrcCode;
use crate::drc_rule::{DrcConstraintType, Severity};
use crate::item::KicadT;
use crate::test_provider::{DrcTestContext, DrcTestProvider};

use super::clearance_common::ClearanceRun;
use super::format_msg_distance;

/// `DRC_TEST_PROVIDER_HOLE_TO_HOLE`.
pub struct HoleToHoleProvider {
    run: ClearanceRun,
}

impl HoleToHoleProvider {
    pub fn new(snap: Rc<BoardSnapshot>, state: Rc<RefCell<RunState>>) -> Self {
        HoleToHoleProvider { run: ClearanceRun::new(snap, state) }
    }
}

/// `getHoleShape`: vias use the drill segment, pads the slot-aware hole.
fn hole_shape(snap: &BoardSnapshot, id: usize) -> ShapeSegment {
    let item = &snap.items[id];
    match item.kind {
        KicadT::Via | KicadT::Pad => item
            .hole
            .clone()
            .unwrap_or_else(|| ShapeSegment::new(item.position, item.position, 0)),
        _ => ShapeSegment::new(
            kicad_math::vector2d::Vector2I::new(0, 0),
            kicad_math::vector2d::Vector2I::new(0, 0),
            0,
        ),
    }
}

impl DrcTestProvider for HoleToHoleProvider {
    fn name(&self) -> &str {
        "hole_to_hole_clearance"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        let r = &self.run;
        let snap = r.snap.clone();
        let start = r.state.borrow().violations.len();

        if r.limit_exceeded(DrcCode::DrilledHolesTooClose)
            && r.limit_exceeded(DrcCode::DrilledHolesColocated)
        {
            return true; // continue with other tests
        }

        let Some(largest) =
            worst_constraint_min(ctx.engine, DrcConstraintType::HoleToHole, false)
        else {
            return true; // no hole-to-hole constraints: skip check
        };

        // Build the hole tree (everything inserted on Edge_Cuts as a
        // layer-agnostic bucket, like the C++).
        let mut hole_tree = DrcRtree::default();

        for item in &snap.items {
            match item.kind {
                KicadT::Pad if item.has_hole => {
                    hole_tree.insert(PcbLayerId::EdgeCuts, &item.bbox, item.id);
                }
                KicadT::Via => {
                    // Blind/buried/micro vias are drilled prior to lamination;
                    // they are indexed too.
                    hole_tree.insert(PcbLayerId::EdgeCuts, &item.bbox, item.id);
                }
                _ => {}
            }
        }

        let mut checked_pairs: HashSet<(usize, usize)> = HashSet::new();

        // Pass 1: vias.
        let via_ids: Vec<usize> =
            snap.items.iter().filter(|i| i.kind == KicadT::Via).map(|i| i.id).collect();

        for via_id in via_ids {
            let via = &snap.items[via_id];
            let via_meta = via.via.as_ref().expect("via item");

            // Only mechanically drilled (non-laser) holes.
            if via_meta.via_type == ViaType::Microvia {
                continue;
            }

            let hole = hole_shape(&snap, via_id);
            let candidates = hole_tree.query(PcbLayerId::EdgeCuts, &snap.items[via_id].bbox, largest);

            for other_id in candidates {
                if other_id == via_id {
                    continue;
                }
                let key = (via_id.min(other_id), via_id.max(other_id));
                if !checked_pairs.insert(key) {
                    continue;
                }
                test_hole_against_hole(r, ctx, via_id, &hole, other_id);
            }
        }

        // Pass 2: pads (same checkedPairs across both passes).
        for fp in &snap.footprints {
            for &pad_id in &fp.pad_items {
                let pad = &snap.items[pad_id];
                if !pad.has_hole {
                    continue;
                }

                let hole = hole_shape(&snap, pad_id);
                let candidates = hole_tree.query(PcbLayerId::EdgeCuts, &snap.items[pad_id].bbox, largest);

                for other_id in candidates {
                    if other_id == pad_id {
                        continue;
                    }
                    let key = (pad_id.min(other_id), pad_id.max(other_id));
                    if !checked_pairs.insert(key) {
                        continue;
                    }
                    test_hole_against_hole(r, ctx, pad_id, &hole, other_id);
                }
            }
        }

        r.flush_into(ctx, start);
        true
    }
}

/// `testHoleAgainstHole`.
fn test_hole_against_hole(
    r: &ClearanceRun,
    ctx: &mut DrcTestContext,
    item_id: usize,
    hole: &ShapeSegment,
    other_id: usize,
) {
    let snap = &r.snap;
    let report_co_location = !r.limit_exceeded(DrcCode::DrilledHolesColocated);
    let report_hole2hole = !r.limit_exceeded(DrcCode::DrilledHolesTooClose);

    if !report_co_location && !report_hole2hole {
        return;
    }

    let other_hole = hole_shape(snap, other_id);
    let epsilon = snap.drc_epsilon as i64;
    let epsilon_sq = epsilon * epsilon;

    // Blind/buried vias are only an issue if they share copper layers.
    let item = &snap.items[item_id];
    let other = &snap.items[other_id];
    if item.kind == KicadT::Via && other.kind == KicadT::Via {
        let via_hole_layers = item.layer_set & Lset::all_cu();
        if (via_hole_layers & other.layer_set).count() == 0 {
            return;
        }
    }

    let hole_center = hole.get_seg().center();
    let other_center = other_hole.get_seg().center();
    let d = (hole_center.x as i64 - other_center.x as i64,
             hole_center.y as i64 - other_center.y as i64);
    let dist_sq = d.0 * d.0 + d.1 * d.1;

    if dist_sq < epsilon_sq {
        if report_co_location {
            let (a, b) = r.ordered_pair(item_id, other_id);
            r.report(
                DrcCode::DrilledHolesColocated,
                None,
                None,
                &[a, b],
                None,
                hole_center,
                PcbLayerId::UndefinedLayer,
            );
        }
    } else if report_hole2hole {
        // Measure between hole axes, back off the two half-widths.
        let mut actual = hole.get_seg().distance_seg(other_hole.get_seg());
        actual = 0.max(actual - hole.get_width() / 2 - other_hole.get_width() / 2);

        let constraint = ctx.engine.eval_rules(
            DrcConstraintType::HoleToHole,
            Some(&item.drc),
            Some(&other.drc),
            PcbLayerId::UndefinedLayer, // holes pierce all layers
        );
        let min_clearance = 0.max(constraint.value().min() - snap.drc_epsilon);

        if constraint.severity() != Severity::Ignore && min_clearance >= 0 && actual < min_clearance
        {
            let detail = format_msg_distance(
                "({} min {}; actual {})",
                &constraint.name(),
                min_clearance,
                actual,
            );
            let (a, b) = r.ordered_pair(item_id, other_id);
            r.report(
                DrcCode::DrilledHolesTooClose,
                Some(detail),
                None,
                &[a, b],
                Some(&constraint),
                hole_center,
                PcbLayerId::UndefinedLayer,
            );
        }
    }
}
