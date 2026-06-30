//! Feature tests — `pcbr set-zone-connect` (per-pad ZONE_CONNECTION override).
//!
//! Closes the "DRC detects starved_thermal but pcbr can't remedy it" gap that
//! forced a hand-edit (see `tools/pcbr/PAD_ZONE_CONNECT_PLAN.md`). Unlike the
//! `section_NN` friction repros these assert a SHIPPED feature, so they run by
//! default (not `#[ignore]`d).
//!
//! The `routed` fixture (the rvC trail-cam board) carries a real
//! `starved_thermal` on `U4.2` (GND, F.Cu) whose thermal relief forms only 1 of
//! the required 2 spokes — the exact case the agents hand-edited.

mod common;
use common::*;

/// Count `starved_thermal` violations from `drc --json`.
fn starved_thermal(board: &Board) -> i64 {
    let v = pcbr_board(board, "drc", &["--json"]).json();
    v["violations"]
        .as_array()
        .map(|vs| {
            vs.iter()
                .filter(|it| it["type"] == "starved_thermal")
                .count() as i64
        })
        .unwrap_or(0)
}

/// `set-zone-connect --mode solid` serializes `(zone_connect 2)` and — after a
/// `fill` — clears the pad's `starved_thermal`, with NO hand-edit. This is the
/// primary plan deliverable (§3.1): the targeted remedy KiCad exposes.
#[test]
fn solid_serializes_zone_connect_2_and_clears_starved_thermal() {
    let b = Board::fixture("routed");
    assert_eq!(
        starved_thermal(&b),
        1,
        "fixture sanity: `routed` should carry exactly one starved_thermal (U4.2)"
    );

    let r = pcbr_board(&b, "set-zone-connect", &["--ref", "U4.2", "--mode", "solid"]);
    assert!(r.ok(), "set-zone-connect failed: {}", r.out());
    assert!(
        r.contains("inherited -> solid"),
        "should report the old->new mode; got {}",
        r.out()
    );
    // Exact KiCad ordinal: FULL = 2 (zones.h:46).
    assert!(
        b.text().contains("(zone_connect 2)"),
        "solid must serialize `(zone_connect 2)` on the pad"
    );
    assert!(
        r.contains("fill"),
        "output must remind the user a `fill` is required; got {}",
        r.out()
    );

    // Realise the change, then the starved_thermal is gone.
    let f = pcbr_board(&b, "fill", &[]);
    assert!(f.ok(), "fill failed: {}", f.out());
    assert_eq!(
        starved_thermal(&b),
        0,
        "after solid + fill the U4.2 starved_thermal must be cleared"
    );
}

/// `--mode inherited` REMOVES the local override (no `zone_connect` token),
/// matching KiCad's INHERITED sentinel.
#[test]
fn inherited_removes_the_override() {
    let b = Board::fixture("routed");
    pcbr_board(&b, "set-zone-connect", &["--ref", "U4.2", "--mode", "solid"]);
    assert!(b.text().contains("(zone_connect 2)"), "solid should set the token");

    let r = pcbr_board(&b, "set-zone-connect", &["--ref", "U4.2", "--mode", "inherited"]);
    assert!(r.ok(), "set inherited failed: {}", r.out());
    assert!(
        !b.text().contains("(zone_connect"),
        "inherited must REMOVE the local override (no zone_connect token); board still has one"
    );
}

/// The batch / "Push Pad Properties" form: a `*` glob `--ref U4.*` scoped by
/// `--net GND` sets every matching pad in one call (§3.1 batch form).
#[test]
fn glob_ref_sets_multiple_pads() {
    let b = Board::fixture("routed");
    let v = pcbr_board(
        &b,
        "set-zone-connect",
        &["--ref", "U4.*", "--net", "GND", "--mode", "thermal", "--json"],
    )
    .json();
    let count = v["count"].as_i64().expect("count");
    assert!(
        count > 1,
        "glob `U4.* --net GND` should set MANY pads at once; set {count}"
    );
    // Every reported pad moved to the requested mode.
    for pad in v["pads"].as_array().expect("pads") {
        assert_eq!(pad["new"], "thermal", "each batched pad should be set to thermal");
    }
}

/// The change is tag/restore-able: `undo` (restore the parent = the baseline)
/// returns the board to its pre-edit bytes, removing the override.
#[test]
fn change_is_tag_restoreable() {
    let b = Board::fixture("routed");
    assert!(!b.text().contains("(zone_connect"), "fixture has no override to start");

    pcbr_board(&b, "set-zone-connect", &["--ref", "U4.2", "--mode", "solid"]);
    assert!(b.text().contains("(zone_connect 2)"), "edit should add the override");

    let u = pcbr_board(&b, "undo", &[]);
    assert!(u.ok(), "undo failed: {}", u.out());
    assert!(
        !b.text().contains("(zone_connect"),
        "undo (restore baseline) must remove the override the edit added"
    );
}
