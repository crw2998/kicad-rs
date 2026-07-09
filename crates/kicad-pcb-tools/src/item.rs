//! Board-item identity + the [`ItemHandle`] carried by [`crate::commit`].
//!
//! `kicad-pcb` is a data model with **no** by-uuid lookup and no item handles;
//! the board stores parallel `Vec`s of concrete item structs. This module
//! supplies the KIID-keyed enumeration/lookup the tool layer needs, plus the
//! [`BoardItemValue`] snapshot type that a [`crate::commit::BoardCommit`] uses
//! as its pre-image (matching `EDA_ITEM::Clone()` semantics).

use kicad_core::kiid::Kiid;
use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::footprint::Footprint;
use kicad_pcb::zone::Zone;

/// Which top-level board container an item lives in.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Hash)]
pub enum ItemKind {
    Footprint,
    Track,
    Zone,
    Drawing,
}

/// A full-value snapshot of one board item (`EDA_ITEM::Clone()`), used as the
/// commit pre-image and for undo/redo. Carries the concrete container element
/// verbatim so `push`/`revert` can splice it back in.
#[derive(Clone)]
pub enum BoardItemValue {
    Footprint(Footprint),
    Track(TrackItem),
    Zone(Zone),
    Drawing(BoardDrawingItem),
}

impl BoardItemValue {
    pub fn kind(&self) -> ItemKind {
        match self {
            BoardItemValue::Footprint(_) => ItemKind::Footprint,
            BoardItemValue::Track(_) => ItemKind::Track,
            BoardItemValue::Zone(_) => ItemKind::Zone,
            BoardItemValue::Drawing(_) => ItemKind::Drawing,
        }
    }

    pub fn uuid(&self) -> Kiid {
        match self {
            BoardItemValue::Footprint(f) => f.item.uuid,
            BoardItemValue::Track(t) => track_uuid(t),
            BoardItemValue::Zone(z) => z.item.uuid,
            BoardItemValue::Drawing(d) => drawing_uuid(d),
        }
    }
}

/// A commit handle: item identity (uuid + kind) plus its value snapshot. The
/// `PartialEq` (used by `COMMIT` dedup + `undo_level_item` remap) is identity
/// only — the value payload is ignored, matching the C++ `EDA_ITEM*` pointer
/// identity.
#[derive(Clone)]
pub struct ItemHandle {
    pub uuid: Kiid,
    pub kind: ItemKind,
    pub value: BoardItemValue,
}

impl ItemHandle {
    pub fn new(value: BoardItemValue) -> Self {
        ItemHandle { uuid: value.uuid(), kind: value.kind(), value }
    }
}

impl PartialEq for ItemHandle {
    fn eq(&self, other: &Self) -> bool {
        self.uuid == other.uuid && self.kind == other.kind
    }
}

/// The uuid of a `TrackItem` (segment / arc / via).
pub fn track_uuid(t: &TrackItem) -> Kiid {
    match t {
        TrackItem::Track(s) => s.item.uuid,
        TrackItem::Arc(a) => a.track.item.uuid,
        TrackItem::Via(v) => v.track.item.uuid,
    }
}

/// The uuid of a board drawing item.
pub fn drawing_uuid(d: &BoardDrawingItem) -> Kiid {
    match d {
        BoardDrawingItem::Shape(s) => s.item.uuid,
        BoardDrawingItem::Text(t) => t.item.uuid,
        BoardDrawingItem::Textbox(tb) => tb.shape.item.uuid,
        BoardDrawingItem::Table(t) => t.item.uuid,
        BoardDrawingItem::DimAligned(d) => d.dim.text.item.uuid,
        BoardDrawingItem::DimOrthogonal(d) => d.aligned.dim.text.item.uuid,
        BoardDrawingItem::DimRadial(d) => d.dim.text.item.uuid,
        BoardDrawingItem::DimLeader(d) => d.dim.text.item.uuid,
        BoardDrawingItem::DimCenter(d) => d.dim.text.item.uuid,
        BoardDrawingItem::Target(t) => t.item.uuid,
        BoardDrawingItem::ReferenceImage(r) => r.item.uuid,
        BoardDrawingItem::Barcode(b) => b.item.uuid,
        BoardDrawingItem::Point(p) => p.item.uuid,
    }
}

/// Locate an item by uuid and return a full-value snapshot (`Clone()`).
pub fn snapshot(board: &Board, uuid: Kiid) -> Option<BoardItemValue> {
    if let Some(f) = board.footprints.iter().find(|f| f.item.uuid == uuid) {
        return Some(BoardItemValue::Footprint(f.clone()));
    }
    if let Some(t) = board.tracks.iter().find(|t| track_uuid(t) == uuid) {
        return Some(BoardItemValue::Track(t.clone()));
    }
    if let Some(z) = board.zones.iter().find(|z| z.item.uuid == uuid) {
        return Some(BoardItemValue::Zone(z.clone()));
    }
    if let Some(d) = board.drawings.iter().find(|d| drawing_uuid(d) == uuid) {
        return Some(BoardItemValue::Drawing(d.clone()));
    }
    None
}

/// The [`ItemKind`] of an item present on the board, if any.
pub fn item_kind_of_kiid(board: &Board, uuid: Kiid) -> Option<ItemKind> {
    snapshot(board, uuid).map(|v| v.kind())
}

/// Replace the item with matching uuid+kind by `value` (an in-place `Modify`
/// commit or undo/redo restore). Returns `true` if an item was replaced.
pub fn replace(board: &mut Board, value: &BoardItemValue) -> bool {
    let uuid = value.uuid();
    match value {
        BoardItemValue::Footprint(nv) => {
            if let Some(slot) = board.footprints.iter_mut().find(|f| f.item.uuid == uuid) {
                *slot = nv.clone();
                return true;
            }
        }
        BoardItemValue::Track(nv) => {
            if let Some(slot) = board.tracks.iter_mut().find(|t| track_uuid(t) == uuid) {
                *slot = nv.clone();
                return true;
            }
        }
        BoardItemValue::Zone(nv) => {
            if let Some(slot) = board.zones.iter_mut().find(|z| z.item.uuid == uuid) {
                *slot = nv.clone();
                return true;
            }
        }
        BoardItemValue::Drawing(nv) => {
            if let Some(slot) = board.drawings.iter_mut().find(|d| drawing_uuid(d) == uuid) {
                *slot = nv.clone();
                return true;
            }
        }
    }
    false
}

/// Insert an item at `index` (or append if out of range). Used by
/// `push` (Add) and undo-of-remove.
pub fn insert(board: &mut Board, value: BoardItemValue, index: Option<usize>) {
    match value {
        BoardItemValue::Footprint(f) => insert_at(&mut board.footprints, f, index),
        BoardItemValue::Track(t) => insert_at(&mut board.tracks, t, index),
        BoardItemValue::Zone(z) => insert_at(&mut board.zones, z, index),
        BoardItemValue::Drawing(d) => insert_at(&mut board.drawings, d, index),
    }
}

fn insert_at<T>(v: &mut Vec<T>, item: T, index: Option<usize>) {
    match index {
        Some(i) if i <= v.len() => v.insert(i, item),
        _ => v.push(item),
    }
}

/// Remove the item with matching uuid+kind, returning `(removed_value, index)`.
pub fn remove(board: &mut Board, uuid: Kiid, kind: ItemKind) -> Option<(BoardItemValue, usize)> {
    match kind {
        ItemKind::Footprint => {
            if let Some(i) = board.footprints.iter().position(|f| f.item.uuid == uuid) {
                return Some((BoardItemValue::Footprint(board.footprints.remove(i)), i));
            }
        }
        ItemKind::Track => {
            if let Some(i) = board.tracks.iter().position(|t| track_uuid(t) == uuid) {
                return Some((BoardItemValue::Track(board.tracks.remove(i)), i));
            }
        }
        ItemKind::Zone => {
            if let Some(i) = board.zones.iter().position(|z| z.item.uuid == uuid) {
                return Some((BoardItemValue::Zone(board.zones.remove(i)), i));
            }
        }
        ItemKind::Drawing => {
            if let Some(i) = board.drawings.iter().position(|d| drawing_uuid(d) == uuid) {
                return Some((BoardItemValue::Drawing(board.drawings.remove(i)), i));
            }
        }
    }
    None
}

/// Iterate footprints, returning the one whose reference designator matches.
pub fn footprint_by_ref<'a>(board: &'a Board, refdes: &str) -> Option<&'a Footprint> {
    board.footprints.iter().find(|f| f.reference() == refdes)
}
