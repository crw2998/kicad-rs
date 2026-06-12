//! `sch erc` — port of `command_sch_erc.cpp` +
//! `EESCHEMA_JOBS_HANDLER::JobSchErc`.
//!
//! Wires the `kicad-erc` engine: load the schematic, build the connection
//! graph, run all ported ERC checks, then group/format the report exactly as
//! `ERC_REPORT::WriteJsonReport`/`WriteTextReport`.
//!
//! Parity scope: the CLI option translation (severity mask, units, report
//! format, default output naming), the stdout summary lines, and the exit
//! codes are byte-faithful. The report-document parity (affected-item
//! descriptions, non-mm coordinate units) is bounded by the `kicad-erc`
//! report port — see COVERAGE.md.

use std::path::Path;

use kicad_erc::erc_report::build_report;
use kicad_erc::{load_settings_for_schematic, run_erc, Severity};
use kicad_sch_conn::{ConnectionGraph, Schematic};

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::util::{default_output, iso8601_now};
use crate::handlers::Output;

pub fn run(args: &ParsedArgs) -> Output {
    let input = args.get_or_default("input", "");

    // --- units validation (command_sch_erc.cpp) ---
    let units = args.get_or_default("--units", "mm");
    if !matches!(units, "mm" | "in" | "mils") && !units.is_empty() {
        return Output::code(exit_codes::ERR_ARGS).err("Invalid units specified\n");
    }

    // --- format validation ---
    let format = args.get_or_default("--format", "report");
    if !matches!(format, "report" | "json") {
        return Output::code(exit_codes::ERR_ARGS).err("Invalid report format\n");
    }

    // --- severity mask (command_sch_erc.cpp doPerform) ---
    // JOB_RC default m_severity = ERROR | WARNING.
    let mut severity = 0u32;
    if args.flag("--severity-all") {
        severity = Severity::Error as u32 | Severity::Warning as u32 | Severity::Exclusion as u32;
    }
    if args.flag("--severity-error") {
        severity |= Severity::Error as u32;
    }
    if args.flag("--severity-warning") {
        severity |= Severity::Warning as u32;
    }
    if args.flag("--severity-exclusions") {
        severity |= Severity::Exclusion as u32;
    }
    let mask = if severity != 0 {
        severity
    } else {
        Severity::Error as u32 | Severity::Warning as u32
    };

    let reported: Vec<Severity> = [Severity::Error, Severity::Warning, Severity::Exclusion]
        .into_iter()
        .filter(|s| (*s as u32) & mask != 0)
        .collect();

    // --- load + run ---
    let sch = match Schematic::load(Path::new(input)) {
        Ok(s) => s,
        Err(_) => return Output::code(exit_codes::ERR_INVALID_INPUT_FILE),
    };
    let graph = ConnectionGraph::calculate(&sch);

    // Load default severities + the project (.kicad_pro) `erc` overrides
    // (rule_severities + pin_map), mirroring SCHEMATIC::ErcSettings().
    let (settings, _exclusions) = load_settings_for_schematic(Path::new(input));
    let mut violations = run_erc(&graph, &settings, false);

    // TestLibSymbolIssues (library-presence subset) — the settings dir is
    // <major.minor> under KICAD_CONFIG_HOME.
    let settings_version = {
        let mut it = crate::handlers::version::MAJOR_MINOR_PATCH.split('.');
        match (it.next(), it.next()) {
            (Some(maj), Some(min)) => format!("{maj}.{min}"),
            _ => String::new(),
        }
    };
    violations.extend(kicad_erc::lib_symbol_issues::test_lib_symbol_issues(
        &graph,
        &settings,
        &settings_version,
    ));

    let date = iso8601_now();
    // WriteJsonReport: source = wxFileName( sch->GetFileName() ).GetFullName()
    // (file name with extension, no directory).
    let source = Path::new(input)
        .file_name()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| input.to_string());

    let report = build_report(
        &graph,
        &settings,
        &violations,
        &reported,
        source,
        date,
        crate::handlers::version::MAJOR_MINOR_PATCH.to_string(),
        units,
    );

    // Marker count = filtered violations across all sheets.
    let count: usize = report.sheets.iter().map(|(_, _, v)| v.len()).sum();

    let contents = if format == "json" {
        report.to_json_string()
    } else {
        report.to_text_string()
    };

    // --- output path resolution (JobSchErc) ---
    let configured = args.get_or_default("--output", "");
    let ext = if format == "json" { "json" } else { "rpt" };
    let out_path = if configured.is_empty() {
        default_output(input, "-erc", ext)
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
    // INFO → stdout.
    out = out.out(format!("Found {count} violations\n"));

    if std::fs::write(&out_path, contents).is_err() {
        return out
            .err(format!("Unable to save ERC report to {}\n", out_path.display()))
            .code_set(exit_codes::ERR_INVALID_OUTPUT_CONFLICT);
    }

    // ACTION → stdout.
    out = out.out(format!("Saved ERC Report to {}\n", out_path.display()));

    if args.flag("--exit-code-violations") && count > 0 {
        return out.code_set(exit_codes::ERR_RC_VIOLATIONS);
    }

    out
}
