//! `pcb import` — port of `kicad/cli/command_pcb_import.cpp` (option
//! translation) + `PCBNEW_JOBS_HANDLER::JobImport`
//! (`pcbnew_jobs_handler.cpp:2948`), wired to `kicad_pads::import_pads`.
//!
//! Of the C++ importer plugins (PADS / Altium / Eagle / CADSTAR / Fabmaster /
//! P-CAD / SolidWorks) only the PADS ASCII reader is ported (`kicad-pads`);
//! the other formats produce the C++ "No plugin found for file type" error
//! path with `ERR_UNKNOWN`.

use std::path::Path;

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::Output;

/// `PCB_IO_MGR::ShowType` names for the formats the command accepts.
fn show_type(format: &str) -> &'static str {
    match format {
        "pads" => "PADS",
        "altium" => "Altium Designer",
        "eagle" => "Eagle",
        "cadstar" => "CADSTAR PCB Archive",
        "fabmaster" => "Fabmaster",
        "pcad" => "P-Cad",
        "solidworks" => "SolidWorks PCB",
        _ => "",
    }
}

pub fn run(args: &ParsedArgs) -> Output {
    let input = args.get_or_default("input", "").to_owned();
    let format = args.get_or_default("--format", "auto").to_owned();

    // Format validation (command_pcb_import.cpp:69).
    const KNOWN: [&str; 8] = [
        "auto", "pads", "altium", "eagle", "cadstar", "fabmaster", "pcad", "solidworks",
    ];

    if !KNOWN.contains(&format.as_str()) {
        return Output::code(exit_codes::ERR_ARGS).err(format!("Invalid format: {format}\n"));
    }

    let report_format = args.get_or_default("--report-format", "none").to_owned();

    if !["none", "json", "text"].contains(&report_format.as_str()) {
        return Output::code(exit_codes::ERR_ARGS)
            .err(format!("Invalid report format: {report_format}\n"));
    }

    let report_file = args.get_or_default("--report-file", "").to_owned();

    // JobImport: format mapping / auto detection. The Rust port has a single
    // importer plugin (PADS ASCII), so "auto" maps to PADS when the file is
    // recognizably a PADS PCB ASCII file (the `CanReadBoard` probe).
    let effective = if format == "auto" {
        if kicad_pads::detect_pads_file_type(Path::new(&input))
            == kicad_pads::PadsFileType::PcbAscii
        {
            "pads".to_owned()
        } else {
            return Output::code(exit_codes::ERR_INVALID_INPUT_FILE)
                .err(format!("Unable to determine file format for '{input}'\n"));
        }
    } else {
        format.clone()
    };

    // Check that input file exists (jobs handler order: after format mapping).
    if !Path::new(&input).is_file() {
        return Output::code(exit_codes::ERR_INVALID_INPUT_FILE)
            .err(format!("Input file not found: '{input}'\n"));
    }

    let format_name = show_type(&effective);

    if effective != "pads" {
        return Output::code(exit_codes::ERR_UNKNOWN)
            .err(format!("No plugin found for file type '{format_name}'\n"));
    }

    // Determine output path: default <input>.kicad_pcb.
    let configured = args.get_or_default("--output", "").to_owned();
    let output_path = if configured.is_empty() {
        let p = Path::new(&input);
        p.with_extension("kicad_pcb").to_string_lossy().into_owned()
    } else {
        configured
    };

    let mut stdout = String::new();
    stdout.push_str(&format!("Importing '{input}' using {format_name} format...\n"));

    let import = match kicad_pads::import_pads(Path::new(&input)) {
        Ok(i) => i,
        Err(e) => {
            return Output::code(exit_codes::ERR_UNKNOWN)
                .out(stdout)
                .err(format!("Error during import: {e}\n"));
        }
    };

    let board_text = kicad_pcb::pcb_io_kicad_sexpr::save_board_to_string(&import.board);

    if let Some(parent) = Path::new(&output_path).parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }

    if std::fs::write(&output_path, board_text).is_err() {
        return Output::code(exit_codes::ERR_UNKNOWN)
            .out(stdout)
            .err(format!("Error during import: failed to write '{output_path}'\n"));
    }

    stdout.push_str(&format!("Successfully saved imported board to '{output_path}'\n"));

    if report_format != "none" {
        let input_name = Path::new(&input)
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        let output_name = Path::new(&output_path)
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stats = &import.statistics;

        let report_text = if report_format == "json" {
            // Layer mapping info (jobs handler builds it from the enabled
            // layers; method is always "auto").
            let mut layer_mappings = serde_json::Map::new();

            for layer in import.board.enabled_layers().iter() {
                let layer_name = import.board.layer_name(layer);
                layer_mappings.insert(
                    layer_name,
                    serde_json::json!({
                        "kicad_layer": kicad_pcb::lset::Lset::name(layer),
                        "method": "auto"
                    }),
                );
            }

            let report = serde_json::json!({
                "source_file": input_name,
                "source_format": format_name,
                "output_file": output_name,
                "layer_mapping": layer_mappings,
                "statistics": {
                    "footprints": stats.footprints,
                    "tracks": stats.tracks,
                    "vias": stats.vias,
                    "zones": stats.zones
                },
                "warnings": [],
                "errors": []
            });

            serde_json::to_string_pretty(&report).unwrap_or_default()
        } else {
            let mut text = String::new();
            text.push_str("Import Report\n");
            text.push_str("=============\n\n");
            text.push_str(&format!("Source file: {input_name}\n"));
            text.push_str(&format!("Source format: {format_name}\n"));
            text.push_str(&format!("Output file: {output_name}\n\n"));
            text.push_str("Statistics:\n");
            text.push_str(&format!("  Footprints: {}\n", stats.footprints));
            text.push_str(&format!("  Tracks: {}\n", stats.tracks));
            text.push_str(&format!("  Vias: {}\n", stats.vias));
            text.push_str(&format!("  Zones: {}\n", stats.zones));
            text
        };

        if !report_file.is_empty() {
            let _ = std::fs::write(&report_file, &report_text);
        } else if report_format == "json" {
            stdout.push_str(&report_text);
            stdout.push('\n');
        } else {
            stdout.push_str(&report_text);
        }
    }

    Output::code(exit_codes::SUCCESS).out(stdout)
}
