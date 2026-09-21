//! R6 — ROUTER OBSERVABILITY, AND THE DETOUR FLAG THAT LIED BY OMISSION.
//!
//! Round-5 findings, each reproduced on a synthetic fixture so one test is a
//! handful of router passes rather than a whole board:
//!
//! * **R6-01** `excessive_detours` / `detour_excessive` needed ratio >= 2.0 AND
//!   +3 mm. The ratio is SCALE-FREE, so a long connection can waste an enormous
//!   amount of copper and stay under it: the round-5 autoroute agent measured
//!   trailcam's worst camera wrap at **103.0 mm laid for pads 51.6 mm apart —
//!   +51 mm of copper — at 1.996x, with `excessive_detours: 0`**. An agent
//!   gating on that counter would have passed a board full of wraps. There is
//!   now a second way in: +20 mm (`DETOUR_FLAG_ABS_EXCESS_MM`) of copper at
//!   1.35x or more, whatever the ratio. This is the FLAG (reporting), not the
//!   `--max-detour` BUDGET (refusal), which is unchanged at 3.0.
//! * **R6-02** `route` had no `--progress` and no `--timeout`. Four `route`
//!   calls on the round-4 atmega328p ran past 100–110 s and the agent killed
//!   them with an external `timeout`; `autoroute` has had `--progress`
//!   explicitly "so a slow pass can be told from a hung one" since R3-39.
//! * **R6-03** `--progress` was stderr-only. Our writes ARE flushed per line
//!   (`route::progress_write`), so the 13 blind minutes a round-4 agent spent
//!   came from the CONSUMER — `2>&1 | python3 -c 'json.load(sys.stdin)…'`
//!   reads stdin to EOF before printing anything. `--progress-file FILE` is
//!   the way out, and `progress_file_is_written_live` pins the flushing.
//! * **R6-04** `route-net` shares `Policy::default()`, so it locks copper like
//!   `autoroute`; R4-08 gave `autoroute` a `--no-lock` and `route-net` got only
//!   a cross-reference.
//! * **R6-05** `autoroute::layer_orientation()` was a workaround for a
//!   `route.rs` cross-layer via-placement bug that round 5 fixed. Removed; the
//!   two tests at the bottom are BEHAVIOUR PINS (they pass before and after —
//!   that is the point: the copper must not move).
//!
//! The `long_wrap` fixture:
//!
//! ```text
//!   x=45, y=24..145   a LOCKED F.Cu wall of net WALLX
//!   J1.1 (20,60) --- J2.1 (70,60)   net LONGWRAP, 50.0 mm apart
//!        the only F.Cu path is round the TOP of the wall: 93.767 mm = 1.875x,
//!        +43.8 mm -- the trailcam shape (103.0 mm for 51.6 mm, 1.996x) in
//!        miniature: a LONG connection wasting a LOT of copper UNDER 2.0x
//!   J3.1 (55,30) --- J4.1 (115,30)  net CLEARRUN, 60.0 mm apart
//!        clear of the wall: 60.000 mm = 1.000x -- the control. A long
//!        connection routed WELL must not be flagged for being long
//!   A1.1 (20,16) --- J5.1 (90,16)   net XLAYER, 70.0 mm apart
//!        A1 is F.Cu-only SMD, J5 is a through-hole pad on *.Cu -- the
//!        SMD -> through-hole shape `route --layer In1.Cu` used to get wrong
//! ```
//!
//! Every R6-01..R6-04 test here FAILS against a `pcbr` built before this wave:
//!
//! ```text
//! PCBR_BIN=/path/to/old/pcbr cargo test -p pcbr --test section_37_router_observability
//! ```
//!
//! Run: `cargo test -p pcbr --test section_37_router_observability`.

mod common;
use common::*;

use std::io::Read;

/// Keep the detour tests about the DETOUR, not about the escape hatches.
const ONE_PASS: [&str; 6] = ["--dip-layers", "0", "--alt-pairs", "0", "--rip-up", "0"];

fn f(v: &serde_json::Value, k: &str) -> f64 {
    v[k].as_f64().unwrap_or_else(|| panic!("`{k}` is not a number in {v}"))
}

// ---------------------------------------------------------------------------
// R6-01 — the flag can now see a LONG, LOW-RATIO wrap.
// ---------------------------------------------------------------------------

/// **The test that matters.** `LONGWRAP` is trailcam's worst camera wrap in
/// miniature: 93.767 mm of copper laid for pads 50.000 mm apart. At 1.875x it
/// is UNDER the 2.0x ratio rule and always was — the old flag reported
/// `detour_excessive: false` for +43.8 mm of wasted copper, which is what made
/// `excessive_detours` useless as a gate on exactly the boards where wrapping
/// costs the most.
///
/// Measured before/after on this fixture:
/// ```text
/// pcbr-before: connected 93.767 straight 50.0 ratio 1.8753 excessive False
/// pcbr-after : connected 93.767 straight 50.0 ratio 1.8753 excessive True
/// ```
#[test]
fn a_long_low_ratio_wrap_is_flagged() {
    let b = Board::fixture("long_wrap");
    let v = pcbr_board(&b, "route", &["--from", "J1.1", "--to", "J2.1", "--json"]).json();
    assert_eq!(v["status"], "connected", "fixture sanity: the wrap must route: {v}");

    // Fixture sanity: this is the LOW-RATIO case. If the router ever gets worse
    // and pushes it over 2.0 the old rule would catch it and the test would
    // pass for the wrong reason — so fail loudly here instead.
    let ratio = f(&v, "detour_ratio");
    let (len, straight) = (f(&v, "length_mm"), f(&v, "straight_mm"));
    assert!(
        ratio < 2.0,
        "fixture sanity: this wrap must stay UNDER the 2.0x ratio rule, else the test \
         proves nothing; got {ratio} ({len} mm for {straight} mm)"
    );
    assert!(
        len - straight >= 20.0,
        "fixture sanity: the wrap must waste >= 20 mm of copper; got +{} mm",
        len - straight
    );

    assert_eq!(
        v["detour_excessive"],
        serde_json::json!(true),
        "a {ratio:.3}x wrap that wastes +{:.1} mm of copper must be FLAGGED — the ratio rule \
         alone is blind to long connections (trailcam: 103.0 mm for 51.6 mm at 1.996x, \
         excessive_detours: 0): {v}",
        len - straight
    );
}

/// The text form flags it too, and says WHICH rule fired — the two mean
/// different things to an agent reading the line (a short link that went round
/// the houses, vs a long link quietly wasting tens of mm at a modest ratio).
#[test]
fn the_text_warning_names_the_absolute_rule() {
    let b = Board::fixture("long_wrap");
    let r = pcbr_board(&b, "route", &["--from", "J1.1", "--to", "J2.1"]);
    let out = r.out();
    assert!(out.contains("EGREGIOUS DETOUR"), "the wrap must be flagged in text: {out}");
    assert!(
        out.contains("REGARDLESS of ratio"),
        "the warning must say the ABSOLUTE rule fired (not the 2.0x one): {out}"
    );
    assert!(
        out.contains("+20 mm of copper"),
        "…and name the threshold that fired: {out}"
    );
}

/// **Guard — green before and after, deliberately.** The other half of R6-01,
/// and the reason the threshold is 20 mm and not 10: a LONG
/// connection routed WELL must not be flagged for being long. `CLEARRUN` is
/// 60.0 mm of copper for pads 60.0 mm apart — longer than the wrap's
/// straight-line distance, and perfect.
///
/// Calibration (measured over 98 real routed connections; see the constant's
/// doc in `route.rs` and the R6 hand-back): the same trailcam camera bus routed
/// WELL on an empty inner layer wasted at most 13.6 mm on any one of its 20
/// connections at 1.02x–1.33x. Without the 1.35x floor, a 10 mm threshold would
/// flag 6 of those 98 — CAM_PCLK (71.2 mm for 57.6 mm, 1.24x), CAM_HREF and
/// CAM_D4 among them, all from that good route. With the floor, +15/+20/+25 mm
/// all pick out exactly the same two genuine wraps.
#[test]
fn a_long_efficient_route_is_not_flagged() {
    let b = Board::fixture("long_wrap");
    let v = pcbr_board(&b, "route", &["--from", "J3.1", "--to", "J4.1", "--json"]).json();
    assert_eq!(v["status"], "connected", "fixture sanity: {v}");
    assert!(f(&v, "straight_mm") > 50.0, "fixture sanity: this is a LONG connection: {v}");
    assert_eq!(
        v["detour_excessive"],
        serde_json::json!(false),
        "a long connection routed at {:.3}x must NOT be flagged — a rule that fires on \
         every board is as useless as one that never fires: {v}",
        f(&v, "detour_ratio")
    );
}

/// The same wrap through `autoroute`'s report: it must now be COUNTED in
/// `excessive_detours` (and in the `detour` block's `excessive_kept`), which is
/// the number a round-5 agent was warned not to gate on. `--max-detour off`
/// keeps the wrap so there is a kept row to count; the budget itself is
/// unchanged (3.0) and this wrap is under it either way.
#[test]
fn autoroute_counts_the_long_wrap_in_excessive_detours() {
    let b = Board::fixture("long_wrap");
    let mut args = vec!["--nets", "LONGWRAP", "--max-detour", "off", "--json"];
    args.extend_from_slice(&ONE_PASS);
    let v = pcbr_board(&b, "autoroute", &args).json();
    assert_eq!(v["connected"], 1, "fixture sanity: the wrap must be kept: {v}");
    let row = &v["results"][0];
    assert!(
        f(row, "detour_ratio") < 2.0,
        "fixture sanity: still the LOW-RATIO case in the batch path: {row}"
    );
    assert_eq!(
        v["excessive_detours"], 1,
        "the pass must COUNT the long wrap it kept: {v}"
    );
    assert_eq!(
        v["detour"]["excessive_kept"], 1,
        "…and the detour block must agree: {v}"
    );
    assert_eq!(
        row["detour_excessive"],
        serde_json::json!(true),
        "the row itself carries the flag: {row}"
    );
}

/// **Guard — green before and after, deliberately.** The FLAG moved; the
/// BUDGET did not. Round 5 deliberately set `autoroute`'s
/// refusal budget to `route`'s 3.0 so the two commands agree on the same
/// geometry, and a flag change must not quietly start refusing routes. This
/// 1.875x wrap is flagged AND kept.
#[test]
fn the_refusal_budget_is_unchanged_by_the_new_flag() {
    let b = Board::fixture("long_wrap");
    let v = pcbr_board(&b, "route", &["--from", "J1.1", "--to", "J2.1", "--json"]).json();
    assert_eq!(v["status"], "connected", "a flagged-but-under-budget route is still KEPT: {v}");
    assert!(v["copper_added"].as_bool().unwrap_or(false), "…and its copper is committed: {v}");

    let b2 = Board::fixture("long_wrap");
    let mut args = vec!["--nets", "LONGWRAP", "--json"];
    args.extend_from_slice(&ONE_PASS);
    let v2 = pcbr_board(&b2, "autoroute", &args).json();
    assert_eq!(f(&v2["detour"], "max"), 3.0, "the default budget is still 3.0: {v2}");
    assert_eq!(v2["skipped_detour"], 0, "a 1.875x route is under the 3.0 budget: {v2}");
    assert_eq!(v2["connected"], 1, "…so it is kept: {v2}");
}

// ---------------------------------------------------------------------------
// R6-02 — `route --progress` and `route --timeout`.
// ---------------------------------------------------------------------------

/// R6-02. `autoroute` has had `--progress` since R3-39, explicitly "so a slow
/// pass can be told from a hung one"; `route` had nothing — and a single route
/// can now be slow for a good reason (R3-14's escape retry costs up to 6 extra
/// PNS attempts on a miss). One line per ATTEMPT, on stderr, stdout untouched.
#[test]
fn route_has_a_progress_flag() {
    let b = Board::fixture("long_wrap");
    let r = pcbr_board(
        &b,
        "route",
        &["--from", "J1.1", "--to", "J2.1", "--progress", "--json"],
    );
    assert!(r.ok(), "the route must still succeed: {}", r.out());
    assert!(
        r.stderr.contains("progress route J1.1 -> J2.1"),
        "--progress must announce the route it is starting: {:?}",
        r.stderr
    );
    assert!(
        r.stderr.contains("progress attempt forward"),
        "…and one line per routing attempt: {:?}",
        r.stderr
    );
    assert!(
        r.stderr.contains("progress done: connected"),
        "…and the verdict: {:?}",
        r.stderr
    );
    // stdout stays clean for --json.
    assert_eq!(
        r.json()["status"],
        "connected",
        "--progress must not contaminate stdout: {:?}",
        r.stdout
    );
}

/// R6-02. Four round-4 `route` calls ran past 100–110 s and the agent killed
/// them with an external `timeout`. The fixture route below takes ~75 s on this
/// box, so a 1 s budget fires deterministically. Nothing is written (the board
/// is committed only when the route completes), and the exit code is 124 — the
/// code `timeout(1)` uses, which is what agents were wrapping this in.
#[test]
fn route_has_a_timeout() {
    let b = Board::fixture("partial");
    let before = b.text();
    let r = pcbr_board(
        &b,
        "route",
        &["--from", "U3.29", "--to", "U4.11", "--timeout", "1", "--json"],
    );
    assert_eq!(
        r.status, 124,
        "a timed-out route must exit 124 (as `timeout(1)` does); got {} — {}",
        r.status,
        r.out()
    );
    assert!(r.stderr.contains("TIMED OUT"), "…and say so on stderr: {:?}", r.stderr);
    assert!(
        r.stderr.contains("Nothing was written"),
        "…and say the board is untouched: {:?}",
        r.stderr
    );
    assert_eq!(b.text(), before, "a timed-out route must not change the board file");
    assert_eq!(
        r.json()["status"],
        "timeout",
        "--json must still produce a parseable object: {:?}",
        r.stdout
    );
}

/// A timeout the route beats is invisible: the flag must not change a normal
/// route's outcome.
#[test]
fn a_timeout_the_route_beats_changes_nothing() {
    let b = Board::fixture("long_wrap");
    let v = pcbr_board(
        &b,
        "route",
        &["--from", "J1.1", "--to", "J2.1", "--timeout", "600", "--json"],
    )
    .json();
    assert_eq!(v["status"], "connected", "{v}");
    assert!((f(&v, "length_mm") - 93.767).abs() < 0.01, "same copper as without it: {v}");
}

// ---------------------------------------------------------------------------
// R6-03 — `--progress-file`, and the flushing question.
// ---------------------------------------------------------------------------

/// R6-03. `--progress` was stderr-only; a round-4 agent merged it into a pipe
/// (`2>&1 | python3 …`) whose consumer reads stdin to EOF, and watched a
/// 13-minute pass in silence. `--progress-file FILE` gives the lines their own
/// destination — not stdout (which `--json` owns) and not stderr (which gets
/// merged).
#[test]
fn route_and_autoroute_take_a_progress_file() {
    let b = Board::fixture("long_wrap");
    let r = pcbr_board(
        &b,
        "route",
        &["--from", "J1.1", "--to", "J2.1", "--progress-file", "p.txt", "--json"],
    );
    assert!(r.ok(), "{}", r.out());
    let p = std::fs::read_to_string(b.dir().join("p.txt")).expect("progress file written");
    assert!(p.contains("progress route J1.1 -> J2.1"), "the file holds the lines: {p:?}");
    assert!(p.contains("progress done: connected"), "…all of them: {p:?}");
    // …and they are NOT also on stderr, which is the whole point.
    assert!(
        !r.stderr.contains("progress "),
        "--progress-file must move the lines OFF stderr: {:?}",
        r.stderr
    );
    assert_eq!(r.json()["status"], "connected", "stdout stays clean: {:?}", r.stdout);

    // Same flag on autoroute, where it also catches the start-of-pass banner.
    let b2 = Board::fixture("long_wrap");
    let mut args = vec!["--nets", "LONGWRAP", "--progress-file", "ap.txt", "--json"];
    args.extend_from_slice(&ONE_PASS);
    let r2 = pcbr_board(&b2, "autoroute", &args);
    assert!(r2.ok(), "{}", r2.out());
    let ap = std::fs::read_to_string(b2.dir().join("ap.txt")).expect("autoroute progress file");
    assert!(ap.contains("starting pass"), "the banner goes to the file too: {ap:?}");
    assert!(ap.contains("progress "), "…and the per-connection lines: {ap:?}");
    assert!(!r2.stderr.contains("starting pass"), "…not to stderr: {:?}", r2.stderr);
}

/// R6-03, the part that was WORTH CHECKING rather than fixing: are our progress
/// writes actually flushed per line? They are — `route::progress_write` does one
/// `write` + `flush` per line and Rust's `Stderr` is unbuffered — so the 13
/// blind minutes were the consumer's pipe, not us.
///
/// This pins it: start a route that takes ~75 s, and read its progress FILE
/// while the process is still running. If anything were buffered until exit the
/// file would still be empty.
#[test]
fn progress_file_is_written_live() {
    let b = Board::fixture("partial");
    let mut child = std::process::Command::new(pcbr_bin())
        .current_dir(b.dir())
        .args([
            "route", "--board", BOARD, "--from", "U3.29", "--to", "U4.11", "--progress-file",
            "live.txt", "--json",
        ])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn pcbr");

    let path = b.dir().join("live.txt");
    let mut seen = String::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::time::Instant::now() < deadline {
        if child.try_wait().ok().flatten().is_some() {
            break; // it finished; whatever is in the file is the whole of it
        }
        if let Ok(mut f) = std::fs::File::open(&path) {
            seen.clear();
            let _ = f.read_to_string(&mut seen);
            if seen.contains("progress route") {
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        seen.contains("progress route U3.29 -> U4.11"),
        "the progress line must reach the file WHILE the route runs (it is flushed per \
         line); the file held {seen:?}"
    );
}

// ---------------------------------------------------------------------------
// R6-04 — `route-net --no-lock`.
// ---------------------------------------------------------------------------

/// R6-04. `route-net` shares `Policy::default()`, so it LOCKS every piece of
/// copper it commits exactly as `autoroute` does. R4-08 gave `autoroute` a
/// `--no-lock`; `route-net` got only a cross-reference to it in the help, so
/// the only way out of the locks was `pcbr freeze --thaw` afterwards. Before
/// this fix the flag was rejected as unknown.
#[test]
fn route_net_takes_no_lock() {
    // Default: it locks, and says how many pieces.
    let b = Board::fixture("power_route");
    let before = b.text().matches("(locked yes)").count();
    let v = pcbr_board(&b, "route-net", &["--net", "PWR", "--json"]).json();
    assert_eq!(v["connected"], 1, "fixture sanity: PWR must route: {v}");
    assert!(
        v["locked"].as_u64().unwrap_or(0) > 0,
        "route-net locks what it commits (the documented default): {v}"
    );
    assert!(
        b.text().matches("(locked yes)").count() > before,
        "…and the locks are on the written board"
    );

    // --no-lock commits the same connection unlocked.
    let b2 = Board::fixture("power_route");
    let before2 = b2.text().matches("(locked yes)").count();
    let r2 = pcbr_board(&b2, "route-net", &["--net", "PWR", "--no-lock", "--json"]);
    assert!(r2.ok(), "`route-net --no-lock` must be accepted: {}", r2.out());
    let v2 = r2.json();
    assert_eq!(v2["connected"], 1, "--no-lock must not change WHAT is routed: {v2}");
    assert_eq!(v2["locked"], 0, "--no-lock locks nothing: {v2}");
    assert_eq!(
        b2.text().matches("(locked yes)").count(),
        before2,
        "…and adds no `(locked yes)` to the board"
    );
}

// ---------------------------------------------------------------------------
// R6-05 — the removed workaround. BEHAVIOUR PINS (they pass before AND after).
// ---------------------------------------------------------------------------

/// R6-05 — **behaviour pin, deliberately green both ways.** R4-02 added
/// `autoroute::layer_orientation()` to pre-swap the pad pair, because
/// `route.rs` placed a cross-layer via beside the wrong pad and the copper
/// landed on the pad's layer instead of the requested one. Round 5 fixed the
/// cause; this pins the outcome so the removal is visibly a no-op.
///
/// Measured on this fixture, `route --from A1.1 --to J5.1 --layer In1.Cu`
/// (A1 = F.Cu-only SMD, J5 = through-hole on `*.Cu`):
/// ```text
/// pcbr-before (workaround present): 70.0 mm, F.Cu->In1.Cu, 1 via — In1.Cu 69.00 mm
/// pcbr-after  (workaround removed): 70.0 mm, F.Cu->In1.Cu, 1 via — In1.Cu 69.00 mm
/// ```
#[test]
fn route_puts_the_bulk_of_a_cross_layer_run_on_the_requested_layer() {
    let b = Board::fixture("long_wrap");
    let v = pcbr_board(
        &b,
        "route",
        &["--from", "A1.1", "--to", "J5.1", "--layer", "In1.Cu", "--json"],
    )
    .json();
    assert_eq!(v["status"], "connected", "{v}");
    assert_eq!(v["vias"], 1, "an SMD -> through-hole cross-layer route plants one via: {v}");
    let inner = inner_copper_mm(&b.text(), "In1.Cu");
    assert!(
        inner > 0.8 * f(&v, "length_mm"),
        "the BULK of the run must be on the requested layer, not a stub: {inner:.3} mm on \
         In1.Cu of {:.3} mm routed",
        f(&v, "length_mm")
    );
}

/// R6-05 — **behaviour pin, deliberately green both ways.** The same shape
/// through `attempt_edge`, which is where `layer_orientation` was called.
/// Measured: `autoroute --nets XLAYER --layer In1.Cu` lands 69.00 mm on In1.Cu
/// with one via both before and after the removal (the reported `layer` string
/// flips from `In1.Cu->F.Cu` to `F.Cu->In1.Cu` because the pads are no longer
/// pre-swapped — same copper, named from the pad order the caller gave).
#[test]
fn autoroute_still_lands_copper_on_the_requested_layer() {
    let b = Board::fixture("long_wrap");
    let v = pcbr_board(
        &b,
        "autoroute",
        &["--nets", "XLAYER", "--layer", "In1.Cu", "--json"],
    )
    .json();
    assert_eq!(v["connected"], 1, "XLAYER must route: {v}");
    let row = &v["results"][0];
    assert!(row["layer"].as_str().unwrap_or("").contains("In1.Cu"), "{row}");
    let inner = inner_copper_mm(&b.text(), "In1.Cu");
    assert!(
        inner > 0.8 * f(row, "length_mm"),
        "the bulk of the run must be on In1.Cu; got {inner:.3} mm of {:.3} mm",
        f(row, "length_mm")
    );
}

/// Total track length on one layer, straight from the board file (the fixture's
/// only other copper is a locked F.Cu wall, so this needs no net filtering).
fn inner_copper_mm(text: &str, layer: &str) -> f64 {
    let mut total = 0.0;
    for block in text.split("(segment").skip(1) {
        let end = block.find("(uuid").unwrap_or(block.len());
        let block = &block[..end];
        if !block.contains(&format!("(layer \"{layer}\")")) {
            continue;
        }
        let num = |tag: &str| -> Option<(f64, f64)> {
            let s = block.find(tag)? + tag.len();
            let rest = &block[s..];
            let close = rest.find(')')?;
            let mut it = rest[..close].split_whitespace();
            Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
        };
        if let (Some(a), Some(b)) = (num("(start "), num("(end ")) {
            total += ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        }
    }
    total
}
