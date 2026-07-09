//! `COMMIT` base staging semantics (ported from `common/commit.cpp`).

use kicad_tool::commit::{convert_change_type, convert_undo_redo};
use kicad_tool::{ChangeType, Commit, CommitHost, CommitLine, UndoRedo};

/// A test host over `i32` items.  When `remap` is on, an item id >= 1000 is a
/// "child" whose undo-level parent is `id - 1000` (mirrors a pad -> footprint
/// remap), so a remove/modify of a child becomes a modify of its parent.
struct TestHost {
    remap: bool,
    pushes: usize,
    reverts: usize,
}

impl TestHost {
    fn new() -> Self {
        TestHost { remap: false, pushes: 0, reverts: 0 }
    }
    fn with_remap() -> Self {
        TestHost { remap: true, pushes: 0, reverts: 0 }
    }
}

impl CommitHost for TestHost {
    type Item = i32;

    fn undo_level_item(&self, item: &i32) -> i32 {
        if self.remap && *item >= 1000 {
            *item - 1000
        } else {
            *item
        }
    }
    fn make_image(&self, item: &i32) -> i32 {
        *item
    }
    fn push_changes(&mut self, _entries: &[CommitLine<i32>], _message: &str, _flags: i32) {
        self.pushes += 1;
    }
    fn revert_changes(&mut self, _entries: &[CommitLine<i32>]) {
        self.reverts += 1;
    }
}

#[test]
fn add_stages_an_add_entry() {
    let host = TestHost::new();
    let mut c = Commit::<TestHost>::new();
    c.add(&host, 1);
    assert!(!c.is_empty());
    assert_eq!(c.entries().len(), 1);
    assert_eq!(c.entries()[0].change_type.type_part(), ChangeType::ADD);
    assert!(c.entries()[0].copy.is_none(), "adds carry no pre-image");
    assert_eq!(c.get_first(), Some(&1));
}

#[test]
fn remove_stages_a_preimage_copy() {
    let host = TestHost::new();
    let mut c = Commit::<TestHost>::new();
    c.remove(&host, 7);
    assert_eq!(c.entries()[0].change_type.type_part(), ChangeType::REMOVE);
    assert_eq!(c.entries()[0].copy, Some(7), "removes clone a pre-image");
}

#[test]
fn modify_stages_a_preimage_copy() {
    let host = TestHost::new();
    let mut c = Commit::<TestHost>::new();
    c.modify(&host, 5);
    assert_eq!(c.entries()[0].change_type.type_part(), ChangeType::MODIFY);
    assert_eq!(c.entries()[0].copy, Some(5));
}

#[test]
fn adding_same_item_twice_dedups() {
    let host = TestHost::new();
    let mut c = Commit::<TestHost>::new();
    c.add(&host, 1);
    c.add(&host, 1);
    assert_eq!(c.entries().len(), 1);
}

#[test]
fn modifying_same_item_twice_dedups() {
    let host = TestHost::new();
    let mut c = Commit::<TestHost>::new();
    c.modify(&host, 3);
    c.modify(&host, 3);
    assert_eq!(c.entries().len(), 1);
}

#[test]
fn removing_same_item_twice_dedups() {
    let host = TestHost::new();
    let mut c = Commit::<TestHost>::new();
    c.remove(&host, 3);
    c.remove(&host, 3);
    assert_eq!(c.entries().len(), 1);
}

#[test]
fn get_status_returns_change_type() {
    let host = TestHost::new();
    let mut c = Commit::<TestHost>::new();
    c.modify(&host, 5);
    assert_eq!(c.get_status(&host, &5) & ChangeType::MODIFY.bits(), ChangeType::MODIFY.bits());
    assert_eq!(c.get_status(&host, &99), 0, "unstaged item has status 0");
}

#[test]
fn undo_level_remap_turns_child_edit_into_parent_modify() {
    let host = TestHost::with_remap();
    let mut c = Commit::<TestHost>::new();
    // Removing child 1005 should record a MODIFY of parent 5.
    c.remove(&host, 1005);
    assert_eq!(c.entries().len(), 1);
    assert_eq!(c.entries()[0].item, 5);
    assert_eq!(c.entries()[0].change_type.type_part(), ChangeType::MODIFY);
    // Its status is queryable via the child.
    assert_eq!(
        c.get_status(&host, &1005) & ChangeType::MODIFY.bits(),
        ChangeType::MODIFY.bits()
    );
}

#[test]
fn push_runs_side_effects_and_clears() {
    let mut host = TestHost::new();
    let mut c = Commit::<TestHost>::new();
    c.add(&host, 1);
    c.modify(&host, 2);
    c.push(&mut host, "edit", 0);
    assert_eq!(host.pushes, 1);
    assert!(c.is_empty(), "push clears staging");
}

#[test]
fn revert_runs_and_clears() {
    let mut host = TestHost::new();
    let mut c = Commit::<TestHost>::new();
    c.modify(&host, 2);
    c.revert(&mut host);
    assert_eq!(host.reverts, 1);
    assert!(c.is_empty());
}

#[test]
fn change_type_flag_arithmetic() {
    let combined = ChangeType::ADD | ChangeType::DONE;
    assert_eq!(combined.type_part(), ChangeType::ADD);
    assert_eq!(combined.flags_part(), ChangeType::DONE);
    assert!(combined.contains(ChangeType::DONE));
    assert!(combined.contains(ChangeType::ADD));
}

#[test]
fn undo_redo_conversions() {
    assert_eq!(convert_undo_redo(UndoRedo::NewItem), ChangeType::ADD);
    assert_eq!(convert_undo_redo(UndoRedo::Deleted), ChangeType::REMOVE);
    assert_eq!(convert_undo_redo(UndoRedo::Changed), ChangeType::MODIFY);
    assert_eq!(convert_change_type(ChangeType::ADD), UndoRedo::NewItem);
    assert_eq!(convert_change_type(ChangeType::REMOVE), UndoRedo::Deleted);
    assert_eq!(convert_change_type(ChangeType::MODIFY), UndoRedo::Changed);
}

#[test]
fn stage_picked_items() {
    let host = TestHost::new();
    let mut c = Commit::<TestHost>::new();
    c.stage_picked(
        &host,
        vec![
            (1, UndoRedo::NewItem, None),
            (2, UndoRedo::Deleted, None),
            (3, UndoRedo::Changed, Some(30)), // pre-image supplied
        ],
        UndoRedo::Changed,
    );
    assert_eq!(c.entries().len(), 3);
    assert_eq!(c.entries()[0].change_type.type_part(), ChangeType::ADD);
    assert_eq!(c.entries()[1].change_type.type_part(), ChangeType::REMOVE);
    assert_eq!(c.entries()[2].change_type.type_part(), ChangeType::MODIFY);
    assert_eq!(c.entries()[2].copy, Some(30));
}

#[test]
fn unstage_removes_a_staged_item() {
    let host = TestHost::new();
    let mut c = Commit::<TestHost>::new();
    c.add(&host, 1);
    c.add(&host, 2);
    c.unstage(&1);
    assert_eq!(c.entries().len(), 1);
    assert_eq!(c.get_first(), Some(&2));
}
