//! Camera block — OV2640 2 MP DVP camera module (the sensor used on ESP32-CAM).
//!
//! Exposes the standard DVP interface to the rest of the design through the
//! CAM_* signal nets and the +3V3 / GND power rails. SCCB (I²C) bus gets two
//! 4.7k pull-ups to +3V3, the active-low RESET is tied high locally, and the
//! VCC rail is decoupled with 100nF + 10µF.

use crate::builder::*;
use kicad_sch::ElectricalPinType as Et;

pub fn build(b: &mut Builder) {
    // ---- Define the OV2640 module symbol (functional DVP pinout) ----------
    // A tall body; power on top, control/clock on the left, DVP data on the
    // right. Pin numbers are arbitrary-but-unique; the names carry the meaning.
    let body_l = -7.62;
    let body_r = 7.62;
    let body_t = -20.32;
    let body_b = 20.32;

    let pins = vec![
        // Power
        Pin::new("1", "VCC", 0.0, body_t - 2.54, Side::Top, Et::PowerIn),
        Pin::new("2", "GND", 0.0, body_b + 2.54, Side::Bottom, Et::PowerIn),
        // SCCB / I2C (left)
        Pin::new("3", "SIOC/SCL", body_l - 2.54, -15.24, Side::Left, Et::Input),
        Pin::new("4", "SIOD/SDA", body_l - 2.54, -12.70, Side::Left, Et::Bidi),
        // Sync / clocks (left)
        Pin::new("5", "VSYNC", body_l - 2.54, -10.16, Side::Left, Et::Output),
        Pin::new("6", "HREF", body_l - 2.54, -7.62, Side::Left, Et::Output),
        Pin::new("7", "PCLK", body_l - 2.54, -5.08, Side::Left, Et::Output),
        Pin::new("8", "XCLK", body_l - 2.54, -2.54, Side::Left, Et::Input),
        // Control (left)
        Pin::new("9", "RESET", body_l - 2.54, 2.54, Side::Left, Et::Input),
        Pin::new("10", "PWDN", body_l - 2.54, 5.08, Side::Left, Et::Input),
        // DVP data bus (right)
        Pin::new("11", "D0", body_r + 2.54, -17.78, Side::Right, Et::Output),
        Pin::new("12", "D1", body_r + 2.54, -15.24, Side::Right, Et::Output),
        Pin::new("13", "D2", body_r + 2.54, -12.70, Side::Right, Et::Output),
        Pin::new("14", "D3", body_r + 2.54, -10.16, Side::Right, Et::Output),
        Pin::new("15", "D4", body_r + 2.54, -7.62, Side::Right, Et::Output),
        Pin::new("16", "D5", body_r + 2.54, -5.08, Side::Right, Et::Output),
        Pin::new("17", "D6", body_r + 2.54, -2.54, Side::Right, Et::Output),
        Pin::new("18", "D7", body_r + 2.54, 0.0, Side::Right, Et::Output),
    ];

    b.define(
        "OV2640",
        "OV2640",
        "U",
        &pins,
        vec![rect(body_l, body_t, body_r, body_b)],
    );

    // ---- Place the module ------------------------------------------------
    // Fields out to the RIGHT of the body corners: the default above/below
    // placement landed the Reference on the VCC stub wire and the Value on the
    // GND stub wire (both run straight out of the body's vertical centreline).
    let u = b.place_with(
        Place::part(
            "OV2640",
            "U4",
            "OV2640",
            "PinHeader_1x18_P2.54mm_Vertical",
            290.0,
            65.0,
        )
        .ref_at_anchored(12.7, -22.86, Anchor::Left)
        .value_at_anchored(12.7, 24.13, Anchor::Left),
    );

    // ---- Power -----------------------------------------------------------
    b.power("+3V3", u.pin("1")); // VCC
    b.power("GND", u.pin("2")); // GND

    // ---- SCCB / I2C ------------------------------------------------------
    b.net("CAM_SCL", &[u.pin("3")]); // SIOC
    b.net("CAM_SDA", &[u.pin("4")]); // SIOD

    // ---- Sync / clocks ---------------------------------------------------
    b.net("CAM_VSYNC", &[u.pin("5")]);
    b.net("CAM_HREF", &[u.pin("6")]);
    b.net("CAM_PCLK", &[u.pin("7")]);
    b.net("CAM_XCLK", &[u.pin("8")]);

    // ---- Control ---------------------------------------------------------
    // Active-low RESET held inactive (high) locally — not on the net contract.
    b.power("+3V3", u.pin("9"));
    b.net("CAM_PWDN", &[u.pin("10")]);

    // ---- DVP data bus ----------------------------------------------------
    b.net("CAM_D0", &[u.pin("11")]);
    b.net("CAM_D1", &[u.pin("12")]);
    b.net("CAM_D2", &[u.pin("13")]);
    b.net("CAM_D3", &[u.pin("14")]);
    b.net("CAM_D4", &[u.pin("15")]);
    b.net("CAM_D5", &[u.pin("16")]);
    b.net("CAM_D6", &[u.pin("17")]);
    b.net("CAM_D7", &[u.pin("18")]);

    // ---- SCCB pull-ups (4.7k to +3V3) ------------------------------------
    let r_sda = b.place("R", "R10", "4.7k", "R_0402_1005Metric", 268.0, 40.0);
    b.net("CAM_SDA", &[r_sda.pin("1")]);
    b.power("+3V3", r_sda.pin("2"));

    // One row up: on y=40 its +3V3 glyph stood 1.27 mm from U4's own +3V3
    // glyph and the two bodies overlapped.
    let r_scl = b.place("R", "R11", "4.7k", "R_0402_1005Metric", 282.0, 32.0);
    b.net("CAM_SCL", &[r_scl.pin("1")]);
    b.power("+3V3", r_scl.pin("2"));

    // ---- VCC decoupling (100nF + 10µF across +3V3 / GND) -----------------
    let c1 = b.place("C", "C20", "100nF", "C_0402_1005Metric", 318.0, 40.0);
    b.power("+3V3", c1.pin("1"));
    b.power("GND", c1.pin("2"));

    let c2 = b.place("C", "C21", "10uF", "C_0805_2012Metric", 332.0, 40.0);
    b.power("+3V3", c2.pin("1"));
    b.power("GND", c2.pin("2"));
}

/// Camera block, FFC variant — the OV2640 module attaches through a real
/// 24-pin 0.5 mm FFC/FPC connector (JLCPCB part C11057, JUSHUO
/// AFC07-S24FCC-00) instead of the 1×18 header placeholder. The connector
/// (J on the board) exposes the OV2640 DVP/SCCB bus on its ribbon contacts.
///
/// Pin/pad map (symbol pin number == FFC pad number, so pcbr's exact
/// pin→pad match lands every net on a real contact). Pads 1..18 carry the 18
/// functional OV2640 signals; pads 19..24 are unused; pads 25/26 are the
/// connector's mechanical shield tabs (tied to GND):
///
/// ```text
///  1  +3V3        7  PCLK        13 D4          (19..24 unused)
///  2  GND         8  XCLK        14 D5          25 SHIELD -> GND
///  3  SIOC/SCL    9  D0          15 D6          26 SHIELD -> GND
///  4  SIOD/SDA   10  D1          16 D7
///  5  VSYNC      11  D2          17 RESET -> 3V3 (held inactive)
///  6  HREF       12  D3          18 PWDN
/// ```
///
/// Same external net contract as [`build`] (CAM_* nets + the 4.7k SCCB
/// pull-ups + VCC decoupling); only U4's symbol/footprint changes from an
/// 18-pin header to the 24-pad FFC connector.
pub fn build_ffc(b: &mut Builder) {
    // ---- 24-pad FFC connector symbol (a tall body; pad numbers match the
    // C11057 footprint's pads 1..24, mechanical shield 25/26). The names carry
    // the OV2640 signal meaning per the map above.
    let body_l = -7.62;
    let body_r = 7.62;
    let body_t = -32.0;
    let body_b = 4.0;

    // (pad number, name, side, electrical type, local y). Left side = control/
    // clock + power; right side = DVP data. Shield tabs exit the bottom.
    let lx = body_l - 2.54;
    let rx = body_r + 2.54;
    let row = |i: f64| body_t + 4.0 + i * 2.54; // top-anchored row

    // REAL OV2640 24-pin DVP flex pinout (OmniVision "OV2640 Camera Module
    // Hardware Application Notes" Rev 1.04, the "DV2640 FLEX 24" connector).
    // Pad numbers are the physical FPC pins 1..24 (= C11057 footprint pads),
    // shield tabs 25/26. Left column = pads 1..12, right = 13..24; the symbol
    // x/y are cosmetic — only the pad NUMBERS matter for the netlist/footprint.
    let pins = vec![
        Pin::new("1", "STROBE", lx, row(0.0), Side::Left, Et::Nc), // LED flash, unused
        Pin::new("2", "AGND", lx, row(1.0), Side::Left, Et::PowerIn),
        Pin::new("3", "SIOD/SDA", lx, row(2.0), Side::Left, Et::Bidi),
        Pin::new("4", "AVDD", lx, row(3.0), Side::Left, Et::PowerIn),
        Pin::new("5", "SIOC/SCL", lx, row(4.0), Side::Left, Et::Input),
        Pin::new("6", "RESETB", lx, row(5.0), Side::Left, Et::Input),
        Pin::new("7", "VSYNC", lx, row(6.0), Side::Left, Et::Output),
        Pin::new("8", "PWDN", lx, row(7.0), Side::Left, Et::Input),
        Pin::new("9", "HREF", lx, row(8.0), Side::Left, Et::Output),
        Pin::new("10", "DVDD", lx, row(9.0), Side::Left, Et::PowerIn),
        Pin::new("11", "DOVDD", lx, row(10.0), Side::Left, Et::PowerIn),
        Pin::new("12", "D7", lx, row(11.0), Side::Left, Et::Output), // Y9 (MSB)
        Pin::new("13", "XCLK", rx, row(0.0), Side::Right, Et::Input),
        Pin::new("14", "D6", rx, row(1.0), Side::Right, Et::Output), // Y8
        Pin::new("15", "DGND", rx, row(2.0), Side::Right, Et::PowerIn),
        Pin::new("16", "D5", rx, row(3.0), Side::Right, Et::Output), // Y7
        Pin::new("17", "PCLK", rx, row(4.0), Side::Right, Et::Output),
        Pin::new("18", "D4", rx, row(5.0), Side::Right, Et::Output), // Y6
        Pin::new("19", "D0", rx, row(6.0), Side::Right, Et::Output), // Y2 (LSB)
        Pin::new("20", "D3", rx, row(7.0), Side::Right, Et::Output), // Y5
        Pin::new("21", "D1", rx, row(8.0), Side::Right, Et::Output), // Y3
        Pin::new("22", "D2", rx, row(9.0), Side::Right, Et::Output), // Y4
        Pin::new("23", "DATA1", rx, row(10.0), Side::Right, Et::Nc), // Y1, unused (8-bit)
        Pin::new("24", "DATA0", rx, row(11.0), Side::Right, Et::Nc), // Y0, unused (8-bit)
        // Mechanical shield tabs (bottom) — tied to GND.
        Pin::new("25", "SHIELD", -2.54, body_b + 2.54, Side::Bottom, Et::PowerIn),
        Pin::new("26", "SHIELD", 2.54, body_b + 2.54, Side::Bottom, Et::PowerIn),
    ];

    b.define(
        "OV2640_FFC24",
        "OV2640",
        "J",
        &pins,
        vec![rect(body_l, body_t, body_r, body_b)],
    );

    // ---- Place the FFC connector (J3 after collision renumbering) --------
    let u = b.place(
        "OV2640_FFC24",
        "U4",
        "OV2640",
        "FPC-SMD_AFC07-S24FCC-00",
        290.0,
        70.0,
    );

    // ---- Power / ground (real OV2640 flex pinout) ------------------------
    // AVDD(4)/DVDD(10) are the sensor analog/core rails (2.8 V / 1.3 V on the
    // bare die); a real OV2640 *module* regulates them on-board from 3.3 V, so
    // we feed +3V3 to all three power pins (DOVDD(11) is the 1.8–3.0 V IO rail).
    b.power("+3V3", u.pin("4")); // AVDD
    b.power("+3V3", u.pin("10")); // DVDD
    b.power("+3V3", u.pin("11")); // DOVDD
    b.power("GND", u.pin("2")); // AGND
    b.power("GND", u.pin("15")); // DGND
    b.power("GND", u.pin("25")); // shield
    b.power("GND", u.pin("26")); // shield
    // Active-low RESETB held inactive (high) locally (ESP32 drives no reset net).
    b.power("+3V3", u.pin("6"));
    // pins 1 (STROBE), 23 (DATA1), 24 (DATA0) — unused in 8-bit DVP: left NC.

    // ---- SCCB / I2C ------------------------------------------------------
    b.net("CAM_SDA", &[u.pin("3")]); // SIO_D
    b.net("CAM_SCL", &[u.pin("5")]); // SIO_C

    // ---- Sync / clocks ---------------------------------------------------
    b.net("CAM_VSYNC", &[u.pin("7")]);
    b.net("CAM_HREF", &[u.pin("9")]);
    b.net("CAM_PCLK", &[u.pin("17")]);
    b.net("CAM_XCLK", &[u.pin("13")]);

    // ---- Control ---------------------------------------------------------
    b.net("CAM_PWDN", &[u.pin("8")]);

    // ---- DVP data bus (8-bit = camera Y9..Y2, D9:MSB .. D2:LSB) ----------
    b.net("CAM_D7", &[u.pin("12")]); // Y9
    b.net("CAM_D6", &[u.pin("14")]); // Y8
    b.net("CAM_D5", &[u.pin("16")]); // Y7
    b.net("CAM_D4", &[u.pin("18")]); // Y6
    b.net("CAM_D3", &[u.pin("20")]); // Y5
    b.net("CAM_D2", &[u.pin("22")]); // Y4
    b.net("CAM_D1", &[u.pin("21")]); // Y3
    b.net("CAM_D0", &[u.pin("19")]); // Y2

    // ---- SCCB pull-ups (4.7k to +3V3) ------------------------------------
    let r_sda = b.place("R", "R10", "4.7k", "R_0402_1005Metric", 268.0, 40.0);
    b.net("CAM_SDA", &[r_sda.pin("1")]);
    b.power("+3V3", r_sda.pin("2"));

    let r_scl = b.place("R", "R11", "4.7k", "R_0402_1005Metric", 282.0, 40.0);
    b.net("CAM_SCL", &[r_scl.pin("1")]);
    b.power("+3V3", r_scl.pin("2"));

    // ---- VCC decoupling (100nF + 10µF across +3V3 / GND) -----------------
    let c1 = b.place("C", "C20", "100nF", "C_0402_1005Metric", 312.0, 40.0);
    b.power("+3V3", c1.pin("1"));
    b.power("GND", c1.pin("2"));

    let c2 = b.place("C", "C21", "10uF", "C_0805_2012Metric", 326.0, 40.0);
    b.power("+3V3", c2.pin("1"));
    b.power("GND", c2.pin("2"));
}
