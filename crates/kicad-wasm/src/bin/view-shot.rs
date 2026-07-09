//! Native de-risk / cross-check tool for the M3 view module.
//!
//! Renders a board + rig scenario through the SAME `kicad_wasm::view` pipeline
//! the wasm build runs, and writes a PNG. Purpose: prove the view module's
//! render is byte-identical to `pcbui render` *natively* (so the browser's wasm
//! render — proven byte-identical wasm-vs-native by Phase 5 — is byte-identical
//! to the ground truth by transitivity).
//!
//! Usage:
//!   view-shot <board.kicad_pcb> --rig <dir> --scenario <path> --out <png>
//!             [--size WxH]

use std::path::{Path, PathBuf};

use kicad_wasm::view::scenario::ScenarioInputs;
use kicad_wasm::view::Viewer;

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("view-shot: {e}");
            std::process::ExitCode::from(2)
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut board: Option<PathBuf> = None;
    let mut rig: Option<PathBuf> = None;
    let mut scenario: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut size = (1286u32, 1045u32);

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--rig" => {
                i += 1;
                rig = Some(PathBuf::from(args.get(i).ok_or("--rig needs a value")?));
            }
            "--scenario" => {
                i += 1;
                scenario = Some(PathBuf::from(args.get(i).ok_or("--scenario needs a value")?));
            }
            "--out" => {
                i += 1;
                out = Some(PathBuf::from(args.get(i).ok_or("--out needs a value")?));
            }
            "--size" => {
                i += 1;
                let v = args.get(i).ok_or("--size needs a value")?;
                let (w, h) = v.split_once('x').ok_or("--size expects WxH")?;
                size = (
                    w.parse().map_err(|_| "bad width")?,
                    h.parse().map_err(|_| "bad height")?,
                );
            }
            flag if flag.starts_with("--") => return Err(format!("unknown flag {flag}")),
            b => board = Some(PathBuf::from(b)),
        }
        i += 1;
    }

    let board_path = board.ok_or("no board given")?;
    let rig = rig.ok_or("--rig required")?;
    let scenario_path = scenario.ok_or("--scenario required")?;
    let out = out.ok_or("--out required")?;

    let inputs = build_inputs(&rig, &scenario_path, &board_path)?;

    let data = std::fs::read(&board_path).map_err(|e| format!("{}: {e}", board_path.display()))?;
    let brd = kicad_pcb::load_board_bytes(&data, &board_path.display().to_string())
        .map_err(|e| format!("{}: {e}", board_path.display()))?;

    let mut viewer = Viewer::create_scenario(brd, &inputs, size).map_err(|e| e.message)?;
    let frame = viewer.render().map_err(|e| e.message)?;

    // Reconstruct a pixmap from the straight (opaque) RGBA and encode PNG the
    // same way pcbui does (`Pixmap::encode_png`) so the bytes are comparable.
    let isize = tiny_skia::IntSize::from_wh(frame.width, frame.height).ok_or("bad frame size")?;
    let pixmap = tiny_skia::Pixmap::from_vec(frame.rgba, isize).ok_or("pixmap reconstruct failed")?;
    let png = pixmap.encode_png().map_err(|e| format!("png: {e}"))?;
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("mkdir: {e}"))?;
        }
    }
    std::fs::write(&out, png).map_err(|e| format!("write {}: {e}", out.display()))?;
    println!("{}", out.display());
    Ok(())
}

/// Assemble [`ScenarioInputs`] from the rig on disk (what the browser fetches
/// over HTTP).
fn build_inputs(rig: &Path, scenario_path: &Path, board_path: &Path) -> Result<ScenarioInputs, String> {
    let read = |p: PathBuf| -> Result<String, String> {
        std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))
    };

    let scenario = read(scenario_path.to_path_buf())?;

    // Peek the theme file: non-builtin themes need their JSON text.
    let scen_json: serde_json::Value = serde_json::from_str(&scenario).map_err(|e| e.to_string())?;
    let theme_name = scen_json
        .pointer("/theme/file")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let theme_json = match theme_name {
        Some(name) if !name.contains("_builtin") => Some(read(rig.join(&name))?),
        _ => None,
    };

    let project_json = {
        let pro = board_path.with_extension("kicad_pro");
        if pro.exists() {
            Some(read(pro)?)
        } else {
            None
        }
    };

    Ok(ScenarioInputs {
        pcbnew_template: read(rig.join("config-template/9.0/pcbnew.json"))?,
        kicad_common_template: read(rig.join("config-template/9.0/kicad_common.json"))?,
        prl_template: read(rig.join("config-template/prl-template.json"))?,
        rig_config: read(rig.join("rig-config.json"))?,
        scenario,
        theme_json,
        project_json,
    })
}
