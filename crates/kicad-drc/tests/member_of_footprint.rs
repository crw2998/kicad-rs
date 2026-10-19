//! `memberOfFootprint('x')` (`pcbexpr_functions.cpp::memberOfFootprintFunc` +
//! `testFootprintSelector`) through the real rule engine and snapshot
//! geometry provider.
//!
//! Board: footprint U1 holds two pads on different nets with a 0.5 mm gap;
//! footprint U2's pad sits 0.5 mm from U1's second pad. A blanket 1 mm
//! clearance rule covers everything; an exemption keyed on
//! `memberOfFootprint` relaxes pairs inside the selected footprint(s).

use kicad_drc::board_adapter::{prepare_drc, test_footprint_selector, PreparedDrc};
use kicad_drc::drc_item::DrcCode;
use kicad_drc::drc_rule::DrcConstraintType;
use kicad_drc::providers::copper_clearance::CopperClearanceProvider;
use kicad_drc::test_provider::{DrcTestContext, DrcTestProvider};
use kicad_drc::DrcItem;
use kicad_pcb::layer_ids::PcbLayerId;

const BOARD: &str = r#"(kicad_pcb (version 20240108) (generator "test")
  (general (thickness 1.6))
  (paper "A4")
  (layers
    (0 "F.Cu" signal)
    (31 "B.Cu" signal)
    (44 "Edge.Cuts" user)
  )
  (setup (pad_to_mask_clearance 0))
  (net 0 "")
  (net 1 "N1")
  (net 2 "N2")
  (net 3 "N3")
  (gr_rect (start 90 90) (end 120 110) (stroke (width 0.05) (type default)) (fill none) (layer "Edge.Cuts") (uuid "11111111-0000-0000-0000-000000000001"))
  (footprint "lib:TwoPad" (layer "F.Cu") (at 100 100)
    (uuid "00000000-0000-0000-0000-0000000000a1")
    (property "Reference" "U1" (at 0 -2 0) (layer "F.Fab") (uuid "00000000-0000-0000-0000-0000000000b1") (effects (font (size 1 1) (thickness 0.15))))
    (attr smd)
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "N1") (uuid "00000000-0000-0000-0000-0000000000d1"))
    (pad "2" smd rect (at 1.5 0) (size 1 1) (layers "F.Cu") (net 2 "N2") (uuid "00000000-0000-0000-0000-0000000000d2"))
  )
  (footprint "lib:OnePad" (layer "F.Cu") (at 103 100)
    (uuid "00000000-0000-0000-0000-0000000000a2")
    (property "Reference" "U2" (at 0 -2 0) (layer "F.Fab") (uuid "00000000-0000-0000-0000-0000000000b2") (effects (font (size 1 1) (thickness 0.15))))
    (attr smd)
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 3 "N3") (uuid "00000000-0000-0000-0000-0000000000d3"))
  )
)
"#;

const U1_PAD1: &str = "00000000-0000-0000-0000-0000000000d1";
const U1_PAD2: &str = "00000000-0000-0000-0000-0000000000d2";
const U2_PAD1: &str = "00000000-0000-0000-0000-0000000000d3";

fn rules(selector: &str) -> String {
    format!(
        "(version 1)\n\
         (rule \"blanket\" (constraint clearance (min 1mm)))\n\
         (rule \"within\" (condition \"A.memberOfFootprint('{selector}') && B.memberOfFootprint('{selector}')\") (constraint clearance (min 0.2mm)))\n"
    )
}

fn prepare(dru: &str) -> PreparedDrc {
    let board = kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(BOARD.as_bytes(), "mof")
        .expect("parse board");
    prepare_drc(&board, None, Some(dru), true).expect("prepare_drc")
}

fn item(p: &PreparedDrc, uuid: &str) -> DrcItem {
    let id = p.snapshot.item_by_uuid[uuid];
    p.snapshot.items[id].drc.clone()
}

/// (clearance in IU, governing rule name) for a pad pair.
fn clearance(p: &PreparedDrc, a: &str, b: &str) -> (i32, String) {
    let c = p.engine.eval_rules(
        DrcConstraintType::Clearance,
        Some(&item(p, a)),
        Some(&item(p, b)),
        PcbLayerId::FCu,
    );
    let rule = c.parent_rule.map(|i| p.engine.rules()[i].name.clone()).unwrap_or_default();
    (c.value.min(), rule)
}

fn clearance_violations(p: &PreparedDrc) -> usize {
    let provider = CopperClearanceProvider::new(p.snapshot.clone(), p.state.clone());
    let mut sink = Vec::new();
    {
        let mut ctx = DrcTestContext::new(&p.engine, &mut sink);
        provider.run(&mut ctx);
    }
    p.state.borrow().violations.iter().filter(|v| v.item.code == DrcCode::Clearance).count()
}

const MM: i32 = 1_000_000;

#[test]
fn exact_reference_applies_inside_the_footprint_only() {
    let p = prepare(&rules("U1"));
    assert_eq!(clearance(&p, U1_PAD1, U1_PAD2), (MM / 5, "within".to_string()));
    assert_eq!(clearance(&p, U1_PAD2, U2_PAD1), (MM, "blanket".to_string()));
    // U1 pad 1 <-> pad 2 is 0.5 mm (legal under 0.2 mm); U1 pad 2 <-> U2 is
    // 0.5 mm against the 1 mm blanket rule: exactly one violation.
    assert_eq!(clearance_violations(&p), 1);
}

#[test]
fn wildcard_selector_matches_every_u_footprint() {
    let p = prepare(&rules("U*"));
    assert_eq!(clearance(&p, U1_PAD1, U1_PAD2).0, MM / 5);
    assert_eq!(clearance(&p, U1_PAD2, U2_PAD1), (MM / 5, "within".to_string()));
    assert_eq!(clearance_violations(&p), 0);
}

#[test]
fn selector_is_case_sensitive_like_wx_matches() {
    // `wxString::Matches` is case-sensitive: 'u1' selects nothing.
    let p = prepare(&rules("u1"));
    assert_eq!(clearance(&p, U1_PAD1, U1_PAD2), (MM, "blanket".to_string()));
    assert_eq!(clearance_violations(&p), 2);
}

#[test]
fn fpid_selector_with_colon() {
    let p = prepare(&rules("lib:Two*"));
    assert_eq!(clearance(&p, U1_PAD1, U1_PAD2).0, MM / 5);
    assert_eq!(clearance(&p, U1_PAD2, U2_PAD1).0, MM);
}

#[test]
fn footprint_never_matches_its_own_reference() {
    // `GetParentFootprint()` of a FOOTPRINT is null: only its children match.
    let p = prepare(&rules("U1"));
    let fp = &p.snapshot.footprints[p.snapshot.footprint_by_uuid["00000000-0000-0000-0000-0000000000a1"]];
    assert!(fp.drc.parent_footprint_uuid.is_none());
    assert!(test_footprint_selector(fp, "U1"));
    use kicad_drc::GeometryProvider;
    let geo = kicad_drc::board_adapter::SnapshotGeometry { snapshot: p.snapshot.clone() };
    assert!(!geo.member_of_footprint(Some(&fp.drc), "U1"));
    assert!(geo.member_of_footprint(Some(&item(&p, U1_PAD1)), "U1"));
    assert!(!geo.member_of_footprint(Some(&item(&p, U2_PAD1)), "U1"));
    assert!(!geo.member_of_footprint(None, "U1"));
}

#[test]
fn missing_argument_and_misspelling_are_errors() {
    let board = kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(BOARD.as_bytes(), "mof")
        .expect("parse board");
    let bad = "(version 1)\n(rule \"x\" (condition \"A.memberOfFootprnt('U1')\") (constraint clearance (min 1mm)))\n";
    let err = prepare_drc(&board, None, Some(bad), true).err().expect("misspelt function must fail");
    assert!(err.iter().any(|e| e.contains("memberOfFootprnt")), "{err:?}");
    let syntax = "(version 1)\n(rule \"x\" (condition \"A.memberOfFootprint('U1')\") (constraint clearance (min 1mm))\n";
    assert!(prepare_drc(&board, None, Some(syntax), true).is_err(), "unbalanced parens must fail");
}
