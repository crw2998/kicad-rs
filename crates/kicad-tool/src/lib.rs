//! `kicad-tool`: a faithful Rust port of KiCad's `common/tool/` framework core,
//! with the libcontext stackful coroutines replaced by a hand-rolled,
//! single-threaded `async`/`await` executor (no tokio, no threads, wasm-clean).
//!
//! C++ sources of truth (paths relative to the KiCad tree):
//! - `include/tool/tool_action.h` + `common/tool/tool_action.cpp` -> [`tool_action`]
//! - `include/tool/action_manager.h` + `common/tool/action_manager.cpp`,
//!   `include/tool/selection_conditions.h` -> [`action_manager`]
//! - `include/tool/tool_event.h` + `common/tool/tool_event.cpp` -> [`tool_event`]
//! - `include/tool/tool_base.h` + `include/tool/tool_interactive.h` -> [`tool_base`]
//! - `include/tool/coroutine.h` (+ `TOOL_INTERACTIVE::Wait/Go`) -> [`executor`]
//! - `include/tool/tool_manager.h` + `common/tool/tool_manager.cpp` -> [`tool_manager`]
//! - `common/tool/tool_dispatcher.cpp` (drag/click conditioning) -> [`scripted_events`]
//! - `include/commit.h` + `common/commit.cpp` -> [`commit`]
//! - `ki::any` (`include/ki_any.h`) -> [`any`]; `VECTOR2D` -> [`vec2`]
//!
//! See `COVERAGE.md` for the class-by-class map, the coroutine→async mapping
//! with file:line cites, and the deliberate deviations.

#![forbid(unsafe_code)]

pub mod action_manager;
pub mod any;
pub mod commit;
pub mod executor;
pub mod scripted_events;
pub mod tool_action;
pub mod tool_base;
pub mod tool_event;
pub mod tool_manager;
pub mod vec2;

// Ergonomic re-exports of the most-used types.
pub use action_manager::{
    cond_and, cond_not, cond_or, ActionConditions, ActionError, ActionManager, Selection,
    SelectionCondition, SelectionConditions,
};
pub use any::AnyValue;
pub use commit::{commit_slot, ChangeType, Commit, CommitHost, CommitLine, CommitSlot, UndoRedo};
pub use executor::{
    BoxFuture, HandlerFactory, Outbound, ReentrancyGuard, ToolCtx, Transitions, WaitFuture,
};
pub use scripted_events::{
    parse_script, DragThresholds, ScriptError, ScriptedEventSource, ScriptedInput,
};
pub use tool_action::{
    ToolAction, ToolActionArgs, ToolActionFlags, ToolActionGroup, ToolActionScope, ToolbarState,
};
pub use tool_base::{InteractiveTool, ResetReason, Tool, ToolBaseData, ToolId, ToolType};
pub use tool_event::{ContextMenuTrigger, EventList, SyncState, ToolEvent};
pub use tool_manager::{ToolManager, VcSettings};
pub use vec2::Vec2;
