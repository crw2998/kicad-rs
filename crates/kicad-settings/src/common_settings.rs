//! Port of a representative subset of `common/settings/common_settings.cpp`
//! (`COMMON_SETTINGS`), including the full 0→6 schema-migration chain.
//!
//! Deliberately omitted parameter groups: git repositories, API/python, package
//! manager beyond `sash_pos`, dialog control geometry, spacemouse — they follow the
//! exact same parameter patterns as the ported ones.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::json_settings::{JsonSettings, JsonSettingsInternals, LoadResult, SettingsError, SettingsLoc};
use crate::parameters::{
    EnumSetting, Param, ParamEnum, ParamLambda, ParamList, Setting,
};

/// Update the schema version whenever a migration is required
pub const COMMON_SCHEMA_VERSION: i32 = 6;

// wxWidgets key codes used by the input scroll-modifier defaults.
pub const WXK_SHIFT: i32 = 306;
pub const WXK_CONTROL: i32 = 308;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconTheme {
    Light = 0,
    Dark = 1,
    Auto = 2,
}

impl EnumSetting for IconTheme {
    fn to_i32(self) -> i32 {
        self as i32
    }

    fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(IconTheme::Light),
            1 => Some(IconTheme::Dark),
            2 => Some(IconTheme::Auto),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupFormat {
    /// Git-based local history (default)
    Incremental = 0,
    /// Zip archive snapshots
    Zip = 1,
}

impl EnumSetting for BackupFormat {
    fn to_i32(self) -> i32 {
        self as i32
    }

    fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(BackupFormat::Incremental),
            1 => Some(BackupFormat::Zip),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupLocation {
    ProjectDir = 0,
    UserDir = 1,
}

impl EnumSetting for BackupLocation {
    fn to_i32(self) -> i32 {
        self as i32
    }

    fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(BackupLocation::ProjectDir),
            1 => Some(BackupLocation::UserDir),
            _ => None,
        }
    }
}

/// `MOUSE_DRAG_ACTION` (include/mouse_drag_action.h).  Encoded as integers in the
/// file; do not change the values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseDragAction {
    DragAny = -2,
    DragSelected = -1,
    Select = 0,
    Zoom = 1,
    Pan = 2,
    None = 3,
}

impl EnumSetting for MouseDragAction {
    fn to_i32(self) -> i32 {
        self as i32
    }

    fn from_i32(value: i32) -> Option<Self> {
        match value {
            -2 => Some(MouseDragAction::DragAny),
            -1 => Some(MouseDragAction::DragSelected),
            0 => Some(MouseDragAction::Select),
            1 => Some(MouseDragAction::Zoom),
            2 => Some(MouseDragAction::Pan),
            3 => Some(MouseDragAction::None),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub struct Appearance {
    pub icon_theme: Setting<IconTheme>,
    pub use_icons_in_menus: Setting<bool>,
    pub show_scrollbars: Setting<bool>,
    pub hicontrast_dimming_factor: Setting<f64>,
    pub text_editor_zoom: Setting<i32>,
    pub toolbar_icon_size: Setting<i32>,
    pub grid_striping: Setting<bool>,
    pub use_custom_cursors: Setting<bool>,
    pub zoom_correction_factor: Setting<f64>,
}

#[derive(Clone)]
pub struct AutoBackup {
    pub enabled: Setting<bool>,
    pub format: Setting<BackupFormat>,
    pub location: Setting<BackupLocation>,
    pub limit_total_size: Setting<u64>,
}

#[derive(Clone)]
pub struct Input {
    pub focus_follow_sch_pcb: Setting<bool>,
    pub auto_pan: Setting<bool>,
    pub auto_pan_acceleration: Setting<i32>,
    pub center_on_zoom: Setting<bool>,
    pub immediate_actions: Setting<bool>,
    pub warp_mouse_on_move: Setting<bool>,
    pub horizontal_pan: Setting<bool>,
    pub hotkey_feedback: Setting<bool>,
    pub zoom_acceleration: Setting<bool>,
    pub zoom_speed: Setting<i32>,
    pub zoom_speed_auto: Setting<bool>,
    pub scroll_modifier_zoom: Setting<i32>,
    pub scroll_modifier_pan_h: Setting<i32>,
    pub scroll_modifier_pan_v: Setting<i32>,
    pub motion_pan_modifier: Setting<i32>,
    pub reverse_scroll_zoom: Setting<bool>,
    pub reverse_scroll_pan_h: Setting<bool>,
    pub drag_left: Setting<MouseDragAction>,
    pub drag_middle: Setting<MouseDragAction>,
    pub drag_right: Setting<MouseDragAction>,
}

#[derive(Clone)]
pub struct Graphics {
    pub canvas_type: Setting<i32>,
    pub aa_mode: Setting<i32>,
}

#[derive(Clone)]
pub struct System {
    pub text_editor: Setting<String>,
    pub file_explorer: Setting<String>,
    pub file_history_size: Setting<i32>,
    pub language: Setting<String>,
    pub pdf_viewer_name: Setting<String>,
    pub use_system_pdf_viewer: Setting<bool>,
    pub working_dir: Setting<String>,
    pub clear_3d_cache_interval: Setting<i32>,
    pub extra_3d_search_dirs: Setting<Vec<String>>,
}

#[derive(Clone)]
pub struct DoNotShowAgain {
    pub zone_fill_warning: Setting<bool>,
    pub env_var_overwrite_warning: Setting<bool>,
    pub scaled_3d_models_warning: Setting<bool>,
    pub data_collection_prompt: Setting<bool>,
    pub update_check_prompt: Setting<bool>,
    pub migrate_wrl_prompt: Setting<bool>,
}

#[derive(Clone)]
pub struct Session {
    pub remember_open_files: Setting<bool>,
    pub pinned_symbol_libs: Setting<Vec<String>>,
    pub pinned_fp_libs: Setting<Vec<String>>,
    pub pinned_design_block_libs: Setting<Vec<String>>,
}

pub struct CommonSettings {
    pub settings: JsonSettings,
    pub appearance: Appearance,
    pub backup: AutoBackup,
    pub input: Input,
    pub graphics: Graphics,
    pub system: System,
    pub do_not_show_again: DoNotShowAgain,
    pub session: Session,
    /// `environment.vars` — modelled as a plain map; the C++ external-env-var
    /// override bookkeeping is not ported.
    pub env_vars: Setting<BTreeMap<String, String>>,
}

impl Default for CommonSettings {
    fn default() -> Self {
        Self::new()
    }
}

impl CommonSettings {
    pub fn new() -> Self {
        let mut s = JsonSettings::new("kicad_common", SettingsLoc::User, COMMON_SCHEMA_VERSION);

        let appearance = Appearance {
            icon_theme: Setting::new(IconTheme::Auto),
            use_icons_in_menus: Setting::new(true),
            show_scrollbars: Setting::new(false),
            // NOTE(kicad parity): the C++ default is the float literal 0.8f widened
            // to double, which is not exactly 0.8.
            hicontrast_dimming_factor: Setting::new(f64::from(0.8f32)),
            text_editor_zoom: Setting::new(0),
            toolbar_icon_size: Setting::new(24),
            grid_striping: Setting::new(false),
            use_custom_cursors: Setting::new(true),
            zoom_correction_factor: Setting::new(1.0),
        };

        // GTK build registers the icon theme param (LIGHT..AUTO).
        s.add_param(Box::new(ParamEnum::new(
            "appearance.icon_theme",
            appearance.icon_theme.clone(),
            IconTheme::Auto,
            IconTheme::Light,
            IconTheme::Auto,
        )));
        s.add_param(Box::new(Param::new(
            "appearance.use_icons_in_menus",
            appearance.use_icons_in_menus.clone(),
            true,
        )));
        s.add_param(Box::new(Param::new(
            "appearance.show_scrollbars",
            appearance.show_scrollbars.clone(),
            false,
        )));
        s.add_param(Box::new(Param::new(
            "appearance.hicontrast_dimming_factor",
            appearance.hicontrast_dimming_factor.clone(),
            f64::from(0.8f32),
        )));
        s.add_param(Box::new(Param::new(
            "appearance.text_editor_zoom",
            appearance.text_editor_zoom.clone(),
            0,
        )));
        s.add_param(Box::new(
            Param::new(
                "appearance.toolbar_icon_size",
                appearance.toolbar_icon_size.clone(),
                24,
            )
            .with_minmax(16, 64),
        ));
        s.add_param(Box::new(Param::new(
            "appearance.grid_striping",
            appearance.grid_striping.clone(),
            false,
        )));
        s.add_param(Box::new(Param::new(
            "appearance.use_custom_cursors",
            appearance.use_custom_cursors.clone(),
            true,
        )));
        s.add_param(Box::new(
            Param::new(
                "appearance.zoom_correction_factor",
                appearance.zoom_correction_factor.clone(),
                1.0,
            )
            .with_minmax(0.1, 10.0),
        ));

        let backup = AutoBackup {
            enabled: Setting::new(true),
            format: Setting::new(BackupFormat::Incremental),
            location: Setting::new(BackupLocation::ProjectDir),
            limit_total_size: Setting::new(104857600),
        };

        s.add_param(Box::new(Param::new(
            "auto_backup.enabled",
            backup.enabled.clone(),
            true,
        )));
        s.add_param(Box::new(ParamEnum::new(
            "auto_backup.format",
            backup.format.clone(),
            BackupFormat::Incremental,
            BackupFormat::Incremental,
            BackupFormat::Zip,
        )));
        s.add_param(Box::new(ParamEnum::new(
            "auto_backup.location",
            backup.location.clone(),
            BackupLocation::ProjectDir,
            BackupLocation::ProjectDir,
            BackupLocation::UserDir,
        )));
        s.add_param(Box::new(Param::new(
            "auto_backup.limit_total_size",
            backup.limit_total_size.clone(),
            104857600u64,
        )));

        // environment.vars: PARAM_LAMBDA<nlohmann::json> in C++.  The
        // external-environment override bookkeeping is not ported; values are
        // trimmed on load/store, as in C++.
        let env_vars: Setting<BTreeMap<String, String>> = Setting::default();

        {
            let getter_map = env_vars.clone();
            let setter_map = env_vars.clone();

            s.add_param(Box::new(
                ParamLambda::<Value>::new(
                    "environment.vars",
                    Box::new(move || -> Value {
                        // NOTE(kicad parity): C++ `nlohmann::json ret = {}` is null,
                        // so an empty map serializes as null.
                        if getter_map.with(|map| map.is_empty()) {
                            return Value::Null;
                        }

                        let mut out = Map::new();

                        getter_map.with(|map| {
                            for (key, value) in map {
                                out.insert(
                                    key.trim().to_owned(),
                                    Value::String(value.trim().to_owned()),
                                );
                            }
                        });

                        Value::Object(out)
                    }),
                    Box::new(move |json: Value| {
                        let Value::Object(obj) = json else {
                            return;
                        };

                        setter_map.update(|map| {
                            for (key, value) in &obj {
                                if let Some(val) = value.as_str() {
                                    map.insert(
                                        key.trim().to_owned(),
                                        val.trim().to_owned(),
                                    );
                                }
                            }
                        });
                    }),
                    Value::Null,
                )
                .set_clear_unknown_keys(),
            ));
        }

        let input = Input {
            focus_follow_sch_pcb: Setting::new(false),
            auto_pan: Setting::new(false),
            auto_pan_acceleration: Setting::new(5),
            center_on_zoom: Setting::new(true),
            immediate_actions: Setting::new(true),
            warp_mouse_on_move: Setting::new(true),
            horizontal_pan: Setting::new(false),
            hotkey_feedback: Setting::new(true),
            zoom_acceleration: Setting::new(false),
            zoom_speed: Setting::new(1),
            zoom_speed_auto: Setting::new(true),
            scroll_modifier_zoom: Setting::new(0),
            scroll_modifier_pan_h: Setting::new(WXK_CONTROL),
            scroll_modifier_pan_v: Setting::new(WXK_SHIFT),
            motion_pan_modifier: Setting::new(0),
            reverse_scroll_zoom: Setting::new(false),
            reverse_scroll_pan_h: Setting::new(false),
            drag_left: Setting::new(MouseDragAction::DragSelected),
            drag_middle: Setting::new(MouseDragAction::Pan),
            drag_right: Setting::new(MouseDragAction::Pan),
        };

        s.add_param(Box::new(Param::new(
            "input.focus_follow_sch_pcb",
            input.focus_follow_sch_pcb.clone(),
            false,
        )));
        s.add_param(Box::new(Param::new(
            "input.auto_pan",
            input.auto_pan.clone(),
            false,
        )));
        s.add_param(Box::new(Param::new(
            "input.auto_pan_acceleration",
            input.auto_pan_acceleration.clone(),
            5,
        )));
        s.add_param(Box::new(Param::new(
            "input.center_on_zoom",
            input.center_on_zoom.clone(),
            true,
        )));
        s.add_param(Box::new(Param::new(
            "input.immediate_actions",
            input.immediate_actions.clone(),
            true,
        )));
        s.add_param(Box::new(Param::new(
            "input.warp_mouse_on_move",
            input.warp_mouse_on_move.clone(),
            true,
        )));
        s.add_param(Box::new(Param::new(
            "input.horizontal_pan",
            input.horizontal_pan.clone(),
            false,
        )));
        s.add_param(Box::new(Param::new(
            "input.hotkey_feedback",
            input.hotkey_feedback.clone(),
            true,
        )));
        s.add_param(Box::new(Param::new(
            "input.zoom_acceleration",
            input.zoom_acceleration.clone(),
            false,
        )));
        s.add_param(Box::new(Param::new(
            "input.zoom_speed",
            input.zoom_speed.clone(),
            1,
        )));
        s.add_param(Box::new(Param::new(
            "input.zoom_speed_auto",
            input.zoom_speed_auto.clone(),
            true,
        )));
        s.add_param(Box::new(Param::new(
            "input.scroll_modifier_zoom",
            input.scroll_modifier_zoom.clone(),
            0,
        )));
        s.add_param(Box::new(Param::new(
            "input.scroll_modifier_pan_h",
            input.scroll_modifier_pan_h.clone(),
            WXK_CONTROL,
        )));
        s.add_param(Box::new(Param::new(
            "input.scroll_modifier_pan_v",
            input.scroll_modifier_pan_v.clone(),
            WXK_SHIFT,
        )));
        s.add_param(Box::new(Param::new(
            "input.motion_pan_modifier",
            input.motion_pan_modifier.clone(),
            0,
        )));
        s.add_param(Box::new(Param::new(
            "input.reverse_scroll_zoom",
            input.reverse_scroll_zoom.clone(),
            false,
        )));
        s.add_param(Box::new(Param::new(
            "input.reverse_scroll_pan_h",
            input.reverse_scroll_pan_h.clone(),
            false,
        )));
        s.add_param(Box::new(ParamEnum::new(
            "input.mouse_left",
            input.drag_left.clone(),
            MouseDragAction::DragSelected,
            MouseDragAction::DragAny,
            MouseDragAction::Select,
        )));
        s.add_param(Box::new(ParamEnum::new(
            "input.mouse_middle",
            input.drag_middle.clone(),
            MouseDragAction::Pan,
            MouseDragAction::Select,
            MouseDragAction::None,
        )));
        s.add_param(Box::new(ParamEnum::new(
            "input.mouse_right",
            input.drag_right.clone(),
            MouseDragAction::Pan,
            MouseDragAction::Select,
            MouseDragAction::None,
        )));

        let graphics = Graphics {
            canvas_type: Setting::new(1), // EDA_DRAW_PANEL_GAL::GAL_TYPE_OPENGL
            aa_mode: Setting::new(2),
        };

        s.add_param(Box::new(Param::new(
            "graphics.canvas_type",
            graphics.canvas_type.clone(),
            1,
        )));
        s.add_param(Box::new(
            Param::new("graphics.antialiasing_mode", graphics.aa_mode.clone(), 2).with_minmax(0, 2),
        ));

        let system = System {
            text_editor: Setting::new(String::new()),
            file_explorer: Setting::new(String::new()),
            file_history_size: Setting::new(9),
            language: Setting::new("Default".to_owned()),
            pdf_viewer_name: Setting::new(String::new()),
            use_system_pdf_viewer: Setting::new(true),
            working_dir: Setting::new(String::new()),
            clear_3d_cache_interval: Setting::new(30),
            extra_3d_search_dirs: Setting::default(),
        };

        s.add_param(Box::new(Param::new(
            "system.text_editor",
            system.text_editor.clone(),
            String::new(),
        )));
        s.add_param(Box::new(Param::new(
            "system.file_explorer",
            system.file_explorer.clone(),
            String::new(),
        )));
        s.add_param(Box::new(Param::new(
            "system.file_history_size",
            system.file_history_size.clone(),
            9,
        )));
        s.add_param(Box::new(Param::new(
            "system.language",
            system.language.clone(),
            "Default".to_owned(),
        )));
        s.add_param(Box::new(Param::new(
            "system.pdf_viewer_name",
            system.pdf_viewer_name.clone(),
            String::new(),
        )));
        s.add_param(Box::new(Param::new(
            "system.use_system_pdf_viewer",
            system.use_system_pdf_viewer.clone(),
            true,
        )));
        s.add_param(Box::new(Param::new(
            "system.working_dir",
            system.working_dir.clone(),
            String::new(),
        )));
        s.add_param(Box::new(Param::new(
            "system.clear_3d_cache_interval",
            system.clear_3d_cache_interval.clone(),
            30,
        )));
        s.add_param(Box::new(ParamList::new(
            "system.extra_3d_search_dirs",
            system.extra_3d_search_dirs.clone(),
            Vec::new(),
        )));

        let do_not_show_again = DoNotShowAgain {
            zone_fill_warning: Setting::new(false),
            env_var_overwrite_warning: Setting::new(false),
            scaled_3d_models_warning: Setting::new(false),
            data_collection_prompt: Setting::new(false),
            update_check_prompt: Setting::new(false),
            migrate_wrl_prompt: Setting::new(false),
        };

        for (path, setting) in [
            (
                "do_not_show_again.zone_fill_warning",
                &do_not_show_again.zone_fill_warning,
            ),
            (
                "do_not_show_again.env_var_overwrite_warning",
                &do_not_show_again.env_var_overwrite_warning,
            ),
            (
                "do_not_show_again.scaled_3d_models_warning",
                &do_not_show_again.scaled_3d_models_warning,
            ),
            (
                "do_not_show_again.data_collection_prompt",
                &do_not_show_again.data_collection_prompt,
            ),
            (
                "do_not_show_again.update_check_prompt",
                &do_not_show_again.update_check_prompt,
            ),
            (
                "do_not_show_again.migrate_wrl_prompt",
                &do_not_show_again.migrate_wrl_prompt,
            ),
        ] {
            s.add_param(Box::new(Param::new(path, setting.clone(), false)));
        }

        let session = Session {
            remember_open_files: Setting::new(false),
            pinned_symbol_libs: Setting::default(),
            pinned_fp_libs: Setting::default(),
            pinned_design_block_libs: Setting::default(),
        };

        s.add_param(Box::new(Param::new(
            "session.remember_open_files",
            session.remember_open_files.clone(),
            false,
        )));
        s.add_param(Box::new(ParamList::new(
            "session.pinned_symbol_libs",
            session.pinned_symbol_libs.clone(),
            Vec::new(),
        )));
        s.add_param(Box::new(ParamList::new(
            "session.pinned_fp_libs",
            session.pinned_fp_libs.clone(),
            Vec::new(),
        )));
        s.add_param(Box::new(ParamList::new(
            "session.pinned_design_block_libs",
            session.pinned_design_block_libs.clone(),
            Vec::new(),
        )));

        register_common_migrations(&mut s);

        CommonSettings {
            settings: s,
            appearance,
            backup,
            input,
            graphics,
            system,
            do_not_show_again,
            session,
            env_vars,
        }
    }

    pub fn load_from_string(&mut self, text: &str) -> Result<LoadResult, SettingsError> {
        self.settings.load_from_string(text)
    }

    pub fn save_to_string(&mut self, force: bool) -> Option<String> {
        self.settings.save_to_string(force)
    }
}

fn register_common_migrations(s: &mut JsonSettings) {
    s.register_migration(0, 1, Box::new(migrate_schema_0_to_1));
    s.register_migration(1, 2, Box::new(migrate_schema_1_to_2));
    s.register_migration(2, 3, Box::new(migrate_schema_2_to_3));
    s.register_migration(3, 4, Box::new(migrate_schema_3_to_4));
    s.register_migration(4, 5, Box::new(migrate_schema_4_to_5));
    s.register_migration(5, 6, Box::new(migrate_schema_5_to_6));
}

/// Schema 0 → 1: `mousewheel_pan` is replaced by explicit scroll wheel settings.
fn migrate_schema_0_to_1(internals: &mut JsonSettingsInternals) -> bool {
    let mut mwp = false;

    // C++: at() + implicit bool conversion; only erased when the conversion succeeds.
    if let Some(Value::Bool(b)) = internals.get_path("input.mousewheel_pan").cloned() {
        mwp = b;

        if let Some(Value::Object(input)) = internals.at_path_mut("input") {
            input.remove("mousewheel_pan");
        }
    }

    if mwp {
        let _ = internals.set_path("input.horizontal_pan", Value::Bool(true));
        let _ = internals.set_path("input.scroll_modifier_pan_h", Value::from(WXK_SHIFT));
        let _ = internals.set_path("input.scroll_modifier_pan_v", Value::from(0));
        let _ = internals.set_path("input.scroll_modifier_zoom", Value::from(WXK_CONTROL));
    } else {
        let _ = internals.set_path("input.horizontal_pan", Value::Bool(false));
        let _ = internals.set_path("input.scroll_modifier_pan_h", Value::from(WXK_CONTROL));
        let _ = internals.set_path("input.scroll_modifier_pan_v", Value::from(WXK_SHIFT));
        let _ = internals.set_path("input.scroll_modifier_zoom", Value::from(0));
    }

    true
}

/// Schema 1 → 2: `prefer_select_to_drag` becomes `mouse_left`.
fn migrate_schema_1_to_2(internals: &mut JsonSettingsInternals) -> bool {
    let mut prefer_selection = false;

    if let Some(Value::Bool(b)) = internals.get_path("input.prefer_select_to_drag").cloned() {
        prefer_selection = b;

        if let Some(Value::Object(input)) = internals.at_path_mut("input") {
            input.remove("prefer_select_to_drag");
        }
    }

    let action = if prefer_selection {
        MouseDragAction::Select
    } else {
        MouseDragAction::DragAny
    };

    let _ = internals.set_path("input.mouse_left", Value::from(action.to_i32()));
    true
}

/// Schema 2 → 3 imports `3Dresolver.cfg` aliases as environment variables.
/// NOTE(kicad parity): not ported — it depends on the user's filesystem config
/// directory, which doesn't exist in this environment.  The migration succeeds
/// without changes, exactly as C++ does when the cfg file is absent.
fn migrate_schema_2_to_3(_internals: &mut JsonSettingsInternals) -> bool {
    true
}

/// Schema 3 → 4: shift netclass-panel column ids >= 10 up by one.
fn migrate_schema_3_to_4(internals: &mut JsonSettingsInternals) -> bool {
    // The whole C++ body is wrapped in a single try/catch: a missing or
    // mis-typed eeschema key aborts the pcbnew half as well.
    let shift_columns = |list: &str| -> Option<String> {
        let mut out: Vec<String> = Vec::new();

        for token in list.split_whitespace() {
            // NOTE(kicad parity): wxString::ToLong leaves the output *uninitialized*
            // on failure (UB); we use 0 for non-numeric tokens.
            let mut col: i64 = token.parse().unwrap_or(0);

            if col >= 10 {
                col += 1;
            }

            out.push(col.to_string());
        }

        Some(out.join(" "))
    };

    let migrate_one = |internals: &mut JsonSettingsInternals, path: &str| -> Option<()> {
        let old = internals.get_path(path)?.as_str()?.to_owned();
        let new = shift_columns(&old)?;
        internals.set_path(path, Value::String(new)).ok()
    };

    if migrate_one(internals, "netclass_panel.eeschema_shown_columns").is_none() {
        return true; // exception swallowed in C++, migration still "succeeds"
    }

    let _ = migrate_one(internals, "netclass_panel.pcbnew_shown_columns");
    true
}

/// Schema 4 → 5 converts stored dialog geometry from logical pixels to DIP.
/// NOTE(kicad parity): without a display we use a scale factor of 1.0 (w/h
/// unchanged); the `dip` marker key is still erased, as in C++.
fn migrate_schema_4_to_5(internals: &mut JsonSettingsInternals) -> bool {
    if let Some(Value::Object(controls)) = internals.at_path_mut("dialog.controls") {
        for (_dlg, dlg_val) in controls.iter_mut() {
            let Value::Object(dlg_obj) = dlg_val else {
                continue;
            };

            if let Some(Value::Object(geom)) = dlg_obj.get_mut("__geometry") {
                geom.remove("dip");
            }
        }
    }

    true
}

/// Schema 5 → 6: preserve legacy zip-archive backup behavior for upgraded configs.
fn migrate_schema_5_to_6(internals: &mut JsonSettingsInternals) -> bool {
    if !internals.contains_path("auto_backup.format") {
        let _ = internals.set_path(
            "auto_backup.format",
            Value::from(BackupFormat::Zip.to_i32()),
        );
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults() {
        let cs = CommonSettings::new();
        assert_eq!(cs.appearance.toolbar_icon_size.get(), 24);
        assert_eq!(cs.backup.limit_total_size.get(), 104857600);
        assert_eq!(cs.input.scroll_modifier_pan_v.get(), WXK_SHIFT);
        assert_eq!(cs.system.language.get(), "Default");
        assert_eq!(cs.input.drag_middle.get(), MouseDragAction::Pan);
    }

    #[test]
    fn load_overrides_defaults_and_minmax_clamps() {
        let mut cs = CommonSettings::new();
        let doc = json!({
            "meta": { "version": COMMON_SCHEMA_VERSION },
            "appearance": { "toolbar_icon_size": 32 },
            "graphics": { "antialiasing_mode": 99 },
            "system": { "language": "de" }
        });

        let result = cs.load_from_string(&doc.to_string()).unwrap();
        assert!(result.success);
        assert_eq!(cs.appearance.toolbar_icon_size.get(), 32);
        // out-of-range value falls back to the default
        assert_eq!(cs.graphics.aa_mode.get(), 2);
        assert_eq!(cs.system.language.get(), "de");
        // missing params reset to default
        assert_eq!(cs.system.file_history_size.get(), 9);
    }

    #[test]
    fn migration_chain_0_to_6() {
        let mut cs = CommonSettings::new();
        let doc = json!({
            "meta": { "version": 0 },
            "input": { "mousewheel_pan": true, "prefer_select_to_drag": true },
            "netclass_panel": {
                "eeschema_shown_columns": "0 5 10 11",
                "pcbnew_shown_columns": "9 10"
            }
        });

        let result = cs.load_from_string(&doc.to_string()).unwrap();
        assert!(result.success);
        assert!(result.migrated);

        // 0 → 1: mousewheel_pan == true
        assert_eq!(cs.settings.get::<bool>("input.horizontal_pan"), Some(true));
        assert_eq!(
            cs.settings.get::<i32>("input.scroll_modifier_pan_h"),
            Some(WXK_SHIFT)
        );
        assert!(!cs.settings.contains("input.mousewheel_pan"));

        // 1 → 2: prefer_select_to_drag == true → SELECT
        assert_eq!(cs.input.drag_left.get(), MouseDragAction::Select);

        // 3 → 4: columns >= 10 shifted
        assert_eq!(
            cs.settings
                .get::<String>("netclass_panel.eeschema_shown_columns"),
            Some("0 5 11 12".to_owned())
        );
        assert_eq!(
            cs.settings
                .get::<String>("netclass_panel.pcbnew_shown_columns"),
            Some("9 11".to_owned())
        );

        // 5 → 6: format forced to ZIP for migrated configs
        assert_eq!(cs.backup.format.get(), BackupFormat::Zip);

        assert_eq!(cs.settings.get::<i32>("meta.version"), Some(6));
    }

    #[test]
    fn migration_runs_in_order_from_intermediate_version() {
        let mut cs = CommonSettings::new();
        let doc = json!({
            "meta": { "version": 5 },
            "input": { "mousewheel_pan": true }
        });

        cs.load_from_string(&doc.to_string()).unwrap();
        // 0→1 must NOT have run: mousewheel_pan untouched
        assert_eq!(cs.settings.get::<bool>("input.mousewheel_pan"), Some(true));
        // 5→6 ran
        assert_eq!(cs.backup.format.get(), BackupFormat::Zip);
    }

    #[test]
    fn future_format_flag() {
        let mut cs = CommonSettings::new();
        let doc = json!({ "meta": { "version": 99 } });
        cs.load_from_string(&doc.to_string()).unwrap();
        assert!(cs.settings.is_future_format());
    }
}
