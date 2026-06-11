//! Dev helper: plot gerbers for a board like `kicad-cli pcb export gerbers`.
//! Usage: plotgbr <board.kicad_pcb> <outdir>

#![allow(clippy::field_reassign_with_default)]

use kicad_pcb_plot::pcb_plotter::{apply_gerber_job_to_plot_opts, plot_gerbers_job, write_outputs};
use kicad_pcb_plot::ColorSettings;

fn main() {
    let mut args = std::env::args().skip(1);
    let board_path = args.next().expect("board path");
    let outdir = args.next().expect("outdir");

    let data = std::fs::read(&board_path).expect("read board");
    let mut board = kicad_pcb::parse_board_bytes(&data, &board_path).expect("parse board");
    board.file_name = board_path.clone();

    let mut opts = kicad_pcb::pcb_plot_params::PcbPlotParams::default();
    // PCB_PLOTTER::PlotJobToPlotOpts for a JOB_EXPORT_PCB_GERBERS with CLI
    // defaults.
    apply_gerber_job_to_plot_opts(&mut opts, false, true, true, true, true, 6);
    opts.plot_drawing_sheet = false;
    opts.plot_reference = true;
    opts.plot_value = true;
    opts.sketch_pads_on_fab_layers = false;
    opts.hide_dnp_fps_on_fab_layers = false;
    opts.sketch_dnp_fps_on_fab_layers = true;
    opts.crossout_dnp_fps_on_fab_layers = true;
    opts.plot_pad_numbers = false;
    opts.black_and_white = false;
    opts.mirror = false;
    opts.negative = false;
    opts.use_aux_origin = false;
    opts.subtract_mask_from_silk = false;

    let layers = board.enabled_layers().seq_stackup_for_plotting();
    let colors = ColorSettings::default_theme();

    let outputs = plot_gerbers_job(&board, &opts, &layers, &[], &outdir, &colors, "9.0.2")
        .expect("plot");

    write_outputs(&outputs, None).expect("write");

    for o in &outputs {
        println!("{} ({} bytes)", o.path, o.bytes.len());
    }
}
