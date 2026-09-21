//! Regression tests — G5 "rendering and fab views" (notes.md F7, F1, F3; F5's
//! rasteriser test lives with the rasteriser in
//! `crates/kicad-cli/tests/gerber_macro_render.rs`).
//!
//! Like §13–§16 these assert FIXED behaviour, so they run by default (not
//! `#[ignore]`d). Each one fails on the pre-G5 `pcbr`.

mod common;
use common::*;

use std::path::Path;
use std::process::Command;

/// Run `pcbr` in `b`'s dir with `PATH` replaced (to hide the rasteriser).
fn pcbr_with_path(b: &Board, path: &Path, args: &[&str]) -> Run {
    let o = Command::new(pcbr_bin())
        .current_dir(b.dir())
        .env("PATH", path)
        .args(args)
        .output()
        .expect("spawn pcbr");
    Run {
        status: o.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    }
}

/// F7 — the pour was drawn with BOTH a fill and a stroke. A filled zone polygon
/// is fractured (every antipad joined to the boundary by a zero-width keyhole
/// slit, traversed out and back), so the stroke drew each slit as a phantom
/// full-width "trace". CORRECT: pour polygons that contain a keyhole seam (an
/// edge A->B whose reverse B->A is also an edge) are filled, not stroked.
///
/// On the pre-G5 binary every pour `<polygon>` carries `stroke="#…"`, so this
/// fails with the seam count in the message.
#[test]
fn pour_keyhole_seams_are_not_stroked() {
    let b = Board::fixture("routed");
    let r = pcbr_board(&b, "render", &["--layers", "F.Cu,B.Cu", "--out", "pour.svg"]);
    assert!(r.ok(), "render: {}", r.out());
    let svg = std::fs::read_to_string(b.dir().join("pour.svg")).unwrap();

    let mut seam_polys = 0;
    let mut seams = 0;
    let mut stroked = Vec::new();
    for el in svg.split("<polygon ").skip(1) {
        let el = &el[..el.find("/>").expect("closed <polygon/>")];
        let pts_attr = el.split("points=\"").nth(1).unwrap();
        let pts: Vec<&str> = pts_attr[..pts_attr.find('"').unwrap()].split(' ').collect();
        let edges: std::collections::HashSet<(&str, &str)> = pts
            .iter()
            .zip(pts.iter().cycle().skip(1))
            .filter(|(a, b)| a != b)
            .map(|(a, b)| (*a, *b))
            .collect();
        let n = edges.iter().filter(|(a, b)| edges.contains(&(*b, *a))).count() / 2;
        if n == 0 {
            continue;
        }
        seam_polys += 1;
        seams += n;
        // The attributes after `points="…"`.
        let attrs = &pts_attr[pts_attr.find('"').unwrap() + 1..];
        assert!(
            attrs.contains("fill=\"#") && attrs.contains("fill-opacity"),
            "the pour must stay filled: {attrs}"
        );
        if attrs.contains("stroke=") && !attrs.contains("stroke=\"none\"") {
            stroked.push(n);
        }
    }
    assert!(
        seam_polys > 0,
        "precondition: the `routed` fixture's pour should contain keyhole seams (it has 47 on the pre-G5 render)"
    );
    assert!(
        stroked.is_empty(),
        "{} of {seam_polys} pour polygons (with {seams} keyhole seams in total) are stroked — each seam \
         renders as a phantom trace; seams per stroked polygon: {stroked:?}",
        stroked.len()
    );
}

/// The expected refusal text of the F1 preflight.
fn assert_preflight_refusal(r: &Run, svg_alt: &str) {
    assert_eq!(r.status, 2, "PNG output without a rasteriser must exit 2: {}", r.out());
    assert!(
        r.stderr.contains("apt-get install python3-cairosvg"),
        "the refusal must name the install command: {}",
        r.stderr
    );
    assert!(
        r.stderr.contains(&format!("--out {svg_alt}")),
        "the refusal must name the dependency-free .svg alternative (--out {svg_alt}): {}",
        r.stderr
    );
}

/// F1 — `render --out X.png` with no cairosvg anywhere wrote `X.svg`, then
/// failed (`cairosvg not runnable`). CORRECT: detect it BEFORE writing
/// anything; exit 2 naming `apt-get install python3-cairosvg` and `--out X.svg`.
///
/// Simulated with a real environment, no test hook: (a) an empty `PATH` (no
/// `cairosvg`, no `python3`); (b) a `PATH` whose only `python3` is a shim that
/// runs the real interpreter with `-S` (no site/dist-packages), so python3
/// exists but cannot import cairosvg — the "module not installed" case.
#[test]
fn png_render_without_rasteriser_refuses_before_writing() {
    let b = Board::fixture("routed");
    let empty = tempfile::tempdir().unwrap();
    let r = pcbr_with_path(&b, empty.path(), &["render", "--board", BOARD, "--out", "r.png"]);
    assert_preflight_refusal(&r, "r.svg");
    assert!(!b.dir().join("r.svg").exists(), "no half-result: r.svg must not be written");
    assert!(!b.dir().join("r.png").exists(), "r.png must not be written");

    let python = Path::new("/usr/bin/python3");
    if python.is_file() {
        let shim = tempfile::tempdir().unwrap();
        let shim_py = shim.path().join("python3");
        std::fs::write(&shim_py, "#!/bin/sh\nexec /usr/bin/python3 -S \"$@\"\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&shim_py, std::fs::Permissions::from_mode(0o755)).unwrap();
        let r = pcbr_with_path(&b, shim.path(), &["render", "--board", BOARD, "--out", "s.png"]);
        assert_preflight_refusal(&r, "s.svg");
        assert!(!b.dir().join("s.svg").exists() && !b.dir().join("s.png").exists(), "nothing written");
    }

    // The dependency-free alternative the message names still works.
    let r = pcbr_with_path(&b, empty.path(), &["render", "--board", BOARD, "--out", "r.svg"]);
    assert!(r.ok() && b.dir().join("r.svg").is_file(), "--out X.svg needs no rasteriser: {}", r.out());
}

/// F1 — `route --suggest --out X.png` renders AFTER committing the route; with
/// no rasteriser the pre-G5 binary committed the copper, wrote X.svg and then
/// exited 2 (an apparent failure that had in fact changed the board).
/// CORRECT: refuse up front — exit 2, board byte-identical, no image files.
#[test]
fn route_suggest_png_without_rasteriser_refuses_before_routing() {
    let b = Board::fixture("power_route");
    let before = b.text();
    let empty = tempfile::tempdir().unwrap();
    let r = pcbr_with_path(
        &b,
        empty.path(),
        &["route", "--board", BOARD, "--from", "P1.1", "--to", "P2.1", "--suggest", "--out", "sug.png"],
    );
    assert_preflight_refusal(&r, "sug.svg");
    assert_eq!(b.text(), before, "the board must not be routed/written when the overlay cannot be rendered");
    assert!(!b.dir().join("sug.svg").exists() && !b.dir().join("sug.png").exists(), "no image files");
}

/// F3 — `render-gerber --help` promised to "stack them into one PNG" but the
/// command writes one `<stem>.<layer>.png` per layer and never `FILE.png`.
/// CORRECT: the help states the per-layer contract, and the output lists the
/// files written and says FILE.png itself is not written. The end-to-end half
/// needs `kicad-cli-rs` (skipped, like §14, if it is not built).
#[test]
fn render_gerber_help_and_output_state_the_per_layer_contract() {
    let b = Board::fixture("power_route");
    // [R3-20] `render-gerber --help` is now its own section, not a slice of
    // the global manual.
    let help = pcbr(&b, &["render-gerber", "--help"]);
    let usage = help.out();
    let start = usage.find("  pcbr render-gerber").expect("render-gerber synopsis");
    let end = usage[start + 1..].find("\n  pcbr ").map(|i| start + 1 + i).unwrap_or(usage.len());
    let section = &usage[start..end];
    assert!(!section.contains("stack them into one PNG"), "stale 'one PNG' claim in help:\n{section}");
    for needle in ["ONE PNG PER LAYER", "FILE.F_Cu.png", "NOT written"] {
        assert!(section.contains(needle), "render-gerber help must say '{needle}':\n{section}");
    }

    let cli = Path::new(pcbr_bin()).with_file_name("kicad-cli-rs");
    if !cli.is_file() {
        eprintln!("SKIP end-to-end half: {} not built", cli.display());
        return;
    }
    let g = pcbr_board(&b, "gerbers", &["--out", "g"]);
    assert!(g.ok(), "{}", g.out());
    let r = pcbr(&b, &["render-gerber", "--dir", "g", "--out", "fab.png"]);
    assert!(r.ok(), "{}", r.out());
    assert!(!b.dir().join("fab.png").exists(), "render-gerber does not write FILE.png itself");
    assert!(
        r.stdout.contains("fab.png itself is not written"),
        "text output must say FILE.png is not written: {}",
        r.stdout
    );
    let listed: Vec<&str> = r
        .stdout
        .lines()
        .skip(1)
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("render-gerber:"))
        .collect();
    // power_route has no B.Cu copper: that layer is skipped and reported, not fatal.
    assert!(
        r.stdout.contains("skipped empty layer(s) (no draw items): B_Cu"),
        "empty B_Cu is reported as skipped: {}",
        r.stdout
    );
    assert!(listed.contains(&"fab.F_Cu.png"), "F_Cu PNG listed: {}", r.stdout);
    for f in &listed {
        assert!(f.starts_with("fab.") && f.ends_with(".png"), "listed file {f} follows <stem>.<layer>.png");
        assert!(b.dir().join(f).is_file(), "listed file {f} exists");
    }
    let j = pcbr(&b, &["render-gerber", "--dir", "g", "--out", "fabj.png", "--json"]).json();
    let pngs = j["pngs"].as_array().expect("pngs array");
    assert_eq!(pngs.len(), listed.len(), "JSON lists the same per-layer files: {j}");
    assert!(j["warnings"].as_array().is_some_and(|w| w.is_empty()), "no rasteriser warnings: {j}");
    // [J5 / R3-07 + R3-25] render-gerber now DISCOVERS layers (every copper
    // layer plus both silkscreens and Edge.Cuts) instead of a hard-coded
    // {F_Cu, B_Cu, Edge_Cuts}. power_route has only FRONT silk, so its plotted
    // B_Silkscreen gerber really has no draw items; reporting it as empty is
    // the truthful answer (the old `["B_Cu"]` was only complete because silk
    // was never looked at).
    assert_eq!(
        j["empty_layers"],
        serde_json::json!(["B_Cu", "B_Silkscreen"]),
        "empty layers in JSON: {j}"
    );
}
