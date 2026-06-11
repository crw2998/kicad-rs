//! Scenario tests for `pns_topology.cpp` — trivial-path assembly across joints
//! and tuning-path pad-exit trimming. Hand-built world-model scenes with
//! `MOCK_RULE_RESOLVER`; there are no topology cases in the upstream qa suite.

mod common;

use std::cell::RefCell;

use common::{make_segment, make_world};
use kicad_math::{OwnedShape, ShapeLineChain, ShapeRect, Vector2I};
use kicad_pns::pns_itemset::SetEntry;
use kicad_pns::{LayerRange, NetHandle, PnsShape, RouterIface, Solid, Topology};

const NET1: u64 = 1;

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

/// A SOLID pad: square shape centred at `pos`, net, anchor at `pos`.
fn make_pad(pos: Vector2I, half: i32, net: u64) -> Solid {
    let mut s = Solid::new();
    s.base.layers = LayerRange::single(0);
    s.base.net = Some(NetHandle(net));
    s.set_pos(pos);
    s.set_shape(PnsShape::Primitive(OwnedShape::Rect(ShapeRect::from_xywh(
        pos.x - half,
        pos.y - half,
        2 * half,
        2 * half,
    ))));
    s
}

#[test]
fn assemble_trivial_path_spans_collinear_joint() {
    // Two collinear segments meeting at a corner joint; assembling from either
    // produces the whole 3-point line. The single LINE assembled by
    // AssembleLine already spans the corner, so the path is one LINE entry.
    let (mut world, _r) = make_world();
    let root = world.root();

    let s0 = world
        .add_segment(root, make_segment(v(0, 0), v(1_000_000, 0), 100000, 0, NET1), false)
        .unwrap();
    world
        .add_segment(root, make_segment(v(1_000_000, 0), v(2_000_000, 0), 100000, 0, NET1), false)
        .unwrap();

    let topo = Topology::new(&world, root);
    let (path, ta, tb) = topo.assemble_trivial_path(s0, false);

    // One assembled LINE running the full length.
    let lines: Vec<&Box<kicad_pns::Line>> = path
        .items()
        .iter()
        .filter_map(|e| match e {
            SetEntry::Line(l) => Some(l),
            _ => None,
        })
        .collect();
    assert_eq!(lines.len(), 1, "trivial path is a single assembled line");
    let l = lines[0];
    assert_eq!(l.cpoint(0), v(0, 0));
    assert_eq!(l.clast_point(), v(2_000_000, 0));

    // Terminal joints at the two ends.
    let ta = ta.expect("terminal A");
    let tb = tb.expect("terminal B");
    let mut ends = [ta.pos(), tb.pos()];
    ends.sort_by_key(|p| p.x);
    assert_eq!(ends, [v(0, 0), v(2_000_000, 0)]);
}

#[test]
fn assemble_trivial_path_follows_branch_through_t_joint() {
    // A horizontal line with a stub branching down at the midpoint. The trivial
    // path picks the *longest* branch at the T (followBranch keeps the longest
    // dangling run), so it should traverse the long horizontal arms, not the
    // short stub.
    let (mut world, _r) = make_world();
    let root = world.root();

    // Horizontal: (0,0)-(1e6,0)-(2e6,0)
    let s0 = world
        .add_segment(root, make_segment(v(0, 0), v(1_000_000, 0), 100000, 0, NET1), false)
        .unwrap();
    world
        .add_segment(root, make_segment(v(1_000_000, 0), v(2_000_000, 0), 100000, 0, NET1), false)
        .unwrap();
    // Short stub down from the midpoint.
    world
        .add_segment(root, make_segment(v(1_000_000, 0), v(1_000_000, 200000), 100000, 0, NET1), false)
        .unwrap();

    let topo = Topology::new(&world, root);
    let (_path, ta, tb) = topo.assemble_trivial_path(s0, false);

    // The two terminals are the far horizontal ends (longest branch wins over
    // the 200000-long stub).
    let mut ends = [ta.unwrap().pos(), tb.unwrap().pos()];
    ends.sort_by_key(|p| p.x);
    assert_eq!(ends, [v(0, 0), v(2_000_000, 0)]);
}

/// Records which pad anchors the tuning-path trimming visited, so we can prove
/// the pad-exit pass ran on the right pads.
#[derive(Default)]
struct RecordingIface {
    pad_trims: RefCell<Vec<Vector2I>>,
}

impl RouterIface for RecordingIface {
    fn optimise_trace_in_pad(&self, slc: &mut ShapeLineChain, pad_anchor: Vector2I, _layer: i32) {
        self.pad_trims.borrow_mut().push(pad_anchor);
        // Emulate a trim: snap the line endpoint nearest the pad to the anchor.
        if slc.point_count() >= 2 {
            let first = slc.cpoint(0);
            let last = slc.clast_point();
            let d_first = (first - pad_anchor).squared_euclidean_norm();
            let d_last = (last - pad_anchor).squared_euclidean_norm();
            if d_first <= d_last {
                slc.set_point(0, pad_anchor);
            } else {
                slc.set_point(-1, pad_anchor);
            }
        }
    }
}

#[test]
fn assemble_tuning_path_trims_at_end_pads() {
    // pad --- track --- pad, all net 1. AssembleTuningPath should walk both ends
    // to the pads and run the pad-exit trimming on the line for each pad.
    let (mut world, _r) = make_world();
    let root = world.root();

    // Pads at the two ends; the track endpoints sit inside them.
    world.add_solid(root, make_pad(v(0, 0), 150000, NET1));
    world.add_solid(root, make_pad(v(2_000_000, 0), 150000, NET1));

    // The track between the pad centres.
    let s0 = world
        .add_segment(root, make_segment(v(0, 0), v(1_000_000, 0), 100000, 0, NET1), false)
        .unwrap();
    world
        .add_segment(root, make_segment(v(1_000_000, 0), v(2_000_000, 0), 100000, 0, NET1), false)
        .unwrap();

    let iface = RecordingIface::default();
    let topo = Topology::new(&world, root);
    let (path, start_pad, end_pad) = topo.assemble_tuning_path(&iface, s0);

    // Both pads were found.
    assert!(start_pad.is_some(), "start pad found");
    assert!(end_pad.is_some(), "end pad found");

    // The pad-exit trimming ran for both pad anchors.
    let trims = iface.pad_trims.borrow();
    assert!(trims.iter().any(|p| *p == v(0, 0)), "trimmed at start pad anchor");
    assert!(trims.iter().any(|p| *p == v(2_000_000, 0)), "trimmed at end pad anchor");

    // The assembled path contains a LINE whose endpoints were snapped to the
    // pad anchors by the trim.
    let has_trimmed_line = path.items().iter().any(|e| match e {
        SetEntry::Line(l) => l.cpoint(0) == v(0, 0) || l.clast_point() == v(2_000_000, 0),
        _ => false,
    });
    assert!(has_trimmed_line, "tuning path line trimmed to pad anchors");
}
