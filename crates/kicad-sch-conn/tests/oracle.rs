//! Keystone oracle: net membership vs `kicad-cli sch export netlist --format
//! kicadsexpr` (KiCad 9.0.2).
//!
//! For each corpus schematic the C++ CLI's resolved netlist is parsed with
//! the `kicad-sexpr` crate and compared net-by-net against this crate's
//! connection graph:
//!   - the partition of pins into nets must be identical (hard requirement);
//!   - net names must match, except for individually whitelisted
//!     9.0.2-vs-master gaps (see COVERAGE.md).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use kicad_sch_conn::{netlist_nets, ConnectionGraph, Schematic};
use kicad_sexpr::Sexpr;

type Pin = (String, String);
type Nets = BTreeMap<String, BTreeSet<Pin>>;

/// Run kicad-cli on a schematic and parse the resulting netlist into
/// net name → set of (ref, pin).
fn oracle_nets(sch_path: &Path) -> Nets {
    let out_path = std::env::temp_dir().join(format!(
        "kicad-sch-conn-oracle-{}-{}.net",
        std::process::id(),
        sch_path
            .file_stem()
            .map(|s| s.to_string_lossy().replace(' ', "_"))
            .unwrap_or_default()
    ));

    let status = Command::new("kicad-cli")
        .args(["sch", "export", "netlist", "--format", "kicadsexpr", "-o"])
        .arg(&out_path)
        .arg(sch_path)
        .output()
        .expect("failed to run kicad-cli");

    assert!(
        status.status.success(),
        "kicad-cli failed for {}: {}",
        sch_path.display(),
        String::from_utf8_lossy(&status.stderr)
    );

    let bytes = std::fs::read(&out_path).expect("netlist file readable");
    let _ = std::fs::remove_file(&out_path);

    let sexpr = Sexpr::parse_bytes(&bytes, "netlist").expect("netlist parses");
    let mut nets: Nets = BTreeMap::new();

    let top = sexpr.as_list().expect("top-level list");

    let find_section = |name: &str| -> Option<&Sexpr> {
        top.iter().find(|e| {
            e.as_list()
                .and_then(|l| l.first())
                .and_then(|s| s.as_symbol())
                == Some(name)
        })
    };

    let Some(nets_section) = find_section("nets") else {
        return nets;
    };

    for net in nets_section.as_list().unwrap_or(&[]).iter().skip(1) {
        let Some(list) = net.as_list() else { continue };

        if list.first().and_then(|s| s.as_symbol()) != Some("net") {
            continue;
        }

        let mut name = String::new();
        let mut pins: BTreeSet<Pin> = BTreeSet::new();

        for field in list.iter().skip(1) {
            let Some(fl) = field.as_list() else { continue };

            match fl.first().and_then(|s| s.as_symbol()) {
                Some("name") => {
                    name = fl
                        .get(1)
                        .and_then(|v| v.atom_text())
                        .unwrap_or_default()
                        .to_owned();
                }
                Some("node") => {
                    let mut reference = String::new();
                    let mut pin = String::new();

                    for attr in fl.iter().skip(1) {
                        let Some(al) = attr.as_list() else { continue };

                        match al.first().and_then(|s| s.as_symbol()) {
                            Some("ref") => {
                                reference = al
                                    .get(1)
                                    .and_then(|v| v.atom_text())
                                    .unwrap_or_default()
                                    .to_owned();
                            }
                            Some("pin") => {
                                pin = al
                                    .get(1)
                                    .and_then(|v| v.atom_text())
                                    .unwrap_or_default()
                                    .to_owned();
                            }
                            _ => {}
                        }
                    }

                    pins.insert((reference, pin));
                }
                _ => {}
            }
        }

        if !pins.is_empty() {
            nets.insert(name, pins);
        }
    }

    nets
}

/// Build our nets for a schematic.
fn rust_nets(sch_path: &Path) -> Nets {
    let sch = Schematic::load(sch_path).expect("schematic loads");
    let graph = ConnectionGraph::calculate(&sch);

    netlist_nets(&graph)
        .into_iter()
        .map(|net| {
            (
                net.name,
                net.nodes
                    .into_iter()
                    .map(|n| (n.reference, n.pin))
                    .collect(),
            )
        })
        .collect()
}

/// Whitelisted 9.0.2-vs-master net-naming gaps, keyed by
/// (corpus file stem, oracle net name, our name).  See COVERAGE.md for
/// justifications.
const NAME_WHITELIST: &[(&str, &str, &str)] = &[
    // Master sorts bus neighbors by name before propagation (the
    // determinism fix for issue 18606, asserted as "/A0" by
    // qa/tests/eeschema/test_bus_net_name_determinism.cpp); 9.0.2 picks an
    // unordered-map-dependent member ("/A3").
    ("issue18606", "/A3", "/A0"),
];

fn name_whitelisted(stem: &str, oracle_name: &str, ours: &str) -> bool {
    NAME_WHITELIST
        .iter()
        .any(|&(s, o, r)| s == stem && o == oracle_name && r == ours)
}

fn compare(sch_path: &Path) -> Vec<String> {
    let stem = sch_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();

    let oracle = oracle_nets(sch_path);
    let ours = rust_nets(sch_path);
    let mut errors: Vec<String> = Vec::new();

    // Compare the partitions as multisets of (sorted pin set, name).
    // (ref, pin) pairs are not unique identifiers in unannotated designs
    // (several "R?" symbols), so the nets are paired up by their pin sets.
    let to_sorted = |nets: &Nets| -> Vec<(Vec<Pin>, String)> {
        let mut v: Vec<(Vec<Pin>, String)> = nets
            .iter()
            .map(|(name, pins)| (pins.iter().cloned().collect(), name.clone()))
            .collect();
        v.sort();
        v
    };

    let oracle_sorted = to_sorted(&oracle);
    let ours_sorted = to_sorted(&ours);

    // Hard requirement: identical pin partition (multiset of pin sets).
    let oracle_partition: Vec<&Vec<Pin>> = oracle_sorted.iter().map(|(p, _)| p).collect();
    let our_partition: Vec<&Vec<Pin>> = ours_sorted.iter().map(|(p, _)| p).collect();

    if oracle_partition != our_partition {
        for (pins, name) in &oracle_sorted {
            if !our_partition.contains(&pins) {
                errors.push(format!(
                    "oracle net {:?} with pins {:?} has no matching pin set in ours",
                    name, pins
                ));
            }
        }

        for (pins, name) in &ours_sorted {
            if !oracle_partition.contains(&pins) {
                errors.push(format!(
                    "our net {:?} with pins {:?} has no matching pin set in oracle",
                    name, pins
                ));
            }
        }

        if errors.is_empty() {
            errors.push("pin partitions differ in multiplicity".to_owned());
        }

        return errors;
    }

    // Names: compare pairwise after sorting by (pins, name).
    for ((pins, oracle_name), (_, our_name)) in oracle_sorted.iter().zip(&ours_sorted) {
        if oracle_name != our_name && !name_whitelisted(&stem, oracle_name, our_name) {
            errors.push(format!(
                "net name mismatch for pins {:?}: oracle {:?} vs ours {:?}",
                pins, oracle_name, our_name
            ));
        }
    }

    errors
}

fn assert_matches(path: &str) {
    let sch_path = PathBuf::from(path);

    if !sch_path.is_file() {
        panic!("corpus file missing: {path}");
    }

    let errors = compare(&sch_path);

    assert!(
        errors.is_empty(),
        "{} mismatches for {}:\n{}",
        errors.len(),
        path,
        errors.join("\n")
    );
}

const QA_NETLISTS: &str = "/root/workspace/kicad/qa/data/eeschema/netlists";
const DEMOS: &str = "/root/workspace/kicad/demos";

macro_rules! oracle_test {
    ($name:ident, $path:expr) => {
        #[test]
        fn $name() {
            assert_matches($path);
        }
    };
}

// --- demos (hierarchical designs) ------------------------------------------
oracle_test!(
    demo_complex_hierarchy,
    "/root/workspace/kicad/demos/complex_hierarchy/complex_hierarchy.kicad_sch"
);

#[test]
fn demo_interf_u() {
    assert_matches(&format!("{DEMOS}/interf_u/interf_u.kicad_sch"));
}

#[test]
fn demo_sonde_xilinx() {
    assert_matches(&format!("{DEMOS}/sonde xilinx/sonde xilinx.kicad_sch"));
}

#[test]
fn demo_video() {
    assert_matches(&format!("{DEMOS}/video/video.kicad_sch"));
}

#[test]
fn demo_kit_dev_coldfire() {
    assert_matches(&format!(
        "{DEMOS}/kit-dev-coldfire-xilinx_5213/kit-dev-coldfire-xilinx_5213.kicad_sch"
    ));
}

#[test]
fn demo_vme_wren() {
    // Large modern hierarchy (30+ sheets, repeated sub-sheets, buses).
    assert_matches(&format!("{DEMOS}/vme-wren/vme-wren.kicad_sch"));
}

#[test]
fn demo_multichannel_mixer() {
    // Repeated channel-strip sub-sheets sharing one screen.
    assert_matches(&format!("{DEMOS}/multichannel/multichannel_mixer.kicad_sch"));
}

#[test]
fn demo_openair_max() {
    assert_matches(&format!("{DEMOS}/openair-max/One-Air-Max.kicad_sch"));
}

#[test]
fn demo_royalblue54l_feather() {
    assert_matches(&format!(
        "{DEMOS}/royalblue54L_feather/RoyalBlue54L-Feather.kicad_sch"
    ));
}

// --- qa netlist fixtures ----------------------------------------------------
macro_rules! qa_test {
    ($name:ident, $dir:literal, $file:literal) => {
        #[test]
        fn $name() {
            assert_matches(&format!("{QA_NETLISTS}/{}/{}", $dir, $file));
        }
    };
    ($name:ident, $dir:literal) => {
        #[test]
        fn $name() {
            assert_matches(&format!("{QA_NETLISTS}/{0}/{0}.kicad_sch", $dir));
        }
    };
}

qa_test!(qa_bus_connection, "bus_connection");
qa_test!(qa_bus_entries, "bus_entries");
qa_test!(qa_bus_junctions, "bus_junctions");
qa_test!(qa_complex_hierarchy, "complex_hierarchy");
qa_test!(
    qa_complex_hierarchy_shared,
    "complex_hierarchy_shared",
    "complex_hierarchy.kicad_sch"
);
qa_test!(qa_component_classes, "component_classes");
qa_test!(qa_group_bus_matching, "group_bus_matching");
qa_test!(qa_hierarchy_aliases, "hierarchy_aliases");
qa_test!(qa_issue14494, "issue14494");
qa_test!(qa_issue14657, "issue14657");
qa_test!(qa_issue14818, "issue14818");
qa_test!(qa_issue16003, "issue16003");
qa_test!(qa_issue16439, "issue16439");
qa_test!(qa_issue16915, "issue16915");
qa_test!(qa_issue24330, "issue24330");
qa_test!(qa_legacy_power, "legacy_power");
qa_test!(qa_multinetclasses, "multinetclasses");
qa_test!(qa_noconnects, "noconnects");
qa_test!(qa_prefix_bus_alias, "prefix_bus_alias");
qa_test!(qa_test_global_promotion, "test_global_promotion");
qa_test!(qa_test_global_promotion_2, "test_global_promotion_2");
qa_test!(qa_test_hier_no_connect, "test_hier_no_connect");
qa_test!(qa_test_hier_renaming, "test_hier_renaming");
qa_test!(qa_test_multiunit_reannotate, "test_multiunit_reannotate");
qa_test!(qa_test_multiunit_reannotate_2, "test_multiunit_reannotate_2");
qa_test!(qa_test_multiunit_reannotate_3, "test_multiunit_reannotate_3");
qa_test!(qa_test_multiunit_reannotate_4, "test_multiunit_reannotate_4");
qa_test!(qa_test_multiunit_reannotate_5, "test_multiunit_reannotate_5");
qa_test!(
    qa_test_multiunit_reannotate_same_value,
    "test_multiunit_reannotate_same_value"
);
qa_test!(qa_top_level_hier_pins, "top_level_hier_pins");
qa_test!(qa_video, "video");
qa_test!(
    qa_weak_vector_bus_disambiguation,
    "weak_vector_bus_disambiguation"
);

// --- standalone qa/data/eeschema schematics ---------------------------------
const QA_DATA: &str = "/root/workspace/kicad/qa/data/eeschema";

macro_rules! qa_data_test {
    ($name:ident, $file:literal) => {
        #[test]
        fn $name() {
            assert_matches(&format!("{QA_DATA}/{}.kicad_sch", $file));
        }
    };
}

qa_data_test!(qa_issue10926_1, "issue10926_1");
qa_data_test!(qa_issue13212, "issue13212");
qa_data_test!(qa_no_connect_on_pin, "NoConnectOnPin");
qa_data_test!(qa_no_connect_on_line, "NoConnectOnLine");
qa_data_test!(qa_nc_pins_connected_by_line, "NoConnectPinsConnectedByLine");
qa_data_test!(
    qa_nc_pins_connected_by_label,
    "NoConnectPinsConnectedByLabel"
);
qa_data_test!(qa_issue18606, "issue18606/issue18606");

// --- determinism -------------------------------------------------------------

/// Building the graph twice yields identical net maps.
#[test]
fn determinism_complex_hierarchy() {
    let path = PathBuf::from(format!("{DEMOS}/complex_hierarchy/complex_hierarchy.kicad_sch"));
    let a = rust_nets(&path);
    let b = rust_nets(&path);
    assert_eq!(a, b);

    let sch = Schematic::load(&path).expect("loads");
    let g1 = ConnectionGraph::calculate(&sch);
    let g2 = ConnectionGraph::calculate(&sch);
    let m1: Vec<_> = g1.net_map().keys().cloned().collect();
    let m2: Vec<_> = g2.net_map().keys().cloned().collect();
    assert_eq!(m1, m2);
}
