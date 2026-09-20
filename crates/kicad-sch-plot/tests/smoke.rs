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

// ---------------------------------------------------------------------------
// `SCH_GLOBALLABEL` body outline (`CreateGraphicShape`)
// ---------------------------------------------------------------------------

/// A self-contained schematic holding one INPUT-shaped global label.
const GLOBAL_LABEL_SCH: &str = r#"(kicad_sch
	(version 20250114)
	(generator "eeschema")
	(uuid "11111111-1111-1111-1111-111111111111")
	(paper "A4")
	(lib_symbols)
	(global_label "TESTNET"
		(shape input)
		(at 100 50 0)
		(effects
			(font
				(size 1.27 1.27)
			)
			(justify left)
		)
		(uuid "22222222-2222-2222-2222-222222222222")
	)
	(sheet_instances
		(path "/"
			(page "1")
		)
	)
)
"#;

/// Extract the `d="..."` payloads of every `<path>` in `svg`.
fn path_data(svg: &str) -> Vec<String> {
    svg.split("d=\"").skip(1).filter_map(|s| s.split('"').next()).map(|s| s.to_owned()).collect()
}

/// Before the `SCH_GLOBALLABEL::CreateGraphicShape` port a global label plotted
/// as *bare text*: indistinguishable from a local label, with the input /
/// output flag shape (and therefore the signal direction) invisible.  KiCad
/// draws the flag outline; assert we emit it.
#[test]
fn global_label_plots_its_flag_outline() {
    let dir = tempfile::tempdir().unwrap();
    let sch = dir.path().join("gl.kicad_sch");
    std::fs::write(&sch, GLOBAL_LABEL_SCH).unwrap();

    let mut plotter = SchPlotter::load(&sch).expect("load");
    let out = plotter.plot(PlotFormat::Svg, &opts()).expect("plot");
    let svg = String::from_utf8(out[0].bytes.clone()).unwrap();

    // The outline is the six-point flag polygon, closed (`Z`).  Stroked glyph
    // paths for the label text are open, so this selects the outline alone.
    let polys: Vec<String> = path_data(&svg)
        .into_iter()
        .filter(|d| d.trim_end().ends_with('Z') && d.matches(',').count() == 6)
        .collect();

    assert_eq!(
        polys.len(),
        1,
        "expected exactly one six-point global-label flag outline, got {polys:#?}"
    );

    let pts: Vec<&str> = polys[0].split_whitespace().filter(|t| t.contains(',')).collect();
    assert_eq!(pts.len(), 6, "six outline corners: {pts:?}");
    // The flag tip sits on the label's own connection point (100, 50) — that is
    // where the wire attaches, so the outline must start there.
    assert_eq!(pts[0], "100.0000,50.0000", "flag tip on the connection point");
    // INPUT shape, spin RIGHT: the body runs to +x and encloses the text.
    let xs: Vec<f64> = pts.iter().map(|p| p.split(',').next().unwrap().parse().unwrap()).collect();
    let ys: Vec<f64> = pts.iter().map(|p| p.split(',').nth(1).unwrap().parse().unwrap()).collect();
    assert!(xs.iter().cloned().fold(f64::MIN, f64::max) > 105.0, "body extends past the text");
    assert!(xs.iter().cloned().fold(f64::MAX, f64::min) >= 100.0, "body does not run backwards");
    assert!(ys.iter().cloned().fold(f64::MIN, f64::max) > 50.0 && ys.iter().cloned().fold(f64::MAX, f64::min) < 50.0,
        "body straddles the label baseline");

    // Global-label layer colour, not the wire colour.
    assert!(svg.contains("#840000"), "global-label layer colour missing");
}
