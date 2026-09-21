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

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::load::die;

// ---------------------------------------------------------------------------
// Write safety (R3-23): staleness detection + an advisory write lock
// ---------------------------------------------------------------------------
//
// THE BUG. A still-running `autoroute` wrote the board it had loaded minutes
// earlier over 16 `route-net` results committed in the meantime. Nothing
// noticed, and `mint` recorded the CURRENT HEAD as the new tag's parent, so the
// history claimed the clobbering bytes derived from a state they never saw.
//
// THE DESIGN has two parts.
//
// 1. STALENESS DETECTION (the part that fixes the bug). `load::load` records the
//    exact bytes it read (`note_loaded`) together with the HEAD tag at that
//    moment. Just before the board is written (`guard_write`, called from the
//    single write funnel `route::write_board`), the file on disk is compared
//    byte-for-byte with what this process last loaded or wrote. If ANYTHING
//    changed it underneath us, the write is REFUSED (exit 2, nothing written, no
//    tag) with the command, the tag we loaded from, the HEAD now, the writes we
//    would have discarded, and how to recover. This needs no long-held lock, so
//    a 10-minute `autoroute` never blocks anyone: it simply learns, at the end,
//    that its result is stale.
//
// 2. SERIALISATION. An advisory `flock` on the sidecar `<board>.pcbr-lock`
//    (std's `File::try_lock`, stable since Rust 1.89 — no new crate and no
//    `unsafe`) is taken at the FIRST write/restore/undo/checkpoint and held until
//    the process exits (the OS drops it with the fd). So the check-and-write
//    step, the snapshot and the index update of one writer can never interleave
//    with another writer's. The window is only the tail of a mutating command
//    (write + tag + print), never its compute phase, so a waiting writer waits
//    milliseconds. Read-only commands never call any of this and never block.
//
// Lineage. Because the write is refused unless the disk still holds the bytes
// the command derived from, `mint`'s parent is the tag those bytes came from.
// If those bytes do not match the parent tag's snapshot (the board was edited
// outside pcbr since that tag), `mint` first records an `external-edit` tag
// holding them, so the chain says what actually happened.

/// What this process believes about one board file.
struct BoardRecord {
    /// The bytes the in-memory board was derived from (the load, or our own
    /// last write) — what a minted tag actually descends from.
    base: Vec<u8>,
    /// The bytes we expect on disk right now (== `base`, except between our
    /// own write and its `mint`).
    disk: Vec<u8>,
    /// The HEAD tag when `base` was read (or the tag we minted for it).
    head: Option<String>,
}

fn records() -> &'static Mutex<HashMap<PathBuf, BoardRecord>> {
    static R: OnceLock<Mutex<HashMap<PathBuf, BoardRecord>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The advisory locks this process holds, by board key (released at exit).
fn held_locks() -> &'static Mutex<HashMap<PathBuf, File>> {
    static L: OnceLock<Mutex<HashMap<PathBuf, File>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The running subcommand's name, for the stale-write / lock messages.
static COMMAND: OnceLock<String> = OnceLock::new();

/// Record the subcommand name (called once from `main`).
pub fn set_command(cmd: &str) {
    let _ = COMMAND.set(cmd.to_string());
}

fn command_name() -> &'static str {
    COMMAND.get().map(String::as_str).unwrap_or("pcbr")
}

/// One key per board FILE, however the path was spelled.
fn board_key(board_path: &str) -> PathBuf {
    std::fs::canonicalize(board_path).unwrap_or_else(|_| {
        let p = PathBuf::from(board_path);
        if p.is_absolute() {
            p
        } else {
            std::env::current_dir().map(|d| d.join(&p)).unwrap_or(p)
        }
    })
}

/// The sidecar lock file for a board.
fn lock_path(board_path: &str) -> PathBuf {
    PathBuf::from(format!("{board_path}.pcbr-lock"))
}

/// Called by `load::load` with the exact bytes it parsed. The FIRST load of a
/// file in this process is kept: if the file changes between two loads, the
/// process may hold state derived from the older one, so a later write must be
/// refused rather than trusted. Our own writes move the record forward.
pub fn note_loaded(board_path: &str, bytes: &[u8]) {
    let key = board_key(board_path);
    let head = load_index(&history_dir(board_path)).head;
    let mut recs = records().lock().unwrap_or_else(|e| e.into_inner());
    recs.entry(key).or_insert_with(|| BoardRecord {
        base: bytes.to_vec(),
        disk: bytes.to_vec(),
        head,
    });
}

/// TEST HOOK (used only by `tests/section_25_write_safety.rs`): when the named
/// env var holds a path `P`, create `P.waiting` and block until `P` exists (at
/// most 120 s). This parks a real `pcbr` process at an exact point so a test
/// can reproduce a race deterministically. Unset in normal use: a no-op.
fn test_barrier(var: &str) {
    let Ok(p) = std::env::var(var) else { return };
    if p.is_empty() {
        return;
    }
    let _ = std::fs::write(format!("{p}.waiting"), std::process::id().to_string());
    let deadline = Instant::now() + Duration::from_secs(120);
    while !Path::new(&p).exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// How long a writer waits for another writer's lock before giving up.
/// `PCBR_LOCK_TIMEOUT_SECS` overrides (default 120 s — a lock is only ever held
/// for the tail of a mutating command, so a long wait means a wedged process).
fn lock_timeout() -> Duration {
    let secs = std::env::var("PCBR_LOCK_TIMEOUT_SECS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(120);
    Duration::from_secs(secs)
}

/// Take the advisory write lock for `board_path` (no-op if this process already
/// holds it). Blocks, polling, while another pcbr process holds it — printing
/// who holds it once — and gives up with an actionable error after
/// [`lock_timeout`]. The lock is held until this process exits.
pub fn acquire_write_lock(board_path: &str) {
    let key = board_key(board_path);
    if held_locks().lock().unwrap_or_else(|e| e.into_inner()).contains_key(&key) {
        return;
    }
    // The start of this process's write tail (compute is done, nothing locked).
    test_barrier("PCBR_TEST_BARRIER_BEFORE_WRITE");
    let mut held = held_locks().lock().unwrap_or_else(|e| e.into_inner());
    let lp = lock_path(board_path);
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lp)
        .unwrap_or_else(|e| die(&format!("open write lock {}: {e}", lp.display())));
    let deadline = Instant::now() + lock_timeout();
    let mut announced = false;
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) => {
                let holder = std::fs::read_to_string(&lp).unwrap_or_default();
                let holder = holder.trim();
                if Instant::now() >= deadline {
                    die(&format!(
                        "{}: could not get the write lock on {board_path}: another pcbr process is \
                         writing it ({}). Nothing was written. Wait for it to finish (or kill it if \
                         it is wedged), then re-run this command.",
                        command_name(),
                        if holder.is_empty() { "holder unknown" } else { holder }
                    ));
                }
                if !announced {
                    eprintln!(
                        "pcbr: {}: waiting for the write lock on {board_path} (held by {})",
                        command_name(),
                        if holder.is_empty() { "another pcbr process" } else { holder }
                    );
                    announced = true;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(std::fs::TryLockError::Error(e)) => {
                die(&format!("lock {}: {e}", lp.display()))
            }
        }
    }
    // Say who holds it, for a waiter's message. Best-effort.
    use std::io::{Seek, Write};
    let _ = file.set_len(0);
    let _ = file.seek(std::io::SeekFrom::Start(0));
    let _ = write!(file, "pid {} `pcbr {}` since {}", std::process::id(), command_name(), fmt_ts(now_unix()));
    let _ = file.flush();
    held.insert(key, file);
}

/// The write guard, called for EVERY board write (from the single funnel
/// `route::write_board`, via `vias::refuse_degenerate_vias`) with the text about
/// to be written. Takes the write lock, then REFUSES the write (exit 2, nothing
/// written) if the file on disk is no longer what this process loaded or last
/// wrote. A path this process never loaded (a fresh `--out`, `init`) is only
/// locked.
pub fn guard_write(board_path: &str, new_text: &str) {
    acquire_write_lock(board_path);
    let key = board_key(board_path);
    {
        let mut recs = records().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rec) = recs.get_mut(&key) {
            let now = std::fs::read(board_path).ok();
            if now.as_deref() != Some(rec.disk.as_slice()) {
                let loaded_head = rec.head.clone();
                drop(recs);
                die(&stale_message(board_path, loaded_head.as_deref(), now.is_none()));
            }
            rec.disk = new_text.as_bytes().to_vec();
        }
    }
    test_barrier("PCBR_TEST_BARRIER_HOLDING_LOCK");
}

/// The refusal text for a stale write: which command, the tag it loaded from,
/// what HEAD is now, the writes it would have discarded, and how to recover.
fn stale_message(board_path: &str, loaded_head: Option<&str>, vanished: bool) -> String {
    let dir = history_dir(board_path);
    let idx = load_index(&dir);
    let cmd = command_name();
    if vanished {
        return format!(
            "{cmd}: STALE WRITE REFUSED — {board_path} was deleted or became unreadable while this \
             command ran. Nothing was written."
        );
    }
    let from = loaded_head.unwrap_or("(untagged)");
    let now = idx.head.as_deref().unwrap_or("(untagged)");
    // The tags minted since the one we loaded from (index order is mint order).
    let since: Vec<String> = match loaded_head.and_then(|h| idx.order.iter().position(|t| t == h)) {
        Some(i) => idx.order[i + 1..]
            .iter()
            .map(|t| {
                let op = read_sidecar(&dir, t)
                    .and_then(|s| s["op"].as_str().map(String::from))
                    .unwrap_or_default();
                format!("{t} ({op})")
            })
            .collect(),
        None => Vec::new(),
    };
    let what = if since.is_empty() {
        if loaded_head != idx.head.as_deref() {
            format!("HEAD moved from {from} to {now} (restore/undo)")
        } else {
            "the file was modified outside pcbr (HEAD is unchanged)".to_string()
        }
    } else {
        let shown: Vec<&str> = since.iter().take(12).map(String::as_str).collect();
        let more = if since.len() > shown.len() {
            format!(", … {} more", since.len() - shown.len())
        } else {
            String::new()
        };
        format!("{} write(s) landed since: {}{more}", since.len(), shown.join(", "))
    };
    format!(
        "{cmd}: STALE WRITE REFUSED — {board_path} changed on disk while this command was running. \
         It loaded the board at tag {from}; HEAD is now {now}; {what}. Writing would silently \
         discard those changes, so NOTHING was written and no tag was minted. The current board \
         ({now}) is intact. To recover: re-run `pcbr {cmd} …` on the current board; or, if you \
         wanted this command's result on the OLD state instead, `pcbr restore {from} --board \
         {board_path}` first and re-run it. Never run two mutating pcbr commands on one board at \
         the same time."
    )
}

/// Does the disk still hold exactly the bytes this process read, and is HEAD
/// still the tag it saw? `None` when this process never loaded the board.
fn still_as_loaded(board_path: &str) -> Option<bool> {
    let key = board_key(board_path);
    let recs = records().lock().unwrap_or_else(|e| e.into_inner());
    let rec = recs.get(&key)?;
    let now = std::fs::read(board_path).ok();
    let head_now = load_index(&history_dir(board_path)).head;
    Some(now.as_deref() == Some(rec.base.as_slice()) && head_now == rec.head)
}

/// Cap on *auto* (unpinned) tags. Beyond this the oldest unpinned, non-HEAD tag
/// is evicted on each mint. Checkpointed + last-K verified-clean tags survive.
const CAP: usize = 60;
/// Keep the last K *verified-clean* (conflicts == 0) tags from eviction, so the
/// state worth returning to is never silently dropped by the cap (§3.6).
const VERIFIED_KEEP: usize = 5;
/// R4-T4.7 — keep the OLDEST N tags too: the history ROOT.
///
/// The cap evicts the oldest unpinned tag, and the oldest tag is by construction
/// the bare-placement state — the one a placement-driven loop keeps coming back
/// to ("put the copper back the way it was before I started routing"). trailcam
/// lost exactly that one to the cap and `restore <tag>` answered "unknown tag or
/// checkpoint"; recovering it cost a side-quest (copy the board, delete the
/// zones, rip 41 nets) purely to reproduce an accurate `place.png`. Two is the
/// `seed_baseline` tag (the board as pcbr first found it) plus the first write
/// after it, which is the bare placement whenever placement came first.
const ROOT_KEEP: usize = 2;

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
    /// R4-T4.7 — the names of tags this history HAS held and no longer does
    /// (evicted by the cap, or pruned), oldest-first and bounded. Keeping the
    /// names costs a few bytes each and turns `restore`'s "unknown tag or
    /// checkpoint" — which reads as "you typed it wrong" — into the truth:
    /// the tag was real and the cap took it.
    evicted: Vec<String>,
}

/// How many evicted tag NAMES to remember (names only, no snapshots).
const EVICTED_MEMORY: usize = 500;

impl Index {
    fn empty() -> Index {
        Index { head: None, order: Vec::new(), checkpoints: Map::new(), evicted: Vec::new() }
    }
    /// Is `tag` pinned (never evicted)? = a checkpoint target OR among the last
    /// `VERIFIED_KEEP` verified-clean (conflicts == 0) tags. [§3.6]
    fn pinned(&self, dir: &Path, tag: &str) -> bool {
        if self.checkpoints.values().any(|v| v.as_str() == Some(tag)) {
            return true;
        }
        // R4-T4.7 — the history ROOT is pinned the same way a verified-clean tag
        // is: it is the state a placement loop returns to, and the cap was
        // guaranteed to eat it first.
        if self.order.iter().take(ROOT_KEEP).any(|t| t == tag) {
            return true;
        }
        self.verified_clean(dir).contains(&tag.to_string())
    }

    /// R4-T4.7 — why a tag is pinned, for `tags`/`history` and for the
    /// `restore` error. `None` when it is not.
    fn pin_reason(&self, dir: &Path, tag: &str) -> Option<&'static str> {
        if self.checkpoints.values().any(|v| v.as_str() == Some(tag)) {
            return Some("checkpoint");
        }
        if self.order.iter().take(ROOT_KEEP).any(|t| t == tag) {
            return Some("root");
        }
        if self.verified_clean(dir).contains(&tag.to_string()) {
            return Some("verified-clean");
        }
        None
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
        evicted: v["evicted"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default(),
    }
}

fn save_index(dir: &Path, idx: &Index) {
    let doc = json!({
        "head": idx.head,
        "order": idx.order,
        "checkpoints": Value::Object(idx.checkpoints.clone()),
        "evicted": idx.evicted,
    });
    write_atomic(&index_path(dir), serde_json::to_string_pretty(&doc).unwrap().as_bytes())
        .unwrap_or_else(|e| die(&format!("write {}: {e}", index_path(dir).display())));
}

/// Write `bytes` to `path` via a temp file + rename, so a concurrent READER
/// (a `status` annotating HEAD, a `history`) never sees a half-written index or
/// sidecar and mistakes it for "no tags".
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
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
    let bytes = std::fs::read(board_path)
        .unwrap_or_else(|e| die(&format!("snapshot {board_path}: read: {e}")));
    write_tag_bytes(dir, &bytes, op, args, parent, idx, Map::new())
}

/// Store `bytes` as a NEW tag with the given sidecar fields and `metrics`.
fn write_tag_bytes(
    dir: &Path,
    bytes: &[u8],
    op: &str,
    args: &str,
    parent: &Option<String>,
    idx: &Index,
    metrics: Map<String, Value>,
) -> String {
    let tag = unique_name(dir, idx);
    std::fs::write(snap_path(dir, &tag), bytes).unwrap_or_else(|e| {
        die(&format!("snapshot -> {}: {e}", snap_path(dir, &tag).display()))
    });
    let sidecar = json!({
        "tag": tag,
        "op": op,
        "args": args,
        "parent": parent,
        "ts": now_unix(),
        "metrics": Value::Object(metrics),
    });
    write_atomic(&sidecar_path(dir, &tag), serde_json::to_string_pretty(&sidecar).unwrap().as_bytes())
        .unwrap_or_else(|e| die(&format!("write {}: {e}", sidecar_path(dir, &tag).display())));
    tag
}

/// R3-51 — ops that cannot change any COPPER metric: they edit silkscreen text
/// and graphics only. Their tag inherits the parent's measured copper metrics
/// (marked as carried), instead of reading as "never verified".
const COPPER_NEUTRAL_OPS: &[&str] = &["text", "silk"];

/// The copper metrics a [`COPPER_NEUTRAL_OPS`] write carries forward. The DRC
/// counts are NOT carried: silk edits change `silk_*` warnings.
const COPPER_METRICS: &[&str] = &["routed", "connections", "unconnected", "conflicts"];

/// The parent's copper metrics, marked `carried_from`, for a copper-neutral op.
fn carried_metrics(dir: &Path, op: &str, parent: Option<&str>) -> Map<String, Value> {
    let mut out = Map::new();
    let Some(parent) = parent else { return out };
    if !COPPER_NEUTRAL_OPS.contains(&op) {
        return out;
    }
    let Some(sc) = read_sidecar(dir, parent) else { return out };
    let mut carried = Vec::new();
    for k in COPPER_METRICS {
        let v = &sc["metrics"][*k];
        if !v.is_null() {
            out.insert(k.to_string(), v.clone());
            carried.push(json!(k));
        }
    }
    if !carried.is_empty() {
        // Where each carried value was actually measured (follow a chain of
        // copper-neutral writes back to the real measurement).
        let origin = sc["metrics"]["carried_from"].as_str().unwrap_or(parent).to_string();
        out.insert("carried_from".into(), json!(origin));
        out.insert("carried".into(), Value::Array(carried));
    }
    out
}

/// Seed a BASELINE tag for the pre-first-write state, so `undo`/`restore` can
/// reach the board as it was before pcbr first touched it. No-op once any tag
/// exists, or if the board file is not yet on disk. Call BEFORE the write.
pub fn seed_baseline(board_path: &str) {
    if !Path::new(board_path).exists() {
        return;
    }
    acquire_write_lock(board_path);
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
///
/// R3-23 — lineage is TRUE: [`guard_write`] already refused the write unless the
/// disk still held the bytes this command derived from, so HEAD is the state
/// those bytes came from. If they differ from HEAD's own snapshot (the board was
/// edited outside pcbr after HEAD was tagged) an `external-edit` tag holding
/// them is recorded first and becomes the parent, rather than claiming HEAD.
pub fn mint(board_path: &str, op: &str, args: &str) -> Minted {
    acquire_write_lock(board_path);
    let dir = history_dir(board_path);
    std::fs::create_dir_all(&dir)
        .unwrap_or_else(|e| die(&format!("create {}: {e}", dir.display())));
    let mut idx = load_index(&dir);
    let mut parent = idx.head.clone();

    let key = board_key(board_path);
    let base = records()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .map(|r| r.base.clone());
    if let (Some(base), Some(p)) = (&base, parent.clone()) {
        let head_snap = std::fs::read(snap_path(&dir, &p)).ok();
        if head_snap.as_deref().is_some_and(|h| h != base.as_slice()) {
            let ext = write_tag_bytes(
                &dir,
                base,
                "external-edit",
                &format!("board bytes differed from {p} when `{}` loaded them", command_name()),
                &parent,
                &idx,
                Map::new(),
            );
            idx.order.push(ext.clone());
            parent = Some(ext);
        }
    }

    let metrics = carried_metrics(&dir, op, parent.as_deref());
    let bytes = std::fs::read(board_path)
        .unwrap_or_else(|e| die(&format!("snapshot {board_path}: read: {e}")));
    let tag = write_tag_bytes(&dir, &bytes, op, args, &parent, &idx, metrics);
    idx.order.push(tag.clone());
    idx.head = Some(tag.clone());
    evict(&dir, &mut idx);
    save_index(&dir, &idx);

    // What this process now derives from: the bytes it just tagged.
    if let Some(rec) = records().lock().unwrap_or_else(|e| e.into_inner()).get_mut(&key) {
        rec.base = bytes.clone();
        rec.disk = bytes;
        rec.head = Some(tag.clone());
    }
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
        remember_evicted(idx, victim);
    }
}

/// R4-T4.7 — record that `tag` existed and is gone (name only).
fn remember_evicted(idx: &mut Index, tag: String) {
    if idx.evicted.contains(&tag) {
        return;
    }
    idx.evicted.push(tag);
    let overflow = idx.evicted.len().saturating_sub(EVICTED_MEMORY);
    if overflow > 0 {
        idx.evicted.drain(..overflow);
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
///
/// R3-23/R3-51 — a metric is only recorded against a tag whose EXACT bytes were
/// measured: if the board (or HEAD) changed while this check ran, or the board
/// differs from HEAD's snapshot (edited outside pcbr), nothing is recorded (a
/// note goes to stderr) and `None` is returned. Otherwise a stale `conflicts: 0`
/// could pin — and protect from GC — a state that was never clean. A freshly
/// measured value replaces any value carried from the parent.
pub fn annotate(board_path: &str, metrics: Value) -> Option<String> {
    let dir = history_dir(board_path);
    let idx = load_index(&dir);
    let head = idx.head.clone()?;
    if metrics.as_object().is_some_and(|o| o.is_empty()) {
        return Some(head); // a scoped check: nothing to record, just report HEAD
    }
    let loaded = still_as_loaded(board_path);
    let head_bytes_match = match loaded {
        Some(_) => {
            let key = board_key(board_path);
            let recs = records().lock().unwrap_or_else(|e| e.into_inner());
            let snap = std::fs::read(snap_path(&dir, &head)).ok();
            recs.get(&key).is_some_and(|r| snap.as_deref() == Some(r.base.as_slice()))
        }
        None => true,
    };
    if loaded == Some(false) || !head_bytes_match {
        eprintln!(
            "pcbr: note: {} not recorded on tag {head}: {}",
            metrics.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>().join("/")).unwrap_or_default(),
            if loaded == Some(false) {
                "the board changed while this check ran, so the numbers describe an older state"
            } else {
                "the board on disk differs from that tag's snapshot (edited outside pcbr)"
            }
        );
        return None;
    }
    let mut sc = read_sidecar(&dir, &head)?;
    let mut merged = sc["metrics"].as_object().cloned().unwrap_or_default();
    if let Some(obj) = metrics.as_object() {
        for (k, v) in obj {
            merged.insert(k.clone(), v.clone());
        }
        // A measured key is no longer "carried".
        if let Some(Value::Array(c)) = merged.get_mut("carried") {
            c.retain(|k| k.as_str().is_none_or(|k| !obj.contains_key(k)));
            if c.is_empty() {
                merged.remove("carried");
                merged.remove("carried_from");
            }
        }
    }
    sc["metrics"] = Value::Object(merged);
    let _ = write_atomic(&sidecar_path(&dir, &head), serde_json::to_string_pretty(&sc).unwrap().as_bytes());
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
    acquire_write_lock(board_path);
    let dir = history_dir(board_path);
    let mut idx = load_index(&dir);
    let Some(tag) = resolve(&idx, spec) else {
        // R4-T4.7 — say WHICH kind of "unknown" this is. A tag the cap evicted
        // is not a typo, and the remedy (`checkpoint` the states you mean to
        // come back to) is different from the remedy for a misspelling.
        if idx.evicted.iter().any(|t| t == spec) {
            die(&format!(
                "restore: tag '{spec}' existed but was EVICTED — the history keeps at most {CAP} \
                 auto tags (plus checkpoints, the last {VERIFIED_KEEP} verified-clean tags and \
                 the {ROOT_KEEP} oldest). Nothing was changed. Pin a state you mean to return to \
                 with `pcbr checkpoint --board <B> --name <alias>`; `pcbr tags` lists what is \
                 still here."
            ));
        }
        die(&format!(
            "restore: unknown tag or checkpoint '{spec}' — it is not in this board's history and \
             was never evicted from it (see `pcbr tags`). Nothing was changed."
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
    acquire_write_lock(board_path);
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
    acquire_write_lock(board_path);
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
        // R4-T4.7 — `checkpoint` | `root` | `verified-clean`, so a listing says
        // WHY a tag survives the cap (and, by its absence, which tags will not).
        "pin_reason": idx.pin_reason(dir, tag),
        "checkpoint": idx.alias_of(tag),
        "routed": metrics["routed"].as_i64(),
        "connections": metrics["connections"].as_i64(),
        "conflicts": metrics["conflicts"].as_i64(),
        // R3-51 — say WHERE the number came from, so an absent value is never
        // read as "not clean": `measured` on this tag's exact bytes, `carried`
        // from the parent by a write that cannot change copper, or `unmeasured`.
        "conflicts_source": metric_source(metrics, "conflicts"),
        "routed_source": metric_source(metrics, "routed"),
        "carried_from": metrics["carried_from"].clone(),
        "drc_errors": metrics["drc_errors"].as_i64(),
        "drc_warnings": metrics["drc_warnings"].as_i64(),
    })
}

/// `measured` / `carried` / `unmeasured` for one metric key of a sidecar.
fn metric_source(metrics: &Value, key: &str) -> &'static str {
    if metrics[key].is_null() {
        "unmeasured"
    } else if metrics["carried"]
        .as_array()
        .is_some_and(|c| c.iter().any(|k| k.as_str() == Some(key)))
    {
        "carried"
    } else {
        "measured"
    }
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
        // R3-51 — never a bare `-`: an absent number says it was not measured,
        // and a carried one says so (the tag is a copper-neutral child).
        let carried = |v: String, key: &str| {
            if r[format!("{key}_source")] == "carried" { format!("{v}(carried)") } else { v }
        };
        let routed = match fmt_opt_pair(r["routed"].as_i64(), r["connections"].as_i64()) {
            Some(p) => carried(p, "routed"),
            None => "unmeasured".into(),
        };
        let conflicts = match r["conflicts"].as_i64() {
            Some(c) => carried(c.to_string(), "conflicts"),
            None => "unmeasured".into(),
        };
        let drc = match (r["drc_errors"].as_i64(), r["drc_warnings"].as_i64()) {
            (Some(e), Some(w)) => format!("{e}e/{w}w"),
            (Some(e), None) => format!("{e}e"),
            _ => "unmeasured".into(),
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
    // R3-51 — the metrics legend, so `unmeasured` is not read as "failed".
    println!(
        "  (metrics are recorded by `status`/`conflicts`/`drc` on that tag's exact bytes; \
         `unmeasured` = no check ran on it, NOT a failure; `(carried)` = copied from the parent \
         by a text/silk write that cannot change copper. [pinned] = kept from GC: a checkpoint, \
         or one of the last {VERIFIED_KEEP} tags with conflicts 0)"
    );
}

fn fmt_opt_pair(a: Option<i64>, b: Option<i64>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) => Some(format!("{a}/{b}")),
        (Some(a), None) => Some(format!("{a}/?")),
        _ => None,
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
    for t in removed {
        remember_evicted(&mut idx, t);
    }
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
