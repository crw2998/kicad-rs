//! `gerbers` + `render-gerber` — the fabrication-output commands.
//!
//! Both DELEGATE to the workspace's verified `kicad-cli-rs` binary rather than
//! re-driving the plotter/gerbview from here:
//!
//!   * `gerbers` runs `kicad-cli-rs pcb export gerbers` (and, with `--drill`,
//!     `pcb export drill`) into an output directory, then reports the files
//!     produced.
//!   * `render-gerber` rasterises the *plotted gerbers* (not the board) for a
//!     visual check: it runs `kicad-cli-rs gerber convert png` per copper /
//!     outline layer and writes one PNG per side. The gerber IS the manufacturing
//!     data, so the pour renders as real copper with its clearance knockouts — a
//!     faithful fab/QA view, and it verifies the gerbers round-trip. (No
//!     compositing / no python: kicad-cli renders one gerber per call, and the
//!     sides are more useful read separately anyway.)

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;

use crate::load::die;
use crate::util::kicad_cli;

/// Run a `kicad-cli-rs` subcommand, dying with its stderr on failure. Returns
/// the stderr of a SUCCESSFUL run (kicad-cli-rs reports non-fatal reader /
/// rasteriser warnings there) so a caller can pass them on instead of
/// swallowing them.
fn run_cli(args: &[&str]) -> String {
    try_cli(args).unwrap_or_else(|e| die(&e))
}

/// `run_cli` without the exit: `Err` carries the failure report.
fn try_cli(args: &[&str]) -> Result<String, String> {
    let cli = kicad_cli();
    let output = Command::new(&cli)
        .args(args)
        .output()
        .unwrap_or_else(|e| die(&format!("run {cli}: {e} (is kicad-cli-rs built?)")));
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let out = String::from_utf8_lossy(&output.stdout);
        return Err(format!(
            "kicad-cli-rs {} failed ({}):\n{}{}",
            args.join(" "),
            output.status,
            out,
            err
        ));
    }
    Ok(String::from_utf8_lossy(&output.stderr).into_owned())
}

/// List the files in `dir` (filenames only), sorted.
fn list_dir(dir: &Path) -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_file())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

/// `gerbers --board B --out DIR [--drill]`.
pub fn gerbers(board_path: &str, out_dir: &str, drill: bool, as_json: bool) {
    std::fs::create_dir_all(out_dir)
        .unwrap_or_else(|e| die(&format!("create {out_dir}: {e}")));

    let before: std::collections::HashSet<String> =
        list_dir(Path::new(out_dir)).into_iter().collect();

    let _ = run_cli(&["pcb", "export", "gerbers", "--output", out_dir, board_path]);
    if drill {
        let _ = run_cli(&["pcb", "export", "drill", "--output", out_dir, board_path]);
    }

    // Report the files this run produced (new since `before`) plus the full set.
    let all = list_dir(Path::new(out_dir));
    let produced: Vec<String> = all
        .iter()
        .filter(|f| !before.contains(*f))
        .cloned()
        .collect();
    let listed = if produced.is_empty() { &all } else { &produced };

    if as_json {
        let doc = json!({
            "dir": out_dir,
            "drill": drill,
            "files": listed,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!("gerbers: wrote {} file(s) to {out_dir}:", listed.len());
        for f in listed {
            println!("  {f}");
        }
    }
}

/// A gerber layer we stack, with the colour it renders in.
struct GerberLayer {
    /// Substring that identifies the layer's gerber filename.
    needle: &'static str,
    /// RGB hex (no leading '#') for the transparent PNG foreground.
    color: &'static str,
}

/// The copper + outline layers to overlay, painted bottom-up (later entries
/// draw on top). Colours echo the board renderer: B.Cu blue, F.Cu red, the
/// outline dark.
const STACK: &[GerberLayer] = &[
    GerberLayer { needle: "B_Cu", color: "2c6fb3" },
    GerberLayer { needle: "F_Cu", color: "c0392b" },
    GerberLayer { needle: "Edge_Cuts", color: "303030" },
];

/// Pick the gerber file in `dir` whose name contains `needle`
/// (case-insensitive), if any. KiCad's default (Protel) extensions vary by
/// layer — F.Cu is `.gtl`, B.Cu `.gbl`, Edge.Cuts `.gm1`, inner `.gN` — so we
/// match on the (distinctive) layer needle and only exclude the drill file and
/// our own render temporaries.
fn find_gerber(dir: &Path, needle: &str) -> Option<PathBuf> {
    let needle_lc = needle.to_lowercase();
    std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let p = e.path();
        let name = p.file_name()?.to_string_lossy().to_lowercase();
        let excluded = name.ends_with(".drl")
            || name.ends_with(".png")
            || name.starts_with("_render_");
        if !excluded && name.contains(&needle_lc) {
            Some(p)
        } else {
            None
        }
    })
}

/// `render-gerber --dir DIR --out FILE.png` — rasterise each copper/outline gerber
/// to its OWN PNG, a faithful per-side fab view (the pour is drawn as real copper
/// with its clearance knockouts, since the gerber IS the manufacturing data).
/// Writes one `<stem>.<layer>.png` per layer found.
///
/// No compositing: `kicad-cli-rs` renders one gerber per call, and stacking the
/// transparent layer PNGs into one image previously shelled out to python+PIL — an
/// inefficient subprocess (and a footgun) just to alpha-blend a few rasters. The
/// workspace deliberately carries no Rust rasterizer/codec, so rather than pull one
/// in to merge PNGs, we emit the sides separately — which is the more useful view
/// for a fab/QA check anyway (each layer read on its own).
pub fn render_gerber(dir: &str, out_png: &str, as_json: bool) {
    if !out_png.ends_with(".png") {
        die("--out must end in .png");
    }
    let dir_path = Path::new(dir);
    if !dir_path.is_dir() {
        die(&format!("--dir {dir} is not a directory"));
    }
    let stem = out_png.strip_suffix(".png").unwrap_or(out_png);

    let mut written: Vec<String> = Vec::new();
    // Non-fatal rasteriser warnings (e.g. an unsupported aperture-macro
    // primitive), per layer. These used to be dropped with the child's stderr,
    // which is how every SMD pad could vanish from the render silently (F5).
    let mut warnings: Vec<String> = Vec::new();
    // Layers whose gerber has no draw items (e.g. B_Cu of a single-sided board):
    // kicad-cli-rs refuses to rasterise an empty image, which used to abort the
    // whole command. Skip and report them instead.
    let mut empty: Vec<String> = Vec::new();
    for layer in STACK {
        let Some(gbr) = find_gerber(dir_path, layer.needle) else {
            continue;
        };
        let png = format!("{stem}.{}.png", layer.needle);
        let fg = format!("#{}", layer.color);
        let result = try_cli(&[
            "gerber",
            "convert",
            "png",
            "--background",
            "#FFFFFF",
            "--foreground",
            &fg,
            "--dpi",
            "600",
            "-o",
            &png,
            gbr.to_str().unwrap(),
        ]);
        let stderr = match result {
            Ok(stderr) => stderr,
            Err(e) if e.contains("Gerber file contains no draw items") => {
                empty.push(layer.needle.to_string());
                continue;
            }
            Err(e) => die(&e),
        };
        let size = std::fs::metadata(&png).map(|m| m.len()).unwrap_or(0);
        if size == 0 {
            die(&format!("render-gerber produced an empty PNG at {png}"));
        }
        for line in stderr.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let w = format!("{}: {line}", layer.needle);
            eprintln!("render-gerber: WARNING {w}");
            warnings.push(w);
        }
        written.push(png);
    }

    if written.is_empty() {
        die(&format!(
            "no non-empty copper/outline gerbers (F_Cu/B_Cu/Edge_Cuts) found in {dir}{}",
            if empty.is_empty() { String::new() } else { format!(" (empty: {})", empty.join(", ")) }
        ));
    }

    if as_json {
        let doc = json!({ "pngs": written, "empty_layers": empty, "warnings": warnings });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "render-gerber: wrote {} per-layer PNG(s) (one per layer; {out_png} itself is not written):",
            written.len()
        );
        for p in &written {
            println!("  {p}");
        }
        if !empty.is_empty() {
            println!("render-gerber: skipped empty layer(s) (no draw items): {}", empty.join(", "));
        }
    }
}

