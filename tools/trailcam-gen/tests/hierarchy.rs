//! Hierarchical sheets, authored entirely through the public `Builder` API.
//!
//! H2 in the schematic-friction audit: instance-path bookkeeping used to be
//! manual, wrong by default, and silent. `Builder` gave every symbol the
//! instance path `/<its own file uuid>` and every file the sheet instance
//! `(path "/" (page "1"))`, which is structurally invalid for a child sheet —
//! yet the netlist still came out right, because
//! `SCH_SYMBOL::AddHierarchicalReference` copies the first instance's
//! reference into the REFERENCE field and resolution falls back to it.
//!
//! So these tests assert the STRUCTURE as well as the netlist. The structure
//! is checked against KiCad master at the pinned corpus commit
//! `87de73b20bb971b71dcf7f67d54867249acbeb98`:
//!
//! * symbol instance key = `SCH_SHEET_PATH::Path()` — root SHEET uuid then one
//!   uuid per `(sheet …)` item (`sch_symbol.cpp:886`, `sch_sheet_path.cpp:438`);
//! * sheet-item instance key = that path with its own uuid popped, carrying the
//!   page number (`sch_sheet_path.cpp:773-792`,
//!   `SCH_SHEET_LIST::AddNewSheetInstances`, `sch_sheet_path.cpp:1713`);
//! * the trailing `(sheet_instances …)` block is written only for a
//!   ZERO-LENGTH path, i.e. only in the root file
//!   (`sch_io_kicad_sexpr.cpp:616-623` + `SCH_SHEET::HasRootInstance`,
//!   `sch_sheet.cpp:1766`);
//! * two instances that resolve to the same designator are
//!   `ERCE_DUPLICATE_REFERENCE` (`sch_reference_list.cpp:676-712`), so a
//!   repeated sheet's instances must be annotated apart.
//!
//! Ground truth for all four: `kicad/demos/complex_hierarchy/`, whose
//! `ampli_ht.kicad_sch` is placed twice, carries two instance paths per symbol
//! (`R210` / `R310`) and has no `sheet_instances` block at all.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kicad_sch::{ElectricalPinType as Et, LabelFlagShape, SchItem, SchSheet, SchSymbol, SheetSide};
use kicad_sch_conn::{netlist_nets, ConnectionGraph, Schematic};
use trailcam_gen::builder::*;

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/// A vertical 2-pin passive, pins 3.81 mm above/below the origin — the
/// geometry of `Device:R`, without needing the system symbol libraries.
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
    let dir = std::env::temp_dir().join(format!("trailcam_gen_hier_{tag}"));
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

fn sheets(file: &kicad_sch::SchematicFile) -> Vec<&SchSheet> {
    file.items
        .iter()
        .filter_map(|it| match it {
            SchItem::Sheet(s) => Some(s),
            _ => None,
        })
        .collect()
}

/// Net name → sorted `ref.pin` nodes, for every net with nodes.
fn nets(root: &Path) -> BTreeMap<String, Vec<String>> {
    let sch = Schematic::load(root).expect("hierarchy loads");
    let graph = ConnectionGraph::calculate(&sch);
    netlist_nets(&graph)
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
        .collect()
}

/// The resolved reference of every symbol instance in a file, by instance path.
fn instance_refs(file: &kicad_sch::SchematicFile) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for s in symbols(file) {
        for i in &s.instances {
            out.push((i.path.as_string(), i.reference.clone()));
        }
    }
    out.sort();
    out
}

// ---------------------------------------------------------------------------
// 1. a two-sheet hierarchy, API only
// ---------------------------------------------------------------------------

/// The `+5V` / divider / load design from the friction audit's repro, built
/// with no `b.file` pokes at all (the repro needed ~30 lines of them).
fn two_sheet_design() -> Builder {
    let mut b = Builder::new("hierarchy test");
    define_r(&mut b);

    // ---- the child sheet ------------------------------------------------
    let div = b.sheet(
        "divider",
        "divider",
        SheetRect::new(88.9, 33.02, 25.4, 25.4),
    );
    let pin_in = b.sheet_pin(div, "IN", SheetSide::Left, 7.62);
    let pin_out = b.sheet_pin_shaped(div, "OUT", SheetSide::Right, 15.24, LabelFlagShape::Output);

    {
        let c = b.sheet_body(div);
        let r1 = c.place("R", "R1", "10k", "", 50.8, 40.64);
        let r2 = c.place("R", "R2", "10k", "", 50.8, 55.88);
        c.wire(r1.pin("2"), r2.pin("1"));
        c.power("GND", r2.pin("2"));

        // IN terminal
        let in_pt = at(50.8, 30.48);
        c.wire(in_pt, r1.pin("1"));
        c.hier_label(in_pt, "IN", LabelFlagShape::Input);

        // OUT tap off the midpoint of the divider
        let tap = at(50.8, 48.26);
        let out_pt = at(63.5, 48.26);
        c.wires(&[tap, out_pt]);
        c.tee(tap);
        c.hier_label(out_pt, "OUT", LabelFlagShape::Output);
    }

    // ---- the root -------------------------------------------------------
    b.power("+5V", at(76.2, 33.02));
    b.wires(&[at(76.2, 33.02), at(76.2, 40.64), pin_in]);

    let r3 = b.place("R", "R3", "1k", "", 127.0, 55.88);
    b.wires(&[pin_out, at(127.0, 48.26), r3.pin("1")]);
    b.power("GND", r3.pin("2"));

    b
}

#[test]
fn a_two_sheet_hierarchy_netlists_through_the_sheet_boundary() {
    let w = write(two_sheet_design(), "two_sheet", "hier");

    // Both files exist, named as `sheet()` named them.
    assert!(w.root.exists());
    assert!(w.dir.join("divider.kicad_sch").exists(), "child file missing");

    let nets = nets(&w.root);
    assert_eq!(
        nets.get("+5V").map(Vec::as_slice),
        Some(&["R1.1".to_string()][..]),
        "nets: {nets:#?}"
    );
    assert_eq!(
        nets.get("/divider/OUT").map(Vec::as_slice),
        Some(&["R1.2".to_string(), "R2.1".to_string(), "R3.1".to_string()][..]),
        "nets: {nets:#?}"
    );
    assert_eq!(
        nets.get("GND").map(Vec::as_slice),
        Some(&["R2.2".to_string(), "R3.2".to_string()][..]),
        "nets: {nets:#?}"
    );
}

#[test]
fn hierarchy_instance_paths_page_numbers_and_sheet_instances_are_structurally_correct() {
    let w = write(two_sheet_design(), "structure", "hier");

    let root = parse(&w.root);
    let child = parse(&w.dir.join("divider.kicad_sch"));

    // --- identities ---
    let root_uuid = root.uuid.as_string();
    let child_uuid = child.uuid.as_string();
    assert_ne!(root_uuid, child_uuid);

    let sheet_items = sheets(&root);
    assert_eq!(sheet_items.len(), 1, "one (sheet …) item on the root");
    let sheet = sheet_items[0];
    let sheet_uuid = sheet.common.uuid.as_string();
    assert_eq!(sheet.name(), "divider");
    assert_eq!(sheet.file_name(), "divider.kicad_sch");

    // --- the sheet item's own (instances): PARENT path + page number ---
    // `SCH_SHEET_PATH::SetPageNumber` pops the sheet's own uuid off the path
    // before keying the instance (sch_sheet_path.cpp:773-792).
    assert_eq!(sheet.instances.len(), 1);
    assert_eq!(sheet.instances[0].path.as_string(), format!("/{root_uuid}"));
    assert_eq!(sheet.instances[0].page_number, "2");
    assert_eq!(sheet.instances[0].project_name, "hier");

    // --- (sheet_instances …): root file only, zero-length path, page 1 ---
    assert_eq!(root.sheet_instances.len(), 1);
    assert!(
        root.sheet_instances[0].path.0.is_empty(),
        "the root instance is the ZERO-LENGTH path (sch_sheet.cpp:1766); the \
         writer prints it as \"/\""
    );
    assert_eq!(root.sheet_instances[0].page_number, "1");
    let root_text = std::fs::read_to_string(&w.root).unwrap();
    let flat = root_text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains(r#"(sheet_instances (path "/" (page "1") ) )"#),
        "{root_text}"
    );
    assert!(
        child.sheet_instances.is_empty(),
        "a child screen has no root instance, so SCH_IO_KICAD_SEXPR::Format \
         writes no (sheet_instances …) block for it \
         (sch_io_kicad_sexpr.cpp:616-623); got {:?}",
        child.sheet_instances
    );
    let child_text = std::fs::read_to_string(w.dir.join("divider.kicad_sch")).unwrap();
    assert!(!child_text.contains("sheet_instances"), "{child_text}");

    // --- symbol instance paths ---
    for s in symbols(&root) {
        assert_eq!(s.instances.len(), 1);
        assert_eq!(
            s.instances[0].path.as_string(),
            format!("/{root_uuid}"),
            "a root symbol is keyed by the root sheet path alone"
        );
    }
    for s in symbols(&child) {
        assert_eq!(s.instances.len(), 1);
        assert_eq!(
            s.instances[0].path.as_string(),
            format!("/{root_uuid}/{sheet_uuid}"),
            "a child symbol is keyed by root uuid + SHEET ITEM uuid"
        );
        assert!(
            !s.instances[0].path.as_string().contains(&child_uuid),
            "the child FILE's uuid must never appear in an instance path — \
             that was the H2 defect"
        );
        assert_eq!(s.instances[0].project_name, "hier");
    }

    // Every designator in the flattened design is unique.
    let refs = instance_refs(&root)
        .into_iter()
        .chain(instance_refs(&child))
        .map(|(_, r)| r)
        .collect::<Vec<_>>();
    let mut sorted = refs.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), refs.len(), "duplicate designators: {refs:?}");
}

#[test]
fn the_sheet_pin_side_survives_the_round_trip() {
    let w = write(two_sheet_design(), "pinside", "hier");
    let root = parse(&w.root);
    let sheet = sheets(&root)[0];

    let mut by_name: BTreeMap<&str, (SheetSide, i32, i32)> = BTreeMap::new();
    for p in &sheet.pins {
        let pos = p.label.text.text.pos;
        by_name.insert(&p.label.text.text.text, (p.side, pos.x, pos.y));
    }

    let (side, x, y) = by_name["IN"];
    assert_eq!(side, SheetSide::Left);
    assert_eq!((x, y), (sheet.pos.x, sheet.pos.y + mm(7.62)));

    let (side, x, y) = by_name["OUT"];
    assert_eq!(
        side,
        SheetSide::Right,
        "a right-edge pin re-read at the left edge silently loses its net"
    );
    assert_eq!((x, y), (sheet.pos.x + sheet.size.x, sheet.pos.y + mm(15.24)));
}

/// A sheet pin with no hierarchical label behind it is silent connectivity
/// loss; the builder refuses to write the file set.
#[test]
#[should_panic(expected = "has no matching hier_label")]
fn an_unmatched_sheet_pin_is_a_loud_failure() {
    let mut b = Builder::new("t");
    define_r(&mut b);
    let s = b.sheet("blank", "blank", SheetRect::new(50.0, 50.0, 25.4, 25.4));
    b.sheet_pin(s, "NOWHERE", SheetSide::Left, 5.08);
    let _ = b.finish();
}

// ---------------------------------------------------------------------------
// 2. a repeated sheet
// ---------------------------------------------------------------------------

/// One child screen, placed twice. The screen is authored ONCE, with the
/// designators its author chose (`R1`), and those same authored designators
/// are shared by both placements — what makes that legal is that annotation is
/// per INSTANCE PATH, so each placement gets its own
/// `(path … (reference …))` entry. A single flat `used_refs` cannot express
/// this at all.
fn repeated_design() -> Builder {
    let mut b = Builder::new("repeat test");
    define_r(&mut b);

    let a = b.sheet("stage1", "stage", SheetRect::new(63.5, 38.1, 25.4, 20.32));
    let a_in = b.sheet_pin(a, "IN", SheetSide::Left, 6.35);
    let a_out = b.sheet_pin_shaped(a, "OUT", SheetSide::Right, 6.35, LabelFlagShape::Output);

    let c = b.sheet_body(a);
    // The authored designator. It is used verbatim by BOTH placements.
    let r = c.place("R", "R1", "1k", "", 50.8, 50.8);
    assert_eq!(r.reference(), "R1");
    let (p1, p2) = (r.pin("1"), r.pin("2"));
    c.wire(at(50.8, 40.64), p1);
    c.hier_label(at(50.8, 40.64), "IN", LabelFlagShape::Input);
    c.wire(p2, at(50.8, 60.96));
    c.hier_label(at(50.8, 60.96), "OUT", LabelFlagShape::Output);

    let b2 = b.sheet_again(a, "stage2", SheetRect::new(114.3, 38.1, 25.4, 20.32));
    let b_in = b.sheet_pin(b2, "IN", SheetSide::Left, 6.35);
    let b_out = b.sheet_pin_shaped(b2, "OUT", SheetSide::Right, 6.35, LabelFlagShape::Output);

    b.power("+5V", at(50.8, 44.45));
    b.wires(&[at(50.8, 44.45), a_in]);
    b.wires(&[a_out, at(101.6, 44.45), b_in]);

    // A root symbol that ALSO authored `R1`: authoring namespaces are per
    // screen, so nothing is renumbered at placement time.
    let r_root = b.place("R", "R1", "0R", "", 152.4, 55.88);
    assert_eq!(r_root.reference(), "R1");
    b.wires(&[b_out, at(152.4, 44.45), r_root.pin("1")]);
    b.power("GND", r_root.pin("2"));

    b
}

#[test]
fn a_repeated_sheet_is_authored_once_and_instantiated_per_path() {
    let w = write(repeated_design(), "repeat", "rep");

    let root = parse(&w.root);
    let child = parse(&w.dir.join("stage.kicad_sch"));
    let root_uuid = root.uuid.as_string();

    let sheet_items = sheets(&root);
    assert_eq!(sheet_items.len(), 2, "two (sheet …) items");
    assert_eq!(sheet_items[0].file_name(), sheet_items[1].file_name());
    assert_ne!(
        sheet_items[0].common.uuid, sheet_items[1].common.uuid,
        "each placement is its own item, with its own uuid"
    );
    let pages: BTreeMap<&str, &str> = sheet_items
        .iter()
        .map(|s| (s.name(), s.instances[0].page_number.as_str()))
        .collect();
    assert_eq!(pages["stage1"], "2");
    assert_eq!(pages["stage2"], "3");
    for s in &sheet_items {
        assert_eq!(s.instances.len(), 1, "one placement, one page entry");
        assert_eq!(s.instances[0].path.as_string(), format!("/{root_uuid}"));
    }

    // ONE symbol in the shared screen, TWO instance paths.
    let child_syms = symbols(&child);
    assert_eq!(child_syms.len(), 1, "the screen is authored once");
    let r = child_syms[0];
    assert_eq!(r.instances.len(), 2, "one instance per placement");

    let want: Vec<String> = sheet_items
        .iter()
        .map(|s| format!("/{root_uuid}/{}", s.common.uuid.as_string()))
        .collect();
    let mut got: Vec<String> = r.instances.iter().map(|i| i.path.as_string()).collect();
    got.sort();
    let mut want = want;
    want.sort();
    assert_eq!(got, want);

    // Annotated apart: KiCad's ERC rejects two instances that resolve to the
    // same designator (ERCE_DUPLICATE_REFERENCE, sch_reference_list.cpp:697).
    let a = &r.instances[0].reference;
    let bb = &r.instances[1].reference;
    assert_ne!(a, bb, "instances must annotate apart: {a} / {bb}");
    assert!(a.starts_with('R') && bb.starts_with('R'), "{a} / {bb}");

    // The root's own `R1` kept its authored designator, so the per-screen
    // authoring namespaces really are separate.
    let root_rs: Vec<String> = symbols(&root)
        .iter()
        .filter(|s| s.prefix == "R")
        .map(|s| s.instances[0].reference.clone())
        .collect();
    assert_eq!(root_rs, vec!["R1".to_string()]);

    // …and the design is flat-unique overall.
    let refs: Vec<String> = instance_refs(&root)
        .into_iter()
        .chain(instance_refs(&child))
        .map(|(_, r)| r)
        .collect();
    let mut sorted = refs.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), refs.len(), "duplicate designators: {refs:?}");
}

#[test]
fn both_instances_of_a_repeated_sheet_appear_in_the_netlist() {
    let w = write(repeated_design(), "repeat_net", "rep");
    let nets = nets(&w.root);

    // Three resistors in series across two identical sheets plus the root.
    let mut all: Vec<String> = nets.values().flatten().cloned().collect();
    all.sort();
    all.dedup();
    assert_eq!(all.len(), 6, "3 parts x 2 pins each, got {all:?}");

    let five = nets.get("+5V").expect("+5V rail");
    assert_eq!(five.len(), 1, "+5V feeds one pin: {five:?}");

    // The middle net joins pin 2 of the first instance to pin 1 of the second.
    let middle: Vec<&Vec<String>> = nets
        .values()
        .filter(|n| n.len() == 2 && n.iter().all(|s| s.ends_with(".2") || s.ends_with(".1")))
        .collect();
    assert!(
        middle.iter().any(|n| {
            let mut refs: Vec<&str> = n.iter().map(|s| s.split('.').next().unwrap()).collect();
            refs.sort();
            refs.dedup();
            refs.len() == 2
        }),
        "expected a net spanning the two sheet instances: {nets:#?}"
    );
}

// ---------------------------------------------------------------------------
// 3. nesting
// ---------------------------------------------------------------------------

/// Three levels: root → `mid` → `leaf`. The leaf's symbols are keyed by the
/// FULL path (root, mid's sheet item, leaf's sheet item) and page numbers are
/// handed out depth-first, as `SCH_SHEET_LIST` builds them.
#[test]
fn a_nested_hierarchy_keys_the_leaf_by_the_full_path() {
    let mut b = Builder::new("nested");
    define_r(&mut b);

    let mid = b.sheet("mid", "mid", SheetRect::new(63.5, 38.1, 25.4, 20.32));
    let mid_in = b.sheet_pin(mid, "IN", SheetSide::Left, 6.35);

    let leaf = {
        let m = b.sheet_body(mid);
        let leaf = m.sheet("leaf", "leaf", SheetRect::new(63.5, 38.1, 25.4, 20.32));
        let leaf_in = m.sheet_pin(leaf, "IN", SheetSide::Left, 6.35);
        m.wires(&[at(38.1, 44.45), leaf_in]);
        m.hier_label(at(38.1, 44.45), "IN", LabelFlagShape::Input);
        leaf
    };
    {
        let l = b.sheet_body(mid).sheet_body(leaf);
        let r = l.place("R", "R1", "1k", "", 50.8, 50.8);
        l.wire(at(50.8, 40.64), r.pin("1"));
        l.hier_label(at(50.8, 40.64), "IN", LabelFlagShape::Input);
        l.power("GND", r.pin("2"));
    }

    b.power("+5V", at(38.1, 44.45));
    b.wires(&[at(38.1, 44.45), mid_in]);

    let w = write(b, "nested", "nest");
    let root = parse(&w.root);
    let mid_file = parse(&w.dir.join("mid.kicad_sch"));
    let leaf_file = parse(&w.dir.join("leaf.kicad_sch"));

    let root_uuid = root.uuid.as_string();
    let mid_item = sheets(&root)[0];
    let leaf_item = sheets(&mid_file)[0];

    // Page numbers, depth first: root 1, mid 2, leaf 3.
    assert_eq!(mid_item.instances[0].page_number, "2");
    assert_eq!(leaf_item.instances[0].page_number, "3");
    // The leaf's sheet item is keyed by the path of the sheet CONTAINING it.
    assert_eq!(
        leaf_item.instances[0].path.as_string(),
        format!("/{root_uuid}/{}", mid_item.common.uuid.as_string())
    );
    // Only the root file carries a (sheet_instances …) block.
    assert!(mid_file.sheet_instances.is_empty());
    assert!(leaf_file.sheet_instances.is_empty());

    let want = format!(
        "/{root_uuid}/{}/{}",
        mid_item.common.uuid.as_string(),
        leaf_item.common.uuid.as_string()
    );
    for s in symbols(&leaf_file) {
        assert_eq!(s.instances[0].path.as_string(), want);
    }

    // …and it still netlists end to end, three levels down.
    let nets = nets(&w.root);
    assert_eq!(
        nets.get("+5V").map(Vec::as_slice),
        Some(&["R1.1".to_string()][..]),
        "nets: {nets:#?}"
    );
}

// ---------------------------------------------------------------------------
// R7-02 / R7-03 — the sheet-pin blind spot
// ---------------------------------------------------------------------------

/// A `(sheet …)` item lives in the Builder's own list until `finish()` folds it
/// into `file.items`, so anything reading `file.items` alone cannot see its
/// pins. Both the lint and the cleanup pass must ask for them separately, or a
/// wire running into a child sheet reads as a dangling end (`lint`) and a wire
/// crossing a sheet pin never gets split (`cleanup`).
#[test]
fn a_wire_into_a_sheet_pin_is_not_a_dangling_end() {
    let mut b = Builder::new("hier lint");
    define_r(&mut b);
    let sh = b.sheet("child", "child", SheetRect::new(120.0, 40.0, 25.0, 20.0));
    let pin = b.sheet_pin(sh, "IN", SheetSide::Left, 5.08);

    let r1 = b.place("R", "R1", "10k", "", 100.0, 45.72);
    b.wire(r1.pin("2"), Vector2I::new(r1.pin("2").x, pin.y));
    b.wire(Vector2I::new(r1.pin("2").x, pin.y), pin);

    assert!(
        b.pending_sheet_pins().contains(&pin),
        "the sheet pin must be reported while it is still pending"
    );
    let report = b.lint();
    assert_eq!(
        report.count(trailcam_gen::lint::LintKind::UnconnectedWireEnd),
        0,
        "a wire ending on a sheet pin is connected:\n{report}"
    );

    // …and the cleanup pass counts the sheet pin as a connection too: a wire
    // passing THROUGH it plus the arriving wire is three exit angles, so it
    // gets a dot and a split.
    let child = b.sheet_body(sh);
    child.hier_label(at(125.0, 45.72), "IN", LabelFlagShape::Input);
    let w = write(b, "sheetpin_lint", "root");
    let root = parse(&w.root);
    let wires = root
        .items
        .iter()
        .filter(|it| matches!(it, SchItem::Line(l) if l.common.layer == kicad_sch::SchLayerId::Wire))
        .count();
    let dots = root
        .items
        .iter()
        .filter(|it| matches!(it, SchItem::Junction(_)))
        .count();
    assert_eq!(wires, 2, "both legs survive the cleanup");
    assert_eq!(dots, 0, "and nothing spurious is added at the corner");
}
