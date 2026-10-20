//! Port of `drc_test_provider_sliver_checker.cpp`.
//!
//! Copper sliver detection: accumulates each copper layer's poly (items +
//! zone fills), simplifies it, and scans the outline vertices for acute
//! spikes. Errors generated: `DRCE_COPPER_SLIVER`.
//!
//! NOTE(rayon): the per-layer poly accumulation runs sequentially.
//!
//! NOTE(kicad parity): item polygonization approximates KiCad's
//! `TransformShapeToPolygon( ..., ERROR_INSIDE )` with fixed-count round
//! hulls; tolerance constants come from `ADVANCED_CFG` defaults
//! (`m_SliverWidthTolerance` = 0.08 mm, `m_SliverAngleTolerance` = 20°,
//! `m_SliverMinimumLength` = 0.0008 mm).

use std::cell::RefCell;
use std::rc::Rc;

use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::layer_ids::PcbLayerId;

use crate::board_adapter::{
    append_shape_outlines, BoardSnapshot, RunState, SLIVER_ANGLE_TOLERANCE,
    SLIVER_MINIMUM_LENGTH, SLIVER_WIDTH_TOLERANCE,
};
use crate::drc_item::DrcCode;
use crate::item::KicadT;
use crate::test_provider::{DrcTestContext, DrcTestProvider};

use super::clearance_common::ClearanceRun;

/// `DRC_TEST_PROVIDER_SLIVER_CHECKER`.
pub struct SliverCheckerProvider {
    run: ClearanceRun,
}

impl SliverCheckerProvider {
    pub fn new(snap: Rc<BoardSnapshot>, state: Rc<RefCell<RunState>>) -> Self {
        SliverCheckerProvider { run: ClearanceRun::new(snap, state) }
    }
}

impl DrcTestProvider for SliverCheckerProvider {
    fn name(&self) -> &str {
        "sliver checker"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        let r = &self.run;
        let snap = r.snap.clone();
        let start = r.state.borrow().violations.len();

        if r.limit_exceeded(DrcCode::CopperSliver) {
            return true; // continue with other tests
        }

        let squared_width = SLIVER_WIDTH_TOLERANCE * SLIVER_WIDTH_TOLERANCE;
        let cosangle_tol = 2.0 * SLIVER_ANGLE_TOLERANCE.to_radians().cos();
        let min_len = SLIVER_MINIMUM_LENGTH;

        let copper_layers: Vec<PcbLayerId> = snap.board_copper_layers.iter().collect();

        for layer in copper_layers {
            if r.limit_exceeded(DrcCode::CopperSliver) {
                continue;
            }

            // Build the layer poly.
            let mut poly = ShapePolySet::new();

            for item in &snap.items {
                if !item.layer_set.test(layer) {
                    continue;
                }

                if item.kind == KicadT::Zone {
                    let Some(zone) = snap.zone_of(item.id) else { continue };
                    if zone.is_rule_area {
                        continue;
                    }
                    if let Some(fill) = zone.fills.get(&layer) {
                        poly.append_set(fill);
                    }
                } else {
                    // Pads/vias contribute their flashed copper only.
                    if matches!(item.kind, KicadT::Pad | KicadT::Via) && !item.flash_layer(layer)
                    {
                        continue;
                    }
                    // `TransformShapeToPolygon` appends; the `Simplify()`
                    // below unions the layer once (not item by item).
                    for s in item.shape(layer).iter() {
                        append_shape_outlines(&mut poly, s, 0);
                    }
                }
            }

            poly.simplify();

            for jj in 0..poly.outline_count() {
                let pts: Vec<Vector2I> = poly.outline(jj).cpoints().to_vec();
                let pt_count = pts.len() as i64;

                if pt_count <= 5 {
                    continue;
                }

                let area = |p: Vector2I, q: Vector2I, r_: Vector2I| -> i64 {
                    (q.y as i64 - p.y as i64) * (r_.x as i64 - q.x as i64)
                        - (q.x as i64 - p.x as i64) * (r_.y as i64 - q.y as i64)
                };

                let is_locally_inside = |a: i64, b: i64| -> bool {
                    let prev = ((pt_count + a - 1) % pt_count) as usize;
                    let next = ((a + 1) % pt_count) as usize;
                    let a = a as usize;
                    let b = b as usize;

                    if area(pts[prev], pts[a], pts[next]) < 0 {
                        area(pts[a], pts[b], pts[next]) >= 0
                            && area(pts[a], pts[prev], pts[b]) >= 0
                    } else {
                        area(pts[a], pts[b], pts[prev]) < 0
                            || area(pts[a], pts[next], pts[b]) < 0
                    }
                };

                let mut kk: i64 = 0;
                while kk < pt_count {
                    let prior_index = (pt_count + kk - 1) % pt_count;
                    let mut next_index = (kk + 1) % pt_count;
                    let mut pt = pts[kk as usize];
                    let pt_prior = pts[prior_index as usize];
                    let mut v_prior = pt_prior - pt;
                    let mut forward_offset: i64 = 1;

                    let mut offset: i64 = 1;

                    while v_prior.x.abs() < min_len
                        && v_prior.y.abs() < min_len
                        && offset < pt_count
                    {
                        pt = pts[((kk + offset) % pt_count) as usize];
                        offset += 1;
                        v_prior = pt_prior - pt;
                    }

                    if offset >= pt_count {
                        break;
                    }

                    let mut pt_after = pts[next_index as usize];
                    let mut v_after = pt_after - pt;

                    while v_after.x.abs() < min_len
                        && v_after.y.abs() < min_len
                        && forward_offset < pt_count
                    {
                        next_index = (kk + forward_offset) % pt_count;
                        forward_offset += 1;
                        pt_after = pts[next_index as usize];
                        v_after = pt_after - pt;
                    }

                    if offset >= pt_count {
                        break;
                    }

                    // Negative dot product: angle > 90°.
                    let dot = v_prior.x as i64 * v_after.x as i64
                        + v_prior.y as i64 * v_after.y as i64;
                    if dot <= 0 {
                        kk += offset;
                        continue;
                    }

                    if !is_locally_inside(prior_index, next_index) {
                        kk += offset;
                        continue;
                    }

                    let v_included = pt_after - pt_prior;
                    let arm1 = (v_prior.x as i64 * v_prior.x as i64
                        + v_prior.y as i64 * v_prior.y as i64) as f64;
                    let arm2 = (v_after.x as i64 * v_after.x as i64
                        + v_after.y as i64 * v_after.y as i64) as f64;
                    let opp = (v_included.x as i64 * v_included.x as i64
                        + v_included.y as i64 * v_included.y as i64) as f64;

                    let cos_ang = ((opp - arm1 - arm2) / (arm1.sqrt() * arm2.sqrt())).abs();

                    if cos_ang > cosangle_tol
                        && 2.0 - cos_ang > f32::EPSILON as f64
                        && opp > squared_width as f64
                    {
                        let detail = format!("({})", snap.layer_name(layer));
                        r.report(
                            DrcCode::CopperSliver,
                            Some(detail),
                            None,
                            &[],
                            None,
                            pt,
                            layer,
                        );
                    }

                    kk += offset;
                }
            }
        }

        r.flush_into(ctx, start);
        true
    }
}
