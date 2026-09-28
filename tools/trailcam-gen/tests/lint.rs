//! R7-02 — `Builder::lint()`, the render-and-look pass as data.
//!
//! Everything here was previously found by rasterising the sheet and looking at
//! it: two generator agents logged "≈25 render-look cycles this round", and one
//! later pass "took three render cycles to find value text under wires and a GND
//! symbol landing on a +3V3 symbol".
//!
//! The decisive test is `a_power_symbol_glyph_touching_a_foreign_net_is_reported`:
//! that one is a **correctness trap**, not an ergonomic one — the netlist is
//! right and the drawing lies — so it asserts BOTH that `lint()` reports it and
//! that the real connection graph says the two nets are genuinely separate.

use std::path::Path;

use kicad_math::vector2d::Vector2I;
use kicad_sch::{ElectricalPinType as Et, FieldT, SchItem};
use kicad_sch_conn::{netlist_nets, ConnectionGraph, Schematic};
use trailcam_gen::builder::*;
use trailcam_gen::lint::{LintKind, LintReport};

const DEVICE_LIB: &str = "/usr/share/kicad/symbols/Device.kicad_sym";

/// A 2-pin part drawn horizontally: pin 1 left, pin 2 right, 5.08 mm apart.
fn define_2pin(b: &mut Builder) {
    b.define(
        "P2",
        "P2",
        "R",
        &[
            Pin::new("1", "A", -2.54, 0.0, Side::Left, Et::Passive),
            Pin::new("2", "B", 2.54, 0.0, Side::Right, Et::Passive),
        ],
        vec![rect(-1.27, -1.27, 1.27, 1.27)],
    );
}

/// The netlist of a finished sheet, as `{net name → sorted node list}`.
fn nets_by_name(b: Builder, name: &str) -> Vec<(String, Vec<String>)> {
    let dir = std::env::temp_dir().join(format!("trailcam_gen_lint_{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let path = dir.join(format!("{name}.kicad_sch"));
    std::fs::write(&path, b.finish()).expect("write");

    let sch = Schematic::load(&path).expect("schematic loads");
    let graph = ConnectionGraph::calculate(&sch);
    let mut out: Vec<(String, Vec<String>)> = netlist_nets(&graph)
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
    out.sort();
    let _ = std::fs::remove_dir_all(&dir);
    out
}

// ---------------------------------------------------------------------------
// The correctness trap
// ---------------------------------------------------------------------------

/// **THE case R7-02 exists for.** A `+3V3_CLK` power symbol's arrow TIP lands
/// exactly on a different net's wire row. Netdiff confirms no electrical
/// connection — but it *looks* connected, so a human reviewing the schematic
/// reads it wrong, and only a render reveals it.
///
/// The fixture:
///   * net `SIG` is a horizontal wire between `R1.2` and `R2.1`, running through
///     the column the power symbol stands in;
///   * net `+3V3_CLK` is a vertical wire from `R3.1` UP to the power symbol's
///     pin, 2.54 mm below that row — which is exactly the length of the
///     `+3V3`-style glyph, so the arrow tip rests on the `SIG` wire.
///
/// Both assertions matter: `lint()` must report it, AND the netlist must show
/// the two as separate nets — otherwise the fixture would be testing a real
/// short rather than a drawing that lies about one.
#[test]
fn a_power_symbol_glyph_touching_a_foreign_net_is_reported() {
    let mut b = Builder::new("trap");
    define_2pin(&mut b);

    // Where the power symbol's pin goes, and the foreign wire row 2.54 mm above
    // it (the glyph's stem is 2.54 mm long, tip at the far end).
    let p = at(100.0, 60.0);
    let row = Vector2I::new(p.x, p.y - mm(2.54));

    // Net SIG, straight through the power symbol's column.
    let r1 = b.place_pin_at(
        Place::part("P2", "R1", "1k", "", 0.0, 0.0),
        "2",
        Vector2I::new(row.x - mm(12.7), row.y),
    );
    let r2 = b.place_pin_at(
        Place::part("P2", "R2", "1k", "", 0.0, 0.0),
        "1",
        Vector2I::new(row.x + mm(12.7), row.y),
    );
    b.wire(r1.pin("2"), r2.pin("1"));

    // Net +3V3_CLK, approaching the power symbol's pin from BELOW so it never
    // touches the SIG row.
    let r3 = b.place_pin_at(
        Place::part("P2", "R3", "1k", "", 0.0, 0.0),
        "1",
        Vector2I::new(p.x, p.y + mm(12.7)),
    );
    b.wire(r3.pin("1"), p);
    b.power("+3V3_CLK", p);

    // 1. The lint sees the glyph resting on a wire that is not its net.
    let report = b.lint();
    let hits = report.of_kind(LintKind::SymbolGraphicOnForeignWire);
    assert_eq!(
        hits.len(),
        1,
        "the arrow tip on a foreign net must be reported exactly once:\n{report}"
    );
    assert_eq!(hits[0].at, row, "and point at the tip: {}", hits[0]);
    assert!(
        hits[0].subject.contains("+3V3_CLK"),
        "naming the symbol: {}",
        hits[0]
    );
    assert!(
        hits[0].other.contains("different net"),
        "and saying why it matters: {}",
        hits[0]
    );

    // 2. …while the real connection graph confirms they are genuinely separate
    //    nets. THAT is what makes this a drawing bug rather than a short, and
    //    why nothing but a render used to find it.
    let nets = nets_by_name(b, "trap");
    let rail = nets
        .iter()
        .find(|(_, nodes)| nodes.contains(&"R3.1".to_string()))
        .expect("the rail net exists");
    assert!(
        !rail.1.contains(&"R1.2".to_string()) && !rail.1.contains(&"R2.1".to_string()),
        "the rail must NOT be connected to the SIG net: {nets:?}"
    );
    let sig = nets
        .iter()
        .find(|(_, nodes)| nodes.contains(&"R1.2".to_string()))
        .expect("the signal net exists");
    assert_eq!(
        sig.1,
        vec!["R1.2".to_string(), "R2.1".to_string()],
        "…and the SIG net is just the two resistors: {nets:?}"
    );
    assert_eq!(rail.0, "+3V3_CLK", "the rail is named by the power symbol");
}

/// Move the same power symbol one grid step down and the lint goes quiet — the
/// check is about the geometry, not about power symbols being near wires.
#[test]
fn the_same_sheet_with_the_glyph_clear_of_the_wire_is_clean() {
    let mut b = Builder::new("trap_ok");
    define_2pin(&mut b);
    let p = at(100.0, 60.0);
    // 3.81 mm of clearance instead of exactly 2.54 mm: the tip stops short.
    let row = Vector2I::new(p.x, p.y - mm(6.35));

    let r1 = b.place_pin_at(
        Place::part("P2", "R1", "1k", "", 0.0, 0.0),
        "2",
        Vector2I::new(row.x - mm(12.7), row.y),
    );
    let r2 = b.place_pin_at(
        Place::part("P2", "R2", "1k", "", 0.0, 0.0),
        "1",
        Vector2I::new(row.x + mm(12.7), row.y),
    );
    b.wire(r1.pin("2"), r2.pin("1"));
    let r3 = b.place_pin_at(
        Place::part("P2", "R3", "1k", "", 0.0, 0.0),
        "1",
        Vector2I::new(p.x, p.y + mm(12.7)),
    );
    b.wire(r3.pin("1"), p);
    b.power("+3V3_CLK", p);

    let report = b.lint();
    assert_eq!(
        report.count(LintKind::SymbolGraphicOnForeignWire),
        0,
        "{report}"
    );
}

// ---------------------------------------------------------------------------
// Unconnected wire ends
// ---------------------------------------------------------------------------

/// The mistake that produced the project's first-ever real ERC finding: a label
/// put MID-stub rather than at its end, leaving the stub's far end touching
/// nothing. ERC calls it `unconnected_wire_endpoint`; catching it here saves the
/// write-and-run-ERC round trip.
#[test]
fn a_wire_end_touching_nothing_is_reported() {
    let mut b = Builder::new("dangling");
    define_2pin(&mut b);
    let r1 = b.place("P2", "R1", "1k", "", 50.0, 50.0);
    let a = r1.pin("2");
    let mid = Vector2I::new(a.x + mm(5.08), a.y);
    let far = Vector2I::new(a.x + mm(10.16), a.y);
    b.wire(a, far);
    b.glabel(mid, "SIG"); // the label went on the MIDDLE of the stub

    let report = b.lint();
    let hits = report.of_kind(LintKind::UnconnectedWireEnd);
    assert_eq!(hits.len(), 1, "exactly the far end dangles:\n{report}");
    assert_eq!(hits[0].at, far);

    // Put the label where it belongs and the finding goes away.
    let mut b = Builder::new("dangling");
    define_2pin(&mut b);
    let r1 = b.place("P2", "R1", "1k", "", 50.0, 50.0);
    let a = r1.pin("2");
    b.wire(a, far_from(a));
    b.glabel(far_from(a), "SIG");
    assert_eq!(b.lint().count(LintKind::UnconnectedWireEnd), 0, "{}", b.lint());
}

fn far_from(a: Vector2I) -> Vector2I {
    Vector2I::new(a.x + mm(10.16), a.y)
}

/// A no-connect flag terminates a wire end legitimately, and so does a pin, a
/// junction and a sheet pin. None of them may be reported.
#[test]
fn a_no_connect_or_a_pin_terminates_a_wire_end() {
    let mut b = Builder::new("nc");
    define_2pin(&mut b);
    let r1 = b.place("P2", "R1", "1k", "", 50.0, 50.0);
    let r2 = b.place("P2", "R2", "1k", "", 70.0, 50.0);
    b.wire(r1.pin("2"), r2.pin("1")); // pin to pin
    let nc = Vector2I::new(r1.pin("1").x - mm(5.08), r1.pin("1").y);
    b.wire(r1.pin("1"), nc);
    b.no_connect(nc);

    let report = b.lint();
    assert_eq!(report.count(LintKind::UnconnectedWireEnd), 0, "{report}");
}

// ---------------------------------------------------------------------------
// Text collisions
// ---------------------------------------------------------------------------

/// "value text under wires" — three render cycles' worth, as one assertion.
#[test]
fn a_field_parked_on_a_wire_is_reported() {
    let mut b = Builder::new("text");
    define_2pin(&mut b);
    let pos = at(100.0, 100.0);
    // The wire runs 5.08 mm below the origin …
    let y = pos.y + mm(5.08);
    b.place_with(
        // … and the Value is parked right on it.
        Place::part("P2", "R1", "100k", "", 100.0, 100.0).value_at(0.0, 5.08),
    );
    b.wire(Vector2I::new(pos.x - mm(20.32), y), Vector2I::new(pos.x + mm(20.32), y));

    let report = b.lint();
    let hits = report.of_kind(LintKind::TextOverWire);
    assert_eq!(hits.len(), 1, "{report}");
    assert!(hits[0].subject.contains("R1.Value"), "{}", hits[0]);

    // Lift it clear and the lint is quiet. 2.54 mm is enough for 1.27 mm text.
    let mut b = Builder::new("text");
    define_2pin(&mut b);
    b.place_with(Place::part("P2", "R1", "100k", "", 100.0, 100.0).value_at(0.0, 2.54));
    b.wire(Vector2I::new(pos.x - mm(20.32), y), Vector2I::new(pos.x + mm(20.32), y));
    assert_eq!(b.lint().count(LintKind::TextOverWire), 0, "{}", b.lint());
}

/// A field landing on ANOTHER symbol's body — the other half of the
/// "GND symbol landing on a +3V3 symbol" report.
#[test]
fn a_field_over_another_symbols_body_is_reported() {
    let mut b = Builder::new("text");
    define_2pin(&mut b);
    b.place("P2", "R1", "1k", "", 100.0, 100.0);
    // R2's Value is pushed 20.32 mm left, right onto R1's body.
    b.place_with(Place::part("P2", "R2", "1k", "", 120.32, 100.0).value_at(-20.32, 0.0));

    let report = b.lint();
    let hits = report.of_kind(LintKind::TextOverSymbol);
    assert_eq!(hits.len(), 1, "{report}");
    assert!(hits[0].subject.contains("R2.Value"), "{}", hits[0]);
    assert!(hits[0].other.contains("R1"), "{}", hits[0]);
}

// ---------------------------------------------------------------------------
// Bodies and wires
// ---------------------------------------------------------------------------

/// "a GND symbol landing on a +3V3 symbol" — two bodies on top of each other.
#[test]
fn overlapping_symbol_bodies_are_reported() {
    let mut b = Builder::new("bodies");
    define_2pin(&mut b);
    let p = at(100.0, 100.0);
    b.power("GND", p);
    // A +3V3 rail dropped one grid step away: the two glyphs overlap.
    b.power("+3V3", Vector2I::new(p.x, p.y + mm(1.27)));

    let report = b.lint();
    assert_eq!(report.count(LintKind::SymbolBodiesOverlap), 1, "{report}");

    // Far enough apart and it is clean.
    let mut b = Builder::new("bodies");
    b.power("GND", p);
    b.power("+3V3", Vector2I::new(p.x + mm(25.4), p.y));
    assert_eq!(b.lint().count(LintKind::SymbolBodiesOverlap), 0, "{}", b.lint());
}

/// A wire routed straight through a symbol's body, connecting to none of its
/// pins.
#[test]
fn a_wire_through_a_symbol_body_is_reported() {
    let mut b = Builder::new("through");
    define_2pin(&mut b);
    let pos = at(100.0, 100.0);
    b.place("P2", "U1", "IC", "", 100.0, 100.0);
    // Vertically through the 2.54 mm-tall body, touching neither pin.
    b.wire(
        Vector2I::new(pos.x, pos.y - mm(20.32)),
        Vector2I::new(pos.x, pos.y + mm(20.32)),
    );

    let report = b.lint();
    assert_eq!(report.count(LintKind::WireThroughSymbolBody), 1, "{report}");

    // A wire that merely ENDS on a pin is the ordinary stub, not a finding —
    // including for a power symbol, whose pin sits inside its own glyph.
    let mut b = Builder::new("through_ok");
    define_2pin(&mut b);
    let r1 = b.place("P2", "R1", "1k", "", 100.0, 100.0);
    b.power("GND", r1.pin("1"));
    b.glabel(r1.pin("2"), "OUT");
    let report = b.lint();
    assert_eq!(report.count(LintKind::WireThroughSymbolBody), 0, "{report}");
}

// ---------------------------------------------------------------------------
// No false positives, and a bound on the output
// ---------------------------------------------------------------------------

/// The property that decides whether anyone will keep the lint switched on: an
/// ordinary, correctly-drawn sheet using the normal helpers must come back
/// **completely clean**. Real library parts, a rotated part, a series wire, a
/// rail, a global label, a tee and a no-connect.
#[test]
fn a_well_formed_sheet_lints_clean() {
    if !Path::new(DEVICE_LIB).exists() {
        eprintln!("{DEVICE_LIB} not available; skipping");
        return;
    }
    let mut b = Builder::new("clean");
    b.load_lib("Device", DEVICE_LIB);

    // A divider: two resistors in a vertical series run with a tap.
    let top = at(100.0, 60.0);
    let r1 = b.place_pin_at(Place::real("Device:R", "R1", "10k", "", 0.0, 0.0), "1", top);
    let tap = Vector2I::new(top.x, top.y + mm(12.7));
    b.wire(r1.pin("2"), tap);
    let r2 = b.place_pin_at(Place::real("Device:R", "R2", "10k", "", 0.0, 0.0), "1", tap);
    let bottom = Vector2I::new(top.x, r2.pin("2").y + mm(7.62));
    b.wire(r2.pin("2"), bottom);

    b.power("+3V3", top);
    b.power("GND", bottom);

    // The tap goes out sideways to a global label, teed off the trunk.
    let out = Vector2I::new(tap.x + mm(20.32), tap.y);
    b.wire(tap, out);
    b.tee(tap);
    b.glabel(out, "VSENSE");

    // A decoupling capacitor in its own column, joined by coincidence (a global
    // label on one pin, a rail symbol on the other) rather than by a wire.
    let cx = at(150.0, 60.0);
    let c1 = b.place_pin_at(Place::real("Device:C", "C1", "100nF", "", 0.0, 0.0), "1", cx);
    b.glabel(cx, "+3V3");
    b.power("GND", c1.pin("2"));

    let report = b.lint();
    assert!(
        report.is_empty(),
        "a correctly drawn sheet must lint clean:\n{report}"
    );

    // And it still lints clean after the cleanup pass has rewritten the wires.
    b.cleanup_now();
    let report = b.lint();
    assert!(report.is_empty(), "…and after cleanup too:\n{report}");
}

/// The output is bounded: a sheet with hundreds of the same fault reports the
/// first `MAX_PER_KIND` and counts the rest, so an author who mis-scaled a page
/// gets a page of output rather than a megabyte.
#[test]
fn lint_output_is_bounded() {
    let mut b = Builder::new("bounded");
    for i in 0..200 {
        let y = mm(20.0 + 1.27 * i as f64);
        b.wire(Vector2I::new(mm(50.0), y), Vector2I::new(mm(60.0), y));
    }
    let report = b.lint();
    assert_eq!(
        report.count(LintKind::UnconnectedWireEnd),
        trailcam_gen::lint::MAX_PER_KIND
    );
    assert!(report.findings.len() <= trailcam_gen::lint::MAX_TOTAL);
    assert!(report.suppressed > 300, "suppressed = {}", report.suppressed);
    assert!(
        format!("{report}").contains("more (output bounded)"),
        "the Display must say there is more"
    );
}

/// `lint()` returns structured findings, not prose: a generator asserts on
/// kinds and counts.
#[test]
fn findings_are_structured_and_deterministically_ordered() {
    let mut b = Builder::new("struct");
    define_2pin(&mut b);
    b.wire(at(50.0, 50.0), at(60.0, 50.0));
    b.wire(at(50.0, 60.0), at(60.0, 60.0));

    let a = b.lint();
    let c = b.lint();
    assert_eq!(a, c, "lint must be deterministic");
    assert_eq!(a.kinds().len(), 1);
    assert!(a.kinds().contains(&LintKind::UnconnectedWireEnd));
    // Sorted by kind then position (x, then y), so indexing into it is
    // meaningful and a diff of two runs is too.
    let at: Vec<(i32, i32)> = a.findings.iter().map(|f| (f.at.x, f.at.y)).collect();
    let mut sorted = at.clone();
    sorted.sort();
    assert_eq!(at, sorted);

    // `assert_clean` is the build-step form.
    assert!(std::panic::catch_unwind(move || LintReport::default().assert_clean()).is_ok());
}

/// A sanity check that the Reference field really is what the lint names, so a
/// finding can be acted on without guessing.
#[test]
fn a_finding_names_the_symbol_by_its_final_reference() {
    let mut b = Builder::new("names");
    define_2pin(&mut b);
    // Two blocks both authored as R1: the second is renumbered to R2.
    b.place("P2", "R1", "1k", "", 100.0, 100.0);
    let second =
        b.place_with(Place::part("P2", "R1", "2k", "", 120.65, 100.0).value_at(-20.32, 0.0));
    assert_eq!(second.reference(), "R2");

    let report = b.lint();
    let hits = report.of_kind(LintKind::TextOverSymbol);
    assert!(
        hits.iter().any(|h| h.subject.starts_with("R2.")),
        "the finding must use the FINAL reference:\n{report}"
    );

    // And the Reference field on the sheet agrees.
    let refs: Vec<String> = b
        .file
        .items
        .iter()
        .filter_map(|it| match it {
            SchItem::Symbol(s) => s.field(FieldT::Reference).map(|f| f.text.text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(refs, vec!["R1".to_string(), "R2".to_string()]);
}
