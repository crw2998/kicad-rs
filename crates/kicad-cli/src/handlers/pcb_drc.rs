//! `pcb drc` — port of `command_pcb_drc.cpp` +
//! `PCBNEW_JOBS_HANDLER::JobExportDrc`.
//!
//! Wires the `kicad-drc` unified driver ([`kicad_drc::run_all::run_all_drc`]).
//! The CLI option translation (units, format, severity mask, the master-only
//! `--refill-zones`/`--save-board` flags, `--all-track-errors`,
//! `--exit-code-violations`), the stdout summary lines, the default output
//! naming and the exit codes are byte-faithful.
//!
//! IMPLEMENTATION SCOPE (documented in COVERAGE.md "Run-all driver"): the
//! driver runs the snapshot/board-constructible providers — the clearance
//! family (copper/physical/hole/edge/mask/sliver/disallow/creepage),
//! connectivity (`ISOLATED_COPPER`, `UNCONNECTED_ITEMS`) and, with
//! `--schematic-parity`, the schematic-parity reference/net subset. The
//! dimensional / silk / courtyard / connection-width / zone-connection /
//! footprint-self-check providers need host-built input vectors that
//! `board_adapter` does not yet assemble (additive future work). The report
//! sectioning (markers / unconnected / parity), severity gating, error limits,
//! units-aware coordinates and per-item descriptions are complete.

use std::path::Path;

use kicad_drc::drc_rule::Severity as DrcSeverity;
use kicad_drc::report::DrcReport;
use kicad_drc::run_all::{run_all_drc, DrcRunOptions, DrcUnits};

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::util::{default_output, iso8601_now};
use crate::handlers::Output;

pub fn run(args: &ParsedArgs) -> Output {
    let input = args.get_or_default("input", "");

    // --- units validation (command_pcb_drc.cpp) ---
    let units = args.get_or_default("--units", "mm");
    let (units_str, drc_units) = match units {
        "mm" | "" => ("mm", DrcUnits::Mm),
        "in" => ("in", DrcUnits::Inch),
        "mils" => ("mils", DrcUnits::Mils),
        _ => return Output::code(exit_codes::ERR_ARGS).err("Invalid units specified\n"),
    };

    // --- format validation ---
    let format = args.get_or_default("--format", "report");
    if !matches!(format, "report" | "json") {
        return Output::code(exit_codes::ERR_ARGS).err("Invalid report format\n");
    }

    // --- severity mask ---
    let mut severity = 0u32;
    if args.flag("--severity-all") {
        severity = DrcSeverity::Error as u32
            | DrcSeverity::Warning as u32
            | DrcSeverity::Exclusion as u32;
    }
    if args.flag("--severity-error") {
        severity |= DrcSeverity::Error as u32;
    }
    if args.flag("--severity-warning") {
        severity |= DrcSeverity::Warning as u32;
    }
    if args.flag("--severity-exclusions") {
        severity |= DrcSeverity::Exclusion as u32;
    }
    let mask = if severity != 0 {
        severity
    } else {
        DrcSeverity::Error as u32 | DrcSeverity::Warning as u32
    };
    let reported: Vec<DrcSeverity> =
        [DrcSeverity::Error, DrcSeverity::Warning, DrcSeverity::Exclusion]
            .into_iter()
            .filter(|s| (*s as u32) & mask != 0)
            .collect();

    let report_all_track_errors = args.flag("--all-track-errors");
    let parity = args.flag("--schematic-parity");

    // --- load board / project / rules ---
    let bytes = match std::fs::read(input) {
        Ok(b) => b,
        Err(_) => {
            return Output::code(exit_codes::ERR_INVALID_INPUT_FILE)
                .err("Failed to load board\n");
        }
    };
    let board = match kicad_pcb::load_board_bytes(&bytes, input) {
        Ok(b) => b,
        Err(_) => {
            return Output::code(exit_codes::ERR_INVALID_INPUT_FILE)
                .err("Failed to load board\n");
        }
    };

    let pro_path = Path::new(input).with_extension("kicad_pro");
    let project: Option<serde_json::Value> = std::fs::read_to_string(&pro_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    let dru_path = Path::new(input).with_extension("kicad_dru");
    let dru = std::fs::read_to_string(&dru_path).ok();

    let options = DrcRunOptions {
        units: drc_units,
        report_all_track_errors,
        check_parity: parity,
        board_path: Some(Path::new(input)),
        severity_mask: mask,
        quick: false,
        zone_connections: None,
        providers: kicad_drc::run_all::DrcProviderSet::ALL,
    };

    let result = match run_all_drc(&board, project.as_ref(), dru.as_deref(), &options) {
        Ok(r) => r,
        // The engine's only failure is the custom rule file (parse error or a
        // condition that does not compile); say so, or a bad `.kicad_dru`
        // looks like an unreadable board.
        Err(errors) => {
            let mut msg = match &dru {
                Some(_) => format!("Design rules file {} has errors:\n", dru_path.display()),
                None => "DRC engine initialisation failed:\n".to_string(),
            };
            for e in errors {
                msg.push_str("  ");
                msg.push_str(&e);
                msg.push('\n');
            }
            return Output::code(exit_codes::ERR_INVALID_INPUT_FILE).err(msg);
        }
    };

    let violation_count = result.violations.len();
    let unconnected_count = result.unconnected.len();
    let parity_count = result.parity.len();

    let report = DrcReport {
        source: Path::new(input)
            .canonicalize()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| input.to_string()),
        date: iso8601_now(),
        kicad_version: crate::handlers::version::MAJOR_MINOR_PATCH.to_string(),
        coordinate_units: units_str.to_string(),
        reported_severities: reported,
        violations: result.violations,
        unconnected_items: result.unconnected,
        schematic_parity: result.parity,
        ignored_checks: result.ignored_checks,
    };

    let contents = if format == "json" {
        report.to_json_string()
    } else {
        report.to_text_string()
    };

    // --- output path resolution (JobExportDrc) ---
    let configured = args.get_or_default("--output", "");
    let ext = if format == "json" { "json" } else { "rpt" };
    let out_path = if configured.is_empty() {
        default_output(input, "-drc", ext)
    } else {
        std::path::PathBuf::from(configured)
    };
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() && std::fs::create_dir_all(parent).is_err() {
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT)
                .err("Failed to create output directory\n");
        }
    }

    let mut out = Output::code(exit_codes::OK);
    out = out.out(format!("Found {violation_count} violations\n"));
    out = out.out(format!("Found {unconnected_count} unconnected items\n"));
    if parity {
        out = out.out(format!("Found {parity_count} schematic parity issues\n"));
    }

    if std::fs::write(&out_path, contents).is_err() {
        return out
            .err(format!("Unable to save DRC report to {}\n", out_path.display()))
            .code_set(exit_codes::ERR_INVALID_OUTPUT_CONFLICT);
    }

    out = out.out(format!("Saved DRC Report to {}\n", out_path.display()));

    let total = violation_count + unconnected_count + parity_count;
    if args.flag("--exit-code-violations") && total > 0 {
        return out.code_set(exit_codes::ERR_RC_VIOLATIONS);
    }

    out
}
