//! Netlist-level regression for the sheet-pin round-trip bug.
//!
//! A `SCH_SHEET_PIN` stores its edge in the file only as the angle of its
//! `(at x y angle)`, and the parser re-applies that angle through
//! `SCH_SHEET_PIN::SetSide` (`sch_sheet_pin.cpp:161`), which *moves* the pin
//! to that edge.  A pin authored on the right edge but carrying `side = LEFT`
//! was therefore written as angle 180 and re-read at the left edge, where no
//! wire meets it — the net it carried disappeared from the netlist with no
//! parse error and no ERC violation.
//!
//! The root sheet here is assembled through the `kicad-sch` Rust API (the
//! same path an agent authoring a schematic uses), written out, and then read
//! back through the full hierarchy loader.

use std::path::Path;

use kicad_core::kiid::Kiid;
use kicad_math::vector2d::Vector2I;
use kicad_sch::template_fieldnames::FieldT;
use kicad_sch::{
    save_schematic_to_string, SchIoKicadSexprParser, SchItem, SchSheet, SchSheetPin, SheetSide,
};
use kicad_sch_conn::{netlist_nets, ConnectionGraph, Schematic};

const ROOT_UUID: &str = "11111111-1111-1111-1111-111111111111";
const SHEET_UUID: &str = "33333333-3333-3333-3333-333333333333";

/// mm → schematic IU.
fn mm(v: f64) -> i32 {
    (v * 10000.0).round() as i32
}

fn at(x: f64, y: f64) -> Vector2I {
    Vector2I::new(mm(x), mm(y))
}

fn lib_symbols() -> &'static str {
    r#"  (lib_symbols
    (symbol "test:sym" (pin_names (offset 1.016)) (in_bom yes) (on_board yes)
      (property "Reference" "U" (id 0) (at 0 0 0) (effects (font (size 1.27 1.27))))
      (property "Value" "sym" (id 1) (at 0 0 0) (effects (font (size 1.27 1.27))))
      (property "Footprint" "" (id 2) (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
      (property "Datasheet" "" (id 3) (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
      (symbol "sym_1_1"
        (pin passive line (at 0 0 0) (length 0)
          (name "p" (effects (font (size 1.27 1.27))))
          (number "1" (effects (font (size 1.27 1.27))))
        )
      )
    )
  )"#
}

/// Root sheet minus the hierarchical sheet: U1 pin 1 at (130,110), wired back
/// to the sheet's right edge at (120,110).
fn root_template() -> String {
    format!(
        r#"(kicad_sch (version 20211123) (generator eeschema)
  (uuid {ROOT_UUID})
  (paper "A4")
{}
  (wire (pts (xy 120 110) (xy 130 110))
    (stroke (width 0) (type default)) (uuid aaaaaaaa-0000-0000-0000-000000000001))
  (symbol (lib_id "test:sym") (at 130 110 0) (unit 1)
    (in_bom yes) (on_board yes)
    (uuid bbbbbbbb-0000-0000-0000-000000000001)
    (property "Reference" "U1" (id 0) (at 130 110 0) (effects (font (size 1.27 1.27))))
    (property "Value" "sym" (id 1) (at 130 110 0) (effects (font (size 1.27 1.27))))
    (property "Footprint" "" (id 2) (at 130 110 0) (effects (font (size 1.27 1.27)) hide))
    (property "Datasheet" "" (id 3) (at 130 110 0) (effects (font (size 1.27 1.27)) hide))
    (pin "1" (uuid cccccccc-0000-0000-0000-000000000001))
    (instances (project "hier" (path "/{ROOT_UUID}" (reference "U1") (unit 1))))
  )
  (sheet_instances (path "/" (page "1")))
)
"#,
        lib_symbols()
    )
}

/// Child sheet: U2 pin 1 at (60,60), wired to a hierarchical label `OUT`.
fn child_sheet() -> String {
    format!(
        r#"(kicad_sch (version 20211123) (generator eeschema)
  (uuid 22222222-2222-2222-2222-222222222222)
  (paper "A4")
{}
  (wire (pts (xy 60 60) (xy 70 60))
    (stroke (width 0) (type default)) (uuid aaaaaaaa-0000-0000-0000-000000000002))
  (hierarchical_label "OUT" (shape output) (at 70 60 0)
    (effects (font (size 1.27 1.27)) (justify left))
    (uuid dddddddd-0000-0000-0000-000000000001))
  (symbol (lib_id "test:sym") (at 60 60 0) (unit 1)
    (in_bom yes) (on_board yes)
    (uuid bbbbbbbb-0000-0000-0000-000000000002)
    (property "Reference" "U2" (id 0) (at 60 60 0) (effects (font (size 1.27 1.27))))
    (property "Value" "sym" (id 1) (at 60 60 0) (effects (font (size 1.27 1.27))))
    (property "Footprint" "" (id 2) (at 60 60 0) (effects (font (size 1.27 1.27)) hide))
    (property "Datasheet" "" (id 3) (at 60 60 0) (effects (font (size 1.27 1.27)) hide))
    (pin "1" (uuid cccccccc-0000-0000-0000-000000000002))
    (instances (project "hier" (path "/{ROOT_UUID}/{SHEET_UUID}" (reference "U2") (unit 1))))
  )
  (sheet_instances (path "/{SHEET_UUID}" (page "2")))
)
"#,
        lib_symbols()
    )
}

/// Build the root schematic: parse the template, then append a hierarchical
/// sheet whose `OUT` pin is authored **on the right edge** through the
/// `SchSheetPin` API.
fn write_hierarchy(dir: &Path) {
    let mut root = {
        let text = root_template();
        let mut parser = SchIoKicadSexprParser::new(text.as_bytes(), "root.kicad_sch");
        parser.parse_schematic().expect("root template")
    };

    // Sheet rectangle (100,100)..(120,130) mm — right edge at x = 120.
    let sheet_pos = at(100.0, 100.0);
    let sheet_size = Vector2I::new(mm(20.0), mm(30.0));
    let mut sheet = SchSheet::new(sheet_pos, sheet_size);
    sheet.common.uuid = Kiid::from_string(SHEET_UUID);

    for (id, text) in [
        (FieldT::SheetName, "divider"),
        (FieldT::SheetFilename, "child.kicad_sch"),
    ] {
        let field = sheet.fields.iter_mut().find(|f| f.id == id).unwrap();
        field.set_text(text);
    }

    // The pin the root wire at (120,110) attaches to.
    let pin = SchSheetPin::new(sheet_pos, sheet_size, at(120.0, 110.0), "OUT");
    assert_eq!(
        pin.side,
        SheetSide::Right,
        "a pin authored at the sheet's right edge must take side RIGHT"
    );
    sheet.pins.push(pin);

    sheet.instances.push(kicad_sch::SchSheetInstance {
        path: kicad_core::kiid::KiidPath(vec![Kiid::from_string(ROOT_UUID)]),
        page_number: "2".to_string(),
        project_name: "hier".to_string(),
        ..Default::default()
    });

    root.items.push(SchItem::Sheet(sheet));

    std::fs::write(dir.join("root.kicad_sch"), save_schematic_to_string(&root)).unwrap();
    std::fs::write(dir.join("child.kicad_sch"), child_sheet()).unwrap();
}

/// The `OUT` net must survive the write/read round trip with both nodes on it.
#[test]
fn right_edge_sheet_pin_keeps_its_net_across_a_round_trip() {
    let dir = std::env::temp_dir().join(format!("kicad-sheet-pin-net-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    write_hierarchy(&dir);

    let sch = Schematic::load(&dir.join("root.kicad_sch")).expect("load hierarchy");
    let graph = ConnectionGraph::calculate(&sch);
    let nets = netlist_nets(&graph);

    let summary: Vec<String> = nets
        .iter()
        .map(|n| {
            let nodes: Vec<String> = n
                .nodes
                .iter()
                .map(|x| format!("{}.{}", x.reference, x.pin))
                .collect();
            format!("{} -> [{}]", n.name, nodes.join(", "))
        })
        .collect();

    let out = nets
        .iter()
        .find(|n| n.name.ends_with("OUT"))
        .unwrap_or_else(|| panic!("the OUT net vanished from the netlist; nets: {summary:?}"));

    let mut nodes: Vec<String> = out
        .nodes
        .iter()
        .map(|n| format!("{}.{}", n.reference, n.pin))
        .collect();
    nodes.sort();

    assert_eq!(
        nodes,
        vec!["U1.1".to_string(), "U2.1".to_string()],
        "the sheet pin no longer joins the parent wire to the child label; nets: {summary:?}"
    );
}
