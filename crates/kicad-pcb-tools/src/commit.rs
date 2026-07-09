//! `BOARD_COMMIT` (`pcbnew/board_commit.cpp`) as a [`kicad_tool::CommitHost`].
//!
//! Staging (`Add`/`Remove`/`Modify` with pre-image clones + dedup) lives in the
//! generic `kicad_tool::Commit<BoardCommit>`; this type supplies the item hooks
//! and the `Push`/`Revert` side-effect trains. A `Modify` is applied in place by
//! the calling op *before* `Push` (matching KiCad, where the tool mutates the
//! live item after `commit.Modify`), so `push_changes` only needs to snapshot
//! the post-image; `Add`/`Remove` are applied here at push time.

use std::cell::RefCell;
use std::rc::Rc;

use kicad_tool::commit::{ChangeType, CommitLine, CommitHost};

use crate::item::{self, ItemHandle};
use crate::undo::{EditorState, Pick, PickStatus, UndoStep};

/// `BOARD_COMMIT` push flags (`board_commit.h`, the subset our tools use).
#[derive(Copy, Clone, Debug, Default)]
pub struct PushFlags {
    /// `SKIP_UNDO` — do not record an undo level.
    pub skip_undo: bool,
    /// `APPEND_UNDO` — merge into the previous undo level.
    pub append_undo: bool,
    /// `SKIP_CONNECTIVITY` — do not rebuild connectivity.
    pub skip_connectivity: bool,
    /// `ZONE_FILL_OP` — this push is a zone fill/unfill (no auto-refill here).
    pub zone_fill_op: bool,
}

impl PushFlags {
    pub const NONE: PushFlags = PushFlags {
        skip_undo: false,
        append_undo: false,
        skip_connectivity: false,
        zone_fill_op: false,
    };
}

/// `BOARD_COMMIT` bound to a shared [`EditorState`].
pub struct BoardCommit {
    state: Rc<RefCell<EditorState>>,
    flags: PushFlags,
}

impl BoardCommit {
    pub fn new(state: Rc<RefCell<EditorState>>) -> Self {
        BoardCommit { state, flags: PushFlags::NONE }
    }

    pub fn with_flags(state: Rc<RefCell<EditorState>>, flags: PushFlags) -> Self {
        BoardCommit { state, flags }
    }

    pub fn set_flags(&mut self, flags: PushFlags) {
        self.flags = flags;
    }
}

impl CommitHost for BoardCommit {
    type Item = ItemHandle;

    /// `undoLevelItem` — our ops always stage the undo-level item directly
    /// (whole footprints, not child pads), so this is identity. (A pad→parent
    /// remap would live here if a pad were ever staged standalone.)
    fn undo_level_item(&self, item: &ItemHandle) -> ItemHandle {
        item.clone()
    }

    /// `makeImage` — the handle already carries a pre-mutation `Clone()`
    /// snapshot; cloning it is the pre-image.
    fn make_image(&self, item: &ItemHandle) -> ItemHandle {
        item.clone()
    }

    fn push_changes(&mut self, entries: &[CommitLine<ItemHandle>], message: &str, _flags: i32) {
        let mut st = self.state.borrow_mut();
        let mut picks: Vec<Pick> = Vec::with_capacity(entries.len());

        for e in entries {
            let ct = e.change_type;
            if ct.contains(ChangeType::ADD) {
                item::insert(&mut st.board, e.item.value.clone(), None);
                picks.push(Pick {
                    status: PickStatus::NewItem,
                    kind: e.item.kind,
                    uuid: e.item.uuid,
                    before: None,
                    after: Some(e.item.value.clone()),
                    index: None,
                });
            } else if ct.contains(ChangeType::REMOVE) {
                if let Some((val, idx)) = item::remove(&mut st.board, e.item.uuid, e.item.kind) {
                    picks.push(Pick {
                        status: PickStatus::Deleted,
                        kind: e.item.kind,
                        uuid: e.item.uuid,
                        before: Some(val),
                        after: None,
                        index: Some(idx),
                    });
                }
            } else {
                // MODIFY: the op already mutated the live item in place. The
                // pre-image is the staged copy; the post-image is the current
                // board state.
                let before = e.copy.clone().map(|h| h.value).or_else(|| Some(e.item.value.clone()));
                let after = item::snapshot(&st.board, e.item.uuid);
                picks.push(Pick {
                    status: PickStatus::Changed,
                    kind: e.item.kind,
                    uuid: e.item.uuid,
                    before,
                    after,
                    index: None,
                });
            }
        }

        // Teardrop maintenance (board_commit.cpp:254-292 → RemoveTeardrops):
        // stale teardrop-area zones — those galvanically attached to a pad/via/
        // track staged in this commit — are removed within the same commit.
        // (UpdateTeardrops re-creation is not ported: on the pristine config the
        // oracle removes without re-adding; documented in COVERAGE.md.)
        remove_stale_teardrops(&mut st, entries, &mut picks);

        if !self.flags.skip_undo && !picks.is_empty() {
            st.record(UndoStep { message: message.to_string(), picks }, self.flags.append_undo);
        }

        // Push side-effect train: rebuild connectivity where pcbnew does
        // (serialization-invisible). Zone auto-refill is intentionally NOT run
        // for edit ops — real pcbnew does not refill on rotate/flip/move/delete
        // (verified against the oracle), and zone fill/unfill ops manage fills
        // explicitly.
        let skip_conn = self.flags.skip_connectivity;
        drop(st);
        if !skip_conn {
            self.state.borrow().rebuild_connectivity();
        }
    }

    fn revert_changes(&mut self, entries: &[CommitLine<ItemHandle>]) {
        let mut st = self.state.borrow_mut();
        for e in entries {
            let ct = e.change_type;
            if ct.contains(ChangeType::ADD) {
                item::remove(&mut st.board, e.item.uuid, e.item.kind);
            } else if let Some(copy) = &e.copy {
                // MODIFY / REMOVE: restore the pre-image.
                if !item::replace(&mut st.board, &copy.value) {
                    item::insert(&mut st.board, copy.value.clone(), None);
                }
            }
        }
    }
}

/// `TEARDROP_MANAGER::RemoveTeardrops` (teardrop.cpp:186-227), reduced: a
/// teardrop-area zone is stale when a pad/via/track staged in this commit is
/// galvanically attached to it. Galvanic connectivity is proxied by net
/// equality + bbox overlap against the *pre-image* geometry (the C++ tests
/// against the pre-rebuild CONNECTIVITY_DATA, i.e. the old positions).
fn remove_stale_teardrops(
    st: &mut EditorState,
    entries: &[CommitLine<ItemHandle>],
    picks: &mut Vec<Pick>,
) {
    use kicad_math::box2::Box2I;
    use kicad_math::vector2d::Vector2I;
    use kicad_pcb::board::TrackItem;

    fn point_box(p: Vector2I) -> Box2I {
        Box2I::from_pos_size(p, Vector2I::new(0, 0))
    }

    // Collect (net, bbox) probes from the staged items' pre-images.
    let mut probes: Vec<(i32, Box2I)> = Vec::new();

    for e in entries {
        let pre = e.copy.as_ref().map(|h| &h.value).unwrap_or(&e.item.value);
        match pre {
            crate::item::BoardItemValue::Footprint(f) => {
                for pad in &f.pads {
                    // Pad copper extent (orientation-agnostic outer bound).
                    let size = pad.padstack.size(kicad_pcb::padstack::ALL_LAYERS);
                    let half = size.x.max(size.y) / 2;
                    let mut b = point_box(pad.pos);
                    b.inflate(half);
                    probes.push((pad.connected.net_code, b));
                }
            }
            crate::item::BoardItemValue::Track(t) => match t {
                TrackItem::Track(s) => {
                    let mut b = point_box(s.start);
                    b.merge_point(s.end);
                    probes.push((s.connected.net_code, b));
                }
                TrackItem::Arc(a) => {
                    let mut b = point_box(a.track.start);
                    b.merge_point(a.track.end);
                    probes.push((a.track.connected.net_code, b));
                }
                TrackItem::Via(v) => {
                    probes.push((v.track.connected.net_code, point_box(v.track.start)));
                }
            },
            _ => {}
        }
    }

    if probes.is_empty() {
        return;
    }

    let stale: Vec<kicad_core::kiid::Kiid> = st
        .board
        .zones
        .iter()
        .filter(|z| z.is_teardrop_area())
        .filter(|z| {
            let mut zb = z.poly.bbox(0);
            zb.inflate(1000); // 1 µm guard for exact-tangent attachments
            probes
                .iter()
                .any(|(net, pb)| *net == z.connected.net_code && zb.intersects(pb))
        })
        .map(|z| z.item.uuid)
        .collect();

    for uuid in stale {
        if let Some((val, idx)) = item::remove(&mut st.board, uuid, crate::item::ItemKind::Zone) {
            picks.push(Pick {
                status: PickStatus::Deleted,
                kind: crate::item::ItemKind::Zone,
                uuid,
                before: Some(val),
                after: None,
                index: Some(idx),
            });
        }
    }
}
