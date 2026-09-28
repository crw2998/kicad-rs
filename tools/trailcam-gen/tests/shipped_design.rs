//! The design this crate ships must lint clean — and keep its netlist while
//! doing so.
//!
//! N2's round-7 hand-off named two geometry bugs in it with coordinates:
//!
//! * `#PWR01 (+12V)` at `(25.40, 46.99)` with its glyph reaching **up** to
//!   y=44.45, and `#PWR02 (GND)` at `(25.40, 44.45)` with its glyph reaching
//!   **down** to 46.99 — two power symbols in the same 2.54 mm, with the +12V
//!   arrow tip resting on the GND stub. Root cause: `Conn_01x02` put `+12V` on
//!   the LOWER pin, so the up-pointing and down-pointing glyphs faced each
//!   other. Fixed in `power.rs` by making `+12V` the upper pin.
//! * `C5.Reference` sitting over an unrelated wire 1.27 mm above its origin —
//!   the bbox field fallback, on a part whose neighbour's stub runs through
//!   exactly there. Fixed with `fields_beside(Side::Left)`.
//!
//! Running `lint()` over the whole design turned up **40** findings rather than
//! the two, in five more places plus one duplicated wire; they are all fixed
//! here, each with a comment at the site saying which lint kind it was. The
//! assertion is the full `assert_clean()`, because a budget is a licence to
//! drift.

use std::collections::BTreeMap;

use trailcam_gen::builder::Builder;
use trailcam_gen::{camera, common, esp32, power, sdcard};

fn design() -> Builder {
    let mut b = Builder::new("12V Trail Camera — ESP32 + OV2640 + microSD");
    common::define_common(&mut b);
    power::build(&mut b);
    esp32::build(&mut b);
    camera::build(&mut b);
    sdcard::build(&mut b);
    b
}

/// Every lint category, over the real design. This is the strongest single
/// check in the crate: a clean lint on a 330 × 220 mm five-block sheet.
#[test]
fn the_shipped_design_lints_clean() {
    let report = design().lint();
    assert!(report.is_empty(), "the shipped design must lint clean:\n{report}");
}

/// The lint fixes moved parts, re-routed four power stubs and re-ordered a
/// connector's pins. None of that may change what is connected to what.
#[test]
fn the_lint_fixes_did_not_change_the_netlist() {
    let dir = std::env::temp_dir().join("trailcam_gen_shipped");
    let _ = std::fs::remove_dir_all(&dir);
    let root = design().save(&dir, "trailcam").expect("save");

    let sch = kicad_sch_conn::Schematic::load(&root).expect("loads");
    let graph = kicad_sch_conn::ConnectionGraph::calculate(&sch);
    let nets: BTreeMap<String, Vec<String>> = kicad_sch_conn::netlist_nets(&graph)
        .iter()
        .map(|n| {
            let mut nodes: Vec<String> = n
                .nodes
                .iter()
                .map(|nd| format!("{}.{}", nd.reference, nd.pin))
                .collect();
            nodes.sort();
            (n.name.clone(), nodes)
        })
        .collect();

    // A net with ONE node is a connection that was meant to happen and did not
    // — exactly what a mis-moved label or power symbol produces. Two classes are
    // single-node BY DESIGN and excluded: `unconnected-(…)` is the auto-name for
    // a pin on no net at all (the module's internal-flash pins and the three
    // unused input-only IOs), and `UART_TX`/`UART_RX` are brought out as global
    // labels for a programmer that is not on this schematic.
    let singletons: Vec<&String> = nets
        .iter()
        .filter(|(k, v)| {
            v.len() < 2
                && !k.contains("unconnected-")
                && !k.ends_with("UART_TX")
                && !k.ends_with("UART_RX")
        })
        .map(|(k, _)| k)
        .collect();
    assert!(singletons.is_empty(), "single-node nets: {singletons:?}");

    // The four rails, and the `Conn_01x02` pin order that was swapped.
    let rail = |name: &str| -> Vec<String> {
        nets.iter()
            .find(|(k, _)| k.ends_with(name))
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| panic!("rail {name} is missing from {:?}", nets.keys()))
    };
    for r in ["+12V", "+5V", "+3V3", "GND"] {
        assert!(rail(r).len() > 2, "rail {r}: {:?}", rail(r));
    }
    assert!(
        rail("+12V").contains(&"J1.1".to_string()),
        "J1 pin 1 is still the +12V pin after the pin-order fix: {:?}",
        rail("+12V")
    );
    assert!(rail("GND").contains(&"J1.2".to_string()), "{:?}", rail("GND"));

    // Every contract net still reaches both ends of the design.
    for n in [
        "CAM_SDA", "CAM_SCL", "CAM_VSYNC", "CAM_HREF", "CAM_PCLK", "CAM_XCLK", "CAM_PWDN",
        "CAM_D0", "CAM_D1", "CAM_D2", "CAM_D3", "CAM_D4", "CAM_D5", "CAM_D6", "CAM_D7",
        "SD_CLK", "SD_CMD", "SD_D0", "SD_D1", "SD_D2", "SD_D3",
    ] {
        assert!(rail(n).len() >= 2, "contract net {n}: {:?}", rail(n));
    }

    let _ = std::fs::remove_dir_all(&dir);
}
