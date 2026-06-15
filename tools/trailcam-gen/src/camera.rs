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
        Pin::new("1", "VCC", 0.0, body_t - 2.54, Dir::U, Et::PowerIn),
        Pin::new("2", "GND", 0.0, body_b + 2.54, Dir::D, Et::PowerIn),
        // SCCB / I2C (left)
        Pin::new("3", "SIOC/SCL", body_l - 2.54, -15.24, Dir::L, Et::Input),
        Pin::new("4", "SIOD/SDA", body_l - 2.54, -12.70, Dir::L, Et::Bidi),
        // Sync / clocks (left)
        Pin::new("5", "VSYNC", body_l - 2.54, -10.16, Dir::L, Et::Output),
        Pin::new("6", "HREF", body_l - 2.54, -7.62, Dir::L, Et::Output),
        Pin::new("7", "PCLK", body_l - 2.54, -5.08, Dir::L, Et::Output),
        Pin::new("8", "XCLK", body_l - 2.54, -2.54, Dir::L, Et::Input),
        // Control (left)
        Pin::new("9", "RESET", body_l - 2.54, 2.54, Dir::L, Et::Input),
        Pin::new("10", "PWDN", body_l - 2.54, 5.08, Dir::L, Et::Input),
        // DVP data bus (right)
        Pin::new("11", "D0", body_r + 2.54, -17.78, Dir::R, Et::Output),
        Pin::new("12", "D1", body_r + 2.54, -15.24, Dir::R, Et::Output),
        Pin::new("13", "D2", body_r + 2.54, -12.70, Dir::R, Et::Output),
        Pin::new("14", "D3", body_r + 2.54, -10.16, Dir::R, Et::Output),
        Pin::new("15", "D4", body_r + 2.54, -7.62, Dir::R, Et::Output),
        Pin::new("16", "D5", body_r + 2.54, -5.08, Dir::R, Et::Output),
        Pin::new("17", "D6", body_r + 2.54, -2.54, Dir::R, Et::Output),
        Pin::new("18", "D7", body_r + 2.54, 0.0, Dir::R, Et::Output),
    ];

    b.define(
        "OV2640",
        "OV2640",
        "U",
        &pins,
        vec![rect(body_l, body_t, body_r, body_b)],
    );

    // ---- Place the module ------------------------------------------------
    let u = b.place(
        "OV2640",
        "U4",
        "OV2640",
        "Connector_Camera:DCMI_8bit_2.54mm",
        290.0,
        65.0,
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
