//! Port of `include/tool/tool_event.h` + `common/tool/tool_event.cpp`.
//!
//! `TOOL_EVENT` / `TOOL_EVENT_LIST` — the GUI-independent event model:
//! categories, action bits, mouse buttons, modifiers, world positions, the
//! typed parameter, the commit + synchronous-state slots, and the complete
//! predicate set including `Matches` (ported bug-for-bug, including the two
//! `BUGFIX` branches).
//!
//! The C++ flag enums are kept as prefixed `u32` constants (`TC_`/`TA_`/`BUT_`/
//! `MD_`) so a reviewer can map them 1:1 against the header.

use std::cell::Cell;
use std::rc::Rc;

use crate::any::AnyValue;
use crate::commit::CommitSlot;
use crate::tool_action::{ToolAction, ToolActionGroup, ToolActionScope};
use crate::tool_base::ToolId;
use crate::vec2::Vec2;

// ---------------------------------------------------------------------------
// TOOL_EVENT_CATEGORY
// ---------------------------------------------------------------------------
pub const TC_NONE: u32 = 0x00;
pub const TC_MOUSE: u32 = 0x01;
pub const TC_KEYBOARD: u32 = 0x02;
pub const TC_COMMAND: u32 = 0x04;
pub const TC_MESSAGE: u32 = 0x08;
pub const TC_VIEW: u32 = 0x10;
pub const TC_ANY: u32 = 0xffff_ffff;

// ---------------------------------------------------------------------------
// TOOL_ACTIONS
// ---------------------------------------------------------------------------
pub const TA_NONE: u32 = 0x0000;
pub const TA_MOUSE_CLICK: u32 = 0x0001;
pub const TA_MOUSE_DBLCLICK: u32 = 0x0002;
pub const TA_MOUSE_UP: u32 = 0x0004;
pub const TA_MOUSE_DOWN: u32 = 0x0008;
pub const TA_MOUSE_DRAG: u32 = 0x0010;
pub const TA_MOUSE_MOTION: u32 = 0x0020;
pub const TA_MOUSE_WHEEL: u32 = 0x0040;
pub const TA_MOUSE: u32 = 0x007f;

pub const TA_KEY_PRESSED: u32 = 0x0080;
pub const TA_KEYBOARD: u32 = TA_KEY_PRESSED;

pub const TA_VIEW_REFRESH: u32 = 0x0100;
pub const TA_VIEW_ZOOM: u32 = 0x0200;
pub const TA_VIEW_PAN: u32 = 0x0400;
pub const TA_VIEW_DIRTY: u32 = 0x0800;
pub const TA_VIEW: u32 = 0x0f00;

pub const TA_CHANGE_LAYER: u32 = 0x1000;
pub const TA_CANCEL_TOOL: u32 = 0x2000;
pub const TA_CHOICE_MENU_UPDATE: u32 = 0x4000;
pub const TA_CHOICE_MENU_CHOICE: u32 = 0x8000;
pub const TA_CHOICE_MENU_CLOSED: u32 = 0x1_0000;
pub const TA_CHOICE_MENU: u32 = TA_CHOICE_MENU_UPDATE | TA_CHOICE_MENU_CHOICE | TA_CHOICE_MENU_CLOSED;
pub const TA_UNDO_REDO_PRE: u32 = 0x2_0000;
pub const TA_UNDO_REDO_POST: u32 = 0x4_0000;
pub const TA_ACTION: u32 = 0x8_0000;
pub const TA_ACTIVATE: u32 = 0x10_0000;
pub const TA_REACTIVATE: u32 = 0x20_0000;
pub const TA_MODEL_CHANGE: u32 = 0x40_0000;
pub const TA_PRIME: u32 = 0x80_0001;
pub const TA_ANY: u32 = 0xffff_ffff;

// ---------------------------------------------------------------------------
// TOOL_MOUSE_BUTTONS
// ---------------------------------------------------------------------------
pub const BUT_NONE: u32 = 0x0;
pub const BUT_LEFT: u32 = 0x1;
pub const BUT_RIGHT: u32 = 0x2;
pub const BUT_MIDDLE: u32 = 0x4;
pub const BUT_AUX1: u32 = 0x8;
pub const BUT_AUX2: u32 = 0x10;
pub const BUT_BUTTON_MASK: u32 = BUT_LEFT | BUT_RIGHT | BUT_MIDDLE | BUT_AUX1 | BUT_AUX2;
pub const BUT_ANY: u32 = 0xffff_ffff;

// ---------------------------------------------------------------------------
// TOOL_MODIFIERS
// ---------------------------------------------------------------------------
pub const MD_SHIFT: u32 = 0x1000;
pub const MD_CTRL: u32 = 0x2000;
pub const MD_ALT: u32 = 0x4000;
pub const MD_SUPER: u32 = 0x8000;
pub const MD_META: u32 = 0x1_0000;
pub const MD_ALTGR: u32 = 0x2_0000;
pub const MD_MODIFIER_MASK: u32 = MD_SHIFT | MD_CTRL | MD_ALT | MD_SUPER | MD_META | MD_ALTGR;

/// `CONTEXT_MENU_TRIGGER`.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum ContextMenuTrigger {
    Button,
    Now,
    Off,
}

/// `SYNCRONOUS_TOOL_STATE` (sic — spelling matches KiCad).
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum SyncState {
    Running,
    Finished,
    Cancelled,
}

/// The well-known action name compared by `IsCancelInteractive`
/// (`ACTIONS::cancelInteractive`, `common/tool/actions.cpp`).
pub const CANCEL_INTERACTIVE_NAME: &str = "common.Interactive.cancel";
/// `ACTIONS::activatePointEditor` name (referenced by `IsPointEditor`).
pub const ACTIVATE_POINT_EDITOR_NAME: &str = "common.Control.activatePointEditor";

/// Generic, UI-independent tool event (`TOOL_EVENT`).
#[derive(Clone)]
pub struct ToolEvent {
    category: u32,
    actions: u32,
    scope: ToolActionScope,
    pass_event: bool,
    has_position: bool,
    force_immediate: bool,
    action_group: Option<ToolActionGroup>,
    reactivate: bool,
    mouse_delta: Vec2,
    mouse_pos: Vec2,
    mouse_drag_origin: Vec2,
    mouse_buttons: u32,
    key_code: i32,
    modifiers: u32,
    synchronous_state: Option<Rc<Cell<SyncState>>>,
    commit: Option<CommitSlot>,
    param: AnyValue,
    first_responder: Option<ToolId>,
    command_id: Option<i32>,
    command_str: String,
}

impl Default for ToolEvent {
    fn default() -> Self {
        ToolEvent::category_action(TC_NONE, TA_NONE)
    }
}

impl ToolEvent {
    fn base(category: u32, actions: u32, scope: ToolActionScope) -> Self {
        let mut e = ToolEvent {
            category,
            actions,
            scope,
            pass_event: false,
            has_position: false,
            force_immediate: false,
            action_group: None,
            reactivate: false,
            mouse_delta: Vec2::ZERO,
            mouse_pos: Vec2::ZERO,
            mouse_drag_origin: Vec2::ZERO,
            mouse_buttons: 0,
            key_code: 0,
            modifiers: 0,
            synchronous_state: None,
            commit: None,
            param: AnyValue::empty(),
            first_responder: None,
            command_id: None,
            command_str: String::new(),
        };
        e.init();
        e
    }

    /// `TOOL_EVENT( category, action, scope = AS_GLOBAL )`.
    pub fn category_action(category: u32, actions: u32) -> Self {
        ToolEvent::base(category, actions, ToolActionScope::Global)
    }

    /// `TOOL_EVENT( category, action, int aExtraParam, scope )`.
    pub fn with_param_int(
        category: u32,
        actions: u32,
        extra: i32,
        scope: ToolActionScope,
    ) -> Self {
        let mut e = ToolEvent {
            category,
            actions,
            scope,
            pass_event: false,
            has_position: false,
            force_immediate: false,
            action_group: None,
            reactivate: false,
            mouse_delta: Vec2::ZERO,
            mouse_pos: Vec2::ZERO,
            mouse_drag_origin: Vec2::ZERO,
            mouse_buttons: 0,
            key_code: 0,
            modifiers: 0,
            synchronous_state: None,
            commit: None,
            param: AnyValue::empty(),
            first_responder: None,
            command_id: None,
            command_str: String::new(),
        };

        let extra_u = extra as u32;
        if category == TC_MOUSE {
            e.mouse_buttons = extra_u & BUT_BUTTON_MASK;
        } else if category == TC_KEYBOARD {
            e.key_code = (extra_u & !MD_MODIFIER_MASK) as i32;
        } else if category == TC_COMMAND {
            e.command_id = Some(extra);
        }

        if (category & (TC_MOUSE | TC_KEYBOARD)) != 0 {
            e.modifiers = extra_u & MD_MODIFIER_MASK;
        }

        e.init();
        e
    }

    /// `TOOL_EVENT( category, action, const std::string&, scope )`.
    pub fn with_command(
        category: u32,
        actions: u32,
        extra: &str,
        scope: ToolActionScope,
    ) -> Self {
        let mut e = ToolEvent {
            category,
            actions,
            scope,
            pass_event: false,
            has_position: false,
            force_immediate: false,
            action_group: None,
            reactivate: false,
            mouse_delta: Vec2::ZERO,
            mouse_pos: Vec2::ZERO,
            mouse_drag_origin: Vec2::ZERO,
            mouse_buttons: 0,
            key_code: 0,
            modifiers: 0,
            synchronous_state: None,
            commit: None,
            param: AnyValue::empty(),
            first_responder: None,
            command_id: None,
            command_str: String::new(),
        };
        if category == TC_COMMAND || category == TC_MESSAGE {
            e.command_str = extra.to_string();
        }
        e.init();
        e
    }

    /// `TOOL_EVENT::init()`.
    fn init(&mut self) {
        // By default only MESSAGEs and Cancels/Activates are passed to multiple recipients.
        self.pass_event =
            self.category == TC_MESSAGE || self.is_cancel_interactive() || self.is_activate();

        self.has_position = self.category == TC_MOUSE || self.category == TC_COMMAND;

        // Cancel tool doesn't contain a position.
        if self.is_cancel() {
            self.has_position = false;
        }

        self.force_immediate = false;
        self.reactivate = false;
    }

    // -- basic accessors ----------------------------------------------------
    pub fn category(&self) -> u32 {
        self.category
    }
    pub fn action(&self) -> u32 {
        self.actions
    }
    pub fn scope(&self) -> ToolActionScope {
        self.scope
    }
    pub fn pass_event(&self) -> bool {
        self.pass_event
    }
    pub fn set_pass_event(&mut self, pass: bool) {
        self.pass_event = pass;
    }
    pub fn has_position(&self) -> bool {
        self.has_position
    }
    pub fn set_has_position(&mut self, has: bool) {
        self.has_position = has;
    }
    pub fn force_immediate(&self) -> bool {
        self.force_immediate
    }
    pub fn set_force_immediate(&mut self, v: bool) {
        self.force_immediate = v;
    }
    pub fn first_responder(&self) -> Option<ToolId> {
        self.first_responder
    }
    pub fn set_first_responder(&mut self, tool: ToolId) {
        self.first_responder = Some(tool);
    }
    pub fn is_reactivate(&self) -> bool {
        self.reactivate
    }
    pub fn set_reactivate(&mut self, v: bool) {
        self.reactivate = v;
    }

    pub fn set_synchronous(&mut self, state: Rc<Cell<SyncState>>) {
        self.synchronous_state = Some(state);
    }
    pub fn synchronous_state(&self) -> Option<&Rc<Cell<SyncState>>> {
        self.synchronous_state.as_ref()
    }
    /// Convenience used by tool handlers to report their synchronous state.
    pub fn set_synchronous_result(&self, state: SyncState) {
        if let Some(cell) = &self.synchronous_state {
            cell.set(state);
        }
    }

    pub fn set_commit(&mut self, commit: CommitSlot) {
        self.commit = Some(commit);
    }
    pub fn commit(&self) -> Option<&CommitSlot> {
        self.commit.as_ref()
    }

    /// `returnCheckedPosition` — return the position, or `(0,0)` if the event
    /// has no valid position (library code never panics).
    fn return_checked_position(&self, pos: Vec2) -> Vec2 {
        if self.has_position {
            pos
        } else {
            Vec2::ZERO
        }
    }
    pub fn delta(&self) -> Vec2 {
        self.return_checked_position(self.mouse_delta)
    }
    pub fn position(&self) -> Vec2 {
        self.return_checked_position(self.mouse_pos)
    }
    pub fn drag_origin(&self) -> Vec2 {
        self.return_checked_position(self.mouse_drag_origin)
    }
    pub fn buttons(&self) -> u32 {
        debug_assert!(self.category == TC_MOUSE);
        self.mouse_buttons
    }

    pub(crate) fn set_mouse_drag_origin(&mut self, p: Vec2) {
        self.mouse_drag_origin = p;
    }
    pub(crate) fn set_mouse_delta(&mut self, p: Vec2) {
        self.mouse_delta = p;
    }

    // -- mouse / key predicates --------------------------------------------
    fn buttons_match(&self, mask: u32) -> bool {
        (self.mouse_buttons & mask) == self.mouse_buttons
    }
    pub fn is_click(&self, button_mask: u32) -> bool {
        (self.actions & TA_MOUSE_CLICK) != 0 && self.buttons_match(button_mask)
    }
    pub fn is_dbl_click(&self, button_mask: u32) -> bool {
        self.actions == TA_MOUSE_DBLCLICK && self.buttons_match(button_mask)
    }
    pub fn is_drag(&self, button_mask: u32) -> bool {
        self.actions == TA_MOUSE_DRAG && self.buttons_match(button_mask)
    }
    pub fn is_mouse_down(&self, button_mask: u32) -> bool {
        self.actions == TA_MOUSE_DOWN && self.buttons_match(button_mask)
    }
    pub fn is_mouse_up(&self, button_mask: u32) -> bool {
        self.actions == TA_MOUSE_UP && self.buttons_match(button_mask)
    }
    pub fn is_motion(&self) -> bool {
        self.actions == TA_MOUSE_MOTION
    }
    pub fn is_mouse_action(&self) -> bool {
        (self.actions & TA_MOUSE) != 0
    }
    pub fn is_cancel(&self) -> bool {
        self.actions == TA_CANCEL_TOOL
    }
    pub fn is_activate(&self) -> bool {
        self.actions == TA_ACTIVATE
    }
    pub fn is_undo_redo(&self) -> bool {
        (self.actions & (TA_UNDO_REDO_PRE | TA_UNDO_REDO_POST)) != 0
    }
    pub fn is_choice_menu(&self) -> bool {
        (self.actions & TA_CHOICE_MENU) != 0
    }
    pub fn is_prime(&self) -> bool {
        self.actions == TA_PRIME
    }
    pub fn modifier(&self, mask: u32) -> u32 {
        self.modifiers & mask
    }
    pub fn disable_grid_snapping(&self) -> bool {
        self.modifier(MD_CTRL) != 0
    }
    pub fn key_code(&self) -> i32 {
        self.key_code
    }
    pub fn is_key_pressed(&self) -> bool {
        self.actions == TA_KEY_PRESSED
    }

    /// `TOOL_EVENT::Matches` — ported exactly, including both `BUGFIX` branches.
    pub fn matches(&self, other: &ToolEvent) -> bool {
        if (self.category & other.category) == 0 {
            return false;
        }

        if self.category == TC_COMMAND || self.category == TC_MESSAGE {
            if !self.command_str.is_empty() && !other.command_str.is_empty() {
                return self.command_str == other.command_str;
            }

            if self.command_id.is_some() && other.command_id.is_some() {
                return self.command_id == other.command_id;
            }
        }

        // BUGFIX: TA_ANY should match EVERYTHING, even TA_NONE (for TC_MESSAGE)
        if self.actions == TA_ANY && other.actions == TA_NONE && other.category == TC_MESSAGE {
            return true;
        }

        // BUGFIX: This check must happen after the TC_COMMAND check because otherwise events of
        // the form { TC_COMMAND, TA_NONE } will be incorrectly skipped.
        if (self.actions & other.actions) == 0 {
            return false;
        }

        true
    }

    /// `IsAction` — true if this event was issued by activating `action`.
    pub fn is_action(&self, action: &ToolAction) -> bool {
        self.matches(&action.make_event())
    }

    /// `IsCancelInteractive`.
    ///
    /// The C++ also compares the command id against
    /// `ACTIONS::cancelInteractive.GetId()`; that id is only assigned once the
    /// action is registered, so in the free-standing event we match on the
    /// command string and `TA_CANCEL_TOOL` (documented in COVERAGE.md).
    pub fn is_cancel_interactive(&self) -> bool {
        self.command_str == CANCEL_INTERACTIVE_NAME || self.actions == TA_CANCEL_TOOL
    }

    /// `IsSelectionEvent`.
    pub fn is_selection_event(&self) -> bool {
        self.matches(&events::cleared())
            || self.matches(&events::unselected())
            || self.matches(&events::selected())
            || self.matches(&events::point_selected())
    }
    pub fn is_point_editor(&self) -> bool {
        self.command_str.contains("PointEditor")
    }
    pub fn is_move_tool(&self) -> bool {
        self.command_str.contains("InteractiveMove")
    }
    pub fn is_editor_tool(&self) -> bool {
        self.command_str.contains("InteractiveEdit")
    }
    pub fn is_simulator(&self) -> bool {
        self.command_str.contains("Simulation")
    }

    // -- parameter ----------------------------------------------------------
    pub fn has_parameter(&self) -> bool {
        self.param.has_value()
    }
    /// `Parameter<T>()` — returns `None` on a missing / mismatched type
    /// (the C++ asserts; library code never panics).
    pub fn parameter<T: std::any::Any + Clone + 'static>(&self) -> Option<T> {
        self.param.get::<T>()
    }
    pub fn set_parameter<T: std::any::Any + 'static>(&mut self, param: T) {
        self.param = AnyValue::new(param);
    }
    pub(crate) fn set_parameter_any(&mut self, param: AnyValue) {
        self.param = param;
    }
    pub fn get_command_id(&self) -> Option<i32> {
        self.command_id
    }
    pub fn command_str(&self) -> &str {
        &self.command_str
    }
    pub fn set_mouse_position(&mut self, p: Vec2) {
        self.mouse_pos = p;
    }
    pub fn set_action_group(&mut self, group: ToolActionGroup) {
        self.action_group = Some(group);
    }
    pub fn is_action_in_group(&self, group: &ToolActionGroup) -> bool {
        matches!(&self.action_group, Some(g) if g == group)
    }
    pub fn modifiers(&self) -> u32 {
        self.modifiers
    }

    /// `TOOL_EVENT::Format` — human-readable string for logs/diagnostics.
    pub fn format(&self) -> String {
        let mut ev = String::new();
        ev.push_str("category: ");
        ev.push_str(&flag2string(
            self.category,
            &[
                (TC_MOUSE, "mouse"),
                (TC_KEYBOARD, "keyboard"),
                (TC_COMMAND, "command"),
                (TC_MESSAGE, "message"),
                (TC_VIEW, "view"),
            ],
        ));
        ev.push_str(" action: ");
        ev.push_str(&flag2string(
            self.actions,
            &[
                (TA_MOUSE_CLICK, "click"),
                (TA_MOUSE_DBLCLICK, "double click"),
                (TA_MOUSE_UP, "button-up"),
                (TA_MOUSE_DOWN, "button-down"),
                (TA_MOUSE_DRAG, "drag"),
                (TA_MOUSE_MOTION, "motion"),
                (TA_MOUSE_WHEEL, "wheel"),
                (TA_KEY_PRESSED, "key-pressed"),
                (TA_CANCEL_TOOL, "cancel-tool"),
                (TA_ACTION, "action"),
                (TA_ACTIVATE, "activate"),
            ],
        ));
        if (self.actions & TA_MOUSE) != 0 {
            ev.push_str(" btns: ");
            ev.push_str(&flag2string(
                self.mouse_buttons,
                &[
                    (BUT_LEFT, "left"),
                    (BUT_RIGHT, "right"),
                    (BUT_MIDDLE, "middle"),
                    (BUT_AUX1, "aux1"),
                    (BUT_AUX2, "aux2"),
                ],
            ));
        }
        if (self.actions & TA_KEYBOARD) != 0 {
            ev.push_str(&format!(" key: {}", self.key_code));
        }
        if let Some(id) = self.command_id {
            ev.push_str(&format!(" cmd-id: {id}"));
        }
        ev.push_str(&format!(" cmd-str: {}", self.command_str));
        ev
    }
}

fn flag2string(flag: u32, exps: &[(u32, &str)]) -> String {
    let mut rv = String::new();
    for (f, s) in exps {
        if (f & flag) != 0 {
            rv.push_str(s);
            rv.push(' ');
        }
    }
    rv
}

/// Well-known shared events (`class EVENTS`, `common/tool/actions.cpp`).
pub mod events {
    use super::*;

    pub fn point_selected() -> ToolEvent {
        ToolEvent::with_command(
            TC_MESSAGE,
            TA_ACTION,
            "common.Interactive.pointSelected",
            ToolActionScope::Global,
        )
    }
    pub fn selected() -> ToolEvent {
        ToolEvent::with_command(
            TC_MESSAGE,
            TA_ACTION,
            "common.Interactive.selected",
            ToolActionScope::Global,
        )
    }
    pub fn unselected() -> ToolEvent {
        ToolEvent::with_command(
            TC_MESSAGE,
            TA_ACTION,
            "common.Interactive.unselected",
            ToolActionScope::Global,
        )
    }
    pub fn cleared() -> ToolEvent {
        ToolEvent::with_command(
            TC_MESSAGE,
            TA_ACTION,
            "common.Interactive.cleared",
            ToolActionScope::Global,
        )
    }
}

/// `TOOL_EVENT_LIST` — a list of event patterns with `Matches` semantics and
/// `||`-style concatenation (Rust `|` — see COVERAGE.md).
#[derive(Clone, Default)]
pub struct EventList {
    events: Vec<ToolEvent>,
}

impl EventList {
    pub fn new() -> Self {
        EventList { events: Vec::new() }
    }

    /// A list matching any event (`TOOL_EVENT( TC_ANY, TA_ANY )`), the default
    /// used by `Wait()`/`Go()` when no conditions are given.
    pub fn any() -> Self {
        EventList::from(ToolEvent::category_action(TC_ANY, TA_ANY))
    }

    /// `TOOL_EVENT_LIST::Matches` — return the first pattern in the list that
    /// matches `event`.
    pub fn matches(&self, event: &ToolEvent) -> Option<ToolEvent> {
        self.events.iter().find(|e| e.matches(event)).cloned()
    }

    pub fn add(&mut self, event: ToolEvent) {
        self.events.push(event);
    }
    pub fn len(&self) -> usize {
        self.events.len()
    }
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
    pub fn clear(&mut self) {
        self.events.clear();
    }
    pub fn iter(&self) -> std::slice::Iter<'_, ToolEvent> {
        self.events.iter()
    }
    pub fn format(&self) -> String {
        let mut s = String::new();
        for e in &self.events {
            s.push_str(&e.format());
            s.push(' ');
        }
        s
    }
    /// `Names()` — the command strings of every event in the list.
    pub fn names(&self) -> String {
        let mut s = String::new();
        for e in &self.events {
            s.push_str(&e.command_str);
            s.push(' ');
        }
        s
    }
}

impl From<ToolEvent> for EventList {
    fn from(e: ToolEvent) -> Self {
        EventList { events: vec![e] }
    }
}

// `||` on TOOL_EVENTs/TOOL_EVENT_LISTs cannot be overloaded in Rust; we map the
// C++ `operator||` list-building onto `|` (BitOr).
impl std::ops::BitOr<ToolEvent> for ToolEvent {
    type Output = EventList;
    fn bitor(self, rhs: ToolEvent) -> EventList {
        EventList { events: vec![self, rhs] }
    }
}
impl std::ops::BitOr<EventList> for ToolEvent {
    type Output = EventList;
    fn bitor(self, rhs: EventList) -> EventList {
        // Mirrors `operator||( const TOOL_EVENT&, const TOOL_EVENT_LIST& )`,
        // which copies the list then Adds the single event to the end.
        let mut l = rhs;
        l.add(self);
        l
    }
}
impl std::ops::BitOr<ToolEvent> for EventList {
    type Output = EventList;
    fn bitor(mut self, rhs: ToolEvent) -> EventList {
        self.add(rhs);
        self
    }
}
impl std::ops::BitOr<EventList> for EventList {
    type Output = EventList;
    fn bitor(mut self, rhs: EventList) -> EventList {
        self.events.extend(rhs.events);
        self
    }
}
