//! `merge` — fold a cluster's routed tracks back into the base board.
//!
//! The fan-out flow routes each spatial cluster in a parallel subagent on its
//! own copy of the board, then merges the copies' results into one board. The
//! serializer RENUMBERS net codes on every save (a saved board carries no
//! top-level net-code table; the parser re-derives codes from the inline
//! `(net "NAME")` references), so the two boards' codes are unrelated — the only
//! stable key across them is the net NAME. So `merge` is keyed entirely by name:
//! for each net it touches, it maps the add-board's code→name, finds the base's
//! code for that name, REMOVES the base's existing copper on that net (the
//! cluster's routing is authoritative for the nets it routed — this drops any
//! stale/duplicate or shoved copper), and COPIES the add-board's tracks over,
//! remapping each cloned track's net code to the base's code for that name.
//!
//! Like the other mutating commands, an in-place write snapshots the base first
//! (so `undo` can restore); `--out` writes a fresh file.

use std::collections::HashSet;

use kicad_pcb::board::Board;

use serde_json::{json, Value};

use crate::conflicts::count_conflicts;
use crate::load::load;
use crate::netindex::NetIndex;
use crate::route::{set_track_net, track_net, write_board};
use crate::state_tag;

/// The set of net NAMES the add-board actually routed: every name carried by at
/// least one track on `add` (mapped code→name via add's own `net_info`). Net 0
/// (unconnected / empty name) is never a merge target. Uses the shared
/// `NetIndex` code→name map. [review A4]
fn routed_net_names(add: &Board) -> HashSet<String> {
    let c2n = NetIndex::build(add);
    let c2n = c2n.code_to_name_map();
    let mut names = HashSet::new();
    for t in &add.tracks {
        if let Some(name) = c2n.get(&track_net(t)) {
            if !name.is_empty() {
                names.insert(name.clone());
            }
        }
    }
    names
}

/// Outcome of a merge, JSON-serialized for the orchestrator.
struct MergeResult {
    /// Tracks copied from `add` into `base`.
    applied: usize,
    /// Base tracks removed (replaced) on the merged nets.
    removed: usize,
    /// Add tracks skipped because their net name is absent from `base`.
    skipped: usize,
    /// The net NAMES merged (present on both boards, in sorted order).
    nets: Vec<String>,
    /// Inter-net copper conflicts on the merged board (the gate the
    /// orchestrator reads; same counter `conflicts` reports).
    new_conflicts: usize,
}

/// Fold `add`'s tracks on `names` into `base`, keyed by net NAME. Returns the
/// applied/removed/skipped tallies and the nets actually merged. No I/O — the
/// caller owns load/snapshot/write.
fn merge_nets(base: &mut Board, add: &Board, names: &[String]) -> (usize, usize, usize, Vec<String>) {
    let add_index = NetIndex::build(add);
    let add_c2n = add_index.code_to_name_map();
    let mut applied = 0;
    let mut removed = 0;
    let mut skipped = 0;
    let mut merged: Vec<String> = Vec::new();

    for name in names {
        // Base's code for this name — the code every copied track is remapped to.
        let Some(base_code) = base.net_info.net_by_name(name).map(|n| n.net_code) else {
            // Net not on the base: we cannot place its copper (no code to carry
            // it). Skip all of add's tracks on this name and count them.
            skipped += add
                .tracks
                .iter()
                .filter(|t| add_c2n.get(&track_net(t)).map(|n| n == name).unwrap_or(false))
                .count();
            continue;
        };

        // Authoritative-replace: drop the base's existing copper on this net
        // before laying the cluster's (handles stale/duplicate/shoved copper).
        let before = base.tracks.len();
        base.tracks.retain(|t| track_net(t) != base_code);
        // Per-iteration removals — `removed` is the cumulative total and must NOT
        // gate this net's `merged` membership (else a later no-op net is falsely
        // reported merged once any earlier net had removals). [review C5]
        let removed_this = before - base.tracks.len();
        removed += removed_this;

        // Copy add's tracks on this name, remapping the clone's net code to the
        // base's code for the name.
        let mut copied_any = false;
        for t in &add.tracks {
            if add_c2n.get(&track_net(t)).map(|n| n != name).unwrap_or(true) {
                continue;
            }
            let mut clone = t.clone();
            set_track_net(&mut clone, base_code);
            base.tracks.push(clone);
            applied += 1;
            copied_any = true;
        }
        if copied_any || removed_this > 0 {
            merged.push(name.clone());
        }
    }

    merged.sort();
    merged.dedup();
    (applied, removed, skipped, merged)
}

/// `merge` — combine a cluster's routed copy (`add`) into `base`, keyed by net
/// NAME. `nets` restricts the merge to a comma-separated set of net names; the
/// default is every net the cluster routed (one with ≥1 track on `add`).
pub fn merge(base_path: &str, add_path: &str, nets: Option<&str>, out: Option<&str>, as_json: bool) {
    let mut base = load(base_path);
    let add = load(add_path);

    // The net NAMES to merge: explicit `--nets`, else every net `add` routed.
    let names: Vec<String> = match nets {
        Some(s) => s.split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect(),
        None => {
            let mut v: Vec<String> = routed_net_names(&add).into_iter().collect();
            v.sort();
            v
        }
    };

    let (applied, removed, skipped, merged) = merge_nets(&mut base, &add, &names);
    // Thread the base board's net classes so the conflict count honors per-class
    // clearance/shorting (the same project the `drc`/`conflicts` commands use).
    let project = crate::netclass::load_sibling_project(base_path);
    let new_conflicts = count_conflicts(&base, project.as_ref());

    // Persist: `--out` writes a fresh file; in-place seeds a baseline + mints a tag.
    let dest = out.unwrap_or(base_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(base_path);
    }
    write_board(&base, dest);
    let minted = in_place.then(|| state_tag::mint(base_path, "merge", &format!("{} track(s)", applied)));

    let result = MergeResult {
        applied,
        removed,
        skipped,
        nets: merged,
        new_conflicts,
    };
    report(&result, as_json, minted.as_ref());
}

fn report(r: &MergeResult, as_json: bool, minted: Option<&state_tag::Minted>) {
    if as_json {
        let mut doc: Value = json!({
            "applied": r.applied,
            "removed": r.removed,
            "skipped": r.skipped,
            "nets": r.nets,
            "new_conflicts": r.new_conflicts,
        });
        if let Some(m) = minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "merge: applied {} track(s), removed {}, skipped {}, nets=[{}], {} new conflict(s)",
            r.applied,
            r.removed,
            r.skipped,
            r.nets.join(","),
            r.new_conflicts,
        );
        if let Some(m) = minted {
            println!("{}", state_tag::line(m));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_pcb::board::TrackItem;
    use kicad_pcb::pcb_track::PcbTrack;

    /// A bare F.Cu segment carrying `net` (only the net code matters for the
    /// remap/resolution tests).
    fn seg(net: i32) -> TrackItem {
        let mut tr = PcbTrack::default();
        tr.connected.net_code = net;
        TrackItem::Track(tr)
    }

    /// `set_track_net` (the remap helper) writes the net code on every track
    /// variant — the load-bearing step that re-keys a cloned add-track onto the
    /// base's code for its name.
    #[test]
    fn set_track_net_remaps_code() {
        let mut t = seg(7);
        assert_eq!(track_net(&t), 7);
        set_track_net(&mut t, 42);
        assert_eq!(track_net(&t), 42, "segment net code must be rewritten");
    }

    /// The name→code resolution merge relies on: a routed board's `net_info`
    /// maps a NAME to the (renumber-stable-only-by-name) code, and a track on
    /// that code maps back to the NAME. Built on a synthetic board so it needs
    /// no routing.
    #[test]
    fn name_code_resolution() {
        let mut base = Board::default();
        let gnd = base.net_info.append_net(kicad_pcb::netinfo::NetinfoItem::new("GND", -1));
        let vin = base.net_info.append_net(kicad_pcb::netinfo::NetinfoItem::new("VIN", -1));
        assert_ne!(gnd, vin);
        // name → code
        assert_eq!(base.net_info.net_by_name("GND").unwrap().net_code, gnd);
        // code → name (the inverse map merge uses to learn an add-track's name)
        let index = NetIndex::build(&base);
        let c2n = index.code_to_name_map();
        assert_eq!(c2n.get(&gnd).map(String::as_str), Some("GND"));
        assert_eq!(c2n.get(&vin).map(String::as_str), Some("VIN"));
    }

    /// End-to-end of the in-memory merge core, with the add's GND on a
    /// DIFFERENT net code from the base's (the renumber hazard). Merging "GND"
    /// must REMOVE the base's old GND track, COPY the add's two GND tracks
    /// remapped to the BASE's GND code, and SKIP the add track whose net is
    /// absent from base. Proves replace-by-name + remap + skip together.
    #[test]
    fn merge_core_replaces_and_remaps() {
        use kicad_pcb::netinfo::NetinfoItem;

        // base: a filler net first so base's GND gets code 2; one stale GND track.
        let mut base = Board::default();
        base.net_info.append_net(NetinfoItem::new("FILLER", -1)); // code 1
        let base_gnd = base.net_info.append_net(NetinfoItem::new("GND", -1)); // code 2
        base.tracks.push(seg(base_gnd)); // stale GND copper to be replaced

        // add: GND is the FIRST net so it gets code 1 (≠ base's 2 — the hazard),
        // plus a net not present in base.
        let mut add = Board::default();
        let add_gnd = add.net_info.append_net(NetinfoItem::new("GND", -1)); // code 1
        let add_other = add.net_info.append_net(NetinfoItem::new("MISSING", -1)); // code 2
        assert_ne!(add_gnd, base_gnd, "the two boards' GND codes must differ (the hazard)");
        // Two GND tracks to copy + one on the missing net to skip.
        add.tracks.push(seg(add_gnd));
        add.tracks.push(seg(add_gnd));
        add.tracks.push(seg(add_other));

        let names = vec!["GND".to_string(), "MISSING".to_string()];
        let (applied, removed, skipped, merged) = merge_nets(&mut base, &add, &names);

        assert_eq!(removed, 1, "the base's stale GND track must be removed");
        assert_eq!(applied, 2, "both add GND tracks must be copied");
        assert_eq!(skipped, 1, "the add track on a net absent from base is skipped");
        assert!(merged.contains(&"GND".to_string()), "GND merged");
        assert!(!merged.contains(&"MISSING".to_string()), "MISSING not merged (skipped)");

        // Every track on base is now GND at the BASE code (the remap took).
        for t in &base.tracks {
            assert_eq!(track_net(t), base_gnd, "all merged copper carries base's GND code");
        }
        assert_eq!(base.tracks.len(), 2, "1 removed + 2 added = 2 tracks");
    }
}
