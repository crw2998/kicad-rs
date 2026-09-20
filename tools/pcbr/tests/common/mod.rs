//! Shared harness for the **pcbr friction-reproduction suite** (`tests/section_*.rs`).
//!
//! Each `section_NN_*.rs` target reproduces the issues from one section of
//! `scratch/route-jlc/PCBR_AGENT_FRICTION.md`. Every test asserts the CORRECT
//! behaviour, so it **fails today** (reproducing the bug) and will **pass once
//! the bug is fixed**. Tests are `#[ignore]`d with a `pcbr bug §X.Y` reason so
//! the default `cargo test` stays green; run the red repros with:
//!
//! ```text
//! cargo test -p pcbr -- --ignored          # all sections
//! cargo test -p pcbr --test section_03_freeze_thaw -- --ignored
//! ```
//!
//! Tests drive the REAL `pcbr` binary (`CARGO_BIN_EXE_pcbr`) against a fixture
//! board copied into a fresh temp dir, so they exercise the CLI exactly as the
//! routing agents did.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

/// The fixture board's filename inside the per-test temp dir (cwd of every run).
pub const BOARD: &str = "board.kicad_pcb";

/// Path to the freshly-built `pcbr` binary under test.
///
/// `PCBR_BIN=/path/to/pcbr` overrides it at RUN time. That is how a fix is shown
/// to be a fix: run the new section against a binary built before the change and
/// watch the same tests fail. Unset (the normal case) it is exactly
/// `CARGO_BIN_EXE_pcbr`, the freshly-built binary.
pub fn pcbr_bin() -> &'static str {
    use std::sync::OnceLock;
    static BIN: OnceLock<String> = OnceLock::new();
    BIN.get_or_init(|| {
        std::env::var("PCBR_BIN").unwrap_or_else(|_| env!("CARGO_BIN_EXE_pcbr").to_string())
    })
}

/// `tests/fixtures/` (committed board data taken from the trail-camera project).
pub fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// A writable temp copy of a fixture board. Held by the test; cleaned on drop.
/// Available fixtures:
/// - `routed`   — the rvC trail-cam board, fully routed (101/101, GND pour).
/// - `partial`  — the rvC sonnet base (76/101): camera/SD nets still open.
/// - `power_route` — synthetic 4-pad board, nets PWR (J1↔J2) + SIG (J3↔J4).
/// - `close_nets`  — synthetic 2-pad board, nets N1/N2 1.1 mm apart.
pub struct Board {
    pub dir: tempfile::TempDir,
    pub path: PathBuf,
}

impl Board {
    /// Copy `<name>.kicad_pcb` (+ a `<name>.kicad_pro` sibling if present, renamed
    /// to `board.kicad_pro` so pcbr's basename netclass lookup finds it, + the
    /// shared `trailcam.net`) into a fresh temp dir.
    pub fn fixture(name: &str) -> Board {
        let tmp = tempfile::tempdir().expect("create tempdir");
        let fx = fixtures_dir();
        let path = tmp.path().join(BOARD);
        std::fs::copy(fx.join(format!("{name}.kicad_pcb")), &path)
            .unwrap_or_else(|e| panic!("copy fixture {name}.kicad_pcb: {e}"));
        let pro = fx.join(format!("{name}.kicad_pro"));
        if pro.exists() {
            std::fs::copy(&pro, tmp.path().join("board.kicad_pro")).expect("copy .kicad_pro");
        }
        let net = fx.join("trailcam.net");
        if net.exists() {
            let _ = std::fs::copy(&net, tmp.path().join("trailcam.net"));
        }
        Board { dir: tmp, path }
    }

    /// Like [`Board::fixture`] but WITHOUT copying the `.kicad_pro` sibling — for
    /// the §11.1 "rules silently depend on a sibling file" reproduction.
    pub fn fixture_no_project(name: &str) -> Board {
        let tmp = tempfile::tempdir().expect("create tempdir");
        let fx = fixtures_dir();
        let path = tmp.path().join(BOARD);
        std::fs::copy(fx.join(format!("{name}.kicad_pcb")), &path)
            .unwrap_or_else(|e| panic!("copy fixture {name}.kicad_pcb: {e}"));
        let net = fx.join("trailcam.net");
        if net.exists() {
            let _ = std::fs::copy(&net, tmp.path().join("trailcam.net"));
        }
        Board { dir: tmp, path }
    }

    pub fn dir(&self) -> &Path {
        self.dir.path()
    }

    /// Read the board file's current text (for asserting on `(locked yes)`, vias, etc.).
    pub fn text(&self) -> String {
        std::fs::read_to_string(&self.path).expect("read board")
    }
}

/// The outcome of one `pcbr` invocation.
pub struct Run {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    pub fn ok(&self) -> bool {
        self.status == 0
    }
    /// stdout + stderr concatenated (many pcbr messages go to one or the other).
    pub fn out(&self) -> String {
        format!("{}{}", self.stdout, self.stderr)
    }
    pub fn contains(&self, needle: &str) -> bool {
        self.out().contains(needle)
    }
    /// Parse stdout as JSON (for `--json` invocations). Panics with the raw
    /// output on failure so a schema break is obvious.
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.stdout)
            .unwrap_or_else(|e| panic!("pcbr --json output was not JSON ({e}):\n{}", self.stdout))
    }
}

/// Run `pcbr <args…>` with cwd = the board's temp dir (so the sibling
/// `board.kicad_pro` is discovered the way pcbr expects). The board file is
/// always [`BOARD`] (`board.kicad_pcb`) in that dir.
pub fn pcbr(board: &Board, args: &[&str]) -> Run {
    let o = Command::new(pcbr_bin())
        .current_dir(board.dir())
        .args(args)
        .output()
        .expect("spawn pcbr");
    Run {
        status: o.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    }
}

/// Convenience: `pcbr <cmd> --board board.kicad_pcb <extra…>`.
pub fn pcbr_board(board: &Board, cmd: &str, extra: &[&str]) -> Run {
    let mut args = vec![cmd, "--board", BOARD];
    args.extend_from_slice(extra);
    pcbr(board, &args)
}

/// `(routed, total)` from `status --json` (top-level `routed`/`connections`).
pub fn routed(board: &Board) -> (i64, i64) {
    let v = pcbr_board(board, "status", &["--json"]).json();
    (
        v["routed"].as_i64().expect("status.routed"),
        v["connections"].as_i64().expect("status.connections"),
    )
}

/// Unconnected count for one net from `status --json` `by_net`. Reads the
/// name-keyed object schema (§6.4: `by_net` is an object keyed by net NAME);
/// falls back to the legacy array-of-rows form so the helper works against
/// either schema.
pub fn net_unconnected(board: &Board, net: &str) -> i64 {
    let v = pcbr_board(board, "status", &["--json"]).json();
    let by_net = &v["by_net"];
    let row = if let Some(obj) = by_net.as_object() {
        obj.get(net)
            .unwrap_or_else(|| panic!("net {net} not in by_net"))
            .clone()
    } else {
        by_net
            .as_array()
            .expect("status.by_net is an array or object")
            .iter()
            .find(|n| n["name"] == net)
            .unwrap_or_else(|| panic!("net {net} not in by_net"))
            .clone()
    };
    row["unconnected"].as_i64().expect("unconnected")
}

/// `conflicts` count via `--json` (`count` field), after a fill is the caller's job.
pub fn conflicts_count(board: &Board) -> i64 {
    let v = pcbr_board(board, "conflicts", &["--json"]).json();
    v["count"].as_i64().unwrap_or_else(|| {
        v["conflicts"].as_array().map(|a| a.len() as i64).unwrap_or(-1)
    })
}
