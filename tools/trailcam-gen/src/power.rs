//! Power-supply block: 12 V input -> MP1584EN buck (5 V) -> AMS1117-3.3 LDO
//! (3.3 V), plus a power-on LED. All real, JLCPCB-orderable parts.
//!
//! Rails produced for the rest of the design (by net name):
//!   +12V  : raw input from J1
//!   +5V   : MP1584EN buck output (inductor / Cout node)
//!   +3V3  : AMS1117-3.3 LDO output
//!   GND   : common ground
//!
//! Net drivers (ERC): J1 pin "1" (+12V) and U2 pin "2" (+3V3) are PowerOut.
//! The MP1584EN SW pin is the switch node; the +5V rail is driven through the
//! inductor from SW, and the regulator IN/EN consume +12V (PowerIn).

use crate::builder::*;
use kicad_sch::ElectricalPinType as Et;

pub fn build(b: &mut Builder) {
    // ---- block-specific library symbols ----------------------------------

    // 12 V input connector, 2-pin. Pin 1 = +12V (supply source), pin 2 = GND.
    b.define(
        "Conn_01x02",
        "Conn_01x02",
        "J",
        &[
            Pin::new("1", "+12V", -2.54, 2.54, Dir::L, Et::PowerOut),
            Pin::new("2", "GND", -2.54, 0.0, Dir::L, Et::PowerOut),
        ],
        vec![rect(0.0, -1.27, 2.54, 3.81)],
    );

    // MP1584EN — MPS 3 A, 28 V step-down regulator (SOT23-6 style pinout).
    // Datasheet-style 6-pin: BST, IN, SW, GND, FB, EN.
    //   1 BST : bootstrap (cap to SW)
    //   2 IN  : 12 V supply input  (PowerIn)
    //   3 SW  : switch node (inductor + Schottky)
    //   4 GND : ground
    //   5 FB  : feedback (divider tap, ~0.8 V regulation point)
    //   6 EN  : enable (tied high to +12V)
    b.define(
        "MP1584EN",
        "MP1584EN",
        "U",
        &[
            Pin::new("1", "BST", -8.89, 5.08, Dir::L, Et::Passive),
            Pin::new("2", "IN", -8.89, 2.54, Dir::L, Et::PowerIn),
            Pin::new("3", "SW", 8.89, 5.08, Dir::R, Et::Output),
            Pin::new("4", "GND", -8.89, -5.08, Dir::L, Et::PowerIn),
            Pin::new("5", "FB", 8.89, 0.0, Dir::R, Et::Input),
            Pin::new("6", "EN", -8.89, 0.0, Dir::L, Et::Input),
        ],
        vec![rect(-6.35, -7.62, 6.35, 7.62)],
    );

    // AMS1117-3.3 — fixed 3.3 V LDO (SOT-223).
    //   1 GND : ground
    //   2 VOUT: 3.3 V output (PowerOut — net driver)
    //   3 VIN : 5 V input    (PowerIn)
    b.define(
        "AMS1117-3.3",
        "AMS1117-3.3",
        "U",
        &[
            Pin::new("1", "GND", 0.0, -6.35, Dir::D, Et::PowerIn),
            Pin::new("2", "VOUT", 6.35, 0.0, Dir::R, Et::PowerOut),
            Pin::new("3", "VIN", -6.35, 0.0, Dir::L, Et::PowerIn),
        ],
        vec![rect(-3.81, -3.81, 3.81, 3.81)],
    );

    // ====================================================================
    // 1) 12 V input + bulk decoupling
    // ====================================================================
    let j1 = b.place("Conn_01x02", "J1", "12V_IN", "PinHeader_1x02_P2.54mm_Vertical", 30.0, 45.0);
    b.power("+12V", j1.pin("1"));
    b.power("GND", j1.pin("2"));

    // Input bulk cap (100 µF electrolytic) + 100 nF ceramic across +12V/GND.
    let c1 = b.place("C", "C1", "100uF", "CP_Radial_D6.3mm_P2.50mm", 44.0, 50.0);
    b.power("+12V", c1.pin("1"));
    b.power("GND", c1.pin("2"));

    let c2 = b.place("C", "C2", "100nF", "C_0603_1608Metric", 56.0, 50.0);
    b.power("+12V", c2.pin("1"));
    b.power("GND", c2.pin("2"));

    // ====================================================================
    // 2) MP1584EN buck: 12 V -> 5 V
    // ====================================================================
    let u1 = b.place("MP1584EN", "U1", "MP1584EN", "SOT-23-6", 78.0, 55.0);
    b.power("+12V", u1.pin("2")); // IN
    b.power("+12V", u1.pin("6")); // EN tied high -> enable
    b.power("GND", u1.pin("4")); // GND

    // SW node: inductor input, Schottky cathode, and bootstrap cap.
    let sw = u1.pin("3");
    b.net("SW_5V", &[sw]);

    // Bootstrap cap BST -> SW (100 nF), standard MP1584 application.
    let c3 = b.place("C", "C3", "100nF", "C_0402_1005Metric", 66.0, 38.0);
    b.net("BST_5V", &[u1.pin("1"), c3.pin("1")]);
    b.net("SW_5V", &[c3.pin("2")]);

    // Power inductor SW -> +5V (22 µH).
    let l1 = b.place("L", "L1", "22uH", "L_Bourns_SRN6045TA", 96.0, 45.0);
    b.net("SW_5V", &[l1.pin("1")]);
    b.power("+5V", l1.pin("2"));
    // The +5V rail is fed through the inductor (a passive node), so add a
    // PWR_FLAG so ERC sees it as driven.
    b.pwr_flag("+5V", l1.pin("2"));

    // Freewheel Schottky: anode -> GND, cathode -> SW. (SS34: pin1 A, pin2 K)
    let d1 = b.place("D", "D1", "SS34", "D_SMA", 84.0, 70.0);
    b.power("GND", d1.pin("1")); // anode
    b.net("SW_5V", &[d1.pin("2")]); // cathode -> SW

    // Output cap on +5V (22 µF).
    let c4 = b.place("C", "C4", "22uF", "C_0805_2012Metric", 108.0, 52.0);
    b.power("+5V", c4.pin("1"));
    b.power("GND", c4.pin("2"));

    // Feedback divider +5V -> FB -> GND. With Vref ~0.8 V, R1=open... use
    // R1 (high side) = 100k, R2 (low side) = 19.1k -> Vout ~ 0.8*(1+100/19.1)
    // ~= 4.99 V. FB tap is the junction of R1/R2.
    let r1 = b.place("R", "R1", "100k", "R_0402_1005Metric", 110.0, 66.0);
    b.power("+5V", r1.pin("1"));
    b.net("FB_5V", &[r1.pin("2"), u1.pin("5")]); // FB tap

    let r2 = b.place("R", "R2", "19.1k", "R_0402_1005Metric", 110.0, 80.0);
    b.net("FB_5V", &[r2.pin("1")]);
    b.power("GND", r2.pin("2"));

    // ====================================================================
    // 3) AMS1117-3.3 LDO: 5 V -> 3.3 V
    // ====================================================================
    let u2 = b.place("AMS1117-3.3", "U2", "AMS1117-3.3", "SOT-223-3_TabPin2", 70.0, 100.0);
    b.power("+5V", u2.pin("3")); // VIN
    b.power("+3V3", u2.pin("2")); // VOUT
    b.power("GND", u2.pin("1")); // GND

    // Input cap on +5V (10 µF).
    let c5 = b.place("C", "C5", "10uF", "C_0805_2012Metric", 56.0, 102.0);
    b.power("+5V", c5.pin("1"));
    b.power("GND", c5.pin("2"));

    // Output caps on +3V3 (10 µF + 100 nF).
    let c6 = b.place("C", "C6", "10uF", "C_0805_2012Metric", 84.0, 102.0);
    b.power("+3V3", c6.pin("1"));
    b.power("GND", c6.pin("2"));

    let c7 = b.place("C", "C7", "100nF", "C_0402_1005Metric", 96.0, 102.0);
    b.power("+3V3", c7.pin("1"));
    b.power("GND", c7.pin("2"));

    // ====================================================================
    // 4) Power-on LED: +3V3 -> R3 -> LED -> GND
    // ====================================================================
    let r3 = b.place("R", "R3", "1k", "R_0402_1005Metric", 44.0, 115.0);
    b.power("+3V3", r3.pin("1"));
    b.net("LED_PWR", &[r3.pin("2")]);

    let led1 = b.place("LED", "LED1", "GRN", "LED_0603_1608Metric", 60.0, 115.0);
    b.net("LED_PWR", &[led1.pin("1")]); // anode -> series resistor
    b.power("GND", led1.pin("2")); // cathode -> GND
}
