//! `pcbui` — the UI-parity binary (docs/gui-plan.md §4).
//!
//! M1 surface: `pcbui render` — a canvas-faithful headless render of a
//! board through the ported GAL/VIEW/PCB_PAINTER stack, driven by the same
//! scenario JSON files the gui-parity capture rig feeds to real pcbnew.
//!
//! main.rs is glue only; the pipeline lives in `render.rs` on top of the
//! kicad-* crates.

mod act;
mod board_diff; // [serve hook: changed-item diff]
mod create; // [create hook]
mod drc_overlay; // [serve hook: DRC marker run]
mod history;
mod render;
mod render_sheet_ratsnest; // [sheet-ratsnest hook]
mod serve; // [serve hook]

use std::process::ExitCode;

const USAGE: &str = "\
pcbui — KiCad UI-parity tool

USAGE:
  pcbui render <board.kicad_pcb>... --scenario <scenario.json> --out <png-or-dir>
               [--rig <harness/gui-parity dir>] [--size 1286x1045]

      Render the board(s) exactly as pcbnew's canvas would show them under
      the given rig scenario (theme, layer visibility, display options,
      zoom-to-fit viewport).

      --scenario  a scenarios/<family>/<name>.json file from the rig; the
                  backend field is ignored except for the AA mode (the
                  render always uses the CPU raster backend).
      --rig       the harness/gui-parity directory holding config-template/
                  and themes/ (default: inferred from the scenario path,
                  which lives at <rig>/scenarios/<family>/<name>.json).
      --out       output PNG path; with multiple boards, a directory
                  (PNGs are named <board-stem>.png).
      --size      canvas size in pixels (default 1286x1045 — the rig crop).

  pcbui act <board.kicad_pcb> <action[,action...]> [--items KIID,...]
            [--project <.kicad_pro>] [--at x,y] [--param STR]
            [--out <after.kicad_pcb>]
            [--undo-out <after_undo.kicad_pcb>] [--undo-count N] [--tag]

      Run a KiCad UI action (by its real name, e.g.
      pcbnew.InteractiveEdit.rotateCcw) through the ported tool framework
      against the KIID selection, then save. --undo-out records the board
      after undoing --undo-count levels (default = #actions).

  pcbui serve <board.kicad_pcb> [--port 8321] [--host 127.0.0.1]
              [--web-dist <dir>] [--poll-ms 120]

      Live, read-only FOLLOW viewer. Serves the built web app (web/dist) +
      the wasm pkg over localhost HTTP and a /ws WebSocket on the same port,
      then watches the board file: on every distinct, cleanly-parsing change
      it pushes the whole board bytes + a JSON meta frame (name, sha, state
      tag, timestamp) to every connected browser, which re-renders while
      preserving the viewport. Whole-file push; no editing in the browser.
      Open the printed URL; Ctrl-C to stop. web/dist is auto-located, or set
      it via --web-dist / PCBUI_WEB_DIST.

  pcbui undo|redo <board.kicad_pcb> [--count N]
      Walk the pcbr-compatible .history state tags.

  pcbui actions [--json]
      List the implemented actions with status.

EXIT CODES: 0 ok, 2 usage or IO error.
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.is_empty() || args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }

    match args[0].as_str() {
        "render" => match render::cmd_render(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("pcbui render: {e}");
                ExitCode::from(2)
            }
        },
        "serve" => dispatch(serve::cmd_serve(&args[1..]), "serve"), // [serve hook]
        "create" => dispatch(create::cmd_create(&args[1..]), "create"), // [create hook]
        "act" => dispatch(act::cmd_act(&args[1..]), "act"),
        "undo" => dispatch(act::cmd_undo(&args[1..]), "undo"),
        "redo" => dispatch(act::cmd_redo(&args[1..]), "redo"),
        "actions" => dispatch(act::cmd_actions(&args[1..]), "actions"),
        other => {
            eprintln!("pcbui: unknown subcommand '{other}' (expected: render, serve, act, undo, redo, actions)");
            eprintln!("Run `pcbui --help` for usage.");
            ExitCode::from(2)
        }
    }
}

fn dispatch(r: Result<(), String>, name: &str) -> ExitCode {
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("pcbui {name}: {e}");
            ExitCode::from(2)
        }
    }
}
