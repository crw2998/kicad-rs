//! KIID-based selection resolution (the oracle records the exact selected
//! KIIDs, so `pcbui act --items` drives selection directly). Reference-designator
//! and item-type helpers are provided for standalone use.

use kicad_core::kiid::Kiid;
use kicad_pcb::board::{Board, TrackItem};

use crate::item;

/// Parse KIID strings and keep those present on the board.
pub fn by_kiids(board: &Board, kiids: &[String]) -> Vec<Kiid> {
    kiids
        .iter()
        .map(|s| Kiid::from_string(s))
        .filter(|k| item::item_kind_of_kiid(board, *k).is_some())
        .collect()
}

/// Footprints by reference designator.
pub fn by_footprint_ref(board: &Board, refs: &[String]) -> Vec<Kiid> {
    refs.iter()
        .filter_map(|r| item::footprint_by_ref(board, r).map(|f| f.item.uuid))
        .collect()
}

/// Item kind for the `type` selection spec.
#[derive(Copy, Clone)]
pub enum SelType {
    Track,
    Via,
    Zone,
    Footprint,
}

/// Enumerate items of a type (in container order), optionally skipping locked,
/// then take the first `n` (or the given indices).
pub fn by_type(
    board: &Board,
    ty: SelType,
    n: usize,
    index: Option<&[usize]>,
    unlocked_only: bool,
) -> Vec<Kiid> {
    let all: Vec<Kiid> = match ty {
        SelType::Footprint => board
            .footprints
            .iter()
            .filter(|f| !unlocked_only || !f.is_locked())
            .map(|f| f.item.uuid)
            .collect(),
        SelType::Track => board
            .tracks
            .iter()
            .filter(|t| matches!(t, TrackItem::Track(_) | TrackItem::Arc(_)))
            .filter(|t| !unlocked_only || !track_locked(t))
            .map(item::track_uuid)
            .collect(),
        SelType::Via => board
            .tracks
            .iter()
            .filter(|t| matches!(t, TrackItem::Via(_)))
            .filter(|t| !unlocked_only || !track_locked(t))
            .map(item::track_uuid)
            .collect(),
        SelType::Zone => board
            .zones
            .iter()
            .filter(|z| !unlocked_only || !z.item.is_locked)
            .map(|z| z.item.uuid)
            .collect(),
    };
    match index {
        Some(idx) => idx.iter().filter_map(|&i| all.get(i).copied()).collect(),
        None => all.into_iter().take(n).collect(),
    }
}

fn track_locked(t: &TrackItem) -> bool {
    match t {
        TrackItem::Track(s) => s.item.is_locked,
        TrackItem::Arc(a) => a.track.item.is_locked,
        TrackItem::Via(v) => v.track.item.is_locked,
    }
}
