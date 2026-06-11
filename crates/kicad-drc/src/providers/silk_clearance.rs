//! Port of `drc_test_provider_silk_clearance.cpp`.
//!
//! Silkscreen clearance: silk-to-silk / silk-to-mask / silk-to-(edge, copper,
//! courtyard, fab, …) clearance. Emits `DRCE_SILK_CLEARANCE` (default) and
//! `DRCE_SILK_MASK_CLEARANCE` (mask layers).
//!
//! The C++ builds two `DRC_RTREE`s (silk features, target features), then walks
//! 18 layer pairs (9 front, 9 back) doing a broad-phase `QueryCollidingPairs`
//! and a narrow-phase `SHAPE::Collide`. The rtree broad-phase and effective-
//! shape decomposition belong to the host (`board_adapter`); this provider
//! ports the **per-candidate-pair decision logic** exactly: the `EvalRules`
//! resolution, the `minClearance` derivation (including the mask `max(.,0)`
//! clamp and the missing-rule skip), the same-layer UUID ordering, the
//! `Collide` width comparison, and the message / item assembly. The host feeds
//! candidate pairs already narrowed by the broad phase plus the effective
//! shapes to collide. See COVERAGE.md.

use kicad_math::shape_collisions::{collide_shapes, OwnedShape};
use kicad_math::vector2d::Vector2I;
use kicad_pcb::layer_ids::PcbLayerId;

use crate::drc_item::{DrcCode, DrcItem as DrcViolation};
use crate::drc_rule::DrcConstraintType;
use crate::item::DrcItem;
use crate::test_provider::{DrcTestContext, DrcTestProvider};

use super::{format_msg_distance, severity_is_ignore};

/// One silk-clearance candidate pair produced by the host broad phase.
///
/// `ref_item` is the *target* item (the rtree the query is run against),
/// `test_item` is the *silk* item. `layer` is the pair's `.second` layer (the
/// silk/target layer used for `EvalRules`, the mask-detection and the marker).
/// `same_layer` is true for the silk-vs-silk pairs (`.first == .second`), which
/// get the deterministic UUID swap.
pub struct SilkCandidate {
    pub ref_item: DrcItem,
    pub ref_uuid: String,
    pub ref_shape: OwnedShape,
    pub test_item: DrcItem,
    pub test_uuid: String,
    pub test_shape: OwnedShape,
    pub layer: PcbLayerId,
    pub same_layer: bool,
}

/// `DRC_TEST_PROVIDER_SILK_CLEARANCE`.
pub struct SilkClearanceProvider {
    candidates: Vec<SilkCandidate>,
    /// `m_SolderMaskMinWidth <= 0` → individual mask items are checked (clamp
    /// the mask-layer min clearance up to 0).
    check_individual_mask_items: bool,
}

impl SilkClearanceProvider {
    pub fn new(candidates: Vec<SilkCandidate>, check_individual_mask_items: bool) -> Self {
        SilkClearanceProvider { candidates, check_individual_mask_items }
    }
}

fn is_mask_layer(layer: PcbLayerId) -> bool {
    matches!(layer, PcbLayerId::FMask | PcbLayerId::BMask)
}

impl DrcTestProvider for SilkClearanceProvider {
    fn name(&self) -> &str {
        "silk_clearance"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        for cand in &self.candidates {
            self.check_pair(ctx, cand);
        }
        true
    }
}

impl SilkClearanceProvider {
    fn check_pair(&self, ctx: &mut DrcTestContext, cand: &SilkCandidate) {
        let mut error_code = DrcCode::SilkClearance;

        let constraint = ctx.engine.eval_rules(
            DrcConstraintType::SilkClearance,
            Some(&cand.ref_item),
            Some(&cand.test_item),
            cand.layer,
        );

        let mut min_clearance = -1;

        if !constraint.is_null() && !severity_is_ignore(constraint.severity()) {
            min_clearance = constraint.value().min();
        }

        if is_mask_layer(cand.layer) {
            if self.check_individual_mask_items {
                min_clearance = min_clearance.max(0);
            }
            error_code = DrcCode::SilkMaskClearance;
        }

        if min_clearance < 0 {
            return;
        }

        // Same-layer pairs: order ref/test by UUID for deterministic markers.
        let (ref_uuid, test_uuid, ref_shape, test_shape) =
            if cand.same_layer && cand.ref_uuid > cand.test_uuid {
                (&cand.test_uuid, &cand.ref_uuid, &cand.test_shape, &cand.ref_shape)
            } else {
                (&cand.ref_uuid, &cand.test_uuid, &cand.ref_shape, &cand.test_shape)
            };

        let mut actual = 0;
        let mut pos = Vector2I::default();

        let collides = collide_shapes(
            &ref_shape.as_shape_ref(),
            &test_shape.as_shape_ref(),
            min_clearance,
            Some(&mut actual),
            Some(&mut pos),
            None,
        );

        if !collides {
            return;
        }

        let mut drc = DrcViolation::create(error_code);

        if min_clearance > 0 {
            drc.error_message = format_msg_distance(
                "({} clearance {}; actual {})",
                &constraint.name(),
                min_clearance,
                actual,
            );
        }

        drc.set_items(vec![ref_uuid.clone(), test_uuid.clone()]);
        super::set_violating_rule(&mut drc, &constraint);
        ctx.report_violation(drc);
    }
}
