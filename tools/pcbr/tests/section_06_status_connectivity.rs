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

/// §6.1 — THE key one. `status`/`net_unconnected("GND")` counts zone-pour-tied
/// GND pads as UNCONNECTED while `drc`/`conflicts` see a clean board (0).
///
/// Construction: the `routed` fixture ties GND through BOTH a few tracks AND the
/// full-board pour. Rip every GND track, then `fill` — now GND is held together
/// purely by the pour. DRC + conflicts agree the board is clean (the pour is one
/// connected polygon per layer), but the ratsnest only counts tracks/vias, so
/// `status` reports the pads as unconnected.
///
/// Correct: a pour-connected pad is connected — with `drc`/`conflicts` at 0,
/// `net_unconnected("GND")` must also be 0. Today it is 5.
#[test]
#[ignore = "pcbr bug §6.1: status counts zone-pour-connected GND pads as unconnected (drc=0 but GND unconnected=5)"]
fn status_counts_pour_connected_gnd_as_connected() {
    let b = Board::fixture("routed");
    // Strip every GND track/via so GND is held ONLY by the pour, then re-pour.
    let rip = pcbr_board(&b, "rip", &["--net", "GND"]);
    assert!(rip.ok(), "rip GND should succeed; got: {}", rip.out());
    let fill = pcbr_board(&b, "fill", &[]);
    assert!(fill.ok(), "fill should succeed; got: {}", fill.out());

    // DRC and conflicts must see a clean board (the pour ties the pads).
    let conf = conflicts_count(&b);
    assert_eq!(conf, 0, "precondition: conflicts must be 0 after the pour ties GND");
    let drc_errors = pcbr_board(&b, "drc", &["--json"]).json()["count"]
        .as_i64()
        .expect("drc.count");
    assert_eq!(drc_errors, 0, "precondition: drc must be 0 after the pour ties GND");

    let un = net_unconnected(&b, "GND");
    assert_eq!(
        un, 0,
        "GND is tied through the pour (conflicts=0, drc=0), so status must report it \
         connected; instead status/ratsnest counts {un} GND pads as unconnected — \
         the ratsnest ignores zone-pad thermal connections"
    );
}

/// §6.1 (cross-check) — `status` and `drc` must AGREE on whether GND is broken.
/// With GND held only by the pour, `drc --json` reports 0 errors but `status`
/// reports a non-zero GND-unconnected count: the two surfaces disagree.
/// Correct: when DRC sees the net as clean, status must not call its pads open.
#[test]
#[ignore = "pcbr bug §6.1: status and drc disagree — drc clean (0) but status shows GND open"]
fn status_agrees_with_drc_on_pour_only_gnd() {
    let b = Board::fixture("routed");
    let _ = pcbr_board(&b, "rip", &["--net", "GND"]);
    let _ = pcbr_board(&b, "fill", &[]);

    let drc_errors = pcbr_board(&b, "drc", &["--json"]).json()["count"]
        .as_i64()
        .expect("drc.count");
    let gnd_open = net_unconnected(&b, "GND");

    assert_eq!(
        (drc_errors == 0, gnd_open == 0),
        (true, true),
        "with GND tied through the pour, drc and status must agree the net is clean; \
         got drc_errors={drc_errors} but status GND unconnected={gnd_open}"
    );
}

/// §6.2 — the headline routed/connected count must FAITHFULLY reflect electrical
/// reality, including connections completed through the pour. The catalog symptom
/// is the routed count DROPPING (or staying flat) when a net actually connects,
/// because a pour-tie islands a GND pad and the ratsnest decrements.
///
/// Deterministic proxy of the same flaw: tie GND entirely through the pour (rip
/// + fill). The board is electrically complete (drc/conflicts = 0), yet the
/// `status` headline `routed` is BELOW `connections` purely because the pour-tied
/// pads are not counted — the count does not reflect the successful pour-connect.
///
/// Correct: when the board is electrically clean, `routed == connections`.
#[test]
#[ignore = "pcbr bug §6.2: routed headline undercounts pour-completed connections (routed<connections while drc=0)"]
fn routed_count_reflects_pour_completed_connections() {
    let b = Board::fixture("routed");
    let _ = pcbr_board(&b, "rip", &["--net", "GND"]);
    let _ = pcbr_board(&b, "fill", &[]);

    // Precondition: the board is electrically clean.
    assert_eq!(conflicts_count(&b), 0, "precondition: conflicts must be 0");

    let (routed, connections) = routed(&b);
    assert_eq!(
        routed, connections,
        "GND is completed through the pour (conflicts=0), so every connection is made: \
         routed should equal connections ({connections}); instead the headline is \
         {routed}/{connections} because pour-tied pads aren't counted as routed"
    );
}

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
/// unconnected count so a clean DRC cannot hide an incomplete board. Today
/// `drc --json` is only `{count, violations}` — no completeness signal.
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

    // Yet drc + conflicts both report clean — the gates are all "green".
    let drc = pcbr_board(&b, "drc", &["--json"]).json();
    assert_eq!(drc["count"].as_i64(), Some(0), "precondition: drc should be 0 (green)");
    assert_eq!(conflicts_count(&b), 0, "precondition: conflicts should be 0 (green)");

    // A green DRC must not be able to hide an incomplete board: drc --json should
    // expose the unrouted count so the gate reflects completeness.
    let unrouted = (connections - routed) as i64;
    let exposes = drc.get("unconnected").or_else(|| drc.get("unrouted")).is_some();
    assert!(
        exposes,
        "drc --json reports clean ({{count:0}}) on a board with {unrouted} unrouted \
         connections and carries no completeness field — a 'green' gate hides an \
         incomplete board. drc --json should expose the unconnected/unrouted count. Got: {drc}"
    );
}
