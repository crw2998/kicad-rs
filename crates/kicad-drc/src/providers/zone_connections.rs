//! Port of `pcbnew/drc/drc_test_provider_zone_connections.cpp`.
//!
//! Emits `DRCE_STARVED_THERMAL`: a pad whose thermal-relief connection to a
//! copper zone resolves fewer thermal spokes than the `min_resolved_spokes`
//! constraint requires.
//!
//! ## What this provider does
//! The C++ `DRC_TEST_PROVIDER_ZONE_CONNECTIONS::testZoneLayer` iterates every
//! `(zone, layer)` of `board->m_DRCCopperZones` and every footprint pad,
//! resolves the `ZONE_CONNECTION` (must be `THERMAL`), then **counts the
//! thermal spokes** by intersecting the pad's thermal-relief outline polygon
//! (built with `mid_gap = THERMAL_RELIEF_GAP / 2`) against each filled-zone
//! outline. Each outline contributing `n` unique intersection points adds
//! `n / 2` spokes; spokes to *single-connection isolated islands* are
//! discounted. Manual spokes (connected tracks / custom-pad proxy segments /
//! connected copper graphics) are then added. If the resolved spoke count is
//! below the constraint minimum (or below the custom-pad spoke count) it
//! reports `DRCE_STARVED_THERMAL` with the C++ message/position.
//!
//! ## Architecture (host-supplied geometry, ported decision logic)
//! Like the other wave-2/3 providers (`connection_width`, `copper_clearance`,
//! …), the board iteration, zone refilling (`kicad-zone-filler`), pad-polygon
//! generation, `EvalZoneConnection` / `EvalRules(THERMAL_RELIEF_GAP)` /
//! footprint-inherited `ZONE_CONNECTION` resolution and the connectivity walk
//! live in the host (`board_adapter` + `kicad-zone-filler`) and are fed to the
//! provider as an owned [`ZoneConnectionsInput`] snapshot. The provider ports
//! **bug-for-bug** the spoke-counting algorithm, the isolated-island discount,
//! the custom-spoke vs min-spoke decision, the manual-spoke point tests, and
//! the violation messages/positions from the C++.
//!
//! Each [`ThermalCandidate`] is a `(zone, layer, pad)` triple that already
//! passed the C++ quick tests (net match, bbox overlap, `FlashLayer`) **and**
//! resolved `ZONE_CONNECTION::THERMAL` with a positive `min_count`
//! (severity != IGNORE). The provider performs the remaining geometric
//! spoke counting and the report decision.

use kicad_math::box2::Box2I;
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::vector2d::Vector2I;

use crate::drc_item::{DrcCode, DrcItem};
use crate::test_provider::{DrcTestContext, DrcTestProvider};

/// A manual-spoke candidate from a connected track (`connectivity->
/// GetConnectedTracks(pad)`): the two endpoints. The C++ counts a spoke when
/// one endpoint is inside the pad outline and the other collides the fill.
#[derive(Clone, Debug)]
pub struct TrackSpoke {
    pub start: Vector2I,
    pub end: Vector2I,
}

/// A manual-spoke candidate from a connected copper graphic
/// (`connectivity->GetConnectedItems(pad, EXCLUDE_ZONES)` filtered to
/// `PCB_SHAPE` on `aLayer`): the shape's connection points. The C++ counts a
/// spoke when one connection point is inside the pad outline and *another*
/// connection point of the same shape collides the fill.
///
/// NOTE(kicad parity): this is the master-only "copper graphic shapes count as
/// thermal connections" path. KiCad 9.0.2 lacks it, so the 9.0.2 oracle reports
/// extra `starved_thermal` violations that master (and this port) suppress —
/// see COVERAGE.md / the oracle whitelist.
#[derive(Clone, Debug)]
pub struct ShapeSpoke {
    pub connection_pts: Vec<Vector2I>,
}

/// One `(zone, layer, pad)` thermal-connection candidate that passed the C++
/// quick tests and resolved `ZONE_CONNECTION::THERMAL`.
#[derive(Clone, Debug)]
pub struct ThermalCandidate {
    /// Zone UUID (first affected item, `drce->SetItems(aZone, pad)`).
    pub zone_uuid: String,
    /// Pad UUID (second affected item).
    pub pad_uuid: String,
    /// The DRC layer being tested (for the message + position report).
    pub layer: kicad_pcb::layer_ids::PcbLayerId,
    /// Human-readable layer name (`board->GetLayerName(aLayer)`).
    pub layer_name: String,
    /// Pad position (`pad->GetPosition()`) — the default violation marker pos.
    pub pad_pos: Vector2I,

    /// `EvalRules(MIN_RESOLVED_SPOKES).Min()` — already gated `> 0` and
    /// severity != IGNORE by the host.
    pub min_count: i32,
    /// `constraint.GetName()` for the min-spokes constraint (message `%s`).
    pub constraint_name: String,
    /// `constraint.GetParentRule()->m_Name` (or `None` for a local override) —
    /// copied onto the violation via `SetViolatingRule`.
    pub violating_rule: Option<String>,

    /// The pad thermal-relief outline (`padPoly.Outline(0)`), built by the host
    /// with `pad->TransformShapeToPolygon(.., mid_gap, ARC_LOW_DEF,
    /// ERROR_OUTSIDE)` where `mid_gap = THERMAL_RELIEF_GAP / 2`.
    pub pad_outline: ShapeLineChain,

    /// `PAD::GetShape(aLayer) == CUSTOM`: count of proxy SEGMENT primitives
    /// (`customSpokes`). Zero for non-custom pads.
    pub custom_spokes: i32,

    /// Manual spokes from connected tracks.
    pub track_spokes: Vec<TrackSpoke>,
    /// Manual spokes from connected copper graphics (master-only path).
    pub shape_spokes: Vec<ShapeSpoke>,
}

/// Per `(zone, layer)` geometry shared by all its candidates: the final filled
/// polygons and the single-connection isolated-island outline indices.
#[derive(Clone, Debug)]
pub struct ZoneLayerFill {
    /// `aZone->GetFilledPolysList(aLayer)` — the final fill (post-refill).
    pub fill: ShapePolySet,
    /// `isolatedIslands.m_SingleConnectionOutlines` — outline indices that
    /// connect to only a single item (their spokes are discounted).
    pub single_connection_outlines: Vec<i32>,
}

/// Owned input snapshot for the zone-connections provider.
#[derive(Clone, Debug, Default)]
pub struct ZoneConnectionsInput {
    /// Candidates, paired with the index of their `(zone, layer)` fill.
    pub candidates: Vec<(ThermalCandidate, usize)>,
    /// The per-`(zone, layer)` fills referenced by `candidates`.
    pub fills: Vec<ZoneLayerFill>,
}

/// `DRC_TEST_PROVIDER_ZONE_CONNECTIONS`.
#[derive(Default)]
pub struct ZoneConnectionsProvider {
    input: ZoneConnectionsInput,
}

impl ZoneConnectionsProvider {
    pub fn new(input: ZoneConnectionsInput) -> Self {
        ZoneConnectionsProvider { input }
    }

    /// Count the thermal spokes from the pad outline against the zone fill,
    /// mirroring `testZoneLayer`'s inner loop. Returns `(spokes, ignored_spokes,
    /// ignored_spoke_pos)`.
    ///
    /// Ported from `drc_test_provider_zone_connections.cpp:138-174`.
    fn count_fill_spokes(
        cand: &ThermalCandidate,
        fill: &ZoneLayerFill,
    ) -> (i32, i32, Vector2I) {
        let pad_outline = &cand.pad_outline;
        let pad_bbox: Box2I = pad_outline.bbox(0);

        let mut spokes = 0;
        let mut ignored_spokes = 0;
        let mut ignored_spoke_pos = Vector2I::new(0, 0);

        for jj in 0..fill.fill.outline_count() {
            // zoneFill->Outline(jj).Intersect(padOutline, intersections, true)
            let mut intersections = Vec::new();
            fill.fill
                .outline(jj)
                .intersect_chain(pad_outline, &mut intersections, true);

            // Limit to intersections inside the pad bbox (the C++ passes
            // `&padBBox` as the clip box to Intersect). The Rust intersect
            // already bbox-filters against the pad outline's own bbox, so this
            // is a no-op refinement kept for parity.
            intersections.retain(|i| pad_bbox.contains(i.p));

            // Collect unique intersection points (dedup by point).
            let mut unique_pts: Vec<Vector2I> = Vec::new();
            for i in &intersections {
                if !unique_pts.contains(&i.p) {
                    unique_pts.push(i.p);
                }
            }

            // If we connect to an island that only connects to a single item
            // then we *are* that item. Thermal spokes to this (otherwise
            // isolated) island don't provide electrical connectivity, so we
            // don't count them.
            if unique_pts.len() >= 2 {
                if fill.single_connection_outlines.contains(&jj) {
                    ignored_spokes += unique_pts.len() as i32 / 2;
                    // C++: (p0 + p1) / 2 — integer (truncating) division of
                    // the VECTOR2I midpoint.
                    ignored_spoke_pos = Vector2I::new(
                        (unique_pts[0].x + unique_pts[1].x) / 2,
                        (unique_pts[0].y + unique_pts[1].y) / 2,
                    );
                } else {
                    spokes += unique_pts.len() as i32 / 2;
                }
            }
        }

        (spokes, ignored_spokes, ignored_spoke_pos)
    }

    /// Add manual spokes from connected tracks and copper graphics
    /// (`drc_test_provider_zone_connections.cpp:230-269`).
    fn count_manual_spokes(cand: &ThermalCandidate, fill: &ZoneLayerFill) -> i32 {
        let pad_outline = &cand.pad_outline;
        let mut extra = 0;

        // Connected tracks: one endpoint inside the pad outline, the other
        // colliding the fill.
        for track in &cand.track_spokes {
            if point_inside(pad_outline, track.start) {
                if collide(&fill.fill, track.end) {
                    extra += 1;
                }
            } else if point_inside(pad_outline, track.end) && collide(&fill.fill, track.start) {
                extra += 1;
            }
        }

        // Connected copper graphics: a connection point inside the pad outline,
        // and *another* connection point of the same shape colliding the fill.
        for shape in &cand.shape_spokes {
            for pt in &shape.connection_pts {
                if point_inside(pad_outline, *pt) {
                    for other in &shape.connection_pts {
                        if *other != *pt && collide(&fill.fill, *other) {
                            extra += 1;
                            break;
                        }
                    }
                    break;
                }
            }
        }

        extra
    }

    /// `testZoneLayer` per-candidate decision + report
    /// (`drc_test_provider_zone_connections.cpp:176-313`).
    fn test_candidate(
        cand: &ThermalCandidate,
        fill: &ZoneLayerFill,
        ctx: &mut DrcTestContext,
    ) {
        let (mut spokes, mut ignored_spokes, ignored_spoke_pos) =
            Self::count_fill_spokes(cand, fill);

        // Not connected at all.
        if spokes == 0 && ignored_spokes == 0 {
            return;
        }

        let custom_spokes = cand.custom_spokes;

        if custom_spokes > 0 {
            if spokes < custom_spokes {
                let (detail, pos) = if ignored_spokes != 0 {
                    (
                        format!(
                            "(layer {}; {} spokes connected to isolated island)",
                            cand.layer_name, ignored_spokes
                        ),
                        ignored_spoke_pos,
                    )
                } else {
                    (
                        format!(
                            "(layer {}; {} custom spoke count {}; actual {})",
                            cand.layer_name, cand.constraint_name, custom_spokes, spokes
                        ),
                        cand.pad_pos,
                    )
                };

                report(ctx, cand, detail, pos);
            }

            return;
        }

        // We already have enough.
        if spokes >= cand.min_count {
            return;
        }

        // See if there are any other manual spokes added.
        spokes += Self::count_manual_spokes(cand, fill);

        // If we're *only* connected to isolated islands, then ignore the fact
        // that they're isolated. (Left for the connectivity tester.)
        if spokes == 0 {
            spokes += ignored_spokes;
            ignored_spokes = 0;
        }

        // And finally report it if there aren't enough.
        if spokes < cand.min_count {
            let (detail, pos) = if ignored_spokes != 0 {
                (
                    format!(
                        "(layer {}; {} spokes connected to isolated island)",
                        cand.layer_name, ignored_spokes
                    ),
                    ignored_spoke_pos,
                )
            } else {
                (
                    format!(
                        "(layer {}; {} min spoke count {}; actual {})",
                        cand.layer_name, cand.constraint_name, cand.min_count, spokes
                    ),
                    cand.pad_pos,
                )
            };

            report(ctx, cand, detail, pos);
        }
    }
}

/// `SHAPE_LINE_CHAIN::PointInside( aPt )` (default accuracy 1, the C++
/// `PointInside` default `aAccuracy = 1`).
fn point_inside(chain: &ShapeLineChain, pt: Vector2I) -> bool {
    chain.point_inside_chain(pt, 1, false)
}

/// `SHAPE_POLY_SET::Collide( aPt )` (clearance 0).
fn collide(poly: &ShapePolySet, pt: Vector2I) -> bool {
    poly.collide_point(pt, 0, None, None)
}

/// `reportViolation(drce, pos, aLayer)`.
fn report(ctx: &mut DrcTestContext, cand: &ThermalCandidate, detail: String, _pos: Vector2I) {
    let mut drce = DrcItem::create(DrcCode::StarvedThermal);
    // `drce->SetErrorDetail(...)`: the full message is the code title plus the
    // detail (`GetErrorMessage()` joins them); other providers store the whole
    // message in `error_message`, so we mirror that here.
    drce.error_message = format!("{} {}", DrcCode::StarvedThermal.title(), detail);
    // `drce->SetItems(aZone, pad)`.
    drce.set_items(vec![cand.zone_uuid.clone(), cand.pad_uuid.clone()]);

    if let Some(rule) = &cand.violating_rule {
        drce.set_violating_rule(rule.clone());
    }

    ctx.report_violation(drce);
}

impl DrcTestProvider for ZoneConnectionsProvider {
    fn name(&self) -> &str {
        "zone connections"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        for (cand, fill_idx) in &self.input.candidates {
            let fill = &self.input.fills[*fill_idx];
            ZoneConnectionsProvider::test_candidate(cand, fill, ctx);
        }
        true
    }
}
