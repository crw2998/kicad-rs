//! Shared test helpers: a configurable mock tool and small builders.
#![allow(dead_code)]

use std::cell::Cell;
use std::rc::Rc;

use kicad_tool::tool_event::{TA_ACTIVATE, TC_COMMAND};
use kicad_tool::{
    EventList, ResetReason, Tool, ToolActionScope, ToolBaseData, ToolEvent, ToolType, Transitions,
};

/// A shared, ordered log of what handlers did.
pub type Log = Rc<std::cell::RefCell<Vec<String>>>;

pub fn new_log() -> Log {
    Rc::new(std::cell::RefCell::new(Vec::new()))
}

pub fn dump(log: &Log) -> Vec<String> {
    log.borrow().clone()
}

pub fn push(log: &Log, s: impl Into<String>) {
    log.borrow_mut().push(s.into());
}

/// The activation event a tool responds to: `TC_COMMAND / TA_ACTIVATE` with the
/// tool's own name as the command string (this is how KiCad wires an
/// activation TOOL_ACTION whose name equals the tool name).
pub fn activate_event(tool_name: &str) -> ToolEvent {
    ToolEvent::with_command(TC_COMMAND, TA_ACTIVATE, tool_name, ToolActionScope::Global)
}

/// A configurable mock tool.  The `install` closure registers the tool's
/// transitions (it is re-run every reset, like `setTransitions`).
pub struct MockTool {
    base: ToolBaseData,
    install: Box<dyn Fn(&mut Transitions)>,
    pub resets: Cell<usize>,
    pub inits: Cell<usize>,
    init_ok: bool,
}

impl MockTool {
    pub fn new(
        name: &str,
        tool_type: ToolType,
        install: impl Fn(&mut Transitions) + 'static,
    ) -> Rc<Self> {
        Rc::new(MockTool {
            base: ToolBaseData::new(name, tool_type),
            install: Box::new(install),
            resets: Cell::new(0),
            inits: Cell::new(0),
            init_ok: true,
        })
    }

    pub fn new_failing(
        name: &str,
        tool_type: ToolType,
        install: impl Fn(&mut Transitions) + 'static,
    ) -> Rc<Self> {
        Rc::new(MockTool {
            base: ToolBaseData::new(name, tool_type),
            install: Box::new(install),
            resets: Cell::new(0),
            inits: Cell::new(0),
            init_ok: false,
        })
    }
}

impl Tool for MockTool {
    fn base(&self) -> &ToolBaseData {
        &self.base
    }

    fn init(&self) -> bool {
        self.inits.set(self.inits.get() + 1);
        self.init_ok
    }

    fn reset(&self, _reason: ResetReason) {
        self.resets.set(self.resets.get() + 1);
    }

    fn set_transitions(&self, transitions: &mut Transitions) {
        (self.install)(transitions);
    }
}

/// A standard interactive tool: on activation logs `<name>:start`, then loops
/// `wait(wait_on)` logging `<name>:evt:<action>` for each woken event,
/// `<name>:cancel` on a cancel-interactive event and `<name>:shutdown` on a
/// null (shutdown) wake, then `<name>:end` when the loop exits.
pub fn looping_tool(name: &str, log: Log, wait_on: EventList) -> std::rc::Rc<MockTool> {
    let name_owned = name.to_string();
    MockTool::new(name, ToolType::Interactive, move |t| {
        let log = log.clone();
        let wait_on = wait_on.clone();
        let tool_name = name_owned.clone();
        t.go(activate_event(&tool_name), move |ctx, _ev| {
            let log = log.clone();
            let wait_on = wait_on.clone();
            let tool_name = tool_name.clone();
            Box::pin(async move {
                push(&log, format!("{tool_name}:start"));
                loop {
                    match ctx.wait(wait_on.clone()).await {
                        Some(e) => {
                            if e.is_cancel_interactive() {
                                push(&log, format!("{tool_name}:cancel"));
                                break;
                            }
                            push(&log, format!("{tool_name}:evt:{}", e.action()));
                        }
                        None => {
                            push(&log, format!("{tool_name}:shutdown"));
                            break;
                        }
                    }
                }
                push(&log, format!("{tool_name}:end"));
                0
            })
        });
    })
}
