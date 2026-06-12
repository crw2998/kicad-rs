//! The `#[wasm_bindgen]` entry object: `Session`.
//!
//! A `Session` is the JS-facing root (design §1). It owns the per-session
//! handle [`Registry`] and the [`VfsHandle`]; it mints/looks-up `DocHandle`s but
//! owns no EDA model directly. One worker constructs exactly one `Session`
//! (design A3), so dropping it frees every open document deterministically.
//!
//! Each method maps 1:1 onto a worker RPC `method` (design §8). Methods are
//! synchronous (VFS is sync, A1); the worker boundary provides the async.
//!
//! Every method translates the crate-internal `ApiResult<T>` into
//! `Result<T, JsValue>` at the boundary; the `Err` is a structured [`ApiError`]
//! object (never a thrown string, never a panic).

use wasm_bindgen::prelude::*;

use crate::error::ApiError;
use crate::registry::{DocHandle, Registry};
use crate::types::{
    BBoxMode, BoundingBox, DocInfo, DocType, DrcReport, ErcReport, FabOutput, ItemRef, ItemType,
    NetInfo, NetlistFormat, OutputFile, PlotFormat, PointNm, SchPlotFormat,
};
use crate::vfs::SessionVfs;
use crate::{board_api, engines, sch_api};

/// Translate `ApiResult<T>` to the wasm-bindgen boundary type.
#[inline]
fn out<T>(r: Result<T, ApiError>) -> Result<T, JsValue> {
    r.map_err(ApiError::to_js_value)
}

/// The JS-facing session object.
#[wasm_bindgen]
pub struct Session {
    registry: Registry,
    vfs: SessionVfs,
}

#[wasm_bindgen]
impl Session {
    /// Construct a session backed by an in-memory VFS (the default).
    ///
    /// The OPFS/IndexedDB-backed sessions are wired by the worker through the
    /// free-function seam (`vfs_mount_opfs` / `vfs_mount_memory`, see
    /// `web/src/worker.ts`), which installs a process-global VFS the dispatch
    /// layer hands to `Session`. This in-memory constructor keeps the worker
    /// functional for string-in/bytes-out flows and is the native test backend.
    #[wasm_bindgen(constructor)]
    pub fn new() -> Session {
        Session { registry: Registry::new(), vfs: SessionVfs::in_memory() }
    }

    /// Stage a file into the session VFS (helper for the in-memory backend so
    /// JS can push bytes the worker will later `open_*`). Mirrors the worker
    /// staging a project's files before opening.
    #[wasm_bindgen(js_name = vfsWrite)]
    pub fn vfs_write(&self, path: &str, bytes: &[u8]) -> Result<(), JsValue> {
        out(self.vfs.write(path, bytes))
    }

    /// Read a file back out of the session VFS.
    #[wasm_bindgen(js_name = vfsRead)]
    pub fn vfs_read(&self, path: &str) -> Result<Vec<u8>, JsValue> {
        out(self.vfs.read(path))
    }

    // ---- document lifecycle ---------------------------------------------

    /// `OpenDocument(DOCTYPE_PCB)`.
    #[wasm_bindgen(js_name = openBoard)]
    pub fn open_board(&self, path: &str) -> Result<DocHandle, JsValue> {
        out(board_api::open_board(&self.registry, &self.vfs, path))
    }

    /// Parse a board from an in-memory string (open-from-buffer).
    #[wasm_bindgen(js_name = parseBoardString)]
    pub fn parse_board_string(&self, text: &str, name: &str) -> Result<DocHandle, JsValue> {
        out(board_api::parse_board_string(&self.registry, text, name))
    }

    /// `OpenDocument(DOCTYPE_SCHEMATIC)`: load a (possibly hierarchical)
    /// schematic via the VFS-injectable loader (`Schematic::load_with`).
    #[wasm_bindgen(js_name = openSchematic)]
    pub fn open_schematic(&self, root_path: &str) -> Result<DocHandle, JsValue> {
        out(sch_api::open_schematic(&self.registry, &self.vfs, root_path))
    }

    /// `SaveDocumentToString` (board).
    #[wasm_bindgen(js_name = boardToString)]
    pub fn board_to_string(&self, handle: DocHandle) -> Result<String, JsValue> {
        out(board_api::board_to_string(&self.registry, handle))
    }

    /// `SaveDocument` / `SaveCopyOfDocument` (board). `path` empty => save in
    /// place to the opened path.
    #[wasm_bindgen(js_name = saveBoard)]
    pub fn save_board(&self, handle: DocHandle, path: Option<String>) -> Result<(), JsValue> {
        out(board_api::save_board(&self.registry, &self.vfs, handle, path.as_deref()))
    }

    /// `SaveDocumentToString` (schematic root file; whole-hierarchy save is
    /// deferred for v1).
    #[wasm_bindgen(js_name = schematicToString)]
    pub fn schematic_to_string(&self, handle: DocHandle) -> Result<String, JsValue> {
        out(sch_api::schematic_to_string(&self.registry, handle))
    }

    /// `CloseDocument`. Returns whether the handle existed.
    #[wasm_bindgen]
    pub fn close(&self, handle: DocHandle) -> bool {
        self.registry.remove(handle)
    }

    /// `GetOpenDocuments`.
    #[wasm_bindgen(js_name = openDocuments)]
    pub fn open_documents(&self) -> Result<Vec<DocInfo>, JsValue> {
        let infos: Vec<DocInfo> = self
            .registry
            .list()
            .into_iter()
            .map(|(handle, ty, path)| DocInfo {
                handle,
                doc_type: if ty == "board" { DocType::Board } else { DocType::Schematic },
                path,
            })
            .collect();
        // Vec<DocInfo> crosses via the tsify IntoWasmAbi impls.
        Ok(infos)
    }

    // ---- board queries ---------------------------------------------------

    /// `GetNets`.
    #[wasm_bindgen(js_name = boardGetNets)]
    pub fn board_get_nets(&self, handle: DocHandle) -> Result<Vec<NetInfo>, JsValue> {
        out(board_api::board_get_nets(&self.registry, handle))
    }

    /// `GetItems(types[])`.
    #[wasm_bindgen(js_name = boardGetItems)]
    pub fn board_get_items(&self, handle: DocHandle, types: Vec<ItemType>) -> Result<Vec<ItemRef>, JsValue> {
        out(board_api::board_get_items(&self.registry, handle, &types))
    }

    /// `GetItemsByNet`.
    #[wasm_bindgen(js_name = boardItemsByNet)]
    pub fn board_items_by_net(&self, handle: DocHandle, net: i32) -> Result<Vec<ItemRef>, JsValue> {
        out(board_api::board_items_by_net(&self.registry, handle, net))
    }

    /// `GetConnectedItems`.
    #[wasm_bindgen(js_name = boardConnectedItems)]
    pub fn board_connected_items(&self, handle: DocHandle, kiid: &str) -> Result<Vec<ItemRef>, JsValue> {
        out(board_api::board_connected_items(&self.registry, handle, kiid))
    }

    /// `GetBoundingBox`.
    #[wasm_bindgen(js_name = boardGetBbox)]
    pub fn board_get_bbox(
        &self,
        handle: DocHandle,
        kiids: Vec<String>,
        mode: BBoxMode,
    ) -> Result<Vec<BoundingBox>, JsValue> {
        out(board_api::board_get_bbox(&self.registry, handle, &kiids, mode))
    }

    /// `HitTest`.
    #[wasm_bindgen(js_name = boardHitTest)]
    pub fn board_hit_test(
        &self,
        handle: DocHandle,
        kiid: &str,
        point: PointNm,
        tolerance: i32,
    ) -> Result<bool, JsValue> {
        out(board_api::board_hit_test(&self.registry, handle, kiid, point, tolerance))
    }

    // ---- schematic queries ----------------------------------------------

    /// `GetSchematicHierarchy`.
    #[wasm_bindgen(js_name = schHierarchy)]
    pub fn sch_hierarchy(&self, handle: DocHandle) -> Result<Vec<String>, JsValue> {
        out(sch_api::sch_hierarchy(&self.registry, handle))
    }

    /// `GetSchematicNetlist` (+ flavors).
    #[wasm_bindgen(js_name = schNetlist)]
    pub fn sch_netlist(&self, handle: DocHandle, format: NetlistFormat) -> Result<String, JsValue> {
        out(sch_api::sch_netlist(&self.registry, handle, format))
    }

    // ---- engines ---------------------------------------------------------

    /// Run all DRC. `projectPath`/`rulesPath` are optional VFS companions.
    #[wasm_bindgen(js_name = runDrc)]
    pub fn run_drc(
        &self,
        handle: DocHandle,
        project_path: Option<String>,
        rules_path: Option<String>,
    ) -> Result<DrcReport, JsValue> {
        out(engines::run_drc(
            &self.registry,
            &self.vfs,
            handle,
            project_path.as_deref(),
            rules_path.as_deref(),
        ))
    }

    /// Run ERC. `projectPath` is the optional `.kicad_pro` VFS companion (its
    /// `erc` block tunes severities).
    #[wasm_bindgen(js_name = runErc)]
    pub fn run_erc(&self, handle: DocHandle, project_path: Option<String>) -> Result<ErcReport, JsValue> {
        out(engines::run_erc(&self.registry, &self.vfs, handle, project_path.as_deref()))
    }

    /// `RefillZones`.
    #[wasm_bindgen(js_name = refillZones)]
    pub fn refill_zones(&self, handle: DocHandle) -> Result<(), JsValue> {
        out(engines::refill_zones(&self.registry, handle))
    }

    /// Plot the board to bytes. `layers` optional subset of layer ids.
    #[wasm_bindgen(js_name = plotBoard)]
    pub fn plot_board(
        &self,
        handle: DocHandle,
        format: PlotFormat,
        layers: Option<Vec<i32>>,
    ) -> Result<Vec<OutputFile>, JsValue> {
        out(engines::plot_board(&self.registry, handle, format, layers.as_deref()))
    }

    /// Plot the schematic to bytes.
    #[wasm_bindgen(js_name = plotSchematic)]
    pub fn plot_schematic(&self, handle: DocHandle, format: SchPlotFormat) -> Result<Vec<OutputFile>, JsValue> {
        out(engines::plot_schematic(&self.registry, &self.vfs, handle, format))
    }

    /// Produce a fabrication output to bytes.
    #[wasm_bindgen(js_name = exportFab)]
    pub fn export_fab(&self, handle: DocHandle, output: FabOutput) -> Result<Vec<OutputFile>, JsValue> {
        out(engines::export_fab(&self.registry, handle, output))
    }

    /// Export a netlist from the schematic (engine-side alias of `schNetlist`).
    #[wasm_bindgen(js_name = exportNetlist)]
    pub fn export_netlist(&self, handle: DocHandle, format: NetlistFormat) -> Result<String, JsValue> {
        out(engines::export_netlist(&self.registry, handle, format))
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

/// Rust-side constructors (not exported to JS). `from_vfs` is used on every
/// target (the wasm seam installs an OPFS/MemFs-backed session through it);
/// `native_rooted`/`vfs` are native-only test helpers for the differential
/// harness (chroot-style on a host dir).
impl Session {
    /// Build a session over an existing `kicad-vfs` handle.
    pub fn from_vfs(vfs: SessionVfs) -> Session {
        Session { registry: Registry::new(), vfs }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Session {
    /// Build a session whose VFS is `NativeFs` rooted (chroot-style) at `root`.
    /// API path strings resolve under that root — e.g. `open_board("a.kicad_pcb")`
    /// reads `<root>/a.kicad_pcb`. Used by the differential tests so a Session
    /// and a direct crate-API call see byte-identical inputs.
    pub fn native_rooted(root: impl Into<std::path::PathBuf>) -> std::io::Result<Session> {
        let native = kicad_vfs::NativeFs::new(root.into())
            .map_err(std::io::Error::from)?;
        Ok(Session::from_vfs(SessionVfs::new(crate::vfs::make_handle(native))))
    }

    /// Borrow the session VFS (tests stage files / read results through it).
    pub fn vfs(&self) -> &SessionVfs {
        &self.vfs
    }
}
