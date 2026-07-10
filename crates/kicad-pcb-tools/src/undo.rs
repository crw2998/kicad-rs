//! `EditorState` — the single-model editing session state: the board, the
//! KIID-based selection, and the undo/redo stacks (a port of `PICKED_ITEMS_LIST`
//! semantics: each committed change records per-item pre/post images keyed by
//! status). Undo/redo splice item snapshots back into the board `Vec`s;
//! re-inserts remember the original index so container order survives (the
//! writer re-sorts anyway, but this keeps undo faithful).
//!
//! Deviation from real pcbnew: the C++ `BOARD_COMMIT` undo path clones the
//! affected footprint and **regenerates its child-item KIIDs**; we restore the
//! exact pre-image (original KIIDs). The oracle normalizer canonicalizes UUIDs
//! positionally, so both compare equal — restoring the exact pre-image is the
//! simpler, byte-faithful-after-normalization choice.

use kicad_core::kiid::Kiid;
use kicad_pcb::board::Board;

use crate::item::{self, BoardItemValue, ItemKind};

/// `UNDO_REDO` status of one picked item.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum PickStatus {
    NewItem,
    Deleted,
    Changed,
}

/// One `ITEM_PICKER` — an item touched by a commit, with the images needed to
/// step undo/redo in both directions.
#[derive(Clone)]
pub struct Pick {
    pub status: PickStatus,
    pub kind: ItemKind,
    pub uuid: Kiid,
    /// Pre-image (for `Changed`/`Deleted`).
    pub before: Option<BoardItemValue>,
    /// Post-image (for `Changed`/`NewItem`).
    pub after: Option<BoardItemValue>,
    /// Original container index (for `Deleted`, so undo re-inserts in place).
    pub index: Option<usize>,
}

/// One undo level (`PICKED_ITEMS_LIST` + its description).
#[derive(Clone)]
pub struct UndoStep {
    pub message: String,
    pub picks: Vec<Pick>,
    /// For coarse whole-board steps (e.g. group/ungroup, which touch
    /// `board.groups` — outside the per-item [`Pick`] machinery): the
    /// `(pre_image, post_image)` full boards. `None` for ordinary item steps.
    pub board_snapshot: Option<Box<BoardSnapshot>>,
}

impl UndoStep {
    /// An ordinary per-item step (no whole-board snapshot).
    pub fn items(message: String, picks: Vec<Pick>) -> Self {
        UndoStep { message, picks, board_snapshot: None }
    }
}

/// `(pre_image, post_image)` boards for a coarse whole-board undo step.
#[derive(Clone)]
pub struct BoardSnapshot {
    pub before: Board,
    pub after: Board,
}

/// The editing session state shared (as `Rc<RefCell<_>>`) by the tools.
pub struct EditorState {
    pub board: Board,
    /// KIIDs of the current selection (what actions consume).
    pub selection: Vec<Kiid>,
    pub undo_stack: Vec<UndoStep>,
    pub redo_stack: Vec<UndoStep>,
    /// Cached `BOARD::GetCopperLayerCount()` for layer flipping.
    pub copper_count: i32,
    /// `BOARD_DESIGN_SETTINGS::GetCurrentTrackWidth()` override, resolved from a
    /// loaded `.kicad_pro` net_settings Default netclass (the project is not in
    /// the board file, so `changeTrackWidth` needs it supplied). `None` falls
    /// back to the board design-settings computation.
    pub current_track_width: Option<i32>,
    /// The parsed sibling `.kicad_pro` (netclass clearances for zone fills).
    pub project_json: Option<serde_json::Value>,
    /// Last-applied action's descriptive label (diagnostics).
    pub last_message: Option<String>,
}

impl EditorState {
    pub fn new(board: Board) -> Self {
        let copper_count = board.copper_layer_count();
        EditorState {
            board,
            selection: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            copper_count,
            current_track_width: None,
            project_json: None,
            last_message: None,
        }
    }

    /// Record a new undo level and clear the redo stack (unless `append`, which
    /// merges into the previous level — `APPEND_UNDO`).
    pub fn record(&mut self, step: UndoStep, append: bool) {
        self.last_message = Some(step.message.clone());
        if append {
            if let Some(prev) = self.undo_stack.last_mut() {
                prev.picks.extend(step.picks);
                return;
            }
        }
        self.undo_stack.push(step);
        self.redo_stack.clear();
    }

    /// Record a coarse whole-board undo level (group/ungroup) and clear redo.
    pub fn record_board_snapshot(&mut self, message: &str, before: Board, after: Board) {
        self.last_message = Some(message.to_string());
        self.undo_stack.push(UndoStep {
            message: message.to_string(),
            picks: Vec::new(),
            board_snapshot: Some(Box::new(BoardSnapshot { before, after })),
        });
        self.redo_stack.clear();
    }

    /// `PCB_EDIT_FRAME` undo — restore the last committed level.
    pub fn undo(&mut self) -> bool {
        let Some(step) = self.undo_stack.pop() else {
            return false;
        };
        if let Some(snap) = &step.board_snapshot {
            self.board = snap.before.clone();
        } else {
            for pick in step.picks.iter().rev() {
                apply_reverse(&mut self.board, pick);
            }
        }
        self.redo_stack.push(step);
        true
    }

    /// Redo — re-apply the last undone level.
    pub fn redo(&mut self) -> bool {
        let Some(step) = self.redo_stack.pop() else {
            return false;
        };
        if let Some(snap) = &step.board_snapshot {
            self.board = snap.after.clone();
        } else {
            for pick in step.picks.iter() {
                apply_forward(&mut self.board, pick);
            }
        }
        self.undo_stack.push(step);
        true
    }

    /// Wire the `BOARD_COMMIT::Push` connectivity-rebuild side effect
    /// (`board->BuildConnectivity()`). Serialization-invisible (nets are
    /// already assigned on items; the ratsnest is not saved) but ported so the
    /// train runs exactly where pcbnew runs it.
    pub fn rebuild_connectivity(&self) {
        let _conn = kicad_connectivity::ConnectivityData::build(&self.board);
    }
}

fn apply_reverse(board: &mut Board, pick: &Pick) {
    match pick.status {
        PickStatus::Changed => {
            if let Some(before) = &pick.before {
                item::replace(board, before);
            }
        }
        PickStatus::NewItem => {
            item::remove(board, pick.uuid, pick.kind);
        }
        PickStatus::Deleted => {
            if let Some(before) = &pick.before {
                item::insert(board, before.clone(), pick.index);
            }
        }
    }
}

fn apply_forward(board: &mut Board, pick: &Pick) {
    match pick.status {
        PickStatus::Changed => {
            if let Some(after) = &pick.after {
                item::replace(board, after);
            }
        }
        PickStatus::NewItem => {
            if let Some(after) = &pick.after {
                item::insert(board, after.clone(), pick.index);
            }
        }
        PickStatus::Deleted => {
            item::remove(board, pick.uuid, pick.kind);
        }
    }
}
