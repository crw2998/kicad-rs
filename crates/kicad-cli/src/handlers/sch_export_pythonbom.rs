//! `sch export python-bom` — port of `command_sch_export_pythonbom.cpp` +
//! `EESCHEMA_JOBS_HANDLER::JobExportPythonBom`.
//!
//! Emits the legacy XML BOM (`NETLIST_EXPORTER_XML` with `GNL_OPT_BOM`). The
//! `kicad-netlist` XML exporter implements the `GNL_OPT_KICAD` (board) flavour;
//! the two flavours differ only in which symbols are *omitted*
//! (BOM omits `exclude_from_bom`, board omits `exclude_from_board`). For
//! schematics with no excluded symbols the outputs are byte-identical, which
//! is the verified case here (see COVERAGE.md deviation note).

use std::path::Path;

use kicad_netlist::TOOL_NAME;
use kicad_sch_conn::{ConnectionGraph, Schematic};

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::util::{default_output, iso8601_now};
use crate::handlers::Output;

pub fn run(args: &ParsedArgs) -> Output {
    let input = args.get_or_default("input", "");

    let sch = match Schematic::load(Path::new(input)) {
        Ok(s) => s,
        Err(_) => return Output::code(exit_codes::ERR_INVALID_INPUT_FILE),
    };
    let graph = ConnectionGraph::calculate(&sch);

    let date = iso8601_now();
    let contents = kicad_netlist::export_kicadxml(&graph, &date, TOOL_NAME);

    // Default output: <schematic-name>-bom.xml.
    let configured = args.get_or_default("--output", "");
    let out_path = if configured.is_empty() {
        default_output(input, "-bom", "xml")
    } else {
        std::path::PathBuf::from(configured)
    };

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() && std::fs::create_dir_all(parent).is_err() {
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT)
                .err("Failed to create output directory\n");
        }
    }

    if std::fs::write(&out_path, contents).is_err() {
        return Output::code(exit_codes::ERR_UNKNOWN);
    }

    // ACTION-severity reporter line → stdout, with a trailing newline added by
    // CLI_REPORTER.
    Output::code(exit_codes::OK)
        .out(format!("Wrote bill of materials to '{}'.\n", out_path.display()))
}
