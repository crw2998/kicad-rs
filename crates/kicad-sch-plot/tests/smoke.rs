//! Smoke tests for the plotting pipeline across formats.

use kicad_plot::types::PlotFormat;
use kicad_sch_plot::{SchPlotOpts, SchPlotter};
use std::path::Path;

fn opts() -> SchPlotOpts {
    SchPlotOpts {
        plot_drawing_sheet: false,
        use_background_color: false,
        plot_all: true,
        ..SchPlotOpts::default()
    }
}

fn load() -> SchPlotter {
    let sch = Path::new("/root/workspace/kicad/qa/data/eeschema/erc_wire_endpoints.kicad_sch");
    SchPlotter::load(sch).expect("load")
}

#[test]
fn smoke_svg() {
    let mut plotter = load();
    let out = plotter.plot(PlotFormat::Svg, &opts()).expect("plot");
    assert_eq!(out.len(), 1);
    let svg = String::from_utf8(out[0].bytes.clone()).unwrap();
    assert!(svg.starts_with("<?xml"));
    assert!(svg.contains("</svg>"));
    // Wire colour group present.
    assert!(svg.contains("#009600"), "{svg}");
    assert!(out[0].path.to_string_lossy().ends_with("erc_wire_endpoints.svg"));
}

#[test]
fn smoke_ps() {
    let mut plotter = load();
    let out = plotter.plot(PlotFormat::Post, &opts()).expect("plot");
    assert_eq!(out.len(), 1);
    assert!(out[0].path.to_string_lossy().ends_with(".ps"));
    assert!(!out[0].bytes.is_empty());
}

#[test]
fn smoke_dxf() {
    let mut plotter = load();
    let out = plotter.plot(PlotFormat::Dxf, &opts()).expect("plot");
    assert_eq!(out.len(), 1);
    assert!(out[0].path.to_string_lossy().ends_with(".dxf"));
    assert!(!out[0].bytes.is_empty());
}

#[test]
fn smoke_pdf() {
    let mut plotter = load();
    let out = plotter.plot(PlotFormat::Pdf, &opts()).expect("plot");
    assert_eq!(out.len(), 1, "PDF is a single multi-page file");
    assert!(out[0].path.to_string_lossy().ends_with(".pdf"));
    assert!(out[0].bytes.starts_with(b"%PDF"), "PDF magic header");
}

#[test]
fn multi_sheet_svg_one_file_per_page() {
    let sch = Path::new(
        "/root/workspace/kicad/demos/jetson-agx-thor-baseboard/jetson-agx-thor-baseboard.kicad_sch",
    );
    let mut plotter = SchPlotter::load(sch).expect("load");
    let out = plotter.plot(PlotFormat::Svg, &opts()).expect("plot");
    assert!(out.len() > 1, "multi-sheet hierarchy produces one SVG per sheet, got {}", out.len());
}

#[test]
fn multi_sheet_pdf_single_file() {
    let sch = Path::new(
        "/root/workspace/kicad/demos/jetson-agx-thor-baseboard/jetson-agx-thor-baseboard.kicad_sch",
    );
    let mut plotter = SchPlotter::load(sch).expect("load");
    let out = plotter.plot(PlotFormat::Pdf, &opts()).expect("plot");
    assert_eq!(out.len(), 1, "PDF collects every sheet into one document");
    assert!(out[0].bytes.starts_with(b"%PDF"));
}
