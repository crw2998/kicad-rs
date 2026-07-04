//! Port of `common/settings/color_settings.cpp` / `include/settings/color_settings.h`
//! (`COLOR_SETTINGS`, `COLOR_MAP_PARAM`) plus the color-theme discovery slice of
//! `common/settings/settings_manager.cpp` (`loadAllColorSettings` /
//! `registerBuiltinColorSettings` for a user `colors/` directory).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use crate::builtin_color_themes::{
    classic_theme, default_theme, S_COPPER_COLORS, S_USER_COLORS,
};
use crate::color4d::{self, Color4d};
use crate::json_settings::{JsonSettings, LoadResult, SettingsError, SettingsLoc};
use crate::layer_ids::{
    in_cu, is_copper_layer, layer_3d_user, user_layer, LAYER_3D_BACKGROUND_BOTTOM,
    LAYER_3D_BACKGROUND_TOP, LAYER_3D_BOARD, LAYER_3D_COPPER_TOP, LAYER_3D_SILKSCREEN_BOTTOM,
    LAYER_3D_SILKSCREEN_TOP, LAYER_3D_SOLDERMASK_BOTTOM, LAYER_3D_SOLDERMASK_TOP,
    LAYER_3D_SOLDERPASTE, LAYER_ANCHOR, LAYER_AUX_ITEMS, LAYER_BOARD_OUTLINE_AREA,
    LAYER_BRIGHTENED, LAYER_BUS, LAYER_BUS_JUNCTION, LAYER_CONFLICTS_SHADOW, LAYER_CURSOR,
    LAYER_DCODES, LAYER_DEVICE, LAYER_DEVICE_BACKGROUND, LAYER_DNP_MARKER,
    LAYER_DRAG_NET_COLLISION, LAYER_DRAWINGSHEET, LAYER_DRC_ERROR, LAYER_DRC_EXCLUSION,
    LAYER_DRC_HIGHLIGHTED, LAYER_DRC_WARNING, LAYER_ERC_ERR, LAYER_ERC_EXCLUSION, LAYER_ERC_WARN,
    LAYER_EXCLUDED_FROM_SIM, LAYER_FIELDS, LAYER_GERBVIEW_AXES, LAYER_GERBVIEW_BACKGROUND,
    LAYER_GERBVIEW_DRAWINGSHEET, LAYER_GERBVIEW_GRID, LAYER_GERBVIEW_PAGE_LIMITS, LAYER_GLOBLABEL,
    LAYER_GRID, LAYER_GRID_AXES, LAYER_HIDDEN, LAYER_HIERLABEL, LAYER_HOVERED, LAYER_JUNCTION,
    LAYER_LOCKED_ITEM_SHADOW, LAYER_LOCLABEL, LAYER_NEGATIVE_OBJECTS, LAYER_NETCLASS_REFS,
    LAYER_NOCONNECT, LAYER_NON_PLATEDHOLES, LAYER_NOTES, LAYER_NOTES_BACKGROUND,
    LAYER_OP_CURRENTS, LAYER_OP_VOLTAGES, LAYER_PAD_NETNAMES, LAYER_PAD_PLATEDHOLES,
    LAYER_PAGE_LIMITS, LAYER_PCB_BACKGROUND, LAYER_PIN, LAYER_PINNAM, LAYER_PINNUM, LAYER_POINTS,
    LAYER_PRIVATE_NOTES, LAYER_RATSNEST, LAYER_REFERENCEPART, LAYER_RULE_AREAS,
    LAYER_SCHEMATIC_ANCHOR, LAYER_SCHEMATIC_AUX_ITEMS, LAYER_SCHEMATIC_BACKGROUND,
    LAYER_SCHEMATIC_CURSOR, LAYER_SCHEMATIC_DRAWINGSHEET, LAYER_SCHEMATIC_GRID,
    LAYER_SCHEMATIC_GRID_AXES, LAYER_SCHEMATIC_PAGE_LIMITS, LAYER_SELECTION_SHADOWS, LAYER_SHEET,
    LAYER_SHEETFIELDS, LAYER_SHEETFILENAME, LAYER_SHEETLABEL, LAYER_SHEETNAME,
    LAYER_SHEET_BACKGROUND, LAYER_VALUEPART, LAYER_VIA_HOLES, LAYER_VIA_HOLEWALLS,
    LAYER_VIA_NETNAMES, LAYER_WIRE, B_ADHES, B_CRTYD, B_CU, B_FAB, B_MASK, B_PASTE, B_SILKS,
    CMTS_USER, DWGS_USER, ECO1_USER, ECO2_USER, EDGE_CUTS, F_ADHES, F_CRTYD, F_CU, F_FAB, F_MASK,
    F_PASTE, F_SILKS, GERBVIEW_LAYER_ID_START, MARGIN, NETNAMES_LAYER_ID_START,
};
use crate::parameters::{Param, ParamBase, Setting, SettingsValue};

/// `colorsSchemaVersion` — update whenever a migration is required.
pub const COLORS_SCHEMA_VERSION: i32 = 6;

/// `COLOR_SETTINGS::COLOR_BUILTIN_DEFAULT`.
pub const COLOR_BUILTIN_DEFAULT: &str = "_builtin_default";
/// `COLOR_SETTINGS::COLOR_BUILTIN_CLASSIC`.
pub const COLOR_BUILTIN_CLASSIC: &str = "_builtin_classic";

/// Port of `COLOR_MAP_PARAM`: a parameter bound to one key of the shared
/// layer-id → color map.
pub struct ColorMapParam {
    path: String,
    key: i32,
    default: Color4d,
    map: Setting<BTreeMap<i32, Color4d>>,
    read_only: bool,
}

impl ColorMapParam {
    pub fn new(path: &str, key: i32, default: Color4d, map: Setting<BTreeMap<i32, Color4d>>) -> Self {
        ColorMapParam {
            path: path.to_owned(),
            key,
            default,
            map,
            read_only: false,
        }
    }

    pub fn key(&self) -> i32 {
        self.key
    }

    pub fn default_color(&self) -> Color4d {
        self.default
    }
}

impl ParamBase for ColorMapParam {
    fn json_path(&self) -> &str {
        &self.path
    }

    fn load(&self, settings: &JsonSettings, reset_if_missing: bool) {
        if self.read_only {
            return;
        }

        if let Some(color) = settings.get::<Color4d>(&self.path) {
            self.map.update(|m| {
                m.insert(self.key, color);
            });
        } else if reset_if_missing {
            self.map.update(|m| {
                m.insert(self.key, self.default);
            });
        }
    }

    fn store(&self, settings: &mut JsonSettings) {
        // C++ `( *m_map )[ m_key ]` default-constructs (opaque white) when the key
        // is missing, and stores that.
        let color = self.map.with(|m| m.get(&self.key).copied());

        let color = match color {
            Some(c) => c,
            None => {
                let white = Color4d::default();
                self.map.update(|m| {
                    m.insert(self.key, white);
                });
                white
            }
        };

        let _ = settings.set(&self.path, color);
    }

    fn set_default(&self) {
        self.map.update(|m| {
            m.insert(self.key, self.default);
        });
    }

    fn matches_file(&self, settings: &JsonSettings) -> bool {
        if let Some(color) = settings.get::<Color4d>(&self.path) {
            self.map.with(|m| m.get(&self.key) == Some(&color))
        } else {
            // If the JSON doesn't exist, the map shouldn't exist either.
            self.map.with(|m| !m.contains_key(&self.key))
        }
    }
}

/// The full `CLR( x, y )` table from the `COLOR_SETTINGS` constructor, in C++
/// registration order: 47 `schematic.*`, 7 named `gerbview.*` + 64 generated
/// `gerbview.layers.N`, 119 `board.*`, and 9 + 45 `3d_viewer.*` entries.
///
/// NOTE(kicad parity): the C++ gerbview loop runs over all 128 draw layers but
/// skips ids missing from `s_defaultTheme` (only + 0..63 exist), so only 64
/// parameters are registered; we generate exactly those.
pub fn color_map_param_entries() -> Vec<(String, i32)> {
    const SCHEMATIC: &[(&str, i32)] = &[
        ("schematic.anchor", LAYER_SCHEMATIC_ANCHOR),
        ("schematic.aux_items", LAYER_SCHEMATIC_AUX_ITEMS),
        ("schematic.background", LAYER_SCHEMATIC_BACKGROUND),
        ("schematic.hovered", LAYER_HOVERED),
        ("schematic.brightened", LAYER_BRIGHTENED),
        ("schematic.bus", LAYER_BUS),
        ("schematic.bus_junction", LAYER_BUS_JUNCTION),
        ("schematic.component_body", LAYER_DEVICE_BACKGROUND),
        ("schematic.component_outline", LAYER_DEVICE),
        ("schematic.cursor", LAYER_SCHEMATIC_CURSOR),
        ("schematic.dnp_marker", LAYER_DNP_MARKER),
        ("schematic.excluded_from_sim", LAYER_EXCLUDED_FROM_SIM),
        ("schematic.erc_error", LAYER_ERC_ERR),
        ("schematic.erc_warning", LAYER_ERC_WARN),
        ("schematic.erc_exclusion", LAYER_ERC_EXCLUSION),
        ("schematic.fields", LAYER_FIELDS),
        ("schematic.grid", LAYER_SCHEMATIC_GRID),
        ("schematic.grid_axes", LAYER_SCHEMATIC_GRID_AXES),
        ("schematic.hidden", LAYER_HIDDEN),
        ("schematic.junction", LAYER_JUNCTION),
        ("schematic.label_global", LAYER_GLOBLABEL),
        ("schematic.label_hier", LAYER_HIERLABEL),
        ("schematic.label_local", LAYER_LOCLABEL),
        ("schematic.netclass_flag", LAYER_NETCLASS_REFS),
        ("schematic.drag_net_collision", LAYER_DRAG_NET_COLLISION),
        ("schematic.rule_area", LAYER_RULE_AREAS),
        ("schematic.no_connect", LAYER_NOCONNECT),
        ("schematic.note", LAYER_NOTES),
        ("schematic.private_note", LAYER_PRIVATE_NOTES),
        ("schematic.note_background", LAYER_NOTES_BACKGROUND),
        ("schematic.pin", LAYER_PIN),
        ("schematic.pin_name", LAYER_PINNAM),
        ("schematic.pin_number", LAYER_PINNUM),
        ("schematic.reference", LAYER_REFERENCEPART),
        ("schematic.shadow", LAYER_SELECTION_SHADOWS),
        ("schematic.sheet", LAYER_SHEET),
        ("schematic.sheet_background", LAYER_SHEET_BACKGROUND),
        ("schematic.sheet_filename", LAYER_SHEETFILENAME),
        ("schematic.sheet_fields", LAYER_SHEETFIELDS),
        ("schematic.sheet_label", LAYER_SHEETLABEL),
        ("schematic.sheet_name", LAYER_SHEETNAME),
        ("schematic.value", LAYER_VALUEPART),
        ("schematic.wire", LAYER_WIRE),
        ("schematic.worksheet", LAYER_SCHEMATIC_DRAWINGSHEET),
        ("schematic.page_limits", LAYER_SCHEMATIC_PAGE_LIMITS),
        ("schematic.op_voltages", LAYER_OP_VOLTAGES),
        ("schematic.op_currents", LAYER_OP_CURRENTS),
    ];

    const GERBVIEW: &[(&str, i32)] = &[
        ("gerbview.axes", LAYER_GERBVIEW_AXES),
        ("gerbview.background", LAYER_GERBVIEW_BACKGROUND),
        ("gerbview.dcodes", LAYER_DCODES),
        ("gerbview.grid", LAYER_GERBVIEW_GRID),
        ("gerbview.negative_objects", LAYER_NEGATIVE_OBJECTS),
        ("gerbview.worksheet", LAYER_GERBVIEW_DRAWINGSHEET),
        ("gerbview.page_limits", LAYER_GERBVIEW_PAGE_LIMITS),
    ];

    const BOARD: &[(&str, i32)] = &[
        ("board.anchor", LAYER_ANCHOR),
        ("board.locked_shadow", LAYER_LOCKED_ITEM_SHADOW),
        ("board.conflicts_shadow", LAYER_CONFLICTS_SHADOW),
        ("board.aux_items", LAYER_AUX_ITEMS),
        ("board.background", LAYER_PCB_BACKGROUND),
        ("board.cursor", LAYER_CURSOR),
        ("board.drc_error", LAYER_DRC_ERROR),
        ("board.drc_warning", LAYER_DRC_WARNING),
        ("board.drc_exclusion", LAYER_DRC_EXCLUSION),
        ("board.drc_highlighted", LAYER_DRC_HIGHLIGHTED),
        ("board.grid", LAYER_GRID),
        ("board.grid_axes", LAYER_GRID_AXES),
        ("board.pad_plated_hole", LAYER_PAD_PLATEDHOLES),
        ("board.plated_hole", LAYER_NON_PLATEDHOLES),
        ("board.ratsnest", LAYER_RATSNEST),
        ("board.via_hole", LAYER_VIA_HOLES),
        ("board.via_hole_walls", LAYER_VIA_HOLEWALLS),
        ("board.worksheet", LAYER_DRAWINGSHEET),
        ("board.page_limits", LAYER_PAGE_LIMITS),
        ("board.outline_area", LAYER_BOARD_OUTLINE_AREA),
        ("board.track_net_names", NETNAMES_LAYER_ID_START),
        ("board.pad_net_names", LAYER_PAD_NETNAMES),
        ("board.via_net_names", LAYER_VIA_NETNAMES),
        ("board.points", LAYER_POINTS),
    ];

    const BOARD_NON_COPPER: &[(&str, i32)] = &[
        ("board.b_adhes", B_ADHES),
        ("board.f_adhes", F_ADHES),
        ("board.b_paste", B_PASTE),
        ("board.f_paste", F_PASTE),
        ("board.b_silks", B_SILKS),
        ("board.f_silks", F_SILKS),
        ("board.b_mask", B_MASK),
        ("board.f_mask", F_MASK),
        ("board.dwgs_user", DWGS_USER),
        ("board.cmts_user", CMTS_USER),
        ("board.eco1_user", ECO1_USER),
        ("board.eco2_user", ECO2_USER),
        ("board.edge_cuts", EDGE_CUTS),
        ("board.margin", MARGIN),
        ("board.b_crtyd", B_CRTYD),
        ("board.f_crtyd", F_CRTYD),
        ("board.b_fab", B_FAB),
        ("board.f_fab", F_FAB),
    ];

    const VIEWER_3D: &[(&str, i32)] = &[
        ("3d_viewer.background_bottom", LAYER_3D_BACKGROUND_BOTTOM),
        ("3d_viewer.background_top", LAYER_3D_BACKGROUND_TOP),
        ("3d_viewer.board", LAYER_3D_BOARD),
        ("3d_viewer.copper", LAYER_3D_COPPER_TOP),
        ("3d_viewer.silkscreen_bottom", LAYER_3D_SILKSCREEN_BOTTOM),
        ("3d_viewer.silkscreen_top", LAYER_3D_SILKSCREEN_TOP),
        ("3d_viewer.soldermask_bottom", LAYER_3D_SOLDERMASK_BOTTOM),
        ("3d_viewer.soldermask_top", LAYER_3D_SOLDERMASK_TOP),
        ("3d_viewer.solderpaste", LAYER_3D_SOLDERPASTE),
    ];

    let mut entries: Vec<(String, i32)> = Vec::with_capacity(291);

    for (path, key) in SCHEMATIC {
        entries.push(((*path).to_owned(), *key));
    }

    for (path, key) in GERBVIEW {
        entries.push(((*path).to_owned(), *key));
    }

    for i in 0..64 {
        entries.push((format!("gerbview.layers.{i}"), GERBVIEW_LAYER_ID_START + i));
    }

    for (path, key) in BOARD {
        entries.push(((*path).to_owned(), *key));
    }

    entries.push(("board.copper.f".to_owned(), F_CU));

    for n in 1..=30 {
        entries.push((format!("board.copper.in{n}"), in_cu(n)));
    }

    entries.push(("board.copper.b".to_owned(), B_CU));

    for (path, key) in BOARD_NON_COPPER {
        entries.push(((*path).to_owned(), *key));
    }

    for n in 1..=45 {
        entries.push((format!("board.user_{n}"), user_layer(n)));
    }

    for (path, key) in VIEWER_3D {
        entries.push(((*path).to_owned(), *key));
    }

    // 3d_viewer.user_N defaults come from `s_defaultTheme.at( Map3DLayerToPCBLayer(
    // layer ) )`, i.e. the corresponding PCB User_N color; the default lookup in
    // `ColorSettings::new` handles that (the map key stays the 3D layer id).
    for n in 1..=45 {
        entries.push((format!("3d_viewer.user_{n}"), layer_3d_user(n)));
    }

    entries
}

/// `Map3DLayerToPCBLayer` restricted to the user layers, which is the only slice
/// the `COLOR_SETTINGS` constructor uses (`common/layer_id.cpp`).
fn map_3d_user_layer_to_pcb_layer(layer: i32) -> Option<i32> {
    let n = layer - layer_3d_user(1) + 1;

    if (1..=45).contains(&n) {
        Some(user_layer(n))
    } else {
        None
    }
}

/// Port of `COLOR_SETTINGS`.  One instance corresponds to a single color-scheme
/// JSON file (or a built-in theme).
pub struct ColorSettings {
    pub settings: JsonSettings,
    display_name: Setting<String>,
    override_sch_item_colors: Setting<bool>,
    /// `m_colors` — keys are layer ids from `layer_ids.rs`.
    colors: Setting<BTreeMap<i32, Color4d>>,
    /// `m_defaultColors` — lazily filled by [`Self::get_default_color`].
    default_colors: RefCell<BTreeMap<i32, Color4d>>,
    /// Defaults of every registered `ColorMapParam`, keyed by layer id (what the
    /// C++ `GetDefaultColor` finds by scanning `m_params`).
    param_defaults: BTreeMap<i32, Color4d>,
}

impl Default for ColorSettings {
    /// C++ default constructor argument: `COLOR_SETTINGS( "user" )`.
    fn default() -> Self {
        Self::new("user")
    }
}

impl ColorSettings {
    pub fn new(filename: &str) -> Self {
        let mut s = JsonSettings::new(filename, SettingsLoc::Colors, COLORS_SCHEMA_VERSION);

        let display_name = Setting::new("KiCad Default".to_owned());
        s.add_param(Box::new(Param::new(
            "meta.name",
            display_name.clone(),
            "KiCad Default".to_owned(),
        )));

        let override_sch_item_colors = Setting::new(false);
        s.add_param(Box::new(Param::new(
            "schematic.override_item_colors",
            override_sch_item_colors.clone(),
            false,
        )));

        let colors: Setting<BTreeMap<i32, Color4d>> = Setting::default();
        let defaults = default_theme();
        let mut param_defaults = BTreeMap::new();

        for (path, key) in color_map_param_entries() {
            // wxASSERT( s_defaultTheme.count( y ) ) — the table is static data
            // verified by the oracle tests, so a miss is a programming error.
            let default = match map_3d_user_layer_to_pcb_layer(key) {
                Some(pcb_layer) => defaults.get(&pcb_layer),
                None => defaults.get(&key),
            };

            let Some(&default) = default else {
                debug_assert!(false, "missing default color for {path} (layer {key})");
                continue;
            };

            param_defaults.insert(key, default);
            s.add_param(Box::new(ColorMapParam::new(&path, key, default, colors.clone())));
        }

        register_color_migrations(&mut s);

        ColorSettings {
            settings: s,
            display_name,
            override_sch_item_colors,
            colors,
            default_colors: RefCell::new(BTreeMap::new()),
            param_defaults,
        }
    }

    /// `GetName` (the `meta.name` display name).
    pub fn name(&self) -> String {
        self.display_name.get()
    }

    /// `SetName`.
    pub fn set_name(&mut self, name: &str) {
        self.display_name.set(name.to_owned());
    }

    /// `GetOverrideSchItemColors`.
    pub fn override_sch_item_colors(&self) -> bool {
        self.override_sch_item_colors.get()
    }

    /// `SetOverrideSchItemColors`.
    pub fn set_override_sch_item_colors(&mut self, flag: bool) {
        self.override_sch_item_colors.set(flag);
    }

    /// `GetColor`: the loaded color for a layer, or `COLOR4D::UNSPECIFIED` when the
    /// layer has no entry.
    pub fn get_color(&self, layer: i32) -> Color4d {
        self.colors
            .with(|m| m.get(&layer).copied())
            .unwrap_or(color4d::UNSPECIFIED)
    }

    /// `GetDefaultColor`: the theme-independent default for a layer.  Layers
    /// without a registered parameter fall back to the looping
    /// `s_copperColors`/`s_userColors` tables (modulo indexing, exactly as C++:
    /// the `int` layer is converted to an unsigned `size_t` before `%`).
    pub fn get_default_color(&self, layer: i32) -> Color4d {
        let mut cache = self.default_colors.borrow_mut();

        *cache.entry(layer).or_insert_with(|| {
            if let Some(color) = self.param_defaults.get(&layer) {
                *color
            } else if is_copper_layer(layer) {
                S_COPPER_COLORS[(layer as u64 as usize) % S_COPPER_COLORS.len()]
            } else {
                // NOTE(kicad parity): `aLayer % s_userColors.size()` converts a
                // negative layer to a huge unsigned value; `as u64` reproduces it.
                S_USER_COLORS[(layer as u64 % S_USER_COLORS.len() as u64) as usize]
            }
        })
    }

    /// `SetColor`.
    pub fn set_color(&mut self, layer: i32, color: Color4d) {
        self.colors.update(|m| {
            m.insert(layer, color);
        });
    }

    /// All currently loaded colors (read-only view for tests/painters).
    pub fn colors(&self) -> BTreeMap<i32, Color4d> {
        self.colors.get()
    }

    pub fn load_from_string(&mut self, text: &str) -> Result<LoadResult, SettingsError> {
        self.settings.load_from_string(text)
    }

    pub fn load_from_file(&mut self, path: &Path) -> Result<LoadResult, SettingsError> {
        self.settings.load_from_file(path)
    }

    pub fn save_to_string(&mut self, force: bool) -> Option<String> {
        self.settings.save_to_string(force)
    }
}

fn register_color_migrations(s: &mut JsonSettings) {
    // 0 -> 1: footprint-editor colors are split into a separate "<name>_footprints"
    // theme file.
    //
    // NOTE(kicad parity): the split requires a SETTINGS_MANAGER (C++ returns false
    // and aborts the migration chain when run unmanaged).  No stock or shipped
    // theme is at schema 0 (the oracle test asserts every discovered theme file is
    // >= 1), so we port only the "no fpedit section, nothing to do" success path
    // and fail like unmanaged C++ when an fpedit section is actually present.
    s.register_migration(0, 1, Box::new(|internals| !internals.contains_path("fpedit")));

    // 1 -> 2: fix LAYER_VIA_HOLES color — before version 2 the setting had no effect.
    s.register_migration(
        1,
        2,
        Box::new(|internals| {
            let via_hole = Color4d::new(0.5, 0.4, 0.0, 0.8).to_css_string();
            let _ = internals.set_path("board.via_hole", Value::String(via_hole));
            true
        }),
    );

    // 2 -> 3: opacity is not supported in some 3D colors, but some 5.99 builds let
    // you set it; force alpha back to 1.0.
    s.register_migration(
        2,
        3,
        Box::new(|internals| {
            for path in [
                "3d_viewer.background_top",
                "3d_viewer.background_bottom",
                "3d_viewer.copper",
                "3d_viewer.silkscreen_top",
                "3d_viewer.silkscreen_bottom",
                "3d_viewer.solderpaste",
            ] {
                let optval = internals
                    .get_path(path)
                    .and_then(<Color4d as SettingsValue>::from_json);

                if let Some(color) = optval {
                    let opaque = Color4d::new(color.r, color.g, color.b, 1.0);
                    let _ = internals.set_path(path, opaque.to_json());
                }
            }

            true
        }),
    );

    // 3 -> 4: page_limits colors are seeded from the grid colors.
    s.register_migration(
        3,
        4,
        Box::new(|internals| {
            let board_grid = internals
                .get_path("board.grid")
                .and_then(<Color4d as SettingsValue>::from_json);

            if let Some(color) = board_grid {
                let _ = internals.set_path("board.page_limits", color.to_json());
            }

            let sch_grid = internals
                .get_path("schematic.grid")
                .and_then(<Color4d as SettingsValue>::from_json);

            if let Some(color) = sch_grid {
                let _ = internals.set_path("schematic.page_limits", color.to_json());
            }

            true
        }),
    );

    // 4 -> 5: this bump shouldn't have happened; no-op to avoid future issues.
    s.register_migration(4, 5, Box::new(|_| true));

    // 5 -> 6: seed board.drc_highlighted with PUREMAGENTA.
    s.register_migration(
        5,
        6,
        Box::new(|internals| {
            let magenta = crate::builtin_color_themes::PUREMAGENTA;
            let _ = internals.set_path("board.drc_highlighted", magenta.to_json());
            true
        }),
    );
}

/// Port of `COLOR_SETTINGS::CreateBuiltinColorSettings`: the two built-in themes.
/// These are not backed by a file (C++ additionally sets `m_writeFile = false`;
/// our callers simply never save them).
pub fn create_builtin_color_settings() -> Vec<ColorSettings> {
    let mut default_theme_settings = ColorSettings::new(COLOR_BUILTIN_DEFAULT);
    default_theme_settings.set_name("KiCad Default");
    // We can just get the colors out of the param defaults for this one.
    default_theme_settings.settings.load();

    let mut classic = ColorSettings::new(COLOR_BUILTIN_CLASSIC);
    classic.set_name("KiCad Classic");
    classic.settings.clear_params(); // Disable load/store.
    classic.colors.set(classic_theme().clone());

    vec![default_theme_settings, classic]
}

/// Port of the user-directory slice of `SETTINGS_MANAGER::loadAllColorSettings`:
/// register the built-in themes, then scan `dir` for `<name>.json` theme files.
/// The settings key is the file stem; the display name comes from `meta.name`.
///
/// NOTE(kicad parity): the C++ `JSON_DIR_TRAVERSER` recurses into subdirectories
/// but `COLOR_SETTINGS` always loads `<colors dir>/<stem>.json`, so a theme found
/// in a subdirectory registers its stem yet loads from the top-level path (and
/// keeps defaults when that file doesn't exist).  First registration of a stem
/// wins, exactly like `registerColorSettings`.  Directory-walk order is
/// unspecified in wx; we sort for determinism.
pub fn load_color_settings_dir(dir: &Path) -> BTreeMap<String, ColorSettings> {
    let mut out = BTreeMap::new();

    for theme in create_builtin_color_settings() {
        out.insert(theme.settings.filename().to_owned(), theme);
    }

    let mut stems = Vec::new();
    collect_json_stems(dir, &mut stems);
    stems.sort();

    for stem in stems {
        if out.contains_key(&stem) {
            continue;
        }

        let mut theme = ColorSettings::new(&stem);
        let path = dir.join(format!("{stem}.json"));
        // Parse/read failures leave the defaults loaded, as C++ does (it logs and
        // falls back).
        let _ = theme.load_from_file(&path);
        out.insert(stem, theme);
    }

    out
}

fn collect_json_stems(dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();

        if path.is_dir() {
            collect_json_stems(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("json") {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                out.push(stem.to_owned());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin_color_themes::{css, BLUE, RED};
    use crate::layer_ids::{LAYER_SELECT_OVERLAY, LAYER_ZONES};
    use serde_json::json;

    #[test]
    fn key_table_shape() {
        let entries = color_map_param_entries();
        assert_eq!(entries.len(), 291);

        let count = |prefix: &str| entries.iter().filter(|(p, _)| p.starts_with(prefix)).count();
        assert_eq!(count("schematic."), 47);
        assert_eq!(count("gerbview."), 71);
        assert_eq!(count("board."), 119);
        assert_eq!(count("3d_viewer."), 54);

        // No duplicate paths or layer keys.
        let mut paths: Vec<&str> = entries.iter().map(|(p, _)| p.as_str()).collect();
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), 291);

        let mut keys: Vec<i32> = entries.iter().map(|(_, k)| *k).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), 291);
    }

    #[test]
    fn defaults_loaded_when_file_empty() {
        let mut cs = ColorSettings::new("user");
        cs.load_from_string(&json!({ "meta": { "version": COLORS_SCHEMA_VERSION } }).to_string())
            .unwrap();

        assert_eq!(cs.get_color(F_CU), css(200, 52, 52, 1.0));
        assert_eq!(cs.get_color(LAYER_PCB_BACKGROUND), css(0, 16, 35, 1.0));
        assert_eq!(cs.get_color(B_CU), css(77, 127, 196, 1.0));
        assert_eq!(cs.name(), "KiCad Default");
        assert!(!cs.override_sch_item_colors());
    }

    #[test]
    fn file_overrides_and_unknown_layer_is_unspecified() {
        let mut cs = ColorSettings::new("user");
        let doc = json!({
            "meta": { "version": COLORS_SCHEMA_VERSION, "name": "My Theme" },
            "schematic": { "override_item_colors": true },
            "board": { "copper": { "f": "rgb(1, 2, 3)" } }
        });

        cs.load_from_string(&doc.to_string()).unwrap();
        assert_eq!(cs.get_color(F_CU), css(1, 2, 3, 1.0));
        assert_eq!(cs.name(), "My Theme");
        assert!(cs.override_sch_item_colors());

        // LAYER_ZONES has no COLOR_MAP_PARAM: GetColor is UNSPECIFIED.
        assert_eq!(cs.get_color(LAYER_ZONES), color4d::UNSPECIFIED);
    }

    #[test]
    fn get_default_color_modulo_fallbacks() {
        let cs = ColorSettings::new("user");

        // Param-backed layer: the param default.
        assert_eq!(cs.get_default_color(F_CU), css(200, 52, 52, 1.0));

        // Unregistered copper layer (id 64 is even, < 128): s_copperColors[64 % 7].
        assert_eq!(cs.get_default_color(64), S_COPPER_COLORS[64 % 7]);

        // Unregistered non-copper layer: s_userColors[id % 4].
        assert_eq!(
            cs.get_default_color(LAYER_SELECT_OVERLAY),
            S_USER_COLORS[(LAYER_SELECT_OVERLAY as usize) % 4]
        );

        // Negative layer: C++ converts to size_t before the modulo.
        assert_eq!(
            cs.get_default_color(-1),
            S_USER_COLORS[((-1i32 as u64) % 4) as usize]
        );
    }

    #[test]
    fn store_serializes_css_strings() {
        let mut cs = ColorSettings::new("user");
        cs.load_from_string(&json!({ "meta": { "version": COLORS_SCHEMA_VERSION } }).to_string())
            .unwrap();
        cs.set_color(F_CU, css(1, 2, 3, 0.5));

        let saved = cs.save_to_string(true).unwrap();
        let doc: Value = serde_json::from_str(&saved).unwrap();

        assert_eq!(
            doc.pointer("/board/copper/f").and_then(Value::as_str),
            Some("rgba(1, 2, 3, 0.502)")
        );
        // Opaque colors use the rgb() form.
        assert_eq!(
            doc.pointer("/board/copper/b").and_then(Value::as_str),
            Some("rgb(77, 127, 196)")
        );
        // gerbview.layers serializes as a JSON array (nlohmann json_pointer
        // semantics on numeric tokens — parity with C++).
        assert!(doc.pointer("/gerbview/layers/0").is_some());
        assert!(doc.pointer("/gerbview/layers").unwrap().is_array());
    }

    #[test]
    fn migration_chain_1_to_6() {
        let mut cs = ColorSettings::new("user");
        let doc = json!({
            "meta": { "version": 1 },
            "board": { "grid": "rgb(10, 20, 30)", "via_hole": "rgb(9, 9, 9)" },
            "schematic": { "grid": "#B5B5B5" },
            "3d_viewer": { "copper": "rgba(178, 156, 0, 0.5)" }
        });

        let result = cs.load_from_string(&doc.to_string()).unwrap();
        assert!(result.success && result.migrated);

        // 1 -> 2: board.via_hole forcibly rewritten.
        assert_eq!(
            cs.settings.get::<String>("board.via_hole"),
            Some("rgba(128, 102, 0, 0.800)".to_owned())
        );

        // 2 -> 3: 3d copper alpha forced to 1.0 (rgb() form).
        assert_eq!(
            cs.settings.get::<String>("3d_viewer.copper"),
            Some("rgb(178, 156, 0)".to_owned())
        );

        // 3 -> 4: page_limits seeded from grid colors, re-serialized to CSS form.
        assert_eq!(
            cs.settings.get::<String>("board.page_limits"),
            Some("rgb(10, 20, 30)".to_owned())
        );
        assert_eq!(
            cs.settings.get::<String>("schematic.page_limits"),
            Some("rgb(181, 181, 181)".to_owned())
        );
        assert_eq!(cs.get_color(LAYER_PAGE_LIMITS), css(10, 20, 30, 1.0));

        // 5 -> 6: drc_highlighted seeded with PUREMAGENTA.
        assert_eq!(
            cs.settings.get::<String>("board.drc_highlighted"),
            Some("rgb(255, 0, 255)".to_owned())
        );

        assert_eq!(cs.settings.get::<i32>("meta.version"), Some(6));
    }

    #[test]
    fn migration_0_with_fpedit_fails_without_manager() {
        let mut cs = ColorSettings::new("user");
        let doc = json!({ "meta": { "version": 0 }, "fpedit": { "board": {} } });
        let result = cs.load_from_string(&doc.to_string()).unwrap();
        // C++ logs the failed migration but load still "succeeds".
        assert!(result.success);
        assert!(!result.migrated);
        assert_eq!(cs.settings.get::<i32>("meta.version"), Some(0));

        // Without fpedit the chain runs to completion.
        let mut cs2 = ColorSettings::new("user");
        let result = cs2
            .load_from_string(&json!({ "meta": { "version": 0 } }).to_string())
            .unwrap();
        assert!(result.migrated);
        assert_eq!(cs2.settings.get::<i32>("meta.version"), Some(6));
    }

    #[test]
    fn builtin_themes() {
        let themes = create_builtin_color_settings();
        assert_eq!(themes.len(), 2);

        let default_theme_settings = &themes[0];
        assert_eq!(default_theme_settings.settings.filename(), COLOR_BUILTIN_DEFAULT);
        assert_eq!(default_theme_settings.name(), "KiCad Default");
        assert_eq!(default_theme_settings.get_color(F_CU), css(200, 52, 52, 1.0));

        let classic = &themes[1];
        assert_eq!(classic.settings.filename(), COLOR_BUILTIN_CLASSIC);
        assert_eq!(classic.name(), "KiCad Classic");
        assert_eq!(classic.get_color(F_CU), RED);
        assert_eq!(classic.get_color(user_layer(45)), BLUE);
        // The classic map carries entries with no param, e.g. LAYER_SELECT_OVERLAY.
        assert_ne!(classic.get_color(LAYER_SELECT_OVERLAY), color4d::UNSPECIFIED);
        // ... but not LAYER_SCHEMATIC_PAGE_LIMITS (absent from s_classicTheme).
        assert_eq!(
            classic.get_color(LAYER_SCHEMATIC_PAGE_LIMITS),
            color4d::UNSPECIFIED
        );
    }

    #[test]
    fn discovery_scans_directory() {
        let dir = std::env::temp_dir().join(format!(
            "kicad-settings-colors-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        std::fs::write(
            dir.join("mytheme.json"),
            json!({
                "meta": { "version": COLORS_SCHEMA_VERSION, "name": "My Theme" },
                "board": { "background": "rgb(1, 1, 1)" }
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(dir.join("broken.json"), "{ not json").unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();

        let themes = load_color_settings_dir(&dir);

        assert!(themes.contains_key(COLOR_BUILTIN_DEFAULT));
        assert!(themes.contains_key(COLOR_BUILTIN_CLASSIC));
        assert_eq!(themes.len(), 4); // 2 builtins + mytheme + broken

        let my = &themes["mytheme"];
        assert_eq!(my.name(), "My Theme");
        assert_eq!(my.get_color(LAYER_PCB_BACKGROUND), css(1, 1, 1, 1.0));

        // Unparseable file: registered with defaults (C++ falls back after logging).
        assert_eq!(themes["broken"].name(), "KiCad Default");
        assert_eq!(themes["broken"].get_color(F_CU), css(200, 52, 52, 1.0));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
