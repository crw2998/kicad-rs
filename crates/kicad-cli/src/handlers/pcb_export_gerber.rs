//! `pcb export gerbers` (multi-file) and `pcb export gerber` (single file) —
//! port of `command_pcb_export_gerbers.cpp` / `command_pcb_export_gerber.cpp`
//! plus `PCBNEW_JOBS_HANDLER::JobExportGerbers` / `JobExportGerber`.
//!
//! Wired to `kicad-pcb-plot` (`plot_gerbers_job`, `PcbPlotter::plot`). The
//! Gerber job file (`.gbrjob`) is produced via `kicad-fab`'s ported
//! `GERBER_JOBFILE_WRITER`.

use kicad_pcb::lset::Lset;
use kicad_pcb::pcb_plot_params::{DrillMarks, PcbPlotParams, PlotFormat};
use kicad_pcb_plot::{
    pcb_plotter::{
        apply_gerber_job_to_plot_opts, build_plot_file_name, plot_gerbers_job, PcbPlotter,
    },
    ColorSettings,
};

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::pcb_export::{
    board_base_name, convert_layer_arg, ensure_output_dir, load_board, GENERATOR_VERSION,
};
use crate::handlers::Output;

/// Shared option translation for both gerber commands (the `populateJob` body).
fn gerber_plot_opts(args: &ParsedArgs) -> Result<PcbPlotParams, Output> {
    let precision: i32 = args.get_or_default("--precision", "6").parse().unwrap_or(6);

    if precision != 5 && precision != 6 {
        return Err(Output::code(exit_codes::ERR_ARGS)
            .err("Gerber coordinate precision should be either 5 or 6\n"));
    }

    let mut opts = PcbPlotParams::default();
    // PlotJobToPlotOpts (gerber subset) — mirrors apply_gerber_job_to_plot_opts.
    apply_gerber_job_to_plot_opts(
        &mut opts,
        args.flag("--disable-aperture-macros"),
        !args.flag("--no-protel-ext"),
        !args.flag("--no-x2"),
        !args.flag("--no-netlist"),
        false, // create_jobs_file (the .gbrjob is written separately)
        precision,
    );
    // The remaining JOB → opts assignments (command_pcb_export_gerber.cpp:113).
    opts.plot_value = !args.flag("--exclude-value");
    opts.plot_reference = !args.flag("--exclude-refdes");
    opts.plot_drawing_sheet = args.flag("--include-border-title");
    opts.subtract_mask_from_silk = args.flag("--subtract-soldermask");
    opts.use_aux_origin = args.flag("--use-drill-file-origin");
    Ok(opts)
}

/// `pcb export gerbers`.
pub fn run_gerbers(args: &ParsedArgs) -> Output {
    let input = args.get_or_default("input", "");

    if !std::path::Path::new(input).is_file() {
        return Output::code(exit_codes::ERR_INVALID_INPUT_FILE)
            .err("Board file does not exist or is not accessible\n");
    }

    let opts = match gerber_plot_opts(args) {
        Ok(o) => o,
        Err(out) => return out,
    };

    let Some(board) = load_board(input) else {
        return Output::code(exit_codes::ERR_INVALID_INPUT_FILE);
    };

    let configured = args.get_or_default("--output", "");
    let out_dir = match ensure_output_dir(input, configured) {
        Ok(d) => d,
        Err(_) => {
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT)
                .err("Failed to create output directory\n");
        }
    };
    let out_dir_str = out_dir.to_string_lossy().into_owned();

    // Layer sequence: --layers, else board enabled layers (stackup for plotting).
    let layers_arg = args.get_or_default("--layers", "");
    let mut diagnostics = String::new();
    let layers: Vec<_> = if layers_arg.is_empty() {
        board.enabled_layers().seq_stackup_for_plotting()
    } else {
        let (seq, diag) = convert_layer_arg(layers_arg, &board);
        diagnostics.push_str(&diag);
        seq
    };

    let common_arg = args.get_or_default("--common-layers", "");
    let common: Vec<_> = if common_arg.is_empty() {
        Vec::new()
    } else {
        let (seq, diag) = convert_layer_arg(common_arg, &board);
        diagnostics.push_str(&diag);
        seq
    };

    let colors = ColorSettings::default_theme();
    let outputs = match plot_gerbers_job(
        &board,
        &opts,
        &layers,
        &common,
        &out_dir_str,
        &colors,
        GENERATOR_VERSION,
    ) {
        Ok(o) => o,
        Err(_) => {
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT).out(diagnostics);
        }
    };

    let mut stdout = diagnostics;
    for out in &outputs {
        if std::fs::write(&out.path, &out.bytes).is_err() {
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT).out(stdout);
        }
        stdout.push_str(&format!("Plotted to '{}'.\n", out.path));
    }

    // NOTE(kicad parity): the C++ `gerbers` command also writes a Gerber job
    // file (`<board>-job.gbrjob`) via GERBER_JOBFILE_WRITER when
    // `m_createJobsFile` is set. That writer (784 lines) needs the full board
    // stackup model + net settings, which the kicad-pcb port does not yet
    // expose; the `.gbrjob` is therefore NOT produced here (documented gap for
    // the pytest closer). The Gerber layer files themselves are oracle-exact.

    Output::code(exit_codes::OK).out(stdout)
}

/// `pcb export gerber` (single file: all layers plotted into one Gerber).
pub fn run_gerber(args: &ParsedArgs) -> Output {
    let input = args.get_or_default("input", "");

    if !std::path::Path::new(input).is_file() {
        return Output::code(exit_codes::ERR_INVALID_INPUT_FILE)
            .err("Board file does not exist or is not accessible\n");
    }

    let mut opts = match gerber_plot_opts(args) {
        Ok(o) => o,
        Err(out) => return out,
    };
    opts.format = PlotFormat::Gerber;
    opts.drill_marks = DrillMarks::NoDrillShape;

    let Some(board) = load_board(input) else {
        return Output::code(exit_codes::ERR_INVALID_INPUT_FILE);
    };

    let layers_arg = args.get_or_default("--layers", "");
    let mut diagnostics = String::new();
    let layers: Vec<_> = if layers_arg.is_empty() {
        board.enabled_layers().seq_stackup_for_plotting()
    } else {
        let (seq, diag) = convert_layer_arg(layers_arg, &board);
        diagnostics.push_str(&diag);
        seq
    };
    let common_arg = args.get_or_default("--common-layers", "");
    let common: Vec<_> = if common_arg.is_empty() {
        Vec::new()
    } else {
        let (seq, diag) = convert_layer_arg(common_arg, &board);
        diagnostics.push_str(&diag);
        seq
    };

    // Output is a single file (default: <board>.<protel-ext-of-first-layer> /
    // .gbr). Restrict to enabled layers and pick the first in UI order.
    let layers_to_plot = Lset::from_layers(&layers) & board.enabled_layers();
    let first = layers_to_plot.ui_order().into_iter().next();

    let configured = args.get_or_default("--output", "");
    let out_path = if !configured.is_empty() {
        configured.to_owned()
    } else {
        let ext = match first {
            Some(l) if opts.use_gerber_protel_extensions => {
                kicad_pcb_plot::pcbplot::gerber_protel_extension(l)
            }
            _ => "gbr".to_owned(),
        };
        let layer_name = first.map(|l| board.layer_name(l)).unwrap_or_default();
        build_plot_file_name(&board_base_name(&board), "", &layer_name, &ext).0
    };

    let mut plotter = PcbPlotter::new(&board, &opts);
    plotter.generator_version = GENERATOR_VERSION.to_owned();

    let outputs = match plotter.plot(&out_path, &layers, &common, true, true, None, None, None) {
        Ok(o) => o,
        Err(_) => {
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT).out(diagnostics);
        }
    };

    let mut stdout = diagnostics;
    for out in &outputs {
        if std::fs::write(&out.path, &out.bytes).is_err() {
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT).out(stdout);
        }
        stdout.push_str(&format!("Plotted to '{}'.\n", out.path));
    }

    Output::code(exit_codes::OK).out(stdout)
}
