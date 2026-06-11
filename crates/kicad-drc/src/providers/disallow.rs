//! Port of `drc_test_provider_disallow.cpp`.
//!
//! "Disallow" test: keepout / rule-area disallow constraints plus text on
//! Edge.Cuts. Errors generated: `DRCE_ALLOWED_ITEMS`, `DRCE_TEXT_ON_EDGECUTS`.
//!
//! NOTE(rayon): the C++ precomputes the rule-area ∩ copper-zone cache and the
//! per-item disallow evaluation on the thread pool; this port computes the
//! area cache lazily inside the snapshot's `intersectsArea` implementation and
//! runs the item loop sequentially.
//!
//! Known gaps (see COVERAGE.md): footprint-type disallow (`A.Type ==
//! 'Footprint'` keepouts need courtyard caches), and dimension/table/barcode
//! items are not snapshotted, so they can't trip `DRCE_TEXT_ON_EDGECUTS`.

use std::cell::RefCell;
use std::rc::Rc;

use kicad_math::vector2d::Vector2I;
use kicad_pcb::layer_ids::PcbLayerId;

use crate::board_adapter::{collide_shapes_with_polyset, BoardSnapshot, DrcRtree, RunState};
use crate::drc_item::DrcCode;
use crate::drc_rule::{DrcConstraint, DrcConstraintType, Severity};
use crate::item::KicadT;
use crate::test_provider::{DrcTestContext, DrcTestProvider};

use super::clearance_common::ClearanceRun;

/// `DRC_TEST_PROVIDER_DISALLOW`.
pub struct DisallowProvider {
    run: ClearanceRun,
}

impl DisallowProvider {
    pub fn new(snap: Rc<BoardSnapshot>, state: Rc<RefCell<RunState>>) -> Self {
        DisallowProvider { run: ClearanceRun::new(snap, state) }
    }
}

impl DrcTestProvider for DisallowProvider {
    fn name(&self) -> &str {
        "disallow"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        let r = &self.run;
        let snap = r.snap.clone();
        let start = r.state.borrow().violations.len();

        // Anti-track keepouts R-tree (rule areas that disallow tracks).
        let mut anti_track = DrcRtree::default();
        for zone in &snap.zones {
            if zone.is_rule_area && zone.do_not_allow_tracks {
                for layer in zone.layer_set.iter() {
                    anti_track.insert(layer, &zone.bbox, zone.item_id);
                }
            }
        }

        for item in &snap.items {
            let test_text_on_edge = !r.limit_exceeded(DrcCode::TextOnEdgecuts);
            let test_disallow = !r.limit_exceeded(DrcCode::AllowedItems);

            if !test_text_on_edge && !test_disallow {
                break;
            }

            // checkTextOnEdgeCuts: items that plot geometry onto Edge.Cuts.
            if test_text_on_edge
                && matches!(item.kind, KicadT::Field | KicadT::Text | KicadT::TextBox)
                && item.layer == PcbLayerId::EdgeCuts
            {
                r.report(
                    DrcCode::TextOnEdgecuts,
                    None,
                    None,
                    &[item.id],
                    None,
                    item.position,
                    PcbLayerId::EdgeCuts,
                );
            }

            if !test_disallow {
                continue;
            }

            // Rule areas with keepout parameters set are not themselves tested.
            if item.kind == KicadT::Zone {
                if let Some(zone) = snap.zone_of(item.id) {
                    let has_keepouts = zone.is_rule_area
                        && (zone.do_not_allow_tracks
                            || zone.do_not_allow_vias
                            || zone.do_not_allow_pads
                            || zone.do_not_allow_zone_fills
                            || zone.do_not_allow_footprints);
                    if has_keepouts {
                        continue;
                    }
                }
            }

            let is_track_or_arc = matches!(item.kind, KicadT::Trace | KicadT::Arc);

            // Tracks/arcs against anti-track keepouts: collide every crossing
            // (not just one per rule match).
            if is_track_or_arc {
                let layer = item.layer;
                let candidates =
                    anti_track.query(layer, &item.bbox, snap.drc_max_physical_clearance);
                for zone_item_id in candidates {
                    let Some(zone_idx) = snap.items[zone_item_id].zone_idx else { continue };
                    let zone = &snap.zones[zone_idx];

                    let shapes = item.shape(layer);
                    if let Some((_actual, pos)) =
                        collide_shapes_with_polyset(shapes, &zone.outline, 0)
                    {
                        r.report(
                            DrcCode::AllowedItems,
                            None,
                            None,
                            &[item.id],
                            None,
                            pos,
                            item.layer_set.extract_layer(),
                        );
                    }
                }
            }

            let report_disallow = |constraint: &DrcConstraint, hole_proxy: bool| {
                let Some(rule_index) = constraint.parent_rule else { return };
                let rule = &ctx.engine.rules()[rule_index];

                // Tracks/arcs against implicit keepout rules were already
                // reported above (per crossing).
                if is_track_or_arc && rule.is_implicit() {
                    return;
                }

                let layer = item.layer_set.extract_layer();
                let mut pos = item.position;

                // Snap the marker to where the item crosses the keepout
                // outline for implicit (keepout-zone) rules.
                if rule.is_implicit() && !rule.implicit_item_id.is_empty() {
                    if let Some(&keepout_item) = snap.item_by_uuid.get(&rule.implicit_item_id) {
                        if let Some(zone) = snap.zone_of(keepout_item) {
                            let shapes: Vec<_> = if hole_proxy {
                                item.hole
                                    .clone()
                                    .map(|h| {
                                        vec![kicad_math::shape_collisions::OwnedShape::Segment(h)]
                                    })
                                    .unwrap_or_default()
                            } else {
                                item.shape(layer).as_ref().clone()
                            };
                            if let Some((_a, p)) =
                                collide_shapes_with_polyset(&shapes, &zone.outline, 0)
                            {
                                pos = p;
                            }
                        }
                    }
                }

                let detail = format!("({})", constraint.name());
                r.report(
                    DrcCode::AllowedItems,
                    Some(detail),
                    None,
                    &[item.id],
                    Some(constraint),
                    pos,
                    layer,
                );
            };

            let constraint = ctx.engine.eval_rules(
                DrcConstraintType::Disallow,
                Some(&item.drc),
                None,
                PcbLayerId::UndefinedLayer,
            );

            if constraint.disallow_flags != 0 && constraint.severity() != Severity::Ignore {
                report_disallow(&constraint, false);
            }

            // HOLE_PROXY pass for items with holes.
            if item.has_hole {
                let mut hole_drc = item.drc.clone();
                hole_drc.is_hole_proxy = true;

                let constraint = ctx.engine.eval_rules(
                    DrcConstraintType::Disallow,
                    Some(&hole_drc),
                    None,
                    PcbLayerId::UndefinedLayer,
                );

                if constraint.disallow_flags != 0 && constraint.severity() != Severity::Ignore {
                    report_disallow(&constraint, true);
                }
            }
        }

        let _ = Vector2I::default();
        r.flush_into(ctx, start);
        true
    }
}
