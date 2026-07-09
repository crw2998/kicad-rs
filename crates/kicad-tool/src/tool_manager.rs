//! Port of `include/tool/tool_manager.h` + `common/tool/tool_manager.cpp`
//! (and the `TOOL_INTERACTIVE::Activate/Go/Wait` glue from
//! `common/tool/tool_interactive.cpp`).
//!
//! [`ToolManager`] registers tools, pumps events to them, and drives their
//! per-tool state machines.  The dispatch ordering is faithful to
//! `dispatchInternal`: first wake `pendingWait` tools on the active stack (in
//! stack order, honouring `PassEvent`), then match transitions across all
//! registered tools (registration order — see COVERAGE.md re: the C++
//! pointer-map ordering), running only the first for non-`TC_MESSAGE` events.
//!
//! Coroutine `Call`/`Resume`/`KiYield` are provided by [`crate::executor`];
//! `ScheduleWait` is folded into [`crate::executor::ToolCtx::wait`], and `Go`
//! into [`crate::executor::Transitions::go`].

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use crate::action_manager::{ActionError, ActionManager, Selection};
use crate::any::AnyValue;
use crate::commit::CommitSlot;
use crate::executor::{Coroutine, HandlerFactory, Outbound, Transitions};
use crate::tool_action::ToolAction;
use crate::tool_base::{ResetReason, Tool, ToolId, ToolType};
use crate::tool_event::{
    ContextMenuTrigger, EventList, SyncState, ToolEvent, MD_MODIFIER_MASK, TA_ACTIVATE,
    TA_CANCEL_TOOL, TA_KEY_PRESSED, TA_PRIME, TC_COMMAND, TC_MESSAGE, TC_MOUSE,
};
use crate::tool_action::ToolActionScope;
use crate::vec2::Vec2;

/// Minimal `KIGFX::VC_SETTINGS` snapshot — enough to exercise the per-tool
/// save/restore of view-controls state across tool switches.
#[derive(Clone, Default)]
pub struct VcSettings {
    pub force_cursor_position: bool,
    pub forced_position: Vec2,
    pub auto_pan: bool,
}

impl VcSettings {
    fn reset(&mut self) {
        *self = VcSettings::default();
    }
}

/// The movable part of a [`ToolState`] saved on the nested-invocation stack.
struct ToolStateSnapshot {
    idle: bool,
    shutdown: bool,
    pending_wait: bool,
    cofunc: Option<Coroutine>,
    initial_event: ToolEvent,
    wakeup_event: ToolEvent,
    wait_events: EventList,
    transitions: Vec<(EventList, HandlerFactory)>,
    vc_settings: VcSettings,
    context_menu_trigger: ContextMenuTrigger,
}

/// `TOOL_MANAGER::TOOL_STATE` — the execution state of one registered tool.
struct ToolState {
    tool: Rc<dyn Tool>,
    idle: bool,
    shutdown: bool,
    pending_wait: bool,
    cofunc: Option<Coroutine>,
    initial_event: ToolEvent,
    wakeup_event: ToolEvent,
    wait_events: EventList,
    transitions: Vec<(EventList, HandlerFactory)>,
    vc_settings: VcSettings,
    context_menu_trigger: ContextMenuTrigger,
    state_stack: Vec<ToolStateSnapshot>,
}

impl ToolState {
    fn new(tool: Rc<dyn Tool>) -> Self {
        ToolState {
            tool,
            idle: true,
            shutdown: false,
            pending_wait: false,
            cofunc: None,
            initial_event: ToolEvent::default(),
            wakeup_event: ToolEvent::default(),
            wait_events: EventList::new(),
            transitions: Vec::new(),
            vc_settings: VcSettings::default(),
            context_menu_trigger: ContextMenuTrigger::Off,
            state_stack: Vec::new(),
        }
    }

    fn reset_runtime_state(&mut self) {
        self.cofunc = None;
        self.shutdown = false;
        self.pending_wait = false;
        self.context_menu_trigger = ContextMenuTrigger::Off;
    }

    /// `TOOL_STATE::clear`.
    fn clear(&mut self) {
        self.idle = true;
        self.reset_runtime_state();
        self.vc_settings.reset();
        self.transitions.clear();
    }

    /// `TOOL_STATE::Push` — save the current state and reset to a fresh one.
    fn push(&mut self) {
        let snap = ToolStateSnapshot {
            idle: self.idle,
            shutdown: self.shutdown,
            pending_wait: self.pending_wait,
            cofunc: self.cofunc.take(),
            initial_event: self.initial_event.clone(),
            wakeup_event: self.wakeup_event.clone(),
            wait_events: std::mem::take(&mut self.wait_events),
            transitions: std::mem::take(&mut self.transitions),
            vc_settings: self.vc_settings.clone(),
            context_menu_trigger: self.context_menu_trigger,
        };
        self.state_stack.push(snap);
        self.clear();
    }

    /// `TOOL_STATE::Pop` — restore state from the stack; `true` if restored.
    fn pop(&mut self) -> bool {
        // delete cofunc (drop the current coroutine)
        self.cofunc = None;

        if let Some(snap) = self.state_stack.pop() {
            self.idle = snap.idle;
            self.shutdown = snap.shutdown;
            self.pending_wait = snap.pending_wait;
            self.cofunc = snap.cofunc;
            self.initial_event = snap.initial_event;
            self.wakeup_event = snap.wakeup_event;
            self.wait_events = snap.wait_events;
            self.transitions = snap.transitions;
            self.vc_settings = snap.vc_settings;
            self.context_menu_trigger = snap.context_menu_trigger;
            return true;
        }

        self.reset_runtime_state();
        false
    }
}

/// `TOOL_MANAGER`.
pub struct ToolManager {
    action_mgr: ActionManager,
    states: HashMap<ToolId, ToolState>,
    name_index: HashMap<String, ToolId>,
    tool_order: Vec<ToolId>,
    active_tools: VecDeque<ToolId>,
    active_state: Option<ToolId>,
    event_queue: VecDeque<ToolEvent>,
    current_vc: VcSettings,
    selection: Selection,
    cursor_position: Vec2,
    mouse_position: Vec2,
    hotkey_pos: Option<Vec2>,
    do_immediate_actions: bool,
    menu_owner: ToolId,
    shutting_down: bool,
    next_tool_id: ToolId,
}

impl Default for ToolManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolManager {
    pub fn new() -> Self {
        ToolManager {
            action_mgr: ActionManager::new(),
            states: HashMap::new(),
            name_index: HashMap::new(),
            tool_order: Vec::new(),
            active_tools: VecDeque::new(),
            active_state: None,
            event_queue: VecDeque::new(),
            current_vc: VcSettings::default(),
            selection: Selection::new(),
            cursor_position: Vec2::ZERO,
            mouse_position: Vec2::ZERO,
            hotkey_pos: None,
            do_immediate_actions: true,
            menu_owner: -1,
            shutting_down: false,
            next_tool_id: 0,
        }
    }

    // -- accessors ----------------------------------------------------------
    pub fn action_manager(&self) -> &ActionManager {
        &self.action_mgr
    }
    pub fn action_manager_mut(&mut self) -> &mut ActionManager {
        &mut self.action_mgr
    }
    /// `RegisterAction` forwarder.
    pub fn register_action(&mut self, action: ToolAction) -> Result<i32, ActionError> {
        self.action_mgr.register_action(action)
    }
    pub fn set_selection(&mut self, selection: Selection) {
        self.selection = selection;
    }
    pub fn selection(&self) -> &Selection {
        &self.selection
    }
    pub fn set_cursor_position(&mut self, pos: Vec2) {
        self.cursor_position = pos;
    }
    pub fn set_mouse_position(&mut self, pos: Vec2) {
        self.mouse_position = pos;
    }
    pub fn get_cursor_position(&self) -> Vec2 {
        self.cursor_position
    }
    pub fn get_mouse_position(&self) -> Vec2 {
        self.mouse_position
    }
    pub fn set_do_immediate_actions(&mut self, v: bool) {
        self.do_immediate_actions = v;
    }
    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down
    }

    /// `MakeToolId`.
    fn make_tool_id(&mut self) -> ToolId {
        let id = self.next_tool_id;
        self.next_tool_id += 1;
        id
    }

    /// `RegisterTool` — assign an id and index the tool.
    pub fn register_tool(&mut self, tool: Rc<dyn Tool>) {
        let name = tool.name().to_string();
        debug_assert!(
            !self.name_index.contains_key(&name),
            "Adding two tools with the same name"
        );

        let id = self.make_tool_id();
        tool.base().set_id(id);

        self.states.insert(id, ToolState::new(tool));
        self.name_index.insert(name, id);
        self.tool_order.push(id);
    }

    pub fn find_tool(&self, id: ToolId) -> Option<Rc<dyn Tool>> {
        self.states.get(&id).map(|st| st.tool.clone())
    }
    pub fn find_tool_by_name(&self, name: &str) -> Option<ToolId> {
        self.name_index.get(name).copied()
    }

    /// `GetCurrentToolId`.
    pub fn get_current_tool_id(&self) -> ToolId {
        self.active_tools.front().copied().unwrap_or(-1)
    }
    fn get_current_tool_state_id(&self) -> Option<ToolId> {
        let id = self.get_current_tool_id();
        if id < 0 {
            None
        } else {
            Some(id)
        }
    }

    fn current_tool_name(&self) -> Option<String> {
        let id = self.get_current_tool_id();
        if id < 0 {
            return None;
        }
        self.states.get(&id).map(|st| st.tool.name().to_string())
    }

    /// `GetPriority`.
    pub fn get_priority(&self, tool_id: ToolId) -> i32 {
        for (priority, &t) in self.active_tools.iter().enumerate() {
            if t == tool_id {
                return priority as i32;
            }
        }
        -1
    }

    fn is_active(&self, id: ToolId) -> bool {
        self.active_tools.contains(&id)
    }

    /// `IsToolActive` — the tool is executing (not idle).
    pub fn is_tool_active(&self, id: ToolId) -> bool {
        self.states.get(&id).map(|st| !st.idle).unwrap_or(false)
    }

    /// `GetHotKey` forwarder.
    pub fn get_hotkey(&self, action: &ToolAction) -> i32 {
        self.action_mgr.get_hotkey_for(action.get_id())
    }

    // -- init / reset -------------------------------------------------------
    /// `InitTools`.
    pub fn init_tools(&mut self) {
        let order = self.tool_order.clone();
        let mut failed = Vec::new();
        for id in order {
            self.set_active_state(Some(id));
            let ok = self.states[&id].tool.init();
            if !ok {
                failed.push(id);
            }
        }
        for id in failed {
            self.set_active_state(None);
            self.states.remove(&id);
            self.name_index.retain(|_, &mut v| v != id);
            self.tool_order.retain(|&t| t != id);
            if self.active_state == Some(id) {
                self.active_state = None;
            }
        }

        self.action_mgr.update_hotkeys(true);
        self.reset_tools(ResetReason::Run);
    }

    /// `ResetTools`.
    pub fn reset_tools(&mut self, reason: ResetReason) {
        if reason != ResetReason::Redraw {
            self.deactivate_tool();
        }

        for id in self.tool_order.clone() {
            self.set_active_state(Some(id));
            let tool = self.states[&id].tool.clone();
            tool.reset(reason);
            if tool.tool_type() == ToolType::Interactive {
                self.reset_transitions(id);
            }
        }
    }

    /// `resetTransitions` — clear the transition table then rebuild it from the
    /// tool's `set_transitions`.
    fn reset_transitions(&mut self, id: ToolId) {
        let tool = self.states[&id].tool.clone();
        let mut tb = Transitions::new();
        tool.set_transitions(&mut tb);
        if let Some(st) = self.states.get_mut(&id) {
            st.transitions = tb.entries;
        }
    }

    // -- invoking tools -----------------------------------------------------
    /// `InvokeTool( id )`.
    pub fn invoke_tool(&mut self, id: ToolId) -> bool {
        if let Some(st) = self.states.get(&id) {
            if st.tool.tool_type() == ToolType::Interactive {
                return self.do_invoke_tool(id);
            }
        }
        false
    }
    /// `InvokeTool( name )`.
    pub fn invoke_tool_by_name(&mut self, name: &str) -> bool {
        match self.name_index.get(name).copied() {
            Some(id) => self.invoke_tool(id),
            None => false,
        }
    }

    fn do_invoke_tool(&mut self, id: ToolId) -> bool {
        let name = self.states[&id].tool.name().to_string();
        let mut evt =
            ToolEvent::with_command(TC_COMMAND, TA_ACTIVATE, &name, ToolActionScope::Global);
        evt.set_mouse_position(self.cursor_position);
        self.process_event_internal(&evt);

        if let Some(active) = self.get_current_tool_state_id() {
            self.set_active_state(Some(active));
        }
        true
    }

    /// `runTool` — make a tool active (or bring it to the top of the stack).
    fn run_tool(&mut self, id: ToolId) -> bool {
        if !self.states.contains_key(&id) {
            return false;
        }

        if self.states[&id].tool.tool_type() == ToolType::Interactive {
            self.reset_transitions(id);
        }

        // If the tool is already active, bring it to the top of the stack.
        if self.is_active(id) && self.active_tools.len() > 1 {
            if let Some(pos) = self.active_tools.iter().position(|&t| t == id) {
                if pos != 0 {
                    self.active_tools.remove(pos);
                    self.active_tools.push_front(id);
                }
                return false;
            }
        }

        self.set_active_state(Some(id));
        let tool = self.states[&id].tool.clone();
        tool.reset(ResetReason::Run);
        self.active_tools.push_front(id);
        true
    }

    // -- actions ------------------------------------------------------------
    /// `RunAction( name )` — returns `true` if the action was found (mirrors the
    /// C++ `RunAction(std::string)` return value; use [`Self::run_action_ref`]
    /// for the handled result).
    pub fn run_action(&mut self, name: &str) -> bool {
        self.do_run_action_by_name(name, true, AnyValue::empty(), None)
    }
    pub fn run_action_with(&mut self, name: &str, param: AnyValue) -> bool {
        self.do_run_action_by_name(name, true, param, None)
    }
    /// `RunAction( TOOL_ACTION& )` — returns the handled result.
    pub fn run_action_ref(&mut self, action: &ToolAction) -> bool {
        self.do_run_action(action, true, AnyValue::empty(), None, false)
    }
    pub fn run_action_ref_with(&mut self, action: &ToolAction, param: AnyValue) -> bool {
        self.do_run_action(action, true, param, None, false)
    }
    /// `RunSynchronousAction( action, commit, param )`.
    pub fn run_synchronous_action(
        &mut self,
        action: &ToolAction,
        commit: CommitSlot,
        param: AnyValue,
    ) -> bool {
        self.do_run_action(action, true, param, Some(commit), false)
    }
    /// `PostAction( name )`.
    pub fn post_action(&mut self, name: &str) -> bool {
        self.do_run_action_by_name(name, false, AnyValue::empty(), None)
    }
    pub fn post_action_with(&mut self, name: &str, param: AnyValue) -> bool {
        self.do_run_action_by_name(name, false, param, None)
    }
    pub fn post_action_ref(&mut self, action: &ToolAction) {
        self.do_run_action(action, false, AnyValue::empty(), None, false);
    }

    fn do_run_action_by_name(
        &mut self,
        name: &str,
        now: bool,
        param: AnyValue,
        commit: Option<CommitSlot>,
    ) -> bool {
        let action = match self.action_mgr.find_action(name) {
            Some(a) => a.clone(),
            None => {
                debug_assert!(false, "Could not find action {name}");
                return false;
            }
        };
        self.do_run_action(&action, now, param, commit, false);
        true
    }

    /// `doRunAction( TOOL_ACTION&, now, param, commit )`.
    fn do_run_action(
        &mut self,
        action: &ToolAction,
        now: bool,
        param: AnyValue,
        commit: Option<CommitSlot>,
        from_api: bool,
    ) -> bool {
        if self.shutting_down {
            return true;
        }

        let mut retval = false;
        let mut event = action.make_event();

        if event.category() == TC_COMMAND {
            event.set_mouse_position(self.hotkey_pos.unwrap_or(self.cursor_position));
        }
        if param.has_value() {
            event.set_parameter_any(param);
        }

        if now {
            let current = self.active_state;

            if let Some(commit) = commit {
                // An event with a commit must be run synchronously.  We
                // initialise the state to FINISHED so a tool that doesn't run an
                // event loop won't hang (the C++ busy-loop is unnecessary here:
                // the executor is single-threaded, so the tool has already
                // finished or parked by the time processEvent returns).
                let sync = Rc::new(Cell::new(SyncState::Finished));
                event.set_synchronous(sync.clone());
                event.set_commit(commit);
                self.process_event_internal(&event);
                retval = sync.get() != SyncState::Cancelled;
            } else {
                retval = self.process_event_internal(&event);
            }

            self.set_active_state(current);
        } else {
            if let Some(commit) = commit {
                debug_assert!(from_api, "Deferred actions can't guarantee COMMIT lifetime");
                event.set_commit(commit);
            }
            self.post_event(event);
        }

        retval
    }

    fn run_action_by_id(&mut self, id: i32) -> bool {
        match self.action_mgr.get_action(id).cloned() {
            Some(action) => self.do_run_action(&action, true, AnyValue::empty(), None, false),
            None => false,
        }
    }

    // -- events -------------------------------------------------------------
    /// `PostEvent`.
    pub fn post_event(&mut self, event: ToolEvent) {
        // Don't let inter-frame simulator commands stack up.
        if event.is_simulator()
            && !self.event_queue.is_empty()
            && self.event_queue.back().map(|e| e.is_simulator()).unwrap_or(false)
        {
            self.event_queue.pop_back();
        }
        self.event_queue.push_back(event);
    }

    /// `ProcessEvent`.
    pub fn process_event(&mut self, event: &ToolEvent) -> bool {
        if self.shutting_down {
            return true;
        }

        let handled = self.process_event_internal(event);

        if let Some(active) = self.get_current_tool_state_id() {
            self.set_active_state(Some(active));
        }

        handled
    }

    /// `CancelTool`.
    pub fn cancel_tool(&mut self) {
        let evt = ToolEvent::category_action(TC_COMMAND, TA_CANCEL_TOOL);
        self.process_event_internal(&evt);
    }

    /// `DeactivateTool`.
    pub fn deactivate_tool(&mut self) {
        let evt = ToolEvent::category_action(TC_COMMAND, TA_CANCEL_TOOL);
        self.process_event_internal(&evt);
    }

    /// `PrimeTool`.
    pub fn prime_tool(&mut self, position: Vec2) {
        let mut evt = ToolEvent::with_param_int(
            TC_MOUSE,
            TA_PRIME,
            crate::tool_event::BUT_LEFT as i32,
            ToolActionScope::Global,
        );
        evt.set_mouse_position(position);
        self.post_event(evt);
    }

    /// `DispatchHotKey`.
    pub fn dispatch_hot_key(&mut self, event: &ToolEvent) -> bool {
        if event.action() == TA_KEY_PRESSED {
            let hotkey = (event.modifier(MD_MODIFIER_MASK) as i32) | event.key_code();
            return self.run_hotkey(hotkey);
        }
        false
    }

    /// `ACTION_MANAGER::RunHotKey` (implemented here because it needs the tool
    /// stack + selection).
    fn run_hotkey(&mut self, hotkey: i32) -> bool {
        let actions = self.action_mgr.actions_for_hotkey(hotkey);
        if actions.is_empty() {
            return false;
        }

        // Choose the context action on the highest-priority active tool; else
        // collect the global actions.
        let mut highest_priority = -1;
        let mut context: Option<i32> = None;
        let mut globals: Vec<i32> = Vec::new();

        for aid in &actions {
            let (scope, tool_name) = {
                let action = self.action_mgr.get_action(*aid).unwrap();
                (action.get_scope(), action.get_tool_name())
            };

            if scope == ToolActionScope::Global {
                globals.push(*aid);
                continue;
            }

            if let Some(tool_id) = self.find_tool_by_name(&tool_name) {
                let priority = self.get_priority(tool_id);
                if priority >= 0 && priority > highest_priority {
                    highest_priority = priority;
                    context = Some(*aid);
                }
            }
        }

        let sel = self.selection.clone();

        if let Some(ctx_id) = context {
            let run = match self.action_mgr.get_condition(ctx_id) {
                Some(cond) => {
                    let enable = cond.enable.clone();
                    enable(&sel)
                }
                None => true,
            };
            if run {
                return self.run_action_by_id(ctx_id);
            }
        } else if !globals.is_empty() {
            for aid in globals {
                let run = match self.action_mgr.get_condition(aid) {
                    Some(cond) => {
                        let enable = cond.enable.clone();
                        enable(&sel)
                    }
                    None => true,
                };
                if run && self.run_action_by_id(aid) {
                    return true;
                }
            }
        }

        false
    }

    /// `processEvent`.
    fn process_event_internal(&mut self, event: &ToolEvent) -> bool {
        // Capture the cursor position from a keypress so hotkey-triggered
        // actions use the position at keypress time (scoped restore mirrors the
        // C++ SCOPED_SET_RESET guard).
        let prev_hotkey_pos = self.hotkey_pos;
        if event.has_position() && event.action() == TA_KEY_PRESSED {
            self.hotkey_pos = Some(event.position());
        }

        let mut handled = self.dispatch_hot_key(event);

        if !handled {
            let mut mod_event = event.clone();

            // Only immediate actions get the position; otherwise clear for tool
            // activation.
            if !self.do_immediate_actions {
                let cmd = mod_event.command_str().to_string();
                let cur = self.current_tool_name();
                if !cmd.is_empty()
                    && cur.as_deref() != Some(cmd.as_str())
                    && !mod_event.force_immediate()
                {
                    mod_event.set_has_position(false);
                }
            }

            handled |= self.dispatch_internal(&mut mod_event);
            handled |= self.dispatch_activation(&mod_event);

            // (Context menus are UI-only and omitted — see COVERAGE.md.)

            // Dispatch any remaining events in the queue.
            while let Some(queued) = self.event_queue.pop_front() {
                self.process_event_internal(&queued);
            }
        }

        self.hotkey_pos = prev_hotkey_pos;
        handled
    }

    /// `dispatchActivation`.
    fn dispatch_activation(&mut self, event: &ToolEvent) -> bool {
        if event.is_activate() {
            if let Some(id) = self.name_index.get(event.command_str()).copied() {
                self.run_tool(id);
                return true;
            }
        }
        false
    }

    /// `dispatchInternal`.
    fn dispatch_internal(&mut self, event: &mut ToolEvent) -> bool {
        let mut handled = false;

        // --- 1. wake pendingWait tools on the active stack ------------------
        let active_ids: Vec<ToolId> = self.active_tools.iter().copied().collect();
        for id in active_ids {
            // Forward choice-menu events only to the menu owner.
            if event.is_choice_menu() && id != self.menu_owner {
                continue;
            }

            let should_wake = match self.states.get(&id) {
                Some(st) => {
                    st.cofunc.is_some()
                        && st.pending_wait
                        && st.wait_events.matches(event).is_some()
                }
                None => false,
            };
            if !should_wake {
                continue;
            }

            if event.first_responder().is_none() {
                event.set_first_responder(id);
            }

            {
                let st = self.states.get_mut(&id).unwrap();
                st.wakeup_event = event.clone();
                st.pending_wait = false;
                st.wait_events.clear();
            }

            self.set_active_state(Some(id));

            let ended = {
                let st = self.states.get_mut(&id).unwrap();
                let still_running = st.cofunc.as_mut().unwrap().resume(Some(event.clone()));
                !still_running
            };
            self.after_step(id);

            if ended {
                self.finish_tool(id);
            }

            // If the tool did not request the event be passed on, we're done.
            let pass = self
                .states
                .get(&id)
                .map(|st| st.wakeup_event.pass_event())
                .unwrap_or(true);
            if !pass {
                return true;
            }
        }

        // --- 2. transitions across ALL registered tools (registration order) -
        for id in self.tool_order.clone() {
            let matched = match self.states.get(&id) {
                Some(st) => st
                    .transitions
                    .iter()
                    .position(|(cond, _)| cond.matches(event).is_some()),
                None => None,
            };
            let Some(idx) = matched else {
                continue;
            };

            if event.first_responder().is_none() {
                event.set_first_responder(id);
            }

            let factory = self.states[&id].transitions[idx].1.clone();

            // If there is already a running coroutine, push the state (carrying
            // the current view-control settings across).
            if self.states[&id].cofunc.is_some() {
                let st = self.states.get_mut(&id).unwrap();
                let vc = st.vc_settings.clone();
                st.push();
                st.vc_settings = vc;
            }

            let coro = Coroutine::new(&factory, id, event.clone());
            {
                let st = self.states.get_mut(&id).unwrap();
                st.cofunc = Some(coro);
                st.idle = false;
                st.initial_event = event.clone();
            }
            self.set_active_state(Some(id));

            let still_running = {
                let st = self.states.get_mut(&id).unwrap();
                st.cofunc.as_mut().unwrap().call()
            };
            self.after_step(id);
            handled = true;

            if !still_running {
                self.finish_tool(id);
            }

            // Only the first tool gets the event, unless it's a message.
            if event.category() != TC_MESSAGE {
                break;
            }
        }

        handled
    }

    /// After a coroutine `call`/`resume`, transfer its wait request into the
    /// tool state and drain its deferred manager requests.
    fn after_step(&mut self, id: ToolId) {
        let (wait_req, outbox) = match self.states.get(&id) {
            Some(st) => match st.cofunc.as_ref() {
                Some(coro) => (coro.take_wait_request(), coro.drain_outbox()),
                None => (None, Vec::new()),
            },
            None => (None, Vec::new()),
        };

        if let Some(list) = wait_req {
            if let Some(st) = self.states.get_mut(&id) {
                st.pending_wait = true;
                st.wait_events = list;
            }
        }

        for out in outbox {
            match out {
                Outbound::PostEvent(e) => self.post_event(e),
                Outbound::PostAction { name, param } => {
                    self.do_run_action_by_name(&name, false, param, None);
                }
            }
        }
    }

    /// `finishTool`.
    fn finish_tool(&mut self, id: ToolId) {
        let restored = self.states.get_mut(&id).map(|st| st.pop()).unwrap_or(false);

        if !restored {
            if let Some(pos) = self.active_tools.iter().position(|&t| t == id) {
                self.active_tools.remove(pos);
            }
            if let Some(st) = self.states.get_mut(&id) {
                st.idle = true;
            }
        }

        if self.active_state == Some(id) {
            self.set_active_state(None);
        }
    }

    /// `setActiveState` — save the outgoing tool's view-controls and apply the
    /// incoming tool's.
    fn set_active_state(&mut self, new_state: Option<ToolId>) {
        if let Some(prev) = self.active_state {
            let cur_vc = self.current_vc.clone();
            if let Some(st) = self.states.get_mut(&prev) {
                st.vc_settings = cur_vc;
            }
        }

        self.active_state = new_state;

        if let Some(cur) = new_state {
            if let Some(st) = self.states.get(&cur) {
                self.current_vc = st.vc_settings.clone();
            }
        }
    }

    // -- shutdown -----------------------------------------------------------
    /// `ShutdownAllTools`.
    pub fn shutdown_all_tools(&mut self) {
        self.shutting_down = true;

        let tmp: Vec<ToolId> = self.active_tools.iter().copied().collect();
        for &id in &tmp {
            if let Some(st) = self.states.get_mut(&id) {
                st.shutdown = true;
            }
        }
        for id in tmp {
            self.shutdown_tool(id);
        }
    }

    /// `ShutdownTool( id )`.
    pub fn shutdown_tool(&mut self, id: ToolId) {
        if !self.is_active(id) {
            return;
        }

        let pending = self.states.get(&id).map(|st| st.pending_wait).unwrap_or(false);
        if !pending {
            return;
        }

        {
            let st = self.states.get_mut(&id).unwrap();
            st.shutdown = true;
            st.pending_wait = false;
            st.wait_events.clear();
        }

        if self.states[&id].cofunc.is_some() {
            self.set_active_state(Some(id));
            let ended = {
                let st = self.states.get_mut(&id).unwrap();
                let still_running = st.cofunc.as_mut().unwrap().resume(None);
                !still_running
            };
            self.after_step(id);
            if ended {
                self.finish_tool(id);
            }
        }
    }
    pub fn shutdown_tool_by_name(&mut self, name: &str) {
        if let Some(id) = self.name_index.get(name).copied() {
            self.shutdown_tool(id);
        }
    }
}
