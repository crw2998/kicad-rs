//! Regression tests — round-4 **Tier 4**: the reporting and ergonomics items.
//! Each asserts the FIXED behaviour and fails on the pre-fix `pcbr` (drive the
//! old binary with `PCBR_BIN=/path/to/old/pcbr` to see it).
//!
//! | id       | finding (reporter)                                                        |
//! |----------|---------------------------------------------------------------------------|
//! | R4-T4.1  | `status.drc_errors` read 0 on a board `drc` called 7 errors (smoke555)     |
//! | R4-T4.2  | `silk --json` did not return its documented shape (smoke555)              |
//! | R4-T4.3  | no `text --dry-run`: silk fixing was guess-and-recheck (rp2040)           |
//! | R4-T4.4  | `set-zone-connect --ref` rejected `J1.S1#1` (pdtrigger)                   |
//! | R4-T4.5  | `netclass` never checked clearance against pad geometry (pdtrigger)      |
//! | R4-T4.6  | `islands` did not distinguish a via-fixable island (atmega328p)          |
//! | R4-T4.7  | the 60-tag cap evicted the bare-placement tag first (trailcam)           |
//!
//! Fixtures: `smoke555` (a small, fully routed, DRC-clean board — used wherever
//! the assertion does not need the big trail-cam board, because a full DRC on
//! `routed`/`partial` costs tens of seconds), `close_nets` (two pads, two nets),
//! `pdtrigger` (the USB-C board whose VBUS/GND pads sit 0.20 mm apart),
//! `partial` (trail-cam base with a fragmented GND pour), `blinky.net` (init'ed
//! fresh, for a deliberately single-layer pour).

mod common;
use common::*;

use serde_json::Value;

/// A temp dir holding `blinky.net`, `init`ed to a 50x40 board (same helper as
/// section 26).
fn blinky() -> Board {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::copy(fixtures_dir().join("blinky.net"), tmp.path().join("blinky.net")).unwrap();
    let b = Board { path: tmp.path().join(BOARD), dir: tmp };
    let fpd = fixtures_dir().join("footprints").to_string_lossy().into_owned();
    let r = pcbr(
        &b,
        &["init", "--net", "blinky.net", "--fp-dir", &fpd, "--outline", "50x40", "--out", BOARD],
    );
    assert!(r.ok(), "init: {}", r.out());
    b
}

// ===========================================================================
// R4-T4.1 — `status.drc_errors` means what its name says, + `drc_warnings`
//           and the `clean` gate
// ===========================================================================

/// THE acceptance property: an agent cannot gate on "is this board clean?" and
/// be told yes about a board carrying dangling copper.
///
/// The board is a two-pad board with ONE via dropped on net N1 and nothing
/// attached to it. Every completion number is green — 0/0 connections, 0
/// unconnected — and before the fix `status --json` said `drc_errors: 0` with no
/// warning field at all, while `drc` reported 1 error and 2 warnings, one of them
/// `via_dangling`: a drill and an annulus the fab will really etch.
#[test]
fn status_clean_gate_refuses_a_board_with_a_dangling_via() {
    let b = Board::fixture("close_nets");
    assert!(pcbr_board(&b, "via", &["--at", "100,100", "--net", "N1"]).ok());

    let s = pcbr_board(&b, "status", &["--json"]).json();
    let d = pcbr_board(&b, "drc", &["--json", "--limit", "500"]).json();

    // Sanity: this is the smoke555 shape of the complaint — drc sees findings,
    // and the completion counters are all zero.
    assert!(d["errors"].as_i64().unwrap() > 0, "fixture sanity: drc should see an error: {d}");
    assert_eq!(s["unconnected"].as_i64(), Some(0), "fixture sanity: {s}");
    assert!(
        d["by_type"]["via_dangling"].as_i64().unwrap_or(0) > 0,
        "fixture sanity: expected a via_dangling warning: {d}"
    );

    // (1) `drc_errors` means what `drc` means by an error.
    assert_eq!(
        s["drc_errors"].as_i64(),
        d["errors"].as_i64(),
        "status.drc_errors must equal drc.errors — two surfaces cannot disagree about the \
         same word (and they write the same `drc_errors` key into the tag sidecar). \
         status: {s}\ndrc: {d}"
    );

    // (2) the sibling the name always implied.
    assert_eq!(
        s["drc_warnings"].as_i64(),
        d["warnings"].as_i64(),
        "status --json must carry drc_warnings alongside drc_errors: {s}"
    );

    // (3) THE gate. A board with a floating via is not clean, and the report
    //     says which fact blocks it.
    assert_eq!(s["clean"], Value::Bool(false), "a dangling via must not read clean: {s}");
    let blockers = s["clean_blockers"].as_array().expect("clean_blockers list");
    assert!(
        blockers.iter().any(|x| x["what"] == "copper_warnings"
            && x["detail"].as_str().unwrap_or("").contains("via_dangling")),
        "the via_dangling WARNING must be named as a blocker (it is real copper): {s}"
    );

    // (4) the text form cannot be misread either.
    let t = pcbr_board(&b, "status", &[]);
    assert!(t.contains("clean: NO"), "text status must give the verdict: {}", t.out());
    assert!(t.contains("via_dangling"), "and name what blocks it: {}", t.out());
}

/// The other half: a genuinely clean board must still read clean, or the gate is
/// useless. `smoke555` is fully routed with 0 DRC findings of any severity.
#[test]
fn status_clean_gate_passes_a_clean_board() {
    let b = Board::fixture("smoke555");
    let s = pcbr_board(&b, "status", &["--json"]).json();
    let d = pcbr_board(&b, "drc", &["--json"]).json();
    assert_eq!(d["errors"].as_i64(), Some(0), "fixture sanity: {d}");
    assert_eq!(d["warnings"].as_i64(), Some(0), "fixture sanity: {d}");
    assert_eq!(s["drc_errors"].as_i64(), Some(0), "{s}");
    assert_eq!(s["drc_warnings"].as_i64(), Some(0), "{s}");
    assert_eq!(s["clean"], Value::Bool(true), "a finished, clean board must read clean: {s}");
    assert_eq!(s["clean_blockers"].as_array().map(Vec::len), Some(0), "{s}");
    assert!(pcbr_board(&b, "status", &[]).contains("clean: YES"));
}

/// An INCOMPLETE board is not clean either, and `unconnected` is named as the
/// blocker — the missing connections are `unconnected_items` DRC errors, which
/// is precisely the section `status.drc_errors` used to leave out.
#[test]
fn status_clean_gate_refuses_an_incomplete_board() {
    // A freshly `init`ed board: parts placed, 13 connections open, no copper.
    let b = blinky();
    let s = pcbr_board(&b, "status", &["--json"]).json();
    assert!(s["unconnected"].as_i64().unwrap() > 0, "fixture sanity: {s}");
    assert_eq!(s["clean"], Value::Bool(false), "an unrouted board is not clean: {s}");
    assert!(
        s["clean_blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["what"] == "unconnected"),
        "the open connections must be named as a blocker: {s}"
    );
}

// ===========================================================================
// R4-T4.2 — `silk --json` returns its documented shape
// ===========================================================================

/// The help promises `{ref, items:[{index,uuid,…}]}`. What came back was
/// `{"footprints":[{"ref":…,"items":[…]}], "items": 2}` — rows nested under
/// `footprints`, and `items` published TWICE with two different types: a COUNT
/// at the top level and a LIST inside each footprint. The reporting agent's
/// reader died with `KeyError: 'ref'`.
#[test]
fn silk_json_items_is_always_a_list_and_rows_name_their_ref() {
    let b = Board::fixture("smoke555");
    let v = pcbr_board(&b, "silk", &["--ref", "J1", "--json"]).json();

    // The documented shape, for a single matched footprint.
    assert_eq!(v["ref"], Value::String("J1".into()), "top-level `ref` for a single footprint: {v}");
    let items = v["items"].as_array().unwrap_or_else(|| {
        panic!("`items` must be the ROW LIST, not a count; got {}", v["items"])
    });
    assert!(!items.is_empty(), "J1 has silk graphics: {v}");
    for it in items {
        assert_eq!(it["ref"], Value::String("J1".into()), "every row names its ref: {it}");
        assert!(it["index"].is_u64(), "{it}");
        assert!(it["uuid"].is_string(), "{it}");
        assert!(it["layer"].is_string(), "{it}");
    }
    // The count is its own key, with its own name.
    assert_eq!(v["count"].as_u64(), Some(items.len() as u64), "{v}");
    // The per-part grouping is still there for consumers that used it.
    assert_eq!(v["footprints"][0]["ref"], Value::String("J1".into()), "{v}");

    // A glob across several footprints: `items` stays a flat list, every row
    // still names the part it came from, and `count` still counts.
    let g = pcbr_board(&b, "silk", &["--ref", "*", "--json"]).json();
    let rows = g["items"].as_array().expect("items is a list under a glob too");
    assert!(rows.len() > items.len(), "the glob must span more parts: {}", rows.len());
    assert_eq!(g["count"].as_u64(), Some(rows.len() as u64));
    let refs: std::collections::BTreeSet<&str> =
        rows.iter().filter_map(|r| r["ref"].as_str()).collect();
    assert!(refs.len() > 1, "rows from several parts, each naming its own: {refs:?}");
    // With more than one footprint matched there is no single `ref`, and the
    // field says so by being null rather than by being absent or wrong.
    assert_eq!(g["ref"], Value::Null, "{}", g["ref"]);
}

// ===========================================================================
// R4-T4.3 — `text --dry-run`
// ===========================================================================

/// rp2040 took 22 silk warnings to 0 with 18 `text --at` moves and 3 DRC
/// iterations, and two of those guesses parked a refdes on a refdes it had just
/// moved — a fact only the NEXT `drc` revealed. `--dry-run` runs that check on
/// the moved board, before anything is written.
#[test]
fn text_dry_run_predicts_the_collision_and_writes_nothing() {
    let b = Board::fixture("smoke555");
    let before_bytes = b.text();

    // C1's origin: parking R1's reference there lands it on C1's pad and silk.
    let r = pcbr_board(&b, "text", &["--ref", "R1", "--at", "27.0,18.5", "--dry-run", "--json"]);
    assert!(r.ok(), "{}", r.out());
    let v = r.json();

    assert_eq!(v["dry_run"], Value::Bool(true), "{v}");
    assert_eq!(v["written"], Value::Bool(false), "{v}");
    assert_eq!(v["out"], Value::Null, "a dry run has no destination: {v}");
    assert_eq!(v["changed"].as_u64(), Some(1), "{v}");

    // It says what the move would do to the silkscreen, and names the part the
    // refdes would land on.
    let introduced = v["silk"]["introduced"].as_array().expect("silk.introduced");
    assert!(!introduced.is_empty(), "the collision must be predicted: {v}");
    let text = serde_json::to_string(introduced).unwrap();
    assert!(text.contains("R1 reference"), "the moved item must be named: {text}");
    assert!(text.contains("C1"), "and the part it lands on: {text}");
    assert_eq!(v["silk"]["before"]["total"].as_u64(), Some(0), "{v}");
    assert!(v["silk"]["after"]["total"].as_u64().unwrap() >= 2, "{v}");
    assert_eq!(
        v["silk"]["delta"].as_i64(),
        Some(v["silk"]["after"]["total"].as_i64().unwrap()
            - v["silk"]["before"]["total"].as_i64().unwrap()),
        "{v}"
    );

    // NOTHING was written and no tag was minted.
    assert_eq!(b.text(), before_bytes, "a dry run must not touch the board");
    assert!(
        !b.dir().join("board.kicad_pcb.history").exists(),
        "a dry run must not mint a tag"
    );

    // And the prediction is TRUE: applying the same move for real produces
    // exactly the findings the dry run listed.
    let predicted: std::collections::BTreeSet<String> = introduced
        .iter()
        .map(|x| format!("{}|{}", x["type"], x["message"]))
        .collect();
    assert!(pcbr_board(&b, "text", &["--ref", "R1", "--at", "27.0,18.5"]).ok());
    let d = pcbr_board(&b, "drc", &["--json", "--limit", "500"]).json();
    let actual: std::collections::BTreeSet<String> = d["violations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| format!("{}|{}", x["type"], x["message"]))
        .collect();
    for p in &predicted {
        assert!(actual.contains(p), "dry run predicted {p}, real drc did not report it: {d}");
    }
}

/// A dry run that clears findings reports them under `resolved`, and the board
/// is still untouched.
#[test]
fn text_dry_run_reports_what_a_move_would_resolve() {
    let b = Board::fixture("smoke555");
    // Create the overlap for real...
    assert!(pcbr_board(&b, "text", &["--ref", "R1", "--at", "27.0,18.5"]).ok());
    let before = pcbr_board(&b, "drc", &["--json", "--limit", "500"]).json()["count"]
        .as_i64()
        .unwrap();
    assert!(before > 0, "precondition: the board now has silk findings");
    let bytes = b.text();

    // ... then ask what hiding it would do, without doing it.
    let v = pcbr_board(&b, "text", &["--ref", "R1", "--hide", "--dry-run", "--json"]).json();
    assert!(
        !v["silk"]["resolved"].as_array().unwrap().is_empty(),
        "hiding the refdes must be predicted to clear findings: {v}"
    );
    assert!(v["silk"]["delta"].as_i64().unwrap() < 0, "{v}");
    assert_eq!(b.text(), bytes, "still nothing written");
}

/// `silk` carries the same contract: silk GRAPHICS are moved by the same
/// guess-and-recheck loop, so `--dry-run` predicts there too and writes nothing.
#[test]
fn silk_dry_run_predicts_the_collision_and_writes_nothing() {
    let b = Board::fixture("smoke555");
    let before_bytes = b.text();
    let r = pcbr_board(&b, "silk", &["--ref", "J1", "--offset", "5,0", "--dry-run", "--json"]);
    assert!(r.ok(), "{}", r.out());
    let v = r.json();
    assert_eq!(v["dry_run"], Value::Bool(true), "{v}");
    assert_eq!(v["written"], Value::Bool(false), "{v}");
    assert!(v["changed"].as_u64().unwrap() > 0, "{v}");
    assert!(
        !v["silk"]["introduced"].as_array().unwrap().is_empty(),
        "sliding J1's body outline onto D1 must be predicted: {v}"
    );
    assert!(
        serde_json::to_string(&v["silk"]["introduced"]).unwrap().contains("D1"),
        "and name the part it lands on: {v}"
    );
    assert_eq!(b.text(), before_bytes, "a dry run must not touch the board");
    assert!(!b.dir().join("board.kicad_pcb.history").exists(), "no tag either");

    // --dry-run and --out contradict each other and say so.
    let c = pcbr_board(&b, "silk", &["--ref", "J1", "--offset", "5,0", "--dry-run", "--out", "x.kicad_pcb"]);
    assert!(!c.ok() && c.contains("--dry-run"), "{}", c.out());
}

// ===========================================================================
// R4-T4.4 — one pad-reference grammar
// ===========================================================================

/// `route`, `locate`, `ratsnest` and `islands` all PRINT `J1.S1#1` for a
/// footprint with several pads sharing a number, and all accept it back.
/// `set-zone-connect` refused it ("footprint J1 has no pad 'S1#1'").
#[test]
fn set_zone_connect_accepts_the_hash_and_at_disambiguators() {
    let b = Board::fixture("pdtrigger");
    // Sanity: `locate` prints the `#N` form for J1's four S1 shield pads.
    let loc = pcbr_board(&b, "locate", &["--ref", "J1"]);
    assert!(loc.contains("J1.S1#1") && loc.contains("J1.S1#4"), "{}", loc.out());

    // `#1` and `#2` select DIFFERENT pads, at the coordinates `locate` printed.
    let one = pcbr_board(&b, "set-zone-connect", &["--ref", "J1.S1#1", "--mode", "thermal", "--dry-run", "--json"]);
    assert!(one.ok(), "the `#N` form the other commands print was refused: {}", one.out());
    let j1 = one.json();
    assert_eq!(j1["count"].as_u64(), Some(1), "`#N` names exactly one pad: {j1}");
    assert_eq!(j1["pads"][0]["x"].as_f64(), Some(7.33), "{j1}");

    let two = pcbr_board(&b, "set-zone-connect", &["--ref", "J1.S1#2", "--mode", "thermal", "--dry-run", "--json"]);
    assert!(two.ok(), "{}", two.out());
    assert_eq!(two.json()["pads"][0]["x"].as_f64(), Some(3.15), "#2 is a different pad");

    // The `@x,y` form survives the comma-list split (its own comma is part of
    // the coordinate, not a term separator).
    let at = pcbr_board(&b, "set-zone-connect", &["--ref", "J1.S1@3.150,21.820", "--mode", "thermal", "--dry-run", "--json"]);
    assert!(at.ok(), "the `@x,y` form was refused: {}", at.out());
    let ja = at.json();
    assert_eq!(ja["count"].as_u64(), Some(1), "{ja}");
    assert_eq!(ja["pads"][0]["y"].as_f64(), Some(21.82), "{ja}");

    // Bare `J1.S1` still means every S1 pad (the batch form is unchanged).
    let all = pcbr_board(&b, "set-zone-connect", &["--ref", "J1.S1", "--mode", "thermal", "--dry-run", "--json"]);
    assert!(all.ok(), "{}", all.out());
    assert_eq!(all.json()["count"].as_u64(), Some(4), "the un-suffixed form still batches");

    // A comma list mixing the forms resolves as a union.
    let mixed = pcbr_board(&b, "set-zone-connect", &["--ref", "J1.S1#1,J1.A1", "--mode", "thermal", "--dry-run", "--json"]);
    assert!(mixed.ok(), "{}", mixed.out());
    assert_eq!(mixed.json()["count"].as_u64(), Some(2), "{}", mixed.out());
}

/// An out-of-range `#N` keeps the error message's quality: it says how many
/// pads there actually are and which indices are valid, and writes nothing.
#[test]
fn set_zone_connect_explains_an_out_of_range_disambiguator() {
    let b = Board::fixture("pdtrigger");
    let before = b.text();
    let r = pcbr_board(&b, "set-zone-connect", &["--ref", "J1.S1#9", "--mode", "thermal"]);
    assert!(!r.ok(), "an impossible index must be refused: {}", r.out());
    let out = r.out();
    assert!(out.contains("only 4 pad(s)"), "say how many there are: {out}");
    assert!(out.contains("#1..#4"), "and which are valid: {out}");
    assert!(out.contains("nothing was changed"), "{out}");
    assert_eq!(b.text(), before, "a refused --ref must not write the board");
}

// ===========================================================================
// R4-T4.5 — `netclass` checks the clearance against pad geometry
// ===========================================================================

/// pdtrigger set `Power` clearance to 0.25 mm on a board whose USB-C connector
/// has VBUS and GND pads 0.20 mm apart: 8 permanent, unfixable "conflicts" on a
/// board with zero copper, between the connector's own pads. Relaxing to 0.20
/// took it to 0 with nothing else changed. `netclass` now says so at the moment
/// the value is set — as a WARNING, because a tighter-than-geometry clearance is
/// a legitimate (if temporary) choice.
#[test]
fn netclass_warns_when_the_clearance_exceeds_pad_geometry() {
    let b = Board::fixture("pdtrigger");
    let r = pcbr_board(
        &b,
        "netclass",
        &["--class", "Power", "--clearance", "0.25", "--nets", "VBUS,GND", "--json"],
    );
    assert!(r.ok(), "the value must still be WRITTEN, not refused: {}", r.out());
    assert!(
        r.stderr.contains("WARNING") && r.stderr.contains("PAD GEOMETRY"),
        "a clearance the geometry cannot carry must warn: {}",
        r.stderr
    );

    let g = &r.json()["clearance_geometry"];
    assert!(!g.is_null(), "the report must carry the finding as data too: {}", r.stdout);
    assert_eq!(g["impossible_pairs"].as_u64(), Some(8), "pdtrigger's 8 unfixable pairs: {g}");
    assert_eq!(g["tightest_gap_mm"].as_f64(), Some(0.2), "{g}");
    assert_eq!(g["max_satisfiable_clearance_mm"].as_f64(), Some(0.2), "{g}");

    // The pads are NAMED, with their nets — the whole point.
    let pairs = g["pairs"].as_array().unwrap();
    let txt = serde_json::to_string(pairs).unwrap();
    assert!(txt.contains("VBUS") && txt.contains("GND"), "{txt}");
    assert!(txt.contains("J1."), "the offending pads are the connector's own: {txt}");
    for p in pairs {
        assert_eq!(p["same_footprint"], Value::Bool(true), "{p}");
        assert!(p["gap_mm"].as_f64().unwrap() < 0.25, "{p}");
    }

    // The class really was written (a warning is not a refusal).
    let pro: Value =
        serde_json::from_str(&std::fs::read_to_string(b.dir().join("board.kicad_pro")).unwrap())
            .unwrap();
    let classes = pro["net_settings"]["classes"].as_array().unwrap();
    let power = classes.iter().find(|c| c["name"] == "Power").expect("Power class written");
    assert_eq!(power["clearance"].as_f64(), Some(0.25), "{power}");
}

/// The value the geometry CAN carry is silent — no warning, and the report says
/// so explicitly with a null rather than by omitting the field.
///
/// BEHAVIOUR PIN, not a before/after repro: `clearance_geometry` is absent on
/// the pre-fix binary and `serde_json` reads an absent key as `Null`, so this
/// one test passes both ways. It exists to hold the no-false-alarm half of the
/// contract — its sibling above is the test that fails before the fix.
#[test]
fn netclass_is_silent_when_the_geometry_carries_the_clearance() {
    let b = Board::fixture("pdtrigger");
    let r = pcbr_board(
        &b,
        "netclass",
        &["--class", "Power", "--clearance", "0.20", "--nets", "VBUS,GND", "--json"],
    );
    assert!(r.ok(), "{}", r.out());
    assert!(!r.stderr.contains("PAD GEOMETRY"), "0.20 mm fits: {}", r.stderr);
    assert_eq!(r.json()["clearance_geometry"], Value::Null, "{}", r.stdout);
}

// ===========================================================================
// R4-T4.6 — `islands` distinguishes a via-fixable island from a track-only one
// ===========================================================================

/// atmega328p spent three routing attempts on a 482 mm² `single-connection`
/// region carrying BOTH F.Cu and B.Cu copper: a stitch via cannot fix it at all,
/// because the barrel lands on copper that is already part of the same severed
/// island. The layer-set form of that is reproduced here with two disjoint
/// same-net pours on ONE layer: the island already spans every layer the main
/// pour is on, so no via can bridge them.
#[test]
fn islands_says_when_no_stitch_via_can_fix_an_island() {
    let b = blinky();
    // Two disjoint GND pours on F.Cu only: one is the main plane, the other an
    // island carrying its own GND pads.
    assert!(pcbr_board(&b, "zone", &["--net", "GND", "--layer", "F.Cu", "--area", "0,0,15,10"]).ok());
    assert!(pcbr_board(&b, "zone", &["--net", "GND", "--layer", "F.Cu", "--area", "25,0,40,10"]).ok());
    assert!(pcbr_board(&b, "fill", &[]).ok());

    let n = pcbr_board(&b, "islands", &["--net", "GND", "--json"]).json()["nets"][0].clone();
    assert_eq!(n["main_pour_layers"], serde_json::json!(["F.Cu"]), "{n}");

    let island = n["regions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["is_main"] == Value::Bool(false))
        .expect("one island region");
    assert_eq!(
        island["via_fixable"],
        Value::Bool(false),
        "an island already on every layer the main pour is on cannot be reached by a via: {island}"
    );
    assert_eq!(island["fix"], Value::String("track".into()), "{island}");

    let groups = n["stitch_groups"].as_array().unwrap();
    assert!(!groups.is_empty(), "{n}");
    for g in groups {
        assert_eq!(g["via_fixable"], Value::Bool(false), "{g}");
        assert_eq!(g["fix"], Value::String("track".into()), "{g}");
        let cmd = g["command"].as_str().unwrap_or("");
        assert!(
            cmd.starts_with("pcbr route "),
            "the suggested command must be a TRACK, not a via that cannot work: {cmd}"
        );
        assert!(g["why"].as_str().unwrap_or("").contains("track out"), "{g}");
    }
    // The main pour names a target for that track.
    assert!(n["main_pour_pad"].is_string(), "{n}");

    // The text form must not suggest a via either.
    let t = pcbr_board(&b, "islands", &["--net", "GND"]);
    assert!(t.contains("NO STITCH VIA CAN FIX THIS"), "{}", t.out());
    assert!(t.contains("NOT via-fixable"), "{}", t.out());
    assert!(t.contains("pcbr route --board"), "{}", t.out());
}

/// The other side: on the trail-cam board the main GND pour spans F.Cu AND
/// B.Cu while the islands are F.Cu only, so a via genuinely can bond them —
/// and the report says `via` with the `via` command, as it always did.
#[test]
fn islands_still_suggests_a_via_when_one_can_work() {
    let b = Board::fixture("partial");
    let n = pcbr_board(&b, "islands", &["--net", "GND", "--json"]).json()["nets"][0].clone();
    assert_eq!(n["main_pour_layers"], serde_json::json!(["F.Cu", "B.Cu"]), "{n}");
    for g in n["stitch_groups"].as_array().unwrap() {
        assert_eq!(g["via_fixable"], Value::Bool(true), "{g}");
        assert_eq!(g["fix"], Value::String("via".into()), "{g}");
        assert!(g["command"].as_str().unwrap_or("").starts_with("pcbr via "), "{g}");
    }
}

/// The second half of the finding: on a 0.4 mm-pitch QFN the suggested
/// `via --at <pad>` is un-placeable, and `stitch_groups` already had the answer
/// — any OTHER pad of the same group does the identical job — but the report
/// never said so as data.
#[test]
fn islands_names_the_alternative_stitch_pads_of_a_group() {
    let b = Board::fixture("partial");
    let n = pcbr_board(&b, "islands", &["--net", "GND", "--json"]).json()["nets"][0].clone();
    let groups = n["stitch_groups"].as_array().unwrap();

    // U4.15 + U4.25 share an island: two interchangeable stitch points.
    let multi = groups
        .iter()
        .find(|g| g["pad_count"].as_u64() == Some(2))
        .expect("the U4 group with two pads");
    let alts = multi["alternatives"].as_array().expect("alternatives list");
    assert_eq!(alts.len(), 1, "one alternative to the representative: {multi}");
    let alt = &alts[0];
    assert!(alt["pad"].is_string() && alt["pad"] != multi["representative"], "{multi}");
    assert!(
        alt["command"].as_str().unwrap_or("").starts_with("pcbr via "),
        "the alternative must come with a runnable command: {alt}"
    );
    assert!(alt["at"].as_array().map(Vec::len) == Some(2), "{alt}");
    assert!(
        multi["if_refused"].as_str().unwrap_or("").contains("fine-pitch"),
        "and say WHEN to reach for it: {multi}"
    );

    // A single-pad group says the opposite, rather than implying an alternative
    // that does not exist.
    let single = groups
        .iter()
        .find(|g| g["pad_count"].as_u64() == Some(1))
        .expect("a single-pad group");
    assert_eq!(single["alternatives"].as_array().map(Vec::len), Some(0), "{single}");
    assert!(single["if_refused"].as_str().unwrap_or("").contains("single pad"), "{single}");
}

// ===========================================================================
// R4-T4.7 — the 60-tag cap must not eat the history ROOT
// ===========================================================================

/// The cap evicts the oldest unpinned tag, and the oldest tag is by construction
/// the bare-placement state a placement-driven loop keeps returning to.
/// trailcam lost exactly that one and `restore <tag>` answered "unknown tag or
/// checkpoint"; recovery cost a whole side-quest. The root is now pinned the way
/// verified-clean tags already were.
#[test]
fn the_history_root_survives_the_tag_cap() {
    let b = Board::fixture("close_nets");

    // The first write seeds a `baseline` tag and mints the first real tag.
    assert!(pcbr_board(&b, "text", &["--ref", "*", "--offset", "0,0.01"]).ok());
    let first = pcbr_board(&b, "tags", &["--json"]).json();
    let root: Vec<String> = first["tags"]
        .as_array()
        .unwrap()
        .iter()
        .rev() // tags list is newest-first
        .map(|t| t["tag"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(root.len(), 2, "baseline + first write: {first}");

    // Drive well past the 60-tag cap.
    for i in 0..70 {
        let off = format!("0,{:.3}", 0.02 + i as f64 * 0.01);
        assert!(pcbr_board(&b, "text", &["--ref", "*", "--offset", &off]).ok());
    }

    let after = pcbr_board(&b, "tags", &["--json"]).json();
    let live: Vec<&str> =
        after["tags"].as_array().unwrap().iter().filter_map(|t| t["tag"].as_str()).collect();
    assert!(live.len() <= 60, "the cap still applies: {}", live.len());
    for r in &root {
        assert!(
            live.contains(&r.as_str()),
            "the history ROOT tag {r} must survive the cap (it is the bare-placement state a \
             placement loop returns to); live tags: {live:?}"
        );
    }
    // And it says WHY it survived.
    let row = after["tags"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["tag"].as_str() == Some(root[1].as_str()))
        .unwrap();
    assert_eq!(row["pinned"], Value::Bool(true), "{row}");
    assert_eq!(row["pin_reason"], Value::String("root".into()), "{row}");

    // The whole point: `restore` of the root works.
    let r = pcbr(&b, &["restore", "--board", BOARD, &root[1]]);
    assert!(r.ok(), "restore of the root tag must work: {}", r.out());
}

/// A tag the cap DID take is no longer reported as if it never existed: the
/// history remembers the name, and the message gives the remedy (`checkpoint`)
/// instead of implying a typo. The failed restore stays atomic.
#[test]
fn restore_says_when_a_tag_was_evicted_rather_than_unknown() {
    let b = Board::fixture("close_nets");
    for i in 0..70 {
        let off = format!("0,{:.3}", 0.01 + i as f64 * 0.01);
        assert!(pcbr_board(&b, "text", &["--ref", "*", "--offset", &off]).ok());
    }
    let idx: Value = serde_json::from_str(
        &std::fs::read_to_string(b.dir().join("board.kicad_pcb.history/tags.json")).unwrap(),
    )
    .unwrap();
    let evicted = idx["evicted"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .expect("the cap evicted something and the index remembers it")
        .to_string();

    let before = b.text();
    let r = pcbr(&b, &["restore", "--board", BOARD, &evicted]);
    assert!(!r.ok(), "the tag really is gone: {}", r.out());
    let out = r.out();
    assert!(out.contains("EVICTED"), "say what actually happened: {out}");
    assert!(out.contains("checkpoint"), "and give the remedy: {out}");
    assert!(out.contains("Nothing was changed"), "{out}");
    assert_eq!(b.text(), before, "a failed restore stays atomic");

    // A genuine typo still reads as a typo, and says so distinctly.
    let t = pcbr(&b, &["restore", "--board", BOARD, "no-such-tag-99"]);
    assert!(!t.ok());
    assert!(t.contains("never evicted"), "{}", t.out());
}
