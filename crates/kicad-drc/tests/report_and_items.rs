//! Tests for [`kicad_drc::drc_item`] (DRCE codes / titles / settings keys) and
//! [`kicad_drc::report`] (text + JSON report serialization matching the
//! `RC_JSON::DRC_REPORT` schema).

use kicad_drc::drc_item::{DrcCode, DrcItem};
use kicad_drc::drc_rule::Severity;
use kicad_drc::report::{AffectedItem, DrcReport, ResolvedViolation};

#[test]
fn drc_codes_have_unique_settings_keys() {
    use std::collections::HashSet;
    let mut keys = HashSet::new();
    for (code, title, key) in kicad_drc::drc_item::DRCE_TABLE {
        assert!(!title.is_empty(), "{code:?} has an empty title");
        assert!(!key.is_empty(), "{code:?} has an empty settings key");
        assert!(keys.insert(*key), "duplicate settings key: {key}");
    }
}

#[test]
fn settings_key_roundtrip() {
    // A representative sample of the C++ DRCE_* settings keys.
    let samples = [
        (DrcCode::Clearance, "clearance"),
        (DrcCode::HoleClearance, "hole_clearance"),
        (DrcCode::EdgeClearance, "copper_edge_clearance"),
        (DrcCode::AnnularWidth, "annular_width"),
        (DrcCode::ViaCountOutOfRange, "too_many_vias"),
        (DrcCode::DrilledHolesTooClose, "hole_to_hole"),
        (DrcCode::AssertionFailure, "assertion_failure"),
        (DrcCode::SilkMaskClearance, "silk_over_copper"),
    ];

    for (code, key) in samples {
        assert_eq!(code.settings_key(), key);
        assert_eq!(DrcCode::from_settings_key(key), Some(code));
    }

    assert_eq!(DrcCode::from_settings_key("not_a_real_key"), None);
}

#[test]
fn drc_item_title_and_rule_desc() {
    let mut item = DrcItem::create(DrcCode::Clearance);
    assert_eq!(item.error_message(), "Clearance violation");
    assert_eq!(item.violating_rule_desc(), "Local override");

    item.set_violating_rule("my custom rule");
    assert_eq!(item.violating_rule_desc(), "Rule: my custom rule");
}

fn sample_report() -> DrcReport {
    let mut item = DrcItem::create(DrcCode::Clearance);
    item.set_items(vec!["uuid-a".to_string(), "uuid-b".to_string()]);
    item.set_violating_rule("HV clearance");

    let violation = ResolvedViolation {
        item,
        severity: Severity::Error,
        affected: vec![
            AffectedItem {
                uuid: "uuid-a".to_string(),
                description: "Track [HV] on F.Cu".to_string(),
                pos: (1.5, 2.5),
            },
            AffectedItem {
                uuid: "uuid-b".to_string(),
                description: "Pad 1 of J1".to_string(),
                pos: (3.0, 4.0),
            },
        ],
        excluded: false,
        comment: String::new(),
    };

    DrcReport {
        source: "board.kicad_pcb".to_string(),
        date: "2026-06-10T00:00:00Z".to_string(),
        kicad_version: "9.0.2".to_string(),
        coordinate_units: "mm".to_string(),
        reported_severities: vec![Severity::Error, Severity::Warning],
        violations: vec![violation],
        unconnected_items: Vec::new(),
        schematic_parity: Vec::new(),
        ignored_checks: vec![DrcCode::Creepage],
    }
}

#[test]
fn json_report_matches_schema_shape() {
    let report = sample_report();
    let json = report.to_json_string();
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();

    // Top-level schema fields (RC_JSON::DRC_REPORT).
    assert_eq!(parsed["$schema"], "https://schemas.kicad.org/drc.v1.json");
    assert_eq!(parsed["source"], "board.kicad_pcb");
    assert_eq!(parsed["kicad_version"], "9.0.2");
    assert_eq!(parsed["coordinate_units"], "mm");
    assert_eq!(parsed["included_severities"], serde_json::json!(["error", "warning"]));

    // The single violation.
    let v = &parsed["violations"][0];
    assert_eq!(v["type"], "clearance");
    assert_eq!(v["description"], "Clearance violation");
    assert_eq!(v["severity"], "error");
    assert_eq!(v["items"][0]["uuid"], "uuid-a");
    assert_eq!(v["items"][0]["description"], "Track [HV] on F.Cu");
    assert_eq!(v["items"][0]["pos"]["x"], 1.5);
    assert_eq!(v["items"][1]["pos"]["y"], 4.0);

    // Excluded violations omit the `excluded`/`comment` keys (to_json behaviour).
    assert!(v.get("excluded").is_none());

    // Ignored checks.
    assert_eq!(parsed["ignored_checks"][0]["key"], "creepage");
    assert_eq!(parsed["unconnected_items"], serde_json::json!([]));
}

#[test]
fn json_report_includes_excluded_fields_when_excluded() {
    let mut report = sample_report();
    report.violations[0].excluded = true;
    report.violations[0].comment = "known false positive".to_string();

    let json = report.to_json_string();
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    let v = &parsed["violations"][0];
    assert_eq!(v["excluded"], true);
    assert_eq!(v["comment"], "known false positive");
}

#[test]
fn text_report_format() {
    let report = sample_report();
    let text = report.to_text_string();

    assert!(text.contains("** Drc report for board.kicad_pcb **"));
    assert!(text.contains("** Found 1 DRC violations **"));
    assert!(text.contains("[clearance]: Clearance violation"));
    assert!(text.contains("Rule: HV clearance; error"));
    assert!(text.contains("** Found 0 unconnected pads **"));
    assert!(text.contains("** Ignored checks **"));
    assert!(text.contains("Creepage violation"));
    assert!(text.contains("** End of Report **"));
}
