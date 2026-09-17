//! Regression tests — G3 "fab plumbing and via integrity" (notes.md E1, E2, E3,
//! E4, E6).
//!
//! Like §13/§14 these assert FIXED behaviour, so they run by default (not
//! `#[ignore]`d). Each one fails on the pre-fix `pcbr`.
//!
//! Fixtures:
//! - `via_shove.kicad_pcb` + `.kicad_pro` — the PD-trigger board (a pcbr history
//!   snapshot) with net DP ripped and its vias at their Sig-class 0.5/0.24. Its
//!   CC1/DM vias sit beside the DP corridor, so re-routing DP shoves one.
//! - `pdtrigger.kicad_pcb` + `.kicad_pro` — the delivered PD-trigger board
//!   (`boards/pdtrigger/`): fully routed with 0.18 mm Sig tracks and 0.24 mm
//!   via drills, which are legal at JLCPCB but not at the built-in board
//!   minimums (0.2 / 0.3); its project carries no `rules` block; JP1 is a
//!   through-hole header.
//! - `power_route.kicad_pcb` — the synthetic 4-pad board.

mod common;
use common::*;

use serde_json::Value;

/// Every `(via …)` block of the board text as `(size, drill)` in mm.
fn via_dims(text: &str) -> Vec<(f64, f64)> {
    let num = |block: &str, key: &str| -> f64 {
        let at = block.find(&format!("({key} ")).unwrap_or_else(|| panic!("via without {key}: {block}"));
        let rest = &block[at + key.len() + 2..];
        rest[..rest.find(')').unwrap()].trim().parse().unwrap()
    };
    text.split("(via")
        .skip(1)
        .map(|b| {
            let block = &b[..b.find("(uuid").unwrap_or(b.len())];
            (num(block, "size"), num(block, "drill"))
        })
        .collect()
}

/// Insert a raw s-expression item before the board's closing paren.
fn inject(b: &Board, item: &str) {
    let text = b.text();
    let end = text.trim_end().rfind(')').expect("board close paren");
    let out = format!("{}  {item}\n)\n", &text[..end]);
    std::fs::write(&b.path, out).expect("write board");
}

/// A `(size 0)` via on net SIG — what the pre-fix router wrote for a shoved via.
const ZERO_VIA: &str = r#"(via (at 110 105) (size 0) (drill 0.3) (layers "F.Cu" "B.Cu") (net 2) (uuid "55555555-0000-0000-0000-000000000001"))"#;

fn error_types(v: &Value) -> Vec<String> {
    v["violations"]
        .as_array()
        .expect("violations")
        .iter()
        .filter(|x| x["severity"] == "Error")
        .map(|x| x["type"].as_str().unwrap_or("").to_string())
        .collect()
}

fn count(types: &[String], t: &str) -> usize {
    types.iter().filter(|x| x.as_str() == t).count()
}

// ---------------------------------------------------------------------------
// E1 — a shoved via must keep its size
// ---------------------------------------------------------------------------

/// E1 root cause: `commit_routing` materialized every via absent from the
/// pre-route baseline as a bare `PcbVia::default()` (size 0, undefined drill),
/// and only cross-layer routes re-stamped them. PNS shove relocates a via by
/// cloning it, so a SAME-layer route that shoves a via wrote it back as
/// `(size 0) (drill <netclass>)`. Here DP (J1.B6→J1.A6, F.Cu) steered past
/// `9.8,17.9` shoves a DM via: every via must keep a real ring, and the DM vias
/// must keep their Sig-class 0.5/0.24.
#[test]
fn same_layer_route_that_shoves_a_via_keeps_its_size() {
    let b = Board::fixture("via_shove");
    let before = via_dims(&b.text());
    assert!(before.iter().all(|&(s, d)| s == 0.5 && d == 0.24), "fixture vias: {before:?}");

    let r = pcbr_board(&b, "route", &["--from", "J1.B6", "--to", "J1.A6", "--waypoints", "9.8,17.9", "--json"]);
    assert!(r.ok(), "route failed: {}", r.out());
    let v = r.json();
    assert!(v["shoved"].as_i64().unwrap_or(0) > 0, "the route must shove (else the test is vacuous): {v}");

    let after = via_dims(&b.text());
    assert_eq!(after.len(), 4, "via count changed: {after:?}");
    assert!(
        after.iter().all(|&(s, d)| s == 0.5 && d == 0.24),
        "a shoved via lost its geometry (pre-fix: `(size 0) (drill 0.3)`): {after:?}"
    );
}

/// E1 defence in depth: NO pcbr write may persist a via with no annular ring.
/// A board already holding a `(size 0)` via is refused (non-zero exit, file
/// untouched, the via named) — while the repair path `edit-vias --to-netclass
/// --undersized` still writes, because its result is clean.
#[test]
fn board_write_refuses_a_via_with_no_annular_ring() {
    let b = Board::fixture("power_route");
    inject(&b, ZERO_VIA);
    let before = b.text();

    let r = pcbr_board(&b, "via", &["--at", "115,115", "--net", "SIG", "--json"]);
    assert!(!r.ok(), "a write carrying a size-0 via must be refused, got exit 0: {}", r.out());
    assert!(r.contains("no annular ring") && r.contains("(110.000, 105.000)"), "refusal must name the via: {}", r.out());
    assert_eq!(b.text(), before, "a refused write must leave the board untouched");

    let fix = pcbr_board(&b, "edit-vias", &["--to-netclass", "--undersized", "--json"]);
    assert!(fix.ok(), "the repair path must still write: {}", fix.out());
    assert!(
        via_dims(&b.text()).iter().all(|&(s, d)| s > d),
        "edit-vias left a degenerate via: {:?}",
        via_dims(&b.text())
    );
}

// ---------------------------------------------------------------------------
// E2 — a degenerate via masks violations; surface it where counts are read
// ---------------------------------------------------------------------------

/// E2: a zero-size via collides with nothing, so `conflicts` (always) and
/// `drc --quick` (which skips the via-size check) reported nothing about it.
/// Both must now list it, in JSON and text.
#[test]
fn drc_quick_and_conflicts_surface_degenerate_vias() {
    let b = Board::fixture("power_route");
    inject(&b, ZERO_VIA);

    let q = pcbr_board(&b, "drc", &["--quick", "--json"]).json();
    let dv = q["degenerate_vias"].as_array().unwrap_or_else(|| panic!("drc --quick --json has no degenerate_vias: {q}"));
    assert_eq!(dv.len(), 1, "{q}");
    assert_eq!(dv[0]["diameter_mm"], 0.0);

    let c = pcbr_board(&b, "conflicts", &["--json"]).json();
    assert_eq!(c["degenerate_vias"].as_array().map(|a| a.len()), Some(1), "conflicts --json: {c}");

    let t = pcbr_board(&b, "drc", &["--quick"]);
    assert!(t.stdout.contains("WARNING: 1 degenerate via"), "drc text: {}", t.stdout);
}

// ---------------------------------------------------------------------------
// E3 — `--fab` replaces the board's minimums: say when it relaxes them
// ---------------------------------------------------------------------------

/// E3: a profile looser than the board's own minimums must say so, per
/// constraint (board value vs profile value), in text and JSON.
#[test]
fn drc_fab_reports_each_constraint_it_relaxes() {
    let b = Board::fixture("power_route");
    let v = pcbr_board(&b, "drc", &["--fab", "jlcpcb", "--json"]).json();
    let relaxed = v["fab_relaxes"].as_array().unwrap_or_else(|| panic!("no fab_relaxes: {v}"));
    let track = relaxed
        .iter()
        .find(|r| r["constraint"] == "min_track_width")
        .unwrap_or_else(|| panic!("min_track_width not reported relaxed: {v}"));
    assert_eq!(track["board_mm"], 0.2);
    assert_eq!(track["profile_mm"], 0.127);

    let t = pcbr_board(&b, "drc", &["--fab", "jlcpcb"]);
    assert!(t.stdout.contains("RELAXES") && t.stdout.contains("min_track_width 0.2 -> 0.127"), "{}", t.stdout);
}

/// E3/E6: `--fab` must gate at the PROFILE even when the project file carries
/// its own `board.design_settings.rules` minimums (prepare_drc overlays them on
/// the board settings, which silently undid the profile). The fixture's 0.18 mm
/// tracks are legal at jlcpcb's 0.127 floor.
#[test]
fn drc_fab_is_not_overridden_by_project_rules() {
    let b = Board::fixture("pdtrigger");
    let pro = b.dir().join("board.kicad_pro");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&pro).unwrap()).unwrap();
    doc["board"] = serde_json::json!({ "design_settings": { "rules": { "min_track_width": 0.2 } } });
    std::fs::write(&pro, serde_json::to_string_pretty(&doc).unwrap()).unwrap();

    let plain = error_types(&pcbr_board(&b, "drc", &["--limit", "1000", "--json"]).json());
    assert!(count(&plain, "track_width") > 0, "precondition: plain drc flags the 0.18 mm tracks: {plain:?}");
    let fab = error_types(&pcbr_board(&b, "drc", &["--fab", "jlcpcb", "--limit", "1000", "--json"]).json());
    assert_eq!(count(&fab, "track_width"), 0, "--fab jlcpcb was overridden by the project's min_track_width: {fab:?}");
}

// ---------------------------------------------------------------------------
// E6 — persist the fab minimums where KiCad keeps them (the .kicad_pro)
// ---------------------------------------------------------------------------

/// E6 (existing board): `rules --fab jlcpcb` writes the profile minimums into
/// the sibling `.kicad_pro` (merging — net classes untouched), after which plain
/// `drc` no longer flags the jlcpcb-legal 0.18 mm tracks / 0.24 mm drills and
/// agrees with `drc --fab jlcpcb`.
#[test]
fn rules_fab_persists_minimums_so_plain_drc_matches_fab() {
    let b = Board::fixture("pdtrigger");
    let pro = b.dir().join("board.kicad_pro");
    let classes_before: Value = serde_json::from_str::<Value>(&std::fs::read_to_string(&pro).unwrap()).unwrap()
        ["net_settings"]
        .clone();

    let before = error_types(&pcbr_board(&b, "drc", &["--limit", "1000", "--json"]).json());
    assert!(count(&before, "track_width") > 0 && count(&before, "drill_out_of_range") > 0, "precondition: {before:?}");

    let r = pcbr_board(&b, "rules", &["--fab", "jlcpcb", "--json"]);
    assert!(r.ok(), "rules --fab failed: {}", r.out());

    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&pro).unwrap()).unwrap();
    let rules = &doc["board"]["design_settings"]["rules"];
    assert_eq!(rules["min_track_width"], 0.127, "{doc}");
    assert_eq!(rules["min_through_hole_diameter"], 0.2, "{doc}");
    assert_eq!(doc["net_settings"], classes_before, "net classes must be preserved");

    let plain = pcbr_board(&b, "drc", &["--limit", "1000", "--json"]).json();
    let fab = pcbr_board(&b, "drc", &["--fab", "jlcpcb", "--limit", "1000", "--json"]).json();
    let pt = error_types(&plain);
    assert_eq!(count(&pt, "track_width"), 0, "{pt:?}");
    assert_eq!(count(&pt, "drill_out_of_range"), 0, "{pt:?}");
    assert_eq!(plain["errors"], fab["errors"], "plain drc and drc --fab jlcpcb must agree");
    assert_eq!(fab["fab_relaxes"].as_array().map(|a| a.len()), Some(0), "{fab}");
}

/// E6 (new board): `init --fab jlcpcb` must write the minimums into the
/// `.kicad_pro` it creates (it used to apply them only in memory).
#[test]
fn init_fab_writes_minimums_into_the_project() {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::copy(fixtures_dir().join("two_0603.net"), tmp.path().join("two_0603.net")).unwrap();
    let b = Board { path: tmp.path().join(BOARD), dir: tmp };
    let fpd = fixtures_dir().join("footprints").to_string_lossy().into_owned();
    let r = pcbr(&b, &["init", "--net", "two_0603.net", "--fp-dir", &fpd, "--outline", "30x20", "--fab", "jlcpcb", "--out", BOARD]);
    assert!(r.ok(), "init failed: {}", r.out());

    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(b.dir().join("board.kicad_pro")).expect("init wrote a .kicad_pro"))
            .unwrap();
    let rules = &doc["board"]["design_settings"]["rules"];
    for (k, mm) in [
        ("min_track_width", 0.127),
        ("min_clearance", 0.127),
        ("min_via_annular_width", 0.13),
        ("min_through_hole_diameter", 0.2),
        ("min_via_diameter", 0.45),
    ] {
        assert_eq!(rules[k], mm, "{k} not persisted: {doc}");
    }
    let default_class = doc["net_settings"]["classes"]
        .as_array()
        .and_then(|a| a.iter().find(|c| c["name"] == "Default"))
        .cloned()
        .unwrap_or_default();
    assert_eq!(default_class["via_diameter"], 0.6, "the Default-class via seed must survive: {doc}");
}

// ---------------------------------------------------------------------------
// E4 — through-hole pad layers limited to the board's copper
// ---------------------------------------------------------------------------

/// E4: a through-hole pad on a 2-layer board is on F.Cu and B.Cu — not the 32
/// copper ids of `LSET::AllCuMask()` — in `locate` and in DRC item text.
#[test]
fn through_hole_pad_layers_are_limited_to_enabled_copper() {
    let b = Board::fixture("pdtrigger");
    let loc = pcbr_board(&b, "locate", &["--ref", "JP1.1", "--json"]).json();
    assert_eq!(loc["layer"], "F.Cu,B.Cu", "{loc}");

    // A GND via on JP1.1 (CFG1) yields DRC items that describe the pad.
    assert!(pcbr_board(&b, "via", &["--at", "20.9,25", "--net", "GND", "--allow-conflicts"]).ok());
    let d = pcbr_board(&b, "drc", &["--limit", "1000", "--json"]);
    let whats: Vec<String> = d.json()["violations"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|v| v["at"].as_array().cloned().unwrap_or_default())
        .filter_map(|a| a["what"].as_str().map(str::to_string))
        .filter(|w| w.contains("of JP1"))
        .collect();
    assert!(!whats.is_empty(), "no DRC item names JP1: {}", d.stdout);
    assert!(whats.iter().all(|w| w == "Pad 1 of JP1 on F.Cu - B.Cu"), "{whats:?}");
}
