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
    LayerInfo, NetInfo, NetlistFormat, OutputFile, PlotFormat, PointNm, RenderFrame, ScenarioInputs,
    SchPlotFormat,
};
use crate::vfs::SessionVfs;
use crate::view::{Viewer, ViewerHandle, ViewerRegistry};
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
    viewers: ViewerRegistry,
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
        Session {
            registry: Registry::new(),
            vfs: SessionVfs::in_memory(),
            viewers: ViewerRegistry::new(),
        }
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

    // ---- M3 canvas viewer ------------------------------------------------

    /// Create a viewer bound to an open board handle, at the given canvas size.
    /// The board is cloned into the viewer's prepared context (the expensive,
    /// KiCad-`DisplayBoard`-equivalent step; this is the time-to-first-render
    /// cost the M3 budget measures).
    #[wasm_bindgen(js_name = createViewer)]
    pub fn create_viewer(&self, handle: DocHandle, width: u32, height: u32) -> Result<ViewerHandle, JsValue> {
        out((|| {
            let board = self.registry.with_board(handle, |b| Ok(b.board.clone()))?;
            let viewer = Viewer::create(board, (width, height))?;
            Ok(self.viewers.insert(viewer))
        })())
    }

    /// Close a viewer, freeing its scene + prepared context.
    #[wasm_bindgen(js_name = closeViewer)]
    pub fn close_viewer(&self, viewer: ViewerHandle) -> bool {
        self.viewers.remove(viewer)
    }

    /// Select the render backend: `"webgl"` swaps in the `GlowGal` WebGL2
    /// backend (worker-owned `OffscreenCanvas`); anything else selects the CPU
    /// `RasterGal`. Rebuilds the scene on the next render.
    #[wasm_bindgen(js_name = viewerSetRenderer)]
    pub fn viewer_set_renderer(&self, viewer: ViewerHandle, renderer: &str) -> Result<(), JsValue> {
        out(self.viewers.with_mut(viewer, |v| {
            v.set_renderer(renderer == "webgl");
            Ok(())
        }))
    }

    /// The viewer's active render backend (`"raster"` / `"webgl"`).
    #[wasm_bindgen(js_name = viewerRenderer)]
    pub fn viewer_renderer(&self, viewer: ViewerHandle) -> Result<String, JsValue> {
        out(self.viewers.with_mut(viewer, |v| Ok(v.renderer().to_string())))
    }

    /// Resize the canvas (recreates the render surface; keeps the board ctx).
    #[wasm_bindgen(js_name = viewerSetCanvasSize)]
    pub fn viewer_set_canvas_size(&self, viewer: ViewerHandle, width: u32, height: u32) -> Result<(), JsValue> {
        out(self.viewers.with_mut(viewer, |v| {
            v.set_canvas_size(width, height);
            Ok(())
        }))
    }

    /// Select a theme. Builtins by stem (`_builtin_default` / `_builtin_classic`);
    /// a non-builtin theme also needs its JSON text in `themeJson`.
    #[wasm_bindgen(js_name = viewerSetTheme)]
    pub fn viewer_set_theme(&self, viewer: ViewerHandle, name: &str, theme_json: Option<String>) -> Result<(), JsValue> {
        out(self.viewers.with_mut(viewer, |v| v.set_theme(name, theme_json.as_deref())))
    }

    /// Set the active (top-promoted) layer — a GAL layer id.
    #[wasm_bindgen(js_name = viewerSetActiveLayer)]
    pub fn viewer_set_active_layer(&self, viewer: ViewerHandle, layer: i32) -> Result<(), JsValue> {
        out(self.viewers.with_mut(viewer, |v| {
            v.set_active_layer(layer);
            Ok(())
        }))
    }

    /// Toggle a GAL layer's visibility (layer panel).
    #[wasm_bindgen(js_name = viewerSetLayerVisible)]
    pub fn viewer_set_layer_visible(&self, viewer: ViewerHandle, layer: i32, visible: bool) -> Result<(), JsValue> {
        out(self.viewers.with_mut(viewer, |v| {
            v.set_layer_visible(layer, visible);
            Ok(())
        }))
    }

    /// Replace the copper/board visible-layer set from a hex mask.
    #[wasm_bindgen(js_name = viewerSetVisibleLayersHex)]
    pub fn viewer_set_visible_layers_hex(&self, viewer: ViewerHandle, hex: &str) -> Result<(), JsValue> {
        out(self.viewers.with_mut(viewer, |v| {
            v.set_visible_layers_hex(hex);
            Ok(())
        }))
    }

    /// Zoom-to-fit (the on-open "Zoom Auto").
    #[wasm_bindgen(js_name = viewerFit)]
    pub fn viewer_fit(&self, viewer: ViewerHandle) -> Result<(), JsValue> {
        out(self.viewers.with_mut(viewer, |v| {
            v.fit();
            Ok(())
        }))
    }

    /// Set an explicit viewport (world scale + world center).
    #[wasm_bindgen(js_name = viewerSetViewport)]
    pub fn viewer_set_viewport(&self, viewer: ViewerHandle, scale: f64, cx: f64, cy: f64) -> Result<(), JsValue> {
        out(self.viewers.with_mut(viewer, |v| {
            v.set_viewport(scale, cx, cy);
            Ok(())
        }))
    }

    /// Drag-pan by a screen-pixel delta (viewport math is in Rust).
    #[wasm_bindgen(js_name = viewerPan)]
    pub fn viewer_pan(&self, viewer: ViewerHandle, dx: f64, dy: f64) -> Result<(), JsValue> {
        out(self.viewers.with_mut(viewer, |v| v.pan(dx, dy)))
    }

    /// Wheel-zoom by `factor` anchored at screen pixel `(px, py)`.
    #[wasm_bindgen(js_name = viewerZoomAt)]
    pub fn viewer_zoom_at(&self, viewer: ViewerHandle, factor: f64, px: f64, py: f64) -> Result<(), JsValue> {
        out(self.viewers.with_mut(viewer, |v| v.zoom_at(factor, px, py)))
    }

    /// The board's enabled layers (id, name, visibility) for the layers panel.
    #[wasm_bindgen(js_name = viewerLayers)]
    pub fn viewer_layers(&self, viewer: ViewerHandle) -> Result<Vec<LayerInfo>, JsValue> {
        out(self.viewers.with_mut(viewer, |v| {
            Ok(v.layers()
                .into_iter()
                .map(|(id, name, visible)| LayerInfo { id, name, visible })
                .collect())
        }))
    }

    /// The current viewport as `[scale, centerX, centerY]` (interaction smoke).
    #[wasm_bindgen(js_name = viewerViewport)]
    pub fn viewer_viewport(&self, viewer: ViewerHandle) -> Result<Vec<f64>, JsValue> {
        out(self.viewers.with_mut(viewer, |v| {
            let (s, cx, cy) = v.viewport()?;
            Ok(vec![s, cx, cy])
        }))
    }

    /// Apply a full rig scenario (theme/display/layers/active/grid/cursor/AA/
    /// net-colors) + fit. After this, `viewerRender` is byte-identical to native
    /// `pcbui render` for the same board + scenario (M3 T3 contract).
    #[wasm_bindgen(js_name = viewerApplyScenario)]
    pub fn viewer_apply_scenario(&self, viewer: ViewerHandle, inputs: ScenarioInputs) -> Result<(), JsValue> {
        let inner = to_view_inputs(&inputs);
        out(self.viewers.with_mut(viewer, |v| v.apply_scenario(&inner)))
    }

    /// Render one frame → RGBA8 (a `Uint8Array`, transferable).
    #[wasm_bindgen(js_name = viewerRender)]
    pub fn viewer_render(&self, viewer: ViewerHandle) -> Result<RenderFrame, JsValue> {
        out(self.viewers.with_mut(viewer, |v| {
            let frame = v.render()?;
            Ok(RenderFrame { width: frame.width, height: frame.height, rgba: frame.rgba })
        }))
    }

    // ---- wave-2 supervision overlays (additive) --------------------------

    /// Inject the DRC marker overlay (follow viewer). `markers_json` is a JSON
    /// array of `{ x, y, severity }` — `x`/`y` in world internal units (nm),
    /// `severity` 0=error / 1=warning / 2=exclusion. Additive: the overlay draws
    /// on top of the board without touching the byte-identity render path.
    #[wasm_bindgen(js_name = viewerSetDrcMarkers)]
    pub fn viewer_set_drc_markers(&self, viewer: ViewerHandle, markers_json: &str) -> Result<(), JsValue> {
        let specs = parse_marker_specs(markers_json).map_err(|e| JsValue::from_str(&e))?;
        out(self.viewers.with_mut(viewer, move |v| {
            v.set_drc_markers(specs);
            Ok(())
        }))
    }

    /// Clear the DRC marker overlay.
    #[wasm_bindgen(js_name = viewerClearDrcMarkers)]
    pub fn viewer_clear_drc_markers(&self, viewer: ViewerHandle) -> Result<(), JsValue> {
        out(self.viewers.with_mut(viewer, |v| {
            v.clear_drc_markers();
            Ok(())
        }))
    }

    /// Inject the changed-item highlight overlay. `boxes_json` is a JSON array of
    /// `{ x, y, kind }` — `x`/`y` in world IU, `kind` 0=added / 1=modified /
    /// 2=removed (ghost). The client clears this on a timer (transient flash).
    #[wasm_bindgen(js_name = viewerSetHighlight)]
    pub fn viewer_set_highlight(&self, viewer: ViewerHandle, boxes_json: &str) -> Result<(), JsValue> {
        let specs = parse_highlight_specs(boxes_json).map_err(|e| JsValue::from_str(&e))?;
        out(self.viewers.with_mut(viewer, move |v| {
            v.set_highlight(specs);
            Ok(())
        }))
    }

    /// Clear the changed-item highlight overlay.
    #[wasm_bindgen(js_name = viewerClearHighlight)]
    pub fn viewer_clear_highlight(&self, viewer: ViewerHandle) -> Result<(), JsValue> {
        out(self.viewers.with_mut(viewer, |v| {
            v.clear_highlight();
            Ok(())
        }))
    }
}

/// Parse `[{x,y,severity}]` (world IU) into the viewer's marker specs.
fn parse_marker_specs(json: &str) -> Result<Vec<crate::view::MarkerSpec>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let arr = v.as_array().ok_or("markers must be a JSON array")?;
    Ok(arr
        .iter()
        .map(|m| {
            let x = m.get("x").and_then(serde_json::Value::as_f64).unwrap_or(0.0);
            let y = m.get("y").and_then(serde_json::Value::as_f64).unwrap_or(0.0);
            let sev = m.get("severity").and_then(serde_json::Value::as_u64).unwrap_or(0) as u8;
            crate::view::MarkerSpec::new(x, y, sev)
        })
        .collect())
}

/// Parse `[{x,y,kind}]` (world IU) into the viewer's highlight specs.
fn parse_highlight_specs(json: &str) -> Result<Vec<crate::view::HighlightSpec>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let arr = v.as_array().ok_or("highlight boxes must be a JSON array")?;
    Ok(arr
        .iter()
        .map(|m| {
            let x = m.get("x").and_then(serde_json::Value::as_f64).unwrap_or(0.0);
            let y = m.get("y").and_then(serde_json::Value::as_f64).unwrap_or(0.0);
            let kind = m.get("kind").and_then(serde_json::Value::as_u64).unwrap_or(1) as u8;
            crate::view::HighlightSpec::new(x, y, kind)
        })
        .collect())
}

/// Map the JS-facing [`ScenarioInputs`] DTO onto the view module's input struct.
fn to_view_inputs(dto: &ScenarioInputs) -> crate::view::scenario::ScenarioInputs {
    crate::view::scenario::ScenarioInputs {
        pcbnew_template: dto.pcbnew_template.clone(),
        kicad_common_template: dto.kicad_common_template.clone(),
        prl_template: dto.prl_template.clone(),
        rig_config: dto.rig_config.clone(),
        scenario: dto.scenario.clone(),
        theme_json: dto.theme_json.clone(),
        project_json: dto.project_json.clone(),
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
        Session { registry: Registry::new(), vfs, viewers: ViewerRegistry::new() }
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
