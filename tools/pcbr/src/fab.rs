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
//!     outline layer to transparent PNGs in distinct colours, then stacks them
//!     into one PNG with PIL (the same compositing the QA gerber suite leans
//!     on). This verifies the gerbers round-trip, which is the whole point.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;

use crate::load::die;
use crate::util::kicad_cli;

/// Run a `kicad-cli-rs` subcommand, dying with its stderr on failure.
fn run_cli(args: &[&str]) {
    let cli = kicad_cli();
    let output = Command::new(&cli)
        .args(args)
        .output()
        .unwrap_or_else(|e| die(&format!("run {cli}: {e} (is kicad-cli-rs built?)")));
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let out = String::from_utf8_lossy(&output.stdout);
        die(&format!(
            "kicad-cli-rs {} failed ({}):\n{}{}",
            args.join(" "),
            output.status,
            out,
            err
        ));
    }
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

    run_cli(&["pcb", "export", "gerbers", "--output", out_dir, board_path]);
    if drill {
        run_cli(&["pcb", "export", "drill", "--output", out_dir, board_path]);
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

/// `render-gerber --dir DIR --out FILE.png`.
pub fn render_gerber(dir: &str, out_png: &str, as_json: bool) {
    if !out_png.ends_with(".png") {
        die("--out must end in .png");
    }
    let dir_path = Path::new(dir);
    if !dir_path.is_dir() {
        die(&format!("--dir {dir} is not a directory"));
    }

    // 1) Convert each present copper/outline gerber to a transparent PNG in its
    //    colour (one temp PNG per layer, in the same dir).
    let mut layer_pngs: BTreeMap<&str, PathBuf> = BTreeMap::new();
    for layer in STACK {
        let Some(gbr) = find_gerber(dir_path, layer.needle) else {
            continue;
        };
        let png = dir_path.join(format!("_render_{}.png", layer.needle));
        let fg = format!("#{}", layer.color);
        run_cli(&[
            "gerber",
            "convert",
            "png",
            "--transparent",
            "--foreground",
            &fg,
            "--dpi",
            "600",
            "-o",
            png.to_str().unwrap(),
            gbr.to_str().unwrap(),
        ]);
        layer_pngs.insert(layer.needle, png);
    }

    if layer_pngs.is_empty() {
        die(&format!(
            "no copper/outline gerbers (F_Cu/B_Cu/Edge_Cuts) found in {dir}"
        ));
    }

    // 2) Composite the per-layer PNGs into one, bottom-up, with PIL. They share
    //    the gerbview viewport so they overlay pixel-aligned; pad to the max
    //    extent in case a layer's bbox differs.
    let ordered: Vec<String> = STACK
        .iter()
        .filter_map(|l| layer_pngs.get(l.needle))
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    composite_pngs(&ordered, out_png);

    // 3) Clean up the per-layer temporaries.
    for p in layer_pngs.values() {
        let _ = std::fs::remove_file(p);
    }

    let size = std::fs::metadata(out_png).map(|m| m.len()).unwrap_or(0);
    if size == 0 {
        die(&format!("render-gerber produced an empty PNG at {out_png}"));
    }

    if as_json {
        let layers: Vec<&str> = STACK
            .iter()
            .filter(|l| layer_pngs.contains_key(l.needle))
            .map(|l| l.needle)
            .collect();
        let doc = json!({ "out": out_png, "bytes": size, "layers": layers });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "render-gerber: stacked {} layer(s) -> {out_png} ({size} bytes)",
            layer_pngs.len()
        );
    }
}

/// Stack `pngs` (bottom-up, equal-origin) onto a white canvas sized to the
/// largest input, writing `out`. Uses PIL via `python3` (already the renderer's
/// rasteriser dependency); each layer is alpha-composited.
///
/// Paths are passed through `sys.argv`, NOT interpolated into the program text.
/// The old version built the program with Rust `{:?}`, whose escaping coincides
/// with Python's only for ASCII — a non-ASCII path (Rust emits `\u{1f4a9}`, which
/// Python does not accept in a `'...'` literal) produced a broken program. argv
/// sidesteps escaping entirely. [review fab::composite_pngs]
fn composite_pngs(pngs: &[String], out: &str) {
    // The program reads `out = argv[1]` and `paths = argv[2:]`: open all layers,
    // size a white RGBA canvas to the max W/H, alpha_composite each (top-left
    // aligned), flatten to RGB.
    const PROG: &str = "\
import sys\n\
from PIL import Image\n\
out = sys.argv[1]\n\
paths = sys.argv[2:]\n\
imgs = [Image.open(p).convert('RGBA') for p in paths]\n\
W = max(i.width for i in imgs)\n\
H = max(i.height for i in imgs)\n\
canvas = Image.new('RGBA', (W, H), (255, 255, 255, 255))\n\
for im in imgs:\n\
    layer = Image.new('RGBA', (W, H), (0, 0, 0, 0))\n\
    layer.paste(im, (0, 0))\n\
    canvas = Image.alpha_composite(canvas, layer)\n\
canvas.convert('RGB').save(out)\n";
    let status = Command::new("python3")
        .arg("-c")
        .arg(PROG)
        .arg(out)
        .args(pngs)
        .status()
        .unwrap_or_else(|e| die(&format!("python3 (PIL composite) not runnable: {e}")));
    if !status.success() {
        die(&format!("PIL composite failed ({status})"));
    }
}
