//! Repro suite — FRICTION CATALOG §9 PERFORMANCE / HARNESS / BACKGROUNDING.
//! See `scratch/route-jlc/PCBR_AGENT_FRICTION.md`. Each *real* test asserts the
//! CORRECT behaviour, so it fails on today's `pcbr` and passes once the bug is
//! fixed. Run: `cargo test -p pcbr --test section_09_performance_harness -- --ignored`.
//!
//! §9 is mostly a HARNESS / observability theme, not a crisp pcbr API contract.
//! Per the README RULE for observational items, each item below is either a
//! crisp assertable PROXY (the missing observability/incremental capability) or
//! a documented SKIP with a note (so it is NOT counted as a reproduction and is
//! never faked with a hardcoded panic).

mod common;
use common::*;

/// §9.1 — Long `pcbr` runs (autoroute, fill-heavy loops) get auto-backgrounded by
/// the harness and their stdout lands EMPTY until exit: pcbr emits a single
/// end-of-run summary line with no incremental/streamed progress, so a slow run
/// is unobservable while in flight (agents flew blind, polled `ps`, re-ran).
///
/// Timing a stream is flaky, so the crisp non-flaky PROXY is the missing
/// observability surface: `autoroute --progress` (an opt-in progress/streaming
/// flag) should exist so a long run can be observed mid-flight instead of only
/// at exit. CORRECT: the flag is accepted (exit 0). Today it errors
/// `unknown flag --progress` (exit 2).
#[test]
#[ignore = "pcbr bug §9.1: autoroute has no --progress; slow runs emit nothing until exit"]
fn autoroute_supports_incremental_progress() {
    let b = Board::fixture("partial");
    let r = pcbr_board(&b, "autoroute", &["--nets", "SD_CMD", "--progress"]);
    assert!(
        r.ok(),
        "`autoroute --progress` should stream per-connection progress so a \
         backgrounded run is observable before exit; got exit {} / {}",
        r.status,
        r.out()
    );
}

/// §9.2 — `fill` is the dominant per-iteration latency: every accepted route
/// forces a whole-board re-pour of two zones (~3000-point polygons), ~80+ times
/// per run, because there is no incremental / region / single-net fill.
///
/// A wall-clock timing test is flaky, so the crisp PROXY is the missing
/// capability: `fill` should accept a `--region x0,y0,x1,y1` (or `--net`) scope
/// so only the affected pour is recomputed after a local edit. CORRECT: a scoped
/// fill is accepted (exit 0). Today `fill` only knows `--board/--json/--out`, so
/// `--region` errors `unknown flag --region` (exit 2) — there is no incremental fill.
#[test]
#[ignore = "pcbr bug §9.2: fill has no incremental/region scope (whole-board re-pour every time)"]
fn fill_supports_region_scope() {
    let b = Board::fixture("routed");
    let r = pcbr_board(&b, "fill", &["--region", "0,0,30,30"]);
    assert!(
        r.ok(),
        "`fill --region` should re-pour only the affected tile (incremental fill), \
         not force a whole-board 2-zone re-pour every iteration; got exit {} / {}",
        r.status,
        r.out()
    );
}

/// §9.3 — Whole-board `autoroute` pegs one core for minutes and the agents ran a
/// DEBUG (not release) binary, which worsened it.
///
/// SKIPPED (observational, not a pcbr API bug): this is a build-profile / wall-
/// clock perf observation, not a behaviour the CLI contract can assert. A timing
/// assertion would be flaky and machine-dependent, and "use a release build" is
/// an operational fix, not a code defect. No test reproduces it; documented here
/// so the catalog item is accounted for. (See §9.1/§9.2 for the assertable
/// observability/incremental proxies that DO have tests.)
#[test]
#[ignore = "SKIP §9.3: debug-build CPU/wall-clock perf is observational, not a pcbr API contract"]
fn perf_debug_build_skip() {
    // Intentionally empty: documented skip, NOT a reproduction (no assertion to fake).
}

/// §9.4 — The agent harness blocked `sleep 30 && ps …`, forcing a Monitor/until-loop.
///
/// SKIPPED (not pcbr at all): this is purely a property of the agent *harness*
/// (a blocked shell pattern), with no `pcbr` behaviour involved. There is nothing
/// in the CLI to assert. Documented here so the catalog item is accounted for.
#[test]
#[ignore = "SKIP §9.4: blocked `sleep` is an agent-harness shell concern, not pcbr"]
fn harness_blocked_sleep_skip() {
    // Intentionally empty: documented skip, NOT a reproduction.
}
