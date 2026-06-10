//! Port of `common/project/project_file.cpp` (`PROJECT_FILE`), far enough to load
//! and round-trip real `.kicad_pro` files: top-level sheets/boards lists,
//! text variables, libraries, cvpcb equivalence files, pcbnew last paths, the
//! schematic legacy lib list / bus aliases, ipc2581 fields, the nested
//! `net_settings`, plus the 1→2→3 schema migrations (layer presets).
//!
//! Deliberately omitted: `PARAM_LAYER_PRESET` / `PARAM_VIEWPORT` / `PARAM_LAYER_PAIRS`
//! typed parameters (their subtrees are preserved as raw JSON and still migrated),
//! `MigrateFromLegacy` (wxConfig), and the `PROJECT`-dependent top-level-sheet
//! fixups in `LoadFromFile` (they need a `PROJECT` object and on-disk schematics).

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};

use crate::board_project_settings::{migrate_to_named_render_layers, migrate_to_v9_layers};
use crate::json_settings::{
    JsonSettings, JsonSettingsInternals, LoadResult, SettingsError, SettingsLoc,
};
use crate::net_settings::NetSettings;
use crate::parameters::{
    Param, ParamLambda, ParamList, ParamPath, ParamPathList, ParamStringMap, Setting,
    SettingsValue,
};

/// Update the schema version whenever a migration is required
pub const PROJECT_FILE_SCHEMA_VERSION: i32 = 3;

const NIL_UUID: &str = "00000000-0000-0000-0000-000000000000";

/// `FILE_INFO_PAIR` = `std::pair<KIID, wxString>`, serialized as `[uuid, name]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfoPair {
    pub uuid: String,
    pub name: String,
}

impl SettingsValue for FileInfoPair {
    fn from_json(value: &Value) -> Option<Self> {
        // NOTE(kicad parity): the C++ from_json leaves a default-constructed pair
        // (random KIID) on malformed input instead of failing; we substitute the nil
        // UUID for determinism.
        if let Value::Array(arr) = value {
            if arr.len() == 2 {
                if let (Some(uuid), Some(name)) = (arr[0].as_str(), arr[1].as_str()) {
                    return Some(FileInfoPair {
                        uuid: uuid.to_owned(),
                        name: name.to_owned(),
                    });
                }
            }
        }

        Some(FileInfoPair {
            uuid: NIL_UUID.to_owned(),
            name: String::new(),
        })
    }

    fn to_json(&self) -> Value {
        Value::Array(vec![
            Value::String(self.uuid.clone()),
            Value::String(self.name.clone()),
        ])
    }
}

/// `TOP_LEVEL_SHEET_INFO`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TopLevelSheetInfo {
    pub uuid: String,
    pub name: String,
    pub filename: String,
}

impl SettingsValue for TopLevelSheetInfo {
    fn from_json(value: &Value) -> Option<Self> {
        let Value::Object(obj) = value else {
            // wxCHECK leaves the default-constructed value
            return Some(TopLevelSheetInfo::default());
        };

        let mut info = TopLevelSheetInfo::default();

        if let Some(uuid) = obj.get("uuid").and_then(Value::as_str) {
            info.uuid = uuid.to_owned();
        }

        if let Some(name) = obj.get("name").and_then(Value::as_str) {
            info.name = name.to_owned();
        }

        if let Some(filename) = obj.get("filename").and_then(Value::as_str) {
            info.filename = filename.to_owned();
        }

        Some(info)
    }

    fn to_json(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("uuid".into(), Value::String(self.uuid.clone()));
        obj.insert("name".into(), Value::String(self.name.clone()));
        obj.insert("filename".into(), Value::String(self.filename.clone()));
        Value::Object(obj)
    }
}

/// `IP2581_BOM`.
#[derive(Clone, Default)]
pub struct Ip2581Bom {
    pub id: Setting<String>,
    pub mpn: Setting<String>,
    pub mfg: Setting<String>,
    pub dist_pn: Setting<String>,
    pub dist: Setting<String>,
    pub bom_rev: Setting<String>,
    pub sch_revision: Setting<String>,
}

pub struct ProjectFile {
    pub settings: JsonSettings,
    pub net_settings: NetSettings,

    pub sheets: Setting<Vec<FileInfoPair>>,
    pub top_level_sheets: Setting<Vec<TopLevelSheetInfo>>,
    pub boards: Setting<Vec<FileInfoPair>>,
    pub text_vars: Setting<BTreeMap<String, String>>,
    pub pinned_symbol_libs: Setting<Vec<String>>,
    pub pinned_footprint_libs: Setting<Vec<String>>,
    pub find_by_properties_queries: Setting<Vec<String>>,
    pub equivalence_files: Setting<Vec<String>>,
    pub board_drawing_sheet_file: Setting<String>,
    pub pcb_last_path_netlist: Setting<String>,
    pub pcb_last_path_idf: Setting<String>,
    pub pcb_last_path_vrml: Setting<String>,
    pub pcb_last_path_specctra_dsn: Setting<String>,
    pub pcb_last_path_plot: Setting<String>,
    pub legacy_lib_dir: Setting<String>,
    pub legacy_lib_names: Setting<Vec<String>>,
    pub bus_aliases: Setting<BTreeMap<String, Vec<String>>>,
    pub ip2581_bom: Ip2581Bom,

    /// Set when a schema migration touched the document (`m_wasMigrated`).
    was_migrated: Setting<bool>,
}

impl ProjectFile {
    pub fn new(full_path: &str) -> Self {
        let mut s = JsonSettings::new(full_path, SettingsLoc::Project, PROJECT_FILE_SCHEMA_VERSION);
        s.set_file_ext("kicad_pro");

        let sheets: Setting<Vec<FileInfoPair>> = Setting::default();
        let top_level_sheets: Setting<Vec<TopLevelSheetInfo>> = Setting::default();
        let boards: Setting<Vec<FileInfoPair>> = Setting::default();
        let text_vars: Setting<BTreeMap<String, String>> = Setting::default();
        let pinned_symbol_libs: Setting<Vec<String>> = Setting::default();
        let pinned_footprint_libs: Setting<Vec<String>> = Setting::default();
        let find_by_properties_queries: Setting<Vec<String>> = Setting::default();
        let equivalence_files: Setting<Vec<String>> = Setting::default();
        let board_drawing_sheet_file: Setting<String> = Setting::default();
        let pcb_last_path_netlist: Setting<String> = Setting::default();
        let pcb_last_path_idf: Setting<String> = Setting::default();
        let pcb_last_path_vrml: Setting<String> = Setting::default();
        let pcb_last_path_specctra_dsn: Setting<String> = Setting::default();
        let pcb_last_path_plot: Setting<String> = Setting::default();
        let legacy_lib_dir: Setting<String> = Setting::default();
        let legacy_lib_names: Setting<Vec<String>> = Setting::default();
        let bus_aliases: Setting<BTreeMap<String, Vec<String>>> = Setting::default();
        let ip2581_bom = Ip2581Bom::default();
        let was_migrated = Setting::new(false);

        s.add_param(Box::new(ParamList::new("sheets", sheets.clone(), Vec::new())));
        s.add_param(Box::new(ParamList::new(
            "schematic.top_level_sheets",
            top_level_sheets.clone(),
            Vec::new(),
        )));
        s.add_param(Box::new(ParamList::new("boards", boards.clone(), Vec::new())));
        s.add_param(Box::new(ParamStringMap::new(
            "text_variables",
            text_vars.clone(),
            BTreeMap::new(),
            true, /* array behavior, even though stored as a map */
        )));
        s.add_param(Box::new(ParamList::new(
            "libraries.pinned_symbol_libs",
            pinned_symbol_libs.clone(),
            Vec::new(),
        )));
        s.add_param(Box::new(ParamList::new(
            "libraries.pinned_footprint_libs",
            pinned_footprint_libs.clone(),
            Vec::new(),
        )));
        s.add_param(Box::new(ParamList::new(
            "pcbnew.find_by_properties.recent_queries",
            find_by_properties_queries.clone(),
            Vec::new(),
        )));
        s.add_param(Box::new(ParamPathList::new(
            "cvpcb.equivalence_files",
            equivalence_files.clone(),
            Vec::new(),
        )));
        s.add_param(Box::new(ParamPath::new(
            "pcbnew.page_layout_descr_file",
            board_drawing_sheet_file.clone(),
            "",
        )));
        s.add_param(Box::new(ParamPath::new(
            "pcbnew.last_paths.netlist",
            pcb_last_path_netlist.clone(),
            "",
        )));
        s.add_param(Box::new(ParamPath::new(
            "pcbnew.last_paths.idf",
            pcb_last_path_idf.clone(),
            "",
        )));
        s.add_param(Box::new(ParamPath::new(
            "pcbnew.last_paths.vrml",
            pcb_last_path_vrml.clone(),
            "",
        )));
        s.add_param(Box::new(ParamPath::new(
            "pcbnew.last_paths.specctra_dsn",
            pcb_last_path_specctra_dsn.clone(),
            "",
        )));
        s.add_param(Box::new(ParamPath::new(
            "pcbnew.last_paths.plot",
            pcb_last_path_plot.clone(),
            "",
        )));
        s.add_param(Box::new(Param::new(
            "schematic.legacy_lib_dir",
            legacy_lib_dir.clone(),
            String::new(),
        )));

        // schematic.legacy_lib_list (PARAM_LAMBDA<nlohmann::json>)
        {
            let getter = legacy_lib_names.clone();
            let setter = legacy_lib_names.clone();

            s.add_param(Box::new(ParamLambda::<Value>::new(
                "schematic.legacy_lib_list",
                Box::new(move || -> Value {
                    Value::Array(
                        getter.with(|v| v.iter().map(|s| Value::String(s.clone())).collect()),
                    )
                }),
                Box::new(move |json: Value| {
                    let Value::Array(arr) = &json else { return };

                    if arr.is_empty() {
                        return;
                    }

                    setter.update(|names| {
                        names.clear();

                        for entry in arr {
                            if let Some(s) = entry.as_str() {
                                names.push(s.to_owned());
                            }
                        }
                    });
                }),
                Value::Null,
            )));
        }

        // schematic.bus_aliases (PARAM_LAMBDA<nlohmann::json>)
        {
            let getter = bus_aliases.clone();
            let setter = bus_aliases.clone();

            s.add_param(Box::new(ParamLambda::<Value>::new(
                "schematic.bus_aliases",
                Box::new(move || -> Value {
                    let mut obj = Map::new();

                    getter.with(|aliases| {
                        for (name, members) in aliases {
                            obj.insert(
                                name.clone(),
                                Value::Array(
                                    members.iter().map(|m| Value::String(m.clone())).collect(),
                                ),
                            );
                        }
                    });

                    Value::Object(obj)
                }),
                Box::new(move |json: Value| {
                    let Value::Object(obj) = &json else { return };

                    if obj.is_empty() {
                        return;
                    }

                    setter.update(|aliases| {
                        aliases.clear();

                        for (key, members_json) in obj {
                            let Value::Array(arr) = members_json else {
                                continue;
                            };

                            let mut members = Vec::new();

                            for entry in arr {
                                if let Some(member) = entry.as_str() {
                                    let member = member.trim();

                                    if !member.is_empty() {
                                        members.push(member.to_owned());
                                    }
                                }
                            }

                            let name = key.trim();

                            if !name.is_empty() {
                                aliases.insert(name.to_owned(), members);
                            }
                        }
                    });
                }),
                Value::Null,
            )));
        }

        for (path, setting) in [
            ("board.ipc2581.internal_id", &ip2581_bom.id),
            ("board.ipc2581.mpn", &ip2581_bom.mpn),
            ("board.ipc2581.mfg", &ip2581_bom.mfg),
            ("board.ipc2581.distpn", &ip2581_bom.dist_pn),
            ("board.ipc2581.dist", &ip2581_bom.dist),
            ("board.ipc2581.bom_rev", &ip2581_bom.bom_rev),
            ("board.ipc2581.sch_revision", &ip2581_bom.sch_revision),
        ] {
            s.add_param(Box::new(Param::new(path, setting.clone(), String::new())));
        }

        // registerMigration( 1, 2, migrateSchema1To2 ) — layer presets to v9 layers
        {
            let migrated = was_migrated.clone();
            s.register_migration(
                1,
                2,
                Box::new(move |internals: &mut JsonSettingsInternals| {
                    if let Some(Value::Array(presets)) = internals.at_path_mut("board.layer_presets")
                    {
                        for entry in presets.iter_mut() {
                            migrate_to_v9_layers(entry);
                        }

                        migrated.set(true);
                    }

                    true
                }),
            );
        }

        // registerMigration( 2, 3, migrateSchema2To3 ) — named render layers
        {
            let migrated = was_migrated.clone();
            s.register_migration(
                2,
                3,
                Box::new(move |internals: &mut JsonSettingsInternals| {
                    if let Some(Value::Array(presets)) = internals.at_path_mut("board.layer_presets")
                    {
                        for entry in presets.iter_mut() {
                            migrate_to_named_render_layers(entry);
                        }

                        migrated.set(true);
                    }

                    true
                }),
            );
        }

        ProjectFile {
            settings: s,
            net_settings: NetSettings::new("net_settings"),
            sheets,
            top_level_sheets,
            boards,
            text_vars,
            pinned_symbol_libs,
            pinned_footprint_libs,
            find_by_properties_queries,
            equivalence_files,
            board_drawing_sheet_file,
            pcb_last_path_netlist,
            pcb_last_path_idf,
            pcb_last_path_vrml,
            pcb_last_path_specctra_dsn,
            pcb_last_path_plot,
            legacy_lib_dir,
            legacy_lib_names,
            bus_aliases,
            ip2581_bom,
            was_migrated,
        }
    }

    pub fn was_migrated(&self) -> bool {
        self.was_migrated.get()
    }

    /// `PROJECT_FILE::LoadFromFile` (string form): base load, then nested settings.
    pub fn load_from_string(&mut self, text: &str) -> Result<LoadResult, SettingsError> {
        let result = self.settings.load_from_string(text)?;

        // JSON_SETTINGS::LoadFromFile loads nested settings after Load().
        self.net_settings.load_from_parent(&self.settings);

        Ok(result)
    }

    pub fn load_from_file(&mut self, path: &Path) -> Result<LoadResult, SettingsError> {
        let text = std::fs::read_to_string(path)?;
        self.load_from_string(&text)
    }

    /// `PROJECT_FILE::SaveToFile` (string form): save nested settings into the parent
    /// document, then store and serialize.  Returns `None` when nothing changed and
    /// `force` is false.
    pub fn save_to_string(&mut self, force: bool) -> Option<String> {
        // Even if parameters were not modified, we should resave after migration
        let force = force || self.was_migrated.get();
        self.was_migrated.set(false);

        let nested_modified = self.net_settings.save_to_parent(&mut self.settings, false);

        if nested_modified {
            self.settings.set_modified(true);
        }

        self.settings.save_to_string(force)
    }

    pub fn save_to_file(&mut self, path: &Path, force: bool) -> Result<bool, SettingsError> {
        match self.save_to_string(force) {
            Some(text) => {
                std::fs::write(path, text)?;
                Ok(true)
            }
            None => Ok(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sheets_and_text_vars() {
        let doc = json!({
            "meta": { "version": 3 },
            "sheets": [
                ["f5d7a48d-4587-4550-a504-c505ca11d375", "Root"],
                ["00000000-0000-0000-0000-000047d80204", "child"]
            ],
            "text_variables": { "PROJECT_NAME": "demo" },
            "libraries": {
                "pinned_symbol_libs": ["epy"],
                "pinned_footprint_libs": []
            }
        });

        let mut pf = ProjectFile::new("demo");
        let result = pf.load_from_string(&doc.to_string()).unwrap();
        assert!(result.success);

        assert_eq!(
            pf.sheets.get(),
            vec![
                FileInfoPair {
                    uuid: "f5d7a48d-4587-4550-a504-c505ca11d375".into(),
                    name: "Root".into()
                },
                FileInfoPair {
                    uuid: "00000000-0000-0000-0000-000047d80204".into(),
                    name: "child".into()
                }
            ]
        );
        assert_eq!(
            pf.text_vars.with(|m| m.get("PROJECT_NAME").cloned()),
            Some("demo".to_owned())
        );
        assert_eq!(pf.pinned_symbol_libs.get(), vec!["epy".to_owned()]);
    }

    #[test]
    fn unknown_fields_round_trip() {
        let doc = json!({
            "meta": { "version": 3 },
            "sheets": [],
            "erc": { "rule_severities": { "bus_definition_conflict": "error" } },
            "board": { "design_settings": { "rules": { "min_clearance": 0.1 } } }
        });

        let mut pf = ProjectFile::new("demo");
        pf.load_from_string(&doc.to_string()).unwrap();

        let saved = pf.save_to_string(true).unwrap();
        let saved_doc: Value = serde_json::from_str(&saved).unwrap();

        assert_eq!(
            saved_doc["erc"]["rule_severities"]["bus_definition_conflict"],
            json!("error")
        );
        assert_eq!(
            saved_doc["board"]["design_settings"]["rules"]["min_clearance"],
            json!(0.1)
        );
    }

    #[test]
    fn text_variables_are_array_behavior() {
        // Keys deleted from the map must not be resurrected from the original file
        // (clear_unknown_keys semantics).
        let doc = json!({
            "meta": { "version": 3 },
            "text_variables": { "A": "1", "B": "2" }
        });

        let mut pf = ProjectFile::new("demo");
        pf.load_from_string(&doc.to_string()).unwrap();

        pf.text_vars.update(|m| {
            m.remove("A");
        });

        let saved = pf.save_to_string(true).unwrap();
        let saved_doc: Value = serde_json::from_str(&saved).unwrap();

        assert_eq!(saved_doc["text_variables"], json!({ "B": "2" }));
    }

    #[test]
    fn schema_1_to_3_migration_of_layer_presets() {
        let doc = json!({
            "meta": { "version": 1 },
            "board": {
                "layer_presets": [{
                    "name": "Fabrication",
                    "activeLayer": -2,
                    "layers": [0, 31, 44],
                    "renderLayers": [125, 144]
                }]
            }
        });

        let mut pf = ProjectFile::new("demo");
        let result = pf.load_from_string(&doc.to_string()).unwrap();
        assert!(result.success);
        assert!(result.migrated);
        assert!(pf.was_migrated());

        let presets = pf.settings.get_json("board.layer_presets").unwrap();
        assert_eq!(presets[0]["layers"], json!([0, 2, 25]));
        assert_eq!(presets[0]["renderLayers"], json!(["vias", "tracks"]));
        assert_eq!(pf.settings.get::<i32>("meta.version"), Some(3));
    }
}
