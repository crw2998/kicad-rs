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
    /// Position in report units (mm).
    pub pos: (f64, f64),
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
    fn to_json_violation(v: &ResolvedViolation) -> JsonViolation {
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
                    pos: Coordinate { x: a.pos.0, y: a.pos.1 },
                })
                .collect(),
        }
    }

    /// `WriteJsonReport()` — produce the pretty-printed JSON string.
    pub fn to_json_string(&self) -> String {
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
                    violations: vios.iter().map(Self::to_json_violation).collect(),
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

        serde_json::to_string_pretty(&report).unwrap_or_default()
    }

    /// `WriteTextReport()` — the plain `.rpt` text report.
    pub fn to_text_string(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("ERC report ({}, Encoding UTF8)\n", self.date));
        out.push_str(&format!(
            "Report includes: {}\n",
            format_severities(&self.reported_severities)
        ));

        let mut total = 0;
        let mut errs = 0;
        let mut warns = 0;

        for (path, _uuid, vios) in &self.sheets {
            out.push_str(&format!("\n***** Sheet {}\n", path));
            for v in vios {
                total += 1;
                match v.severity {
                    Severity::Error => errs += 1,
                    Severity::Warning => warns += 1,
                    _ => {}
                }
                let info = item_info(v.violation.code);
                let msg = if v.violation.message.is_empty() {
                    info.message.to_string()
                } else {
                    v.violation.message.clone()
                };
                let sev = match v.severity {
                    Severity::Error => "Error: ",
                    Severity::Warning => "Warning: ",
                    _ => "",
                };
                out.push_str(&format!("[{}]: {}{}\n", info.settings_key, sev, msg));
                let u = &self.coordinate_units;
                for a in &v.affected {
                    out.push_str(&format!(
                        "    @({} {u}, {} {u}): {}\n",
                        format_coord(a.pos.0),
                        format_coord(a.pos.1),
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

    let (units_label, scale) = units_label_and_scale(units);

    // Group by sheet (report order = sheet-list order).
    let n_sheets = graph.sheets().paths.len();
    let mut per_sheet: Vec<Vec<ResolvedViolation>> = vec![Vec::new(); n_sheets];

    for v in violations {
        let sev = settings.severity(v.code);
        if (sev as u32) & mask == 0 {
            continue;
        }

        // The C++ `GetJsonViolation` emits only the main and aux affected
        // items (max 2), each at its own `GetPosition()`. The Rust violation
        // does not resolve per-item geometry yet, so we use the marker
        // position for the main item (which the C++ places at the main item)
        // and cap to the first two ids. See COVERAGE.md "report descriptions".
        let affected = v
            .item_uuids
            .iter()
            .take(2)
            .map(|u| AffectedItem {
                uuid: u.as_string(),
                description: String::new(),
                pos: (v.pos.x as f64 * scale, v.pos.y as f64 * scale),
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

/// Lower-precision readable coordinate (`MessageTextFromValue`): up to 4
/// fractional digits with trailing zeros trimmed.
fn format_coord(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0');
    let s = s.trim_end_matches('.');
    if s.is_empty() || s == "-" {
        "0".to_string()
    } else {
        s.to_string()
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
                        pos: (0.254, 0.254),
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
    }
}
