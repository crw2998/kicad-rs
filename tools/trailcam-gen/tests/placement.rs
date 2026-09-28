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
use kicad_eda::GrTextHAlign;
use trailcam_gen::builder::*;
use trailcam_gen::lint::LintKind;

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

// ---------------------------------------------------------------------------
// R7-04 — place_pin_at, Sym::bbox, and the routing helpers
// ---------------------------------------------------------------------------

/// **`place_pin_at` is the primitive the routing helpers rest on.** Wire-first
/// authoring wants "put this resistor so its TOP pin is HERE"; `Builder` places
/// by origin, so every helper used to hard-code `Device:R`'s 3.81 mm pin offset
/// and re-derive it per rotation. The promise here is exact, at every
/// orientation: the pin the caller named lands on the point they gave, as the
/// Builder itself then reports it.
#[test]
fn place_pin_at_lands_the_named_pin_on_the_point() {
    if !Path::new(DEVICE_LIB).exists() {
        eprintln!("{DEVICE_LIB} not available; skipping");
        return;
    }
    let mut b = Builder::new("t");
    b.load_lib("Device", DEVICE_LIB);
    let target = at(120.0, 80.0);

    for (i, (rot, mirror)) in [
        (Rot::R0, Mirror::None),
        (Rot::R90, Mirror::None),
        (Rot::R180, Mirror::None),
        (Rot::R270, Mirror::None),
        (Rot::R0, Mirror::Y),
        (Rot::R90, Mirror::X),
    ]
    .into_iter()
    .enumerate()
    {
        let s = b.place_pin_at(
            Place::real("Device:R", &format!("R{}", i + 1), "10k", "", 0.0, 0.0)
                .rot(rot)
                .mirror(mirror),
            "1",
            target,
        );
        assert_eq!(
            s.pin("1"),
            target,
            "pin 1 must land on the target at {rot:?}/{mirror:?}"
        );
        // …and the OTHER pin is 7.62 mm away, i.e. the part really did move
        // rather than the pin query being fudged.
        let d = s.pin("2");
        assert_eq!(
            (d.x - target.x).abs() + (d.y - target.y).abs(),
            mm(7.62),
            "the body must still be 7.62 mm long at {rot:?}/{mirror:?}"
        );
    }

    // Addressed by pin NAME, on a part whose names carry the function.
    let u = b.place_pin_at(
        Place::real("Device:D", "D1", "1N4148", "", 0.0, 0.0).rot(Rot::R90),
        "K",
        target,
    );
    assert_eq!(u.pin_by_name("K"), target, "a pin can be named, not numbered");
}

#[test]
#[should_panic(expected = "has no pin numbered or named")]
fn place_pin_at_rejects_an_unknown_pin_loudly() {
    let mut b = Builder::new("t");
    define_2pin(&mut b);
    b.place_pin_at(Place::part("P2", "X1", "v", "", 0.0, 0.0), "99", at(50.0, 50.0));
}

/// `Sym::bbox()` — asked for directly, and what `lint()` needs anyway.
#[test]
fn sym_bbox_covers_body_and_pins_and_tracks_the_rotation() {
    let mut b = Builder::new("t");
    // Body 2.54 × 20.32 mm, one pin 7.62 mm out to the left.
    b.define(
        "TALL",
        "U",
        "TALL",
        &[Pin::new("1", "A", -7.62, 0.0, Side::Left, Et::Passive)],
        vec![rect(-1.27, -10.16, 1.27, 10.16)],
    );
    let pos = at(100.0, 100.0);
    let s = b.place("TALL", "U1", "TALL", "", 100.0, 100.0);

    let (min, max) = s.body_bbox().expect("body");
    assert_eq!(min, Vector2I::new(pos.x - mm(1.27), pos.y - mm(10.16)));
    assert_eq!(max, Vector2I::new(pos.x + mm(1.27), pos.y + mm(10.16)));

    let (min, max) = s.bbox().expect("outline");
    // The pin's connection point is at -7.62; its 2.54 mm line runs back
    // towards the body, so the outline's left edge is the connection point.
    assert_eq!(min.x, pos.x - mm(7.62));
    assert_eq!(max, Vector2I::new(pos.x + mm(1.27), pos.y + mm(10.16)));

    // R90 turns the tall body into a wide one and the bbox follows.
    let r = b.place_rot("TALL", "U2", "TALL", "", 100.0, 100.0, Rot::R90, Mirror::None);
    let (min, max) = r.body_bbox().expect("body");
    assert_eq!(min, Vector2I::new(pos.x - mm(10.16), pos.y - mm(1.27)));
    assert_eq!(max, Vector2I::new(pos.x + mm(10.16), pos.y + mm(1.27)));
}

/// `route_hv` / `route_vh` — the L-route as one call instead of two
/// hand-computed corners, including the degenerate aligned case.
#[test]
fn route_hv_and_route_vh_emit_the_two_legs() {
    let mut b = Builder::new("t");
    let a = at(50.0, 50.0);
    let z = at(80.0, 70.0);

    let corner = b.route_hv(a, z);
    assert_eq!(corner, Vector2I::new(z.x, a.y));
    assert_eq!(wires(&b), vec![(a, corner), (corner, z)]);

    let mut b = Builder::new("t");
    let corner = b.route_vh(a, z);
    assert_eq!(corner, Vector2I::new(a.x, z.y));
    assert_eq!(wires(&b), vec![(a, corner), (corner, z)]);

    // Already aligned: one wire, not a zero-length stub plus a wire.
    let mut b = Builder::new("t");
    let flat = at(80.0, 50.0);
    b.route_hv(a, flat);
    assert_eq!(wires(&b), vec![(a, flat)]);

    // Z-routes with the dog-leg on a chosen line.
    let mut b = Builder::new("t");
    let x = mm(65.0);
    b.route_z_h(a, z, x);
    assert_eq!(
        wires(&b),
        vec![
            (a, Vector2I::new(x, a.y)),
            (Vector2I::new(x, a.y), Vector2I::new(x, z.y)),
            (Vector2I::new(x, z.y), z),
        ]
    );
}

/// `fan()` — an order-preserving fan from a pin column to arbitrary rows, with
/// **no two segments crossing and none overlapping collinearly**. Both agents
/// wrote this by hand; the non-crossing property is the part that took the
/// render cycles.
#[test]
fn fan_is_order_preserving_and_non_crossing() {
    for rows_below in [true, false] {
        let mut b = Builder::new("t");
        let col = mm(60.0);
        let pins: Vec<Vector2I> = (0..4).map(|i| Vector2I::new(col, mm(40.0 + 2.54 * i as f64))).collect();
        let base = if rows_below { 70.0 } else { 10.0 };
        let rows: Vec<i32> = (0..4).map(|i| mm(base + 5.08 * i as f64)).collect();
        let x_out = mm(100.0);

        let ends = b.fan(&pins, &rows, x_out);
        assert_eq!(ends.len(), 4);
        for (i, e) in ends.iter().enumerate() {
            assert_eq!(*e, Vector2I::new(x_out, rows[i]), "route {i} must end on its row");
        }

        // Nothing crosses and nothing overlaps: the whole point of a fan.
        let segs = wires(&b);
        for (i, &(a1, b1)) in segs.iter().enumerate() {
            for &(a2, b2) in &segs[i + 1..] {
                if let Some(p) = proper_crossing(a1, b1, a2, b2) {
                    panic!(
                        "fan routes cross at {p:?} (rows_below = {rows_below}): \
                         {a1:?}→{b1:?} vs {a2:?}→{b2:?}"
                    );
                }
            }
        }

        // And the lint agrees there is no overlapping collinear pair.
        let report = b.lint();
        assert_eq!(
            report.count(LintKind::OverlappingCollinearWires),
            0,
            "rows_below = {rows_below}: {report}"
        );
    }
}

#[test]
#[should_panic(expected = "strictly monotone")]
fn fan_rejects_a_non_monotone_pin_column() {
    let mut b = Builder::new("t");
    b.fan(
        &[at(50.0, 50.0), at(50.0, 60.0), at(50.0, 55.0)],
        &[mm(70.0), mm(80.0), mm(90.0)],
        mm(90.0),
    );
}

/// Every wire on the sheet, in emission order.
fn wires(b: &Builder) -> Vec<(Vector2I, Vector2I)> {
    b.file
        .items
        .iter()
        .filter_map(|it| match it {
            SchItem::Line(w) if w.common.layer == kicad_sch::SchLayerId::Wire => {
                Some((w.start, w.end))
            }
            _ => None,
        })
        .collect()
}

/// Do two segments cross at a point INTERIOR to both? (Sharing an endpoint, or
/// one ending on the other, is a connection, not a crossing.)
fn proper_crossing(
    p1: Vector2I,
    p2: Vector2I,
    q1: Vector2I,
    q2: Vector2I,
) -> Option<(f64, f64)> {
    let d1 = ((p2.x - p1.x) as i64, (p2.y - p1.y) as i64);
    let d2 = ((q2.x - q1.x) as i64, (q2.y - q1.y) as i64);
    let denom = d1.0 * d2.1 - d1.1 * d2.0;
    if denom == 0 {
        return None;
    }
    let r = ((q1.x - p1.x) as i64, (q1.y - p1.y) as i64);
    let t = r.0 * d2.1 - r.1 * d2.0;
    let u = r.0 * d1.1 - r.1 * d1.0;
    let (t, u, denom) = if denom < 0 { (-t, -u, -denom) } else { (t, u, denom) };
    if t > 0 && t < denom && u > 0 && u < denom {
        Some((t as f64 / denom as f64, u as f64 / denom as f64))
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// R7-06 — text extents, field anchoring, and the vertical-2-pin fallback
// ---------------------------------------------------------------------------

/// `text_width_mm` replaces the hand estimate `2.2 + 0.55 × chars` mm. It must
/// measure the REAL stroke font (the only headless font, so the number is what
/// the SVG draws), grow with the string, and scale with the text height.
#[test]
fn text_width_mm_measures_the_real_stroke_font() {
    let one = text_width_mm("W", DEFAULT_TEXT_MM);
    let ten = text_width_mm("WWWWWWWWWW", DEFAULT_TEXT_MM);
    assert!(one > 0.0 && ten > one * 5.0, "one = {one}, ten = {ten}");
    // Monotone in the string, and proportional in the size.
    assert!(text_width_mm("R10", DEFAULT_TEXT_MM) < text_width_mm("R100", DEFAULT_TEXT_MM));
    let big = text_width_mm("R100", DEFAULT_TEXT_MM * 2.0);
    let small = text_width_mm("R100", DEFAULT_TEXT_MM);
    assert!(
        (big / small - 2.0).abs() < 0.15,
        "doubling the height should roughly double the width: {small} → {big}"
    );
    // An empty string has no ink.
    assert_eq!(text_width_mm("", DEFAULT_TEXT_MM), 0.0);
    // The hand estimate was in the right ballpark but not the right number,
    // which is exactly why it needed a render to check.
    let est = 2.2 + 0.55 * 4.0;
    assert!(
        (text_width_mm("100k", DEFAULT_TEXT_MM) - est).abs() > 0.2,
        "the estimate happens to be exact; pick a different witness"
    );
}

/// `Anchor::Left` puts the LEFT EDGE of the text on the offset, so a stack of
/// fields shares a margin. It is emulated with a half-width shift because only
/// `Center`/`Center` survives a mirror (see `Anchor`'s docs), so the stored
/// justification must stay centred.
#[test]
fn anchor_left_puts_the_texts_left_edge_on_the_offset() {
    let mut b = Builder::new("t");
    define_2pin(&mut b);
    let pos = at(100.0, 100.0);
    b.place_with(
        Place::part("P2", "U1", "100nF", "", 100.0, 100.0)
            .ref_at_anchored(4.0, -1.27, Anchor::Left)
            .value_at_anchored(4.0, 1.27, Anchor::Left),
    );

    let r = field_pos(&b, "U1", FieldT::Reference);
    let v = field_pos(&b, "U1", FieldT::Value);
    // Both centres sit half their own width to the right of x = pos + 4 mm …
    assert_eq!(r.x, pos.x + mm(4.0) + mm(text_width_mm("U1", DEFAULT_TEXT_MM)) / 2);
    assert_eq!(v.x, pos.x + mm(4.0) + mm(text_width_mm("100nF", DEFAULT_TEXT_MM)) / 2);
    // … so the two LEFT EDGES line up, which is the whole point.
    assert!(r.x < v.x, "the longer string must be centred further right");
    assert_eq!(
        r.x - mm(text_width_mm("U1", DEFAULT_TEXT_MM)) / 2,
        v.x - mm(text_width_mm("100nF", DEFAULT_TEXT_MM)) / 2
    );
    // And the stored justification is still the orientation-independent one.
    assert_eq!(field_halign(&b, "U1", FieldT::Reference), GrTextHAlign::Center);
}

/// `fields_beside(Side)` — the commonest override there is, as one call.
#[test]
fn fields_beside_stacks_the_pair_clear_of_the_bbox() {
    let mut b = Builder::new("t");
    // A vertical 2-pin part: body ±1.27 × ±2.54, pins 5.08 mm above/below.
    b.define(
        "VR",
        "R",
        "R",
        &[
            Pin::new("1", "A", 0.0, -5.08, Side::Top, Et::Passive),
            Pin::new("2", "B", 0.0, 5.08, Side::Bottom, Et::Passive),
        ],
        vec![rect(-1.27, -2.54, 1.27, 2.54)],
    );
    let pos = at(100.0, 100.0);
    b.place_with(
        Place::part("VR", "R1", "10k", "", 100.0, 100.0).fields_beside(Side::Right),
    );
    let r = field_pos(&b, "R1", FieldT::Reference);
    let v = field_pos(&b, "R1", FieldT::Value);
    // Left edges aligned, clear of the body-and-pins bbox (x1 = +1.27 mm).
    let left_r = r.x - mm(text_width_mm("R1", DEFAULT_TEXT_MM)) / 2;
    let left_v = v.x - mm(text_width_mm("10k", DEFAULT_TEXT_MM)) / 2;
    assert_eq!(left_r, left_v, "the pair must share a left margin");
    assert!(left_r >= pos.x + mm(1.27), "and clear the body: {left_r}");
    // Reference above Value, and neither on the wire column (x = pos.x).
    assert!(r.y < v.y);
    assert!(left_r > pos.x, "nothing may sit on the wire at x = {}", pos.x);

    // The mirrored side.
    b.place_with(Place::part("VR", "R2", "10k", "", 100.0, 100.0).fields_beside(Side::Left));
    let r = field_pos(&b, "R2", FieldT::Reference);
    assert!(
        r.x + mm(text_width_mm("R2", DEFAULT_TEXT_MM)) / 2 <= pos.x - mm(1.27),
        "Side::Left must put the RIGHT edge clear of the body"
    );
}

/// **R7-06, half two.** The round-5 fallback ("just clear of the body+pins
/// bbox, centred") put the Value squarely ON THE WIRE for a vertical 2-pin
/// part — and a vertical `Device:R` in a series run is the single most common
/// part on a schematic. The wire runs down x = the origin, straight through the
/// old slot at `y = pin + 1.27 mm`.
///
/// Before this fix `Device:R`'s Value landed at exactly `(pos.x, pos.y + 5.08
/// mm)`: on the wire. It must now be beside the body, and specifically stacked
/// with the Reference (whose library offset already puts it beside).
#[test]
fn a_vertical_two_pin_parts_value_goes_beside_the_body_not_onto_the_wire() {
    if !Path::new(DEVICE_LIB).exists() {
        eprintln!("{DEVICE_LIB} not available; skipping");
        return;
    }
    let mut b = Builder::new("t");
    b.load_lib("Device", DEVICE_LIB);
    let pos = at(100.0, 100.0);
    let r = b.place_real("Device:R", "R1", "10k", "", 100.0, 100.0);
    // The series wire: straight down through the origin between the two pins.
    b.wire(r.pin("1"), Vector2I::new(pos.x, pos.y - mm(10.16)));
    b.wire(r.pin("2"), Vector2I::new(pos.x, pos.y + mm(10.16)));

    let v = field_pos(&b, "R1", FieldT::Value);
    assert_ne!(
        v,
        Vector2I::new(pos.x, pos.y + mm(5.08)),
        "this is the old on-the-wire slot"
    );
    assert!(v.x > pos.x, "Value must be BESIDE the body, not under it: {v:?}");
    // Stacked with the Reference, which the library already puts beside.
    let rf = field_pos(&b, "R1", FieldT::Reference);
    assert_eq!(v.x, rf.x, "the pair must share a column: {rf:?} / {v:?}");
    assert!(v.y > rf.y, "Reference above Value");

    // And the lint — which measures the real text box — agrees nothing is on a
    // wire any more.
    let report = b.lint();
    assert_eq!(report.count(LintKind::TextOverWire), 0, "{report}");

    // A HORIZONTAL 2-pin part is untouched: the wire runs sideways, so "below"
    // is still the right slot.
    b.place_real_rot("Device:R", "R2", "10k", "", 100.0, 100.0, Rot::R90, Mirror::None);
    assert!(
        field_pos(&b, "R2", FieldT::Value).y != field_pos(&b, "R2", FieldT::Reference).y
            || field_pos(&b, "R2", FieldT::Value).x != field_pos(&b, "R2", FieldT::Reference).x,
        "the two fields must not coincide"
    );
}

fn field_halign(b: &Builder, refdes: &str, id: FieldT) -> GrTextHAlign {
    for it in &b.file.items {
        if let SchItem::Symbol(s) = it {
            if s.field(FieldT::Reference).map(|f| f.text.text.as_str()) == Some(refdes) {
                return s.field(id).expect("field").text.attrs.halign;
            }
        }
    }
    panic!("no symbol {refdes}");
}
