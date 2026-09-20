//! Port of `eeschema/erc/erc_report.cpp`: the plain-text and JSON report
//! writers used by `kicad-cli sch erc`.
//!
//! The JSON shape mirrors `RC_JSON::ERC_REPORT`
//! (`include/rc_json_schema.h`) field-for-field so a produced report diffs
//! against `kicad-cli sch erc --format json`.

use serde::Serialize;

use crate::erc::Violation;
use crate::erc_item::{item_info, ITEMS_WITH_SEVERITIES};
use crate::erc_settings::{ErcSettings, Severity};

/// A located affected item in a report (`RC_JSON::AFFECTED_ITEM`).
#[derive(Debug, Clone)]
pub struct AffectedItem {
    pub uuid: String,
    pub description: String,
    /// Position in schematic internal units (10 um IU).
    pub pos_iu: (i32, i32),
}

/// A resolved violation: a [`Violation`] paired with its severity and the
/// located affected items, on a given sheet.
#[derive(Debug, Clone)]
pub struct ResolvedViolation {
    pub violation: Violation,
    pub severity: Severity,
    pub sheet_path: String,
    pub sheet_uuid_path: String,
    pub affected: Vec<AffectedItem>,
}

// ---------------------------------------------------------------------------
// JSON schema mirror (RC_JSON::ERC_REPORT)
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct Coordinate {
    x: f64,
    y: f64,
}

#[derive(Debug, Serialize)]
struct JsonAffectedItem {
    uuid: String,
    description: String,
    pos: Coordinate,
}

#[derive(Debug, Serialize)]
struct JsonViolation {
    #[serde(rename = "type")]
    violation_type: String,
    description: String,
    severity: String,
    items: Vec<JsonAffectedItem>,
}

#[derive(Debug, Serialize)]
struct JsonSheet {
    path: String,
    uuid_path: String,
    violations: Vec<JsonViolation>,
}

#[derive(Debug, Serialize)]
struct JsonIgnoredCheck {
    key: String,
    description: String,
}

#[derive(Debug, Serialize)]
struct JsonErcReport {
    #[serde(rename = "$schema")]
    schema: String,
    source: String,
    date: String,
    kicad_version: String,
    coordinate_units: String,
    sheets: Vec<JsonSheet>,
    included_severities: Vec<String>,
    ignored_checks: Vec<JsonIgnoredCheck>,
}

/// `ERC_REPORT` — built from resolved violations grouped by sheet.
pub struct ErcReport {
    pub source: String,
    pub date: String,
    pub kicad_version: String,
    pub coordinate_units: String,
    pub reported_severities: Vec<Severity>,
    /// Sheets in report order: `(path, uuid_path, [resolved violations])`.
    pub sheets: Vec<(String, String, Vec<ResolvedViolation>)>,
    pub settings: ErcSettings,
}

impl ErcReport {
    /// `(total, errors, warnings)` over the violations the report includes,
    /// using the same tally the text report's
    /// `" ** ERC messages: N  Errors E  Warnings W"` footer prints
    /// (`erc_report.cpp` `GetTextReport`).
    ///
    /// Exposed so hosts can print an error/warning split without re-deriving
    /// severities: `kicad-cli sch erc`'s stdout summary is only
    /// `Found N violations` (byte-faithful to `command_sch_erc.cpp`), which
    /// gives no way to tell a real error from library-table noise.
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut total = 0;
        let mut errors = 0;
        let mut warnings = 0;
        for (_path, _uuid, vios) in &self.sheets {
            for v in vios {
                total += 1;
                match v.severity {
                    Severity::Error => errors += 1,
                    Severity::Warning => warnings += 1,
                    _ => {}
                }
            }
        }
        (total, errors, warnings)
    }

    fn to_json_violation(v: &ResolvedViolation, json_divisor: f64) -> JsonViolation {
        JsonViolation {
            violation_type: item_info(v.violation.code).settings_key.to_string(),
            description: if v.violation.message.is_empty() {
                item_info(v.violation.code).message.to_string()
            } else {
                v.violation.message.clone()
            },
            severity: v.severity.to_str().to_string(),
            items: v
                .affected
                .iter()
                .map(|a| JsonAffectedItem {
                    uuid: a.uuid.clone(),
                    description: a.description.clone(),
                    // NOTE(kicad parity): WriteJsonReport constructs its
                    // UNITS_PROVIDER with *pcbIUScale* over schematic IUs
                    // (erc_report.cpp:160), so JSON positions come out 100x
                    // smaller than the text report. Mirrored bug-for-bug.
                    pos: Coordinate {
                        x: a.pos_iu.0 as f64 / json_divisor,
                        y: a.pos_iu.1 as f64 / json_divisor,
                    },
                })
                .collect(),
        }
    }

    /// `WriteJsonReport()` — produce the pretty-printed JSON string
    /// (nlohmann `dump(4)`: sorted keys, 4-space indent).
    pub fn to_json_string(&self) -> String {
        // pcbIUScale ToUserUnit: divide (not multiply by a reciprocal) so the
        // double matches the C++ rounding exactly.
        let json_divisor = match self.coordinate_units.as_str() {
            "in" => 25_400_000.0,
            "mils" => 25_400.0,
            _ => 1_000_000.0,
        };
        let report = JsonErcReport {
            schema: "https://schemas.kicad.org/erc.v1.json".to_string(),
            source: self.source.clone(),
            date: self.date.clone(),
            kicad_version: self.kicad_version.clone(),
            coordinate_units: self.coordinate_units.clone(),
            sheets: self
                .sheets
                .iter()
                .map(|(path, uuid_path, vios)| JsonSheet {
                    path: path.clone(),
                    uuid_path: uuid_path.clone(),
                    violations: vios
                        .iter()
                        .map(|v| Self::to_json_violation(v, json_divisor))
                        .collect(),
                })
                .collect(),
            included_severities: self
                .reported_severities
                .iter()
                .filter_map(|s| match s {
                    Severity::Error => Some("error".to_string()),
                    Severity::Warning => Some("warning".to_string()),
                    Severity::Exclusion => Some("exclusion".to_string()),
                    _ => None,
                })
                .collect(),
            ignored_checks: ITEMS_WITH_SEVERITIES
                .iter()
                .filter(|&&code| self.settings.severity(code) == Severity::Ignore)
                .map(|&code| {
                    let info = item_info(code);
                    JsonIgnoredCheck {
                        key: info.settings_key.to_string(),
                        description: info.message.to_string(),
                    }
                })
                .collect(),
        };

        let value = serde_json::to_value(&report).unwrap_or_default();
        let mut out = String::new();
        dump_sorted(&value, 0, &mut out);
        out.push('\n');
        out
    }

    /// `WriteTextReport()` — the plain `.rpt` text report.
    pub fn to_text_string(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("ERC report ({}, Encoding UTF8)\n", self.date));
        out.push_str(&format!(
            "Report includes: {}\n",
            format_severities(&self.reported_severities)
        ));

        let (total, errs, warns) = self.counts();

        for (path, _uuid, vios) in &self.sheets {
            out.push_str(&format!("\n***** Sheet {}\n", path));
            for v in vios {
                let info = item_info(v.violation.code);
                let msg = if v.violation.message.is_empty() {
                    info.message.to_string()
                } else {
                    v.violation.message.clone()
                };
                // RC_ITEM::ShowReport (rc_item.cpp:109):
                // "[key]: message\n    ruleDesc; severity\n    @(x, y): desc\n"
                out.push_str(&format!("[{}]: {}\n", info.settings_key, msg));
                out.push_str(&format!("    ; {}\n", v.severity.to_str()));
                for a in v.affected.iter().take(2) {
                    out.push_str(&format!(
                        "    @({}, {}): {}\n",
                        message_text_from_value(&self.coordinate_units, a.pos_iu.0),
                        message_text_from_value(&self.coordinate_units, a.pos_iu.1),
                        a.description
                    ));
                }
            }
        }

        out.push_str(&format!(
            "\n ** ERC messages: {}  Errors {}  Warnings {}\n",
            total, errs, warns
        ));

        out.push_str("\n ** Ignored checks:\n");
        let mut had = false;
        for &code in ITEMS_WITH_SEVERITIES.iter() {
            if self.settings.severity(code) == Severity::Ignore {
                out.push_str(&format!("    - {}\n", item_info(code).message));
                had = true;
            }
        }
        if !had {
            out.push_str("    - None\n");
        }

        out
    }
}

/// `EDA_UNIT_UTILS::GetLabel(units)` + the IU→user scale factor for a units
/// string accepted by `kicad-cli sch erc --units` ("mm"|"in"|"mils").
/// Internal units are nanometers (`pcbIUScale` = 1e6 IU/mm).
pub fn units_label_and_scale(units: &str) -> (&'static str, f64) {
    match units {
        "in" => ("in", 1.0 / 25_400_000.0),
        "mils" => ("mils", 1.0 / 25_400.0),
        // mm (and the empty default).
        _ => ("mm", 1.0 / 1_000_000.0),
    }
}

/// Build an [`ErcReport`] from raw violations, grouping by sheet and filtering
/// by the reported-severity mask. Positions are converted to the report units.
///
/// `date`, `kicad_version` and `source` are passed in so the report is
/// reproducible / matches the oracle environment. `units` is one of
/// "mm"|"in"|"mils" (`EDA_UNIT_UTILS::GetLabel`).
#[allow(clippy::too_many_arguments)]
pub fn build_report(
    graph: &kicad_sch_conn::connection_graph::ConnectionGraph,
    settings: &ErcSettings,
    violations: &[Violation],
    reported_severities: &[Severity],
    source: String,
    date: String,
    kicad_version: String,
    units: &str,
) -> ErcReport {
    let mask: u32 = reported_severities
        .iter()
        .fold(0u32, |acc, s| acc | (*s as u32));

    let (units_label, _scale) = units_label_and_scale(units);

    // Group by sheet (report order = sheet-list order).
    let n_sheets = graph.sheets().paths.len();
    let mut per_sheet: Vec<Vec<ResolvedViolation>> = vec![Vec::new(); n_sheets];

    // SHEETLIST_ERC_ITEMS_PROVIDER ordering (erc_settings.cpp:328): markers
    // are visited in (x, y) position order per screen, then stable-sorted so
    // errors come before warnings (SetSeverities).
    let mut ordered: Vec<&crate::erc::Violation> = violations.iter().collect();
    ordered.sort_by(|a, b| {
        (a.pos.x, a.pos.y).cmp(&(b.pos.x, b.pos.y))
    });
    ordered.sort_by_key(|v| std::cmp::Reverse(settings.severity(v.code) as u32));

    let item_index = build_item_index(graph);

    for v in ordered {
        let sev = settings.severity(v.code);
        if (sev as u32) & mask == 0 {
            continue;
        }

        // The C++ `GetJsonViolation` emits only the main and aux affected
        // items (max 2), each at its own `GetPosition()` with its
        // `GetItemDescription`. Items not in the index (labels/wires whose
        // descriptions are not yet ported) fall back to the marker position
        // with an empty description.
        let affected = v
            .item_uuids
            .iter()
            .take(2)
            .map(|u| match item_index.get(u) {
                Some((desc, pos)) => AffectedItem {
                    uuid: u.as_string(),
                    description: desc.clone(),
                    pos_iu: (pos.x, pos.y),
                },
                None => AffectedItem {
                    uuid: u.as_string(),
                    description: String::new(),
                    pos_iu: (v.pos.x, v.pos.y),
                },
            })
            .collect();

        let sheet_idx = v.sheet.min(n_sheets.saturating_sub(1));
        let path = &graph.sheets().paths[sheet_idx];
        per_sheet[sheet_idx].push(ResolvedViolation {
            violation: v.clone(),
            severity: sev,
            sheet_path: path.path_human_readable(graph.schematic(), false, false),
            sheet_uuid_path: path.kiid_path().as_string(),
            affected,
        });
    }

    let mut sheets = Vec::new();
    for (sheet_idx, slot) in per_sheet.iter_mut().enumerate() {
        let path = &graph.sheets().paths[sheet_idx];
        sheets.push((
            path.path_human_readable(graph.schematic(), false, false),
            path.kiid_path().as_string(),
            std::mem::take(slot),
        ));
    }

    ErcReport {
        source,
        date,
        kicad_version,
        coordinate_units: units_label.to_string(),
        reported_severities: reported_severities.to_vec(),
        sheets,
        settings: settings.clone(),
    }
}

/// `EDA_UNIT_UTILS::UI::MessageTextFromValue` over **schIUScale** (the text
/// report's units provider, `erc_report.cpp:63`), with the unit label
/// appended: short-form mm = `%.3f` with at most one trailing zero trimmed
/// (`eda_units.cpp:497`), inch = `%.3f`, mils = `%.0f`.
pub fn message_text_from_value(units: &str, iu: i32) -> String {
    const SCH_IU_PER_MM: f64 = 10_000.0;

    let (value, mut text, label) = match units {
        "in" => {
            let v = iu as f64 / (SCH_IU_PER_MM * 25.4);
            (v, format!("{v:.3}"), " in")
        }
        "mils" => {
            let v = iu as f64 / (SCH_IU_PER_MM * 0.0254);
            (v, format!("{v:.0}"), " mils")
        }
        _ => {
            let v = iu as f64 / SCH_IU_PER_MM;
            (v, format!("{v:.3}"), " mm")
        }
    };

    let _ = value;

    // Trim to 2-1/2 digits after the decimal place for short-form mm.
    if units != "in" && units != "mils" {
        let bytes: Vec<char> = text.chars().collect();
        let len = bytes.len();
        if len > 4 && bytes[len - 4] == '.' && bytes[len - 1] == '0' {
            text.truncate(text.len() - 1);
        }
    }

    format!("{text}{label}")
}

/// nlohmann-json `dump(4)`-compatible writer: objects with sorted keys,
/// 4-space indent.
fn dump_sorted(value: &serde_json::Value, indent: usize, out: &mut String) {
    use serde_json::Value;

    let pad = " ".repeat(indent);
    let pad_in = " ".repeat(indent + 4);

    match value {
        Value::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for (i, k) in keys.iter().enumerate() {
                out.push_str(&pad_in);
                out.push_str(&serde_json::to_string(k).unwrap_or_default());
                out.push_str(": ");
                dump_sorted(&map[*k], indent + 4, out);
                if i + 1 < keys.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&pad);
            out.push('}');
        }
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                out.push_str(&pad_in);
                dump_sorted(item, indent + 4, out);
                if i + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&pad);
            out.push(']');
        }
        other => {
            out.push_str(&other.to_string());
        }
    }
}

fn format_severities(sevs: &[Severity]) -> String {
    let mut parts = Vec::new();
    if sevs.contains(&Severity::Error) {
        parts.push("Errors");
    }
    if sevs.contains(&Severity::Warning) {
        parts.push("Warnings");
    }
    if sevs.contains(&Severity::Exclusion) {
        parts.push("Exclusions");
    }
    parts.join(", ")
}

/// `SCH_SHEET_LIST::FillItemMap` + per-type `GetItemDescription`: a UUID →
/// (description, position) index for the item kinds the report can describe
/// (symbols + pins; the corpus violations reference only those).
pub fn build_item_index(
    graph: &kicad_sch_conn::connection_graph::ConnectionGraph,
) -> std::collections::HashMap<kicad_core::kiid::Kiid, (String, kicad_math::vector2d::Vector2I)> {
    use kicad_sch::pin_type::{ElectricalPinType, GraphicPinShape};
    use kicad_sch::sch_screen::SchItem;
    use kicad_sch::template_fieldnames::FieldT;

    let mut index = std::collections::HashMap::new();
    let sch = graph.schematic();

    // `ElectricalPinTypeGetText` (`pin_type.cpp:84`).
    fn pin_type_text(t: ElectricalPinType) -> &'static str {
        match t {
            ElectricalPinType::Input => "Input",
            ElectricalPinType::Output => "Output",
            ElectricalPinType::Bidi => "Bidirectional",
            ElectricalPinType::Tristate => "Tri-state",
            ElectricalPinType::Passive => "Passive",
            ElectricalPinType::Nic => "Free",
            ElectricalPinType::PowerIn => "Power input",
            ElectricalPinType::PowerOut => "Power output",
            ElectricalPinType::OpenCollector => "Open collector",
            ElectricalPinType::OpenEmitter => "Open emitter",
            ElectricalPinType::Nc => "Unconnected",
            _ => "Unspecified",
        }
    }

    // `PinShapeGetText` (`pin_type.cpp:100`).
    fn pin_shape_text(s: GraphicPinShape) -> &'static str {
        match s {
            GraphicPinShape::Line => "Line",
            GraphicPinShape::Inverted => "Inverted",
            GraphicPinShape::Clock => "Clock",
            GraphicPinShape::InvertedClock => "Inverted clock",
            GraphicPinShape::InputLow => "Input low",
            GraphicPinShape::ClockLow => "Clock low",
            GraphicPinShape::OutputLow => "Output low",
            GraphicPinShape::FallingEdgeClock => "Falling edge clock",
            GraphicPinShape::Nonlogic => "NonLogic",
            GraphicPinShape::Inherit => "Unspecified",
        }
    }

    for screen in &sch.screens {
        for entry in &screen.symbols {
            let SchItem::Symbol(symbol) = &screen.file.items[entry.item_idx] else {
                continue;
            };

            let reference = symbol
                .fields
                .iter()
                .find(|f| f.id == FieldT::Reference)
                .map(|f| f.text.text.clone())
                .unwrap_or_default();

            // SCH_SYMBOL::GetItemDescription (`sch_symbol.cpp:3310`).
            index.insert(
                symbol.common.uuid,
                (
                    format!("Symbol {} [{}]", reference, symbol.lib_id.item_name),
                    symbol.pos,
                ),
            );

            for pin in &entry.pins {
                // SCH_PIN::GetItemDescription (`sch_pin.cpp:1747`):
                // "Symbol %s <lib pin desc>", with the visible/hidden + name
                // variants of `getItemDescription` (`sch_pin.cpp:1774`).
                let name = pin.shown_name().to_owned();
                let etype = pin_type_text(pin.pin_type());
                let shape = pin_shape_text(pin.lib_pin.shape);
                let number = &pin.number;

                let pin_desc = match (pin.is_visible(), name.is_empty()) {
                    (true, false) => format!("Pin {number} [{name}, {etype}, {shape}]"),
                    (true, true) => format!("Pin {number} [{etype}, {shape}]"),
                    (false, false) => format!("Hidden pin {number} [{name}, {etype}, {shape}]"),
                    (false, true) => format!("Hidden pin {number} [{etype}, {shape}]"),
                };

                index.insert(
                    pin.uuid,
                    (
                        format!("Symbol {reference} {pin_desc}"),
                        kicad_sch_conn::connection_graph::symbol_pin_position(symbol, pin),
                    ),
                );
            }
        }
    }

    index
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_core::kiid::Kiid;
    use kicad_math::vector2d::Vector2I;

    #[test]
    fn json_report_has_erc_schema_shape() {
        let report = ErcReport {
            source: "x.kicad_sch".into(),
            date: "2026-01-01T00:00:00+0000".into(),
            kicad_version: "9.99.0".into(),
            coordinate_units: "mm".into(),
            reported_severities: vec![Severity::Error, Severity::Warning],
            sheets: vec![(
                "/".into(),
                "/abc".into(),
                vec![ResolvedViolation {
                    violation: Violation {
                        code: crate::ErceT::LabelNotConnected,
                        sheet: 0,
                        pos: Vector2I::new(254000, 254000),
                        item_uuids: vec![Kiid::nil()],
                        message: String::new(),
                    },
                    severity: Severity::Error,
                    sheet_path: "/".into(),
                    sheet_uuid_path: "/abc".into(),
                    affected: vec![AffectedItem {
                        uuid: "u".into(),
                        description: "Label 'x'".into(),
                        pos_iu: (2540, 2540),
                    }],
                }],
            )],
            settings: ErcSettings::new(),
        };

        let json = report.to_json_string();
        assert!(json.contains("\"$schema\": \"https://schemas.kicad.org/erc.v1.json\""));
        assert!(json.contains("\"type\": \"label_dangling\""));
        assert!(json.contains("\"severity\": \"error\""));
        assert!(json.contains("\"description\": \"Label not connected\""));
        // single_global_label defaults to ignore -> listed in ignored_checks.
        assert!(json.contains("single_global_label"));

        let text = report.to_text_string();
        assert!(text.starts_with("ERC report ("));
        assert!(text.contains("***** Sheet /"));
        assert!(text.contains("ERC messages: 1  Errors 1  Warnings 0"));
        // `counts()` is the same tally the footer prints.
        assert_eq!(report.counts(), (1, 1, 0));
    }
}
