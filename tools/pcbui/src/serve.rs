//! `pcbui serve <board.kicad_pcb>` — the live, read-only *follow* viewer server
//! (docs/gui-plan.md §4: "serve = static+WS mirror, read-side").
//!
//! An agent mutates the board on disk through `pcbui act` / `pcbr`; a human
//! watches a browser view that follows every change. This server:
//!   - serves the built web app (`web/dist`) + the wasm pkg over localhost HTTP;
//!   - exposes a `/ws` WebSocket endpoint on the SAME port;
//!   - watches the board file and, on every distinct *valid* change, pushes a
//!     binary frame (the whole board bytes) + a JSON meta frame to every client;
//!   - pushes the current board on connect. Multiple clients are fine.
//!
//! **Whole-file push** is the design: agents write whole `.kicad_pcb` files
//! (often temp+rename), so there is no incremental protocol — the server ships
//! the bytes and the browser re-parses + re-renders them.
//!
//! ## Dependencies — why std-only (no tiny_http / tungstenite / notify / tokio)
//!
//! pcbui is native-only and must stay lean under a hard 3.9 GB-RAM / ~1.6 GB-disk
//! build budget (adding crates costs compile RAM + disk + a slow first build).
//! This module adds **zero** external crates:
//!   - **HTTP + WebSocket over `std::net::TcpListener`.** tiny_http's `upgrade()`
//!     hands back a boxed `dyn ReadWrite`, which cannot be `try_clone`d — but a
//!     robust WS server needs *concurrent* read (ping/close) and write
//!     (broadcast) on one socket. A concrete `TcpStream` splits cleanly with
//!     `try_clone()`, so hand-rolling the (tiny, GET-only, `Connection: close`)
//!     HTTP surface + the RFC-6455 handshake/framing is both leaner and more
//!     capable here. The framing we emit is unmasked, unfragmented final frames;
//!     what we read from the client is only ping/close.
//!   - **Polling watcher (no `notify`).** Agents write whole files; polling the
//!     path by name (re-stat every `--poll-ms`) is inherently robust to
//!     temp+rename (the name always resolves to the current inode) and needs no
//!     inotify. Torn/incomplete writes are gated by a parse check, not timing.
//!   - Hand-rolled SHA-1 + base64 (the WS accept key needs SHA-1, which `sha2`
//!     does not provide); SHA-1 doubles as the board content id. `serde_json`
//!     (already a pcbui dep) builds the meta frames + reads the history tag.
//!
//! ## Wave-2 supervision conveniences (still std-only transport)
//!   - **DRC overlay.** A client can send `{type:"drc"}` (or enable
//!     `{type:"autodrc",on:true}`, which re-runs on every board push). The run
//!     uses the SAME in-process `kicad-drc` engine `pcbr drc` uses, on a
//!     per-client single-slot background thread (`DrcWorker`) so pushes are
//!     never blocked and no more than one run is ever queued; the result frame
//!     `{type:"drc", markers:[…]}` streams back to that client (`drc_overlay`).
//!   - **Changed-item diff.** Each accepted board is KIID-diffed against the
//!     previous one (`board_diff`); the meta frame carries the added / modified
//!     / removed items (with positions) so the browser can flash the change.
//!   - **History tags.** The meta frame also carries the recent `.history` tag
//!     list (read-only — the agent still owns mutation).
//!
//! These use workspace crates for the board *model* and DRC; the HTTP/WS
//! transport and the DRC worker are std-only (threads + `Condvar`, no tokio).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::board_diff::{self, BoardIndex};
use crate::drc_overlay;

const DEFAULT_PORT: u16 = 8321;
const DEFAULT_HOST: &str = "127.0.0.1";
const DEFAULT_POLL_MS: u64 = 120;
const MAGIC: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

// ---------------------------------------------------------------------------
// Args
// ---------------------------------------------------------------------------

struct ServeArgs {
    board: PathBuf,
    host: String,
    port: u16,
    web_dist: PathBuf,
    poll: Duration,
}

fn parse_args(args: &[String]) -> Result<ServeArgs, String> {
    let mut board: Option<PathBuf> = None;
    let mut host = DEFAULT_HOST.to_string();
    let mut port = DEFAULT_PORT;
    let mut web_dist: Option<PathBuf> = None;
    let mut poll_ms = DEFAULT_POLL_MS;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--host" => {
                i += 1;
                host = args.get(i).ok_or("--host requires a value")?.clone();
            }
            "--port" => {
                i += 1;
                port = args
                    .get(i)
                    .ok_or("--port requires a value")?
                    .parse()
                    .map_err(|_| "bad --port")?;
            }
            "--web-dist" => {
                i += 1;
                web_dist = Some(PathBuf::from(args.get(i).ok_or("--web-dist requires a value")?));
            }
            "--poll-ms" => {
                i += 1;
                poll_ms = args
                    .get(i)
                    .ok_or("--poll-ms requires a value")?
                    .parse()
                    .map_err(|_| "bad --poll-ms")?;
            }
            flag if flag.starts_with("--") => return Err(format!("unknown flag {flag}")),
            positional => board = Some(PathBuf::from(positional)),
        }
        i += 1;
    }

    let board = board.ok_or("no board file given (usage: pcbui serve <board.kicad_pcb>)")?;
    let web_dist = match web_dist {
        Some(d) => d,
        None => match std::env::var_os("PCBUI_WEB_DIST") {
            Some(d) => PathBuf::from(d),
            None => find_web_dist().ok_or(
                "cannot locate web/dist — build it (scripts/build-web.sh) or pass --web-dist / \
                 set PCBUI_WEB_DIST",
            )?,
        },
    };

    Ok(ServeArgs {
        board,
        host,
        port,
        web_dist,
        poll: Duration::from_millis(poll_ms.max(10)),
    })
}

/// Search the exe dir and the CWD (walking up) for `web/dist/app/index.html`.
fn find_web_dist() -> Option<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        roots.push(exe);
    }
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }
    for start in roots {
        let mut dir = start.as_path();
        loop {
            let cand = dir.join("web/dist");
            if cand.join("app/index.html").is_file() {
                return Some(cand);
            }
            match dir.parent() {
                Some(p) => dir = p,
                None => break,
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Shared state
// ---------------------------------------------------------------------------

/// The latest validated board snapshot. Updated by the watcher, read on connect.
#[derive(Clone)]
struct BoardState {
    name: String,
    bytes: Vec<u8>,
    sha: String,
    tag: Option<String>,
    updated_ms: u64,
    seq: u64,
    /// KIID diff vs the previous push (added/modified/removed with positions);
    /// `Null` for the first board (no predecessor to diff against).
    changed: serde_json::Value,
    /// The most recent ~20 history tags (newest first) with op/ts/metrics.
    tags: serde_json::Value,
}

/// One connected WebSocket client (write half + liveness + DRC state).
struct Client {
    tx: Arc<Mutex<TcpStream>>,
    alive: Arc<AtomicBool>,
    /// Per-client auto-DRC toggle: when set, each board push queues a DRC run.
    auto_drc: Arc<AtomicBool>,
    /// This client's single-slot DRC worker thread (runs `kicad-drc` off the
    /// push path; coalesces so no more than one run is ever queued).
    drc: Arc<DrcWorker>,
}

/// Broadcast registry.
struct Hub {
    clients: Mutex<Vec<Client>>,
    /// The served board's on-disk path (for locating sibling project/rules on a
    /// DRC run, and for the worker to read the current file if needed).
    board_path: String,
}

impl Hub {
    fn new(board_path: String) -> Self {
        Hub { clients: Mutex::new(Vec::new()), board_path }
    }

    fn add(&self, c: Client) {
        self.clients.lock().unwrap().push(c);
    }

    /// Push the board (binary) + meta (text) to every live client; prune the
    /// dead. Auto-DRC clients also get a DRC run queued with the new bytes.
    fn broadcast(&self, state: &BoardState) {
        let meta = meta_json(state);
        let mut clients = self.clients.lock().unwrap();
        clients.retain(|c| {
            if !c.alive.load(Ordering::Relaxed) {
                c.drc.shutdown();
                return false;
            }
            let ok = send_board(&c.tx, &state.bytes, &meta);
            if !ok {
                c.alive.store(false, Ordering::Relaxed);
                c.drc.shutdown();
                return false;
            }
            if c.auto_drc.load(Ordering::Relaxed) {
                c.drc.request(state.bytes.clone());
            }
            true
        });
    }

    fn client_count(&self) -> usize {
        self.clients.lock().unwrap().len()
    }
}

// ---------------------------------------------------------------------------
// Per-client DRC worker (single-slot, coalescing; std threads + condvar only)
// ---------------------------------------------------------------------------

/// A per-client background DRC runner. It holds a single "pending board bytes"
/// slot: a new request overwrites it (so if a run is already in progress, only
/// the LATEST board is run next — "never queue more than one run"), and the
/// worker pushes the `{type:"drc", …}` result frame to the client when done.
struct DrcWorker {
    inner: Mutex<DrcInner>,
    cv: Condvar,
    tx: Arc<Mutex<TcpStream>>,
    board_path: String,
}

struct DrcInner {
    pending: Option<Vec<u8>>,
    shutdown: bool,
}

impl DrcWorker {
    fn spawn(tx: Arc<Mutex<TcpStream>>, board_path: String) -> Arc<DrcWorker> {
        let w = Arc::new(DrcWorker {
            inner: Mutex::new(DrcInner { pending: None, shutdown: false }),
            cv: Condvar::new(),
            tx,
            board_path,
        });
        let wt = w.clone();
        std::thread::spawn(move || wt.run());
        w
    }

    /// Queue (or replace) the board to DRC-check. Coalescing: only the latest
    /// board survives, so a burst of requests never backs up the worker.
    fn request(&self, bytes: Vec<u8>) {
        let mut g = self.inner.lock().unwrap();
        if g.shutdown {
            return;
        }
        g.pending = Some(bytes);
        self.cv.notify_one();
    }

    fn shutdown(&self) {
        let mut g = self.inner.lock().unwrap();
        g.shutdown = true;
        self.cv.notify_one();
    }

    fn run(&self) {
        loop {
            let bytes = {
                let mut g = self.inner.lock().unwrap();
                loop {
                    if g.shutdown {
                        return;
                    }
                    if let Some(b) = g.pending.take() {
                        break b;
                    }
                    g = self.cv.wait(g).unwrap();
                }
            };
            let frame = drc_overlay::run_frame(&bytes, &self.board_path);
            let text = frame.to_string();
            let mut s = match self.tx.lock() {
                Ok(s) => s,
                Err(_) => return,
            };
            if ws_write(&mut s, 0x1, text.as_bytes()).is_err() {
                return; // client gone
            }
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn meta_json(s: &BoardState) -> String {
    serde_json::json!({
        "type": "board",
        "name": s.name,
        "sha": s.sha,
        "tag": s.tag,
        "ts": s.updated_ms,
        "seq": s.seq,
        "bytes": s.bytes.len(),
        "changed": s.changed,
        "tags": s.tags,
    })
    .to_string()
}

/// Serialize a KIID diff into the meta frame's `changed` object: three arrays
/// of `{kiid, x, y}` (x/y in world internal units). Empty sections stay as empty
/// arrays so the client can render "no change" without a null check.
fn changed_json(diff: &board_diff::Diff) -> serde_json::Value {
    let map = |items: &[board_diff::Changed]| -> Vec<serde_json::Value> {
        items
            .iter()
            .map(|c| serde_json::json!({"kiid": c.kiid, "x": c.x, "y": c.y}))
            .collect()
    };
    serde_json::json!({
        "added": map(&diff.added),
        "modified": map(&diff.modified),
        "removed": map(&diff.removed),
    })
}

/// Send one board update: the raw bytes (binary frame) then the meta (text
/// frame). WebSocket preserves order, so the text frame is the client's
/// "bytes complete" commit signal. Returns false on any write error.
fn send_board(tx: &Arc<Mutex<TcpStream>>, bytes: &[u8], meta: &str) -> bool {
    let mut s = match tx.lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    ws_write(&mut s, 0x2, bytes).is_ok() && ws_write(&mut s, 0x1, meta.as_bytes()).is_ok()
}

// ---------------------------------------------------------------------------
// Command entry
// ---------------------------------------------------------------------------

pub fn cmd_serve(args: &[String]) -> Result<(), String> {
    let a = parse_args(args)?;

    let board_path = a
        .board
        .canonicalize()
        .unwrap_or_else(|_| a.board.clone());
    let name = board_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("board.kicad_pcb")
        .to_string();

    // Initial read + parse (a bad board here is a hard error). The parsed board
    // seeds the changed-item diff baseline.
    let bytes = std::fs::read(&board_path).map_err(|e| format!("read {}: {e}", board_path.display()))?;
    let board = parse_board(&bytes, &name).map_err(|e| format!("{}: {e}", board_path.display()))?;
    let sha = sha1_hex(&bytes);
    let path_str = board_path.display().to_string();
    let tag = crate::history::current_tag(&path_str);
    let tags = serde_json::json!(crate::history::recent_tags(&path_str, 20));

    let state = Arc::new(Mutex::new(BoardState {
        name: name.clone(),
        bytes,
        sha,
        tag,
        updated_ms: now_ms(),
        seq: 1,
        changed: serde_json::Value::Null, // first board — no predecessor
        tags,
    }));
    let hub = Arc::new(Hub::new(path_str.clone()));
    let web_dist = Arc::new(a.web_dist.clone());
    let baseline_index = board_diff::index(&board);

    // Watcher thread.
    {
        let state = state.clone();
        let hub = hub.clone();
        let path = board_path.clone();
        let name = name.clone();
        let poll = a.poll;
        std::thread::spawn(move || watch_loop(&path, &name, state, hub, poll, baseline_index));
    }

    let listener = TcpListener::bind((a.host.as_str(), a.port))
        .map_err(|e| format!("bind {}:{}: {e}", a.host, a.port))?;
    let local = listener.local_addr().map_err(|e| e.to_string())?;

    eprintln!("pcbui serve — following {}", board_path.display());
    eprintln!("  web/dist : {}", a.web_dist.display());
    eprintln!("  open     : http://{local}/   (read-only follow viewer)");
    eprintln!("  ws       : ws://{local}/ws");
    eprintln!("  Ctrl-C to stop.");

    for conn in listener.incoming() {
        match conn {
            Ok(stream) => {
                let state = state.clone();
                let hub = hub.clone();
                let web_dist = web_dist.clone();
                std::thread::spawn(move || {
                    let _ = handle_conn(stream, &web_dist, &state, &hub);
                });
            }
            Err(e) => eprintln!("pcbui serve: accept error: {e}"),
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Watcher
// ---------------------------------------------------------------------------

/// Parse the bytes as a KiCad board (also the torn/incomplete-write gate — a
/// half file fails to parse and is therefore never pushed). Returns the parsed
/// board so the watcher can index it for the changed-item diff.
fn parse_board(bytes: &[u8], name: &str) -> Result<kicad_pcb::board::Board, String> {
    kicad_pcb::load_board_bytes(bytes, name).map_err(|e| format!("board parse failed: {e}"))
}

/// A file "signature": (mtime, len). Cheap change-detection without hashing.
type Sig = (Option<SystemTime>, u64);

fn stat_sig(path: &Path) -> Option<Sig> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok(), m.len()))
}

/// Poll the board file; on every distinct *valid* content, push it.
///
/// Robustness (documented in the module header):
///  - `Sig` change detection is by-name, so temp+rename is followed naturally.
///  - identical content (same SHA, e.g. `touch`) is de-duped — no push.
///  - a torn/incomplete write fails `parse_board`; we DON'T advance the
///    signature, so the next poll retries once the full write lands (its `Sig`
///    changes) — a half file NEVER becomes a pushed frame.
///  - a stable-but-invalid file is read+parsed once then remembered as `bad_sig`
///    and skipped until it changes (no busy re-parse loop).
///
/// On every accepted board it also (a) diffs the new board's KIID index against
/// the previous one (changed-item highlight) and (b) refreshes the recent-tags
/// list — both shipped in the meta frame.
fn watch_loop(
    path: &Path,
    name: &str,
    state: Arc<Mutex<BoardState>>,
    hub: Arc<Hub>,
    poll: Duration,
    baseline_index: BoardIndex,
) {
    let mut last_sig: Option<Sig> = stat_sig(path);
    let mut last_sha = state.lock().unwrap().sha.clone();
    let mut bad_sig: Option<Sig> = None;
    let mut prev_index = baseline_index;
    let path_str = path.display().to_string();

    loop {
        std::thread::sleep(poll);
        let sig = match stat_sig(path) {
            Some(s) => s,
            None => continue, // transiently absent (mid-rename) — retry
        };
        if Some(sig) == last_sig || Some(sig) == bad_sig {
            continue;
        }
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(_) => continue, // racing a writer — retry next tick
        };
        let sha = sha1_hex(&bytes);
        if sha == last_sha {
            last_sig = Some(sig); // same content, different mtime; stop re-reading
            continue;
        }
        let board = match parse_board(&bytes, name) {
            Ok(b) => b,
            Err(_) => {
                // Torn/incomplete: leave last_sig stale so we retry, but remember
                // this exact (mtime,len) as bad to avoid a re-parse busy-loop if
                // it stays put.
                bad_sig = Some(sig);
                continue;
            }
        };
        // Changed-item diff vs the previous accepted board.
        let new_index = board_diff::index(&board);
        let changed = changed_json(&board_diff::diff(&prev_index, &new_index));
        prev_index = new_index;

        let tag = crate::history::current_tag(&path_str);
        let tags = serde_json::json!(crate::history::recent_tags(&path_str, 20));
        let snapshot = {
            let mut st = state.lock().unwrap();
            st.bytes = bytes;
            st.sha = sha.clone();
            st.tag = tag;
            st.updated_ms = now_ms();
            st.seq += 1;
            st.changed = changed;
            st.tags = tags;
            st.clone()
        };
        hub.broadcast(&snapshot);
        eprintln!(
            "pcbui serve: pushed seq={} sha={}… tag={} -> {} client(s)",
            snapshot.seq,
            &sha[..8.min(sha.len())],
            snapshot.tag.as_deref().unwrap_or("-"),
            hub.client_count()
        );
        last_sha = sha;
        last_sig = Some(sig);
        bad_sig = None;
    }
}

// ---------------------------------------------------------------------------
// HTTP + WebSocket connection handling
// ---------------------------------------------------------------------------

struct Request {
    method: String,
    path: String,
    headers: HashMap<String, String>,
}

/// Read + parse an HTTP request head (request line + headers, up to the blank
/// line). Bounded to 16 KiB — this server only ever sees small GET requests.
fn read_request(stream: &mut TcpStream) -> Result<Request, String> {
    let mut buf = Vec::with_capacity(1024);
    let mut byte = [0u8; 1];
    loop {
        let n = stream.read(&mut byte).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("connection closed before request".into());
        }
        buf.push(byte[0]);
        if buf.ends_with(b"\r\n\r\n") {
            break;
        }
        if buf.len() > 16 * 1024 {
            return Err("request head too large".into());
        }
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines = text.split("\r\n");
    let first = lines.next().ok_or("empty request")?;
    let mut parts = first.split_whitespace();
    let method = parts.next().ok_or("no method")?.to_string();
    let path = parts.next().ok_or("no path")?.to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    Ok(Request { method, path, headers })
}

fn handle_conn(
    mut stream: TcpStream,
    web_dist: &Path,
    state: &Arc<Mutex<BoardState>>,
    hub: &Arc<Hub>,
) -> Result<(), String> {
    stream.set_nodelay(true).ok();
    let req = read_request(&mut stream)?;

    // Route: /ws → WebSocket upgrade; everything else → static file.
    let path_only = req.path.split('?').next().unwrap_or("/");
    let is_ws = path_only == "/ws"
        && req
            .headers
            .get("upgrade")
            .map(|u| u.eq_ignore_ascii_case("websocket"))
            .unwrap_or(false);

    if is_ws {
        serve_ws(stream, &req, state, hub)
    } else if req.method.eq_ignore_ascii_case("GET") {
        serve_static(&mut stream, path_only, web_dist)
    } else {
        write_simple(&mut stream, "405 Method Not Allowed", "only GET is served")
    }
}

// ---- static file serving ---------------------------------------------------

fn mime_for(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "wasm" => "application/wasm",
        "map" => "application/json",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

fn http_head(status: &str, extra: &str, len: usize, mime: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {len}\r\nCache-Control: no-store\r\nConnection: close\r\n{extra}\r\n"
    )
}

fn serve_static(stream: &mut TcpStream, path_only: &str, web_dist: &Path) -> Result<(), String> {
    // "/" → the follow viewer with follow mode on by default.
    if path_only == "/" || path_only.is_empty() {
        let body = "redirecting to the follow viewer";
        let head = format!(
            "HTTP/1.1 302 Found\r\nLocation: /app/index.html?follow=1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes()).map_err(|e| e.to_string())?;
        stream.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
        return Ok(());
    }

    // Resolve under web_dist, refusing traversal.
    let rel = path_only.trim_start_matches('/');
    let mut full = web_dist.to_path_buf();
    for seg in rel.split('/') {
        if seg == ".." || seg == "." || seg.is_empty() {
            continue;
        }
        full.push(seg);
    }
    let canon_root = web_dist.canonicalize().map_err(|e| e.to_string())?;
    match full.canonicalize() {
        Ok(c) if c.starts_with(&canon_root) && c.is_file() => match std::fs::read(&c) {
            Ok(body) => {
                let head = http_head("200 OK", "", body.len(), mime_for(path_only));
                stream.write_all(head.as_bytes()).map_err(|e| e.to_string())?;
                stream.write_all(&body).map_err(|e| e.to_string())?;
                Ok(())
            }
            Err(e) => write_simple(stream, "500 Internal Server Error", &e.to_string()),
        },
        _ => write_simple(stream, "404 Not Found", "not found"),
    }
}

fn write_simple(stream: &mut TcpStream, status: &str, body: &str) -> Result<(), String> {
    let head = http_head(status, "", body.len(), "text/plain; charset=utf-8");
    stream.write_all(head.as_bytes()).map_err(|e| e.to_string())?;
    stream.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
    Ok(())
}

// ---- websocket -------------------------------------------------------------

fn serve_ws(
    stream: TcpStream,
    req: &Request,
    state: &Arc<Mutex<BoardState>>,
    hub: &Arc<Hub>,
) -> Result<(), String> {
    let key = req
        .headers
        .get("sec-websocket-key")
        .ok_or("ws upgrade without Sec-WebSocket-Key")?;
    let accept = ws_accept(key);

    // Split the socket: `writer` (shared, for the initial send + broadcast +
    // pong) and `reader` (this thread, for ping/close).
    let mut reader = stream;
    let writer = Arc::new(Mutex::new(reader.try_clone().map_err(|e| e.to_string())?));

    {
        let mut w = writer.lock().unwrap();
        let resp = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        w.write_all(resp.as_bytes()).map_err(|e| e.to_string())?;
    }

    // Register + push the current board immediately.
    let alive = Arc::new(AtomicBool::new(true));
    let auto_drc = Arc::new(AtomicBool::new(false));
    let drc = DrcWorker::spawn(writer.clone(), hub.board_path.clone());
    let id = {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    };
    let snapshot = state.lock().unwrap().clone();
    let meta = meta_json(&snapshot);
    if !send_board(&writer, &snapshot.bytes, &meta) {
        drc.shutdown();
        return Ok(()); // client vanished during the handshake
    }
    hub.add(Client {
        tx: writer.clone(),
        alive: alive.clone(),
        auto_drc: auto_drc.clone(),
        drc: drc.clone(),
    });
    eprintln!("pcbui serve: client #{id} connected ({} total)", hub.client_count());

    // Reader loop: honor ping/close + the (read-only-safe) client control
    // messages {type:"drc"} / {type:"autodrc", on}. Any error means the client
    // is gone. These commands only ever *read* the board — they never mutate it.
    loop {
        match ws_read_frame(&mut reader) {
            Ok((0x8, _)) => break, // close
            Ok((0x9, payload)) => {
                // ping → pong
                let mut w = writer.lock().unwrap();
                if ws_write(&mut w, 0xA, &payload).is_err() {
                    break;
                }
            }
            Ok((0x1, payload)) => handle_client_msg(&payload, state, &auto_drc, &drc),
            Ok(_) => {} // client binary/pong — ignored
            Err(_) => break,
        }
    }
    alive.store(false, Ordering::Relaxed);
    drc.shutdown();
    eprintln!("pcbui serve: client #{id} disconnected");
    Ok(())
}

/// Handle a client control message (a WS text frame). The follow viewer is
/// read-only, so the only understood commands trigger a DRC run or toggle the
/// per-client auto-DRC — both of which merely *read* the current board.
fn handle_client_msg(
    payload: &[u8],
    state: &Arc<Mutex<BoardState>>,
    auto_drc: &AtomicBool,
    drc: &DrcWorker,
) {
    let Ok(text) = std::str::from_utf8(payload) else { return };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else { return };
    match v.get("type").and_then(|t| t.as_str()) {
        Some("drc") => {
            let bytes = state.lock().unwrap().bytes.clone();
            drc.request(bytes);
        }
        Some("autodrc") => {
            let on = v.get("on").and_then(serde_json::Value::as_bool).unwrap_or(false);
            auto_drc.store(on, Ordering::Relaxed);
            if on {
                // Kick off one run immediately so enabling shows results now.
                let bytes = state.lock().unwrap().bytes.clone();
                drc.request(bytes);
            }
        }
        _ => {}
    }
}

/// `base64( SHA1( key + MAGIC ) )` — the RFC 6455 handshake accept value.
fn ws_accept(key: &str) -> String {
    let mut input = key.as_bytes().to_vec();
    input.extend_from_slice(MAGIC.as_bytes());
    base64_encode(&sha1(&input))
}

/// Write one final, unmasked WebSocket frame (server→client never masks).
fn ws_write(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut frame = Vec::with_capacity(payload.len() + 10);
    frame.push(0x80 | (opcode & 0x0f)); // FIN + opcode
    let len = payload.len();
    if len < 126 {
        frame.push(len as u8);
    } else if len <= 0xffff {
        frame.push(126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }
    frame.extend_from_slice(payload);
    stream.write_all(&frame)?;
    stream.flush()
}

/// Read one WebSocket frame from a client, returning `(opcode, unmasked
/// payload)`. Handles the mask (client→server frames are always masked) and
/// the 3 length forms. Control-frame payloads are bounded; a data frame from a
/// read-only client is drained but capped so a rogue client can't OOM us.
fn ws_read_frame(stream: &mut TcpStream) -> std::io::Result<(u8, Vec<u8>)> {
    let mut hdr = [0u8; 2];
    stream.read_exact(&mut hdr)?;
    let opcode = hdr[0] & 0x0f;
    let masked = hdr[1] & 0x80 != 0;
    let mut len = (hdr[1] & 0x7f) as usize;
    if len == 126 {
        let mut ext = [0u8; 2];
        stream.read_exact(&mut ext)?;
        len = u16::from_be_bytes(ext) as usize;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        stream.read_exact(&mut ext)?;
        len = u64::from_be_bytes(ext) as usize;
    }
    let mask = if masked {
        let mut m = [0u8; 4];
        stream.read_exact(&mut m)?;
        Some(m)
    } else {
        None
    };
    // Cap: control frames are ≤125; we never need a client data payload, so a
    // 1 MiB cap is generous and OOM-safe.
    if len > 1024 * 1024 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "ws frame too large"));
    }
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload)?;
    if let Some(m) = mask {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i & 3];
        }
    }
    Ok((opcode, payload))
}

// ---------------------------------------------------------------------------
// SHA-1 + base64 (hand-rolled; zero-dep — see the module header)
// ---------------------------------------------------------------------------

/// FIPS 180-1 SHA-1. Used for the WS accept key and as the board content id.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let ml = (data.len() as u64).wrapping_mul(8);

    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&ml.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let tmp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = tmp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn sha1_hex(data: &[u8]) -> String {
    let d = sha1(data);
    let mut s = String::with_capacity(40);
    for b in d {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Standard base64 (with padding).
fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[(n >> 18 & 63) as usize] as char);
        out.push(T[(n >> 12 & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6 & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_known_vectors() {
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            sha1_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
    }

    #[test]
    fn base64_known_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn ws_accept_rfc6455_example() {
        // RFC 6455 §1.3 worked example.
        assert_eq!(ws_accept("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn ws_frame_headers() {
        // Encode into a Vec via a scratch that mirrors ws_write's header logic.
        let hdr = |len: usize| -> Vec<u8> {
            let mut f = vec![0x82u8];
            if len < 126 {
                f.push(len as u8);
            } else if len <= 0xffff {
                f.push(126);
                f.extend_from_slice(&(len as u16).to_be_bytes());
            } else {
                f.push(127);
                f.extend_from_slice(&(len as u64).to_be_bytes());
            }
            f
        };
        assert_eq!(hdr(5), vec![0x82, 5]);
        assert_eq!(hdr(126), vec![0x82, 126, 0, 126]);
        assert_eq!(hdr(0x10000), vec![0x82, 127, 0, 0, 0, 0, 0, 1, 0, 0]);
    }

    #[test]
    fn validate_rejects_torn_board() {
        // A well-formed board validates; a truncated (torn-write) prefix does not.
        let demo = "/usr/share/kicad/demos/interf_u/interf_u.kicad_pcb";
        let Ok(full) = std::fs::read(demo) else {
            eprintln!("skip: {demo} absent");
            return;
        };
        assert!(parse_board(&full, "interf_u.kicad_pcb").is_ok());
        let half = &full[..full.len() / 2];
        assert!(
            parse_board(half, "interf_u.kicad_pcb").is_err(),
            "a half-written board must fail validation (never pushed)"
        );
    }

    #[test]
    fn distinct_content_yields_distinct_sha() {
        assert_ne!(sha1_hex(b"(kicad_pcb v1)"), sha1_hex(b"(kicad_pcb v2)"));
        // De-dup key: identical bytes → identical sha (no spurious push).
        assert_eq!(sha1_hex(b"same"), sha1_hex(b"same"));
    }

    #[test]
    fn meta_json_shape() {
        let s = BoardState {
            name: "b.kicad_pcb".into(),
            bytes: vec![1, 2, 3],
            sha: "deadbeef".into(),
            tag: Some("swift-otter-03".into()),
            updated_ms: 42,
            seq: 7,
            changed: serde_json::json!({"added": [], "modified": [], "removed": []}),
            tags: serde_json::json!([{"tag": "swift-otter-03", "op": "act"}]),
        };
        let v: serde_json::Value = serde_json::from_str(&meta_json(&s)).unwrap();
        assert_eq!(v["type"], "board");
        assert_eq!(v["name"], "b.kicad_pcb");
        assert_eq!(v["sha"], "deadbeef");
        assert_eq!(v["tag"], "swift-otter-03");
        assert_eq!(v["seq"], 7);
        assert_eq!(v["bytes"], 3);
        assert!(v["changed"]["modified"].is_array());
        assert_eq!(v["tags"][0]["tag"], "swift-otter-03");
    }

    #[test]
    fn changed_json_shape() {
        let diff = board_diff::Diff {
            added: vec![board_diff::Changed { kiid: "a".into(), x: 10, y: 20 }],
            modified: vec![],
            removed: vec![board_diff::Changed { kiid: "r".into(), x: -1, y: -2 }],
        };
        let v = changed_json(&diff);
        assert_eq!(v["added"][0]["kiid"], "a");
        assert_eq!(v["added"][0]["x"], 10);
        assert_eq!(v["removed"][0]["kiid"], "r");
        assert!(v["modified"].as_array().unwrap().is_empty());
    }
}
