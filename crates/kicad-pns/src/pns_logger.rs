//! Ported from `pcbnew/router/pns_logger.h/.cpp` — `PNS::LOGGER`.
//!
//! The router event log (`pns.log`) is the JSON replay format read/written by
//! `qa/tools/pns` (the headless replay tool) and the `pns_log_viewer`. A log
//! file records the [`RouterMode`], an optional board hash / test-case type,
//! the sequence of UI events ([`EventEntry`]) that drove the router, and the
//! committed result (`addedItems` / `removedItems` / `headItems`).
//!
//! Mirrors the C++ exactly:
//! * [`format_log_file_as_json`] ← `LOGGER::FormatLogFileAsJSON`
//! * [`EventEntry`] ← `LOGGER::EVENT_ENTRY`, with
//!   [`EventEntry::from_json`] ← `ParseEventFromJSON` and
//!   [`EventEntry::parse`] ← `ParseEvent` (the legacy whitespace format)
//! * [`format_event_as_json`] ← `FormatEventAsJSON`
//! * [`format_sizes_as_json`] ← `formatSizesAsJSON`
//!
//! The `nlohmann::json` `VECTOR2I` (`{ "x":.., "y":.. }`) free functions
//! become [`vector_to_json`] / [`vector_from_json`].
//!
//! NOTE(kicad parity): `formatRouterItemAsJSON`/`formatShapeAsJSON` reach the
//! `ROUTER` singleton + the board iface for net names. Headless, those are
//! board-side concerns (the board iface agent supplies them); the logger here
//! owns the event stream and sizes, which is what the replay harness consumes
//! to drive the router. Reading back `addedItems`/`headItems` geometry for the
//! strict-geometry comparison is provided as raw [`serde_json::Value`]s.

use serde_json::{json, Value};

use crate::pns_router::RouterMode;
use crate::pns_sizes_settings::SizesSettings;
use crate::pns_via::ViaType;
use kicad_math::Vector2I;

/// `LOGGER::TEST_CASE_TYPE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestCaseType {
    /// `TCT_STRICT_GEOMETRY` — committed geometry must match exactly.
    StrictGeometry = 0,
    /// `TCT_CONNECTIVITY_ONLY` — only net integrity / DRC must hold.
    ConnectivityOnly = 1,
    /// `TCT_EXPECTED_FAIL`.
    ExpectedFail = 2,
    /// `TCT_KNOWN_BUG`.
    KnownBug = 3,
}

impl TestCaseType {
    /// Map the on-disk integer to the enum (C++ `static_cast`).
    pub fn from_i32(v: i32) -> Option<TestCaseType> {
        match v {
            0 => Some(TestCaseType::StrictGeometry),
            1 => Some(TestCaseType::ConnectivityOnly),
            2 => Some(TestCaseType::ExpectedFail),
            3 => Some(TestCaseType::KnownBug),
            _ => None,
        }
    }
}

/// `LOGGER::EVENT_TYPE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventType {
    /// `EVT_START_ROUTE`.
    StartRoute = 0,
    /// `EVT_START_DRAG`.
    StartDrag = 1,
    /// `EVT_FIX`.
    Fix = 2,
    /// `EVT_MOVE`.
    Move = 3,
    /// `EVT_ABORT`.
    Abort = 4,
    /// `EVT_TOGGLE_VIA`.
    ToggleVia = 5,
    /// `EVT_UNFIX`.
    Unfix = 6,
    /// `EVT_START_MULTIDRAG`.
    StartMultidrag = 7,
}

impl EventType {
    /// `static_cast<EVENT_TYPE>( int )`.
    pub fn from_i32(v: i32) -> Option<EventType> {
        match v {
            0 => Some(EventType::StartRoute),
            1 => Some(EventType::StartDrag),
            2 => Some(EventType::Fix),
            3 => Some(EventType::Move),
            4 => Some(EventType::Abort),
            5 => Some(EventType::ToggleVia),
            6 => Some(EventType::Unfix),
            7 => Some(EventType::StartMultidrag),
            _ => None,
        }
    }
}

/// `LOGGER::EVENT_ENTRY` — a single UI event in the replay log.
#[derive(Clone, Debug)]
pub struct EventEntry {
    /// Cursor position (`p`).
    pub p: Vector2I,
    /// The kind of event.
    pub event_type: EventType,
    /// KIID strings of the items the event referenced (`uuids`).
    pub uuids: Vec<String>,
    /// The sizes settings active at the time of the event.
    pub sizes: SizesSettings,
    /// PNS routing layer (`layer`).
    pub layer: i32,
}

impl EventEntry {
    /// Construct a minimal event (matching the C++ default-constructed entry).
    pub fn new(event_type: EventType, p: Vector2I, layer: i32) -> EventEntry {
        EventEntry {
            p,
            event_type,
            uuids: Vec::new(),
            sizes: SizesSettings::default(),
            layer,
        }
    }

    /// `LOGGER::ParseEventFromJSON` — parse one event object.
    pub fn from_json(j: &Value) -> Option<EventEntry> {
        let p = vector_from_json(j.get("position")?)?;
        let event_type = EventType::from_i32(j.get("type")?.as_i64()? as i32)?;
        let layer = j.get("layer")?.as_i64()? as i32;

        let mut uuids = Vec::new();
        if let Some(arr) = j.get("uuids").and_then(|v| v.as_array()) {
            for u in arr {
                if let Some(s) = u.as_str() {
                    uuids.push(s.to_string());
                }
            }
        }

        let sizes = j
            .get("sizes")
            .and_then(parse_sizes_from_json)
            .unwrap_or_default();

        Some(EventEntry {
            p,
            event_type,
            uuids,
            sizes,
            layer,
        })
    }

    /// `LOGGER::ParseEvent` — the legacy whitespace-tokenised format
    /// (`event x y type layer n_uuids uuid...`).
    pub fn parse(line: &str) -> Option<EventEntry> {
        let mut tok = line.split_whitespace();
        if tok.next()? != "event" {
            return None;
        }
        let x: i32 = tok.next()?.parse().ok()?;
        let y: i32 = tok.next()?.parse().ok()?;
        let ty = EventType::from_i32(tok.next()?.parse().ok()?)?;
        let layer: i32 = tok.next()?.parse().ok()?;
        let n_uuids: i32 = tok.next()?.parse().ok()?;

        let mut uuids = Vec::new();
        for _ in 0..n_uuids {
            uuids.push(tok.next()?.to_string());
        }

        Some(EventEntry {
            p: Vector2I::new(x, y),
            event_type: ty,
            uuids,
            sizes: SizesSettings::default(),
            layer,
        })
    }
}

/// One whole parsed log file (`LOGGER::LOG_DATA` plus the parsed events).
#[derive(Clone, Debug)]
pub struct LogData {
    /// `m_Mode`.
    pub mode: RouterMode,
    /// `m_BoardHash`.
    pub board_hash: Option<String>,
    /// `m_TestCaseType`.
    pub test_case_type: Option<TestCaseType>,
    /// `m_Events`.
    pub events: Vec<EventEntry>,
    /// Raw `addedItems` geometry (board-side; kept verbatim for the harness).
    pub added_items: Vec<Value>,
    /// Raw `removedItems` (KIID strings).
    pub removed_items: Vec<String>,
    /// Raw `headItems` geometry.
    pub head_items: Vec<Value>,
}

impl LogData {
    /// Parse a whole `pns.log` JSON document.
    ///
    /// Mirrors the reader side of `FormatLogFileAsJSON`/`ParseEventFromJSON`
    /// used by `pns_log_file.cpp`.
    pub fn from_json_str(s: &str) -> Result<LogData, serde_json::Error> {
        let j: Value = serde_json::from_str(s)?;

        let mode = j
            .get("mode")
            .and_then(|v| v.as_i64())
            .and_then(|v| RouterMode::from_i32(v as i32))
            .unwrap_or(RouterMode::RouteSingle);

        let board_hash = j
            .get("board_hash")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let test_case_type = j
            .get("test_case_type")
            .and_then(|v| v.as_i64())
            .and_then(|v| TestCaseType::from_i32(v as i32));

        let events = j
            .get("events")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(EventEntry::from_json).collect())
            .unwrap_or_default();

        let added_items = j
            .get("addedItems")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let removed_items = j
            .get("removedItems")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();

        let head_items = j
            .get("headItems")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        Ok(LogData {
            mode,
            board_hash,
            test_case_type,
            events,
            added_items,
            removed_items,
            head_items,
        })
    }
}

/// `to_json( json&, const VECTOR2I& )`.
pub fn vector_to_json(p: Vector2I) -> Value {
    json!({ "x": p.x, "y": p.y })
}

/// `from_json( const json&, VECTOR2I& )`.
pub fn vector_from_json(j: &Value) -> Option<Vector2I> {
    let x = j.get("x")?.as_i64()? as i32;
    let y = j.get("y")?.as_i64()? as i32;
    Some(Vector2I::new(x, y))
}

/// `LOGGER::formatSizesAsJSON`.
pub fn format_sizes_as_json(s: &SizesSettings) -> Value {
    json!({
        "trackWidth": s.track_width,
        "viaDiameter": s.via_diameter,
        "viaDrill": s.via_drill,
        "trackWidthIsExplicit": s.track_width_is_explicit,
        "layerBottom": s.layer_bottom(),
        "layerTop": s.layer_top(),
        "viaType": via_type_to_i32(s.via_type),
    })
}

/// Inverse of [`format_sizes_as_json`] — used by `ParseEventFromJSON`.
fn parse_sizes_from_json(j: &Value) -> Option<SizesSettings> {
    let mut s = SizesSettings::default();
    if let Some(v) = j.get("trackWidth").and_then(|v| v.as_i64()) {
        s.track_width = v as i32;
    }
    if let Some(v) = j.get("viaDiameter").and_then(|v| v.as_i64()) {
        s.via_diameter = v as i32;
    }
    if let Some(v) = j.get("viaDrill").and_then(|v| v.as_i64()) {
        s.via_drill = v as i32;
    }
    if let Some(v) = j.get("trackWidthIsExplicit").and_then(|v| v.as_bool()) {
        s.track_width_is_explicit = v;
    }
    if let Some(v) = j.get("viaType").and_then(|v| v.as_i64()) {
        s.via_type = via_type_from_i32(v as i32);
    }
    // layerTop/layerBottom round-trip through add_layer_pair so PairedLayer
    // works on replay (matches ImportCurrent semantics).
    let top = j.get("layerTop").and_then(|v| v.as_i64());
    let bottom = j.get("layerBottom").and_then(|v| v.as_i64());
    if let (Some(t), Some(b)) = (top, bottom) {
        if t != b {
            s.add_layer_pair(t as i32, b as i32);
        }
    }
    Some(s)
}

/// `LOGGER::FormatEventAsJSON`.
pub fn format_event_as_json(e: &EventEntry) -> Value {
    json!({
        "position": vector_to_json(e.p),
        "type": e.event_type as i32,
        "layer": e.layer,
        "uuids": e.uuids,
        "sizes": format_sizes_as_json(&e.sizes),
    })
}

/// `LOGGER::FormatLogFileAsJSON` (event/header part; item geometry kept raw).
pub fn format_log_file_as_json(data: &LogData) -> Value {
    let mut j = json!({
        "mode": data.mode as i32,
        "events": data.events.iter().map(format_event_as_json).collect::<Vec<_>>(),
        "removedItems": data.removed_items,
        "addedItems": data.added_items,
        "headItems": data.head_items,
    });
    if let Some(t) = data.test_case_type {
        j["test_case_type"] = json!(t as i32);
    }
    if let Some(ref h) = data.board_hash {
        j["board_hash"] = json!(h);
    }
    j
}

/// The on-disk `viaType` integer is the `VIATYPE` enum ordinal.
/// `VIATYPE { THROUGH=3, BLIND_BURIED=2, MICROVIA=1, NOT_DEFINED=0 }`
/// (pcbnew/pcb_track_types.h). The router only distinguishes through vs.
/// blind/buried, so we preserve the ordinal round-trip.
fn via_type_to_i32(t: ViaType) -> i32 {
    match t {
        ViaType::Through => 3,
        ViaType::Blind => 2,
        ViaType::Buried => 2,
        ViaType::MicroVia => 1,
        ViaType::NotDefined => 0,
    }
}

fn via_type_from_i32(v: i32) -> ViaType {
    match v {
        3 => ViaType::Through,
        2 => ViaType::Blind,
        1 => ViaType::MicroVia,
        _ => ViaType::NotDefined,
    }
}

/// `PNS::LOGGER` — accumulates the live event stream during a routing session
/// so the harness (and the GUI) can serialise it back out.
#[derive(Default)]
pub struct Logger {
    events: Vec<EventEntry>,
    test_case_type: Option<TestCaseType>,
}

impl Logger {
    /// New empty logger (`LOGGER::LOGGER`).
    pub fn new() -> Logger {
        Logger::default()
    }

    /// `LOGGER::Clear`.
    pub fn clear(&mut self) {
        self.events.clear();
    }

    /// `LOGGER::Log` / `LogM` — append one event. The item UUIDs are supplied
    /// by the caller (headless: the board iface owns parent KIIDs).
    pub fn log(
        &mut self,
        evt: EventType,
        pos: Vector2I,
        uuids: Vec<String>,
        sizes: Option<&SizesSettings>,
        layer: i32,
    ) {
        self.events.push(EventEntry {
            p: pos,
            event_type: evt,
            uuids,
            sizes: sizes.cloned().unwrap_or_default(),
            layer,
        });
    }

    /// `LOGGER::GetEvents`.
    pub fn events(&self) -> &[EventEntry] {
        &self.events
    }

    /// Set / get the test-case type marker.
    pub fn set_test_case_type(&mut self, t: Option<TestCaseType>) {
        self.test_case_type = t;
    }

    /// The current test-case type marker.
    pub fn test_case_type(&self) -> Option<TestCaseType> {
        self.test_case_type
    }
}
