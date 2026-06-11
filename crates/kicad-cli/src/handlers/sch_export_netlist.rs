//! `sch export netlist` — port of `command_sch_export_netlist.cpp` +
//! `EESCHEMA_JOBS_HANDLER::JobExportNetlist`.
//!
//! The six writer-backed formats (kicadsexpr, kicadxml, cadstar, orcadpcb2,
//! pads, allegro) are wired to `kicad-netlist`. The SPICE formats
//! (`spice`, `spicemodel`) require the `NETLIST_EXPORTER_SPICE` simulation
//! pipeline, which is not ported; they emit a documented not-implemented
//! diagnostic (see COVERAGE.md).

use std::path::Path;

use kicad_netlist::TOOL_NAME;
use kicad_sch_conn::{ConnectionGraph, Schematic};

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::util::{default_output, iso8601_now};
use crate::handlers::Output;

pub fn run(args: &ParsedArgs) -> Output {
    let input = args.get_or_default("input", "");

    // command_sch_export_netlist.cpp:56 — explicit existence check before any
    // format validation, with its own message + exit code.
    if !Path::new(input).is_file() {
        return Output::code(exit_codes::ERR_INVALID_INPUT_FILE)
            .err("Schematic file does not exist or is not accessible\n");
    }

    let format = args.get_or_default("--format", "kicadsexpr");

    // command_sch_export_netlist.cpp:62 — format validation (ERR_ARGS on bad).
    let ext = match format {
        "kicadsexpr" => "net",
        "kicadxml" => "xml",
        "cadstar" => "frp",
        "orcadpcb2" => "net",
        "pads" => "asc",
        "allegro" => "txt",
        "spice" | "spicemodel" => "cir",
        _ => {
            return Output::code(exit_codes::ERR_ARGS).err("Invalid format\n");
        }
    };

    // SPICE pipelines are not ported. Mirror the C++ exit path
    // (ERR_UNKNOWN, after a diagnostic). Documented for the closer.
    if format == "spice" || format == "spicemodel" {
        return Output::code(exit_codes::ERR_UNKNOWN).err(
            "SPICE netlist export is not implemented in kicad-cli-rs\n",
        );
    }

    // JobExportNetlist: load the schematic (ERR_INVALID_INPUT_FILE on failure).
    let sch = match Schematic::load(Path::new(input)) {
        Ok(s) => s,
        Err(_) => {
            return Output::code(exit_codes::ERR_INVALID_INPUT_FILE);
        }
    };
    let graph = ConnectionGraph::calculate(&sch);

    let date = iso8601_now();
    let contents = match format {
        "kicadsexpr" => kicad_netlist::export_kicadsexpr(&graph, &date, TOOL_NAME),
        "kicadxml" => kicad_netlist::export_kicadxml(&graph, &date, TOOL_NAME),
        "cadstar" => kicad_netlist::export_cadstar(&graph, &date, TOOL_NAME),
        "orcadpcb2" => kicad_netlist::export_orcadpcb2(&graph, &date),
        "pads" => kicad_netlist::export_pads(&graph),
        "allegro" => kicad_netlist::export_allegro(&graph, &date),
        _ => unreachable!(),
    };

    // Default output: <schematic-name>.<ext> (no suffix). The C++ writes it
    // alongside the schematic; we honour an explicit --output otherwise.
    let configured = args.get_or_default("--output", "");
    let out_path = if configured.is_empty() {
        default_output(input, "", ext)
    } else {
        std::path::PathBuf::from(configured)
    };

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() && std::fs::create_dir_all(parent).is_err()
        {
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT)
                .err("Failed to create output directory\n");
        }
    }

    if std::fs::write(&out_path, contents).is_err() {
        return Output::code(exit_codes::ERR_UNKNOWN);
    }

    Output::code(exit_codes::OK)
}
