//! ESP32-WROOM-32 MCU block of the 12 V trail-camera schematic.
//!
//! Builds around a real JLCPCB-orderable ESP32-WROOM-32 (or -32E) 38-pin
//! module. Provides:
//!   * +3V3 supply + decoupling (100nF on pin 2 + 10µF bulk),
//!   * EN reset strap (10k pull-up + 100nF + reset push button),
//!   * IO0 boot strap (10k pull-up + boot push button), IO0 also = CAM_XCLK,
//!   * the camera DVP/SCCB bus and microSD bus contract nets,
//!   * UART0 (IO1/IO3) brought out as global labels for programming,
//!   * internal-flash pins (IO6..IO11) and unused IOs marked no-connect.

use crate::builder::*;
use kicad_sch::ElectricalPinType as Et;

pub fn build(b: &mut Builder) {
    // ---- ESP32-WROOM-32 library symbol: tall rectangle, pins down both sides.
    // Local coords: body centered on x=0. Left pins 1..=19 (top->bottom),
    // right pins 20..=38 (top->bottom). 2.54 mm pitch so nothing overlaps.
    let pitch = 2.54_f64;
    let top = 24.0_f64; // y of pin 1 (left) / pin 20 (right)
    let half_w = 7.62_f64; // half body width (x of body edge)

    // Helper closures to compute local pin coordinates.
    // Left side: pin stub points Left, sits to the left of the body.
    let left_y = |idx: usize| top - (idx as f64) * pitch; // idx 0-based
    // Right side: pin stub points Right, sits to the right of the body.
    let right_y = |idx: usize| top - (idx as f64) * pitch;

    let lx = -(half_w + 2.54); // x of left pin connection ends -> stub points L from body edge
    let rx = half_w + 2.54;

    // Body extends a touch beyond the pin rows.
    let body_top = top + pitch;
    let body_bot = top - (18.0) * pitch - pitch;

    // (number, name, side, electrical type). side: 'L' or 'R'.
    // Left side: pins 1..19 ; Right side: pins 20..38.
    let pins_spec: &[(&str, &str, char, Et)] = &[
        // ---- left column, top to bottom ----
        ("1", "GND", 'L', Et::PowerIn),
        ("2", "3V3", 'L', Et::PowerIn),
        ("3", "EN", 'L', Et::Input),
        ("4", "IO36", 'L', Et::Bidi),
        ("5", "IO39", 'L', Et::Bidi),
        ("6", "IO34", 'L', Et::Bidi),
        ("7", "IO35", 'L', Et::Bidi),
        ("8", "IO32", 'L', Et::Bidi),
        ("9", "IO33", 'L', Et::Bidi),
        ("10", "IO25", 'L', Et::Bidi),
        ("11", "IO26", 'L', Et::Bidi),
        ("12", "IO27", 'L', Et::Bidi),
        ("13", "IO14", 'L', Et::Bidi),
        ("14", "IO12", 'L', Et::Bidi),
        ("15", "GND", 'L', Et::PowerIn),
        ("16", "IO13", 'L', Et::Bidi),
        ("17", "IO9", 'L', Et::Bidi),
        ("18", "IO10", 'L', Et::Bidi),
        ("19", "IO11", 'L', Et::Bidi),
        // ---- right column, top to bottom ----
        ("20", "IO6", 'R', Et::Bidi),
        ("21", "IO7", 'R', Et::Bidi),
        ("22", "IO8", 'R', Et::Bidi),
        ("23", "IO15", 'R', Et::Bidi),
        ("24", "IO2", 'R', Et::Bidi),
        ("25", "IO0", 'R', Et::Bidi),
        ("26", "IO4", 'R', Et::Bidi),
        ("27", "IO16", 'R', Et::Bidi),
        ("28", "IO17", 'R', Et::Bidi),
        ("29", "IO5", 'R', Et::Bidi),
        ("30", "IO18", 'R', Et::Bidi),
        ("31", "IO19", 'R', Et::Bidi),
        ("32", "IO21", 'R', Et::Bidi),
        ("33", "IO3", 'R', Et::Bidi),
        ("34", "IO1", 'R', Et::Bidi),
        ("35", "IO22", 'R', Et::Bidi),
        ("36", "IO23", 'R', Et::Bidi),
        ("37", "GND", 'R', Et::PowerIn),
        ("38", "GND", 'R', Et::PowerIn),
    ];

    let mut pins: Vec<Pin> = Vec::with_capacity(pins_spec.len());
    let mut li = 0usize; // left index
    let mut ri = 0usize; // right index
    for (num, name, side, typ) in pins_spec.iter().copied() {
        let pin = if side == 'L' {
            let y = left_y(li);
            li += 1;
            Pin::new(num, name, lx, y, Side::Left, typ)
        } else {
            let y = right_y(ri);
            ri += 1;
            Pin::new(num, name, rx, y, Side::Right, typ)
        };
        pins.push(pin);
    }

    b.define(
        "ESP32-WROOM-32",
        "ESP32-WROOM-32",
        "U",
        &pins,
        vec![rect(-half_w, body_bot, half_w, body_top)],
    );

    // ---- place the module ----
    // esp32 region: x 150-230, y 30-160. Origin at center of a tall part.
    let u = b.place(
        "ESP32-WROOM-32",
        "U1",
        "ESP32-WROOM-32",
        "RF_Module:ESP32-WROOM-32",
        185.0,
        95.0,
    );

    // ---- power & ground ----
    // A long stub for +3V3: the default 2.54 mm one put the glyph on the row
    // above, where its UPWARD arrow tip landed exactly on the ESP_EN stub of
    // pin 3 — `lint()`'s `symbol_graphic_on_foreign_wire`, i.e. a sheet that
    // READS as connected where it is not.
    let v3 = b.power_on_pin_len("+3V3", u.pin("2"), 12.7);
    let v3 = v3.reference().to_string();
    b.set_field_pos(&v3, kicad_sch::FieldT::Value, -2.54, -3.81);
    for g in ["1", "15", "37", "38"] {
        let glyph = b.power_on_pin("GND", u.pin(g));
        // The left/right pin columns are 2.54 mm apart and every neighbouring
        // row carries a global label whose text runs back across this column,
        // so push the rail name out of the label band.
        let r = glyph.reference().to_string();
        // 12.7 mm, not a token nudge: every neighbouring row's global label
        // runs ~7 mm back across this column, so anything closer is still in
        // the label band. There is no room to go vertically — consecutive rows
        // are 2.54 mm apart and a text box is ~1.75 mm tall.
        let dx = if u.pin(g).x < u.pos().x { -12.7 } else { 12.7 };
        b.set_field_pos(&r, kicad_sch::FieldT::Value, dx, 3.81);
    }

    // ---- EN (pin 3) reset strap: 10k pull-up + 100nF to GND + reset button ----
    let r_en = b.place("R", "R1", "10k", "R_0402_1005Metric", 158.0, 38.0);
    b.net("ESP_EN", &[u.pin("3"), r_en.pin("2")]);
    b.power("+3V3", r_en.pin("1"));

    // Moved right: at x=170 its ESP_EN label text printed on top of R1's.
    let c_en = b.place("C", "C1", "100nF", "C_0402_1005Metric", 176.0, 46.0);
    b.net("ESP_EN", &[c_en.pin("1")]);
    b.power("GND", c_en.pin("2"));

    let sw_en = b.place("SW_PUSH", "SW1", "RESET", "SW_SPST_EVQP7A", 158.0, 56.0);
    b.net("ESP_EN", &[sw_en.pin("1")]);
    b.power("GND", sw_en.pin("2"));

    // ---- IO0 (pin 25) boot strap: 10k pull-up + boot button; also CAM_XCLK ----
    let r_io0 = b.place("R", "R2", "10k", "R_0402_1005Metric", 212.0, 38.0);
    b.net("CAM_XCLK", &[u.pin("25"), r_io0.pin("1")]);
    b.power("+3V3", r_io0.pin("2"));

    let sw_io0 = b.place("SW_PUSH", "SW2", "BOOT", "SW_SPST_EVQP7A", 212.0, 54.0);
    b.net("CAM_XCLK", &[sw_io0.pin("1")]);
    b.power("GND", sw_io0.pin("2"));

    // ---- decoupling: 100nF on the 3V3 pin + 10µF bulk across +3V3/GND ----
    // Fields LEFT: the default beside-placement put the Value under the ESP_EN
    // global label's text.
    let c_dec = b.place_with(
        Place::part("C", "C2", "100nF", "C_0402_1005Metric", 150.0, 112.0)
            .fields_beside(Side::Left),
    );
    b.power("+3V3", c_dec.pin("1"));
    b.power("GND", c_dec.pin("2"));

    // Moved clear of U3's Value text, which is ~20 mm wide under the module.
    let c_bulk = b.place("C", "C3", "10uF", "C_0805_2012Metric", 200.0, 128.0);
    b.power("+3V3", c_bulk.pin("1"));
    b.power("GND", c_bulk.pin("2"));

    // ---- contract signal nets (GUIDE NET CONTRACT table) ----
    // pin number -> contract net.
    // Camera nets are ORDER-MATCHED to U4's FFC pad order (left->right) so the bus
    // fans from U4 down to U3 WITHOUT crossing itself (the scrambled order was the
    // 2-layer wall). U4 L->R: SDA SCL VSYNC PWDN HREF D7 XCLK D6 D5 PCLK D4 D0 D3 D1 D2.
    // 9 signals land on U3's NEAR (top, y24) edge in order; 6 (all camera INPUTS)
    // land on the FAR (bottom, y42) edge in order. Constraints honoured: input-only
    // IO34/35/36/39 carry inputs only (PCLK here; the other three left unused);
    // outputs/bidir (XCLK/PWDN/SDA/SCL) on regular pins; XCLK stays on IO0 (boot
    // strap, wired above). NOTE: D5/D6 use IO16/IO17 — fine on WROOM-32, but those
    // are PSRAM pins on an ESP32-WROVER, where D5/D6 would have to move.
    let contract: &[(&str, &str)] = &[
        // --- NEAR (top) edge, U4 order: SDA SCL VSYNC PWDN HREF D7 D6 D5 ---
        ("36", "CAM_SDA"),   // IO23  x=13.54
        ("35", "CAM_SCL"),   // IO22  x=14.81
        ("32", "CAM_VSYNC"), // IO21  x=18.62
        ("31", "CAM_PWDN"),  // IO19  x=19.89
        ("30", "CAM_HREF"),  // IO18  x=21.16
        ("29", "CAM_D7"),    // IO5   x=22.43
        ("28", "CAM_D6"),    // IO17  x=23.70 (PSRAM pin on WROVER)
        ("27", "CAM_D5"),    // IO16  x=24.97 (PSRAM pin on WROVER)
        // --- FAR (bottom) edge, U4 order: PCLK D4 D0 D3 D1 D2 (all inputs) ---
        ("7", "CAM_PCLK"),   // IO35  x=18.62 (input-only)
        ("8", "CAM_D4"),     // IO32  x=19.89
        ("9", "CAM_D0"),     // IO33  x=21.16
        ("10", "CAM_D3"),    // IO25  x=22.43
        ("11", "CAM_D1"),    // IO26  x=23.70
        ("12", "CAM_D2"),    // IO27  x=24.97
        // pins 4/5/6 (IO36/39/34, input-only) now unused.
        // --- SD card (SDMMC-fixed pins, unchanged) ---
        ("13", "SD_CLK"),  // IO14
        ("14", "SD_D2"),   // IO12
        ("16", "SD_D3"),   // IO13
        ("23", "SD_CMD"),  // IO15
        ("24", "SD_D0"),   // IO2
        ("26", "SD_D1"),   // IO4
    ];
    for (pin, net) in contract.iter().copied() {
        b.net(net, &[u.pin(pin)]);
    }

    // ---- UART0 brought out for programming (IO1=TXD0 pin34, IO3=RXD0 pin33) ----
    b.glabel(u.pin("34"), "UART_TX");
    b.glabel(u.pin("33"), "UART_RX");

    // ---- no-connects ----
    // Internal SPI flash pins (IO6,IO7,IO8,IO9,IO10,IO11) -> module-internal.
    // Plus unused IO33 (pin9), IO16 (pin27), IO17 (pin28).
    for nc in ["20", "21", "22", "17", "18", "19", "9", "27", "28"] {
        b.no_connect(u.pin(nc));
    }

    b.text(at(150.0, 32.0), "ESP32-WROOM-32 MCU");
}
