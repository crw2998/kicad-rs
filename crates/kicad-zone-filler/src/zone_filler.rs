//! Port of `pcbnew/zone_filler.cpp` (`ZONE_FILLER`).
//!
//! Differences from the C++ (all documented in COVERAGE.md):
//! * NOTE(rayon): the C++ runs fill waves on a thread pool. The optional
//!   `parallel` feature (default OFF) parallelizes the engine-free loops that
//!   are provably `Sync`-safe and produce index-ordered output — the O(N²)
//!   `build_fill_dag` dependency scan and the two conditional-flashing passes
//!   (`resolve_conditional_via_flashing` / `resolve_conditional_pad_flashing`).
//!   See `crate::par` for the order-preserving determinism contract.
//!
//!   The per-zone fill *wave* itself (`run_fill_waves` / `fill_single_zone`)
//!   stays a SEQUENTIAL loop over the deterministic DAG. The C++ snapshot
//!   machinery exists precisely to make wave results order-independent, so the
//!   *results* would be identical under parallelism — but the Rust fill path
//!   threads through the shared DRC engine + `BoardSnapshot`, which are `!Sync`
//!   by construction (`Rc`, plus `RefCell` memoization caches —
//!   `intersects_area_cache` / `deflated_outline_cache` — populated during the
//!   fill). Making that graph `Sync` would mean converting ~100 `Rc`/`RefCell`
//!   sites across the parity-locked kicad-drc crate (incl. the pcbexpr VM
//!   context) to `Arc`/`Mutex`. That is not a clean, low-risk win, so the wave
//!   is left sequential by design. The mutations a single fill makes
//!   (`spoke_records` / `pre_knockout_fill_cache` / `need_refill`) are all
//!   keyed by the unique `(zone, layer)` pair and applied after the wave, so a
//!   future `Sync` kicad-drc could parallelize the wave with no further
//!   filler-side refactor.
//! * Progress reporting and the GUI `COMMIT` machinery are not ported.
//! * The `POLY_YSTRIPES_INDEX` spatial accelerators are replaced by direct
//!   polygon containment queries (pure acceleration, same predicate).
//! * `m_debugZoneFiller` (debug dumps to inner layers) is not ported.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use kicad_connectivity::ConnectivityData;
use kicad_core::base_units::PCB_IU_SCALE;
use kicad_drc::board_adapter::BoardSnapshot;
use kicad_drc::drc_rule::{DrcConstraint, DrcConstraintType};
use kicad_drc::engine::DrcEngine;
use kicad_drc::item::DrcItem;
use kicad_math::box2::Box2I;
use kicad_math::convex_hull::build_convex_hull_of_polyset;
use kicad_math::eda_angle::{EdaAngle, ANGLE_0, ANGLE_90};
use kicad_math::seg::Seg;
use kicad_math::shape::Shape;
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_poly_set::{CornerStrategy, ShapePolySet};
use kicad_math::trigo::rotate_point;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::footprint::FootprintGraphicItem;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pad::Pad;
use kicad_pcb::padstack::{CustomShapeZoneMode, PadAttrib, PadShape, UnconnectedLayerMode};
use kicad_pcb::pcb_track::{PcbVia, ZoneLayerOverride};
use kicad_pcb::zone::Zone;
use kicad_pcb::zone_settings::{IslandRemovalMode, ZoneFillMode};
use kicad_pcb::zones::ZoneConnection;

use crate::board_outline::board_polygon_outlines;
use crate::convert_shapes::{
    transform_circle_to_polygon, transform_ring_to_polygon, transform_trapezoid_to_polygon,
    ErrorLoc,
};
use crate::item_transforms as xform;
use crate::smoothed_poly::{
    self, all_zone_ids, build_smoothed_poly, higher_priority, same_net, zone_bounding_box,
    zone_num_corners, zone_ref, ZoneId,
};
use crate::vertex_set::VertexConnector;

/// `ADVANCED_CFG::m_ExtraClearance` default (advanced_config.cpp: 0.0005 mm).
const EXTRA_CLEARANCE_MM: f64 = 0.0005;

/// A record of a thermal spoke considered for a (zone, layer) fill — exposed
/// for the future `zone_connections` DRC provider (spoke counting).
#[derive(Clone, Debug)]
pub struct SpokeRecord {
    /// The pad/via the spoke belongs to (its UUID).
    pub owner_uuid: kicad_core::kiid::Kiid,
    /// The spoke outline (5 points, test point at index 3, closed).
    pub chain: ShapeLineChain,
    /// Whether the spoke passed the connection test and was added to the fill.
    pub inserted: bool,
}

/// Options mirroring the bits of `ADVANCED_CFG` / caller context the C++
/// reads.
#[derive(Clone, Debug)]
pub struct FillOptions {
    /// `ADVANCED_CFG::m_ZoneFillIterativeRefill` (default true on master).
    pub iterative_refill: bool,
}

impl Default for FillOptions {
    fn default() -> Self {
        FillOptions { iterative_refill: true }
    }
}

/// `ZONE_FILLER`.
pub struct ZoneFiller<'a> {
    board: &'a mut Board,
    engine: &'a DrcEngine,
    snapshot: Rc<BoardSnapshot>,

    /// `m_boardOutline` / `m_brdOutlinesValid`.
    board_outline: ShapePolySet,
    brd_outlines_valid: bool,

    /// `m_maxError`.
    max_error: i32,
    /// `m_worstClearance` (`BOARD::GetMaxClearanceValue`).
    worst_clearance: i32,

    options: FillOptions,

    /// `m_preKnockoutFillCache` (issue 21746).
    pre_knockout_fill_cache: HashMap<(usize, PcbLayerId), ShapePolySet>,

    /// Thermal spokes considered per (board zone index, layer).
    spoke_records: HashMap<(usize, PcbLayerId), Vec<SpokeRecord>>,

    /// Pre-computed `CONNECTIVITY_DATA::IsConnectedOnLayer( item, layer,
    /// { track, arc, via, pad } )` results for conditionally-flashed pads and
    /// vias (the C++ queries live connectivity during the fill; the answers
    /// only depend on non-zone connectivity, which doesn't change during the
    /// fill).
    connected_on_layer: HashSet<(String, PcbLayerId)>,
}

/// Convert between the (identical-valued) `ZONE_CONNECTION` enums of
/// kicad-pcb and kicad-drc.
fn zc_to_drc(z: ZoneConnection) -> kicad_drc::drc_rule::ZoneConnection {
    use kicad_drc::drc_rule::ZoneConnection as D;
    match z {
        ZoneConnection::Inherited => D::Inherited,
        ZoneConnection::None => D::None,
        ZoneConnection::Thermal => D::Thermal,
        ZoneConnection::Full => D::Full,
        // THT_THERMAL == 3 in both enums.
        ZoneConnection::ThtThermal => D::ThermalReliefWithNoSpokes,
    }
}

fn zc_from_drc(z: kicad_drc::drc_rule::ZoneConnection) -> ZoneConnection {
    use kicad_drc::drc_rule::ZoneConnection as D;
    match z {
        D::Inherited => ZoneConnection::Inherited,
        D::None => ZoneConnection::None,
        D::Thermal => ZoneConnection::Thermal,
        D::Full => ZoneConnection::Full,
        D::ThermalReliefWithNoSpokes => ZoneConnection::ThtThermal,
    }
}

/// `DRC_CONSTRAINT::IsNull()`.
fn constraint_is_null(c: &DrcConstraint) -> bool {
    c.constraint_type == DrcConstraintType::Null
}

impl<'a> ZoneFiller<'a> {
    /// `ZONE_FILLER::ZONE_FILLER` — the `engine`/`snapshot` pair comes from
    /// `kicad_drc::board_adapter::prepare_drc` on the same board.
    pub fn new(
        board: &'a mut Board,
        engine: &'a DrcEngine,
        snapshot: Rc<BoardSnapshot>,
        options: FillOptions,
    ) -> Self {
        let max_error = board.design_settings.max_error;

        ZoneFiller {
            board,
            engine,
            snapshot,
            board_outline: ShapePolySet::new(),
            brd_outlines_valid: false,
            max_error,
            worst_clearance: 0,
            options,
            pre_knockout_fill_cache: HashMap::new(),
            spoke_records: HashMap::new(),
            connected_on_layer: HashSet::new(),
        }
    }

    /// Shared view of the (possibly refilled) board — for tests that need to
    /// inspect fills and flash state while the filler is alive.
    pub fn board(&self) -> &Board {
        self.board
    }

    /// Thermal spokes recorded for a filled `(zone index, layer)`.
    pub fn thermal_spokes(&self, zone: usize, layer: PcbLayerId) -> &[SpokeRecord] {
        self.spoke_records.get(&(zone, layer)).map(|v| v.as_slice()).unwrap_or(&[])
    }

    /// The board outline used for clipping (valid only when
    /// `board_outline_valid`).
    pub fn outline(&self) -> (&ShapePolySet, bool) {
        (&self.board_outline, self.brd_outlines_valid)
    }

    // ---------------------------------------------------------------------
    // Accessors for the `kicad_drc` zone-connections (starved-thermal) DRC
    // provider and the filler's own rule resolution: both live on
    // [`ZoneRuleResolver`] (so a host can resolve without a filler); these
    // delegate to it with the filler's connectivity cache.
    // ---------------------------------------------------------------------

    /// The filler's rule resolution as a borrowed [`ZoneRuleResolver`].
    fn rules(&self) -> ZoneRuleResolver<'_> {
        ZoneRuleResolver {
            board: &*self.board,
            engine: self.engine,
            snapshot: &self.snapshot,
            connected_on_layer: Some(&self.connected_on_layer),
        }
    }

    /// [`ZoneRuleResolver::eval_zone_connection_for`].
    pub fn eval_zone_connection_for(
        &self,
        zone_idx: usize,
        f: usize,
        p: usize,
        layer: PcbLayerId,
    ) -> ZoneConnection {
        self.rules().eval_zone_connection_for(zone_idx, f, p, layer)
    }

    /// [`ZoneRuleResolver::eval_thermal_relief_gap_for`].
    pub fn eval_thermal_relief_gap_for(
        &self,
        zone_idx: usize,
        f: usize,
        p: usize,
        layer: PcbLayerId,
    ) -> i32 {
        self.rules().eval_thermal_relief_gap_for(zone_idx, f, p, layer)
    }

    /// [`ZoneRuleResolver::pad_flashes_layer`].
    pub fn pad_flashes_layer(&self, f: usize, p: usize, layer: PcbLayerId) -> bool {
        self.rules().pad_flashes_layer(f, p, layer)
    }

    /// [`ZoneRuleResolver::drc_item_for_uuid`].
    pub fn drc_item_for_uuid(&self, uuid: &str) -> Option<&DrcItem> {
        self.rules().drc_item_for_uuid(uuid)
    }

    // ---------------------------------------------------------------------
    // DRC engine glue (see [`ZoneRuleResolver`])
    // ---------------------------------------------------------------------

    fn drc_item_by_uuid(&self, uuid: &str) -> Option<&DrcItem> {
        self.rules().drc_item_by_uuid(uuid)
    }

    /// [`ZoneRuleResolver::eval_rules`].
    fn eval_rules(
        &self,
        constraint_type: DrcConstraintType,
        a: Option<&DrcItem>,
        b: Option<&DrcItem>,
        pad: Option<(usize, usize)>,
        zone: Option<&Zone>,
        layer: PcbLayerId,
    ) -> DrcConstraint {
        self.rules().eval_rules(constraint_type, a, b, pad, zone, layer)
    }

    /// [`ZoneRuleResolver::make_footprint_drc_item`].
    fn make_footprint_drc_item(&self, f: usize, uuid: &str) -> DrcItem {
        self.rules().make_footprint_drc_item(f, uuid)
    }

    /// [`ZoneRuleResolver::eval_zone_connection`].
    fn eval_zone_connection(
        &self,
        a: Option<&DrcItem>,
        b: Option<&DrcItem>,
        pad: Option<(usize, usize)>,
        zone: &Zone,
        layer: PcbLayerId,
    ) -> ZoneConnection {
        self.rules().eval_zone_connection(a, b, pad, zone, layer)
    }

    /// The `evalRulesForItems` lambda (zone_filler.cpp:2033): null → -1, else
    /// the constraint min.
    fn eval_rules_for_items(
        &self,
        constraint_type: DrcConstraintType,
        a: Option<&DrcItem>,
        b: Option<&DrcItem>,
        pad: Option<(usize, usize)>,
        zone: Option<&Zone>,
        layer: PcbLayerId,
    ) -> i32 {
        let c = self.eval_rules(constraint_type, a, b, pad, zone, layer);

        if constraint_is_null(&c) {
            -1
        } else {
            c.value.min()
        }
    }

    // ---------------------------------------------------------------------
    // Flashing helpers (pad.cpp / pcb_track.cpp)
    // ---------------------------------------------------------------------

    /// `PAD::FlashLayer( aLayer )` (pad.cpp:443), using the pre-computed
    /// non-zone connectivity answers ([`ZoneRuleResolver::pad_flash_layer`]).
    /// `PAD::FlashLayer` (exposed for tests/verification harnesses).
    pub fn pad_flash_layer(&self, f: usize, p: usize, layer: PcbLayerId) -> bool {
        self.rules().pad_flash_layer(f, p, layer)
    }

    /// `PCB_VIA::FlashLayer` (pcb_track.cpp), same structure as the pad case.
    /// `PCB_VIA::FlashLayer` (exposed for tests/verification harnesses).
    pub fn via_flash_layer(&self, via: &PcbVia, layer: PcbLayerId) -> bool {
        if !layer.is_copper() {
            return true;
        }

        if !via_is_on_layer(via, layer) {
            return false;
        }

        match via.padstack.unconnected_layer_mode {
            UnconnectedLayerMode::KeepAll => return true,
            UnconnectedLayerMode::StartEndOnly => {
                return Some(layer) == via.padstack.drill.start
                    || Some(layer) == via.padstack.drill.end;
            }
            UnconnectedLayerMode::RemoveExceptStartAndEnd => {
                if Some(layer) == via.padstack.drill.start
                    || Some(layer) == via.padstack.drill.end
                {
                    return true;
                }
                // else check for removal below
            }
            UnconnectedLayerMode::RemoveAll => {}
        }

        if via.zone_layer_overrides.get(&layer) == Some(&ZoneLayerOverride::ForceFlashed) {
            return true;
        }

        self.connected_on_layer
            .contains(&(via.track.item.uuid.as_string(), layer))
    }

    /// `PAD::CanFlashLayer` = `FlashLayer( layer, aOnlyCheckIfPermitted =
    /// true )`.
    fn pad_can_flash_layer(&self, f: usize, p: usize, layer: PcbLayerId) -> bool {
        let pad = &self.board.footprints[f].pads[p];

        if !pad_is_on_layer(pad, layer) {
            return false;
        }

        if pad.attribute == PadAttrib::Pth && layer.is_copper() {
            match pad.padstack.unconnected_layer_mode {
                UnconnectedLayerMode::KeepAll => return true,
                UnconnectedLayerMode::StartEndOnly => {
                    return Some(layer) == pad.padstack.drill.start
                        || Some(layer) == pad.padstack.drill.end;
                }
                UnconnectedLayerMode::RemoveExceptStartAndEnd
                    if layer == PcbLayerId::FCu || layer == PcbLayerId::BCu =>
                {
                    return true;
                }
                _ => {}
            }

            // ZLO_FORCE_FLASHED or "only check if permitted" → true.
            return true;
        }

        true
    }
}

/// The filler's per-pad / per-zone rule resolution, borrowed read-only:
/// `DRC_ENGINE::EvalZoneConnection` / `EvalRules` for the zone-connection
/// family with the pad → footprint → zone inheritance the generic engine does
/// not model, and `PAD::FlashLayer`. [`ZoneFiller`] resolves through it (see
/// `ZoneFiller::rules`); a host that only needs these answers — the
/// `zone_connections` (starved-thermal) DRC input builder — constructs it with
/// [`ZoneRuleResolver::new`] from a shared board instead of standing up a
/// filler, which needs `&mut Board`.
pub struct ZoneRuleResolver<'r> {
    board: &'r Board,
    engine: &'r DrcEngine,
    snapshot: &'r BoardSnapshot,
    /// The filler's pre-computed `IsConnectedOnLayer` answers; `None` = none
    /// computed (empty).
    connected_on_layer: Option<&'r HashSet<(String, PcbLayerId)>>,
}

impl<'r> ZoneRuleResolver<'r> {
    /// The resolution of a [`ZoneFiller`] built on the same board / engine /
    /// snapshot that has NOT run [`ZoneFiller::fill`]: the filler computes its
    /// `IsConnectedOnLayer` cache at the start of `fill`, so before that the
    /// cache is empty and [`ZoneRuleResolver::pad_flash_layer`] answers a
    /// conditionally-flashed PTH pad from the padstack mode and
    /// `ZLO_FORCE_FLASHED` alone — exactly what a never-filled filler answers.
    pub fn new(board: &'r Board, engine: &'r DrcEngine, snapshot: &'r BoardSnapshot) -> Self {
        ZoneRuleResolver { board, engine, snapshot, connected_on_layer: None }
    }

    // ---------------------------------------------------------------------
    // Accessors for the `kicad_drc` zone-connections (starved-thermal) DRC
    // provider. These surface the *exact* constraint resolution the filler
    // uses (incl. the pad→footprint→zone inheritance the generic engine does
    // not model), mirroring `DRC_ENGINE::EvalZoneConnection` /
    // `EvalRules(THERMAL_RELIEF_GAP_CONSTRAINT, pad, zone, layer)` as called by
    // `DRC_TEST_PROVIDER_ZONE_CONNECTIONS`.
    // ---------------------------------------------------------------------

    /// `DRC_ENGINE::EvalZoneConnection( pad, zone, layer )` — the resolved
    /// `ZONE_CONNECTION` for a pad/zone pair on a layer (THT_THERMAL already
    /// folded to THERMAL/FULL per pad attribute, exactly as the C++).
    pub fn eval_zone_connection_for(
        &self,
        zone_idx: usize,
        f: usize,
        p: usize,
        layer: PcbLayerId,
    ) -> ZoneConnection {
        let pad_uuid = self.board.footprints[f].pads[p].item.uuid.as_string();
        let zone_uuid = self.board.zones[zone_idx].item.uuid.as_string();
        let pad_item = self.drc_item_by_uuid(&pad_uuid).cloned();
        let zone_item = self.drc_item_by_uuid(&zone_uuid).cloned();

        self.eval_zone_connection(
            pad_item.as_ref(),
            zone_item.as_ref(),
            Some((f, p)),
            &self.board.zones[zone_idx],
            layer,
        )
    }

    /// `DRC_ENGINE::EvalRules( THERMAL_RELIEF_GAP_CONSTRAINT, pad, zone, layer
    /// ).Min()` — the resolved thermal-relief gap for a pad/zone pair.
    pub fn eval_thermal_relief_gap_for(
        &self,
        zone_idx: usize,
        f: usize,
        p: usize,
        layer: PcbLayerId,
    ) -> i32 {
        let pad_uuid = self.board.footprints[f].pads[p].item.uuid.as_string();
        let zone_uuid = self.board.zones[zone_idx].item.uuid.as_string();
        let pad_item = self.drc_item_by_uuid(&pad_uuid).cloned();
        let zone_item = self.drc_item_by_uuid(&zone_uuid).cloned();

        self.eval_rules(
            DrcConstraintType::ThermalReliefGap,
            pad_item.as_ref(),
            zone_item.as_ref(),
            Some((f, p)),
            Some(&self.board.zones[zone_idx]),
            layer,
        )
        .value
        .min()
    }

    /// `PAD::FlashLayer` for a pad index (already public as `pad_flash_layer`;
    /// re-exposed here under the C++ name for the provider harness).
    pub fn pad_flashes_layer(&self, f: usize, p: usize, layer: PcbLayerId) -> bool {
        self.pad_flash_layer(f, p, layer)
    }

    /// The DRC `DrcItem` snapshot for a board item UUID (the engine operand the
    /// provider passes to `engine.eval_rules` for MIN_RESOLVED_SPOKES).
    pub fn drc_item_for_uuid(&self, uuid: &str) -> Option<&'r DrcItem> {
        self.drc_item_by_uuid(uuid)
    }

    // ---------------------------------------------------------------------
    // DRC engine glue
    // ---------------------------------------------------------------------

    fn drc_item_by_uuid(&self, uuid: &str) -> Option<&'r DrcItem> {
        let snapshot: &'r BoardSnapshot = self.snapshot;
        snapshot.item_by_uuid.get(uuid).map(|&id| &snapshot.items[id].drc)
    }

    /// `DRC_ENGINE::EvalRules` for the constraint types the zone filler uses,
    /// including the local-override / footprint-inheritance / zone-default
    /// paths the generic `kicad_drc` engine does not implement for
    /// ZONE_CONNECTION / THERMAL_RELIEF_GAP / THERMAL_SPOKE_WIDTH
    /// (drc_engine.cpp:1216-1290 and 1872-2090).
    ///
    /// `pad`/`zone` are the resolved pad/zone operands when present (the C++
    /// extracts them from a/b for these constraint types).
    fn eval_rules(
        &self,
        constraint_type: DrcConstraintType,
        a: Option<&DrcItem>,
        b: Option<&DrcItem>,
        pad: Option<(usize, usize)>,
        zone: Option<&Zone>,
        layer: PcbLayerId,
    ) -> DrcConstraint {
        let mut constraint = DrcConstraint::new(constraint_type);

        // Local overrides take precedence over everything *except* board min
        // clearance (handled in the engine for CLEARANCE/HOLE_CLEARANCE).
        match constraint_type {
            DrcConstraintType::ZoneConnection => {
                if let Some((f, p)) = pad {
                    let pad_ref = &self.board.footprints[f].pads[p];
                    // `PAD::GetLocalZoneConnection`: padstack ALL_LAYERS props.
                    let local = pad_ref
                        .padstack
                        .copper_layer(kicad_pcb::padstack::ALL_LAYERS)
                        .zone_connection
                        .unwrap_or(ZoneConnection::Inherited);

                    if local != ZoneConnection::Inherited {
                        // PAD::GetZoneConnectionOverrides: pad value first
                        // (footprint inheritance is handled below).
                        constraint.name = "pad".to_string();
                        constraint.zone_connection = zc_to_drc(local);
                        return constraint;
                    }
                }
            }
            DrcConstraintType::ThermalReliefGap => {
                if let Some((f, p)) = pad {
                    let pad_ref = &self.board.footprints[f].pads[p];
                    // `PAD::GetLocalThermalGapOverride`: ALL_LAYERS props.
                    let gap_override = pad_ref
                        .padstack
                        .copper_layer(kicad_pcb::padstack::ALL_LAYERS)
                        .thermal_gap
                        .unwrap_or(0);

                    if gap_override > 0 {
                        constraint.name = "pad".to_string();
                        constraint.value.set_min(gap_override);
                        return constraint;
                    }
                }
            }
            DrcConstraintType::ThermalSpokeWidth => {
                if let Some((f, p)) = pad {
                    let pad_ref = &self.board.footprints[f].pads[p];
                    // `PAD::GetLocalSpokeWidthOverride`: ALL_LAYERS props.
                    let mut spoke_override = pad_ref
                        .padstack
                        .copper_layer(kicad_pcb::padstack::ALL_LAYERS)
                        .thermal_spoke_width
                        .unwrap_or(0);

                    if spoke_override > 0 {
                        if let Some(z) = zone {
                            if z.zone_min_thickness > spoke_override {
                                spoke_override = z.zone_min_thickness;
                            }
                        }

                        constraint.name = "pad".to_string();
                        constraint.value.set_min(spoke_override);
                        return constraint;
                    }
                }
            }
            _ => {}
        }

        // Rule-driven resolution (incl. the implicit rules and the
        // CLEARANCE_CONSTRAINT local-clearance/board-minimum tail).
        let mut c = self.engine.eval_rules(constraint_type, a, b, layer);

        let explicit_rule = c.parent_rule.is_some() && !c.parent_rule_implicit;

        if explicit_rule {
            return c;
        }

        let zone_family = matches!(
            constraint_type,
            DrcConstraintType::ZoneConnection
                | DrcConstraintType::ThermalReliefGap
                | DrcConstraintType::ThermalSpokeWidth
        );

        // Special case for properties which can be inherited from parent
        // footprints (drc_engine.cpp:1878): re-evaluate with the parent
        // footprint substituted for the pad.
        if zone_family {
            if let Some((f, _p)) = pad {
                let fp_uuid = self.board.footprints[f].item.uuid.as_string();
                let fp_item = self.make_footprint_drc_item(f, &fp_uuid);

                let (fa, fb) = if a.map(|i| i.kicad_type == Some(kicad_drc::item::KicadT::Pad))
                    == Some(true)
                {
                    (Some(&fp_item), b)
                } else {
                    (a, Some(&fp_item))
                };

                let c2 = self.engine.eval_rules(constraint_type, fa, fb, layer);

                if c2.parent_rule.is_some() && !c2.parent_rule_implicit {
                    return c2;
                }

                if c2.parent_rule.is_some() {
                    c = c2;
                }
            }
        }

        // CLEARANCE / DIFF_PAIR_GAP tails were already applied inside the
        // engine; ZONE_CONNECTION / THERMAL defaults follow
        // (drc_engine.cpp:2022-2090).
        match constraint_type {
            DrcConstraintType::Clearance | DrcConstraintType::DiffPairGap => return c,
            DrcConstraintType::ZoneConnection => {
                if let Some((f, _p)) = pad {
                    let fp = &self.board.footprints[f];

                    if fp.zone_connection != ZoneConnection::Inherited {
                        let mut out = DrcConstraint::new(constraint_type);
                        out.name = "footprint".to_string();
                        out.zone_connection = zc_to_drc(fp.zone_connection);
                        return out;
                    }
                }

                if let Some(z) = zone {
                    let mut out = DrcConstraint::new(constraint_type);
                    out.name = "zone".to_string();
                    out.zone_connection = zc_to_drc(z.pad_connection);
                    return out;
                }
            }
            DrcConstraintType::ThermalReliefGap => {
                if let Some(z) = zone {
                    let mut out = DrcConstraint::new(constraint_type);
                    out.name = "zone".to_string();
                    out.value.set_min(z.thermal_relief_gap);
                    return out;
                }
            }
            DrcConstraintType::ThermalSpokeWidth => {
                if let Some(z) = zone {
                    let mut out = DrcConstraint::new(constraint_type);
                    out.name = "zone".to_string();
                    out.value.set_min(z.thermal_relief_spoke_width);
                    return out;
                }
            }
            _ => {}
        }

        if c.parent_rule.is_none() {
            // constraint.m_Type = NULL_CONSTRAINT
            c.constraint_type = DrcConstraintType::Null;
            c.disallow_flags = 0;
        }

        c
    }

    /// Build a synthetic `DrcItem` for a footprint (footprints are not
    /// snapshot items; only their pads/graphics are).
    fn make_footprint_drc_item(&self, f: usize, uuid: &str) -> DrcItem {
        let fp = &self.board.footprints[f];
        DrcItem {
            kicad_type: Some(kicad_drc::item::KicadT::Footprint),
            layer: Some(fp.item.layer),
            net_code: None,
            is_connected: false,
            on_copper_layer: true,
            position: Some((fp.pos.x, fp.pos.y)),
            uuid: Some(uuid.to_string()),
            parent_footprint_uuid: Some(uuid.to_string()),
            reference: Some(fp.reference().to_string()),
            ..Default::default()
        }
    }

    /// `DRC_ENGINE::EvalZoneConnection` (drc_engine.cpp:978).
    fn eval_zone_connection(
        &self,
        a: Option<&DrcItem>,
        b: Option<&DrcItem>,
        pad: Option<(usize, usize)>,
        zone: &Zone,
        layer: PcbLayerId,
    ) -> ZoneConnection {
        let constraint =
            self.eval_rules(DrcConstraintType::ZoneConnection, a, b, pad, Some(zone), layer);

        let mut connection = zc_from_drc(constraint.zone_connection);

        if connection == ZoneConnection::ThtThermal {
            if let Some((f, p)) = pad {
                if self.board.footprints[f].pads[p].attribute == PadAttrib::Pth {
                    connection = ZoneConnection::Thermal;
                } else {
                    connection = ZoneConnection::Full;
                }
            } else {
                connection = ZoneConnection::Full;
            }
        }

        connection
    }

    /// `PAD::FlashLayer( aLayer )` (pad.cpp:443), using the pre-computed
    /// non-zone connectivity answers.
    /// `PAD::FlashLayer` (exposed for tests/verification harnesses).
    pub fn pad_flash_layer(&self, f: usize, p: usize, layer: PcbLayerId) -> bool {
        let pad = &self.board.footprints[f].pads[p];

        if !pad_is_on_layer(pad, layer) {
            return false;
        }

        if pad.attribute == PadAttrib::Npth && layer.is_copper() {
            let shape = pad.padstack.shape(layer);
            let offset = pad_offset(pad, layer);
            let size = pad.padstack.size(layer);
            let drill = pad.padstack.drill.size;
            let drill_circle = pad.padstack.drill.shape
                == kicad_pcb::padstack::PadDrillShape::Circle;

            if shape == PadShape::Circle && drill_circle {
                if offset == Vector2I::new(0, 0) && drill.x >= size.x {
                    return false;
                }
            } else if shape == PadShape::Oval
                && !drill_circle
                && offset == Vector2I::new(0, 0)
                && drill.x >= size.x
                && drill.y >= size.y
            {
                return false;
            }
        }

        // Front/back tech masks map to F_Cu/B_Cu — copper layers only here.
        if pad.attribute == PadAttrib::Pth && layer.is_copper() {
            match pad.padstack.unconnected_layer_mode {
                UnconnectedLayerMode::KeepAll => return true,
                UnconnectedLayerMode::StartEndOnly => {
                    return Some(layer) == pad.padstack.drill.start
                        || Some(layer) == pad.padstack.drill.end;
                }
                UnconnectedLayerMode::RemoveExceptStartAndEnd
                    if layer == PcbLayerId::FCu || layer == PcbLayerId::BCu =>
                {
                    return true;
                }
                _ => {}
            }

            if pad.zone_layer_overrides.get(&layer) == Some(&ZoneLayerOverride::ForceFlashed) {
                return true;
            }

            return self
                .connected_on_layer
                .is_some_and(|c| c.contains(&(pad.item.uuid.as_string(), layer)));
        }

        true
    }
}

/// `PAD::IsOnLayer`.
fn pad_is_on_layer(pad: &Pad, layer: PcbLayerId) -> bool {
    pad.padstack.layer_set.test(layer)
}

/// `PCB_VIA::IsOnLayer` — the copper span between drill start and end.
fn via_is_on_layer(via: &PcbVia, layer: PcbLayerId) -> bool {
    via_layer_set(via).test(layer)
}

/// `PCB_VIA::GetLayerSet` (copper span; mask layers are irrelevant to the
/// filler, which always masks with the board copper set).
fn via_layer_set(via: &PcbVia) -> Lset {
    let start = via.padstack.drill.start.unwrap_or(PcbLayerId::FCu);
    let end = via.padstack.drill.end.unwrap_or(PcbLayerId::BCu);
    let mut set = Lset::default();

    for layer in Lset::all_cu().iter() {
        if layer_in_span(layer, start, end) {
            set.set(layer);
        }
    }
    set
}

/// Whether `layer` is within the copper span `[start, end]` (stackup order:
/// F_Cu, In1..In30, B_Cu).
fn layer_in_span(layer: PcbLayerId, start: PcbLayerId, end: PcbLayerId) -> bool {
    fn copper_pos(l: PcbLayerId) -> i32 {
        // F_Cu = 0, In1_Cu.. ascending, B_Cu = max.
        if l == PcbLayerId::FCu {
            0
        } else if l == PcbLayerId::BCu {
            i32::MAX
        } else {
            l.as_i32()
        }
    }
    let (s, e) = (copper_pos(start), copper_pos(end));
    let (s, e) = if s <= e { (s, e) } else { (e, s) };
    let p = copper_pos(layer);
    p >= s && p <= e
}

/// `PAD::GetOffset( layer )`.
fn pad_offset(pad: &Pad, layer: PcbLayerId) -> Vector2I {
    pad.padstack.copper_layer(layer).shape.offset
}

/// `PCB_VIA::GetWidth( layer )`.
fn via_width(via: &PcbVia, layer: PcbLayerId) -> i32 {
    via.padstack.size(layer).x
}

/// `PCB_VIA::GetDrillValue` (pcb_track.cpp:694).
/// NOTE(kicad parity): the netclass-default fallback is not modeled; saved
/// boards always carry an explicit via drill.
fn via_drill_value(via: &PcbVia) -> i32 {
    if via.padstack.drill.size.x > 0 {
        via.padstack.drill.size.x
    } else {
        0
    }
}

/// `pcbIUScale.mmToIU( ADVANCED_CFG::GetCfg().m_ExtraClearance )`.
fn extra_clearance() -> i32 {
    PCB_IU_SCALE.mm_to_iu(EXTRA_CLEARANCE_MM)
}

/// `isZoneFillKeepout` (zone_filler.cpp:320).
fn is_zone_fill_keepout(zone: &Zone, layer: PcbLayerId, bbox: &Box2I) -> bool {
    zone.is_rule_area
        && zone_has_keepout_parameters_set(zone)
        && zone.do_not_allow_zone_fills
        && zone.layer_set.test(layer)
        && zone_bounding_box(zone).intersects(bbox)
}

/// `ZONE::HasKeepoutParametersSet` — any of the do-not-allow flags set.
fn zone_has_keepout_parameters_set(zone: &Zone) -> bool {
    zone.do_not_allow_zone_fills
        || zone.do_not_allow_vias
        || zone.do_not_allow_tracks
        || zone.do_not_allow_pads
        || zone.do_not_allow_footprints
}

/// `appendZoneOutlineWithoutArcs` (zone_filler.cpp:329).
fn append_zone_outline_without_arcs(zone: &Zone, polys: &mut ShapePolySet) {
    if zone.poly.arc_count() == 0 {
        polys.append_set(&zone.poly);
        return;
    }

    let mut outline = zone.poly.clone_drop_triangulation();
    outline.clear_arcs();
    polys.append_set(&outline);
}

/// `ZONE::IsCopperThieving`.
fn zone_is_copper_thieving(zone: &Zone) -> bool {
    zone.fill_mode == ZoneFillMode::CopperThieving
}

/// `ZONE::IsOnCopperLayer` — any copper layer in the layer set.
fn zone_is_on_copper_layer(zone: &Zone) -> bool {
    (zone.layer_set & Lset::all_cu()).count() > 0
}

/// `ZONE::GetHashValue` substitute: 64-bit fill hash for change detection.
fn fill_hash(zone: &Zone, layer: PcbLayerId) -> u64 {
    zone.filled_polys_list.get(&layer).map(|p| p.get_hash()).unwrap_or(0)
}

impl ZoneFiller<'_> {
    // ---------------------------------------------------------------------
    // ZONE_FILLER::Fill
    // ---------------------------------------------------------------------

    /// `ZONE_FILLER::Fill( aZones, aCheck )` over board zones (`zones` are
    /// indices into `board.zones`; the C++ callers pass `board->Zones()`).
    /// In check mode nothing different happens except the return value is
    /// "fills were out of date" semantics — the fills are recomputed either
    /// way (mirroring the C++, which also fills in check mode).
    pub fn fill(&mut self, zones: &[usize], check: bool) -> bool {
        let mut to_fill: Vec<(usize, PcbLayerId)> = Vec::new();
        let mut old_fill_hashes: HashMap<(usize, PcbLayerId), u64> = HashMap::new();
        // zone → layer → islands (seeded; filled after the fill waves).
        let mut isolated_islands_seed: BTreeSet<(usize, PcbLayerId)> = BTreeSet::new();

        // NOTE(kicad parity): the C++ rebuilds connectivity from scratch here;
        // we pre-compute the only connectivity answers the filler consumes
        // (IsConnectedOnLayer over non-zone items, used by FlashLayer).
        self.connected_on_layer = compute_connected_on_layer(self.board);

        self.worst_clearance = self.snapshot.drc_max_clearance;

        // The board outline is used to clip solid areas inside the board
        // (when outlines are valid).
        self.board_outline.remove_all_contours();
        self.brd_outlines_valid = board_polygon_outlines(self.board, &mut self.board_outline);

        let board_cu_mask = Lset::all_cu_mask(self.board.design_settings.copper_layer_count());

        // Determine state of conditional via flashing (zone_filler.cpp:528).
        self.resolve_conditional_via_flashing(board_cu_mask);

        // Determine state of conditional pad flashing (zone_filler.cpp:582).
        self.resolve_conditional_pad_flashing(board_cu_mask);

        for &zi in zones {
            let zone = &self.board.zones[zi];

            // Rule areas are not filled
            if zone.is_rule_area {
                continue;
            }

            // Degenerate zones will cause trouble; skip them
            if zone_num_corners(zone) <= 2 {
                continue;
            }

            let layers: Vec<PcbLayerId> = zone.layer_set.iter().collect();
            let thieving = zone_is_copper_thieving(zone);

            for layer in layers {
                old_fill_hashes.insert((zi, layer), fill_hash(&self.board.zones[zi], layer));
                to_fill.push((zi, layer));

                // Copper-thieving fills are intentionally disconnected
                // stamps; do not track them through the isolated-islands pass.
                if !thieving {
                    isolated_islands_seed.insert((zi, layer));
                }
            }

            // Remove existing fill first
            let zone = &mut self.board.zones[zi];
            zone.filled_polys_list.clear();
            zone.insulated_islands.clear();
            zone.fill_flags = Lset::default();
            zone.is_filled = false;
        }

        // ---- dependency DAG over (zone, layer) pairs ----

        let dag = self.build_fill_dag(&to_fill);
        self.run_fill_waves(&to_fill, dag);

        // ---- island detection ----

        let mut isolated_islands = self.detect_isolated_islands(&isolated_islands_seed);

        for &zi in zones {
            if self.board.zones[zi].is_rule_area {
                continue;
            }
            self.board.zones[zi].is_filled = true;
        }

        // Now remove isolated copper islands according to the isolated
        // islands strategy assigned by the user.
        let mut zones_with_removed_island_layers: BTreeSet<(usize, PcbLayerId)> = BTreeSet::new();
        let mut initially_fully_isolated_layers: BTreeSet<(usize, PcbLayerId)> = BTreeSet::new();

        // Group islands by zone (the C++ map is zone → layer → islands).
        let mut zones_in_map: BTreeSet<usize> = BTreeSet::new();
        for &(zi, _) in isolated_islands.keys() {
            zones_in_map.insert(zi);
        }
        // Also include seeded entries with no detected islands (the C++ map
        // contains them with empty vectors).
        for &(zi, _) in &isolated_islands_seed {
            zones_in_map.insert(zi);
        }

        for &zi in &zones_in_map {
            // Track per-layer isolation, and skip island removal on layers
            // where every outline is an island (unconnected pour — must be
            // preserved as-is).
            let mut all_layers_fully_isolated = true;

            let zone_layers: Vec<PcbLayerId> = isolated_islands_seed
                .iter()
                .filter(|(z, _)| *z == zi)
                .map(|&(_, l)| l)
                .collect();

            for &layer in &zone_layers {
                let islands = isolated_islands.get(&(zi, layer));
                let isolated_count = islands.map(|i| i.isolated_outlines.len()).unwrap_or(0);
                let outline_count = self.board.zones[zi]
                    .filled_polys_list
                    .get(&layer)
                    .map(|p| p.outline_count() as usize)
                    .unwrap_or(0);

                let layer_fully_isolated = isolated_count == outline_count;

                if layer_fully_isolated {
                    initially_fully_isolated_layers.insert((zi, layer));
                } else {
                    all_layers_fully_isolated = false;
                }
            }

            if all_layers_fully_isolated {
                continue;
            }

            for &layer in &zone_layers {
                let Some(layer_islands) = isolated_islands.get(&(zi, layer)) else { continue };

                if layer_islands.isolated_outlines.is_empty() {
                    continue;
                }

                let mut islands = layer_islands.isolated_outlines.clone();

                // The list of polygons to delete must be explored from last
                // to first in list, to allow deleting a polygon from list
                // without breaking the remaining of the list
                islands.sort_unstable_by(|a, b| b.cmp(a));

                let zone = &mut self.board.zones[zi];
                let min_area = zone.min_island_area;
                let mode = zone.island_removal_mode;

                let Some(poly) = zone.filled_polys_list.get_mut(&layer) else { continue };

                for idx in islands {
                    if idx >= poly.outline_count() {
                        continue;
                    }
                    let area = poly.outline(idx).area(true);

                    // C++ keeps the Always and Area cases as separate arms.
                    if mode == IslandRemovalMode::Always
                        || (mode == IslandRemovalMode::Area && area < min_area as f64)
                    {
                        poly.delete_polygon(idx);
                        zones_with_removed_island_layers.insert((zi, layer));
                    } else {
                        zone.insulated_islands.entry(layer).or_default().insert(idx);
                    }
                }
            }
        }

        // ---- iterative refill (issue 21746) ----

        if self.options.iterative_refill && !zones_with_removed_island_layers.is_empty() {
            self.iterative_refill(
                zones,
                &zones_with_removed_island_layers,
                &initially_fully_isolated_layers,
                &mut isolated_islands,
            );
        }

        // ---- remove islands outside the board edge / below min area ----

        self.remove_outside_and_tiny_islands(zones);

        // ---- second via/pad flashing pass (issue 22010) ----

        self.reevaluate_flashing_against_fills(board_cu_mask);

        if check {
            let mut out_of_date = false;

            for &zi in zones {
                if self.board.zones[zi].is_rule_area {
                    continue;
                }

                let layers: Vec<PcbLayerId> = self.board.zones[zi].layer_set.iter().collect();
                for layer in layers {
                    let new_hash = fill_hash(&self.board.zones[zi], layer);
                    if old_fill_hashes.get(&(zi, layer)).copied().unwrap_or(0) != new_hash {
                        out_of_date = true;
                    }
                }
            }

            return out_of_date;
        }

        true
    }

    /// First-pass conditional via flashing (zone_filler.cpp:528-580).
    fn resolve_conditional_via_flashing(&mut self, board_cu_mask: Lset) {
        // Collect decisions first (immutable, engine-free pass), then apply.
        // The per-via work reads only `&self.board` geometry + connectivity
        // effective shapes (Sync), so under the `parallel` feature each via is
        // evaluated on the rayon pool. Bind `board` as a local so the closure
        // captures only the Sync `&Board`, not the `!Sync` `&self`. Output is
        // flattened in track-index then layer order — identical to the
        // sequential walk (see `crate::par`).
        let board = &*self.board;
        let n = board.tracks.len();

        let per_track: Vec<Vec<(usize, PcbLayerId, ZoneLayerOverride)>> =
            crate::par::par_map_range(n, |ti| {
                let mut out = Vec::new();
                let TrackItem::Via(via) = &board.tracks[ti] else { return out };

                if via.padstack.unconnected_layer_mode == UnconnectedLayerMode::KeepAll {
                    return out; // !GetRemoveUnconnected()
                }

                let bbox = via_bounding_box(via);
                let center = via.track.start;
                let hole_radius = via_drill_value(via) / 2 + 1;
                let netcode = via.track.connected.net_code;
                let layers = via_layer_set(via) & board_cu_mask;

                for layer in layers.iter() {
                    // ConditionallyFlashed( layer )
                    if !kicad_connectivity::effective_shape::via_conditionally_flashed(via, layer) {
                        continue;
                    }

                    let zlo = if is_in_pour_keepout_area(board, &bbox, layer, center) {
                        ZoneLayerOverride::ForceNoZoneConnection
                    } else {
                        // Checking if the via hole touches the zone outline
                        let zone = find_highest_priority_zone(board, &bbox, layer, netcode, |z| {
                            z.poly.contains(center, -1, hole_radius, false)
                        });

                        let force_flash = match zone {
                            Some(zi) => {
                                let z = &board.zones[zi];
                                z.connected.net_code == netcode
                                    && (via.padstack.unconnected_layer_mode
                                        != UnconnectedLayerMode::StartEndOnly
                                        || Some(layer) == via.padstack.drill.start
                                        || Some(layer) == via.padstack.drill.end)
                            }
                            None => false,
                        };

                        if force_flash {
                            ZoneLayerOverride::ForceFlashed
                        } else {
                            ZoneLayerOverride::ForceNoZoneConnection
                        }
                    };

                    out.push((ti, layer, zlo));
                }

                out
            });

        let decisions: Vec<(usize, PcbLayerId, ZoneLayerOverride)> =
            per_track.into_iter().flatten().collect();

        // ClearZoneLayerOverrides + apply.
        for track in self.board.tracks.iter_mut() {
            if let TrackItem::Via(via) = track {
                via.zone_layer_overrides.clear();
            }
        }

        for (ti, layer, zlo) in decisions {
            if let TrackItem::Via(via) = &mut self.board.tracks[ti] {
                via.zone_layer_overrides.insert(layer, zlo);
            }
        }
    }

    /// First-pass conditional pad flashing (zone_filler.cpp:582-628).
    fn resolve_conditional_pad_flashing(&mut self, board_cu_mask: Lset) {
        // Engine-free (geometry + connectivity effective shapes on
        // `&self.board`); parallelize over footprint index under `parallel`,
        // flattening in (footprint, pad, layer) order — identical to the
        // sequential walk (see `crate::par`). Bind `board` locally so the
        // closure captures only the Sync `&Board`, not the `!Sync` `&self`.
        let board = &*self.board;
        let n = board.footprints.len();

        let per_fp: Vec<Vec<(usize, usize, PcbLayerId, ZoneLayerOverride)>> =
            crate::par::par_map_range(n, |f| {
                let mut out = Vec::new();
                let fp = &board.footprints[f];

                for (p, pad) in fp.pads.iter().enumerate() {
                    if pad.padstack.unconnected_layer_mode == UnconnectedLayerMode::KeepAll {
                        continue;
                    }

                    let bbox = pad_bounding_box(pad);
                    let center = pad.pos;
                    let netcode = pad.connected.net_code;
                    let layers = pad.padstack.layer_set & board_cu_mask;

                    for layer in layers.iter() {
                        if !kicad_connectivity::effective_shape::pad_conditionally_flashed(
                            pad, layer,
                        ) {
                            continue;
                        }

                        let zlo = if is_in_pour_keepout_area(board, &bbox, layer, center) {
                            ZoneLayerOverride::ForceNoZoneConnection
                        } else {
                            let zone =
                                find_highest_priority_zone(board, &bbox, layer, netcode, |z| {
                                    z.poly.contains(center, -1, 0, false)
                                });

                            match zone {
                                Some(zi)
                                    if board.zones[zi].connected.net_code == netcode =>
                                {
                                    ZoneLayerOverride::ForceFlashed
                                }
                                _ => ZoneLayerOverride::ForceNoZoneConnection,
                            }
                        };

                        out.push((f, p, layer, zlo));
                    }
                }

                out
            });

        let decisions: Vec<(usize, usize, PcbLayerId, ZoneLayerOverride)> =
            per_fp.into_iter().flatten().collect();

        for fp in self.board.footprints.iter_mut() {
            for pad in fp.pads.iter_mut() {
                pad.zone_layer_overrides.clear();
            }
        }

        for (f, p, layer, zlo) in decisions {
            self.board.footprints[f].pads[p].zone_layer_overrides.insert(layer, zlo);
        }
    }

    /// `zone_fill_dependency` / `build_fill_dag` (zone_filler.cpp:664, 797).
    fn build_fill_dag(&self, items: &[(usize, PcbLayerId)]) -> FillDag {
        let n = items.len();

        // The O(N²) dependency scan is engine-free — `fill_item_dependency`
        // reads only `&Board` zone geometry (Sync) and `worst_clearance` (Copy).
        // Bind both as locals so the parallel closure captures only Sync data
        // (not `&self`, which holds the `!Sync` Rc<BoardSnapshot>).
        // Parallelize over the outer index `i`, producing each row's successor
        // list independently and in index order (see `crate::par`). The result
        // is byte-identical to the sequential build: `successors[i]` is filled
        // in ascending `j` order within each row exactly as before, and the
        // in-degree merge below is a deterministic fold over rows in `i` order.
        let board = &*self.board;
        let worst_clearance = self.worst_clearance;
        let successors: Vec<Vec<usize>> = crate::par::par_map_range(n, |i| {
            let mut row = Vec::new();
            for j in 0..n {
                if i == j {
                    continue;
                }
                // Does items[j] (waiter) depend on items[i] (dependency)?
                if fill_item_dependency(board, worst_clearance, items[j], items[i]) {
                    row.push(j);
                }
            }
            row
        });

        let mut dag = FillDag {
            in_degree: vec![0; n],
            current_wave: Vec::new(),
            successors,
        };

        for row in &dag.successors {
            for &j in row {
                dag.in_degree[j] += 1;
            }
        }

        for (i, &deg) in dag.in_degree.iter().enumerate() {
            if deg == 0 {
                dag.current_wave.push(i);
            }
        }

        dag
    }

    /// `run_fill_waves` (zone_filler.cpp:835) — sequential (NOTE(rayon)).
    fn run_fill_waves(&mut self, items: &[(usize, PcbLayerId)], mut dag: FillDag) {
        while !dag.current_wave.is_empty() {
            let mut results: Vec<bool> = Vec::with_capacity(dag.current_wave.len());

            let wave = dag.current_wave.clone();

            for &idx in &wave {
                let (zi, layer) = items[idx];
                let ok = match self.fill_single_zone(zi, layer) {
                    Some(fill_polys) => {
                        self.board.zones[zi].filled_polys_list.insert(layer, fill_polys);
                        true
                    }
                    None => false,
                };
                results.push(ok);
            }

            // tesselate_lambda: set the fill flag (triangulation caching is
            // not needed for the data model).
            for (k, &idx) in wave.iter().enumerate() {
                if results[k] {
                    let (zi, layer) = items[idx];
                    self.board.zones[zi].fill_flags.set(layer);
                }
            }

            let mut next_wave = Vec::new();

            for &idx in &wave {
                for &succ in &dag.successors[idx] {
                    dag.in_degree[succ] -= 1;
                    if dag.in_degree[succ] == 0 {
                        next_wave.push(succ);
                    }
                }
            }

            dag.current_wave = next_wave;
        }
    }

    /// Run `CONNECTIVITY_DATA::FillIsolatedIslandsMap` on the current board
    /// state, returning entries for the seeded (zone, layer) pairs.
    fn detect_isolated_islands(
        &self,
        seed: &BTreeSet<(usize, PcbLayerId)>,
    ) -> BTreeMap<(usize, PcbLayerId), kicad_connectivity::IsolatedIslands> {
        let mut conn = ConnectivityData::build(self.board);
        let raw = conn.fill_isolated_islands();

        let mut out = BTreeMap::new();
        for ((zi, layer), islands) in raw {
            if seed.contains(&(zi, layer)) {
                out.insert((zi, layer), islands);
            }
        }
        out
    }
}

/// `FILL_DAG`.
struct FillDag {
    successors: Vec<Vec<usize>>,
    in_degree: Vec<i32>,
    current_wave: Vec<usize>,
}

/// `findHighestPriorityZone` (zone_filler.cpp:451). Free function (reads only
/// `&Board`) so the conditional-flashing closures can run on the rayon pool
/// without capturing the `!Sync` `ZoneFiller`.
fn find_highest_priority_zone(
    board: &Board,
    bbox: &Box2I,
    item_layer: PcbLayerId,
    netcode: i32,
    test_fn: impl Fn(&Zone) -> bool,
) -> Option<usize> {
    let mut highest_priority = 0u32;
    let mut highest: Option<usize> = None;

    for (zi, zone) in board.zones.iter().enumerate() {
        // Rule areas are not filled
        if zone.is_rule_area {
            continue;
        }

        if zone.priority < highest_priority {
            continue;
        }

        if !zone.layer_set.test(item_layer) {
            continue;
        }

        // Degenerate zones will cause trouble; skip them
        if zone_num_corners(zone) <= 2 {
            continue;
        }

        if !zone_bounding_box(zone).intersects(bbox) {
            continue;
        }

        if !test_fn(zone) {
            continue;
        }

        // Prefer highest priority and matching netcode
        if zone.priority > highest_priority || zone.connected.net_code == netcode {
            highest_priority = zone.priority;
            highest = Some(zi);
        }
    }

    highest
}

/// `isInPourKeepoutArea` (zone_filler.cpp:492). Free function (reads only
/// `&Board`) for the same reason as `find_highest_priority_zone`.
fn is_in_pour_keepout_area(
    board: &Board,
    bbox: &Box2I,
    item_layer: PcbLayerId,
    test_point: Vector2I,
) -> bool {
    for zone in &board.zones {
        if !zone.is_rule_area {
            continue;
        }

        if !zone_has_keepout_parameters_set(zone) {
            continue;
        }

        if !zone.do_not_allow_zone_fills {
            continue;
        }

        if !zone.layer_set.test(item_layer) {
            continue;
        }

        // Degenerate zones will cause trouble; skip them
        if zone_num_corners(zone) <= 2 {
            continue;
        }

        if !zone_bounding_box(zone).intersects(bbox) {
            continue;
        }

        if zone.poly.contains(test_point, -1, 0, false) {
            return true;
        }
    }

    false
}

/// `fill_item_dependency` (zone_filler.cpp:713). Free function (reads only
/// `&Board` + `worst_clearance`) so the DAG-build closure can run on the rayon
/// pool without capturing the `!Sync` `ZoneFiller`.
fn fill_item_dependency(
    board: &Board,
    worst_clearance: i32,
    waiter: (usize, PcbLayerId),
    dependency: (usize, PcbLayerId),
) -> bool {
    if waiter.0 == dependency.0 || waiter.1 != dependency.1 {
        return false;
    }

    let zone = &board.zones[waiter.0];
    let other = &board.zones[dependency.0];
    let layer = waiter.1;

    // (check_fill_dependency with aRequireCompletedOtherFill = true; at
    // DAG-build time nothing is filled yet, so the fill-flag test is
    // always false.)

    if other.is_rule_area {
        return false;
    }

    if zone_num_corners(other) <= 2 {
        return false;
    }

    if !other.layer_set.test(layer) {
        return false;
    }

    if higher_priority(zone, other) {
        return false;
    }

    // Same-net zones always use outlines to produce determinate results
    if same_net(other, zone) {
        return false;
    }

    let mut inflated_bbox = zone_bounding_box(zone);
    inflated_bbox.inflate(worst_clearance);

    if !inflated_bbox.intersects(&zone_bounding_box(other)) {
        return false;
    }

    // Outline()->Collide( other->Outline(), m_worstClearance )
    polysets_collide_with_clearance(&zone.poly, &other.poly, worst_clearance)
}

/// `SHAPE_POLY_SET::Collide( other, clearance )` used by the fill-dependency
/// test.
fn polysets_collide_with_clearance(a: &ShapePolySet, b: &ShapePolySet, clearance: i32) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let mut bb = b.bbox(0);
    bb.inflate(clearance);
    if !a.bbox(0).intersects(&bb) {
        return false;
    }
    for seg in b.iterate_segments_with_holes() {
        if a.collide_seg(&seg, clearance, None, None) {
            return true;
        }
    }
    for seg in a.iterate_segments_with_holes() {
        if b.collide_seg(&seg, clearance, None, None) {
            return true;
        }
    }
    false
}

/// `PCB_VIA::GetBoundingBox` — the flashed annulus extents (largest width
/// across layers around the center).
fn via_bounding_box(via: &PcbVia) -> Box2I {
    let center = via.track.start;
    let radius = via.padstack.size(PcbLayerId::FCu).x / 2;
    let mut bbox = Box2I::new(center, kicad_math::vector2d::Vector2L::new(0, 0));
    bbox.inflate(radius.max(via_drill_value(via) / 2));
    bbox
}

/// `PAD::GetBoundingBox` — bbox of the pad's effective shapes over its
/// copper layers.
fn pad_bounding_box(pad: &Pad) -> Box2I {
    let mut bbox: Option<Box2I> = None;

    let mut layers: Vec<PcbLayerId> =
        (pad.padstack.layer_set & Lset::all_cu()).iter().collect();
    if layers.is_empty() {
        layers.push(PcbLayerId::FCu);
    }

    for layer in layers {
        let shape = kicad_connectivity::effective_shape::pad_effective_shape(pad, layer);
        for s in shape.shapes() {
            let b = owned_shape_bbox(s);
            match &mut bbox {
                Some(acc) => {
                    acc.merge(&b);
                }
                None => bbox = Some(b),
            }
        }
    }

    bbox.unwrap_or_else(|| Box2I::new(pad.pos, kicad_math::vector2d::Vector2L::new(0, 0)))
}

/// Pre-compute `IsConnectedOnLayer( item, layer, {track, arc, via, pad} )`
/// for all conditionally-flashed pads/vias.
fn compute_connected_on_layer(board: &Board) -> HashSet<(String, PcbLayerId)> {
    use kicad_connectivity::effective_shape::{pad_conditionally_flashed, via_conditionally_flashed};

    let mut queries: Vec<(String, kicad_connectivity::BoardItemRef, PcbLayerId)> = Vec::new();
    let board_cu = Lset::all_cu_mask(board.design_settings.copper_layer_count());

    for (f, fp) in board.footprints.iter().enumerate() {
        for (p, pad) in fp.pads.iter().enumerate() {
            for layer in (pad.padstack.layer_set & board_cu).iter() {
                if pad_conditionally_flashed(pad, layer) {
                    queries.push((
                        pad.item.uuid.as_string(),
                        kicad_connectivity::BoardItemRef::Pad(f, p),
                        layer,
                    ));
                }
            }
        }
    }

    for (t, track) in board.tracks.iter().enumerate() {
        if let TrackItem::Via(via) = track {
            for layer in (via_layer_set(via) & board_cu).iter() {
                if via_conditionally_flashed(via, layer) {
                    queries.push((
                        via.track.item.uuid.as_string(),
                        kicad_connectivity::BoardItemRef::Via(t),
                        layer,
                    ));
                }
            }
        }
    }

    let mut out = HashSet::new();

    if queries.is_empty() {
        return out;
    }

    let conn = ConnectivityData::build(board);

    for (uuid, item, layer) in queries {
        if is_connected_on_layer_non_zone(&conn, item, layer) {
            out.insert((uuid, layer));
        }
    }

    out
}

/// `CONNECTIVITY_DATA::IsConnectedOnLayer( item, layer, { PCB_TRACE_T,
/// PCB_ARC_T, PCB_VIA_T, PCB_PAD_T } )`: like
/// `ConnectivityData::is_connected_on_layer` but restricted to the non-zone
/// item types (the stored zone fills must not count — pad.cpp:514).
fn is_connected_on_layer_non_zone(
    conn: &ConnectivityData,
    item: kicad_connectivity::BoardItemRef,
    layer: PcbLayerId,
) -> bool {
    use kicad_connectivity::BoardItemRef;

    let algo = conn.algo();
    let Some(ids) = algo.item_map.get(&item) else { return false };

    let li = if layer == PcbLayerId::BCu { i32::MAX } else { layer.as_i32() };

    for &cid in ids {
        let net = algo.list.items[cid].board_net;
        for &connected in &algo.list.items[cid].connected {
            let c = &algo.list.items[connected];
            let type_ok = matches!(
                c.parent,
                BoardItemRef::Track(_)
                    | BoardItemRef::Arc(_)
                    | BoardItemRef::Via(_)
                    | BoardItemRef::Pad(_, _)
            );
            if c.valid
                && type_ok
                && c.start_layer <= li
                && c.end_layer >= li
                && c.board_net == net
                && c.parent != item
            {
                return true;
            }
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Knockout deduplication keys (zone_filler.cpp:220-305)
// ---------------------------------------------------------------------------

/// `PAD_KNOCKOUT_KEY`.
#[derive(PartialEq, Eq, Hash)]
struct PadKnockoutKey {
    position: (i32, i32),
    effective_size: (i32, i32),
    shape: i32,
    orientation_bits: u64,
    net_code: i32,
}

impl PadKnockoutKey {
    fn new(pad: &Pad, layer: PcbLayerId) -> Option<PadKnockoutKey> {
        let pad_shape = pad.padstack.shape(layer);

        // Deduplicate coincident pads (skip custom pads - they have complex
        // shapes)
        if pad_shape == PadShape::Custom {
            return None;
        }

        let pad_size = pad.padstack.size(layer);

        let effective_size = if pad_shape == PadShape::Circle {
            // For circular pads: use max of drill and pad size
            let drill = pad.padstack.drill.size.x.max(pad.padstack.drill.size.y);
            let max_dim = pad_size.x.max(pad_size.y).max(drill);
            (max_dim, max_dim)
        } else {
            (pad_size.x, pad_size.y)
        };

        Some(PadKnockoutKey {
            position: (pad.pos.x, pad.pos.y),
            effective_size,
            shape: pad_shape as i32,
            orientation_bits: pad.padstack.orientation.as_degrees().to_bits(),
            net_code: pad.connected.net_code,
        })
    }
}

/// `VIA_KNOCKOUT_KEY`.
#[derive(PartialEq, Eq, Hash)]
struct ViaKnockoutKey {
    position: (i32, i32),
    effective_size: i32,
    net_code: i32,
}

impl ViaKnockoutKey {
    fn new(via: &PcbVia, layer: PcbLayerId) -> ViaKnockoutKey {
        let effective_size = via_drill_value(via).max(via_width(via, layer));
        ViaKnockoutKey {
            position: (via.track.start.x, via.track.start.y),
            effective_size,
            net_code: via.track.connected.net_code,
        }
    }
}

/// `TRACK_KNOCKOUT_KEY` (canonicalized endpoint order).
#[derive(PartialEq, Eq, Hash)]
struct TrackKnockoutKey {
    start: (i32, i32),
    end: (i32, i32),
    width: i32,
}

impl TrackKnockoutKey {
    fn new(start: Vector2I, end: Vector2I, width: i32) -> TrackKnockoutKey {
        if start.x < end.x || (start.x == end.x && start.y <= end.y) {
            TrackKnockoutKey { start: (start.x, start.y), end: (end.x, end.y), width }
        } else {
            TrackKnockoutKey { start: (end.x, end.y), end: (start.x, start.y), width }
        }
    }
}

/// A board item the thermal-relief / clearance machinery can reference: a pad
/// or a via.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum PadOrVia {
    /// (footprint index, pad index)
    Pad(usize, usize),
    /// track index
    Via(usize),
}

impl ZoneFiller<'_> {
    // ---------------------------------------------------------------------
    // fillSingleZone / fillCopperZone / fillNonCopperZone
    // ---------------------------------------------------------------------

    /// `ZONE_FILLER::fillSingleZone` (zone_filler.cpp:3186). Returns the new
    /// fill polys (the caller stores them), or `None` when the zone cannot be
    /// built.
    pub fn fill_single_zone(&mut self, zi: usize, layer: PcbLayerId) -> Option<ShapePolySet> {
        let board_outline =
            if self.brd_outlines_valid { Some(&self.board_outline) } else { None };

        let zone = &self.board.zones[zi];

        let result =
            build_smoothed_poly(self.board, zone, Some(zi), layer, board_outline, true)?;
        let smoothed_poly = result.smoothed;
        let max_extents = result.with_apron.unwrap_or_else(|| smoothed_poly.clone());

        if zone_is_on_copper_layer(zone) {
            self.fill_copper_zone(zi, layer, &smoothed_poly, &max_extents)
        } else {
            self.fill_non_copper_zone(zi, layer, &smoothed_poly)
        }
    }

    /// `ZONE_FILLER::fillCopperZone` (zone_filler.cpp:2708).
    fn fill_copper_zone(
        &mut self,
        zi: usize,
        layer: PcbLayerId,
        smoothed_outline: &ShapePolySet,
        max_extents: &ShapePolySet,
    ) -> Option<ShapePolySet> {
        let zone = &self.board.zones[zi];
        let half_min_width = zone.zone_min_thickness / 2;
        let epsilon = PCB_IU_SCALE.mm_to_iu(0.001);
        let min_thickness = zone.zone_min_thickness;
        let fill_mode = zone.fill_mode;

        let fast_corner_strategy = CornerStrategy::ChamferAllCorners;
        let corner_strategy = CornerStrategy::RoundAllCorners;

        let mut fill_polys = smoothed_outline.clone_drop_triangulation();

        // -----------------------------------------------------------------
        // Knockout thermal reliefs.
        let mut thermal_connection_pads: Vec<PadOrVia> = Vec::new();
        let mut no_connection_pads: Vec<(usize, usize)> = Vec::new();

        self.knockout_thermal_reliefs(
            zi,
            layer,
            &mut fill_polys,
            &mut thermal_connection_pads,
            &mut no_connection_pads,
        );

        // -----------------------------------------------------------------
        // For hatch zones, add thermal rings around pads with thermal relief.
        let mut thermal_rings = ShapePolySet::new();

        if fill_mode == ZoneFillMode::HatchPattern {
            self.build_hatch_zone_thermal_rings(
                zi,
                layer,
                smoothed_outline,
                &thermal_connection_pads,
                &mut fill_polys,
                &mut thermal_rings,
            );
        }

        // -----------------------------------------------------------------
        // Knockout electrical clearances.
        let iterative_refill = self.options.iterative_refill;
        let mut clearance_holes = ShapePolySet::new();

        self.build_copper_item_clearances(
            zi,
            layer,
            &no_connection_pads,
            &mut clearance_holes,
            !iterative_refill, /* include zone clearances only if not iterative */
        );

        if iterative_refill {
            let zone_bbox = zone_bounding_box(&self.board.zones[zi]);
            let mut added_keepout_holes = false;
            let is_teardrop = self.board.zones[zi].is_teardrop_area();

            let keepout_ids: Vec<ZoneId> = all_zone_ids(self.board);

            for id in keepout_ids {
                if is_teardrop {
                    break;
                }

                let candidate = zone_ref(self.board, id);

                if !is_zone_fill_keepout(candidate, layer, &zone_bbox) {
                    continue;
                }

                let cand_board_idx = match id {
                    ZoneId::Board(i) => Some(i),
                    ZoneId::Footprint(_, _) => None,
                };

                smoothed_poly::transform_smoothed_outline_to_polygon(
                    self.board,
                    candidate,
                    cand_board_idx,
                    &mut clearance_holes,
                    0,
                    self.max_error,
                    ErrorLoc::Outside,
                    None,
                );
                added_keepout_holes = true;
            }

            if added_keepout_holes {
                clearance_holes.simplify();
            }
        }

        // -----------------------------------------------------------------
        // Add thermal relief spokes.
        let thermal_spokes = self.build_thermal_spokes(zi, layer, &thermal_connection_pads);

        // Create a temporary zone that we can hit-test spoke-ends against.
        let mut test_areas = fill_polys.clone_drop_triangulation();
        test_areas.boolean_subtract(&clearance_holes);

        let mut zone_clearances = ShapePolySet::new();

        if iterative_refill {
            self.build_different_net_zone_clearances(zi, layer, &mut zone_clearances);

            if zone_clearances.outline_count() > 0 {
                test_areas.boolean_subtract(&zone_clearances);
            }
        }

        // Prune features that don't meet minimum-width criteria
        if half_min_width - epsilon > epsilon {
            test_areas.deflate(half_min_width - epsilon, fast_corner_strategy, self.max_error);
            test_areas.inflate(
                half_min_width - epsilon,
                fast_corner_strategy,
                self.max_error,
                false,
            );
        }

        test_areas.build_bbox_caches();

        let mut spoke_records: Vec<SpokeRecord> = Vec::new();

        for (si, (owner, spoke)) in thermal_spokes.iter().enumerate() {
            let test_pt = spoke.cpoint(3);

            // Hit-test against zone body
            if test_areas.contains(test_pt, -1, 1, true) {
                fill_polys.add_outline(spoke);
                spoke_records.push(SpokeRecord {
                    owner_uuid: *owner,
                    chain: spoke.clone(),
                    inserted: true,
                });
                continue;
            }

            // Hit-test against other spokes
            let mut inserted = false;

            for (sj, (_, other)) in thermal_spokes.iter().enumerate() {
                // Hit test in both directions to avoid interactions with
                // round-off errors. (#13316)
                if si != sj
                    && other.point_inside_chain(test_pt, 1, false)
                    && spoke.point_inside_chain(other.cpoint(3), 1, false)
                {
                    fill_polys.add_outline(spoke);
                    inserted = true;
                    break;
                }
            }

            spoke_records.push(SpokeRecord {
                owner_uuid: *owner,
                chain: spoke.clone(),
                inserted,
            });
        }

        self.spoke_records.insert((zi, layer), spoke_records);

        fill_polys.boolean_subtract(&clearance_holes);

        // -----------------------------------------------------------------
        // Prune features that don't meet minimum-width criteria
        if half_min_width - epsilon > epsilon {
            fill_polys.deflate(half_min_width - epsilon, fast_corner_strategy, self.max_error);

            // Also deflate thermal rings to match, for correct hatch hole
            // notching
            if thermal_rings.outline_count() > 0 {
                thermal_rings.deflate(
                    half_min_width - epsilon,
                    fast_corner_strategy,
                    self.max_error,
                );
            }
        }

        // Min-thickness is the web thickness.  On the other hand, a blob
        // min-thickness by min-thickness is not useful. [...] we arbitrarily
        // choose "at least 2X min-thickness on one axis".
        delete_small_islands(&mut fill_polys, min_thickness);

        // -----------------------------------------------------------------
        // Process the hatch pattern (note that we do this while deflated)
        if fill_mode == ZoneFillMode::HatchPattern {
            // NOTE(kicad parity): m_PrototypeZoneFill (project local setting)
            // is not modeled — it defaults to false.
            let mut rings_to_protect = thermal_rings.clone_drop_triangulation();
            rings_to_protect.boolean_add(&clearance_holes);

            if !self.add_hatch_fill_type_on_zone(zi, layer, &mut fill_polys, &rings_to_protect) {
                return None;
            }
        } else if fill_mode == ZoneFillMode::CopperThieving {
            if !self.add_copper_thieving_pattern(zi, layer, &mut fill_polys) {
                return None;
            }
        } else {
            // Connect nearby polygons with zero-width lines in order to
            // ensure correct re-inflation.
            fill_polys.fracture(true);
            connect_nearby_polys(&mut fill_polys, min_thickness as f64);
        }

        // -----------------------------------------------------------------
        // Finish minimum-width pruning by re-inflating
        if half_min_width - epsilon > epsilon {
            fill_polys.inflate(half_min_width - epsilon, corner_strategy, self.max_error, true);
        }

        // The deflation/inflation process can leave notches in the outline.
        // Remove these by doing a union with the original ring
        fill_polys.boolean_add(&thermal_rings);

        // -----------------------------------------------------------------
        // Ensure additive changes do not add copper outside the zone
        // boundary, inside the clearance holes, or between otherwise isolated
        // islands
        for item in &thermal_connection_pads {
            if let PadOrVia::Pad(f, p) = *item {
                let pad = &self.board.footprints[f].pads[p];
                xform::pad_transform_hole_to_polygon(
                    pad,
                    &mut clearance_holes,
                    0,
                    self.max_error,
                    ErrorLoc::Outside,
                );
            }
        }

        fill_polys.boolean_intersection(max_extents);
        fill_polys.boolean_subtract(&clearance_holes);

        // Cache the pre-knockout fill for iterative refill optimization
        // (issue 21746).
        let mut knockouts_applied = false;

        if iterative_refill {
            self.pre_knockout_fill_cache.insert((zi, layer), fill_polys.clone());

            // Reuse the zone clearances already computed for spoke endpoint
            // testing
            if zone_clearances.outline_count() > 0 {
                fill_polys.boolean_subtract(&zone_clearances);
                knockouts_applied = true;
            }
        }

        // -----------------------------------------------------------------
        // Re-prune minimum-width violations introduced by different-net zone
        // knockouts. This must run BEFORE subtracting same-net
        // higher-priority zones.
        if knockouts_applied {
            self.post_knockout_min_width_prune(zi, &mut fill_polys);
        }

        // -----------------------------------------------------------------
        // Lastly give any same-net but higher-priority zones control over
        // their own area.
        self.subtract_higher_priority_zones(zi, layer, &mut fill_polys);

        fill_polys.fracture(true);

        // SetNeedRefill( false )
        self.board.zones[zi].need_refill = false;

        Some(fill_polys)
    }

    /// `ZONE_FILLER::fillNonCopperZone` (zone_filler.cpp:3068).
    fn fill_non_copper_zone(
        &mut self,
        zi: usize,
        layer: PcbLayerId,
        smoothed_outline: &ShapePolySet,
    ) -> Option<ShapePolySet> {
        let zone_bbox = zone_bounding_box(&self.board.zones[zi]);
        let mut clearance_holes = ShapePolySet::new();

        // knockoutGraphicItem over footprint fields/graphics and board
        // drawings: knockout items with IsKnockout() on this layer.
        {
            let board: &Board = self.board;

            let knockout_text = |text: &kicad_pcb::pcb_field::PcbField,
                                 holes: &mut ShapePolySet| {
                let t = &text.text;
                if t.item.is_knockout
                    && t.item.layer == layer
                    && xform::text_bounding_box(t).intersects(&zone_bbox)
                {
                    xform::text_transform_text_to_polyset(
                        t,
                        0,
                        self.max_error,
                        ErrorLoc::Inside,
                        holes,
                    );
                }
            };

            for fp in &board.footprints {
                if let Some(r) = fp.reference_field() {
                    knockout_text(r, &mut clearance_holes);
                }
                if let Some(v) = fp.value_field() {
                    knockout_text(v, &mut clearance_holes);
                }

                for item in &fp.drawings {
                    add_knockout_if_knockout_item(
                        item,
                        layer,
                        &zone_bbox,
                        self.max_error,
                        &mut clearance_holes,
                    );
                }
            }

            for item in &board.drawings {
                add_board_knockout_if_knockout_item(
                    item,
                    layer,
                    &zone_bbox,
                    self.max_error,
                    &mut clearance_holes,
                );
            }
        }

        let mut fill_polys = smoothed_outline.clone_drop_triangulation();
        fill_polys.boolean_subtract(&clearance_holes);

        let mut keepout_holes = ShapePolySet::new();

        for id in all_zone_ids(self.board) {
            let candidate = zone_ref(self.board, id);

            if !is_zone_fill_keepout(candidate, layer, &zone_bbox) {
                continue;
            }

            append_zone_outline_without_arcs(candidate, &mut keepout_holes);
        }

        if keepout_holes.outline_count() > 0 {
            fill_polys.boolean_subtract(&keepout_holes);
        }

        let zone = &self.board.zones[zi];
        let half_min_width = zone.zone_min_thickness / 2;
        let epsilon = PCB_IU_SCALE.mm_to_iu(0.001);
        let fill_mode = zone.fill_mode;

        fill_polys.deflate(
            half_min_width - epsilon,
            CornerStrategy::ChamferAllCorners,
            self.max_error,
        );

        // Remove the non filled areas due to the hatch pattern
        if fill_mode == ZoneFillMode::HatchPattern {
            let no_thermal_rings = ShapePolySet::new();

            if !self.add_hatch_fill_type_on_zone(zi, layer, &mut fill_polys, &no_thermal_rings) {
                return None;
            }
        } else if fill_mode == ZoneFillMode::CopperThieving
            && !self.add_copper_thieving_pattern(zi, layer, &mut fill_polys)
        {
            return None;
        }

        // Re-inflate after pruning of areas that don't meet minimum-width
        // criteria
        if half_min_width - epsilon > epsilon {
            fill_polys.inflate(
                half_min_width - epsilon,
                CornerStrategy::RoundAllCorners,
                self.max_error,
                false,
            );
        }

        fill_polys.fracture(true);

        self.board.zones[zi].need_refill = false;

        Some(fill_polys)
    }
}

/// The island-extents pruning loop shared by `fillCopperZone` and
/// `postKnockoutMinWidthPrune` (zone_filler.cpp:2934 / 2667).
fn delete_small_islands(fill_polys: &mut ShapePolySet, min_thickness: i32) {
    let mut ii = fill_polys.outline_count() - 1;
    while ii >= 0 {
        let island = fill_polys.outline(ii);
        let mut island_extents: Option<Box2I> = None;

        for &pt in island.cpoints() {
            match &mut island_extents {
                Some(b) => {
                    b.merge_point(pt);
                }
                None => {
                    island_extents =
                        Some(Box2I::new(pt, kicad_math::vector2d::Vector2L::new(0, 0)));
                }
            }

            if island_extents.as_ref().map(|b| b.get_size_max()).unwrap_or(0)
                > min_thickness as i64
            {
                break;
            }
        }

        let size_max = island_extents.map(|b| b.get_size_max()).unwrap_or(0);

        if size_max < min_thickness as i64 {
            fill_polys.delete_polygon(ii);
        }

        ii -= 1;
    }
}

/// `ZONE_FILLER::connect_nearby_polys` (zone_filler.cpp:2604).
fn connect_nearby_polys(polys: &mut ShapePolySet, distance: f64) {
    if polys.outline_count() < 1 {
        return;
    }

    polys.build_bbox_caches();

    let mut vs = VertexConnector::new(&polys.bbox_from_caches(), polys, distance as i32);
    vs.find_results();

    let mut insertion_points: BTreeMap<usize, Vec<(i32, Vector2I)>> = BTreeMap::new();

    for result in vs.results() {
        let line1 = polys.outline(result.outline1 as i32);
        let line2 = polys.outline(result.outline2 as i32);

        let pt1 = line1.cpoint(result.vertex1);
        let pt2 = line2.cpoint(result.vertex2);

        // We want to insert the existing point first so that we can place the
        // new point between the two points at the same location.
        insertion_points.entry(result.outline1).or_default().push((result.vertex1, pt1));
        insertion_points.entry(result.outline1).or_default().push((result.vertex1, pt2));
    }

    for (outline, mut vertices) in insertion_points {
        // Stable sort: highest index first, insertion order preserved within
        // equal indices.
        vertices.sort_by_key(|v| std::cmp::Reverse(v.0));

        let line = polys.outline_mut(outline as i32);

        for (vertex, pt) in vertices {
            line.insert((vertex + 1) as usize, pt);
        }
    }
}

/// `fillNonCopperZone`'s `knockoutGraphicItem` for footprint drawing items.
fn add_knockout_if_knockout_item(
    item: &FootprintGraphicItem,
    layer: PcbLayerId,
    zone_bbox: &Box2I,
    max_error: i32,
    holes: &mut ShapePolySet,
) {
    match item {
        FootprintGraphicItem::Shape(s) => {
            if s.item.is_knockout
                && s.item.layer == layer
                && xform::shape_bounding_box(s).intersects(zone_bbox)
            {
                xform::shape_transform_shape_to_polygon(
                    s,
                    layer,
                    holes,
                    0,
                    max_error,
                    ErrorLoc::Outside,
                    true,
                );
            }
        }
        FootprintGraphicItem::Text(t)
            if t.item.is_knockout
                && t.item.layer == layer
                && xform::text_bounding_box(t).intersects(zone_bbox) =>
        {
            xform::text_transform_text_to_polyset(t, 0, max_error, ErrorLoc::Inside, holes);
        }
        _ => {}
    }
}

impl ZoneFiller<'_> {
    // ---------------------------------------------------------------------
    // addKnockout / knockoutThermalReliefs / buildCopperItemClearances
    // ---------------------------------------------------------------------

    /// `ZONE_FILLER::addKnockout( BOARD_ITEM*, layer, gap, holes )`
    /// (zone_filler.cpp:1578) for pads and vias.
    fn add_knockout_pad_or_via(
        &self,
        item: PadOrVia,
        layer: PcbLayerId,
        gap: i32,
        holes: &mut ShapePolySet,
    ) {
        match item {
            PadOrVia::Pad(f, p) => {
                let pad = &self.board.footprints[f].pads[p];

                if pad.padstack.shape(layer) == PadShape::Custom {
                    let mut poly = ShapePolySet::new();
                    xform::pad_transform_shape_to_polygon(
                        pad,
                        layer,
                        &mut poly,
                        gap,
                        self.max_error,
                        ErrorLoc::Outside,
                    );

                    // the pad shape in zone can be its convex hull or the
                    // shape itself
                    if pad.padstack.custom_shape_in_zone_mode == CustomShapeZoneMode::ConvexHull {
                        let mut hull: Vec<Vector2I> = Vec::new();
                        build_convex_hull_of_polyset(&mut hull, &poly);

                        holes.new_outline();
                        for pt in hull {
                            holes.append(pt);
                        }
                    } else {
                        holes.append_set(&poly);
                    }
                } else {
                    xform::pad_transform_shape_to_polygon(
                        pad,
                        layer,
                        holes,
                        gap,
                        self.max_error,
                        ErrorLoc::Outside,
                    );
                }
            }
            PadOrVia::Via(t) => {
                if let TrackItem::Via(via) = &self.board.tracks[t] {
                    xform::via_transform_shape_to_polygon(
                        via,
                        layer,
                        holes,
                        gap,
                        self.max_error,
                        ErrorLoc::Outside,
                    );
                }
            }
        }
    }

    /// `ZONE_FILLER::knockoutThermalReliefs` (zone_filler.cpp:1689).
    fn knockout_thermal_reliefs(
        &mut self,
        zi: usize,
        layer: PcbLayerId,
        fill: &mut ShapePolySet,
        thermal_connection_pads: &mut Vec<PadOrVia>,
        no_connection_pads: &mut Vec<(usize, usize)>,
    ) {
        let mut holes = ShapePolySet::new();

        let mut processed_pads: HashSet<PadKnockoutKey> = HashSet::new();
        let mut processed_vias: HashSet<ViaKnockoutKey> = HashSet::new();

        let zone_bbox = zone_bounding_box(&self.board.zones[zi]);
        let zone_netcode = self.board.zones[zi].connected.net_code;
        let zone_is_teardrop = self.board.zones[zi].is_teardrop_area();
        let zone_fill_mode = self.board.zones[zi].fill_mode;
        let zone_uuid = self.board.zones[zi].item.uuid.as_string();
        let zone_local_clearance = self.board.zones[zi].zone_clearance;

        let fp_count = self.board.footprints.len();

        for f in 0..fp_count {
            let pad_count = self.board.footprints[f].pads.len();

            for p in 0..pad_count {
                let pad = &self.board.footprints[f].pads[p];

                // NPTH pads with a drill hole affect all copper layers even
                // when they carry no copper on that layer.
                let npth_with_hole =
                    pad.attribute == PadAttrib::Npth && pad.padstack.drill.size.x > 0;

                if !pad_is_on_layer(pad, layer) && !npth_with_hole {
                    continue;
                }

                let mut pad_bbox = pad_bounding_box(pad);
                pad_bbox.inflate(self.worst_clearance);

                if !pad_bbox.intersects(&zone_bbox) {
                    continue;
                }

                // Deduplicate coincident pads
                if let Some(key) = PadKnockoutKey::new(pad, layer) {
                    if !processed_pads.insert(key) {
                        continue;
                    }
                }

                let mut no_connection = pad.connected.net_code != zone_netcode;

                if !zone_is_teardrop
                    && (zone_netcode == 0
                        || pad.zone_layer_overrides.get(&layer)
                            == Some(&ZoneLayerOverride::ForceNoZoneConnection))
                {
                    no_connection = true;
                }

                // NOTE(kicad parity): IsBackdrilledOrPostMachined is not
                // modeled (padstack post-machining is not in the data model
                // for pads on released formats).

                if no_connection {
                    // collect these for knockout in buildCopperItemClearances()
                    no_connection_pads.push((f, p));
                    continue;
                }

                let pad_uuid = self.board.footprints[f].pads[p].item.uuid.as_string();
                let pad_item = self.drc_item_by_uuid(&pad_uuid).cloned();
                let zone_item = self.drc_item_by_uuid(&zone_uuid).cloned();

                // For hatch zones, respect the zone connection type just like
                // solid zones (zone_filler.cpp:1778).
                if zone_fill_mode == ZoneFillMode::HatchPattern {
                    let mut connection = self.eval_zone_connection(
                        pad_item.as_ref(),
                        zone_item.as_ref(),
                        Some((f, p)),
                        &self.board.zones[zi],
                        layer,
                    );

                    if connection == ZoneConnection::Thermal
                        && !self.pad_can_flash_layer(f, p, layer)
                    {
                        connection = ZoneConnection::None;
                    }

                    match connection {
                        ZoneConnection::Thermal => {
                            let pad = &self.board.footprints[f].pads[p];
                            let pad_shape = kicad_connectivity::effective_shape::
                                pad_effective_shape(pad, layer);

                            if fill_collides_with_shapes(fill, pad_shape.shapes()) {
                                let thermal_gap = self
                                    .eval_rules(
                                        DrcConstraintType::ThermalReliefGap,
                                        pad_item.as_ref(),
                                        zone_item.as_ref(),
                                        Some((f, p)),
                                        Some(&self.board.zones[zi]),
                                        layer,
                                    )
                                    .value
                                    .min();

                                thermal_connection_pads.push(PadOrVia::Pad(f, p));
                                self.add_knockout_pad_or_via(
                                    PadOrVia::Pad(f, p),
                                    layer,
                                    thermal_gap,
                                    &mut holes,
                                );
                            }
                        }
                        ZoneConnection::None => {
                            no_connection_pads.push((f, p));
                        }
                        _ => {}
                    }

                    continue;
                }

                let connection = if zone_is_teardrop {
                    ZoneConnection::Full
                } else {
                    self.eval_zone_connection(
                        pad_item.as_ref(),
                        zone_item.as_ref(),
                        Some((f, p)),
                        &self.board.zones[zi],
                        layer,
                    )
                };

                let connection = if connection == ZoneConnection::Thermal
                    && !self.pad_can_flash_layer(f, p, layer)
                {
                    ZoneConnection::None
                } else {
                    connection
                };

                match connection {
                    ZoneConnection::Thermal => {
                        let pad = &self.board.footprints[f].pads[p];
                        let pad_shape =
                            kicad_connectivity::effective_shape::pad_effective_shape(pad, layer);

                        if fill_collides_with_shapes(fill, pad_shape.shapes()) {
                            let pad_clearance = self
                                .eval_rules(
                                    DrcConstraintType::ThermalReliefGap,
                                    pad_item.as_ref(),
                                    zone_item.as_ref(),
                                    Some((f, p)),
                                    Some(&self.board.zones[zi]),
                                    layer,
                                )
                                .value
                                .min();

                            thermal_connection_pads.push(PadOrVia::Pad(f, p));
                            self.add_knockout_pad_or_via(
                                PadOrVia::Pad(f, p),
                                layer,
                                pad_clearance,
                                &mut holes,
                            );
                        }
                    }
                    ZoneConnection::None => {
                        let c = self.eval_rules(
                            DrcConstraintType::PhysicalClearance,
                            pad_item.as_ref(),
                            zone_item.as_ref(),
                            None,
                            None,
                            layer,
                        );

                        let mut pad_clearance = if c.value.min() > zone_local_clearance {
                            c.value.min()
                        } else {
                            zone_local_clearance
                        };

                        if self.pad_flash_layer(f, p, layer) {
                            self.add_knockout_pad_or_via(
                                PadOrVia::Pad(f, p),
                                layer,
                                pad_clearance,
                                &mut holes,
                            );
                        } else if self.board.footprints[f].pads[p].padstack.drill.size.x > 0 {
                            let ch = self.eval_rules(
                                DrcConstraintType::PhysicalHoleClearance,
                                pad_item.as_ref(),
                                zone_item.as_ref(),
                                None,
                                None,
                                layer,
                            );

                            if ch.value.min() > pad_clearance {
                                pad_clearance = ch.value.min();
                            }

                            let pad = &self.board.footprints[f].pads[p];
                            xform::pad_transform_hole_to_polygon(
                                pad,
                                &mut holes,
                                pad_clearance,
                                self.max_error,
                                ErrorLoc::Outside,
                            );
                        }
                    }
                    _ => {
                        // No knockout
                        continue;
                    }
                }
            }
        }

        // For hatch zones, vias also need thermal treatment
        // (zone_filler.cpp:1886).
        if zone_fill_mode == ZoneFillMode::HatchPattern {
            let track_count = self.board.tracks.len();

            for t in 0..track_count {
                let TrackItem::Via(via) = &self.board.tracks[t] else { continue };

                if !via_is_on_layer(via, layer) {
                    continue;
                }

                let mut via_bbox = via_bounding_box(via);
                via_bbox.inflate(self.worst_clearance);

                if !via_bbox.intersects(&zone_bbox) {
                    continue;
                }

                // Deduplicate coincident vias
                let key = ViaKnockoutKey::new(via, layer);
                if !processed_vias.insert(key) {
                    continue;
                }

                let mut no_connection = via.track.connected.net_code != zone_netcode
                    || (via.padstack.unconnected_layer_mode == UnconnectedLayerMode::StartEndOnly
                        && Some(layer) != via.padstack.drill.start
                        && Some(layer) != via.padstack.drill.end);

                if via.zone_layer_overrides.get(&layer)
                    == Some(&ZoneLayerOverride::ForceNoZoneConnection)
                {
                    no_connection = true;
                }

                // NOTE(kicad parity): via backdrill/post-machining knockouts
                // are not modeled (not present in released file formats).

                if no_connection {
                    continue;
                }

                let via_uuid = via.track.item.uuid.as_string();
                let via_item = self.drc_item_by_uuid(&via_uuid).cloned();
                let zone_item = self.drc_item_by_uuid(&zone_uuid).cloned();

                let connection = self.eval_zone_connection(
                    via_item.as_ref(),
                    zone_item.as_ref(),
                    None,
                    &self.board.zones[zi],
                    layer,
                );

                match connection {
                    ZoneConnection::Thermal => {
                        let thermal_gap = self
                            .eval_rules(
                                DrcConstraintType::ThermalReliefGap,
                                via_item.as_ref(),
                                zone_item.as_ref(),
                                None,
                                Some(&self.board.zones[zi]),
                                layer,
                            )
                            .value
                            .min();

                        // Only force thermal if the via is small enough to be
                        // isolated in a hatch hole.
                        if thermal_gap > 0 {
                            thermal_connection_pads.push(PadOrVia::Via(t));
                            self.add_knockout_pad_or_via(
                                PadOrVia::Via(t),
                                layer,
                                thermal_gap,
                                &mut holes,
                            );
                        }
                    }
                    _ => {
                        // NONE handled by buildCopperItemClearances; FULL no
                        // knockout.
                    }
                }
            }
        }

        let _ = zone_local_clearance;
        fill.boolean_subtract(&holes);
    }

    /// `ZONE_FILLER::buildCopperItemClearances` (zone_filler.cpp:2004).
    fn build_copper_item_clearances(
        &self,
        zi: usize,
        layer: PcbLayerId,
        no_connection_pads: &[(usize, usize)],
        holes: &mut ShapePolySet,
        include_zone_clearances: bool,
    ) {
        let zone = &self.board.zones[zi];
        let zone_uuid = zone.item.uuid.as_string();
        let zone_netcode = zone.connected.net_code;
        let zone_is_teardrop = zone.is_teardrop_area();
        let zone_item = self.drc_item_by_uuid(&zone_uuid).cloned();

        let mut processed_pads: HashSet<PadKnockoutKey> = HashSet::new();
        let mut processed_vias: HashSet<ViaKnockoutKey> = HashSet::new();
        let mut processed_tracks: HashSet<TrackKnockoutKey> = HashSet::new();

        // A small extra clearance to be sure actual track clearances are not
        // smaller than requested clearance due to many approximations.
        let extra_margin = extra_clearance();

        let mut zone_bbox = zone_bounding_box(zone);
        zone_bbox.inflate(self.worst_clearance + extra_margin);

        // ---- Add non-connected pad clearances ----

        for &(f, p) in no_connection_pads {
            let pad = &self.board.footprints[f].pads[p];

            if let Some(key) = PadKnockoutKey::new(pad, layer) {
                if !processed_pads.insert(key) {
                    continue;
                }
            }

            self.knockout_pad_clearance(zi, zone_item.as_ref(), f, p, layer, extra_margin, holes);
        }

        // ---- Add non-connected track clearances ----

        for (t, track) in self.board.tracks.iter().enumerate() {
            if !track_is_on_layer(track, layer) {
                continue;
            }

            match track {
                TrackItem::Via(via) => {
                    let key = ViaKnockoutKey::new(via, layer);
                    if !processed_vias.insert(key) {
                        continue;
                    }
                }
                TrackItem::Track(tr) => {
                    let key = TrackKnockoutKey::new(tr.start, tr.end, tr.width);
                    if !processed_tracks.insert(key) {
                        continue;
                    }
                }
                TrackItem::Arc(arc) => {
                    let key =
                        TrackKnockoutKey::new(arc.track.start, arc.track.end, arc.track.width);
                    if !processed_tracks.insert(key) {
                        continue;
                    }
                }
            }

            self.knockout_track_clearance(
                zi,
                zone_item.as_ref(),
                t,
                layer,
                &zone_bbox,
                extra_margin,
                zone_netcode,
                zone_is_teardrop,
                holes,
            );
        }

        // ---- Add graphic item clearances ----

        for (f, fp) in self.board.footprints.iter().enumerate() {
            self.knockout_courtyard_clearance(zone_item.as_ref(), f, layer, &zone_bbox, holes);

            if let Some(r) = fp.reference_field() {
                self.knockout_text_clearance(
                    zone_item.as_ref(),
                    &r.text,
                    layer,
                    &zone_bbox,
                    extra_margin,
                    zone_netcode,
                    zone_is_teardrop,
                    holes,
                );
            }
            if let Some(v) = fp.value_field() {
                self.knockout_text_clearance(
                    zone_item.as_ref(),
                    &v.text,
                    layer,
                    &zone_bbox,
                    extra_margin,
                    zone_netcode,
                    zone_is_teardrop,
                    holes,
                );
            }

            // Don't knock out holes for graphic items which implement a
            // net-tie to the zone's net on the layer being filled.
            let mut allowed_net_tie_pads: Vec<usize> = Vec::new();

            if !fp.net_tie_pad_groups.is_empty() {
                let groups = net_tie_groups(fp);

                for (p, pad) in fp.pads.iter().enumerate() {
                    let mut same_net = pad.connected.net_code == zone_netcode;

                    if !zone_is_teardrop && zone_netcode == 0 {
                        same_net = false;
                    }

                    if same_net {
                        if pad_is_on_layer(pad, layer) && !allowed_net_tie_pads.contains(&p) {
                            allowed_net_tie_pads.push(p);
                        }

                        // GetNetTiePads( pad ): pads in the same group.
                        if let Some(&g) = groups.get(pad.number.as_str()) {
                            for (p2, pad2) in fp.pads.iter().enumerate() {
                                if p2 != p
                                    && groups.get(pad2.number.as_str()) == Some(&g)
                                    && pad_is_on_layer(pad2, layer)
                                    && !allowed_net_tie_pads.contains(&p2)
                                {
                                    allowed_net_tie_pads.push(p2);
                                }
                            }
                        }
                    }
                }
            }

            for item in &fp.drawings {
                let item_bbox = footprint_item_bounding_box(item);

                if !zone_bbox.intersects(&item_bbox) {
                    continue;
                }

                let mut skip_item = false;

                if footprint_item_is_on_layer(item, layer) {
                    if let FootprintGraphicItem::Shape(s) = item {
                        let item_shape =
                            kicad_connectivity::effective_shape::pcb_shape_effective_shape(s);

                        for &p in &allowed_net_tie_pads {
                            let pad = &fp.pads[p];

                            if pad_bounding_box(pad).intersects(&item_bbox) {
                                let pad_shape = kicad_connectivity::effective_shape::
                                    pad_effective_shape(pad, layer);

                                if pad_shape.collide(&item_shape, 0) {
                                    skip_item = true;
                                    break;
                                }
                            }
                        }
                    }
                }

                if !skip_item {
                    self.knockout_footprint_graphic_clearance(
                        zone_item.as_ref(),
                        f,
                        item,
                        layer,
                        &zone_bbox,
                        extra_margin,
                        zone_netcode,
                        zone_is_teardrop,
                        holes,
                    );
                }
            }
        }

        for item in &self.board.drawings {
            self.knockout_board_graphic_clearance(
                zone_item.as_ref(),
                item,
                layer,
                &zone_bbox,
                extra_margin,
                zone_netcode,
                zone_is_teardrop,
                holes,
            );
        }

        // ---- Add non-connected zone clearances ----

        if include_zone_clearances {
            for id in all_zone_ids(self.board) {
                self.knockout_zone_clearance(
                    zi,
                    zone_item.as_ref(),
                    id,
                    layer,
                    &zone_bbox,
                    extra_margin,
                    holes,
                );
            }
        }

        holes.simplify();
    }

    /// `knockoutPadClearance` (zone_filler.cpp:2047).
    #[allow(clippy::too_many_arguments)]
    fn knockout_pad_clearance(
        &self,
        zi: usize,
        zone_item: Option<&DrcItem>,
        f: usize,
        p: usize,
        layer: PcbLayerId,
        extra_margin: i32,
        holes: &mut ShapePolySet,
    ) {
        let pad = &self.board.footprints[f].pads[p];
        let pad_uuid = pad.item.uuid.as_string();
        let pad_item = self.drc_item_by_uuid(&pad_uuid).cloned();
        let _ = zi;

        let init_gap = self.eval_rules_for_items(
            DrcConstraintType::PhysicalClearance,
            zone_item,
            pad_item.as_ref(),
            None,
            None,
            layer,
        );
        let mut gap = init_gap;

        let has_hole = pad.padstack.drill.size.x > 0;
        let flash_layer = self.pad_flash_layer(f, p, layer);
        let plated_hole = has_hole && pad.attribute == PadAttrib::Pth;

        if flash_layer || plated_hole {
            gap = gap.max(self.eval_rules_for_items(
                DrcConstraintType::Clearance,
                zone_item,
                pad_item.as_ref(),
                None,
                None,
                layer,
            ));
        }

        if flash_layer && gap >= 0 {
            self.add_knockout_pad_or_via(
                PadOrVia::Pad(f, p),
                layer,
                gap + extra_margin,
                holes,
            );
        }

        if has_hole {
            // NPTH do not need copper clearance gaps to their holes
            if pad.attribute == PadAttrib::Npth {
                gap = init_gap;
            }

            gap = gap.max(self.eval_rules_for_items(
                DrcConstraintType::PhysicalHoleClearance,
                zone_item,
                pad_item.as_ref(),
                None,
                None,
                layer,
            ));

            gap = gap.max(self.eval_rules_for_items(
                DrcConstraintType::HoleClearance,
                zone_item,
                pad_item.as_ref(),
                None,
                None,
                layer,
            ));

            // Oblong NPTH holes are milled rather than drilled, so they need
            // edge clearance in addition to hole clearance
            if pad.attribute == PadAttrib::Npth
                && pad.padstack.drill.size.x != pad.padstack.drill.size.y
            {
                gap = gap.max(self.eval_rules_for_items(
                    DrcConstraintType::EdgeClearance,
                    zone_item,
                    pad_item.as_ref(),
                    None,
                    None,
                    layer,
                ));
            }

            if gap >= 0 {
                let pad = &self.board.footprints[f].pads[p];
                xform::pad_transform_hole_to_polygon(
                    pad,
                    holes,
                    gap + extra_margin,
                    self.max_error,
                    ErrorLoc::Outside,
                );
            }
        }

        // NOTE(kicad parity): backdrill/post-machining knockouts not modeled.
    }

    /// `knockoutTrackClearance` (zone_filler.cpp:2163).
    #[allow(clippy::too_many_arguments)]
    fn knockout_track_clearance(
        &self,
        zi: usize,
        zone_item: Option<&DrcItem>,
        t: usize,
        layer: PcbLayerId,
        zone_bbox: &Box2I,
        extra_margin: i32,
        zone_netcode: i32,
        zone_is_teardrop: bool,
        holes: &mut ShapePolySet,
    ) {
        let _ = zi;
        let track = &self.board.tracks[t];

        if !track_bounding_box(track).intersects(zone_bbox) {
            return;
        }

        let (track_uuid, track_netcode) = match track {
            TrackItem::Track(tr) => (tr.item.uuid.as_string(), tr.connected.net_code),
            TrackItem::Arc(a) => (a.track.item.uuid.as_string(), a.track.connected.net_code),
            TrackItem::Via(v) => {
                (v.track.item.uuid.as_string(), v.track.connected.net_code)
            }
        };

        let track_item = self.drc_item_by_uuid(&track_uuid).cloned();

        let mut same_net = track_netcode == zone_netcode;

        if !zone_is_teardrop && zone_netcode == 0 {
            same_net = false;
        }

        let mut gap = self.eval_rules_for_items(
            DrcConstraintType::PhysicalClearance,
            zone_item,
            track_item.as_ref(),
            None,
            None,
            layer,
        );

        if let TrackItem::Via(via) = track {
            if via.zone_layer_overrides.get(&layer)
                == Some(&ZoneLayerOverride::ForceNoZoneConnection)
            {
                same_net = false;
            }
        }

        if !same_net {
            gap = gap.max(self.eval_rules_for_items(
                DrcConstraintType::Clearance,
                zone_item,
                track_item.as_ref(),
                None,
                None,
                layer,
            ));
        }

        match track {
            TrackItem::Via(via) => {
                if self.via_flash_layer(via, layer) && gap > 0 {
                    xform::via_transform_shape_to_polygon(
                        via,
                        layer,
                        holes,
                        gap + extra_margin,
                        self.max_error,
                        ErrorLoc::Outside,
                    );
                }

                gap = gap.max(self.eval_rules_for_items(
                    DrcConstraintType::PhysicalHoleClearance,
                    zone_item,
                    track_item.as_ref(),
                    None,
                    None,
                    layer,
                ));

                if !same_net {
                    gap = gap.max(self.eval_rules_for_items(
                        DrcConstraintType::HoleClearance,
                        zone_item,
                        track_item.as_ref(),
                        None,
                        None,
                        layer,
                    ));
                }

                if gap >= 0 {
                    let radius = via_drill_value(via) / 2;

                    transform_circle_to_polygon(
                        holes,
                        via.track.start,
                        radius + gap + extra_margin,
                        self.max_error,
                        ErrorLoc::Outside,
                        0,
                    );
                }

                // NOTE(kicad parity): backdrill/post-machining knockouts not
                // modeled.
            }
            TrackItem::Track(tr) => {
                if gap >= 0 {
                    xform::track_transform_shape_to_polygon(
                        tr,
                        holes,
                        gap + extra_margin,
                        self.max_error,
                        ErrorLoc::Outside,
                    );
                }
            }
            TrackItem::Arc(arc) => {
                if gap >= 0 {
                    xform::arc_transform_shape_to_polygon(
                        arc,
                        holes,
                        gap + extra_margin,
                        self.max_error,
                        ErrorLoc::Outside,
                    );
                }
            }
        }
    }
}

impl ZoneFiller<'_> {
    /// `knockoutCourtyardClearance` (zone_filler.cpp:2335).
    fn knockout_courtyard_clearance(
        &self,
        zone_item: Option<&DrcItem>,
        f: usize,
        layer: PcbLayerId,
        zone_bbox: &Box2I,
        holes: &mut ShapePolySet,
    ) {
        let fp = &self.board.footprints[f];
        let fp_uuid = fp.item.uuid.as_string();

        // Snapshot footprint meta carries the chained courtyards.
        let Some(meta) = self.snapshot.footprints.iter().find(|m| m.uuid == fp_uuid) else {
            return;
        };

        // FOOTPRINT::GetBoundingBox().Intersects( zone_boundingbox ) — use the
        // courtyard bbox union with pads as a conservative equivalent.
        // NOTE(kicad parity): we approximate the footprint bbox by the
        // courtyard bbox; an empty courtyard never knocks out anything, so
        // only the (gap rule + empty bbox) edge differs and both produce no
        // knockout.
        let fp_item = self.make_footprint_drc_item(f, &fp_uuid);

        let gap = self.eval_rules_for_items(
            DrcConstraintType::PhysicalClearance,
            zone_item,
            Some(&fp_item),
            None,
            None,
            layer,
        );

        // For internal copper layers use the footprint's own layer to select
        // the courtyard (issue: GetCourtyard(layer) always returns front for
        // inner layers).
        let courtyard_side = if layer.is_copper()
            && layer != PcbLayerId::FCu
            && layer != PcbLayerId::BCu
        {
            fp.item.layer
        } else {
            layer
        };

        let courtyard = if courtyard_side == PcbLayerId::BCrtYd
            || courtyard_side == PcbLayerId::BCu
            || (courtyard_side != PcbLayerId::FCu && fp.is_flipped())
        {
            &meta.courtyard_back
        } else {
            &meta.courtyard_front
        };

        if courtyard.outline_count() == 0 {
            return;
        }

        if !courtyard.bbox(0).intersects(zone_bbox) {
            return;
        }

        match gap.cmp(&0) {
            std::cmp::Ordering::Equal => {
                holes.append_set(courtyard);
            }
            std::cmp::Ordering::Greater => {
                let mut hole = courtyard.clone_drop_triangulation();
                hole.inflate(gap, CornerStrategy::RoundAllCorners, self.max_error, false);
                holes.append_set(&hole);
            }
            std::cmp::Ordering::Less => {}
        }
    }

    /// `knockoutGraphicClearance` (zone_filler.cpp:2289) for a PCB_TEXT (used
    /// for footprint reference/value fields too).
    #[allow(clippy::too_many_arguments)]
    fn knockout_text_clearance(
        &self,
        zone_item: Option<&DrcItem>,
        text: &kicad_pcb::pcb_text::PcbText,
        layer: PcbLayerId,
        zone_bbox: &Box2I,
        extra_margin: i32,
        zone_netcode: i32,
        zone_is_teardrop: bool,
        holes: &mut ShapePolySet,
    ) {
        let _ = (zone_netcode, zone_is_teardrop);

        let item_layer = text.item.layer;
        let on_layer = item_layer == layer;
        let on_edge = item_layer == PcbLayerId::EdgeCuts;
        let on_margin = item_layer == PcbLayerId::Margin;

        if !(on_layer || on_edge || on_margin) {
            return;
        }

        if !xform::text_bounding_box(text).intersects(zone_bbox) {
            return;
        }

        let text_uuid = text.item.uuid.as_string();
        let text_item = self.drc_item_by_uuid(&text_uuid).cloned();

        let mut gap = self.eval_rules_for_items(
            DrcConstraintType::PhysicalClearance,
            zone_item,
            text_item.as_ref(),
            None,
            None,
            layer,
        );

        if on_layer {
            // texts are never same-net
            gap = gap.max(self.eval_rules_for_items(
                DrcConstraintType::Clearance,
                zone_item,
                text_item.as_ref(),
                None,
                None,
                layer,
            ));
        } else {
            gap = gap.max(self.eval_rules_for_items(
                DrcConstraintType::EdgeClearance,
                zone_item,
                text_item.as_ref(),
                None,
                None,
                layer,
            ));
        }

        if gap >= 0 {
            let gap = gap + extra_margin;

            // addKnockout( PCB_TEXT ): visible check, knockout-text special
            // case.
            if text.text.visible {
                if text.item.is_knockout {
                    xform::text_transform_text_to_polyset_ignore_knockout(
                        text,
                        0,
                        self.max_error,
                        ErrorLoc::Inside,
                        holes,
                    );
                } else {
                    xform::text_transform_shape_to_polygon(
                        text,
                        holes,
                        gap,
                        self.max_error,
                        ErrorLoc::Outside,
                    );
                }
            }
        }
    }

    /// `knockoutGraphicClearance` for footprint drawing items.
    #[allow(clippy::too_many_arguments)]
    fn knockout_footprint_graphic_clearance(
        &self,
        zone_item: Option<&DrcItem>,
        f: usize,
        item: &FootprintGraphicItem,
        layer: PcbLayerId,
        zone_bbox: &Box2I,
        extra_margin: i32,
        zone_netcode: i32,
        zone_is_teardrop: bool,
        holes: &mut ShapePolySet,
    ) {
        let _ = f;
        match item {
            FootprintGraphicItem::Shape(s) => {
                self.knockout_shape_clearance(
                    zone_item,
                    s,
                    layer,
                    zone_bbox,
                    extra_margin,
                    zone_netcode,
                    zone_is_teardrop,
                    holes,
                );
            }
            FootprintGraphicItem::Text(t) => {
                self.knockout_text_clearance(
                    zone_item,
                    t,
                    layer,
                    zone_bbox,
                    extra_margin,
                    zone_netcode,
                    zone_is_teardrop,
                    holes,
                );
            }
            FootprintGraphicItem::Textbox(tb) => {
                self.knockout_textbox_clearance(
                    zone_item,
                    tb,
                    layer,
                    zone_bbox,
                    extra_margin,
                    holes,
                );
            }
            FootprintGraphicItem::DimAligned(_)
            | FootprintGraphicItem::DimOrthogonal(_)
            | FootprintGraphicItem::DimRadial(_)
            | FootprintGraphicItem::DimLeader(_)
            | FootprintGraphicItem::DimCenter(_) => {
                // Dimensions in footprints: same dispatch as board dimensions.
                self.knockout_fp_dimension_clearance(
                    zone_item,
                    item,
                    layer,
                    zone_bbox,
                    extra_margin,
                    holes,
                );
            }
            _ => {}
        }
    }

    /// `knockoutGraphicClearance` for board drawings.
    #[allow(clippy::too_many_arguments)]
    fn knockout_board_graphic_clearance(
        &self,
        zone_item: Option<&DrcItem>,
        item: &BoardDrawingItem,
        layer: PcbLayerId,
        zone_bbox: &Box2I,
        extra_margin: i32,
        zone_netcode: i32,
        zone_is_teardrop: bool,
        holes: &mut ShapePolySet,
    ) {
        match item {
            BoardDrawingItem::Shape(s) => {
                self.knockout_shape_clearance(
                    zone_item,
                    s,
                    layer,
                    zone_bbox,
                    extra_margin,
                    zone_netcode,
                    zone_is_teardrop,
                    holes,
                );
            }
            BoardDrawingItem::Text(t) => {
                self.knockout_text_clearance(
                    zone_item,
                    t,
                    layer,
                    zone_bbox,
                    extra_margin,
                    zone_netcode,
                    zone_is_teardrop,
                    holes,
                );
            }
            BoardDrawingItem::Textbox(tb) => {
                self.knockout_textbox_clearance(
                    zone_item,
                    tb,
                    layer,
                    zone_bbox,
                    extra_margin,
                    holes,
                );
            }
            BoardDrawingItem::Table(table) => {
                self.knockout_table_clearance(
                    zone_item,
                    table,
                    layer,
                    zone_bbox,
                    extra_margin,
                    holes,
                );
            }
            BoardDrawingItem::Target(target) => {
                self.knockout_target_clearance(
                    zone_item,
                    target,
                    layer,
                    zone_bbox,
                    extra_margin,
                    holes,
                );
            }
            BoardDrawingItem::DimAligned(_)
            | BoardDrawingItem::DimOrthogonal(_)
            | BoardDrawingItem::DimRadial(_)
            | BoardDrawingItem::DimLeader(_)
            | BoardDrawingItem::DimCenter(_) => {
                self.knockout_dimension_clearance(
                    zone_item,
                    item,
                    layer,
                    zone_bbox,
                    extra_margin,
                    holes,
                );
            }
            _ => {
                // PCB_BARCODE: NOTE(kicad parity): barcode geometry is not
                // modeled. ReferenceImage/Point are not knocked out in C++.
            }
        }
    }

    /// Common gap resolution for a graphic item (the body of
    /// `knockoutGraphicClearance`).
    #[allow(clippy::too_many_arguments)]
    fn graphic_gap(
        &self,
        zone_item: Option<&DrcItem>,
        item_uuid: &str,
        item_layer: PcbLayerId,
        same_net: bool,
        layer: PcbLayerId,
    ) -> (i32, bool) {
        let on_layer = item_layer == layer;
        let on_edge = item_layer == PcbLayerId::EdgeCuts;
        let on_margin = item_layer == PcbLayerId::Margin;

        let g_item = self.drc_item_by_uuid(item_uuid).cloned();

        let mut ignore_line_widths = false;
        let mut gap = self.eval_rules_for_items(
            DrcConstraintType::PhysicalClearance,
            zone_item,
            g_item.as_ref(),
            None,
            None,
            layer,
        );

        if on_layer && !same_net {
            gap = gap.max(self.eval_rules_for_items(
                DrcConstraintType::Clearance,
                zone_item,
                g_item.as_ref(),
                None,
                None,
                layer,
            ));
        } else if on_edge {
            gap = gap.max(self.eval_rules_for_items(
                DrcConstraintType::EdgeClearance,
                zone_item,
                g_item.as_ref(),
                None,
                None,
                layer,
            ));
            ignore_line_widths = true;
        } else if on_margin {
            gap = gap.max(self.eval_rules_for_items(
                DrcConstraintType::EdgeClearance,
                zone_item,
                g_item.as_ref(),
                None,
                None,
                layer,
            ));
        }

        (gap, ignore_line_widths)
    }

    #[allow(clippy::too_many_arguments)]
    fn knockout_shape_clearance(
        &self,
        zone_item: Option<&DrcItem>,
        shape: &kicad_pcb::pcb_shape::PcbShape,
        layer: PcbLayerId,
        zone_bbox: &Box2I,
        extra_margin: i32,
        zone_netcode: i32,
        zone_is_teardrop: bool,
        holes: &mut ShapePolySet,
    ) {
        let mut same_net = shape.connected.net_code == zone_netcode;

        if !zone_is_teardrop && zone_netcode == 0 {
            same_net = false;
        }

        let item_layer = shape.item.layer;

        // An item on the Edge_Cuts or Margin is always seen as on any layer
        if !(item_layer == layer
            || item_layer == PcbLayerId::EdgeCuts
            || item_layer == PcbLayerId::Margin)
        {
            return;
        }

        if !xform::shape_bounding_box(shape).intersects(zone_bbox) {
            return;
        }

        let (gap, ignore_line_widths) = self.graphic_gap(
            zone_item,
            &shape.item.uuid.as_string(),
            item_layer,
            same_net,
            layer,
        );

        if gap >= 0 {
            xform::shape_transform_shape_to_polygon(
                shape,
                layer,
                holes,
                gap + extra_margin,
                self.max_error,
                ErrorLoc::Outside,
                ignore_line_widths,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn knockout_textbox_clearance(
        &self,
        zone_item: Option<&DrcItem>,
        tb: &kicad_pcb::pcb_textbox::PcbTextbox,
        layer: PcbLayerId,
        zone_bbox: &Box2I,
        extra_margin: i32,
        holes: &mut ShapePolySet,
    ) {
        let item_layer = tb.shape.item.layer;

        if !(item_layer == layer
            || item_layer == PcbLayerId::EdgeCuts
            || item_layer == PcbLayerId::Margin)
        {
            return;
        }

        if !xform::textbox_bounding_box(tb).intersects(zone_bbox) {
            return;
        }

        let (gap, ignore_line_widths) = self.graphic_gap(
            zone_item,
            &tb.shape.item.uuid.as_string(),
            item_layer,
            false,
            layer,
        );

        if gap >= 0 {
            xform::textbox_transform_shape_to_polygon(
                tb,
                layer,
                holes,
                gap + extra_margin,
                self.max_error,
                ErrorLoc::Outside,
                ignore_line_widths,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn knockout_table_clearance(
        &self,
        zone_item: Option<&DrcItem>,
        table: &kicad_pcb::pcb_table::PcbTable,
        layer: PcbLayerId,
        zone_bbox: &Box2I,
        extra_margin: i32,
        holes: &mut ShapePolySet,
    ) {
        let item_layer = xform::table_layer(table);

        if !(item_layer == layer
            || item_layer == PcbLayerId::EdgeCuts
            || item_layer == PcbLayerId::Margin)
        {
            return;
        }

        if !xform::table_bounding_box(table).intersects(zone_bbox) {
            return;
        }

        let (gap, ignore_line_widths) = self.graphic_gap(
            zone_item,
            &xform::table_uuid(table),
            item_layer,
            false,
            layer,
        );

        if gap >= 0 {
            xform::table_transform_shape_to_polygon(
                table,
                layer,
                holes,
                gap + extra_margin,
                self.max_error,
                ErrorLoc::Outside,
                ignore_line_widths,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn knockout_target_clearance(
        &self,
        zone_item: Option<&DrcItem>,
        target: &kicad_pcb::pcb_target::PcbTarget,
        layer: PcbLayerId,
        zone_bbox: &Box2I,
        extra_margin: i32,
        holes: &mut ShapePolySet,
    ) {
        let item_layer = target.item.layer;

        if !(item_layer == layer
            || item_layer == PcbLayerId::EdgeCuts
            || item_layer == PcbLayerId::Margin)
        {
            return;
        }

        if !xform::target_bounding_box(target).intersects(zone_bbox) {
            return;
        }

        let (gap, ignore_line_widths) = self.graphic_gap(
            zone_item,
            &target.item.uuid.as_string(),
            item_layer,
            false,
            layer,
        );

        if gap >= 0 {
            xform::target_transform_shape_to_polygon(
                target,
                layer,
                holes,
                gap + extra_margin,
                self.max_error,
                ErrorLoc::Outside,
                ignore_line_widths,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn knockout_dimension_clearance(
        &self,
        zone_item: Option<&DrcItem>,
        item: &BoardDrawingItem,
        layer: PcbLayerId,
        zone_bbox: &Box2I,
        extra_margin: i32,
        holes: &mut ShapePolySet,
    ) {
        let (item_layer, uuid, bbox) = match item {
            BoardDrawingItem::DimAligned(d) => {
                (xform::dim_aligned_layer(d), xform::dim_aligned_uuid(d), xform::dim_aligned_bounding_box(d))
            }
            BoardDrawingItem::DimOrthogonal(d) => {
                (xform::dim_orthogonal_layer(d), xform::dim_orthogonal_uuid(d), xform::dim_orthogonal_bounding_box(d))
            }
            BoardDrawingItem::DimRadial(d) => {
                (xform::dim_radial_layer(d), xform::dim_radial_uuid(d), xform::dim_radial_bounding_box(d))
            }
            BoardDrawingItem::DimLeader(d) => {
                (xform::dim_leader_layer(d), xform::dim_leader_uuid(d), xform::dim_leader_bounding_box(d))
            }
            BoardDrawingItem::DimCenter(d) => {
                (xform::dim_center_layer(d), xform::dim_center_uuid(d), xform::dim_center_bounding_box(d))
            }
            _ => return,
        };

        if !(item_layer == layer
            || item_layer == PcbLayerId::EdgeCuts
            || item_layer == PcbLayerId::Margin)
        {
            return;
        }

        if !bbox.intersects(zone_bbox) {
            return;
        }

        let (gap, _ignore) = self.graphic_gap(zone_item, &uuid, item_layer, false, layer);

        if gap >= 0 {
            // addKnockout dimension case: shape + dimension text.
            xform::dimension_transform_shape_to_polygon(
                item,
                layer,
                holes,
                gap + extra_margin,
                self.max_error,
                ErrorLoc::Outside,
            );
        }
    }

    fn knockout_fp_dimension_clearance(
        &self,
        zone_item: Option<&DrcItem>,
        item: &FootprintGraphicItem,
        layer: PcbLayerId,
        zone_bbox: &Box2I,
        extra_margin: i32,
        holes: &mut ShapePolySet,
    ) {
        // Wrap into the board variant dispatcher.
        let wrapped = match item {
            FootprintGraphicItem::DimAligned(d) => BoardDrawingItem::DimAligned(d.clone()),
            FootprintGraphicItem::DimOrthogonal(d) => BoardDrawingItem::DimOrthogonal(d.clone()),
            FootprintGraphicItem::DimRadial(d) => BoardDrawingItem::DimRadial(d.clone()),
            FootprintGraphicItem::DimLeader(d) => BoardDrawingItem::DimLeader(d.clone()),
            FootprintGraphicItem::DimCenter(d) => BoardDrawingItem::DimCenter(d.clone()),
            _ => return,
        };

        self.knockout_dimension_clearance(zone_item, &wrapped, layer, zone_bbox, extra_margin, holes);
    }

    /// `knockoutZoneClearance` (zone_filler.cpp:2435).
    #[allow(clippy::too_many_arguments)]
    fn knockout_zone_clearance(
        &self,
        zi: usize,
        zone_item: Option<&DrcItem>,
        knockout_id: ZoneId,
        layer: PcbLayerId,
        zone_bbox: &Box2I,
        extra_margin: i32,
        holes: &mut ShapePolySet,
    ) {
        let zone = &self.board.zones[zi];
        let knockout = zone_ref(self.board, knockout_id);

        // If the zones share no common layers
        if !knockout.layer_set.test(layer) {
            return;
        }

        if !zone_bounding_box(knockout).intersects(zone_bbox) {
            return;
        }

        if knockout.is_rule_area {
            if knockout.do_not_allow_zone_fills && !zone.is_teardrop_area() {
                // Keepouts use outline with no clearance
                let cand_board_idx = match knockout_id {
                    ZoneId::Board(i) => Some(i),
                    ZoneId::Footprint(_, _) => None,
                };

                smoothed_poly::transform_smoothed_outline_to_polygon(
                    self.board,
                    knockout,
                    cand_board_idx,
                    holes,
                    0,
                    self.max_error,
                    ErrorLoc::Outside,
                    None,
                );
            }
        } else if higher_priority(knockout, zone) && !same_net(knockout, zone) {
            let ko_uuid = knockout.item.uuid.as_string();
            let ko_item = self.drc_item_by_uuid(&ko_uuid).cloned();

            let mut gap = self
                .eval_rules_for_items(
                    DrcConstraintType::PhysicalClearance,
                    zone_item,
                    ko_item.as_ref(),
                    None,
                    None,
                    layer,
                )
                .max(0);

            gap = gap.max(self.eval_rules_for_items(
                DrcConstraintType::Clearance,
                zone_item,
                ko_item.as_ref(),
                None,
                None,
                layer,
            ));

            // Negative clearance permits zones to short
            if gap < 0 {
                return;
            }

            // ZONE::TransformShapeToPolygon: the knockout zone's FILL on this
            // layer, inflated (zone.cpp:1749).
            let mut poly = ShapePolySet::new();
            zone_fill_transform_shape_to_polygon(
                knockout,
                layer,
                gap + extra_margin,
                self.max_error,
                ErrorLoc::Outside,
                &mut poly,
            );
            holes.append_set(&poly);
        }
    }

    /// `ZONE_FILLER::buildDifferentNetZoneClearances` (zone_filler.cpp:2505).
    fn build_different_net_zone_clearances(
        &self,
        zi: usize,
        layer: PcbLayerId,
        holes: &mut ShapePolySet,
    ) {
        let zone = &self.board.zones[zi];
        let zone_uuid = zone.item.uuid.as_string();
        let zone_item = self.drc_item_by_uuid(&zone_uuid).cloned();
        let extra_margin = extra_clearance();

        let mut zone_bbox = zone_bounding_box(zone);
        zone_bbox.inflate(self.worst_clearance + extra_margin);

        for id in all_zone_ids(self.board) {
            let knockout = zone_ref(self.board, id);

            // Keepout zones (rule areas) are excluded here (issue 23515).
            if knockout.is_rule_area {
                continue;
            }

            if !knockout.layer_set.test(layer) {
                continue;
            }

            if !zone_bounding_box(knockout).intersects(&zone_bbox) {
                continue;
            }

            if higher_priority(knockout, zone) && !same_net(knockout, zone) {
                let ko_uuid = knockout.item.uuid.as_string();
                let ko_item = self.drc_item_by_uuid(&ko_uuid).cloned();

                let mut gap = self
                    .eval_rules_for_items(
                        DrcConstraintType::PhysicalClearance,
                        zone_item.as_ref(),
                        ko_item.as_ref(),
                        None,
                        None,
                        layer,
                    )
                    .max(0);

                gap = gap.max(self.eval_rules_for_items(
                    DrcConstraintType::Clearance,
                    zone_item.as_ref(),
                    ko_item.as_ref(),
                    None,
                    None,
                    layer,
                ));

                if gap < 0 {
                    continue;
                }

                let mut poly = ShapePolySet::new();
                zone_fill_transform_shape_to_polygon(
                    knockout,
                    layer,
                    gap + extra_margin,
                    self.max_error,
                    ErrorLoc::Outside,
                    &mut poly,
                );
                holes.append_set(&poly);
            }
        }

        holes.simplify();
    }

    /// `ZONE_FILLER::subtractHigherPriorityZones` (zone_filler.cpp:2569).
    fn subtract_higher_priority_zones(
        &self,
        zi: usize,
        layer: PcbLayerId,
        raw_fill: &mut ShapePolySet,
    ) {
        let zone = &self.board.zones[zi];
        let zone_bbox = zone_bounding_box(zone);
        let mut knockouts = ShapePolySet::new();

        for id in all_zone_ids(self.board) {
            let other = zone_ref(self.board, id);

            if id == ZoneId::Board(zi) {
                continue;
            }

            // Don't use `HigherPriority()` here because we only want
            // explicitly-higher priorities, not equal-priority zones.
            let higher_priority_same_net =
                same_net(other, zone) && other.priority > zone.priority;

            if higher_priority_same_net && !other.is_teardrop_area() {
                if !other.layer_set.test(layer) {
                    continue;
                }

                if zone_bounding_box(other).intersects(&zone_bbox) {
                    append_zone_outline_without_arcs(other, &mut knockouts);
                }
            }
        }

        if knockouts.outline_count() > 0 {
            raw_fill.boolean_subtract(&knockouts);
        }
    }

    /// `ZONE_FILLER::postKnockoutMinWidthPrune` (zone_filler.cpp:2651).
    fn post_knockout_min_width_prune(&self, zi: usize, fill_polys: &mut ShapePolySet) {
        let zone = &self.board.zones[zi];
        let half_min_width = zone.zone_min_thickness / 2;
        let epsilon = PCB_IU_SCALE.mm_to_iu(0.001);

        if half_min_width - epsilon <= epsilon {
            return;
        }

        let pre_deflate = fill_polys.clone_drop_triangulation();

        fill_polys.deflate(
            half_min_width - epsilon,
            CornerStrategy::ChamferAllCorners,
            self.max_error,
        );

        fill_polys.fracture(true);
        connect_nearby_polys(fill_polys, zone.zone_min_thickness as f64);

        delete_small_islands(fill_polys, zone.zone_min_thickness);

        fill_polys.inflate(
            half_min_width - epsilon,
            CornerStrategy::RoundAllCorners,
            self.max_error,
            true,
        );
        fill_polys.boolean_intersection(&pre_deflate);
    }
}

/// `ZONE::TransformShapeToPolygon` (zone.cpp:1749): append the zone's fill on
/// `layer` inflated by `clearance`.
fn zone_fill_transform_shape_to_polygon(
    zone: &Zone,
    layer: PcbLayerId,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
    buffer: &mut ShapePolySet,
) {
    let Some(fill_polys) = zone.filled_polys_list.get(&layer) else { return };

    if clearance == 0 {
        buffer.append_set(fill_polys);
        return;
    }

    let mut temp_buf = fill_polys.clone_drop_triangulation();

    if clearance > 0 || error_loc == ErrorLoc::Outside {
        let mut clearance = clearance;
        if error_loc == ErrorLoc::Outside {
            clearance += max_error;
        }
        temp_buf.inflate_with_linked_holes(
            clearance,
            CornerStrategy::RoundAllCorners,
            max_error,
        );
    }

    buffer.append_set(&temp_buf);
}

/// `MapPadNumbersToNetTieGroups` (over the footprint's
/// `net_tie_pad_groups` strings: comma-separated pad numbers per group).
fn net_tie_groups(fp: &kicad_pcb::footprint::Footprint) -> HashMap<&str, i32> {
    let mut map: HashMap<&str, i32> = HashMap::new();
    for (g, group) in fp.net_tie_pad_groups.iter().enumerate() {
        for num in group.split(',') {
            let num = num.trim();
            if !num.is_empty() {
                map.insert(num, g as i32);
            }
        }
    }
    map
}

impl ZoneFiller<'_> {
    // ---------------------------------------------------------------------
    // buildThermalSpokes (zone_filler.cpp:3223)
    // ---------------------------------------------------------------------

    /// Returns (owner uuid, spoke chain) pairs in C++ deque order.
    fn build_thermal_spokes(
        &self,
        zi: usize,
        layer: PcbLayerId,
        spoked_pads_list: &[PadOrVia],
    ) -> Vec<(kicad_core::kiid::Kiid, ShapeLineChain)> {
        let zone = &self.board.zones[zi];
        let zone_uuid = zone.item.uuid.as_string();
        let zone_item = self.drc_item_by_uuid(&zone_uuid).cloned();

        let mut zone_bb = zone_bounding_box(zone);
        let mut zone_half_width = zone.zone_min_thickness / 2;

        if zone.fill_mode == ZoneFillMode::HatchPattern {
            zone_half_width = zone.hatch_thickness / 2;
        }

        // bds.GetBiggestClearanceValue() ~ worst clearance.
        zone_bb.inflate(self.worst_clearance.max(zone.zone_clearance));

        // Is a point on the boundary of the polygon inside or outside?
        let epsilon = self.max_error;

        let mut spokes_list: Vec<(kicad_core::kiid::Kiid, ShapeLineChain)> = Vec::new();

        for &item in spoked_pads_list {
            // We currently only connect to pads, not pad holes
            let (item_on_layer, item_uuid, item_kiid) = match item {
                PadOrVia::Pad(f, p) => {
                    let pad = &self.board.footprints[f].pads[p];
                    (
                        pad_is_on_layer(pad, layer),
                        pad.item.uuid.as_string(),
                        pad.item.uuid,
                    )
                }
                PadOrVia::Via(t) => match &self.board.tracks[t] {
                    TrackItem::Via(via) => (
                        via_is_on_layer(via, layer),
                        via.track.item.uuid.as_string(),
                        via.track.item.uuid,
                    ),
                    _ => continue,
                },
            };

            if !item_on_layer {
                continue;
            }

            let item_drc = self.drc_item_by_uuid(&item_uuid).cloned();

            let thermal_relief_gap;
            let mut spoke_w;
            let mut circular = false;

            let pad_idx = match item {
                PadOrVia::Pad(f, p) => {
                    let pad = &self.board.footprints[f].pads[p];
                    let pad_size = pad.padstack.size(layer);
                    let shape = pad.padstack.shape(layer);

                    if shape == PadShape::Circle
                        || (shape == PadShape::Oval && pad_size.x == pad_size.y)
                    {
                        circular = true;
                    }
                    Some((f, p))
                }
                PadOrVia::Via(_) => {
                    circular = true;
                    None
                }
            };

            // Thermal gap / spoke width resolution (same formulas for hatch
            // and solid zones in master).
            match item {
                PadOrVia::Pad(f, p) => {
                    let c = self.eval_rules(
                        DrcConstraintType::ThermalReliefGap,
                        item_drc.as_ref(),
                        zone_item.as_ref(),
                        Some((f, p)),
                        Some(zone),
                        layer,
                    );
                    thermal_relief_gap = c.value.min();

                    let c = self.eval_rules(
                        DrcConstraintType::ThermalSpokeWidth,
                        item_drc.as_ref(),
                        zone_item.as_ref(),
                        Some((f, p)),
                        Some(zone),
                        layer,
                    );
                    spoke_w = c.value.opt();

                    let pad = &self.board.footprints[f].pads[p];
                    let pad_size = pad.padstack.size(layer);

                    // Spoke width should ideally be smaller than the pad
                    // minor axis.
                    let spoke_max_allowed_w = pad_size.x.min(pad_size.y);

                    spoke_w = spoke_w.clamp(c.value.min(), c.value.max());
                    spoke_w = spoke_w.min(spoke_max_allowed_w);

                    // Cannot create stubs having a width < zone min thickness
                    if spoke_w < zone.zone_min_thickness {
                        continue;
                    }
                }
                PadOrVia::Via(t) => {
                    // We don't currently support via thermal connections
                    // *except* in a hatched zone.
                    if zone.fill_mode != ZoneFillMode::HatchPattern {
                        continue;
                    }

                    let TrackItem::Via(via) = &self.board.tracks[t] else { continue };

                    let c = self.eval_rules(
                        DrcConstraintType::ThermalReliefGap,
                        item_drc.as_ref(),
                        zone_item.as_ref(),
                        None,
                        Some(zone),
                        layer,
                    );
                    thermal_relief_gap = c.value.min();

                    let c = self.eval_rules(
                        DrcConstraintType::ThermalSpokeWidth,
                        item_drc.as_ref(),
                        zone_item.as_ref(),
                        None,
                        Some(zone),
                        layer,
                    );
                    spoke_w = c.value.opt();

                    spoke_w = spoke_w.min(via_width(via, layer));

                    if spoke_w < zone.zone_min_thickness {
                        continue;
                    }
                }
            }

            let spoke_half_w = spoke_w / 2;

            // Quick test here to possibly save us some work
            let mut item_bb = match item {
                PadOrVia::Pad(f, p) => pad_bounding_box(&self.board.footprints[f].pads[p]),
                PadOrVia::Via(t) => match &self.board.tracks[t] {
                    TrackItem::Via(via) => via_bounding_box(via),
                    _ => continue,
                },
            };
            item_bb.inflate(thermal_relief_gap + epsilon);

            if !item_bb.intersects(&zone_bb) {
                continue;
            }

            // Custom-pad custom spokes
            let mut custom_spokes = false;

            if let Some((f, p)) = pad_idx {
                let pad = &self.board.footprints[f].pads[p];
                if pad.padstack.shape(layer) == PadShape::Custom {
                    for primitive in &pad.padstack.copper_layer(layer).custom_shapes {
                        if primitive.shape.proxy_item
                            && primitive.shape.shape == kicad_eda::eda_shape::ShapeT::Segment
                        {
                            custom_spokes = true;
                            break;
                        }
                    }
                }
            }

            if custom_spokes {
                let (f, p) = pad_idx.unwrap_or((0, 0));
                self.build_custom_spokes(
                    zi,
                    f,
                    p,
                    layer,
                    thermal_relief_gap,
                    epsilon,
                    spoke_half_w,
                    item_kiid,
                    &mut spokes_list,
                );
            } else {
                // Thermal spokes consist of square-ended segments from the
                // pad center to points just outside the thermal relief.
                let thermal_spoke_angle = match pad_idx {
                    Some((f, p)) => {
                        let pad = &self.board.footprints[f].pads[p];
                        pad.padstack.thermal_spoke_angle(layer)
                    }
                    None => ANGLE_0,
                };

                let (spokes_box, position, orientation) = match item {
                    PadOrVia::Pad(f, p) => {
                        let pad = &self.board.footprints[f].pads[p];

                        // dummy pad at orientation 0, position 0, no offset
                        let mut dummy = pad.clone();
                        dummy.padstack.orientation = ANGLE_0;
                        dummy.pos = Vector2I::new(0, 0);
                        dummy.padstack.copper_layer_mut(layer).shape.offset =
                            Vector2I::new(0, 0);

                        (
                            pad_bounding_box_layer(&dummy, layer),
                            kicad_connectivity::effective_shape::pad_shape_pos(pad, layer),
                            pad.padstack.orientation,
                        )
                    }
                    PadOrVia::Via(t) => match &self.board.tracks[t] {
                        TrackItem::Via(via) => {
                            let w = via_width(via, layer);
                            let mut b = Box2I::new(
                                Vector2I::new(0, 0),
                                kicad_math::vector2d::Vector2L::new(0, 0),
                            );
                            b.inflate(w / 2);
                            (b, via.track.start, ANGLE_0)
                        }
                        _ => continue,
                    },
                };

                let mut spokes_box = spokes_box;
                spokes_box.inflate(thermal_relief_gap + epsilon + zone_half_width);

                let mut new_spokes: Vec<ShapeLineChain> = Vec::new();

                if circular {
                    build_spokes_from_origin(&spokes_box, ANGLE_0, spoke_half_w, &mut new_spokes);

                    if !thermal_spoke_angle.is_zero() {
                        for spoke in new_spokes.iter_mut() {
                            spoke.rotate(thermal_spoke_angle, Vector2I::new(0, 0));
                        }
                    }
                } else {
                    build_spokes_from_origin(
                        &spokes_box,
                        thermal_spoke_angle,
                        spoke_half_w,
                        &mut new_spokes,
                    );
                }

                for spoke in new_spokes.iter_mut() {
                    spoke.rotate(orientation, Vector2I::new(0, 0));
                    spoke.move_by(position);
                }

                for spoke in new_spokes {
                    spokes_list.push((item_kiid, spoke));
                }
            }
        }

        for (_, spoke) in spokes_list.iter_mut() {
            spoke.generate_bbox_cache();
        }

        spokes_list
    }

    /// Custom-pad spoke construction (zone_filler.cpp:3436).
    #[allow(clippy::too_many_arguments)]
    fn build_custom_spokes(
        &self,
        zi: usize,
        f: usize,
        p: usize,
        layer: PcbLayerId,
        thermal_relief_gap: i32,
        epsilon: i32,
        spoke_half_w: i32,
        item_kiid: kicad_core::kiid::Kiid,
        spokes_list: &mut Vec<(kicad_core::kiid::Kiid, ShapeLineChain)>,
    ) {
        let zone = &self.board.zones[zi];
        let pad = &self.board.footprints[f].pads[p];

        let mut thermal_poly = ShapePolySet::new();
        xform::pad_transform_shape_to_polygon(
            pad,
            layer,
            &mut thermal_poly,
            thermal_relief_gap + epsilon,
            self.max_error,
            ErrorLoc::Outside,
        );

        let thermal_outline = if thermal_poly.outline_count() > 0 {
            thermal_poly.outline(0).clone()
        } else {
            ShapeLineChain::new()
        };

        let effective_polygon =
            xform::pad_effective_polygon(pad, layer, ErrorLoc::Outside, self.max_error);

        if effective_polygon.outline_count() == 0 {
            return;
        }

        let pad_outline = effective_polygon.outline(0).clone();

        let trim_to_outline = |segment: &mut Seg| -> bool {
            let mut intersections: Vec<kicad_math::shape_line_chain::Intersection> = Vec::new();

            if pad_outline.intersect_seg(segment, &mut intersections) > 0 {
                intersections.clear();

                // Trim the segment to the thermal outline
                if thermal_outline.intersect_seg(segment, &mut intersections) > 0 {
                    segment.b = intersections[0].p;
                    return true;
                }
            }
            false
        };

        let orientation = pad.padstack.orientation;
        let shape_pos = kicad_connectivity::effective_shape::pad_shape_pos(pad, layer);

        for primitive in &pad.padstack.copper_layer(layer).custom_shapes {
            if primitive.shape.proxy_item
                && primitive.shape.shape == kicad_eda::eda_shape::ShapeT::Segment
            {
                let mut a = primitive.shape.start;
                let mut b = primitive.shape.end;

                rotate_point(&mut a, orientation);
                rotate_point(&mut b, orientation);
                let mut seg = Seg::new(a + shape_pos, b + shape_pos);

                // Make sure seg.A is the origin
                if !effective_polygon.contains(seg.a, -1, 0, false) {
                    // Do not create this spoke if neither point is in the pad.
                    if !effective_polygon.contains(seg.b, -1, 0, false) {
                        continue;
                    }

                    std::mem::swap(&mut seg.a, &mut seg.b);
                }

                // Trim segment to pad and thermal outline polygon.
                if trim_to_outline(&mut seg) {
                    let direction = (seg.b - seg.a).resize(spoke_half_w);
                    let offset = direction.perpendicular().resize(spoke_half_w);

                    let mut seg_l = Seg::new(seg.a - direction - offset, seg.b + direction - offset);
                    let mut seg_r = Seg::new(seg.a - direction + offset, seg.b + direction + offset);

                    // Only create this spoke if both edges intersect the pad
                    // and thermal outline
                    if trim_to_outline(&mut seg_l) && trim_to_outline(&mut seg_r) {
                        // Extend the spoke by the minimum thickness for the
                        // zone to ensure full connection width
                        let direction = direction.resize(zone.zone_min_thickness);

                        let mut spoke = ShapeLineChain::new();

                        spoke.append(seg.a + offset);
                        spoke.append(seg.a - offset);

                        spoke.append(seg_l.b + direction);
                        spoke.append(seg.b + direction); // test pt at index 3.
                        spoke.append(seg_r.b + direction);

                        spoke.set_closed(true);
                        spokes_list.push((item_kiid, spoke));
                    }
                }
            }
        }
    }

    /// `ZONE_FILLER::buildHatchZoneThermalRings` (zone_filler.cpp:3598).
    #[allow(clippy::too_many_arguments)]
    fn build_hatch_zone_thermal_rings(
        &self,
        zi: usize,
        layer: PcbLayerId,
        smoothed_outline: &ShapePolySet,
        thermal_connection_pads: &[PadOrVia],
        fill_polys: &mut ShapePolySet,
        thermal_rings: &mut ShapePolySet,
    ) {
        let zone = &self.board.zones[zi];
        let zone_uuid = zone.item.uuid.as_string();
        let zone_item = self.drc_item_by_uuid(&zone_uuid).cloned();

        for &item in thermal_connection_pads {
            let (on_layer, uuid) = match item {
                PadOrVia::Pad(f, p) => {
                    let pad = &self.board.footprints[f].pads[p];
                    (pad_is_on_layer(pad, layer), pad.item.uuid.as_string())
                }
                PadOrVia::Via(t) => match &self.board.tracks[t] {
                    TrackItem::Via(via) => {
                        (via_is_on_layer(via, layer), via.track.item.uuid.as_string())
                    }
                    _ => continue,
                },
            };

            if !on_layer {
                continue;
            }

            let item_drc = self.drc_item_by_uuid(&uuid).cloned();

            let (is_circular, position, pad_radius, pad_for_eval) = match item {
                PadOrVia::Pad(f, p) => {
                    let pad = &self.board.footprints[f].pads[p];
                    let pad_size = pad.padstack.size(layer);
                    let position =
                        kicad_connectivity::effective_shape::pad_shape_pos(pad, layer);

                    let is_circular = pad.padstack.shape(layer) == PadShape::Circle
                        || (pad.padstack.shape(layer) == PadShape::Oval
                            && pad_size.x == pad_size.y);

                    let pad_radius =
                        if is_circular { pad_size.x.max(pad_size.y) / 2 } else { 0 };

                    (is_circular, position, pad_radius, Some((f, p)))
                }
                PadOrVia::Via(t) => match &self.board.tracks[t] {
                    TrackItem::Via(via) =>

                        (true, via.track.start, via_width(via, layer) / 2, None),
                    _ => continue,
                },
            };

            let thermal_gap = self
                .eval_rules(
                    DrcConstraintType::ThermalReliefGap,
                    item_drc.as_ref(),
                    zone_item.as_ref(),
                    pad_for_eval,
                    Some(zone),
                    layer,
                )
                .value
                .min();

            let c = self.eval_rules(
                DrcConstraintType::ThermalSpokeWidth,
                item_drc.as_ref(),
                zone_item.as_ref(),
                pad_for_eval,
                Some(zone),
                layer,
            );
            let mut spoke_width = c.value.opt();

            match item {
                PadOrVia::Pad(f, p) => {
                    let pad = &self.board.footprints[f].pads[p];
                    let pad_size = pad.padstack.size(layer);
                    let spoke_max_width = pad_size.x.min(pad_size.y);
                    spoke_width = spoke_width.min(spoke_max_width);
                }
                PadOrVia::Via(_) => {
                    spoke_width = spoke_width.min(pad_radius * 2);
                }
            }

            // Don't create a ring if spoke width is too small
            if spoke_width < zone.zone_min_thickness {
                continue;
            }

            let mut thermal_ring = ShapePolySet::new();

            if is_circular {
                // For circular pads/vias: create an arc ring
                let ring_inner_radius = pad_radius + thermal_gap;
                let ring_width = spoke_width;

                transform_ring_to_polygon(
                    &mut thermal_ring,
                    position,
                    ring_inner_radius + ring_width / 2,
                    ring_width,
                    self.max_error,
                    ErrorLoc::Outside,
                );
            } else if let Some((f, p)) = pad_for_eval {
                let pad = &self.board.footprints[f].pads[p];

                let mut outer_shape = ShapePolySet::new();
                let mut inner_shape = ShapePolySet::new();

                xform::pad_transform_shape_to_polygon(
                    pad,
                    layer,
                    &mut outer_shape,
                    thermal_gap + spoke_width,
                    self.max_error,
                    ErrorLoc::Outside,
                );

                xform::pad_transform_shape_to_polygon(
                    pad,
                    layer,
                    &mut inner_shape,
                    thermal_gap,
                    self.max_error,
                    ErrorLoc::Outside,
                );

                thermal_ring = outer_shape;
                thermal_ring.boolean_subtract(&inner_shape);
            }

            // Clip the thermal ring to the zone boundary
            thermal_ring.boolean_intersection(smoothed_outline);

            // Add the thermal ring to the fill
            fill_polys.boolean_add(&thermal_ring);

            // Also collect thermal rings for hatch hole notching
            thermal_rings.boolean_add(&thermal_ring);
        }
    }

    /// `ZONE_FILLER::addHatchFillTypeOnZone` (zone_filler.cpp:3916).
    fn add_hatch_fill_type_on_zone(
        &self,
        zi: usize,
        layer: PcbLayerId,
        fill_polys: &mut ShapePolySet,
        thermal_rings: &ShapePolySet,
    ) -> bool {
        let zone = &self.board.zones[zi];

        // Build grid: line thickness must be > zone min thickness.
        let thickness = zone
            .hatch_thickness
            .max(zone.zone_min_thickness + PCB_IU_SCALE.mm_to_iu(0.001));

        let gridsize = thickness + zone.hatch_gap;
        let mut max_error = self.max_error;

        let mut filled_polys = fill_polys.clone_drop_triangulation();

        if !zone.hatch_orientation.is_zero() {
            filled_polys.rotate(-zone.hatch_orientation, Vector2I::new(0, 0));
        }

        let bbox = filled_polys.bbox(0);

        // Build hole shape
        let mut hole_base = ShapeLineChain::new();
        let hole_size = zone.hatch_gap + zone.zone_min_thickness;
        let mut corner = Vector2I::new(0, 0);
        hole_base.append(corner);
        corner.x += hole_size;
        hole_base.append(corner);
        corner.y += hole_size;
        hole_base.append(corner);
        corner.x = 0;
        hole_base.append(corner);
        hole_base.set_closed(true);

        // Calculate minimal area of a grid hole.
        // C++ SHAPE_LINE_CHAIN::Area() defaults to absolute.
        let minimal_hole_area = hole_base.area(true) * zone.hatch_hole_min_area;

        // Now convert this hole to a smoothed shape
        if zone.hatch_smoothing_level > 0 {
            let smooth_value =
                kicad_math::util::kiround_i32(zone.hatch_gap as f64 * zone.hatch_smoothing_value / 2.0);

            const SMOOTH_MIN_VAL_MM: f64 = 0.02;
            const SMOOTH_SMALL_VAL_MM: f64 = 0.04;

            if smooth_value > PCB_IU_SCALE.mm_to_iu(SMOOTH_MIN_VAL_MM) {
                let mut smooth_hole = ShapePolySet::new();
                smooth_hole.add_outline(&hole_base);
                let mut smooth_level = zone.hatch_smoothing_level;

                if smooth_value < PCB_IU_SCALE.mm_to_iu(SMOOTH_SMALL_VAL_MM) && smooth_level > 1 {
                    smooth_level = 1;
                }

                // Use a larger smooth_value to compensate the outline
                // thickness
                let mut smooth_value = smooth_value + zone.zone_min_thickness / 2;

                // smooth_value cannot be bigger than the half size of the
                // hole
                smooth_value = smooth_value.min(zone.hatch_gap / 2);

                // the error to approximate a circle by segments when
                // smoothing corners by an arc
                max_error = (max_error * 2).max(smooth_value / 20);

                match smooth_level {
                    1 => {
                        let chamfered = smooth_hole.chamfer(smooth_value);
                        if chamfered.outline_count() > 0 {
                            hole_base = chamfered.outline(0).clone();
                        }
                    }
                    0 => {}
                    _ => {
                        if zone.hatch_smoothing_level > 2 {
                            max_error /= 2; // Force better smoothing
                        }
                        let filleted = smooth_hole.fillet(smooth_value, max_error);
                        if filleted.outline_count() > 0 {
                            hole_base = filleted.outline(0).clone();
                        }
                    }
                }
            }
        }

        // Build holes
        let mut holes = ShapePolySet::new();

        let default_offsets = &self.board.design_settings.zone_layer_properties;
        let local_offsets = &zone.layer_properties;

        let mut offset = Vector2I::new(0, 0);

        if let Some(props) = default_offsets.get(&layer) {
            offset = props.hatching_offset.unwrap_or(Vector2I::new(0, 0));
        }

        if let Some(props) = local_offsets.get(&layer) {
            if let Some(local) = props.hatching_offset {
                offset = local;
            }
        }

        let x_offset = bbox.get_x() - bbox.get_x() % gridsize - gridsize;
        let y_offset = bbox.get_y() - bbox.get_y() % gridsize - gridsize;

        let mut xx = x_offset;
        while xx as i64 <= bbox.get_right() as i64 {
            let mut yy = y_offset;
            while yy as i64 <= bbox.get_bottom() as i64 {
                // Generate hole
                let mut hole = hole_base.clone();
                hole.move_by(Vector2I::new(xx, yy));

                if !zone.hatch_orientation.is_zero() {
                    hole.rotate(zone.hatch_orientation, Vector2I::new(0, 0));
                }

                hole.move_by(Vector2I::new(offset.x % gridsize, offset.y % gridsize));

                holes.add_outline(&hole);
                yy += gridsize;
            }
            xx += gridsize;
        }

        holes.clear_arcs();

        let mut deflated_thickness = zone.hatch_thickness - zone.zone_min_thickness;

        // Don't let thickness drop below maxError * 2 or it might not get
        // reinflated.
        deflated_thickness = deflated_thickness.max(max_error * 2);

        // The fill has already been deflated to ensure GetMinThickness() so
        // we just have to account for anything beyond that.
        let mut deflated_filled_polys = fill_polys.clone_drop_triangulation();
        deflated_filled_polys.clear_arcs();
        deflated_filled_polys.deflate(
            deflated_thickness,
            CornerStrategy::ChamferAllCorners,
            max_error,
        );
        holes.boolean_intersection(&deflated_filled_polys);

        let mut deflated_outline = zone.poly.clone_drop_triangulation();
        deflated_outline.clear_arcs();
        deflated_outline.deflate(
            zone.zone_min_thickness,
            CornerStrategy::ChamferAllCorners,
            max_error,
        );
        holes.boolean_intersection(&deflated_outline);

        // Now filter truncated holes to avoid small holes in pattern
        let mut ii = 0;
        while ii < holes.outline_count() {
            let area = holes.outline(ii).area(true);

            if area < minimal_hole_area {
                holes.delete_polygon(ii);
            } else {
                ii += 1;
            }
        }

        // Drop any holes that completely enclose a thermal ring
        if thermal_rings.outline_count() > 0 {
            let thermal_bbox = thermal_rings.bbox(0);

            let mut hole_idx = holes.outline_count() - 1;
            while hole_idx >= 0 {
                let drop = {
                    let hole = holes.outline(hole_idx);
                    let hole_bbox = hole.bbox(0);

                    if !hole_bbox.intersects(&thermal_bbox) {
                        false
                    } else {
                        let mut found = false;

                        for ring_idx in 0..thermal_rings.outline_count() {
                            let ring = thermal_rings.outline(ring_idx);
                            let ring_bbox = ring.bbox(0);
                            let ring_center = ring_bbox.centre();

                            if !hole_bbox.contains_box(&ring_bbox) {
                                continue;
                            }

                            if !hole.point_inside_chain(ring_center, 0, false) {
                                continue;
                            }

                            if ring.point_count() == 0
                                || !hole.point_inside_chain(ring.cpoint(0), 0, false)
                            {
                                continue;
                            }

                            let mut intersections = Vec::new();
                            ring.intersect_chain(hole, &mut intersections, false);

                            if intersections.is_empty() {
                                found = true;
                                break;
                            }
                        }

                        found
                    }
                };

                if drop {
                    holes.delete_polygon(hole_idx);
                }

                hole_idx -= 1;
            }
        }

        // create grid
        fill_polys.boolean_subtract(&holes);

        true
    }

    /// `ZONE_FILLER::addCopperThievingPattern` (zone_filler.cpp:3711).
    fn add_copper_thieving_pattern(
        &self,
        zi: usize,
        layer: PcbLayerId,
        fill_polys: &mut ShapePolySet,
    ) -> bool {
        use kicad_pcb::zone_settings::ThievingPattern;

        let zone = &self.board.zones[zi];

        if !zone_is_copper_thieving(zone) {
            return false;
        }

        let settings = &zone.thieving_settings;

        let needs_element_size = settings.pattern != ThievingPattern::Hatch;
        let needs_line_width = settings.pattern == ThievingPattern::Hatch;

        if settings.gap <= 0
            || (needs_element_size && settings.element_size <= 0)
            || (needs_line_width && settings.line_width <= 0)
        {
            fill_polys.remove_all_contours();
            return true;
        }

        let mut filled_region = fill_polys.clone_drop_triangulation();

        if filled_region.outline_count() == 0 {
            fill_polys.remove_all_contours();
            return true;
        }

        // Rotate the clip region into the pattern's local frame
        if !settings.orientation.is_zero() {
            filled_region.rotate(-settings.orientation, Vector2I::new(0, 0));
        }

        let bbox = filled_region.bbox(0);

        // Per-layer phase offset (hatching_offset)
        let default_offsets = &self.board.design_settings.zone_layer_properties;
        let local_offsets = &zone.layer_properties;
        let mut offset = Vector2I::new(0, 0);

        if let Some(props) = default_offsets.get(&layer) {
            offset = props.hatching_offset.unwrap_or(Vector2I::new(0, 0));
        }

        if let Some(props) = local_offsets.get(&layer) {
            if let Some(local) = props.hatching_offset {
                offset = local;
            }
        }

        if !settings.orientation.is_zero() {
            rotate_point(&mut offset, -settings.orientation);
        }

        let dot_stride = settings.element_size + settings.gap;
        let half_min_width = zone.zone_min_thickness / 2;
        let dot_radius = (settings.element_size / 2 - half_min_width).max(1);
        let max_error = self.board.design_settings.max_error;

        let mut stamps = ShapePolySet::new();

        let mut x_start = bbox.get_left() - (bbox.get_left() % dot_stride) + offset.x;
        let mut y_start = bbox.get_top() - (bbox.get_top() % dot_stride) + offset.y;

        while x_start > bbox.get_left() {
            x_start -= dot_stride;
        }

        while y_start > bbox.get_top() {
            y_start -= dot_stride;
        }

        if settings.pattern == ThievingPattern::Hatch {
            let void_size = settings.gap + zone.zone_min_thickness;
            let line_stride = settings.line_width + settings.gap;

            let mut interior = fill_polys.clone_drop_triangulation();
            interior.deflate(
                settings.line_width,
                CornerStrategy::ChamferAllCorners,
                self.max_error,
            );

            if interior.outline_count() == 0 {
                return true;
            }

            let mut x_void =
                bbox.get_left() - (bbox.get_left() % line_stride) + offset.x + line_stride / 2;
            let mut y_void =
                bbox.get_top() - (bbox.get_top() % line_stride) + offset.y + line_stride / 2;

            while x_void - void_size / 2 > bbox.get_left() {
                x_void -= line_stride;
            }

            while y_void - void_size / 2 > bbox.get_top() {
                y_void -= line_stride;
            }

            let mut voids = ShapePolySet::new();

            let mut yy = y_void;
            while (yy as i64) <= bbox.get_bottom() as i64 + void_size as i64 {
                let mut xx = x_void;
                while (xx as i64) <= bbox.get_right() as i64 + void_size as i64 {
                    let mut rect = ShapeLineChain::new();
                    rect.append_xy(xx - void_size / 2, yy - void_size / 2);
                    rect.append_xy(xx + void_size / 2, yy - void_size / 2);
                    rect.append_xy(xx + void_size / 2, yy + void_size / 2);
                    rect.append_xy(xx - void_size / 2, yy + void_size / 2);
                    rect.set_closed(true);
                    voids.add_outline(&rect);
                    xx += line_stride;
                }
                yy += line_stride;
            }

            if !settings.orientation.is_zero() {
                voids.rotate(settings.orientation, Vector2I::new(0, 0));
            }

            voids.boolean_intersection(&interior);
            fill_polys.boolean_subtract(&voids);
            return true;
        }

        // Dots and squares
        let side_len = (settings.element_size - zone.zone_min_thickness).max(1);
        let square_size = Vector2I::new(side_len, side_len);

        let containment_inset = (if settings.pattern == ThievingPattern::Squares {
            side_len / 2
        } else {
            dot_radius
        }) + 1;

        filled_region.deflate(
            containment_inset,
            CornerStrategy::ChamferAllCorners,
            max_error,
        );

        if filled_region.outline_count() == 0 {
            fill_polys.remove_all_contours();
            return true;
        }

        filled_region.build_bbox_caches();

        let mut row_index = 0;

        let mut yy = y_start;
        while (yy as i64) <= bbox.get_bottom() as i64 + dot_radius as i64 {
            let row_offset =
                if settings.stagger && (row_index & 1) == 1 { dot_stride / 2 } else { 0 };

            let mut xx = x_start + row_offset;
            while (xx as i64) <= bbox.get_right() as i64 + dot_radius as i64 {
                let centre = Vector2I::new(xx, yy);

                if filled_region.contains(centre, -1, 0, true) {
                    if settings.pattern == ThievingPattern::Squares {
                        transform_trapezoid_to_polygon(
                            &mut stamps,
                            centre,
                            square_size,
                            ANGLE_0,
                            0,
                            0,
                            0,
                            max_error,
                            ErrorLoc::Outside,
                        );
                    } else {
                        transform_circle_to_polygon(
                            &mut stamps,
                            centre,
                            dot_radius,
                            max_error,
                            ErrorLoc::Outside,
                            0,
                        );
                    }
                }

                xx += dot_stride;
            }

            row_index += 1;
            yy += dot_stride;
        }

        if !settings.orientation.is_zero() {
            stamps.rotate(settings.orientation, Vector2I::new(0, 0));
        }

        *fill_polys = stamps;
        true
    }
}

/// `buildSpokesFromOrigin` (zone_filler.cpp:3368).
fn build_spokes_from_origin(
    boxx: &Box2I,
    angle: EdaAngle,
    spoke_half_w: i32,
    spokes: &mut Vec<ShapeLineChain>,
) {
    use kicad_math::util::kiround_i32;

    let center = boxx.centre();
    let half_size = Vector2I::new(
        kiround_i32(boxx.get_width() as f64 / 2.0),
        kiround_i32(boxx.get_height() as f64 / 2.0),
    );

    // Function to find intersection of line with box edge
    let intersect_bbox = |spoke_angle: EdaAngle| -> (Vector2I, Vector2I) {
        let dx = spoke_angle.cos();
        let dy = spoke_angle.sin();

        // Short-circuit the axis cases
        if dx == 0.0 {
            let spoke_side = Vector2I::new(spoke_half_w, 0);
            return (Vector2I::new(0, kiround_i32(dy * half_size.y as f64)), spoke_side);
        } else if dy == 0.0 {
            let spoke_side = Vector2I::new(0, spoke_half_w);
            return (Vector2I::new(kiround_i32(dx * half_size.x as f64), 0), spoke_side);
        }

        let dist_x = half_size.x as f64 / dx.abs();
        let dist_y = half_size.y as f64 / dy.abs();

        if dist_x < dist_y {
            let spoke_side = Vector2I::new(
                0,
                kiround_i32(spoke_half_w as f64 / (ANGLE_90 - spoke_angle).sin()),
            );
            (
                Vector2I::new(kiround_i32(dx * dist_x), kiround_i32(dy * dist_x)),
                spoke_side,
            )
        } else {
            let spoke_side =
                Vector2I::new(kiround_i32(spoke_half_w as f64 / spoke_angle.sin()), 0);
            (
                Vector2I::new(kiround_i32(dx * dist_y), kiround_i32(dy * dist_y)),
                spoke_side,
            )
        }
    };

    let angles = [
        EdaAngle::from_degrees(0.0) + angle,
        EdaAngle::from_degrees(90.0) + angle,
        EdaAngle::from_degrees(180.0) + angle,
        EdaAngle::from_degrees(270.0) + angle,
    ];

    for spoke_angle in angles {
        let (intersection, spoke_side) = intersect_bbox(spoke_angle);

        let mut spoke = ShapeLineChain::new();
        spoke.append(center + spoke_side);
        spoke.append(center - spoke_side);
        spoke.append(center + intersection - spoke_side);
        spoke.append(center + intersection); // test pt
        spoke.append(center + intersection + spoke_side);
        spoke.set_closed(true);
        spokes.push(spoke);
    }
}

/// `PAD::GetBoundingBox( layer )` — bbox of the pad's effective shapes on one
/// layer.
fn pad_bounding_box_layer(pad: &Pad, layer: PcbLayerId) -> Box2I {
    let shape = kicad_connectivity::effective_shape::pad_effective_shape(pad, layer);
    let mut bbox: Option<Box2I> = None;
    for s in shape.shapes() {
        let b = owned_shape_bbox(s);
        match &mut bbox {
            Some(acc) => {
                acc.merge(&b);
            }
            None => bbox = Some(b),
        }
    }
    bbox.unwrap_or_else(|| Box2I::new(pad.pos, kicad_math::vector2d::Vector2L::new(0, 0)))
}

/// `aFill.Collide( padShape.get(), 0 )` — polyset vs effective-shape compound.
fn fill_collides_with_shapes(
    fill: &ShapePolySet,
    shapes: &[kicad_math::shape_collisions::OwnedShape],
) -> bool {
    kicad_drc::board_adapter::collide_shapes_with_polyset(shapes, fill, 0).is_some()
}

impl ZoneFiller<'_> {
    // ---------------------------------------------------------------------
    // Iterative refill (issue 21746) + final passes
    // ---------------------------------------------------------------------

    /// `ZONE_FILLER::refillZoneFromCache` (zone_filler.cpp:4149).
    fn refill_zone_from_cache(
        &mut self,
        zi: usize,
        layer: PcbLayerId,
        snapshot: &HashMap<(ZoneId, PcbLayerId), ShapePolySet>,
    ) -> Option<ShapePolySet> {
        let mut fill_polys = self.pre_knockout_fill_cache.get(&(zi, layer))?.clone();

        let zone = &self.board.zones[zi];
        let zone_uuid = zone.item.uuid.as_string();
        let zone_item = self.drc_item_by_uuid(&zone_uuid).cloned();
        let extra_margin = extra_clearance();

        let mut zone_bbox = zone_bounding_box(zone);
        zone_bbox.inflate(self.worst_clearance + extra_margin);

        let mut knockouts_applied = false;
        let mut diff_net_knockouts = ShapePolySet::new();
        let mut same_net_knockouts = ShapePolySet::new();

        for id in all_zone_ids(self.board) {
            if id == ZoneId::Board(zi) {
                continue;
            }

            let other = zone_ref(self.board, id);

            if !other.layer_set.test(layer) {
                continue;
            }

            if other.is_teardrop_area() && same_net(other, zone) {
                continue;
            }

            if !higher_priority(other, zone) {
                continue;
            }

            if !zone_bounding_box(other).intersects(&zone_bbox) {
                continue;
            }

            // Resolve the fill to use: from the snapshot.
            let Some(fill) = snapshot.get(&(id, layer)) else { continue };

            if fill.outline_count() == 0 {
                continue;
            }

            if same_net(other, zone) {
                same_net_knockouts.append_set(fill);
            } else {
                let ko_uuid = other.item.uuid.as_string();
                let ko_item = self.drc_item_by_uuid(&ko_uuid).cloned();

                let mut gap = self
                    .eval_rules_for_items(
                        DrcConstraintType::PhysicalClearance,
                        zone_item.as_ref(),
                        ko_item.as_ref(),
                        None,
                        None,
                        layer,
                    )
                    .max(0);

                gap = gap.max(self.eval_rules_for_items(
                    DrcConstraintType::Clearance,
                    zone_item.as_ref(),
                    ko_item.as_ref(),
                    None,
                    None,
                    layer,
                ));

                if gap < 0 {
                    continue;
                }

                let mut inflated_fill = fill.clone_drop_triangulation();
                inflated_fill.inflate(
                    gap + extra_margin + self.max_error,
                    CornerStrategy::RoundAllCorners,
                    self.max_error,
                    false,
                );
                diff_net_knockouts.append_set(&inflated_fill);
                knockouts_applied = true;
            }
        }

        // Subtract different-net knockouts first, then re-prune min-width
        // violations BEFORE subtracting same-net knockouts.
        if diff_net_knockouts.outline_count() > 0 {
            fill_polys.boolean_subtract(&diff_net_knockouts);
        }

        if knockouts_applied {
            self.post_knockout_min_width_prune(zi, &mut fill_polys);
        }

        if same_net_knockouts.outline_count() > 0 {
            fill_polys.boolean_subtract(&same_net_knockouts);
        }

        fill_polys.fracture(true);

        Some(fill_polys)
    }

    /// The iterative-refill convergence loop (zone_filler.cpp:1015-1281).
    fn iterative_refill(
        &mut self,
        zones: &[usize],
        seed: &BTreeSet<(usize, PcbLayerId)>,
        initially_fully_isolated_layers: &BTreeSet<(usize, PcbLayerId)>,
        _isolated_islands: &mut BTreeMap<(usize, PcbLayerId), kicad_connectivity::IsolatedIslands>,
    ) {
        const MAX_ITERATIONS: i32 = 8;

        let mut changed_zone_layers: BTreeSet<(usize, PcbLayerId)> = seed.clone();

        for _iteration in 0..MAX_ITERATIONS {
            // Candidate selection.
            let mut zones_to_refill: Vec<(usize, PcbLayerId)> = Vec::new();
            let mut zones_to_refill_set: BTreeSet<(usize, PcbLayerId)> = BTreeSet::new();

            for &(changed_zi, changed_layer) in &changed_zone_layers {
                let mut bbox = zone_bounding_box(&self.board.zones[changed_zi]);
                bbox.inflate(self.worst_clearance);

                for &zi in zones {
                    let zone = &self.board.zones[zi];

                    if zone.is_rule_area {
                        continue;
                    }

                    if !zone.layer_set.test(changed_layer) {
                        continue;
                    }

                    let changed = &self.board.zones[changed_zi];

                    if zi != changed_zi
                        && !higher_priority(changed, zone)
                        && !same_net(changed, zone)
                    {
                        continue;
                    }

                    if !zone_bounding_box(zone).intersects(&bbox) {
                        continue;
                    }

                    let fill_item = (zi, changed_layer);

                    if zones_to_refill_set.insert(fill_item) {
                        zones_to_refill.push(fill_item);
                    }
                }
            }

            if zones_to_refill.is_empty() {
                break;
            }

            // Snapshot hashes before the wave for convergence detection.
            let mut iter_hashes: HashMap<(usize, PcbLayerId), u64> = HashMap::new();

            for &(zi, layer) in &zones_to_refill {
                iter_hashes.insert((zi, layer), fill_hash(&self.board.zones[zi], layer));
            }

            // Snapshot fills before the wave (only layers being refilled).
            let mut snapshot_layers = Lset::default();
            for &(_, layer) in &zones_to_refill {
                snapshot_layers.set(layer);
            }

            let mut snapshot: HashMap<(ZoneId, PcbLayerId), ShapePolySet> = HashMap::new();
            let board_cu =
                Lset::all_cu_mask(self.board.design_settings.copper_layer_count());

            for id in all_zone_ids(self.board) {
                let zone = zone_ref(self.board, id);

                if zone.is_rule_area {
                    continue;
                }

                let copper_layers = zone.layer_set & board_cu & snapshot_layers;

                for layer in copper_layers.iter() {
                    if let Some(sp) = zone.filled_polys_list.get(&layer) {
                        if sp.outline_count() > 0 {
                            snapshot.insert((id, layer), sp.clone_drop_triangulation());
                        }
                    }
                }
            }

            // Refill wave (sequential; the snapshot makes order irrelevant).
            for &(zi, layer) in &zones_to_refill {
                if let Some(fill_polys) = self.refill_zone_from_cache(zi, layer, &snapshot) {
                    self.board.zones[zi].filled_polys_list.insert(layer, fill_polys);
                    // SetFillFlag(layer, false), then tessellate sets it back.
                    self.board.zones[zi].fill_flags.set(layer);
                }
            }

            // Island detection on the refilled zones only.
            let mut refill_seed: BTreeSet<(usize, PcbLayerId)> = BTreeSet::new();

            for &(zi, layer) in &zones_to_refill {
                if zone_is_copper_thieving(&self.board.zones[zi]) {
                    continue;
                }
                refill_seed.insert((zi, layer));
            }

            let refill_islands = self.detect_isolated_islands(&refill_seed);

            for ((zi, layer), layer_islands) in &refill_islands {
                if layer_islands.isolated_outlines.is_empty() {
                    continue;
                }

                // Preserve layers that were initially fully isolated
                // (unconnected pours).
                if initially_fully_isolated_layers.contains(&(*zi, *layer)) {
                    let outline_count = self.board.zones[*zi]
                        .filled_polys_list
                        .get(layer)
                        .map(|p| p.outline_count() as usize)
                        .unwrap_or(0);

                    if layer_islands.isolated_outlines.len() == outline_count {
                        continue;
                    }
                }

                let mut islands = layer_islands.isolated_outlines.clone();
                islands.sort_unstable_by(|a, b| b.cmp(a));

                let zone = &mut self.board.zones[*zi];
                let min_area = zone.min_island_area;
                let mode = zone.island_removal_mode;

                let Some(poly) = zone.filled_polys_list.get_mut(layer) else { continue };

                for idx in islands {
                    if idx >= poly.outline_count() {
                        continue;
                    }
                    let area = poly.outline(idx).area(true);

                    // C++ keeps the Always and Area cases as separate arms.
                    if mode == IslandRemovalMode::Always
                        || (mode == IslandRemovalMode::Area && area < min_area as f64)
                    {
                        poly.delete_polygon(idx);
                    } else {
                        zone.insulated_islands.entry(*layer).or_default().insert(idx);
                    }
                }
            }

            // Convergence check.
            changed_zone_layers.clear();

            for &(zi, layer) in &zones_to_refill {
                let new_hash = fill_hash(&self.board.zones[zi], layer);
                let old_hash = iter_hashes.get(&(zi, layer)).copied().unwrap_or(0);

                if new_hash != old_hash {
                    changed_zone_layers.insert((zi, layer));
                }
            }

            if changed_zone_layers.is_empty() {
                break; // Stable — converged.
            }

            // (hitIterationLimit warning is GUI-only.)
        }
    }

    /// Remove islands which are either outside the board edge or fail to meet
    /// the minimum area requirements (zone_filler.cpp:1283-1391).
    fn remove_outside_and_tiny_islands(&mut self, zones: &[usize]) {
        let board_cu = Lset::all_cu_mask(self.board.design_settings.copper_layer_count());
        let board_outline = self.board_outline.clone();

        for &zi in zones {
            let zone = &self.board.zones[zi];
            let zone_copper_layers: Vec<PcbLayerId> = (zone.layer_set & board_cu).iter().collect();

            // Min-thickness is the web thickness; we arbitrarily choose "at
            // least 3X the area".
            let min_area =
                zone.zone_min_thickness as f64 * zone.zone_min_thickness as f64 * 3.0;

            for layer in zone_copper_layers {
                let Some(poly) = self.board.zones[zi].filled_polys_list.get_mut(&layer) else {
                    continue;
                };

                let mut jj = poly.outline_count() - 1;
                while jj >= 0 {
                    let test_poly = poly.outline(jj);
                    let island_area = test_poly.area(false);

                    if island_area < min_area {
                        jj -= 1;
                        continue;
                    }

                    let mut island = ShapePolySet::new();
                    island.add_outline(test_poly);

                    let mut intersection = ShapePolySet::new();
                    intersection.boolean_intersection_of(&board_outline, &island);

                    // Nominally, all of these areas should be either inside
                    // or outside the board outline... testing against
                    // half-size area acts as a fail-safe.
                    if intersection.area() < island_area / 2.0 {
                        poly.delete_polygon(jj);
                    }

                    jj -= 1;
                }
            }
        }
    }

    /// Second pass: re-evaluate via/pad flashing based on actual filled
    /// polygons (zone_filler.cpp:1393-1504, issue 22010).
    fn reevaluate_flashing_against_fills(&mut self, board_cu_mask: Lset) {
        // Build fills by (net, layer).
        struct IndexedZone {
            bbox: Box2I,
            fill: ShapePolySet,
        }

        let mut filled_zones_by_net_layer: HashMap<(i32, PcbLayerId), Vec<IndexedZone>> =
            HashMap::new();

        for zone in &self.board.zones {
            if zone.is_rule_area {
                continue;
            }

            for layer in zone.layer_set.iter() {
                let Some(fill) = zone.filled_polys_list.get(&layer) else { continue };

                if fill.is_empty() {
                    continue;
                }

                let mut fill_c = fill.clone_drop_triangulation();
                fill_c.build_bbox_caches();

                filled_zones_by_net_layer
                    .entry((zone.connected.net_code, layer))
                    .or_default()
                    .push(IndexedZone { bbox: fill_c.bbox(0), fill: fill_c });
            }
        }

        let zone_reaches_point =
            |netcode: i32, layer: PcbLayerId, center: Vector2I, radius: i32| -> bool {
                let Some(zones) = filled_zones_by_net_layer.get(&(netcode, layer)) else {
                    return false;
                };

                for iz in zones {
                    let mut bb = iz.bbox;
                    bb.inflate(radius);
                    if !bb.contains(center) {
                        continue;
                    }

                    if iz.fill.contains(center, -1, radius, true) {
                        return true;
                    }
                }

                false
            };

        // Vias
        let mut via_updates: Vec<(usize, PcbLayerId)> = Vec::new();

        for (t, track) in self.board.tracks.iter().enumerate() {
            let TrackItem::Via(via) = track else { continue };

            let center = via.track.start;
            let hole_radius = via_drill_value(via) / 2;
            let netcode = via.track.connected.net_code;
            let layers = via_layer_set(via) & board_cu_mask;

            for layer in layers.iter() {
                if via.zone_layer_overrides.get(&layer) != Some(&ZoneLayerOverride::ForceFlashed)
                {
                    continue;
                }

                if !zone_reaches_point(netcode, layer, center, hole_radius) {
                    via_updates.push((t, layer));
                }
            }
        }

        for (t, layer) in via_updates {
            if let TrackItem::Via(via) = &mut self.board.tracks[t] {
                via.zone_layer_overrides
                    .insert(layer, ZoneLayerOverride::ForceNoZoneConnection);
            }
        }

        // Pads
        let mut pad_updates: Vec<(usize, usize, PcbLayerId)> = Vec::new();

        for (f, fp) in self.board.footprints.iter().enumerate() {
            for (p, pad) in fp.pads.iter().enumerate() {
                let center = pad.pos;
                let netcode = pad.connected.net_code;
                let layers = pad.padstack.layer_set & board_cu_mask;

                let hole_radius = if pad.padstack.drill.size.x > 0 {
                    pad.padstack.drill.size.x.min(pad.padstack.drill.size.y) / 2
                } else {
                    0
                };

                for layer in layers.iter() {
                    if pad.zone_layer_overrides.get(&layer)
                        != Some(&ZoneLayerOverride::ForceFlashed)
                    {
                        continue;
                    }

                    if !zone_reaches_point(netcode, layer, center, hole_radius) {
                        pad_updates.push((f, p, layer));
                    }
                }
            }
        }

        for (f, p, layer) in pad_updates {
            self.board.footprints[f].pads[p]
                .zone_layer_overrides
                .insert(layer, ZoneLayerOverride::ForceNoZoneConnection);
        }
    }
}

/// `PCB_TRACK::IsOnLayer` for the track container.
fn track_is_on_layer(track: &TrackItem, layer: PcbLayerId) -> bool {
    match track {
        TrackItem::Track(tr) => tr.item.layer == layer,
        TrackItem::Arc(a) => a.track.item.layer == layer,
        TrackItem::Via(v) => via_is_on_layer(v, layer),
    }
}

/// `PCB_TRACK::GetBoundingBox` for the track container.
fn track_bounding_box(track: &TrackItem) -> Box2I {
    match track {
        TrackItem::Track(tr) => {
            let mut b = Box2I::new(tr.start, kicad_math::vector2d::Vector2L::new(0, 0));
            b.merge_point(tr.end);
            b.inflate(tr.width / 2);
            b
        }
        TrackItem::Arc(a) => {
            let shape = kicad_connectivity::effective_shape::arc_effective_shape(a);
            let mut bbox: Option<Box2I> = None;
            for s in shape.shapes() {
                let b = owned_shape_bbox(s);
                match &mut bbox {
                    Some(acc) => {
                        acc.merge(&b);
                    }
                    None => bbox = Some(b),
                }
            }
            bbox.unwrap_or_else(|| {
                Box2I::new(a.track.start, kicad_math::vector2d::Vector2L::new(0, 0))
            })
        }
        TrackItem::Via(v) => via_bounding_box(v),
    }
}

/// Bounding box of a footprint drawing item (via its effective shapes).
fn footprint_item_bounding_box(item: &FootprintGraphicItem) -> Box2I {
    match item {
        FootprintGraphicItem::Shape(s) => xform::shape_bounding_box(s),
        FootprintGraphicItem::Text(t) => xform::text_bounding_box(t),
        FootprintGraphicItem::Textbox(t) => xform::textbox_bounding_box(t),
        _ => Box2I::default(),
    }
}

/// `BOARD_ITEM::IsOnLayer` for footprint drawing items.
fn footprint_item_is_on_layer(item: &FootprintGraphicItem, layer: PcbLayerId) -> bool {
    match item {
        FootprintGraphicItem::Shape(s) => s.item.layer == layer,
        FootprintGraphicItem::Text(t) => t.item.layer == layer,
        FootprintGraphicItem::Textbox(t) => t.shape.item.layer == layer,
        _ => false,
    }
}

/// `fillNonCopperZone`'s `knockoutGraphicItem` for board drawings.
fn add_board_knockout_if_knockout_item(
    item: &BoardDrawingItem,
    layer: PcbLayerId,
    zone_bbox: &Box2I,
    max_error: i32,
    holes: &mut ShapePolySet,
) {
    match item {
        BoardDrawingItem::Shape(s) => {
            if s.item.is_knockout
                && s.item.layer == layer
                && xform::shape_bounding_box(s).intersects(zone_bbox)
            {
                xform::shape_transform_shape_to_polygon(
                    s,
                    layer,
                    holes,
                    0,
                    max_error,
                    ErrorLoc::Outside,
                    true,
                );
            }
        }
        BoardDrawingItem::Text(t)
            if t.item.is_knockout
                && t.item.layer == layer
                && xform::text_bounding_box(t).intersects(zone_bbox) =>
        {
            xform::text_transform_text_to_polyset(t, 0, max_error, ErrorLoc::Inside, holes);
        }
        _ => {}
    }
}


/// `SHAPE::BBox()` for an [`OwnedShape`].
fn owned_shape_bbox(s: &kicad_math::shape_collisions::OwnedShape) -> Box2I {
    use kicad_math::shape_collisions::OwnedShape;
    match s {
        OwnedShape::Circle(x) => x.bbox(0),
        OwnedShape::Rect(x) => x.bbox(0),
        OwnedShape::Segment(x) => x.bbox(0),
        OwnedShape::Arc(x) => x.bbox(0),
        OwnedShape::LineChain(x) => Shape::bbox(x, 0),
        OwnedShape::Simple(x) => x.bbox(0),
    }
}
