//! `pcbui act / undo / redo / actions` — the headless action surface
//! (docs/gui-plan.md §4). Drives `kicad-pcb-tools` through the real
//! `kicad_tool::ToolManager`: load board, apply KIID selection, `RunAction`
//! using KiCad's own action names, save; optional in-session undo round-trip.
//!
//! Board serialization is `save_board_to_string_preserving_version` — the
//! canonical disk form written back at the format version the input was
//! PARSED at (raised to 20241229 when older), so the installed KiCad 9.0.2
//! can always re-open what a mutating command writes. The action-parity
//! oracle compares BOTH the recorded ground truth and our output after
//! routing them through this same serializer + UUID-normalization, so
//! systematic header/format differences cancel.

use kicad_core::kiid::Kiid;
use kicad_pcb_tools::EditorSession;

fn die(msg: &str) -> ! {
    eprintln!("pcbui act: {msg}");
    std::process::exit(2);
}

fn load_session(path: &str) -> EditorSession {
    let data = std::fs::read(path).unwrap_or_else(|e| die(&format!("read {path}: {e}")));
    let board = kicad_pcb::load_board_bytes(&data, path).unwrap_or_else(|e| die(&format!("parse {path}: {e}")));
    EditorSession::new(board)
}

fn save_board(session: &EditorSession, path: &str) {
    let text = session
        .with_board(kicad_pcb::pcb_io_kicad_sexpr::save_board_to_string_preserving_version);
    std::fs::write(path, text).unwrap_or_else(|e| die(&format!("write {path}: {e}")));
}

/// Parse the Default netclass track width (mm→IU) from a `.kicad_pro`.
fn project_default_track_width(pro_path: &str) -> Option<i32> {
    let text = std::fs::read_to_string(pro_path).ok()?;
    let doc: serde_json::Value = serde_json::from_str(&text).ok()?;
    let classes = doc.pointer("/net_settings/classes")?.as_array()?;
    for c in classes {
        if c.get("name").and_then(|v| v.as_str()) == Some("Default") {
            if let Some(w) = c.get("track_width").and_then(|v| v.as_f64()) {
                return Some((w * 1_000_000.0).round() as i32);
            }
        }
    }
    None
}

struct ActArgs {
    board: String,
    actions: Vec<String>,
    items: Vec<Kiid>,
    project: Option<String>,
    out: Option<String>,
    undo_out: Option<String>,
    undo_count: Option<usize>,
    at: Option<(f64, f64)>,
    param: Option<String>,
    tag: bool,
    quiet: bool,
}

fn parse_act_args(args: &[String]) -> ActArgs {
    let mut positional: Vec<String> = Vec::new();
    let mut items: Vec<Kiid> = Vec::new();
    let mut project = None;
    let mut out = None;
    let mut undo_out = None;
    let mut undo_count = None;
    let mut at = None;
    let mut param: Option<String> = None;
    let mut tag = false;
    let mut quiet = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--items" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    items = v.split(',').filter(|s| !s.is_empty()).map(Kiid::from_string).collect();
                }
            }
            "--project" => {
                i += 1;
                project = args.get(i).cloned();
            }
            "--out" => {
                i += 1;
                out = args.get(i).cloned();
            }
            "--undo-out" => {
                i += 1;
                undo_out = args.get(i).cloned();
            }
            "--undo-count" => {
                i += 1;
                undo_count = args.get(i).and_then(|v| v.parse().ok());
            }
            "--at" => {
                i += 1;
                at = args.get(i).and_then(|v| {
                    let mut it = v.split(',');
                    let x: f64 = it.next()?.trim().parse().ok()?;
                    let y: f64 = it.next()?.trim().parse().ok()?;
                    Some((x, y))
                });
            }
            "--param" => {
                i += 1;
                param = args.get(i).cloned();
            }
            "--tag" => tag = true,
            "--quiet" => quiet = true,
            other => positional.push(other.to_string()),
        }
        i += 1;
    }

    if positional.len() < 2 {
        die("usage: pcbui act <board> <action[,action...]> [--items K,..] [--project P] [--out O] [--undo-out U] [--undo-count N]");
    }
    let board = positional[0].clone();
    let actions: Vec<String> = positional[1].split(',').map(|s| s.to_string()).collect();
    ActArgs { board, actions, items, project, out, undo_out, undo_count, at, param, tag, quiet }
}

pub fn cmd_act(args: &[String]) -> Result<(), String> {
    let a = parse_act_args(args);
    let mut session = load_session(&a.board);

    if let Some(pro) = &a.project {
        session.set_current_track_width(project_default_track_width(pro));
        session.set_project_json(
            std::fs::read_to_string(pro)
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok()),
        );
    }

    if let Some((x, y)) = a.at {
        // World cursor position in mm (the manager records it into events;
        // point-consuming interactive tools are M5 ScriptedEvents scope).
        session.set_cursor_mm(x, y);
    }
    if let Some(p) = &a.param {
        session.set_param(p.clone());
    }

    session.set_selection(a.items.clone());

    let mut n_ok = 0usize;
    let mut results: Vec<(String, bool, bool)> = Vec::new();
    for act in &a.actions {
        // Re-apply selection before each action (KiCad keeps the selection
        // across an action; our ops read it fresh each time).
        session.set_selection(a.items.clone());
        let outcome = session.run_action(act);
        if outcome.found {
            n_ok += 1;
        }
        results.push((act.clone(), outcome.found, outcome.mutated));
    }

    // Save the post-action board: --out redirects, otherwise in place (a
    // mutating command that exits 0 must have persisted its mutation —
    // same convention as pcbr).
    let mutated_any = results.iter().any(|(_, _, m)| *m);
    let saved_path = a.out.clone().unwrap_or_else(|| a.board.clone());
    if mutated_any || a.out.is_some() {
        save_board(&session, &saved_path);
        if a.tag {
            crate::history::mint(&saved_path, &a.actions.join(","), &format!("items={}", a.items.len()));
        }
    }

    if let Some(undo_out) = &a.undo_out {
        let count = a.undo_count.unwrap_or(n_ok.max(1));
        for _ in 0..count {
            session.undo();
        }
        save_board(&session, undo_out);
    }

    if !a.quiet {
        let summary: Vec<serde_json::Value> = results
            .iter()
            .map(|(name, found, mutated)| {
                serde_json::json!({"action": name, "found": found, "mutated": mutated})
            })
            .collect();
        println!("{}", serde_json::json!({"results": summary}));
    }
    Ok(())
}

pub fn cmd_undo(args: &[String]) -> Result<(), String> {
    history_walk(args, true)
}

pub fn cmd_redo(args: &[String]) -> Result<(), String> {
    history_walk(args, false)
}

/// Standalone `undo`/`redo` over the pcbr-compatible `.history` snapshots
/// (the in-session commit stack does not persist across processes; tags do).
fn history_walk(args: &[String], undo: bool) -> Result<(), String> {
    let board = args.first().ok_or_else(|| "usage: pcbui undo|redo <board>".to_string())?;
    let count: usize = args
        .iter()
        .position(|a| a == "--count")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    match crate::history::walk(board, undo, count) {
        Some(tag) => {
            println!("{}", serde_json::json!({"head": tag}));
            Ok(())
        }
        None => Err(format!("no {} history for {board}", if undo { "undo" } else { "redo" })),
    }
}

/// `pcbui actions [--json]` — the live registry dump with implementation status.
pub fn cmd_actions(args: &[String]) -> Result<(), String> {
    let json = args.iter().any(|a| a == "--json");
    let declared = kicad_pcb_tools::actions::DECLARED;
    if json {
        let rows: Vec<serde_json::Value> = declared
            .iter()
            .map(|(name, friendly, hotkey)| {
                serde_json::json!({
                    "name": name,
                    "friendly": friendly,
                    "hotkey": hotkey,
                    "status": "implemented",
                    "tool": name.rsplit_once('.').map(|x| x.0).unwrap_or(""),
                })
            })
            .collect();
        println!("{}", serde_json::json!({"count": declared.len(), "actions": rows}));
    } else {
        println!("{} implemented actions:", declared.len());
        for (name, friendly, _hotkey) in declared {
            println!("  {name:52}  {friendly}");
        }
    }
    Ok(())
}
