//! Per-write RESULT TAGS + named checkpoint/restore — pcbr's trustworthy undo.
//!
//! The old count-based `undo` popped raw pre-mutation file snapshots: one agent
//! action emitted many, there was no way to address a *logical* state, and the
//! fill state oscillated across snapshots so a restore did not reproduce its
//! numbers. This module replaces that with addressable, named, deterministic
//! states (see `STATE_TAGGING_PLAN.md`).
//!
//! Model: every mutating command, on its IN-PLACE write, mints exactly ONE
//! result tag — a random `<adjective>-<noun>-<NN>` name — and snapshots the
//! EXACT board bytes *after* the write into `<board>.history/<tag>.kicad_pcb`,
//! with a sidecar `<tag>.json` = `{tag,op,args,parent,ts,metrics}`. A small
//! `<board>.history/tags.json` index tracks the ordered tag list, the HEAD
//! (current) tag, and the checkpoint aliases (pins). Because each tag is exact
//! bytes, `restore <tag>` is deterministic and reproduces its measured numbers.
//!
//! Read-only checks (`drc`/`conflicts`/`status`/`netcheck`) mint NO tag; they
//! [`annotate`] the HEAD tag's sidecar metrics and report the current tag.
//!
//! Names are random (no monotonic index to regress/reuse — the old bug), and the
//! two-digit suffix + a collision re-roll keep them unique.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Map, Value};

use crate::load::die;

/// Cap on *auto* (unpinned) tags. Beyond this the oldest unpinned, non-HEAD tag
/// is evicted on each mint. Checkpointed + last-K verified-clean tags survive.
const CAP: usize = 60;
/// Keep the last K *verified-clean* (conflicts == 0) tags from eviction, so the
/// state worth returning to is never silently dropped by the cap (§3.6).
const VERIFIED_KEEP: usize = 5;

/// Curated adjective wordlist (memorable, collision space = adj × noun × 100).
const ADJECTIVES: &[&str] = &[
    "amber", "azure", "brave", "brisk", "calm", "clever", "cosmic", "crisp",
    "dapper", "eager", "fancy", "fuzzy", "gentle", "giddy", "golden", "happy",
    "jolly", "keen", "lucky", "lunar", "mellow", "merry", "noble", "olive",
    "plucky", "quiet", "rapid", "rusty", "sage", "shiny", "snug", "solar",
    "spry", "stout", "sunny", "swift", "teal", "tidy", "vivid", "witty",
];
/// Curated noun wordlist.
const NOUNS: &[&str] = &[
    "anvil", "badger", "beacon", "cedar", "comet", "coral", "dahlia", "ember",
    "falcon", "ferret", "finch", "fjord", "gecko", "harbor", "heron", "ibex",
    "jasper", "kelp", "lark", "lemur", "lichen", "maple", "marten", "meadow",
    "newt", "onyx", "otter", "pebble", "quartz", "raven", "robin", "sable",
    "spruce", "tamarin", "thrush", "tulip", "vireo", "walrus", "willow", "zephyr",
];

/// A minted (or landed-on) tag and the tag it descended from. `parent` is the
/// HEAD that preceded a write, or the restored tag's own parent for restore/undo.
#[derive(Debug, Clone)]
pub struct Minted {
    pub tag: String,
    pub parent: Option<String>,
}

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

/// `<board>.history/` — where the tag snapshots + sidecars + index live.
fn history_dir(board_path: &str) -> PathBuf {
    PathBuf::from(format!("{board_path}.history"))
}
fn index_path(dir: &Path) -> PathBuf {
    dir.join("tags.json")
}
fn snap_path(dir: &Path, tag: &str) -> PathBuf {
    dir.join(format!("{tag}.kicad_pcb"))
}
fn sidecar_path(dir: &Path, tag: &str) -> PathBuf {
    dir.join(format!("{tag}.json"))
}

// ---------------------------------------------------------------------------
// Index
// ---------------------------------------------------------------------------

/// The `tags.json` index: the ordered tag list (oldest → newest), the current
/// HEAD, and the checkpoint aliases (`alias → tag`, the pins).
struct Index {
    head: Option<String>,
    order: Vec<String>,
    checkpoints: Map<String, Value>,
}

impl Index {
    fn empty() -> Index {
        Index { head: None, order: Vec::new(), checkpoints: Map::new() }
    }
    /// Is `tag` pinned (never evicted)? = a checkpoint target OR among the last
    /// `VERIFIED_KEEP` verified-clean (conflicts == 0) tags. [§3.6]
    fn pinned(&self, dir: &Path, tag: &str) -> bool {
        if self.checkpoints.values().any(|v| v.as_str() == Some(tag)) {
            return true;
        }
        self.verified_clean(dir).contains(&tag.to_string())
    }
    /// The last `VERIFIED_KEEP` tags (newest-first scan) whose sidecar recorded
    /// `metrics.conflicts == 0`.
    fn verified_clean(&self, dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        for tag in self.order.iter().rev() {
            if read_sidecar(dir, tag)
                .and_then(|s| s["metrics"]["conflicts"].as_i64())
                .map(|c| c == 0)
                .unwrap_or(false)
            {
                out.push(tag.clone());
                if out.len() >= VERIFIED_KEEP {
                    break;
                }
            }
        }
        out
    }
    /// The checkpoint alias pinning `tag`, if any.
    fn alias_of(&self, tag: &str) -> Option<String> {
        self.checkpoints
            .iter()
            .find(|(_, v)| v.as_str() == Some(tag))
            .map(|(k, _)| k.clone())
    }
}

fn load_index(dir: &Path) -> Index {
    let Ok(bytes) = std::fs::read(index_path(dir)) else {
        return Index::empty();
    };
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
        return Index::empty();
    };
    Index {
        head: v["head"].as_str().map(|s| s.to_string()),
        order: v["order"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default(),
        checkpoints: v["checkpoints"].as_object().cloned().unwrap_or_default(),
    }
}

fn save_index(dir: &Path, idx: &Index) {
    let doc = json!({
        "head": idx.head,
        "order": idx.order,
        "checkpoints": Value::Object(idx.checkpoints.clone()),
    });
    std::fs::write(index_path(dir), serde_json::to_string_pretty(&doc).unwrap())
        .unwrap_or_else(|e| die(&format!("write {}: {e}", index_path(dir).display())));
}

fn read_sidecar(dir: &Path, tag: &str) -> Option<Value> {
    let bytes = std::fs::read(sidecar_path(dir, tag)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The recorded parent of `tag` (from its sidecar), if any.
fn parent_of(dir: &Path, tag: &str) -> Option<String> {
    read_sidecar(dir, tag)?["parent"].as_str().map(String::from)
}

// ---------------------------------------------------------------------------
// Random names
// ---------------------------------------------------------------------------

/// A fresh SplitMix64 seed from the clock + pid + a monotonically-bumped counter,
/// so two mints in the same nanosecond still diverge. (Random NAMES are what
/// structurally fix the old index-reuse bug; a collision is re-rolled below.)
fn seed() -> u64 {
    static CTR: AtomicU64 = AtomicU64::new(0x243F6A8885A308D3);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let c = CTR.fetch_add(0x9E3779B97F4A7C15, Ordering::Relaxed);
    nanos ^ c ^ (std::process::id() as u64).rotate_left(32)
}

fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E3779B97F4A7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
    z ^ (z >> 31)
}

fn random_name(state: &mut u64) -> String {
    let a = ADJECTIVES[(splitmix(state) % ADJECTIVES.len() as u64) as usize];
    let n = NOUNS[(splitmix(state) % NOUNS.len() as u64) as usize];
    let nn = splitmix(state) % 100;
    format!("{a}-{n}-{nn:02}")
}

/// A name not already used by a tag or a checkpoint alias. Re-rolls on collision
/// (the suffix + curated lists make this rare); after many tries it falls back to
/// a uniquified form so a mint never blocks.
fn unique_name(dir: &Path, idx: &Index) -> String {
    let mut state = seed();
    for _ in 0..1000 {
        let name = random_name(&mut state);
        let taken = idx.order.iter().any(|t| t == &name)
            || idx.checkpoints.contains_key(&name)
            || snap_path(dir, &name).exists();
        if !taken {
            return name;
        }
    }
    format!("tag-{:016x}", splitmix(&mut state))
}

// ---------------------------------------------------------------------------
// Timestamps
// ---------------------------------------------------------------------------

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `1719700000` → `"2026-06-29 21:06:40Z"` (UTC). Hinnant's civil-from-days, so
/// no chrono dependency is pulled in for a one-line history timestamp.
fn fmt_ts(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let (h, m, s) = (tod / 3600, (tod % 3600) / 60, tod % 60);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02} {h:02}:{m:02}:{s:02}Z")
}

// ---------------------------------------------------------------------------
// Mint + baseline
// ---------------------------------------------------------------------------

/// Snapshot the current `board_path` bytes as a NEW tag (parent = `parent`),
/// writing its sidecar. Returns the tag name. Does not touch the index.
fn write_tag(dir: &Path, board_path: &str, op: &str, args: &str, parent: &Option<String>, idx: &Index) -> String {
    let tag = unique_name(dir, idx);
    std::fs::copy(board_path, snap_path(dir, &tag)).unwrap_or_else(|e| {
        die(&format!("snapshot {board_path} -> {}: {e}", snap_path(dir, &tag).display()))
    });
    let sidecar = json!({
        "tag": tag,
        "op": op,
        "args": args,
        "parent": parent,
        "ts": now_unix(),
        "metrics": {},
    });
    std::fs::write(sidecar_path(dir, &tag), serde_json::to_string_pretty(&sidecar).unwrap())
        .unwrap_or_else(|e| die(&format!("write {}: {e}", sidecar_path(dir, &tag).display())));
    tag
}

/// Seed a BASELINE tag for the pre-first-write state, so `undo`/`restore` can
/// reach the board as it was before pcbr first touched it. No-op once any tag
/// exists, or if the board file is not yet on disk. Call BEFORE the write.
pub fn seed_baseline(board_path: &str) {
    if !Path::new(board_path).exists() {
        return;
    }
    let dir = history_dir(board_path);
    let mut idx = load_index(&dir);
    if !idx.order.is_empty() {
        return;
    }
    std::fs::create_dir_all(&dir)
        .unwrap_or_else(|e| die(&format!("create {}: {e}", dir.display())));
    let tag = write_tag(&dir, board_path, "baseline", "", &None, &idx);
    idx.order.push(tag.clone());
    idx.head = Some(tag);
    save_index(&dir, &idx);
}

/// Mint the result tag for an in-place write: snapshot the EXACT current bytes,
/// write the sidecar, advance HEAD, and evict the oldest unpinned tag past the
/// cap. Call AFTER the board write. Returns the new tag + its parent (the prior
/// HEAD). The board file MUST already hold the post-write bytes.
pub fn mint(board_path: &str, op: &str, args: &str) -> Minted {
    let dir = history_dir(board_path);
    std::fs::create_dir_all(&dir)
        .unwrap_or_else(|e| die(&format!("create {}: {e}", dir.display())));
    let mut idx = load_index(&dir);
    let parent = idx.head.clone();
    let tag = write_tag(&dir, board_path, op, args, &parent, &idx);
    idx.order.push(tag.clone());
    idx.head = Some(tag.clone());
    evict(&dir, &mut idx);
    save_index(&dir, &idx);
    Minted { tag, parent }
}

/// Evict the oldest unpinned, non-HEAD tags while the list exceeds [`CAP`].
/// Pinned (checkpointed + last-K verified-clean) and HEAD always survive (§3.6).
fn evict(dir: &Path, idx: &mut Index) {
    while idx.order.len() > CAP {
        let victim = idx.order.iter().find(|t| {
            Some(t.as_str()) != idx.head.as_deref() && !idx.pinned(dir, t)
        }).cloned();
        let Some(victim) = victim else { break };
        remove_tag_files(dir, &victim);
        idx.order.retain(|t| t != &victim);
    }
}

fn remove_tag_files(dir: &Path, tag: &str) {
    let _ = std::fs::remove_file(snap_path(dir, tag));
    let _ = std::fs::remove_file(sidecar_path(dir, tag));
}

// ---------------------------------------------------------------------------
// Output helpers (write commands)
// ---------------------------------------------------------------------------

/// Inject `tag`/`parent` into a write command's `--json` doc.
pub fn put(doc: &mut Value, m: &Minted) {
    doc["tag"] = json!(m.tag);
    doc["parent"] = json!(m.parent);
}

/// The human one-liner appended after a write command's success message.
pub fn line(m: &Minted) -> String {
    format!("tagged: {}", m.tag)
}

// ---------------------------------------------------------------------------
// Checks — annotate HEAD's metrics
// ---------------------------------------------------------------------------

/// Merge measured `metrics` into the HEAD tag's sidecar (read-only checks add
/// quality metadata to the CURRENT state without minting a new tag). Returns the
/// current HEAD tag, if a tag world exists.
pub fn annotate(board_path: &str, metrics: Value) -> Option<String> {
    let dir = history_dir(board_path);
    let idx = load_index(&dir);
    let head = idx.head.clone()?;
    let mut sc = read_sidecar(&dir, &head)?;
    let merged = sc["metrics"].as_object().cloned().unwrap_or_default();
    let mut merged = merged;
    if let Some(obj) = metrics.as_object() {
        for (k, v) in obj {
            merged.insert(k.clone(), v.clone());
        }
    }
    sc["metrics"] = Value::Object(merged);
    let _ = std::fs::write(sidecar_path(&dir, &head), serde_json::to_string_pretty(&sc).unwrap());
    Some(head)
}

// ---------------------------------------------------------------------------
// restore / undo
// ---------------------------------------------------------------------------

/// Resolve a `restore`/`undo` target: a checkpoint alias first, else a tag name.
fn resolve(idx: &Index, spec: &str) -> Option<String> {
    if let Some(t) = idx.checkpoints.get(spec).and_then(|v| v.as_str()) {
        return Some(t.to_string());
    }
    idx.order.iter().find(|t| t.as_str() == spec).cloned()
}

/// Restore the EXACT bytes of `tag` (or a checkpoint alias) and move HEAD there.
/// Deterministic — no re-fill needed. New writes continue from `tag` (parent =
/// `tag`). Returns the landed tag + its own parent.
pub fn restore(board_path: &str, spec: &str) -> Minted {
    let dir = history_dir(board_path);
    let mut idx = load_index(&dir);
    let Some(tag) = resolve(&idx, spec) else {
        die(&format!(
            "restore: unknown tag or checkpoint '{spec}' (see `pcbr tags`)"
        ));
    };
    let snap = snap_path(&dir, &tag);
    if !snap.exists() {
        die(&format!(
            "restore: tag '{tag}' has no snapshot on disk (it may have been evicted/pruned)"
        ));
    }
    std::fs::copy(&snap, board_path)
        .unwrap_or_else(|e| die(&format!("restore {} -> {board_path}: {e}", snap.display())));
    idx.head = Some(tag.clone());
    save_index(&dir, &idx);
    let parent = parent_of(&dir, &tag);
    Minted { tag, parent }
}

/// `undo` = restore the parent of the current HEAD, walking back `count` steps
/// along the parent chain (multi-undo). Stops at the oldest reachable tag (an
/// evicted ancestor is a boundary). Returns the landed tag, or `None` if there
/// was nothing to undo (HEAD has no reachable parent).
pub fn undo(board_path: &str, count: usize) -> Option<Minted> {
    let dir = history_dir(board_path);
    let mut idx = load_index(&dir);
    let mut cur = idx.head.clone()?;
    let mut steps = 0usize;
    for _ in 0..count.max(1) {
        let Some(parent) = parent_of(&dir, &cur) else { break };
        if !idx.order.iter().any(|t| t == &parent) || !snap_path(&dir, &parent).exists() {
            break;
        }
        cur = parent;
        steps += 1;
    }
    if steps == 0 {
        return None;
    }
    let snap = snap_path(&dir, &cur);
    std::fs::copy(&snap, board_path)
        .unwrap_or_else(|e| die(&format!("restore {} -> {board_path}: {e}", snap.display())));
    idx.head = Some(cur.clone());
    save_index(&dir, &idx);
    let parent = parent_of(&dir, &cur);
    Some(Minted { tag: cur, parent })
}

// ---------------------------------------------------------------------------
// checkpoint
// ---------------------------------------------------------------------------

/// Pin the current HEAD under the human alias `name` (a named milestone like the
/// old `_allsignals.bak`). `restore <name>` then resolves to it, and it is never
/// evicted by the cap. Returns the pinned tag.
pub fn checkpoint(board_path: &str, name: &str) -> Minted {
    let dir = history_dir(board_path);
    let mut idx = load_index(&dir);
    let Some(head) = idx.head.clone() else {
        die("checkpoint: no current tag to pin (make a write first)");
    };
    idx.checkpoints.insert(name.to_string(), json!(head));
    save_index(&dir, &idx);
    let parent = parent_of(&dir, &head);
    Minted { tag: head, parent }
}

// ---------------------------------------------------------------------------
// history / tags
// ---------------------------------------------------------------------------

/// One row of the history listing.
fn row(dir: &Path, idx: &Index, tag: &str) -> Value {
    let sc = read_sidecar(dir, tag).unwrap_or_else(|| json!({}));
    let metrics = &sc["metrics"];
    json!({
        "tag": tag,
        "op": sc["op"].as_str().unwrap_or(""),
        "args": sc["args"].as_str().unwrap_or(""),
        "parent": sc["parent"].clone(),
        "ts": sc["ts"].as_i64(),
        "head": idx.head.as_deref() == Some(tag),
        "pinned": idx.pinned(dir, tag),
        "checkpoint": idx.alias_of(tag),
        "routed": metrics["routed"].as_i64(),
        "connections": metrics["connections"].as_i64(),
        "conflicts": metrics["conflicts"].as_i64(),
        "drc_errors": metrics["drc_errors"].as_i64(),
        "drc_warnings": metrics["drc_warnings"].as_i64(),
    })
}

/// List the tag history newest-first (`pcbr tags` / `pcbr history`). With
/// `prune`, first GC every unpinned tag that is not HEAD nor a HEAD ancestor.
pub fn list(board_path: &str, as_json: bool, prune: bool) {
    let dir = history_dir(board_path);
    if prune {
        prune_unreachable(&dir);
    }
    let idx = load_index(&dir);
    let rows: Vec<Value> = idx.order.iter().rev().map(|t| row(&dir, &idx, t)).collect();

    if as_json {
        let doc = json!({ "head": idx.head, "count": rows.len(), "tags": rows });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
        return;
    }
    if rows.is_empty() {
        println!("history: no tags yet (no writes recorded for {board_path})");
        return;
    }
    println!("history ({} tag(s), newest first):", rows.len());
    for r in &rows {
        let tag = r["tag"].as_str().unwrap_or("?");
        let head = if r["head"].as_bool().unwrap_or(false) { "* " } else { "  " };
        let op = r["op"].as_str().unwrap_or("");
        let parent = r["parent"].as_str().unwrap_or("-");
        let routed = fmt_opt_pair(r["routed"].as_i64(), r["connections"].as_i64());
        let conflicts = r["conflicts"].as_i64().map(|c| c.to_string()).unwrap_or_else(|| "-".into());
        let drc = match (r["drc_errors"].as_i64(), r["drc_warnings"].as_i64()) {
            (Some(e), Some(w)) => format!("{e}e/{w}w"),
            (Some(e), None) => format!("{e}e"),
            _ => "-".into(),
        };
        let pin = match r["checkpoint"].as_str() {
            Some(a) => format!(" [checkpoint:{a}]"),
            None if r["pinned"].as_bool().unwrap_or(false) => " [pinned]".to_string(),
            None => String::new(),
        };
        let ts = r["ts"].as_i64().map(fmt_ts).unwrap_or_default();
        println!(
            "{head}{tag:<22} {op:<10} parent={parent:<22} routed {routed}  conflicts {conflicts}  drc {drc}{pin}  {ts}"
        );
    }
}

fn fmt_opt_pair(a: Option<i64>, b: Option<i64>) -> String {
    match (a, b) {
        (Some(a), Some(b)) => format!("{a}/{b}"),
        (Some(a), None) => format!("{a}/?"),
        _ => "-".into(),
    }
}

/// GC: delete every unpinned tag that is neither HEAD nor a HEAD ancestor.
fn prune_unreachable(dir: &Path) {
    let mut idx = load_index(dir);
    let mut keep: std::collections::HashSet<String> = std::collections::HashSet::new();
    // HEAD + its ancestor chain.
    let mut cur = idx.head.clone();
    while let Some(t) = cur {
        if !keep.insert(t.clone()) {
            break;
        }
        cur = parent_of(dir, &t);
    }
    // Pinned (checkpoint targets + last-K verified-clean).
    for t in idx.order.clone() {
        if idx.pinned(dir, &t) {
            keep.insert(t);
        }
    }
    let removed: Vec<String> = idx.order.iter().filter(|t| !keep.contains(*t)).cloned().collect();
    for t in &removed {
        remove_tag_files(dir, t);
    }
    idx.order.retain(|t| keep.contains(t));
    save_index(dir, &idx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_structured_and_unique() {
        let dir = Path::new("/tmp/pcbr-statetag-nonexistent");
        let idx = Index::empty();
        let mut seen = std::collections::HashSet::new();
        for _ in 0..500 {
            let n = unique_name(dir, &idx);
            let parts: Vec<&str> = n.split('-').collect();
            assert_eq!(parts.len(), 3, "name {n} must be adj-noun-NN");
            assert!(ADJECTIVES.contains(&parts[0]), "adj {} in list", parts[0]);
            assert!(NOUNS.contains(&parts[1]), "noun {} in list", parts[1]);
            assert_eq!(parts[2].len(), 2, "two-digit suffix in {n}");
            assert!(parts[2].parse::<u8>().is_ok(), "numeric suffix in {n}");
            seen.insert(n);
        }
        // The space is large (40×40×100); 500 draws should not all collide.
        assert!(seen.len() > 1, "names must vary");
    }

    #[test]
    fn ts_formats_a_known_epoch() {
        // 2021-01-01 00:00:00 UTC
        assert_eq!(fmt_ts(1_609_459_200), "2021-01-01 00:00:00Z");
    }
}
