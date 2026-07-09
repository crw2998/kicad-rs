//! Scenario resolution — a faithful port of `tools/pcbui/src/render.rs`'s
//! `Scenario` (config-template + deltas), adapted to take the rig files as
//! **text** rather than reading them from `std::fs` (wasm has no filesystem).
//!
//! This is the load-bearing half of the M3 byte-identity guarantee: the
//! browser fetches the exact same rig files (`config-template/9.0/pcbnew.json`,
//! `prl-template.json`, `rig-config.json`, the scenario JSON, the theme JSON,
//! the board's `.kicad_pro`) and hands their raw text to this module, which
//! runs the *same Rust resolution logic* as `pcbui render`. Same code + same
//! inputs → the same resolved [`Resolved`] state, hence the same pixels.
//!
//! Any change here must be mirrored against `render.rs::Scenario` — the two are
//! deliberately line-for-line so the wasm render cannot silently drift from the
//! native ground truth.

use serde_json::Value;

use kicad_gal::{GalAntialiasingMode, GridStyle};
use kicad_math::Vector2D;
use kicad_pcb_painter::display_options::{
    HighContrastMode, NetColorMode, PcbDisplayConfig, ZoneDisplayMode,
};
use kicad_pcb_painter::gal_layers::LAYER_RATSNEST;
use kicad_pcb_painter::draw_panel;
use kicad_settings::color_settings::{create_builtin_color_settings, ColorSettings};
use kicad_pcb::lset::Lset;

use crate::error::{ApiError, ApiResult};

/// The raw rig files a scenario render needs, as text. Mirrors what
/// `pcbui render` reads off disk; the browser fetches these over HTTP and the
/// harness/node driver reads them off the filesystem.
#[derive(Debug, Clone, Default)]
pub struct ScenarioInputs {
    /// `config-template/9.0/pcbnew.json`
    pub pcbnew_template: String,
    /// `config-template/9.0/kicad_common.json`
    pub kicad_common_template: String,
    /// `config-template/prl-template.json`
    pub prl_template: String,
    /// `rig-config.json` (only the crop origin is read).
    pub rig_config: String,
    /// `scenarios/<family>/<name>.json`
    pub scenario: String,
    /// The theme JSON for a non-builtin theme; `None` selects a builtin by
    /// stem (`_builtin_default` / `_builtin_classic`).
    pub theme_json: Option<String>,
    /// The board's `.kicad_pro`, if it ships one (net colors + clearances).
    pub project_json: Option<String>,
}

/// Fully-resolved scenario state — everything `render_board` derives from the
/// merged config before it touches the render pipeline.
pub struct Resolved {
    pub visible_layers: Lset,
    pub visible_elements: std::collections::BTreeSet<i32>,
    pub active_layer: i32,
    pub theme: ColorSettings,
    pub display: PcbDisplayConfig,
    pub aa_mode: GalAntialiasingMode,
    /// (size nm, show, style, line width, min spacing, axes enabled)
    pub grid: (Vector2D, bool, GridStyle, f64, f64, bool),
    pub cursor_force: bool,
    pub cursor_fullscreen: bool,
    pub mouse_end: Option<(i32, i32)>,
    pub crop_origin: (i32, i32),
    pub highlight_factor: f32,
    pub select_factor: f32,
    pub pad_clearance_display: bool,
    /// The board's project JSON (with the scenario `pro` delta merged), for
    /// net/netclass color resolution + clearances. `None` if no project.
    pub project_json: Option<Value>,
}

fn parse_json(text: &str, what: &str) -> ApiResult<Value> {
    serde_json::from_str(text).map_err(|e| ApiError::parse(format!("{what}: {e}")))
}

/// `render.rs::deep_merge` (verbatim).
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

impl Resolved {
    /// Port of `Scenario::load` + the per-field accessors of `render.rs`, plus
    /// the `render_board` project-json merge. Produces the resolved state a
    /// [`super::Scene`] is built from.
    pub fn from_inputs(inputs: &ScenarioInputs) -> ApiResult<Resolved> {
        let scenario = parse_json(&inputs.scenario, "scenario")?;

        // pcbnew.json = template + delta
        let mut pcbnew = parse_json(&inputs.pcbnew_template, "pcbnew template")?;
        if let Some(delta) = scenario.get("pcbnew") {
            deep_merge(&mut pcbnew, delta);
        }

        // kicad_common.json = template + delta (only the AA mode is read)
        let mut common = parse_json(&inputs.kicad_common_template, "kicad_common template")?;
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
        let mut prl = parse_json(&inputs.prl_template, "prl template")?;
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
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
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

        let theme = resolve_theme(&theme_name, inputs.theme_json.as_deref())?;

        let cursor_force = pcbnew
            .pointer("/window/cursor/always_show_cursor")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let cursor_fullscreen = pcbnew
            .pointer("/window/cursor/fullscreen_cursor")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mouse_end = scenario.get("mouse_end").and_then(Value::as_array).and_then(|a| {
            let x = a.first()?.as_i64()?;
            let y = a.get(1)?.as_i64()?;
            Some((x as i32, y as i32))
        });

        let crop_origin = parse_json(&inputs.rig_config, "rig config")
            .ok()
            .and_then(|d| {
                let a = d.get("crop")?.as_array()?;
                Some((a.first()?.as_i64()? as i32, a.get(1)?.as_i64()? as i32))
            })
            .unwrap_or((35, 98));

        // render_board project-json merge: board .kicad_pro (if any) + the
        // scenario `pro` delta.
        let project_json = {
            let mut doc = match &inputs.project_json {
                Some(text) => Some(parse_json(text, "project")?),
                None => None,
            };
            if let Some(delta) = scenario.get("pro") {
                let mut base = doc.take().unwrap_or_else(|| serde_json::json!({ "meta": { "version": 3 } }));
                deep_merge(&mut base, delta);
                doc = Some(base);
            }
            doc
        };

        let display = display_config(&pcbnew, &prl);
        let highlight_factor = graphics_factor(&pcbnew, "highlight_factor", 0.5);
        let select_factor = graphics_factor(&pcbnew, "select_factor", 0.75);

        Ok(Resolved {
            visible_layers: visible_layers(&prl),
            visible_elements: visible_elements(&prl, &pcbnew),
            active_layer: active_layer(&prl),
            theme,
            pad_clearance_display: display.pad_clearance,
            display,
            aa_mode,
            grid: grid(&pcbnew)?,
            cursor_force,
            cursor_fullscreen,
            mouse_end,
            crop_origin,
            highlight_factor,
            select_factor,
            project_json,
        })
    }
}

/// `Scenario::display_config` (verbatim pointer logic).
fn display_config(pcbnew: &Value, prl: &Value) -> PcbDisplayConfig {
    let p = |ptr: &str| pcbnew.pointer(ptr);
    let prlp = |ptr: &str| prl.pointer(ptr);

    let mut cfg = PcbDisplayConfig::default();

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

    if let Some(v) = prlp("/board/zone_display_mode").and_then(Value::as_i64) {
        cfg.zone_display_mode = ZoneDisplayMode::from_prl(v);
    }
    if let Some(v) = prlp("/board/high_contrast_mode").and_then(Value::as_i64) {
        cfg.contrast_mode_display = HighContrastMode::from_prl(v);
    }
    if let Some(v) = prlp("/board/net_color_mode").and_then(Value::as_i64) {
        cfg.net_color_mode = NetColorMode::from_prl(v);
    }

    let opacity = |name: &str, slot: &mut f64| {
        if let Some(v) = prl.pointer(&format!("/board/opacity/{name}")).and_then(Value::as_f64) {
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

fn visible_layers(prl: &Value) -> Lset {
    let mut set = Lset::new();
    let hex = prl
        .pointer("/board/visible_layers")
        .and_then(Value::as_str)
        .unwrap_or("ffffffff_ffffffff_ffffffff_ffffffff");
    set.parse_hex(hex);
    set
}

fn visible_elements(prl: &Value, pcbnew: &Value) -> std::collections::BTreeSet<i32> {
    let items: Vec<String> = prl
        .pointer("/board/visible_items")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();

    let mut set = draw_panel::visible_elements_from_prl(&items);

    let show_ratsnest = pcbnew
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

fn active_layer(prl: &Value) -> i32 {
    prl.pointer("/board/active_layer").and_then(Value::as_i64).unwrap_or(0) as i32
}

fn graphics_factor(pcbnew: &Value, key: &str, default: f32) -> f32 {
    pcbnew
        .pointer(&format!("/graphics/{key}"))
        .and_then(Value::as_f64)
        .map(|v| v as f32)
        .unwrap_or(default)
}

/// `Scenario::grid` (verbatim).
fn grid(pcbnew: &Value) -> ApiResult<(Vector2D, bool, GridStyle, f64, f64, bool)> {
    let g = pcbnew
        .pointer("/window/grid")
        .ok_or_else(|| ApiError::parse("pcbnew.json: missing window.grid"))?;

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
        .ok_or_else(|| ApiError::parse("pcbnew.json: window.grid.sizes missing"))?;
    let entry = sizes.get(idx).ok_or_else(|| ApiError::parse("window.grid.last_size out of range"))?;
    let gx = grid_size_to_iu(entry.get("x").and_then(Value::as_str).unwrap_or("0.5 mm"))?;
    let gy = grid_size_to_iu(entry.get("y").and_then(Value::as_str).unwrap_or("0.5 mm"))?;

    Ok((Vector2D::new(gx, gy), show, style, line_width, min_spacing, axes))
}

/// `GRID::ToDouble` (verbatim).
fn grid_size_to_iu(text: &str) -> ApiResult<f64> {
    let t = text.trim();
    let (num, unit) = match t.find(|c: char| c.is_alphabetic()) {
        Some(pos) => (t[..pos].trim(), t[pos..].trim()),
        None => (t, "mm"),
    };
    let v: f64 = num
        .parse()
        .map_err(|_| ApiError::parse(format!("bad grid size string '{text}'")))?;
    let iu_per = match unit {
        "mm" => 1e6,
        "mil" | "mils" => 25400.0,
        "in" | "inch" => 25400000.0,
        "um" => 1e3,
        other => return Err(ApiError::parse(format!("unknown grid unit '{other}' in '{text}'"))),
    };
    Ok(v * iu_per)
}

/// Public wrapper for the interactive theme switcher (viewer `set_theme`).
pub fn resolve_theme_pub(name: &str, theme_json: Option<&str>) -> ApiResult<ColorSettings> {
    resolve_theme(name, theme_json)
}

/// `render.rs::resolve_theme`, but non-builtin themes load from the provided
/// JSON text (wasm has no themes dir).
fn resolve_theme(name: &str, theme_json: Option<&str>) -> ApiResult<ColorSettings> {
    let stem = std::path::Path::new(name)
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
        return Err(ApiError::validation(format!("unknown builtin theme '{stem}'")));
    }

    let text = theme_json
        .ok_or_else(|| ApiError::validation(format!("theme '{stem}' requires theme_json")))?;
    let mut theme = ColorSettings::new(&stem);
    theme
        .load_from_string(text)
        .map_err(|e| ApiError::parse(format!("theme {stem}: {e}")))?;
    Ok(theme)
}

impl Resolved {
    /// App defaults for interactive viewing (no rig scenario): all-layers
    /// visible, active F.Cu, `_builtin_default` theme, AA on (high quality),
    /// KiCad's default display options, no cursor. This is what the browser
    /// viewer app uses when a user just opens a board.
    pub fn defaults() -> Resolved {
        let mut visible_layers = Lset::new();
        visible_layers.parse_hex("ffffffff_ffffffff_ffffffff_ffffffff");

        let theme = create_builtin_color_settings()
            .into_iter()
            .find(|t| t.settings.filename() == "_builtin_default")
            .expect("builtin default theme exists");

        let display = PcbDisplayConfig::default();
        let visible_elements = draw_panel::visible_elements_from_prl(&[]);

        Resolved {
            visible_layers,
            visible_elements,
            active_layer: 0, // F.Cu
            pad_clearance_display: display.pad_clearance,
            display,
            theme,
            aa_mode: GalAntialiasingMode::HighQuality,
            grid: (Vector2D::new(1e6, 1e6), true, GridStyle::Dots, 1.0, 10.0, false),
            cursor_force: false,
            cursor_fullscreen: false,
            mouse_end: None,
            crop_origin: (35, 98),
            highlight_factor: 0.5,
            select_factor: 0.75,
            project_json: None,
        }
    }
}
