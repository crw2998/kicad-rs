//! Shared passive parts every block reuses. Defined ONCE here (called from
//! `main` before the blocks run) so the four block modules never collide on a
//! part name. Block modules must NOT redefine these — just `place` them.
//!
//! Part      pins (number → role)                 glyph
//! --------  -----------------------------------  -------------------------
//! "R"       "1" left,  "2" right     (Passive)   rectangle, horizontal
//! "C"       "1" top,   "2" bottom    (Passive)   two plates, vertical
//! "L"       "1" left,  "2" right     (Passive)   rectangle, horizontal
//! "D"       "1" anode, "2" cathode   (Passive)   triangle + bar, horizontal
//! "LED"     "1" anode, "2" cathode   (Passive)   triangle + bar, horizontal
//! "SW_PUSH" "1" left,  "2" right     (Passive)   push button, horizontal

use crate::builder::{rect, seg, Builder, Pin, Side};
use kicad_sch::ElectricalPinType as Et;

pub fn define_common(b: &mut Builder) {
    // Resistor — horizontal.
    b.define(
        "R",
        "R",
        "R",
        &[
            Pin::new("1", "1", -3.81, 0.0, Side::Left, Et::Passive),
            Pin::new("2", "2", 3.81, 0.0, Side::Right, Et::Passive),
        ],
        vec![rect(-2.54, -1.016, 2.54, 1.016)],
    );

    // Capacitor — vertical, two plates.
    b.define(
        "C",
        "C",
        "C",
        &[
            Pin::new("1", "1", 0.0, -3.81, Side::Top, Et::Passive),
            Pin::new("2", "2", 0.0, 3.81, Side::Bottom, Et::Passive),
        ],
        vec![
            seg(-1.778, -0.508, 1.778, -0.508),
            seg(-1.778, 0.508, 1.778, 0.508),
            seg(0.0, -3.81, 0.0, -0.508),
            seg(0.0, 3.81, 0.0, 0.508),
        ],
    );

    // Inductor — horizontal box.
    b.define(
        "L",
        "L",
        "L",
        &[
            Pin::new("1", "1", -3.81, 0.0, Side::Left, Et::Passive),
            Pin::new("2", "2", 3.81, 0.0, Side::Right, Et::Passive),
        ],
        vec![rect(-2.54, -1.016, 2.54, 1.016)],
    );

    // Diode — anode(1) -> cathode(2), horizontal. Triangle + cathode bar.
    b.define(
        "D",
        "D",
        "D",
        &diode_pins(),
        diode_glyph(),
    );

    // LED — same glyph family.
    b.define("LED", "LED", "D", &diode_pins(), diode_glyph());

    // Push button — 2-pin.
    b.define(
        "SW_PUSH",
        "SW_PUSH",
        "SW",
        &[
            Pin::new("1", "1", -3.81, 0.0, Side::Left, Et::Passive),
            Pin::new("2", "2", 3.81, 0.0, Side::Right, Et::Passive),
        ],
        vec![
            seg(-2.54, 0.0, -1.27, 0.0),
            seg(1.27, 0.0, 2.54, 0.0),
            seg(-1.27, 1.143, 1.27, 1.143),
            seg(-1.27, 1.143, -1.27, -1.143),
            seg(1.27, 1.143, 1.27, -1.143),
        ],
    );
}

fn diode_pins() -> Vec<Pin> {
    vec![
        Pin::new("1", "A", -3.81, 0.0, Side::Left, Et::Passive),
        Pin::new("2", "K", 3.81, 0.0, Side::Right, Et::Passive),
    ]
}

fn diode_glyph() -> Vec<kicad_sch::LibSymbolDrawing> {
    vec![
        // triangle (anode side)
        seg(-1.27, 1.27, -1.27, -1.27),
        seg(-1.27, 1.27, 1.27, 0.0),
        seg(-1.27, -1.27, 1.27, 0.0),
        // cathode bar
        seg(1.27, 1.27, 1.27, -1.27),
        // leads
        seg(-3.81, 0.0, -1.27, 0.0),
        seg(1.27, 0.0, 3.81, 0.0),
    ]
}
