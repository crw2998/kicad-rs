//! Port of `drc_report.cpp` and the JSON schema from
//! `include/rc_json_schema.h`: the plain-text and JSON DRC report writers used
//! by `kicad-cli pcb drc`.
//!
//! The serialized shape matches `RC_JSON::DRC_REPORT` field-for-field so a
//! produced report can be diffed against `kicad-cli pcb drc --format json`.

use serde::Serialize;

use crate::drc_item::{DrcCode, DrcItem, DRCE_TABLE};
use crate::drc_rule::Severity;

/// A located affected item, paired by the report writer from the board's item
/// map (`RC_JSON::AFFECTED_ITEM`). Positions are in report units.
#[derive(Debug, Clone)]
pub struct AffectedItem {
    pub uuid: String,
    pub description: String,
    pub pos: (f64, f64),
}

/// A resolved violation ready for reporting: a [`DrcItem`] plus its severity
/// and located affected items.
#[derive(Debug, Clone)]
pub struct ResolvedViolation {
    pub item: DrcItem,
    pub severity: Severity,
    pub affected: Vec<AffectedItem>,
    pub excluded: bool,
    pub comment: String,
}

fn severity_string(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Action => "action",
        Severity::Info => "info",
        Severity::Exclusion => "exclusion",
        Severity::Debug => "debug",
        _ => "",
    }
}

// ---------------------------------------------------------------------------
// JSON schema mirror (RC_JSON)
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
    #[serde(skip_serializing_if = "is_false")]
    excluded: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    comment: String,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Serialize)]
struct JsonIgnoredCheck {
    key: String,
    description: String,
}

#[derive(Debug, Serialize)]
struct JsonDrcReport {
    #[serde(rename = "$schema")]
    schema: String,
    source: String,
    date: String,
    kicad_version: String,
    #[serde(rename = "type")]
    report_type: String,
    coordinate_units: String,
    violations: Vec<JsonViolation>,
    unconnected_items: Vec<JsonViolation>,
    schematic_parity: Vec<JsonViolation>,
    included_severities: Vec<String>,
    ignored_checks: Vec<JsonIgnoredCheck>,
}

/// Port of `DRC_REPORT`. Built from resolved violations grouped into the three
/// report sections the schema distinguishes.
pub struct DrcReport {
    pub source: String,
    pub date: String,
    pub kicad_version: String,
    pub coordinate_units: String,
    pub reported_severities: Vec<Severity>,
    pub violations: Vec<ResolvedViolation>,
    pub unconnected_items: Vec<ResolvedViolation>,
    pub schematic_parity: Vec<ResolvedViolation>,
    /// Settings keys of checks ignored in the project.
    pub ignored_checks: Vec<DrcCode>,
}

impl DrcReport {
    fn to_json_violation(v: &ResolvedViolation) -> JsonViolation {
        JsonViolation {
            violation_type: v.item.settings_key().to_string(),
            description: v.item.error_message(),
            severity: severity_string(v.severity).to_string(),
            items: v
                .affected
                .iter()
                .map(|a| JsonAffectedItem {
                    uuid: a.uuid.clone(),
                    description: a.description.clone(),
                    pos: Coordinate { x: a.pos.0, y: a.pos.1 },
                })
                .collect(),
            excluded: v.excluded,
            comment: v.comment.clone(),
        }
    }

    /// `WriteJsonReport()` — produce the pretty-printed JSON string.
    pub fn to_json_string(&self) -> String {
        let report = JsonDrcReport {
            schema: "https://schemas.kicad.org/drc.v1.json".to_string(),
            source: self.source.clone(),
            date: self.date.clone(),
            kicad_version: self.kicad_version.clone(),
            report_type: "drc".to_string(),
            coordinate_units: self.coordinate_units.clone(),
            violations: self.violations.iter().map(Self::to_json_violation).collect(),
            unconnected_items: self
                .unconnected_items
                .iter()
                .map(Self::to_json_violation)
                .collect(),
            schematic_parity: self
                .schematic_parity
                .iter()
                .map(Self::to_json_violation)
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
            ignored_checks: self
                .ignored_checks
                .iter()
                .map(|code| JsonIgnoredCheck {
                    key: code.settings_key().to_string(),
                    description: code.title().to_string(),
                })
                .collect(),
        };

        // `std::setw(4)` → 4-space indentation. serde_json with the
        // preserve_order feature keeps the schema field order.
        serde_json::to_string_pretty(&report).unwrap_or_default()
    }

    /// `WriteTextReport()` — the plain `.rpt` text report.
    pub fn to_text_string(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("** Drc report for {} **\n", self.source));
        out.push_str(&format!("** Created on {} **\n", self.date));
        out.push_str(&format!(
            "** Report includes: {} **\n",
            format_severities(&self.reported_severities)
        ));

        out.push_str(&format!("\n** Found {} DRC violations **\n", self.violations.len()));
        for v in &self.violations {
            out.push_str(&Self::show_report(v));
        }

        out.push_str(&format!(
            "\n** Found {} unconnected pads **\n",
            self.unconnected_items.len()
        ));
        for v in &self.unconnected_items {
            out.push_str(&Self::show_report(v));
        }

        out.push_str(&format!(
            "\n** Found {} Footprint errors **\n",
            self.schematic_parity.len()
        ));
        for v in &self.schematic_parity {
            out.push_str(&Self::show_report(v));
        }

        out.push_str("\n** Ignored checks **\n");
        if self.ignored_checks.is_empty() {
            out.push_str("    - None\n");
        } else {
            for code in &self.ignored_checks {
                out.push_str(&format!("    - {}\n", code.title()));
            }
        }

        out.push_str("\n** End of Report **\n");
        out
    }

    /// `RC_ITEM::ShowReport()` for a single violation.
    fn show_report(v: &ResolvedViolation) -> String {
        let mut severity = severity_string(v.severity).to_string();
        if v.excluded {
            severity += " (excluded)";
        }
        let err = v.item.error_message();
        let rule = v.item.violating_rule_desc();

        let main = v.affected.first();
        let aux = v.affected.get(1);

        let mut msg = match (main, aux) {
            (Some(m), Some(a)) => format!(
                "[{}]: {}\n    {}; {}\n    @({}, {}): {}\n    @({}, {}): {}\n",
                v.item.settings_key(),
                err,
                rule,
                severity,
                m.pos.0,
                m.pos.1,
                m.description,
                a.pos.0,
                a.pos.1,
                a.description,
            ),
            (Some(m), None) => format!(
                "[{}]: {}\n    {}; {}\n    @({}, {}): {}\n",
                v.item.settings_key(),
                err,
                rule,
                severity,
                m.pos.0,
                m.pos.1,
                m.description,
            ),
            _ => format!(
                "[{}]: {}\n    {}; {}\n",
                v.item.settings_key(),
                err,
                rule,
                severity
            ),
        };

        if v.excluded && !v.comment.is_empty() {
            msg.push_str(&format!("    {}\n", v.comment));
        }

        msg
    }
}

/// `formatSeverities()` — a comma-separated human-readable severity list.
fn format_severities(severities: &[Severity]) -> String {
    let mut parts = Vec::new();
    if severities.contains(&Severity::Error) {
        parts.push("Errors");
    }
    if severities.contains(&Severity::Warning) {
        parts.push("Warnings");
    }
    if severities.contains(&Severity::Exclusion) {
        parts.push("Exclusions");
    }
    parts.join(", ")
}

/// All DRC codes with their settings keys (for the report's "ignored checks"
/// section and external tooling) — re-exported from the item table.
pub fn all_drc_codes() -> impl Iterator<Item = DrcCode> {
    DRCE_TABLE.iter().map(|(c, _, _)| *c)
}
