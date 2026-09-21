//! R4 / J2 — **`route` must tell the truth, and must try harder before giving up**
//! (round-3 findings R3-04, R3-11, R3-14, R3-16, R3-27, R3-28, R3-29, R3-30,
//! R3-33, R3-37).
//!
//! Every test here is a number an agent read off `route` (or `rip` /
//! `remove-track`) in round 3 and could not trust:
//!
//! * **R3-28** — `length_mm: 46.78, detour_ratio: 3.24` for 19.58 mm of copper
//!   `dump` could see. `commit_routing` re-adds every SHOVED item under a fresh
//!   uuid and the old tally counted every new item on ANY net, so a neighbour's
//!   shoved copper was billed to this connection. The agent had to `dump` after
//!   every route.
//! * **R3-27** — `--waypoints` reported `waypoints_dropped: 0` while committing
//!   a 13-segment copper ring whose spur merely touched the hint.
//! * **R3-29** — `length_mm: 0.0` in an object whose `reason` said "laid
//!   6.809 mm".
//! * **R3-30** — one state, two names (`committed_not_connected` per row,
//!   `laid_not_connected` in the bucket).
//! * **R3-04** — `suggested_waypoints: []` meant BOTH "the direct shot is
//!   clear" and "no corridor exists".
//! * **R3-11** — no `--max-detour` on `route` at all.
//! * **R3-14** — a boxed-in pad gave up with `no_copper`; one via hint on the
//!   pad's other side connected it every time (7 connections, ~1.5 h).
//! * **R3-16** — an already-connected pad pair was a silent no-op reported as
//!   `connected`.
//! * **R3-33 / R3-37** — copper removal with no way to look before cutting.
//!
//! Run: `cargo test -p pcbr --test section_28_route_truth`.

mod common;
use common::*;

use serde_json::Value;

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/// One committed segment as `(start, end, length_mm)` in mm.
type Seg = ((f64, f64), (f64, f64), f64);

/// Every `(start, end, length)` of the net's committed segments, read back from
/// `dump --net` — the copper the BOARD carries, independent of what `route`
/// claimed.
fn dumped_segments(board: &Board, net: &str) -> Vec<Seg> {
    let v = pcbr_board(board, "dump", &["--net", net, "--json"]).json();
    v["items"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|it| it["kind"] == "segment" || it["kind"] == "arc")
        .map(|it| {
            let p = |k: &str| {
                (
                    it[k][0].as_f64().unwrap_or(0.0),
                    it[k][1].as_f64().unwrap_or(0.0),
                )
            };
            let (a, b) = (p("start"), p("end"));
            (a, b, (b.0 - a.0).hypot(b.1 - a.1))
        })
        .collect()
}

fn dumped_length(board: &Board, net: &str) -> f64 {
    dumped_segments(board, net).iter().map(|s| s.2).sum()
}

/// The largest "laid N mm" claim in a reason string (0.0 when it claims none).
/// A result that committed nothing must not quote copper in its prose — the
/// R3-29 contradiction.
fn claimed_laid_mm(reason: &str) -> f64 {
    let mut worst = 0.0f64;
    let mut rest = reason;
    while let Some(i) = rest.find("laid ") {
        rest = &rest[i + "laid ".len()..];
        let num: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        if let Ok(v) = num.parse::<f64>() {
            worst = worst.max(v);
        }
    }
    worst
}

// ---------------------------------------------------------------------------
// R3-28 — the reported length is the copper the board actually carries
// ---------------------------------------------------------------------------

/// R3-28. `via_shove` is the fixture whose route deliberately SHOVES a
/// neighbouring net (§15 asserts the shove happens), so it is exactly the shape
/// that mis-billed: pre-fix this route reported `length_mm: 9.109, segments: 13,
/// vias: 1` while `dump --net DP` showed 4 segments totalling 3.524 mm and no
/// via at all — the difference was the shoved DM copper, re-added under fresh
/// uuids and counted as ours.
#[test]
fn reported_length_is_the_copper_the_board_carries() {
    let b = Board::fixture("via_shove");
    let r = pcbr_board(
        &b,
        "route",
        &["--from", "J1.B6", "--to", "J1.A6", "--waypoints", "9.8,17.9", "--json"],
    );
    let v = r.json();
    assert!(r.ok(), "route failed: {}", r.out());
    assert_eq!(v["status"], "connected", "json: {v}");
    assert!(v["shoved"].as_i64().unwrap_or(0) > 0, "the route must shove (else vacuous): {v}");

    let segs = dumped_segments(&b, "DP");
    let dumped: f64 = segs.iter().map(|s| s.2).sum();
    let reported = v["length_mm"].as_f64().unwrap_or(-1.0);
    assert!(
        (reported - dumped).abs() < 1e-6,
        "route reported length_mm {reported:.3} but `dump --net DP` carries {dumped:.3} mm \
         ({} segments) — R3-28",
        segs.len()
    );
    assert_eq!(
        v["segments"].as_u64(),
        Some(segs.len() as u64),
        "segments must count THIS connection's copper: {v}"
    );
    assert_eq!(v["vias"].as_u64(), Some(0), "this route plants no via: {v}");

    // …and the detour ratio is derived from that same honest number.
    let straight = v["straight_mm"].as_f64().unwrap();
    let ratio = v["detour_ratio"].as_f64().unwrap();
    assert!(
        (ratio - dumped / straight).abs() < 1e-6,
        "detour_ratio {ratio} does not match {dumped}/{straight}: {v}"
    );
}

// ---------------------------------------------------------------------------
// R3-27 — a waypoint counts only if the CONNECTING path passes it, and no
// route commits a copper ring
// ---------------------------------------------------------------------------

/// R3-27. Two waypoints just off the 1.00 mm `J1.B6`–`J1.A6` pair that PNS
/// cannot honour on the connecting path. Pre-fix it committed NINE segments —
/// a ring out to the hints and back, 9.98 mm of copper for a 1 mm link — and
/// still reported `waypoints_dropped: 0` because a spur touched each hint at
/// 0.000 mm. The help promises the opposite ("the router may abandon a hint it
/// cannot honour … waypoints_dropped > 0 says so").
///
/// Asserted structurally, so this does not encode one router's numbers: the
/// committed copper of one connection must be a SIMPLE CHAIN — no vertex where
/// three segments meet (a spur), and no cycle (a ring).
#[test]
fn a_route_commits_a_simple_path_and_admits_a_dropped_hint() {
    let b = Board::fixture("via_shove");
    let r = pcbr_board(
        &b,
        "route",
        &[
            "--from", "J1.B6", "--to", "J1.A6",
            "--waypoints", "9.8,17.9;10.4,17.9",
            "--json",
        ],
    );
    let v = r.json();
    assert!(r.ok(), "route failed: {}", r.out());
    assert_eq!(v["status"], "connected", "json: {v}");

    // The hints could not be honoured on the path, and the report says so.
    let wps = v["waypoints"].as_array().expect("waypoints array");
    let dropped = v["waypoints_dropped"].as_u64().unwrap_or(0);
    assert_eq!(
        dropped as usize,
        wps.iter().filter(|w| w["visited"] == false).count(),
        "waypoints_dropped must equal the not-visited count: {v}"
    );
    assert!(
        dropped > 0,
        "the router abandoned these hints (pre-fix it built a copper ring out to them and \
         still reported waypoints_dropped: 0) — R3-27: {v}"
    );

    // The committed copper is a simple chain: degree <= 2 everywhere, no cycle.
    let segs = dumped_segments(&b, "DP");
    assert!(!segs.is_empty(), "the route committed nothing: {v}");
    let key = |p: (f64, f64)| ((p.0 * 1000.0).round() as i64, (p.1 * 1000.0).round() as i64);
    let mut degree: std::collections::HashMap<(i64, i64), usize> = Default::default();
    for (a, c, _) in &segs {
        *degree.entry(key(*a)).or_default() += 1;
        *degree.entry(key(*c)).or_default() += 1;
    }
    for (node, d) in &degree {
        assert!(
            *d <= 2,
            "three or more committed segments meet at {node:?}: this connection committed a \
             spur or a branch, not a path (R3-27). Segments: {segs:?}"
        );
    }
    // A connected simple chain has exactly one more vertex than it has edges;
    // a ring has the same count of each.
    assert_eq!(
        degree.len(),
        segs.len() + 1,
        "the committed copper forms a CLOSED LOOP (vertices == edges) — R3-27: {segs:?}"
    );

    // And the honest length: what is reported is what the board carries.
    let dumped: f64 = segs.iter().map(|s| s.2).sum();
    assert!(
        (v["length_mm"].as_f64().unwrap_or(-1.0) - dumped).abs() < 1e-6,
        "length_mm must be the committed copper ({dumped:.3} mm): {v}"
    );
    // The copper that hung off the path was trimmed BEFORE the write, and named.
    assert!(
        v["trimmed_mm"].as_f64().unwrap_or(0.0) > 0.0,
        "the off-path copper must be reported as trimmed_mm: {v}"
    );
}

// ---------------------------------------------------------------------------
// R3-29 / R3-30 — one object, one story; one state, one name
// ---------------------------------------------------------------------------

/// R3-29. `{"status":"committed_not_connected", "length_mm": 0.0, …,
/// "reason":"laid 6.809 mm but the pads are still electrically separate"}` —
/// the field an agent sorts on said 0 while the prose said 6.8 mm, so the agent
/// had to parse the prose. The copper IS rolled back (nothing is committed), so
/// `length_mm: 0` is the true statement; what the attempt reached now has its
/// own field and the reason names it.
///
/// R3-30. The same row proves the rename: one state, ONE name
/// (`laid_not_connected`, the name `autoroute`'s summary bucket already used).
#[test]
fn a_rolled_back_route_does_not_contradict_itself() {
    let b = Board::fixture("partial");
    let r = pcbr_board(&b, "route", &["--from", "R10.2", "--to", "U4.4", "--json"]);
    let v = r.json();
    assert!(!r.ok(), "a non-connecting route must exit non-zero: {v}");
    assert_eq!(
        v["status"], "laid_not_connected",
        "R3-30: the per-row status must use the SAME token as `autoroute`'s bucket: {v}"
    );
    assert_eq!(v["length_mm"].as_f64(), Some(0.0), "nothing was committed: {v}");

    let reason = v["reason"].as_str().unwrap_or("");
    assert_eq!(
        claimed_laid_mm(reason),
        0.0,
        "R3-29: length_mm is 0 but the reason claims laid copper: {reason:?}"
    );
    let attempt = v["attempt_length_mm"].as_f64().unwrap_or(0.0);
    assert!(
        attempt > 0.0,
        "the attempt's own length must still be reported (attempt_length_mm): {v}"
    );
    assert!(
        reason.contains(&format!("{attempt:.3}")) && reason.contains("attempt_length_mm"),
        "the reason must quote attempt_length_mm, not an unattributed number: {reason:?}"
    );
}

/// R3-30, the other half: the token `route` prints for a row is a key of the
/// `autoroute` summary, so one reader handles both.
#[test]
fn route_status_token_is_an_autoroute_bucket_name() {
    let b = Board::fixture("partial");
    // The token `route` prints for the laid-but-unjoined state …
    let token = {
        let one = Board::fixture("partial");
        let v = pcbr_board(&one, "route", &["--from", "R10.2", "--to", "U4.4", "--no-retry", "--json"]).json();
        v["status"].as_str().unwrap_or("?").to_string()
    };
    // … must be a bucket of the aggregate report, not a second name for it.
    let v = pcbr_board(&b, "autoroute", &["--nets", "SD_CMD", "--json"]).json();
    assert!(
        v.get(&token).is_some(),
        "R3-30: `route` reports status {token:?} but `autoroute` has no such bucket          (one state, two names): {v}"
    );
    assert!(
        v.get("laid_not_connected").is_some(),
        "autoroute's bucket name changed; route's per-row token must follow it: {v}"
    );
    assert!(
        v.get("committed_not_connected").is_none(),
        "the old name must not come back as a second name for the same state: {v}"
    );
}

// ---------------------------------------------------------------------------
// R3-04 — "no corridor" and "clear shot" must not look the same
// ---------------------------------------------------------------------------

/// R3-04. `--suggest` answered `suggested_waypoints: []` to two opposite
/// questions. Three agents called it out ("ambiguous exactly when you most need
/// it"). `boxed_pad` closes a GND ring around `U1.1`, so there is genuinely NO
/// corridor; `power_route`'s `J1.1 → J2.1` is a clear shot.
#[test]
fn suggest_distinguishes_no_corridor_from_a_clear_shot() {
    let boxed = Board::fixture("boxed_pad");
    let v = pcbr_board(
        &boxed,
        "route",
        &["--from", "U1.1", "--to", "U2.1", "--suggest", "--dry-run", "--json"],
    )
    .json();
    assert_eq!(
        v["suggested_waypoints"].as_array().map(|a| a.len()),
        Some(0),
        "setup: this pad has no corridor, so the list is empty: {v}"
    );
    assert_eq!(
        v["suggest_status"], "no_corridor",
        "R3-04: an empty list must say WHICH empty it is: {v}"
    );
    let why = v["suggest_reason"].as_str().unwrap_or("");
    assert!(
        why.contains("NO corridor"),
        "the reason must state that no corridor exists: {why:?}"
    );
    assert!(
        v["suggest_blockers"].as_array().map(|a| !a.is_empty()).unwrap_or(false),
        "R3-04 + R3-15: when there is no corridor, say what is in the way: {v}"
    );

    let clear = Board::fixture("power_route");
    let v2 = pcbr_board(
        &clear,
        "route",
        &["--from", "P1.1", "--to", "P2.1", "--suggest", "--dry-run", "--json"],
    )
    .json();
    assert_eq!(
        v2["suggested_waypoints"].as_array().map(|a| a.len()),
        Some(0),
        "setup: a clear shot proposes no waypoints: {v2}"
    );
    assert_eq!(
        v2["suggest_status"], "direct",
        "R3-04: the SAME empty list must read differently here: {v2}"
    );
}

// ---------------------------------------------------------------------------
// R3-16 — already connected is not a route
// ---------------------------------------------------------------------------

/// R3-16. Routing a pair that is already in one cluster used to report
/// `connected` with `length_mm: 0` — indistinguishable from a route that did
/// something, which is how pdtrigger nearly shipped half a USB-C connector's
/// current rating. Say it, and offer the opt-in.
#[test]
fn an_already_connected_pair_says_so_and_can_be_doubled_deliberately() {
    let b = Board::fixture("routed");
    // `routed` is the fully-routed trail-cam board (101/101), so any two pads of
    // one net are already in a cluster; C1.2 and C2.2 are both GND.
    let r = pcbr_board(&b, "route", &["--from", "C1.2", "--to", "C2.2", "--json"]);
    let v = r.json();
    assert!(r.ok(), "an already-connected pair is not a failure: {}", r.out());
    assert_eq!(
        v["status"], "already_connected",
        "R3-16: a no-op must not be reported as a route: {v}"
    );
    assert_eq!(v["copper_added"], Value::Bool(false), "{v}");
    assert_eq!(v["length_mm"].as_f64(), Some(0.0), "{v}");
    let before = b.text();
    assert!(
        v["reason"].as_str().unwrap_or("").contains("--parallel"),
        "the reason must name the opt-in: {v}"
    );

    // The board is untouched by the no-op.
    assert_eq!(before, b.text(), "a no-op must not rewrite the board");

    // …and the opt-in really lays a second conductor.
    let count_seg = |t: &str| t.matches("(segment").count();
    let segs_before = count_seg(&before);
    let r2 = pcbr_board(
        &b,
        "route",
        &["--from", "C1.2", "--to", "C2.2", "--parallel", "--json"],
    );
    let v2 = r2.json();
    assert!(r2.ok(), "--parallel route failed: {}", r2.out());
    assert_eq!(v2["status"], "connected", "{v2}");
    assert_eq!(v2["parallel"], Value::Bool(true), "{v2}");
    assert!(v2["length_mm"].as_f64().unwrap_or(0.0) > 0.0, "{v2}");
    assert!(
        count_seg(&b.text()) > segs_before,
        "--parallel must leave MORE copper on the board than it found"
    );
}

// ---------------------------------------------------------------------------
// R3-33 — look before you cut
// ---------------------------------------------------------------------------

/// R3-33. `remove-track --at` reported the removed length only AFTER deleting,
/// and an agent deleted a live 20.9 mm `+3V3` trace by looping on the same
/// point. `--dry-run` now says what would go, and a candidate that is not a
/// stub is refused unless `--force`.
#[test]
fn remove_track_can_look_before_it_cuts_and_refuses_a_conductor() {
    let b = Board::fixture("routed");
    // Pick a real segment off the board: the longest one on +3V3.
    let segs = dumped_segments(&b, "+3V3");
    let (a, c, len) = segs
        .iter()
        .cloned()
        .max_by(|x, y| x.2.partial_cmp(&y.2).unwrap())
        .expect("+3V3 carries copper");
    assert!(len > 1.0, "setup: need a real conductor, got {len:.3} mm");
    let mid = format!("{:.4},{:.4}", (a.0 + c.0) / 2.0, (a.1 + c.1) / 2.0);
    let before = b.text();

    // 1. --dry-run reports exactly what would go, and writes nothing.
    let r = pcbr_board(&b, "remove-track", &["--at", &mid, "--dry-run", "--json"]);
    let v = r.json();
    assert!(r.ok(), "dry run failed: {}", r.out());
    assert_eq!(v["removed"].as_i64(), Some(0), "a dry run removes nothing: {v}");
    let would = &v["would_remove"];
    assert!(
        (would["length_mm"].as_f64().unwrap_or(0.0) - len).abs() < 1e-6,
        "the dry run must report the length BEFORE deleting ({len:.3} mm): {v}"
    );
    assert_eq!(before, b.text(), "a dry run must not touch the board");

    // 2. the real call REFUSES a conductor (this is not a stub).
    let r2 = pcbr_board(&b, "remove-track", &["--at", &mid, "--json"]);
    let v2 = r2.json();
    assert!(!r2.ok(), "removing a live trace must not be silent: {v2}");
    assert_eq!(v2["status"], "refused_not_a_stub", "{v2}");
    assert_eq!(before, b.text(), "a refusal must not touch the board");

    // 3. --force is the explicit override.
    let r3 = pcbr_board(&b, "remove-track", &["--at", &mid, "--force", "--json"]);
    let v3 = r3.json();
    assert!(r3.ok(), "--force failed: {}", r3.out());
    assert_eq!(v3["removed"].as_i64(), Some(1), "{v3}");
    assert_ne!(before, b.text(), "--force must actually delete");
}

// ---------------------------------------------------------------------------
// R3-37 — say what the rip took, and offer to look first
// ---------------------------------------------------------------------------

/// R3-37. `rip --connection` reported `orphans_removed: 2` without naming the
/// orphans, and reached further than the agent expected (it re-stranded two
/// pads and floated a via) — "I only found out from the next `islands` run".
#[test]
fn rip_names_what_it_removes_and_can_dry_run() {
    let b = Board::fixture("routed");
    let before = b.text();

    // --dry-run: the full removal list, nothing written.
    let r = pcbr_board(
        &b,
        "rip",
        &["--connection", "U3.35-U4.5", "--dry-run", "--json"],
    );
    let v = r.json();
    assert!(r.ok(), "rip --dry-run failed: {}", r.out());
    // R4 tier-4 (deliberate change to this assertion): `removed` used to be
    // pinned to 0 under --dry-run while `tracks_removed`/`vias_removed` carried
    // the real counts, so a gate written `if removed == 0: nothing to do`
    // skipped a real rip. `removed` is now the TRUE total either way; what says
    // nothing was written is `dry_run: true` — and the board itself, which the
    // next assertion checks byte for byte (that is the property this test was
    // really protecting).
    assert_eq!(
        v["removed"].as_i64(),
        Some(
            v["tracks_removed"].as_i64().unwrap_or(0) + v["vias_removed"].as_i64().unwrap_or(0)
        ),
        "a dry run's `removed` is the true total it WOULD remove: {v}"
    );
    assert_eq!(v["dry_run"], serde_json::json!(true), "and dry_run says so: {v}");
    assert_eq!(before, b.text(), "a dry run must not touch the board");
    let items = v["items"].as_array().cloned().unwrap_or_default();
    assert!(!items.is_empty(), "setup: this connection must carry copper: {v}");
    for it in &items {
        for k in ["kind", "net", "layer", "start", "end", "length_mm"] {
            assert!(!it[k].is_null(), "every removed item needs {k}: {it}");
        }
    }
    assert!(
        v["length_mm"].as_f64().unwrap_or(0.0) > 0.0,
        "the rip must report how much copper it would take: {v}"
    );
    assert!(v["stranded_pads"].is_array(), "the reach of the rip must be reported: {v}");
    assert!(v["floating_vias"].is_array(), "vias left floating must be reported: {v}");

    // …and the real rip reports the same lists (orphans BY NAME, not a count).
    let r2 = pcbr_board(&b, "rip", &["--connection", "U3.35-U4.5", "--json"]);
    let v2 = r2.json();
    assert!(r2.ok(), "rip failed: {}", r2.out());
    assert!(v2["items"].as_array().map(|a| !a.is_empty()).unwrap_or(false), "{v2}");
    let orphans = v2["orphans"].as_array().cloned().unwrap_or_default();
    assert_eq!(
        orphans.len() as i64,
        v2["orphans_removed"].as_i64().unwrap_or(-1),
        "R3-37: `orphans_removed` must be backed by the list of what went: {v2}"
    );
    assert_ne!(before, b.text(), "the real rip must write");
}

// ---------------------------------------------------------------------------
// R3-11 — a detour budget on `route`
// ---------------------------------------------------------------------------

/// R3-11. `--max-detour` existed only on `autoroute`, so an agent could not say
/// "refuse a route this bad" for one connection; pdtrigger committed a 3.18x
/// route through the gap between a capacitor's two pads and only found out from
/// `dump`. The flag now exists on `route` with the same name and semantics, and
/// an UNSTEERED route is held to a default budget.
#[test]
fn route_max_detour_refuses_a_gross_detour() {
    // A deliberately silly corridor: steer the 1 mm J1.B6-J1.A6 pair through two
    // points several mm away, which PNS honours as a long wander.
    let far = "12.5,17.6;12.5,19.2";
    let measured = {
        let b = Board::fixture("via_shove");
        let v = pcbr_board(
            &b,
            "route",
            &["--from", "J1.B6", "--to", "J1.A6", "--waypoints", far, "--dry-run", "--json"],
        )
        .json();
        assert_eq!(v["status"], "connected", "setup: this must route: {v}");
        let ratio = v["detour_ratio"].as_f64().unwrap_or(0.0);
        let excess = v["length_mm"].as_f64().unwrap_or(0.0) - v["straight_mm"].as_f64().unwrap_or(0.0);
        assert!(
            ratio > 2.0 && excess >= 3.0,
            "setup: need a gross detour to refuse, got {ratio:.2}x / +{excess:.2} mm: {v}"
        );
        ratio
    };

    // The same route with a budget under what it costs is REFUSED, and nothing
    // is written.
    let b = Board::fixture("via_shove");
    let before = b.text();
    let budget = format!("{:.2}", measured - 0.5);
    let r = pcbr_board(
        &b,
        "route",
        &["--from", "J1.B6", "--to", "J1.A6", "--waypoints", far, "--max-detour", &budget, "--json"],
    );
    let v = r.json();
    assert!(!r.ok(), "an over-budget route must exit non-zero: {v}");
    assert_eq!(
        v["status"], "skipped_detour",
        "R3-11: `route --max-detour` must use `autoroute`'s status token: {v}"
    );
    assert_eq!(v["length_mm"].as_f64(), Some(0.0), "nothing was committed: {v}");
    assert_eq!(before, b.text(), "a refused route must not write");

    // A budget above it commits normally.
    let over = format!("{:.2}", measured + 0.5);
    let r2 = pcbr_board(
        &b,
        "route",
        &["--from", "J1.B6", "--to", "J1.A6", "--waypoints", far, "--max-detour", &over, "--json"],
    );
    assert!(r2.ok(), "an in-budget route must commit: {}", r2.out());
    assert_eq!(r2.json()["status"], "connected");
}

// ---------------------------------------------------------------------------
// R3-14 — try the pad's other sides (and one via down) before giving up
// ---------------------------------------------------------------------------

/// R3-14. trailcam's biggest single cost (~1.5 h, 7 connections): `route` came
/// back `no_copper` ("the source/target pad is boxed in"), `locate --at` then
/// found empty board a couple of millimetres the OTHER way, and
/// `--layer In2.Cu --via-at 39,36.45` connected instantly. `partial`'s
/// `U3.14 → R23.1` is the same shape and fails the same way; the bounded retry
/// now finds the escape itself, and says which one it used.
#[test]
fn a_boxed_in_pad_is_retried_on_its_other_sides() {
    let b = Board::fixture("partial");
    let before = b.text();

    // --no-retry is the pre-fix behaviour, and still available.
    let plain = pcbr_board(
        &b,
        "route",
        &["--from", "U3.14", "--to", "R23.1", "--no-retry", "--dry-run", "--json"],
    );
    let pv = plain.json();
    assert!(!plain.ok(), "setup: the direct escape must fail here: {pv}");
    assert_eq!(pv["status"], "no_copper", "setup: {pv}");
    assert_eq!(before, b.text(), "a dry run must not write");

    // …and with the retry (the default) it connects.
    let r = pcbr_board(&b, "route", &["--from", "U3.14", "--to", "R23.1", "--json"]);
    let v = r.json();
    assert!(r.ok(), "the escape retry did not close it: {}", r.out());
    assert_eq!(v["status"], "connected", "{v}");
    let used = &v["escape_retry"];
    assert!(!used.is_null(), "R3-14: the report must say WHICH retry connected: {v}");
    for k in ["kind", "pad", "side", "at", "layer"] {
        assert!(!used[k].is_null(), "the retry record needs {k}: {used}");
    }
    assert!(
        v["escape_attempts"].as_array().map(|a| !a.is_empty()).unwrap_or(false),
        "every attempt must be listed: {v}"
    );

    // A retry may never commit what the normal path would have refused: no new
    // inter-net conflicts, and the copper it laid is really on the board.
    assert_eq!(
        v["conflicts_added"].as_i64(),
        Some(0),
        "a retry must clear the same conflict guard as a normal route: {v}"
    );
    let dumped = dumped_length(&b, "SD_D2");
    assert!(
        (v["length_mm"].as_f64().unwrap_or(0.0) - dumped).abs() < 1e-6,
        "the retry's reported length must be the copper on the board ({dumped:.3} mm): {v}"
    );
    assert_ne!(before, b.text(), "a connecting route must write");
}
