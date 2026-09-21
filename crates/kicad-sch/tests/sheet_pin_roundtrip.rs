//! Round-trip pinning for `SCH_SHEET_PIN` geometry.
//!
//! A sheet pin's edge is stored in the file only as the angle of its
//! `(at x y angle)` (`sch_io_kicad_sexpr.cpp:1226` / `getSheetPinAngle`,
//! `sch_io_kicad_sexpr_common.cpp:187`), and the parser re-applies that angle
//! through `SCH_SHEET_PIN::SetSide`, which *moves* the pin to that edge
//! (`sch_sheet_pin.cpp:161`).  So a pin whose `side` does not agree with its
//! position is silently relocated on the next load, which disconnects it from
//! whatever it was attached to.
//!
//! `SCH_SHEET_PIN::SetPosition` is overridden to `ConstrainOnEdge( aPos, true )`
//! (`sch_sheet_pin.h:199`), which *derives* the edge from the position
//! (`sch_sheet_pin.cpp:205`), so in KiCad the two can never disagree.

use kicad_math::vector2d::Vector2I;
use kicad_sch::{
    save_schematic_to_string, SchIoKicadSexprParser, SchItem, SchSheet, SchSheetPin, SchematicFile,
    SheetSide,
};

/// mm → schematic IU.
fn mm(v: f64) -> i32 {
    (v * 10000.0).round() as i32
}

fn at(x: f64, y: f64) -> Vector2I {
    Vector2I::new(mm(x), mm(y))
}

fn parse_str(input: &str) -> SchematicFile {
    let mut parser = SchIoKicadSexprParser::new(input.as_bytes(), "test.kicad_sch");
    parser.parse_schematic().unwrap()
}

fn sheet_of(file: &SchematicFile) -> &SchSheet {
    file.items
        .iter()
        .find_map(|i| match i {
            SchItem::Sheet(s) => Some(s),
            _ => None,
        })
        .expect("sheet")
}

/// Sheet at (50,50) mm, 40 x 30 mm, with one pin on each of the four edges.
fn hierarchy_fixture() -> SchematicFile {
    let sheet_pos = at(50.0, 50.0);
    let sheet_size = Vector2I::new(mm(40.0), mm(30.0));
    let mut sheet = SchSheet::new(sheet_pos, sheet_size);

    for (name, pos) in [
        ("L", at(50.0, 60.0)),  // left edge
        ("R", at(90.0, 60.0)),  // right edge
        ("T", at(70.0, 50.0)),  // top edge
        ("B", at(70.0, 80.0)),  // bottom edge
    ] {
        sheet
            .pins
            .push(SchSheetPin::new(sheet_pos, sheet_size, pos, name));
    }

    let mut file = SchematicFile::default();
    file.items.push(SchItem::Sheet(sheet));
    file
}

/// The authored side must be derived from the position, and both must survive
/// a write/read round trip unchanged.
#[test]
fn sheet_pin_sides_and_positions_survive_round_trip() {
    let before = hierarchy_fixture();

    let authored: Vec<(String, Vector2I, SheetSide)> = sheet_of(&before)
        .pins
        .iter()
        .map(|p| {
            (
                p.label.text.text.text.clone(),
                p.label.text.text.pos,
                p.side,
            )
        })
        .collect();

    // The side each pin's position implies.
    assert_eq!(
        authored
            .iter()
            .map(|(_, _, s)| *s)
            .collect::<Vec<_>>(),
        vec![
            SheetSide::Left,
            SheetSide::Right,
            SheetSide::Top,
            SheetSide::Bottom
        ],
        "side must be derived from the position relative to the sheet rectangle"
    );

    // ...and the authored positions must be left alone.
    assert_eq!(
        authored.iter().map(|(_, p, _)| *p).collect::<Vec<_>>(),
        vec![
            at(50.0, 60.0),
            at(90.0, 60.0),
            at(70.0, 50.0),
            at(70.0, 80.0)
        ],
        "authoring must not relocate the pin"
    );

    let text = save_schematic_to_string(&before);
    let after = parse_str(&text);

    let reloaded: Vec<(String, Vector2I, SheetSide)> = sheet_of(&after)
        .pins
        .iter()
        .map(|p| {
            (
                p.label.text.text.text.clone(),
                p.label.text.text.pos,
                p.side,
            )
        })
        .collect();

    assert_eq!(reloaded, authored, "sheet pins moved on round trip");
}

/// The same failure expressed as connectivity: the right-edge pin is what a
/// wire on the right of the sheet attaches to.  If the pin is relocated to the
/// left edge on load, the wire end is left dangling and the net is lost.
#[test]
fn right_edge_sheet_pin_stays_where_a_wire_can_reach_it() {
    let file = hierarchy_fixture();
    let text = save_schematic_to_string(&file);
    let after = parse_str(&text);

    let pin = sheet_of(&after)
        .pins
        .iter()
        .find(|p| p.label.text.text.text == "R")
        .expect("pin R");

    // A wire drawn from (90,60) to the right of the sheet must still meet it.
    assert_eq!(
        pin.label.text.text.pos,
        at(90.0, 60.0),
        "right-edge pin relocated: any wire attached to it is now dangling"
    );
    assert_eq!(pin.side, SheetSide::Right);
}
