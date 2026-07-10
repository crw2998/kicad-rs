//! Canvas viewer bound to an open board — the M1/M2-proven native render
//! pipeline (board → View → PCB_PAINTER → RasterGal), run inside the worker.
//!
//! This module mirrors `tools/pcbui/src/render.rs::render_board` **exactly**
//! for the scenario one-shot path (that is the M3 byte-identity contract: same
//! code + same inputs ⇒ same pixels as native `pcbui render`), and additionally
//! exposes an interactive stateful [`Viewer`] whose viewport math (pan / zoom /
//! fit) lives here in Rust — JS only forwards gestures.
//!
//! Deviations from `render_board`, and why they are byte-safe for the M3 T3
//! scenario set:
//! - the drawing-sheet + ratsnest hooks (`render_sheet_ratsnest.rs`, a
//!   pcbui-private module) are NOT ported here. The M3 T3 scenarios all set
//!   `ratsnest_global=false` + `show_page_borders=false` and remove
//!   `drawing_sheet`/`ratsnest` from `visible_items`, so those hooks add only
//!   invisible view items in native `pcbui render` — zero pixels. Documented in
//!   `harness/gui-parity/browser/README.md`; a follow-up ports the sheet/
//!   ratsnest painters (they live in workspace crates) when the browser wants
//!   those layers.

pub mod scenario;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use kicad_gal::{Gal, GalDisplayOptions, RasterGal, RenderTarget};
use kicad_math::{Box2I, Vector2D, Vector2I};
use kicad_pcb::board::Board;
use kicad_pcb_painter::{draw_panel, BoardCtx, PcbPainter};
use kicad_pcb_painter::gal_layers::{
    LAYER_CURSOR, LAYER_DRC_ERROR, LAYER_DRC_EXCLUSION, LAYER_DRC_WARNING, LAYER_GP_OVERLAY,
    LAYER_GRID, LAYER_GRID_AXES,
};
use kicad_settings::color4d::Color4d;
use kicad_view::view::View;
use kicad_view::view_item::ViewItem;
use kicad_view::zoom_fit::zoom_fit_screen;

use crate::error::{ApiError, ApiResult};
use scenario::{Resolved, ScenarioInputs};

/// Opaque viewer handle (its own namespace, minted like `DocHandle`).
pub type ViewerHandle = u32;

/// Per-session registry of open viewers (mirrors [`crate::registry::Registry`]
/// conventions: monotonic non-zero ids, never reused, interior mutability).
#[derive(Default)]
pub struct ViewerRegistry {
    next: std::cell::Cell<u32>,
    viewers: RefCell<HashMap<ViewerHandle, Viewer>>,
}

impl ViewerRegistry {
    pub fn new() -> Self {
        Self { next: std::cell::Cell::new(1), viewers: RefCell::new(HashMap::new()) }
    }

    pub fn insert(&self, v: Viewer) -> ViewerHandle {
        let mut id = self.next.get();
        if id == 0 {
            id = 1;
        }
        self.next.set(id.wrapping_add(1).max(1));
        self.viewers.borrow_mut().insert(id, v);
        id
    }

    pub fn remove(&self, h: ViewerHandle) -> bool {
        self.viewers.borrow_mut().remove(&h).is_some()
    }

    pub fn with_mut<R>(&self, h: ViewerHandle, f: impl FnOnce(&mut Viewer) -> ApiResult<R>) -> ApiResult<R> {
        let mut m = self.viewers.borrow_mut();
        match m.get_mut(&h) {
            Some(v) => f(v),
            None => Err(ApiError::bad_handle(h)),
        }
    }
}

/// A rendered frame: straight-alpha RGBA8, row-major, `width*height*4` bytes.
/// The board canvas is fully opaque, so tiny-skia's premultiplied buffer equals
/// straight alpha byte-for-byte (and equals a decode of `pcbui render`'s PNG).
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The interactive viewer bound to one board. Holds the (expensive) prepared
/// [`BoardCtx`] once; rebuilds the cheap render scene (GAL/painter/View) on a
/// display-config change; mutates the viewport in place for pan/zoom/fit.
pub struct Viewer {
    ctx: Rc<BoardCtx>,
    resolved: Resolved,
    size: (u32, u32),
    /// `None` ⇒ fit-on-next-build; `Some((scale, center))` ⇒ explicit viewport.
    viewport: Option<(f64, Vector2D)>,
    /// Interactive per-GAL-layer visibility overrides (layer panel toggles),
    /// re-applied after any scene rebuild so they survive theme/size changes.
    layer_overrides: HashMap<i32, bool>,
    /// Render backend: `false` ⇒ `RasterGal` (CPU, the byte-identity path);
    /// `true` ⇒ `GlowGal` (WebGL2, wasm32-only — needs a live GL context).
    webgl: bool,
    /// Lazily (re)built scene; invalidated by any config change.
    scene: Option<Scene>,
    /// Wave-2 supervision: DRC marker overlay. Shared (`Rc<RefCell>`) so a live
    /// update (`set_drc_markers`) needs no scene rebuild — the overlay ViewItem
    /// reads this list each frame. Empty ⇒ draws nothing (byte-identity safe).
    drc_markers: Rc<RefCell<Vec<MarkerSpec>>>,
    /// Wave-2 supervision: changed-item highlight overlay (same shared-update
    /// model as `drc_markers`).
    highlight: Rc<RefCell<Vec<HighlightSpec>>>,
}

/// A DRC marker to overlay in the viewer (additive wave-2 supervision API).
/// `pos` is in world internal units (nm); `severity` buckets the theme color.
#[derive(Clone, Copy)]
pub struct MarkerSpec {
    pub pos: Vector2D,
    /// 0 = error, 1 = warning, 2 = exclusion.
    pub severity: u8,
}

impl MarkerSpec {
    pub fn new(x: f64, y: f64, severity: u8) -> Self {
        MarkerSpec { pos: Vector2D::new(x, y), severity }
    }
}

/// A changed-item highlight box to overlay (additive wave-2). `pos` is world IU.
#[derive(Clone, Copy)]
pub struct HighlightSpec {
    pub pos: Vector2D,
    /// 0 = added, 1 = modified, 2 = removed (ghost box).
    pub kind: u8,
}

impl HighlightSpec {
    pub fn new(x: f64, y: f64, kind: u8) -> Self {
        HighlightSpec { pos: Vector2D::new(x, y), kind }
    }
}

impl Viewer {
    /// Build a viewer with app defaults (interactive open).
    pub fn create(board: Board, size: (u32, u32)) -> ApiResult<Viewer> {
        Self::with_resolved(board, Resolved::defaults(), size)
    }

    /// Build a viewer whose display state is a fully-resolved rig scenario
    /// (the M3 byte-identity path: `viewer_apply_scenario` on a fresh board).
    pub fn create_scenario(board: Board, inputs: &ScenarioInputs, size: (u32, u32)) -> ApiResult<Viewer> {
        let resolved = Resolved::from_inputs(inputs)?;
        Self::with_resolved(board, resolved, size)
    }

    fn with_resolved(board: Board, resolved: Resolved, size: (u32, u32)) -> ApiResult<Viewer> {
        let ctx = BoardCtx::new(
            board,
            resolved.visible_layers,
            resolved.visible_elements.clone(),
            resolved.project_json.as_ref(),
        );
        // PAD::ViewBBox reads the pad-clearance display flag (pad.cpp:2482).
        ctx.pad_clearance_display.set(resolved.pad_clearance_display);
        Ok(Viewer {
            ctx,
            resolved,
            size,
            viewport: None,
            layer_overrides: HashMap::new(),
            webgl: false,
            scene: None,
            drc_markers: Rc::new(RefCell::new(Vec::new())),
            highlight: Rc::new(RefCell::new(Vec::new())),
        })
    }

    /// Replace the DRC marker overlay (wave-2 supervision). Live — no scene
    /// rebuild: the overlay ViewItem reads the shared list on the next render.
    pub fn set_drc_markers(&mut self, markers: Vec<MarkerSpec>) {
        *self.drc_markers.borrow_mut() = markers;
    }

    /// Clear the DRC marker overlay.
    pub fn clear_drc_markers(&mut self) {
        self.drc_markers.borrow_mut().clear();
    }

    /// Replace the changed-item highlight overlay (wave-2 supervision). Live.
    pub fn set_highlight(&mut self, specs: Vec<HighlightSpec>) {
        *self.highlight.borrow_mut() = specs;
    }

    /// Clear the changed-item highlight overlay.
    pub fn clear_highlight(&mut self) {
        self.highlight.borrow_mut().clear();
    }

    /// Select the render backend. `webgl=true` swaps in the [`GlowGal`]
    /// WebGL2 backend (wasm32-only) on the next scene build; `false` restores
    /// the CPU `RasterGal`. Invalidates the current scene (the GAL is rebuilt).
    pub fn set_renderer(&mut self, webgl: bool) {
        if webgl != self.webgl {
            self.webgl = webgl;
            self.scene = None;
        }
    }

    /// Which backend the last-built (or next) scene uses (`"raster"`/`"webgl"`).
    pub fn renderer(&self) -> &'static str {
        if self.webgl {
            "webgl"
        } else {
            "raster"
        }
    }

    /// Rebuild the prepared context (visible layers / elements / project can
    /// change with a scenario re-apply). Reuses the board by clone.
    fn rebuild_ctx(&mut self) {
        let board = self.ctx.board.clone();
        let ctx = BoardCtx::new(
            board,
            self.resolved.visible_layers,
            self.resolved.visible_elements.clone(),
            self.resolved.project_json.as_ref(),
        );
        ctx.pad_clearance_display.set(self.resolved.pad_clearance_display);
        self.ctx = ctx;
        self.scene = None;
    }

    pub fn set_canvas_size(&mut self, w: u32, h: u32) {
        if (w, h) != self.size {
            self.size = (w, h);
            self.scene = None; // surface must be recreated
        }
    }

    pub fn set_theme(&mut self, name: &str, theme_json: Option<&str>) -> ApiResult<()> {
        self.resolved.theme = scenario::resolve_theme_pub(name, theme_json)?;
        self.scene = None;
        Ok(())
    }

    pub fn set_active_layer(&mut self, layer: i32) {
        self.resolved.active_layer = layer;
        self.scene = None;
    }

    /// Toggle a GAL layer's visibility (layer panel). `layer` is a GAL layer id
    /// (board copper/tech layers share their `PcbLayerId` value). Applied live
    /// and remembered so it survives a scene rebuild.
    pub fn set_layer_visible(&mut self, layer: i32, visible: bool) {
        self.layer_overrides.insert(layer, visible);
        if let Some(scene) = self.scene.as_mut() {
            scene.view.set_layer_visible(layer, visible);
        }
    }

    /// Replace the resolved copper/board visible-layer set from a hex mask and
    /// rebuild (scenario-style bulk layer selection).
    pub fn set_visible_layers_hex(&mut self, hex: &str) {
        let mut set = kicad_pcb::lset::Lset::new();
        set.parse_hex(hex);
        self.resolved.visible_layers = set;
        self.layer_overrides.clear();
        self.scene = None;
    }

    /// Apply a full rig scenario in place (theme/display/layers/active/grid/
    /// cursor/AA/net-colors) and request a fit on the next render.
    ///
    /// A scenario apply is a full display RESET, so it also clears the wave-2
    /// supervision overlays: this is the byte-identity render path (native
    /// `pcbui render` has no overlays), and the M3/keystone contract is that a
    /// scenario render is pixel-clean.
    pub fn apply_scenario(&mut self, inputs: &ScenarioInputs) -> ApiResult<()> {
        self.resolved = Resolved::from_inputs(inputs)?;
        self.viewport = None; // fit
        self.drc_markers.borrow_mut().clear();
        self.highlight.borrow_mut().clear();
        self.rebuild_ctx();
        Ok(())
    }

    // ---- viewport (pan / zoom / fit) — math lives here, JS forwards gestures.

    /// Request zoom-to-fit on the next render.
    pub fn fit(&mut self) {
        self.viewport = None;
        if let Some(scene) = self.scene.as_mut() {
            scene.fit();
            self.viewport = Some((scene.view.get_scale(), scene.view.get_center()));
        }
    }

    /// Set an explicit viewport (scale + world center).
    pub fn set_viewport(&mut self, scale: f64, cx: f64, cy: f64) {
        self.viewport = Some((scale, Vector2D::new(cx, cy)));
        if let Some(scene) = self.scene.as_mut() {
            scene.apply_viewport(scale, Vector2D::new(cx, cy));
            self.viewport = Some((scene.view.get_scale(), scene.view.get_center()));
        }
    }

    /// Drag-pan by a screen-pixel delta (content follows the cursor).
    pub fn pan(&mut self, dx: f64, dy: f64) -> ApiResult<()> {
        self.ensure_scene()?;
        let scene = self.scene.as_mut().unwrap();
        let delta_world = scene.view.to_world(Vector2D::new(dx, dy), false);
        let new_center = scene.view.get_center() - delta_world;
        scene.view.set_center(new_center);
        self.viewport = Some((scene.view.get_scale(), scene.view.get_center()));
        Ok(())
    }

    /// Wheel-zoom by `factor` anchored at screen pixel `(px, py)` so the world
    /// point under the cursor stays put (`VIEW::SetScale(scale, anchor)`).
    pub fn zoom_at(&mut self, factor: f64, px: f64, py: f64) -> ApiResult<()> {
        self.ensure_scene()?;
        let scene = self.scene.as_mut().unwrap();
        let anchor = scene.view.to_world(Vector2D::new(px, py), true);
        let scale = scene.view.get_scale() * factor;
        scene.view.set_scale_anchored(scale, anchor);
        self.viewport = Some((scene.view.get_scale(), scene.view.get_center()));
        Ok(())
    }

    fn ensure_scene(&mut self) -> ApiResult<()> {
        if self.scene.is_none() {
            let mut scene = Scene::build(&self.ctx, &self.resolved, self.size, self.webgl)?;
            // Re-apply interactive layer-panel overrides after a rebuild.
            for (&layer, &vis) in &self.layer_overrides {
                scene.view.set_layer_visible(layer, vis);
            }
            match self.viewport {
                Some((scale, center)) => scene.apply_viewport(scale, center),
                None => {
                    scene.fit();
                    self.viewport = Some((scene.view.get_scale(), scene.view.get_center()));
                }
            }
            scene.compute_cursor(&self.resolved);
            // Wave-2 supervision overlays: additive, theme-colored, drawn on the
            // GP overlay layer. They draw nothing while their shared lists are
            // empty (so scenario byte-identity is preserved), and re-attach here
            // on every scene rebuild while referencing the SAME shared lists.
            scene.view.add(Rc::new(DrcMarkerOverlay {
                markers: self.drc_markers.clone(),
                error: self.resolved.theme.get_color(LAYER_DRC_ERROR),
                warning: self.resolved.theme.get_color(LAYER_DRC_WARNING),
                exclusion: self.resolved.theme.get_color(LAYER_DRC_EXCLUSION),
            }));
            scene.view.add(Rc::new(HighlightOverlay { specs: self.highlight.clone() }));
            self.scene = Some(scene);
        }
        Ok(())
    }

    /// Render one frame → straight-alpha RGBA8 at the client canvas size.
    pub fn render(&mut self) -> ApiResult<Frame> {
        self.ensure_scene()?;
        let scene = self.scene.as_mut().unwrap();
        scene.draw_frame()
    }

    /// The board's enabled layers for the layers panel: (GAL layer id, display
    /// name, current visibility). GAL layer id == `PcbLayerId` value for board
    /// layers.
    pub fn layers(&self) -> Vec<(i32, String, bool)> {
        let board = &self.ctx.board;
        let visset: std::collections::HashSet<i32> =
            self.resolved.visible_layers.iter().map(|l| l as i32).collect();
        board
            .enabled_layers()
            .ui_order()
            .into_iter()
            .map(|l| {
                let id = l as i32;
                let name = board.layer_name(l);
                let visible = self
                    .layer_overrides
                    .get(&id)
                    .copied()
                    .unwrap_or_else(|| visset.contains(&id));
                (id, name, visible)
            })
            .collect()
    }

    /// Current viewport (scale, center-x, center-y) — for the interaction smoke
    /// test to observe that gestures actually move the viewport.
    pub fn viewport(&mut self) -> ApiResult<(f64, f64, f64)> {
        self.ensure_scene()?;
        let s = self.scene.as_ref().unwrap();
        Ok((s.view.get_scale(), s.view.get_center().x, s.view.get_center().y))
    }
}

/// A backend-agnostic shared GAL handle (matches `kicad_view`'s `SharedGal`):
/// the `View`/painter drive it as `dyn Gal`.
type SharedGal = Rc<RefCell<dyn Gal>>;

/// The concrete render backend behind a scene's `dyn Gal`. Kept alongside the
/// trait object so the frame readback can call the backend-specific screenshot
/// method (`RasterGal::screen_pixmap` vs `GlowGal::read_pixels`).
enum Backend {
    /// CPU raster (tiny-skia). The M1/M2/M3 byte-identity path.
    Raster(Rc<RefCell<RasterGal>>),
    /// WebGL2 (`kicad-gal-glow`), wasm32-only. Holds the `GlowGal` plus the
    /// worker-owned `OffscreenCanvas` that backs its GL context (kept alive for
    /// the scene's lifetime).
    #[cfg(target_arch = "wasm32")]
    Webgl {
        gal: Rc<RefCell<kicad_gal_glow::GlowGal>>,
        _canvas: web_sys::OffscreenCanvas,
    },
}

/// The rebuildable render scene (GAL + painter + View + frame colors).
struct Scene {
    /// The concrete backend (for readback + backend-specific construction).
    backend: Backend,
    /// The same GAL as a `dyn Gal` — every frame-protocol call goes through
    /// this so the scene body is backend-agnostic.
    gal: SharedGal,
    #[allow(dead_code)]
    painter: Rc<RefCell<PcbPainter>>,
    view: View,
    size: (u32, u32),
    background: Color4d,
    grid_color: Color4d,
    cursor_color: Color4d,
    cursor_world: Option<Vector2D>,
    document_extents: Box2I,
}

impl Scene {
    /// The `render_board` setup, up to (not including) the zoom fit.
    fn build(ctx: &Rc<BoardCtx>, resolved: &Resolved, size: (u32, u32), webgl: bool) -> ApiResult<Scene> {
        let (grid_size, grid_show, grid_style, grid_width, grid_spacing, axes_enabled) = resolved.grid;

        let options = GalDisplayOptions {
            antialiasing_mode: resolved.aa_mode,
            grid_style,
            grid_line_width: grid_width,
            grid_min_spacing: grid_spacing,
            axes_enabled,
            force_display_cursor: resolved.cursor_force,
            cross_hair_mode: if resolved.cursor_fullscreen {
                kicad_gal::gal_display_options::CrossHairMode::FullscreenCross
            } else {
                kicad_gal::gal_display_options::CrossHairMode::SmallCross
            },
            ..GalDisplayOptions::default()
        };

        // EDA_DRAW_PANEL_GAL::onSize: GAL surface is client size + 1.
        let (gal, backend) = build_gal(webgl, size, &options)?;

        {
            let mut g = gal.borrow_mut();
            g.state_mut().grid_visibility = grid_show;
            g.state_mut().set_grid_size(grid_size);
            g.state_mut().set_grid_origin(Vector2D::new(
                f64::from(ctx.board.design_settings.grid_origin.x),
                f64::from(ctx.board.design_settings.grid_origin.y),
            ));
            g.set_cursor_enabled(false);
        }

        // --- Painter ---
        let mut painter = PcbPainter::new();
        painter.display = resolved.display.clone();
        painter.settings.load_display_options(&painter.display.clone());
        painter.settings.load_colors(&resolved.theme);
        painter.settings.base.set_highlight_factor(resolved.highlight_factor);
        painter.settings.base.set_select_factor(resolved.select_factor);
        painter.settings.base.set_default_font("");

        let active_layer = resolved.active_layer;
        painter.settings.base.set_active_layer(active_layer);

        if painter.settings.contrast_mode_display
            != kicad_pcb_painter::display_options::HighContrastMode::Normal
        {
            draw_panel::set_high_contrast_layer(&mut painter.settings.base, active_layer);
        }

        kicad_pcb_painter::net_colors::load_project_net_colors(
            &mut painter.settings,
            &ctx.board,
            resolved.project_json.as_ref(),
        );

        let background = painter.settings.background_color();
        let grid_color = resolved.theme.get_color(LAYER_GRID);
        let axes_color = resolved.theme.get_color(LAYER_GRID_AXES);
        let cursor_color = resolved.theme.get_color(LAYER_CURSOR);

        {
            let mut g = gal.borrow_mut();
            g.state_mut().grid_color = grid_color;
            g.state_mut().axes_color = axes_color;
            g.set_cursor_color(cursor_color);
        }

        let painter = Rc::new(RefCell::new(painter));

        // --- View (PCB_VIEW ctor + PCB_DRAW_PANEL_GAL ctor) ---
        let mut view = View::new();
        view.set_gal(gal.clone());
        view.set_painter(painter.clone());

        let pos = f64::from(i32::MIN);
        let view_size = f64::from(i32::MAX) - f64::from(i32::MIN);
        view.set_boundary(kicad_math::Box2D::new(
            Vector2D::new(pos, pos),
            Vector2D::new(view_size, view_size),
        ));
        view.set_scale_limits(50000.0, 0.1);

        draw_panel::set_default_layer_order(&mut view);
        draw_panel::set_default_layer_deps(&mut view);
        draw_panel::display_board(&mut view, ctx);
        draw_panel::sync_layers_visibility(&mut view, ctx);

        // Grid-origin + place-origin markers (PCB_CONTROL / BOARD_EDITOR_CONTROL
        // Reset). Draw nothing when parked at (0,0).
        view.add(Rc::new(GridOriginItem {
            pos: Vector2D::new(
                f64::from(ctx.board.design_settings.grid_origin.x),
                f64::from(ctx.board.design_settings.grid_origin.y),
            ),
            color: grid_color,
        }));
        view.add(Rc::new(PlaceOriginItem {
            pos: Vector2D::new(
                f64::from(ctx.board.design_settings.aux_origin.x),
                f64::from(ctx.board.design_settings.aux_origin.y),
            ),
        }));

        draw_panel::set_top_layer(&mut view, active_layer);

        if kicad_pcb_painter::gal_layers::is_copper_layer(active_layer) {
            view.set_layer_visible(kicad_pcb_painter::gal_layers::clearance_layer_for(active_layer), true);
        }

        view.update_all_layers_color();

        let document_extents = board_document_extents(ctx);

        Ok(Scene {
            backend,
            gal,
            painter,
            view,
            size,
            background,
            grid_color,
            cursor_color,
            cursor_world: None,
            document_extents,
        })
    }

    /// `COMMON_TOOLS::doZoomFit( ZOOM_FIT_ALL )` — the on-open "Zoom Auto".
    fn fit(&mut self) {
        let default_view_bbox = Box2I::default(); // drawing sheet hidden
        self.gal.borrow_mut().set_screen_size(Vector2I::new(self.size.0 as i32, self.size.1 as i32));
        zoom_fit_screen(&mut self.view, &self.document_extents, &default_view_bbox);
        self.gal
            .borrow_mut()
            .set_screen_size(Vector2I::new(self.size.0 as i32 + 1, self.size.1 as i32 + 1));
    }

    fn apply_viewport(&mut self, scale: f64, center: Vector2D) {
        self.view.set_scale(scale);
        self.view.set_center(center);
    }

    /// Crosshair world position from the scenario `mouse_end` (post-viewport).
    fn compute_cursor(&mut self, resolved: &Resolved) {
        self.cursor_world = resolved.mouse_end.map(|(mx, my)| {
            let client = Vector2D::new(
                f64::from(mx - resolved.crop_origin.0),
                f64::from(my - resolved.crop_origin.1),
            );
            let world = self.view.to_world(client, true);
            self.gal.borrow().state().get_grid_point(world)
        });
    }

    /// One frame (EDA_DRAW_PANEL_GAL::DoRePaint, Cairo branch) + crop to client
    /// size. Marks the view fully dirty first so repeated frames (pan/zoom loop)
    /// re-render correctly; idempotent on the first (naturally all-dirty) frame,
    /// so byte-identity with `render_board`'s single frame is preserved.
    fn draw_frame(&mut self) -> ApiResult<Frame> {
        self.view.mark_dirty();
        self.view.mark_target_dirty(RenderTarget::Cached);
        self.view.mark_target_dirty(RenderTarget::Noncached);
        self.view.mark_target_dirty(RenderTarget::Overlay);

        self.view.update_items();

        {
            let mut g = self.gal.borrow_mut();
            g.set_clear_color(self.background);
            g.state_mut().grid_color = self.grid_color;
            g.set_cursor_color(self.cursor_color);
            g.begin_drawing();
        }

        if self.view.is_dirty() {
            if self.view.is_target_dirty(RenderTarget::Noncached) {
                self.gal.borrow_mut().clear_screen();
            }
            self.view.clear_targets();
            if self.view.is_target_dirty(RenderTarget::Noncached) {
                self.gal.borrow_mut().draw_grid();
            }
            self.view.redraw();
        }

        {
            let mut g = self.gal.borrow_mut();
            g.draw_cursor(self.cursor_world.unwrap_or_else(|| Vector2D::new(0.0, 0.0)));
            g.end_drawing();
        }

        self.readback()
    }

    /// Read the presented frame back to straight-alpha RGBA8 cropped to the
    /// client size. The GAL surface is `(w+1, h+1)` (EDA_DRAW_PANEL_GAL onSize),
    /// so both backends crop the extra row/column off the top-left origin.
    fn readback(&self) -> ApiResult<Frame> {
        let (w, h) = self.size;
        match &self.backend {
            Backend::Raster(r) => {
                let g = r.borrow();
                let pixmap = g.screen_pixmap();
                let rect = tiny_skia::IntRect::from_xywh(0, 0, w, h)
                    .ok_or_else(|| ApiError::engine("bad crop rect"))?;
                let cropped = pixmap.clone_rect(rect).ok_or_else(|| ApiError::engine("crop failed"))?;
                Ok(Frame { width: w, height: h, rgba: cropped.data().to_vec() })
            }
            #[cfg(target_arch = "wasm32")]
            Backend::Webgl { gal, .. } => {
                let g = gal.borrow();
                // read_pixels is RGBA8, top-row-first, full (w+1)×(h+1) surface.
                let full = g.read_pixels();
                let (full_w, _full_h) = g.screen_size();
                let rgba = crop_rgba(&full, full_w as u32, w, h);
                Ok(Frame { width: w, height: h, rgba })
            }
        }
    }
}

/// Build the render GAL + its concrete backend. Raster is always available;
/// the WebGL2 backend is wasm32-only (it needs a live GL context from a
/// worker-owned `OffscreenCanvas`).
fn build_gal(webgl: bool, size: (u32, u32), options: &GalDisplayOptions) -> ApiResult<(SharedGal, Backend)> {
    // EDA_DRAW_PANEL_GAL::onSize: GAL surface is client size + 1.
    let (w, h) = (size.0 + 1, size.1 + 1);

    if webgl {
        #[cfg(target_arch = "wasm32")]
        {
            let (gal, canvas) = build_glow(w, h, options)?;
            let shared: SharedGal = gal.clone();
            return Ok((shared, Backend::Webgl { gal, _canvas: canvas }));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = options;
            return Err(ApiError::engine(
                "webgl renderer needs a GL context (wasm32/OffscreenCanvas only); use raster natively",
            ));
        }
    }

    let mut raster = RasterGal::new(w, h, options)
        .map_err(|e| ApiError::engine(format!("create {w}x{h} surface: {e}")))?;
    // Cairo roundp tie-breaking (see render.rs) — raster-only.
    raster.conventions.odd_width_center_offset = 0.5;
    let raster = Rc::new(RefCell::new(raster));
    let shared: SharedGal = raster.clone();
    Ok((shared, Backend::Raster(raster)))
}

/// Construct a [`GlowGal`] over a fresh worker-owned `OffscreenCanvas` WebGL2
/// context. Context attributes match `API.md §2` (`alpha:false, antialias:false,
/// depth/stencil:true, preserveDrawingBuffer:true` — AA is done by GlowGal).
#[cfg(target_arch = "wasm32")]
fn build_glow(
    w: u32,
    h: u32,
    options: &GalDisplayOptions,
) -> ApiResult<(Rc<RefCell<kicad_gal_glow::GlowGal>>, web_sys::OffscreenCanvas)> {
    use wasm_bindgen::JsCast;

    let canvas = web_sys::OffscreenCanvas::new(w, h)
        .map_err(|e| ApiError::engine(format!("OffscreenCanvas({w},{h}): {e:?}")))?;

    let opts = js_sys::Object::new();
    for (k, v) in [
        ("alpha", false),
        ("antialias", false),
        ("depth", true),
        ("stencil", true),
        ("preserveDrawingBuffer", true),
    ] {
        let _ = js_sys::Reflect::set(
            &opts,
            &wasm_bindgen::JsValue::from_str(k),
            &wasm_bindgen::JsValue::from_bool(v),
        );
    }

    let ctx = canvas
        .get_context_with_context_options("webgl2", &opts)
        .map_err(|e| ApiError::engine(format!("getContext(webgl2): {e:?}")))?
        .ok_or_else(|| ApiError::engine("WebGL2 not available (getContext returned null)"))?;
    let webgl2: web_sys::WebGl2RenderingContext = ctx
        .dyn_into()
        .map_err(|_| ApiError::engine("getContext did not return a WebGl2RenderingContext"))?;

    let gal = kicad_gal_glow::GlowGal::from_webgl2_context(webgl2, w as i32, h as i32, options)
        .map_err(|e| ApiError::engine(format!("GlowGal::new: {e}")))?;
    Ok((Rc::new(RefCell::new(gal)), canvas))
}

/// Crop a row-major top-left-origin RGBA8 buffer of width `full_w` down to
/// `w×h` (drop the extra +1 row/column of the GAL surface).
#[cfg(target_arch = "wasm32")]
fn crop_rgba(full: &[u8], full_w: u32, w: u32, h: u32) -> Vec<u8> {
    let src_row = (full_w * 4) as usize;
    let dst_row = (w * 4) as usize;
    let mut out = vec![0u8; dst_row * h as usize];
    for y in 0..h as usize {
        let s = y * src_row;
        let d = y * dst_row;
        if s + dst_row <= full.len() {
            out[d..d + dst_row].copy_from_slice(&full[s..s + dst_row]);
        }
    }
    out
}

/// `PCB_BASE_FRAME::GetDocumentExtents( false )` + the page fallback.
fn board_document_extents(ctx: &BoardCtx) -> Box2I {
    let bbox = kicad_pcb_painter::bbox::document_extents(ctx);
    if bbox.get_width() == 0 && bbox.get_height() == 0 {
        const IU_PER_MILS: f64 = 25400.0;
        let page = &ctx.board.page_settings;
        let w = page.get_width_iu(IU_PER_MILS);
        let h = page.get_height_iu(IU_PER_MILS);
        return Box2I::from_pos_size(Vector2I::new(0, 0), Vector2I::new(w, h));
    }
    bbox
}

// --- origin markers (copied verbatim from render.rs) ---------------------

struct GridOriginItem {
    pos: Vector2D,
    color: Color4d,
}

impl ViewItem for GridOriginItem {
    fn view_bbox(&self) -> Box2I {
        let mut bbox = Box2I::default();
        bbox.set_maximum();
        bbox
    }
    fn view_get_layers(&self) -> Vec<i32> {
        vec![kicad_pcb_painter::gal_layers::LAYER_GP_OVERLAY]
    }
    fn view_draw(&self, _layer: i32, view: &View) {
        if self.pos.x == 0.0 && self.pos.y == 0.0 {
            return;
        }
        let mut scaled = view.to_world(Vector2D::new(16.0, 16.0), false);
        let gal_rc = view.gal_rc();
        let mut gal = gal_rc.borrow_mut();
        gal.set_is_stroke(true);
        gal.set_is_fill(false);
        gal.set_line_width(1.0);
        gal.set_stroke_color(self.color);
        gal.draw_circle(self.pos, scaled.x.abs());
        gal.draw_line(self.pos - scaled, self.pos + scaled);
        scaled.y = -scaled.y;
        gal.draw_line(self.pos - scaled, self.pos + scaled);
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    const DEMO: &str = "/usr/share/kicad/demos/interf_u/interf_u.kicad_pcb";

    fn demo_board() -> Option<Board> {
        let data = std::fs::read(DEMO).ok()?;
        kicad_pcb::load_board_bytes(&data, DEMO).ok()
    }

    #[test]
    fn render_produces_a_frame_with_content() {
        let Some(board) = demo_board() else {
            eprintln!("skip: {DEMO} absent");
            return;
        };
        let mut viewer = Viewer::create(board, (400, 300)).unwrap();
        let frame = viewer.render().unwrap();
        assert_eq!(frame.width, 400);
        assert_eq!(frame.height, 300);
        assert_eq!(frame.rgba.len(), 400 * 300 * 4);
        // The board fit + drawn ⇒ not a single flat color.
        let first = &frame.rgba[0..4];
        assert!(
            frame.rgba.chunks_exact(4).any(|px| px != first),
            "frame is a flat color — nothing was drawn"
        );
    }

    #[test]
    fn pan_zoom_fit_move_the_viewport() {
        let Some(board) = demo_board() else { return };
        let mut viewer = Viewer::create(board, (600, 400)).unwrap();
        let (s0, cx0, cy0) = viewer.viewport().unwrap();
        assert!(s0 > 0.0);

        viewer.pan(100.0, 50.0).unwrap();
        let (_, cx1, cy1) = viewer.viewport().unwrap();
        assert!((cx1 - cx0).abs() > 0.0 || (cy1 - cy0).abs() > 0.0, "pan did not move the center");

        viewer.zoom_at(2.0, 300.0, 200.0).unwrap();
        let (s2, _, _) = viewer.viewport().unwrap();
        assert!(s2 > s0, "zoom-in did not raise the scale");

        viewer.fit();
        let (s3, cx3, cy3) = viewer.viewport().unwrap();
        assert!((s3 - s0).abs() < s0 * 1e-9, "fit did not restore the scale");
        assert!((cx3 - cx0).abs() < 1.0 && (cy3 - cy0).abs() < 1.0, "fit did not restore the center");
    }

    #[test]
    fn layers_lists_named_board_layers() {
        let Some(board) = demo_board() else { return };
        let viewer = Viewer::create(board, (400, 300)).unwrap();
        let layers = viewer.layers();
        assert!(!layers.is_empty(), "no layers listed");
        assert!(layers.iter().any(|(_, name, _)| name.contains("Cu")), "no copper layer named");
    }

    #[test]
    fn layer_toggle_survives_and_changes_output() {
        let Some(board) = demo_board() else { return };
        let mut viewer = Viewer::create(board, (400, 300)).unwrap();
        let before = viewer.render().unwrap().rgba;
        // hide F.Cu (GAL id 0)
        viewer.set_layer_visible(0, false);
        let after = viewer.render().unwrap().rgba;
        assert_ne!(before, after, "hiding a copper layer changed nothing");
    }
}

struct PlaceOriginItem {
    pos: Vector2D,
}

impl ViewItem for PlaceOriginItem {
    fn view_bbox(&self) -> Box2I {
        let mut bbox = Box2I::default();
        bbox.set_maximum();
        bbox
    }
    fn view_get_layers(&self) -> Vec<i32> {
        vec![kicad_pcb_painter::gal_layers::LAYER_GP_OVERLAY]
    }
    fn view_draw(&self, _layer: i32, view: &View) {
        if self.pos.x == 0.0 && self.pos.y == 0.0 {
            return;
        }
        let scaled = view.to_world(Vector2D::new(16.0, 16.0), false);
        let gal_rc = view.gal_rc();
        let mut gal = gal_rc.borrow_mut();
        gal.set_is_stroke(true);
        gal.set_is_fill(false);
        gal.set_line_width(1.0);
        gal.set_stroke_color(Color4d::new(0.8, 0.0, 0.0, 1.0));
        gal.draw_circle(self.pos, scaled.x.abs());
        gal.draw_line(
            self.pos - Vector2D::new(scaled.x, 0.0),
            self.pos + Vector2D::new(scaled.x, 0.0),
        );
        gal.draw_line(
            self.pos - Vector2D::new(0.0, scaled.y),
            self.pos + Vector2D::new(0.0, scaled.y),
        );
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

// --- wave-2 supervision overlays (additive) ------------------------------

/// DRC marker overlay: a screen-constant downward triangle (pcbnew's
/// `PCB_MARKER` arrow) at each violation locus, filled in the theme's
/// LAYER_DRC_ERROR / _WARNING / _EXCLUSION color. Draws nothing when the shared
/// list is empty, so it never perturbs a scenario render.
struct DrcMarkerOverlay {
    markers: Rc<RefCell<Vec<MarkerSpec>>>,
    error: Color4d,
    warning: Color4d,
    exclusion: Color4d,
}

impl ViewItem for DrcMarkerOverlay {
    fn view_bbox(&self) -> Box2I {
        let mut bbox = Box2I::default();
        bbox.set_maximum();
        bbox
    }
    fn view_get_layers(&self) -> Vec<i32> {
        vec![LAYER_GP_OVERLAY]
    }
    fn view_draw(&self, _layer: i32, view: &View) {
        let markers = self.markers.borrow();
        if markers.is_empty() {
            return;
        }
        // Screen-constant marker size (like the origin markers: a screen-pixel
        // vector mapped to world so it stays a fixed size on screen).
        let s = view.to_world(Vector2D::new(13.0, 13.0), false);
        let (hx, hy) = (s.x.abs(), s.y.abs());
        let gal_rc = view.gal_rc();
        let mut gal = gal_rc.borrow_mut();
        for m in markers.iter() {
            let color = match m.severity {
                0 => self.error,
                1 => self.warning,
                _ => self.exclusion,
            };
            // Apex at the locus; base above it (world +y is down) → arrow points
            // at the violation. Fill + a thin dark outline for contrast.
            let apex = m.pos;
            let tl = Vector2D::new(m.pos.x - hx, m.pos.y - hy * 2.0);
            let tr = Vector2D::new(m.pos.x + hx, m.pos.y - hy * 2.0);
            gal.set_is_fill(true);
            gal.set_is_stroke(true);
            gal.set_line_width(1.0);
            gal.set_fill_color(color);
            gal.set_stroke_color(Color4d::new(0.0, 0.0, 0.0, 0.9));
            gal.draw_polygon_pointlist(&[apex, tl, tr]);
        }
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// Changed-item highlight overlay: a screen-constant bright box at each
/// added/modified item (green/cyan) or a dim ghost box at a removed item's old
/// spot (gray). The client clears this on a timer so the flash is transient.
struct HighlightOverlay {
    specs: Rc<RefCell<Vec<HighlightSpec>>>,
}

impl ViewItem for HighlightOverlay {
    fn view_bbox(&self) -> Box2I {
        let mut bbox = Box2I::default();
        bbox.set_maximum();
        bbox
    }
    fn view_get_layers(&self) -> Vec<i32> {
        vec![LAYER_GP_OVERLAY]
    }
    fn view_draw(&self, _layer: i32, view: &View) {
        let specs = self.specs.borrow();
        if specs.is_empty() {
            return;
        }
        let s = view.to_world(Vector2D::new(16.0, 16.0), false);
        let (hx, hy) = (s.x.abs(), s.y.abs());
        let gal_rc = view.gal_rc();
        let mut gal = gal_rc.borrow_mut();
        gal.set_is_fill(false);
        gal.set_is_stroke(true);
        gal.set_line_width(2.0);
        for h in specs.iter() {
            let color = match h.kind {
                0 => Color4d::new(0.30, 1.0, 0.45, 1.0), // added — green
                1 => Color4d::new(0.40, 0.85, 1.0, 1.0), // modified — cyan
                _ => Color4d::new(0.65, 0.65, 0.65, 0.7), // removed — ghost gray
            };
            gal.set_stroke_color(color);
            let a = Vector2D::new(h.pos.x - hx, h.pos.y - hy);
            let b = Vector2D::new(h.pos.x + hx, h.pos.y + hy);
            gal.draw_rectangle(a, b);
        }
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
