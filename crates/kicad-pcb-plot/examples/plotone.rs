//! Dev helper: single-file plot like `kicad-cli pcb export <fmt> --mode-single`.
//! Usage: plotone <svg|pdf|dxf|ps> <board.kicad_pcb> <out_file> <layer1,layer2,...>

#![allow(clippy::field_reassign_with_default)]

use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pcb_plot_params::{DrillMarks, PcbPlotParams, PlotFormat};
use kicad_pcb_plot::pcb_plotter::PcbPlotter;

fn main() {
    let mut args = std::env::args().skip(1);
    let fmt = args.next().expect("format");
    let board_path = args.next().expect("board path");
    let out = args.next().expect("out file");
    let layers_arg = args.next().expect("layers");

    let data = std::fs::read(&board_path).expect("read board");
    let mut board = kicad_pcb::parse_board_bytes(&data, &board_path).expect("parse board");
    board.file_name = board_path.clone();

    let layers: Vec<PcbLayerId> = layers_arg
        .split(',')
        .map(|name| {
            Lset::name_to_layer(name).unwrap_or_else(|| panic!("bad layer {name}"))
        })
        .collect();

    let mut opts = PcbPlotParams::default();
    opts.format = match fmt.as_str() {
        "svg" => PlotFormat::Svg,
        "pdf" => PlotFormat::Pdf,
        "dxf" => PlotFormat::Dxf,
        "ps" => PlotFormat::Post,
        _ => panic!("bad format"),
    };

    // PCB_PLOTTER::PlotJobToPlotOpts non-gerber defaults (CLI job defaults).
    opts.scale = 1.0;
    opts.auto_scale = false;
    opts.scale_selection = 1;
    opts.drill_marks = DrillMarks::FullDrillShape;
    opts.plot_drawing_sheet = false;
    opts.black_and_white = false;
    opts.mirror = false;
    opts.negative = false;
    opts.use_aux_origin = false;
    opts.subtract_mask_from_silk = false;
    opts.plot_reference = true;
    opts.plot_value = true;
    opts.sketch_pads_on_fab_layers = false;
    opts.hide_dnp_fps_on_fab_layers = false;
    opts.sketch_dnp_fps_on_fab_layers = true;
    opts.crossout_dnp_fps_on_fab_layers = true;
    opts.plot_pad_numbers = false;
    opts.svg_precision = 4;
    opts.svg_fit_page_to_board = false;

    if fmt == "dxf" {
        opts.dxf_polygon_mode = std::env::var("KRS_DXF_POLYMODE").map(|v| v != "0").unwrap_or(true);
        opts.dxf_units = kicad_pcb::pcb_plot_params::DxfUnits::Inch;
        opts.text_mode = kicad_pcb::pcb_plot_params::PlotTextMode::Default;
        opts.dxf_export_as_multi_layered_file = false;
    }

    if fmt == "pdf" {
        opts.pdf_metadata = true;
        opts.pdf_single = false;
    }

    let mut plotter = PcbPlotter::new(&board, &opts);
    plotter.generator_version = "9.0.2".to_owned();

    let outputs = plotter
        .plot(&out, &layers, &[], false, true, None, None, None)
        .expect("plot");

    for o in &outputs {
        std::fs::write(&o.path, &o.bytes).expect("write");
        println!("{} ({} bytes)", o.path, o.bytes.len());
    }
}
