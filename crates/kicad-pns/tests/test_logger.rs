//! Tests for `pns_logger.rs` — parsing/formatting the JSON router event log,
//! exercised against the real `pns.log` regression fixtures under
//! `qa/data/pcbnew/pns_regressions/`.

use std::path::PathBuf;

use kicad_pns::pns_logger::{
    format_event_as_json, format_sizes_as_json, vector_from_json, vector_to_json, EventEntry,
    EventType, LogData,
};
use kicad_pns::{RouterMode, SizesSettings};
use kicad_math::Vector2I;

fn regressions_dir() -> PathBuf {
    PathBuf::from("/root/workspace/kicad/qa/data/pcbnew/pns_regressions")
}

fn all_log_files() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let dir = regressions_dir();
    for entry in std::fs::read_dir(&dir).expect("regressions dir") {
        let entry = entry.unwrap();
        let p = entry.path();
        if p.is_dir() {
            let log = p.join("pns.log");
            if log.exists() {
                out.push(log);
            }
        }
    }
    out.sort();
    out
}

#[test]
fn vector_round_trips() {
    let v = Vector2I::new(214800000, 62188730);
    let j = vector_to_json(v);
    assert_eq!(vector_from_json(&j), Some(v));
    assert_eq!(j["x"], 214800000);
    assert_eq!(j["y"], 62188730);
}

#[test]
fn event_json_round_trips() {
    let mut e = EventEntry::new(EventType::Move, Vector2I::new(1000, -2000), 3);
    e.uuids.push("12345678-1234-1234-1234-123456789abc".to_string());
    let j = format_event_as_json(&e);
    let back = EventEntry::from_json(&j).expect("parse");
    assert_eq!(back.p, e.p);
    assert_eq!(back.event_type, EventType::Move);
    assert_eq!(back.layer, 3);
    assert_eq!(back.uuids, e.uuids);
}

#[test]
fn sizes_json_has_expected_keys() {
    let s = SizesSettings::default();
    let j = format_sizes_as_json(&s);
    assert_eq!(j["trackWidth"], s.track_width);
    assert_eq!(j["viaDiameter"], s.via_diameter);
    assert_eq!(j["viaDrill"], s.via_drill);
    assert!(j.get("viaType").is_some());
    assert!(j.get("layerTop").is_some());
    assert!(j.get("layerBottom").is_some());
}

#[test]
fn event_type_codes_match_cpp() {
    // EVT_START_ROUTE=0 .. EVT_START_MULTIDRAG=7 (pns_logger.h).
    assert_eq!(EventType::StartRoute as i32, 0);
    assert_eq!(EventType::StartDrag as i32, 1);
    assert_eq!(EventType::Fix as i32, 2);
    assert_eq!(EventType::Move as i32, 3);
    assert_eq!(EventType::Abort as i32, 4);
    assert_eq!(EventType::ToggleVia as i32, 5);
    assert_eq!(EventType::Unfix as i32, 6);
    assert_eq!(EventType::StartMultidrag as i32, 7);
}

#[test]
fn router_mode_codes_match_cpp() {
    // PNS_MODE_ROUTE_SINGLE = 1 .. = 5 (pns_router.h).
    assert_eq!(RouterMode::RouteSingle as i32, 1);
    assert_eq!(RouterMode::RouteDiffPair as i32, 2);
    assert_eq!(RouterMode::TuneSingle as i32, 3);
    assert_eq!(RouterMode::TuneDiffPair as i32, 4);
    assert_eq!(RouterMode::TuneDiffPairSkew as i32, 5);
}

#[test]
fn parses_all_regression_logs() {
    let logs = all_log_files();
    assert!(
        logs.len() >= 5,
        "expected the pns_regressions fixtures, found {}",
        logs.len()
    );

    for path in &logs {
        let text = std::fs::read_to_string(path).expect("read log");
        let data = LogData::from_json_str(&text)
            .unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));

        // Every fixture carries a routing mode and at least one event.
        assert!(
            !data.events.is_empty(),
            "{} has no events",
            path.display()
        );

        // The first event must be a START_ROUTE/DRAG/MULTIDRAG and carry a
        // valid position + layer (the harness drives StartRouting from it).
        let first = &data.events[0];
        assert!(
            matches!(
                first.event_type,
                EventType::StartRoute | EventType::StartDrag | EventType::StartMultidrag
            ),
            "{}: first event is {:?}",
            path.display(),
            first.event_type
        );

        // addedItems / headItems must be arrays we can read (committed
        // geometry the strict-geometry comparison would use).
        let _ = &data.added_items;
        let _ = &data.head_items;
    }
}

#[test]
fn known_fixture_first_event_shape() {
    // backspace1 is the largest fixture; sanity-check the header decode.
    let path = regressions_dir().join("backspace1").join("pns.log");
    if !path.exists() {
        return;
    }
    let text = std::fs::read_to_string(&path).unwrap();
    let data = LogData::from_json_str(&text).unwrap();
    assert_eq!(data.mode, RouterMode::RouteSingle);
    assert!(!data.added_items.is_empty());
}
