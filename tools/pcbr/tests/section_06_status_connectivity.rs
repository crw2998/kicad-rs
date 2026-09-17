//! Repro suite — FRICTION CATALOG §6 STATUS / CONNECTIVITY.
//! See `scratch/route-jlc/PCBR_AGENT_FRICTION.md`. Each test asserts the CORRECT
//! behaviour, so it fails on today's `pcbr` and passes once the bug is fixed.
//! Run: `cargo test -p pcbr --test section_06_status_connectivity -- --ignored`.
//!
//! §6.3 (ratsnest non-determinism across fills) is NOT reproduced as a test: on
//! current `pcbr` the minimum-spanning GND ratsnest is STABLE — ripping all GND
//! copper and re-`fill`ing four times yields the identical 5-edge set/order every
//! time. The catalog symptom ("edges appear/reorder between checks") does not
//! reproduce, and it is a non-determinism observation, not an assertable contract;
//! per the suite RULES (no hard-coded panic for an observational item) it is
//! documented here rather than faked.

mod common;
use common::*;

// §6.1 / §6.2 — NOT real bugs (documented, no test). The catalog reported that
// `status` counts zone-pour-connected GND pads as "unconnected" while `drc`/
// `conflicts` read 0, and inferred status was wrong. Investigating, `status` was
// already CORRECT: its ratsnest counts KiCad cluster connectivity INCLUDING
// filled-zone islands, so a pad the pour genuinely reaches IS counted connected.
// The pads it still reports open after a rip-all-GND + fill are GENUINELY floating
// — KiCad clusters per filled island, and a pad in a clearance void / disjoint
// island the pour cannot carve copper to is not electrically tied (we had to
// hand-stitch exactly these on the real board). The agents' confusion was equating
// `drc 0` with "connected", but pcbr's `drc` is a GEOMETRY check (clearance/width/
// holes) that does NOT verify connectivity — so `drc 0` says nothing about floating
// pads. There is therefore no `status` bug to fix: making `status` count
// outline-covered pads as connected would MASK real floating-GND (an earlier fix
// did exactly that and was reverted — see connect.rs `ratsnest`). The genuine
// adjacent gap — that `drc` has no connectivity/unconnected-items check, so "drc 0"
// can mislead — is surfaced instead by §6.5 (`drc --json` now carries the
// unrouted/unconnected count so a green gate can't hide an incomplete board).

/// §6.4 — `status --json` schema is awkward to parse: `by_net` is a LIST (not a
/// dict keyed by name), and per-net rows carry no `routed`/`total` — only
/// `pads`/`unconnected`. An author expects to index `by_net` by net NAME and read
/// a per-net `routed`/`total`.
///
/// Correct: `by_net` should be a JSON object keyed by net name (so
/// `by_net["GND"]` resolves), and each entry should expose per-net `routed` and
/// `total` (not None). Today `by_net` is an array and those fields are absent.
#[test]
#[ignore = "pcbr bug §6.4: status --json by_net is a list of code-keyed rows w/o per-net routed/total"]
fn status_json_by_net_is_keyed_by_name_with_counts() {
    let b = Board::fixture("routed");
    let v = pcbr_board(&b, "status", &["--json"]).json();
    let by_net = v.get("by_net").expect("status --json must have by_net");

    // (1) by_net should be addressable by net NAME, i.e. a JSON object, so a
    // consumer can do by_net["GND"] without scanning a list + code→name mapping.
    assert!(
        by_net.is_object(),
        "status --json by_net should be an object keyed by net name (for by_net[\"GND\"]); \
         it is a {} — forcing every consumer to scan a list and map code→name. Got: {by_net}",
        if by_net.is_array() { "list" } else { "scalar" }
    );

    // (2) each per-net entry should expose routed + total (the catalog's None fields).
    let gnd = by_net.get("GND").unwrap_or_else(|| {
        panic!("by_net[\"GND\"] should resolve once by_net is name-keyed; got: {by_net}")
    });
    assert!(
        gnd.get("routed").map_or(false, |x| !x.is_null())
            && gnd.get("total").map_or(false, |x| !x.is_null()),
        "each by_net entry should carry per-net routed + total (not None); GND row was: {gnd}"
    );
}

/// §6.5 — "everything green" (`drc 0`, `conflicts 0`, `netcheck OK`) does NOT
/// reflect that the board is INCOMPLETE. On the `partial` fixture (76/101, 25
/// connections still open) all three gates pass and exit 0, so an agent watching
/// the gates cannot tell a finished board from a 25-short one.
///
/// Correct: the green gates should surface incompleteness. The assertable proxy:
/// `drc --json` (a primary "is the board OK" gate) should carry the unrouted /
/// unconnected count so a clean DRC cannot hide an incomplete board.
///
/// TEST MAINTENANCE (G4): this test used to precondition on `drc --json` count == 0
/// ("green"). That setup assumption went stale when the product was FIXED further:
/// `drc` now folds one `unconnected_items` error per missing connection into its
/// count (metrics.rs `drc`), and the default (full) DRC gained silk/padstack/
/// annular/starved-thermal checks that fire on this fixture — so full `drc` on the
/// filled `partial` board reads 93 (25 unconnected_items + 68 others), never 0.
/// The scenario the section cares about is "a COPPER-clean board that is
/// incomplete", so the precondition is now taken on exactly that: `drc --quick`
/// (the clearance/connectivity subset a routing loop gates on) has NO violation
/// other than `unconnected_items`, and `conflicts` is 0. The property assertions
/// are strengthened, not loosened: `unrouted`/`unconnected` must EQUAL the open
/// connection count, `complete` must be false, and the gate itself must not read
/// green (each missing connection is an `unconnected_items` error in `count`).
#[test]
#[ignore = "pcbr bug §6.5: green gates (drc/conflicts/netcheck) don't reflect 25 unrouted connections"]
fn green_gates_reflect_incompleteness() {
    let b = Board::fixture("partial");
    let _ = pcbr_board(&b, "fill", &[]);

    // The board is genuinely incomplete.
    let (routed, connections) = routed(&b);
    assert!(
        routed < connections,
        "precondition: partial fixture should be incomplete; got {routed}/{connections}"
    );
    let unrouted = (connections - routed) as i64;

    // Yet its copper is clean: the quick (clearance/connectivity) DRC finds nothing
    // but the missing connections, and conflicts is 0 — the gates an agent's
    // routing loop watches are "green" on copper.
    let quick = pcbr_board(&b, "drc", &["--quick", "--json", "--limit", "1000"]).json();
    let copper_findings: Vec<&serde_json::Value> = quick["violations"]
        .as_array()
        .expect("drc --json violations")
        .iter()
        .filter(|v| v["type"] != "unconnected_items")
        .collect();
    assert!(
        copper_findings.is_empty(),
        "precondition: quick drc should be copper-clean (only unconnected_items); got {copper_findings:?}"
    );
    assert_eq!(conflicts_count(&b), 0, "precondition: conflicts should be 0 (green)");

    // A copper-clean DRC must not be able to hide an incomplete board: both the
    // quick and the full drc --json expose the exact unrouted count, say the board
    // is not complete, and do not read green.
    for (label, drc) in [("quick", quick.clone()), ("full", pcbr_board(&b, "drc", &["--json"]).json())] {
        let exposes = drc.get("unconnected").or_else(|| drc.get("unrouted")).is_some();
        assert!(
            exposes,
            "{label} drc --json on a board with {unrouted} unrouted connections carries no \
             completeness field — a 'green' gate hides an incomplete board. Got: {drc}"
        );
        assert_eq!(drc["unrouted"].as_i64(), Some(unrouted), "{label} drc unrouted must equal the open connections: {drc}");
        assert_eq!(drc["unconnected"].as_i64(), Some(unrouted), "{label}: {drc}");
        assert_eq!(drc["complete"], serde_json::json!(false), "{label} drc must say incomplete: {drc}");
        assert!(
            drc["count"].as_i64().unwrap_or(0) >= unrouted && drc["errors"].as_i64().unwrap_or(0) >= unrouted,
            "{label} drc must not read green on an incomplete board (each missing connection is an \
             error in count): {drc}"
        );
    }
    let unconnected_items = quick["violations"]
        .as_array()
        .expect("drc --json violations")
        .iter()
        .filter(|v| v["type"] == "unconnected_items" && v["severity"] == "Error")
        .count() as i64;
    assert_eq!(unconnected_items, unrouted, "one unconnected_items error per open connection: {quick}");
}
