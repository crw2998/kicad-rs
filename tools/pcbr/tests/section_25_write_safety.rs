//! R4 / J4 — BOARD-WRITE SAFETY AND COPPER HYGIENE (round-3 findings R3-23,
//! R3-05, R3-08, R3-51). A default-run regression target: every test asserts the
//! fixed behaviour and fails on the pre-fix binary.
//!
//! **R3-23.** A still-running background `autoroute` wrote the board it had
//! loaded minutes earlier over 16 committed `route-net` results; pcbr accepted
//! it silently and `history` recorded the clobbering tag with the CURRENT HEAD
//! as its parent — a lineage the bytes never had. The race is reproduced
//! deterministically with a test-only barrier: `PCBR_TEST_BARRIER_BEFORE_WRITE=P`
//! parks a real pcbr process after its compute phase, just before its write
//! (it creates `P.waiting`, then waits for `P` to exist);
//! `PCBR_TEST_BARRIER_HOLDING_LOCK=P` parks it while HOLDING the write lock.
//!
//! **R3-05.** `via` accepted a via inside a footprint keepout, a via whose
//! annular ring was under the fab minimum, and a via punched into another net's
//! power pour, all without a word.
//!
//! **R3-08.** Ripped/backed-out copper left orphan vias and stubs only a full
//! `drc` noticed; there was no sweep. `clean --dangling` is that sweep.
//!
//! **R3-51.** `history` printed a bare `-` for an unmeasured conflict count, and a
//! text-only write dropped the parent's (still valid) copper metrics.
//!
//! Fixture `write_safety`: `power_route` (PWR P1↔P2 at y=100, SIG S1↔S2 at
//! y=110) plus a GND pad G1 (97,116), a PWR pour on F.Cu over (95,97)-(125,103)
//! and GND pours on F.Cu + B.Cu over (95,113)-(125,119), all unfilled.
//!
//! Run: `cargo test -p pcbr --test section_25_write_safety`.

mod common;
use common::*;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

/// Spawn `pcbr <args>` in the board's dir with one extra env var, in the
/// background.
fn spawn_with_env(b: &Board, args: &[&str], key: &str, val: &Path) -> Child {
    Command::new(pcbr_bin())
        .current_dir(b.dir())
        .args(args)
        .env(key, val)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn pcbr")
}

/// Wait (max 120 s) for a parked process to reach its barrier.
fn wait_for(p: &Path) {
    let deadline = Instant::now() + Duration::from_secs(120);
    while !p.exists() {
        assert!(Instant::now() < deadline, "process never reached its barrier ({})", p.display());
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Collect a background run.
fn finish(c: Child) -> Run {
    let o = c.wait_with_output().expect("wait pcbr");
    Run {
        status: o.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    }
}

/// Run `pcbr <args>` with a hard deadline; `None` if it had not finished in
/// time (it is then killed). Used to prove read-only commands are not blocked.
fn run_with_deadline(b: &Board, args: &[&str], secs: u64) -> Option<Run> {
    let mut c = Command::new(pcbr_bin())
        .current_dir(b.dir())
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn pcbr");
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        if c.try_wait().expect("try_wait").is_some() {
            return Some(finish(c));
        }
        if Instant::now() >= deadline {
            let _ = c.kill();
            let _ = c.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn history(b: &Board) -> Value {
    let h = pcbr_board(b, "history", &["--json"]);
    assert!(h.ok(), "history: {}", h.out());
    h.json()
}

fn tags(h: &Value) -> Vec<Value> {
    h["tags"].as_array().cloned().unwrap_or_default()
}

fn barrier(b: &Board, name: &str) -> PathBuf {
    b.dir().join(name)
}

// ---------------------------------------------------------------------------
// R3-23 — stale writers, lineage, and the write lock
// ---------------------------------------------------------------------------

/// The clobber, reproduced: a background `autoroute` loads the board and
/// computes; meanwhile a `route` commits; then the stale `autoroute` writes.
/// CORRECT: the stale write is REFUSED (non-zero, `STALE WRITE REFUSED`, naming
/// the tag it loaded from and the HEAD now), the board is byte-identical to the
/// `route` result, and `history` holds no tag for the refused write — so no tag
/// can claim a parent its bytes did not come from. Pre-fix: `autoroute` exits 0,
/// the route's copper vanishes, and history shows `autoroute parent=<route tag>`.
#[test]
fn stale_background_writer_is_refused_and_first_write_survives() {
    let b = Board::fixture("write_safety");
    // A first write so there is a tag history to point at.
    assert!(pcbr_board(&b, "via", &["--at", "110,116", "--net", "GND"]).ok());
    let loaded_tag = history(&b)["head"].as_str().unwrap().to_string();

    let go = barrier(&b, "go");
    let a = spawn_with_env(
        &b,
        &["autoroute", "--board", BOARD, "--json"],
        "PCBR_TEST_BARRIER_BEFORE_WRITE",
        &go,
    );
    wait_for(&go.with_extension("waiting"));

    // The foreground write that lands while A is still "running".
    let r = pcbr_board(&b, "route", &["--from", "P1.1", "--to", "P2.1", "--json"]);
    assert!(r.ok(), "foreground route: {}", r.out());
    let route_tag = r.json()["tag"].as_str().unwrap().to_string();
    let committed = b.text();

    std::fs::write(&go, "").unwrap();
    let a = finish(a);

    assert!(!a.ok(), "the stale autoroute write must be refused; got exit 0:\n{}", a.out());
    assert!(a.stderr.contains("STALE WRITE REFUSED"), "stderr: {}", a.stderr);
    assert!(a.stderr.contains(&loaded_tag), "must name the tag it loaded from ({loaded_tag}): {}", a.stderr);
    assert!(a.stderr.contains(&route_tag), "must name HEAD now ({route_tag}): {}", a.stderr);
    assert!(a.stderr.contains("restore"), "must say how to recover: {}", a.stderr);
    assert_eq!(b.text(), committed, "the committed route must survive byte-for-byte");

    let h = history(&b);
    assert_eq!(h["head"].as_str(), Some(route_tag.as_str()), "HEAD stays the route's tag");
    for t in tags(&h) {
        assert_ne!(t["op"], "autoroute", "a refused write must mint no tag: {t}");
    }
    // Lineage: the route's tag descends from the via tag it was computed on.
    let head_row = tags(&h).into_iter().find(|t| t["tag"] == route_tag.as_str()).unwrap();
    assert_eq!(head_row["parent"].as_str(), Some(loaded_tag.as_str()), "{head_row}");
}

/// Lineage stays true when the board is edited OUTSIDE pcbr between writes: the
/// next write records an `external-edit` tag holding the bytes it actually
/// started from, and parents itself on that — never on a tag whose bytes it
/// did not derive from. Pre-fix: the write claims the old HEAD as parent.
#[test]
fn external_edit_is_recorded_instead_of_a_false_parent() {
    let b = Board::fixture("write_safety");
    assert!(pcbr_board(&b, "via", &["--at", "110,116", "--net", "GND"]).ok());
    let before = history(&b)["head"].as_str().unwrap().to_string();

    // A hand edit (as KiCad, sed or a pre-fix pcbr would make).
    let edited = b.text().replacen("(thickness 1.6)", "(thickness 1.6) ", 1);
    std::fs::write(&b.path, &edited).unwrap();

    let r = pcbr_board(&b, "via", &["--at", "114,116", "--net", "GND", "--json"]);
    assert!(r.ok(), "{}", r.out());
    let v = r.json();
    let parent = v["parent"].as_str().unwrap().to_string();
    assert_ne!(parent, before, "the write did not derive from {before}'s bytes: {v}");

    let h = history(&b);
    let ext = tags(&h).into_iter().find(|t| t["tag"] == parent.as_str()).expect("parent tag listed");
    assert_eq!(ext["op"], "external-edit", "{ext}");
    assert_eq!(ext["parent"].as_str(), Some(before.as_str()), "{ext}");
    // The external-edit tag is restorable to exactly the hand-edited bytes.
    assert!(pcbr_board(&b, "restore", &[&parent]).ok());
    assert_eq!(b.text(), edited);
}

/// A writer HOLDING the write lock never blocks read-only commands: `status`,
/// `locate`, `dump`, `conflicts` and `history` all finish (well inside a
/// deadline) and succeed. A second WRITER waits for the lock and, with a short
/// `PCBR_LOCK_TIMEOUT_SECS`, gives up with an actionable message and writes
/// nothing. When the first writer is released it completes normally.
#[test]
fn read_only_commands_are_not_blocked_while_a_write_is_in_progress() {
    let b = Board::fixture("write_safety");
    assert!(pcbr_board(&b, "via", &["--at", "110,116", "--net", "GND"]).ok());

    let go = barrier(&b, "hold");
    let a = spawn_with_env(
        &b,
        &["via", "--board", BOARD, "--at", "112,116", "--net", "GND"],
        "PCBR_TEST_BARRIER_HOLDING_LOCK",
        &go,
    );
    wait_for(&go.with_extension("waiting"));
    let held = b.text();

    for args in [
        vec!["status", "--board", BOARD],
        vec!["locate", "--board", BOARD, "--at", "110,116"],
        vec!["dump", "--board", BOARD, "--net", "GND"],
        vec!["conflicts", "--board", BOARD],
        vec!["history", "--board", BOARD],
    ] {
        let r = run_with_deadline(&b, &args, 90)
            .unwrap_or_else(|| panic!("`{}` was BLOCKED by a writer holding the lock", args[0]));
        assert!(r.ok(), "`{}` failed while a write was in progress: {}", args[0], r.out());
        assert!(!r.stderr.contains("waiting for the write lock"), "`{}` waited: {}", args[0], r.stderr);
    }

    // A concurrent writer waits, then gives up cleanly.
    let w = Command::new(pcbr_bin())
        .current_dir(b.dir())
        .args(["via", "--board", BOARD, "--at", "114,116", "--net", "GND"])
        .env("PCBR_LOCK_TIMEOUT_SECS", "1")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&w.stderr);
    assert!(!w.status.success(), "second writer must not proceed while the lock is held");
    assert!(stderr.contains("could not get the write lock"), "stderr: {stderr}");
    assert_eq!(b.text(), held, "the refused second writer wrote nothing");

    std::fs::write(&go, "").unwrap();
    let a = finish(a);
    assert!(a.ok(), "the lock holder completes normally: {}", a.out());
    assert!(b.text().contains("(at 112 116)"), "its via was written");
}

// ---------------------------------------------------------------------------
// R3-05 — the via placement guard
// ---------------------------------------------------------------------------

/// A GND via dropped into the PWR pour is PLACED (a via through another net's
/// plane is routine) but WARNS, naming the pour's net and layer and the hole
/// the refill will clear. Pre-fix: no word at all.
#[test]
fn via_in_a_different_net_pour_warns() {
    let b = Board::fixture("write_safety");
    let r = pcbr_board(&b, "via", &["--at", "110,100", "--net", "GND", "--json"]);
    assert!(r.ok(), "{}", r.out());
    assert_eq!(r.json()["placed"], serde_json::json!(true));
    assert!(r.stderr.contains("WARNING pour-cut"), "stderr: {}", r.stderr);
    assert!(r.stderr.contains("'PWR'") && r.stderr.contains("F.Cu"), "stderr: {}", r.stderr);
}

/// A GND via in the GND pour is stitching: placed, and NOT warned about.
#[test]
fn same_net_stitching_via_in_a_pour_is_placed_silently() {
    let b = Board::fixture("write_safety");
    let r = pcbr_board(&b, "via", &["--at", "110,116", "--net", "GND", "--json"]);
    assert!(r.ok(), "{}", r.out());
    let v = r.json();
    assert_eq!(v["placed"], serde_json::json!(true), "{v}");
    assert!(!r.stderr.contains("WARNING"), "a stitching via must not warn: {}", r.stderr);
    assert!(b.text().contains("(at 110 116)"));
}

/// A via inside U1's antenna keepout (esp32c3's case) is REFUSED with the DRC's
/// own `items_not_allowed` verdict; the board is untouched. `--allow-conflicts`
/// places it anyway, and `drc` then reports exactly that error — guard and
/// `drc` agree. Pre-fix: placed, `conflicts_added 0`, no word.
#[test]
fn via_in_a_footprint_keepout_is_refused() {
    let b = Board::fixture("keepout_probe");
    let before = b.text();
    let r = pcbr_board(&b, "via", &["--at", "40,20", "--net", "X", "--json"]);
    assert_eq!(r.status, 1, "must refuse (exit 1): {}", r.out());
    let v = r.json();
    assert_eq!(v["placed"], serde_json::json!(false), "{v}");
    assert_eq!(v["status"], "refused_rules", "{v}");
    let types: Vec<&str> = v["violations"].as_array().unwrap().iter().filter_map(|x| x["type"].as_str()).collect();
    assert_eq!(types, vec!["items_not_allowed"], "{v}");
    assert!(v["reason"].as_str().unwrap().contains("keepout area of U1"), "{v}");
    assert_eq!(b.text(), before, "refused: nothing written");

    let forced = pcbr_board(&b, "via", &["--at", "40,20", "--net", "X", "--allow-conflicts"]);
    assert!(forced.ok(), "{}", forced.out());
    let d = pcbr_board(&b, "drc", &["--json"]).json();
    assert_eq!(d["by_type"]["items_not_allowed"].as_i64(), Some(1), "drc agrees: {}", d["by_type"]);
}

/// A 0.5/0.25 via (annular 0.125 mm) under a jlcpcb project (min 0.13 mm) is
/// REFUSED with `annular_width` (atmega's case); a legal 0.6/0.3 via is placed.
/// Forcing the bad one in makes `drc` report the same `annular_width` error.
/// Pre-fix: accepted without a word.
#[test]
fn via_below_the_annular_minimum_is_refused() {
    let b = Board::fixture("write_safety");
    assert!(pcbr_board(&b, "rules", &["--fab", "jlcpcb"]).ok());
    let before = b.text();

    let r = pcbr_board(
        &b,
        "via",
        &["--at", "110,106", "--net", "SIG", "--via-size", "0.5", "--via-drill", "0.25", "--json"],
    );
    assert_eq!(r.status, 1, "must refuse: {}", r.out());
    let v = r.json();
    assert_eq!(v["status"], "refused_rules", "{v}");
    let types: Vec<&str> = v["violations"].as_array().unwrap().iter().filter_map(|x| x["type"].as_str()).collect();
    assert_eq!(types, vec!["annular_width"], "{v}");
    assert_eq!(b.text(), before, "refused: nothing written");

    let ok = pcbr_board(
        &b,
        "via",
        &["--at", "110,106", "--net", "SIG", "--via-size", "0.6", "--via-drill", "0.3", "--json"],
    );
    assert!(ok.ok(), "a legal via is placed: {}", ok.out());

    let forced = pcbr_board(
        &b,
        "via",
        &["--at", "104,106", "--net", "SIG", "--via-size", "0.5", "--via-drill", "0.25", "--allow-conflicts"],
    );
    assert!(forced.ok(), "{}", forced.out());
    let d = pcbr_board(&b, "drc", &["--json"]).json();
    assert_eq!(d["by_type"]["annular_width"].as_i64(), Some(1), "drc agrees: {}", d["by_type"]);
}

// ---------------------------------------------------------------------------
// R3-08 — clean --dangling
// ---------------------------------------------------------------------------

/// Build the orphan scenario: a live PWR route, a SIG route with its middle
/// segment removed (two dead-end stubs of two segments each, off S1 and S2), an
/// orphan SIG via, and a GND stitching via in the (unfilled) GND pours.
fn orphan_board() -> Board {
    let b = Board::fixture("write_safety");
    assert!(pcbr_board(&b, "route", &["--from", "P1.1", "--to", "P2.1"]).ok());
    let r = pcbr_board(&b, "route", &["--from", "S1.1", "--to", "S2.1", "--waypoints", "105,107;115,107"]);
    assert!(r.ok(), "{}", r.out());
    // R4/J2 (R3-33): `remove-track` now REFUSES a candidate longer than 1.0 mm
    // without `--force` (an agent deleted a live 20.9 mm trace this way). This
    // scenario deliberately cuts a live conductor to manufacture the orphans, so
    // it is the explicit-override case the flag exists for.
    assert!(pcbr_board(&b, "remove-track", &["--at", "110,107", "--force"]).ok());
    assert!(pcbr_board(&b, "via", &["--at", "110,105", "--net", "SIG"]).ok());
    assert!(pcbr_board(&b, "via", &["--at", "110,116", "--net", "GND"]).ok());
    b
}

fn drc_by_type(b: &Board, key: &str) -> i64 {
    pcbr_board(b, "drc", &["--json"]).json()["by_type"][key].as_i64().unwrap_or(0)
}

/// `--dry-run` lists exactly what would go and writes nothing; its first pass
/// is exactly what `drc` calls dangling (removed + kept). The real run removes
/// the dead-end chains and the orphan via, keeps the stitching via (with a
/// reason) and never touches the live PWR route; afterwards, and after a fill,
/// `drc` reports nothing dangling. Pre-fix: `clean` did not exist.
#[test]
fn clean_dangling_sweeps_orphans_and_agrees_with_drc() {
    let b = orphan_board();
    let drc_dangling = drc_by_type(&b, "track_dangling") + drc_by_type(&b, "via_dangling");
    assert_eq!(drc_dangling, 4, "fixture sanity: 2 stubs + orphan via + unfilled stitch");
    let before = b.text();

    let dry = pcbr_board(&b, "clean", &["--dangling", "--dry-run", "--json"]);
    assert!(dry.ok(), "{}", dry.out());
    let d = dry.json();
    assert_eq!(b.text(), before, "--dry-run writes nothing");
    assert_eq!(d["written"], serde_json::json!(false));
    let items = d["items"].as_array().unwrap();
    let kept = d["kept"].as_array().unwrap();
    let pass1 = items.iter().chain(kept.iter()).filter(|i| i["pass"] == 1).count() as i64;
    assert_eq!(pass1, drc_dangling, "pass 1 == what drc calls dangling: {d}");
    assert_eq!(d["removed"], 5, "4 SIG stub segments + the orphan SIG via: {d}");
    assert!(items.iter().all(|i| i["net"] == "SIG"), "only SIG copper goes: {d}");
    assert_eq!(kept.len(), 1, "{d}");
    assert_eq!(kept[0]["kind"], "via");
    assert_eq!(kept[0]["net"], "GND");
    assert!(kept[0]["reason"].as_str().unwrap().contains("same-net pour"), "{d}");

    let run = pcbr_board(&b, "clean", &["--dangling", "--json"]);
    assert!(run.ok(), "{}", run.out());
    let v = run.json();
    assert_eq!(v["removed"], d["removed"], "the real run removes what the dry run listed");
    assert_eq!(v["items"], d["items"]);
    assert!(v["tag"].is_string(), "an in-place clean mints a tag: {v}");

    assert_eq!(drc_by_type(&b, "track_dangling"), 0);
    let text = b.text();
    assert!(text.contains("(start 100 100)") && text.contains("(end 120 100)"), "live PWR route intact");
    assert!(text.contains("(at 110 116)"), "the stitching via is kept");
    assert!(!text.contains("(at 110 105)"), "the orphan via is gone");

    assert!(pcbr_board(&b, "fill", &[]).ok());
    assert_eq!(drc_by_type(&b, "via_dangling"), 0, "after fill the stitch connects both pours");
    assert_eq!(drc_by_type(&b, "track_dangling"), 0);
}

/// A backed-out route's 0.0258 mm stub lying wholly inside pad S1.1 (trailcam's
/// case): `drc` does not call it dangling, so `--dangling` leaves it and says
/// so; `--pad-stubs` removes it.
#[test]
fn clean_pad_stubs_is_opt_in() {
    let b = Board::fixture("write_safety");
    let text = b.text();
    let t = text.trim_end();
    let stub = "\t(segment\n\t\t(start 100 110)\n\t\t(end 100.0258 110)\n\t\t(width 0.25)\n\t\t(layer \"F.Cu\")\n\t\t(net \"SIG\")\n\t\t(uuid \"5e6b0000-0000-4000-8000-000000000001\")\n\t)\n)\n";
    std::fs::write(&b.path, format!("{}{stub}", &t[..t.len() - 1])).unwrap();
    assert_eq!(drc_by_type(&b, "track_dangling"), 0, "drc does not flag an in-pad stub");

    let v = pcbr_board(&b, "clean", &["--dangling", "--json"]).json();
    assert_eq!(v["removed"], 0, "{v}");
    assert_eq!(v["pad_stubs_not_removed"], 1, "{v}");
    assert!(v["hint"].as_str().unwrap().contains("--pad-stubs"), "{v}");

    let v = pcbr_board(&b, "clean", &["--dangling", "--pad-stubs", "--json"]).json();
    assert_eq!(v["removed"], 1, "{v}");
    assert_eq!(v["items"][0]["kind"], "pad_stub", "{v}");
    assert!(!b.text().contains("100.0258"), "the stub is gone");
}

// ---------------------------------------------------------------------------
// R3-51 — truthful tag metrics
// ---------------------------------------------------------------------------

/// `history` never prints a bare `-`: an unmeasured count reads `unmeasured`
/// (JSON `conflicts_source: "unmeasured"`), a measured one is `measured`.
#[test]
fn history_says_unmeasured_instead_of_a_bare_dash() {
    let b = Board::fixture("write_safety");
    assert!(pcbr_board(&b, "via", &["--at", "110,116", "--net", "GND"]).ok());
    let h = pcbr_board(&b, "history", &[]);
    assert!(h.stdout.contains("conflicts unmeasured"), "{}", h.stdout);
    assert!(!h.stdout.contains("conflicts -"), "{}", h.stdout);
    assert_eq!(tags(&history(&b))[0]["conflicts_source"], "unmeasured");

    assert_eq!(conflicts_count(&b), 0);
    let head = tags(&history(&b))[0].clone();
    assert_eq!(head["conflicts"], 0, "{head}");
    assert_eq!(head["conflicts_source"], "measured", "{head}");
}

/// A text-only write cannot change copper, so its tag CARRIES the parent's
/// measured conflict count (marked carried) — and is therefore verified-clean
/// and pinned against GC, instead of reading as "never verified" (smoke555's
/// `text … conflicts -`). A later measurement replaces the carried value.
#[test]
fn text_write_carries_copper_metrics_and_stays_pinned() {
    let b = Board::fixture("write_safety");
    assert!(pcbr_board(&b, "via", &["--at", "110,116", "--net", "GND"]).ok());
    assert_eq!(conflicts_count(&b), 0);
    let measured = history(&b)["head"].as_str().unwrap().to_string();

    let t = pcbr_board(&b, "text", &["--ref", "G1", "--at", "97,113"]);
    assert!(t.ok(), "{}", t.out());
    let head = tags(&history(&b))[0].clone();
    assert_eq!(head["op"], "text");
    assert_eq!(head["conflicts"], 0, "{head}");
    assert_eq!(head["conflicts_source"], "carried", "{head}");
    assert_eq!(head["carried_from"].as_str(), Some(measured.as_str()), "{head}");
    assert_eq!(head["pinned"], serde_json::json!(true), "verified-clean tags are kept from GC: {head}");
    assert!(pcbr_board(&b, "history", &[]).stdout.contains("conflicts 0(carried)"));

    assert_eq!(conflicts_count(&b), 0);
    assert_eq!(tags(&history(&b))[0]["conflicts_source"], "measured");
}

/// A check whose numbers describe bytes that are no longer the tag's (the board
/// was edited outside pcbr) records NOTHING on that tag — else a stale
/// `conflicts 0` would mark (and GC-protect) a state that was never measured.
#[test]
fn metrics_are_not_recorded_against_a_tag_whose_bytes_changed() {
    let b = Board::fixture("write_safety");
    assert!(pcbr_board(&b, "via", &["--at", "110,116", "--net", "GND"]).ok());
    let edited = b.text().replacen("(thickness 1.6)", "(thickness 1.6) ", 1);
    std::fs::write(&b.path, edited).unwrap();

    let c = pcbr_board(&b, "conflicts", &["--json"]);
    assert!(c.ok(), "{}", c.out());
    assert!(c.stderr.contains("not recorded"), "must say it did not record: {}", c.stderr);
    let head = tags(&history(&b))[0].clone();
    assert_eq!(head["conflicts_source"], "unmeasured", "{head}");
}

/// A SCOPED check is not the board's number: `status --region` (a tile's
/// connections) and `drc --quick` (dimensional checks skipped) record nothing
/// on the tag, so `history` cannot show a tile's `routed 1/1` or a quick
/// `0e` as the whole board's. Pre-fix: both were written onto HEAD.
#[test]
fn scoped_checks_do_not_record_whole_board_metrics() {
    let b = Board::fixture("write_safety");
    assert!(pcbr_board(&b, "via", &["--at", "110,116", "--net", "GND"]).ok());
    assert!(pcbr_board(&b, "status", &["--region", "99,99,121,101"]).ok());
    assert!(pcbr_board(&b, "drc", &["--quick"]).ok());
    let head = tags(&history(&b))[0].clone();
    assert_eq!(head["routed_source"], "unmeasured", "{head}");
    assert!(head["drc_errors"].is_null(), "{head}");

    assert!(pcbr_board(&b, "status", &[]).ok());
    let head = tags(&history(&b))[0].clone();
    assert_eq!(head["routed_source"], "measured", "an unscoped status records: {head}");
}
