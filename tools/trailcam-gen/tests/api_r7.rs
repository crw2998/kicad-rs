//! Round-7 authoring-API additions (R7-05, R7-07, R7-08, R7-10, R7-11, R7-12,
//! R7-13 and the Tier-4 `with_lib_name` / `rect_filled`).
//!
//! Every test here is written against a gap two live generators reported, and
//! each one fails on the pre-round-7 API — mostly by not compiling, which is
//! the honest "before" for a missing call. The two that could regress silently
//! instead of loudly are marked: `a_reference_renamed_after_placement_reaches_
//! the_instance_path` (R7-11, the silent-data-loss case) and
//! `a_repeated_sheets_instance_refs_can_be_pinned` (R7-10).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kicad_eda::eda_shape::FillT;
use kicad_sch::{
    ElectricalPinType as Et, LabelFlagShape, LibSymbolDrawing, SchItem, SchSymbol, SheetSide,
    SpinStyle,
};
use trailcam_gen::builder::*;
use trailcam_gen::lint::LintKind;

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/// A vertical 2-pin passive with `Device:R` geometry.
fn define_r(b: &mut Builder) {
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
}

struct Written {
    dir: PathBuf,
    root: PathBuf,
}

impl Drop for Written {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn write(b: Builder, tag: &str, name: &str) -> Written {
    let dir = std::env::temp_dir().join(format!("trailcam_gen_r7_{tag}"));
    let _ = std::fs::remove_dir_all(&dir);
    let root = b.save(&dir, name).expect("save");
    Written { dir, root }
}

fn parse(path: &Path) -> kicad_sch::SchematicFile {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    kicad_sch::SchIoKicadSexprParser::new(&bytes, path.to_string_lossy())
        .parse_schematic()
        .unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn symbols(file: &kicad_sch::SchematicFile) -> Vec<&SchSymbol> {
    file.items
        .iter()
        .filter_map(|it| match it {
            SchItem::Symbol(s) => Some(&**s),
            _ => None,
        })
        .collect()
}

/// path → resolved reference, for every instance of every symbol in a file.
fn instance_refs(file: &kicad_sch::SchematicFile) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for s in symbols(file) {
        for i in &s.instances {
            out.entry(i.path.as_string()).or_default().push(i.reference.clone());
        }
    }
    for v in out.values_mut() {
        v.sort();
    }
    out
}

fn labels(b: &Builder) -> Vec<(&'static str, String, SpinStyle, LabelFlagShape, Vector2I)> {
    b.file
        .items
        .iter()
        .filter_map(|it| match it {
            SchItem::Label(l) => Some((
                "local",
                l.label.text.text.text.clone(),
                l.label.get_spin_style(),
                l.label.shape,
                l.label.text.text.pos,
            )),
            SchItem::GlobalLabel(l) => Some((
                "global",
                l.label.text.text.text.clone(),
                l.label.get_spin_style(),
                l.label.shape,
                l.label.text.text.pos,
            )),
            SchItem::HierLabel(l) => Some((
                "hier",
                l.label.text.text.text.clone(),
                l.label.get_spin_style(),
                l.label.shape,
                l.label.text.text.pos,
            )),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// R7-05 — label APIs
// ---------------------------------------------------------------------------

/// `glabel` could only auto-stub, auto-spin and take the default shape, so both
/// field agents pushed `SchGlobalLabel` onto `file.items` by hand to say
/// Input/Output/Bidi. `glabel_at` is the placement- and shape-controlled form.
#[test]
fn a_global_label_can_be_given_its_spin_and_its_flag_shape() {
    let mut b = Builder::new("glabel_at");
    define_r(&mut b);
    let r = b.place("R", "R1", "1k", "", 50.8, 50.8);
    b.wire(r.pin("1"), at(50.8, 40.64));

    b.glabel_at(at(50.8, 40.64), "CLK", SpinStyle::Up, LabelFlagShape::Output);
    // …and the stubbed-but-shaped form, which is what a pin-side label wants.
    b.glabel_shaped(r.pin("2"), "DATA", LabelFlagShape::Input);

    let ls = labels(&b);
    let clk = ls.iter().find(|l| l.1 == "CLK").expect("CLK label");
    assert_eq!(clk.0, "global");
    assert_eq!(clk.2, SpinStyle::Up, "the spin is the one asked for");
    assert_eq!(clk.3, LabelFlagShape::Output, "the SHAPE is the one asked for");
    assert_eq!(clk.4, at(50.8, 40.64), "glabel_at draws no stub");

    let data = ls.iter().find(|l| l.1 == "DATA").expect("DATA label");
    assert_eq!(data.3, LabelFlagShape::Input);
    assert_ne!(data.4, r.pin("2"), "glabel_shaped still stubs off the pin");

    // The default shape is unchanged for the plain call (a behaviour pin).
    b.glabel(r.pin("1"), "VCC");
    let ls = labels(&b);
    assert_eq!(
        ls.iter().find(|l| l.1 == "VCC").unwrap().3,
        LabelFlagShape::Bidi
    );
}

/// There was **no** local-label call at all — the one thing you need to name a
/// wired net inside one screen.
#[test]
fn a_local_label_can_be_placed_and_names_the_net() {
    let mut b = Builder::new("label");
    define_r(&mut b);
    let r1 = b.place("R", "R1", "1k", "", 50.8, 50.8);
    let r2 = b.place("R", "R2", "1k", "", 76.2, 50.8);
    let mid = at(63.5, 46.99);
    b.wires(&[r1.pin("1"), at(50.8, 46.99), mid, at(76.2, 46.99), r2.pin("1")]);

    b.label_at(mid, "MID", SpinStyle::Right);
    // The pin-side form stubs like `glabel`.
    b.label(r1.pin("2"), "BOTTOM");

    let ls = labels(&b);
    let m = ls.iter().find(|l| l.1 == "MID").expect("MID label");
    assert_eq!(m.0, "local", "a (label …), not a global one");
    assert_eq!(m.2, SpinStyle::Right);
    assert_eq!(m.4, mid, "label_at places exactly where asked");
    assert!(ls.iter().any(|l| l.1 == "BOTTOM" && l.0 == "local"));

    // It really is a net name: the wire run comes out as MID, not as an
    // auto-generated net.
    let w = write(b, "label", "lab");
    let sch = kicad_sch_conn::Schematic::load(&w.root).expect("loads");
    let graph = kicad_sch_conn::ConnectionGraph::calculate(&sch);
    let names: Vec<String> = kicad_sch_conn::netlist_nets(&graph)
        .iter()
        .map(|n| n.name.clone())
        .collect();
    assert!(
        names.iter().any(|n| n.ends_with("MID")),
        "the local label names the net: {names:?}"
    );
}

/// `hier_label` stubbed only from a known pin and chose the spin itself.
#[test]
fn a_hier_label_can_be_given_its_spin() {
    let mut b = Builder::new("hier_label_at");
    let p = at(50.8, 50.8);
    b.hier_label_at(p, "OUT", LabelFlagShape::Output, SpinStyle::Left);
    let ls = labels(&b);
    assert_eq!(ls[0].0, "hier");
    assert_eq!(ls[0].2, SpinStyle::Left);
    assert_eq!(ls[0].3, LabelFlagShape::Output);
    assert_eq!(ls[0].4, p);
}

/// The stagger recipe the docs promise: `text_width_mm` is enough to name every
/// branch of a trunk without the names overprinting, and `lint()` now says so.
///
/// Measured, not assumed: at the default 1.27 mm text height a local label's box
/// is ≈1.75 mm tall and sits ≈0.35 mm clear of its wire, so labels on ADJACENT
/// 2.54 mm rows do *not* collide — the collision is along the run, between names
/// whose rendered widths the author cannot guess. That is exactly the number
/// `text_width_mm` returns.
#[test]
fn staggered_local_labels_do_not_overprint() {
    let names = ["SD_CMD_LONGISH", "SD_CLK_LONGISH", "SD_D0_LONGISH", "SD_D1_LONGISH"];
    let row = 44.45;

    // Naive: one branch every 2.54 mm along the trunk — the pin pitch, and the
    // spacing a generator reaches for when it has no width to work with.
    let mut naive = Builder::new("naive");
    naive.wire(at(38.1, row), at(101.6, row));
    for (i, name) in names.iter().enumerate() {
        naive.label_at(at(50.8 + 2.54 * i as f64, row), name, SpinStyle::Right);
    }
    let overprints = trailcam_gen::lint::lint_file(&naive.file).count(LintKind::TextOverText);

    // Staggered by the MEASURED width of the previous name.
    let mut staggered = Builder::new("staggered");
    let mut x = 50.8;
    let mut last = x;
    for name in names {
        staggered.label_at(at(x, row), name, SpinStyle::Right);
        last = x;
        x += text_width_mm(name, DEFAULT_TEXT_MM) + 1.27;
    }
    staggered.wire(at(38.1, row), at(last + 2.54, row));
    let after = trailcam_gen::lint::lint_file(&staggered.file).count(LintKind::TextOverText);

    assert!(
        overprints > 0,
        "the naive pin-pitch layout must be REPORTED, else the check is useless"
    );
    assert_eq!(after, 0, "the measured stagger clears it ({overprints} before)");
}

// ---------------------------------------------------------------------------
// R7-07 — DNP / user fields / Datasheet
// ---------------------------------------------------------------------------

/// Agents were reaching into `b.file.items.last_mut()` right after `place_with`
/// and relying on the undocumented "the symbol is pushed last".
#[test]
fn dnp_user_fields_and_datasheet_are_set_through_place() {
    let mut b = Builder::new("fields");
    define_r(&mut b);
    b.place_with(
        Place::part("R", "R1", "1k", "R_0402", 50.8, 50.8)
            .dnp(true)
            .no_bom(true)
            .datasheet("https://example.invalid/r.pdf")
            .field("MPN", "RC0402FR-071KL")
            .field("LCSC", "C11702")
            // a repeat replaces rather than duplicating (KiCad requires unique
            // field names)
            .field("MPN", "0402WGF1001TCE")
            .field_visible("Tol", "1%", true),
    );
    b.place_with(Place::part("R", "R2", "2k", "R_0402", 76.2, 50.8));

    let w = write(b, "fields", "fld");
    let file = parse(&w.root);
    let syms = symbols(&file);
    let r1 = syms
        .iter()
        .find(|s| s.field(kicad_sch::FieldT::Reference).unwrap().text.text == "R1")
        .expect("R1 round-trips");

    assert!(r1.symbol.dnp, "(dnp yes) survives the write");
    assert!(r1.symbol.excluded_from_bom, "(in_bom no) survives the write");
    assert_eq!(
        r1.field(kicad_sch::FieldT::Datasheet).unwrap().text.text,
        "https://example.invalid/r.pdf"
    );

    let user: BTreeMap<&str, (&str, bool)> = r1
        .fields
        .iter()
        .filter(|f| f.id == kicad_sch::FieldT::User)
        .map(|f| (f.name.as_str(), (f.text.text.as_str(), f.text.visible)))
        .collect();
    assert_eq!(user["MPN"], ("0402WGF1001TCE", false), "last write wins, hidden");
    assert_eq!(user["LCSC"], ("C11702", false));
    assert_eq!(user["Tol"], ("1%", true));
    assert_eq!(
        r1.fields
            .iter()
            .filter(|f| f.id == kicad_sch::FieldT::User && f.name == "MPN")
            .count(),
        1,
        "no duplicate field name"
    );

    let r2 = syms
        .iter()
        .find(|s| s.field(kicad_sch::FieldT::Reference).unwrap().text.text == "R2")
        .expect("R2");
    assert!(!r2.symbol.dnp, "the flag is per-placement, not sticky");
    assert!(!r2.fields.iter().any(|f| f.id == kicad_sch::FieldT::User));
}

// ---------------------------------------------------------------------------
// R7-08 — power at a node vs on a pin, and real power symbols
// ---------------------------------------------------------------------------

/// The same `power()` call silently did two different things depending on
/// whether the point happened to be a pin. The behaviour is now in the name.
#[test]
fn power_at_and_power_on_pin_say_which_behaviour_you_get() {
    let mut b = Builder::new("power split");
    define_r(&mut b);
    let r = b.place("R", "R1", "1k", "", 50.8, 50.8);
    let pin = r.pin("1");

    let wires_before = b.file.items.iter().filter(|i| matches!(i, SchItem::Line(_))).count();
    let on_pin = b.power_on_pin("GND", pin);
    let wires_after = b.file.items.iter().filter(|i| matches!(i, SchItem::Line(_))).count();
    assert_eq!(wires_after, wires_before + 1, "the pin form draws the stub");
    assert_ne!(on_pin.pos(), pin, "…and the glyph sits at the stub's far end");

    let node = at(76.2, 50.8);
    b.wire(at(76.2, 45.72), node);
    assert!(b.is_pin_point(pin), "the predicate power() dispatches on is public");
    assert!(!b.is_pin_point(node), "a wire node is not a pin point");
    let n = b.file.items.iter().filter(|i| matches!(i, SchItem::Line(_))).count();
    let at_node = b.power_at("GND", node);
    assert_eq!(
        b.file.items.iter().filter(|i| matches!(i, SchItem::Line(_))).count(),
        n,
        "the node form draws NOTHING"
    );
    assert_eq!(at_node.pos(), node, "…and the glyph is exactly where asked");
    // Placing the glyph THERE makes it a pin point, of course.
    assert!(b.is_pin_point(node));
}

#[test]
#[should_panic(expected = "is not a pin connection point")]
fn power_on_pin_refuses_a_wire_node() {
    let mut b = Builder::new("power refuse");
    b.power_on_pin("GND", at(50.8, 50.8));
}

/// A real `power:GND` needed `place_real` plus the author's own `#PWR` counter,
/// kept in step with `power()`'s by hand.
#[test]
fn power_real_places_a_library_symbol_and_numbers_it() {
    let dir = std::env::temp_dir().join("trailcam_gen_r7_pwrlib");
    std::fs::create_dir_all(&dir).unwrap();
    let lib = dir.join("power.kicad_sym");

    // A minimal stand-in for KiCad's `power` library whose pin is NOT at the
    // symbol origin — the case `power_real` has to solve for.
    {
        let mut src = Builder::new("lib source");
        src.define(
            "GND",
            "GND",
            "#PWR",
            &[Pin::new("1", "GND", 0.0, -2.54, Side::Top, Et::PowerIn)],
            vec![seg(0.0, -2.54, 0.0, 0.0), seg(-1.27, 0.0, 1.27, 0.0)],
        );
        src.place("GND", "#PWR01", "GND", "", 25.4, 25.4);
        src.save(&dir, "src").unwrap();
    }
    std::fs::rename(dir.join("trailcam.kicad_sym"), &lib).unwrap();

    let mut b = Builder::new("power_real");
    b.load_lib("power", lib.to_str().unwrap());
    define_r(&mut b);
    let r = b.place("R", "R1", "1k", "", 50.8, 50.8);

    let g1 = b.power_real_on_pin("power:GND", r.pin("2"));
    let g2 = b.power_real("power:GND", at(76.2, 50.8));
    // …interleaved with the synthetic form: ONE counter covers the sheet.
    b.power("+3V3", r.pin("1"));

    let refs: Vec<String> = b
        .file
        .items
        .iter()
        .filter_map(|it| match it {
            SchItem::Symbol(s) => Some(s.field(kicad_sch::FieldT::Reference).unwrap().text.text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        refs,
        vec!["R1", "#PWR01", "#PWR02", "#PWR03"],
        "#PWR numbering is automatic and shared"
    );
    // The library symbol's pin — not its origin — landed on the target point.
    assert_eq!(g2.pin("1"), at(76.2, 50.8));
    assert_ne!(g2.pos(), at(76.2, 50.8), "its pin is offset from its origin");
    assert_eq!(g1.pin_list().len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// R7-11 — a Reference renamed after placement (THE silent-loss case)
// ---------------------------------------------------------------------------

fn renamed_hierarchy(rename: impl FnOnce(&mut Builder)) -> Builder {
    let mut b = Builder::new("rename");
    define_r(&mut b);
    let s = b.sheet("stage", "stage", SheetRect::new(63.5, 38.1, 25.4, 20.32));
    let pin_in = b.sheet_pin(s, "IN", SheetSide::Left, 6.35);

    let c = b.sheet_body(s);
    let r = c.place("R", "R1", "1k", "", 50.8, 50.8);
    c.wire(at(50.8, 40.64), r.pin("1"));
    c.hier_label(at(50.8, 40.64), "IN", LabelFlagShape::Input);
    c.power("GND", r.pin("2"));
    rename(c);

    b.power("+5V", at(50.8, 44.45));
    b.wires(&[at(50.8, 44.45), pin_in]);
    b
}

/// **R7-11.** `authored_refs` was captured at `place` time and `save()`
/// re-derived every `(path … (reference …))` from it, ignoring the live
/// Reference field — so a rename after wiring was lost with no warning at all
/// and the reporting agent had to generate the design twice.
///
/// Before the fix the child's instance path carried `R1`; after it, `R7`.
#[test]
fn a_reference_renamed_after_placement_reaches_the_instance_path() {
    let w = write(renamed_hierarchy(|c| c.rename_ref("R1", "R7")), "rename", "ren");
    let child = parse(&w.dir.join("stage.kicad_sch"));

    let refs = instance_refs(&child);
    let (path, got) = refs.iter().next().expect("one instance path");
    assert!(
        got.contains(&"R7".to_string()),
        "the rename must reach the instance path {path}: got {got:?}"
    );
    assert!(
        !got.contains(&"R1".to_string()),
        "and the pre-rename designator must be gone: {got:?}"
    );
    // The field agrees with the instance — nothing to reconcile by hand.
    let live: Vec<String> = symbols(&child)
        .iter()
        .map(|s| s.field(kicad_sch::FieldT::Reference).unwrap().text.text.clone())
        .collect();
    assert!(live.contains(&"R7".to_string()), "{live:?}");
}

/// The same hole from the other side: an author who pokes the Reference FIELD
/// directly (which this crate cannot forbid) is no longer silently ignored —
/// `save()` adopts the live value.
#[test]
fn a_reference_field_poked_directly_is_adopted_not_discarded() {
    let b = renamed_hierarchy(|c| {
        for it in &mut c.file.items {
            if let SchItem::Symbol(s) = it {
                if s.field(kicad_sch::FieldT::Reference).unwrap().text.text == "R1" {
                    s.field_mut(kicad_sch::FieldT::Reference).unwrap().set_text("R9");
                }
            }
        }
    });
    let w = write(b, "poke", "poke");
    let child = parse(&w.dir.join("stage.kicad_sch"));
    let refs = instance_refs(&child);
    let got = refs.values().next().unwrap();
    assert!(got.contains(&"R9".to_string()), "live field wins: {got:?}");
}

#[test]
#[should_panic(expected = "already used on this screen")]
fn renaming_onto_a_taken_designator_is_loud() {
    let mut b = Builder::new("clash");
    define_r(&mut b);
    b.place("R", "R1", "1k", "", 50.8, 50.8);
    b.place("R", "R2", "2k", "", 76.2, 50.8);
    b.rename_ref("R1", "R2");
}

#[test]
#[should_panic(expected = "no placed symbol on this screen has reference")]
fn renaming_something_that_is_not_there_is_loud() {
    let mut b = Builder::new("missing");
    define_r(&mut b);
    b.place("R", "R1", "1k", "", 50.8, 50.8);
    b.rename_ref("R4", "R5");
}

// ---------------------------------------------------------------------------
// R7-10 — per-instance reference designators (called a blocker)
// ---------------------------------------------------------------------------

fn repeated(pin: bool) -> Builder {
    let mut b = Builder::new("channels");
    define_r(&mut b);

    let a = b.sheet("ch1", "channel", SheetRect::new(63.5, 38.1, 25.4, 20.32));
    let a_in = b.sheet_pin(a, "IN", SheetSide::Left, 6.35);

    let c = b.sheet_body(a);
    let r = c.place("R", "R1", "1k", "", 50.8, 50.8);
    c.wire(at(50.8, 40.64), r.pin("1"));
    c.hier_label(at(50.8, 40.64), "IN", LabelFlagShape::Input);
    c.power("GND", r.pin("2"));

    let rect2 = SheetRect::new(114.3, 38.1, 25.4, 20.32);
    let b2 = if pin {
        b.sheet_again_with_refs(a, "ch2", rect2, &[("R1", "R101")])
    } else {
        b.sheet_again(a, "ch2", rect2)
    };
    let b_in = b.sheet_pin(b2, "IN", SheetSide::Left, 6.35);

    b.power("+5V", at(50.8, 44.45));
    b.wires(&[at(50.8, 44.45), a_in]);
    b.wires(&[at(50.8, 44.45), at(50.8, 68.58), at(109.22, 68.58), at(109.22, 44.45), b_in]);
    b
}

/// Just the `R*` instance references, sorted — the power glyph in each instance
/// is not what this test is about.
fn r_refs(file: &kicad_sch::SchematicFile) -> Vec<String> {
    let mut v: Vec<String> = instance_refs(file)
        .into_values()
        .flatten()
        .filter(|r| r.starts_with('R'))
        .collect();
    v.sort();
    v
}

/// **R7-10.** `hier_pass` handed instances 2..n `next_free_ref(used, authored)`,
/// so the second channel's parts were named by allocation order. The reported
/// workaround was to create the repeated sheet LAST and then rewrite the
/// `(path … (reference …))` entries with a Python script.
#[test]
fn a_repeated_sheets_instance_refs_can_be_pinned() {
    // Before: the default still allocates, and it is NOT the number you want.
    let w = write(repeated(false), "unpinned", "chan");
    let child = parse(&w.dir.join("channel.kicad_sch"));
    assert_eq!(instance_refs(&child).len(), 2, "two instance paths");
    let before = r_refs(&child);
    assert_eq!(
        before,
        vec!["R1".to_string(), "R2".to_string()],
        "the default is allocation order, and R2 is NOT a designator anyone chose"
    );

    // After: the map is honoured verbatim.
    let w = write(repeated(true), "pinned", "chan");
    let child = parse(&w.dir.join("channel.kicad_sch"));
    assert_eq!(
        r_refs(&child),
        vec!["R1".to_string(), "R101".to_string()],
        "instance 1 keeps the authored ref and instance 2 carries the PINNED one"
    );
}

#[test]
#[should_panic(expected = "no symbol with that authored reference")]
fn pinning_an_unknown_designator_is_loud() {
    let mut b = Builder::new("bad pin");
    define_r(&mut b);
    let a = b.sheet("ch1", "channel", SheetRect::new(63.5, 38.1, 25.4, 20.32));
    let c = b.sheet_body(a);
    c.place("R", "R1", "1k", "", 50.8, 50.8);
    let b2 = b.sheet_again(a, "ch2", SheetRect::new(114.3, 38.1, 25.4, 20.32));
    b.set_instance_ref(b2, "R4", "R104");
    let _ = b.finish_all("x");
}

#[test]
#[should_panic(expected = "pinned twice")]
fn pinning_two_instances_to_one_designator_is_loud() {
    let mut b = Builder::new("dup pin");
    define_r(&mut b);
    let a = b.sheet("ch1", "channel", SheetRect::new(63.5, 38.1, 25.4, 20.32));
    let c = b.sheet_body(a);
    c.place("R", "R1", "1k", "", 50.8, 50.8);
    let b2 = b.sheet_again(a, "ch2", SheetRect::new(114.3, 38.1, 25.4, 20.32));
    let b3 = b.sheet_again(a, "ch3", SheetRect::new(165.1, 38.1, 25.4, 20.32));
    b.set_instance_ref(b2, "R1", "R101");
    b.set_instance_ref(b3, "R1", "R101");
    let _ = b.finish_all("x");
}

// ---------------------------------------------------------------------------
// R7-12 — translate
// ---------------------------------------------------------------------------

/// Re-homing a flat block onto its own page needed a hand-written shifter over
/// every item kind, and "silently ignores some child kinds" is the hazard.
#[test]
fn translate_moves_every_item_kind_it_claims_to() {
    let mut b = Builder::new("translate");
    define_r(&mut b);
    let r = b.place_with(
        Place::part("R", "R1", "1k", "R_0402", 50.8, 50.8).field_visible("MPN", "X", true),
    );
    b.wire(r.pin("1"), at(50.8, 40.64));
    b.junction(at(50.8, 40.64));
    b.no_connect(at(50.8, 63.5));
    b.glabel_at(at(50.8, 40.64), "CLK", SpinStyle::Up, LabelFlagShape::Output);
    b.label_at(at(50.8, 43.18), "MID", SpinStyle::Right);
    b.hier_label_at(at(50.8, 35.56), "IN", LabelFlagShape::Input, SpinStyle::Up);
    b.text(at(25.4, 25.4), "a note");
    let s = b.sheet("child", "child", SheetRect::new(101.6, 38.1, 25.4, 20.32));
    let sp = b.sheet_pin(s, "IN", SheetSide::Left, 6.35);
    {
        let c = b.sheet_body(s);
        let cr = c.place("R", "R1", "1k", "", 50.8, 50.8);
        c.wire(at(50.8, 40.64), cr.pin("1"));
        c.hier_label(at(50.8, 40.64), "IN", LabelFlagShape::Input);
    }

    let before = snapshot(&b);
    let (dx, dy) = (25.4, 12.7);
    b.translate(dx, dy);
    let after = snapshot(&b);

    assert_eq!(before.len(), after.len());
    assert!(!before.is_empty());
    let d = (mm(dx), mm(dy));
    for ((kind, p0), (_, p1)) in before.iter().zip(&after) {
        assert_eq!(
            (p1.x - p0.x, p1.y - p0.y),
            d,
            "{kind} did not move by the offset"
        );
    }
    // The pin map moved with it, so a power symbol still stubs off the pin.
    assert!(b.is_pin_point(at(50.8 + dx, 50.8 - 3.81 + dy)));
    // A sheet pin's connection point moved too.
    assert!(b
        .pending_sheet_pins()
        .contains(&Vector2I::new(sp.x + d.0, sp.y + d.1)));
    // The child screen's own coordinates are untouched (documented).
    let w = write(b, "translate", "tr");
    let child = parse(&w.dir.join("child.kicad_sch"));
    assert_eq!(symbols(&child)[0].pos, at(50.8, 50.8));
}

/// Every point `translate` is responsible for, tagged so a failure names the
/// kind that did not move.
fn snapshot(b: &Builder) -> Vec<(String, Vector2I)> {
    let mut out = Vec::new();
    for it in &b.file.items {
        match it {
            SchItem::Symbol(s) => {
                out.push(("symbol".into(), s.pos));
                for f in &s.fields {
                    out.push((format!("symbol field {}", f.name), f.text.pos));
                }
            }
            SchItem::Line(l) => {
                out.push(("wire start".into(), l.start));
                out.push(("wire end".into(), l.end));
            }
            SchItem::Junction(j) => out.push(("junction".into(), j.pos)),
            SchItem::NoConnect(n) => out.push(("no_connect".into(), n.pos)),
            SchItem::Text(t) => out.push(("text".into(), t.text.pos)),
            SchItem::Label(l) => out.push(("local label".into(), l.label.text.text.pos)),
            SchItem::GlobalLabel(l) => {
                out.push(("global label".into(), l.label.text.text.pos));
                for f in &l.label.fields {
                    out.push((format!("glabel field {}", f.name), f.text.pos));
                }
            }
            SchItem::HierLabel(l) => out.push(("hier label".into(), l.label.text.text.pos)),
            SchItem::Shape(sh) => out.push(("shape".into(), sh.shape.start)),
            _ => {}
        }
    }
    for p in b.pending_sheet_pins() {
        out.push(("sheet pin".into(), p));
    }
    out
}

#[test]
#[should_panic(expected = "does not move")]
fn translate_refuses_a_kind_it_cannot_move() {
    let mut b = Builder::new("refuse");
    // A `(table …)`: `SchTable` is in the model but its per-cell geometry is not
    // something `translate` walks, so it must refuse rather than shift the rest.
    b.file
        .items
        .push(SchItem::Table(kicad_sch::SchTable::default()));
    b.translate(1.27, 1.27);
}

// ---------------------------------------------------------------------------
// R7-13 — sheet pins from the child's own hier labels
// ---------------------------------------------------------------------------

/// "What every generator will need": the author records every hier label while
/// authoring and then asserts the hand-written pin spec covers them.
#[test]
fn sheet_pins_can_be_derived_from_the_childs_hier_labels() {
    let mut b = Builder::new("from labels");
    define_r(&mut b);
    let s = b.sheet("stage", "stage", SheetRect::new(63.5, 38.1, 38.1, 30.48));
    {
        let c = b.sheet_body(s);
        let r = c.place("R", "R1", "1k", "", 50.8, 50.8);
        c.wire(at(50.8, 40.64), r.pin("1"));
        c.hier_label_at(at(50.8, 40.64), "IN", LabelFlagShape::Input, SpinStyle::Up);
        c.wire(r.pin("2"), at(50.8, 63.5));
        c.hier_label_at(at(50.8, 63.5), "OUT", LabelFlagShape::Output, SpinStyle::Bottom);
        assert_eq!(c.hier_label_names(), vec!["IN".to_string(), "OUT".to_string()]);
    }

    let pins = b.sheet_pins_from_labels(
        s,
        &[("IN", SheetSide::Left), ("OUT", SheetSide::Right)],
    );
    assert_eq!(pins.len(), 2);
    assert_eq!(pins[0].0, "IN");
    // Offsets are allocated, one pitch in, and the shapes come from the labels.
    let shapes: BTreeMap<String, LabelFlagShape> = {
        let text = b.finish_all("fl");
        let file = kicad_sch::SchIoKicadSexprParser::new(text[0].1.as_bytes(), "root".to_string())
            .parse_schematic()
            .unwrap();
        file.items
            .iter()
            .filter_map(|it| match it {
                SchItem::Sheet(sh) => Some(sh),
                _ => None,
            })
            .flat_map(|sh| sh.pins.iter())
            .map(|p| (p.label.text.text.text.clone(), p.label.shape))
            .collect()
    };
    assert_eq!(shapes["IN"], LabelFlagShape::Input, "shape is taken from the LABEL");
    assert_eq!(shapes["OUT"], LabelFlagShape::Output);
}

#[test]
#[should_panic(expected = "is not in the side map")]
fn a_hier_label_missing_from_the_side_map_is_loud() {
    let mut b = Builder::new("missing side");
    let s = b.sheet("stage", "stage", SheetRect::new(63.5, 38.1, 38.1, 30.48));
    {
        let c = b.sheet_body(s);
        c.hier_label_at(at(50.8, 40.64), "IN", LabelFlagShape::Input, SpinStyle::Up);
        c.hier_label_at(at(50.8, 50.8), "OUT", LabelFlagShape::Output, SpinStyle::Up);
    }
    b.sheet_pins_from_labels(s, &[("IN", SheetSide::Left)]);
}

// ---------------------------------------------------------------------------
// Tier 4 — the library nickname, and a filled custom body
// ---------------------------------------------------------------------------

/// The nickname was hard-coded to `trailcam`, so `save()` wrote a
/// `trailcam.kicad_sym` into unrelated projects.
#[test]
fn the_custom_library_nickname_is_settable() {
    let mut b = Builder::new("nick");
    b.with_lib_name("nfc_mic");
    define_r(&mut b);
    b.place("R", "R1", "1k", "", 50.8, 50.8);

    let w = write(b, "nick", "proj");
    assert!(
        w.dir.join("nfc_mic.kicad_sym").exists(),
        "the exported library is named after the nickname"
    );
    assert!(!w.dir.join("trailcam.kicad_sym").exists(), "and not after this crate");

    let table = std::fs::read_to_string(w.dir.join("sym-lib-table")).unwrap();
    assert!(table.contains("nfc_mic"), "{table}");
    assert!(!table.contains("trailcam"), "{table}");

    let file = parse(&w.root);
    assert_eq!(symbols(&file)[0].lib_id.format(), "nfc_mic:R");
}

#[test]
#[should_panic(expected = "already been PLACED")]
fn renaming_the_library_after_a_placement_is_loud() {
    let mut b = Builder::new("late nick");
    define_r(&mut b);
    b.place("R", "R1", "1k", "", 50.8, 50.8);
    b.with_lib_name("too_late");
}

/// `rect()` is `FillT::NoFill`, so custom bodies render hollow beside library
/// parts that fill with the background body colour.
#[test]
fn a_custom_body_can_be_filled_like_a_library_part() {
    let mut b = Builder::new("fill");
    b.define(
        "U",
        "U",
        "U",
        &[Pin::new("1", "A", -5.08, 0.0, Side::Left, Et::Passive)],
        vec![rect_filled(-2.54, -2.54, 2.54, 2.54)],
    );
    b.place("U", "U1", "thing", "", 50.8, 50.8);

    let w = write(b, "fill", "fl");
    let file = parse(&w.root);
    let ls = &file.lib_symbols[0].1;
    let fills: Vec<FillT> = ls
        .drawings
        .iter()
        .filter_map(|d| match d {
            LibSymbolDrawing::Shape(sh) => Some(sh.shape.fill),
            _ => None,
        })
        .collect();
    assert_eq!(
        fills,
        vec![FillT::FilledWithBgBodycolor],
        "(fill (type background)) survives the .kicad_sym round trip"
    );
    // …and `rect()` is untouched.
    if let LibSymbolDrawing::Shape(sh) = rect(0.0, 0.0, 1.0, 1.0) {
        assert_eq!(sh.shape.fill, FillT::NoFill);
    }
}

// ---------------------------------------------------------------------------
// Not in the brief: library-local geometry was grid-snapped
// ---------------------------------------------------------------------------

/// **A bug found while clearing the shipped design's lint.** `rect` / `seg` /
/// `poly` built their points with [`at`], which snaps to the 1.27 mm schematic
/// grid. That is right for a *connection point* and wrong for body artwork: it
/// rounded the capacitor's two plates at ±0.508 mm to ±0 mm, i.e. **both plates
/// onto the same line**, collapsed the tapered bars of the synthetic `GND` glyph
/// from 1.905/2.286 mm to 2.54/2.54 mm, and made `Device:R`'s 2.032 mm body
/// 2.54 mm tall.
///
/// Sub-grid library geometry now survives; pin positions still snap.
#[test]
fn library_body_geometry_is_not_snapped_to_the_schematic_grid() {
    let mut b = Builder::new("subgrid");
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
        ],
    );
    let c = b.place("C", "C1", "100nF", "", 50.8, 50.8);

    let w = write(b, "subgrid", "sg");
    let file = parse(&w.root);
    let ls = &file.lib_symbols[0].1;
    let mut plate_y: Vec<i32> = ls
        .drawings
        .iter()
        .filter_map(|d| match d {
            LibSymbolDrawing::Shape(sh) => Some(sh.shape.poly.outline(0).cpoint(0).y),
            _ => None,
        })
        .collect();
    plate_y.sort();
    assert_eq!(
        plate_y,
        vec![mm(-0.508), mm(0.508)],
        "the two plates are 1.016 mm apart, not on top of each other"
    );

    // …and the pin, which IS a connection point, is still on the grid.
    assert_eq!(c.pin("1"), at(50.8, 50.8 - 3.81));
    assert_eq!(c.pin("1").x % mm(1.27), 0);
    assert_eq!(c.pin("1").y % mm(1.27), 0);
}

/// R7-13 (#65): `SCH_SHEET::AutoplaceFields` puts a sheet's name and filename
/// down its SIDES, rotated, for any sheet taller than it is wide — straight
/// through the sheet-pin names — and there was no override.
#[test]
fn a_tall_sheets_fields_can_be_kept_horizontal_or_placed_by_hand() {
    let tall = SheetRect::new(63.5, 38.1, 25.4, 60.96); // taller than wide

    let mut b = Builder::new("tall");
    let s = b.sheet("stage", "stage", tall);
    {
        let c = b.sheet_body(s);
        c.hier_label_at(at(50.8, 50.8), "IN", LabelFlagShape::Input, SpinStyle::Up);
    }
    b.sheet_pin(s, "IN", SheetSide::Left, 6.35);

    let angle_of = |b: &Builder, id: kicad_sch::FieldT| -> f64 {
        let sh = &b.pending_sheet_fields(s);
        sh.iter().find(|(i, _, _)| *i == id).unwrap().2
    };
    assert_eq!(
        angle_of(&b, kicad_sch::FieldT::SheetName),
        90.0,
        "the default really is rotated — the complaint is real"
    );

    b.sheet_fields_horizontal(s);
    assert_eq!(angle_of(&b, kicad_sch::FieldT::SheetName), 0.0);
    assert_eq!(angle_of(&b, kicad_sch::FieldT::SheetFilename), 0.0);

    // …or put it exactly where you want it, from the body's top-left corner.
    b.sheet_field_pos(s, kicad_sch::FieldT::SheetName, 0.0, -5.08);
    let pos = b
        .pending_sheet_fields(s)
        .into_iter()
        .find(|(i, _, _)| *i == kicad_sch::FieldT::SheetName)
        .unwrap()
        .1;
    assert_eq!(pos, Vector2I::new(at(63.5, 38.1).x, at(63.5, 38.1).y - mm(5.08)));
}

/// The kinds `translate` claims to move that no `Builder` call can author yet,
/// pushed onto the screen by hand. "Silently ignores some child kinds" is the
/// hazard R7-12 names, so each one is checked individually.
#[test]
fn translate_moves_the_item_kinds_with_no_builder_call_yet() {
    use kicad_eda::eda_shape::ShapeT;
    use kicad_sch::{sch_bus_entry::BusEntryKind, SchBitmap, SchBusEntry, SchShape, SchTextBox};

    let mut b = Builder::new("odd kinds");

    let mut sh = SchShape::new(ShapeT::Poly, kicad_sch::SchLayerId::Notes, mm(0.1524), FillT::NoFill);
    sh.shape.poly.new_outline();
    for p in [(10.0, 10.0), (20.0, 10.0), (20.0, 20.0)] {
        sh.shape.poly.outline_mut(0).append_with_duplication(at(p.0, p.1), true);
    }
    sh.shape.start = at(10.0, 10.0);
    sh.shape.end = at(20.0, 20.0);
    b.file.items.push(SchItem::Shape(sh));

    let mut tb = SchTextBox::new(kicad_sch::SchLayerId::Notes, mm(0.1524), FillT::NoFill, "boxed");
    tb.shape.shape.start = at(30.0, 30.0);
    tb.shape.shape.end = at(50.0, 40.0);
    tb.text.pos = at(30.0, 30.0);
    b.file.items.push(SchItem::TextBox(tb));

    b.file.items.push(SchItem::BusEntry(SchBusEntry::new(
        BusEntryKind::WireToBus,
        at(60.0, 60.0),
        false,
    )));
    b.file.items.push(SchItem::Bitmap(SchBitmap::new(at(70.0, 70.0))));

    let d = Vector2I::new(mm(25.4), mm(12.7));
    b.translate_iu(d);

    for it in &b.file.items {
        match it {
            SchItem::Shape(sh) => {
                assert_eq!(sh.shape.start, at(35.4, 22.7), "shape start");
                assert_eq!(sh.shape.end, at(45.4, 32.7), "shape end");
                // The ShapePolySet outline is what a hand-written shifter missed.
                assert_eq!(sh.shape.poly.outline(0).cpoint(0), at(35.4, 22.7), "outline pt 0");
                assert_eq!(sh.shape.poly.outline(0).cpoint(2), at(45.4, 32.7), "outline pt 2");
            }
            SchItem::TextBox(tb) => {
                assert_eq!(tb.shape.shape.start, at(55.4, 42.7), "textbox box");
                assert_eq!(tb.text.pos, at(55.4, 42.7), "textbox text");
            }
            SchItem::BusEntry(e) => assert_eq!(e.pos, at(85.4, 72.7), "bus entry"),
            SchItem::Bitmap(bm) => {
                assert_eq!(bm.reference_image.pos, at(95.4, 82.7), "bitmap")
            }
            _ => {}
        }
    }
}
