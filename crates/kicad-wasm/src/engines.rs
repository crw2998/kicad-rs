//! Engine operation bodies: DRC, ERC, zone-fill, plot, fab, netlist.
//!
//! "Results with violations" (DRC/ERC) are `Ok(report)`, never errors — errors
//! mean "could not run" (design §5). Plot/fab return the produced files' bytes.
//!
//! Determinism: where an engine takes a date/time the wasm build has no wall
//! clock (io-audit: `unix_now()` epoch-stubbed), so headers use a fixed stamp
//! ([`crate::sch_api::NETLIST_DATE`] for netlists). Saves elsewhere go through
//! the VFS `atomic_write`.

use kicad_drc::drc_rule::Severity as DrcSeverity;
use kicad_drc::report::ResolvedViolation;
use kicad_drc::run_all::{run_all_drc, DrcRunOptions, DrcUnits};

use kicad_erc::erc_item::item_info;
use kicad_erc::{run_erc as run_erc_engine, ErcSettings, Severity as ErcSeverity};

use kicad_pcb::pcb_plot_params::{DrillMarks, PcbPlotParams, PlotFormat as PcbFormat};
use kicad_pcb_plot::pcb_plotter::{plot_gerbers_job, PcbPlotter};
use kicad_pcb_plot::ColorSettings;

use kicad_fab::export_d356::Ipc356dWriter;
use kicad_fab::export_gencad_writer::GencadExporter;
use kicad_fab::gendrill_excellon_writer::ExcellonWriter;
use kicad_fab::gendrill_gerber_writer::GerberDrillWriter;
use kicad_fab::gendrill_writer_base::ZerosFmt;
use kicad_fab::place_file_exporter::PlaceFileExporter;

use kicad_plot::types::PlotFormat as SchKicadFormat;
use kicad_sch_conn::ConnectionGraph;
use kicad_sch_plot::{SchPlotOpts, SchPlotter};
use kicad_zone_filler::zone_filler::FillOptions;
use kicad_zone_filler::ZoneFiller;

use crate::error::{ApiError, ApiResult};
use crate::registry::{DocHandle, Registry};
use crate::sch_api;
use crate::types::{
    DrcReport, ErcReport, FabOutput, NetlistFormat, OutputFile, PlotFormat, Severity, SchPlotFormat,
    Violation,
};
use crate::vfs::SessionVfs;

// Generator version string used in plot/gerber headers; matches kicad-cli-rs.
const GENERATOR_VERSION: &str = "9.0.2";

// ---- DRC (board) ---------------------------------------------------------

/// The default DRC severity mask (`JOB_RC` default): Error | Warning.
fn default_drc_mask() -> u32 {
    DrcSeverity::Error as u32 | DrcSeverity::Warning as u32
}

fn drc_severity(s: DrcSeverity) -> Severity {
    match s {
        DrcSeverity::Error | DrcSeverity::Undefined => Severity::Error,
        DrcSeverity::Warning | DrcSeverity::Info | DrcSeverity::Action | DrcSeverity::Debug => {
            Severity::Warning
        }
        DrcSeverity::Exclusion => Severity::Exclusion,
        DrcSeverity::Ignore => Severity::Ignore,
    }
}

fn drc_violation(r: &ResolvedViolation) -> Violation {
    Violation {
        code: r.item.settings_key().to_string(),
        severity: drc_severity(r.severity),
        message: r.item.error_message(),
        position: None,
        items: r.item.ids.clone(),
    }
}

/// Run all DRC checks. `project_path` / `rules_path` are optional VFS paths to
/// the `.kicad_pro` / `.kicad_dru` companions; when present their bytes are
/// read through the VFS and fed to `run_all_drc`.
///
/// Schematic-parity is **not** run on wasm (it needs a sibling `.kicad_sch`
/// loaded from the OS path); the board-side checks (clearance family,
/// connectivity) run fully.
pub fn run_drc(
    reg: &Registry,
    vfs: &SessionVfs,
    handle: DocHandle,
    project_path: Option<&str>,
    rules_path: Option<&str>,
) -> ApiResult<DrcReport> {
    // Read optional companions outside the borrow.
    let project: Option<serde_json::Value> = match project_path {
        Some(p) => {
            let text = String::from_utf8(vfs.read(p)?)
                .map_err(|e| ApiError::parse(e.to_string()).with_detail(p.to_string()))?;
            Some(serde_json::from_str(&text).map_err(|e| ApiError::parse(e.to_string()))?)
        }
        None => None,
    };
    let dru: Option<String> = match rules_path {
        Some(p) => Some(
            String::from_utf8(vfs.read(p)?)
                .map_err(|e| ApiError::parse(e.to_string()).with_detail(p.to_string()))?,
        ),
        None => None,
    };

    reg.with_board(handle, |doc| {
        let options = DrcRunOptions {
            units: DrcUnits::Mm,
            report_all_track_errors: false,
            check_parity: false,
            board_path: None,
            severity_mask: default_drc_mask(),
            quick: false,
            zone_connections: None,
            providers: kicad_drc::run_all::DrcProviderSet::ALL,
        };
        let result = run_all_drc(&doc.board, project.as_ref(), dru.as_deref(), &options)
            .map_err(|errs| ApiError::engine(format!("DRC failed: {}", errs.join("; "))))?;

        Ok(DrcReport {
            violations: result.violations.iter().map(drc_violation).collect(),
            unconnected: result.unconnected.iter().map(drc_violation).collect(),
            parity: result.parity.iter().map(drc_violation).collect(),
        })
    })
}

// ---- ERC (schematic) -----------------------------------------------------

/// The default ERC severity mask: Error | Warning.
fn default_erc_mask() -> u32 {
    ErcSeverity::Error as u32 | ErcSeverity::Warning as u32
}

fn erc_severity(s: ErcSeverity) -> Severity {
    match s {
        ErcSeverity::Error | ErcSeverity::Undefined => Severity::Error,
        ErcSeverity::Warning | ErcSeverity::Info | ErcSeverity::Action | ErcSeverity::Debug => {
            Severity::Warning
        }
        ErcSeverity::Exclusion => Severity::Exclusion,
        ErcSeverity::Ignore => Severity::Ignore,
    }
}

/// Run ERC over the loaded schematic. `project_path` is the optional `.kicad_pro`
/// (its `erc` block tunes severities); when absent, default severities apply.
///
/// The library-symbol-issue subset (`TestLibSymbolIssues`) needs sym-lib-table
/// and config-home files that the headless wasm build does not stage, so it is
/// not run here (matching the io-audit "those ERC sub-checks no-op" note).
pub fn run_erc(reg: &Registry, vfs: &SessionVfs, handle: DocHandle, project_path: Option<&str>) -> ApiResult<ErcReport> {
    let mut settings = ErcSettings::new();
    if let Some(p) = project_path {
        if let Ok(bytes) = vfs.read(p) {
            if let Ok(text) = String::from_utf8(bytes) {
                if let Ok(doc) = serde_json::from_str::<serde_json::Value>(&text) {
                    if let Some(erc) = doc.get("erc") {
                        settings.apply_project_json(erc);
                    }
                }
            }
        }
    }

    reg.with_sch(handle, |doc| {
        let graph = ConnectionGraph::calculate(&doc.schematic);
        let violations = run_erc_engine(&graph, &settings, false);
        let mask = default_erc_mask();

        let mut out = Vec::new();
        for v in &violations {
            let sev = settings.severity(v.code);
            if (sev as u32) & mask == 0 {
                continue;
            }
            let info = item_info(v.code);
            let message = if v.message.is_empty() {
                info.message.to_string()
            } else {
                v.message.clone()
            };
            out.push(Violation {
                code: info.settings_key.to_string(),
                severity: erc_severity(sev),
                message,
                position: None,
                items: v.item_uuids.iter().map(|u| u.as_string()).collect(),
            });
        }
        Ok(ErcReport { violations: out })
    })
}

// ---- Zone fill (board) ---------------------------------------------------

/// Refill all zones in place (kiapi `RefillZones`). Mirrors the
/// `kicad-zone-filler` driver: `prepare_drc` for the rule engine + snapshot,
/// then `ZoneFiller::fill` over every zone.
pub fn refill_zones(reg: &Registry, handle: DocHandle) -> ApiResult<()> {
    reg.with_board_mut(handle, |doc| {
        let prepared = kicad_drc::board_adapter::prepare_drc(&doc.board, None, None, true)
            .map_err(|errs| ApiError::engine(format!("zone-fill prepare failed: {}", errs.join("; "))))?;
        let zone_idx: Vec<usize> = (0..doc.board.zones.len()).collect();
        let mut filler = ZoneFiller::new(
            &mut doc.board,
            &prepared.engine,
            prepared.snapshot.clone(),
            FillOptions::default(),
        );
        filler.fill(&zone_idx, false);
        Ok(())
    })
}

// ---- PCB plot / export (board → bytes) -----------------------------------

#[allow(clippy::field_reassign_with_default)]
fn pcb_plot_params(format: PlotFormat) -> PcbPlotParams {
    let mut opts = PcbPlotParams::default();
    opts.format = match format {
        PlotFormat::Gerber => PcbFormat::Gerber,
        PlotFormat::Svg => PcbFormat::Svg,
        PlotFormat::Pdf => PcbFormat::Pdf,
        PlotFormat::Dxf => PcbFormat::Dxf,
        PlotFormat::Postscript => PcbFormat::Post,
    };
    opts.scale = 1.0;
    opts.auto_scale = false;
    if format == PlotFormat::Gerber {
        opts.drill_marks = DrillMarks::NoDrillShape;
    }
    opts.svg_precision = 4;
    opts
}

/// Plot the board to the given format, returning the produced files' bytes.
/// `layers` is an optional layer-id subset; `None` uses the board's enabled
/// stackup-for-plotting sequence.
pub fn plot_board(
    reg: &Registry,
    handle: DocHandle,
    format: PlotFormat,
    layers: Option<&[i32]>,
) -> ApiResult<Vec<OutputFile>> {
    reg.with_board(handle, |doc| {
        let board = &doc.board;
        let opts = pcb_plot_params(format);

        let layer_seq: Vec<kicad_pcb::layer_ids::PcbLayerId> = match layers {
            Some(ids) => ids
                .iter()
                .filter_map(|&i| kicad_pcb::layer_ids::PcbLayerId::from_i32(i))
                .collect(),
            None => board.enabled_layers().seq_stackup_for_plotting(),
        };
        if layer_seq.is_empty() {
            return Err(ApiError::validation("no layers selected for plotting"));
        }

        let outputs = if format == PlotFormat::Gerber {
            // Multi-file gerber job (one file per layer), matching `pcb export
            // gerbers`. Output dir is irrelevant (we return bytes); use ".".
            let colors = ColorSettings::default_theme();
            plot_gerbers_job(board, &opts, &layer_seq, &[], ".", &colors, GENERATOR_VERSION)
                .map_err(|e| ApiError::engine(format!("plot failed: {e}")))?
        } else {
            // Single-file formats: SVG/PDF/DXF/PS into one document. In single
            // mode the output path IS the file path, so build `<base>.<ext>`
            // exactly like kicad-cli's single-mode default — `OutputFile
            // .file_name` must be a usable name, not the placeholder directory
            // (a previous revision passed "." here, making every returned
            // `file_name` the literal string ".").
            let single = !matches!(format, PlotFormat::Dxf);
            let out_path = if single {
                let ext = match format {
                    PlotFormat::Svg => "svg",
                    PlotFormat::Pdf => "pdf",
                    PlotFormat::Postscript => "ps",
                    PlotFormat::Dxf | PlotFormat::Gerber => unreachable!(),
                };
                format!("{}.{ext}", board_base(board))
            } else {
                ".".to_owned()
            };
            let mut plotter = PcbPlotter::new(board, &opts);
            plotter.generator_version = GENERATOR_VERSION.to_owned();
            plotter
                .plot(&out_path, &layer_seq, &[], false, single, None, None, None)
                .map_err(|e| ApiError::engine(format!("plot failed: {e}")))?
        };

        Ok(outputs
            .into_iter()
            .map(|o| OutputFile { file_name: o.file_name, bytes: o.bytes })
            .collect())
    })
}

// ---- Schematic plot (schematic → bytes) ----------------------------------

/// Plot the schematic to the given format. Re-loads the schematic from the VFS
/// (`SchPlotter::new` consumes the `Schematic` by value, so we keep the open
/// document intact and load a fresh copy for plotting).
pub fn plot_schematic(
    reg: &Registry,
    vfs: &SessionVfs,
    handle: DocHandle,
    format: SchPlotFormat,
) -> ApiResult<Vec<OutputFile>> {
    let root_path = reg.with_sch(handle, |doc| Ok(doc.root_path.clone()))?;
    if root_path.is_empty() {
        return Err(ApiError::validation("schematic has no source path to re-load for plotting"));
    }
    let schematic = sch_api::load_schematic(vfs, &root_path)?;
    let mut plotter = SchPlotter::new(schematic);

    let opts = SchPlotOpts { plot_all: true, ..SchPlotOpts::default() };
    let fmt = match format {
        SchPlotFormat::Svg => SchKicadFormat::Svg,
        SchPlotFormat::Pdf => SchKicadFormat::Pdf,
    };

    let outputs = plotter
        .plot(fmt, &opts)
        .map_err(|e| ApiError::engine(format!("schematic plot failed: {e}")))?;

    Ok(outputs
        .into_iter()
        .map(|o| OutputFile {
            file_name: o
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            bytes: o.bytes,
        })
        .collect())
}

// ---- Fab outputs (board → bytes) -----------------------------------------

/// Produce a fabrication output (drill / position / IPC-D-356 / GenCAD),
/// returning the file bytes. Defaults mirror `kicad-cli`'s job defaults.
pub fn export_fab(reg: &Registry, handle: DocHandle, output: FabOutput) -> ApiResult<Vec<OutputFile>> {
    reg.with_board(handle, |doc| {
        let board = &doc.board;
        let files = match output {
            FabOutput::DrillExcellon => {
                // Defaults: metric, decimal zeros, absolute origin, combined.
                let mut w = ExcellonWriter::new(board);
                w.set_format(true, ZerosFmt::Decimal, 3, 3);
                w.set_options(false, false, kicad_math::vector2d::Vector2I::new(0, 0), true);
                w.set_route_mode_for_oval_holes(false);
                w.create_drill_files()
                    .into_iter()
                    .map(|f| OutputFile { file_name: f.filename, bytes: f.contents.into_bytes() })
                    .collect()
            }
            FabOutput::DrillGerber => {
                let mut w = GerberDrillWriter::new(board);
                w.set_format(6);
                w.set_options(kicad_math::vector2d::Vector2I::new(0, 0));
                w.create_drill_files()
                    .into_iter()
                    .map(|f| OutputFile { file_name: f.filename, bytes: f.contents })
                    .collect()
            }
            FabOutput::Position => {
                // Defaults: inches, both sides, ASCII (not CSV), absolute origin.
                let exporter = PlaceFileExporter::new(
                    board, false, false, false, false, false, true, true, false, false, false,
                );
                let data = exporter.gen_position_data();
                vec![OutputFile {
                    file_name: format!("{}.pos", board_base(board)),
                    bytes: data.into_bytes(),
                }]
            }
            FabOutput::IpcD356 => {
                let w = Ipc356dWriter::new(board);
                vec![OutputFile {
                    file_name: format!("{}.d356", board_base(board)),
                    bytes: w.write().into_bytes(),
                }]
            }
            FabOutput::Gencad => {
                let exporter = GencadExporter::new(board);
                vec![OutputFile {
                    file_name: format!("{}.cad", board_base(board)),
                    bytes: exporter.write_string().into_bytes(),
                }]
            }
        };
        Ok(files)
    })
}

/// Board base name (no directory, no extension) for default output names.
fn board_base(board: &kicad_pcb::board::Board) -> String {
    let full = board.file_name.rsplit(['/', '\\']).next().unwrap_or("board");
    match full.rfind('.') {
        Some(idx) => full[..idx].to_owned(),
        None => full.to_owned(),
    }
}

// ---- Netlist (schematic → string) ----------------------------------------

/// Export a netlist from the schematic (mirrors `sch_api::sch_netlist`, exposed
/// here too as an "engine" op for the worker dispatch table).
pub fn export_netlist(reg: &Registry, handle: DocHandle, format: NetlistFormat) -> ApiResult<String> {
    reg.with_sch(handle, |doc| Ok(sch_api::export_netlist_for(&doc.schematic, format)))
}
