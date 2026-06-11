//! PDF content-stream oracle: compares the (normalized, decompressed) path
//! operators our PDF plotter emits against `kicad-cli sch export pdf` (9.0.2).
//!
//! Both PDFs FlateDecode their page content streams.  We decompress every
//! stream, split it into drawing sub-paths grouped by the current stroke colour
//! (`r g b RG`), normalise each sub-path's operands, and compare.
//!
//! As for the SVG oracle, the **wire** colour (0,0.588,0 → `0 0.5882 0`) is the
//! fully-ported, connectivity-independent geometry: we require every wire-stroke
//! sub-path we emit to also appear in the oracle (`ours ⊆ oracle`).
//!
//! With stroke text now plotted we additionally assert the **pin-number** text
//! colour (`LAYER_PINNUM`, 0.6627,0,0): the glyph sub-paths we emit must be a
//! subset of the oracle's (zero extras) with non-trivial overlap — confirming
//! the text pipeline lands the right glyph geometry in the PDF content stream.
//! Other text/connectivity colours are out of scope here (see COVERAGE.md).
//!
//! Gated on `kicad-cli`; skipped (not failed) when it is absent or OOMs.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use kicad_plot::types::PlotFormat;
use kicad_sch_plot::{SchPlotOpts, SchPlotter};

/// Wire stroke colour in PDF operand form (`LAYER_WIRE` 0,150,0 → 0,0.5882,0).
fn is_wire_color(rgb: (f64, f64, f64)) -> bool {
    (rgb.0).abs() < 1e-3 && (rgb.1 - 0.588).abs() < 2e-3 && (rgb.2).abs() < 1e-3
}

/// Pin-number text colour (`LAYER_PINNUM` 169,0,0 → 0.6627,0,0).  Rendered as
/// stroked glyph paths in the PDF, identical to the SVG stroked text.
fn is_pinnum_color(rgb: (f64, f64, f64)) -> bool {
    (rgb.0 - 0.6627).abs() < 2e-3 && (rgb.1).abs() < 1e-3 && (rgb.2).abs() < 1e-3
}

fn have_kicad_cli() -> bool {
    Command::new("kicad-cli")
        .arg("version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Decompress all FlateDecode streams in a PDF and concatenate the decoded
/// content (latin-1) — sufficient for the page content streams we compare.
fn decode_streams(pdf: &[u8]) -> String {
    let mut out = String::new();
    let mut i = 0;
    let needle = b"stream";
    while let Some(pos) = find(&pdf[i..], needle) {
        let mut start = i + pos + needle.len();
        // Skip the CRLF / LF after `stream`.
        if pdf.get(start) == Some(&b'\r') {
            start += 1;
        }
        if pdf.get(start) == Some(&b'\n') {
            start += 1;
        }
        let Some(end_rel) = find(&pdf[start..], b"endstream") else { break };
        let raw = &pdf[start..start + end_rel];
        if let Ok(dec) = inflate(raw) {
            out.push_str(&String::from_utf8_lossy(&dec));
            out.push('\n');
        }
        i = start + end_rel + b"endstream".len();
    }
    out
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn inflate(data: &[u8]) -> Result<Vec<u8>, ()> {
    use std::io::Read;
    let mut d = flate2::read::ZlibDecoder::new(data);
    let mut out = Vec::new();
    d.read_to_end(&mut out).map_err(|_| ())?;
    Ok(out)
}

/// Round a token that looks like a number to 1 decimal (device units are big),
/// pass others through.
fn round_num(tok: &str) -> String {
    tok.parse::<f64>().map(|v| format!("{:.1}", v)).unwrap_or_else(|_| tok.to_string())
}

/// Extract wire-stroke path operator sub-strings.  Tracks the current `RG`
/// stroke colour; for every path-construction run terminated by a paint
/// operator (`S`, `f`, `B`, `b`, `n`) emitted under the wire colour, records
/// the normalised `m`/`l`/`re`/`c` operand stream.
fn wire_subpaths(content: &str) -> BTreeSet<String> {
    color_subpaths(content, is_wire_color)
}

/// Extract path-operator sub-strings emitted under a stroke colour matched by
/// `pred`.  Tracks the current `RG` stroke colour; for every path-construction
/// run terminated by a paint operator, records the normalised operand stream.
fn color_subpaths(content: &str, pred: fn((f64, f64, f64)) -> bool) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let mut cur_rg = (f64::NAN, f64::NAN, f64::NAN);
    let mut path_toks: Vec<String> = Vec::new();
    let mut numbuf: Vec<f64> = Vec::new();

    for tok in content.split_whitespace() {
        if let Ok(v) = tok.parse::<f64>() {
            numbuf.push(v);
            continue;
        }

        match tok {
            "RG" => {
                if numbuf.len() >= 3 {
                    let n = numbuf.len();
                    cur_rg = (numbuf[n - 3], numbuf[n - 2], numbuf[n - 1]);
                }
            }
            "m" | "l" | "re" | "c" | "v" | "y" | "h" => {
                // Append the construction op + its (rounded) operands.
                let mut piece = String::new();
                for v in &numbuf {
                    piece.push_str(&round_num(&v.to_string()));
                    piece.push(' ');
                }
                piece.push_str(tok);
                path_toks.push(piece);
            }
            "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "n" => {
                if !path_toks.is_empty() && pred(cur_rg) {
                    set.insert(path_toks.join(" "));
                }
                path_toks.clear();
            }
            _ => {}
        }
        numbuf.clear();
    }
    set
}

fn run_oracle_pdf(sch: &Path, dir: &Path) -> Option<Vec<u8>> {
    let out = Command::new("kicad-cli")
        .args(["sch", "export", "pdf", "--no-background-color", "--exclude-drawing-sheet", "-o"])
        .arg(dir.join("oracle.pdf"))
        .arg(sch)
        .output()
        .expect("run kicad-cli");
    let pdf = dir.join("oracle.pdf");
    if !out.status.success() || !pdf.exists() {
        eprintln!("kicad-cli pdf produced no output for {} (skipping)", sch.display());
        return None;
    }
    Some(std::fs::read(pdf).unwrap())
}

fn check(sch_rel: &str) {
    if !have_kicad_cli() {
        eprintln!("kicad-cli not found; skipping pdf oracle for {sch_rel}");
        return;
    }
    let sch = Path::new("/root/workspace/kicad").join(sch_rel);
    if !sch.exists() {
        eprintln!("corpus file missing: {sch_rel}");
        return;
    }

    let tmp = std::env::temp_dir().join(format!("sch_plot_pdf_{}", sanitize(sch_rel)));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let oracle_pdf = run_oracle_pdf(&sch, &tmp);
    let oracle_pdf = match oracle_pdf {
        Some(p) => p,
        None => {
            let _ = std::fs::remove_dir_all(&tmp);
            return;
        }
    };
    let _ = std::fs::remove_dir_all(&tmp);

    let oracle = wire_subpaths(&decode_streams(&oracle_pdf));

    let mut plotter = SchPlotter::load(&sch).expect("load schematic");
    let opts = SchPlotOpts {
        plot_drawing_sheet: false,
        use_background_color: false,
        plot_all: true,
        ..SchPlotOpts::default()
    };
    let outputs = plotter.plot(PlotFormat::Pdf, &opts).expect("plot pdf");
    let ours = wire_subpaths(&decode_streams(&outputs[0].bytes));

    assert!(!oracle.is_empty(), "no wire sub-paths in oracle PDF for {sch_rel}");

    let extra: Vec<_> = ours.difference(&oracle).collect();
    assert!(
        extra.is_empty(),
        "wire PDF sub-paths we emit but oracle does not for {sch_rel} ({}): {:?}",
        extra.len(),
        extra.iter().take(6).collect::<Vec<_>>(),
    );

    // We should reproduce a meaningful fraction of the oracle wires (the PDF
    // backend rounds/orders differently, so we assert non-trivial overlap
    // rather than exact equality).
    let common = ours.intersection(&oracle).count();
    assert!(
        common * 2 >= oracle.len(),
        "wire PDF overlap too low for {sch_rel}: {common}/{} oracle sub-paths",
        oracle.len(),
    );

    // Pin-number stroked text (`#A90000`): exact in the SVG oracle; in the PDF
    // backend the rounding/ordering differs slightly, so we require zero extras
    // (ours ⊆ oracle) plus non-trivial overlap — proving the text glyph paths
    // are emitted in the right place in the PDF content stream too.
    let our_content = decode_streams(&outputs[0].bytes);
    let oracle_content = decode_streams(&oracle_pdf);
    let o_num = color_subpaths(&oracle_content, is_pinnum_color);
    let r_num = color_subpaths(&our_content, is_pinnum_color);
    if !o_num.is_empty() {
        let extra: Vec<_> = r_num.difference(&o_num).collect();
        assert!(
            extra.is_empty(),
            "pin-number PDF text we emit but oracle does not for {sch_rel} ({}): {:?}",
            extra.len(),
            extra.iter().take(6).collect::<Vec<_>>(),
        );
        let common_num = r_num.intersection(&o_num).count();
        assert!(
            common_num * 2 >= o_num.len(),
            "pin-number PDF text overlap too low for {sch_rel}: {common_num}/{} oracle",
            o_num.len(),
        );
    }
}

fn sanitize(s: &str) -> String {
    s.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect()
}

macro_rules! pdf_test {
    ($name:ident, $path:literal) => {
        #[test]
        fn $name() {
            check($path);
        }
    };
}

pdf_test!(pdf_sfp, "demos/jetson-agx-thor-baseboard/sfp.kicad_sch");
pdf_test!(pdf_usb_dp, "demos/jetson-agx-thor-baseboard/usb_dp.kicad_sch");
pdf_test!(pdf_recovery_usb, "demos/jetson-agx-thor-baseboard/recovery_usb.kicad_sch");
pdf_test!(pdf_power, "demos/jetson-agx-thor-baseboard/power.kicad_sch");
