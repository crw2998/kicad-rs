//! Ports of the eeschema netlist-exporter QA unit tests
//! (`qa/tests/eeschema/test_netlist_exporter_*.cpp`,
//! `test_issue24330_netlist_pin_truncation.cpp`).
//!
//! These assert the *master-correct* behaviour (the live `kicad-cli` 9.0.2
//! oracle differs for issue24330 — see COVERAGE.md — but the C++ QA tests
//! assert the fixed behaviour, which this port reproduces).

use std::path::Path;

use kicad_sch_conn::{ConnectionGraph, Schematic};

fn build(path: &str) -> (Schematic, ()) {
    let sch = Schematic::load(Path::new(path)).expect("load schematic");
    (sch, ())
}

/// `test_issue24330_netlist_pin_truncation.cpp`
/// `OrcadPCB2_PreservesLongPinNumbers`: the long alphanumeric pin numbers
/// `AAB10` / `AAB11` / `AAB12` must appear verbatim (the orcad pin field is
/// `(  <num> <net> )`, so the trailing space distinguishes a genuine pin token
/// from a substring of a net name).
#[test]
fn issue24330_orcadpcb2_preserves_long_pin_numbers() {
    let (sch, _) = build(
        "/root/workspace/kicad/qa/data/eeschema/netlists/issue24330/issue24330.kicad_sch",
    );
    let graph = ConnectionGraph::calculate(&sch);
    let netlist = kicad_netlist::export_orcadpcb2(&graph, "X");

    for num in ["AAB10 ", "AAB11 ", "AAB12 "] {
        assert!(
            netlist.contains(num),
            "OrcadPCB2: pin number {num:?} missing or truncated"
        );
    }
}

/// `test_issue24330_netlist_pin_truncation.cpp`
/// `Cadstar_PreservesLongPinNumbers`.
#[test]
fn issue24330_cadstar_preserves_long_pin_numbers() {
    let (sch, _) = build(
        "/root/workspace/kicad/qa/data/eeschema/netlists/issue24330/issue24330.kicad_sch",
    );
    let graph = ConnectionGraph::calculate(&sch);
    let netlist = kicad_netlist::export_cadstar(&graph, "X", "X");

    for num in ["AAB10", "AAB11", "AAB12"] {
        assert!(
            netlist.contains(num),
            "CadStar: pin number {num:?} missing or truncated"
        );
    }
}

/// `test_issue24330_netlist_pin_truncation.cpp` (xml flavour): the kicadxml
/// `<node>` for the truncation symbol must carry the full pin number.
#[test]
fn issue24330_kicadxml_preserves_long_pin_numbers() {
    let (sch, _) = build(
        "/root/workspace/kicad/qa/data/eeschema/netlists/issue24330/issue24330.kicad_sch",
    );
    let graph = ConnectionGraph::calculate(&sch);
    let xml = kicad_netlist::export_kicadxml(&graph, "X", "X");

    for num in ["pin=\"AAB10\"", "pin=\"AAB11\"", "pin=\"AAB12\""] {
        assert!(xml.contains(num), "kicadxml: {num:?} missing or truncated");
    }
}

/// `test_netlist_exporter_xml_stacked.cpp` (adapted to 9.0.2 semantics): a net
/// whose pins are not explicitly no-connected carries a plain `passive`
/// pintype with no `+no_connect` suffix.
#[test]
fn stacked_passive_nets_have_no_no_connect_suffix() {
    let (sch, _) = build(
        "/root/workspace/kicad/qa/data/eeschema/netlists/bus_connection/bus_connection.kicad_sch",
    );
    let graph = ConnectionGraph::calculate(&sch);
    let xml = kicad_netlist::export_kicadxml(&graph, "X", "X");

    assert!(xml.contains("pintype=\"passive\""));
    assert!(
        !xml.contains("passive+no_connect"),
        "no explicit no-connects in this design"
    );
}

/// `test_netlist_exporter_xml.cpp` `no_connect`: explicit no-connect markers
/// produce a `+no_connect` pintype suffix (but not on intrinsically
/// no-connect-typed pins).
#[test]
fn explicit_no_connect_marks_pintype() {
    let (sch, _) = build(
        "/root/workspace/kicad/demos/video/video.kicad_sch",
    );
    let graph = ConnectionGraph::calculate(&sch);
    let xml = kicad_netlist::export_kicadxml(&graph, "X", "X");

    assert!(
        xml.contains("+no_connect"),
        "video has explicitly no-connected pins"
    );
    assert!(
        !xml.contains("no_connect+no_connect"),
        "an intrinsically no_connect pin must not be double-suffixed"
    );
}

/// The s-expression and XML headers carry the schematic source path.
#[test]
fn header_source_present() {
    let (sch, _) = build(
        "/root/workspace/kicad/qa/data/eeschema/netlists/bus_connection/bus_connection.kicad_sch",
    );
    let graph = ConnectionGraph::calculate(&sch);
    let sexpr = kicad_netlist::export_kicadsexpr(&graph, "D", "T");
    assert!(sexpr.contains("(tool \"T\")"));
    assert!(sexpr.contains("(date \"D\")"));
    assert!(sexpr.contains("bus_connection.kicad_sch"));
}

/// Net-code numbering: the s-expr and XML flavours number nets from the full
/// (sorted) net list, so a design with bus-parent / power nets that emit no
/// `<node>` still consumes codes — the first emitted net is not necessarily
/// code 1.  (Regression for the net-code positioning rule.)
#[test]
fn net_codes_count_skipped_nets() {
    let (sch, _) = build(
        "/root/workspace/kicad/qa/data/eeschema/netlists/bus_connection/bus_connection.kicad_sch",
    );
    let graph = ConnectionGraph::calculate(&sch);
    let sexpr = kicad_netlist::export_kicadsexpr(&graph, "X", "X");
    // The first emitted net (/top.x) is code 6 in 9.0.2 — five power/bus nets
    // precede it in the sorted list.
    assert!(sexpr.contains("(net (code \"6\") (name \"/top.x\")"));
}
