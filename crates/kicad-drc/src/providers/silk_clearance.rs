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
        // De-duplication, faithful to KiCad 9.0.2's two distinct mechanisms:
        //
        // * silk-to-silk / silk-to-edge (`DRCE_OVERLAPPING_SILK`, `silk_overlap`)
        //   comes from `drc_test_provider_silk_clearance`'s `QueryCollidingPairs`
        //   + `collidingCompounds`: once a *canonical parent-item pair* collides
        //   on any sub-shape pair, the rest are skipped (compound / stroked-text
        //   items decompose into many sub-shapes, but a single sub-shape collision
        //   is one violation). → key `Pair(a, b)`.
        //
        // * silk-to-mask (`silk_over_copper`, "Silkscreen clipped by solder
        //   mask") is NOT produced by the silk-clearance provider in 9.0.2; it
        //   comes from the solder-mask provider, which tests each silk feature
        //   against the *unified whole-board solder-mask polygon* (the union of
        //   every mask aperture). A silk feature is therefore reported clipped at
        //   most ONCE, regardless of how many individual pad/aperture masks it
        //   overlaps. We model that here by de-duplicating the mask path per silk
        //   feature (`cand.ref_uuid`; mask pairs never swap, `same_layer == false`)
        //   rather than per (silk, pad) pair — which would over-report a label
        //   straddling two adjacent pads. → key `SilkItem(ref_uuid)`.
        #[derive(PartialEq, Eq, Hash)]
        enum DedupKey {
            SilkItem(String),
            Pair(String, String),
        }

        let mut seen: std::collections::HashSet<DedupKey> = std::collections::HashSet::new();

        for cand in &self.candidates {
            let key = if is_mask_layer(cand.layer) {
                DedupKey::SilkItem(cand.ref_uuid.clone())
            } else if cand.ref_uuid <= cand.test_uuid {
                DedupKey::Pair(cand.ref_uuid.clone(), cand.test_uuid.clone())
            } else {
                DedupKey::Pair(cand.test_uuid.clone(), cand.ref_uuid.clone())
            };
            if seen.contains(&key) {
                continue;
            }
            if self.check_pair(ctx, cand) {
                seen.insert(key);
            }
        }
        true
    }
}

impl SilkClearanceProvider {
    /// Returns `true` iff a collision was reported (so the broad-phase de-dup
    /// can skip the remaining sub-shape pairs of this item pair).
    fn check_pair(&self, ctx: &mut DrcTestContext, cand: &SilkCandidate) -> bool {
        let mut error_code = DrcCode::SilkClearance;

        let constraint = ctx.engine.eval_rules(
            DrcConstraintType::SilkClearance,
            Some(&cand.ref_item),
            Some(&cand.test_item),
            cand.layer,
        );

        let mut min_clearance = -1;

        // `DRC_CONSTRAINT::IsNull()`: a constraint is non-null iff `EvalRules`
        // matched an applicable rule. In this port `eval_rules` always returns a
        // typed constraint, so "matched" is signalled by a resolved parent rule
        // (`parent_rule.is_some()`); an unmatched silk-clearance constraint
        // (e.g. on a non-silk target layer the silk rule's layer condition
        // excludes) leaves the default value 0 and must be treated as null so
        // it does not fire as a 0-clearance overlap. This is exactly why KiCad
        // reports silk-vs-copper/fab/courtyard only via the F_Mask/B_Mask path.
        if constraint.parent_rule.is_some() && !severity_is_ignore(constraint.severity()) {
            min_clearance = constraint.value().min();
        }

        if is_mask_layer(cand.layer) {
            if self.check_individual_mask_items {
                min_clearance = min_clearance.max(0);
            }
            error_code = DrcCode::SilkMaskClearance;
        }

        if min_clearance < 0 {
            return false;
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
            return false;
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
        true
    }
}
