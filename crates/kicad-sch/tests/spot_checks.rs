//! Independent spot checks: parse diverse corpus files and assert ground
//! truth that was derived BY HAND from the raw file text (token counting via
//! grep on the s-expression source, plus reading the relevant lines), NOT by
//! running the parser.  Each constant cites its derivation.
//!
//! Counting rules used for the derivations:
//! - placed symbols    = occurrences of `(lib_id` (only placed schematic
//!   symbols carry a lib_id; `lib_symbols` cache entries do not)
//! - wires / buses     = occurrences of `(wire` / `(bus` followed by a space
//!   or end of line (`(bus_entry` therefore not counted)
//! - junctions         = occurrences of `(junction`
//! - no-connects       = occurrences of `(no_connect`
//! - labels            = occurrences of `(label` (global_/hierarchical_ have
//!   different tokens)
//! - sheets            = occurrences of `(sheet` at top-level indentation
//!   (`(sheet_instances` / `(sheet_pin` excluded by word boundary)
//! - texts/text boxes  = `(text ` / `(text_box` anchored at top-level
//!   indentation (one tab for tab-indented files, two spaces for
//!   space-indented files) so text items inside `lib_symbols` are excluded
//!
//! Coordinates: schematic internal units are 100 nm (SCH_IU_PER_MM = 1e4,
//! include/base_units.h:74), so file mm × 10000 = model IU.  Symbol-library
//! geometry (pin positions) additionally has Y inverted by `parseXY( true )`.

use kicad_math::vector2d::Vector2I;
use kicad_sch::pin_type::{ElectricalPinType, GraphicPinShape, PinOrientation};
use kicad_sch::sch_io_kicad_sexpr_lib_cache::load_symbol_lib;
use kicad_sch::template_fieldnames::FieldT;
use kicad_sch::{SchIoKicadSexprParser, SchItem, SchSheet, SchSymbol, SchematicFile};

/// The corpus is the upstream KiCad tree (CONVENTIONS.md: `/root/workspace/kicad`),
/// which lives *outside* this workspace and may not be checked out. Rather than
/// failing, these parity spot checks skip with a message — the repo's existing
/// idiom (`eprintln!("... not available; skipping")`).
macro_rules! parse_or_skip {
    ($path:expr) => {
        match std::fs::read($path) {
            Ok(bytes) => {
                let mut parser = SchIoKicadSexprParser::new(&bytes, $path);
                parser.parse_schematic().unwrap()
            }
            Err(_) => {
                eprintln!("C++ tree not available; skipping ({})", $path);
                return;
            }
        }
    };
}

/// As [`parse_or_skip`], but yields the raw bytes (for `.kicad_sym` libraries).
macro_rules! read_or_skip {
    ($path:expr) => {
        match std::fs::read($path) {
            Ok(bytes) => bytes,
            Err(_) => {
                eprintln!("C++ tree not available; skipping ({})", $path);
                return;
            }
        }
    };
}

struct Counts {
    symbols: usize,
    wires: usize,
    buses: usize,
    junctions: usize,
    no_connects: usize,
    labels: usize,
    global_labels: usize,
    hier_labels: usize,
    sheets: usize,
    texts: usize,
    text_boxes: usize,
}

fn count(file: &SchematicFile) -> Counts {
    let mut c = Counts {
        symbols: 0,
        wires: 0,
        buses: 0,
        junctions: 0,
        no_connects: 0,
        labels: 0,
        global_labels: 0,
        hier_labels: 0,
        sheets: 0,
        texts: 0,
        text_boxes: 0,
    };

    for item in &file.items {
        match item {
            SchItem::Symbol(_) => c.symbols += 1,
            SchItem::Line(l) if l.is_wire() => c.wires += 1,
            SchItem::Line(l) if l.is_bus() => c.buses += 1,
            SchItem::Junction(_) => c.junctions += 1,
            SchItem::NoConnect(_) => c.no_connects += 1,
            SchItem::Label(_) => c.labels += 1,
            SchItem::GlobalLabel(_) => c.global_labels += 1,
            SchItem::HierLabel(_) => c.hier_labels += 1,
            SchItem::Sheet(_) => c.sheets += 1,
            SchItem::Text(_) => c.texts += 1,
            SchItem::TextBox(_) => c.text_boxes += 1,
            _ => {}
        }
    }

    c
}

fn symbols(file: &SchematicFile) -> Vec<&SchSymbol> {
    file.items
        .iter()
        .filter_map(|i| match i {
            SchItem::Symbol(s) => Some(s.as_ref()),
            _ => None,
        })
        .collect()
}

fn sheets(file: &SchematicFile) -> Vec<&SchSheet> {
    file.items
        .iter()
        .filter_map(|i| match i {
            SchItem::Sheet(s) => Some(s),
            _ => None,
        })
        .collect()
}

fn label_texts(file: &SchematicFile) -> Vec<&str> {
    file.items
        .iter()
        .filter_map(|i| match i {
            SchItem::Label(l) => Some(l.label.text.text.text.as_str()),
            _ => None,
        })
        .collect()
}

fn global_label_texts(file: &SchematicFile) -> Vec<&str> {
    file.items
        .iter()
        .filter_map(|i| match i {
            SchItem::GlobalLabel(l) => Some(l.label.text.text.text.as_str()),
            _ => None,
        })
        .collect()
}

/// qa/data/eeschema/netlists/complex_hierarchy/complex_hierarchy.kicad_sch,
/// version 20200512 (oldest s-expression generation, space-indented).
///
/// Derivation (raw text):
///   grep -c '(lib_id'      -> 28
///   grep -cE '\(wire '     -> 46     grep -cE '\(bus \('       -> 0
///   grep -c '(junction'    -> 8      grep -c '(no_connect'     -> 2
///   grep -cE '\(label '    -> 1      line 429: (label "12Vext" (at 54.61 63.5 0)
///   grep -cE '^  \(sheet ' -> 2      lines 881/893, both
///     (property "Sheet file" "ampli_ht.kicad_sch"), names
///     "ampli_ht_horizontal" (line 885) then "ampli_ht_vertical" (line 897)
///   top-level polyline/text -> 0 (the 15 raw `(polyline` hits are all inside
///     lib_symbols, checked with `grep -c '^  (polyline'` -> 0)
///   line 1: (paper "A4")
///   first placed symbol (line 433): (symbol (lib_id
///     "complex_hierarchy_schlib:HT") (at 63.5 31.75 0), property
///     "Reference" "#PWR08"
#[test]
fn spot_check_complex_hierarchy_20200512() {
    let f = parse_or_skip!("/root/workspace/kicad/qa/data/eeschema/netlists/complex_hierarchy/complex_hierarchy.kicad_sch");

    assert_eq!(f.version, 20200512);
    assert_eq!(f.paper.get_type_as_string(), "A4");

    let c = count(&f);
    assert_eq!(c.symbols, 28);
    assert_eq!(c.wires, 46);
    assert_eq!(c.buses, 0);
    assert_eq!(c.junctions, 8);
    assert_eq!(c.no_connects, 2);
    assert_eq!(c.labels, 1);
    assert_eq!(c.global_labels, 0);
    assert_eq!(c.sheets, 2);
    assert_eq!(c.texts, 0);

    assert_eq!(label_texts(&f), ["12Vext"]);

    let syms = symbols(&f);
    let first = syms[0];
    assert_eq!(first.lib_id.format(), "complex_hierarchy_schlib:HT");
    assert_eq!(first.pos, Vector2I::new(635000, 317500));
    assert_eq!(
        first.field(FieldT::Reference).unwrap().text.text,
        "#PWR08"
    );

    let shts = sheets(&f);
    assert_eq!(shts[0].name(), "ampli_ht_horizontal");
    assert_eq!(shts[1].name(), "ampli_ht_vertical");
    assert_eq!(shts[0].file_name(), "ampli_ht.kicad_sch");
    assert_eq!(shts[1].file_name(), "ampli_ht.kicad_sch");
}

/// qa/data/eeschema/netlists/noconnects/noconnects.kicad_sch, version
/// 20201015.
///
/// Derivation: grep counts -> 1 lib_id / 4 wire / 0 junction / 2 no_connect
/// / 1 label; line 119: (label "VS" (at 154.94 81.28 180); line 123:
/// (symbol (lib_id "Amplifier_Audio:IR4301") (at 139.7 81.28 0); lines
/// 103-104: no_connects at (129.54 83.82) and (154.94 81.28).
#[test]
fn spot_check_noconnects_20201015() {
    let f = parse_or_skip!("/root/workspace/kicad/qa/data/eeschema/netlists/noconnects/noconnects.kicad_sch");

    assert_eq!(f.version, 20201015);

    let c = count(&f);
    assert_eq!(c.symbols, 1);
    assert_eq!(c.wires, 4);
    assert_eq!(c.junctions, 0);
    assert_eq!(c.no_connects, 2);
    assert_eq!(c.labels, 1);

    assert_eq!(label_texts(&f), ["VS"]);
    assert_eq!(symbols(&f)[0].lib_id.format(), "Amplifier_Audio:IR4301");
    assert_eq!(symbols(&f)[0].pos, Vector2I::new(1397000, 812800));

    let nc_positions: Vec<Vector2I> = f
        .items
        .iter()
        .filter_map(|i| match i {
            SchItem::NoConnect(nc) => Some(nc.pos),
            _ => None,
        })
        .collect();
    assert_eq!(
        nc_positions,
        [Vector2I::new(1295400, 838200), Vector2I::new(1549400, 812800)]
    );
}

/// qa/data/eeschema/NoConnectOnLine.kicad_sch, version 20210621.
///
/// Derivation: 1 lib_id (line 50: Connector:TestPoint at 22.86 25.4), 1 wire
/// (line 45: pts (xy 22.86 25.4) (xy 22.86 35.56)), 1 no_connect (line 43,
/// at 22.86 35.56).
#[test]
fn spot_check_no_connect_on_line_20210621() {
    let f = parse_or_skip!("/root/workspace/kicad/qa/data/eeschema/NoConnectOnLine.kicad_sch");

    assert_eq!(f.version, 20210621);

    let c = count(&f);
    assert_eq!(c.symbols, 1);
    assert_eq!(c.wires, 1);
    assert_eq!(c.no_connects, 1);

    assert_eq!(symbols(&f)[0].lib_id.format(), "Connector:TestPoint");

    let wire = f
        .items
        .iter()
        .find_map(|i| match i {
            SchItem::Line(l) if l.is_wire() => Some(l),
            _ => None,
        })
        .unwrap();
    assert_eq!(wire.start, Vector2I::new(228600, 254000));
    assert_eq!(wire.end, Vector2I::new(228600, 355600));
}

/// qa/data/eeschema/NoConnectOnLineWithGlobalLabel.kicad_sch, version
/// 20211123.
///
/// Derivation: 1 lib_id / 4 wire / 1 junction / 2 no_connect / 2 text (lines
/// 69, 73 — both top-level); global labels at lines 78 ("test_OK" at 31.75
/// 30.48) and 85 ("test_err" at 63.5 30.48).
#[test]
fn spot_check_no_connect_global_label_20211123() {
    let f = parse_or_skip!("/root/workspace/kicad/qa/data/eeschema/NoConnectOnLineWithGlobalLabel.kicad_sch");

    assert_eq!(f.version, 20211123);

    let c = count(&f);
    assert_eq!(c.symbols, 1);
    assert_eq!(c.wires, 4);
    assert_eq!(c.junctions, 1);
    assert_eq!(c.no_connects, 2);
    assert_eq!(c.global_labels, 2);
    assert_eq!(c.texts, 2);

    assert_eq!(global_label_texts(&f), ["test_OK", "test_err"]);

    let first_glabel = f
        .items
        .iter()
        .find_map(|i| match i {
            SchItem::GlobalLabel(l) => Some(l),
            _ => None,
        })
        .unwrap();
    assert_eq!(first_glabel.label.text.text.pos, Vector2I::new(317500, 304800));
}

/// qa/data/eeschema/spice_netlists/cmos_not/cmos_not.kicad_sch, version
/// 20221004.
///
/// Derivation: 11 lib_id / 20 wire / 4 junction / 0 no_connect; 2 labels
/// (lines 564 "out", 568 "in"); 2 top-level texts (lines 555, 559 — the
/// other 2 raw `(text` hits are inside lib_symbols); first placed symbol at
/// line 573: (symbol (lib_id "power:GND") (at 165.1 114.3 0).
#[test]
fn spot_check_cmos_not_20221004() {
    let f = parse_or_skip!("/root/workspace/kicad/qa/data/eeschema/spice_netlists/cmos_not/cmos_not.kicad_sch");

    assert_eq!(f.version, 20221004);

    let c = count(&f);
    assert_eq!(c.symbols, 11);
    assert_eq!(c.wires, 20);
    assert_eq!(c.junctions, 4);
    assert_eq!(c.no_connects, 0);
    assert_eq!(c.labels, 2);
    assert_eq!(c.texts, 2);

    assert_eq!(label_texts(&f), ["out", "in"]);
    assert_eq!(symbols(&f)[0].lib_id.format(), "power:GND");
    assert_eq!(symbols(&f)[0].pos, Vector2I::new(1651000, 1143000));
}

/// qa/data/cli/basic_test/basic_test.kicad_sch, version 20230121.
///
/// Derivation: 13 lib_id / 20 wire / 3 junction; 3 labels (lines 418 "VCC",
/// 422 "IN", 426 "OUT"); 1 top-level `(text ` and 1 `(text_box`.
#[test]
fn spot_check_basic_test_20230121() {
    let f = parse_or_skip!("/root/workspace/kicad/qa/data/cli/basic_test/basic_test.kicad_sch");

    assert_eq!(f.version, 20230121);

    let c = count(&f);
    assert_eq!(c.symbols, 13);
    assert_eq!(c.wires, 20);
    assert_eq!(c.junctions, 3);
    assert_eq!(c.labels, 3);
    assert_eq!(c.texts, 1);
    assert_eq!(c.text_boxes, 1);

    assert_eq!(label_texts(&f), ["VCC", "IN", "OUT"]);
}

/// demos/simulation/ibis/ibis.kicad_sch, version 20231120 (tab-indented).
///
/// Derivation: 38 lib_id / 50 wire / 11 junction; 6 global_label; 6
/// top-level `(text ` + 1 `(text_box` (7 raw top-tab `(text` hits = 6 text +
/// 1 text_box; the 8th raw `(text` is inside lib_symbols); first global
/// label at line 1720: (global_label "PULSE_INPUT" … (at 260.35 86.36 0).
#[test]
fn spot_check_ibis_20231120() {
    let f = parse_or_skip!("/root/workspace/kicad/demos/simulation/ibis/ibis.kicad_sch");

    assert_eq!(f.version, 20231120);
    assert_eq!(f.paper.get_type_as_string(), "A4");

    let c = count(&f);
    assert_eq!(c.symbols, 38);
    assert_eq!(c.wires, 50);
    assert_eq!(c.junctions, 11);
    assert_eq!(c.global_labels, 6);
    assert_eq!(c.texts, 6);
    assert_eq!(c.text_boxes, 1);

    assert_eq!(global_label_texts(&f)[0], "PULSE_INPUT");

    let first_glabel = f
        .items
        .iter()
        .find_map(|i| match i {
            SchItem::GlobalLabel(l) => Some(l),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        first_glabel.label.text.text.pos,
        Vector2I::new(2603500, 863600)
    );
}

/// demos/complex_hierarchy/complex_hierarchy.kicad_sch, version 20250114
/// (same design as the 20200512 copy, re-saved by a modern KiCad).
///
/// Derivation: 27 lib_id / 44 wire / 7 junction / 2 no_connect / 1 label
/// ("12Vext", line 1808); 2 top-level sheets — properties "Sheetname"
/// "ampli_ht_vertical" (line 3639) then "ampli_ht_horizontal" (line 3680),
/// both "Sheetfile" "ampli_ht.kicad_sch"; first placed symbol at line 1818:
/// (lib_id "complex_hierarchy:CONN_2") (at 41.91 66.04 0), Reference "P102".
#[test]
fn spot_check_complex_hierarchy_20250114() {
    let f = parse_or_skip!("/root/workspace/kicad/demos/complex_hierarchy/complex_hierarchy.kicad_sch");

    assert_eq!(f.version, 20250114);

    let c = count(&f);
    assert_eq!(c.symbols, 27);
    assert_eq!(c.wires, 44);
    assert_eq!(c.junctions, 7);
    assert_eq!(c.no_connects, 2);
    assert_eq!(c.labels, 1);
    assert_eq!(c.sheets, 2);

    assert_eq!(label_texts(&f), ["12Vext"]);

    let first = symbols(&f)[0];
    assert_eq!(first.lib_id.format(), "complex_hierarchy:CONN_2");
    assert_eq!(first.pos, Vector2I::new(419100, 660400));
    assert_eq!(first.field(FieldT::Reference).unwrap().text.text, "P102");

    let shts = sheets(&f);
    assert_eq!(shts[0].name(), "ampli_ht_vertical");
    assert_eq!(shts[1].name(), "ampli_ht_horizontal");
    assert_eq!(shts[0].file_name(), "ampli_ht.kicad_sch");
    assert_eq!(shts[1].file_name(), "ampli_ht.kicad_sch");
}

/// qa/data/eeschema/issue18299/issue18299.kicad_sch, version 20231120 —
/// chosen for its non-A4 paper.
///
/// Derivation: line 6: (paper "A5"); top-level item census (grep -E
/// $'^\t\(' | field 1): 1 bus / 1 wire / 2 label / 2 sheet, 0 symbols;
/// labels "bbb" (line 28, at 109.22 50.8 180) and "c{a}" (line 39); sheets'
/// properties: "Sheetname" "test1" / "test2", both "Sheetfile"
/// "test.kicad_sch".
#[test]
fn spot_check_issue18299_a5_paper() {
    let f = parse_or_skip!("/root/workspace/kicad/qa/data/eeschema/issue18299/issue18299.kicad_sch");

    assert_eq!(f.version, 20231120);
    assert_eq!(f.paper.get_type_as_string(), "A5");

    let c = count(&f);
    assert_eq!(c.symbols, 0);
    assert_eq!(c.wires, 1);
    assert_eq!(c.buses, 1);
    assert_eq!(c.labels, 2);
    assert_eq!(c.sheets, 2);

    assert_eq!(label_texts(&f), ["bbb", "c{a}"]);

    let shts = sheets(&f);
    assert_eq!(shts[0].name(), "test1");
    assert_eq!(shts[1].name(), "test2");
    assert_eq!(shts[0].file_name(), "test.kicad_sch");
    assert_eq!(shts[1].file_name(), "test.kicad_sch");
}

/// qa/data/pcbnew/issue24523/issue24523.kicad_sch, version 20260512 (the
/// current SEXPR_SCHEMATIC_FILE_VERSION).
///
/// Derivation: 2 lib_id (lines 300, 382 — both "Device:C_Polarized_Small");
/// 6 wire; 0 junction/label/sheet; paper A4; the 2 raw `(polyline` hits are
/// inside lib_symbols (0 at top-level tab indent).
#[test]
fn spot_check_issue24523_20260512() {
    let f = parse_or_skip!("/root/workspace/kicad/qa/data/pcbnew/issue24523/issue24523.kicad_sch");

    assert_eq!(f.version, 20260512);
    assert_eq!(f.paper.get_type_as_string(), "A4");

    let c = count(&f);
    assert_eq!(c.symbols, 2);
    assert_eq!(c.wires, 6);
    assert_eq!(c.junctions, 0);
    assert_eq!(c.labels, 0);
    assert_eq!(c.sheets, 0);

    for s in symbols(&f) {
        assert_eq!(s.lib_id.format(), "Device:C_Polarized_Small");
    }
}

// ---------------------------------------------------------------------------
// Symbol libraries (.kicad_sym)
// ---------------------------------------------------------------------------

/// demos/ecc83/ecc83-pp.kicad_sym, version 20241209.
///
/// Derivation: grep -P '^\t\(symbol "' -> exactly 8 top-level symbols, in
/// file order: C, CONN_1, CONN_2, CP, ECC83, GND, PWR_FLAG, R (sub-unit
/// symbols like "ECC83_1_1" are nested one level deeper and are not
/// top-level entries).  ECC83 unit 1 has (pin input line (at -7.62 0 0)
/// (length 2.54) (name "G" …) (number "7" …)).
#[test]
fn spot_check_lib_ecc83() {
    let bytes = read_or_skip!("/root/workspace/kicad/demos/ecc83/ecc83-pp.kicad_sym");
    let lib = load_symbol_lib(&bytes, "ecc83-pp.kicad_sym").unwrap();

    assert!(!lib.has_parse_error());
    assert_eq!(lib.file_format_version_at_load, 20241209);

    let names: Vec<&str> = lib.file.symbols.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        ["C", "CONN_1", "CONN_2", "CP", "ECC83", "GND", "PWR_FLAG", "R"]
    );

    let ecc83 = lib.file.symbol("ECC83").unwrap();
    let pin = ecc83
        .graphical_pins(0, 0)
        .into_iter()
        .find(|p| p.number == "7")
        .expect("ECC83 pin 7");

    assert_eq!(pin.name, "G");
    assert_eq!(pin.pin_type, ElectricalPinType::Input);
    assert_eq!(pin.shape, GraphicPinShape::Line);
    // (at -7.62 0 0): X = -76200 IU, Y inverted by parseXY(true) -> 0;
    // rotation 0 = PIN_RIGHT; (length 2.54) -> 25400 IU.
    assert_eq!(pin.position, Vector2I::new(-76200, 0));
    assert_eq!(pin.orientation, PinOrientation::Right);
    assert_eq!(pin.length, Some(25400));
}

/// qa/data/libraries/power.kicad_sym, version 20231120.
///
/// Derivation: grep -cP '^\t\(symbol "' -> 101 top-level symbols, no
/// duplicate names (sort | uniq -d empty); first is "+10V", last is
/// "Vdrive"; "GNDREF" is present (line 8508).
#[test]
fn spot_check_lib_power() {
    let bytes = read_or_skip!("/root/workspace/kicad/qa/data/libraries/power.kicad_sym");
    let lib = load_symbol_lib(&bytes, "power.kicad_sym").unwrap();

    assert!(!lib.has_parse_error());
    assert_eq!(lib.file_format_version_at_load, 20231120);
    assert_eq!(lib.file.symbols.len(), 101);
    assert_eq!(lib.file.symbols.first().unwrap().name, "+10V");
    assert_eq!(lib.file.symbols.last().unwrap().name, "Vdrive");
    assert!(lib.file.symbol("GNDREF").is_some());
    // Every entry in the power library is a power symbol.
    assert!(lib.file.symbol("GNDREF").unwrap().is_power());
}

/// qa/data/eeschema/spice_netlists/tlines/Transmission_Line.kicad_sym,
/// version 20220331.
///
/// Derivation: 1 top-level symbol "TLINE" with `(in_bom no) (on_board no)`;
/// 4 pins, all `passive line`, numbers 1-4 with empty names; pin 2 (line
/// 68): (pin passive line (at -5.08 -2.54 90) (length 1.27)).
#[test]
fn spot_check_lib_transmission_line() {
    let bytes = read_or_skip!(
        "/root/workspace/kicad/qa/data/eeschema/spice_netlists/tlines/Transmission_Line.kicad_sym"
    );
    let lib = load_symbol_lib(&bytes, "Transmission_Line.kicad_sym").unwrap();

    assert!(!lib.has_parse_error());
    assert_eq!(lib.file_format_version_at_load, 20220331);
    assert_eq!(lib.file.symbols.len(), 1);

    let tline = lib.file.symbol("TLINE").unwrap();
    // (in_bom no) (on_board no) -> the excluded_* flags are set.
    assert!(tline.symbol.excluded_from_bom);
    assert!(tline.symbol.excluded_from_board);

    let pins = tline.graphical_pins(0, 0);
    assert_eq!(pins.len(), 4);

    let mut numbers: Vec<&str> = pins.iter().map(|p| p.number.as_str()).collect();
    numbers.sort_unstable();
    assert_eq!(numbers, ["1", "2", "3", "4"]);

    let pin2 = pins.iter().find(|p| p.number == "2").unwrap();
    assert_eq!(pin2.name, "");
    assert_eq!(pin2.pin_type, ElectricalPinType::Passive);
    assert_eq!(pin2.shape, GraphicPinShape::Line);
    // (at -5.08 -2.54 90): (-50800, +25400) after the Y inversion of
    // parseXY(true); rotation 90 = PIN_UP; (length 1.27) -> 12700 IU.
    assert_eq!(pin2.position, Vector2I::new(-50800, 25400));
    assert_eq!(pin2.orientation, PinOrientation::Up);
    assert_eq!(pin2.length, Some(12700));
}
