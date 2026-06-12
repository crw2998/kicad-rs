//! Schematic document lifecycle + query/netlist bodies.
//!
//! Hierarchical loading goes through `kicad_sch_conn::Schematic::load_with`,
//! the VFS-injectable loader (design A4): the reader closure routes every
//! sub-sheet read and existence test through the session [`SessionVfs`], so a
//! whole hierarchy loads on wasm32 without `std::fs`.
//!
//! Backing entry points:
//!   - load:    `Schematic::load_with(root, &mut dyn SheetReader)`
//!   - save:    `kicad_sch::sch_io_kicad_sexpr::save_schematic_to_string(&SchematicFile)`
//!   - netlist: `kicad_netlist::export_*` over a `ConnectionGraph`

use std::path::{Path, PathBuf};

use kicad_sch_conn::{ConnectionGraph, Schematic, SheetList, SheetReader};

use crate::error::{ApiError, ApiResult};
use crate::registry::{DocHandle, DocSlot, Registry, SchDoc};
use crate::types::NetlistFormat;
use crate::vfs::SessionVfs;

/// Deterministic date stamp for netlist/headers on the wasm build (no wall
/// clock; design + io-audit note `unix_now()`/time is epoch-stubbed on wasm32).
/// A fixed value keeps outputs reproducible and lets the differential harness
/// compare byte-for-byte. The Node harness / direct callers use the same const.
pub const NETLIST_DATE: &str = "1970-01-01T00:00:00+0000";

/// A [`SheetReader`] backed by the session VFS. The `kicad-sch-conn` loader
/// hands it absolute, lexically-normalized `std::path::Path`s; we map those to
/// VFS paths and read/stat through [`SessionVfs`].
struct VfsSheetReader<'a> {
    vfs: &'a SessionVfs,
}

impl SheetReader for VfsSheetReader<'_> {
    fn read(&mut self, path: &Path) -> std::io::Result<Vec<u8>> {
        let s = path_to_vfs_string(path);
        self.vfs.read(&s).map_err(|e| std::io::Error::other(e.message))
    }

    fn is_file(&mut self, path: &Path) -> bool {
        self.vfs.exists(&path_to_vfs_string(path))
    }
}

/// Convert a loader-supplied `Path` to a VFS path string. The loader normalizes
/// to an absolute path; we pass the string form straight through (the VFS
/// resolves it as `VfsPath::root().join(s)`, accepting absolute input).
fn path_to_vfs_string(path: &Path) -> String {
    // Use forward slashes; the VFS namespace is `/`-separated UTF-8.
    path.to_string_lossy().replace('\\', "/")
}

/// `OpenDocument(DOCTYPE_SCHEMATIC)`: load a (possibly hierarchical) schematic
/// rooted at `root_path` via the VFS-injectable loader.
pub fn open_schematic(reg: &Registry, vfs: &SessionVfs, root_path: &str) -> ApiResult<DocHandle> {
    let schematic = load_schematic(vfs, root_path)?;
    Ok(reg.insert(DocSlot::Schematic(Box::new(SchDoc {
        schematic,
        root_path: root_path.to_string(),
    }))))
}

/// Load a `Schematic` from the VFS (shared by open + the re-load that sch-plot
/// needs, since `SchPlotter::new` consumes the schematic by value).
pub fn load_schematic(vfs: &SessionVfs, root_path: &str) -> ApiResult<Schematic> {
    let mut reader = VfsSheetReader { vfs };
    // The loader runs `std::path::absolute` on the root; give it an absolute
    // path so the result keys match what the reader gets handed.
    let root = PathBuf::from(absolute_vfs(root_path));
    Schematic::load_with(&root, &mut reader).map_err(|e| match e {
        kicad_sch_conn::LoadError::Io(p, _) => {
            ApiError::io(format!("failed to read {}", p.display())).with_detail(root_path.to_string())
        }
        kicad_sch_conn::LoadError::Parse(p, msg) => {
            ApiError::parse(msg).with_detail(p.display().to_string())
        }
    })
}

/// Make a VFS path string absolute (`/`-rooted) so `std::path::absolute` inside
/// the loader is a no-op that preserves it (on every target `absolute` is pure
/// and does not consult the filesystem).
fn absolute_vfs(path: &str) -> String {
    if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    }
}

/// `SaveDocumentToString`: serialize the root schematic file (whole-hierarchy
/// save is deferred for v1 — design §2).
pub fn schematic_to_string(reg: &Registry, handle: DocHandle) -> ApiResult<String> {
    reg.with_sch(handle, |doc| {
        let root = doc
            .schematic
            .screens
            .get(doc.schematic.root_screen)
            .ok_or_else(|| ApiError::internal("schematic has no root screen"))?;
        Ok(kicad_sch::sch_io_kicad_sexpr::save_schematic_to_string(&root.file))
    })
}

/// `GetSchematicHierarchy`: the human-readable sheet paths, in page order.
pub fn sch_hierarchy(reg: &Registry, handle: DocHandle) -> ApiResult<Vec<String>> {
    reg.with_sch(handle, |doc| {
        let mut list = SheetList::build(&doc.schematic);
        list.sort_by_page_numbers(&doc.schematic, true);
        Ok(list
            .paths
            .iter()
            .map(|p| p.path_human_readable(&doc.schematic, false, false))
            .collect())
    })
}

/// `GetSchematicNetlist` (+ flavors): build the connection graph and export a
/// netlist in the requested format. Backed by `kicad_netlist::export_*`.
pub fn sch_netlist(reg: &Registry, handle: DocHandle, format: NetlistFormat) -> ApiResult<String> {
    reg.with_sch(handle, |doc| Ok(export_netlist_for(&doc.schematic, format)))
}

/// Shared netlist export (used by both `sch_netlist` and `engines::export_netlist`).
pub fn export_netlist_for(schematic: &Schematic, format: NetlistFormat) -> String {
    use kicad_netlist::TOOL_NAME;
    let graph = ConnectionGraph::calculate(schematic);
    let date = NETLIST_DATE;
    match format {
        NetlistFormat::KicadSexpr => kicad_netlist::export_kicadsexpr(&graph, date, TOOL_NAME),
        NetlistFormat::KicadXml => kicad_netlist::export_kicadxml(&graph, date, TOOL_NAME),
        NetlistFormat::OrcadPcb2 => kicad_netlist::export_orcadpcb2(&graph, date),
        NetlistFormat::Cadstar => kicad_netlist::export_cadstar(&graph, date, TOOL_NAME),
        NetlistFormat::Pads => kicad_netlist::export_pads(&graph),
        NetlistFormat::Allegro => kicad_netlist::export_allegro(&graph, date),
    }
}
