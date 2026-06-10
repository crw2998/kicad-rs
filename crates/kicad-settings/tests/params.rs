//! Unit tests for the parameter-binding framework: defaults, load-overrides-default,
//! store round trips, ResetToDefaults, and migration hook invocation order.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use serde_json::{json, Value};

use kicad_settings::json_settings::{JsonSettings, SettingsLoc};
use kicad_settings::parameters::{
    Param, ParamList, ParamMap, ParamPath, ParamScaled, ParamSet, ParamStringMap, Setting,
};

fn settings_with_version(version: i32) -> JsonSettings {
    JsonSettings::new("test", SettingsLoc::User, version)
}

#[test]
fn defaults_loaded_when_missing() {
    let mut s = settings_with_version(0);
    let int_val = Setting::new(0);
    let str_val = Setting::new(String::new());
    let list_val: Setting<Vec<i32>> = Setting::default();

    s.add_param(Box::new(Param::new("a.b", int_val.clone(), 42)));
    s.add_param(Box::new(Param::new(
        "a.c",
        str_val.clone(),
        "hello".to_owned(),
    )));
    s.add_param(Box::new(ParamList::new(
        "a.list",
        list_val.clone(),
        vec![1, 2, 3],
    )));

    s.load_from_string(r#"{ "meta": { "version": 0 } }"#).unwrap();

    assert_eq!(int_val.get(), 42);
    assert_eq!(str_val.get(), "hello");
    assert_eq!(list_val.get(), vec![1, 2, 3]);
}

#[test]
fn load_overrides_default() {
    let mut s = settings_with_version(0);
    let int_val = Setting::new(0);
    let dbl_val = Setting::new(0.0);

    s.add_param(Box::new(Param::new("x.y", int_val.clone(), 42)));
    s.add_param(Box::new(Param::new("x.z", dbl_val.clone(), 1.5)));

    s.load_from_string(r#"{ "meta": { "version": 0 }, "x": { "y": 7, "z": 2.25 } }"#)
        .unwrap();

    assert_eq!(int_val.get(), 7);
    assert_eq!(dbl_val.get(), 2.25);
}

#[test]
fn wrong_type_resets_to_default() {
    let mut s = settings_with_version(0);
    let int_val = Setting::new(0);
    s.add_param(Box::new(Param::new("x", int_val.clone(), 42)));

    s.load_from_string(r#"{ "meta": { "version": 0 }, "x": "not an int" }"#)
        .unwrap();

    assert_eq!(int_val.get(), 42);
}

#[test]
fn minmax_out_of_range_resets_to_default() {
    let mut s = settings_with_version(0);
    let int_val = Setting::new(0);
    s.add_param(Box::new(
        Param::new("x", int_val.clone(), 24).with_minmax(16, 64),
    ));

    s.load_from_string(r#"{ "meta": { "version": 0 }, "x": 65 }"#)
        .unwrap();
    assert_eq!(int_val.get(), 24);

    s.load_from_string(r#"{ "meta": { "version": 0 }, "x": 64 }"#)
        .unwrap();
    assert_eq!(int_val.get(), 64);
}

#[test]
fn store_round_trip() {
    let mut s = settings_with_version(0);
    let int_val = Setting::new(0);
    let list_val: Setting<Vec<String>> = Setting::default();
    let map_val: Setting<BTreeMap<String, i32>> = Setting::default();
    let set_val: Setting<BTreeSet<String>> = Setting::default();
    let path_val = Setting::new(String::new());

    s.add_param(Box::new(Param::new("v.int", int_val.clone(), 1)));
    s.add_param(Box::new(ParamList::new(
        "v.list",
        list_val.clone(),
        Vec::new(),
    )));
    s.add_param(Box::new(ParamMap::new(
        "v.map",
        map_val.clone(),
        BTreeMap::new(),
    )));
    s.add_param(Box::new(ParamSet::new(
        "v.set",
        set_val.clone(),
        BTreeSet::new(),
    )));
    s.add_param(Box::new(ParamPath::new("v.path", path_val.clone(), "")));

    int_val.set(99);
    list_val.set(vec!["a".into(), "b".into()]);
    map_val.set(BTreeMap::from([("k".to_owned(), 5)]));
    set_val.set(BTreeSet::from(["x".to_owned(), "y".to_owned()]));
    path_val.set(r"dir\sub\file".to_owned());

    let saved = s.save_to_string(true).unwrap();

    // Reload into a fresh settings object with the same params bound to new cells.
    let mut s2 = settings_with_version(0);
    let int2 = Setting::new(0);
    let list2: Setting<Vec<String>> = Setting::default();
    let map2: Setting<BTreeMap<String, i32>> = Setting::default();
    let set2: Setting<BTreeSet<String>> = Setting::default();
    let path2 = Setting::new(String::new());

    s2.add_param(Box::new(Param::new("v.int", int2.clone(), 1)));
    s2.add_param(Box::new(ParamList::new("v.list", list2.clone(), Vec::new())));
    s2.add_param(Box::new(ParamMap::new("v.map", map2.clone(), BTreeMap::new())));
    s2.add_param(Box::new(ParamSet::new("v.set", set2.clone(), BTreeSet::new())));
    s2.add_param(Box::new(ParamPath::new("v.path", path2.clone(), "")));

    s2.load_from_string(&saved).unwrap();

    assert_eq!(int2.get(), 99);
    assert_eq!(list2.get(), vec!["a".to_owned(), "b".to_owned()]);
    assert_eq!(map2.get(), BTreeMap::from([("k".to_owned(), 5)]));
    assert_eq!(set2.get(), BTreeSet::from(["x".to_owned(), "y".to_owned()]));
    // PARAM_PATH normalizes to forward slashes in the file
    assert_eq!(path2.get(), "dir/sub/file");

    let saved_doc: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved_doc["v"]["path"], json!("dir/sub/file"));
}

#[test]
fn scaled_param_scales_between_file_and_memory() {
    let mut s = settings_with_version(0);
    let val = Setting::new(0);
    // scale 0.1: file value = memory * 0.1
    s.add_param(Box::new(ParamScaled::new("x", val.clone(), 50, 0.1)));

    s.load_from_string(r#"{ "meta": { "version": 0 }, "x": 2.5 }"#)
        .unwrap();
    assert_eq!(val.get(), 25);

    val.set(70);
    let saved = s.save_to_string(true).unwrap();
    let doc: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(doc["x"], json!(7.0));

    // missing → default
    s.load_from_string(r#"{ "meta": { "version": 0 } }"#).unwrap();
    assert_eq!(val.get(), 50);
}

#[test]
fn reset_to_defaults() {
    let mut s = settings_with_version(0);
    let int_val = Setting::new(0);
    s.add_param(Box::new(Param::new("x", int_val.clone(), 42)));

    s.load_from_string(r#"{ "meta": { "version": 0 }, "x": 7 }"#)
        .unwrap();
    assert_eq!(int_val.get(), 7);

    s.reset_to_defaults();
    assert_eq!(int_val.get(), 42);
}

#[test]
fn string_map_array_behavior_clears_unknown_keys() {
    let mut s = settings_with_version(0);
    let map: Setting<BTreeMap<String, String>> = Setting::default();
    s.add_param(Box::new(ParamStringMap::new(
        "vars",
        map.clone(),
        BTreeMap::new(),
        true,
    )));

    s.load_from_string(r#"{ "meta": { "version": 0 }, "vars": { "A": "1", "B": "2" } }"#)
        .unwrap();
    assert_eq!(map.with(|m| m.len()), 2);

    map.update(|m| {
        m.remove("A");
    });

    let saved = s.save_to_string(true).unwrap();
    let doc: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(doc["vars"], json!({ "B": "2" }));
}

#[test]
fn migration_hooks_run_in_order() {
    let log: Rc<RefCell<Vec<(i32, i32)>>> = Rc::new(RefCell::new(Vec::new()));

    let mut s = settings_with_version(3);

    for (from, to) in [(0, 1), (1, 2), (2, 3)] {
        let log = Rc::clone(&log);
        s.register_migration(
            from,
            to,
            Box::new(move |_internals| {
                log.borrow_mut().push((from, to));
                true
            }),
        );
    }

    let result = s
        .load_from_string(r#"{ "meta": { "version": 0 } }"#)
        .unwrap();

    assert!(result.success);
    assert!(result.migrated);
    assert_eq!(*log.borrow(), vec![(0, 1), (1, 2), (2, 3)]);
    assert_eq!(s.get::<i32>("meta.version"), Some(3));

    // From an intermediate version only the tail of the chain runs.
    log.borrow_mut().clear();
    s.load_from_string(r#"{ "meta": { "version": 2 } }"#).unwrap();
    assert_eq!(*log.borrow(), vec![(2, 3)]);

    // Up-to-date documents trigger no migrators.
    log.borrow_mut().clear();
    let result = s
        .load_from_string(r#"{ "meta": { "version": 3 } }"#)
        .unwrap();
    assert!(!result.migrated);
    assert!(log.borrow().is_empty());
}

#[test]
fn migration_failure_stops_chain() {
    let mut s = settings_with_version(2);

    s.register_migration(0, 1, Box::new(|_| false));
    s.register_migration(
        1,
        2,
        Box::new(|_| panic!("must not run after a failed migration")),
    );

    let result = s
        .load_from_string(r#"{ "meta": { "version": 0 } }"#)
        .unwrap();

    // NOTE(kicad parity): C++ only logs migration failure; LoadFromFile still
    // returns success.
    assert!(result.success);
    assert!(!result.migrated);
    assert_eq!(s.get::<i32>("meta.version"), Some(0));
}

#[test]
fn missing_version_reports_failure_but_loads() {
    let mut s = settings_with_version(1);
    let val = Setting::new(0);
    s.add_param(Box::new(Param::new("x", val.clone(), 5)));

    let result = s.load_from_string(r#"{ "x": 9 }"#).unwrap();

    assert!(!result.success);
    assert_eq!(val.get(), 9);
}

#[test]
fn store_writes_schema_version() {
    let mut s = settings_with_version(4);
    s.load_from_string(r#"{ "meta": { "version": 4 } }"#).unwrap();
    let saved = s.save_to_string(true).unwrap();
    let doc: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(doc["meta"]["version"], json!(4));
}
