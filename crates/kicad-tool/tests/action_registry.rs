//! `ACTION_MANAGER` / `TOOL_ACTION` registry semantics + `ACTION_CONDITIONS`.

use kicad_tool::action_manager::SelItemType;
use kicad_tool::tool_event::{TA_ACTION, TA_ACTIVATE, TA_NONE, TC_COMMAND, TC_MESSAGE};
use kicad_tool::{
    cond_and, cond_not, cond_or, ActionConditions, ActionError, ActionManager, Selection,
    SelectionConditions, ToolAction, ToolActionArgs, ToolActionFlags, ToolActionGroup,
    ToolActionScope, ToolbarState,
};

fn action(name: &str) -> ToolAction {
    ToolActionArgs::new().name(name).scope(ToolActionScope::Global).finish()
}

#[test]
fn register_assigns_id_and_indexes_by_name() {
    let mut mgr = ActionManager::new();
    let id = mgr.register_action(action("app.Tool.doThing")).unwrap();
    assert!(id > 0);
    let found = mgr.find_action("app.Tool.doThing").unwrap();
    assert_eq!(found.get_id(), id);
    assert_eq!(found.get_name(), "app.Tool.doThing");
    assert!(mgr.get_action(id).is_some());
}

#[test]
fn ids_are_monotonic() {
    let mut mgr = ActionManager::new();
    let a = mgr.register_action(action("app.Tool.a")).unwrap();
    let b = mgr.register_action(action("app.Tool.b")).unwrap();
    let c = mgr.register_action(action("app.Tool.c")).unwrap();
    assert_eq!(b, a + 1);
    assert_eq!(c, b + 1);
}

#[test]
fn duplicate_name_is_rejected() {
    let mut mgr = ActionManager::new();
    mgr.register_action(action("app.Tool.dup")).unwrap();
    let err = mgr.register_action(action("app.Tool.dup")).unwrap_err();
    assert_eq!(err, ActionError::DuplicateName("app.Tool.dup".into()));
}

#[test]
fn invalid_name_without_dot_is_rejected() {
    let mut mgr = ActionManager::new();
    let err = mgr.register_action(action("nodot")).unwrap_err();
    assert_eq!(err, ActionError::InvalidName("nodot".into()));
}

#[test]
fn make_event_normal_action() {
    let a = action("app.Tool.run");
    let e = a.make_event();
    assert_eq!(e.category(), TC_COMMAND);
    assert_eq!(e.action(), TA_ACTION);
    assert_eq!(e.command_str(), "app.Tool.run");
}

#[test]
fn make_event_activation_action() {
    let a = ToolActionArgs::new()
        .name("app.Tool.activate")
        .flags(ToolActionFlags::ACTIVATE)
        .finish();
    assert!(a.is_activation());
    let e = a.make_event();
    assert_eq!(e.category(), TC_COMMAND);
    assert_eq!(e.action(), TA_ACTIVATE);
    assert!(e.is_activate());
}

#[test]
fn make_event_notification_action() {
    let a = ToolActionArgs::new()
        .name("app.Tool.notify")
        .flags(ToolActionFlags::NOTIFY)
        .finish();
    assert!(a.is_notification());
    let e = a.make_event();
    assert_eq!(e.category(), TC_MESSAGE);
    assert_eq!(e.action(), TA_NONE);
    assert!(e.pass_event());
}

#[test]
fn get_tool_name_dot_logic() {
    assert_eq!(action("app.Tool.action").get_tool_name(), "app.Tool");
    assert_eq!(action("app.Tool").get_tool_name(), "app.Tool");
}

#[test]
fn ui_id_custom_and_computed() {
    let custom = ToolActionArgs::new().name("app.Tool.custom").ui_id(12345).finish();
    assert!(custom.has_custom_ui_id());
    assert_eq!(custom.get_ui_id(), 12345);

    let mut mgr = ActionManager::new();
    let id = mgr.register_action(action("app.Tool.auto")).unwrap();
    let computed = mgr.get_action(id).unwrap();
    assert_eq!(computed.get_ui_id(), id + ToolAction::base_ui_id());
    // Auto-assigned UI ids (>= base) are always recognised.
    assert!(mgr.is_action_ui_id(id + ToolAction::base_ui_id()));
    // A low id that isn't a registered custom id is not an action UI id.
    assert!(!mgr.is_action_ui_id(12345));
    // Once the custom action is registered, its custom id is recognised.
    mgr.register_action(custom).unwrap();
    assert!(mgr.is_action_ui_id(12345));
}

#[test]
fn hotkey_default_and_user_override() {
    let mut mgr = ActionManager::new();
    let id = mgr
        .register_action(
            ToolActionArgs::new()
                .name("app.Tool.hk")
                .default_hotkey(b'A' as i32)
                .finish(),
        )
        .unwrap();

    mgr.update_hotkeys(true);
    assert_eq!(mgr.get_hotkey_for(id), b'A' as i32);

    // User override table takes precedence.
    mgr.set_user_hotkey("app.Tool.hk", b'B' as i32, 0);
    mgr.update_hotkeys(true);
    assert_eq!(mgr.get_hotkey_for(id), b'B' as i32);
}

#[test]
fn default_alt_hotkey_is_applied() {
    let mut mgr = ActionManager::new();
    let id = mgr
        .register_action(
            ToolActionArgs::new()
                .name("app.Tool.alt")
                .default_hotkey(b'A' as i32)
                .default_hotkey_alt(b'B' as i32)
                .finish(),
        )
        .unwrap();
    mgr.update_hotkeys(true);
    let a = mgr.get_action(id).unwrap();
    assert_eq!(a.get_hotkey(), b'A' as i32);
    assert_eq!(a.get_hotkey_alt(), b'B' as i32);
}

#[test]
fn legacy_hotkey_override() {
    let mut mgr = ActionManager::new();
    let id = mgr
        .register_action(
            ToolActionArgs::new()
                .name("app.Tool.legacy")
                .legacy_hotkey_name("OldName")
                .default_hotkey(b'A' as i32)
                .finish(),
        )
        .unwrap();
    mgr.set_legacy_hotkey("OldName", b'C' as i32);
    mgr.update_hotkeys(true);
    assert_eq!(mgr.get_hotkey_for(id), b'C' as i32);
}

#[test]
fn toolbar_hidden_when_no_icon() {
    // No icon -> HIDDEN bit set by the args constructor.
    let no_icon = action("app.Tool.noicon");
    assert!(no_icon.check_toolbar_state(ToolbarState::Hidden));

    let with_icon = ToolActionArgs::new().name("app.Tool.icon").icon(7).finish();
    assert!(!with_icon.check_toolbar_state(ToolbarState::Hidden));
}

#[test]
fn action_group_equality_and_event_carrying() {
    let g1 = ToolActionGroup::new("group-A");
    let g1c = g1.clone();
    let g2 = ToolActionGroup::new("group-B");
    assert_eq!(g1, g1c);
    assert_ne!(g1, g2);

    let a = ToolActionArgs::new().name("app.Tool.grouped").group(g1.clone()).finish();
    let e = a.make_event();
    assert!(e.is_action_in_group(&g1));
    assert!(!e.is_action_in_group(&g2));
}

#[test]
fn typed_parameter_round_trips() {
    let a = ToolActionArgs::new().name("app.Tool.param").parameter(42i64).finish();
    assert_eq!(a.get_param::<i64>(), Some(42));
    assert_eq!(a.get_param::<String>(), None); // wrong type -> None, no panic

    let e = a.make_event();
    assert!(e.has_parameter());
    assert_eq!(e.parameter::<i64>(), Some(42));
}

#[test]
fn action_conditions_defaults() {
    let c = ActionConditions::default();
    let empty = Selection::new();
    let full = Selection::from_types([1, 2]);
    // check defaults to ShowNever, enable/show default to ShowAlways.
    assert!(!(c.check)(&empty));
    assert!((c.enable)(&full));
    assert!((c.show)(&empty));
}

#[test]
fn selection_conditions_and_combinators() {
    let empty = Selection::new();
    let one: Selection = Selection::from_types([9 as SelItemType]);
    let two = Selection::from_types([9, 10]);

    assert!(SelectionConditions::not_empty()(&one));
    assert!(!SelectionConditions::not_empty()(&empty));
    assert!(SelectionConditions::empty()(&empty));
    assert!(SelectionConditions::count(2)(&two));
    assert!(SelectionConditions::more_than(1)(&two));
    assert!(SelectionConditions::has_type(9)(&one));

    let both = cond_and(SelectionConditions::not_empty(), SelectionConditions::count(2));
    assert!(both(&two));
    assert!(!both(&one));

    let either = cond_or(SelectionConditions::empty(), SelectionConditions::count(2));
    assert!(either(&empty));
    assert!(either(&two));
    assert!(!either(&one));

    let inverted = cond_not(SelectionConditions::empty());
    assert!(inverted(&one));
    assert!(!inverted(&empty));
}

#[test]
fn set_and_get_conditions() {
    let mut mgr = ActionManager::new();
    let id = mgr.register_action(action("app.Tool.cond")).unwrap();
    assert!(mgr.get_condition(id).is_none());

    mgr.set_conditions(
        id,
        ActionConditions::new().enable_with(SelectionConditions::not_empty()),
    );
    let cond = mgr.get_condition(id).unwrap();
    assert!((cond.enable)(&Selection::from_types([1])));
    assert!(!(cond.enable)(&Selection::new()));
}
