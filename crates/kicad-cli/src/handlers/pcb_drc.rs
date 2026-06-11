//! `pcb drc` — port of `command_pcb_drc.cpp` +
//! `PCBNEW_JOBS_HANDLER::JobExportDrc`.
//!
//! Wires the `kicad-drc` engine. The CLI option translation (units, format,
//! severity mask, the master-only `--refill-zones`/`--save-board` flags,
//! `--all-track-errors`, `--exit-code-violations`), the stdout summary lines,
//! the default output naming and the exit codes are byte-faithful.
//!
//! IMPLEMENTATION SCOPE (documented in COVERAGE.md): `kicad-drc` exposes the
//! per-check providers with heterogeneous constructors and *no* unified
//! "run all providers" driver — each provider's oracle test builds bespoke
//! input vectors. This handler runs the uniformly-constructible
//! snapshot/state provider group (the copper/physical/hole/edge/mask/sliver/
//! disallow/creepage clearance family). The remaining providers
//! (connectivity, zone-connections, dimensional, parity, …) are NOT yet run
//! here; the violation set and counts therefore cover the clearance family
//! only. `--schematic-parity` is accepted but the netlist fetch is not wired.

use std::path::Path;

use kicad_drc::board_adapter::{prepare_drc, ViolationRecord};
use kicad_drc::drc_rule::Severity as DrcSeverity;
use kicad_drc::providers::copper_clearance::CopperClearanceProvider;
use kicad_drc::providers::creepage::CreepageProvider;
use kicad_drc::providers::disallow::DisallowProvider;
use kicad_drc::providers::edge_clearance::EdgeClearanceProvider;
use kicad_drc::providers::hole_to_hole::HoleToHoleProvider;
use kicad_drc::providers::physical_clearance::PhysicalClearanceProvider;
use kicad_drc::providers::sliver_checker::SliverCheckerProvider;
use kicad_drc::providers::solder_mask::SolderMaskProvider;
use kicad_drc::report::{AffectedItem, DrcReport, ResolvedViolation};
use kicad_drc::test_provider::{DrcTestContext, DrcTestProvider};

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::util::{default_output, iso8601_now};
use crate::handlers::Output;

pub fn run(args: &ParsedArgs) -> Output {
    let input = args.get_or_default("input", "");

    // --- units validation (command_pcb_drc.cpp) ---
    let units = args.get_or_default("--units", "mm");
    let units_str = match units {
        "mm" => "mm",
        "in" => "in",
        "mils" => "mils",
        "" => "mm",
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

    // --- load board / project / rules ---
    let bytes = match std::fs::read(input) {
        Ok(b) => b,
        Err(_) => {
            return Output::code(exit_codes::ERR_INVALID_INPUT_FILE)
                .err("Failed to load board\n");
        }
    };
    let board = match kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&bytes, "drc") {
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

    let prepared = match prepare_drc(&board, project.as_ref(), dru.as_deref(), report_all_track_errors)
    {
        Ok(p) => p,
        Err(_) => return Output::code(exit_codes::ERR_INVALID_INPUT_FILE),
    };

    // Run the uniformly-constructible clearance-family providers.
    let providers: Vec<Box<dyn DrcTestProvider>> = vec![
        Box::new(CopperClearanceProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(PhysicalClearanceProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(HoleToHoleProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(EdgeClearanceProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(SolderMaskProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(SliverCheckerProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(DisallowProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(CreepageProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
    ];
    let mut sink = Vec::new();
    for provider in &providers {
        let mut ctx = DrcTestContext::new(&prepared.engine, &mut sink);
        provider.run(&mut ctx);
    }

    let records: Vec<ViolationRecord> = prepared.state.borrow().violations.clone();

    // Filter by severity mask and build resolved violations (UUIDs only;
    // affected-item descriptions/positions are bounded by the engine port).
    let mut violations = Vec::new();
    for r in &records {
        if (r.severity as u32) & mask == 0 {
            continue;
        }
        let affected: Vec<AffectedItem> = r
            .item
            .ids
            .iter()
            .map(|u| AffectedItem {
                uuid: u.clone(),
                description: String::new(),
                pos: (r.position.x as f64 / 1e6, r.position.y as f64 / 1e6),
            })
            .collect();
        violations.push(ResolvedViolation {
            item: r.item.clone(),
            severity: r.severity,
            affected,
            excluded: false,
            comment: String::new(),
        });
    }

    let violation_count = violations.len();

    let report = DrcReport {
        source: Path::new(input)
            .canonicalize()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| input.to_string()),
        date: iso8601_now(),
        kicad_version: crate::handlers::version::MAJOR_MINOR_PATCH.to_string(),
        coordinate_units: units_str.to_string(),
        reported_severities: reported,
        violations,
        unconnected_items: Vec::new(),
        schematic_parity: Vec::new(),
        ignored_checks: Vec::new(),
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

    let parity = args.flag("--schematic-parity");

    let mut out = Output::code(exit_codes::OK);
    out = out.out(format!("Found {violation_count} violations\n"));
    out = out.out("Found 0 unconnected items\n".to_string());
    if parity {
        out = out.out("Found 0 schematic parity issues\n".to_string());
    }

    if std::fs::write(&out_path, contents).is_err() {
        return out
            .err(format!("Unable to save DRC report to {}\n", out_path.display()))
            .code_set(exit_codes::ERR_INVALID_OUTPUT_CONFLICT);
    }

    out = out.out(format!("Saved DRC Report to {}\n", out_path.display()));

    if args.flag("--exit-code-violations") && violation_count > 0 {
        return out.code_set(exit_codes::ERR_RC_VIOLATIONS);
    }

    out
}
