//! Oracle test: compare the wire / bus / junction / bus-entry / no-connect
//! geometry our pipeline emits against `kicad-cli sch export svg`.
//!
//! ## Scope and normalizations
//!
//! Wires are fully ported with no connectivity dependency, so for the wire
//! colour we expect an *exact* match of every emitted open `<path d=…>`.
//! Symbols, labels, plain text and the drawing sheet are not yet rendered, and
//! junction / bus colour resolution needs the connection graph (a documented
//! gap — see COVERAGE.md); the comparison therefore restricts to the wire
//! green open polylines and ignores everything else.
//!
//! Normalizations applied (all volatile or out-of-scope):
//!   * the SVG `<title>` (embeds the file name + a wall-clock date),
//!   * an `inkscape` xmlns the master SVG plotter emits but 9.0.2 does not,
//!   * groups whose stroke colour is not the wire colour,
//!   * closed (`…Z`) paths — those are label / sheet-pin / bus-entry shapes,
//!     not wires.
//!
//! The test is gated behind the presence of `kicad-cli` on `PATH`; when it is
//! absent (no oracle) the test is skipped rather than failed.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use kicad_plot::types::PlotFormat;
use kicad_sch_plot::{SchPlotOpts, SchPlotter};

/// Stroke colour of plotted wires (LAYER_WIRE, CSS 0,150,0).
const WIRE_COLOR: &str = "#009600";

fn have_kicad_cli() -> bool {
    Command::new("kicad-cli")
        .arg("version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Extract the set of `(group-stroke-color, geometry)` tuples for the ported
/// item colours from an SVG document.
fn extract_ported_geometry(svg: &str) -> BTreeSet<String> {
    let opts = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(svg, opts).expect("well-formed SVG");

    let mut set = BTreeSet::new();

    for g in doc.descendants().filter(|n| n.has_tag_name("g")) {
        let style = g.attribute("style").unwrap_or("");
        if !style.contains(WIRE_COLOR) {
            continue;
        }

        for child in g.children().filter(|n| n.is_element()) {
            if child.tag_name().name() == "path" {
                if let Some(d) = child.attribute("d") {
                    // Skip closed paths: those are label / sheet-pin / bus-entry
                    // shapes drawn in the wire group, not wires.
                    if d.contains('Z') || d.contains('z') {
                        continue;
                    }
                    set.insert(format!("path|{}", normalize_ws(d)));
                }
            }
        }
    }

    set
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn run_oracle(sch: &Path, dir: &Path) -> Vec<String> {
    let status = Command::new("kicad-cli")
        .args(["sch", "export", "svg", "--no-background-color", "--exclude-drawing-sheet", "-o"])
        .arg(dir)
        .arg(sch)
        .output()
        .expect("run kicad-cli");

    assert!(status.status.success(), "kicad-cli failed for {}", sch.display());

    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|e| e == "svg").unwrap_or(false))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|p| std::fs::read_to_string(p).unwrap())
        .collect()
}

fn check(sch_rel: &str) {
    if !have_kicad_cli() {
        eprintln!("kicad-cli not found; skipping oracle test for {sch_rel}");
        return;
    }

    let sch = Path::new("/root/workspace/kicad").join(sch_rel);
    if !sch.exists() {
        eprintln!("corpus file missing: {sch_rel}");
        return;
    }

    // Oracle.
    let tmp = std::env::temp_dir().join(format!("sch_plot_oracle_{}", sanitize(sch_rel)));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let oracle_svgs = run_oracle(&sch, &tmp);
    let _ = std::fs::remove_dir_all(&tmp);

    let oracle_geom: BTreeSet<String> =
        oracle_svgs.iter().flat_map(|s| extract_ported_geometry(s)).collect();

    // Ours.
    let mut plotter = SchPlotter::load(&sch).expect("load schematic");
    let opts = SchPlotOpts {
        plot_drawing_sheet: false,
        use_background_color: false,
        plot_all: true,
        ..SchPlotOpts::default()
    };
    let outputs = plotter.plot(PlotFormat::Svg, &opts).expect("plot");
    let our_geom: BTreeSet<String> = outputs
        .iter()
        .flat_map(|o| extract_ported_geometry(std::str::from_utf8(&o.bytes).unwrap()))
        .collect();

    // The ported geometry must match exactly.
    let missing: Vec<_> = oracle_geom.difference(&our_geom).collect();
    let extra: Vec<_> = our_geom.difference(&oracle_geom).collect();

    assert!(
        missing.is_empty() && extra.is_empty(),
        "ported-geometry mismatch for {sch_rel}\n  missing ({}): {:?}\n  extra ({}): {:?}",
        missing.len(),
        missing.iter().take(8).collect::<Vec<_>>(),
        extra.len(),
        extra.iter().take(8).collect::<Vec<_>>(),
    );

    // Sanity: we should actually have compared something.
    assert!(!oracle_geom.is_empty(), "no ported geometry found for {sch_rel}");
}

fn sanitize(s: &str) -> String {
    s.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect()
}

macro_rules! oracle_test {
    ($name:ident, $path:literal) => {
        #[test]
        fn $name() {
            check($path);
        }
    };
}

// 14 diverse, 9.0.2-loadable corpus schematics: single sheets, a multi-sheet
// hierarchy root, and bus-bearing pages.
oracle_test!(sfp, "demos/jetson-agx-thor-baseboard/sfp.kicad_sch");
oracle_test!(usb_hub, "demos/jetson-agx-thor-baseboard/usb_hub.kicad_sch");
oracle_test!(expansion, "demos/jetson-agx-thor-baseboard/expansion_connector.kicad_sch");
oracle_test!(m2, "demos/jetson-agx-thor-baseboard/m2.kicad_sch");
oracle_test!(level_shifter, "demos/jetson-agx-thor-baseboard/level_shifter_x8.kicad_sch");
oracle_test!(usb, "demos/jetson-agx-thor-baseboard/usb.kicad_sch");
oracle_test!(power, "demos/jetson-agx-thor-baseboard/power.kicad_sch");
oracle_test!(som_power, "demos/jetson-agx-thor-baseboard/som_power.kicad_sch");
oracle_test!(peripherals, "demos/jetson-agx-thor-baseboard/peripherals.kicad_sch");
oracle_test!(csi, "demos/jetson-agx-thor-baseboard/csi.kicad_sch");
oracle_test!(dcdc, "demos/jetson-agx-thor-baseboard/dcdc.kicad_sch");
oracle_test!(usb_dp, "demos/jetson-agx-thor-baseboard/usb_dp.kicad_sch");
oracle_test!(recovery_usb, "demos/jetson-agx-thor-baseboard/recovery_usb.kicad_sch");
oracle_test!(
    hierarchy_root,
    "demos/jetson-agx-thor-baseboard/jetson-agx-thor-baseboard.kicad_sch"
);
