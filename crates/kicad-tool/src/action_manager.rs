//! Port of `include/tool/action_manager.h` + `common/tool/action_manager.cpp`
//! and the `ACTION_CONDITIONS` / `SELECTION_CONDITION` bits from
//! `include/tool/selection_conditions.h`.
//!
//! [`ActionManager`] registers [`ToolAction`]s (unique dotted names + monotonic
//! ids), indexes them by hotkey, and holds the per-action [`ActionConditions`].
//! The hotkey-config *file* IO (`ReadHotKeyConfig` / `ReadLegacyHotkeyConfig`)
//! is replaced by in-memory user/legacy override tables (documented in
//! COVERAGE.md); everything else is a faithful port, including the hotkey key
//! normalisation and the Shift fall-back in `RunHotKey`'s lookup.

use std::collections::HashMap;
use std::rc::Rc;

use crate::tool_action::ToolAction;
use crate::tool_event::MD_MODIFIER_MASK;

/// Errors from [`ActionManager::register_action`].
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ActionError {
    #[error("action name '{0}' is not valid (must contain a '.')")]
    InvalidName(String),
    #[error("action '{0}' already registered")]
    DuplicateName(String),
}

/// A single selection item, reduced to its type tag (`KICAD_T`).  Enough to
/// drive the selection conditions the framework needs.
pub type SelItemType = i32;

/// `SELECTION` — the current selection the conditions are evaluated against.
#[derive(Clone, Default, Debug)]
pub struct Selection {
    items: Vec<SelItemType>,
}

impl Selection {
    pub fn new() -> Self {
        Selection { items: Vec::new() }
    }
    pub fn from_types(types: impl IntoIterator<Item = SelItemType>) -> Self {
        Selection { items: types.into_iter().collect() }
    }
    pub fn push(&mut self, ty: SelItemType) {
        self.items.push(ty);
    }
    pub fn clear(&mut self) {
        self.items.clear();
    }
    pub fn size(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn contains_type(&self, ty: SelItemType) -> bool {
        self.items.contains(&ty)
    }
}

/// `SELECTION_CONDITION` — a predicate over the current selection.
pub type SelectionCondition = Rc<dyn Fn(&Selection) -> bool>;

/// The stock conditions from `SELECTION_CONDITIONS`.
pub struct SelectionConditions;

impl SelectionConditions {
    /// `ShowAlways`.
    pub fn show_always() -> SelectionCondition {
        Rc::new(|_s| true)
    }
    /// `ShowNever`.
    pub fn show_never() -> SelectionCondition {
        Rc::new(|_s| false)
    }
    /// `NotEmpty`.
    pub fn not_empty() -> SelectionCondition {
        Rc::new(|s: &Selection| !s.is_empty())
    }
    /// `Empty`.
    pub fn empty() -> SelectionCondition {
        Rc::new(|s: &Selection| s.is_empty())
    }
    /// `Count( n )`.
    pub fn count(n: usize) -> SelectionCondition {
        Rc::new(move |s: &Selection| s.size() == n)
    }
    /// `MoreThan( n )`.
    pub fn more_than(n: usize) -> SelectionCondition {
        Rc::new(move |s: &Selection| s.size() > n)
    }
    /// `HasType( t )`.
    pub fn has_type(t: SelItemType) -> SelectionCondition {
        Rc::new(move |s: &Selection| s.contains_type(t))
    }
}

/// `operator&&` on conditions.
pub fn cond_and(a: SelectionCondition, b: SelectionCondition) -> SelectionCondition {
    Rc::new(move |s: &Selection| a(s) && b(s))
}
/// `operator||` on conditions.
pub fn cond_or(a: SelectionCondition, b: SelectionCondition) -> SelectionCondition {
    Rc::new(move |s: &Selection| a(s) || b(s))
}
/// `operator!` on a condition.
pub fn cond_not(a: SelectionCondition) -> SelectionCondition {
    Rc::new(move |s: &Selection| !a(s))
}

/// `ACTION_CONDITIONS` — check / enable / show functors for an action's UI.
#[derive(Clone)]
pub struct ActionConditions {
    /// True if the UI control should be checked (also used for toggle state).
    pub check: SelectionCondition,
    /// True if the UI control should be enabled (gates hotkey execution).
    pub enable: SelectionCondition,
    /// True if the UI control should be shown.
    pub show: SelectionCondition,
}

impl Default for ActionConditions {
    fn default() -> Self {
        ActionConditions {
            check: SelectionConditions::show_never(),
            enable: SelectionConditions::show_always(),
            show: SelectionConditions::show_always(),
        }
    }
}

impl ActionConditions {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn check_with(mut self, c: SelectionCondition) -> Self {
        self.check = c;
        self
    }
    pub fn enable_with(mut self, c: SelectionCondition) -> Self {
        self.enable = c;
        self
    }
    pub fn show_with(mut self, c: SelectionCondition) -> Self {
        self.show = c;
        self
    }
}

/// `ACTION_MANAGER`.
pub struct ActionManager {
    actions: HashMap<i32, ToolAction>,
    name_index: HashMap<String, i32>,
    registration_order: Vec<i32>,
    custom_ui_id_index: HashMap<i32, i32>,
    action_hotkeys: HashMap<i32, Vec<i32>>,
    hotkeys: HashMap<i32, i32>,
    conditions: HashMap<i32, ActionConditions>,
    next_action_id: i32,
    legacy_hotkeys: HashMap<String, i32>,
    user_hotkeys: HashMap<String, (i32, i32)>,
}

impl Default for ActionManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ActionManager {
    pub fn new() -> Self {
        ActionManager {
            actions: HashMap::new(),
            name_index: HashMap::new(),
            registration_order: Vec::new(),
            custom_ui_id_index: HashMap::new(),
            action_hotkeys: HashMap::new(),
            hotkeys: HashMap::new(),
            conditions: HashMap::new(),
            next_action_id: 1,
            legacy_hotkeys: HashMap::new(),
            user_hotkeys: HashMap::new(),
        }
    }

    /// `MakeActionId` — monotonic id generator (starts at 1).
    fn make_action_id(&mut self) -> i32 {
        let id = self.next_action_id;
        self.next_action_id += 1;
        id
    }

    /// `RegisterAction` — assign an id (if unset) and index by name / UI id.
    pub fn register_action(&mut self, mut action: ToolAction) -> Result<i32, ActionError> {
        if !action.get_name().contains('.') {
            return Err(ActionError::InvalidName(action.get_name().to_string()));
        }
        if self.name_index.contains_key(action.get_name()) {
            return Err(ActionError::DuplicateName(action.get_name().to_string()));
        }

        if action.get_id() == -1 {
            let id = self.make_action_id();
            action.set_id(id);
        }
        let id = action.get_id();
        let name = action.get_name().to_string();

        self.name_index.insert(name, id);
        if action.has_custom_ui_id() {
            self.custom_ui_id_index.insert(action.get_ui_id(), id);
        }
        self.registration_order.push(id);
        self.actions.insert(id, action);
        Ok(id)
    }

    pub fn find_action(&self, name: &str) -> Option<&ToolAction> {
        self.name_index.get(name).and_then(|id| self.actions.get(id))
    }
    pub fn get_action(&self, id: i32) -> Option<&ToolAction> {
        self.actions.get(&id)
    }
    pub fn get_actions(&self) -> &HashMap<String, i32> {
        &self.name_index
    }

    /// `IsActionUIId`.
    pub fn is_action_ui_id(&self, id: i32) -> bool {
        if id >= ToolAction::base_ui_id() {
            return true;
        }
        self.custom_ui_id_index.contains_key(&id)
    }

    /// `SetConditions`.
    pub fn set_conditions(&mut self, action_id: i32, conditions: ActionConditions) {
        self.conditions.insert(action_id, conditions);
    }
    /// `GetCondition`.
    pub fn get_condition(&self, action_id: i32) -> Option<&ActionConditions> {
        self.conditions.get(&action_id)
    }

    /// Programmatic analogue of the user hotkey config table.
    pub fn set_user_hotkey(&mut self, action_name: &str, key: i32, alt: i32) {
        self.user_hotkeys.insert(action_name.to_string(), (key, alt));
    }
    /// Programmatic analogue of the legacy hotkey config table.
    pub fn set_legacy_hotkey(&mut self, legacy_name: &str, key: i32) {
        self.legacy_hotkeys.insert(legacy_name.to_string(), key);
    }

    /// `GetHotKey` — the resolved hotkey for an action id, or 0.
    pub fn get_hotkey_for(&self, action_id: i32) -> i32 {
        self.hotkeys.get(&action_id).copied().unwrap_or(0)
    }

    /// `processHotKey` — apply legacy then user overrides over the default.
    fn process_hotkey(&mut self, action_id: i32) {
        let (legacy_name, name) = {
            let action = &self.actions[&action_id];
            (action.legacy_name().to_string(), action.get_name().to_string())
        };

        if let Some(action) = self.actions.get_mut(&action_id) {
            action.reset_hotkey_to_default();
        }

        if !legacy_name.is_empty() {
            if let Some(&k) = self.legacy_hotkeys.get(&legacy_name) {
                if let Some(action) = self.actions.get_mut(&action_id) {
                    action.set_hotkey(k, 0);
                }
            }
        }

        if let Some(&(k1, k2)) = self.user_hotkeys.get(&name) {
            if let Some(action) = self.actions.get_mut(&action_id) {
                action.set_hotkey(k1, k2);
            }
        }
    }

    /// `UpdateHotKeys` — rebuild the hotkey → actions index in registration
    /// order (the C++ iterates a name-keyed map; we use registration order for
    /// deterministic global-action tie-breaking).
    pub fn update_hotkeys(&mut self, full_update: bool) {
        self.action_hotkeys.clear();
        self.hotkeys.clear();

        let order = self.registration_order.clone();
        for id in order {
            if full_update {
                self.process_hotkey(id);
            }

            let (hotkey, alt) = {
                let action = &self.actions[&id];
                (action.get_hotkey(), action.get_hotkey_alt())
            };

            if hotkey > 0 {
                self.action_hotkeys.entry(hotkey).or_default().push(id);
            }
            if alt > 0 {
                self.action_hotkeys.entry(alt).or_default().push(id);
            }
            self.hotkeys.insert(id, hotkey);
        }
    }

    /// The action-id list bound to a raw hotkey, applying the key
    /// normalisation and Shift fall-back from `RunHotKey`.
    pub(crate) fn actions_for_hotkey(&self, hotkey: i32) -> Vec<i32> {
        let mut key = hotkey & !(MD_MODIFIER_MASK as i32);
        let md = hotkey & MD_MODIFIER_MASK as i32;

        // Normalise a..z to A..Z.
        if (b'a' as i32..=b'z' as i32).contains(&key) {
            key = key - (b'a' as i32) + (b'A' as i32);
        }

        if let Some(list) = self.action_hotkeys.get(&(key | md)) {
            return list.clone();
        }

        // Retry without Shift for non-alpha keys.
        let is_alpha = (b'A' as i32..=b'Z' as i32).contains(&key);
        if !is_alpha {
            let no_shift = key | (md & !(crate::tool_event::MD_SHIFT as i32));
            if let Some(list) = self.action_hotkeys.get(&no_shift) {
                return list.clone();
            }
        }

        Vec::new()
    }
}
