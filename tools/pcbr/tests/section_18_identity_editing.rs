//! Regression tests — H1 "identity and editing gaps".
//!
//! Like `section_13`–`section_17` these assert FIXED behaviour, so they run by
//! default (they are not `#[ignore]`d). Each one FAILS on the pre-H1 binary.
//!
//! | id | finding | test |
//! |---|---|---|
//! | H1.1 | `init` cloned a library footprint's embedded UUIDs into every instance, so two copies of one part shared all of them and `route` could not reach the second | `init_gives_every_footprint_instance_its_own_uuids`, `route_reaches_both_copies_of_a_duplicated_footprint`, `init_is_byte_reproducible` |
//! | H1.2 | `--help` promised "re-placing AFTER routing rips the moved nets' copper"; `place` did nothing, leaving copper behind that shorted the board while `status` read routed | `place_refuses_to_strand_a_routed_parts_copper`, `place_rip_copper_rips_the_moved_nets_copper_first`, `place_keep_copper_moves_but_warns` |
//! | H1.3 | no way to delete ONE track segment, and `rip --connection` left orphan stubs (the round's only hand edit of a `.kicad_pcb`) | `remove_track_deletes_exactly_one_segment`, `remove_track_refuses_a_point_off_the_copper`, `rip_connection_sweeps_up_its_orphans` |
//! | H1.4 | no way to delete a zone or change its priority — an obsolete pour stayed in the file as dead data and a duplicate was added instead | `zone_can_be_deleted`, `zone_priority_can_be_changed_in_place` |
//! | H1.5 | every board shipped with unfixable silk warnings: no command moved, rotated or hid a reference designator | `reference_text_can_be_moved_rotated_and_hidden`, `hiding_reference_text_clears_its_silk_violations` |
//!
//! Fixtures: `routed` (the fully-routed trail-cam board), `footprints/` +
//! `two_switches.net` (SW1/SW2 = two copies of
//! `Panasonic_EVQPUJ_EVQPUA.kicad_mod`, whose library file carries 25 embedded
//! uuids — the exact shape of the H1.1 bug) and `blinky.net`.

mod common;
use common::*;

use std::collections::HashMap;

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/// A temp dir (cwd for every run) holding copies of the named fixture files.
fn scratch(files: &[&str]) -> Board {
    let tmp = tempfile::tempdir().expect("tempdir");
    for f in files {
        std::fs::copy(fixtures_dir().join(f), tmp.path().join(f))
            .unwrap_or_else(|e| panic!("copy fixture {f}: {e}"));
    }
    let path = tmp.path().join(BOARD);
    Board { dir: tmp, path }
}

fn fp_dir() -> String {
    fixtures_dir().join("footprints").to_string_lossy().into_owned()
}

/// `init --net NET --fp-dir fixtures/footprints --outline WxH --out OUT`.
fn init_to(b: &Board, net: &str, outline: &str, out: &str) -> Run {
    let fpd = fp_dir();
    pcbr(
        b,
        &["init", "--net", net, "--fp-dir", fpd.as_str(), "--outline", outline, "--out", out],
    )
}

/// Every `(uuid "…")` in a board file, in order.
fn uuids(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("(uuid \"") {
        let tail = &rest[i + 7..];
        let end = tail.find('"').expect("uuid close quote");
        out.push(tail[..end].to_string());
        rest = &tail[end..];
    }
    out
}

/// `dump --net N --json` → number of track segments + arcs on that net.
fn net_segments(b: &Board, net: &str) -> i64 {
    let v = pcbr_board(b, "dump", &["--net", net, "--json"]).json();
    v["segments"].as_i64().unwrap_or(0) + v["arcs"].as_i64().unwrap_or(0)
}

/// `zones --json` → the zone rows.
fn zone_rows(b: &Board) -> Vec<serde_json::Value> {
    pcbr_board(b, "zones", &["--json"]).json()["zones"]
        .as_array()
        .expect("zones.zones")
        .clone()
}

/// `drc --json` → `by_type` as a map.
fn drc_by_type(b: &Board, board_file: &str) -> HashMap<String, i64> {
    let v = pcbr(b, &["drc", "--board", board_file, "--json"]).json();
    v["by_type"]
        .as_object()
        .map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_i64().unwrap_or(0))).collect())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// H1.1 — every placed instance owns its identity
// ---------------------------------------------------------------------------

/// H1.1 — a library footprint may carry EMBEDDED uuids
/// (`Panasonic_EVQPUJ_EVQPUA.kicad_mod` has 25). `init` used to copy them
/// verbatim into every instance, so SW1 and SW2 shared all 25 — the only
/// duplicated uuids on the board. CORRECT: every item on the board has its own
/// uuid, and the two instances of the same library part share none.
#[test]
fn init_gives_every_footprint_instance_its_own_uuids() {
    let b = scratch(&["two_switches.net"]);
    let r = init_to(&b, "two_switches.net", "40x30", BOARD);
    assert!(r.ok(), "init failed:\n{}", r.out());

    let text = b.text();
    let all = uuids(&text);
    let distinct: std::collections::HashSet<&String> = all.iter().collect();
    let mut dups: Vec<&String> = all
        .iter()
        .filter(|u| all.iter().filter(|o| o == u).count() > 1)
        .collect();
    dups.sort();
    dups.dedup();
    assert_eq!(
        all.len(),
        distinct.len(),
        "init produced {} duplicated uuid(s) out of {} — two instances of one library \
         footprint are sharing item identity: {dups:?}",
        all.len() - distinct.len(),
        all.len()
    );

    // And specifically: SW1's uuids and SW2's uuids are disjoint.
    let block = |refdes: &str| -> Vec<String> {
        let marker = format!("(property \"Reference\" \"{refdes}\"");
        let at = text.find(&marker).unwrap_or_else(|| panic!("{refdes} not on the board"));
        let start = text[..at].rfind("\n\t(footprint ").expect("footprint start");
        let end = text[start + 1..]
            .find("\n\t(footprint ")
            .map(|i| start + 1 + i)
            .unwrap_or(text.len());
        uuids(&text[start..end])
    };
    let a: std::collections::HashSet<String> = block("SW1").into_iter().collect();
    let c: std::collections::HashSet<String> = block("SW2").into_iter().collect();
    assert!(!a.is_empty() && !c.is_empty(), "both switches carry uuids");
    assert!(
        a.is_disjoint(&c),
        "SW1 and SW2 share {} uuid(s)",
        a.intersection(&c).count()
    );
}

/// H1.1 — the consequence agents actually hit: `route` resolves a `ref.pin` to
/// a PNS item through the PAD UUID (PNS only exposes uuid→ItemId), so when SW1
/// and SW2 shared pad ids the map could only point at ONE of them. A route to
/// the loser reported `committed_not_connected` with a "laid" length that never
/// changed wherever the part was placed (and once, a `connected` 60 mm dangling
/// tail). Exactly one of the two switches was reachable, and WHICH one flipped
/// between runs. CORRECT: BOTH copies route.
#[test]
fn route_reaches_both_copies_of_a_duplicated_footprint() {
    let b = scratch(&["two_switches.net"]);
    assert!(init_to(&b, "two_switches.net", "40x30", BOARD).ok());

    for (from, to) in [("R1.1", "SW1.1"), ("R1.2", "SW2.1")] {
        let r = pcbr_board(&b, "route", &["--from", from, "--to", to, "--json"]);
        let v = r.json();
        assert_eq!(
            v["status"].as_str(),
            Some("connected"),
            "route {from} -> {to} must connect (both copies of a duplicated footprint \
             are reachable); got {} ({})",
            v["status"],
            v["reason"]
        );
        assert!(r.ok(), "route {from} -> {to} exited {}:\n{}", r.status, r.out());
    }
}

/// H1.1 — the uuids are DERIVED from the reference designator, not random, so
/// `init` is reproducible: the writer sorts footprints/drawings by KiCad's
/// compare (uuid included), and random ids reshuffled the whole file between
/// two runs of the same command.
#[test]
fn init_is_byte_reproducible() {
    let b = scratch(&["two_switches.net"]);
    assert!(init_to(&b, "two_switches.net", "40x30", "a.kicad_pcb").ok());
    assert!(init_to(&b, "two_switches.net", "40x30", "b.kicad_pcb").ok());
    let a = std::fs::read_to_string(b.dir().join("a.kicad_pcb")).expect("read a");
    let c = std::fs::read_to_string(b.dir().join("b.kicad_pcb")).expect("read b");
    assert_eq!(a, c, "two `init` runs on the same netlist must produce the same board");
}

// ---------------------------------------------------------------------------
// H1.2 — placing a routed part cannot silently strand its copper
// ---------------------------------------------------------------------------

/// H1.2 — `place --help` said re-placing rips the moved nets' copper; it did
/// not. An agent moved C3 by 0.7 mm after routing, the track stayed put, ran
/// across a GND pad and shorted GND to VCC while `status` still read fully
/// routed. CORRECT: a part carrying copper is NOT moved silently — the move is
/// refused, nothing is written (so no short can be created), and the message
/// names the two ways forward.
#[test]
fn place_refuses_to_strand_a_routed_parts_copper() {
    let b = Board::fixture("routed");
    let before = b.text();

    let r = pcbr_board(&b, "place", &["--ref", "R20", "--at", "20,60", "--json"]);
    assert!(
        !r.ok(),
        "moving a routed part must not succeed silently (exit {}):\n{}",
        r.status,
        r.out()
    );
    let v = r.json();
    assert_eq!(v["status"].as_str(), Some("refused_carries_copper"), "{}", r.stdout);
    assert!(
        v["copper_items"].as_i64().unwrap_or(0) > 0,
        "the report names the copper that would be stranded: {}",
        r.stdout
    );
    assert_eq!(b.text(), before, "a refused place must write nothing");
}

/// H1.2 — `--rip-copper` is the documented behaviour, made real: the moved
/// part's nets lose their track copper BEFORE the part moves, so nothing is
/// left behind to cross another net's pad.
#[test]
fn place_rip_copper_rips_the_moved_nets_copper_first() {
    let b = Board::fixture("routed");
    assert!(net_segments(&b, "SD_CMD") > 0, "precondition: SD_CMD is routed");

    let r = pcbr_board(
        &b,
        "place",
        &["--ref", "R20", "--at", "20,60", "--rip-copper", "--json"],
    );
    assert!(r.ok(), "place --rip-copper failed:\n{}", r.out());
    let v = r.json();
    assert_eq!(v["count"].as_i64(), Some(1));
    assert!(
        v["copper_ripped"].as_i64().unwrap_or(0) > 0,
        "it must report what it ripped: {}",
        r.stdout
    );
    assert_eq!(v["copper_left"].as_i64(), Some(0), "nothing is left stranded");
    assert_eq!(
        net_segments(&b, "SD_CMD"),
        0,
        "the moved part's net keeps no track copper"
    );
    assert!(b.text().contains("(at 20 60"), "the part really moved");
}

/// H1.2 — `--keep-copper` is the deliberate escape hatch: it moves the part,
/// leaves the copper, and says so loudly on stderr (so it can never be the
/// SILENT short the finding describes).
#[test]
fn place_keep_copper_moves_but_warns() {
    let b = Board::fixture("routed");
    let kept = net_segments(&b, "SD_CMD");
    let r = pcbr_board(
        &b,
        "place",
        &["--ref", "R20", "--at", "20,60", "--keep-copper", "--json"],
    );
    assert!(r.ok(), "place --keep-copper failed:\n{}", r.out());
    assert!(
        r.stderr.contains("WARNING") && r.stderr.contains("LEFT BEHIND"),
        "the move must warn on stderr, got: {:?}",
        r.stderr
    );
    assert_eq!(
        r.json()["copper_left"].as_i64().unwrap_or(0) > 0,
        true,
        "the report counts the copper left behind: {}",
        r.stdout
    );
    assert_eq!(net_segments(&b, "SD_CMD"), kept, "the copper is untouched");
}

// ---------------------------------------------------------------------------
// H1.3 — deleting one segment / sweeping a rip's orphans
// ---------------------------------------------------------------------------

/// H1.3 — with no command to delete a single segment, an agent hand-edited the
/// `.kicad_pcb` (the round's only unavoidable hand edit). CORRECT: a point +
/// layer removes exactly ONE segment, the one under the point.
#[test]
fn remove_track_deletes_exactly_one_segment() {
    let b = Board::fixture("routed");
    // Pick a real segment from the dump and aim at its midpoint.
    let dump = pcbr_board(&b, "dump", &["--net", "CAM_SCL", "--json"]).json();
    let items = dump["items"].as_array().expect("dump.items").clone();
    let seg = items
        .iter()
        .find(|i| i["kind"] == "segment")
        .expect("CAM_SCL has a segment");
    let (sx, sy) = (seg["start"][0].as_f64().unwrap(), seg["start"][1].as_f64().unwrap());
    let (ex, ey) = (seg["end"][0].as_f64().unwrap(), seg["end"][1].as_f64().unwrap());
    let layer = seg["layer"].as_str().expect("segment layer").to_string();
    let mid = format!("{},{}", (sx + ex) / 2.0, (sy + ey) / 2.0);
    let before = net_segments(&b, "CAM_SCL");

    let r = pcbr_board(
        &b,
        "remove-track",
        &["--at", &mid, "--layer", &layer, "--json"],
    );
    assert!(r.ok(), "remove-track failed:\n{}", r.out());
    let v = r.json();
    assert_eq!(v["removed"].as_i64(), Some(1));
    assert_eq!(v["net"].as_str(), Some("CAM_SCL"));
    assert_eq!(v["layer"].as_str(), Some(layer.as_str()));
    assert_eq!(
        net_segments(&b, "CAM_SCL"),
        before - 1,
        "exactly one segment goes"
    );
}

/// H1.3 — a point that is not on any copper removes nothing and says so (a
/// delete must never guess at a nearby trace).
#[test]
fn remove_track_refuses_a_point_off_the_copper() {
    let b = Board::fixture("routed");
    let before = b.text();
    let r = pcbr_board(&b, "remove-track", &["--at", "-50,-50"]);
    assert!(!r.ok(), "a miss must be an error:\n{}", r.out());
    assert!(r.contains("no track/arc segment"), "{}", r.out());
    assert_eq!(b.text(), before, "nothing is written on a miss");
}

/// H1.3 — `rip --connection` left fragments whose only neighbour it had just
/// deleted; each is a DRC `unconnected_items` error while `status` reports 0
/// unconnected. CORRECT: the rip sweeps up the ends it freed, reports
/// `orphans_removed`, and `--keep-orphans` opts out.
#[test]
fn rip_connection_sweeps_up_its_orphans() {
    let swept = Board::fixture("routed");
    let kept = Board::fixture("routed");

    let a = pcbr_board(&swept, "rip", &["--connection", "U3.35-U4.5", "--json"]).json();
    let c = pcbr_board(
        &kept,
        "rip",
        &["--connection", "U3.35-U4.5", "--keep-orphans", "--json"],
    )
    .json();

    assert_eq!(
        a["removed"], c["removed"],
        "the PATH removal is identical either way"
    );
    let orphans = a["orphans_removed"].as_i64().expect("orphans_removed reported");
    assert!(orphans > 0, "the rip left orphans and must sweep them: {a}");
    assert_eq!(c["orphans_removed"].as_i64(), Some(0), "--keep-orphans opts out");

    // The sweep is scoped to the ripped net: everything else is untouched.
    assert_eq!(
        net_segments(&swept, "CAM_SCL") + orphans,
        net_segments(&kept, "CAM_SCL"),
        "the difference between the two boards is exactly the orphans"
    );
    for other in ["CAM_SDA", "GND", "+3V3"] {
        assert_eq!(
            net_segments(&swept, other),
            net_segments(&kept, other),
            "the sweep must not touch net {other}"
        );
    }
}

// ---------------------------------------------------------------------------
// H1.4 — zones can be deleted and re-prioritised
// ---------------------------------------------------------------------------

/// H1.4 — an obsolete pour could not be deleted, so it stayed in the file as
/// dead data (filling empty) and the agent added a duplicate at a higher
/// priority instead. CORRECT: `zone --remove` deletes the zone it names.
#[test]
fn zone_can_be_deleted() {
    let b = Board::fixture("routed");
    let before = zone_rows(&b);
    assert!(!before.is_empty(), "precondition: the fixture has zones");
    let victim = before[0].clone();

    let r = pcbr_board(&b, "zone", &["--index", "0", "--remove", "--json"]);
    assert!(r.ok(), "zone --remove failed:\n{}", r.out());
    let v = r.json();
    assert_eq!(v["action"].as_str(), Some("remove"));
    assert_eq!(v["zones_total"].as_i64(), Some(before.len() as i64 - 1));

    let after = zone_rows(&b);
    assert_eq!(after.len(), before.len() - 1, "the zone is gone from the file");
    // The remaining rows are the others, re-indexed.
    let same_shape = |z: &serde_json::Value| (z["net"].clone(), z["layers"].clone());
    assert!(
        after.iter().filter(|z| same_shape(z) == same_shape(&victim)).count()
            < before.iter().filter(|z| same_shape(z) == same_shape(&victim)).count(),
        "the deleted zone's net/layer row count dropped"
    );
}

/// H1.4 — a zone that loses its outline to a higher-priority same-layer pour
/// needed its priority RAISED; with no edit command the agent had to add a
/// duplicate. CORRECT: `--set-priority` changes it in place, zone count
/// unchanged, and the stale fill is cleared so the next `fill` is honest.
#[test]
fn zone_priority_can_be_changed_in_place() {
    let b = Board::fixture("routed");
    let before = zone_rows(&b);
    assert!(!before.is_empty(), "precondition: the fixture has zones");
    let was = before[0]["priority"].as_u64().unwrap_or(0);

    let r = pcbr_board(&b, "zone", &["--index", "0", "--set-priority", "6", "--json"]);
    assert!(r.ok(), "zone --set-priority failed:\n{}", r.out());
    assert_eq!(r.json()["priority"].as_u64(), Some(6));

    let after = zone_rows(&b);
    assert_eq!(after.len(), before.len(), "no zone was added or removed");
    assert_eq!(after[0]["priority"].as_u64(), Some(6), "the priority really changed");
    assert_ne!(was, 6, "precondition: the priority actually differed");
    assert_eq!(
        after[0]["filled"].as_bool(),
        Some(false),
        "the stale fill is cleared — a priority change is decided at fill time"
    );
}

// ---------------------------------------------------------------------------
// H1.5 — silkscreen reference text is editable
// ---------------------------------------------------------------------------

/// H1.5 — all six delivered boards ended with silk warnings, every one a
/// reference designator overlapping other silk or copper, and none fixable:
/// there was no command to move, rotate or hide reference text. CORRECT: all
/// three edits exist and land in the file.
#[test]
fn reference_text_can_be_moved_rotated_and_hidden() {
    let b = Board::fixture("routed");

    let r = pcbr_board(
        &b,
        "text",
        &["--ref", "R20", "--offset", "0,-1.6", "--rot", "90", "--json"],
    );
    assert!(r.ok(), "text failed:\n{}", r.out());
    let v = r.json();
    assert_eq!(v["changed"].as_i64(), Some(1));
    assert_eq!(v["fields"][0]["field"].as_str(), Some("reference"));
    assert_eq!(v["fields"][0]["to"]["rot"].as_f64(), Some(90.0));
    // The footprint-relative `(at …)` the file format wants.
    assert!(
        b.text().contains("(at 0 -1.6 90)"),
        "the reference text moved to the requested offset + angle"
    );

    let h = pcbr_board(&b, "text", &["--ref", "R20", "--hide", "--json"]);
    assert!(h.ok(), "text --hide failed:\n{}", h.out());
    assert_eq!(h.json()["fields"][0]["to"]["visible"].as_bool(), Some(false));

    let s = pcbr_board(&b, "text", &["--ref", "R20", "--show", "--json"]);
    assert!(s.ok(), "text --show failed:\n{}", s.out());
    assert_eq!(s.json()["fields"][0]["to"]["visible"].as_bool(), Some(true));
}

/// H1.5 — hiding a reference is a real DRC fix, not cosmetics: KiCad's DRC
/// skips invisible text, so the silk violations it caused go with it. Shown on
/// a board `init` builds (parts packed tight, refdes silk over the board edge).
#[test]
fn hiding_reference_text_clears_its_silk_violations() {
    let b = scratch(&["blinky.net"]);
    assert!(init_to(&b, "blinky.net", "40x30", BOARD).ok());

    let silk = |m: &HashMap<String, i64>| -> i64 {
        m.iter().filter(|(k, _)| k.starts_with("silk_")).map(|(_, v)| *v).sum()
    };
    let before = drc_by_type(&b, BOARD);
    assert!(
        silk(&before) > 0,
        "precondition: the seeded board has silk violations ({before:?})"
    );

    let r = pcbr_board(&b, "text", &["--ref", "*", "--hide", "--json"]);
    assert!(r.ok(), "text --ref '*' --hide failed:\n{}", r.out());
    assert!(r.json()["changed"].as_i64().unwrap_or(0) > 1, "a batch edit");

    let after = drc_by_type(&b, BOARD);
    assert_eq!(
        silk(&after),
        0,
        "hiding every reference designator clears the silk violations it caused \
         (before {before:?}, after {after:?})"
    );
}
