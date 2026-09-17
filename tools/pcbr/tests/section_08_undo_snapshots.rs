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

/// §8.6 (UPDATED for state-tagging) — `undo --count N` walks back N steps along
/// the parent chain of result tags in one call. Under the new model the FIRST
/// write seeds a baseline tag for the pre-mutation board, so two rips + an
/// `undo --count 2` lands the board back on the ORIGINAL (pre-rip) state — and,
/// because each tag is exact bytes, it reproduces it byte-for-byte.
#[test]
fn undo_count_walks_back_to_baseline() {
    let b = Board::fixture("routed");
    let original = b.text();

    // Two tag-minting mutations so there is a chain to walk back.
    let r1 = pcbr_board(&b, "rip", &["--net", "SD_CMD", "--json"]);
    assert!(r1.ok(), "first rip should succeed: {}", r1.out());
    assert!(r1.json()["tag"].is_string(), "rip mints a tag: {}", r1.stdout);
    let r2 = pcbr_board(&b, "rip", &["--net", "SD_CLK", "--json"]);
    assert!(r2.ok(), "second rip should succeed: {}", r2.out());
    assert_ne!(b.text(), original, "two rips must have changed the board");

    let r = pcbr_board(&b, "undo", &["--count", "2"]);
    assert!(
        r.ok(),
        "`undo --count 2` should walk back two tag steps, not error; got exit {} / {}",
        r.status,
        r.out()
    );
    assert_eq!(
        b.text(),
        original,
        "undo --count 2 must restore the EXACT pre-rip board (deterministic, exact bytes)"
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
    // (30,30) lands on U3 pad 22, so this stray via shorts; opt out of `via`'s
    // conflict guard (D1d) — the point of this test is removing it again.
    let placed = pcbr_board(&b, "via", &["--at", "30,30", "--net", "GND", "--allow-conflicts"]);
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

// ---------------------------------------------------------------------------
// State tagging & restore (STATE_TAGGING_PLAN). These assert the NEW semantics,
// so they run by default (not `#[ignore]`d). Tag NAMES are random, so every
// assertion keys on STRUCTURE / round-trip, never a specific name.
// ---------------------------------------------------------------------------

/// The `.history/<tag>.kicad_pcb` snapshot path for a board copy.
fn snap_exists(b: &Board, tag: &str) -> bool {
    b.path
        .with_file_name(format!("{}.history", BOARD))
        .join(format!("{tag}.kicad_pcb"))
        .exists()
}

/// Core promise: every write mints exactly one tag, `checkpoint` pins it, and
/// `restore <name>` after several bad writes reproduces the EXACT board bytes
/// AND its measured metrics (deterministic — no re-fill).
#[test]
fn checkpoint_then_restore_reproduces_exact_bytes_and_metrics() {
    let b = Board::fixture("routed");

    // A "good" write + fill, then pin it. (fill now mints a tag too.)
    let good = pcbr_board(&b, "rip", &["--net", "SD_CMD", "--json"]);
    assert!(good.ok(), "rip should succeed: {}", good.out());
    assert!(good.json()["tag"].is_string(), "rip mints a tag: {}", good.stdout);
    assert!(
        good.json()["parent"].is_string(),
        "the first write's parent = the seeded baseline tag"
    );

    let fill = pcbr_board(&b, "fill", &["--json"]);
    assert!(fill.ok(), "fill should succeed: {}", fill.out());
    assert!(fill.json()["tag"].is_string(), "fill mints a tag (no §8.1 special case): {}", fill.stdout);

    // checkpoint pins the CURRENT head (the fill tag); capture that pinned tag.
    let cp = pcbr_board(&b, "checkpoint", &["good", "--json"]);
    assert!(cp.ok(), "checkpoint should succeed: {}", cp.out());
    let good_tag = cp.json()["tag"].as_str().expect("checkpoint reports its tag").to_string();
    assert_eq!(fill.json()["tag"].as_str(), Some(good_tag.as_str()), "checkpoint pins HEAD = the fill tag");

    // The known-good board bytes + metrics at the checkpoint.
    let good_bytes = b.text();
    let good_conflicts = conflicts_count(&b);

    // Several BAD writes that change the board.
    let _ = pcbr_board(&b, "rip", &["--net", "SD_CLK"]);
    let _ = pcbr_board(&b, "rip", &["--net", "CAM_D4"]);
    let _ = pcbr_board(&b, "via", &["--at", "12,12", "--net", "GND"]);
    assert_ne!(b.text(), good_bytes, "the bad writes must have changed the board");

    // Restore by the CHECKPOINT NAME.
    let r = pcbr_board(&b, "restore", &["good", "--json"]);
    assert!(r.ok(), "restore good should succeed: {}", r.out());
    assert_eq!(
        r.json()["tag"].as_str(),
        Some(good_tag.as_str()),
        "restore good resolves to the checkpointed tag"
    );

    // EXACT bytes + EXACT metrics reproduced.
    assert_eq!(b.text(), good_bytes, "restore must reproduce the checkpoint's exact bytes");
    assert_eq!(
        conflicts_count(&b),
        good_conflicts,
        "restore reproduces the checkpoint's measured numbers (deterministic, no re-fill)"
    );
}

/// `restore <tag>` (the raw random tag, not just the alias) round-trips, and
/// `undo` then returns to the bad state's parent — confirming HEAD moved.
#[test]
fn restore_by_raw_tag_round_trips() {
    let b = Board::fixture("routed");
    let a = pcbr_board(&b, "rip", &["--net", "SD_CMD", "--json"]);
    let tag_a = a.json()["tag"].as_str().unwrap().to_string();
    let bytes_a = b.text();

    let _ = pcbr_board(&b, "rip", &["--net", "SD_CLK"]);
    assert_ne!(b.text(), bytes_a);

    let r = pcbr_board(&b, "restore", &[&tag_a, "--json"]);
    assert!(r.ok(), "restore <raw tag> should succeed: {}", r.out());
    assert_eq!(r.json()["tag"].as_str(), Some(tag_a.as_str()));
    assert_eq!(b.text(), bytes_a, "restore <tag> reproduces that tag's exact bytes");
}

/// `tags`/`history --json` lists newest-first with the annotated metrics, marks
/// HEAD, and shows the checkpoint alias.
#[test]
fn history_lists_tags_with_metrics() {
    let b = Board::fixture("routed");
    let _ = pcbr_board(&b, "rip", &["--net", "SD_CMD", "--json"]);
    let fill = pcbr_board(&b, "fill", &["--json"]);
    let head_tag = fill.json()["tag"].as_str().unwrap().to_string();

    // A check mints NO new tag; it annotates the CURRENT (HEAD = fill) tag's
    // metrics and reports that tag.
    let st = pcbr_board(&b, "status", &["--json"]);
    assert_eq!(
        st.json()["tag"].as_str(),
        Some(head_tag.as_str()),
        "status reports + annotates the current (HEAD) tag, minting none"
    );
    let _ = pcbr_board(&b, "conflicts", &["--json"]);
    let _ = pcbr_board(&b, "checkpoint", &["m1"]);

    let h = pcbr_board(&b, "history", &["--json"]);
    assert!(h.ok(), "history --json should succeed: {}", h.out());
    let doc = h.json();
    let tags = doc["tags"].as_array().expect("tags array");
    assert!(tags.len() >= 2, "history has the baseline + the writes: {}", h.stdout);

    // Newest-first: the head row is first and flagged.
    let newest = &tags[0];
    assert_eq!(newest["head"].as_bool(), Some(true), "newest row is HEAD");
    assert_eq!(doc["head"].as_str(), newest["tag"].as_str());
    assert_eq!(doc["head"].as_str(), Some(head_tag.as_str()));

    // The HEAD (fill) tag carries the metrics the checks measured against it.
    let head_row = tags
        .iter()
        .find(|r| r["tag"].as_str() == Some(head_tag.as_str()))
        .expect("the head tag is in history");
    assert!(head_row["routed"].as_i64().is_some(), "status annotated routed: {head_row}");
    assert!(head_row["conflicts"].as_i64().is_some(), "conflicts annotated: {head_row}");

    // The checkpoint alias is surfaced on its pinned tag.
    assert!(
        tags.iter().any(|r| r["checkpoint"].as_str() == Some("m1")),
        "the checkpoint alias 'm1' is listed: {}",
        h.stdout
    );
}

/// The cap evicts the oldest AUTO tags but never a checkpointed (pinned) one.
#[test]
fn cap_evicts_auto_but_keeps_pinned() {
    // Small synthetic board → fast repeated writes.
    let b = Board::fixture("power_route");

    // First via, pinned by a checkpoint.
    let v1 = pcbr_board(&b, "via", &["--at", "5,5", "--net", "PWR", "--json"]);
    assert!(v1.ok(), "via 1 should succeed: {}", v1.out());
    let pinned = v1.json()["tag"].as_str().unwrap().to_string();
    let _ = pcbr_board(&b, "checkpoint", &["keep"]);

    // Second via — an AUTO tag near the start of the chain.
    let v2 = pcbr_board(&b, "via", &["--at", "6,5", "--net", "PWR", "--json"]);
    let early_auto = v2.json()["tag"].as_str().unwrap().to_string();

    // Enough further writes to push the chain (baseline + vias) past the cap (~60).
    for i in 0..64 {
        let at = format!("{},{}", 7 + (i % 20), 5 + (i / 20));
        let _ = pcbr_board(&b, "via", &["--at", &at, "--net", "PWR"]);
    }

    // The pinned (checkpointed) tag survives the cap; an early auto tag is gone.
    assert!(
        snap_exists(&b, &pinned),
        "the checkpointed tag '{pinned}' must NOT be evicted by the cap"
    );
    assert!(
        !snap_exists(&b, &early_auto),
        "an early UNPINNED auto tag '{early_auto}' should have been evicted by the cap"
    );

    // And it is still restorable by name.
    let r = pcbr_board(&b, "restore", &["keep"]);
    assert!(r.ok(), "the pinned checkpoint stays restorable: {}", r.out());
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

/// E9 — `rip --net` used to delete the net's VIAS along with its tracks, reported
/// only as one "removed N track item(s)" total (an agent lost a 31-via GND stitch
/// this way). CORRECT (fixed contract, runs by default): `rip --net` removes the
/// segments/arcs but KEEPS the vias, reporting `tracks_removed`, `vias_removed`
/// and `vias_kept` separately; `--include-vias` removes them too. Fails on the old
/// code (both vias deleted; no split fields).
#[test]
fn rip_net_keeps_vias_unless_asked_and_counts_them_separately() {
    let b = Board::fixture("power_route");
    assert!(pcbr_board(&b, "route", &["--from", "P1.1", "--to", "P2.1"]).ok());
    assert!(pcbr_board(&b, "via", &["--at", "105,95", "--net", "PWR"]).ok());
    assert!(pcbr_board(&b, "via", &["--at", "115,95", "--net", "PWR"]).ok());
    assert_eq!(net_copper_items(&b, "PWR"), 3, "setup: 1 segment + 2 vias on PWR");

    let r = pcbr_board(&b, "rip", &["--net", "PWR", "--json"]);
    assert!(r.ok(), "rip should succeed: {}", r.out());
    let v = r.json();
    assert_eq!(v["tracks_removed"].as_i64(), Some(1), "json: {v}");
    assert_eq!(v["vias_removed"].as_i64(), Some(0), "json: {v}");
    assert_eq!(v["vias_kept"].as_i64(), Some(2), "json: {v}");
    assert_eq!(v["removed"].as_i64(), Some(1), "`removed` is the total actually deleted; json: {v}");
    let text = b.text();
    assert_eq!(text.matches("(segment").count(), 0, "the PWR segment must be gone");
    assert_eq!(text.matches("(via").count(), 2, "rip --net must keep the net's vias by default");

    let r2 = pcbr_board(&b, "rip", &["--net", "PWR", "--include-vias"]);
    assert!(r2.ok(), "rip --include-vias should succeed: {}", r2.out());
    assert!(r2.stdout.contains("2 via(s)"), "text report must count vias separately: {}", r2.stdout);
    assert_eq!(b.text().matches("(via").count(), 0, "--include-vias removes the vias too");
}
