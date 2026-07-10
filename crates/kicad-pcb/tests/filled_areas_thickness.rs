//! The zone writer must emit `(filled_areas_thickness no)` for non-rule-area
//! copper zones EXACTLY when it targets a pre-V10 board version — mirroring
//! KiCad's own writer.
//!
//! KiCad's parser (`pcb_io_kicad_sexpr_parser/zone.rs`, mirroring
//! `pcb_io_kicad_sexpr_parser.cpp`) treats a non-rule zone's filled polygons as
//! a legacy `min_thickness`-wide stroke — re-inflating the pour by
//! `min_thickness / 2`, silently eating half the copper-to-copper clearance —
//! for any file whose version predates `FILLED_AREAS_THICKNESS_DROPPED_VERSION`
//! (20250210) UNLESS the zone carries `(filled_areas_thickness no)`. KiCad wrote
//! that token for every non-rule zone through V9 and dropped it in V10 once the
//! non-stroked default was keyed off the file version.
//!
//! Our native stamp is a V10-dev version (20260603), so the default save omits
//! the token (correct: V10 readers default to non-stroked). A downgraded save
//! for KiCad <= 9 must restore it, or a 0.20 mm pour is read at 0.10 mm. See
//! `pcb_io_kicad_sexpr::{format_zone, format_board_to_string_as_version}`.

use kicad_math::Vector2I;
use kicad_pcb::board::{Board, FILLED_AREAS_THICKNESS_DROPPED_VERSION, SEXPR_BOARD_FILE_VERSION};
use kicad_pcb::zone::Zone;
use kicad_pcb::{
    parse_board_bytes, save_board_to_string, save_board_to_string_as_version, Lset, PcbLayerId,
};

const TOKEN: &str = "(filled_areas_thickness no)";
const MM: i32 = 1_000_000; // internal units per mm
const KICAD9: i32 = 20241229; // a pre-V10 version

/// A filled F.Cu pour with a real 10x10 mm square outline (a zone with no
/// corners is dropped by the parser, so the outline matters for round-trips).
fn filled_copper_pour() -> Zone {
    let mut z = Zone {
        layer_set: Lset::from_layers(&[PcbLayerId::FCu]),
        is_filled: true,
        ..Zone::default()
    };
    z.poly.new_outline();
    for (x, y) in [(0, 0), (10, 0), (10, 10), (0, 10)] {
        z.poly.append(Vector2I::new(x * MM, y * MM));
    }
    z
}

fn f_cu_rule_area() -> Zone {
    let mut z = Zone {
        layer_set: Lset::from_layers(&[PcbLayerId::FCu]),
        is_rule_area: true,
        ..Zone::default()
    };
    z.poly.new_outline();
    for (x, y) in [(20, 0), (30, 0), (30, 10), (20, 10)] {
        z.poly.append(Vector2I::new(x * MM, y * MM));
    }
    z
}

fn board_with(zones: Vec<Zone>) -> Board {
    Board { zones, ..Board::default() }
}

/// The native V10 save omits the token (matching KiCad V10, where non-stroked
/// is the version default). This is what keeps the corpus byte-parity green.
#[test]
fn native_v10_save_omits_marker() {
    let out = save_board_to_string(&board_with(vec![filled_copper_pour()]));
    assert!(
        !out.contains(TOKEN),
        "native (V10) save must NOT write `{TOKEN}`; got:\n{out}"
    );
    assert!(
        out.contains(&format!("(version {SEXPR_BOARD_FILE_VERSION})")),
        "native save stamps the V10 version"
    );
}

/// A downgraded (pre-V10) save writes the token, in KiCad's field order:
/// after `(min_thickness ...)` and before the `(fill` block. The version header
/// is lowered too.
#[test]
fn downgraded_save_emits_marker_before_fill() {
    let out = save_board_to_string_as_version(&board_with(vec![filled_copper_pour()]), KICAD9);

    assert!(
        out.contains(&format!("(version {KICAD9})")),
        "downgraded save stamps the requested version; got:\n{out}"
    );
    assert_eq!(
        out.matches(TOKEN).count(),
        1,
        "exactly one `{TOKEN}` expected; got:\n{out}"
    );
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    let mt = lines
        .iter()
        .position(|l| l.starts_with("(min_thickness"))
        .expect("min_thickness line present");
    assert_eq!(
        lines[mt + 1], TOKEN,
        "`{TOKEN}` must directly follow `(min_thickness ...)`; got:\n{out}"
    );
    assert!(
        lines[mt + 2].starts_with("(fill"),
        "the `(fill` block must follow the marker; got:\n{out}"
    );
}

/// The gate is the version boundary: the last pre-drop version writes it; the
/// drop version itself does not.
#[test]
fn marker_is_gated_exactly_at_the_drop_version() {
    let just_before =
        save_board_to_string_as_version(&board_with(vec![filled_copper_pour()]), FILLED_AREAS_THICKNESS_DROPPED_VERSION - 1);
    let at_drop = save_board_to_string_as_version(
        &board_with(vec![filled_copper_pour()]),
        FILLED_AREAS_THICKNESS_DROPPED_VERSION,
    );
    assert!(just_before.contains(TOKEN), "version < drop must write the token");
    assert!(!at_drop.contains(TOKEN), "version == drop must not write the token");
}

/// A rule area (keepout) has no fill, so it never carries the marker — even on
/// a downgraded save.
#[test]
fn rule_area_never_emits_marker() {
    let out = save_board_to_string_as_version(&board_with(vec![f_cu_rule_area()]), KICAD9);
    assert!(
        !out.contains(TOKEN),
        "rule areas have no fill, so no `{TOKEN}`; got:\n{out}"
    );
}

/// With both, a downgraded save writes exactly one marker (pour yes, keepout no).
#[test]
fn downgraded_pour_plus_keepout_writes_exactly_one_marker() {
    let out = save_board_to_string_as_version(
        &board_with(vec![filled_copper_pour(), f_cu_rule_area()]),
        KICAD9,
    );
    assert_eq!(out.matches(TOKEN).count(), 1, "got:\n{out}");
}

/// Round-trip the exact bug fix: a board re-saved for KiCad 9 carries the
/// marker, the copper pour survives parsing, and a second pre-V10 save is
/// idempotent — so a downstream KiCad <= 9 reader sees the true clearance and
/// never re-inflates the pour.
#[test]
fn downgraded_save_round_trips_with_marker() {
    let v9 = save_board_to_string_as_version(&board_with(vec![filled_copper_pour()]), KICAD9);
    assert_eq!(v9.matches(TOKEN).count(), 1);

    let board = parse_board_bytes(v9.as_bytes(), "k9.kicad_pcb").expect("parse downgraded board");
    assert_eq!(board.zones.len(), 1, "the copper pour must survive the round-trip");

    let v9_again = save_board_to_string_as_version(&board, KICAD9);
    assert_eq!(
        v9_again.matches(TOKEN).count(),
        1,
        "a second pre-V10 save must keep `{TOKEN}`; got:\n{v9_again}"
    );
}
