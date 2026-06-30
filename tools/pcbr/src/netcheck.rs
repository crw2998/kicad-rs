//! `netcheck` — the correctness guard: does a board's net membership match a
//! netlist's, PAD-FOR-PAD?
//!
//! Why membership and not counts: a board can have the right NUMBER of nets and
//! pads yet wire them differently (a pin on the wrong net, a swapped pad). So we
//! build, for each net NAME, the set of `(ref,pin)` pads on it — on BOTH sides —
//! and diff those sets. We key by NAME, not code, because KiCad renumbers net
//! codes on every save (the netlist's code 7 is meaningless on the board).
//!
//! Board side: every pad with `net_code > 0`, its net NAME resolved through
//! `board.net_info`, contributes `(footprint.ref, pad.number)`.
//! Netlist side: `netlist::membership_by_name`.
//!
//! A net present on only one side surfaces as an all-`only_in_*` mismatch, so
//! missing/extra nets are caught too (not just within-net pin differences).

use std::collections::{BTreeMap, BTreeSet};

use kicad_pcb::board::Board;

use serde_json::json;

use crate::load::load;
use crate::netlist::{load_netlist, membership_by_name, Node};

/// The board's net membership: net NAME → sorted/deduped set of `(ref,pin)`.
/// Pads carrying net 0 (unconnected) are ignored — they are "no net", which the
/// netlist side also omits.
fn board_membership(board: &Board) -> BTreeMap<String, Vec<Node>> {
    let mut map: BTreeMap<String, BTreeSet<Node>> = BTreeMap::new();
    for fp in &board.footprints {
        let refdes = fp.reference().to_string();
        for pad in &fp.pads {
            let code = pad.connected.net_code;
            if code <= 0 {
                continue;
            }
            let Some(name) = board.net_info.net_by_code(code).map(|n| n.net_name.clone())
            else {
                // A pad referencing a net the board doesn't list: a corrupt
                // board. Surface it under a synthetic key so the diff flags it.
                map.entry(format!("<dangling code {code}>"))
                    .or_default()
                    .insert(Node {
                        reference: refdes.clone(),
                        pin: pad.number.clone(),
                    });
                continue;
            };
            // An empty net name on a >0 code shouldn't happen, but key it so it
            // still participates rather than vanishing.
            let key = if name.is_empty() {
                format!("<unnamed code {code}>")
            } else {
                name
            };
            map.entry(key).or_default().insert(Node {
                reference: refdes.clone(),
                pin: pad.number.clone(),
            });
        }
    }
    map.into_iter()
        .map(|(k, set)| (k, set.into_iter().collect()))
        .collect()
}

/// One net's disagreement between board and netlist.
struct Mismatch {
    net: String,
    only_in_board: Vec<Node>,
    only_in_netlist: Vec<Node>,
}

/// Diff the two membership maps, net by net (union of keys). For each net,
/// `only_in_board` = board pads absent from the netlist, and vice versa. Nets
/// that agree exactly contribute nothing.
fn diff(
    board: &BTreeMap<String, Vec<Node>>,
    netlist: &BTreeMap<String, Vec<Node>>,
) -> Vec<Mismatch> {
    let mut keys: BTreeSet<&String> = BTreeSet::new();
    keys.extend(board.keys());
    keys.extend(netlist.keys());

    let empty: Vec<Node> = Vec::new();
    let mut out = Vec::new();
    for key in keys {
        let b: BTreeSet<&Node> = board.get(key).unwrap_or(&empty).iter().collect();
        let n: BTreeSet<&Node> = netlist.get(key).unwrap_or(&empty).iter().collect();
        let only_board: Vec<Node> = b.difference(&n).map(|x| (*x).clone()).collect();
        let only_netlist: Vec<Node> = n.difference(&b).map(|x| (*x).clone()).collect();
        if !only_board.is_empty() || !only_netlist.is_empty() {
            out.push(Mismatch {
                net: key.clone(),
                only_in_board: only_board,
                only_in_netlist: only_netlist,
            });
        }
    }
    out
}

fn refpin(n: &Node) -> String {
    format!("{}.{}", n.reference, n.pin)
}

/// `netcheck --board B --net FILE.net [--json]`. Compares board net membership
/// to the netlist's and reports `{ok, nets, pads, mismatches}`. Exits non-zero
/// when they disagree, so it works as a CI gate.
pub fn netcheck(board_path: &str, net_path: &str, as_json: bool) {
    let board = load(board_path);
    let netlist = load_netlist(net_path);

    let board_mem = board_membership(&board);
    let netlist_mem = membership_by_name(&netlist);
    let mismatches = diff(&board_mem, &netlist_mem);

    let ok = mismatches.is_empty();
    // Report the netlist's nets/pads as the reference totals (what SHOULD be).
    let nets = netlist_mem.len();
    let pads: usize = netlist_mem.values().map(|v| v.len()).sum();

    // §3.3 — annotate the CURRENT (HEAD) tag with this check's outcome.
    let current = crate::state_tag::annotate(
        board_path,
        json!({ "netcheck_ok": ok, "netcheck_mismatches": mismatches.len() }),
    );

    if as_json {
        let mismatch_json: Vec<_> = mismatches
            .iter()
            .map(|m| {
                json!({
                    "net": m.net,
                    "only_in_board": m.only_in_board.iter().map(refpin).collect::<Vec<_>>(),
                    "only_in_netlist": m.only_in_netlist.iter().map(refpin).collect::<Vec<_>>(),
                })
            })
            .collect();
        let mut doc = json!({
            "ok": ok,
            "board": board_path,
            "netlist": net_path,
            "nets": nets,
            "pads": pads,
            "board_nets": board_mem.len(),
            "board_pads": board_mem.values().map(|v| v.len()).sum::<usize>(),
            "mismatches": mismatch_json,
        });
        if let Some(t) = &current {
            doc["tag"] = json!(t);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else if ok {
        println!(
            "netcheck: OK — board matches netlist ({nets} net(s), {pads} pad(s)) pad-for-pad"
        );
    } else {
        println!(
            "netcheck: MISMATCH — {} net(s) differ (netlist has {nets} net(s), {pads} pad(s)):",
            mismatches.len()
        );
        for m in &mismatches {
            println!("  net {}:", m.net);
            if !m.only_in_board.is_empty() {
                let s: Vec<String> = m.only_in_board.iter().map(refpin).collect();
                println!("    only in board:   {}", s.join(", "));
            }
            if !m.only_in_netlist.is_empty() {
                let s: Vec<String> = m.only_in_netlist.iter().map(refpin).collect();
                println!("    only in netlist: {}", s.join(", "));
            }
        }
    }

    if !ok {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netlist::Node;

    fn n(r: &str, p: &str) -> Node {
        Node { reference: r.into(), pin: p.into() }
    }

    #[test]
    fn identical_membership_has_no_mismatch() {
        let mut a = BTreeMap::new();
        a.insert("VOUT".to_string(), vec![n("R1", "2"), n("C1", "1")]);
        let mut b = BTreeMap::new();
        // different order; diff must be order-independent
        b.insert("VOUT".to_string(), vec![n("C1", "1"), n("R1", "2")]);
        assert!(diff(&a, &b).is_empty());
    }

    #[test]
    fn swapped_pin_is_caught_even_with_equal_counts() {
        // Same number of nets and pads, but C1.1 is on the wrong net.
        let mut board = BTreeMap::new();
        board.insert("VOUT".to_string(), vec![n("R1", "2")]);
        board.insert("GND".to_string(), vec![n("C1", "1"), n("C1", "2")]);
        let mut netlist = BTreeMap::new();
        netlist.insert("VOUT".to_string(), vec![n("R1", "2"), n("C1", "1")]);
        netlist.insert("GND".to_string(), vec![n("C1", "2")]);

        let m = diff(&board, &netlist);
        assert_eq!(m.len(), 2);
        let vout = m.iter().find(|x| x.net == "VOUT").unwrap();
        assert_eq!(vout.only_in_netlist, vec![n("C1", "1")]);
        let gnd = m.iter().find(|x| x.net == "GND").unwrap();
        assert_eq!(gnd.only_in_board, vec![n("C1", "1")]);
    }

    #[test]
    fn missing_net_surfaces_as_only_in_netlist() {
        let board: BTreeMap<String, Vec<Node>> = BTreeMap::new();
        let mut netlist = BTreeMap::new();
        netlist.insert("GND".to_string(), vec![n("C1", "2")]);
        let m = diff(&board, &netlist);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].net, "GND");
        assert_eq!(m[0].only_in_netlist, vec![n("C1", "2")]);
        assert!(m[0].only_in_board.is_empty());
    }
}
