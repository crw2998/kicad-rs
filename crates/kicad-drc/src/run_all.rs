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
//!
//! The remaining providers (the dimensional / silk / courtyard / connection-
//! width / zone-connection / footprint-self-check families) need host-built
//! input vectors that `board_adapter` does not yet assemble; they are
//! documented as known gaps in `COVERAGE.md` ("Run-all driver"). The error
//! sectioning, severity gating, error limits and report wiring are complete
//! for every code, so adding those providers is additive.

use std::path::Path;

use kicad_pcb::board::Board;

use crate::board_adapter::{prepare_drc, BoardSnapshot, PreparedDrc, ViolationRecord};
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
    let prepared: PreparedDrc =
        prepare_drc(board, project_json, dru_text, options.report_all_track_errors)?;

    // --- run the snapshot-constructible clearance family ------------------
    // Each provider reports into the shared error-limited `RunState`.
    let providers: Vec<Box<dyn DrcTestProvider>> = vec![
        Box::new(CopperClearanceProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(PhysicalClearanceProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(HoleToHoleProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(EdgeClearanceProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(SolderMaskProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(SliverCheckerProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(DisallowProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(CreepageProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
    ];

    let mut sink = Vec::new();
    for provider in &providers {
        let mut ctx = DrcTestContext::new(&prepared.engine, &mut sink);
        provider.run(&mut ctx);
    }

    // --- connectivity + parity report into the bare `ctx` sink -----------
    // These providers carry no marker position/layer; convert their bare
    // `DrcItem`s into `ViolationRecord`s with the resolved board-settings
    // severity (rule_severity = Undefined → board severity).
    let mut bare_sink: Vec<crate::drc_item::DrcItem> = Vec::new();
    {
        let connectivity =
            crate::providers::connectivity::ConnectivityProvider::new(board);
        let mut ctx = DrcTestContext::new(&prepared.engine, &mut bare_sink);
        connectivity.run(&mut ctx);
    }

    let mut parity_run = false;
    if options.check_parity {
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
            // item's snapshot position below (in `to_affected`).
            let position = kicad_math::vector2d::Vector2I::default();
            state.report_violation(
                item,
                position,
                kicad_pcb::layer_ids::PcbLayerId::UndefinedLayer,
                Severity::Undefined,
            );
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
                        None => item.position,
                    };
                    (pos, board_item_description(snap, id))
                }
                None => (r.position, String::new()),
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
            format!("Footprint {reference} on {}", snap.layer_name(item.layer))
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
fn layer_mask_describe(snap: &BoardSnapshot, item: &crate::board_adapter::AdapterItem) -> String {
    let layers: Vec<_> = item.layer_set.iter().collect();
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
}

