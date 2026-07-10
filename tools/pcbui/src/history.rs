//! Minimal pcbr-compatible `.history` state tags (docs/gui-plan.md §4:
//! "mints a pcbr-compatible state tag (shared `.history/`)").
//!
//! pcbr's `state_tag` module is inline in the pcbr binary (coupled to
//! `crate::load::die`), so it cannot be imported; this replicates its on-disk
//! FORMAT (not its code) so mixed pcbr/pcbui sessions interoperate:
//! `<board>.history/{tags.json, <tag>.kicad_pcb, <tag>.json}`, tag names
//! `adjective-noun-NN`. `undo` walks the parent chain; `redo` walks the
//! newest-first order list.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};

const ADJECTIVES: &[&str] = &[
    "swift", "brave", "calm", "keen", "bold", "wise", "bright", "quick", "sly", "warm",
];
const NOUNS: &[&str] =
    &["otter", "falcon", "maple", "river", "ember", "willow", "raven", "cedar", "lark", "fox"];

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E3779B97F4A7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
    z ^ (z >> 31)
}

fn seed() -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let c = COUNTER.fetch_add(1, Ordering::Relaxed);
    nanos ^ (c.wrapping_mul(0x2545F4914F6CDD1D)) ^ (std::process::id() as u64)
}

fn random_name() -> String {
    let r = splitmix(seed());
    let a = ADJECTIVES[(r % ADJECTIVES.len() as u64) as usize];
    let n = NOUNS[((r >> 8) % NOUNS.len() as u64) as usize];
    let nn = (r >> 16) % 100;
    format!("{a}-{n}-{nn:02}")
}

fn history_dir(board: &str) -> PathBuf {
    PathBuf::from(format!("{board}.history"))
}

fn load_index(board: &str) -> Value {
    let p = history_dir(board).join("tags.json");
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({"head": Value::Null, "order": [], "checkpoints": {}}))
}

fn save_index(board: &str, idx: &Value) {
    let dir = history_dir(board);
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("tags.json"), serde_json::to_string_pretty(idx).unwrap_or_default());
}

/// Mint a tag for the current bytes of `board` (which must already be written),
/// advancing HEAD. Returns the new tag name.
pub fn mint(board: &str, op: &str, args: &str) -> Option<String> {
    let dir = history_dir(board);
    let _ = std::fs::create_dir_all(&dir);

    let mut idx = load_index(board);
    let parent = idx.get("head").cloned().unwrap_or(Value::Null);

    let mut tag;
    loop {
        tag = random_name();
        if !dir.join(format!("{tag}.kicad_pcb")).exists() {
            break;
        }
    }

    std::fs::copy(board, dir.join(format!("{tag}.kicad_pcb"))).ok()?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let sidecar = json!({"tag": tag, "op": op, "args": args, "parent": parent, "ts": ts, "metrics": {}});
    let _ = std::fs::write(
        dir.join(format!("{tag}.json")),
        serde_json::to_string_pretty(&sidecar).unwrap_or_default(),
    );

    idx["head"] = json!(tag);
    if let Some(order) = idx.get_mut("order").and_then(|v| v.as_array_mut()) {
        order.push(json!(tag));
    }
    save_index(board, &idx);
    Some(tag)
}

/// The current HEAD tag from `<board>.history/tags.json`, if any. Reuses the
/// shared index reader (do NOT fork pcbr's format) so `pcbui serve` reports the
/// same state tag pcbr/`pcbui act --tag` mint.
pub fn current_tag(board: &str) -> Option<String> {
    load_index(board)
        .get("head")
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

/// The most recent `n` tags (newest first) with their op + timestamp + metrics
/// summary, read from `<board>.history/`. Used by `pcbui serve` to populate the
/// read-only history panel. Missing sidecars degrade gracefully (op/ts blank).
pub fn recent_tags(board: &str, n: usize) -> Vec<Value> {
    let idx = load_index(board);
    let order: Vec<String> = idx
        .get("order")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let dir = history_dir(board);
    order
        .iter()
        .rev()
        .take(n)
        .map(|tag| {
            let sidecar: Value = std::fs::read_to_string(dir.join(format!("{tag}.json")))
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_else(|| json!({}));
            json!({
                "tag": tag,
                "op": sidecar.get("op").and_then(|v| v.as_str()).unwrap_or(""),
                "args": sidecar.get("args").and_then(|v| v.as_str()).unwrap_or(""),
                "ts": sidecar.get("ts").and_then(serde_json::Value::as_u64).unwrap_or(0),
                "metrics": sidecar.get("metrics").cloned().unwrap_or_else(|| json!({})),
            })
        })
        .collect()
}

fn parent_of(board: &str, tag: &str) -> Option<String> {
    let p = history_dir(board).join(format!("{tag}.json"));
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()?;
    doc.get("parent").and_then(|v| v.as_str()).map(|s| s.to_string())
}

fn restore(board: &str, tag: &str) -> bool {
    let snap = history_dir(board).join(format!("{tag}.kicad_pcb"));
    std::fs::copy(&snap, board).is_ok()
}

/// Walk history `count` steps (undo = toward parent, redo = toward newer in the
/// order list), restoring the target snapshot over the board file and moving
/// HEAD. Returns the new HEAD tag.
pub fn walk(board: &str, undo: bool, count: usize) -> Option<String> {
    let mut idx = load_index(board);
    let mut head = idx.get("head").and_then(|v| v.as_str()).map(|s| s.to_string())?;

    for _ in 0..count {
        if undo {
            let parent = parent_of(board, &head)?;
            if !restore(board, &parent) {
                return None;
            }
            head = parent;
        } else {
            let order: Vec<String> = idx
                .get("order")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
                .unwrap_or_default();
            let pos = order.iter().position(|t| *t == head)?;
            let next = order.get(pos + 1)?.clone();
            if !restore(board, &next) {
                return None;
            }
            head = next;
        }
    }

    idx["head"] = json!(head);
    save_index(board, &idx);
    Some(head)
}
