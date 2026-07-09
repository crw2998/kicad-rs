//! Port of `include/tool/tool_base.h` (+ the `TOOL_INTERACTIVE` split from
//! `include/tool/tool_interactive.h`).
//!
//! The C++ `TOOL_BASE` / `TOOL_INTERACTIVE` class hierarchy becomes two traits:
//! [`Tool`] (the object-safe storage trait, `TOOL_BASE`) and [`InteractiveTool`]
//! (`TOOL_INTERACTIVE`, which registers async event handlers via
//! [`crate::executor::Transitions`]).  A tool's identity/type/id live in
//! [`ToolBaseData`], mirroring `TOOL_BASE`'s `m_toolName` / `m_type` / `m_toolId`.

use std::cell::Cell;

use crate::executor::Transitions;

/// `TOOL_ID` — unique identifier for tools, assigned by the `TOOL_MANAGER`.
pub type ToolId = i32;

/// `TOOL_TYPE`.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum ToolType {
    /// `INTERACTIVE` — interacts with the user.
    Interactive,
    /// `BATCH` — runs in the background without user intervention.
    Batch,
}

/// `TOOL_BASE::RESET_REASON`.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum ResetReason {
    Run,
    ModelReload,
    SupermodelReload,
    GalSwitch,
    Redraw,
    Shutdown,
}

/// The fixed identity of a tool (`TOOL_BASE`'s `m_type` / `m_toolId` /
/// `m_toolName`).  `id` is `-1` until the manager assigns one at registration.
pub struct ToolBaseData {
    name: String,
    tool_type: ToolType,
    id: Cell<ToolId>,
}

impl ToolBaseData {
    pub fn new(name: impl Into<String>, tool_type: ToolType) -> Self {
        ToolBaseData { name: name.into(), tool_type, id: Cell::new(-1) }
    }

    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn tool_type(&self) -> ToolType {
        self.tool_type
    }
    pub fn id(&self) -> ToolId {
        self.id.get()
    }
    pub(crate) fn set_id(&self, id: ToolId) {
        self.id.set(id);
    }
}

/// `TOOL_BASE` — the object-safe base trait every registered tool implements.
pub trait Tool {
    /// The fixed identity data for this tool.
    fn base(&self) -> &ToolBaseData;

    /// `Init()` — called once upon registration.  Return `false` to fail init
    /// (the manager then unregisters the tool).
    fn init(&self) -> bool {
        true
    }

    /// `Reset( reason )` — bring the tool to a known, initial state.
    fn reset(&self, reason: ResetReason);

    /// `setTransitions()` — register the tool's async event handlers.  Default
    /// is a no-op (a pure `BATCH` tool defines no transitions).
    fn set_transitions(&self, _transitions: &mut Transitions) {}

    // Convenience forwarders.
    fn name(&self) -> &str {
        self.base().name()
    }
    fn id(&self) -> ToolId {
        self.base().id()
    }
    fn tool_type(&self) -> ToolType {
        self.base().tool_type()
    }
}

/// `TOOL_INTERACTIVE` — a marker sub-trait for tools that participate in the
/// event loop (i.e. their [`Tool::set_transitions`] registers handlers and
/// their [`ToolBaseData::tool_type`] is [`ToolType::Interactive`]).
pub trait InteractiveTool: Tool {}
