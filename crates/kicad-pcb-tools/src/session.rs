//! [`EditorSession`] — the façade `pcbui` drives: owns the board + undo stacks
//! (via a shared [`EditorState`]) and a `kicad_tool::ToolManager` with the tool
//! families registered. `run_action` selects, dispatches through the real
//! manager, and reports whether the board mutated.

use std::cell::RefCell;
use std::rc::Rc;

use kicad_core::kiid::Kiid;
use kicad_pcb::board::Board;
use kicad_tool::ToolManager;

use crate::registry::build_manager;
use crate::undo::EditorState;

/// Result of a `RunAction`.
#[derive(Copy, Clone, Debug)]
pub struct ActionOutcome {
    /// The action name resolved to a registered action.
    pub found: bool,
    /// The board mutated (a new undo level was recorded).
    pub mutated: bool,
}

pub struct EditorSession {
    state: Rc<RefCell<EditorState>>,
    tm: ToolManager,
    param: Option<String>,
}

impl EditorSession {
    pub fn new(board: Board) -> Self {
        let state = Rc::new(RefCell::new(EditorState::new(board)));
        let tm = build_manager(state.clone());
        EditorSession { state, tm, param: None }
    }

    /// Set the world cursor position (mm) — recorded into command events by the
    /// manager (`--at`; point-consuming tools are M5 ScriptedEvents scope).
    pub fn set_cursor_mm(&mut self, x: f64, y: f64) {
        self.tm
            .set_cursor_position(kicad_tool::Vec2::new(x * 1_000_000.0, y * 1_000_000.0));
    }

    /// Set a string parameter attached to the next actions (`--param`); carried
    /// through `RunAction(name, param)` like the C++ typed parameter slot.
    pub fn set_param(&mut self, p: String) {
        self.param = Some(p);
    }

    /// Set the current selection (KIIDs the next action consumes).
    pub fn set_selection(&mut self, kiids: Vec<Kiid>) {
        self.state.borrow_mut().selection = kiids;
    }

    /// Set the resolved current track width (from a `.kicad_pro` Default
    /// netclass) for `changeTrackWidth`.
    pub fn set_current_track_width(&mut self, w: Option<i32>) {
        self.state.borrow_mut().current_track_width = w;
    }

    /// Attach the parsed sibling `.kicad_pro` (netclass clearances for fills).
    pub fn set_project_json(&mut self, doc: Option<serde_json::Value>) {
        self.state.borrow_mut().project_json = doc;
    }

    /// `TOOL_MANAGER::RunAction(name)` through the real manager.
    pub fn run_action(&mut self, name: &str) -> ActionOutcome {
        let found = self.tm.action_manager().find_action(name).is_some();
        let before = self.state.borrow().undo_stack.len();
        if found {
            match &self.param {
                Some(p) => {
                    self.tm
                        .run_action_with(name, kicad_tool::AnyValue::new(p.clone()));
                }
                None => {
                    self.tm.run_action(name);
                }
            }
        }
        let after = self.state.borrow().undo_stack.len();
        ActionOutcome { found, mutated: after > before }
    }

    /// Undo one committed level.
    pub fn undo(&mut self) -> bool {
        self.state.borrow_mut().undo()
    }

    /// Redo one level.
    pub fn redo(&mut self) -> bool {
        self.state.borrow_mut().redo()
    }

    pub fn undo_depth(&self) -> usize {
        self.state.borrow().undo_stack.len()
    }

    /// Read the board (e.g. to serialize).
    pub fn with_board<R>(&self, f: impl FnOnce(&Board) -> R) -> R {
        f(&self.state.borrow().board)
    }

    /// The number of registered action names.
    pub fn action_count(&self) -> usize {
        crate::actions::DECLARED.len()
    }

    pub fn state(&self) -> &Rc<RefCell<EditorState>> {
        &self.state
    }
}
