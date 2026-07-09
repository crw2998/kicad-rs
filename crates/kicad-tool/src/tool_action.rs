//! Port of `include/tool/tool_action.h` + `common/tool/tool_action.cpp`.
//!
//! `TOOL_ACTION` represents a single user action (dotted name, id, scope,
//! hotkeys, flags, typed parameter, optional group).  `TOOL_ACTION_ARGS` is the
//! static-construction-safe fluent builder (`TowxString`/wx bits dropped — see
//! COVERAGE.md).  Ids and hotkeys are assigned by [`crate::action_manager`],
//! not by a global static list (deviation documented in COVERAGE.md).

use std::sync::atomic::{AtomicI32, Ordering};

use crate::any::AnyValue;
use crate::tool_event::{self, ToolEvent};

/// `TOOL_ACTION_SCOPE`.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum ToolActionScope {
    /// `AS_CONTEXT` — part of a particular tool (e.g. a pop-up menu entry).
    Context = 1,
    /// `AS_ACTIVE` — all active tools.
    Active = 2,
    /// `AS_GLOBAL` — global action (toolbar / main menu / global shortcut).
    Global = 3,
}

/// `TOOL_ACTION_FLAGS` (bitset).
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub struct ToolActionFlags(pub u32);

impl ToolActionFlags {
    pub const NONE: ToolActionFlags = ToolActionFlags(0);
    /// `AF_ACTIVATE` — action activates a tool.
    pub const ACTIVATE: ToolActionFlags = ToolActionFlags(1);
    /// `AF_NOTIFY` — action is a notification (by default passed to all tools).
    pub const NOTIFY: ToolActionFlags = ToolActionFlags(2);

    pub fn contains(self, other: ToolActionFlags) -> bool {
        (self.0 & other.0) != 0
    }
}

/// `TOOLBAR_STATE`.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum ToolbarState {
    Hidden = 0,
    Toggle = 1,
    Cancel = 2,
}

/// `TOOLBAR_STATE_FLAGS` (a 3-bit set).
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub struct ToolbarStateFlags(pub u32);

impl ToolbarStateFlags {
    pub fn set(&mut self, state: ToolbarState) {
        self.0 |= 1 << (state as u32);
    }
    pub fn check(self, state: ToolbarState) -> bool {
        (self.0 & (1 << (state as u32))) != 0
    }
}

static GROUP_IDS: AtomicI32 = AtomicI32::new(0);

/// `TOOL_ACTION_GROUP` — groups actions (and their events) of similar
/// operations.  Equality is by the unique group id (mirrors C++).
#[derive(Clone, Debug)]
pub struct ToolActionGroup {
    group_id: i32,
    name: String,
}

impl ToolActionGroup {
    /// Assign a fresh unique group id (mirrors the `static int groupIDs`
    /// pre-increment in the C++ constructor).
    pub fn new(name: impl Into<String>) -> Self {
        let group_id = GROUP_IDS.fetch_add(1, Ordering::Relaxed) + 1;
        ToolActionGroup { group_id, name: name.into() }
    }

    pub fn group_id(&self) -> i32 {
        self.group_id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl PartialEq for ToolActionGroup {
    fn eq(&self, other: &Self) -> bool {
        self.group_id == other.group_id
    }
}
impl Eq for ToolActionGroup {}

/// `TOOL_ACTION_ARGS` — the incremental, fluent builder for a [`ToolAction`].
#[derive(Default, Clone)]
pub struct ToolActionArgs {
    name: Option<String>,
    friendly_name: Option<String>,
    scope: Option<ToolActionScope>,
    flags: Option<ToolActionFlags>,
    uiid: Option<i32>,
    default_hotkey: Option<i32>,
    default_hotkey_alt: Option<i32>,
    legacy_name: Option<String>,
    menu_text: Option<String>,
    tooltip: Option<String>,
    description: Option<String>,
    icon: Option<u32>,
    group: Option<ToolActionGroup>,
    toolbar_state: Option<ToolbarStateFlags>,
    param: AnyValue,
}

impl ToolActionArgs {
    pub fn new() -> Self {
        Self::default()
    }

    /// `.Name(...)` — required; convention "app.tool.actionName".
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }
    pub fn friendly_name(mut self, name: impl Into<String>) -> Self {
        self.friendly_name = Some(name.into());
        self
    }
    pub fn scope(mut self, scope: ToolActionScope) -> Self {
        self.scope = Some(scope);
        self
    }
    pub fn default_hotkey(mut self, hk: i32) -> Self {
        self.default_hotkey = Some(hk);
        self
    }
    pub fn default_hotkey_alt(mut self, hk: i32) -> Self {
        self.default_hotkey_alt = Some(hk);
        self
    }
    pub fn legacy_hotkey_name(mut self, name: impl Into<String>) -> Self {
        self.legacy_name = Some(name.into());
        self
    }
    pub fn menu_text(mut self, text: impl Into<String>) -> Self {
        self.menu_text = Some(text.into());
        self
    }
    pub fn tooltip(mut self, text: impl Into<String>) -> Self {
        self.tooltip = Some(text.into());
        self
    }
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.description = Some(text.into());
        self
    }
    pub fn icon(mut self, icon: u32) -> Self {
        self.icon = Some(icon);
        self
    }
    pub fn flags(mut self, flags: ToolActionFlags) -> Self {
        self.flags = Some(flags);
        self
    }
    pub fn parameter<T: std::any::Any + 'static>(mut self, param: T) -> Self {
        self.param = AnyValue::new(param);
        self
    }
    pub fn ui_id(mut self, id: i32) -> Self {
        self.uiid = Some(id);
        self
    }
    pub fn group(mut self, group: ToolActionGroup) -> Self {
        self.group = Some(group);
        self
    }
    pub fn toolbar_state(mut self, state: ToolbarState) -> Self {
        let mut flags = ToolbarStateFlags::default();
        flags.set(state);
        self.toolbar_state = Some(flags);
        self
    }
    pub fn toolbar_states(mut self, states: &[ToolbarState]) -> Self {
        let mut flags = ToolbarStateFlags::default();
        for &s in states {
            flags.set(s);
        }
        self.toolbar_state = Some(flags);
        self
    }

    /// Finalize into a [`ToolAction`] (mirrors `TOOL_ACTION(const TOOL_ACTION_ARGS&)`).
    pub fn finish(self) -> ToolAction {
        ToolAction::from_args(self)
    }
}

pub(crate) const ACTION_BASE_UI_ID: i32 = 20000;

/// `TOOL_ACTION` — a single user action.
///
/// `m_id`, `m_hotKey` and `m_hotKeyAlt` are assigned/mutated by the
/// [`crate::action_manager::ActionManager`]; everything else is fixed at build
/// time.
#[derive(Clone, Debug)]
pub struct ToolAction {
    name: String,
    scope: ToolActionScope,
    group: Option<ToolActionGroup>,
    default_hotkey: i32,
    default_hotkey_alt: i32,
    hotkey: i32,
    hotkey_alt: i32,
    legacy_name: String,
    friendly_name: String,
    menu_label: Option<String>,
    tooltip: String,
    description: Option<String>,
    icon: Option<u32>,
    id: i32,
    uiid: Option<i32>,
    toolbar_state: ToolbarStateFlags,
    flags: ToolActionFlags,
    param: AnyValue,
}

impl ToolAction {
    /// Legacy positional constructor (mirrors the second C++ `TOOL_ACTION`
    /// constructor).  Prefer [`ToolActionArgs`].
    pub fn new(name: impl Into<String>, scope: ToolActionScope, default_hotkey: i32) -> Self {
        let name = name.into();
        ToolAction {
            name,
            scope,
            group: None,
            default_hotkey,
            default_hotkey_alt: 0,
            hotkey: default_hotkey,
            hotkey_alt: 0,
            legacy_name: String::new(),
            friendly_name: String::new(),
            menu_label: None,
            tooltip: String::new(),
            description: None,
            icon: None,
            id: -1,
            uiid: None,
            toolbar_state: ToolbarStateFlags::default(),
            flags: ToolActionFlags::NONE,
            param: AnyValue::empty(),
        }
    }

    fn from_args(args: ToolActionArgs) -> ToolAction {
        let name = args.name.clone().unwrap_or_default();
        debug_assert!(!name.is_empty(), "Action name is the only mandatory part");

        let default_hotkey = args.default_hotkey.unwrap_or(0);

        let mut toolbar_state = args.toolbar_state.unwrap_or_default();
        // If there is no icon, then the action should be hidden from the toolbar.
        if args.icon.is_none() {
            toolbar_state.set(ToolbarState::Hidden);
        }

        ToolAction {
            name,
            scope: args.scope.unwrap_or(ToolActionScope::Context),
            group: args.group,
            default_hotkey,
            default_hotkey_alt: args.default_hotkey_alt.unwrap_or(0),
            hotkey: default_hotkey,
            hotkey_alt: 0,
            legacy_name: args.legacy_name.unwrap_or_default(),
            friendly_name: args.friendly_name.unwrap_or_default(),
            menu_label: args.menu_text,
            tooltip: args.tooltip.unwrap_or_default(),
            description: args.description,
            icon: args.icon,
            id: -1,
            uiid: args.uiid,
            toolbar_state,
            flags: args.flags.unwrap_or(ToolActionFlags::NONE),
            param: args.param,
        }
    }

    pub fn get_name(&self) -> &str {
        &self.name
    }
    pub fn get_default_hotkey(&self) -> i32 {
        self.default_hotkey
    }
    pub fn get_default_hotkey_alt(&self) -> i32 {
        self.default_hotkey_alt
    }
    pub fn get_hotkey(&self) -> i32 {
        self.hotkey
    }
    pub fn get_hotkey_alt(&self) -> i32 {
        self.hotkey_alt
    }
    pub fn set_hotkey(&mut self, keycode: i32, keycode_alt: i32) {
        self.hotkey = keycode;
        self.hotkey_alt = keycode_alt;
    }
    pub fn get_id(&self) -> i32 {
        self.id
    }
    pub(crate) fn set_id(&mut self, id: i32) {
        self.id = id;
    }
    pub(crate) fn legacy_name(&self) -> &str {
        &self.legacy_name
    }
    pub(crate) fn reset_hotkey_to_default(&mut self) {
        // C++ `processHotKey` resets only `m_hotKey`, leaving `m_hotKeyAlt`
        // untouched (a latent gap that makes `DefaultHotkeyAlt` unusable at
        // runtime).  We also restore the alt default so both default hotkeys
        // register — documented in COVERAGE.md "Deviations".
        self.hotkey = self.default_hotkey;
        self.hotkey_alt = self.default_hotkey_alt;
    }
    pub fn has_custom_ui_id(&self) -> bool {
        self.uiid.is_some()
    }
    /// `GetUIId()` — custom UI id, or `id + ACTION_BASE_UI_ID`.
    pub fn get_ui_id(&self) -> i32 {
        self.uiid.unwrap_or(self.id + ACTION_BASE_UI_ID)
    }
    pub fn base_ui_id() -> i32 {
        ACTION_BASE_UI_ID
    }
    pub fn get_scope(&self) -> ToolActionScope {
        self.scope
    }
    pub fn get_action_group(&self) -> Option<&ToolActionGroup> {
        self.group.as_ref()
    }
    pub fn get_icon(&self) -> u32 {
        self.icon.unwrap_or(0)
    }
    pub fn check_toolbar_state(&self, state: ToolbarState) -> bool {
        self.toolbar_state.check(state)
    }
    pub fn get_friendly_name(&self) -> &str {
        &self.friendly_name
    }
    /// `GetMenuLabel()` — menu label if set, else the friendly name.
    pub fn get_menu_label(&self) -> &str {
        self.menu_label.as_deref().unwrap_or(&self.friendly_name)
    }
    pub fn get_tooltip(&self) -> &str {
        &self.tooltip
    }
    /// `GetDescription()` — description if set, else the tooltip.
    pub fn get_description(&self) -> &str {
        self.description.as_deref().unwrap_or(&self.tooltip)
    }

    /// `IsActivation()` — action is intended to activate a tool.
    pub fn is_activation(&self) -> bool {
        self.flags.contains(ToolActionFlags::ACTIVATE)
    }
    /// `IsNotification()`.
    pub fn is_notification(&self) -> bool {
        self.flags.contains(ToolActionFlags::NOTIFY)
    }

    /// Typed parameter accessor (`GetParam<T>()`).
    pub fn get_param<T: std::any::Any + Clone + 'static>(&self) -> Option<T> {
        self.param.get::<T>()
    }

    /// `GetToolName()` — the action name stripped of its last dotted component.
    pub fn get_tool_name(&self) -> String {
        let dot_count = self.name.matches('.').count();
        match dot_count {
            0 => {
                debug_assert!(false, "Invalid action name format");
                String::new()
            }
            1 => self.name.clone(),
            2 => match self.name.rfind('.') {
                Some(pos) => self.name[..pos].to_string(),
                None => String::new(),
            },
            _ => {
                debug_assert!(false, "TODO not implemented (>2 dots)");
                String::new()
            }
        }
    }

    /// `MakeEvent()` — the event sent when this action is activated.
    pub fn make_event(&self) -> ToolEvent {
        let mut evt = if self.is_activation() {
            ToolEvent::with_command(
                tool_event::TC_COMMAND,
                tool_event::TA_ACTIVATE,
                &self.name,
                self.scope,
            )
        } else if self.is_notification() {
            ToolEvent::with_command(
                tool_event::TC_MESSAGE,
                tool_event::TA_NONE,
                &self.name,
                self.scope,
            )
        } else {
            ToolEvent::with_command(
                tool_event::TC_COMMAND,
                tool_event::TA_ACTION,
                &self.name,
                self.scope,
            )
        };

        if let Some(group) = &self.group {
            evt.set_action_group(group.clone());
        }
        if self.param.has_value() {
            evt.set_parameter_any(self.param.clone());
        }
        evt
    }
}

impl PartialEq for ToolAction {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
