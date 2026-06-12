//! `fp export svg` — port of `command_fp_export_svg.cpp` +
//! `PCBNEW_JOBS_HANDLER::JobExportFpSvg` / `doFpExportSvg`
//! (`pcbnew_jobs_handler.cpp:2309`): each footprint of the `.pretty` library
//! is placed on an empty board and plotted as a single fit-to-board SVG named
//! `<footprint>.svg` in the output directory.

use std::path::{Path, PathBuf};

use kicad_pcb::board::Board;
use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_footprint_bytes;
use kicad_pcb::pcb_plot_params::{PcbPlotParams, PlotFormat};
use kicad_pcb_plot::pcb_plotter::PcbPlotter;

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::pcb_export::GENERATOR_VERSION;
use crate::handlers::Output;

fn list_kicad_mod(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().map(|e| e == "kicad_mod").unwrap_or(false))
        .collect();
    files.sort();
    Ok(files)
}

#[allow(clippy::field_reassign_with_default)]
pub fn run(args: &ParsedArgs) -> Output {
    let input = args.get_or_default("input", "").to_owned();
    let footprint_filter = args.get_or_default("--footprint", "").to_owned();

    let files = match list_kicad_mod(Path::new(&input)) {
        Ok(f) => f,
        Err(_) => return Output::code(exit_codes::ERR_UNKNOWN).err("Unable to load library\n"),
    };

    let out_dir = {
        let configured = args.get_or_default("--output", "");
        if configured.is_empty() {
            ".".to_owned()
        } else {
            configured.to_owned()
        }
    };

    if std::fs::create_dir_all(&out_dir).is_err() {
        return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT)
            .err("Failed to create output directory\n");
    }

    let mut stdout = String::new();
    let mut single_fp_plotted = false;
    let mut stderr = String::new();

    for file in &files {
        let name = file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();

        if !footprint_filter.is_empty() {
            if name != footprint_filter {
                continue;
            }
            single_fp_plotted = true;
        }

        let Ok(bytes) = std::fs::read(file) else {
            return Output::code(exit_codes::ERR_UNKNOWN)
                .out(stdout)
                .err("Unable to load library\n");
        };

        let fp = match parse_footprint_bytes(&bytes, &file.to_string_lossy()) {
            Ok(f) => f,
            Err(_) => {
                return Output::code(exit_codes::ERR_UNKNOWN)
                    .out(stdout)
                    .err("Unable to load library\n");
            }
        };

        // doFpExportSvg: fake board containing only the footprint at the
        // origin; nets cleared.
        let mut board = Board::default();
        board.footprints.push(fp);

        let out_file = Path::new(&out_dir).join(format!("{name}.svg"));

        stdout.push_str(&format!(
            "Plotting footprint '{}' to '{}'\n",
            name,
            out_file.display()
        ));

        let mut opts = PcbPlotParams::default();
        opts.format = PlotFormat::Svg;
        opts.black_and_white = args.flag("--black-and-white");
        opts.sketch_dnp_fps_on_fab_layers = true;
        opts.crossout_dnp_fps_on_fab_layers = true;
        // Always fixed for the fp svg plot.
        opts.plot_drawing_sheet = false;
        opts.svg_fit_page_to_board = true;
        opts.mirror = false;
        opts.svg_precision = 4;

        // Default layers: LSET::AllLayersMask().SeqStackupForPlotting()
        // (the CLI passes an empty --layers).
        let layers = board.enabled_layers().seq_stackup_for_plotting();

        let mut plotter = PcbPlotter::new(&board, &opts);
        plotter.generator_version = GENERATOR_VERSION.to_owned();

        let outputs = match plotter.plot(
            &out_file.to_string_lossy(),
            &layers,
            &[],
            false,
            true,
            None,
            None,
            None,
        ) {
            Ok(o) => o,
            Err(_) => {
                stderr.push_str("Error creating svg file\n");
                return Output::code(exit_codes::ERR_UNKNOWN).out(stdout).err(stderr);
            }
        };

        for out in &outputs {
            if std::fs::write(&out.path, &out.bytes).is_err() {
                stderr.push_str("Error creating svg file\n");
                return Output::code(exit_codes::ERR_UNKNOWN).out(stdout).err(stderr);
            }
        }
    }

    if !footprint_filter.is_empty() && !single_fp_plotted {
        stderr.push_str("The given footprint could not be found to export.\n");
    }

    // JobExportFpSvg always returns OK at the tail (errors short-circuit).
    Output::code(exit_codes::OK).out(stdout).err(stderr)
}
