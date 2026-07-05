//! [sheet-ratsnest] Drawing-sheet + ratsnest hookup for `pcbui render`,
//! plus the post-fit hotkey zoom steps of the rig's sheet scenarios.
//!
//! Three hooks in `render.rs` (marked `// [sheet-ratsnest hook]`) drive
//! this module:
//!
//! 1. [`set_scenario_context`] — snapshots the scenario/template values
//!    this module needs (raw scenario `hotkeys`/`copy_wks`, merged
//!    `pcbnew.json` `pcb_display.show_page_borders` /
//!    `ratsnest_curved` / `ratsnest_thickness`, `window.zoom_factors`,
//!    merged `kicad_common.json` `input.center_on_zoom`) into a
//!    thread-local, so the hooks in `render_board` stay one-liners.
//! 2. [`add_sheet_and_ratsnest`] — creates the `DS_PROXY_VIEW_ITEM` and
//!    `RATSNEST_VIEW_ITEM` equivalents exactly like
//!    `PCB_EDIT_FRAME::SetPageSettings` / `PCB_DRAW_PANEL_GAL`
//!    (visibility stays layer-driven: `LAYER_DRAWINGSHEET` /
//!    `LAYER_RATSNEST` from the prl `visible_items` + `ratsnest_global`).
//! 3. [`apply_hotkey_zoom_steps`] — replays the scenario hotkey tail
//!    (`Home` = re-fit, `F1`/`F2` = zoom in/out at cursor) with the exact
//!    pcbnew viewport math (see [`zoom_in_out_step`]).

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use serde_json::Value;

use kicad_math::{Box2I, Vector2D, Vector2I};
use kicad_pcb_painter::ds_view::DsProxyViewItem;
use kicad_pcb_painter::ratsnest_view::{build_ratsnest_nets, RatsnestViewItem};
use kicad_pcb_painter::{BoardCtx, PcbPainter};
use kicad_view::view::View;
use kicad_view::zoom_fit::zoom_fit_screen;
use kicad_wks::{DsDataModel, DsProject};

/// The pinned pcbnew behind the reference captures: `GetBaseVersion()`
/// (`${KICAD_VERSION}` → "KiCad E.D.A. 9.0.2"). The rig manifests pin
/// `kicad 9.0.2+dfsg-1`; `KICAD_VERSION` is the base semantic version.
const RIG_KICAD_BASE_VERSION: &str = "9.0.2";

/// `ZOOM_LIST_PCBNEW` (include/zoom_defines.h:32-33) — the
/// `window.zoom_factors` default (`APP_SETTINGS_BASE::DefaultZoomList`,
/// applied by `PARAM_LIST` `resetIfEmpty` when the config stores `[]`).
const ZOOM_LIST_PCBNEW: [f64; 18] = [
    0.13, 0.22, 0.35, 0.6, 1.0, 1.5, 2.2, 3.5, 5.0, 8.0, 13.0, 20.0, 35.0, 50.0, 80.0, 130.0,
    220.0, 300.0,
];

struct SheetRatsnestCtx {
    /// Scenario `copy_wks`: the rig copies the project's `.kicad_wks` into
    /// the temp project only when set — otherwise pcbnew silently falls
    /// back to the builtin default sheet (capture.py copies only
    /// board+pro).
    copy_wks: bool,
    /// Merged `pcbnew.json` `pcb_display.show_page_borders`
    /// (`PCBNEW_SETTINGS::m_ShowPageLimits`).
    show_page_borders: bool,
    /// `pcb_display.ratsnest_curved` / `pcb_display.ratsnest_thickness`.
    ratsnest_curved: bool,
    ratsnest_thickness: f64,
    /// `window.zoom_factors` (empty → [`ZOOM_LIST_PCBNEW`]).
    zoom_factors: Vec<f64>,
    /// Scenario `hotkeys` (capture.py default `["Home"]`).
    hotkeys: Vec<String>,
    /// `kicad_common.json` `input.center_on_zoom` →
    /// `VIEW_CONTROLS::m_warpCursor` (wx_view_controls.cpp:181).
    center_on_zoom: bool,
}

thread_local! {
    static CTX: RefCell<Option<SheetRatsnestCtx>> = const { RefCell::new(None) };
}

fn load_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// capture.py `deep_update` (same semantics as render.rs `deep_merge`,
/// duplicated here so the hook stays additive).
fn deep_merge(base: &mut Value, delta: &Value) {
    match (base, delta) {
        (Value::Object(b), Value::Object(d)) => {
            for (k, v) in d {
                match b.get_mut(k) {
                    Some(slot) if slot.is_object() && v.is_object() => deep_merge(slot, v),
                    _ => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (b, d) => *b = d.clone(),
    }
}

/// Hook 1: parse the scenario + rig templates for the sheet/ratsnest/zoom
/// context (called once per `pcbui render` invocation).
pub fn set_scenario_context(rig: &Path, scenario_path: &Path) -> Result<(), String> {
    let scenario = load_json(scenario_path)?;

    let mut pcbnew = load_json(&rig.join("config-template/9.0/pcbnew.json"))?;
    if let Some(delta) = scenario.get("pcbnew") {
        deep_merge(&mut pcbnew, delta);
    }

    let mut common = load_json(&rig.join("config-template/9.0/kicad_common.json"))?;
    if let Some(delta) = scenario.get("kicad_common") {
        deep_merge(&mut common, delta);
    }

    let p = |ptr: &str| pcbnew.pointer(ptr);

    let zoom_factors: Vec<f64> = p("/window/zoom_factors")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();

    let ctx = SheetRatsnestCtx {
        copy_wks: scenario
            .get("copy_wks")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        show_page_borders: p("/pcb_display/show_page_borders")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        ratsnest_curved: p("/pcb_display/ratsnest_curved")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        ratsnest_thickness: p("/pcb_display/ratsnest_thickness")
            .and_then(Value::as_f64)
            .unwrap_or(0.5),
        zoom_factors: if zoom_factors.is_empty() {
            ZOOM_LIST_PCBNEW.to_vec()
        } else {
            zoom_factors
        },
        hotkeys: scenario
            .get("hotkeys")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_else(|| vec!["Home".to_owned()]),
        center_on_zoom: common
            .pointer("/input/center_on_zoom")
            .and_then(Value::as_bool)
            .unwrap_or(true),
    };

    CTX.with(|slot| *slot.borrow_mut() = Some(ctx));
    Ok(())
}

/// Hook 2: add the drawing-sheet proxy + ratsnest view items (pcbnew adds
/// both unconditionally; the prl `visible_items` / `ratsnest_global`
/// layer visibility decides whether they draw).
pub fn add_sheet_and_ratsnest(
    view: &mut View,
    ctx: &Rc<BoardCtx>,
    painter: &Rc<RefCell<PcbPainter>>,
    board_path: &Path,
    project_json: Option<&Value>,
) {
    let (copy_wks, show_page_borders, curved, thickness) = CTX.with(|slot| {
        let s = slot.borrow();
        let c = s.as_ref();
        (
            c.map(|c| c.copy_wks).unwrap_or(false),
            c.map(|c| c.show_page_borders).unwrap_or(true),
            c.map(|c| c.ratsnest_curved).unwrap_or(false),
            c.map(|c| c.ratsnest_thickness).unwrap_or(0.5),
        )
    });

    // --- Drawing sheet (PCB_EDIT_FRAME::SetPageSettings +
    // PCB_DRAW_PANEL_GAL::SetDrawingSheet) ---
    let mut model = DsDataModel::new();

    // The project's page_layout_descr_file is honored only when the rig
    // copied the .kicad_wks next to the board (scenario copy_wks) — the
    // default capture leaves it behind, and pcbnew silently falls back to
    // the builtin default sheet on a missing file (LoadDrawingSheet
    // semantics).
    let wks_file = if copy_wks {
        project_json
            .and_then(|d| d.pointer("/pcbnew/page_layout_descr_file"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|rel| {
                let p = Path::new(rel);
                if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    board_path.parent().unwrap_or(Path::new(".")).join(p)
                }
            })
    } else {
        None
    };

    match wks_file {
        // Missing/broken file → builtin default, silently (C++ parity).
        Some(path) => {
            let _ = model.load_drawing_sheet(&path.display().to_string(), false);
        }
        None => model.set_default_layout(),
    }

    let project = Some(DsProject {
        // PROJECT::GetProjectName(): the project file stem (the rig names
        // the temp .kicad_pro after the board).
        project_name: board_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_owned(),
        text_vars: project_json
            .and_then(|d| d.get("text_variables"))
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                    .collect()
            })
            .unwrap_or_default(),
    });

    let sheet = DsProxyViewItem::new(
        model,
        ctx.board.page_settings.clone(),
        ctx.board.title_block.clone(),
        ctx.board.properties.clone(),
        project,
        board_path.display().to_string(),
        Some(RIG_KICAD_BASE_VERSION.to_owned()),
        show_page_borders,
    );
    view.add(sheet);

    // --- Ratsnest (PCB_DRAW_PANEL_GAL ctor: m_ratsnest =
    // RATSNEST_VIEW_ITEM( board->GetConnectivity() )) ---
    let nets = build_ratsnest_nets(&ctx.board);
    view.add(RatsnestViewItem::new(nets, thickness, curved, painter.clone()));
}

/// Hook 3: replay the scenario hotkey tail after the on-open fit.
///
/// The rig parks the pointer on `canvas_key_point` (the crop-center pixel,
/// measure-crop.py:126 `[cx + cw//2, cy + ch//2]`) and wiggles it before
/// every key, so `m_cursorPos` is always the world position of the canvas
/// center pixel `(w/2, h/2)` under the *current* viewport.
pub fn apply_hotkey_zoom_steps(view: &mut View, ctx: &Rc<BoardCtx>, size: (u32, u32)) {
    let (hotkeys, zoom_factors, center_on_zoom) = CTX.with(|slot| {
        let s = slot.borrow();
        let c = s.as_ref();
        (
            c.map(|c| c.hotkeys.clone()).unwrap_or_default(),
            c.map(|c| c.zoom_factors.clone())
                .unwrap_or_else(|| ZOOM_LIST_PCBNEW.to_vec()),
            c.map(|c| c.center_on_zoom).unwrap_or(true),
        )
    });

    let mut first = true;
    for key in &hotkeys {
        match key.as_str() {
            // The on-open "Zoom Auto" (render.rs) already fit the view; a
            // leading Home is that same idempotent fit. A Home later in
            // the sequence re-fits from scratch.
            "Home" => {
                if !first {
                    zoom_fit(view, ctx, size);
                }
            }
            "F1" => zoom_in_out_step(view, size, &zoom_factors, true, center_on_zoom),
            "F2" => zoom_in_out_step(view, size, &zoom_factors, false, center_on_zoom),
            // F9 = pcbnew.Control.flipBoard (PCB_CONTROL::FlipPcbView):
            // toggles PCB_DISPLAY_OPTIONS::m_FlipBoardView, which
            // PCB_BASE_FRAME::SetDisplayOptions applies as
            // `view->SetMirror( m_FlipBoardView, view->IsMirroredY() )`
            // (pcb_base_frame.cpp:1079) — a pure X-axis GAL flip
            // (m_globalFlipX → the -1 x-scale in ComputeWorldScreenMatrix).
            // The trailing Home in every flip scenario re-fits (symmetric
            // under X-flip), recomputing the world-screen matrix with the
            // flip flag set.
            "F9" => view.set_mirror(!view.is_mirrored_x(), view.is_mirrored_y()),
            _ => {}
        }
        first = false;
    }
}

/// `COMMON_TOOLS::doZoomFit( ZOOM_FIT_ALL )` re-run (mirrors the fit in
/// render.rs, incl. its GAL client-size dance and the page fallback of
/// `PCB_BASE_FRAME::GetBoardBoundingBox`, pcb_base_frame.cpp:600).
fn zoom_fit(view: &mut View, ctx: &Rc<BoardCtx>, size: (u32, u32)) {
    let mut extents = kicad_pcb_painter::bbox::document_extents(ctx);

    if extents.get_width() == 0 && extents.get_height() == 0 {
        const IU_PER_MILS: f64 = 25400.0;
        let page = &ctx.board.page_settings;
        let w = page.get_width_iu(IU_PER_MILS);
        let h = page.get_height_iu(IU_PER_MILS);
        extents = Box2I::from_pos_size(Vector2I::new(0, 0), Vector2I::new(w, h));
    }

    // GetDefaultViewBBox only matters for degenerate extents, which the
    // page fallback above already rules out.
    let default_view_bbox = Box2I::default();

    let gal = view.gal_rc();
    gal.borrow_mut()
        .set_screen_size(Vector2I::new(size.0 as i32, size.1 as i32));
    zoom_fit_screen(view, &extents, &default_view_bbox);
    gal.borrow_mut()
        .set_screen_size(Vector2I::new(size.0 as i32 + 1, size.1 as i32 + 1));
}

/// `COMMON_TOOLS::doZoomInOut( aDirection, aCenterOnCursor = true )` +
/// `doZoomToPreset( idx + 1, true )` (common/tool/common_tools.cpp:252-499,
/// identical in 9.0.2) for one F1/F2 press with the pointer parked on the
/// canvas-center pixel:
///
/// 1. `zoom = GetZoomFactor() {*,/}= 1.3`, snapped to the nearest preset
///    (pegged at the list ends);
/// 2. anchor = `VIEW_CONTROLS::GetCursorPosition()` — the *grid-snapped*
///    world position of the mouse pixel (template `window.grid.snap` = 0 =
///    `GRID_SNAPPING::ALWAYS` → `GAL::GetGridPoint`);
/// 3. `view->SetScale( scale, anchor )`;
/// 4. cursor warping is enabled (`input.center_on_zoom` = true), and
///    `WX_VIEW_CONTROLS::CenterOnCursor` compares the mouse position
///    `(w/2, h/2)` against the GAL screen center — the GAL surface is the
///    client size + 1 (`EDA_DRAW_PANEL_GAL::onSize`), so
///    `screenSize / 2 = (w/2, (h+1)/2)` differs and the view re-centers on
///    the anchor.
fn zoom_in_out_step(
    view: &mut View,
    size: (u32, u32),
    zoom_factors: &[f64],
    zoom_in: bool,
    center_on_zoom: bool,
) {
    if zoom_factors.is_empty() {
        return;
    }

    // m_cursorPos: the world position of the parked mouse pixel under the
    // current view (WX_VIEW_CONTROLS motion handling).
    let cursor_px = Vector2D::new(f64::from(size.0 / 2), f64::from(size.1 / 2));
    let cursor_world = view.to_world(cursor_px, true);

    // GetCursorPosition(): grid snap ALWAYS → GAL::GetGridPoint (grid size
    // + origin were loaded into the GAL by render.rs). GetClampedCoords
    // clamps to the max-int view boundary — a no-op for real boards.
    let gal_rc = view.gal_rc();
    let anchor = gal_rc.borrow().state().get_grid_point(cursor_world);

    // doZoomInOut: step at least 1.3, then snap to the preset list.
    let zoom = if zoom_in {
        view.get_scale() * 1.3
    } else {
        view.get_scale() / 1.3
    };

    let scale = if zoom_in {
        zoom_factors
            .iter()
            .copied()
            .find(|z| *z >= zoom)
            .unwrap_or(*zoom_factors.last().unwrap())
    } else {
        zoom_factors
            .iter()
            .rev()
            .copied()
            .find(|z| *z <= zoom)
            .unwrap_or(zoom_factors[0])
    };

    // doZoomToPreset: SetScale( scale, GetCursorPosition() ).
    view.set_scale_anchored(scale, anchor);

    // CenterOnCursor(): GetMousePosition() vs GAL screenSize / 2 (integer
    // division on VECTOR2I).
    if center_on_zoom {
        let screen = gal_rc.borrow().get_screen_pixel_size();
        let screen_center = Vector2D::new(f64::from(screen.x / 2), f64::from(screen.y / 2));

        if cursor_px != screen_center {
            // m_view->SetCenter( GetCursorPosition() ) — the same snapped
            // anchor (m_cursorPos is in world coordinates and unaffected
            // by SetScale).
            view.set_center(anchor);
        }
    }
}
