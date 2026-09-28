//! `Builder::save()` must emit an `fp-lib-table`, not just a `sym-lib-table`.
//!
//! Round 5 gave `save()` a project `sym-lib-table` and took the two live
//! designs from 68 and ~250 `lib_symbol_issues` warnings to **zero**. Round 7
//! adds the matching ERC rule on the footprint side —
//! `footprint_link_issues` (`ERC_TESTER::TestFootprintLinkIssues`,
//! `eeschema/erc/erc.cpp:1986`, default severity **warning**) — which resolves
//! every symbol's `Footprint` field through the footprint-library tables. With
//! no `fp-lib-table` it fires **once per part**: the same noise shape, back
//! again.
//!
//! So these tests assert against the rule itself, not against file shape: a
//! design whose footprint libraries `save()` can resolve must come back with
//! **zero** `footprint_link_issues`.

use std::path::{Path, PathBuf};

use kicad_erc::footprint_link_issues::test_footprint_link_issues;
use kicad_erc::{ErcSettings, Violation};
use kicad_sch::ElectricalPinType as Et;
use kicad_sch_conn::{ConnectionGraph, Schematic};
use trailcam_gen::builder::*;

const STOCK_FP: &str = "/usr/share/kicad/footprints/Resistor_SMD.pretty";
const STOCK_FP_NAME: &str = "R_0603_1608Metric";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("trailcam_gen_fplib_{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn define_2pin(b: &mut Builder) {
    b.define(
        "P2",
        "P2",
        "R",
        &[
            Pin::new("1", "A", -2.54, 0.0, Side::Left, Et::Passive),
            Pin::new("2", "B", 2.54, 0.0, Side::Right, Et::Passive),
        ],
        vec![rect(-1.27, -1.27, 1.27, 1.27)],
    );
}

/// Three parts, all carrying the same `Footprint` field.
fn design(footprint: &str) -> Builder {
    let mut b = Builder::new("fp");
    define_2pin(&mut b);
    for i in 0..3 {
        let s = b.place("P2", &format!("R{}", i + 1), "1k", footprint, 50.0, 50.0 + 12.7 * i as f64);
        b.glabel(s.pin("1"), &format!("N{i}"));
        b.glabel(s.pin("2"), &format!("M{i}"));
    }
    b
}

fn erc(root: &Path) -> Vec<Violation> {
    let sch = Schematic::load(root).expect("schematic loads");
    let graph = ConnectionGraph::calculate(&sch);
    test_footprint_link_issues(&graph, &ErcSettings::default(), "9.0")
}

/// **The regression this closes.** With no `fp-lib-table` row for the nickname,
/// the rule reports once per placed part.
///
/// (This is the "fails before" half of the pair: it is what a generated design
/// looked like the moment `footprint_link_issues` landed. The test deliberately
/// uses a nickname no global table can possibly hold.)
#[test]
fn an_unresolvable_footprint_library_is_reported_once_per_part_and_warned_about() {
    let dir = scratch("unresolved");
    let b = design("TrailcamNoSuchLib:R_0603");
    let unresolved = b.footprint_libs_unresolved(&dir);
    assert_eq!(
        unresolved,
        vec![("TrailcamNoSuchLib".to_string(), 3)],
        "save() must be able to TELL the author, before it writes anything"
    );

    let root = b.save(&dir, "fp").expect("save");
    // No speculative row: one pointing nowhere would only change which message
    // ERC prints, and would shadow a working GLOBAL table row.
    let table = std::fs::read_to_string(dir.join("fp-lib-table")).expect("fp-lib-table");
    assert!(table.starts_with("(fp_lib_table"), "{table}");
    assert!(!table.contains("TrailcamNoSuchLib"), "{table}");

    let v = erc(&root);
    assert_eq!(v.len(), 3, "one per part: {:?}", v.iter().map(|x| &x.message).collect::<Vec<_>>());
    assert!(
        v[0].message.contains("does not include the footprint library 'TrailcamNoSuchLib'"),
        "{}",
        v[0].message
    );
}

/// **The fix, asserted against the rule.** Register the footprint library and
/// `save()` writes a row that resolves — so ERC reports **nothing**.
#[test]
fn a_registered_footprint_library_gives_zero_footprint_link_issues() {
    if !Path::new(STOCK_FP).exists() {
        eprintln!("{STOCK_FP} not available; skipping");
        return;
    }
    let dir = scratch("registered");
    let mut b = design(&format!("Resistor_SMD:{STOCK_FP_NAME}"));
    b.load_fp_lib("Resistor_SMD", STOCK_FP);
    assert!(b.footprint_libs_unresolved(&dir).is_empty());

    let root = b.save(&dir, "fp").expect("save");
    let table = std::fs::read_to_string(dir.join("fp-lib-table")).expect("fp-lib-table");
    assert!(
        table.contains("(name \"Resistor_SMD\")") && table.contains("(type \"KiCad\")"),
        "{table}"
    );
    // Outside the project, so the row keeps the absolute path (what
    // `sym-lib-table` already does for a `load_lib`ed symbol library).
    assert!(table.contains(STOCK_FP), "{table}");

    let v = erc(&root);
    assert!(
        v.is_empty(),
        "the emission and the check must agree: {:?}",
        v.iter().map(|x| &x.message).collect::<Vec<_>>()
    );
}

/// A footprint library that lives **inside** the project gets the
/// `${KIPRJMOD}/<nick>.pretty` URI — the form KiCad itself writes, and the one
/// `footprint_link_issues` expands against the schematic's own directory. That
/// only resolves because round 5 added `${KIPRJMOD}` expansion.
#[test]
fn a_project_local_footprint_library_gets_a_kiprjmod_uri() {
    let dir = scratch("kiprjmod");
    // A one-footprint project library next to where the schematic will go.
    let pretty = dir.join("trailcam.pretty");
    std::fs::create_dir_all(&pretty).expect("mkdir");
    std::fs::write(
        pretty.join("TC_R0603.kicad_mod"),
        "(footprint \"TC_R0603\" (version 20240108) (generator \"trailcam-gen\")\n)\n",
    )
    .expect("write footprint");

    // Not registered at all: save() finds `<project>/<nick>.pretty` by itself.
    let b = design("trailcam:TC_R0603");
    assert!(b.footprint_libs_unresolved(&dir).is_empty());
    let root = b.save(&dir, "fp").expect("save");

    let table = std::fs::read_to_string(dir.join("fp-lib-table")).expect("fp-lib-table");
    assert!(
        table.contains("(uri \"${KIPRJMOD}/trailcam.pretty\")"),
        "the project-local form is what KiCad writes: {table}"
    );
    assert!(erc(&root).is_empty(), "{:?}", erc(&root));
}

/// A `Footprint` field with no `Library:` prefix — which is what `set_jlc`
/// writes on purpose, because `pcbr` resolves a bare basename by scanning.
/// ERC cannot resolve it (`LIB_ID::Parse` leaves the nickname empty), so
/// `save()` names it rather than pretending otherwise.
#[test]
fn a_bare_footprint_basename_is_surfaced_not_papered_over() {
    let dir = scratch("bare");
    let b = design("R_0603_1608Metric");
    assert_eq!(
        b.footprint_libs_unresolved(&dir),
        vec![(String::new(), 3)],
        "the empty nickname is the signal"
    );
    let root = b.save(&dir, "fp").expect("save");
    let v = erc(&root);
    assert_eq!(v.len(), 3);
    assert!(v[0].message.contains("footprint library ''"), "{}", v[0].message);
}

/// An empty `Footprint` field is skipped by the rule, so a design that has not
/// been through footprint assignment yet stays quiet — and the table is still
/// written, so the file set is complete.
#[test]
fn parts_without_a_footprint_are_silent() {
    let dir = scratch("empty");
    let b = design("");
    assert!(b.footprint_libs_used().is_empty());
    let root = b.save(&dir, "fp").expect("save");
    assert!(dir.join("fp-lib-table").exists(), "the file set is still complete");
    assert!(erc(&root).is_empty());
}
