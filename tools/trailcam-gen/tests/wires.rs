//! Wire routing is a first-class connectivity style, and the rule for a tee.
//!
//! The authoring guide used to call `wire()`/`junction()` "cosmetic (NOT
//! needed for connectivity)", which is the opposite of what the stack does:
//! a `SchLine` on `SchLayerId::Wire` and a `SchJunction` are consumed by
//! `kicad-sch-conn`'s port of `CONNECTION_GRAPH` exactly as KiCad consumes
//! them. These tests run the real connection graph over Builder output, so the
//! documentation cannot drift away from the behaviour again.

use kicad_sch::{ElectricalPinType as Et, SchItem, SchLayerId};
use kicad_sch_conn::{netlist_nets, ConnectionGraph, Schematic};
use trailcam_gen::builder::*;

/// Write a schematic to a scratch dir and return its node sets, one per net,
/// as `["C1.1", "R1.2", …]` sorted — the same comparison the netlist oracle
/// tests use.
fn nets_of(b: Builder, name: &str) -> Vec<Vec<String>> {
    let dir = std::env::temp_dir().join(format!("trailcam_gen_wires_{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let path = dir.join(format!("{name}.kicad_sch"));
    std::fs::write(&path, b.finish()).expect("write");

    let sch = Schematic::load(&path).expect("schematic loads");
    let graph = ConnectionGraph::calculate(&sch);
    let mut out: Vec<Vec<String>> = netlist_nets(&graph)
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
        .collect();
    out.sort();
    let _ = std::fs::remove_dir_all(&dir);
    out
}

/// Two 2-pin parts, `A` and `B`, whose pins are 5.08 mm apart horizontally.
fn define_parts(b: &mut Builder) {
    b.define(
        "P2",
        "P2",
        "R",
        &[
            Pin::new("1", "1", -2.54, 0.0, Side::Left, Et::Passive),
            Pin::new("2", "2", 2.54, 0.0, Side::Right, Et::Passive),
        ],
        vec![rect(-1.27, -1.27, 1.27, 1.27)],
    );
}

/// A sheet with **no labels at all** — every net formed by wires — produces
/// the intended netlist.
#[test]
fn a_wire_only_sheet_connects_with_no_labels_anywhere() {
    let mut b = Builder::new("wires");
    define_parts(&mut b);

    // R1.2 ── R2.1, and a stub from R3.1 joining at R2.1 (coincident ends).
    let r1 = b.place("P2", "R1", "1k", "", 50.0, 50.0);
    let r2 = b.place("P2", "R2", "1k", "", 70.0, 50.0);
    let r3 = b.place("P2", "R3", "1k", "", 70.0, 70.0);
    b.wire(r1.pin("2"), r2.pin("1"));
    b.wire(r2.pin("1"), r3.pin("1"));

    let nets = nets_of(b, "wire_only");
    assert!(
        nets.contains(&vec![
            "R1.2".to_string(),
            "R2.1".to_string(),
            "R3.1".to_string()
        ]),
        "wires alone must form the net; got {nets:?}"
    );
}

/// **The tee rule, half one:** a wire END landing in the MIDDLE of another
/// wire does NOT connect *as written*. The trunk has to be split at the tee.
///
/// R7-03 note: this pins the FILE-FORMAT rule, so it has to opt out of the
/// `finish()`-time schematic cleanup — which exists precisely to stop an author
/// shipping this geometry, and which makes the same sheet connect (see
/// `cleanup_splits_an_unsplit_trunk_so_a_mid_segment_end_connects`). Before
/// round 7 there was no cleanup and no `set_cleanup` call here; the assertion
/// itself is unchanged.
#[test]
fn a_wire_end_mid_segment_does_not_connect() {
    let mut b = Builder::new("tee");
    b.set_cleanup(false);
    define_parts(&mut b);

    let r1 = b.place("P2", "R1", "1k", "", 50.0, 40.0);
    let r2 = b.place("P2", "R2", "1k", "", 50.0, 60.0);
    let r3 = b.place("P2", "R3", "1k", "", 70.0, 50.0);

    // One UNSPLIT trunk from R1.2 straight down to R2.2 …
    let top = r1.pin("2");
    let bottom = Vector2I::new(top.x, r2.pin("2").y);
    b.wire(top, bottom);
    b.wire(r2.pin("2"), bottom);
    // … and a branch whose END lands on the trunk's midpoint.
    let mid = Vector2I::new(top.x, (top.y + bottom.y) / 2);
    b.wire(r3.pin("1"), mid);

    let nets = nets_of(b, "tee_unsplit");
    assert!(
        !nets.iter().any(|n| n.contains(&"R3.1".to_string())
            && n.contains(&"R1.2".to_string())),
        "an unsplit tee must NOT connect; got {nets:?}"
    );
}

/// **The tee rule, half two:** split the trunk at the tee and it connects —
/// with or without a junction. The junction dot is a visual marker; three
/// coincident endpoints connect on their own.
#[test]
fn a_split_trunk_connects_with_or_without_a_junction() {
    for with_junction in [false, true] {
        let mut b = Builder::new("tee");
        define_parts(&mut b);

        let r1 = b.place("P2", "R1", "1k", "", 50.0, 40.0);
        let r2 = b.place("P2", "R2", "1k", "", 50.0, 60.0);
        let r3 = b.place("P2", "R3", "1k", "", 70.0, 50.0);

        let top = r1.pin("2");
        let bottom = Vector2I::new(top.x, r2.pin("2").y);
        let mid = Vector2I::new(top.x, (top.y + bottom.y) / 2);
        // The trunk as TWO segments meeting at `mid` …
        b.wire(top, mid);
        b.wire(mid, bottom);
        b.wire(r2.pin("2"), bottom);
        // … so the branch end is one of three coincident endpoints.
        b.wire(r3.pin("1"), mid);
        if with_junction {
            b.junction(mid);
        }

        let name = if with_junction { "tee_split_j" } else { "tee_split" };
        let nets = nets_of(b, name);
        assert!(
            nets.iter().any(|n| n.contains(&"R3.1".to_string())
                && n.contains(&"R1.2".to_string())
                && n.contains(&"R2.2".to_string())),
            "a split tee must connect (junction: {with_junction}); got {nets:?}"
        );
    }
}

/// The fifth geometry, now settled: an **unsplit** trunk with a junction at
/// the point where the branch's end lands mid-segment. This **connects** here,
/// matching KiCad master — `CONNECTION_GRAPH::updateItemConnectivity` gained
/// an explicit junction-at-wire-midpoint block in commit `6b8479c9`
/// (2026-03-02, "Fix pin connectivity when junction is at wire midpoint",
/// upstream issue 23143). Every KiCad 9.0.x predates that fix and reads the
/// same file as two nets, which is why `Builder::tee` splits the trunk as well
/// as adding the dot: see `a_tee_splits_the_trunk_so_the_meaning_is_version_independent`.
#[test]
fn an_unsplit_trunk_with_a_junction_connects_matching_master() {
    let mut b = Builder::new("tee");
    define_parts(&mut b);

    let r1 = b.place("P2", "R1", "1k", "", 50.0, 40.0);
    let r2 = b.place("P2", "R2", "1k", "", 50.0, 60.0);
    let r3 = b.place("P2", "R3", "1k", "", 70.0, 50.0);

    let top = r1.pin("2");
    let bottom = Vector2I::new(top.x, r2.pin("2").y);
    let mid = Vector2I::new(top.x, (top.y + bottom.y) / 2);
    b.wire(top, bottom); // ONE unsplit trunk segment
    b.wire(r2.pin("2"), bottom);
    b.wire(r3.pin("1"), mid); // branch END lands mid-segment
    b.junction(mid);

    let nets = nets_of(b, "tee_unsplit_j");
    assert!(
        nets.iter().any(|n| n.contains(&"R3.1".to_string())
            && n.contains(&"R1.2".to_string())
            && n.contains(&"R2.2".to_string())),
        "a junction at a wire midpoint connects (master behaviour); got {nets:?}"
    );
}

/// `tee()` is the safe composite: it splits every wire passing through the
/// point AND adds the dot, so the geometry nets identically under KiCad 9.0.x
/// (which has no junction-at-midpoint rule) and under master (which does).
#[test]
fn a_tee_splits_the_trunk_so_the_meaning_is_version_independent() {
    let mut b = Builder::new("tee");
    define_parts(&mut b);

    let r1 = b.place("P2", "R1", "1k", "", 50.0, 40.0);
    let r2 = b.place("P2", "R2", "1k", "", 50.0, 60.0);
    let r3 = b.place("P2", "R3", "1k", "", 70.0, 50.0);

    let top = r1.pin("2");
    let bottom = Vector2I::new(top.x, r2.pin("2").y);
    let mid = Vector2I::new(top.x, (top.y + bottom.y) / 2);
    b.wire(top, bottom); // unsplit trunk …
    b.wire(r2.pin("2"), bottom);
    b.wire(r3.pin("1"), mid);
    b.tee(mid); // … which `tee` now splits, plus the dot

    // The trunk is gone as one segment: `top..mid` and `mid..bottom` instead,
    // so `mid` is a coincident endpoint of three wires — no version-dependent
    // midpoint rule is involved any more.
    let wires: Vec<(Vector2I, Vector2I)> = b
        .file
        .items
        .iter()
        .filter_map(|it| match it {
            SchItem::Line(w) if w.common.layer == SchLayerId::Wire => Some((w.start, w.end)),
            _ => None,
        })
        .collect();
    assert!(
        wires.contains(&(top, mid)) && wires.contains(&(mid, bottom)),
        "trunk must be split at the tee; wires = {wires:?}"
    );
    assert!(
        !wires.contains(&(top, bottom)),
        "the unsplit trunk must be gone; wires = {wires:?}"
    );
    let junctions = b
        .file
        .items
        .iter()
        .filter(|it| matches!(it, SchItem::Junction(j) if j.pos == mid))
        .count();
    assert_eq!(junctions, 1, "exactly one junction dot at the tee");

    let nets = nets_of(b, "tee_helper");
    assert!(
        nets.iter().any(|n| n.contains(&"R3.1".to_string())
            && n.contains(&"R1.2".to_string())
            && n.contains(&"R2.2".to_string())),
        "the tee must connect; got {nets:?}"
    );
}

/// `tee()` does not split a wire that merely *ends* at the point (that is
/// already a coincident endpoint), and does not duplicate an existing dot.
#[test]
fn a_tee_on_coincident_endpoints_only_adds_the_dot() {
    let mut b = Builder::new("tee");
    define_parts(&mut b);

    let r1 = b.place("P2", "R1", "1k", "", 50.0, 50.0);
    let r2 = b.place("P2", "R2", "1k", "", 70.0, 50.0);
    let p = r2.pin("1");
    b.wire(r1.pin("2"), p);
    b.tee(p);
    b.tee(p); // idempotent

    let wires = b
        .file
        .items
        .iter()
        .filter(|it| matches!(it, SchItem::Line(w) if w.common.layer == SchLayerId::Wire))
        .count();
    let junctions = b
        .file
        .items
        .iter()
        .filter(|it| matches!(it, SchItem::Junction(j) if j.pos == p))
        .count();
    assert_eq!(wires, 1, "an endpoint is not a midpoint — nothing to split");
    assert_eq!(junctions, 1, "one dot, not two");
}

/// `wires()` is a polyline: one wire per consecutive pair, no zero-length
/// segments, and the whole run is one net.
#[test]
fn wires_emits_a_connected_polyline() {
    let mut b = Builder::new("poly");
    define_parts(&mut b);

    let r1 = b.place("P2", "R1", "1k", "", 50.0, 50.0);
    let r2 = b.place("P2", "R2", "1k", "", 80.0, 70.0);
    let a = r1.pin("2");
    let z = r2.pin("1");
    // L-route with a repeated point in the middle, which must be dropped.
    b.wires(&[a, Vector2I::new(z.x, a.y), Vector2I::new(z.x, a.y), z]);

    let wires: Vec<(Vector2I, Vector2I)> = b
        .file
        .items
        .iter()
        .filter_map(|it| match it {
            SchItem::Line(w) if w.common.layer == SchLayerId::Wire => Some((w.start, w.end)),
            _ => None,
        })
        .collect();
    assert_eq!(wires.len(), 2, "two segments, no zero-length one: {wires:?}");

    let nets = nets_of(b, "polyline");
    assert!(
        nets.contains(&vec!["R1.2".to_string(), "R2.1".to_string()]),
        "the run must be one net; got {nets:?}"
    );
}

// ---------------------------------------------------------------------------
// R7-03 — the finish()-time schematic cleanup
// ---------------------------------------------------------------------------

/// Every wire on the sheet, as (start, end).
fn wires_of(b: &Builder) -> Vec<(Vector2I, Vector2I)> {
    b.file
        .items
        .iter()
        .filter_map(|it| match it {
            SchItem::Line(w) if w.common.layer == SchLayerId::Wire => Some((w.start, w.end)),
            _ => None,
        })
        .collect()
}

fn junctions_of(b: &Builder) -> Vec<Vector2I> {
    b.file
        .items
        .iter()
        .filter_map(|it| match it {
            SchItem::Junction(j) => Some(j.pos),
            _ => None,
        })
        .collect()
}

/// **R7-03, the ordinary-authoring-order hazard.** A branch drawn so its END
/// lands mid-trunk, with no `tee()` at all, is exactly what eeschema's wire tool
/// turns into a dot-plus-split the moment you release the mouse
/// (`JUNCTION_HELPERS::AnalyzePoint` sees 3 exit angles). The cleanup pass does
/// the same, so the written sheet means one net in every KiCad version — with no
/// call from the author.
#[test]
fn cleanup_splits_an_unsplit_trunk_so_a_mid_segment_end_connects() {
    let mut b = Builder::new("cleanup");
    define_parts(&mut b);

    let r1 = b.place("P2", "R1", "1k", "", 50.0, 40.0);
    let r2 = b.place("P2", "R2", "1k", "", 50.0, 60.0);
    let r3 = b.place("P2", "R3", "1k", "", 70.0, 50.0);

    let top = r1.pin("2");
    let bottom = Vector2I::new(top.x, r2.pin("2").y);
    let mid = Vector2I::new(top.x, (top.y + bottom.y) / 2);
    b.wire(top, bottom); // ONE unsplit trunk, no tee anywhere
    b.wire(r2.pin("2"), bottom);
    b.wire(r3.pin("1"), mid);

    // Before finish(): the raw geometry still has the unsplit trunk.
    assert!(wires_of(&b).contains(&(top, bottom)));
    assert!(junctions_of(&b).is_empty());

    let warnings = b.cleanup_now();
    assert!(warnings.is_empty(), "nothing to warn about here: {warnings:?}");
    let wires = wires_of(&b);
    assert!(
        wires.contains(&(top, mid)) && wires.contains(&(mid, bottom)),
        "cleanup must split the trunk at the branch end; got {wires:?}"
    );
    assert!(!wires.contains(&(top, bottom)), "unsplit trunk survived: {wires:?}");
    assert_eq!(junctions_of(&b), vec![mid], "and add the dot eeschema would add");

    let nets = nets_of(b, "cleanup_mid");
    assert!(
        nets.iter().any(|n| n.contains(&"R3.1".to_string())
            && n.contains(&"R1.2".to_string())
            && n.contains(&"R2.2".to_string())),
        "after cleanup the branch is on the trunk's net; got {nets:?}"
    );
}

/// **R7-03, the order-dependence.** `tee(p)` called BEFORE the trunk through
/// `p` exists leaves a dot and an unsplit trunk — silently, and reachable from
/// perfectly ordinary authoring order. Cleanup splits it at write time, so the
/// order stops mattering.
#[test]
fn cleanup_fixes_a_tee_called_before_the_trunk_was_drawn() {
    let mut b = Builder::new("cleanup");
    define_parts(&mut b);

    let r1 = b.place("P2", "R1", "1k", "", 50.0, 40.0);
    let r2 = b.place("P2", "R2", "1k", "", 50.0, 60.0);
    let r3 = b.place("P2", "R3", "1k", "", 70.0, 50.0);

    let top = r1.pin("2");
    let bottom = Vector2I::new(top.x, r2.pin("2").y);
    let mid = Vector2I::new(top.x, (top.y + bottom.y) / 2);

    // The mistake: tee FIRST …
    b.tee(mid);
    // … then the trunk and the branch.
    b.wire(top, bottom);
    b.wire(r2.pin("2"), bottom);
    b.wire(r3.pin("1"), mid);

    // `tee` had nothing to split, so it only left a dot.
    assert_eq!(junctions_of(&b), vec![mid]);
    assert!(wires_of(&b).contains(&(top, bottom)), "the trunk is unsplit");

    b.cleanup_now();
    let wires = wires_of(&b);
    assert!(
        wires.contains(&(top, mid)) && wires.contains(&(mid, bottom)),
        "cleanup must split the trunk under the pre-existing dot; got {wires:?}"
    );
    assert_eq!(junctions_of(&b), vec![mid], "and not duplicate the dot");
}

/// Cleanup must NOT invent a dot at a plain L-corner or at a straight
/// continuation drawn as two abutting segments — two exit angles, not three
/// (`AnalyzePoint` merges collinear wires first, which is the subtle half).
#[test]
fn cleanup_adds_no_dot_at_a_corner_or_a_straight_continuation() {
    let mut b = Builder::new("cleanup");
    define_parts(&mut b);
    let r1 = b.place("P2", "R1", "1k", "", 50.0, 50.0);
    let r2 = b.place("P2", "R2", "1k", "", 80.0, 70.0);
    let a = r1.pin("2");
    let z = r2.pin("1");
    // L-route: corner at (z.x, a.y). Plus the first leg drawn as two abutting
    // collinear halves, so the half-way point is a straight continuation.
    let corner = Vector2I::new(z.x, a.y);
    let half = Vector2I::new((a.x + corner.x) / 2, a.y);
    b.wires(&[a, half, corner, z]);

    b.cleanup_now();
    assert!(
        junctions_of(&b).is_empty(),
        "no dot belongs at a corner or a continuation; got {:?}",
        junctions_of(&b)
    );
    assert_eq!(wires_of(&b).len(), 3, "and nothing gets split: {:?}", wires_of(&b));
}

/// A run drawn as OVERLAPPING collinear wires: the exact duplicate is removed
/// and the partial overlap is warned about. Both were silent before.
#[test]
fn cleanup_removes_duplicate_wires_and_warns_about_partial_overlaps() {
    let mut b = Builder::new("cleanup");
    define_parts(&mut b);
    let r1 = b.place("P2", "R1", "1k", "", 50.0, 50.0);
    let r2 = b.place("P2", "R2", "1k", "", 80.0, 50.0);
    let a = r1.pin("2");
    let z = r2.pin("1");
    b.wire(a, z);
    b.wire(a, z); // exact duplicate
    b.wire(a, Vector2I::new((a.x + z.x) / 2, a.y)); // partial overlap

    let warnings = b.cleanup_now();
    assert_eq!(
        wires_of(&b).len(),
        2,
        "the exact duplicate must go: {:?}",
        wires_of(&b)
    );
    assert!(
        warnings.iter().any(|w| w.contains("duplicate wire")),
        "a duplicate must be warned about: {warnings:?}"
    );
    assert!(
        warnings.iter().any(|w| w.contains("overlapping collinear")),
        "a partial overlap must be warned about: {warnings:?}"
    );
}

/// `set_cleanup(false)` really does leave the geometry alone.
#[test]
fn set_cleanup_false_writes_the_geometry_verbatim() {
    let mut b = Builder::new("cleanup");
    b.set_cleanup(false);
    define_parts(&mut b);
    let r1 = b.place("P2", "R1", "1k", "", 50.0, 40.0);
    let r2 = b.place("P2", "R2", "1k", "", 50.0, 60.0);
    let top = r1.pin("2");
    let bottom = Vector2I::new(top.x, r2.pin("2").y);
    let mid = Vector2I::new(top.x, (top.y + bottom.y) / 2);
    b.wire(top, bottom);
    b.wire(Vector2I::new(top.x + mm(10.0), mid.y), mid);

    let text = b.finish();
    // Two wires written, and the trunk still spans top..bottom.
    assert_eq!(text.matches("(wire").count(), 2, "{text}");
    assert_eq!(text.matches("(junction").count(), 0, "{text}");
}
