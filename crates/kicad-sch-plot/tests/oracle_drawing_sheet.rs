//! Drawing-sheet path oracle: exercises the plot pipeline *without*
//! `--exclude-drawing-sheet` (i.e. `plot_drawing_sheet = true`).
//!
//! The drawing-sheet (frame + title block) renderer is a documented no-op
//! (it requires the `DS_DATA_ITEM::SyncDrawItems` port into kicad-wks — see
//! COVERAGE.md), so our output omits the frame.  We therefore assert the
//! relationship that *does* hold: the wire stroke geometry we emit is a subset
//! of what the oracle emits with the drawing sheet enabled (the extra frame /
//! title-block strokes are oracle-only).  This validates that enabling the
//! drawing-sheet option does not corrupt the schematic-item geometry.
//!
//! Gated on `kicad-cli`; skipped (not failed) when absent.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use kicad_plot::types::PlotFormat;
use kicad_sch_plot::{SchPlotOpts, SchPlotter};

const WIRE: &str = "#009600";

fn have_kicad_cli() -> bool {
    Command::new("kicad-cli")
        .arg("version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn norm_path(d: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut num = String::new();
    fn flush(num: &mut String, out: &mut Vec<String>) {
        if !num.is_empty() {
            if let Ok(v) = num.parse::<f64>() {
                out.push(format!("{:.2}", v));
            } else {
                out.push(num.clone());
            }
            num.clear();
        }
    }
    for ch in d.chars() {
        if ch.is_ascii_alphabetic() {
            flush(&mut num, &mut out);
            out.push(ch.to_ascii_uppercase().to_string());
        } else if ch.is_ascii_digit() || ch == '.' || ch == '-' || ch == '+' {
            num.push(ch);
        } else {
            flush(&mut num, &mut out);
        }
    }
    flush(&mut num, &mut out);
    out.join(" ")
}

fn color_of(style: &str) -> Option<String> {
    style.split(';').find_map(|p| {
        let p = p.trim();
        p.strip_prefix("stroke:")
            .filter(|c| c.starts_with('#') && c.len() == 7)
            .map(|c| c.to_string())
    })
}

fn wire_paths(svg: &str) -> BTreeSet<String> {
    let opts = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(svg, opts).expect("well-formed SVG");
    let mut set = BTreeSet::new();

    fn rec(node: roxmltree::Node, inherited: Option<String>, set: &mut BTreeSet<String>) {
        let color = color_of(node.attribute("style").unwrap_or("")).or(inherited);
        if node.has_tag_name("path") {
            if let (Some(d), Some(c)) = (node.attribute("d"), &color) {
                if c == WIRE {
                    set.insert(norm_path(d));
                }
            }
        }
        for child in node.children().filter(|n| n.is_element()) {
            rec(child, color.clone(), set);
        }
    }
    rec(doc.root_element(), None, &mut set);
    set
}

fn run_oracle(sch: &Path, dir: &Path) -> Option<Vec<String>> {
    // NOTE: no `--exclude-drawing-sheet` — the frame/title block is included.
    let out = Command::new("kicad-cli")
        .args(["sch", "export", "svg", "--no-background-color", "-o"])
        .arg(dir)
        .arg(sch)
        .output()
        .expect("run kicad-cli");

    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|e| e == "svg").unwrap_or(false))
        .collect();
    if !out.status.success() || files.is_empty() {
        eprintln!("kicad-cli produced no output for {} (skipping)", sch.display());
        return None;
    }
    files.sort();
    Some(files.into_iter().map(|p| std::fs::read_to_string(p).unwrap()).collect())
}

fn check(sch_rel: &str) {
    if !have_kicad_cli() {
        eprintln!("kicad-cli not found; skipping drawing-sheet oracle for {sch_rel}");
        return;
    }
    let sch = Path::new("/root/workspace/kicad").join(sch_rel);
    if !sch.exists() {
        eprintln!("corpus file missing: {sch_rel}");
        return;
    }

    let tmp = std::env::temp_dir().join(format!("sch_plot_ds_{}", sanitize(sch_rel)));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let oracle_svgs = run_oracle(&sch, &tmp);
    let _ = std::fs::remove_dir_all(&tmp);
    let Some(oracle_svgs) = oracle_svgs else { return };

    let oracle: BTreeSet<String> = oracle_svgs.iter().flat_map(|s| wire_paths(s)).collect();

    // Ours, WITH the drawing sheet enabled (the default).
    let mut plotter = SchPlotter::load(&sch).expect("load schematic");
    let opts = SchPlotOpts {
        plot_drawing_sheet: true,
        use_background_color: false,
        plot_all: true,
        ..SchPlotOpts::default()
    };
    let outputs = plotter.plot(PlotFormat::Svg, &opts).expect("plot");
    let ours: BTreeSet<String> =
        outputs.iter().flat_map(|o| wire_paths(std::str::from_utf8(&o.bytes).unwrap())).collect();

    assert!(!oracle.is_empty(), "no wire geometry in oracle for {sch_rel}");
    let extra: Vec<_> = ours.difference(&oracle).collect();
    assert!(
        extra.is_empty(),
        "wire extras with drawing sheet enabled for {sch_rel} ({}): {:?}",
        extra.len(),
        extra.iter().take(6).collect::<Vec<_>>(),
    );
    // The schematic wires are unaffected by the (oracle-only) frame.
    assert_eq!(
        ours, oracle,
        "wire geometry should be unchanged by the drawing-sheet frame for {sch_rel}",
    );
}

fn sanitize(s: &str) -> String {
    s.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect()
}

macro_rules! ds_test {
    ($name:ident, $path:literal) => {
        #[test]
        fn $name() {
            check($path);
        }
    };
}

ds_test!(ds_sfp, "demos/jetson-agx-thor-baseboard/sfp.kicad_sch");
ds_test!(ds_usb_dp, "demos/jetson-agx-thor-baseboard/usb_dp.kicad_sch");
ds_test!(ds_recovery_usb, "demos/jetson-agx-thor-baseboard/recovery_usb.kicad_sch");
