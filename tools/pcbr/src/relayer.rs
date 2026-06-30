//! `relayer` — escalate (or, guardedly, reduce) a board's copper layer count.
//!
//! KiCad models layers fully (`layer_ids.rs`, `lset.rs`,
//! `board_design_settings.rs::set_copper_layer_count`): setting the copper layer
//! count flips the enabled-layer mask (enabling In1.Cu/In2.Cu/… on the way up)
//! and leaves every existing copper item untouched, because tracks/zones/pads
//! reference layers by id, never by position. So escalating an existing 2-layer
//! board to 4 is inherently safe — the F.Cu/B.Cu copper keeps its layer ids and
//! two empty inner copper layers appear between them.
//!
//! A *decrease* is the dangerous direction: dropping to fewer layers would
//! orphan any copper that lives on a layer being removed. We REFUSE a decrease
//! when any copper (track, arc, zone, or pad) sits on a to-be-removed layer.
//!
//! ## Manual 2→4 escalation runbook (the spec's escalation valve)
//!
//! When `autoroute` + a residual pass cannot close a board on 2 layers, the
//! orchestrator escalates rather than thrashing:
//!   1. `pcbr relayer --board B --layers 4`   (this command; existing copper
//!      is preserved, two inner layers appear)
//!   2. re-run `pcbr autoroute`/`route --layer In1.Cu` to route the residual
//!      connections on the new inner layers (through vias bridge layers).
//!   3. `pcbr fill` to refill pours, `pcbr drc` to confirm clean.
//!
//! This is a runbook step, not new routing logic — `relayer` only changes the
//! layer count + enabled mask.

use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::lset::Lset;
use kicad_pcb::PcbLayerId;

use serde_json::json;

use crate::load::{die, load};
use crate::route::write_board;
use crate::state_tag;

/// Build and install the board's default physical stackup for `count` copper
/// layers and mark the board as carrying a `(stackup)` section, so a saved
/// board emits a stackup matching its copper layer count. Mirrors KiCad's
/// `BOARD_STACKUP::BuildDefaultStackupList` over the board's enabled layers.
fn rebuild_default_stackup(board: &mut Board, count: i32) {
    use kicad_pcb::board_stackup::BoardStackup;
    let enabled = board.enabled_layers();
    let thickness = board.design_settings.board_thickness;
    let mut stackup = BoardStackup::default();
    stackup.build_default_stackup_list(Some((enabled, count, thickness)), 0);
    board.design_settings.stackup = stackup;
    board.design_settings.has_stackup = true;
}

/// Set the board's copper layer count to `count`, enabling the inner copper
/// layers on the way up, and (re)build the default stackup. Shared by `init`
/// (`--layers N`) and the `relayer` command. Existing copper is untouched — the
/// caller is responsible for refusing an unsafe decrease.
pub(crate) fn apply_layer_count(board: &mut Board, count: i32) {
    board.design_settings.set_copper_layer_count(count);
    rebuild_default_stackup(board, count);
}

/// The set of copper layers enabled at `from` count but NOT at `to` count, i.e.
/// the inner layers that a decrease would remove. F.Cu/B.Cu are always present,
/// so only inner In{n}.Cu layers can appear here.
fn removed_copper_layers(from: i32, to: i32) -> Vec<PcbLayerId> {
    let before = Lset::all_cu_mask(from);
    let after = Lset::all_cu_mask(to);
    (before & !after).cu_stack()
}

/// Which copper layers (by id) carry existing copper on the board: any track or
/// arc's layer, plus every copper layer in any zone's layer set, plus every
/// copper layer any pad is flashed on. (Through vias span F.Cu→B.Cu and are
/// never orphaned by an inner-layer removal, so they are not counted.)
fn occupied_copper_layers(board: &Board) -> std::collections::HashSet<i32> {
    let mut occ = std::collections::HashSet::new();
    for t in &board.tracks {
        match t {
            TrackItem::Track(x) => {
                occ.insert(x.item.layer as i32);
            }
            TrackItem::Arc(x) => {
                occ.insert(x.track.item.layer as i32);
            }
            // Through vias are F.Cu→B.Cu; an inner-layer removal never orphans
            // them, so they impose no constraint here.
            TrackItem::Via(_) => {}
        }
    }
    for z in &board.zones {
        for l in (z.layer_set & Lset::all_cu()).iter() {
            occ.insert(l as i32);
        }
    }
    for fp in &board.footprints {
        for pad in &fp.pads {
            for l in pad.padstack.layer_set.iter() {
                if l.is_copper() {
                    occ.insert(l as i32);
                }
            }
        }
    }
    occ
}

/// `relayer --board B --layers N [--out FILE]` — set the board's copper layer
/// count to N. Escalation (increase) preserves all existing copper. A decrease
/// is refused if any copper lives on a layer that would be removed; report the
/// offending layers and exit non-zero.
pub fn relayer(board_path: &str, layers: i32, out: Option<&str>, as_json: bool) {
    if layers < 2 {
        die("--layers must be at least 2");
    }
    if layers % 2 != 0 {
        die("--layers must be even (KiCad copper stacks are even: 2, 4, 6, …)");
    }

    let mut board = load(board_path);
    let from = board.copper_layer_count();

    if layers < from {
        // A decrease: refuse if any copper is on a to-be-removed layer.
        let removed = removed_copper_layers(from, layers);
        let occ = occupied_copper_layers(&board);
        let blocking: Vec<String> = removed
            .iter()
            .filter(|l| occ.contains(&(**l as i32)))
            .map(|l| Lset::name(*l))
            .collect();
        if !blocking.is_empty() {
            if as_json {
                let doc = json!({
                    "ok": false,
                    "from": from,
                    "to": layers,
                    "blocked_by_copper_on": blocking,
                });
                println!("{}", serde_json::to_string_pretty(&doc).unwrap());
            } else {
                eprintln!(
                    "relayer: REFUSING decrease {from} -> {layers}: existing copper on {}",
                    blocking.join(", ")
                );
            }
            std::process::exit(1);
        }
    }

    apply_layer_count(&mut board, layers);
    let to = board.copper_layer_count();

    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(board_path);
    }
    write_board(&board, dest);
    let minted = in_place.then(|| state_tag::mint(board_path, "relayer", &format!("{from}->{to} layers")));

    if as_json {
        let mut doc = json!({ "ok": true, "from": from, "to": to, "out": dest });
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!("relayer: copper layers {from} -> {to}; wrote {dest}");
        if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes;
    use kicad_pcb::pcb_track::PcbTrack;
    use kicad_math::vector2d::Vector2I;

    fn fixture() -> Board {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/power_route.kicad_pcb");
        let bytes = std::fs::read(path).expect("power_route fixture");
        parse_board_bytes(&bytes, path).expect("parse power_route")
    }

    /// Escalating a 2-layer board to 4 raises the copper layer count, enables the
    /// inner copper layers In1.Cu/In2.Cu, and emits a 4-copper-layer stackup —
    /// while leaving ALL existing copper untouched (the spec's safe escalation).
    /// We assert the layer count rose, the inner layers became enabled, the
    /// stackup now carries 4 Copper items, and the board's track set is byte-for-
    /// byte identical (same count + same per-track layer/geometry) before/after.
    #[test]
    fn escalate_2_to_4_preserves_copper_and_raises_count() {
        use kicad_pcb::board_stackup::BoardStackupItemType;

        let mut board = fixture();
        assert_eq!(board.copper_layer_count(), 2);
        let tracks_before: Vec<String> = board.tracks.iter().map(track_sig).collect();

        apply_layer_count(&mut board, 4);

        assert_eq!(board.copper_layer_count(), 4, "copper count must rise to 4");
        assert!(board.enabled_layers().test(PcbLayerId::In1Cu), "In1.Cu enabled");
        assert!(board.enabled_layers().test(PcbLayerId::In2Cu), "In2.Cu enabled");
        // The cu stack is F.Cu, In1.Cu, In2.Cu, B.Cu (4 copper layers).
        assert_eq!(board.enabled_layers().cu_stack().len(), 4);

        // A 4-copper-layer default stackup was emitted.
        assert!(board.design_settings.has_stackup, "stackup emitted");
        let copper_items = board
            .design_settings
            .stackup
            .list
            .iter()
            .filter(|i| i.item_type == BoardStackupItemType::Copper)
            .count();
        assert_eq!(copper_items, 4, "stackup must have 4 copper items");

        // Existing copper untouched: same tracks, same layers/geometry.
        let tracks_after: Vec<String> = board.tracks.iter().map(track_sig).collect();
        assert_eq!(
            tracks_before, tracks_after,
            "escalation must not disturb any existing copper"
        );
    }

    /// A decrease that would orphan copper is refused: with a track on In1.Cu,
    /// `removed_copper_layers(4, 2)` includes In1.Cu and `occupied_copper_layers`
    /// reports it occupied, so the policy flags it as blocking. (The CLI exits
    /// non-zero on this; here we assert the underlying check directly.)
    #[test]
    fn decrease_refused_when_inner_copper_exists() {
        let mut board = fixture();
        apply_layer_count(&mut board, 4);

        // Lay a track on In1.Cu.
        let mut t = PcbTrack {
            start: Vector2I::new(1_000_000, 1_000_000),
            end: Vector2I::new(2_000_000, 1_000_000),
            ..Default::default()
        };
        t.item.layer = PcbLayerId::In1Cu;
        board.tracks.push(TrackItem::Track(t));

        let removed = removed_copper_layers(4, 2);
        assert!(removed.contains(&PcbLayerId::In1Cu), "4->2 removes In1.Cu");
        let occ = occupied_copper_layers(&board);
        let blocking: Vec<_> = removed.iter().filter(|l| occ.contains(&(**l as i32))).collect();
        assert!(
            !blocking.is_empty(),
            "decrease 4->2 must be blocked by the In1.Cu track"
        );
    }

    /// A decrease is SAFE (not blocked) when the removed inner layers are empty:
    /// escalate to 4, lay copper only on F.Cu, then 4->2 removes In1.Cu/In2.Cu
    /// which carry no copper, so nothing blocks.
    #[test]
    fn decrease_allowed_when_inner_layers_empty() {
        let mut board = fixture();
        apply_layer_count(&mut board, 4);

        // A track on F.Cu only (a kept layer).
        let mut t = PcbTrack {
            start: Vector2I::new(1_000_000, 1_000_000),
            end: Vector2I::new(2_000_000, 1_000_000),
            ..Default::default()
        };
        t.item.layer = PcbLayerId::FCu;
        board.tracks.push(TrackItem::Track(t));

        let removed = removed_copper_layers(4, 2);
        let occ = occupied_copper_layers(&board);
        let blocking: Vec<_> = removed.iter().filter(|l| occ.contains(&(**l as i32))).collect();
        assert!(
            blocking.is_empty(),
            "4->2 must be allowed when inner layers are empty (blocking={blocking:?})"
        );
    }

    /// A through via does NOT block a decrease: it spans F.Cu→B.Cu (kept layers),
    /// so removing inner layers never orphans it. (The fixture pads are F.Cu; we
    /// add a bare through via and confirm it imposes no constraint.)
    #[test]
    fn through_via_does_not_block_decrease() {
        use kicad_pcb::pcb_track::PcbVia;

        let mut board = fixture();
        apply_layer_count(&mut board, 4);

        let mut via = Box::new(PcbVia::default()); // Through, F.Cu→B.Cu
        via.track.start = Vector2I::new(1_000_000, 1_000_000);
        via.track.end = via.track.start;
        board.tracks.push(TrackItem::Via(via));

        let occ = occupied_copper_layers(&board);
        let removed = removed_copper_layers(4, 2);
        let blocking: Vec<_> = removed.iter().filter(|l| occ.contains(&(**l as i32))).collect();
        assert!(blocking.is_empty(), "a through via must not block a decrease");
    }

    /// A compact textual signature of a track (kind + layer + geometry) for the
    /// before/after escalation equality check.
    fn track_sig(t: &TrackItem) -> String {
        match t {
            TrackItem::Track(x) => format!(
                "T l={} {:?}->{:?} w={}",
                x.item.layer as i32, x.start, x.end, x.width
            ),
            TrackItem::Arc(x) => format!(
                "A l={} {:?}->{:?} m={:?} w={}",
                x.track.item.layer as i32, x.track.start, x.track.end, x.mid, x.track.width
            ),
            TrackItem::Via(x) => format!(
                "V {:?} w={} s={:?} e={:?}",
                x.track.start, x.track.width, x.padstack.drill.start, x.padstack.drill.end
            ),
        }
    }
}
