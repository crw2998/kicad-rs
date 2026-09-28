//! microSD storage block of the 12 V trail-camera schematic.
//!
//! A real push-push microSD (TF) socket wired for 4-bit SD_MMC:
//!   * VDD on +3V3 (decoupled with 100nF + 10µF), VSS + shield on GND,
//!   * CLK/CMD/DAT0..DAT3 on the SD_* contract nets,
//!   * SD-spec 47 k pull-ups on CMD and DAT0..DAT3 to +3V3.
//!
//! Footprint is a standard JLCPCB-orderable push-push microSD connector
//! (e.g. Hanron / Molex 1041930811-style 8+2 land pattern).

use crate::builder::*;
use kicad_sch::ElectricalPinType as Et;

pub fn build(b: &mut Builder) {
    // ---- microSD push-push socket symbol -----------------------------------
    // Standard microSD / TF pinout (pin number -> name). Signal pins exit on
    // the right (Side::Right), power on the left (Side::Left), shield tabs on the bottom.
    // Body spans local x [-10, 10], y [-12, 12]; pins sit on the edges.
    b.define(
        "uSD_Socket",
        "microSD",
        "J",
        &[
            // Signal/data pins on the right edge.
            Pin::new("1", "DAT2", 12.7, -10.16, Side::Right, Et::Bidi),
            Pin::new("2", "CD/DAT3", 12.7, -7.62, Side::Right, Et::Bidi),
            Pin::new("3", "CMD", 12.7, -5.08, Side::Right, Et::Bidi),
            Pin::new("5", "CLK", 12.7, -2.54, Side::Right, Et::Input),
            Pin::new("7", "DAT0", 12.7, 2.54, Side::Right, Et::Bidi),
            Pin::new("8", "DAT1", 12.7, 5.08, Side::Right, Et::Bidi),
            // Power pins on the left edge.
            Pin::new("4", "VDD", -12.7, -10.16, Side::Left, Et::PowerIn),
            Pin::new("6", "VSS", -12.7, 10.16, Side::Left, Et::PowerIn),
            // Shell / shield tabs (mechanical, tied to GND).
            Pin::new("9", "SHIELD", -5.08, 14.0, Side::Bottom, Et::PowerIn),
            Pin::new("10", "SHIELD", 5.08, 14.0, Side::Bottom, Et::PowerIn),
        ],
        vec![rect(-10.16, -12.7, 10.16, 12.7)],
    );

    // ---- place the socket --------------------------------------------------
    let j = b.place(
        "uSD_Socket",
        "J1",
        "microSD",
        "microSD_HC_Hirose_DM3AT-SF-PEJM5",
        300.0,
        165.0,
    );

    // ---- power: VDD on +3V3, VSS + shields on GND --------------------------
    b.power("+3V3", j.pin("4"));
    b.power("GND", j.pin("6"));
    b.power("GND", j.pin("9"));
    b.power("GND", j.pin("10"));

    // ---- SD bus signal nets (exact NET CONTRACT strings) -------------------
    b.net("SD_CLK", &[j.pin("5")]);
    b.net("SD_CMD", &[j.pin("3")]);
    b.net("SD_D0", &[j.pin("7")]); // DAT0
    b.net("SD_D1", &[j.pin("8")]); // DAT1
    b.net("SD_D2", &[j.pin("1")]); // DAT2
    b.net("SD_D3", &[j.pin("2")]); // CD/DAT3

    // ---- SD-spec 47 k pull-ups to +3V3 -------------------------------------
    // Each resistor: pin 1 -> SD_* net, pin 2 -> +3V3. Spread origins >= 12 mm.
    let pullups = [
        ("R20", "SD_CMD", 270.0, 135.0),
        ("R21", "SD_D0", 285.0, 135.0),
        ("R22", "SD_D1", 300.0, 135.0),
        ("R23", "SD_D2", 315.0, 135.0),
        ("R24", "SD_D3", 330.0, 135.0),
    ];
    for (refdes, net, x, y) in pullups {
        // Fields BELOW the body: a horizontal part's Reference defaults ABOVE
        // it, and a label's text also sits above its wire, so the pull-up's
        // designator printed on top of the SD_* net name it pulls up.
        let r = b.place_with(
            Place::part("R", refdes, "47k", "R_0402_1005Metric", x, y)
                .fields_beside(Side::Bottom),
        );
        b.net(net, &[r.pin("1")]);
        b.power("+3V3", r.pin("2"));
    }

    // ---- VDD decoupling: 100nF + 10µF across +3V3 / GND --------------------
    let c1 = b.place("C", "C20", "100nF", "C_0402_1005Metric", 270.0, 196.0);
    b.power("+3V3", c1.pin("1"));
    b.power("GND", c1.pin("2"));

    let c2 = b.place("C", "C21", "10uF", "C_0805_2012Metric", 285.0, 196.0);
    b.power("+3V3", c2.pin("1"));
    b.power("GND", c2.pin("2"));

    b.text(at(262.0, 215.0), "microSD 4-bit SD_MMC storage");
}
