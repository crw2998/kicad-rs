//! Port of `include/commit.h` + `common/commit.cpp` — the `COMMIT` base class.
//!
//! `COMMIT` stages additions / removals / modifications of a data model with
//! pre-image clones, dedups them, and defers the actual apply/undo to derived
//! classes via `Push()` / `Revert()`.  In KiCad the concrete derivation is
//! `BOARD_COMMIT` (which lives in the future `kicad-pcb-tools` crate); here we
//! keep the abstract base as a generic [`Commit`] parametrised by a
//! [`CommitHost`] that supplies the item-specific hooks (`undoLevelItem`,
//! `makeImage`, and the `Push`/`Revert` side-effect trains).
//!
//! `EDA_ITEM*` identity (pointer equality) becomes `PartialEq` on the host's
//! item handle type.  `BASE_SCREEN` (a wx multi-sheet concept) is omitted — a
//! single-model commit — documented in COVERAGE.md.

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

/// A type-erased handle to a commit, carried in `TOOL_EVENT`'s commit slot
/// (`TOOL_EVENT::m_commit`, a `COMMIT*`).  A tool that knows the concrete
/// commit type downcasts the inner `dyn Any` to its `Commit<H>`.
pub type CommitSlot = Rc<RefCell<dyn Any>>;

/// Wrap a concrete commit in a [`CommitSlot`] for `RunSynchronousAction`.
pub fn commit_slot<H: CommitHost + 'static>(commit: Commit<H>) -> CommitSlot {
    Rc::new(RefCell::new(commit))
}

/// `CHANGE_TYPE` flags.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct ChangeType(pub u32);

impl ChangeType {
    pub const ADD: ChangeType = ChangeType(1);
    pub const REMOVE: ChangeType = ChangeType(2);
    pub const MODIFY: ChangeType = ChangeType(4);
    /// `CHT_TYPE` — the type mask.
    pub const TYPE: ChangeType = ChangeType(1 | 2 | 4);
    /// `CHT_DONE` — the change was already applied.
    pub const DONE: ChangeType = ChangeType(32);
    /// `CHT_FLAGS`.
    pub const FLAGS: ChangeType = ChangeType(32);

    pub fn bits(self) -> u32 {
        self.0
    }
    pub fn contains(self, other: ChangeType) -> bool {
        (self.0 & other.0) != 0
    }
    /// `aChangeType & CHT_TYPE`.
    pub fn type_part(self) -> ChangeType {
        ChangeType(self.0 & ChangeType::TYPE.0)
    }
    /// `aChangeType & CHT_FLAGS`.
    pub fn flags_part(self) -> ChangeType {
        ChangeType(self.0 & ChangeType::FLAGS.0)
    }
}

impl std::ops::BitOr for ChangeType {
    type Output = ChangeType;
    fn bitor(self, rhs: ChangeType) -> ChangeType {
        ChangeType(self.0 | rhs.0)
    }
}

/// `UNDO_REDO` (the subset used by `COMMIT::Stage(PICKED_ITEMS_LIST)` /
/// `convert`).
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum UndoRedo {
    Unspecified,
    NewItem,
    Deleted,
    Changed,
}

/// `COMMIT::COMMIT_LINE` — one staged change.
#[derive(Clone)]
pub struct CommitLine<I> {
    /// Main item that is added/deleted/modified.
    pub item: I,
    /// Optional pre-image copy of the item (for modify/remove undo).
    pub copy: Option<I>,
    /// Modification type.
    pub change_type: ChangeType,
}

/// Item-specific hooks a concrete commit must provide (the pure-virtuals of
/// `COMMIT`).
pub trait CommitHost {
    /// The model item handle (`EDA_ITEM*` in C++).  `PartialEq` gives identity;
    /// `Clone` gives pre-image copies.
    type Item: Clone + PartialEq;

    /// `undoLevelItem` — the item whose modification should be recorded for
    /// undo (e.g. the parent footprint of a pad).  Defaults to the item itself.
    fn undo_level_item(&self, item: &Self::Item) -> Self::Item {
        item.clone()
    }

    /// `makeImage` — clone a pre-image of the item.
    fn make_image(&self, item: &Self::Item) -> Self::Item;

    /// `Push()` side-effect train (view/connectivity/undo-list in derived
    /// classes).  Called with the staged entries before they are cleared.
    fn push_changes(&mut self, entries: &[CommitLine<Self::Item>], message: &str, flags: i32);

    /// `Revert()` — restore the modified items' state.
    fn revert_changes(&mut self, entries: &[CommitLine<Self::Item>]);
}

/// `COMMIT` — the abstract staging base.
pub struct Commit<H: CommitHost> {
    entries: Vec<CommitLine<H::Item>>,
    added: Vec<H::Item>,
    changed: Vec<H::Item>,
    deleted: Vec<H::Item>,
}

impl<H: CommitHost> Default for Commit<H> {
    fn default() -> Self {
        Commit::new()
    }
}

impl<H: CommitHost> Commit<H> {
    pub fn new() -> Self {
        Commit { entries: Vec::new(), added: Vec::new(), changed: Vec::new(), deleted: Vec::new() }
    }

    /// `Add`.
    pub fn add(&mut self, host: &H, item: H::Item) -> &mut Self {
        self.stage(host, item, ChangeType::ADD)
    }
    /// `Added` — notify of an already-applied add.
    pub fn added(&mut self, host: &H, item: H::Item) -> &mut Self {
        self.stage(host, item, ChangeType::ADD | ChangeType::DONE)
    }
    /// `Remove`.
    pub fn remove(&mut self, host: &H, item: H::Item) -> &mut Self {
        self.stage(host, item, ChangeType::REMOVE)
    }
    /// `Removed`.
    pub fn removed(&mut self, host: &H, item: H::Item) -> &mut Self {
        self.stage(host, item, ChangeType::REMOVE | ChangeType::DONE)
    }
    /// `Modify` — must be called before the modification is performed.
    pub fn modify(&mut self, host: &H, item: H::Item) -> &mut Self {
        self.stage(host, item, ChangeType::MODIFY)
    }

    /// `Modified` — record an undo entry for an already-modified item (with a
    /// caller-supplied pre-image copy).
    pub fn modified(&mut self, host: &H, item: H::Item, copy: H::Item) -> &mut Self {
        if host.undo_level_item(&item) != item {
            // "We've no way to get a copy of the undo level item at this point"
            debug_assert!(false, "modified() on a non-undo-level item");
        } else {
            self.make_entry(item, ChangeType::MODIFY, Some(copy));
        }
        self
    }

    /// `Stage( item, changeType )` — ported including the undo-level remap.
    pub fn stage(&mut self, host: &H, item: H::Item, change_type: ChangeType) -> &mut Self {
        let mut flags = change_type.flags_part();
        let mut change = change_type.type_part();
        let undo_item = host.undo_level_item(&item);

        if undo_item != item {
            change = ChangeType::MODIFY;
            // CHT_DONE doesn't carry over when remapping to a parent-modify.
            flags = ChangeType(flags.0 & !ChangeType::DONE.0);
        }

        debug_assert!(change != ChangeType::MODIFY || !flags.contains(ChangeType::DONE));

        match change {
            ChangeType::ADD => {
                if self.added.contains(&item) {
                    return self;
                }
                self.make_entry(item, ChangeType::ADD | flags, None);
            }
            ChangeType::REMOVE => {
                if self.deleted.contains(&item) {
                    return self;
                }
                let image = host.make_image(&item);
                self.make_entry(item, ChangeType::REMOVE | flags, Some(image));
            }
            ChangeType::MODIFY => {
                if self.added.contains(&item) {
                    return self;
                }
                if self.changed.contains(&undo_item) {
                    return self;
                }
                let image = host.make_image(&undo_item);
                self.make_entry(undo_item, ChangeType::MODIFY | flags, Some(image));
            }
            _ => {
                debug_assert!(false, "unimplemented change type");
            }
        }

        self
    }

    /// `Stage( container, changeType )`.
    pub fn stage_container(&mut self, host: &H, items: Vec<H::Item>, change_type: ChangeType) {
        for item in items {
            self.stage(host, item, change_type);
        }
    }

    /// `Stage( PICKED_ITEMS_LIST )` — `(item, status, optional pre-image)`.
    pub fn stage_picked(
        &mut self,
        host: &H,
        items: Vec<(H::Item, UndoRedo, Option<H::Item>)>,
        mod_flag: UndoRedo,
    ) {
        for (item, mut status, link) in items {
            if status == UndoRedo::Unspecified {
                status = mod_flag;
            }
            if let Some(copy) = link {
                debug_assert!(status == UndoRedo::Changed);
                self.modified(host, item, copy);
            } else {
                self.stage(host, item, convert_undo_redo(status));
            }
        }
    }

    /// `Unstage` — drop a never-committed staged item.
    pub fn unstage(&mut self, item: &H::Item) {
        self.entries.retain(|line| {
            let drop = &line.item == item;
            !drop
        });
        self.added.retain(|i| i != item);
        self.changed.retain(|i| i != item);
        self.deleted.retain(|i| i != item);
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// `GetStatus` — the change type staged for `item`, or 0 if none.
    pub fn get_status(&self, host: &H, item: &H::Item) -> u32 {
        let undo_item = host.undo_level_item(item);
        self.find_entry(&undo_item).map(|e| e.change_type.0).unwrap_or(0)
    }

    /// `GetFirst`.
    pub fn get_first(&self) -> Option<&H::Item> {
        self.entries.first().map(|e| &e.item)
    }

    pub fn entries(&self) -> &[CommitLine<H::Item>] {
        &self.entries
    }

    /// `Push()` — run the derived side-effect train then clear staging.
    pub fn push(&mut self, host: &mut H, message: &str, flags: i32) {
        host.push_changes(&self.entries, message, flags);
        self.clear();
    }

    /// `Revert()` — restore modified items then clear staging.
    pub fn revert(&mut self, host: &mut H) {
        host.revert_changes(&self.entries);
        self.clear();
    }

    fn clear(&mut self) {
        self.added.clear();
        self.changed.clear();
        self.deleted.clear();
        self.entries.clear();
    }

    fn make_entry(&mut self, item: H::Item, change_type: ChangeType, copy: Option<H::Item>) {
        match change_type.type_part() {
            ChangeType::ADD => self.added.push(item.clone()),
            ChangeType::REMOVE => self.deleted.push(item.clone()),
            ChangeType::MODIFY => self.changed.push(item.clone()),
            _ => debug_assert!(false, "bad change type in make_entry"),
        }
        self.entries.push(CommitLine { item, copy, change_type });
    }

    fn find_entry(&self, item: &H::Item) -> Option<&CommitLine<H::Item>> {
        self.entries.iter().find(|e| &e.item == item)
    }
}

/// `COMMIT::convert( UNDO_REDO )`.
pub fn convert_undo_redo(t: UndoRedo) -> ChangeType {
    match t {
        UndoRedo::NewItem => ChangeType::ADD,
        UndoRedo::Deleted => ChangeType::REMOVE,
        UndoRedo::Changed => ChangeType::MODIFY,
        UndoRedo::Unspecified => ChangeType::MODIFY,
    }
}

/// `COMMIT::convert( CHANGE_TYPE )`.
pub fn convert_change_type(t: ChangeType) -> UndoRedo {
    match t.type_part() {
        ChangeType::ADD => UndoRedo::NewItem,
        ChangeType::REMOVE => UndoRedo::Deleted,
        ChangeType::MODIFY => UndoRedo::Changed,
        _ => UndoRedo::Changed,
    }
}
