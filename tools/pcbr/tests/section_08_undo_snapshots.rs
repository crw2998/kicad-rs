//! Repro suite — FRICTION CATALOG §8 UNDO / SNAPSHOTS.
//! See `scratch/route-jlc/PCBR_AGENT_FRICTION.md`. Each test asserts the CORRECT
//! behaviour, so it fails on today's `pcbr` and passes once the bug is fixed.
//! Run: `cargo test -p pcbr --test section_08_undo_snapshots -- --ignored`.
//!
//! Several §8 items were FIXED this session and are EXCLUDED (no failing test —
//! verified against the current binary):
//!
//! - §8.1 (undo lands on a `fill` snapshot, not the pre-route state) — EXCLUDED:
//!   already fixed. `fill` no longer snapshots. Verified: rip SD_CMD → fill →
//!   `undo` restores the pre-rip board (the message even says
//!   `restored … from 0000-rip.kicad_pcb`) and status returns to 101/101. Undo
//!   now lands on the mutation snapshot, never a fill.
//!
//! - §8.2 (a failed / COMMITTED_NOT_CONNECTED route writes a snapshot, so a later
//!   `undo` eats TWO routes) — EXCLUDED: already fixed. A non-completing route is
//!   a no-op. Verified on `power_route`: after two good routes, a
//!   COMMITTED_NOT_CONNECTED attempt exits non-zero, leaves the board byte-for-byte
//!   identical, and adds NO snapshot — so the next `undo` rolls back exactly one
//!   (the last good) route, never two.
//!
//! - §8.5 (snapshot history grows unbounded → 187 MB / 469 snapshots) — EXCLUDED:
//!   already fixed. A snapshot cap landed. Verified: 40 snapshotting mutations
//!   leave the `.history` capped at 30 files (oldest pruned: 0010…0039), bounded.
//!
//! - §8.4 (rip leaves orphan track fragments → phantom conflicts after `fill`) —
//!   EXCLUDED: does not reproduce on current `pcbr`. Verified: ripping each of
//!   SD_CMD / SD_CLK / CAM_D4 / +3V3 from the `routed` fixture removes ALL of that
//!   net's copper (0 residual items) and leaves `conflicts == 0` after `fill` —
//!   `rip` is a clean whole-net removal with no orphan fragments. (Asserting the
//!   correct cleanliness here would PASS today; per the suite RULES an already-clean
//!   item is excluded rather than written as a green "repro".)

mod common;
use common::*;

/// §8.3 — `rip --connection A-B` is documented as ripping the WHOLE net, and does:
/// it removes every track on the connection's net, not just the one connection.
///
/// ESP_EN spans C8.1 / R4.2 / SW1.1 / U3.3 (4 pads → multiple connections, 30
/// copper items on the routed fixture). Ripping the single connection C8.1-R4.2
/// must leave the OTHER connections' copper intact.
/// Correct: only the C8.1-R4.2 leg is removed; ESP_EN keeps the rest.
#[test]
#[ignore = "pcbr bug §8.3: rip --connection A-B rips the entire net, not just that connection"]
fn rip_connection_removes_only_that_connection() {
    let b = Board::fixture("routed");
    let before = net_copper_items(&b, "ESP_EN");
    assert!(
        before > 1,
        "precondition: ESP_EN should have multiple copper items; got {before}"
    );

    let r = pcbr_board(&b, "rip", &["--connection", "C8.1-R4.2"]);
    assert!(r.ok(), "rip --connection should succeed; got: {}", r.out());

    let after = net_copper_items(&b, "ESP_EN");
    assert!(
        after > 0,
        "rip --connection C8.1-R4.2 should remove ONLY that connection's copper, \
         leaving ESP_EN's other connections intact; instead ALL {before} ESP_EN \
         copper items were removed (now {after}) — `--connection` rips the whole net. \
         rip said: {}",
        r.out()
    );
}

/// §8.6 — there is no `undo --count N` / `undo --to <snapshot>`; multi-step undo
/// needs a manual shell loop. Today `undo --count` errors with `unknown flag`.
/// Correct: `undo --count N` (or `--to`) should walk back N snapshots.
#[test]
#[ignore = "pcbr bug §8.6: no `undo --count N` / `undo --to` (multi-undo needs a shell loop)"]
fn undo_supports_count() {
    let b = Board::fixture("routed");
    // Make a couple of snapshotting mutations so there is history to walk back.
    let _ = pcbr_board(&b, "rip", &["--net", "SD_CMD"]);
    let _ = pcbr_board(&b, "rip", &["--net", "SD_CLK"]);

    let r = pcbr_board(&b, "undo", &["--count", "2"]);
    assert!(
        r.ok(),
        "`undo --count 2` should walk back two snapshots, not error with 'unknown flag'; \
         got exit {} / {}",
        r.status,
        r.out()
    );
}

/// §8.7 — there is no "remove a single via" command; ripping a net removes ALL
/// its vias/tracks, so agents hand-edited the `.kicad_pcb` to delete one via.
/// Correct: a remove-one-via capability should exist (e.g. `via --at X,Y --remove`
/// or an `unvia`/`remove-via` command). Today every form errors.
#[test]
#[ignore = "pcbr bug §8.7: no remove-single-via command (rip is whole-net only)"]
fn remove_single_via_is_supported() {
    let b = Board::fixture("routed");
    // Place a stray GND via, then try to remove just that one via.
    let placed = pcbr_board(&b, "via", &["--at", "30,30", "--net", "GND"]);
    assert!(placed.ok(), "via placement should succeed; got: {}", placed.out());

    // Try the natural surfaces for removing a single via.
    let via_remove = pcbr_board(&b, "via", &["--at", "30,30", "--remove"]);
    let unvia = pcbr_board(&b, "unvia", &["--at", "30,30"]);
    let remove_via = pcbr_board(&b, "remove-via", &["--at", "30,30"]);

    assert!(
        via_remove.ok() || unvia.ok() || remove_via.ok(),
        "pcbr should offer a way to remove ONE via (e.g. `via --at X,Y --remove`, \
         `unvia`, or `remove-via`); all error today. \
         via --remove: [{}] | unvia: [{}] | remove-via: [{}]",
        via_remove.out().trim(),
        unvia.out().trim(),
        remove_via.out().trim()
    );
}

/// Count the segment/arc/via copper items that reference net `name` in the board.
/// pcbr segments/vias reference their net by NAME, e.g. `(net "ESP_EN")`.
fn net_copper_items(b: &Board, name: &str) -> usize {
    let txt = b.text();
    let needle = format!("(net \"{name}\")");
    let bytes = txt.as_bytes();
    let mut count = 0usize;
    for kw in ["(segment", "(arc", "(via"] {
        let mut from = 0usize;
        while let Some(rel) = txt[from..].find(kw) {
            let start = from + rel;
            // Walk balanced parens to find this item's block end.
            let mut depth = 0i32;
            let mut i = start;
            while i < bytes.len() {
                match bytes[i] {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            let block = &txt[start..(i + 1).min(txt.len())];
            if block.contains(&needle) {
                count += 1;
            }
            from = i + 1;
        }
    }
    count
}
