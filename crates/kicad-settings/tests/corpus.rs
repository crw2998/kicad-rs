//! Corpus test: load every `*.kicad_pro` / `*.kicad_prl` under the KiCad QA data and
//! demos trees, verify round-trip stability and unknown-field preservation, and
//! spot-check known values from a few files.

use std::path::{Path, PathBuf};

use serde_json::Value;

use kicad_settings::json_settings::{JsonSettings, SettingsLoc};
use kicad_settings::ProjectFile;

const KICAD_ROOTS: [&str; 2] = ["/root/workspace/kicad/qa/data", "/root/workspace/kicad/demos"];

fn collect_files(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();

        if path.is_dir() {
            collect_files(&path, ext, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some(ext) {
            out.push(path);
        }
    }
}

fn corpus(ext: &str) -> Vec<PathBuf> {
    let mut files = Vec::new();

    for root in KICAD_ROOTS {
        collect_files(Path::new(root), ext, &mut files);
    }

    files.sort();
    files
}

/// Paths whose contents the framework intentionally rewrites rather than merges
/// (clear-unknown-keys params), so original keys below them may legitimately vanish.
const CLEAR_UNKNOWN_PATHS: [&[&str]; 1] = [&["text_variables"]];

/// Check that every key path present in `original` still exists in `saved`,
/// except below clear-unknown subtrees.
fn assert_keys_preserved(original: &Value, saved: &Value, path: &mut Vec<String>, file: &Path) {
    if CLEAR_UNKNOWN_PATHS
        .iter()
        .any(|p| p.len() == path.len() && p.iter().zip(path.iter()).all(|(a, b)| a == b))
    {
        return;
    }

    if let (Value::Object(orig), Value::Object(new)) = (original, saved) {
        for (key, oval) in orig {
            let Some(nval) = new.get(key) else {
                panic!(
                    "{}: key '{}.{}' from original file missing after save",
                    file.display(),
                    path.join("."),
                    key
                );
            };

            path.push(key.clone());
            assert_keys_preserved(oval, nval, path, file);
            path.pop();
        }
    }
}

#[test]
fn corpus_kicad_pro_files_load_and_round_trip() {
    let files = corpus("kicad_pro");

    assert!(
        files.len() >= 280,
        "expected the full corpus, found {} files",
        files.len()
    );

    let mut loaded = 0usize;
    let mut success = 0usize;
    let mut migrated = 0usize;

    for file in &files {
        let text = std::fs::read_to_string(file)
            .unwrap_or_else(|e| panic!("{}: read failed: {e}", file.display()));

        let mut pf = ProjectFile::new(&file.display().to_string());
        let result = pf
            .load_from_string(&text)
            .unwrap_or_else(|e| panic!("{}: load failed: {e}", file.display()));

        loaded += 1;

        if result.success {
            success += 1;
        }

        if result.migrated {
            migrated += 1;
        }

        // Save → reload → save: the two saved documents must be identical
        // (idempotent normalization), and no unknown key from the original may
        // be lost on the first save (except clear-unknown subtrees).
        let saved1 = pf.save_to_string(true).expect("save_to_string(force)");
        let saved1_doc: Value = serde_json::from_str(&saved1)
            .unwrap_or_else(|e| panic!("{}: saved output unparseable: {e}", file.display()));

        let original_doc: Value = serde_json::from_str(&text).unwrap();
        assert_keys_preserved(&original_doc, &saved1_doc, &mut Vec::new(), file);

        let mut pf2 = ProjectFile::new(&file.display().to_string());
        pf2.load_from_string(&saved1)
            .unwrap_or_else(|e| panic!("{}: reload of saved output failed: {e}", file.display()));

        let saved2 = pf2.save_to_string(true).expect("second save");
        let saved2_doc: Value = serde_json::from_str(&saved2).unwrap();

        assert_eq!(
            saved1_doc,
            saved2_doc,
            "{}: save → reload → save is not stable",
            file.display()
        );
    }

    println!(
        "corpus: {loaded} .kicad_pro files loaded ({success} with readable schema version, \
         {migrated} migrated)"
    );

    // Versions found in the corpus: 153×v1, 3×v2, 131×v3, 2×missing.
    assert_eq!(loaded, files.len());
    assert_eq!(loaded - success, 2, "exactly two corpus files lack meta.version");
    assert!(migrated >= 150, "v1/v2 corpus files must be migrated");
}

#[test]
fn corpus_kicad_prl_files_load() {
    // The current corpus contains no .kicad_prl files; keep the harness so any
    // future additions are exercised as generic JSON_SETTINGS documents.
    let files = corpus("kicad_prl");

    for file in &files {
        let mut s = JsonSettings::new(&file.display().to_string(), SettingsLoc::Project, 3);
        s.set_file_ext("kicad_prl");
        s.load_from_file(file)
            .unwrap_or_else(|e| panic!("{}: load failed: {e}", file.display()));
    }

    println!("corpus: {} .kicad_prl files loaded", files.len());
}

/// Spot-check 1: demos/kit-dev-coldfire-xilinx_5213 (schema v3, no migration).
#[test]
fn spot_check_coldfire_demo() {
    let path = Path::new(
        "/root/workspace/kicad/demos/kit-dev-coldfire-xilinx_5213/kit-dev-coldfire-xilinx_5213.kicad_pro",
    );
    let mut pf = ProjectFile::new("kit-dev-coldfire-xilinx_5213");
    let result = pf.load_from_file(path).unwrap();

    assert!(result.success);
    assert!(!result.migrated);
    assert_eq!(pf.settings.get::<i32>("meta.version"), Some(3));

    // sheets: 3 entries, first is the root sheet
    let sheets = pf.sheets.get();
    assert_eq!(sheets.len(), 3);
    assert_eq!(sheets[0].uuid, "f5d7a48d-4587-4550-a504-c505ca11d375");
    assert_eq!(sheets[0].name, "Root");
    assert_eq!(sheets[1].name, "xilinx");

    // libraries + text variables present but empty
    assert!(pf.pinned_symbol_libs.get().is_empty());
    assert!(pf.text_vars.with(|m| m.is_empty()));

    // net_settings default netclass values from the file
    let def = pf.net_settings.default_netclass.get();
    assert_eq!(def.name, "Default");
    assert_eq!(def.priority, i32::MAX);
    assert_eq!(def.clearance, Some(0.15));
    assert_eq!(def.track_width, Some(0.2));
    assert_eq!(def.via_diameter, Some(0.6));
    assert_eq!(def.via_drill, Some(0.4));
    assert_eq!(def.wire_width, Some(6));
    assert_eq!(def.bus_width, Some(12));
    assert_eq!(def.tuning_profile, "");
    assert_eq!(def.pcb_color.to_css_string(), "rgba(0, 0, 0, 0.000)");

    // POWER netclass overrides track width
    let power = pf
        .net_settings
        .netclasses
        .with(|m| m.get("POWER").cloned())
        .expect("POWER netclass");
    assert_eq!(power.priority, 0);
    assert_eq!(power.track_width, Some(0.4));
}

/// Spot-check 2: qa/data/pcbnew/issue5854.kicad_pro (schema v1 → migrated to v3,
/// layer presets renumbered + render layers renamed).  Expected values computed by
/// hand from `BoardLayerFromLegacyId` and the GAL visibility-layer tables.
#[test]
fn spot_check_issue5854_migration() {
    let path = Path::new("/root/workspace/kicad/qa/data/pcbnew/issue5854.kicad_pro");
    let mut pf = ProjectFile::new("issue5854");
    let result = pf.load_from_file(path).unwrap();

    assert!(result.success);
    assert!(result.migrated);
    assert!(pf.was_migrated());

    let presets = pf.settings.get_json("board.layer_presets").unwrap();
    let preset = &presets[0];

    assert_eq!(preset["name"], Value::String("Fabrication".into()));
    assert_eq!(preset["activeLayer"], Value::from(-2)); // UNSELECTED_LAYER

    // legacy [3..=30, 41, 44, 49, 50] → v9 ids
    let expected_layers: Vec<i64> = (3..=30)
        .map(|id| 4 + (id - 1) * 2) // inner copper: In1_Cu + (n-1)*2
        .chain([19, 25, 35, 39]) // Cmts_User, Edge_Cuts, F_Fab, User_1
        .collect();
    let layers: Vec<i64> = preset["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_i64().unwrap())
        .collect();
    assert_eq!(layers, expected_layers);

    let expected_render: Vec<&str> = vec![
        "vias",
        "footprint_text",
        "footprint_anchors",
        "ratsnest",
        "grid",
        "footprint_references",
        "tracks",
    ];
    let render: Vec<String> = preset["renderLayers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(render, expected_render);

    assert_eq!(pf.settings.get::<i32>("meta.version"), Some(3));
}

/// Spot-check 3: qa/data/pcbnew/fill_bad.kicad_pro — non-empty text variables.
#[test]
fn spot_check_fill_bad_text_variables() {
    let path = Path::new("/root/workspace/kicad/qa/data/pcbnew/fill_bad.kicad_pro");
    let mut pf = ProjectFile::new("fill_bad");
    pf.load_from_file(path).unwrap();

    let vars = pf.text_vars.get();
    assert_eq!(vars.get("PROJECT_ID").map(String::as_str), Some("726"));
    assert_eq!(
        vars.get("PROJECT_NAME").map(String::as_str),
        Some("sbm-swappable-battery-module")
    );
    assert_eq!(vars.get("PROJECT_NUMBER").map(String::as_str), Some("1743"));
    assert_eq!(vars.get("PROJECT_VERSION").map(String::as_str), Some("V1.0.0"));
}

/// Spot-check 4: qa/data/pcbnew/issue18142.kicad_pro — pinned libraries.
#[test]
fn spot_check_issue18142_pinned_libs() {
    let path = Path::new("/root/workspace/kicad/qa/data/pcbnew/issue18142.kicad_pro");
    let mut pf = ProjectFile::new("issue18142");
    pf.load_from_file(path).unwrap();

    assert_eq!(pf.pinned_symbol_libs.get(), vec!["epy".to_owned()]);
    assert_eq!(pf.pinned_footprint_libs.get(), vec!["epy".to_owned()]);
}
