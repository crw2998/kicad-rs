//! **Does the R7-03 cleanup pass change the netlist of the shipped designs?**
//!
//! The cleanup pass adds junctions and splits wires, and splitting a trunk where
//! a branch END lands mid-segment genuinely DOES change connectivity — towards
//! what eeschema means by that geometry (`JUNCTION_HELPERS::AnalyzePoint` reads
//! it as 3 exit angles, so the wire tool adds the dot and splits). That is the
//! point of the pass, but it makes "netlist unchanged on a design that was
//! already drawn correctly" the property worth pinning: an author who had no
//! mid-trunk ends must see no netlist movement at all.
//!
//! This builds the real trail-camera design twice, once with the cleanup and
//! once without, and compares the two netlists node-set by node-set.

use std::collections::BTreeSet;
use std::path::Path;

use kicad_sch_conn::{netlist_nets, ConnectionGraph, Schematic};
use trailcam_gen::builder::Builder;
use trailcam_gen::{camera, common, esp32, power, sdcard};

fn trailcam(cleanup: bool) -> Builder {
    let mut b = Builder::new("netdiff");
    b.set_cleanup(cleanup);
    common::define_common(&mut b);
    power::build(&mut b);
    esp32::build(&mut b);
    camera::build(&mut b);
    sdcard::build(&mut b);
    b
}

fn nets(b: Builder, name: &str) -> BTreeSet<Vec<String>> {
    let dir = std::env::temp_dir().join(format!("trailcam_gen_netdiff_{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let path = dir.join("d.kicad_sch");
    std::fs::write(&path, b.finish()).expect("write");
    let out = load(&path);
    let _ = std::fs::remove_dir_all(&dir);
    out
}

fn load(path: &Path) -> BTreeSet<Vec<String>> {
    let sch = Schematic::load(path).expect("loads");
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
            nodes
        })
        .collect()
}

/// The shipped trail-camera design nets **identically** with and without the
/// cleanup pass — so turning it on by default moved nothing on a design that was
/// already drawn correctly. (It did remove one exact-duplicate wire; a duplicate
/// is electrically a no-op, which is exactly why it was invisible.)
#[test]
fn the_trailcam_design_nets_identically_with_and_without_cleanup() {
    let with = nets(trailcam(true), "with");
    let without = nets(trailcam(false), "without");
    assert!(!with.is_empty(), "the design has nets at all");

    let only_with: Vec<_> = with.difference(&without).collect();
    let only_without: Vec<_> = without.difference(&with).collect();
    assert!(
        only_with.is_empty() && only_without.is_empty(),
        "cleanup changed the netlist of a correctly-drawn design.\n\
         only with cleanup: {only_with:#?}\nonly without: {only_without:#?}"
    );
}
