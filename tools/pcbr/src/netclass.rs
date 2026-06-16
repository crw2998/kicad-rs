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
}
