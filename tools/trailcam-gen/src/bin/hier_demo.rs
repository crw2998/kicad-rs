//! Worked example: a two-sheet hierarchy authored entirely through the
//! `Builder` API — no direct `b.file` pokes.
//!
//! ```sh
//! cargo run -p trailcam-gen --bin hier_demo -- scratch/hier_demo
//! ```
//!
//! Writes `hier.kicad_sch` (the root) + `divider.kicad_sch` (the child) +
//! `trailcam.kicad_sym` / `power.kicad_sym` + a project `sym-lib-table`.
//! Plot the root with `kicad-cli-rs sch export svg`.
//!
//! Everything the hierarchical file format needs — each symbol's instance path
//! `/<root uuid>/<sheet item uuid>`, the `(sheet …)` item's own `(instances)`
//! block with its page number, and the root-only `(sheet_instances …)` — is
//! derived by `save()`. See `tests/hierarchy.rs` for the structural
//! assertions and the KiCad C++ citations behind them.

use kicad_sch::{ElectricalPinType as Et, LabelFlagShape, SheetSide};
use trailcam_gen::builder::*;

fn main() {
    let dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "scratch/hier_demo".to_string());
    let dir = std::path::PathBuf::from(dir);

    let mut b = Builder::new("hierarchy demo");
    b.define(
        "R",
        "R",
        "R",
        &[
            Pin::new("1", "1", 0.0, -3.81, Side::Top, Et::Passive),
            Pin::new("2", "2", 0.0, 3.81, Side::Bottom, Et::Passive),
        ],
        vec![rect(-1.016, -2.54, 1.016, 2.54)],
    );

    // --- the child sheet, and its two terminals ---------------------------
    let div = b.sheet("divider", "divider", SheetRect::new(88.9, 33.02, 25.4, 25.4));
    let pin_in = b.sheet_pin(div, "IN", SheetSide::Left, 7.62);
    let pin_out = b.sheet_pin_shaped(div, "OUT", SheetSide::Right, 15.24, LabelFlagShape::Output);

    {
        let c = b.sheet_body(div);
        let r1 = c.place("R", "R1", "10k", "", 50.8, 40.64);
        let r2 = c.place("R", "R2", "10k", "", 50.8, 55.88);
        c.wire(r1.pin("2"), r2.pin("1"));
        c.power("GND", r2.pin("2"));

        let in_pt = at(50.8, 30.48);
        c.wire(in_pt, r1.pin("1"));
        c.hier_label(in_pt, "IN", LabelFlagShape::Input);

        let tap = at(50.8, 48.26);
        let out_pt = at(63.5, 48.26);
        c.wires(&[tap, out_pt]);
        c.tee(tap);
        c.hier_label(out_pt, "OUT", LabelFlagShape::Output);

        c.text(at(40.64, 71.12), "divider: 10k / 10k");
    }

    // --- the root ---------------------------------------------------------
    b.power("+5V", at(76.2, 33.02));
    b.wires(&[at(76.2, 33.02), at(76.2, 40.64), pin_in]);

    let r3 = b.place("R", "R3", "1k", "", 127.0, 55.88);
    b.wires(&[pin_out, at(127.0, 48.26), r3.pin("1")]);
    b.power("GND", r3.pin("2"));

    let root = b.save(&dir, "hier").expect("save");
    eprintln!("wrote {}", root.display());
}
