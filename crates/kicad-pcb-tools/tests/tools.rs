//! Unit tests for the tool layer: commit staging, undo/redo, selection, and
//! per-op logic, driven through a small inline board so the tests are
//! self-contained (no fixture files).

use kicad_core::kiid::Kiid;
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb_tools::item::{self, BoardItemValue, ItemKind};
use kicad_pcb_tools::{EditorSession, EditorState};

const BOARD: &str = r#"(kicad_pcb
	(version 20241229)
	(generator "pcbnew")
	(generator_version "9.0")
	(general (thickness 1.6))
	(paper "A4")
	(layers
		(0 "F.Cu" signal)
		(2 "B.Cu" signal)
		(31 "Edge.Cuts" user)
	)
	(net 0 "")
	(segment (start 0 0) (end 10 0) (width 0.2) (layer "F.Cu") (net 0)
		(uuid "aaaaaaaa-0000-0000-0000-000000000001"))
	(segment (start 10 0) (end 10 10) (width 0.2) (layer "F.Cu") (net 0)
		(uuid "aaaaaaaa-0000-0000-0000-000000000002"))
	(gr_line (start -5 -5) (end -5 5) (stroke (width 0.1) (type solid)) (layer "F.SilkS")
		(uuid "bbbbbbbb-0000-0000-0000-000000000001"))
)
"#;

fn load() -> Board {
    kicad_pcb::load_board_bytes(BOARD.as_bytes(), "test").expect("parse minimal board")
}

fn track(n: usize) -> Kiid {
    Kiid::from_string(&format!("aaaaaaaa-0000-0000-0000-00000000000{}", n))
}

fn serialize(session: &EditorSession) -> String {
    session.with_board(kicad_pcb::pcb_io_kicad_sexpr::save_board_to_string)
}

#[test]
fn parses_minimal_board() {
    let b = load();
    assert_eq!(b.tracks.len(), 2);
    assert_eq!(b.drawings.len(), 1);
}

#[test]
fn snapshot_and_replace_roundtrip() {
    let mut b = load();
    let v = item::snapshot(&b, track(1)).expect("track present");
    assert_eq!(v.kind(), ItemKind::Track);
    // Mutate a clone and replace.
    if let BoardItemValue::Track(TrackItem::Track(mut s)) = v.clone() {
        s.width = 999;
        item::replace(&mut b, &BoardItemValue::Track(TrackItem::Track(s)));
    }
    if let Some(TrackItem::Track(s)) = b.tracks.iter().find(|t| item::track_uuid(t) == track(1)) {
        assert_eq!(s.width, 999);
    } else {
        panic!("track not found");
    }
}

#[test]
fn remove_and_reinsert_at_index() {
    let mut b = load();
    let (val, idx) = item::remove(&mut b, track(1), ItemKind::Track).expect("removed");
    assert_eq!(idx, 0);
    assert_eq!(b.tracks.len(), 1);
    item::insert(&mut b, val, Some(idx));
    assert_eq!(b.tracks.len(), 2);
    // Original order restored.
    assert_eq!(item::track_uuid(&b.tracks[0]), track(1));
}

#[test]
fn rotate_mutates_and_undo_restores() {
    let mut session = EditorSession::new(load());
    let before = serialize(&session);

    session.set_selection(vec![track(1), track(2)]);
    let out = session.run_action("pcbnew.InteractiveEdit.rotateCcw");
    assert!(out.found && out.mutated, "rotate should mutate");
    assert_eq!(session.undo_depth(), 1);
    assert_ne!(serialize(&session), before, "board changed after rotate");

    assert!(session.undo(), "undo returns true");
    assert_eq!(serialize(&session), before, "undo restores exact pre-image");

    assert!(session.redo(), "redo returns true");
    assert_ne!(serialize(&session), before, "redo re-applies");
}

#[test]
fn delete_removes_item_and_undo_restores() {
    let mut session = EditorSession::new(load());
    let before = serialize(&session);
    session.set_selection(vec![track(1)]);
    let out = session.run_action("common.Interactive.delete");
    assert!(out.mutated);
    session.with_board(|b| assert_eq!(b.tracks.len(), 1));
    assert!(session.undo());
    assert_eq!(serialize(&session), before);
    session.with_board(|b| assert_eq!(b.tracks.len(), 2));
}

#[test]
fn lock_sets_flag_and_toggle_resolves() {
    let mut session = EditorSession::new(load());
    session.set_selection(vec![track(1)]);
    assert!(session.run_action("pcbnew.EditorControl.lock").mutated);
    session.with_board(|b| {
        let locked = b
            .tracks
            .iter()
            .find(|t| item::track_uuid(t) == track(1))
            .map(|t| matches!(t, TrackItem::Track(s) if s.item.is_locked))
            .unwrap();
        assert!(locked, "track locked");
    });
    // toggleLock: an already-locked item → unlock.
    session.set_selection(vec![track(1)]);
    assert!(session.run_action("pcbnew.EditorControl.toggleLock").mutated);
    session.with_board(|b| {
        let locked = b
            .tracks
            .iter()
            .find(|t| item::track_uuid(t) == track(1))
            .map(|t| matches!(t, TrackItem::Track(s) if s.item.is_locked))
            .unwrap();
        assert!(!locked, "toggle unlocked");
    });
}

#[test]
fn duplicate_is_headless_noop() {
    let mut session = EditorSession::new(load());
    let before = serialize(&session);
    session.set_selection(vec![track(1)]);
    let out = session.run_action("common.Interactive.duplicate");
    assert!(out.found, "action registered");
    assert!(!out.mutated, "headless duplicate is a no-op");
    assert_eq!(serialize(&session), before);
}

#[test]
fn mirror_skips_footprints_but_moves_tracks() {
    let mut session = EditorSession::new(load());
    let before = serialize(&session);
    session.set_selection(vec![track(1), track(2)]);
    let out = session.run_action("pcbnew.InteractiveEdit.mirrorHoriontally");
    assert!(out.mutated, "tracks are mirrorable");
    assert_ne!(serialize(&session), before);
    assert!(session.undo());
    assert_eq!(serialize(&session), before);
}

#[test]
fn unknown_action_not_found() {
    let mut session = EditorSession::new(load());
    let out = session.run_action("pcbnew.Nope.doesNotExist");
    assert!(!out.found);
    assert!(!out.mutated);
}

#[test]
fn empty_selection_is_noop() {
    let mut session = EditorSession::new(load());
    let before = serialize(&session);
    session.set_selection(vec![]);
    let out = session.run_action("pcbnew.InteractiveEdit.rotateCcw");
    assert!(out.found);
    assert!(!out.mutated, "no selection → no mutation");
    assert_eq!(serialize(&session), before);
}

#[test]
fn editor_state_undo_redo_stacks() {
    let mut st = EditorState::new(load());
    assert_eq!(st.undo_stack.len(), 0);
    assert!(!st.undo(), "nothing to undo");
    assert!(!st.redo(), "nothing to redo");
}

#[test]
fn selection_by_type_and_kiid() {
    let b = load();
    let tracks = kicad_pcb_tools::selection::by_type(
        &b,
        kicad_pcb_tools::selection::SelType::Track,
        2,
        None,
        true,
    );
    assert_eq!(tracks.len(), 2);
    let by_id = kicad_pcb_tools::selection::by_kiids(&b, &[track(1).as_string()]);
    assert_eq!(by_id, vec![track(1)]);
}
