//! The `pcbui render` pipeline: scenario JSON + board → canvas PNG.
//!
//! Mirrors what the gui-parity rig does to real pcbnew (capture.py):
//! config-template/9.0 + scenario deltas give the pcbnew/kicad_common
//! config; prl-template.json + scenario prl deltas + visible_items
//! add/remove give the project-local state. The render then follows the
//! pcbnew code paths:
//!
//! - `PCB_DRAW_PANEL_GAL` ctor: default layer order + deps
//! - `DisplayBoard`, `SyncLayersVisibility`, `UpdateColors`
//! - `PCB_BASE_FRAME::LoadSettings`: highlight/select factors
//! - `SetHighContrastLayer( active layer )` (top-layer promotion)
//! - `COMMON_TOOLS::doZoomFit( ZOOM_FIT_ALL )` (the on-open "Zoom Auto")
//! - `EDA_DRAW_PANEL_GAL::DoRePaint` (Cairo branch) for the frame

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::Value;

use kicad_gal::{Gal, GalAntialiasingMode, GalDisplayOptions, GridStyle, RasterGal, RenderTarget};
use kicad_math::{Box2I, Vector2D, Vector2I};
use kicad_pcb::lset::Lset;
use kicad_pcb_painter::display_options::{
    HighContrastMode, NetColorMode, PcbDisplayConfig, ZoneDisplayMode,
};
use kicad_pcb_painter::gal_layers::{LAYER_CURSOR, LAYER_GRID, LAYER_GRID_AXES, LAYER_RATSNEST};
use kicad_pcb_painter::{draw_panel, BoardCtx, PcbPainter};
use kicad_settings::color_settings::{create_builtin_color_settings, ColorSettings};
use kicad_view::view::View;
use kicad_view::view_item::ViewItem;
use kicad_view::zoom_fit::zoom_fit_screen;

pub fn cmd_render(args: &[String]) -> Result<(), String> {
    let mut boards: Vec<PathBuf> = Vec::new();
    let mut scenario_path: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut rig: Option<PathBuf> = None;
    let mut size = (1286u32, 1045u32);

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--scenario" => {
                i += 1;
                scenario_path = Some(PathBuf::from(
                    args.get(i).ok_or("--scenario requires a value")?,
                ));
            }
            "--out" => {
                i += 1;
                out = Some(PathBuf::from(args.get(i).ok_or("--out requires a value")?));
            }
            "--rig" => {
                i += 1;
                rig = Some(PathBuf::from(args.get(i).ok_or("--rig requires a value")?));
            }
            "--size" => {
                i += 1;
                let v = args.get(i).ok_or("--size requires a value")?;
                let (w, h) = v.split_once('x').ok_or("--size expects WxH")?;
                size = (
                    w.parse().map_err(|_| "bad --size width")?,
                    h.parse().map_err(|_| "bad --size height")?,
                );
            }
            flag if flag.starts_with("--") => return Err(format!("unknown flag {flag}")),
            board => boards.push(PathBuf::from(board)),
        }
        i += 1;
    }

    if boards.is_empty() {
        return Err("no board file given".into());
    }
    let scenario_path = scenario_path.ok_or("--scenario is required")?;
    let out = out.ok_or("--out is required")?;

    // Rig root default: <rig>/scenarios/<family>/<name>.json
    let rig = match rig {
        Some(r) => r,
        None => scenario_path
            .canonicalize()
            .map_err(|e| format!("scenario path: {e}"))?
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .ok_or("cannot infer --rig from the scenario path")?
            .to_path_buf(),
    };

    let scenario = Scenario::load(&rig, &scenario_path)?;
    crate::render_sheet_ratsnest::set_scenario_context(&rig, &scenario_path)?; // [sheet-ratsnest hook]

    let multi = boards.len() > 1;
    if multi {
        std::fs::create_dir_all(&out).map_err(|e| format!("create {}: {e}", out.display()))?;
    } else if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
        }
    }

    for board_path in &boards {
        let png = render_board(board_path, &scenario, size)?;
        let out_path = if multi {
            let stem = board_path
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or("bad board filename")?;
            out.join(format!("{stem}.png"))
        } else {
            out.clone()
        };
        std::fs::write(&out_path, png).map_err(|e| format!("write {}: {e}", out_path.display()))?;
        println!("{}", out_path.display());
    }

    Ok(())
}

// ---------------------------------------------------------------------
// Scenario state (config-template + deltas, exactly like capture.py)
// ---------------------------------------------------------------------

struct Scenario {
    /// merged pcbnew.json
    pcbnew: Value,
    /// merged prl document
    prl: Value,
    /// scenario "pro" delta — deep-merged into the board's .kicad_pro
    /// (capture.py build_project does the same to the temp project; this is
    /// where 9.0.2 stores net colors: net_settings.net_colors,
    /// net_settings.classes[].pcb_color, netclass_patterns).
    pro: Option<Value>,
    /// AA mode for the raster backend (cairo_antialiasing_mode).
    aa_mode: GalAntialiasingMode,
    /// resolved color theme
    theme: ColorSettings,
    /// `window.cursor.always_show_cursor` → `GAL_DISPLAY_OPTIONS::m_forceDisplayCursor`
    /// (9.0.2 app_settings.cpp:485). Idle canvas → `m_isCursorEnabled` stays
    /// false, so `getCursorColor` dims the crosshair to 0.5 alpha.
    cursor_force: bool,
    /// `window.cursor.fullscreen_cursor` → 9.0.2 blitCursor's 8000px cross
    /// (`m_fullscreenCursor`); false → the 80px small cross.
    cursor_fullscreen: bool,
    /// Scenario `mouse_end` (absolute screen px inside the canvas). The
    /// crosshair draws at the grid-snapped world position of this pixel.
    mouse_end: Option<(i32, i32)>,
    /// Rig crop origin (`rig-config.json` `crop` [x,y,w,h]) — converts
    /// `mouse_end` from absolute screen px to canvas-client px.
    crop_origin: (i32, i32),
}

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

fn load_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

impl Scenario {
    fn load(rig: &Path, scenario_path: &Path) -> Result<Scenario, String> {
        let scenario = load_json(scenario_path)?;

        // pcbnew.json = template + delta
        let mut pcbnew = load_json(&rig.join("config-template/9.0/pcbnew.json"))?;
        if let Some(delta) = scenario.get("pcbnew") {
            deep_merge(&mut pcbnew, delta);
        }

        // kicad_common.json = template + delta (only the AA mode is read)
        let mut common = load_json(&rig.join("config-template/9.0/kicad_common.json"))?;
        if let Some(delta) = scenario.get("kicad_common") {
            deep_merge(&mut common, delta);
        }

        let aa_mode = match common
            .pointer("/graphics/cairo_antialiasing_mode")
            .and_then(Value::as_i64)
            .unwrap_or(0)
        {
            0 => GalAntialiasingMode::None,
            1 => GalAntialiasingMode::Fast,
            _ => GalAntialiasingMode::HighQuality,
        };

        // prl = prl-template + prl delta + visible_items add/remove
        let mut prl = load_json(&rig.join("config-template/prl-template.json"))?;
        if let Some(delta) = scenario.get("prl") {
            deep_merge(&mut prl, delta);
        }

        if let Some(items) = prl
            .pointer_mut("/board/visible_items")
            .and_then(Value::as_array_mut)
        {
            let removes: Vec<String> = scenario
                .get("visible_items_remove")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();

            items.retain(|v| v.as_str().map(|s| !removes.contains(&s.to_owned())).unwrap_or(true));

            if let Some(adds) = scenario.get("visible_items_add").and_then(Value::as_array) {
                for a in adds {
                    if !items.contains(a) {
                        items.push(a.clone());
                    }
                }
            }
        }

        // Theme: scenario override, else the template's appearance.color_theme.
        let theme_name = scenario
            .pointer("/theme/file")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| {
                pcbnew
                    .pointer("/appearance/color_theme")
                    .and_then(Value::as_str)
                    .unwrap_or("_builtin_default")
                    .to_owned()
            });

        let theme = resolve_theme(rig, &theme_name)?;

        let cursor_force = pcbnew
            .pointer("/window/cursor/always_show_cursor")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let cursor_fullscreen = pcbnew
            .pointer("/window/cursor/fullscreen_cursor")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mouse_end = scenario
            .get("mouse_end")
            .and_then(Value::as_array)
            .and_then(|a| {
                let x = a.first()?.as_i64()?;
                let y = a.get(1)?.as_i64()?;
                Some((x as i32, y as i32))
            });

        // rig-config.json crop origin (defaults to the calibrated rect).
        let crop_origin = load_json(&rig.join("rig-config.json"))
            .ok()
            .and_then(|d| {
                let a = d.get("crop")?.as_array()?;
                Some((a.first()?.as_i64()? as i32, a.get(1)?.as_i64()? as i32))
            })
            .unwrap_or((35, 98));

        Ok(Scenario {
            pcbnew,
            prl,
            pro: scenario.get("pro").cloned(),
            aa_mode,
            theme,
            cursor_force,
            cursor_fullscreen,
            mouse_end,
            crop_origin,
        })
    }

    fn display_config(&self) -> PcbDisplayConfig {
        let p = |ptr: &str| self.pcbnew.pointer(ptr);
        let prl = |ptr: &str| self.prl.pointer(ptr);

        let mut cfg = PcbDisplayConfig::default();

        // PCBNEW_SETTINGS::m_Display (pcb_display)
        if let Some(v) = p("/pcb_display/net_names_mode").and_then(Value::as_i64) {
            cfg.net_names_mode = v as i32;
        }
        if let Some(v) = p("/pcb_display/track_fill").and_then(Value::as_bool) {
            cfg.track_fill = v;
        }
        if let Some(v) = p("/pcb_display/via_fill").and_then(Value::as_bool) {
            cfg.via_fill = v;
        }
        if let Some(v) = p("/pcb_display/track_clearance_mode").and_then(Value::as_i64) {
            cfg.track_clearance_mode = v as i32;
        }
        if let Some(v) = p("/pcb_display/pad_clearance").and_then(Value::as_bool) {
            cfg.pad_clearance = v;
        }
        if let Some(v) = p("/pcb_display/pad_fill").and_then(Value::as_bool) {
            cfg.pad_fill = v;
        }
        if let Some(v) = p("/pcb_display/graphics_fill").and_then(Value::as_bool) {
            cfg.graphics_fill = v;
        }
        if let Some(v) = p("/pcb_display/text_fill").and_then(Value::as_bool) {
            cfg.text_fill = v;
        }
        if let Some(v) = p("/pcb_display/pad_numbers").and_then(Value::as_bool) {
            cfg.pad_numbers = v;
        }

        // PCB_DISPLAY_OPTIONS from the prl.
        if let Some(v) = prl("/board/zone_display_mode").and_then(Value::as_i64) {
            cfg.zone_display_mode = ZoneDisplayMode::from_prl(v);
        }
        if let Some(v) = prl("/board/high_contrast_mode").and_then(Value::as_i64) {
            cfg.contrast_mode_display = HighContrastMode::from_prl(v);
        }
        if let Some(v) = prl("/board/net_color_mode").and_then(Value::as_i64) {
            cfg.net_color_mode = NetColorMode::from_prl(v);
        }

        let opacity = |name: &str, slot: &mut f64| {
            if let Some(v) = self
                .prl
                .pointer(&format!("/board/opacity/{name}"))
                .and_then(Value::as_f64)
            {
                *slot = v;
            }
        };
        opacity("tracks", &mut cfg.track_opacity);
        opacity("vias", &mut cfg.via_opacity);
        opacity("pads", &mut cfg.pad_opacity);
        opacity("zones", &mut cfg.zone_opacity);
        opacity("images", &mut cfg.image_opacity);
        opacity("shapes", &mut cfg.filled_shape_opacity);

        cfg
    }

    fn visible_layers(&self) -> Lset {
        let mut set = Lset::new();
        let hex = self
            .prl
            .pointer("/board/visible_layers")
            .and_then(Value::as_str)
            .unwrap_or("ffffffff_ffffffff_ffffffff_ffffffff");
        set.parse_hex(hex);
        set
    }

    fn visible_elements(&self) -> BTreeSet<i32> {
        let items: Vec<String> = self
            .prl
            .pointer("/board/visible_items")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();

        let mut set = draw_panel::visible_elements_from_prl(&items);

        // PCB_EDIT_FRAME::onBoardLoaded:
        // SetElementVisibility( LAYER_RATSNEST, m_Display.m_ShowGlobalRatsnest )
        let show_ratsnest = self
            .pcbnew
            .pointer("/pcb_display/ratsnest_global")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        if show_ratsnest {
            set.insert(LAYER_RATSNEST);
        } else {
            set.remove(&LAYER_RATSNEST);
        }

        set
    }

    fn active_layer(&self) -> i32 {
        self.prl
            .pointer("/board/active_layer")
            .and_then(Value::as_i64)
            .unwrap_or(0) as i32
    }

    /// `m_Window.grid` → GAL grid state: (size nm, show, style, line width,
    /// min spacing, axes enabled).
    fn grid(&self) -> Result<(Vector2D, bool, GridStyle, f64, f64, bool), String> {
        let g = self
            .pcbnew
            .pointer("/window/grid")
            .ok_or("pcbnew.json: missing window.grid")?;

        let show = g.get("show").and_then(Value::as_bool).unwrap_or(true);
        let style = match g.get("style").and_then(Value::as_i64).unwrap_or(0) {
            1 => GridStyle::Lines,
            2 => GridStyle::SmallCross,
            _ => GridStyle::Dots,
        };
        let line_width = g.get("line_width").and_then(Value::as_f64).unwrap_or(1.0);
        let min_spacing = g.get("min_spacing").and_then(Value::as_f64).unwrap_or(10.0);
        let axes = g.get("axes_enabled").and_then(Value::as_bool).unwrap_or(false);

        let idx = g.get("last_size").and_then(Value::as_i64).unwrap_or(15) as usize;
        let sizes = g
            .get("sizes")
            .and_then(Value::as_array)
            .ok_or("pcbnew.json: window.grid.sizes missing")?;
        let entry = sizes.get(idx).ok_or("window.grid.last_size out of range")?;
        let gx = grid_size_to_iu(entry.get("x").and_then(Value::as_str).unwrap_or("0.5 mm"))?;
        let gy = grid_size_to_iu(entry.get("y").and_then(Value::as_str).unwrap_or("0.5 mm"))?;

        Ok((Vector2D::new(gx, gy), show, style, line_width, min_spacing, axes))
    }

    fn graphics_factor(&self, key: &str, default: f32) -> f32 {
        self.pcbnew
            .pointer(&format!("/graphics/{key}"))
            .and_then(Value::as_f64)
            .map(|v| v as f32)
            .unwrap_or(default)
    }
}

/// `GRID::ToDouble` for the config strings ("0.5 mm", "25 mil", ...): value
/// in IU (nm).
fn grid_size_to_iu(text: &str) -> Result<f64, String> {
    let t = text.trim();
    let (num, unit) = match t.find(|c: char| c.is_alphabetic()) {
        Some(pos) => (t[..pos].trim(), t[pos..].trim()),
        None => (t, "mm"),
    };
    let v: f64 = num
        .parse()
        .map_err(|_| format!("bad grid size string '{text}'"))?;
    let iu_per = match unit {
        "mm" => 1e6,
        "mil" | "mils" => 25400.0,
        "in" | "inch" => 25400000.0,
        "um" => 1e3,
        other => return Err(format!("unknown grid unit '{other}' in '{text}'")),
    };
    Ok(v * iu_per)
}

fn resolve_theme(rig: &Path, name: &str) -> Result<ColorSettings, String> {
    // capture.py: the theme "file" is a rig-relative path; builtins are
    // selected by stem.
    let stem = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name)
        .to_owned();

    let builtins = create_builtin_color_settings();

    if stem.starts_with("_builtin") {
        for theme in builtins {
            if theme.settings.filename() == stem {
                return Ok(theme);
            }
        }
        return Err(format!("unknown builtin theme '{stem}'"));
    }

    let path = rig.join(name);
    let mut theme = ColorSettings::new(&stem);
    theme
        .load_from_file(&path)
        .map_err(|e| format!("theme {}: {e}", path.display()))?;
    Ok(theme)
}

// ---------------------------------------------------------------------
// The render itself
// ---------------------------------------------------------------------

fn render_board(board_path: &Path, scenario: &Scenario, size: (u32, u32)) -> Result<Vec<u8>, String> {
    let data =
        std::fs::read(board_path).map_err(|e| format!("{}: {e}", board_path.display()))?;
    let board = kicad_pcb::load_board_bytes(&data, &board_path.display().to_string())
        .map_err(|e| format!("{}: {e}", board_path.display()))?;

    // The rig copies the board's .kicad_pro next to it; the project file
    // carries the netclass clearances GetOwnClearance resolves and the
    // net_settings net/netclass colors. A scenario "pro" delta is merged on
    // top exactly like capture.py's build_project (created minimal if the
    // board ships no project file).
    let project_json = {
        let pro = board_path.with_extension("kicad_pro");
        let mut doc = if pro.exists() {
            Some(load_json(&pro)?)
        } else {
            None
        };

        if let Some(delta) = &scenario.pro {
            let mut base = doc.take().unwrap_or_else(|| serde_json::json!({
                "meta": { "version": 3 }
            }));
            deep_merge(&mut base, delta);
            doc = Some(base);
        }

        doc
    };

    let ctx = BoardCtx::new(
        board,
        scenario.visible_layers(),
        scenario.visible_elements(),
        project_json.as_ref(),
    );

    // PAD::ViewBBox reads PCBNEW_SETTINGS::m_Display.m_PadClearance
    // (pad.cpp:2482) — plumb the pcbnew.json value into the bbox context.
    ctx.pad_clearance_display
        .set(scenario.display_config().pad_clearance);

    // --- GAL (the Cairo-semantics raster backend) ---
    let (grid_size, grid_show, grid_style, grid_width, grid_spacing, axes_enabled) =
        scenario.grid()?;

    let options = GalDisplayOptions {
        antialiasing_mode: scenario.aa_mode,
        grid_style,
        grid_line_width: grid_width,
        grid_min_spacing: grid_spacing,
        axes_enabled,
        // window.cursor.* → GAL_DISPLAY_OPTIONS (9.0.2). fullscreen_cursor
        // maps to the FullscreenCross geometry (a centered cross with arms
        // >> the screen, identical within the crop to 9.0.2's 8000px cross).
        force_display_cursor: scenario.cursor_force,
        cross_hair_mode: if scenario.cursor_fullscreen {
            kicad_gal::gal_display_options::CrossHairMode::FullscreenCross
        } else {
            kicad_gal::gal_display_options::CrossHairMode::SmallCross
        },
        ..GalDisplayOptions::default()
    };

    // EDA_DRAW_PANEL_GAL::onSize: the GAL surface is the client size plus
    // one ("(+1, +1) prevents an ugly black line on right and bottom") —
    // pcbnew renders at (client+1) and the widget shows the client-size
    // crop. The zoom-fit math below uses the *client* size.
    let mut raster = RasterGal::new(size.0 + 1, size.1 + 1, &options)
        .map_err(|e| format!("create {}x{} surface: {e}", size.0 + 1, size.1 + 1))?;

    // Pixel-convention tuning (kicad-gal PixelConventions): cairo's roundp
    // snaps hairline/odd geometry to exact pixel centers, which makes every
    // axis-aligned fill edge an exact rasterization tie. pixman resolves
    // ties top/left-inclusive; tiny-skia the other way. A -0.001 px bias
    // (f32-safe) resolves the ties the way pixman does; real geometry is
    // never legitimately within 1e-3 px of a boundary at canvas scale.
    // Exact cairo roundp: the mono scan converter (24.8 fixed, cairo tie
    // rules) needs the true 0.5 anchor; the earlier 0.499 nudge was a
    // work-around for tiny-skia's f32 tie-breaking and mis-rounds
    // exact-half device coordinates by a full pixel.
    raster.conventions.odd_width_center_offset = 0.5;

    raster.state_mut().grid_visibility = grid_show;
    raster.state_mut().set_grid_size(grid_size);
    raster
        .state_mut()
        .set_grid_origin(Vector2D::new(
            f64::from(ctx.board.design_settings.grid_origin.x),
            f64::from(ctx.board.design_settings.grid_origin.y),
        ));
    raster.set_cursor_enabled(false);

    // --- Painter ---
    let mut painter = PcbPainter::new();
    painter.display = scenario.display_config();
    painter.settings.load_display_options(&painter.display.clone());
    painter.settings.load_colors(&scenario.theme);
    painter
        .settings
        .base
        .set_highlight_factor(scenario.graphics_factor("highlight_factor", 0.5));
    painter
        .settings
        .base
        .set_select_factor(scenario.graphics_factor("select_factor", 0.75));
    painter.settings.base.set_default_font("");

    let active_layer = scenario.active_layer();
    painter.settings.base.set_active_layer(active_layer);

    // PCB_DRAW_PANEL_GAL::SetHighContrastLayer( active ): populate the
    // high-contrast layer set. The C++ calls this on every active-layer
    // change and GetColor/ViewGetLOD gate their use of it on
    // GetHighContrast(); gating the population itself on HC-mode keeps every
    // non-HC scenario (the whole M1 keystone) bit-identical.
    if painter.settings.contrast_mode_display
        != kicad_pcb_painter::display_options::HighContrastMode::Normal
    {
        draw_panel::set_high_contrast_layer(&mut painter.settings.base, active_layer);
    }

    // PCB_EDIT_FRAME::LoadProjectSettings: the net color map + the
    // netclass PCB-color fallback (net_settings from the .kicad_pro).
    kicad_pcb_painter::net_colors::load_project_net_colors(
        &mut painter.settings,
        &ctx.board,
        project_json.as_ref(),
    );

    let background = painter.settings.background_color();
    if std::env::var("PCBUI_DEBUG").is_ok() {
        eprintln!(
            "debug: theme={} bg=({:.3},{:.3},{:.3},{:.3}) active={active_layer}",
            scenario.theme.name(),
            background.r,
            background.g,
            background.b,
            background.a
        );
    }
    let grid_color = scenario.theme.get_color(LAYER_GRID);
    let axes_color = scenario.theme.get_color(LAYER_GRID_AXES);
    let cursor_color = scenario.theme.get_color(LAYER_CURSOR);

    raster.state_mut().grid_color = grid_color;
    raster.state_mut().axes_color = axes_color;
    raster.set_cursor_color(cursor_color);

    let gal = Rc::new(RefCell::new(raster));
    let painter = Rc::new(RefCell::new(painter));

    // --- View (PCB_VIEW ctor + PCB_DRAW_PANEL_GAL ctor) ---
    let mut view = View::new();
    view.set_gal(gal.clone());
    view.set_painter(painter.clone());

    // PCB_VIEW ctor: max-int boundary.
    let pos = f64::from(i32::MIN);
    let view_size = f64::from(i32::MAX) - f64::from(i32::MIN);
    view.set_boundary(kicad_math::Box2D::new(
        Vector2D::new(pos, pos),
        Vector2D::new(view_size, view_size),
    ));

    // SetScaleLimits( ZOOM_MAX_LIMIT_PCBNEW, ZOOM_MIN_LIMIT_PCBNEW )
    view.set_scale_limits(50000.0, 0.1);

    draw_panel::set_default_layer_order(&mut view);
    draw_panel::set_default_layer_deps(&mut view);

    // DisplayBoard + SyncLayersVisibility.
    draw_panel::display_board(&mut view, &ctx);
    draw_panel::sync_layers_visibility(&mut view, &ctx);

    // PCB_CONTROL::Reset (pcb_control.cpp:103, 9.0.2): the grid-origin
    // marker (default-constructed ORIGIN_VIEWITEM → CIRCLE_X, size 16)
    // colored PCB_EDIT_FRAME::GetGridColor() = theme LAYER_GRID. Added
    // before the place-origin twin because PCB_CONTROL registers before
    // BOARD_EDITOR_CONTROL (pcb_edit_frame.cpp:746-747).
    view.add(std::rc::Rc::new(GridOriginItem {
        pos: kicad_math::Vector2D::new(
            f64::from(ctx.board.design_settings.grid_origin.x),
            f64::from(ctx.board.design_settings.grid_origin.y),
        ),
        color: grid_color,
    }));

    // BOARD_EDITOR_CONTROL::Reset: the drill/place-origin marker
    // (ORIGIN_VIEWITEM, CIRCLE_CROSS, red 0.8) at the aux origin.
    view.add(std::rc::Rc::new(PlaceOriginItem {
        pos: kicad_math::Vector2D::new(
            f64::from(ctx.board.design_settings.aux_origin.x),
            f64::from(ctx.board.design_settings.aux_origin.y),
        ),
    }));

    crate::render_sheet_ratsnest::add_sheet_and_ratsnest(&mut view, &ctx, &painter, board_path, project_json.as_ref()); // [sheet-ratsnest hook]

    // SetHighContrastLayer( active ) → SetTopLayer( active ) (the
    // high-contrast layer set only matters when HC mode is on).
    draw_panel::set_top_layer(&mut view, active_layer);

    // PCB_EDIT_FRAME::SetActiveLayer: show the clearance layer for the
    // active copper layer.
    if kicad_pcb_painter::gal_layers::is_copper_layer(active_layer) {
        view.set_layer_visible(
            kicad_pcb_painter::gal_layers::clearance_layer_for(active_layer),
            true,
        );
    }

    view.update_all_layers_color();

    // --- Zoom to fit (the on-open "Zoom Auto") ---
    // COMMON_TOOLS::doZoomFit uses canvas->GetClientSize(); the GAL surface
    // is one pixel larger (see above), so the fit runs against the client
    // size and the surface is restored afterwards.
    let document_extents = board_document_extents(&ctx);
    let default_view_bbox = Box2I::default(); // drawing sheet hidden in M1

    gal.borrow_mut()
        .set_screen_size(Vector2I::new(size.0 as i32, size.1 as i32));
    zoom_fit_screen(&mut view, &document_extents, &default_view_bbox);

    if std::env::var("PCBUI_DEBUG").is_ok() {
        eprintln!(
            "debug: extents=({},{})-({},{}) scale={} center=({},{})",
            document_extents.get_left(),
            document_extents.get_top(),
            document_extents.get_right(),
            document_extents.get_bottom(),
            view.get_scale(),
            view.get_center().x,
            view.get_center().y
        );
    }
    gal.borrow_mut()
        .set_screen_size(Vector2I::new(size.0 as i32 + 1, size.1 as i32 + 1));

    crate::render_sheet_ratsnest::apply_hotkey_zoom_steps(&mut view, &ctx, size); // [sheet-ratsnest hook]

    // Crosshair position (EDA_DRAW_PANEL_GAL::DoRePaint:
    // m_gal->DrawCursor( m_viewControls->GetCursorPosition() )). The rig
    // parks the pointer at `mouse_end` (absolute screen px); the canvas
    // client pixel is that minus the crop origin. GetCursorPosition returns
    // the grid-snapped world position (GetRawCursorPosition → GAL::GetGridPoint
    // when snapping is ALWAYS), evaluated against the final post-fit matrix.
    let cursor_world = scenario.mouse_end.map(|(mx, my)| {
        let client = Vector2D::new(
            f64::from(mx - scenario.crop_origin.0),
            f64::from(my - scenario.crop_origin.1),
        );
        let world = view.to_world(client, true);
        gal.borrow().state().get_grid_point(world)
    });

    // --- One frame (EDA_DRAW_PANEL_GAL::DoRePaint, Cairo branch) ---
    view.update_items();

    {
        // DoRePaint sets the clear/grid/cursor colors every frame; the
        // capture rig waits for a settled (steady-state) frame, so the
        // colors are in place *before* BeginDrawing's resetContext clear.
        let mut g = gal.borrow_mut();
        g.set_clear_color(background);
        g.state_mut().grid_color = grid_color;
        g.set_cursor_color(cursor_color);
        g.begin_drawing();
    }

    if view.is_dirty() {
        if view.is_target_dirty(RenderTarget::Noncached) {
            gal.borrow_mut().clear_screen();
        }

        view.clear_targets();

        // Grid is redrawn only when the NONCACHED target is.
        if view.is_target_dirty(RenderTarget::Noncached) {
            gal.borrow_mut().draw_grid();
        }

        view.redraw();
    }

    {
        let mut g = gal.borrow_mut();
        g.draw_cursor(cursor_world.unwrap_or_else(|| Vector2D::new(0.0, 0.0)));
        g.end_drawing();
    }

    // Crop the client-size viewport out of the (client+1)-sized surface.
    let gal = gal.borrow();
    let pixmap = gal.screen_pixmap();
    let rect = tiny_skia::IntRect::from_xywh(0, 0, size.0, size.1)
        .ok_or("bad crop rect")?;
    let cropped = pixmap.clone_rect(rect).ok_or("crop failed")?;
    cropped.encode_png().map_err(|e| format!("png: {e}"))
}

/// `PCB_BASE_FRAME::GetDocumentExtents( false )` + the page fallback
/// (`GetBoardBoundingBox`, pcb_base_frame.cpp:600).
fn board_document_extents(ctx: &BoardCtx) -> Box2I {
    let bbox = kicad_pcb_painter::bbox::document_extents(ctx);

    if bbox.get_width() == 0 && bbox.get_height() == 0 {
        // Page fallback. PCB_EDIT_FRAME hardcodes
        // m_showBorderAndTitleBlock = true (pcb_edit_frame.cpp:215), so the
        // board editor always anchors the fallback at the page origin; the
        // centered variant is footprint-editor-only.
        const IU_PER_MILS: f64 = 25400.0;
        let page = &ctx.board.page_settings;
        let w = page.get_width_iu(IU_PER_MILS);
        let h = page.get_height_iu(IU_PER_MILS);

        return Box2I::from_pos_size(Vector2I::new(0, 0), Vector2I::new(w, h));
    }

    bbox
}


/// `KIGFX::ORIGIN_VIEWITEM` (common/origin_viewitem.cpp), CIRCLE_X style
/// (the default-ctor style) — the grid-origin marker `PCB_CONTROL::Reset`
/// puts on `LAYER_GP_OVERLAY`, colored with the theme's grid color.
struct GridOriginItem {
    pos: kicad_math::Vector2D,
    color: kicad_settings::color4d::Color4d,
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
        // m_drawAtZero = false: nothing to draw when parked at (0,0).
        if self.pos.x == 0.0 && self.pos.y == 0.0 {
            return;
        }

        let mut scaled = view.to_world(kicad_math::Vector2D::new(16.0, 16.0), false);

        let gal_rc = view.gal_rc();
        let mut gal = gal_rc.borrow_mut();

        gal.set_is_stroke(true);
        gal.set_is_fill(false);
        gal.set_line_width(1.0);
        gal.set_stroke_color(self.color);

        // CIRCLE_X: circle + the two diagonals (origin_viewitem.cpp:86-99).
        gal.draw_circle(self.pos, scaled.x.abs());
        gal.draw_line(self.pos - scaled, self.pos + scaled);
        scaled.y = -scaled.y;
        gal.draw_line(self.pos - scaled, self.pos + scaled);
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// `KIGFX::ORIGIN_VIEWITEM` (common/origin_viewitem.cpp), CIRCLE_CROSS
/// style — the drill/place origin marker `BOARD_EDITOR_CONTROL` puts on
/// `LAYER_GP_OVERLAY`.
struct PlaceOriginItem {
    pos: kicad_math::Vector2D,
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
        // Nothing to do if the target is at (0,0) (m_drawAtZero = false).
        if self.pos.x == 0.0 && self.pos.y == 0.0 {
            return;
        }

        let scaled = view.to_world(kicad_math::Vector2D::new(16.0, 16.0), false);

        let gal_rc = view.gal_rc();
        let mut gal = gal_rc.borrow_mut();

        gal.set_is_stroke(true);
        gal.set_is_fill(false);
        gal.set_line_width(1.0);
        gal.set_stroke_color(kicad_settings::color4d::Color4d::new(0.8, 0.0, 0.0, 1.0));

        gal.draw_circle(self.pos, scaled.x.abs());
        gal.draw_line(
            self.pos - kicad_math::Vector2D::new(scaled.x, 0.0),
            self.pos + kicad_math::Vector2D::new(scaled.x, 0.0),
        );
        gal.draw_line(
            self.pos - kicad_math::Vector2D::new(0.0, scaled.y),
            self.pos + kicad_math::Vector2D::new(0.0, scaled.y),
        );
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
