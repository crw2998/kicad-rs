//! Visual check for orientation-aware placement (A1), field placement (A2)
//! and body-side pin semantics (D1).
//!
//! ```sh
//! cargo run -p trailcam-gen --bin orient_demo -- /tmp/orient
//! kicad-cli-rs sch export svg --output /tmp/orient /tmp/orient/orient_demo.kicad_sch
//! ```
//!
//! Every row is one thing to look at:
//!   1. `Device:R` at R0/R90/R180/R270 and mirrored — pin ends and the
//!      Reference/Value text must follow the body round.
//!   2. `Device:D` — R90 must put the cathode bar on TOP.
//!   3. A custom IC with pins on all four sides — every pin line must point
//!      INTO the body and every pin name must be inside it.
//!   4. Rotated parts with `glabel` / `power` stubs — the stub must leave the
//!      pin outwards, and the power glyph must be drawn (not bare text).
//!   5. Explicit `.ref_at()` / `.value_at()` overrides on a mirrored part.

use std::path::PathBuf;

use kicad_sch::ElectricalPinType as Et;
use trailcam_gen::builder::*;

const DEVICE_LIB: &str = "/usr/share/kicad/symbols/Device.kicad_sym";

fn main() {
    let dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "/tmp/orient".to_string()),
    );

    let mut b = Builder::new("orientation / field-placement demo");
    b.file.paper.set_type_by_name("A3", false);
    b.load_lib("Device", DEVICE_LIB);

    // A custom IC with pins on all four body faces (D1).
    b.define(
        "IC4",
        "IC4",
        "U",
        &[
            Pin::new("1", "IN", -12.7, -2.54, Side::Left, Et::Input),
            Pin::new("2", "EN", -12.7, 2.54, Side::Left, Et::Input),
            Pin::new("3", "OUT", 12.7, -2.54, Side::Right, Et::Output),
            Pin::new("4", "FB", 12.7, 2.54, Side::Right, Et::Input),
            Pin::new("5", "VCC", 0.0, -10.16, Side::Top, Et::PowerIn),
            Pin::new("6", "GND", 0.0, 10.16, Side::Bottom, Et::PowerIn),
        ],
        vec![rect(-7.62, -7.62, 7.62, 7.62)],
    );

    // ---- row 1: Device:R in every orientation ----------------------------
    b.text(at(20.0, 30.0), "row 1: Device:R  R0 / R90 / R180 / R270 / R0+MirrorY");
    for (i, (rot, mir, label)) in [
        (Rot::R0, Mirror::None, "R0"),
        (Rot::R90, Mirror::None, "R90"),
        (Rot::R180, Mirror::None, "R180"),
        (Rot::R270, Mirror::None, "R270"),
        (Rot::R0, Mirror::Y, "MirrorY"),
    ]
    .iter()
    .enumerate()
    {
        let x = 40.0 + 30.0 * i as f64;
        b.text(at(x - 6.0, 36.0), label);
        let r = b.place_real_rot("Device:R", "R1", "10k", "", x, 45.0, *rot, *mir);
        // A label on each end proves the pin points rotate with the body.
        b.glabel(r.pin("1"), &format!("R_{label}_1"));
        b.glabel(r.pin("2"), &format!("R_{label}_2"));
    }

    // ---- row 2: Device:D — which rotation puts the cathode up? -----------
    b.text(at(20.0, 70.0), "row 2: Device:D  R0 / R90 (cathode UP) / R270 (cathode DOWN)");
    for (i, (rot, label)) in [(Rot::R0, "R0"), (Rot::R90, "R90"), (Rot::R270, "R270")]
        .iter()
        .enumerate()
    {
        let x = 40.0 + 30.0 * i as f64;
        b.text(at(x - 6.0, 76.0), label);
        let d = b.place_real_rot("Device:D", "D1", "1N4148", "", x, 85.0, *rot, Mirror::None);
        b.glabel(d.pin("1"), &format!("A_{label}"));
        b.glabel(d.pin("2"), &format!("K_{label}"));
    }
    // Same part mirrored, to check the field text stays readable.
    b.text(at(130.0, 76.0), "R90+MirrorY");
    b.place_real_rot("Device:D", "D1", "1N4148", "", 140.0, 85.0, Rot::R90, Mirror::Y);

    // ---- row 3: custom IC, pins on four faces (D1) -----------------------
    b.text(at(20.0, 110.0), "row 3: custom IC — every pin line must point INTO the body");
    let u1 = b.place("IC4", "U1", "IC4", "", 50.0, 130.0);
    b.glabel(u1.pin("1"), "IN_A");
    b.glabel(u1.pin("3"), "OUT_A");
    b.power("+3V3", u1.pin("5"));
    b.power("GND", u1.pin("6"));

    let u2 = b.place_rot("IC4", "U2", "IC4", "", 110.0, 130.0, Rot::R90, Mirror::None);
    b.glabel(u2.pin("1"), "IN_B");
    b.glabel(u2.pin("3"), "OUT_B");
    b.power("+3V3", u2.pin("5"));
    b.power("GND", u2.pin("6"));

    let u3 = b.place_rot("IC4", "U3", "IC4", "", 170.0, 130.0, Rot::R0, Mirror::Y);
    b.glabel(u3.pin("1"), "IN_C");
    b.glabel(u3.pin("3"), "OUT_C");
    b.power("+3V3", u3.pin("5"));
    b.power("GND", u3.pin("6"));

    // ---- row 4: explicit field overrides ---------------------------------
    b.text(at(20.0, 165.0), "row 4: explicit .ref_at()/.value_at() on rotated + mirrored parts");
    for (i, (rot, mir, label)) in [
        (Rot::R90, Mirror::None, "R90"),
        (Rot::R270, Mirror::None, "R270"),
        (Rot::R0, Mirror::Y, "MirrorY"),
    ]
    .iter()
    .enumerate()
    {
        let x = 45.0 + 35.0 * i as f64;
        b.text(at(x - 8.0, 171.0), label);
        let c = b.place_with(
            Place::real("Device:C", "C1", "100nF", "", x, 185.0)
                .rot(*rot)
                .mirror(*mir)
                .ref_at(-7.0, 0.0)
                .value_at(7.0, 0.0),
        );
        b.power("GND", c.pin("2"));
        b.glabel(c.pin("1"), &format!("C_{label}"));
    }

    let path = b.save(&dir, "orient_demo").expect("save");
    println!("wrote {}", path.display());
}
