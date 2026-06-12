//! Engine operation bodies (skeleton): DRC, ERC, zone-fill, plot, fab, netlist.
//!
//! These are the headline value of the port. Skeleton wires real signatures and
//! returns structured `Unimplemented`; agent 4 fills the bodies against the
//! verified entry points noted per function. "Results with violations"
//! (DRC/ERC) are `Ok(report)`, never errors — errors mean "could not run"
//! (design §5).

use crate::error::{ApiError, ApiErrorKind, ApiResult};
use crate::registry::{DocHandle, Registry};
use crate::types::{
    DrcReport, ErcReport, FabOutput, NetlistFormat, OutputFile, PlotFormat, SchPlotFormat,
};
use crate::vfs::VfsHandle;

// ---- DRC (board) ---------------------------------------------------------

/// Run all DRC checks. Backed by `kicad_drc::run_all_drc(&Board, project_json,
/// dru_text, &DrcRunOptions) -> Result<DrcRunResult, Vec<String>>`.
///
/// `project_path` / `rules_path` are optional VFS paths to the `.kicad_pro`
/// and `.kicad_dru` companions; when present the bytes are read through the
/// VFS and fed to `run_all_drc`.
pub fn run_drc(
    reg: &Registry,
    _vfs: &VfsHandle,
    handle: DocHandle,
    _project_path: Option<&str>,
    _rules_path: Option<&str>,
) -> ApiResult<DrcReport> {
    reg.with_board(handle, |_doc| {
        // SKELETON: read optional project/rules via VFS, build DrcRunOptions
        // (units, severity_mask), call run_all_drc, map DrcRunResult ->
        // DrcReport (violations/unconnected/parity).
        Err(ApiError::unimplemented("run_drc"))
    })
}

// ---- ERC (schematic) -----------------------------------------------------

/// Run ERC. Backed by `kicad_erc::run_erc(&ConnectionGraph, &ErcSettings, bool)`.
///
/// BLOCKED on schematic loading (A4): needs a built `ConnectionGraph`, which
/// needs a loaded `Schematic`, which needs the VFS-injectable loader.
pub fn run_erc(reg: &Registry, handle: DocHandle) -> ApiResult<ErcReport> {
    reg.with_sch(handle, |_doc| {
        Err(ApiError::new(ApiErrorKind::Unimplemented, "`run_erc` is not implemented in this build")
            .with_detail("needs: loaded schematic (A4) + ConnectionGraph::new"))
    })
}

// ---- Zone fill (board) ---------------------------------------------------

/// Refill all zones in place (kiapi `RefillZones`). Backed by
/// `kicad_zone_filler::ZoneFiller`. Mutates the board document.
pub fn refill_zones(reg: &Registry, handle: DocHandle) -> ApiResult<()> {
    reg.with_board_mut(handle, |_doc| {
        // SKELETON: construct ZoneFiller over &mut doc.board, run the fill,
        // write filled polygons back into the zones.
        Err(ApiError::unimplemented("refill_zones"))
    })
}

// ---- PCB plot / export (board → bytes) -----------------------------------

/// Plot the board to the given format, returning the produced files' bytes
/// (kiapi `RunBoardJobExport*`). Backed by `kicad_pcb_plot::PcbPlotter::plot`
/// → `PlotOutput { bytes, .. }`. `layers` is an optional layer subset; `None`
/// uses the plot options' default layer set.
pub fn plot_board(
    reg: &Registry,
    handle: DocHandle,
    _format: PlotFormat,
    _layers: Option<&[i32]>,
) -> ApiResult<Vec<OutputFile>> {
    reg.with_board(handle, |_doc| {
        // SKELETON: build PcbPlotParams for `format`, run PcbPlotter::plot,
        // collect PlotOutput.bytes into OutputFile records.
        Err(ApiError::unimplemented("plot_board"))
    })
}

// ---- Schematic plot (schematic → bytes) ----------------------------------

/// Plot the schematic to the given format (kiapi `RunSchJobExport*`). Backed by
/// `kicad_sch_plot::SchPlotter::plot`. BLOCKED on schematic loading (A4).
pub fn plot_schematic(reg: &Registry, handle: DocHandle, _format: SchPlotFormat) -> ApiResult<Vec<OutputFile>> {
    reg.with_sch(handle, |_doc| {
        Err(ApiError::new(ApiErrorKind::Unimplemented, "`plot_schematic` is not implemented in this build")
            .with_detail("needs: loaded schematic (A4); SchPlotter::new takes Schematic by value"))
    })
}

// ---- Fab outputs (board → bytes) -----------------------------------------

/// Produce a fabrication output (drill / position / IPC-D-356 / GenCAD),
/// returning the file bytes (kiapi `RunBoardJobExportDrill/Position/…`). Backed
/// by `kicad_fab::{ExcellonWriter, GerberDrillWriter, PlaceFileExporter,
/// Ipc356dWriter, GencadExporter}`.
pub fn export_fab(reg: &Registry, handle: DocHandle, _output: FabOutput) -> ApiResult<Vec<OutputFile>> {
    reg.with_board(handle, |_doc| {
        // SKELETON: dispatch on `output` to the matching kicad_fab writer.
        Err(ApiError::unimplemented("export_fab"))
    })
}

// ---- Netlist (schematic → string) ----------------------------------------

/// Export a netlist from the schematic (mirrors `sch_api::sch_netlist`, exposed
/// here too as an "engine" op for the worker dispatch table). Backed by
/// `kicad_netlist::export_*`. BLOCKED on schematic loading (A4).
pub fn export_netlist(reg: &Registry, handle: DocHandle, _format: NetlistFormat) -> ApiResult<String> {
    reg.with_sch(handle, |_doc| {
        Err(ApiError::new(ApiErrorKind::Unimplemented, "`export_netlist` is not implemented in this build")
            .with_detail("needs: loaded schematic (A4) + ConnectionGraph::new"))
    })
}
