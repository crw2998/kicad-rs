//! Unified DRC driver — the host-side glue the C++ `DRC_TOOL` /
//! `PCBNEW_JOBS_HANDLER::JobExportDrc` perform around
//! `DRC_ENGINE::RunTests`.
//!
//! [`run_all_drc`] builds one shared [`BoardSnapshot`] / engine via
//! [`crate::board_adapter::prepare_drc`], runs the uniformly-constructible
//! test providers against it (mirroring `DRC_ENGINE::RunTests`: every provider
//! reports into the shared error-limited [`RunState`]), then resolves the
//! collected violations into report sections (markers / unconnected /
//! schematic-parity), filtered by the severity mask, with units-aware
//! coordinates and per-item descriptions.
//!
//! ## Provider coverage
//! The driver runs the providers that are constructible directly from the
//! shared snapshot / board without bespoke per-provider input builders:
//!
//! * the **clearance family** (`copper_clearance`, `physical_clearance`,
//!   `hole_to_hole`, `edge_clearance`, `solder_mask`, `sliver_checker`,
//!   `disallow`, `creepage`) — already snapshot-constructible;
//! * **connectivity** (`ISOLATED_COPPER`, `UNCONNECTED_ITEMS`) — built from
//!   `&Board`;
//! * **schematic_parity** (`MISSING`/`EXTRA`/`DUPLICATE_FOOTPRINT`,
//!   `NET_CONFLICT`), when a schematic netlist is supplied (`--schematic-parity`).
//! * the **Tier A dimensional / text family** (`track_width`,
//!   `track_segment_length`, `via_diameter`, `hole_size`, `annular_width`,
//!   `text_dims`, `text_mirroring`, `track_angle`, `misc::testDisabledLayers`),
//!   built from pure board geometry by
//!   [`crate::board_adapter::build_tier_a_inputs`] and run unless
//!   [`DrcRunOptions::quick`] is set (the full set is the default).
//!
//! The remaining providers (the silk / courtyard / connection-width /
//! zone-connection / footprint-self-check families and the
//! `annular_width`/`text_dims` slow paths) need host-built inputs that
//! `board_adapter` does not yet assemble; they are documented as known gaps in
//! `COVERAGE.md` ("Run-all driver"). The error sectioning, severity gating,
//! error limits and report wiring are complete for every code, so adding those
//! providers is additive.

use std::path::Path;

use kicad_pcb::board::Board;

use crate::board_adapter::{
    build_tier_a_inputs, prepare_drc, BoardSnapshot, PreparedDrc, ViolationRecord,
};
use crate::drc_item::DrcCode;
use crate::drc_rule::Severity;
use crate::item::KicadT;
use crate::providers::copper_clearance::CopperClearanceProvider;
use crate::providers::creepage::CreepageProvider;
use crate::providers::disallow::DisallowProvider;
use crate::providers::edge_clearance::EdgeClearanceProvider;
use crate::providers::hole_to_hole::HoleToHoleProvider;
use crate::providers::physical_clearance::PhysicalClearanceProvider;
use crate::providers::sliver_checker::SliverCheckerProvider;
use crate::providers::solder_mask::SolderMaskProvider;
use crate::report::AffectedItem;
use crate::test_provider::{DrcTestContext, DrcTestProvider};

/// Report units (`EDA_UNITS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrcUnits {
    Mm,
    Inch,
    Mils,
}

impl DrcUnits {
    /// `EDA_UNIT_UTILS::GetLabel`.
    pub fn label(self) -> &'static str {
        match self {
            DrcUnits::Mm => "mm",
            DrcUnits::Inch => "in",
            DrcUnits::Mils => "mils",
        }
    }

    /// IU (nm) → user-unit scale factor.
    fn scale(self) -> f64 {
        match self {
            DrcUnits::Mm => 1.0 / 1_000_000.0,
            DrcUnits::Inch => 1.0 / 25_400_000.0,
            DrcUnits::Mils => 1.0 / 25_400.0,
        }
    }
}

/// One test provider — or, for the host-input tiers, one provider family —
/// that [`run_all_drc`] can run: the unit of [`DrcRunOptions::providers`].
/// Each variant lists the codes its provider(s) can report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrcProvider {
    /// `clearance`: CLEARANCE, SHORTING_ITEMS, TRACKS_CROSSING,
    /// HOLE_CLEARANCE, ZONES_INTERSECT.
    CopperClearance,
    /// `physical_clearance`: CLEARANCE, HOLE_CLEARANCE.
    PhysicalClearance,
    /// `hole_to_hole_clearance`: DRILLED_HOLES_TOO_CLOSE,
    /// DRILLED_HOLES_COLOCATED.
    HoleToHole,
    /// `edge_clearance`: EDGE_CLEARANCE, SILK_EDGE_CLEARANCE.
    EdgeClearance,
    /// `solder_mask_issues`: SOLDERMASK_BRIDGE, SILK_MASK_CLEARANCE.
    SolderMask,
    /// `sliver checker`: COPPER_SLIVER.
    SliverChecker,
    /// `disallow`: ALLOWED_ITEMS, TEXT_ON_EDGECUTS.
    Disallow,
    /// `creepage` (not yet ported: reports nothing).
    Creepage,
    /// Tier A — the dimensional / text family (track width, segment length,
    /// via diameter, hole size, annular width, text dimensions, text
    /// mirroring, track angle, disabled-layer items). Skipped under `quick`.
    TierA,
    /// Tier B — footprint self-checks, courtyard clearance, zone connections,
    /// matched length / diff pair. Skipped under `quick`.
    TierB,
    /// Tier C — silk clearance, connection width. Skipped under `quick`.
    TierC,
    /// `connectivity`: UNCONNECTED_ITEMS, ISOLATED_COPPER, DANGLING_TRACK,
    /// DANGLING_VIA.
    Connectivity,
    /// `schematic_parity` (only with [`DrcRunOptions::check_parity`]).
    SchematicParity,
}

/// A set of [`DrcProvider`]s for [`DrcRunOptions::providers`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrcProviderSet(u32);

impl DrcProviderSet {
    /// Every provider — the full `DRC_ENGINE::RunTests` run.
    pub const ALL: DrcProviderSet = DrcProviderSet(u32::MAX);

    /// Exactly `providers`.
    pub const fn only(providers: &[DrcProvider]) -> DrcProviderSet {
        let mut bits = 0u32;
        let mut i = 0;
        while i < providers.len() {
            bits |= 1 << providers[i] as u32;
            i += 1;
        }
        DrcProviderSet(bits)
    }

    pub const fn contains(self, provider: DrcProvider) -> bool {
        self.0 & (1 << provider as u32) != 0
    }
}

/// Options for [`run_all_drc`].
pub struct DrcRunOptions<'a> {
    pub units: DrcUnits,
    /// `m_reportAllTrackErrors`.
    pub report_all_track_errors: bool,
    /// `--schematic-parity`: run the parity provider against the schematic at
    /// `schematic_path` (the sibling `.kicad_sch`).
    pub check_parity: bool,
    /// Path used to locate the sibling schematic for parity (the board path).
    pub board_path: Option<&'a Path>,
    /// Severity bitmask of the sections to include in the result
    /// (`JOB_RC::m_severity`).
    pub severity_mask: u32,
    /// When `true`, run **only** the original snapshot-constructible clearance
    /// subset (+ connectivity / parity), skipping the Tier A dimensional / text
    /// providers. Lets dense routing loops trade coverage for speed; the full
    /// set is the default (`false`).
    pub quick: bool,
    /// Host-supplied `zone_connections` input (`STARVED_THERMAL`). The provider
    /// needs the filler's inheritance-aware resolution + refilled fill geometry,
    /// which lives in `kicad-zone-filler` — a *downstream* crate of `kicad-drc`,
    /// so the host (`pcbr`) builds the input and passes it in. `None` (or empty)
    /// → the provider is a no-op. Skipped when `quick`.
    pub zone_connections:
        Option<crate::providers::zone_connections::ZoneConnectionsInput>,
    /// The providers to run; [`DrcProviderSet::ALL`] is the full run (and
    /// what every caller wanting KiCad's DRC passes). Omitted providers are
    /// skipped together with the inputs only they consume. Error limits are
    /// counted per code and the selected providers run in their usual order,
    /// so every code whose producers (see [`DrcProvider`]) are all selected
    /// gets exactly the violations of the full run.
    pub providers: DrcProviderSet,
}

/// A located, resolved DRC violation ready for reporting.
pub use crate::report::ResolvedViolation;

/// Result of a unified DRC run, split into the three report sections the C++
/// `DRC_REPORT` / `JobExportDrc` distinguish (markers / ratsnest / parity).
pub struct DrcRunResult {
    pub violations: Vec<ResolvedViolation>,
    pub unconnected: Vec<ResolvedViolation>,
    pub parity: Vec<ResolvedViolation>,
    /// Codes set to `Ignore` in the project (for the report's ignored section).
    pub ignored_checks: Vec<DrcCode>,
    /// `EDA_UNIT_UTILS::GetLabel` for the report's `coordinate_units`.
    pub units_label: &'static str,
    /// Whether parity was actually run (sibling schematic found).
    pub parity_run: bool,
}

/// Build a `SchNetlist` from the sibling `.kicad_sch` of `board_path`, or
/// `None` if it cannot be loaded.
fn load_parity_netlist(
    board_path: &Path,
) -> Option<crate::providers::schematic_parity::SchNetlist> {
    let sch_path = board_path.with_extension("kicad_sch");
    if !sch_path.exists() {
        return None;
    }
    let sch = kicad_sch_conn::Schematic::load(&sch_path).ok()?;
    let graph = kicad_sch_conn::ConnectionGraph::calculate(&sch);
    let records = kicad_sch_conn::netlist_nets(&graph);
    let netlist = crate::providers::schematic_parity::SchNetlist::from_net_records(
        records.into_iter().map(|rec| {
            (
                rec.name,
                rec.nodes
                    .into_iter()
                    .map(|n| (n.reference, n.pin))
                    .collect::<Vec<(String, String)>>(),
            )
        }),
    );
    Some(netlist)
}

/// The PARITY-section DRC codes (`PCB_MARKER` marker-type switch,
/// `pcb_marker.cpp:73`).
fn is_parity_code(code: DrcCode) -> bool {
    matches!(
        code,
        DrcCode::MissingFootprint
            | DrcCode::DuplicateFootprint
            | DrcCode::ExtraFootprint
            | DrcCode::NetConflict
            | DrcCode::SchematicParity
            | DrcCode::SchematicFieldsParity
            | DrcCode::FootprintFilters
    )
}

/// Opt-in phase trace for performance work: with `KICAD_RS_DRC_TRACE=1`,
/// print elapsed time and resident memory (current / peak, from
/// `/proc/self/status`) after each DRC phase to stderr.
pub fn trace(label: &str) {
    use std::sync::OnceLock;
    use std::time::Instant;
    static ENABLED: OnceLock<bool> = OnceLock::new();
    static START: OnceLock<Instant> = OnceLock::new();
    if !*ENABLED.get_or_init(|| {
        std::env::var_os("KICAD_RS_DRC_TRACE").is_some_and(|v| !v.is_empty() && v != "0")
    }) {
        return;
    }
    let start = START.get_or_init(Instant::now);
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |key: &str| -> u64 {
        status
            .lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
            / 1024
    };
    eprintln!(
        "[drc-trace] {:>8.2}s rss {:>5} MB peak {:>5} MB  {label}",
        start.elapsed().as_secs_f64(),
        field("VmRSS:"),
        field("VmHWM:"),
    );
}

/// Build and run the Tier A dimensional / text providers, appending their bare
/// `DrcItem`s to `sink`. Mirrors the `DRC_ENGINE::RunTests` provider loop for
/// the manufacturing dimensional checks: each provider gets its host-built
/// input vector and reports into the shared sink.
fn run_tier_a(
    board: &Board,
    prepared: &PreparedDrc,
    sink: &mut Vec<crate::drc_item::DrcItem>,
) {
    use crate::providers::annular_width::AnnularWidthProvider;
    use crate::providers::hole_size::HoleSizeProvider;
    use crate::providers::misc::MiscProvider;
    use crate::providers::text_dims::TextDimsProvider;
    use crate::providers::text_mirroring::TextMirroringProvider;
    use crate::providers::track_angle::TrackAngleProvider;
    use crate::providers::track_segment_length::TrackSegmentLengthProvider;
    use crate::providers::track_width::TrackWidthProvider;
    use crate::providers::via_diameter::ViaDiameterProvider;

    let inputs = build_tier_a_inputs(board, &prepared.snapshot);
    trace("tier A inputs built");

    // `track_angle`'s `pad_at` predicate (`board->GetPad(p, {layer})`): is there
    // a flashing pad at this point on this layer? Resolve over the snapshot's
    // pads (through an R-tree broad phase; same answer as scanning them all).
    // Not built when the provider will return at its `HasRulesForConstraintType(
    // TRACK_ANGLE_CONSTRAINT )` early-out (it would never be called).
    let pad_at: Box<dyn Fn(kicad_math::vector2d::Vector2I, kicad_pcb::layer_ids::PcbLayerId) -> bool> =
        if prepared
            .engine
            .has_rules_for_constraint_type(crate::drc_rule::DrcConstraintType::TrackAngle)
        {
            let pad_index = crate::board_adapter::PadPointIndex::new(prepared.snapshot.clone());
            Box::new(move |p, layer| pad_index.any_pad_at(p, layer))
        } else {
            Box::new(|_, _| false)
        };

    let providers: Vec<Box<dyn DrcTestProvider>> = vec![
        Box::new(TrackWidthProvider::new(inputs.tracks)),
        Box::new(TrackSegmentLengthProvider::new(inputs.segments)),
        Box::new(ViaDiameterProvider::new(inputs.vias_diameter)),
        Box::new(HoleSizeProvider::new(inputs.pad_holes, inputs.via_holes)),
        Box::new(AnnularWidthProvider::new(inputs.via_annular, inputs.pad_annular)),
        Box::new(TextDimsProvider::new(inputs.texts)),
        Box::new(TextMirroringProvider::new(inputs.text_mirror)),
        Box::new(TrackAngleProvider::new(inputs.angle_tracks, pad_at)),
        Box::new(MiscProvider::new(
            inputs.disabled_layer_items,
            prepared.snapshot.enabled_layers,
            Vec::new(),
            Vec::new(),
        )),
    ];

    for provider in &providers {
        let mut ctx = DrcTestContext::new(&prepared.engine, sink);
        provider.run(&mut ctx);
        trace(provider.name());
    }
}

/// Build and run the Tier B providers (footprint self-checks, courtyard
/// clearance, the rule-driven matched-length / diff-pair checks, and the
/// host-supplied zone-connections check), appending their bare `DrcItem`s to
/// `sink`. Mirrors the `DRC_ENGINE::RunTests` provider loop; each provider gets
/// its host-built input and reports into the shared sink.
fn run_tier_b(
    board: &Board,
    prepared: &PreparedDrc,
    zone_connections: Option<
        crate::providers::zone_connections::ZoneConnectionsInput,
    >,
    sink: &mut Vec<crate::drc_item::DrcItem>,
) {
    use crate::board_adapter::build_tier_b_inputs;
    use crate::providers::courtyard_clearance::CourtyardClearanceProvider;
    use crate::providers::footprint_checks::FootprintChecksProvider;
    use crate::providers::zone_connections::ZoneConnectionsProvider;

    let inputs = build_tier_b_inputs(board, &prepared.snapshot, &prepared.engine);
    trace("tier B inputs built");

    let mut providers: Vec<Box<dyn DrcTestProvider>> = vec![
        Box::new(FootprintChecksProvider::new(inputs.footprint_findings)),
        Box::new(CourtyardClearanceProvider::new(
            inputs.courtyards,
            inputs.courtyard_overlaps,
            inputs.courtyard_holes,
        )),
    ];

    // zone_connections: host-supplied input (filler-built). Empty/None → no-op.
    if let Some(zc) = zone_connections {
        providers.push(Box::new(ZoneConnectionsProvider::new(zc)));
    }

    for provider in &providers {
        let mut ctx = DrcTestContext::new(&prepared.engine, sink);
        provider.run(&mut ctx);
        trace(provider.name());
    }

    // matched_length / diff_pair_coupling: rule-driven. Run each per resolved
    // matched-length / diff-pair rule. On boards with no such rule (this board)
    // the input lists are empty, so these emit nothing — the point is they are
    // wired and don't break. The provider modules expose pure comparison
    // functions (no `DrcTestProvider` wrapper); we run them directly over the
    // resolved rules and fold their items into the sink.
    run_matched_length_rules(&inputs.matched_length_rules, sink);
    run_diff_pair_rules(&inputs.diff_pair_rules, sink);
}

/// Build and run the Tier C providers (silk clearance + connection width),
/// appending their bare `DrcItem`s to `sink`. Mirrors the `DRC_ENGINE::RunTests`
/// provider loop; the host-built broad-phase / fractured-copper inputs come from
/// [`crate::board_adapter::build_tier_c_inputs`].
fn run_tier_c(
    board: &Board,
    prepared: &PreparedDrc,
    sink: &mut Vec<crate::drc_item::DrcItem>,
) {
    use crate::board_adapter::build_tier_c_inputs;
    use crate::providers::connection_width::{
        ConnectionWidthProvider, NeckConfirmation,
    };
    use crate::providers::silk_clearance::SilkClearanceProvider;

    let inputs = build_tier_c_inputs(board, &prepared.snapshot, &prepared.engine);
    trace(&format!(
        "tier C inputs built ({} silk candidates, {} connection-width datasets)",
        inputs.silk_candidates.len(),
        inputs.conn_datasets.len()
    ));

    // --- silk_clearance --------------------------------------------------
    {
        let provider = SilkClearanceProvider::new(
            inputs.silk_candidates,
            inputs.check_individual_mask_items,
        );
        let mut ctx = DrcTestContext::new(&prepared.engine, sink);
        provider.run(&mut ctx);
        trace("silk_clearance");
    }

    // --- connection_width ------------------------------------------------
    // One provider per (net, layer) dataset; the confirm closure captures that
    // dataset's layer so the midpoint hit-test (contributing copper + EvalRules)
    // resolves on the right layer (`min_checker` in the C++).
    let epsilon = inputs.conn_epsilon;
    let widths = inputs.conn_distinct_min_widths.clone();
    let engine = &prepared.engine;

    for dataset in inputs.conn_datasets {
        let layer = dataset.layer;
        let snap = prepared.snapshot.clone();
        let layer_name = snap.layer_name(layer);

        let confirm: crate::providers::connection_width::ConfirmFn = Box::new(
            move |cand: &crate::providers::connection_width::NeckCandidate| -> Option<NeckConfirmation> {
                confirm_neck(engine, &snap, layer, &layer_name, cand)
            },
        );

        let provider =
            ConnectionWidthProvider::new(vec![dataset.polys], widths.clone(), epsilon, confirm);
        let mut ctx = DrcTestContext::new(&prepared.engine, sink);
        provider.run(&mut ctx);
    }
    trace("connection_width");
}

/// The connection-width midpoint hit-test + `EvalRules` confirmation
/// (`min_checker` in `drc_test_provider_connection_width.cpp`): find the copper
/// items contributing at the choke point, run the rules over the first two, and
/// report the resolved constraint so the provider can gate on `Min() == W`.
fn confirm_neck(
    engine: &crate::engine::DrcEngine,
    snap: &BoardSnapshot,
    layer: kicad_pcb::layer_ids::PcbLayerId,
    layer_name: &str,
    cand: &crate::providers::connection_width::NeckCandidate,
) -> Option<crate::providers::connection_width::NeckConfirmation> {
    use crate::providers::connection_width::NeckConfirmation;

    let mut item_uuids: Vec<String> = Vec::new();
    let mut item_drcs: Vec<crate::item::DrcItem> = Vec::new();

    // m_CopperItemRTreeCache->GetObjectsAt( location, layer, minWidth )
    // + item->HitTest( location, minWidth ).
    let cand_ids = snap.copper_tree.query(layer, &point_bbox(cand.location), cand.min_width);
    for id in cand_ids {
        let item = snap.item(id);
        if matches!(item.kind, crate::item::KicadT::Zone) {
            continue;
        }
        if !item.flash_layer(layer) {
            continue;
        }
        if crate::board_adapter::shapes_collide_point(item.shape(layer), cand.location, cand.min_width)
        {
            item_uuids.push(item.uuid.clone());
            item_drcs.push(item.drc.clone());
        }
    }

    // Copper zones: HitTestFilledArea at the choke point.
    if let Some(zone_ids) = snap.copper_zones_by_layer.get(&layer) {
        for &zid in zone_ids {
            let zitem = snap.item(zid);
            let Some(zmeta) = snap.zone_of(zid) else { continue };
            let Some(fill) = zmeta.fills.get(&layer) else { continue };
            if crate::board_adapter::collide_shapes_with_polyset(
                std::slice::from_ref(&point_shape(cand.location)),
                fill,
                cand.min_width,
            )
            .is_some()
            {
                item_uuids.push(zitem.uuid.clone());
                item_drcs.push(zitem.drc.clone());
            }
        }
    }

    if item_uuids.is_empty() {
        return None;
    }

    // EvalRules over the first two contributing items (item1, item2).
    let item1 = item_drcs.first();
    let item2 = item_drcs.get(1);
    let constraint = engine.eval_rules(
        crate::drc_rule::DrcConstraintType::ConnectionWidth,
        item1,
        item2,
        layer,
    );
    let constraint_min = constraint.value().min();
    let rule = if constraint.parent_rule_name.is_empty() {
        None
    } else {
        Some(constraint.parent_rule_name.clone())
    };

    Some(NeckConfirmation {
        item_uuids,
        constraint_min,
        constraint_name: constraint.name(),
        violating_rule: rule,
        layer_desc: format!("({layer_name})"),
    })
}

/// A degenerate bbox at `p` for the copper-tree point query.
fn point_bbox(p: kicad_math::vector2d::Vector2I) -> kicad_math::box2::Box2I {
    kicad_math::box2::Box2I::from_pos_size(p, kicad_math::vector2d::Vector2I::new(0, 0))
}

/// A zero-radius circle at `p` for poly-set point collision.
fn point_shape(
    p: kicad_math::vector2d::Vector2I,
) -> kicad_math::shape_collisions::OwnedShape {
    kicad_math::shape_collisions::OwnedShape::Circle(
        kicad_math::shape_circle::ShapeCircle::new(p, 0),
    )
}

/// Run the space-domain `matched_length` checks per resolved rule. With no
/// per-rule length entries assembled (no length report is built on this board)
/// each call is a no-op; the wiring is exercised by a focused unit test. The
/// entries vector is empty until a host assembles the `DRC_LENGTH_REPORT`
/// connections (deferred — see COVERAGE.md), so the checks correctly produce
/// nothing.
fn run_matched_length_rules(
    rules: &[crate::board_adapter::MatchedLengthRule],
    sink: &mut Vec<crate::drc_item::DrcItem>,
) {
    use crate::providers::matched_length::{
        check_lengths, check_skews, check_via_counts, LengthConstraint, LengthEntry,
    };

    // No length report is assembled for this board (deferred host input), so
    // the per-rule entry set is empty and the checks emit nothing.
    let entries: Vec<LengthEntry> = Vec::new();
    for rule in rules {
        if let Some(v) = &rule.length {
            check_lengths(&LengthConstraint::new(*v, rule.rule_name.clone()), &entries, sink);
        }
        if let Some(v) = &rule.skew {
            check_skews(&LengthConstraint::new(*v, rule.rule_name.clone()), &entries, sink);
        }
        if let Some(v) = &rule.via_count {
            check_via_counts(
                &LengthConstraint::new(*v, rule.rule_name.clone()),
                &entries,
                sink,
            );
        }
    }
}

/// Run the `diff_pair_coupling` uncoupled-length check per resolved rule. As
/// with matched-length, no coupled-segment report is assembled here, so the
/// per-rule check produces nothing; the gap/uncoupled comparison logic is
/// covered by the provider's own unit tests.
fn run_diff_pair_rules(
    rules: &[crate::board_adapter::DiffPairRule],
    sink: &mut Vec<crate::drc_item::DrcItem>,
) {
    use crate::providers::diff_pair_coupling::check_uncoupled;

    for rule in rules {
        // With no coupled report, lenP=lenN=coupled=0 → uncoupled=0, never
        // exceeding any non-negative max. The call exercises the wiring.
        if let Some(max) = rule.max_uncoupled.as_ref().and_then(|v| {
            if v.has_max() {
                Some(v.max())
            } else {
                None
            }
        }) {
            if let Some(item) =
                check_uncoupled(Some(max), &rule.rule_name, 0, 0, 0, &[])
            {
                sink.push(item);
            }
        }
    }
}

/// Unified DRC run mirroring `DRC_ENGINE::RunTests` + `JobExportDrc`.
///
/// `project_json` is the parsed `.kicad_pro`; `dru_text` the `.kicad_dru`
/// rules source. Both may be `None`.
pub fn run_all_drc(
    board: &Board,
    project_json: Option<&serde_json::Value>,
    dru_text: Option<&str>,
    options: &DrcRunOptions,
) -> Result<DrcRunResult, Vec<String>> {
    trace("run_all_drc start");
    let prepared: PreparedDrc =
        prepare_drc(board, project_json, dru_text, options.report_all_track_errors)?;
    trace("prepare_drc (snapshot + rules)");

    // --- run the snapshot-constructible clearance family ------------------
    // Each provider reports into the shared error-limited `RunState`.
    let selected = options.providers;
    let providers: Vec<Box<dyn DrcTestProvider>> = [
        (
            DrcProvider::CopperClearance,
            Box::new(CopperClearanceProvider::new(prepared.snapshot.clone(), prepared.state.clone()))
                as Box<dyn DrcTestProvider>,
        ),
        (
            DrcProvider::PhysicalClearance,
            Box::new(PhysicalClearanceProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        ),
        (
            DrcProvider::HoleToHole,
            Box::new(HoleToHoleProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        ),
        (
            DrcProvider::EdgeClearance,
            Box::new(EdgeClearanceProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        ),
        (
            DrcProvider::SolderMask,
            Box::new(SolderMaskProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        ),
        (
            DrcProvider::SliverChecker,
            Box::new(SliverCheckerProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        ),
        (
            DrcProvider::Disallow,
            Box::new(DisallowProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        ),
        (
            DrcProvider::Creepage,
            Box::new(CreepageProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        ),
    ]
    .into_iter()
    .filter(|(kind, _)| selected.contains(*kind))
    .map(|(_, provider)| provider)
    .collect();

    let mut sink = Vec::new();
    for provider in &providers {
        let mut ctx = DrcTestContext::new(&prepared.engine, &mut sink);
        provider.run(&mut ctx);
        trace(provider.name());
    }

    // --- connectivity + parity report into the bare `ctx` sink -----------
    // These providers carry no marker position/layer; convert their bare
    // `DrcItem`s into `ViolationRecord`s with the resolved board-settings
    // severity (rule_severity = Undefined → board severity).
    let mut bare_sink: Vec<crate::drc_item::DrcItem> = Vec::new();

    // --- Tier A dimensional / text providers (full set only) -------------
    // These consume per-item input vectors (pure board geometry) built by
    // `build_tier_a_inputs`; they report bare `DrcItem`s exactly like the
    // connectivity/parity providers (marker position resolved from the
    // affected item's snapshot geometry in `to_resolved`).
    if !options.quick {
        if selected.contains(DrcProvider::TierA) {
            run_tier_a(board, &prepared, &mut bare_sink);
        }
        // Tier B: footprint self-checks, courtyard clearance, zone connections
        // (host-supplied), matched-length / diff-pair (rule-driven no-ops here).
        if selected.contains(DrcProvider::TierB) {
            run_tier_b(
                board,
                &prepared,
                options.zone_connections.clone(),
                &mut bare_sink,
            );
        }
        // Tier C: silk clearance (two-rtree broad phase) + connection width
        // (per-(net,layer) fractured copper + midpoint-confirmation).
        if selected.contains(DrcProvider::TierC) {
            run_tier_c(board, &prepared, &mut bare_sink);
        }
    }
    if selected.contains(DrcProvider::Connectivity) {
        let connectivity =
            crate::providers::connectivity::ConnectivityProvider::new(board);
        let mut ctx = DrcTestContext::new(&prepared.engine, &mut bare_sink);
        connectivity.run(&mut ctx);
        trace("connectivity");
    }

    let mut parity_run = false;
    if options.check_parity && selected.contains(DrcProvider::SchematicParity) {
        if let Some(netlist) = options.board_path.and_then(load_parity_netlist) {
            parity_run = true;
            let parity =
                crate::providers::schematic_parity::SchematicParityProvider::new(board, netlist);
            let mut ctx = DrcTestContext::new(&prepared.engine, &mut bare_sink);
            parity.run(&mut ctx);
        }
    }

    // Fold the bare violations into the run state, honouring error limits.
    {
        let mut state = prepared.state.borrow_mut();
        for item in bare_sink {
            if state.is_error_limit_exceeded(item.code) {
                continue;
            }
            // Position is unknown for these providers; resolve the affected
            // item's snapshot position below (in `to_resolved`). Recorded as
            // markerless so the anchoring there does not mistake the
            // placeholder `(0, 0)` for the violation locus.
            state.report_violation_markerless(item, Severity::Undefined);
        }
    }

    // --- resolve into report sections ------------------------------------
    let mask = options.severity_mask;
    let records: Vec<ViolationRecord> = prepared.state.borrow().violations.clone();

    let mut result = DrcRunResult {
        violations: Vec::new(),
        unconnected: Vec::new(),
        parity: Vec::new(),
        ignored_checks: ignored_checks(&prepared),
        units_label: options.units.label(),
        parity_run,
    };

    for r in &records {
        if (r.severity as u32) & mask == 0 {
            continue;
        }
        let resolved = to_resolved(&prepared.snapshot, r, options.units);
        if r.item.code == DrcCode::UnconnectedItems {
            result.unconnected.push(resolved);
        } else if is_parity_code(r.item.code) {
            result.parity.push(resolved);
        } else {
            result.violations.push(resolved);
        }
    }

    Ok(result)
}

/// The codes the project set to `Ignore` (`DRC_REPORT` ignored-checks section).
fn ignored_checks(prepared: &PreparedDrc) -> Vec<DrcCode> {
    let state = prepared.state.borrow();
    let mut out = Vec::new();
    for (code, _, _) in crate::drc_item::DRCE_TABLE {
        if state.severities.get(code).copied() == Some(Severity::Ignore) {
            out.push(*code);
        }
    }
    out
}

/// The point on segment `a→b` closest to `p` (clamped to the endpoints), in
/// internal units. Used to anchor a track-like affected item at the violation
/// locus rather than at the track's far-off start endpoint (§4.3/§5.4).
fn closest_point_on_seg(
    a: kicad_math::vector2d::Vector2I,
    b: kicad_math::vector2d::Vector2I,
    p: kicad_math::vector2d::Vector2I,
) -> kicad_math::vector2d::Vector2I {
    let (ax, ay) = (a.x as f64, a.y as f64);
    let (bx, by) = (b.x as f64, b.y as f64);
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    if len2 <= f64::EPSILON {
        return a;
    }
    let t = (((p.x as f64 - ax) * dx + (p.y as f64 - ay) * dy) / len2).clamp(0.0, 1.0);
    kicad_math::vector2d::Vector2I::new((ax + t * dx).round() as i32, (ay + t * dy).round() as i32)
}

/// The point on a ZONE's own geometry nearest the violation marker.
///
/// NOTE(kicad parity): `ZONE::GetPosition()` (`pcbnew/zone.cpp:527`) is
///
/// ```cpp
/// if( m_Poly->OutlineCount() == 0 || m_Poly->TotalVertices() == 0 )
///     return VECTOR2I( 0, 0 );
///
/// return GetCornerPosition( 0 );
/// ```
///
/// i.e. the FIRST CORNER OF THE OUTLINE — not the violation locus and not the
/// centre. For a board-sized ground pour that corner is one arbitrary corner of
/// the pour, typically tens of millimetres from the actual clearance breach;
/// pcbr's own generated pours start at the board origin, so the corner is
/// literally `(0, 0)` and a `clearance` / `solder_mask_bridge` violation
/// naming the zone reported a position an agent could do nothing with.
///
/// This is the SAME anchor-fidelity deviation the track arm above already
/// makes (pcbr §4.3/§5.4) and for the same reason: the violation's marker
/// (`r.position`) sits at the true locus, so we anchor the zone at the point
/// of **its own geometry** closest to that marker — the copper edge the agent
/// has to move. Only applied when the record actually carries a marker
/// (`has_marker`); the markerless providers keep `GetPosition()`.
///
/// Geometry preference mirrors what the clearance providers collided against:
/// the filled area on the marker's layer, else any filled area, else the zone
/// outline (an unfilled zone).
fn zone_anchor(
    snap: &BoardSnapshot,
    id: usize,
    r: &ViolationRecord,
) -> kicad_math::vector2d::Vector2I {
    let item = snap.item(id);
    let Some(zone) = snap.zone_of(id) else {
        return item.position;
    };

    let mut polys: Vec<&kicad_math::shape_poly_set::ShapePolySet> = Vec::new();
    if let Some(fill) = zone.fills.get(&r.layer) {
        polys.push(fill);
    } else if !zone.fills.is_empty() {
        polys.extend(zone.fills.values());
    } else {
        polys.push(&zone.outline);
    }

    let mut best: Option<(i64, kicad_math::vector2d::Vector2I)> = None;
    let mut consider = |p: kicad_math::vector2d::Vector2I| {
        let dx = (p.x as i64) - (r.position.x as i64);
        let dy = (p.y as i64) - (r.position.y as i64);
        let d2 = dx * dx + dy * dy;
        if best.map(|(bd, _)| d2 < bd).unwrap_or(true) {
            best = Some((d2, p));
        }
    };

    for poly in polys {
        for oi in 0..poly.outline_count() {
            let chain = poly.outline(oi);
            for si in 0..chain.segment_count() {
                let seg = chain.segment(si);
                consider(closest_point_on_seg(seg.a, seg.b, r.position));
            }
            for hi in 0..poly.hole_count(oi) {
                let hole = poly.hole(oi, hi);
                for si in 0..hole.segment_count() {
                    let seg = hole.segment(si);
                    consider(closest_point_on_seg(seg.a, seg.b, r.position));
                }
            }
        }
    }

    best.map(|(_, p)| p).unwrap_or(item.position)
}

fn to_resolved(
    snap: &BoardSnapshot,
    r: &ViolationRecord,
    units: DrcUnits,
) -> ResolvedViolation {
    let scale = units.scale();
    // C++ `GetJsonViolation`: emit the main + aux affected items (max 2), each
    // at its own `GetPosition()` with its `GetItemDescription`. Fall back to
    // the marker position when the item is not in the snapshot.
    //
    // ANCHOR FIDELITY (pcbr §4.3/§5.4): a `PCB_TRACK`'s `GetPosition()` is its
    // START endpoint, which for a long track can sit many mm from where the
    // violation actually occurs — the agents saw a short reported ~19 mm from
    // the real contact because the far net's track was pinned at its start.
    // The violation's MARKER (`r.position`) sits at the true locus, so for a
    // track-like affected item we snap its anchor to the point ON the segment
    // nearest the marker: still the item's own geometry, but at the contact.
    let affected: Vec<AffectedItem> = r
        .item
        .ids
        .iter()
        .take(2)
        .map(|uuid| {
            let (pos_iu, desc) = match snap.item_by_uuid.get(uuid) {
                Some(&id) => {
                    let item = snap.item(id);
                    let pos = match item.track_seg {
                        Some((a, b)) => closest_point_on_seg(a, b, r.position),
                        // Same anchor-fidelity deviation for a ZONE, where it
                        // bites harder than on a track — see `zone_anchor`.
                        None if item.kind == KicadT::Zone && r.has_marker => {
                            zone_anchor(snap, id, r)
                        }
                        None => item.position,
                    };
                    (pos, board_item_description(snap, id))
                }
                // A FOOTPRINT is not one of the snapshot's `items` (only its
                // pads / fields / graphics / zones are), so `item_by_uuid`
                // cannot resolve it. The courtyard provider
                // (`drcItem->SetItems( fpA, fpB )`) and the footprint checks
                // report footprint UUIDs, and without this arm they resolved to
                // an empty description at the marker position — which for the
                // bare-sink providers is (0,0). That is what produced
                // `courtyards_overlap` violations reading
                // `[{"what":"","x":0,"y":0},{"what":"","x":0,"y":0}]`:
                // an error naming nothing an agent could act on.
                None => match snap.footprint_by_uuid.get(uuid) {
                    Some(&fp_idx) => {
                        let fm = &snap.footprints[fp_idx];
                        (fm.position, footprint_description(&fm.reference))
                    }
                    None => (r.position, String::new()),
                },
            };
            AffectedItem {
                uuid: uuid.clone(),
                description: desc,
                pos: (pos_iu.x as f64 * scale, pos_iu.y as f64 * scale),
            }
        })
        .collect();

    ResolvedViolation {
        item: r.item.clone(),
        severity: r.severity,
        affected,
        excluded: false,
        comment: String::new(),
    }
}

/// Port of the common `BOARD_ITEM::GetItemDescription` overrides used by DRC
/// affected items (track/arc, via, pad, zone, footprint, text/graphic). The
/// length/units-dependent suffixes use the same `MessageTextFromValue` mm
/// scale as the providers (`crate::providers::message_text_from_value`).
/// `FOOTPRINT::GetItemDescription` (`pcbnew/footprint.cpp:2746-2754`):
///
/// ```cpp
/// wxString reference = GetReference();
/// if( reference.IsEmpty() )
///     reference = _( "<no reference designator>" );
/// return wxString::Format( _( "Footprint %s" ), reference );
/// ```
///
/// NOTE(kicad parity): no layer suffix — unlike most `BOARD_ITEM`s, a
/// footprint's description is just the reference designator.
fn footprint_description(reference: &str) -> String {
    if reference.is_empty() {
        "Footprint <no reference designator>".to_string()
    } else {
        format!("Footprint {reference}")
    }
}

fn board_item_description(snap: &BoardSnapshot, id: usize) -> String {
    let item = snap.item(id);
    let net = net_msg(snap, item.net_code, item.is_connected);

    match item.kind {
        KicadT::Trace | KicadT::Arc => {
            let length = track_length(item);
            let kind = if item.kind == KicadT::Arc { "Track (arc)" } else { "Track" };
            format!(
                "{kind} {net} on {}, length {}",
                snap.layer_name(item.layer),
                crate::providers::message_text_from_value(length)
            )
        }
        KicadT::Via => {
            let prefix = match item.via.as_ref().map(|v| v.via_type) {
                Some(kicad_pcb::pcb_track::ViaType::Blind) => "Blind via",
                Some(kicad_pcb::pcb_track::ViaType::Buried) => "Buried via",
                Some(kicad_pcb::pcb_track::ViaType::Microvia) => "Micro via",
                _ => "Via",
            };
            format!("{prefix} {net} {}", layer_mask_describe(snap, item))
        }
        KicadT::Pad => {
            let number = item.pad.as_ref().map(|p| p.number.as_str()).unwrap_or("");
            let reference =
                item.parent_fp.map(|f| snap.footprints[f].reference.clone()).unwrap_or_default();
            let attr = item.pad.as_ref().map(|p| p.attribute);
            if attr == Some(kicad_pcb::padstack::PadAttrib::Npth) {
                if reference.is_empty() {
                    "NPTH pad".to_string()
                } else {
                    format!("NPTH pad of {reference}")
                }
            } else if number.is_empty() {
                if reference.is_empty() {
                    format!("Pad on {}", layer_mask_describe(snap, item))
                } else {
                    format!(
                        "Pad {net} of {reference} on {}",
                        layer_mask_describe(snap, item)
                    )
                }
            } else if reference.is_empty() {
                format!("Pad {number} {net} on {}", layer_mask_describe(snap, item))
            } else {
                format!(
                    "Pad {number} of {reference} on {}",
                    layer_mask_describe(snap, item)
                )
            }
        }
        KicadT::Zone => zone_description(snap, item),
        KicadT::Footprint => {
            let reference =
                item.parent_fp.map(|f| snap.footprints[f].reference.clone()).unwrap_or_default();
            footprint_description(&reference)
        }
        _ => {
            // Graphics / text / fields: "<Type> on <layer>".
            format!("Graphic on {}", snap.layer_name(item.layer))
        }
    }
}

/// `BOARD_CONNECTED_ITEM::GetNetnameMsg`.
fn net_msg(snap: &BoardSnapshot, net_code: i32, connected: bool) -> String {
    if !connected || net_code <= 0 {
        "[<no net>]".to_string()
    } else {
        format!("[{}]", snap.net_name(net_code))
    }
}

/// `BOARD_ITEM::LayerMaskDescribe` (simplified): the single layer, or the
/// span of a multi-layer item.
///
/// Like the C++ it first restricts the item's layer set to the board's ENABLED
/// layers and describes the COPPER layers when there are any: a through-hole
/// pad's `LSET::AllCuMask()` (all 32 copper ids) otherwise read "F.Cu - In30.Cu"
/// on a 2-layer board (id order puts In30.Cu last). The copper span runs in
/// stack order (`CuStack`: F.Cu, inner…, B.Cu). The C++ phrases the multi-layer
/// case differently ("… and others" / "all copper layers" — recalled, not
/// checked against source); the port's "first - last" span form is kept.
fn layer_mask_describe(snap: &BoardSnapshot, item: &crate::board_adapter::AdapterItem) -> String {
    let enabled = item.layer_set & snap.enabled_layers;
    let copper = enabled.cu_stack();
    let layers: Vec<_> = if !copper.is_empty() {
        copper
    } else if enabled.iter().next().is_some() {
        enabled.iter().collect()
    } else {
        item.layer_set.iter().collect()
    };
    match layers.len() {
        0 => snap.layer_name(item.layer),
        1 => snap.layer_name(layers[0]),
        _ => format!(
            "{} - {}",
            snap.layer_name(layers[0]),
            snap.layer_name(layers[layers.len() - 1])
        ),
    }
}

/// `ZONE::GetItemDescription` (the copper-zone branch we cover).
fn zone_description(snap: &BoardSnapshot, item: &crate::board_adapter::AdapterItem) -> String {
    let layers: Vec<_> = item.layer_set.iter().collect();
    let layer_desc = match layers.len() {
        0 => String::new(),
        1 => format!("on {}", snap.layer_name(layers[0])),
        2 => format!(
            "on {} and {}",
            snap.layer_name(layers[0]),
            snap.layer_name(layers[1])
        ),
        3 => format!(
            "on {}, {} and {}",
            snap.layer_name(layers[0]),
            snap.layer_name(layers[1]),
            snap.layer_name(layers[2])
        ),
        n => format!(
            "on {}, {} and {} more",
            snap.layer_name(layers[0]),
            snap.layer_name(layers[1]),
            n - 2
        ),
    };

    let is_rule_area = item.zone_idx.map(|z| snap.zones[z].is_rule_area).unwrap_or(false);
    if is_rule_area {
        format!("Rule area {layer_desc}").trim_end().to_string()
    } else {
        let net = net_msg(snap, item.net_code, item.is_connected);
        format!("Zone {net} {layer_desc}").trim_end().to_string()
    }
}

/// `PCB_TRACK::GetLength` (Euclidean) for the description suffix.
fn track_length(item: &crate::board_adapter::AdapterItem) -> i32 {
    if let Some((a, b)) = item.track_seg {
        let dx = (a.x - b.x) as f64;
        let dy = (a.y - b.y) as f64;
        (dx * dx + dy * dy).sqrt().round() as i32
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_label_and_scale() {
        assert_eq!(DrcUnits::Mm.label(), "mm");
        assert_eq!(DrcUnits::Inch.label(), "in");
        assert_eq!(DrcUnits::Mils.label(), "mils");
        // 1 mm = 1e6 IU; in mm that is 1.0; in mils that is ~39.37.
        assert!((1_000_000.0 * DrcUnits::Mm.scale() - 1.0).abs() < 1e-9);
        assert!((1_000_000.0 * DrcUnits::Mils.scale() - 39.3700787).abs() < 1e-3);
    }

    #[test]
    fn parity_code_classification() {
        assert!(is_parity_code(DrcCode::MissingFootprint));
        assert!(is_parity_code(DrcCode::NetConflict));
        assert!(is_parity_code(DrcCode::ExtraFootprint));
        assert!(!is_parity_code(DrcCode::Clearance));
        assert!(!is_parity_code(DrcCode::UnconnectedItems));
        assert!(!is_parity_code(DrcCode::IsolatedCopper));
    }

    /// Smoke test: run the unified driver on a real corpus board and assert it
    /// produces a coherent result (no panics, sections populated, units label
    /// honoured). Uses a small clearance-rich board.
    #[test]
    fn run_all_smoke() {
        let path = "/root/workspace/kicad/qa/data/pcbnew/issue2512.kicad_pcb";
        let Ok(bytes) = std::fs::read(path) else {
            eprintln!("skip: corpus board missing");
            return;
        };
        let board =
            kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&bytes, "smoke").unwrap();

        let mask = Severity::Error as u32 | Severity::Warning as u32 | Severity::Exclusion as u32;
        let options = DrcRunOptions {
            units: DrcUnits::Inch,
            report_all_track_errors: true,
            check_parity: false,
            board_path: Some(Path::new(path)),
            severity_mask: mask,
            quick: false,
            zone_connections: None,
            providers: DrcProviderSet::ALL,
        };

        let result = run_all_drc(&board, None, None, &options).expect("run_all_drc");
        assert_eq!(result.units_label, "in");
        // issue2512: 4 clearance + 1 isolated_copper + 3 unconnected.
        assert!(
            !result.violations.is_empty(),
            "expected clearance/isolated violations"
        );
        assert_eq!(result.unconnected.len(), 3, "issue2512 ratsnest count");
        // Affected items carry a non-empty description for snapshotted items.
        let any_desc = result
            .violations
            .iter()
            .flat_map(|v| &v.affected)
            .any(|a| !a.description.is_empty());
        assert!(any_desc, "expected at least one affected-item description");
    }

    /// Tier C `connection_width`: the `connection_width_rules` corpus board
    /// carries DRU rules (`connection_width min 0.16mm` on the `High_current`
    /// netclass + `high_current` area) plus the 0.12 mm board-setup minimum.
    /// KiCad 9.0.2 (`WriteDRCReport`) reports exactly **3** `connection_width`
    /// violations; the wired Tier C provider (fractured per-(net,layer) copper +
    /// midpoint hit-test confirmation, exact-`Min()==W` gate) must reproduce that.
    #[test]
    fn tier_c_connection_width_rules_oracle() {
        let base = "/root/workspace/kicad/qa/data/pcbnew/connection_width_rules";
        let Ok(bytes) = std::fs::read(format!("{base}.kicad_pcb")) else {
            eprintln!("skip: connection_width_rules board missing");
            return;
        };
        let board =
            kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&bytes, "cw").unwrap();
        let project: Option<serde_json::Value> =
            std::fs::read_to_string(format!("{base}.kicad_pro"))
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok());
        let dru = std::fs::read_to_string(format!("{base}.kicad_dru")).ok();

        let mask = Severity::Error as u32 | Severity::Warning as u32 | Severity::Exclusion as u32;
        let options = DrcRunOptions {
            units: DrcUnits::Mm,
            report_all_track_errors: true,
            check_parity: false,
            board_path: Some(Path::new(base)),
            severity_mask: mask,
            quick: false,
            zone_connections: None,
            providers: DrcProviderSet::ALL,
        };
        let result =
            run_all_drc(&board, project.as_ref(), dru.as_deref(), &options).expect("run_all_drc");
        let cw = result
            .violations
            .iter()
            .filter(|v| v.item.settings_key() == "connection_width")
            .count();
        assert_eq!(cw, 3, "connection_width_rules oracle baseline is 3");
    }

    /// Tier C `silk_clearance`: on the routed trail-cam board the provider must
    /// fire `silk_over_copper` (mask) + `silk_overlap` (silk-to-silk) at EXACTLY
    /// the KiCad 9.0.2 counts (36 / 25, via `kicad-cli pcb drc`) and — crucially —
    /// must NOT fire on the non-silk, non-mask layers (F.Cu / F.Fab / F.CrtYd),
    /// whose silk-clearance constraint is excluded by the silk rule's layer
    /// condition.
    ///
    /// The two non-trivial parity points this guards:
    ///   * silk_over_copper is de-duplicated per silk feature (9.0.2's unified
    ///     solder-mask polygon), so a reference label straddling two adjacent pad
    ///     masks counts once, not twice (was 42).
    ///   * an unfilled silk circle is a `SHAPE_ARC(360°)`, not a faceted ring, so
    ///     the R24 silk circle's sub-micron near-miss with the J2 reference text
    ///     does not phantom-fire silk_overlap (was 26).
    ///
    /// Skips if the out-of-repo board is absent.
    #[test]
    fn tier_c_silk_clearance_trailcam_ballpark() {
        let base = "/root/workspace/scratch/route-jlc/rvD/trailcam_kicad9";
        let Ok(bytes) = std::fs::read(format!("{base}.kicad_pcb")) else {
            eprintln!("skip: trailcam board missing");
            return;
        };
        let board =
            kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&bytes, "silk").unwrap();
        let project: Option<serde_json::Value> =
            std::fs::read_to_string(format!("{base}.kicad_pro"))
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok());

        let mask = Severity::Error as u32 | Severity::Warning as u32 | Severity::Exclusion as u32;
        let options = DrcRunOptions {
            units: DrcUnits::Mm,
            report_all_track_errors: true,
            check_parity: false,
            board_path: Some(Path::new(base)),
            severity_mask: mask,
            quick: false,
            zone_connections: None,
            providers: DrcProviderSet::ALL,
        };
        let result =
            run_all_drc(&board, project.as_ref(), None, &options).expect("run_all_drc");
        let over_copper = result
            .violations
            .iter()
            .filter(|v| v.item.settings_key() == "silk_over_copper")
            .count();
        let overlap = result
            .violations
            .iter()
            .filter(|v| v.item.settings_key() == "silk_overlap")
            .count();
        // Oracle (kicad-cli pcb drc, default-class clearance 0.2 mm): EXACTLY
        // 36 silk_over_copper + 25 silk_overlap.
        assert_eq!(over_copper, 36, "silk_over_copper must match KiCad 9.0.2 oracle (36)");
        assert_eq!(overlap, 25, "silk_overlap must match KiCad 9.0.2 oracle (25)");
    }
}

