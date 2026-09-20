//! A fully **wire-routed** schematic — no labels anywhere.
//!
//! The trail-camera example routes every net by global label, which is one
//! supported style but not the KiCad idiom, and left the impression that this
//! stack cannot route with wires. It can: `SchLine` on `SchLayerId::Wire` and
//! `SchJunction` are first-class connectivity items all the way through
//! `kicad-sch-conn`'s port of `CONNECTION_GRAPH`.
//!
//! ```sh
//! cargo run -p trailcam-gen --bin wire_demo -- /tmp/wire
//! kicad-cli-rs sch export netlist /tmp/wire/wire_demo.kicad_sch -o /tmp/wire/wire_demo.net
//! kicad-cli-rs sch export svg --output /tmp/wire /tmp/wire/wire_demo.kicad_sch
//! ```
//!
//! The circuit: +5V through a series R1 to a VOUT rail, with a shunt C1 and an
//! R2/R3 divider hanging off it.
//!
//! ```text
//!   +5V ──[R1]──┬─────────┬          ← VOUT trunk, SPLIT at the tee
//!               │         │
//!              [C1]      [R2]
//!               │         │
//!              GND       [R3]
//!                         │
//!                        GND
//! ```
//!
//! **The rule this example exists to show** (`BLOCK-AUTHOR-GUIDE.md`
//! §"Routing with wires"): a wire END landing in the MIDDLE of another wire
//! does not connect on its own, and adding only a junction there connects in
//! this port and in KiCad ≥ 2026-03 but *not* in any 9.0.x. `b.tee(p)` removes
//! the ambiguity by splitting the trunk as well as adding the dot, so the
//! sheet nets the same way wherever it is opened. The GUI's wire tool does the
//! same split; a programmatic author has to ask for it.

use std::path::PathBuf;

use trailcam_gen::builder::*;

const SYMS: &str = "/usr/share/kicad/symbols";

/// 1.27 mm grid units → mm. Every coordinate here is on-grid; `at()` snaps to
/// the same grid, so what you compute is what you get.
fn g(n: f64) -> f64 {
    n * 1.27
}

fn main() {
    let dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "/tmp/wire".to_string()),
    );

    let mut b = Builder::new("wire-routed RC divider (no labels)");
    b.load_lib("Device", &format!("{SYMS}/Device.kicad_sym"));
    b.load_lib("power", &format!("{SYMS}/power.kicad_sym"));

    let rail = g(40.0); // y of the VOUT trunk

    // --- +5V ──[R1]── : R1 is R90, i.e. horizontal (see `Rot`) ------------
    let v5 = b.place_real("power:+5V", "#PWR01", "+5V", "", g(30.0), rail);
    let r1 = b.place_real_rot("Device:R", "R1", "100R", "", g(40.0), rail, Rot::R90, Mirror::None);
    b.wire(v5.pin("1"), r1.pin("1"));

    // --- the VOUT trunk, with a proper tee at C1 --------------------------
    let t_c1 = at(g(50.0), rail); // above C1
    let t_r2 = at(g(60.0), rail); // above R2
    b.wires(&[r1.pin("2"), t_c1, t_r2]); // the trunk as one run
    let c1 = b.place_real("Device:C", "C1", "100n", "", g(50.0), g(50.0));
    b.wire(t_c1, c1.pin("1")); // the branch arrives at t_c1 …
    b.tee(t_c1); // … and `tee` splits the trunk there + adds the dot

    // --- R2 / R3 divider --------------------------------------------------
    // `Device:R` gives no library offset for its Value, so it falls back to
    // "just below the body" — which on a vertical part in a vertical run is
    // exactly where the wire to the next part is. Nothing in the Builder knows
    // about the wires, so put the values out to the side by hand.
    let r2 = b.place_with(Place::real("Device:R", "R2", "10k", "", g(60.0), g(50.0)).value_at(-4.0, 0.0));
    let r3 = b.place_with(Place::real("Device:R", "R3", "10k", "", g(60.0), g(60.0)).value_at(-4.0, 0.0));
    b.wire(t_r2, r2.pin("1"));
    b.wire(r2.pin("2"), r3.pin("1"));

    // --- grounds ----------------------------------------------------------
    for (refdes, pin) in [("#PWR02", c1.pin("2")), ("#PWR03", r3.pin("2"))] {
        let gnd = Vector2I::new(pin.x, pin.y + mm(g(3.0)));
        b.wire(pin, gnd);
        b.place_real(
            "power:GND",
            refdes,
            "GND",
            "",
            gnd.x as f64 / 10_000.0,
            gnd.y as f64 / 10_000.0,
        );
    }

    let path = b.save(&dir, "wire_demo").expect("save");
    println!("wrote {}", path.display());
}
