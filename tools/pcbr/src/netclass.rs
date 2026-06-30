//! `pcbr netclass` — create/edit a net class and assign nets, in the board's
//! sibling `.kicad_pro` project file.
//!
//! Net classes are a FIRST-CLASS KiCad concept that lives in the **project**,
//! not the board: `NET_SETTINGS` (`common/project/net_settings.cpp`) serializes
//! to the `.kicad_pro` file, and `BOARD_DESIGN_SETTINGS` references it by
//! `shared_ptr`. pcbr therefore does NOT invent a net-class format — it drives
//! the ported [`kicad_settings::net_settings::NetSettings`] (the port of
//! `project/net_settings`), reading any existing `.kicad_pro` and writing the
//! `net_settings` subtree back via the same serializer KiCad uses. The DRC and
//! PNS layers then read that same project JSON (see `metrics::run_drc` and
//! `route.rs`), so the class binds in both.
//!
//! The deprecated board-file `(net_class …)` block is intentionally NOT used:
//! the `.kicad_pcb` writer drops it, so it cannot round-trip.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use kicad_settings::json_settings::{JsonSettings, SettingsLoc};
use kicad_settings::net_settings::{NetClass, NetSettings};

use crate::load::die;

/// The sibling `.kicad_pro` for a board path: same stem, `.kicad_pro`
/// extension. `foo/bar.kicad_pcb` → `foo/bar.kicad_pro`. A path without the
/// `.kicad_pcb` extension just gets `.kicad_pro` appended on its stem.
pub(crate) fn project_path_for(board_path: &str) -> PathBuf {
    let p = Path::new(board_path);
    p.with_extension("kicad_pro")
}

/// Locate and load the board's sibling `.kicad_pro` as a `serde_json::Value`,
/// or `None` if there is no sibling project file. This is the project JSON the
/// DRC engine (`run_all_drc(board, Some(project), …)`) and the PNS world build
/// read net classes / design-rule overrides from. A present-but-unparseable
/// `.kicad_pro` is a hard error (fail loud — a corrupt project is a bug, not a
/// "no classes" fallback).
pub(crate) fn load_sibling_project(board_path: &str) -> Option<Value> {
    let project_path = project_path_for(board_path);
    if !project_path.exists() {
        return None;
    }
    let text = std::fs::read_to_string(&project_path)
        .unwrap_or_else(|e| die(&format!("read {}: {e}", project_path.display())));
    let value = serde_json::from_str(&text)
        .unwrap_or_else(|e| die(&format!("parse {}: {e}", project_path.display())));
    Some(value)
}

/// Load the parent `JsonSettings` (the `.kicad_pro`) for a board: read the
/// sibling file if it exists, else seed a minimal project document. The schema
/// version 3 mirrors a freshly created KiCad project file.
fn load_or_seed_project(project_path: &Path) -> JsonSettings {
    let mut parent = JsonSettings::new(
        &project_path.to_string_lossy(),
        SettingsLoc::Project,
        3,
    );
    if project_path.exists() {
        let text = std::fs::read_to_string(project_path)
            .unwrap_or_else(|e| die(&format!("read {}: {e}", project_path.display())));
        parent
            .load_from_string(&text)
            .unwrap_or_else(|e| die(&format!("parse {}: {e:?}", project_path.display())));
    } else {
        // A minimal project document — just enough for NET_SETTINGS to attach
        // its `net_settings` subtree. The version field is required by the
        // loader; everything else KiCad would add is optional for our purposes.
        parent
            .load_from_string(r#"{"meta":{"version":3}}"#)
            .unwrap_or_else(|e| die(&format!("seed project doc: {e:?}")));
    }
    parent
}

/// Seed (upsert) the **Default** net class's via diameter+drill in the board's
/// sibling `.kicad_pro`, creating the project file if absent. This is the
/// KiCad-faithful way to persist a board's operational via size: KiCad keeps via
/// sizing in the project's `NET_SETTINGS` (not the `.kicad_pcb`), and the pcbr
/// route/`via`/DRC paths all read the sibling project. So after
/// `init --fab jlcpcb` writes Default via = 0.6/0.3 here, every later
/// `route`/`via` resolves a fab-legal via (`resolve_via_size`'s net-class branch)
/// even though the board file itself records no via list. Mirrors the `netclass`
/// command's Default-class edit but without the CLI report.
pub(crate) fn seed_default_class_via(board_path: &str, via_size_mm: f64, via_drill_mm: f64) {
    let project_path = project_path_for(board_path);

    // EXISTING project: do a TARGETED edit of just the Default class's via in the
    // on-disk project JSON. Regenerating `net_settings` from a partial in-memory
    // `NetSettings` model would risk dropping a sibling class (e.g. `Power`) or the
    // `netclass_assignments`, so we never round-trip an existing project through the
    // model here — we only overwrite the Default class's `via_diameter`/`via_drill`
    // and leave every other class, all assignments, and any other key intact.
    if project_path.exists() {
        // Edit the on-disk project JSON DIRECTLY (serde_json::Value round-trips the
        // whole document) and re-serialize it ourselves — never through the lossy
        // `JsonSettings` model, whose `save_to_string` regenerates `net_settings`
        // from a partial typed view and so drops sibling classes (e.g. `Power`) and
        // `netclass_assignments`. pcbr already reads `.kicad_pro` as raw
        // `serde_json::Value` (`load_sibling_project`), so this is fully compatible.
        let text = std::fs::read_to_string(&project_path)
            .unwrap_or_else(|e| die(&format!("read {}: {e}", project_path.display())));
        let mut doc: Value = serde_json::from_str(&text)
            .unwrap_or_else(|e| die(&format!("parse {}: {e}", project_path.display())));

        if set_default_class_via_in_doc(&mut doc, via_size_mm, via_drill_mm) {
            let out = serde_json::to_string_pretty(&doc)
                .unwrap_or_else(|e| die(&format!("serialize {}: {e}", project_path.display())));
            std::fs::write(&project_path, out + "\n")
                .unwrap_or_else(|e| die(&format!("write {}: {e}", project_path.display())));
            return;
        }
        // Fall through: an existing project with no `net_settings.classes` Default
        // entry (unusual / hand-truncated) — synthesize one via the model below,
        // which still PRESERVES the existing classes/assignments it loads.
    }

    // No project file yet (fresh `init`), or an existing one lacking a Default
    // class: build/extend `net_settings` via the model and set the Default via.
    let mut parent = load_or_seed_project(&project_path);
    let mut ns = NetSettings::new("net_settings");
    ns.load_from_parent(&parent);

    let mut nc = ns.default_netclass.get();
    nc.via_diameter = Some(via_size_mm);
    nc.via_drill = Some(via_drill_mm);
    ns.default_netclass.set(nc);

    ns.save_to_parent(&mut parent, true);
    let text = parent
        .save_to_string(true)
        .unwrap_or_else(|| die("nothing to write to .kicad_pro"));
    std::fs::write(&project_path, &text)
        .unwrap_or_else(|e| die(&format!("write {}: {e}", project_path.display())));
}

/// Set the `via_diameter`/`via_drill` (mm) of the `net_settings.classes` entry
/// named `Default` in a project document, in place. Returns `false` (touching
/// nothing) when the document has no `net_settings.classes` array or no `Default`
/// entry — the targeted edit is a pure overwrite of those two fields, preserving
/// every other class, the `netclass_assignments`, and all other keys verbatim.
fn set_default_class_via_in_doc(doc: &mut Value, via_size_mm: f64, via_drill_mm: f64) -> bool {
    let Some(classes) = doc
        .get_mut("net_settings")
        .and_then(Value::as_object_mut)
        .and_then(|ns| ns.get_mut("classes"))
        .and_then(Value::as_array_mut)
    else {
        return false;
    };

    for entry in classes.iter_mut() {
        if entry.get("name").and_then(Value::as_str) != Some("Default") {
            continue;
        }
        if let Some(obj) = entry.as_object_mut() {
            obj.insert("via_diameter".into(), Value::from(via_size_mm));
            obj.insert("via_drill".into(), Value::from(via_drill_mm));
            return true;
        }
    }
    false
}

/// `pcbr netclass` — upsert a net class and (optionally) assign nets to it in
/// the board's sibling `.kicad_pro`.
///
/// `--class NAME` names the class (the special name `Default` edits the default
/// class in place). `--width`/`--clearance`/`--via-size`/`--via-drill` set the
/// class fields (mm); omitted fields are left untouched on an existing class.
/// `--nets A,B,C` records an explicit net-name → class assignment (the KiCad
/// label-assignment form) — the most direct binding, equivalent to picking the
/// class on a net in the Net Inspector. Reports `{classes:[…],assignments:{…}}`.
#[allow(clippy::too_many_arguments)]
pub fn netclass(
    board_path: &str,
    class_name: &str,
    width_mm: Option<f64>,
    clearance_mm: Option<f64>,
    via_size_mm: Option<f64>,
    via_drill_mm: Option<f64>,
    nets: Option<&str>,
    as_json: bool,
) {
    let project_path = project_path_for(board_path);
    let mut parent = load_or_seed_project(&project_path);

    let mut ns = NetSettings::new("net_settings");
    ns.load_from_parent(&parent);

    // Upsert the named class. `Default` edits the default class; any other name
    // is created if absent (priority 0, KiCad's first non-default priority) or
    // edited in place. Only the fields the caller passed are overwritten.
    let apply_fields = |nc: &mut NetClass| {
        if let Some(w) = width_mm {
            nc.track_width = Some(w);
        }
        if let Some(c) = clearance_mm {
            nc.clearance = Some(c);
        }
        if let Some(v) = via_size_mm {
            nc.via_diameter = Some(v);
        }
        if let Some(d) = via_drill_mm {
            nc.via_drill = Some(d);
        }
    };

    if class_name == "Default" {
        let mut nc = ns.default_netclass.get();
        apply_fields(&mut nc);
        ns.default_netclass.set(nc);
    } else {
        ns.netclasses.update(|map| {
            let nc = map
                .entry(class_name.to_string())
                .or_insert_with(|| {
                    let mut fresh = NetClass::new(class_name);
                    fresh.priority = 0; // KiCad's first non-default priority.
                    fresh
                });
            apply_fields(nc);
        });
    }

    // Net assignments (the label-assignment form). Each named net gets the class
    // added to its assignment set (KiCad keeps a *set* per net). Assigning to a
    // net does not remove other classes already on it.
    if let Some(spec) = nets {
        let names: Vec<String> = spec
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if !names.is_empty() {
            ns.netclass_label_assignments.update(|map| {
                for net in &names {
                    map.entry(net.clone())
                        .or_default()
                        .insert(class_name.to_string());
                }
            });
        }
    }

    // Persist: merge the net_settings subtree back into the parent project doc,
    // then write the `.kicad_pro`.
    ns.save_to_parent(&mut parent, true);
    let text = parent
        .save_to_string(true)
        .unwrap_or_else(|| die("nothing to write to .kicad_pro"));
    std::fs::write(&project_path, &text)
        .unwrap_or_else(|e| die(&format!("write {}: {e}", project_path.display())));

    report(&ns, &project_path, as_json);
}

/// Report the resulting classes + assignments. Re-reads from the in-memory
/// `NetSettings` so the report reflects exactly what was written.
fn report(ns: &NetSettings, project_path: &Path, as_json: bool) {
    // Classes: the default first, then the named classes (BTreeMap order).
    let class_json = |nc: &NetClass| -> Value {
        json!({
            "name": nc.name,
            "priority": nc.priority,
            "track_width": nc.track_width,
            "clearance": nc.clearance,
            "via_diameter": nc.via_diameter,
            "via_drill": nc.via_drill,
        })
    };
    let mut classes: Vec<Value> = vec![class_json(&ns.default_netclass.get())];
    ns.netclasses.with(|map| {
        for nc in map.values() {
            classes.push(class_json(nc));
        }
    });

    // Assignments: net name → sorted class names.
    let assignments: serde_json::Map<String, Value> = ns
        .netclass_label_assignments
        .get()
        .iter()
        .map(|(net, set)| {
            let arr: Vec<Value> = set.iter().map(|c| Value::String(c.clone())).collect();
            (net.clone(), Value::Array(arr))
        })
        .collect();

    if as_json {
        let doc = json!({
            "project": project_path.to_string_lossy(),
            "classes": classes,
            "assignments": Value::Object(assignments),
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "netclass: wrote {} ({} class(es), {} net assignment(s))",
            project_path.display(),
            classes.len(),
            assignments.len()
        );
        for c in &classes {
            let name = c["name"].as_str().unwrap_or("");
            let w = c["track_width"].as_f64();
            let cl = c["clearance"].as_f64();
            println!(
                "  {name}: width={} clearance={}",
                w.map(|v| format!("{v} mm")).unwrap_or_else(|| "-".into()),
                cl.map(|v| format!("{v} mm")).unwrap_or_else(|| "-".into()),
            );
        }
        for (net, set) in &assignments {
            let list: Vec<&str> = set.as_array().unwrap().iter().filter_map(Value::as_str).collect();
            println!("  net {net} -> {}", list.join(", "));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_path_is_sibling_kicad_pro() {
        assert_eq!(
            project_path_for("/tmp/foo/bar.kicad_pcb"),
            PathBuf::from("/tmp/foo/bar.kicad_pro")
        );
        // A board path with no extension still produces a .kicad_pro sibling.
        assert_eq!(
            project_path_for("/tmp/board"),
            PathBuf::from("/tmp/board.kicad_pro")
        );
    }

    #[test]
    fn creates_and_reloads_a_class() {
        let dir = std::env::temp_dir().join(format!("pcbr_nc_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let board = dir.join("b.kicad_pcb");
        // The board file itself is irrelevant to netclass (it only derives the
        // sibling path), so we don't need real board content.
        std::fs::write(&board, "(kicad_pcb)").unwrap();

        netclass(
            board.to_str().unwrap(),
            "Power",
            Some(0.4),
            Some(0.3),
            None,
            None,
            Some("VCC,GND"),
            false,
        );

        // The .kicad_pro now exists and carries the Power class + assignments.
        let proj = project_path_for(board.to_str().unwrap());
        assert!(proj.exists(), "netclass must create the .kicad_pro");

        let mut parent = JsonSettings::new("p", SettingsLoc::Project, 3);
        parent
            .load_from_string(&std::fs::read_to_string(&proj).unwrap())
            .unwrap();
        let mut ns = NetSettings::new("net_settings");
        assert!(ns.load_from_parent(&parent));

        let power = ns.netclasses.with(|m| m.get("Power").cloned()).unwrap();
        assert_eq!(power.track_width, Some(0.4));
        assert_eq!(power.clearance, Some(0.3));

        let asg = ns.netclass_label_assignments.get();
        assert!(asg["VCC"].contains("Power"));
        assert!(asg["GND"].contains("Power"));

        // A second invocation editing only the width must PRESERVE the clearance
        // and the assignments (round-trip through the on-disk file).
        netclass(
            board.to_str().unwrap(),
            "Power",
            Some(0.5),
            None,
            None,
            None,
            None,
            false,
        );
        let mut parent2 = JsonSettings::new("p", SettingsLoc::Project, 3);
        parent2
            .load_from_string(&std::fs::read_to_string(&proj).unwrap())
            .unwrap();
        let mut ns2 = NetSettings::new("net_settings");
        ns2.load_from_parent(&parent2);
        let power2 = ns2.netclasses.with(|m| m.get("Power").cloned()).unwrap();
        assert_eq!(power2.track_width, Some(0.5), "width updated");
        assert_eq!(power2.clearance, Some(0.3), "clearance preserved");
        assert!(
            ns2.netclass_label_assignments.get()["VCC"].contains("Power"),
            "assignments preserved across edits"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn seed_default_class_via_persists_to_project() {
        let dir = std::env::temp_dir().join(format!("pcbr_seedvia_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let board = dir.join("b.kicad_pcb");
        std::fs::write(&board, "(kicad_pcb)").unwrap();

        // The durable fab seed init uses: Default class via 0.6/0.3.
        seed_default_class_via(board.to_str().unwrap(), 0.6, 0.3);

        let proj = project_path_for(board.to_str().unwrap());
        assert!(proj.exists(), "seed must create the .kicad_pro");
        let mut parent = JsonSettings::new("p", SettingsLoc::Project, 3);
        parent
            .load_from_string(&std::fs::read_to_string(&proj).unwrap())
            .unwrap();
        let mut ns = NetSettings::new("net_settings");
        ns.load_from_parent(&parent);
        let def = ns.default_netclass.get();
        assert_eq!(def.via_diameter, Some(0.6));
        assert_eq!(def.via_drill, Some(0.3));

        std::fs::remove_dir_all(&dir).ok();
    }

    /// Regression for Bug 1: `init --fab` (via `seed_default_class_via`) on a
    /// pre-existing project (a real, externally-authored `.kicad_pro` with a
    /// sibling `Power` class and net assignments) must set ONLY the Default class's
    /// via and PRESERVE every other class, all `netclass_assignments`, and every
    /// other `net_settings` key — never clobber them.
    #[test]
    fn seed_default_class_via_preserves_existing_classes_and_assignments() {
        let dir = std::env::temp_dir().join(format!("pcbr_seedpreserve_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let board = dir.join("b.kicad_pcb");
        std::fs::write(&board, "(kicad_pcb)").unwrap();
        let proj = project_path_for(board.to_str().unwrap());

        // A project shaped like the trail-cam `trailcam.kicad_pro`: a Default class
        // (via 0.6/0.3), a Power class (track 0.4, NO via override), 5 net→Power
        // assignments, and a stray sibling key that must also survive untouched.
        let existing = r#"{
          "meta": { "version": 5 },
          "net_settings": {
            "classes": [
              { "name": "Default", "priority": 2147483647, "clearance": 0.2,
                "track_width": 0.2, "via_diameter": 0.6, "via_drill": 0.3 },
              { "name": "Power", "priority": 0, "track_width": 0.4 }
            ],
            "meta": { "version": 5 },
            "net_colors": null,
            "net_chain_classes": null,
            "netclass_assignments": {
              "+12V": ["Power"], "+3V3": ["Power"], "+5V": ["Power"],
              "GND": ["Power"], "SW_5V": ["Power"]
            },
            "netclass_patterns": []
          }
        }"#;
        std::fs::write(&proj, existing).unwrap();

        // Seed the Default via to a DIFFERENT value to prove it is the field edited.
        seed_default_class_via(board.to_str().unwrap(), 0.8, 0.4);

        // Re-read RAW JSON: nothing but the Default class's via may have changed.
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&proj).unwrap()).unwrap();
        let classes = v["net_settings"]["classes"].as_array().unwrap();
        let names: Vec<&str> = classes.iter().filter_map(|c| c["name"].as_str()).collect();
        assert!(
            names.contains(&"Default") && names.contains(&"Power"),
            "both classes preserved: {names:?}"
        );

        let default = classes.iter().find(|c| c["name"] == "Default").unwrap();
        assert_eq!(default["via_diameter"].as_f64(), Some(0.8), "Default via diameter set");
        assert_eq!(default["via_drill"].as_f64(), Some(0.4), "Default via drill set");

        let power = classes.iter().find(|c| c["name"] == "Power").unwrap();
        assert_eq!(power["track_width"].as_f64(), Some(0.4), "Power fields untouched");
        assert!(
            power.get("via_diameter").map_or(true, Value::is_null),
            "Power keeps NO via override (so it inherits the Default via)"
        );

        let asg = v["net_settings"]["netclass_assignments"].as_object().unwrap();
        assert_eq!(asg.len(), 5, "all 5 net assignments preserved");
        assert_eq!(asg["GND"], json!(["Power"]), "GND stays assigned to Power");

        std::fs::remove_dir_all(&dir).ok();
    }
}
