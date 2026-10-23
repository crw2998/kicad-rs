//! In-process DRC run for the follow viewer's marker overlay (wave-2
//! supervision).
//!
//! Runs the SAME `kicad-drc` engine `pcbr drc` uses — the full Tier A/B/C
//! clearance + dimensional + connectivity provider set (`run_all_drc`, not the
//! `--quick` subset) — on the CURRENT served board bytes, and shapes the result
//! into the `{type:"drc", …}` WebSocket frame the browser overlays as markers
//! and lists in a side panel.
//!
//! This runs on a background worker thread (see `serve.rs`), so it must never
//! panic: parse / engine failures come back as a frame carrying an `error`.

use kicad_drc::drc_rule::Severity;
use kicad_drc::run_all::{run_all_drc, DrcRunOptions, DrcUnits};
use serde_json::{json, Value};

/// IU per millimetre (the DRC report is in mm; the viewer overlay is world IU).
const IU_PER_MM: f64 = 1_000_000.0;

/// Run DRC on `board_bytes` and return the `{type:"drc", …}` frame.
///
/// `board_path` is used to locate the sibling `.kicad_pro` (per-netclass
/// clearances) and `.kicad_dru` (custom rules), exactly as `pcbr drc` does, so
/// the follow viewer's count matches `pcbr drc` / KiCad on the same board.
pub fn run_frame(board_bytes: &[u8], board_path: &str) -> Value {
    let board = match kicad_pcb::load_board_bytes(board_bytes, board_path) {
        Ok(b) => b,
        Err(e) => return err_frame(&format!("parse: {e}")),
    };

    let project = sibling_json(board_path, "kicad_pro");
    let dru = sibling_text(board_path, "kicad_dru");

    let mask = Severity::Error as u32 | Severity::Warning as u32 | Severity::Exclusion as u32;
    let options = DrcRunOptions {
        units: DrcUnits::Mm,
        report_all_track_errors: true,
        check_parity: false,
        board_path: Some(std::path::Path::new(board_path)),
        severity_mask: mask,
        quick: false,
        // STARVED_THERMAL needs the zone filler's refilled fill geometry (a
        // downstream crate pcbui does not link — the same reason `kicad-drc`
        // itself cannot). Like `pcbr drc` when no filler input is built, it is a
        // no-op here; every other Tier A/B/C + clearance + connectivity check
        // runs in full.
        zone_connections: None,
        providers: kicad_drc::run_all::DrcProviderSet::ALL,
    };

    let result = match run_all_drc(&board, project.as_ref(), dru.as_deref(), &options) {
        Ok(r) => r,
        Err(e) => return err_frame(&e.join("; ")),
    };

    let mut markers = Vec::new();
    let mut errors = 0u32;
    let mut warnings = 0u32;
    for v in result
        .violations
        .iter()
        .chain(result.unconnected.iter())
        .chain(result.parity.iter())
    {
        match v.severity {
            Severity::Error => errors += 1,
            Severity::Warning => warnings += 1,
            _ => {}
        }
        if let Some(m) = marker_json(v) {
            markers.push(m);
        }
    }
    let count = result.violations.len() + result.unconnected.len() + result.parity.len();

    json!({
        "type": "drc",
        "count": count,
        "errors": errors,
        "warnings": warnings,
        "markers": markers,
    })
}

/// One resolved violation → an overlay marker (locus in world IU + severity +
/// message + affected KIIDs). `None` for an unpositioned violation (count only).
fn marker_json(v: &kicad_drc::ResolvedViolation) -> Option<Value> {
    let (sev_num, sev_str) = match v.severity {
        Severity::Error => (0, "error"),
        Severity::Warning => (1, "warning"),
        Severity::Exclusion => (2, "exclusion"),
        _ => (1, "warning"),
    };
    // Locus = the first affected item's located anchor (mm, snapped near the
    // marker for track-like items) → world IU.
    let a = v.affected.first()?;
    let kiids: Vec<String> = v.affected.iter().map(|a| a.uuid.clone()).collect();
    Some(json!({
        "x": a.pos.0 * IU_PER_MM,
        "y": a.pos.1 * IU_PER_MM,
        "severity": sev_num,
        "sev": sev_str,
        "code": v.item.settings_key(),
        "message": v.item.error_message(),
        "kiids": kiids,
    }))
}

fn err_frame(msg: &str) -> Value {
    json!({"type": "drc", "error": msg, "count": 0, "errors": 0, "warnings": 0, "markers": []})
}

/// Parse a sibling file (`<board>.<ext>`) as JSON.
fn sibling_json(board_path: &str, ext: &str) -> Option<Value> {
    let p = std::path::Path::new(board_path).with_extension(ext);
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

/// Read a sibling file (`<board>.<ext>`) as text.
fn sibling_text(board_path: &str, ext: &str) -> Option<String> {
    let p = std::path::Path::new(board_path).with_extension(ext);
    std::fs::read_to_string(p).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interf_u_reports_edge_clearance() {
        let path = "/usr/share/kicad/demos/interf_u/interf_u.kicad_pcb";
        let Ok(bytes) = std::fs::read(path) else {
            eprintln!("skip: {path} absent");
            return;
        };
        let frame = run_frame(&bytes, path);
        assert_eq!(frame["type"], "drc");
        assert!(frame.get("error").is_none(), "unexpected DRC error: {frame}");
        let markers = frame["markers"].as_array().unwrap();
        // interf_u deterministically flags a copper_edge_clearance error
        // (zone_connections-independent), so there is at least one located
        // error marker with affected KIIDs.
        assert!(
            markers
                .iter()
                .any(|m| m["sev"] == "error" && !m["kiids"].as_array().unwrap().is_empty()),
            "expected a located error marker, got {markers:?}"
        );
    }
}
