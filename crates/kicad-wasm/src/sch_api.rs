//! Schematic document lifecycle + query bodies (skeleton).
//!
//! IMPORTANT SEAM (design A4): `kicad_sch_conn::Schematic::load(root: &Path)`
//! reads sub-sheets with `std::fs::read`, which does not exist on wasm32. Until
//! a VFS-injectable loader lands in `kicad-sch-conn` (workspace change request,
//! design §9), `open_schematic` returns `Unimplemented` with that note. Board
//! IO is unaffected (it is already a pure `&[u8]` function).
//!
//! Backing entry points (verified):
//!   - `kicad_sch_conn::Schematic::load(&Path) -> Result<Schematic, LoadError>`
//!   - `kicad_sch::sch_io_kicad_sexpr::save_schematic_to_string(&SchematicFile)`

use crate::error::{ApiError, ApiErrorKind, ApiResult};
use crate::registry::{DocHandle, Registry};
use crate::types::NetlistFormat;
use crate::vfs::VfsHandle;

/// `OpenDocument(DOCTYPE_SCHEMATIC)`: load a (possibly hierarchical) schematic
/// rooted at `root_path` via the VFS.
///
/// BLOCKED on the VFS-injectable schematic loader (A4). Returns a structured
/// `Unimplemented` naming the blocking dependency so the worker surfaces it
/// clearly.
pub fn open_schematic(_reg: &Registry, _vfs: &VfsHandle, _root_path: &str) -> ApiResult<DocHandle> {
    Err(ApiError::new(
        ApiErrorKind::Unimplemented,
        "`open_schematic` requires a VFS-injectable loader in kicad-sch-conn",
    )
    .with_detail("needs: kicad-sch-conn Schematic::load_with(root, vfs_reader) — design A4/§9"))
}

/// `SaveDocumentToString`: serialize the root schematic file. (Whole-hierarchy
/// save is deferred for v1 — design §2.)
pub fn schematic_to_string(reg: &Registry, handle: DocHandle) -> ApiResult<String> {
    reg.with_sch(handle, |_doc| {
        // SKELETON: format the root screen's `SchematicFile` via
        // kicad_sch::sch_io_kicad_sexpr::save_schematic_to_string.
        Err(ApiError::unimplemented("schematic_to_string"))
    })
}

/// `GetSchematicHierarchy`: the sheet hierarchy of the schematic.
///
/// Returns the human-readable sheet paths. Blocked transitively on a loaded
/// schematic (A4); skeleton returns `Unimplemented`.
pub fn sch_hierarchy(reg: &Registry, handle: DocHandle) -> ApiResult<Vec<String>> {
    reg.with_sch(handle, |_doc| Err(ApiError::unimplemented("sch_hierarchy")))
}

/// `GetSchematicNetlist` (+ flavors): build the connection graph and export a
/// netlist in the requested format. Backed by `kicad_netlist::export_*`.
pub fn sch_netlist(reg: &Registry, handle: DocHandle, _format: NetlistFormat) -> ApiResult<String> {
    reg.with_sch(handle, |_doc| {
        // SKELETON: build ConnectionGraph::new(&doc.schematic), then dispatch on
        // `format` to the matching kicad_netlist::export_* function.
        Err(ApiError::unimplemented("sch_netlist"))
    })
}
