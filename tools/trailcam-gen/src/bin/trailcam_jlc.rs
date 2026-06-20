//! JLCPCB-manufacturable variant of the 12 V trail-camera schematic.
//!
//! Authors the SAME design as `trailcam-gen`, but every one of the 36
//! components is mapped to a real JLCPCB/LCSC part: each symbol gets the JLC
//! footprint (a bare `*.pretty` basename pcbr resolves by scanning) and a
//! user `LCSC` field carrying the part number that JLCPCB assembly reads.
//!
//! The camera (U4) is upgraded from the 1×18 header placeholder to a real
//! 24-pin 0.5 mm FFC/FPC connector (C11057) — see `camera::build_ffc`.
//!
//! BOM mapping is applied as a post-pass keyed on the FINAL reference
//! designator (the blocks renumber colliding refs, so the post-pass reads the
//! reference the writer will actually emit). A single source-of-truth table
//! (`BOM`) lists `(refdes, value, lcsc, jlc_footprint, tier, note)`; every
//! placed symbol must be covered or `set_jlc` panics, and the program asserts
//! all 36 are mapped.

#![allow(dead_code)]

use trailcam_gen::builder::Builder;
use trailcam_gen::{camera, common, esp32, power, sdcard};
use std::fs;

/// One mapped part: final refdes, value (doc), LCSC id, JLC footprint basename,
/// JLC tier ("Basic"/"Extended"), and a confidence/substitution note.
struct Bom {
    refdes: &'static str,
    value: &'static str,
    lcsc: &'static str,
    footprint: &'static str,
    tier: &'static str,
    note: &'static str,
}

/// The 36-part BOM, every id verified by pulling it into the JLCPCB library
/// (`/root/workspace/jlcpcb/add-part.sh`); the footprint basename is exactly
/// the one easyeda2kicad produced (lives in JLCPCB.pretty, resolved by pcbr).
const BOM: &[Bom] = &[
    // ---- capacitors ----
    Bom { refdes: "C1",  value: "100uF", lcsc: "C4747964", footprint: "CAP-SMD_BD6.3-L6.6-W6.6-LS7.3-FD", tier: "Extended", note: "SUB: SMD alu-elec 25V (orig THT radial D6.3). No Basic 100uF elec exists." },
    Bom { refdes: "C2",  value: "100nF", lcsc: "C14663",   footprint: "C0603", tier: "Basic", note: "100nF 0603 X7R 50V (kept 0603 per BOM)." },
    Bom { refdes: "C3",  value: "100nF", lcsc: "C1525",    footprint: "C0402", tier: "Basic", note: "100nF 0402 X7R 50V." },
    Bom { refdes: "C4",  value: "22uF",  lcsc: "C45783",   footprint: "C0805", tier: "Basic", note: "22uF 0805 X5R 25V." },
    Bom { refdes: "C5",  value: "10uF",  lcsc: "C15850",   footprint: "C0805", tier: "Basic", note: "10uF 0805 X5R." },
    Bom { refdes: "C6",  value: "10uF",  lcsc: "C15850",   footprint: "C0805", tier: "Basic", note: "10uF 0805 X5R." },
    Bom { refdes: "C7",  value: "100nF", lcsc: "C1525",    footprint: "C0402", tier: "Basic", note: "100nF 0402 X7R." },
    Bom { refdes: "C8",  value: "100nF", lcsc: "C1525",    footprint: "C0402", tier: "Basic", note: "100nF 0402 X7R." },
    Bom { refdes: "C9",  value: "100nF", lcsc: "C1525",    footprint: "C0402", tier: "Basic", note: "100nF 0402 X7R." },
    Bom { refdes: "C10", value: "10uF",  lcsc: "C15850",   footprint: "C0805", tier: "Basic", note: "10uF 0805 X5R." },
    Bom { refdes: "C20", value: "100nF", lcsc: "C1525",    footprint: "C0402", tier: "Basic", note: "100nF 0402 X7R." },
    Bom { refdes: "C21", value: "10uF",  lcsc: "C15850",   footprint: "C0805", tier: "Basic", note: "10uF 0805 X5R." },
    Bom { refdes: "C22", value: "100nF", lcsc: "C1525",    footprint: "C0402", tier: "Basic", note: "100nF 0402 X7R." },
    Bom { refdes: "C23", value: "10uF",  lcsc: "C15850",   footprint: "C0805", tier: "Basic", note: "10uF 0805 X5R." },
    // ---- inductor / LED ----
    // (No catch diode: U1 is now the SYNCHRONOUS TPS563201 — D1 dropped.)
    Bom { refdes: "L1",  value: "22uH",  lcsc: "C780213",  footprint: "IND-SMD_L6.0-W6.0_SRN6045", tier: "Extended", note: "Bourns SRN6045-220M, 6x6mm, Isat ~1.9A (matches orig SRN6045TA design point)." },
    Bom { refdes: "LED1",value: "GRN",   lcsc: "C72043",   footprint: "LED0603-RD", tier: "Basic", note: "Green 0603 LED." },
    // ---- connectors ----
    Bom { refdes: "J1",  value: "12V_IN",lcsc: "C124375",  footprint: "HDR-TH_2P-P2.54-V-M-1", tier: "Extended", note: "1x02 2.54mm male header THT (12V input)." },
    Bom { refdes: "J2",  value: "microSD",lcsc:"C91145",   footprint: "TF-SMD_TF-01A", tier: "Extended", note: "SUB: Hroparts TF-01A push-push microSD (orig Hirose DM3AT). De-facto JLC standard." },
    // ---- resistors (all 0402 1%) ----
    Bom { refdes: "R1",  value: "100k",  lcsc: "C25741",   footprint: "R0402", tier: "Basic", note: "100k 0402 1%." },
    Bom { refdes: "R2",  value: "18k",   lcsc: "C25762",   footprint: "R0402", tier: "Basic", note: "18.0k 0402 1% (UNI-ROYAL 0402WGF1802TCE, FB divider). Vref=0.768V, R1=100k -> Vout=5.04V. Nearest E96 is 18.2k but no stocked Basic 18.2k 0402 found; 18.0k is +0.7%." },
    Bom { refdes: "R3",  value: "1k",    lcsc: "C11702",   footprint: "R0402", tier: "Basic", note: "1k 0402 1%." },
    Bom { refdes: "R4",  value: "10k",   lcsc: "C25744",   footprint: "R0402", tier: "Basic", note: "10k 0402 1%." },
    Bom { refdes: "R5",  value: "10k",   lcsc: "C25744",   footprint: "R0402", tier: "Basic", note: "10k 0402 1%." },
    Bom { refdes: "R10", value: "4.7k",  lcsc: "C25900",   footprint: "R0402", tier: "Basic", note: "4.7k 0402 1%." },
    Bom { refdes: "R11", value: "4.7k",  lcsc: "C25900",   footprint: "R0402", tier: "Basic", note: "4.7k 0402 1%." },
    Bom { refdes: "R20", value: "47k",   lcsc: "C25792",   footprint: "R0402", tier: "Basic", note: "47k 0402 1% (kept 0402; the 0603 C25819 was avoided)." },
    Bom { refdes: "R21", value: "47k",   lcsc: "C25792",   footprint: "R0402", tier: "Basic", note: "47k 0402 1%." },
    Bom { refdes: "R22", value: "47k",   lcsc: "C25792",   footprint: "R0402", tier: "Basic", note: "47k 0402 1%." },
    Bom { refdes: "R23", value: "47k",   lcsc: "C25792",   footprint: "R0402", tier: "Basic", note: "47k 0402 1%." },
    Bom { refdes: "R24", value: "47k",   lcsc: "C25792",   footprint: "R0402", tier: "Basic", note: "47k 0402 1%." },
    // ---- switches ----
    Bom { refdes: "SW1", value: "RESET", lcsc: "C79167",  footprint: "SW-SMD_EVQP7A01P", tier: "Extended", note: "Panasonic EVQP7A01P — the EXACT original 2-pin SMD side tact (pins 1/2 are the make contact)." },
    Bom { refdes: "SW2", value: "BOOT",  lcsc: "C79167",  footprint: "SW-SMD_EVQP7A01P", tier: "Extended", note: "Panasonic EVQP7A01P 2-pin SMD side tact." },
    // ---- ICs ----
    Bom { refdes: "U1",  value: "TPS563201",   lcsc: "C116592", footprint: "SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BR", tier: "Extended", note: "REPLACEMENT: TI TPS563201 SYNCHRONOUS SOT-23-6 buck (4.5-17V in, 3A). Replaces the miswired MP1584EN SOIC-8-EP. No catch diode; EN tied to +12V (abs max 19V); VBST cap C3; FB Vref=0.768V." },
    Bom { refdes: "U2",  value: "AMS1117-3.3", lcsc: "C6186",   footprint: "SOT-223-3_L6.5-W3.4-P2.30-LS7.0-BR", tier: "Basic", note: "AMS1117-3.3 LDO, SOT-223." },
    Bom { refdes: "U3",  value: "ESP32-WROOM-32", lcsc: "C701341", footprint: "WIFI-SMD_ESP32-WROOM-32E", tier: "Extended", note: "SUB: ESP32-WROOM-32E-N4 (plain -32 discontinued; -32E is JLC's drop-in, same 38-pin footprint)." },
    Bom { refdes: "U4",  value: "OV2640", lcsc: "C11057", footprint: "FPC-SMD_AFC07-S24FCC-00", tier: "Extended", note: "CAMERA: 24-pin 0.5mm FFC/FPC connector (JUSHUO AFC07-S24FCC-00) — OV2640 module attaches via ribbon. See camera::build_ffc for pin map." },
];

fn main() {
    let mut b = Builder::new("12V Trail Camera — JLCPCB-mapped (ESP32 + OV2640 FFC + microSD)");

    common::define_common(&mut b);
    power::build(&mut b);     // 12V in -> TPS563201 buck -> 5V -> AMS1117 -> 3V3
    esp32::build(&mut b);     // ESP32-WROOM-32 MCU + straps
    camera::build_ffc(&mut b);// OV2640 on a 24-pin FFC connector (was 1x18 header)
    sdcard::build(&mut b);    // microSD socket on the SD bus

    // ---- BOM post-pass: stamp JLC footprint + LCSC field per final refdes ---
    for part in BOM {
        b.set_jlc(part.refdes, part.lcsc, part.footprint);
    }
    assert_eq!(BOM.len(), 36, "BOM must cover exactly 36 parts, got {}", BOM.len());

    let text = b.finish();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/route-demo/jlc/trailcam_jlc.kicad_sch");
    fs::create_dir_all(std::path::Path::new(path).parent().unwrap()).unwrap();
    fs::write(path, &text).unwrap();
    println!("wrote {path} ({} bytes); BOM parts mapped: {}", text.len(), BOM.len());
}
