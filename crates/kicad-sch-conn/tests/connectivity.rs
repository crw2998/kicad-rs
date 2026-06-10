//! Connectivity unit tests ported from the C++ QA suite:
//! - `qa/tests/eeschema/test_label_bus_connectivity.cpp` (issue #18605)
//! - `qa/tests/eeschema/test_nc_pin_connectivity.cpp` (connectivity cases;
//!   the ERC cases belong to the ERC wave)
//! - `qa/tests/eeschema/test_bus_net_name_determinism.cpp` (issue #18606)
//!
//! The C++ fixtures build schematics in memory; this port writes equivalent
//! `.kicad_sch` files to a temp dir and runs the full-rebuild pipeline (the
//! incremental-recalculation halves of the C++ tests are deferred — see
//! COVERAGE.md).

use std::path::{Path, PathBuf};

use kicad_sch_conn::{ConnectionGraph, ItemKind, Schematic};

fn write_sch(name: &str, body: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kicad-sch-conn-test-{}-{}",
        std::process::id(),
        name
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join(format!("{name}.kicad_sch"));
    std::fs::write(&path, body).expect("write sch");
    path
}

/// A schematic with a bus wire from (0,0) to (500,0) mm and a label at
/// (250,0): the in-memory fixture from `test_label_bus_connectivity.cpp`.
fn bus_label_schematic(label: &str) -> String {
    format!(
        r#"(kicad_sch (version 20210621) (generator eeschema)
  (uuid 11111111-2222-3333-4444-555555555555)
  (paper "A4")
  (bus (pts (xy 0 0) (xy 500 0))
    (stroke (width 0) (type default) (color 0 0 0 0))
    (uuid aaaaaaaa-0000-0000-0000-000000000001)
  )
  (label "{label}" (at 250 0 0)
    (effects (font (size 1.27 1.27)) (justify left bottom))
    (uuid aaaaaaaa-0000-0000-0000-000000000002)
  )
  (sheet_instances (path "/" (page "1")))
)
"#
    )
}

fn bus_wire_members(path: &Path) -> usize {
    let sch = Schematic::load(path).expect("load");
    let graph = ConnectionGraph::calculate(&sch);

    let (bus_item, _) = graph
        .arena_items()
        .find(|(_, data)| matches!(data.kind, ItemKind::Bus { .. }))
        .expect("bus wire item");

    let conn_id = graph.item_conn(bus_item, 0).expect("bus connection");
    let conn = graph.conn(conn_id);

    assert!(conn.is_bus(), "bus wire should have a bus connection");
    conn.members.len()
}

/// `LabelNetToBusConnectivity` (issue #18605): a non-bus label on a bus wire
/// leaves the bus without members; a bus label provides them.  (The C++
/// exercises the incremental path; full rebuilds of both states are
/// equivalent for the final connectivity.)
#[test]
fn label_net_to_bus_connectivity() {
    let plain = write_sch("label-net", &bus_label_schematic("test"));
    assert_eq!(bus_wire_members(&plain), 0);

    let bus = write_sch("label-bus", &bus_label_schematic("test[0..7]"));
    assert_eq!(bus_wire_members(&bus), 8);
}

/// `BusLabelFullRecalculation`: DATA[0..3] = 4 members.
#[test]
fn bus_label_full_recalculation() {
    let path = write_sch("label-data", &bus_label_schematic("DATA[0..3]"));
    assert_eq!(bus_wire_members(&path), 4);
}

/// Build the two-symbol stacked-pin fixture from
/// `test_nc_pin_connectivity.cpp`: two single-pin symbols whose pins land on
/// the same point.  `pin2_type` is the electrical type token of the second
/// symbol's pin.
fn stacked_pin_schematic(pin1_type: &str, pin2_type: &str) -> String {
    let lib_symbol = |name: &str, pin_type: &str| {
        format!(
            r#"    (symbol "test:{name}" (pin_names (offset 1.016)) (in_bom yes) (on_board yes)
      (property "Reference" "U" (id 0) (at 0 0 0) (effects (font (size 1.27 1.27))))
      (property "Value" "{name}" (id 1) (at 0 0 0) (effects (font (size 1.27 1.27))))
      (property "Footprint" "" (id 2) (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
      (property "Datasheet" "" (id 3) (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
      (symbol "{name}_1_1"
        (pin {pin_type} line (at 0 0 0) (length 2.54)
          (name "p" (effects (font (size 1.27 1.27))))
          (number "1" (effects (font (size 1.27 1.27))))
        )
      )
    )
"#
        )
    };

    format!(
        r#"(kicad_sch (version 20210621) (generator eeschema)
  (uuid 22222222-2222-3333-4444-555555555555)
  (paper "A4")
  (lib_symbols
{}{})
  (symbol (lib_id "test:sym1") (at 100 100 0) (unit 1)
    (in_bom yes) (on_board yes)
    (uuid bbbbbbbb-0000-0000-0000-000000000001)
    (property "Reference" "U1" (id 0) (at 100 100 0) (effects (font (size 1.27 1.27))))
    (property "Value" "sym1" (id 1) (at 100 100 0) (effects (font (size 1.27 1.27))))
    (property "Footprint" "" (id 2) (at 100 100 0) (effects (font (size 1.27 1.27)) hide))
    (property "Datasheet" "" (id 3) (at 100 100 0) (effects (font (size 1.27 1.27)) hide))
    (pin "1" (uuid cccccccc-0000-0000-0000-000000000001))
  )
  (symbol (lib_id "test:sym2") (at 100 100 0) (unit 1)
    (in_bom yes) (on_board yes)
    (uuid bbbbbbbb-0000-0000-0000-000000000002)
    (property "Reference" "U2" (id 0) (at 100 100 0) (effects (font (size 1.27 1.27))))
    (property "Value" "sym2" (id 1) (at 100 100 0) (effects (font (size 1.27 1.27))))
    (property "Footprint" "" (id 2) (at 100 100 0) (effects (font (size 1.27 1.27)) hide))
    (property "Datasheet" "" (id 3) (at 100 100 0) (effects (font (size 1.27 1.27)) hide))
    (pin "1" (uuid cccccccc-0000-0000-0000-000000000002))
  )
  (sheet_instances (path "/" (page "1")))
  (symbol_instances
    (path "/bbbbbbbb-0000-0000-0000-000000000001" (reference "U1") (unit 1) (value "sym1") (footprint ""))
    (path "/bbbbbbbb-0000-0000-0000-000000000002" (reference "U2") (unit 1) (value "sym2") (footprint ""))
  )
)
"#,
        lib_symbol("sym1", pin1_type),
        lib_symbol("sym2", pin2_type)
    )
}

fn pin_subgraph_codes(path: &Path) -> (i64, i64, bool) {
    let sch = Schematic::load(path).expect("load");
    let graph = ConnectionGraph::calculate(&sch);

    let pins: Vec<_> = graph
        .arena_items()
        .filter(|(_, data)| matches!(data.kind, ItemKind::SymbolPin { .. }))
        .map(|(id, _)| id)
        .collect();
    assert_eq!(pins.len(), 2);

    let conn1 = graph.item_conn(pins[0], 0).expect("conn1");
    let conn2 = graph.item_conn(pins[1], 0).expect("conn2");

    let connected = graph.arena[pins[0]]
        .connected
        .get(&0)
        .map(|s| s.contains(&pins[1]))
        .unwrap_or(false);

    (
        graph.conn(conn1).subgraph_code,
        graph.conn(conn2).subgraph_code,
        connected,
    )
}

/// `StackedNCPins`: two NC pins at the same position do not connect and end
/// up in different subgraphs.
#[test]
fn stacked_nc_pins() {
    let path = write_sch("stacked-nc", &stacked_pin_schematic("no_connect", "no_connect"));
    let (code1, code2, connected) = pin_subgraph_codes(&path);

    assert!(!connected, "stacked NC pins should not be connected");
    assert_ne!(code1, code2, "stacked NC pins should be in different subgraphs");
}

/// `NCPinStackedWithNormalPin`: an NC pin does not connect to a normal pin
/// at the same position.
#[test]
fn nc_pin_stacked_with_normal_pin() {
    let path = write_sch("stacked-nc-normal", &stacked_pin_schematic("no_connect", "passive"));
    let (code1, code2, _) = pin_subgraph_codes(&path);

    assert_ne!(code1, code2, "NC pin should not connect to normal pin");
}

/// `StackedNCPinsOnSameSymbol`: two NC pins of one symbol at the same
/// position stay in different subgraphs.
#[test]
fn stacked_nc_pins_on_same_symbol() {
    let body = r#"(kicad_sch (version 20210621) (generator eeschema)
  (uuid 33333333-2222-3333-4444-555555555555)
  (paper "A4")
  (lib_symbols
    (symbol "test:sym1" (pin_names (offset 1.016)) (in_bom yes) (on_board yes)
      (property "Reference" "U" (id 0) (at 0 0 0) (effects (font (size 1.27 1.27))))
      (property "Value" "sym1" (id 1) (at 0 0 0) (effects (font (size 1.27 1.27))))
      (property "Footprint" "" (id 2) (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
      (property "Datasheet" "" (id 3) (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
      (symbol "sym1_1_1"
        (pin no_connect line (at 0 0 0) (length 2.54)
          (name "a" (effects (font (size 1.27 1.27))))
          (number "1" (effects (font (size 1.27 1.27))))
        )
        (pin no_connect line (at 0 0 0) (length 2.54)
          (name "b" (effects (font (size 1.27 1.27))))
          (number "2" (effects (font (size 1.27 1.27))))
        )
      )
    )
  )
  (symbol (lib_id "test:sym1") (at 100 100 0) (unit 1)
    (in_bom yes) (on_board yes)
    (uuid bbbbbbbb-0000-0000-0000-000000000001)
    (property "Reference" "U1" (id 0) (at 100 100 0) (effects (font (size 1.27 1.27))))
    (property "Value" "sym1" (id 1) (at 100 100 0) (effects (font (size 1.27 1.27))))
    (property "Footprint" "" (id 2) (at 100 100 0) (effects (font (size 1.27 1.27)) hide))
    (property "Datasheet" "" (id 3) (at 100 100 0) (effects (font (size 1.27 1.27)) hide))
    (pin "1" (uuid cccccccc-0000-0000-0000-000000000001))
    (pin "2" (uuid cccccccc-0000-0000-0000-000000000002))
  )
  (sheet_instances (path "/" (page "1")))
  (symbol_instances
    (path "/bbbbbbbb-0000-0000-0000-000000000001" (reference "U1") (unit 1) (value "sym1") (footprint ""))
  )
)
"#;
    let path = write_sch("stacked-nc-same", body);
    let (code1, code2, _) = pin_subgraph_codes(&path);

    assert_ne!(
        code1, code2,
        "stacked NC pins on the same symbol should not be connected"
    );
}

/// NC pins get `unconnected-(...)` net names (`SCH_PIN::GetDefaultNetName`).
#[test]
fn nc_pin_unconnected_net_name() {
    let path = write_sch("nc-name", &stacked_pin_schematic("no_connect", "passive"));
    let sch = Schematic::load(&path).expect("load");
    let graph = ConnectionGraph::calculate(&sch);

    let names: Vec<String> = graph
        .net_map()
        .keys()
        .map(|(name, _)| name.clone())
        .collect();

    assert!(
        names.iter().any(|n| n.starts_with("unconnected-(U1-")),
        "expected an unconnected-(U1-…) net, got {names:?}"
    );
}

/// `ShortedBusNetsHaveDeterministicName` (issue #18606,
/// `test_bus_net_name_determinism.cpp`): when bus members A0..A3 are shorted
/// together in a child sheet, the resulting net is deterministically named
/// `/A0` (alphabetically first member, inherited from the parent bus).
#[test]
fn shorted_bus_nets_have_deterministic_name() {
    let fixture =
        PathBuf::from("/root/workspace/kicad/qa/data/eeschema/issue18606/issue18606.kicad_sch");

    if !fixture.is_file() {
        panic!("fixture missing: {}", fixture.display());
    }

    for iteration in 0..3 {
        let sch = Schematic::load(&fixture).expect("load");
        let graph = ConnectionGraph::calculate(&sch);

        // Find R201's first pin and check its net name.
        let mut found_net = None;

        'outer: for sheet in graph.sheet_keys() {
            let path = &graph.sheet_list.paths[sheet];
            let Some(screen) = path.last_screen() else { continue };

            for (item, data) in graph.arena_items() {
                if data.screen != screen {
                    continue;
                }

                let ItemKind::SymbolPin { symbol, .. } = data.kind else {
                    continue;
                };

                let entry = &sch.screens[screen].symbols[symbol];

                if sch.symbol_ref(screen, entry, path, false) == "R201" {
                    if let Some(name) = graph.item_net_name(item, sheet) {
                        found_net = Some(name);
                        break 'outer;
                    }
                }
            }
        }

        assert_eq!(
            found_net.as_deref(),
            Some("/A0"),
            "iteration {iteration}: expected /A0"
        );
    }
}
