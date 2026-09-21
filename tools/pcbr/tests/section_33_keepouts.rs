//! Regression tests — group K3 of the round-5 fix wave: **rule areas /
//! keepouts** (round-4 findings R4-05 and R4-06, plus two tier-4 items).
//!
//! R4-05 has two halves, both of which had safety consequences in the field:
//!
//! 1. **You could not create one.** `zone` only poured copper (`--net` was
//!    mandatory), so an ESP32-C3 module's antenna keep-out was *unenforced* —
//!    `via --help` advertised refusing vias inside "a footprint's antenna
//!    keepout" and `locate --grid` had a `K` legend, so the DRC engine plainly
//!    understood rule areas; there was simply no command that made one. A later
//!    `autoroute` would have routed straight through the antenna.
//! 2. **You could not see one that already existed.** `RF_Module:ESP32-WROOM-32`
//!    carries a keep-out on every copper layer covering 48 x 20.94 mm — 21 % of
//!    a real 4-layer board — and `pcbr zones` reported `count: 0` while
//!    `locate --region` returned no keepout row *although its own help said it
//!    lists keepouts*. The filler, the router and `drc` honoured it; only the
//!    read-only commands were blind, because they walked `board.zones` and a
//!    footprint-borne zone lives in `fp.zones`.
//!
//! R4-06 is discoverability: `locate --region --grid` was praised by 4 of 6
//! field agents and pointed at by nothing, so the two commands whose failure is
//! the moment it helps (`route`, `via`) now cross-reference it.
//!
//! Tier-4: `zone`'s reported index silently went stale when a later write
//! re-sorted the file, and `locate --grid --json`'s grid was a bare list of
//! strings where the text form labels every row with its y coordinate.
//!
//! Fixtures used (under `tests/fixtures/`):
//! - `power_route.kicad_pcb` — 4 single-pad parts on a 40 x 30 board
//!   (90,90)-(130,120); nets PWR (P1-P2, y=100) and SIG (S1-S2, y=110).
//! - `esp32_wroom32.net` + `footprints/RF_Module.pretty/ESP32-WROOM-32.kicad_mod`
//!   — the GENUINE stock KiCad footprint that caused the finding, keep-out
//!   polygon (-24,-9.8)-(24,-30.74) local, all copper layers, all five keepout
//!   classes forbidden.

mod common;
use common::*;

use serde_json::Value;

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

/// The ESP32-WROOM-32 board: `init` the netlist, then place U1 at (50,40) so
/// the module's library-local keep-out lands at (26,9.26)-(74,30.2) mm.
fn esp32_board() -> Board {
    let b = scratch(&["esp32_wroom32.net"]);
    let fpd = fp_dir();
    let r = pcbr(
        &b,
        &["init", "--net", "esp32_wroom32.net", "--fp-dir", fpd.as_str(),
          "--outline", "100x70", "--out", BOARD],
    );
    assert!(r.ok(), "init failed: {}", r.out());
    let r = pcbr_board(&b, "place", &["--ref", "U1", "--at", "50,40"]);
    assert!(r.ok(), "place U1 failed: {}", r.out());
    // Fixture sanity: the keep-out really is in the file, on four+ copper
    // layers, at the placed position. (If this ever fails the fixture changed,
    // not the code under test.)
    assert!(b.text().contains("(keepout"), "fixture must carry a footprint keepout");
    b
}

/// The keep-out's expected board-space bbox for `esp32_board()`.
const ESP32_KEEPOUT: (f64, f64, f64, f64) = (26.0, 9.26, 74.0, 30.2);

fn about(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.01
}

fn bbox_of(v: &Value) -> (f64, f64, f64, f64) {
    let f = |i: usize| v[i].as_f64().unwrap_or(f64::NAN);
    (f(0), f(1), f(2), f(3))
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str()).map(str::to_string).collect())
        .unwrap_or_default()
}

// ===========================================================================
// R4-05 half two — an EXISTING footprint-borne keepout must be visible
// ===========================================================================

/// `zones` must list a rule area that ships inside a footprint. Before the fix
/// `zones` walked `board.zones` only, so this board — whose single largest
/// obstacle covers 48 x 21 mm — reported `count: 0`.
#[test]
fn zones_lists_a_footprint_borne_keepout() {
    let b = esp32_board();
    let v = pcbr_board(&b, "zones", &["--json"]).json();

    assert_eq!(
        v["keepouts"].as_i64(),
        Some(1),
        "zones must report the footprint's keepout in `keepouts`; got: {}",
        serde_json::to_string(&v).unwrap()
    );
    let rows = v["zones"].as_array().expect("zones.zones");
    let ko: Vec<&Value> = rows.iter().filter(|z| z["rule_area"] == Value::Bool(true)).collect();
    assert_eq!(ko.len(), 1, "exactly one rule-area row: {rows:?}");
    let k = ko[0];

    assert_eq!(k["owner"], Value::String("U1".into()), "the row must name the footprint it travels with");
    let layers = strs(&k["layers"]);
    assert!(
        layers.contains(&"F.Cu".to_string()) && layers.contains(&"B.Cu".to_string()),
        "the ESP32-WROOM-32 keepout is on every copper layer; got {layers:?}"
    );
    let forbids = strs(&k["forbids"]);
    for want in ["tracks", "vias", "pads", "copperpour", "footprints"] {
        assert!(forbids.contains(&want.to_string()), "keepout must forbid {want}; got {forbids:?}");
    }
    let (x0, y0, x1, y1) = bbox_of(&k["outline_bbox_mm"]);
    let (e0, e1, e2, e3) = ESP32_KEEPOUT;
    assert!(
        about(x0, e0) && about(y0, e1) && about(x1, e2) && about(y1, e3),
        "keepout bbox must be the placed library polygon {ESP32_KEEPOUT:?}; got ({x0},{y0},{x1},{y1})"
    );

    // The text form must say so too — an agent reading the human output must
    // not have to ask for --json to learn a fifth of the board is off limits.
    let t = pcbr_board(&b, "zones", &[]);
    assert!(t.contains("KEEPOUT"), "text `zones` must mark the rule area: {}", t.out());
    assert!(t.contains("owner=U1"), "text `zones` must name the owning footprint: {}", t.out());
}

/// `locate --region`'s help has always said it lists keepouts. It did not list
/// footprint-borne ones: on the board that produced the finding it answered
/// `by_kind {pad, segment, zone_fill}` with no keepout row.
#[test]
fn locate_region_returns_a_footprint_borne_keepout() {
    let b = esp32_board();
    // A 10 x 8 mm window wholly inside the keep-out.
    let v = pcbr_board(&b, "locate", &["--region", "30,12,40,20", "--json"]).json();

    assert_eq!(
        v["by_kind"]["keepout"].as_i64(),
        Some(1),
        "locate --region must report the keepout covering this window; got by_kind {}",
        v["by_kind"]
    );
    let k = v["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["kind"] == "keepout")
        .expect("a keepout item row");
    assert_eq!(k["owner"], Value::String("U1".into()));
    let forbids = strs(&k["forbids"]);
    assert!(forbids.contains(&"tracks".to_string()) && forbids.contains(&"vias".to_string()), "{forbids:?}");
    let (x0, y0, x1, y1) = bbox_of(&k["outline_bbox_mm"]);
    let (e0, e1, e2, e3) = ESP32_KEEPOUT;
    assert!(about(x0, e0) && about(y0, e1) && about(x1, e2) && about(y1, e3), "({x0},{y0},{x1},{y1})");

    let t = pcbr_board(&b, "locate", &["--region", "30,12,40,20"]);
    assert!(t.contains("keepout"), "text form must list it too: {}", t.out());
}

/// `locate --grid` already carried a `K` legend; verify it actually marks a
/// footprint-borne keep-out, and that the JSON names the rule areas the probe
/// was tested against so `K`'s presence is checkable.
#[test]
fn locate_grid_marks_a_footprint_borne_keepout() {
    let b = esp32_board();
    let v = pcbr_board(&b, "locate", &["--region", "30,12,36,18", "--grid", "1.0", "--json"]).json();
    let grid = strs(&v["grid"]);
    assert!(
        grid.iter().any(|row| row.contains('K')),
        "every cell of this window is inside U1's keepout, so the grid must be K: {grid:?}"
    );
    let tested = v["keepouts_tested"].as_array().expect("keepouts_tested");
    assert_eq!(tested.len(), 1, "the rule area the probe was tested against must be named: {v}");
    let (x0, y0, x1, y1) = bbox_of(&tested[0]["outline_bbox_mm"]);
    let (e0, e1, e2, e3) = ESP32_KEEPOUT;
    assert!(about(x0, e0) && about(y0, e1) && about(x1, e2) && about(y1, e3), "({x0},{y0},{x1},{y1})");
}

// ===========================================================================
// R4-05 half one — a keepout must be CREATABLE, and then ENFORCED
// ===========================================================================

/// The keepout `zone --keepout` writes for the tests below: a 4 mm band right
/// across the middle of `power_route`, on every copper layer.
fn banded_board() -> Board {
    let b = Board::fixture("power_route");
    let r = pcbr_board(
        &b,
        "zone",
        &["--keepout", "--layer", "all", "--area", "108,90,112,120", "--json"],
    );
    assert!(r.ok(), "zone --keepout failed: {}", r.out());
    b
}

/// The decisive end-to-end test for R4-05: create a rule area from the CLI and
/// show that every part of the tool agrees it is there — `zones` lists it,
/// `locate --region` returns it, `locate --grid` maps it, and (the point of the
/// whole exercise) `via` and `route` REFUSE to put copper inside it. A keepout
/// that only exists in the file is not a fix.
#[test]
fn created_keepout_is_listed_located_and_enforced() {
    let b = banded_board();

    // --- it is in the file, spelled the way KiCad spells one ---
    let text = b.text();
    assert!(text.contains("(keepout"), "a rule area must be written as a (keepout ...) zone:\n{text}");
    assert!(
        text.contains("(tracks not_allowed)") && text.contains("(vias not_allowed)")
            && text.contains("(copperpour not_allowed)"),
        "default --forbid must keep tracks, vias and copper pours out:\n{text}"
    );

    // --- `zones` lists it ---
    let v = pcbr_board(&b, "zones", &["--json"]).json();
    assert_eq!(v["keepouts"].as_i64(), Some(1), "zones must list the new rule area: {v}");
    let k = v["zones"].as_array().unwrap().iter().find(|z| z["rule_area"] == Value::Bool(true)).unwrap();
    assert_eq!(k["owner"], Value::Null, "a board-owned keepout has no footprint owner");
    assert_eq!(k["net"], Value::String(String::new()), "a rule area carries no net");
    let layers = strs(&k["layers"]);
    assert!(layers.contains(&"F.Cu".to_string()) && layers.contains(&"B.Cu".to_string()), "{layers:?}");

    // --- `locate --region` returns it ---
    let v = pcbr_board(&b, "locate", &["--region", "109,99,111,101", "--json"]).json();
    assert_eq!(v["by_kind"]["keepout"].as_i64(), Some(1), "locate --region must return it: {v}");

    // --- `locate --grid` maps it ---
    let v = pcbr_board(
        &b,
        "locate",
        &["--region", "108.5,98,111.5,102", "--grid", "0.5", "--net", "PWR", "--json"],
    )
    .json();
    assert!(
        strs(&v["grid"]).iter().any(|r| r.contains('K')),
        "the grid inside the band must be K: {v}"
    );

    // --- `via` REFUSES inside it ---
    let r = pcbr_board(&b, "via", &["--at", "110,100", "--net", "PWR", "--json"]);
    assert!(!r.ok(), "via inside a keepout must be refused (exit != 0): {}", r.out());
    let v = r.json();
    assert_eq!(
        v["status"], "refused_rules",
        "via inside a keepout must be refused_rules; got {v}"
    );
    // [R4-06] the refusal is exactly the moment `locate --grid` helps.
    let reason = v["reason"].as_str().unwrap_or_default();
    assert!(
        reason.contains("locate") && reason.contains("--grid"),
        "a refused via must point at `locate --region … --grid P`: {reason}"
    );
    assert!(
        !b.text().contains("(via "),
        "a refused via must not be written to the board"
    );

    // --- `route` REFUSES to cross it ---
    // P1 (100,100) -> P2 (120,100) can only be joined by crossing the band, on
    // any copper layer. The router must not connect them, and must leave no
    // copper inside the band.
    let r = pcbr_board(&b, "route", &["--from", "P1.1", "--to", "P2.1"]);
    assert!(
        !r.contains("CONNECTED"),
        "route must not cross a keepout that spans the board: {}",
        r.out()
    );
    let inside = segments_touching(&b.text(), (108.0, 90.0, 112.0, 120.0));
    assert!(inside.is_empty(), "route laid copper inside the keepout: {inside:?}");

    // --- `drc` agrees the board is clean (nothing was forced in) ---
    let d = pcbr_board(&b, "drc", &["--json"]).json();
    assert_eq!(
        d["by_type"]["items_not_allowed"].as_i64().unwrap_or(0),
        0,
        "no copper should be inside the keepout, so no items_not_allowed: {d}"
    );
}

/// `--forbid copperpour` (on by default) must actually keep a pour out: the
/// zone filler is the other consumer of a rule area, and an antenna keep-out
/// that a `--full-board` GND pour floods is exactly the failure the command
/// exists to prevent.
#[test]
fn created_keepout_keeps_a_pour_out() {
    let b = banded_board();
    let r = pcbr_board(&b, "zone", &["--net", "PWR", "--layer", "F.Cu", "--full-board"]);
    assert!(r.ok(), "zone: {}", r.out());
    let r = pcbr_board(&b, "fill", &[]);
    assert!(r.ok(), "fill: {}", r.out());

    let v = pcbr_board(&b, "locate", &["--region", "109,99,111,101", "--json"]).json();
    let fill = v["items"].as_array().unwrap().iter().find(|i| i["kind"] == "zone_fill");
    assert!(
        fill.is_none(),
        "the pour must not fill into the keepout; locate found {:?}",
        fill
    );
    // …but it DID pour elsewhere, so this is not just an empty fill.
    let v = pcbr_board(&b, "locate", &["--region", "95,95,100,105", "--json"]).json();
    assert!(
        v["items"].as_array().unwrap().iter().any(|i| i["kind"] == "zone_fill"),
        "sanity: the pour must exist outside the keepout: {v}"
    );
}

/// `--forbid` selects the classes, matching KiCad's own `ZONE` keepout flags.
/// `--forbid tracks,vias,pads` is KiCad's dialog default (copper pours ALLOWED).
#[test]
fn keepout_forbid_selects_the_kicad_flags() {
    let b = Board::fixture("power_route");
    let r = pcbr_board(
        &b,
        "zone",
        &["--keepout", "--layer", "F.Cu", "--area", "108,90,112,120", "--forbid", "vias", "--json"],
    );
    assert!(r.ok(), "{}", r.out());
    assert_eq!(strs(&r.json()["forbids"]), vec!["vias".to_string()]);
    let t = b.text();
    assert!(
        t.contains("(tracks allowed)") && t.contains("(vias not_allowed)")
            && t.contains("(copperpour allowed)") && t.contains("(footprints allowed)"),
        "only the named class may be forbidden:\n{t}"
    );

    // A track may cross it (only vias are forbidden), but a via may not.
    let r = pcbr_board(&b, "route", &["--from", "P1.1", "--to", "P2.1"]);
    assert!(r.contains("CONNECTED"), "a vias-only keepout must not block a track: {}", r.out());

    let r = pcbr_board(&b, "via", &["--at", "110,110", "--net", "SIG", "--json"]);
    assert!(!r.ok(), "a via inside a vias-keepout must be refused: {}", r.out());
    let v = r.json();
    assert_eq!(v["status"], "refused_rules");
    assert!(
        v["violations"].as_array().unwrap().iter().any(|x| x["type"] == "items_not_allowed"),
        "the refusal must be the KEEPOUT, not some other rule: {v}"
    );

    // An unknown class is refused rather than silently ignored.
    let b2 = Board::fixture("power_route");
    let r = pcbr_board(
        &b2,
        "zone",
        &["--keepout", "--layer", "F.Cu", "--area", "108,90,112,120", "--forbid", "nonsense"],
    );
    assert!(!r.ok(), "an unknown --forbid class must be an error: {}", r.out());
    assert!(r.contains("copperpour"), "the error must list the valid classes: {}", r.out());
}

/// `zone --keepout` must not quietly behave like a pour: a rule area carries no
/// net, and asking for one is a refusal that says what to do instead. The
/// mirror case — `zone` with no `--net` at all — must point AT `--keepout`,
/// because "`--net` is mandatory" is precisely what told the field agent that
/// keepouts could not be made.
#[test]
fn keepout_and_pour_do_not_silently_substitute_for_each_other() {
    let b = Board::fixture("power_route");
    let r = pcbr_board(
        &b,
        "zone",
        &["--keepout", "--net", "PWR", "--layer", "F.Cu", "--area", "108,90,112,120"],
    );
    assert!(!r.ok(), "--keepout with --net must be refused: {}", r.out());
    assert!(r.contains("NO net"), "the refusal must say a rule area has no net: {}", r.out());

    let r = pcbr_board(&b, "zone", &["--layer", "F.Cu", "--full-board"]);
    assert!(!r.ok(), "a pour without --net must be refused: {}", r.out());
    assert!(
        r.contains("--keepout"),
        "the missing-net refusal must point at `--keepout` (the command an agent was looking for): {}",
        r.out()
    );
}

/// A footprint-owned keepout is listed by `zones` but cannot be edited through
/// `zone --index`; the refusal must say why rather than quoting a range.
#[test]
fn zone_index_refuses_a_footprint_owned_zone_by_name() {
    let b = esp32_board();
    let v = pcbr_board(&b, "zones", &["--json"]).json();
    let idx = v["zones"].as_array().unwrap().iter()
        .find(|z| z["rule_area"] == Value::Bool(true))
        .and_then(|z| z["index"].as_u64())
        .expect("a keepout row with an index");

    // With no board zone of its own, "the board has no zones to edit" would
    // flatly contradict the row `zones` just printed.
    let r = pcbr_board(&b, "zone", &["--index", &idx.to_string(), "--remove"]);
    assert!(!r.ok(), "removing a footprint-owned zone must be refused: {}", r.out());
    assert!(
        r.contains("owned by footprints"),
        "the refusal must explain that the listed zone belongs to a footprint: {}",
        r.out()
    );

    // With a board zone present the index is in range for `zones` but still not
    // a board slot: the refusal must name the owner.
    let z = pcbr_board(&b, "zone", &["--net", "X", "--layer", "F.Cu", "--area", "5,50,15,60"]);
    assert!(z.ok(), "{}", z.out());
    let v = pcbr_board(&b, "zones", &["--json"]).json();
    let idx = v["zones"].as_array().unwrap().iter()
        .find(|z| z["rule_area"] == Value::Bool(true))
        .and_then(|z| z["index"].as_u64())
        .expect("a keepout row with an index");
    let r = pcbr_board(&b, "zone", &["--index", &idx.to_string(), "--remove"]);
    assert!(!r.ok(), "removing a footprint-owned zone must be refused: {}", r.out());
    assert!(
        r.contains("FOOTPRINT U1"),
        "the refusal must name the owning footprint: {}",
        r.out()
    );
}

// ===========================================================================
// R4-06 — cross-references to `locate --region --grid`
// ===========================================================================

/// The two commands whose failure is the moment `locate --grid` helps must
/// point at it. Praised by 4 of 6 field agents; pointed at by nothing.
#[test]
fn route_and_via_help_point_at_locate_grid() {
    let b = Board::fixture("power_route");

    // [R3-20] `<cmd> --help` prints only that command's section, so each block
    // comes from its own command rather than from one global dump.
    let via_help = pcbr(&b, &["via", "--help"]).stdout;
    let route_help = pcbr(&b, &["route", "--help"]).stdout;

    // The `via` block: "where does a via fit?" is the whole question `via --at`
    // asks the caller to have already answered.
    let via = section(&via_help, "pcbr via      --board B --at X,Y --net");
    assert!(
        via.contains("locate") && via.contains("--grid"),
        "`via`'s help must cross-reference `locate --region … --grid`:\n{via}"
    );

    // The `route` block's BLOCKERS paragraph, which describes no_copper/no_path.
    let route = section(&route_help, "pcbr route    --board B");
    assert!(
        route.contains("locate") && route.contains("--grid"),
        "`route`'s help must cross-reference `locate --region … --grid` where it \
         describes no_copper / no_path:\n{route}"
    );
    let idx = route.find("no_copper").expect("route help mentions no_copper");
    assert!(
        route[idx..].contains("--grid"),
        "the cross-reference must come with the no_copper/no_path blockers text:\n{route}"
    );
}

/// The `--help` text from the first `pcbr <cmd>` synopsis line matching
/// `start` up to the next synopsis line (a line starting with "  pcbr ").
fn section<'a>(help: &'a str, start: &str) -> &'a str {
    let s = help.find(start).unwrap_or_else(|| panic!("help has no {start:?} block"));
    let rest = &help[s..];
    let mut end = rest.len();
    for (i, _) in rest.match_indices("\n  pcbr ") {
        if i > 0 {
            end = i;
            break;
        }
    }
    &rest[..end]
}

// ===========================================================================
// Tier 4 — a stored zone index goes stale; `--grid --json` is a bare list
// ===========================================================================

/// Two `zone --full-board` adds both reported `index: 0` (each correctly, at
/// the time), and `zones` then listed them as 0 and 1 — because the writer
/// re-sorts board zones by layer set, so the first add's index MOVED. Both
/// `--remove` and `--set-priority` take an index, so a stored one edits the
/// wrong zone. The add must now say which indices it moved.
#[test]
fn zone_add_reports_the_indices_it_renumbered() {
    let b = Board::fixture("power_route");
    // B.Cu first: it sorts AFTER F.Cu, so the second add displaces it.
    let first = pcbr_board(&b, "zone", &["--net", "PWR", "--layer", "B.Cu", "--full-board", "--json"]);
    assert!(first.ok(), "{}", first.out());
    let first_index = first.json()["index"].as_u64().expect("index");

    let second = pcbr_board(&b, "zone", &["--net", "SIG", "--layer", "F.Cu", "--full-board", "--json"]);
    assert!(second.ok(), "{}", second.out());
    let v = second.json();

    let shifts = v["index_shifts"].as_array().unwrap_or_else(|| {
        panic!("zone add must report index_shifts; got {}", serde_json::to_string_pretty(&v).unwrap())
    });
    assert_eq!(shifts.len(), 1, "the earlier B.Cu zone was renumbered: {shifts:?}");
    assert_eq!(shifts[0]["was_index"].as_u64(), Some(first_index));
    let now = shifts[0]["now_index"].as_u64().expect("now_index");
    assert_ne!(now, first_index, "a shift row must record an actual move");
    assert!(
        second.stderr.contains("renumbered"),
        "the move must also be a stderr NOTE (an agent may not read --json): {}",
        second.stderr
    );

    // …and the new numbering is what `zones` prints.
    let z = pcbr_board(&b, "zones", &["--json"]).json();
    let rows = z["zones"].as_array().unwrap();
    let b_row = rows.iter().find(|r| strs(&r["layers"]) == vec!["B.Cu".to_string()]).expect("B.Cu zone");
    assert_eq!(
        b_row["index"].as_u64(),
        Some(now),
        "`zones` must agree with the index_shifts row: {rows:?}"
    );
}

/// `locate --grid --json` handed back `grid` as a bare list of strings, so a
/// cell could only be turned back into millimetres by re-deriving it from
/// `pitch_mm` — while the TEXT form labels every row with its y. One field
/// agent's first parse threw `AttributeError: 'list' object has no attribute
/// 'get'`. The JSON must be at least as rich as the text.
#[test]
fn locate_grid_json_labels_its_rows_and_columns() {
    let b = Board::fixture("power_route");
    let args = ["--region", "95,95,101,101", "--grid", "1.0", "--net", "PWR"];
    let mut json_args = args.to_vec();
    json_args.push("--json");
    let v = pcbr_board(&b, "locate", &json_args).json();

    let rows = v["grid_rows"].as_array().unwrap_or_else(|| {
        panic!("locate --grid --json must label its rows; got {}", serde_json::to_string_pretty(&v).unwrap())
    });
    assert_eq!(rows.len(), v["rows"].as_u64().unwrap() as usize);
    let cols = v["cols"].as_u64().unwrap() as usize;
    for (r, row) in rows.iter().enumerate() {
        assert_eq!(row["row"].as_u64(), Some(r as u64));
        assert!(row["y_mm"].as_f64().is_some(), "every row needs its y in mm: {row}");
        assert_eq!(row["cells"].as_str().map(str::len), Some(cols), "{row}");
    }
    let cx = v["col_x_mm"].as_array().expect("col_x_mm");
    assert_eq!(cx.len(), cols);
    assert!(cx.iter().all(|x| x.as_f64().is_some()));

    // The labels must be the SAME numbers the text form prints.
    let t = pcbr_board(&b, "locate", &args);
    for row in rows {
        let y = row["y_mm"].as_f64().unwrap();
        let cells = row["cells"].as_str().unwrap();
        let want = format!("{y:>7.3} |{cells}|");
        assert!(
            t.stdout.contains(&want),
            "JSON row {want:?} must match the text form:\n{}",
            t.stdout
        );
    }
}

// ===========================================================================
// helpers
// ===========================================================================

/// Every `(segment (start x y) (end x y) …)` in the board text with an endpoint
/// inside `rect` (mm). Enough for "did the router put copper in there?".
fn segments_touching(text: &str, rect: (f64, f64, f64, f64)) -> Vec<(f64, f64)> {
    let mut hits = Vec::new();
    let inside = |x: f64, y: f64| x >= rect.0 && x <= rect.2 && y >= rect.1 && y <= rect.3;
    for line in text.lines() {
        let l = line.trim();
        if !l.starts_with("(segment") && !l.starts_with("(arc") && !l.starts_with("(via") {
            continue;
        }
        for tok in ["(start ", "(end ", "(mid ", "(at "] {
            let mut from = 0;
            while let Some(i) = l[from..].find(tok) {
                let s = from + i + tok.len();
                let rest = &l[s..];
                let nums: Vec<f64> = rest
                    .split([')', ' '])
                    .take(2)
                    .filter_map(|t| t.parse::<f64>().ok())
                    .collect();
                if nums.len() == 2 && inside(nums[0], nums[1]) {
                    hits.push((nums[0], nums[1]));
                }
                from = s;
            }
        }
    }
    hits
}
