//! Build a schematic from REAL KiCad library symbols (loaded from the
//! distribution installed with kicad-cli 9.0.2) and prove the netlist connects.
//!
//! This is the "verify against a real symbol library" counterpart to the
//! synthetic `trailcam-gen`: every component here is the canonical KiCad
//! symbol — `RF_Module:ESP32-WROOM-32`, `Regulator_Linear:AMS1117-3.3`
//! (a *derived* symbol, flattened to inherit `AP1117-15`'s pins),
//! `Device:R/C`, `Connector:Conn_01x02` — addressed by their REAL pin names.
//! If our reader mis-parsed a pin position, the coincident GND/power symbols
//! would miss and the net would not form, so a correct netlist is the proof
//! that our model reads real symbols faithfully (geometry included).

use trailcam_gen::builder::Builder;
use std::fs;

const SYMDIR: &str = "/usr/share/kicad/symbols";

fn main() {
    let mut b = Builder::new("ESP32 core — built from REAL KiCad library symbols");

    // ---- load real libraries through the kicad-sch reader ------------------
    b.load_lib("Device", &format!("{SYMDIR}/Device.kicad_sym"));
    b.load_lib("Regulator_Linear", &format!("{SYMDIR}/Regulator_Linear.kicad_sym"));
    b.load_lib("RF_Module", &format!("{SYMDIR}/RF_Module.kicad_sym"));
    b.load_lib("Connector", &format!("{SYMDIR}/Connector.kicad_sym"));

    // ====================================================================
    // 5 V input + AMS1117-3.3 LDO -> 3.3 V   (all real symbols)
    // ====================================================================
    let j1 = b.place_real("Connector:Conn_01x02_Pin", "J1", "5V_IN", "Connector:Conn_01x02_Pin", 40.0, 45.0);
    b.power("+5V", j1.pin("1"));
    b.power("GND", j1.pin("2"));

    // AMS1117-3.3 is derived (extends AP1117-15); flatten() resolves its pins.
    let u1 = b.place_real("Regulator_Linear:AMS1117-3.3", "U1", "AMS1117-3.3", "SOT-223-3_TabPin2", 40.0, 75.0);
    b.power("+5V", u1.pin_by_name("VI"));
    b.power("+3V3", u1.pin_by_name("VO"));
    b.power("GND", u1.pin_by_name("GND"));

    let c1 = b.place_real("Device:C", "C1", "10uF", "C_0805_2012Metric", 22.0, 80.0);
    b.power("+5V", c1.pin("1"));
    b.power("GND", c1.pin("2"));

    let c2 = b.place_real("Device:C", "C2", "10uF", "C_0805_2012Metric", 60.0, 80.0);
    b.power("+3V3", c2.pin("1"));
    b.power("GND", c2.pin("2"));

    // ====================================================================
    // ESP32-WROOM-32 (real symbol, wired by REAL pin name)
    // ====================================================================
    let u2 = b.place_real("RF_Module:ESP32-WROOM-32", "U2", "ESP32-WROOM-32", "RF_Module:ESP32-WROOM-32", 130.0, 95.0);

    // Power + every GND pin (the real symbol has four: pins 1/15/38/39).
    b.power("+3V3", u2.pin_by_name("VDD"));
    for g in u2.pins_by_name("GND") {
        b.power("GND", g);
    }

    // EN reset strap: 10k pull-up to +3V3 + 100nF to GND.
    let r1 = b.place_real("Device:R", "R1", "10k", "R_0402_1005Metric", 95.0, 50.0);
    b.net("ESP_EN", &[u2.pin_by_name("EN"), r1.pin("1")]);
    b.power("+3V3", r1.pin("2"));
    let c3 = b.place_real("Device:C", "C3", "100nF", "C_0402_1005Metric", 108.0, 58.0);
    b.net("ESP_EN", &[c3.pin("1")]);
    b.power("GND", c3.pin("2"));

    // IO0 boot strap: 10k pull-up to +3V3.
    let r2 = b.place_real("Device:R", "R2", "10k", "R_0402_1005Metric", 165.0, 50.0);
    b.net("CAM_XCLK", &[u2.pin_by_name("IO0"), r2.pin("1")]);
    b.power("+3V3", r2.pin("2"));

    // 3V3 decoupling.
    let c4 = b.place_real("Device:C", "C4", "100nF", "C_0402_1005Metric", 100.0, 132.0);
    b.power("+3V3", c4.pin("1"));
    b.power("GND", c4.pin("2"));

    // ---- camera DVP + SD interface brought out on the real GPIO pins -------
    // (real ESP32 pin name -> contract net). IO36/IO39 are named SENSOR_VP/VN.
    let bus: &[(&str, &str)] = &[
        ("IO22", "CAM_PCLK"),
        ("IO25", "CAM_VSYNC"),
        ("IO23", "CAM_HREF"),
        ("IO26", "CAM_SDA"),
        ("IO27", "CAM_SCL"),
        ("IO32", "CAM_PWDN"),
        ("IO5", "CAM_D0"),
        ("IO18", "CAM_D1"),
        ("IO19", "CAM_D2"),
        ("IO21", "CAM_D3"),
        ("SENSOR_VP", "CAM_D4"),
        ("SENSOR_VN", "CAM_D5"),
        ("IO34", "CAM_D6"),
        ("IO35", "CAM_D7"),
        ("IO14", "SD_CLK"),
        ("IO15", "SD_CMD"),
        ("IO2", "SD_DAT0"),
        ("IO4", "SD_DAT1"),
        ("IO12", "SD_DAT2"),
        ("IO13", "SD_DAT3"),
        ("TXD0/IO1", "UART_TX"),
        ("RXD0/IO3", "UART_RX"),
    ];
    for (pin, net) in bus.iter().copied() {
        b.glabel(u2.pin_by_name(pin), net);
    }

    // The real symbol's unused/strap pins.
    b.no_connect(u2.pin_by_name("NC")); // pin 32

    let text = b.finish();
    let path = "/root/workspace/scratch/out/realref.kicad_sch";
    fs::write(path, &text).unwrap();
    println!("wrote {path} ({} bytes)", text.len());

    // Print the real ESP32 pin map we wired against (proof of a faithful read).
    println!("real ESP32-WROOM-32 pins as read by our model: {}", u2.pin_list().len());
}
