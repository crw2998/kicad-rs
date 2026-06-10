//! Port of a subset of `common/project/net_settings.cpp` (`NET_SETTINGS`), enough to
//! load the `net_settings` subtree of real `.kicad_pro` files: netclasses,
//! net colors, netclass label assignments, netclass patterns, and the full
//! 0→5 schema-migration chain.
//!
//! NOTE(kicad parity): the C++ code converts distance fields between millimeters /
//! mils in the file and integer internal units in memory (`pcbIUScale` /
//! `schIUScale`).  This port keeps the file units (f64 mm for board fields, integer
//! mils for schematic widths, mirroring the int round-trip the C++ scale performs).
//! Bus-membership pattern expansion (`ForEachBusMember`) is not ported; patterns are
//! kept verbatim.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::color4d::{Color4d, UNSPECIFIED};
use crate::json_settings::JsonSettings;
use crate::nested_settings::NestedSettings;
use crate::parameters::{ParamLambda, Setting, SettingsValue};
use crate::string_utils::convert_to_new_overbar_notation;

// const int netSettingsSchemaVersion = 5; // Tuning profile names
pub const NET_SETTINGS_SCHEMA_VERSION: i32 = 5;

/// Schematic IU per mil (schIUScale: 1 mil = 254 sch IU); used to mirror the C++
/// MilsToIU → IUToMils integer round-trip for wire/bus widths.
const SCH_IU_PER_MILS: f64 = 254.0;

/// Subset of `NETCLASS` carrying the fields serialized by NET_SETTINGS.
#[derive(Debug, Clone, PartialEq)]
pub struct NetClass {
    pub name: String,
    pub priority: i32,
    pub tuning_profile: String,
    pub schematic_color: Color4d,
    pub pcb_color: Color4d,
    /// Board fields, file units (mm).
    pub clearance: Option<f64>,
    pub track_width: Option<f64>,
    pub via_diameter: Option<f64>,
    pub via_drill: Option<f64>,
    pub microvia_diameter: Option<f64>,
    pub microvia_drill: Option<f64>,
    pub diff_pair_width: Option<f64>,
    pub diff_pair_gap: Option<f64>,
    pub diff_pair_via_gap: Option<f64>,
    /// Schematic fields, file units (mils, integer after the C++ IU round-trip).
    pub wire_width: Option<i32>,
    pub bus_width: Option<i32>,
    pub line_style: Option<i32>,
}

impl NetClass {
    pub fn new(name: &str) -> Self {
        NetClass {
            name: name.to_owned(),
            priority: -1, // NETCLASS ctor: SetPriority( -1 )
            tuning_profile: String::new(),
            schematic_color: UNSPECIFIED,
            pcb_color: UNSPECIFIED,
            clearance: None,
            track_width: None,
            via_diameter: None,
            via_drill: None,
            microvia_diameter: None,
            microvia_drill: None,
            diff_pair_width: None,
            diff_pair_gap: None,
            diff_pair_via_gap: None,
            wire_width: None,
            bus_width: None,
            line_style: None,
        }
    }

    /// The default netclass as constructed by `NET_SETTINGS` (priority INT_MAX) with
    /// `NETCLASS( name, aInitWithDefaults = true )` field defaults (netclass.cpp).
    pub fn default_class() -> Self {
        NetClass {
            priority: i32::MAX,
            clearance: Some(0.2),
            via_diameter: Some(0.6),
            via_drill: Some(0.3),
            microvia_diameter: Some(0.3),
            microvia_drill: Some(0.1),
            track_width: Some(0.2),
            diff_pair_width: Some(0.2),
            diff_pair_gap: Some(0.25),
            diff_pair_via_gap: Some(0.25),
            wire_width: Some(6),
            bus_width: Some(12),
            line_style: Some(0),
            ..NetClass::new("Default")
        }
    }

    pub fn is_default(&self) -> bool {
        self.name == "Default"
    }

    /// `readNetClass` lambda in the NET_SETTINGS constructor.
    fn from_entry(entry: &Map<String, Value>) -> Option<NetClass> {
        let name = entry.get("name")?.as_str()?;
        let mut nc = NetClass::new(name);

        if let Some(p) = entry.get("priority").and_then(Value::as_f64) {
            nc.priority = p as i32; // get<int> truncates floats
        }

        if let Some(t) = entry.get("tuning_profile").and_then(Value::as_str) {
            nc.tuning_profile = t.to_owned();
        }

        let get_mm = |key: &str| -> Option<f64> {
            entry.get(key).and_then(|v| {
                if v.is_number() {
                    v.as_f64()
                } else {
                    None
                }
            })
        };

        nc.clearance = get_mm("clearance");
        nc.track_width = get_mm("track_width");
        nc.via_diameter = get_mm("via_diameter");
        nc.via_drill = get_mm("via_drill");
        nc.microvia_diameter = get_mm("microvia_diameter");
        nc.microvia_drill = get_mm("microvia_drill");
        nc.diff_pair_width = get_mm("diff_pair_width");
        nc.diff_pair_gap = get_mm("diff_pair_gap");
        nc.diff_pair_via_gap = get_mm("diff_pair_via_gap");

        // getInSchUnits → MilsToIU → ... → IUToMils (integer mils round-trip)
        let get_mils = |key: &str| -> Option<i32> {
            entry.get(key).and_then(|v| {
                if v.is_number() {
                    v.as_f64()
                        .map(|mils| ((mils * SCH_IU_PER_MILS).round() / SCH_IU_PER_MILS) as i32)
                } else {
                    None
                }
            })
        };

        nc.wire_width = get_mils("wire_width");
        nc.bus_width = get_mils("bus_width");

        if let Some(ls) = entry.get("line_style").and_then(Value::as_f64) {
            nc.line_style = Some(ls as i32);
        }

        if let Some(c) = entry.get("pcb_color").and_then(Value::as_str) {
            nc.pcb_color = Color4d::from_wx_string_or_default(c);
        }

        if let Some(c) = entry.get("schematic_color").and_then(Value::as_str) {
            nc.schematic_color = Color4d::from_wx_string_or_default(c);
        }

        Some(nc)
    }

    /// `saveNetclass` lambda in the NET_SETTINGS constructor.
    fn to_entry(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("name".into(), Value::String(self.name.clone()));
        obj.insert("priority".into(), Value::from(self.priority));
        obj.insert(
            "schematic_color".into(),
            self.schematic_color.to_json(),
        );
        obj.insert("pcb_color".into(), self.pcb_color.to_json());
        obj.insert(
            "tuning_profile".into(),
            Value::String(self.tuning_profile.clone()),
        );

        let mut save_mm = |key: &str, value: Option<f64>| {
            if let Some(v) = value {
                obj.insert(key.into(), f64::to_json(&v));
            }
        };

        save_mm("clearance", self.clearance);
        save_mm("track_width", self.track_width);
        save_mm("via_diameter", self.via_diameter);
        save_mm("via_drill", self.via_drill);
        save_mm("microvia_diameter", self.microvia_diameter);
        save_mm("microvia_drill", self.microvia_drill);
        save_mm("diff_pair_width", self.diff_pair_width);
        save_mm("diff_pair_gap", self.diff_pair_gap);
        save_mm("diff_pair_via_gap", self.diff_pair_via_gap);

        if let Some(v) = self.wire_width {
            obj.insert("wire_width".into(), Value::from(v));
        }

        if let Some(v) = self.bus_width {
            obj.insert("bus_width".into(), Value::from(v));
        }

        if let Some(v) = self.line_style {
            obj.insert("line_style".into(), Value::from(v));
        }

        Value::Object(obj)
    }
}

pub struct NetSettings {
    pub nested: NestedSettings,
    pub default_netclass: Setting<NetClass>,
    /// Non-default netclasses by name (C++ `std::map` ordering ⇒ `BTreeMap`).
    pub netclasses: Setting<BTreeMap<String, NetClass>>,
    pub net_colors: Setting<BTreeMap<String, Color4d>>,
    pub net_chain_classes: Setting<BTreeMap<String, String>>,
    pub netclass_label_assignments: Setting<BTreeMap<String, BTreeSet<String>>>,
    /// (pattern, netclass) pairs, file order preserved.
    pub netclass_patterns: Setting<Vec<(String, String)>>,
}

impl Default for NetSettings {
    fn default() -> Self {
        Self::new("net_settings")
    }
}

impl NetSettings {
    pub fn new(path: &str) -> Self {
        let mut nested = NestedSettings::new("net_settings", NET_SETTINGS_SCHEMA_VERSION, path);

        let default_netclass = Setting::new(NetClass::default_class());
        let netclasses: Setting<BTreeMap<String, NetClass>> = Setting::default();
        let net_colors: Setting<BTreeMap<String, Color4d>> = Setting::default();
        let net_chain_classes: Setting<BTreeMap<String, String>> = Setting::default();
        let netclass_label_assignments: Setting<BTreeMap<String, BTreeSet<String>>> =
            Setting::default();
        let netclass_patterns: Setting<Vec<(String, String)>> = Setting::default();

        // "classes"
        {
            let g_default = default_netclass.clone();
            let g_classes = netclasses.clone();
            let s_default = default_netclass.clone();
            let s_classes = netclasses.clone();

            nested.settings.add_param(Box::new(ParamLambda::<Value>::new(
                "classes",
                Box::new(move || -> Value {
                    let mut arr = vec![g_default.with(NetClass::to_entry)];

                    g_classes.with(|map| {
                        for nc in map.values() {
                            arr.push(nc.to_entry());
                        }
                    });

                    Value::Array(arr)
                }),
                Box::new(move |json: Value| {
                    let Value::Array(arr) = json else {
                        return;
                    };

                    s_classes.update(|map| map.clear());

                    for entry in &arr {
                        let Value::Object(obj) = entry else {
                            continue;
                        };

                        if !obj.contains_key("name") {
                            continue;
                        }

                        if let Some(nc) = NetClass::from_entry(obj) {
                            if nc.is_default() {
                                s_default.set(nc);
                            } else {
                                s_classes.update(|map| {
                                    map.insert(nc.name.clone(), nc.clone());
                                });
                            }
                        }
                    }
                }),
                Value::Null,
            )));
        }

        // "net_colors"
        {
            let getter = net_colors.clone();
            let setter = net_colors.clone();

            nested.settings.add_param(Box::new(ParamLambda::<Value>::new(
                "net_colors",
                Box::new(move || -> Value {
                    // NOTE(kicad parity): C++ `nlohmann::json ret = {}` starts as
                    // null, so an empty map serializes as null, not {}.
                    if getter.with(|map| map.is_empty()) {
                        return Value::Null;
                    }

                    let mut obj = Map::new();

                    getter.with(|map| {
                        for (name, color) in map {
                            obj.insert(name.clone(), color.to_json());
                        }
                    });

                    Value::Object(obj)
                }),
                Box::new(move |json: Value| {
                    let Value::Object(obj) = json else {
                        return;
                    };

                    setter.update(|map| {
                        map.clear();

                        for (key, val) in &obj {
                            if let Some(color) = Color4d::from_json(val) {
                                map.insert(key.clone(), color);
                            }
                        }
                    });
                }),
                Value::Null,
            )));
        }

        // "net_chain_classes"
        {
            let getter = net_chain_classes.clone();
            let setter = net_chain_classes.clone();

            nested.settings.add_param(Box::new(ParamLambda::<Value>::new(
                "net_chain_classes",
                Box::new(move || -> Value {
                    let mut obj = Map::new();

                    getter.with(|map| {
                        for (chain, class) in map {
                            obj.insert(chain.clone(), Value::String(class.clone()));
                        }
                    });

                    Value::Object(obj)
                }),
                Box::new(move |json: Value| {
                    let Value::Object(obj) = json else {
                        return;
                    };

                    setter.update(|map| {
                        map.clear();

                        for (key, val) in &obj {
                            if let Some(class) = val.as_str() {
                                if !class.is_empty() {
                                    map.insert(key.clone(), class.to_owned());
                                }
                            }
                        }
                    });
                }),
                Value::Null,
            )));
        }

        // "netclass_assignments"
        {
            let getter = netclass_label_assignments.clone();
            let setter = netclass_label_assignments.clone();

            nested.settings.add_param(Box::new(ParamLambda::<Value>::new(
                "netclass_assignments",
                Box::new(move || -> Value {
                    // NOTE(kicad parity): empty map serializes as null (see above).
                    if getter.with(|map| map.is_empty()) {
                        return Value::Null;
                    }

                    let mut obj = Map::new();

                    getter.with(|map| {
                        for (net, classes) in map {
                            let arr: Vec<Value> = classes
                                .iter()
                                .map(|c| Value::String(c.clone()))
                                .collect();
                            obj.insert(net.clone(), Value::Array(arr));
                        }
                    });

                    Value::Object(obj)
                }),
                Box::new(move |json: Value| {
                    let Value::Object(obj) = json else {
                        return;
                    };

                    setter.update(|map| {
                        map.clear();

                        for (key, val) in &obj {
                            let Value::Array(arr) = val else { continue };

                            for class in arr {
                                if let Some(name) = class.as_str() {
                                    map.entry(key.clone())
                                        .or_default()
                                        .insert(name.to_owned());
                                }
                            }
                        }
                    });
                }),
                Value::Null,
            )));
        }

        // "netclass_patterns"
        {
            let getter = netclass_patterns.clone();
            let setter = netclass_patterns.clone();

            nested.settings.add_param(Box::new(ParamLambda::<Value>::new(
                "netclass_patterns",
                Box::new(move || -> Value {
                    let arr: Vec<Value> = getter.with(|patterns| {
                        patterns
                            .iter()
                            .map(|(pattern, netclass)| {
                                let mut obj = Map::new();
                                obj.insert("pattern".into(), Value::String(pattern.clone()));
                                obj.insert("netclass".into(), Value::String(netclass.clone()));
                                Value::Object(obj)
                            })
                            .collect()
                    });

                    Value::Array(arr)
                }),
                Box::new(move |json: Value| {
                    let Value::Array(arr) = json else {
                        return;
                    };

                    setter.update(|patterns| {
                        patterns.clear();

                        for entry in &arr {
                            let Value::Object(obj) = entry else { continue };
                            let pattern = obj.get("pattern").and_then(Value::as_str);
                            let netclass = obj.get("netclass").and_then(Value::as_str);

                            if let (Some(p), Some(n)) = (pattern, netclass) {
                                // NOTE(kicad parity): C++ expands bus member patterns
                                // here (ForEachBusMember); we keep them verbatim.
                                patterns.push((p.to_owned(), n.to_owned()));
                            }
                        }
                    });
                }),
                Value::Null,
            )));
        }

        nested
            .settings
            .register_migration(0, 1, Box::new(migrate_schema_0_to_1));
        nested
            .settings
            .register_migration(1, 2, Box::new(|_| true));
        nested
            .settings
            .register_migration(2, 3, Box::new(migrate_schema_2_to_3));
        nested
            .settings
            .register_migration(3, 4, Box::new(migrate_schema_3_to_4));
        nested
            .settings
            .register_migration(4, 5, Box::new(migrate_schema_4_to_5));

        NetSettings {
            nested,
            default_netclass,
            netclasses,
            net_colors,
            net_chain_classes,
            netclass_label_assignments,
            netclass_patterns,
        }
    }

    pub fn load_from_parent(&mut self, parent: &JsonSettings) -> bool {
        self.nested.load_from_parent(parent)
    }

    pub fn save_to_parent(&mut self, parent: &mut JsonSettings, force: bool) -> bool {
        self.nested.save_to_parent(parent, force)
    }
}

use crate::json_settings::JsonSettingsInternals;

/// Schema 0 → 1: convert netclass member nets to the new overbar syntax.
fn migrate_schema_0_to_1(internals: &mut JsonSettingsInternals) -> bool {
    if let Some(Value::Array(classes)) = internals.at_path_mut("classes") {
        for netclass in classes.iter_mut() {
            let Some(Value::Array(nets)) = netclass.get_mut("nets") else {
                continue;
            };

            for net in nets.iter_mut() {
                if let Some(s) = net.as_str() {
                    *net = Value::String(convert_to_new_overbar_notation(s));
                }
                // C++ get<wxString> would throw on non-strings; corpus nets are
                // always strings.
            }
        }
    }

    true
}

/// Schema 2 → 3: netclass `nets` membership lists become `netclass_patterns`.
fn migrate_schema_2_to_3(internals: &mut JsonSettingsInternals) -> bool {
    let mut patterns: Vec<Value> = Vec::new();

    if let Some(Value::Array(classes)) = internals.get_path("classes") {
        for netclass in classes {
            let name = netclass.get("name").and_then(Value::as_str);
            let nets = netclass.get("nets").and_then(Value::as_array);

            if let (Some(name), Some(nets)) = (name, nets) {
                for net in nets {
                    let Some(net) = net.as_str() else {
                        return false; // get<wxString> throws → migration fails
                    };

                    let mut obj = Map::new();
                    obj.insert("pattern".into(), Value::String(net.to_owned()));
                    obj.insert("netclass".into(), Value::String(name.to_owned()));
                    patterns.push(Value::Object(obj));
                }
            }
        }
    } else {
        return true;
    }

    internals
        .set_path("netclass_patterns", Value::Array(patterns))
        .is_ok()
}

/// Schema 3 → 4: add priorities; netclass assignments become lists.
fn migrate_schema_3_to_4(internals: &mut JsonSettingsInternals) -> bool {
    if let Some(Value::Array(classes)) = internals.at_path_mut("classes") {
        let mut priority = 0;

        for netclass in classes.iter_mut() {
            let Some(name) = netclass.get("name").and_then(Value::as_str) else {
                // C++ operator[]("name").get<wxString>() throws here
                return false;
            };

            if name == "Default" {
                netclass["priority"] = Value::from(i32::MAX);
            } else {
                netclass["priority"] = Value::from(priority);
                priority += 1;
            }
        }
    }

    if let Some(Value::Object(assignments)) = internals.get_path("netclass_assignments").cloned() {
        let mut migrated = Map::new();

        for (key, value) in &assignments {
            let Some(class) = value.as_str() else {
                return false; // get<wxString> throws
            };

            let arr = if class.is_empty() {
                Vec::new()
            } else {
                vec![value.clone()]
            };

            migrated.insert(key.clone(), Value::Array(arr));
        }

        if internals
            .set_path("netclass_assignments", Value::Object(migrated))
            .is_err()
        {
            return false;
        }
    }

    true
}

/// Schema 4 → 5: add (empty) tuning profile name field to netclasses.
fn migrate_schema_4_to_5(internals: &mut JsonSettingsInternals) -> bool {
    if let Some(Value::Array(classes)) = internals.at_path_mut("classes") {
        for netclass in classes.iter_mut() {
            netclass["tuning_profile"] = Value::String(String::new());
        }
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json_settings::SettingsLoc;
    use serde_json::json;

    fn parent_with_net_settings(ns: Value) -> JsonSettings {
        let mut parent = JsonSettings::new("proj", SettingsLoc::Project, 3);
        let doc = json!({ "meta": { "version": 3 }, "net_settings": ns });
        parent.load_from_string(&doc.to_string()).unwrap();
        parent
    }

    #[test]
    fn loads_netclasses() {
        let parent = parent_with_net_settings(json!({
            "meta": { "version": 5 },
            "classes": [
                {
                    "name": "Default",
                    "priority": 2147483647,
                    "clearance": 0.15,
                    "track_width": 0.2,
                    "via_drill": 0.4,
                    "wire_width": 6,
                    "bus_width": 12,
                    "line_style": 0,
                    "pcb_color": "rgba(0, 0, 0, 0.000)",
                    "schematic_color": "rgba(0, 0, 0, 0.000)",
                    "tuning_profile": ""
                },
                { "name": "POWER", "priority": 0, "track_width": 0.4 }
            ]
        }));

        let mut ns = NetSettings::new("net_settings");
        assert!(ns.load_from_parent(&parent));

        let def = ns.default_netclass.get();
        assert_eq!(def.priority, i32::MAX);
        assert_eq!(def.clearance, Some(0.15));
        assert_eq!(def.track_width, Some(0.2));
        assert_eq!(def.via_drill, Some(0.4));
        assert_eq!(def.wire_width, Some(6));
        assert_eq!(def.pcb_color, UNSPECIFIED);

        let power = ns.netclasses.with(|m| m.get("POWER").cloned()).unwrap();
        assert_eq!(power.priority, 0);
        assert_eq!(power.track_width, Some(0.4));
    }

    #[test]
    fn migration_chain_0_to_5() {
        let parent = parent_with_net_settings(json!({
            "meta": { "version": 0 },
            "classes": [
                { "name": "Default", "nets": [] },
                { "name": "CLASS1", "nets": ["~RESET", "NET2"] }
            ],
            "netclass_assignments": { "NET2": "CLASS1", "NET3": "" }
        }));

        let mut ns = NetSettings::new("net_settings");
        assert!(ns.load_from_parent(&parent));

        // 2 → 3 created patterns from nets, with 0 → 1 overbar conversion applied
        assert_eq!(
            ns.netclass_patterns.get(),
            vec![
                ("~{RESET}".to_owned(), "CLASS1".to_owned()),
                ("NET2".to_owned(), "CLASS1".to_owned())
            ]
        );

        // 3 → 4 priorities
        assert_eq!(ns.default_netclass.get().priority, i32::MAX);
        assert_eq!(
            ns.netclasses.with(|m| m["CLASS1"].priority),
            0
        );

        // 3 → 4 assignment lists
        let assignments = ns.netclass_label_assignments.get();
        assert!(assignments["NET2"].contains("CLASS1"));
        assert!(!assignments.contains_key("NET3") || assignments["NET3"].is_empty());

        // 4 → 5 tuning profile
        assert_eq!(ns.default_netclass.get().tuning_profile, "");
        assert_eq!(
            ns.nested.settings.get::<i32>("meta.version"),
            Some(NET_SETTINGS_SCHEMA_VERSION)
        );
    }
}
