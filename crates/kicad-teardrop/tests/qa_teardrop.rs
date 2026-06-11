//! Ports of the upstream teardrop QA tests from
//! `qa/tests/pcbnew/test_zone_filler.cpp` (the C++ generates teardrops at
//! runtime and asserts properties, not stored outlines):
//!
//! - `RegressionTeardropFill` (`teardrop_issue_JPC2` -> 5 teardrop zones)
//! - `RegressionRoundRectTeardropGeometry` (issue 19405: no excessive concave
//!   vertices on a roundrect-corner teardrop)
//!
//! and `qa/tests/pcbnew/test_teardrop_uuid.cpp` (deterministic UUID combine).

use kicad_core::kiid::Kiid;
use kicad_pcb::board::Board;
use kicad_pcb::pcb_io_kicad_sexpr_parser::{ParsedItem, PcbIoKicadSexprParser};
use kicad_teardrop::TeardropManager;

fn load(name: &str) -> Board {
    let path = format!("/root/workspace/kicad/qa/data/pcbnew/{name}.kicad_pcb");
    let data = std::fs::read(&path).unwrap();
    let mut parser = PcbIoKicadSexprParser::new(&data, path);
    match parser.parse().unwrap() {
        ParsedItem::Board(b) => *b,
        _ => panic!("not a board"),
    }
}

/// `RegressionTeardropFill` (`test_zone_filler.cpp:382`): the board
/// `teardrop_issue_JPC2` must produce exactly 5 teardrop zones.
#[test]
fn jpc2_teardrop_count() {
    let board = load("teardrop_issue_JPC2");
    let mut mgr = TeardropManager::new(&board);
    let tds = mgr.generate_all();
    assert_eq!(
        tds.len(),
        5,
        "expected 5 teardrop zones for teardrop_issue_JPC2, found {}",
        tds.len()
    );
}

/// `RegressionRoundRectTeardropGeometry` (`test_zone_filler.cpp:973`, issue
/// 19405): teardrops are generated and none has excessive concave vertices
/// (which would indicate the curve intersecting the rounded-rect corner).
#[test]
fn roundrect_teardrop_no_excessive_concave() {
    let board = load("issue19405_roundrect_teardrop");
    let mut mgr = TeardropManager::new(&board);
    let tds = mgr.generate_all();

    assert!(!tds.is_empty(), "expected at least one teardrop zone");

    for td in &tds {
        let chain = &td.outline;
        let n = chain.len() as i32;
        let mut concave = 0;
        for i in 0..n {
            let prev = if i == 0 { n - 1 } else { i - 1 };
            let next = (i + 1) % n;
            let v1 = chain[i as usize] - chain[prev as usize];
            let v2 = chain[next as usize] - chain[i as usize];
            let cross = (v1.x as i64) * (v2.y as i64) - (v1.y as i64) * (v2.x as i64);
            if cross < -1000 {
                concave += 1;
            }
        }
        assert!(
            concave <= 5,
            "teardrop has {concave} concave vertices (issue 19405: curve intersecting corner)"
        );
    }
}

/// Deterministic teardrop UUID generation
/// (`test_teardrop_uuid.cpp::CombineTrackAndPadUuids` /
/// `StableAcrossRegenerations`).
#[test]
fn deterministic_teardrop_uuid() {
    let track = Kiid::from_string("12345678-1234-1234-1234-123456789012");
    let pad = Kiid::from_string("abcdef01-abcd-abcd-abcd-abcdef012345");

    let td1 = Kiid::combine(&track, &pad);
    let td2 = Kiid::combine(&track, &pad);
    assert_eq!(td1.as_string(), td2.as_string());
    assert_ne!(td1, track);
    assert_ne!(td1, pad);

    // Mask UUID = combine then increment, deterministic and different.
    let mut mask = Kiid::combine(&track, &pad);
    mask.increment();
    assert_ne!(mask, td1);
    let mut mask2 = Kiid::combine(&track, &pad);
    mask2.increment();
    assert_eq!(mask.as_string(), mask2.as_string());
}

/// Teardrop generation is idempotent and deterministic: regenerating from the
/// same board yields identical outlines, UUIDs, layers and priorities.
#[test]
fn regeneration_is_deterministic() {
    let board = load("teardrop_issue_JPC2");

    let a = TeardropManager::new(&board).generate_all();
    let b = TeardropManager::new(&board).generate_all();

    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(b.iter()) {
        assert_eq!(x.uuid, y.uuid);
        assert_eq!(x.layer, y.layer);
        assert_eq!(x.net_code, y.net_code);
        assert_eq!(x.priority, y.priority);
        assert_eq!(x.outline, y.outline);
    }
}

/// Generated teardrops carry the expected zone metadata
/// (`createTeardrop`): `td_*` name template, 0.0254 mm min thickness,
/// priority >= 30000.
#[test]
fn teardrop_zone_metadata() {
    let board = load("teardrop_issue_JPC2");
    let tds = TeardropManager::new(&board).generate_all();
    assert!(!tds.is_empty());
    for td in &tds {
        assert!(
            td.name == "$teardrop_padvia$" || td.name == "$teardrop_trackend$",
            "unexpected teardrop name {}",
            td.name
        );
        assert_eq!(td.min_thickness, 25400); // 0.0254 mm in IU (nm)
        assert!(td.priority >= 30000);
        assert!(td.outline.len() >= 3, "outline must be a polygon");
    }
}
