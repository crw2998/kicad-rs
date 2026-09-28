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

use kicad_erc::erc_item::{item_info, ITEMS_WITH_SEVERITIES};
use kicad_erc::erc_report::build_report;
use kicad_erc::{load_settings_for_schematic, run_erc, ErcSettings, Severity};
use kicad_sch_conn::{ConnectionGraph, Schematic};

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::util::{default_output, iso8601_now};
use crate::handlers::Output;

/// NOTE(kicad parity / deviation): `--erc-severity` is a **kicad-cli-rs
/// extension** — upstream `kicad-cli` has no equivalent.  It is the
/// command-line spelling of the `erc.rule_severities` block of a sibling
/// `.kicad_pro`, which already works (`ErcSettings::apply_project_json`) but
/// is undiscoverable from the CLI.  Applied *after* the project file, so an
/// explicit flag wins.
///
/// `spec` is `<rule_id>=error|warning|ignore`; `rule_id` is the bracketed key
/// the text report prints (`ERC_ITEM::GetSettingsKey`).
fn apply_severity_override(settings: &mut ErcSettings, spec: &str) -> Result<(), String> {
    let Some((key, value)) = spec.split_once('=') else {
        return Err(format!(
            "Invalid --erc-severity '{spec}'; expected <rule_id>=error|warning|ignore\n"
        ));
    };
    let key = key.trim();
    let sev = match value.trim() {
        "error" => Severity::Error,
        "warning" => Severity::Warning,
        "ignore" => Severity::Ignore,
        other => {
            return Err(format!(
                "Invalid --erc-severity level '{other}'; expected error, warning or ignore\n"
            ))
        }
    };

    let Some(code) = ITEMS_WITH_SEVERITIES
        .iter()
        .copied()
        .find(|c| item_info(*c).settings_key == key)
    else {
        let mut known: Vec<&str> = ITEMS_WITH_SEVERITIES
            .iter()
            .copied()
            .map(|c| item_info(c).settings_key)
            .filter(|k| !k.is_empty())
            .collect();
        known.sort_unstable();
        known.dedup();
        return Err(format!(
            "Unknown ERC rule id '{key}'.\nKnown ids: {}\n",
            known.join(", ")
        ));
    };

    settings.set_severity(code, sev);
    Ok(())
}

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
    let (mut settings, _exclusions) = load_settings_for_schematic(Path::new(input));

    // `--erc-severity <rule_id>=error|warning|ignore` (repeatable, kicad-cli-rs
    // extension — see `apply_severity_override`).  Applied last so it wins over
    // the project file.
    for spec in args.appended("--erc-severity") {
        if let Err(msg) = apply_severity_override(&mut settings, spec) {
            return Output::code(exit_codes::ERR_ARGS).err(msg);
        }
    }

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

    // TestFootprintLinkIssues (`eeschema/erc.cpp:2413`) — a symbol's
    // `Footprint` field that does not resolve through `fp-lib-table`.  The C++
    // gates it on the cvpcb kiface being loadable; headless we always run it,
    // the same way `test_lib_symbol_issues` is called from here rather than
    // from `run_erc`.
    violations.extend(kicad_erc::footprint_link_issues::test_footprint_link_issues(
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

    // Marker count = filtered violations across all sheets.  `ErcReport::counts`
    // is the same tally the text report's `** ERC messages:` footer prints, so
    // stdout and the `.rpt` cannot drift.
    let (count, errors, warnings) = report.counts();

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
    // INFO → stdout.  This line is byte-faithful to `command_sch_erc.cpp` and
    // must not change.
    out = out.out(format!("Found {count} violations\n"));
    // NOTE(kicad parity / deviation): an **additional** line upstream does not
    // print.  `Found N violations` alone cannot distinguish a clean schematic
    // from a broken one (a real run produced 502 warnings and 0 errors), and
    // the split was previously only available in the `.rpt`.  Any stdout oracle
    // comparison must therefore compare the upstream line, not the whole
    // stream.
    out = out.out(format!("Errors {errors}  Warnings {warnings}\n"));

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
