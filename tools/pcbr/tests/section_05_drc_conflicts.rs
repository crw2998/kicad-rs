//! Repro suite — FRICTION CATALOG §5 DRC / CONFLICTS REPORTING.
//! See `scratch/route-jlc/PCBR_AGENT_FRICTION.md`. Each test asserts the CORRECT
//! behaviour, so it fails on today's `pcbr` and passes once the bug is fixed.
//! Run: `cargo test -p pcbr --test section_05_drc_conflicts -- --ignored`.
//!
//! Two catalog items are NOT reproduced as red tests and are documented inline at
//! their slot below:
//!   * §5.7 (no compact/`--limit` output mode) — an output-shaping ergonomic;
//!     reproduced as the minimal assertable proxy (a `--limit` flag should exist).
//!   * §5.8 (redundant short + solder_mask_bridge for one pad pair) — SKIPPED:
//!     `solder_mask_bridge` requires a non-zero `solder_mask_min_width`, which no
//!     pcbr subcommand can set, so the redundancy is not CLI-reproducible without
//!     hand-editing the board/project (observational RULE).

mod common;
use common::*;

/// Shared setup: a deterministic inter-net short on the synthetic `close_nets`
/// board (pads N1@(100,100), N2@(101.1,100)). `close_nets` ships no `.kicad_pro`,
/// so the copper-collision DRC is inert until a clearance>0 rule exists; set one,
/// then drop an N1 via on N2's pad — a genuine `shorting_items` (+ a pad↔pad
/// `clearance`) that `conflicts` keeps and `drc` reports alongside hole noise.
fn shorted_close_nets() -> Board {
    let b = Board::fixture("close_nets");
    let _ = pcbr_board(&b, "netclass", &["--class", "Default", "--clearance", "0.2", "--nets", "N1,N2"]);
    let _ = pcbr_board(&b, "via", &["--at", "101.1,100", "--net", "N1"]);
    b
}

/// §5.1 — `drc` and `conflicts` disagree on how broken the board is (different
/// counts / coverage), with no inline explanation of the relationship. CORRECT:
/// on one board the two surfaces should report a consistent inter-net-conflict
/// count (or each clearly scope what it counts), so an agent need not reconcile
/// two numbers by hand.
///
/// Today, on the shared shorted board, `drc` counts 4 (the short, the pad↔pad
/// clearance, and two `hole_clearance`) while `conflicts` counts 2 (it drops the
/// hole items) — the two surfaces report different totals for the same board.
#[test]
#[ignore = "pcbr bug §5.1: drc and conflicts report different counts on one board"]
fn drc_and_conflicts_agree_on_the_same_board() {
    let b = shorted_close_nets();
    let drc = pcbr_board(&b, "drc", &["--json"]).json();
    let conf = pcbr_board(&b, "conflicts", &["--json"]).json();
    let drc_n = drc["count"].as_i64().expect("drc.count");
    let conf_n = conf["count"].as_i64().expect("conflicts.count");
    assert!(
        drc_n > 0 && conf_n > 0,
        "fixture sanity: both surfaces should see the short (drc {drc_n}, conflicts {conf_n})"
    );
    assert_eq!(
        drc_n, conf_n,
        "drc and conflicts must report the same number of violations for one board \
         (or scope their counts explicitly); drc={drc_n} conflicts={conf_n}. \
         drc={drc} conflicts={conf}"
    );
}

/// §5.2 — `drc` reports a located violation (the catalog's case: `tracks_crossing`)
/// with NO coordinates, nets, or refs — just `[Error] tracks_crossing — Tracks
/// crossing` — making it nearly unactionable. CORRECT: every `drc` violation line
/// should carry a position (and ideally the nets/refs), like `conflicts` does.
///
/// PROXY: the router (PNS) refuses to lay a same-layer crossing, so a real
/// `tracks_crossing` cannot be produced through the CLI on the current binary.
/// But the defect is structural — `drc`'s text formatter (`[sev] type — msg`)
/// emits NO position for ANY violation, and each violation already carries a mm
/// marker position internally. We reproduce that with a deterministic violation
/// (co-located via holes) and assert the line is located; the fix that adds
/// coordinates fixes `tracks_crossing` the same way.
#[test]
#[ignore = "pcbr bug §5.2: drc violation lines carry no @ (x,y) location (proxy for \
            tracks_crossing)"]
fn drc_violation_lines_carry_a_location() {
    let b = Board::fixture("close_nets");
    // Two through vias at the exact same point → a located `holes_co_located`
    // violation (the engine knows its marker position).
    let _ = pcbr_board(&b, "via", &["--at", "100,100", "--net", "N1"]);
    let _ = pcbr_board(&b, "via", &["--at", "100,100", "--net", "N1"]);
    let r = pcbr_board(&b, "drc", &[]);
    assert!(r.contains("holes_co_located"), "fixture sanity: expected the violation; got {}", r.out());
    // Every reported violation line should be locatable: include an `@ (x,y)`.
    let located = r.out().lines().any(|l| l.contains("holes_co_located") && l.contains("@ ("));
    assert!(
        located,
        "drc must report a position for a located violation (like conflicts' `@ (x,y)`); \
         the line had no coordinates: {}",
        r.out()
    );
}

/// §5.3 — `drc --json` omits coordinates: positions come back absent/`None`, so a
/// violation can't be localized from JSON (the agents looped `drc --region …` over
/// guessed boxes to triangulate). CORRECT: each `drc --json` item should carry a
/// position field, just as `conflicts --json` already exposes `at: [{x,y}]`.
#[test]
#[ignore = "pcbr bug §5.3: drc --json items omit any position field"]
fn drc_json_items_include_a_position() {
    let b = shorted_close_nets();
    let v = pcbr_board(&b, "drc", &["--json"]).json();
    let viols = v["violations"].as_array().cloned().unwrap_or_default();
    assert!(!viols.is_empty(), "fixture sanity: expected violations; got {v}");
    // A locatable item must expose SOME position field (a point, or affected
    // items with x/y) — not just {severity,comment,type,message}.
    let has_pos = |it: &serde_json::Value| {
        it.get("at").and_then(|a| a.as_array()).map(|a| !a.is_empty()).unwrap_or(false)
            || it.get("x").is_some()
            || it.get("pos").is_some()
            || it.get("position").is_some()
    };
    assert!(
        viols.iter().all(has_pos),
        "every drc --json violation should carry a position (like conflicts' `at`); \
         items were unlocatable: {v}"
    );
}

/// §5.4 — a "shorting" conflict anchors on a segment endpoint FAR from the true
/// contact point, so the geometry doesn't visibly explain the short (the catalog's
/// 12.3 mm-apart anchors). CORRECT: at least one reported anchor of the shorting
/// item should sit at (near) the true contact point.
///
/// Deterministic repro on `power_route`: a 20 mm PWR track from (100,100) to
/// (120,100) shorted by a SIG via at (119,100). The true contact is (119,100),
/// but `conflicts` anchors the PWR track at its start (100,100) — ~19 mm away.
#[test]
#[ignore = "pcbr bug §5.4: shorting conflict anchors on a far segment endpoint, not \
            the contact point"]
fn shorting_conflict_anchor_is_near_the_contact() {
    let b = Board::fixture("power_route");
    let r = pcbr_board(&b, "route", &["--from", "P1.1", "--to", "P2.1", "--layer", "F.Cu"]);
    assert!(r.contains("CONNECTED"), "fixture sanity: PWR route should lay; got {}", r.out());
    let _ = pcbr_board(&b, "netclass", &["--class", "Default", "--clearance", "0.3", "--nets", "PWR,SIG"]);
    let _ = pcbr_board(&b, "via", &["--at", "119,100", "--net", "SIG"]);

    let v = pcbr_board(&b, "conflicts", &["--json"]).json();
    let contact = (119.0_f64, 100.0_f64);
    // The far net's TRACK anchor is the one that sits at its endpoint, not the
    // contact; assert that specific anchor is near the contact.
    let track_dist = v["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|it| it["type"] == "shorting_items")
        .flat_map(|it| it["at"].as_array().cloned().unwrap_or_default())
        .filter(|a| a["what"].as_str().unwrap_or_default().contains("Track"))
        .filter_map(|a| Some((a["x"].as_f64()?, a["y"].as_f64()?)))
        .map(|(x, y)| ((x - contact.0).powi(2) + (y - contact.1).powi(2)).sqrt())
        .fold(f64::INFINITY, f64::min);
    assert!(
        track_dist.is_finite(),
        "fixture sanity: expected a Track anchor on the shorting conflict; got {v}"
    );
    assert!(
        track_dist <= 1.0,
        "a shorting conflict should anchor the PWR track within ~1 mm of the true \
         contact (119,100); its anchor was {track_dist:.3} mm away (pinned at the \
         track's far-off start endpoint). conflicts: {v}"
    );
}

/// §5.5 — `drc` lumps Warnings into the headline "N violation(s)", hiding the
/// 0-errors fact (rvB-opus: "4 violation(s)" that were all Warnings; rvB-sonnet: a
/// "DRC error" that was a `holes_co_located` Warning). CORRECT: the headline should
/// separate errors from warnings, e.g. "0 error(s), 1 warning(s)".
///
/// Deterministic repro: two co-located vias produce exactly 1 Warning and 0
/// Errors (and `status` agrees: `drc_errors: 0`), yet `drc` prints
/// `drc: 1 violation(s)` — no error/warning split.
#[test]
#[ignore = "pcbr bug §5.5: drc headline lumps warnings into 'N violation(s)', hiding \
            the 0-errors fact"]
fn drc_headline_separates_errors_from_warnings() {
    let b = Board::fixture("close_nets");
    let _ = pcbr_board(&b, "via", &["--at", "100,100", "--net", "N1"]);
    let _ = pcbr_board(&b, "via", &["--at", "100,100", "--net", "N1"]);
    let r = pcbr_board(&b, "drc", &[]);
    // Sanity: this board has 0 errors and 1 warning.
    assert_eq!(net_drc_errors(&b), 0, "fixture sanity: expected 0 DRC errors");
    assert!(r.contains("holes_co_located"), "fixture sanity: expected the warning; got {}", r.out());
    let head = r.out().lines().next().unwrap_or_default().to_lowercase();
    assert!(
        head.contains("error") && head.contains("warning"),
        "the drc headline should distinguish errors from warnings (e.g. \
         '0 error(s), 1 warning(s)'), not lump them into 'N violation(s)'; got: {head:?}"
    );
}

/// §5.6 — routing/pinning produces co-located, exact-duplicate vias
/// (`holes_co_located`, hole-to-hole 0.000 mm) — unmanufacturable drills the
/// agents had to delete with hand-written file surgery. CORRECT: the `via`
/// primitive should not silently leave the board with two vias at the identical
/// coordinate (reject the duplicate, or dedup), so the board stays manufacturable.
///
/// Today, dropping a second via at an existing via's exact `(x,y)` succeeds
/// (exit 0) and the board ends with two identical `(via (at X Y) …)` blocks.
#[test]
#[ignore = "pcbr bug §5.6: a second via at an existing via's exact point commits a \
            duplicate drill silently"]
fn via_does_not_leave_exact_duplicate_drills() {
    let b = Board::fixture("close_nets");
    let _ = pcbr_board(&b, "via", &["--at", "100.5,100", "--net", "N1"]);
    // A second via at the exact same coordinate must not silently produce a
    // duplicate drill — reject it (non-zero) or dedup it.
    let second = pcbr_board(&b, "via", &["--at", "100.5,100", "--net", "N1"]);

    // Count vias sitting at the identical (at …) coordinate. Each `(via …)`
    // block has exactly one `(at X Y)`; an exact-duplicate drill shows up as two
    // `(via` blocks whose following `(at` line is the same coordinate.
    let text = b.text();
    let dup = text
        .match_indices("(via")
        .filter(|&(i, _)| {
            text[i..]
                .split_once("(at ")
                .map(|(_, rest)| rest.trim_start().starts_with("100.5 100"))
                .unwrap_or(false)
        })
        .count();
    assert!(
        dup < 2,
        "two through vias at the exact same point are an unmanufacturable duplicate \
         drill; `via` should reject or dedup the second placement (it exited {} and \
         left {dup} co-located vias). second via said: {}",
        second.status,
        second.out()
    );
}

/// §5.7 — conflict/DRC detail output is multi-line per item with no compact /
/// `--limit` mode, so agents piped `head -N` + `grep` to read the blocks. CORRECT:
/// a `--limit N` (or compact) mode should exist to cap the detail rows.
///
/// PROXY (output-shaping ergonomic, not a behavioural bug): the minimal assertable
/// surface is that the flag is recognised. Today `conflicts --limit N` errors with
/// `unknown flag --limit`.
#[test]
#[ignore = "pcbr bug §5.7: no --limit/compact mode for conflicts/drc detail output"]
fn conflicts_supports_a_limit_flag() {
    let b = shorted_close_nets();
    let r = pcbr_board(&b, "conflicts", &["--limit", "1"]);
    assert!(
        r.ok(),
        "`conflicts --limit N` should cap the detail rows, not error 'unknown flag'; got: {}",
        r.out()
    );
}

/// §5.8 — SKIPPED (observational RULE). The catalog item: the same pad pair is
/// reported redundantly as BOTH `shorting_items` and `solder_mask_bridge`,
/// inflating the count. This is NOT reproducible through the CLI on the current
/// binary: `solder_mask_bridge` only fires when mask apertures collide within a
/// non-zero `solder_mask_min_width`, and NO pcbr subcommand writes that field
/// (the fixtures set `pad_to_mask_clearance 0`, masks coincide with copper, and
/// `netclass` only edits net-class clearance/width/via data — not the project's
/// `rules/solder_mask_min_width`). So a `solder_mask_bridge` cannot be produced
/// without hand-editing the board/project, which the harness forbids. Documented
/// here rather than faked; no red test.
#[test]
#[ignore = "§5.8: not CLI-reproducible (solder_mask_min_width unsettable) — skipped, \
            see doc-comment"]
fn redundant_short_and_mask_bridge_for_one_pad_pair() {
    // Intentionally empty: see the doc-comment above for why §5.8 is skipped.
}

/// Number of `Error`-severity DRC violations from `status --json` (`drc_errors`),
/// used by §5.5 to assert the board really has 0 errors.
fn net_drc_errors(b: &Board) -> i64 {
    pcbr_board(b, "status", &["--json"]).json()["drc_errors"]
        .as_i64()
        .expect("status.drc_errors")
}
