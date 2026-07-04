//! KiCad JSON settings framework, ported from KiCad's `common/settings/` and
//! `common/project/` C++ sources.
//!
//! C++ → Rust module map:
//! - `common/settings/json_settings.cpp`, `include/settings/json_settings.h`,
//!   `include/settings/json_settings_internals.h` → [`json_settings`]
//! - `include/settings/parameters.h`, `common/settings/parameters.cpp` → [`parameters`]
//! - `common/settings/nested_settings.cpp` → [`nested_settings`]
//! - `common/settings/common_settings.cpp` → [`common_settings`]
//! - `common/project/project_file.cpp` → [`project_file`]
//! - `common/project/net_settings.cpp` (subset) → [`net_settings`]
//! - `common/project/board_project_settings.cpp` (layer preset schema migrations),
//!   `common/layer_id.cpp` (`BoardLayerFromLegacyId`),
//!   `common/settings/layer_settings_utils.cpp` (visibility-layer names)
//!   → [`board_project_settings`] / [`layer_ids`]
//! - `common/gal/color4d.cpp` (string parse/format only, no GAL) → [`color4d`]
//! - `common/string_utils.cpp` (`ConvertToNewOverbarNotation` only) → [`string_utils`]
//! - `common/settings/color_settings.cpp`, `include/settings/color_settings.h`
//!   (`COLOR_SETTINGS`, `COLOR_MAP_PARAM`) + the theme-discovery slice of
//!   `common/settings/settings_manager.cpp` → [`color_settings`]
//! - `common/settings/builtin_color_themes.h` (`s_defaultTheme`, `s_classicTheme`,
//!   `s_copperColors`, `s_userColors`) + the `colorRefs()` named-color table from
//!   `common/gal/color4d.cpp` → [`builtin_color_themes`]

#![forbid(unsafe_code)]

pub mod board_project_settings;
pub mod builtin_color_themes;
pub mod color4d;
pub mod color_settings;
pub mod common_settings;
pub mod json_settings;
pub mod layer_ids;
pub mod nested_settings;
pub mod net_settings;
pub mod parameters;
pub mod project_file;
pub mod string_utils;

pub use color4d::Color4d;
pub use color_settings::ColorSettings;
pub use common_settings::CommonSettings;
pub use json_settings::{JsonSettings, SettingsError, SettingsLoc};
pub use nested_settings::NestedSettings;
pub use net_settings::{NetClass, NetSettings};
pub use parameters::Setting;
pub use project_file::ProjectFile;
