//! Power-supply block: 12 V input -> TPS563201 buck (5 V) -> AMS1117-3.3 LDO
//! (3.3 V), plus a power-on LED. All real, JLCPCB-orderable parts.
//!
//! Rails produced for the rest of the design (by net name):
//!   +12V  : raw input from J1
//!   +5V   : TPS563201 buck output (inductor / Cout node)
//!   +3V3  : AMS1117-3.3 LDO output
//!   GND   : common ground
//!
//! Net drivers (ERC): J1 pin "1" (+12V) and U2 pin "2" (+3V3) are PowerOut.
//! The TPS563201 SW pin is the switch node; the +5V rail is driven through the
//! inductor from SW, and the regulator VIN/EN consume +12V (PowerIn).
//!
//! The TPS563201 is a SYNCHRONOUS buck (internal low-side NFET), so it needs
//! NO external catch diode — the old MP1584EN design's Schottky D1 is gone.

use crate::builder::*;
use kicad_sch::ElectricalPinType as Et;

pub fn build(b: &mut Builder) {
    // ---- block-specific library symbols ----------------------------------

    // 12 V input connector, 2-pin. Pin 1 = +12V (supply source), pin 2 = GND.
    b.define(
        "Conn_01x02",
        "Conn_01x02",
        "J",
        // R7 shipped-design fix: +12V is the UPPER pin and GND the lower one.
        // With them the other way round the `+12V` glyph (which points UP) and
        // the `GND` glyph (which points DOWN) each reached 2.54 mm into the
        // other's pin row, so the two power symbols occupied the same 2.54 mm
        // and the +12V arrow tip rested on the GND stub — `lint()` reported it
        // as `symbol_bodies_overlap` plus two `symbol_graphic_on_foreign_wire`.
        &[
            Pin::new("1", "+12V", -2.54, 0.0, Side::Left, Et::PowerOut),
            Pin::new("2", "GND", -2.54, 2.54, Side::Left, Et::PowerOut),
        ],
        vec![rect(0.0, -1.27, 2.54, 3.81)],
    );

    // TPS563201 — TI 3 A, 4.5-17 V synchronous step-down regulator (SOT-23-6,
    // DDC package). Pin order is the REAL TPS563201 (DDC) datasheet pinout,
    // which is exactly what easyeda2kicad emits for LCSC C116592:
    //   1 GND  : ground (also source of internal low-side NFET)
    //   2 SW   : switch node (inductor only — synchronous, no catch diode)
    //   3 VIN  : 12 V supply input  (PowerIn; abs max 19 V)
    //   4 VFB  : feedback (divider tap, 0.768 V regulation point)
    //   5 EN   : enable (abs max 19 V, so tied directly to +12V)
    //   6 VBST : bootstrap (0.1 µF cap to SW)
    b.define(
        "TPS563201",
        "TPS563201",
        "U",
        &[
            Pin::new("1", "GND", -8.89, -5.08, Side::Left, Et::PowerIn),
            Pin::new("2", "SW", 8.89, 5.08, Side::Right, Et::Output),
            Pin::new("3", "VIN", -8.89, 2.54, Side::Left, Et::PowerIn),
            Pin::new("4", "VFB", 8.89, 0.0, Side::Right, Et::Input),
            Pin::new("5", "EN", -8.89, 0.0, Side::Left, Et::Input),
            Pin::new("6", "VBST", -8.89, 5.08, Side::Left, Et::Passive),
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
            Pin::new("1", "GND", 0.0, -6.35, Side::Top, Et::PowerIn),
            Pin::new("2", "VOUT", 6.35, 0.0, Side::Right, Et::PowerOut),
            Pin::new("3", "VIN", -6.35, 0.0, Side::Left, Et::PowerIn),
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

    // Away from U1's left-hand rail column: on the old spot its Value text sat
    // on the VIN/EN power glyphs' text.
    let c2 = b.place("C", "C2", "100nF", "C_0603_1608Metric", 48.0, 72.0);
    b.power("+12V", c2.pin("1"));
    b.power("GND", c2.pin("2"));

    // ====================================================================
    // 2) TPS563201 synchronous buck: 12 V -> 5 V
    // ====================================================================
    let u1 = b.place("TPS563201", "U1", "TPS563201", "SOT-23-6", 78.0, 55.0);
    // VIN, EN and GND are on three left-side rows 2.54 mm apart, and every
    // power glyph is 2.54 mm long — so the default stub stacked them on top of
    // each other. Stagger the stub lengths instead (`pin_stub`).
    b.power_on_pin_len("+12V", u1.pin("3"), 7.62); // VIN
    // EN abs max = 19 V (datasheet), so tie EN directly to +12V to enable.
    b.power_on_pin_len("+12V", u1.pin("5"), 2.54); // EN tied high -> enable
    b.power_on_pin_len("GND", u1.pin("1"), 12.70); // GND

    // SW node: feeds the inductor and the bootstrap cap. No catch diode — the
    // TPS563201's internal low-side NFET freewheels (synchronous).
    let sw = u1.pin("2");
    b.net("SW_5V", &[sw]);

    // Bootstrap cap VBST -> SW (0.1 µF) — required by the datasheet for the
    // high-side gate-drive supply.
    let c3 = b.place("C", "C3", "100nF", "C_0402_1005Metric", 66.0, 38.0);
    b.net("BST_5V", &[u1.pin("6"), c3.pin("1")]);
    b.net("SW_5V", &[c3.pin("2")]);

    // Power inductor SW -> +5V (22 µH).
    let l1 = b.place("L", "L1", "22uH", "L_Bourns_SRN6045TA", 96.0, 45.0);
    b.net("SW_5V", &[l1.pin("1")]);
    // ONE stub, shared by the rail symbol and the flag: `power()` and
    // `pwr_flag()` each draw their own 2.54 mm stub from a pin, so calling both
    // on the same pin emitted two identical wires (`lint()`:
    // `overlapping_collinear_wires`).
    let n5v = b.pin_stub(l1.pin("2"), 2.54);
    b.power_at("+5V", n5v);
    // The +5V rail is fed through the inductor (a passive node), so add a
    // PWR_FLAG so ERC sees it as driven.
    b.pwr_flag("+5V", n5v);

    // Output cap on +5V (22 µF).
    // One row band up: at y=52 its GND glyph's Value text met R1's Reference.
    let c4 = b.place("C", "C4", "22uF", "C_0805_2012Metric", 108.0, 46.0);
    b.power("+5V", c4.pin("1"));
    b.power("GND", c4.pin("2"));

    // Feedback divider +5V -> VFB -> GND. TPS563201 Vref = 0.768 V, so with
    // R1 (high side) = 100k, R2 = 100k/(5.0/0.768 - 1) = 18.15k. The nearest
    // E96 is 18.2k (-> 4.99 V), but JLC stocks a Basic 18.0k 0402 1% from the
    // same UNI-ROYAL family used elsewhere here, so R2 = 18.0k -> Vout =
    // 0.768*(1 + 100/18.0) = 5.04 V (+0.7 %, well within rail tolerance). The
    // FB tap is the junction of R1/R2.
    let r1 = b.place("R", "R1", "100k", "R_0402_1005Metric", 110.0, 66.0);
    b.power("+5V", r1.pin("1"));
    b.net("FB_5V", &[r1.pin("2"), u1.pin("4")]); // VFB tap

    let r2 = b.place("R", "R2", "18k", "R_0402_1005Metric", 110.0, 80.0);
    b.net("FB_5V", &[r2.pin("1")]);
    b.power("GND", r2.pin("2"));

    // ====================================================================
    // 3) AMS1117-3.3 LDO: 5 V -> 3.3 V
    // ====================================================================
    // U2's GND pin points UP, so its GND glyph sits above the body — exactly
    // where the field fallback wanted to put the Reference. Stack the fields
    // below instead.
    let u2 = b.place_with(
        Place::part("AMS1117-3.3", "U2", "AMS1117-3.3", "SOT-223-3_TabPin2", 70.0, 100.0)
            .fields_beside(Side::Bottom),
    );
    b.power("+5V", u2.pin("3")); // VIN
    b.power("+3V3", u2.pin("2")); // VOUT
    b.power("GND", u2.pin("1")); // GND

    // Input cap on +5V (10 µF).
    // Fields to the LEFT: the bbox fallback put C5's Reference on U2's own +5V
    // stub wire AND over the #PWR +5V glyph next to it.
    let c5 = b.place_with(
        Place::part("C", "C5", "10uF", "C_0805_2012Metric", 56.0, 102.0)
            .fields_beside(Side::Left),
    );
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
    // Fields BELOW: a horizontal part's Reference defaults above the body, and
    // a label's text also sits above its wire, so the two met on the LED_PWR
    // net. Moved down a band as well, clear of C5's GND rail text.
    let r3 = b.place_with(
        Place::part("R", "R3", "1k", "R_0402_1005Metric", 44.0, 124.0)
            .fields_beside(Side::Bottom),
    );
    b.power("+3V3", r3.pin("1"));
    b.net("LED_PWR", &[r3.pin("2")]);

    let led1 = b.place_with(
        Place::part("LED", "LED1", "GRN", "LED_0603_1608Metric", 60.0, 124.0)
            .fields_beside(Side::Bottom),
    );
    b.net("LED_PWR", &[led1.pin("1")]); // anode -> series resistor
    b.power("GND", led1.pin("2")); // cathode -> GND
}
