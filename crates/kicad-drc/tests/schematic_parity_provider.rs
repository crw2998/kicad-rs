//! Integration + oracle tests for the schematic-parity DRC provider.
//!
//! DRCE codes owned (ported subset): `DRCE_DUPLICATE_FOOTPRINT`,
//! `DRCE_MISSING_FOOTPRINT`, `DRCE_EXTRA_FOOTPRINT`, `DRCE_NET_CONFLICT`.
//! (value/FPID/filters/DNP/field parity deferred — see provider docs.)
//!
//! The schematic netlist is built via `kicad-sch-conn` (`Schematic::load` +
//! `ConnectionGraph::calculate` + `netlist_nets`), mirroring how the C++ DRC
//! engine is fed a `NETLIST` from the schematic frame.

use std::path::Path;
use std::process::Command;

use kicad_drc::drc_item::{DrcCode, DrcItem};
use kicad_drc::engine::DrcEngine;
use kicad_drc::providers::schematic_parity::{SchNetlist, SchematicParityProvider};
use kicad_drc::test_provider::{DrcTestContext, DrcTestProvider};
use kicad_pcb::board::Board;
use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes;
use kicad_sch_conn::{netlist_nets, ConnectionGraph, Schematic};

fn load_board(path: &str) -> Board {
    let bytes = std::fs::read(path).expect("read board");
    parse_board_bytes(&bytes, path).expect("parse board")
}

fn load_netlist(sch_path: &str) -> SchNetlist {
    let sch = Schematic::load(Path::new(sch_path)).expect("load schematic");
    let graph = ConnectionGraph::calculate(&sch);
    let records = netlist_nets(&graph);
    SchNetlist::from_net_records(
        records
            .into_iter()
            .map(|r| (r.name, r.nodes.into_iter().map(|n| (n.reference, n.pin)).collect())),
    )
}

fn run(board: &Board, netlist: SchNetlist) -> Vec<DrcItem> {
    let provider = SchematicParityProvider::new(board, netlist);
    let engine = DrcEngine::new();
    let mut violations = Vec::new();
    {
        let mut ctx = DrcTestContext::new(&engine, &mut violations);
        provider.run(&mut ctx);
    }
    violations
}

fn count(v: &[DrcItem], code: DrcCode) -> usize {
    v.iter().filter(|x| x.code == code).count()
}

const BOARD: &str = "/root/workspace/kicad/qa/data/pcbnew/length_calculations.kicad_pcb";
const SCH: &str = "/root/workspace/kicad/qa/data/pcbnew/length_calculations.kicad_sch";

/// On a parity-clean board+schematic, the ported codes must be silent (the
/// oracle reports no missing/extra/duplicate/net_conflict for this board).
#[test]
fn clean_board_no_parity_violations() {
    if !Path::new(BOARD).exists() || !Path::new(SCH).exists() {
        eprintln!("skip: fixture missing");
        return;
    }
    let board = load_board(BOARD);
    let netlist = load_netlist(SCH);
    // Sanity: the schematic netlist actually has components.
    assert!(!netlist.references.is_empty(), "netlist should have components");

    let v = run(&board, netlist);
    assert_eq!(count(&v, DrcCode::DuplicateFootprint), 0, "duplicates");
    assert_eq!(count(&v, DrcCode::MissingFootprint), 0, "missing");
    assert_eq!(count(&v, DrcCode::ExtraFootprint), 0, "extra");
    assert_eq!(count(&v, DrcCode::NetConflict), 0, "net conflict");
}

/// Synthetic positive: removing a board footprint that the schematic expects
/// yields exactly one `DRCE_MISSING_FOOTPRINT` (the C++ "component in netlist
/// but not on board" path).
#[test]
fn missing_footprint_when_board_footprint_removed() {
    if !Path::new(BOARD).exists() {
        eprintln!("skip: fixture missing");
        return;
    }
    let mut board = load_board(BOARD);
    let netlist = load_netlist(SCH);
    assert!(!board.footprints.is_empty());

    // Pick a reference that exists both on board and in the netlist.
    let removed_ref = board
        .footprints
        .iter()
        .map(|f| f.reference().to_string())
        .find(|r| netlist.references.contains(r))
        .expect("a shared reference");

    board.footprints.retain(|f| f.reference() != removed_ref);

    let v = run(&board, netlist);
    assert_eq!(
        count(&v, DrcCode::MissingFootprint),
        1,
        "exactly one missing footprint for {removed_ref}"
    );
}

/// Synthetic positive: a board footprint whose reference is not in the netlist
/// (and not board-only) yields one `DRCE_EXTRA_FOOTPRINT`.
#[test]
fn extra_footprint_when_reference_not_in_netlist() {
    if !Path::new(BOARD).exists() {
        eprintln!("skip: fixture missing");
        return;
    }
    let mut board = load_board(BOARD);
    let netlist = load_netlist(SCH);

    // Rename one footprint's reference to something not in the netlist.
    let bogus = "ZZ999";
    assert!(!netlist.references.contains(bogus));
    if let Some(fp) = board.footprints.first_mut() {
        if let Some(field) = fp.fields.iter_mut().find(|f| f.is_reference()) {
            field.text.text.text = bogus.to_string();
        }
    }

    let v = run(&board, netlist);
    assert!(
        count(&v, DrcCode::ExtraFootprint) >= 1,
        "extra footprint for renamed reference"
    );
}

/// Oracle: compare the ported parity codes against `kicad-cli pcb drc
/// --schematic-parity` on a board that kicad-cli 9.0.2 can load.
///
/// `complex_hierarchy` loads in 9.0.2 and reports 68 `footprint_symbol_mismatch`
/// (DRCE_SCHEMATIC_PARITY: value/FPID/DNP/exclude — the **deferred** codes) and
/// **zero** of our ported codes (missing/extra/duplicate/net_conflict). We
/// assert our ported codes equal the oracle's (zero) and document the 68
/// deferred mismatches as the known gap. Ignored by default.
#[test]
#[ignore]
fn oracle_complex_hierarchy() {
    const CH_BOARD: &str = "/root/workspace/kicad/demos/complex_hierarchy/complex_hierarchy.kicad_pcb";
    const CH_SCH: &str = "/root/workspace/kicad/demos/complex_hierarchy/complex_hierarchy.kicad_sch";
    if !Path::new(CH_BOARD).exists() {
        return;
    }
    let out = std::env::temp_dir().join(format!("drc_parity_{}.json", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let ok = Command::new("kicad-cli")
        .args(["pcb", "drc", "--format", "json", "--severity-all", "--schematic-parity", "-o"])
        .arg(&out)
        .arg(CH_BOARD)
        .output()
        .map(|_| out.exists())
        .unwrap_or(false);
    if !ok {
        eprintln!("oracle unavailable; skip");
        return;
    }
    let text = std::fs::read_to_string(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    // The oracle reports our codes in `violations`; deferred DRCE_SCHEMATIC_PARITY
    // lands in the separate `schematic_parity` array.
    let oracle_in = |arr: &str, t: &str| {
        json.get(arr)
            .and_then(|a| a.as_array())
            .map(|a| a.iter().filter(|v| v.get("type").and_then(|x| x.as_str()) == Some(t)).count())
            .unwrap_or(0)
    };

    let board = load_board(CH_BOARD);
    let netlist = load_netlist(CH_SCH);
    let v = run(&board, netlist);

    assert_eq!(count(&v, DrcCode::DuplicateFootprint), oracle_in("violations", "duplicate_footprints"));
    assert_eq!(count(&v, DrcCode::MissingFootprint), oracle_in("violations", "missing_footprint"));
    assert_eq!(count(&v, DrcCode::ExtraFootprint), oracle_in("violations", "extra_footprint"));
    assert_eq!(count(&v, DrcCode::NetConflict), oracle_in("violations", "net_conflict"));

    let deferred = oracle_in("schematic_parity", "footprint_symbol_mismatch");
    eprintln!(
        "oracle parity OK: ported codes match (0); deferred footprint_symbol_mismatch={deferred} (DRCE_SCHEMATIC_PARITY, documented gap)"
    );
}
