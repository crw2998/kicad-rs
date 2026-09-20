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

use kicad_pcb::PcbLayerId;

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

/// One gerber file found in the directory, with the board layer it plots.
struct FoundGerber {
    /// The layer the filename names (`…-In1_Cu.g1` → `In1.Cu`).
    layer: PcbLayerId,
    /// The name as the gerber filename spells it (`In1_Cu`), which is also the
    /// PNG suffix and the name reported in `pngs` / `empty_layers`.
    tag: String,
    path: PathBuf,
}

/// The layer a plotted gerber's FILENAME names. KiCad plots
/// `<board>-<Layer>.<ext>` with `.`/` ` replaced by `_` — `rp2040-In1_Cu.g1`,
/// `rp2040-F_Silkscreen.gto`, `rp2040-Edge_Cuts.gm1` — and the extension varies
/// per layer (`.gtl`/`.gbl`/`.gm1`/`.gN`/`.gbr`), so the LAYER, not the
/// extension, is what identifies the file. The board name may itself contain
/// `-`, so the layer tag is what follows the LAST `-`.
///
/// [R3-07] This replaces a hard-coded three-entry `{B_Cu, F_Cu, Edge_Cuts}`
/// table. That table is why a 4-layer board's `In1_Cu.g1` (1349 draw items) and
/// `In2_Cu.g2` (2161) were never rasterised AND never reported: they were not
/// skipped as empty, they were never looked for.
fn layer_of_gerber(path: &Path) -> Option<(PcbLayerId, String)> {
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    let tag = stem.rsplit('-').next()?.to_string();
    let layer = crate::render::layer_from_name_any(&tag)?;
    Some((layer, tag))
}

/// Every gerber in `dir` whose filename names a board layer, sorted into a
/// stable, human-sensible order (copper stack top-to-bottom, then silk, then
/// the outline, then anything else).
fn find_gerbers(dir: &Path) -> Vec<FoundGerber> {
    let mut out: Vec<FoundGerber> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.is_file() {
                return None;
            }
            let name = p.file_name()?.to_string_lossy().to_lowercase();
            // The drill file, our own PNG output and its temporaries are not
            // gerbers; `.gbrjob` is the job file, not a plotted layer.
            if name.ends_with(".drl")
                || name.ends_with(".png")
                || name.ends_with(".svg")
                || name.ends_with(".gbrjob")
                || name.starts_with("_render_")
            {
                return None;
            }
            let (layer, tag) = layer_of_gerber(&p)?;
            Some(FoundGerber { layer, tag, path: p })
        })
        .collect();
    out.sort_by_key(|g| (layer_sort_key(g.layer), g.tag.clone()));
    out.dedup_by(|a, b| a.layer == b.layer);
    out
}

/// Copper stack first (F.Cu, In1.Cu, …, B.Cu), then silk, then the outline,
/// then everything else — the order a human reads a fab pack in.
fn layer_sort_key(l: PcbLayerId) -> (u8, i32) {
    match l {
        PcbLayerId::FCu => (0, 0),
        PcbLayerId::BCu => (0, 1_000_000),
        _ if l.is_copper() => (0, l as i32),
        PcbLayerId::FSilkS => (1, 0),
        PcbLayerId::BSilkS => (1, 1),
        PcbLayerId::EdgeCuts => (2, 0),
        other => (3, other as i32),
    }
}

/// The default layer set `render-gerber` rasterises: every COPPER layer found
/// (this is the fix for R3-07), both SILKSCREENS (R3-25 — the silk was not
/// inspectable anywhere) and the board OUTLINE. Paste/mask/courtyard/fab
/// gerbers are plotted too but are not what a routing agent is checking, so
/// they need `--all` or an explicit `--layers`.
fn is_default_layer(l: PcbLayerId) -> bool {
    l.is_copper() || matches!(l, PcbLayerId::FSilkS | PcbLayerId::BSilkS | PcbLayerId::EdgeCuts)
}

/// The PNG foreground for a layer: the board renderer's own palette for copper
/// and silk (so `render` and `render-gerber` agree on what colour In1.Cu is),
/// dark grey for the outline and everything else.
fn gerber_color(l: PcbLayerId) -> String {
    if l.is_copper() || matches!(l, PcbLayerId::FSilkS | PcbLayerId::BSilkS) {
        crate::render::layer_color(l).to_string()
    } else {
        "#303030".to_string()
    }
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
pub fn render_gerber(dir: &str, out_png: &str, layers: Option<&str>, all: bool, as_json: bool) {
    if !out_png.ends_with(".png") {
        die("--out must end in .png");
    }
    let dir_path = Path::new(dir);
    if !dir_path.is_dir() {
        die(&format!("--dir {dir} is not a directory"));
    }
    let stem = out_png.strip_suffix(".png").unwrap_or(out_png);

    let found = find_gerbers(dir_path);

    // [R3-07] Which layers were ASKED for, so a layer that is missing from the
    // directory can be reported as missing instead of vanishing. `--layers`
    // names them explicitly; otherwise it is the default set (all copper +
    // silk + outline), intersected with what was plotted, and `--all` takes
    // every gerber present.
    let mut missing: Vec<String> = Vec::new();
    let selected: Vec<&FoundGerber> = match layers {
        Some(spec) => {
            let mut sel = Vec::new();
            for name in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let Some(l) = crate::render::layer_from_name_any(name) else {
                    die(&format!("render-gerber: --layers: unknown layer name '{name}'"));
                };
                match found.iter().find(|g| g.layer == l) {
                    Some(g) => sel.push(g),
                    None => missing.push(name.to_string()),
                }
            }
            sel
        }
        None => found
            .iter()
            .filter(|g| all || is_default_layer(g.layer))
            .collect(),
    };

    let mut written: Vec<String> = Vec::new();
    // Non-fatal rasteriser warnings (e.g. an unsupported aperture-macro
    // primitive), per layer. These used to be dropped with the child's stderr,
    // which is how every SMD pad could vanish from the render silently (F5).
    let mut warnings: Vec<String> = Vec::new();
    // Layers whose gerber has no draw items (e.g. B_Cu of a single-sided board):
    // kicad-cli-rs refuses to rasterise an empty image, which used to abort the
    // whole command. Skip and report them instead.
    let mut empty: Vec<String> = Vec::new();
    for g in &selected {
        let png = format!("{stem}.{}.png", g.tag);
        let fg = gerber_color(g.layer);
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
            g.path.to_str().unwrap(),
        ]);
        let stderr = match result {
            Ok(stderr) => stderr,
            Err(e) if e.contains("Gerber file contains no draw items") => {
                empty.push(g.tag.clone());
                continue;
            }
            Err(e) => die(&e),
        };
        let size = std::fs::metadata(&png).map(|m| m.len()).unwrap_or(0);
        if size == 0 {
            die(&format!("render-gerber produced an empty PNG at {png}"));
        }
        for line in stderr.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let w = format!("{}: {line}", g.tag);
            eprintln!("render-gerber: WARNING {w}");
            warnings.push(w);
        }
        written.push(png);
    }

    if written.is_empty() {
        die(&format!(
            "render-gerber: nothing to rasterise in {dir} — {} gerber(s) name a board layer{}{}",
            found.len(),
            if empty.is_empty() { String::new() } else { format!(", empty: {}", empty.join(", ")) },
            if missing.is_empty() { String::new() } else { format!(", not plotted: {}", missing.join(", ")) },
        ));
    }

    if as_json {
        let doc = json!({
            "pngs": written,
            // Layers whose gerber IS present but carries no draw items.
            "empty_layers": empty,
            // Layers named by --layers that the directory does not contain.
            "missing_layers": missing,
            // Every board layer this directory holds a gerber for — so an
            // absent inner layer is visible, not silent. [R3-07]
            "gerber_layers": found.iter().map(|g| g.tag.clone()).collect::<Vec<_>>(),
            "warnings": warnings,
        });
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
        if !missing.is_empty() {
            println!("render-gerber: requested but not plotted: {}", missing.join(", "));
        }
        println!(
            "render-gerber: layers present in {dir}: {}",
            found.iter().map(|g| g.tag.as_str()).collect::<Vec<_>>().join(", ")
        );
    }
}

