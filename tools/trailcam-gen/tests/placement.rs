//! Placement tests for the schematic authoring layer.
//!
//! These pin the behaviours that two independent generator agents had to work
//! around by hand:
//!   * A1 — pin coordinates after rotation / mirroring, and the `pin_dirs`
//!     registry that `glabel`/`power`/`pwr_flag` stub from;
//!   * A2 — Reference/Value field placement (library offsets, the rotated
//!     text angle, and explicit overrides);
//!   * D1 — `Side` (body side) vs KiCad's `PinOrientation` (draw direction);
//!   * D5 — the emitted project `sym-lib-table` + custom `.kicad_sym`.

use std::path::Path;

use kicad_math::eda_angle::{ANGLE_0, ANGLE_90};
use kicad_math::vector2d::Vector2I;
use kicad_sch::{
    ElectricalPinType as Et, FieldT, LibSymbolDrawing, PinOrientation, SchItem, Transform,
};
use trailcam_gen::builder::*;

const DEVICE_LIB: &str = "/usr/share/kicad/symbols/Device.kicad_sym";

/// A 2-pin part drawn horizontally: pin 1 left, pin 2 right, 5.08 mm apart.
fn define_2pin(b: &mut Builder) {
    b.define(
        "P2",
        "P2",
        "X",
        &[
            Pin::new("1", "A", -2.54, 0.0, Side::Left, Et::Passive),
            Pin::new("2", "B", 2.54, 0.0, Side::Right, Et::Passive),
        ],
        vec![rect(-1.27, -1.27, 1.27, 1.27)],
    );
}

fn field_pos(b: &Builder, refdes: &str, id: FieldT) -> Vector2I {
    for it in &b.file.items {
        if let SchItem::Symbol(s) = it {
            if s.field(FieldT::Reference).map(|f| f.text.text.as_str()) == Some(refdes) {
                return s.field(id).expect("field").text.pos;
            }
        }
    }
    panic!("no symbol {refdes}");
}

fn field_angle_deg(b: &Builder, refdes: &str, id: FieldT) -> f64 {
    for it in &b.file.items {
        if let SchItem::Symbol(s) = it {
            if s.field(FieldT::Reference).map(|f| f.text.text.as_str()) == Some(refdes) {
                return s.field(id).expect("field").text.attrs.angle.as_degrees();
            }
        }
    }
    panic!("no symbol {refdes}");
}

fn global_labels(b: &Builder) -> Vec<(String, Vector2I)> {
    b.file
        .items
        .iter()
        .filter_map(|it| match it {
            SchItem::GlobalLabel(l) => Some((l.label.text.text.text.clone(), l.label.text.text.pos)),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// A1 — orientation-aware placement
// ---------------------------------------------------------------------------

#[test]
fn r0_placement_is_unchanged() {
    let mut b = Builder::new("t");
    define_2pin(&mut b);
    let s = b.place("P2", "P1", "X", "", 100.0, 50.0);
    let p = at(100.0, 50.0);
    assert_eq!(s.pos(), p);
    assert_eq!(s.transform(), Transform::default());
    assert_eq!(s.pin("1"), Vector2I::new(p.x - mm(2.54), p.y));
    assert_eq!(s.pin("2"), Vector2I::new(p.x + mm(2.54), p.y));
}

/// THE bug: a rotated symbol used to hand back unrotated pin coordinates.
#[test]
fn r90_rotates_pin_coordinates() {
    let mut b = Builder::new("t");
    define_2pin(&mut b);
    let s = b.place_rot("P2", "P1", "X", "", 100.0, 50.0, Rot::R90, Mirror::None);
    let p = at(100.0, 50.0);
    // R90 maps local (+x, 0) to sheet (0, -y): pin 2 (local +x) goes UP.
    assert_eq!(s.pin("1"), Vector2I::new(p.x, p.y + mm(2.54)));
    assert_eq!(s.pin("2"), Vector2I::new(p.x, p.y - mm(2.54)));
    assert_eq!(s.transform(), orientation_transform(Rot::R90, Mirror::None));
}

#[test]
fn r180_and_r270_rotate_pin_coordinates() {
    let p = at(100.0, 50.0);

    let mut b = Builder::new("t");
    define_2pin(&mut b);
    let s = b.place_rot("P2", "P1", "X", "", 100.0, 50.0, Rot::R180, Mirror::None);
    assert_eq!(s.pin("1"), Vector2I::new(p.x + mm(2.54), p.y));
    assert_eq!(s.pin("2"), Vector2I::new(p.x - mm(2.54), p.y));

    let mut b = Builder::new("t");
    define_2pin(&mut b);
    let s = b.place_rot("P2", "P1", "X", "", 100.0, 50.0, Rot::R270, Mirror::None);
    assert_eq!(s.pin("1"), Vector2I::new(p.x, p.y - mm(2.54)));
    assert_eq!(s.pin("2"), Vector2I::new(p.x, p.y + mm(2.54)));
}

#[test]
fn mirror_y_flips_pin_coordinates_left_to_right() {
    let mut b = Builder::new("t");
    define_2pin(&mut b);
    let s = b.place_rot("P2", "P1", "X", "", 100.0, 50.0, Rot::R0, Mirror::Y);
    let p = at(100.0, 50.0);
    assert_eq!(s.pin("1"), Vector2I::new(p.x + mm(2.54), p.y));
    assert_eq!(s.pin("2"), Vector2I::new(p.x - mm(2.54), p.y));
}

#[test]
fn mirror_x_flips_pin_coordinates_top_to_bottom() {
    let mut b = Builder::new("t");
    b.define(
        "V2",
        "V2",
        "X",
        &[
            Pin::new("1", "A", 0.0, -2.54, Side::Top, Et::Passive),
            Pin::new("2", "B", 0.0, 2.54, Side::Bottom, Et::Passive),
        ],
        vec![rect(-1.27, -1.27, 1.27, 1.27)],
    );
    let s = b.place_rot("V2", "P1", "X", "", 100.0, 50.0, Rot::R0, Mirror::X);
    let p = at(100.0, 50.0);
    assert_eq!(s.pin("1"), Vector2I::new(p.x, p.y + mm(2.54)));
    assert_eq!(s.pin("2"), Vector2I::new(p.x, p.y - mm(2.54)));
}

/// The knock-on bug: `pin_dirs` used to be registered from the UNROTATED pin
/// points, so `glabel`/`power`/`pwr_flag` on a rotated part either stubbed
/// from a phantom coordinate or (finding no entry) dropped the label straight
/// on top of the pin. Both agents abandoned all three helpers because of this.
#[test]
fn rotated_symbol_labels_stub_outward_from_the_transformed_pin() {
    let mut b = Builder::new("t");
    define_2pin(&mut b);
    let s = b.place_rot("P2", "P1", "X", "", 100.0, 50.0, Rot::R90, Mirror::None);
    let pin2 = s.pin("2"); // above the body after R90
    b.glabel(pin2, "NET_A");

    let labels = global_labels(&b);
    assert_eq!(labels.len(), 1);
    let (name, pos) = &labels[0];
    assert_eq!(name, "NET_A");
    // Outward for pin 2 after R90 is "up the sheet": one 2.54 mm grid step.
    assert_eq!(*pos, Vector2I::new(pin2.x, pin2.y - mm(2.54)));
}

/// Same for power symbols: the placed `#PWR` must sit on the stub end of the
/// transformed pin, and its (hidden) pin must be coincident with that point
/// so connectivity still forms.
#[test]
fn rotated_symbol_power_symbol_lands_on_the_transformed_stub() {
    let mut b = Builder::new("t");
    define_2pin(&mut b);
    let s = b.place_rot("P2", "P1", "X", "", 100.0, 50.0, Rot::R90, Mirror::None);
    let pin1 = s.pin("1"); // below the body after R90
    b.power("GND", pin1);

    let pwr = b
        .file
        .items
        .iter()
        .filter_map(|it| match it {
            SchItem::Symbol(s) if s.prefix == "#PWR" => Some(s.pos),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(pwr, vec![Vector2I::new(pin1.x, pin1.y + mm(2.54))]);
}

#[test]
fn sym_exposes_position_transform_local_pins_and_final_reference() {
    let mut b = Builder::new("t");
    define_2pin(&mut b);
    let _first = b.place("P2", "P1", "X", "", 10.0, 10.0);
    let s = b.place_rot("P2", "P1", "X", "", 100.0, 50.0, Rot::R270, Mirror::Y);

    // unique_ref renumbered the second P1 → the caller can now learn that.
    assert_eq!(s.reference(), "P2");
    assert_eq!(s.pos(), at(100.0, 50.0));
    assert_eq!(s.transform(), orientation_transform(Rot::R270, Mirror::Y));
    let locals: Vec<_> = s
        .local_pins()
        .iter()
        .map(|(n, nm, p)| (n.as_str(), nm.as_str(), *p))
        .collect();
    assert_eq!(
        locals,
        vec![
            ("1", "A", Vector2I::new(-mm(2.54), 0)),
            ("2", "B", Vector2I::new(mm(2.54), 0)),
        ]
    );
    // map() composes the same transform the pins use.
    assert_eq!(s.map(Vector2I::new(-mm(2.54), 0)), s.pin("1"));
}

/// Which rotation puts a diode's cathode on top — the question one agent could
/// only answer by rendering. `Device:D` is drawn with the cathode (pin 2) at
/// local +x, so R90 (local +x → sheet -y) puts it on top.
#[test]
fn rot_r90_puts_device_d_cathode_on_top() {
    if !Path::new(DEVICE_LIB).exists() {
        eprintln!("{DEVICE_LIB} not available; skipping");
        return;
    }
    let mut b = Builder::new("t");
    b.load_lib("Device", DEVICE_LIB);
    let origin = at(100.0, 100.0);

    let d = b.place_real_rot("Device:D", "D1", "1N4148", "", 100.0, 100.0, Rot::R90, Mirror::None);
    assert!(d.pin("2").y < origin.y, "R90: cathode should be above the origin");
    assert_eq!(d.pin("2"), Vector2I::new(origin.x, origin.y - mm(3.81)));

    let mut b2 = Builder::new("t");
    b2.load_lib("Device", DEVICE_LIB);
    let d2 = b2.place_real_rot("Device:D", "D1", "1N4148", "", 100.0, 100.0, Rot::R270, Mirror::None);
    assert_eq!(d2.pin("2"), Vector2I::new(origin.x, origin.y + mm(3.81)));
}

// ---------------------------------------------------------------------------
// A2 — field placement
// ---------------------------------------------------------------------------

/// Default: take the LIBRARY's own field offset and map it through the
/// placement transform (what eeschema does on drop). The old code dropped
/// Reference at `pos.y - 3 mm` and Value at `pos.y + 3 mm`, centred on the
/// symbol origin, whatever the library said.
#[test]
fn fields_use_library_offsets_mapped_through_the_transform() {
    if !Path::new(DEVICE_LIB).exists() {
        eprintln!("{DEVICE_LIB} not available; skipping");
        return;
    }
    let mut b = Builder::new("t");
    b.load_lib("Device", DEVICE_LIB);
    let pos = at(100.0, 100.0);

    // Device:C — Reference (0.635, 2.54) and Value (0.635, -2.54) in the FILE
    // (Y-up); the reader flips Y, so in memory they are (0.635, -2.54) and
    // (0.635, 2.54): reference above the part, value below.
    b.place_real("Device:C", "C1", "100nF", "", 100.0, 100.0);
    assert_eq!(
        field_pos(&b, "C1", FieldT::Reference),
        Vector2I::new(pos.x + mm(0.635), pos.y - mm(2.54))
    );
    assert_eq!(
        field_pos(&b, "C1", FieldT::Value),
        Vector2I::new(pos.x + mm(0.635), pos.y + mm(2.54))
    );

    // Rotated 90°: the offsets rotate with the body, exactly like the pins.
    // local (0.635, -2.54) → sheet (-2.54, -0.635).
    b.place_real_rot("Device:C", "C2", "100nF", "", 100.0, 100.0, Rot::R90, Mirror::None);
    assert_eq!(
        field_pos(&b, "C2", FieldT::Reference),
        Vector2I::new(pos.x - mm(2.54), pos.y - mm(0.635))
    );
}

/// A symbol whose library gives no offset for a field (every `define`d part,
/// and `Device:R`'s Value, which the library puts at the origin) must not land
/// the text on the body: it goes clear of the body bounding box, in SHEET
/// coordinates, so it is still clear after a rotation.
#[test]
fn fields_without_library_offsets_clear_the_body_bbox() {
    let mut b = Builder::new("t");
    // A tall body: 2.54 mm wide, 10.16 mm high.
    b.define(
        "TALL",
        "U",
        "TALL",
        &[Pin::new("1", "A", -5.08, 0.0, Side::Left, Et::Passive)],
        vec![rect(-1.27, -5.08, 1.27, 5.08)],
    );
    let pos = at(100.0, 100.0);
    b.place("TALL", "U1", "TALL", "", 100.0, 100.0);

    let r = field_pos(&b, "U1", FieldT::Reference);
    let v = field_pos(&b, "U1", FieldT::Value);
    // The old hard-coded ±3 mm landed both INSIDE this body (|y| < 5.08).
    assert!(
        r.y <= pos.y - mm(5.08),
        "reference at {} must be above the body top {}",
        r.y,
        pos.y - mm(5.08)
    );
    assert!(v.y >= pos.y + mm(5.08), "value must be below the body bottom");

    // Rotated: the body is now 10.16 mm WIDE, so ±3 mm above/below would be
    // fine but the bbox rule keeps working; the fields track the rotated body.
    b.place_rot("TALL", "U2", "TALL", "", 100.0, 100.0, Rot::R90, Mirror::None);
    let r = field_pos(&b, "U2", FieldT::Reference);
    assert!(r.y <= pos.y - mm(1.27), "reference must clear the rotated body");
    assert!(r.y >= pos.y - mm(5.08), "reference must hug the rotated body");
}

/// …and it must clear the PINS too, not just the body: KiCad draws the pin
/// number alongside the pin line, so a field parked on the body edge lands on
/// top of the number of any pin on that face (seen in the rendered SVG).
#[test]
fn fields_without_library_offsets_clear_the_pins_as_well() {
    let mut b = Builder::new("t");
    b.define(
        "IC",
        "U",
        "IC",
        &[
            Pin::new("1", "IN", -7.62, 0.0, Side::Left, Et::Input),
            Pin::new("5", "VCC", 0.0, -7.62, Side::Top, Et::PowerIn),
            Pin::new("6", "GND", 0.0, 7.62, Side::Bottom, Et::PowerIn),
        ],
        vec![rect(-5.08, -5.08, 5.08, 5.08)],
    );
    let pos = at(100.0, 100.0);
    b.place("IC", "U1", "IC", "", 100.0, 100.0);
    let r = field_pos(&b, "U1", FieldT::Reference);
    let v = field_pos(&b, "U1", FieldT::Value);
    assert!(
        r.y < pos.y - mm(7.62),
        "reference must clear the VCC pin's connection point"
    );
    assert!(v.y > pos.y + mm(7.62), "value must clear the GND pin");
}

/// A fallback field must not land on the OTHER mandatory field. `Device:R` at
/// R270 is the case that bites: its library Reference offset (2.032, 0)
/// rotates to 2.03 mm *below* the origin, which is exactly where the Value
/// fallback would otherwise go — the two texts overprinted in the SVG.
#[test]
fn fallback_field_takes_the_side_the_other_field_is_not_on() {
    if !Path::new(DEVICE_LIB).exists() {
        eprintln!("{DEVICE_LIB} not available; skipping");
        return;
    }
    let mut b = Builder::new("t");
    b.load_lib("Device", DEVICE_LIB);
    let pos = at(100.0, 100.0);

    b.place_real_rot("Device:R", "R1", "10k", "", 100.0, 100.0, Rot::R270, Mirror::None);
    let r = field_pos(&b, "R1", FieldT::Reference);
    let v = field_pos(&b, "R1", FieldT::Value);
    assert_eq!(r, Vector2I::new(pos.x, pos.y + mm(2.032)), "library offset, rotated");
    assert!(
        v.y < pos.y,
        "Value must move ABOVE the body because the Reference is below it \
         (reference {r:?}, value {v:?})"
    );
    assert!(
        (v.y - r.y).abs() >= mm(1.27),
        "the two fields must not overprint: {r:?} vs {v:?}"
    );

    // R0: the reference is beside the body (dy == 0), so the value keeps the
    // conventional "below" slot.
    b.place_real("Device:R", "R2", "10k", "", 100.0, 100.0);
    assert!(field_pos(&b, "R2", FieldT::Value).y > pos.y);
}

/// A power symbol's rail name must not be printed on its own wire: the `+3V3`
/// glyph points UP from its pin, so its Value belongs ABOVE it, while `GND`
/// hangs DOWN from its pin and keeps its name below.
#[test]
fn power_symbol_value_goes_on_the_side_away_from_the_pin() {
    let mut b = Builder::new("t");
    b.define(
        "P1",
        "P1",
        "X",
        &[Pin::new("1", "A", 0.0, -2.54, Side::Top, Et::Passive)],
        vec![rect(-1.27, -1.27, 1.27, 1.27)],
    );
    let s = b.place("P1", "P1", "X", "", 100.0, 100.0);
    let pin = s.pin("1");
    b.power("+3V3", pin);
    b.power("GND", Vector2I::new(pin.x + mm(25.4), pin.y));

    let mut seen = 0;
    for it in &b.file.items {
        let SchItem::Symbol(sym) = it else { continue };
        if sym.prefix != "#PWR" {
            continue;
        }
        let v = sym.field(FieldT::Value).unwrap();
        match v.text.text.as_str() {
            "+3V3" => {
                assert!(
                    v.text.pos.y < sym.pos.y,
                    "+3V3 name must be above the arrow, not on the stub"
                );
                seen += 1;
            }
            "GND" => {
                assert!(v.text.pos.y > sym.pos.y, "GND name must be below the bars");
                seen += 1;
            }
            other => panic!("unexpected power symbol {other}"),
        }
    }
    assert_eq!(seen, 2);
}

/// A field must be STORED with angle 90 to RENDER horizontally on a 90/270
/// rotated symbol: `SCH_FIELD::Plot` swaps horizontal/vertical whenever the
/// symbol transform has `y1 != 0`.
#[test]
fn rotated_symbol_fields_store_angle_90_to_render_horizontally() {
    let mut b = Builder::new("t");
    define_2pin(&mut b);

    b.place("P2", "A1", "X", "", 100.0, 100.0);
    assert_eq!(field_angle_deg(&b, "A1", FieldT::Reference), 0.0);

    for (refdes, rot, y1_is_zero) in [
        ("B1", Rot::R90, false),
        ("C1", Rot::R180, true),
        ("D1", Rot::R270, false),
    ] {
        b.place_rot("P2", refdes, "X", "", 100.0, 100.0, rot, Mirror::None);
        let t = orientation_transform(rot, Mirror::None);
        assert_eq!(t.y1 == 0, y1_is_zero, "transform assumption for {refdes}");
        let want = if y1_is_zero { 0.0 } else { 90.0 };
        assert_eq!(
            field_angle_deg(&b, refdes, FieldT::Reference),
            want,
            "{refdes}: stored field angle"
        );
        assert_eq!(
            trailcam_gen::builder::horizontal_angle(t),
            if y1_is_zero { ANGLE_0 } else { ANGLE_90 }
        );
    }
}

/// The explicit override is in SHEET coordinates relative to the origin, is
/// centred (the only justification that survives rotation and mirroring
/// unchanged), and reads horizontally.
#[test]
fn explicit_field_overrides_are_sheet_relative_centred_and_horizontal() {
    use kicad_eda::{GrTextHAlign, GrTextVAlign};

    let mut b = Builder::new("t");
    define_2pin(&mut b);
    b.place_with(
        Place::part("P2", "U1", "X", "", 100.0, 100.0)
            .rot(Rot::R90)
            .mirror(Mirror::Y)
            .ref_at(0.0, -6.0)
            .value_at(0.0, 6.0),
    );
    let pos = at(100.0, 100.0);
    assert_eq!(
        field_pos(&b, "U1", FieldT::Reference),
        Vector2I::new(pos.x, pos.y - mm(6.0))
    );
    assert_eq!(
        field_pos(&b, "U1", FieldT::Value),
        Vector2I::new(pos.x, pos.y + mm(6.0))
    );
    assert_eq!(field_angle_deg(&b, "U1", FieldT::Reference), 90.0);

    let sym = b
        .file
        .items
        .iter()
        .find_map(|it| match it {
            SchItem::Symbol(s) if s.prefix == "U" => Some(s),
            _ => None,
        })
        .unwrap();
    let f = sym.field(FieldT::Reference).unwrap();
    assert_eq!(f.text.attrs.halign, GrTextHAlign::Center);
    assert_eq!(f.text.attrs.valign, GrTextVAlign::Center);
}

// ---------------------------------------------------------------------------
// D1 — Side (body side) vs PinOrientation (draw direction)
// ---------------------------------------------------------------------------

#[test]
fn side_maps_to_the_opposite_pin_orientation() {
    assert_eq!(Side::Left.orient(), PinOrientation::Right);
    assert_eq!(Side::Right.orient(), PinOrientation::Left);
    assert_eq!(Side::Top.orient(), PinOrientation::Down);
    assert_eq!(Side::Bottom.orient(), PinOrientation::Up);
}

/// The render-level statement of D1: for every pin of every symbol this crate
/// defines, the pin LINE (drawn from the connection point towards the body,
/// per `SCH_PIN::PlotPinType`) must end up closer to the body than the
/// connection point. Before the fix every one of these symbols drew its pins
/// across the body and its pin names on the wrong side.
#[test]
fn every_defined_pin_line_points_at_its_body() {
    let mut b = Builder::new("t");
    trailcam_gen::common::define_common(&mut b);
    trailcam_gen::power::build(&mut b);
    trailcam_gen::esp32::build(&mut b);
    trailcam_gen::camera::build(&mut b);
    trailcam_gen::sdcard::build(&mut b);

    let mut checked = 0;
    for (key, ls) in &b.file.lib_symbols {
        let Some((x0, y0, x1, y1)) = body_bbox(ls, Transform::default()) else {
            continue; // power glyphs etc. — no closed body
        };
        let cx = (x0 + x1) / 2;
        let cy = (y0 + y1) / 2;
        for d in &ls.drawings {
            let LibSymbolDrawing::Pin(p) = d else { continue };
            let len = p.length.unwrap_or(0);
            if len == 0 || p.hidden == Some(true) {
                continue; // zero-length hidden pins (power glyphs) have no line
            }
            // SCH_PIN::PlotPinType: the body end of the pin line.
            let body_end = match p.orientation {
                PinOrientation::Right => Vector2I::new(p.position.x + len, p.position.y),
                PinOrientation::Left => Vector2I::new(p.position.x - len, p.position.y),
                PinOrientation::Up => Vector2I::new(p.position.x, p.position.y - len),
                PinOrientation::Down => Vector2I::new(p.position.x, p.position.y + len),
                PinOrientation::Inherit => p.position,
            };
            let d0 = (p.position.x - cx).abs() + (p.position.y - cy).abs();
            let d1 = (body_end.x - cx).abs() + (body_end.y - cy).abs();
            assert!(
                d1 < d0,
                "{key} pin {} ({}): line is drawn AWAY from the body \
                 (connection {:?}, body end {:?}, body centre {:?})",
                p.number,
                p.name,
                p.position,
                body_end,
                Vector2I::new(cx, cy)
            );
            checked += 1;
        }
    }
    assert!(checked > 80, "expected the demo's symbols, got {checked} pins");
}

// ---------------------------------------------------------------------------
// D5 — project sym-lib-table + exported custom library
// ---------------------------------------------------------------------------

#[test]
fn save_emits_a_project_sym_lib_table_and_a_custom_kicad_sym() {
    let dir = std::env::temp_dir().join("trailcam_gen_test_save");
    let _ = std::fs::remove_dir_all(&dir);

    let mut b = Builder::new("t");
    define_2pin(&mut b);
    let s = b.place("P2", "P1", "X", "", 100.0, 100.0);
    b.power("GND", s.pin("1"));
    if Path::new(DEVICE_LIB).exists() {
        b.load_lib("Device", DEVICE_LIB);
        b.place_real("Device:R", "R1", "10k", "", 120.0, 100.0);
    }
    let sch = b.save(&dir, "board").expect("save");
    assert!(sch.exists());

    let table = std::fs::read_to_string(dir.join("sym-lib-table")).expect("sym-lib-table");
    assert!(table.contains("(name \"trailcam\")"), "table:\n{table}");
    assert!(table.contains("(name \"power\")"), "table:\n{table}");
    if Path::new(DEVICE_LIB).exists() {
        assert!(table.contains(DEVICE_LIB), "table:\n{table}");
    }

    // Every URI must resolve to a file that exists and parses, and must carry
    // the symbol names the sheet references — that is exactly what the ERC
    // `lib_symbol_issues` check does.
    for line in table.lines().filter(|l| l.trim_start().starts_with("(lib ")) {
        let uri = line.split("(uri \"").nth(1).unwrap().split('"').next().unwrap();
        // `${KIPRJMOD}` is the schematic's own directory (KiCad's own form;
        // `kicad-erc` expands it against the project dir).
        let resolved = uri.replace("${KIPRJMOD}", &dir.to_string_lossy());
        let bytes = std::fs::read(&resolved).unwrap_or_else(|e| panic!("uri {uri}: {e}"));
        kicad_sch::load_symbol_lib(&bytes, resolved.clone())
            .unwrap_or_else(|e| panic!("parse {uri}: {e}"));
    }
    assert!(
        table.contains("${KIPRJMOD}/trailcam.kicad_sym"),
        "exported libraries must use KiCad's own ${{KIPRJMOD}} form:\n{table}"
    );

    // The custom library must round-trip the glyph geometry: `seg()` builds a
    // 2-point polyline because the library writer silently drops a bare
    // `ShapeT::Segment`.
    let bytes = std::fs::read(dir.join("power.kicad_sym")).expect("power.kicad_sym");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("polyline"), "GND glyph lost its geometry:\n{text}");
    let lib = kicad_sch::load_symbol_lib(&bytes, "power".to_string()).expect("parse");
    let gnd = lib.file.symbols.iter().find(|s| s.name == "GND").expect("GND");
    let polys = gnd
        .drawings
        .iter()
        .filter(|d| matches!(d, LibSymbolDrawing::Shape(_)))
        .count();
    assert_eq!(polys, 4, "GND glyph should survive as 4 polylines");

    let _ = std::fs::remove_dir_all(&dir);
}

/// `seg()` must produce geometry that survives the library writer.
#[test]
fn seg_survives_a_library_round_trip() {
    let mut b = Builder::new("t");
    b.define(
        "GLYPH",
        "GLYPH",
        "U",
        &[Pin::new("1", "A", -5.08, 0.0, Side::Left, Et::Passive)],
        vec![seg(-2.54, 0.0, 2.54, 0.0), poly(&[(0.0, -2.54), (2.54, 0.0), (0.0, 2.54)])],
    );
    b.place("GLYPH", "U1", "GLYPH", "", 100.0, 100.0);

    let sch = b.finish();
    // The `(lib_symbols)` cache carries one copy of each body shape.
    assert_eq!(sch.matches("polyline").count(), 2);
}
