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

// ---------------------------------------------------------------------------
// Junction-at-wire-midpoint: BEHAVIOUR PIN (master-only rule, no oracle)
// ---------------------------------------------------------------------------
//
// These three tests are **behaviour pins**, not oracle-derived assertions.
// They exist because `updateItemConnectivity`'s junction rule
// (`GetBusesAndWires( point, aIgnoreEndpoints = true )`) is master-only:
// upstream added it in 6b8479c967c8709ff34a5e7a8e7154e56e7dc275 ("Fix pin
// connectivity when junction is at wire midpoint", kicad#23143), which is in
// the pinned corpus revision 87de73b but NOT in the 9.0 branch.  `kicad-cli`
// 9.0.2 therefore reports the `unsplit + junction` case as OPEN where we
// report one net, and no corpus schematic contains the geometry, so
// `tests/oracle.rs` cannot cover it.  See COVERAGE.md
// ("Version-gap behaviours").
//
// If one of these starts failing, the junction rule changed — check it against
// master's `connection_graph.cpp` before touching the assertion.

/// Trunk between R1.2 (50.8, 54.61) and R2.1 (50.8, 67.31); branch from
/// R3.2 (71.12, 44.45) arriving at the trunk's midpoint (50.8, 60.96).
///
/// * `split`    — trunk emitted as two segments meeting at the tee.
/// * `junction` — a `(junction)` placed at the tee.
fn tee_schematic(split: bool, junction: bool) -> String {
    let mut s = String::from(
        r#"(kicad_sch (version 20250114) (generator "eeschema")
  (uuid "0726da34-7ebd-4ee8-b505-b058585346ad")
  (paper "A4")
  (lib_symbols
    (symbol "tee:R"
      (pin_numbers (hide yes)) (pin_names (offset 0))
      (exclude_from_sim no) (in_bom yes) (on_board yes)
      (property "Reference" "R" (at 2.032 0 90) (effects (font (size 1.27 1.27))))
      (property "Value" "R" (at 0 0 90) (effects (font (size 1.27 1.27))))
      (symbol "R_0_1"
        (rectangle (start -1.016 -2.54) (end 1.016 2.54)
          (stroke (width 0.254) (type default)) (fill (type none))))
      (symbol "R_1_1"
        (pin passive line (at 0 3.81 270) (length 1.27)
          (name "~" (effects (font (size 1.524 1.524))))
          (number "1" (effects (font (size 1.524 1.524)))))
        (pin passive line (at 0 -3.81 90) (length 1.27)
          (name "~" (effects (font (size 1.524 1.524))))
          (number "2" (effects (font (size 1.524 1.524))))))))
"#,
    );

    // R1 body at (50.8, 50.8): pin 2 at (50.8, 54.61).
    // R2 body at (50.8, 71.12): pin 1 at (50.8, 67.31).
    // R3 body at (71.12, 40.64): pin 2 at (71.12, 44.45).
    for (idx, (reference, x, y)) in [("R1", 50.8, 50.8), ("R2", 50.8, 71.12), ("R3", 71.12, 40.64)]
        .into_iter()
        .enumerate()
    {
        s.push_str(&format!(
            r#"  (symbol (lib_id "tee:R") (at {x} {y} 0) (unit 1)
    (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no)
    (uuid "09b6e442-c8fa-4f1b-ae39-afc57361{idx:04}")
    (property "Reference" "{reference}" (at {x} {y} 0) (effects (font (size 1.27 1.27))))
    (property "Value" "10k" (at {x} {y} 0) (effects (font (size 1.27 1.27))))
    (pin "1" (uuid "eea5c65f-6caa-4daf-bd3f-39d88757{idx:04}"))
    (pin "2" (uuid "39d136bc-b6e1-4656-a684-c7060908{idx:04}"))
    (instances (project "tee"
      (path "/0726da34-7ebd-4ee8-b505-b058585346ad" (reference "{reference}") (unit 1)))))
"#
        ));
    }

    let trunk: &[(f64, f64, f64, f64)] = if split {
        &[(50.8, 54.61, 50.8, 60.96), (50.8, 60.96, 50.8, 67.31)]
    } else {
        &[(50.8, 54.61, 50.8, 67.31)]
    };

    for (i, &(x1, y1, x2, y2)) in trunk
        .iter()
        .chain([(71.12, 44.45, 71.12, 60.96), (71.12, 60.96, 50.8, 60.96)].iter())
        .enumerate()
    {
        s.push_str(&format!(
            r#"  (wire (pts (xy {x1} {y1}) (xy {x2} {y2}))
    (stroke (width 0) (type default))
    (uuid "e45b6e84-7826-4c03-aa1e-da41cb3b{i:04}"))
"#
        ));
    }

    if junction {
        s.push_str(
            r#"  (junction (at 50.8 60.96) (diameter 0) (color 0 0 0 0)
    (uuid "268242b7-ef53-4ab2-9a11-735fdf450001"))
"#,
        );
    }

    s.push_str("  (sheet_instances (path \"/\" (page \"1\")))\n)\n");
    s
}

/// Nodes (`ref:pin`) of the net that R1 pin 2 belongs to.
fn trunk_net_nodes(path: &Path) -> Vec<String> {
    let sch = Schematic::load(path).expect("load");
    let graph = ConnectionGraph::calculate(&sch);

    let mut nodes: Vec<String> = kicad_sch_conn::netlist_nets(&graph)
        .into_iter()
        .find(|net| {
            net.nodes
                .iter()
                .any(|n| n.reference == "R1" && n.pin == "2")
        })
        .map(|net| {
            net.nodes
                .iter()
                .map(|n| format!("{}:{}", n.reference, n.pin))
                .collect()
        })
        .expect("a net containing R1 pin 2");

    nodes.sort();
    nodes
}

/// BEHAVIOUR PIN. Unsplit trunk + junction at the tee: master connects
/// (kicad#23143); `kicad-cli` 9.0.2 reports this as two nets. We follow
/// master. See COVERAGE.md "Version-gap behaviours".
#[test]
fn junction_at_wire_midpoint_connects_master_only() {
    let path = write_sch("tee-unsplit-junction", &tee_schematic(false, true));

    assert_eq!(
        trunk_net_nodes(&path),
        vec!["R1:2", "R2:1", "R3:2"],
        "master's junction-midpoint rule must pull R3 onto the trunk net \
         (9.0.2 would report R3:2 as unconnected)"
    );
}

/// BEHAVIOUR PIN (control). Unsplit trunk, *no* junction: open in master and
/// in 9.0.2 alike. A wire END landing mid-segment never connects on its own.
#[test]
fn junction_at_wire_midpoint_without_junction_stays_open() {
    let path = write_sch("tee-unsplit-nojunction", &tee_schematic(false, false));

    assert_eq!(
        trunk_net_nodes(&path),
        vec!["R1:2", "R2:1"],
        "an unsplit tee with no junction must stay open"
    );
}

/// BEHAVIOUR PIN (control). Trunk split at the tee: connected everywhere,
/// with or without the junction dot. This is the geometry the GUI produces.
#[test]
fn junction_at_wire_midpoint_split_trunk_connects_either_way() {
    for (name, junction) in [("tee-split-junction", true), ("tee-split-nojunction", false)] {
        let path = write_sch(name, &tee_schematic(true, junction));

        assert_eq!(
            trunk_net_nodes(&path),
            vec!["R1:2", "R2:1", "R3:2"],
            "{name}: coincident endpoints connect with or without a junction"
        );
    }
}
