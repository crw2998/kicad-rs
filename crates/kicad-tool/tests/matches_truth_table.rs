//! `TOOL_EVENT::Matches` truth table (ported from reading
//! `include/tool/tool_event.h` `Matches`) plus the mouse/key predicate set.

use kicad_tool::tool_event::*;
use kicad_tool::{ToolActionScope, ToolEvent};

fn cat(category: u32, action: u32) -> ToolEvent {
    ToolEvent::category_action(category, action)
}
fn cmd(action: u32, s: &str) -> ToolEvent {
    ToolEvent::with_command(TC_COMMAND, action, s, ToolActionScope::Global)
}
fn msg(action: u32, s: &str) -> ToolEvent {
    ToolEvent::with_command(TC_MESSAGE, action, s, ToolActionScope::Global)
}
fn int_evt(category: u32, action: u32, extra: i32) -> ToolEvent {
    ToolEvent::with_param_int(category, action, extra, ToolActionScope::Global)
}

/// The main truth table: `(name, pattern, incoming, expected)`.
/// `pattern.matches(&incoming)` — pattern is the wait-list / transition entry.
#[test]
fn matches_truth_table() {
    let cases: Vec<(&str, ToolEvent, ToolEvent, bool)> = vec![
        // --- category gating ---
        ("mouse-vs-keyboard category mismatch",
            cat(TC_MOUSE, TA_MOUSE_CLICK), cat(TC_KEYBOARD, TA_KEY_PRESSED), false),
        ("mouse-vs-mouse category ok, action ok",
            cat(TC_MOUSE, TA_MOUSE_CLICK), cat(TC_MOUSE, TA_MOUSE_CLICK), true),
        ("command-vs-message category mismatch",
            cat(TC_COMMAND, TA_ACTION), cat(TC_MESSAGE, TA_ACTION), false),
        ("view category mismatch to mouse",
            cat(TC_VIEW, TA_VIEW_ZOOM), cat(TC_MOUSE, TA_MOUSE_CLICK), false),
        // --- TC_ANY / TA_ANY wildcards ---
        ("TC_ANY matches mouse",
            cat(TC_ANY, TA_ANY), cat(TC_MOUSE, TA_MOUSE_CLICK), true),
        ("TC_ANY matches keyboard",
            cat(TC_ANY, TA_ANY), cat(TC_KEYBOARD, TA_KEY_PRESSED), true),
        ("TC_MOUSE + TA_ANY matches any mouse action",
            cat(TC_MOUSE, TA_ANY), cat(TC_MOUSE, TA_MOUSE_MOTION), true),
        ("TA_ANY does not cross category",
            cat(TC_MOUSE, TA_ANY), cat(TC_KEYBOARD, TA_KEY_PRESSED), false),
        // --- action bit overlap ---
        ("TA_MOUSE mask matches click bit",
            cat(TC_MOUSE, TA_MOUSE), cat(TC_MOUSE, TA_MOUSE_CLICK), true),
        ("TA_MOUSE mask matches drag bit",
            cat(TC_MOUSE, TA_MOUSE), cat(TC_MOUSE, TA_MOUSE_DRAG), true),
        ("click pattern vs drag incoming: no overlap",
            cat(TC_MOUSE, TA_MOUSE_CLICK), cat(TC_MOUSE, TA_MOUSE_DRAG), false),
        ("up pattern vs down incoming: no overlap",
            cat(TC_MOUSE, TA_MOUSE_UP), cat(TC_MOUSE, TA_MOUSE_DOWN), false),
        ("choice-menu mask matches choice",
            cat(TC_COMMAND, TA_CHOICE_MENU), cat(TC_COMMAND, TA_CHOICE_MENU_CHOICE), true),
        // --- command string matching (both non-empty) ---
        ("command string equal -> match",
            cmd(TA_ACTION, "app.Tool.foo"), cmd(TA_ACTION, "app.Tool.foo"), true),
        ("command string different -> no match",
            cmd(TA_ACTION, "app.Tool.foo"), cmd(TA_ACTION, "app.Tool.bar"), false),
        ("command string different, same action bits -> still no match",
            cmd(TA_ACTION, "aaa"), cmd(TA_ACTION, "bbb"), false),
        ("message string equal -> match",
            msg(TA_ACTION, "common.Interactive.selected"),
            msg(TA_ACTION, "common.Interactive.selected"), true),
        ("message string different -> no match",
            msg(TA_ACTION, "common.Interactive.selected"),
            msg(TA_ACTION, "common.Interactive.cleared"), false),
        // --- command id matching (strings empty) ---
        ("command id equal -> match",
            int_evt(TC_COMMAND, TA_ACTION, 5), int_evt(TC_COMMAND, TA_ACTION, 5), true),
        ("command id different -> no match",
            int_evt(TC_COMMAND, TA_ACTION, 5), int_evt(TC_COMMAND, TA_ACTION, 6), false),
        // pattern has string, incoming has id (mixed) -> string branch skipped, id branch
        // skipped (pattern id None), falls through to action overlap
        ("pattern string + incoming id -> action overlap decides (match)",
            cmd(TA_ACTION, "foo"), int_evt(TC_COMMAND, TA_ACTION, 42), true),
        ("pattern string + incoming id, disjoint actions -> no match",
            cmd(TA_ACTION, "foo"), int_evt(TC_COMMAND, TA_ACTIVATE, 42), false),
        // --- BUGFIX 1: TA_ANY matches TA_NONE for TC_MESSAGE ---
        ("BUGFIX: (ANY,ANY) matches (MESSAGE, TA_NONE)",
            cat(TC_ANY, TA_ANY), cat(TC_MESSAGE, TA_NONE), true),
        ("BUGFIX bound: (ANY,ANY) does NOT match (COMMAND, TA_NONE)",
            cat(TC_ANY, TA_ANY), cat(TC_COMMAND, TA_NONE), false),
        ("BUGFIX bound: (MESSAGE,ANY) matches (MESSAGE, TA_NONE)",
            cat(TC_MESSAGE, TA_ANY), cat(TC_MESSAGE, TA_NONE), true),
        // --- BUGFIX 2: command check precedes action check ---
        ("BUGFIX: (COMMAND,TA_NONE,str) matches by string despite TA_NONE actions",
            cmd(TA_NONE, "cmd.none"), cmd(TA_NONE, "cmd.none"), true),
        ("BUGFIX bound: (COMMAND,TA_NONE,str) mismatched string -> no match",
            cmd(TA_NONE, "cmd.none"), cmd(TA_NONE, "other"), false),
        // --- message broadcast style ---
        ("(MESSAGE, TA_ANY) matches message action event",
            cat(TC_MESSAGE, TA_ANY), msg(TA_ACTION, "x"), true),
        ("(MESSAGE, TA_ANY) with empty pattern string matches by action",
            cat(TC_MESSAGE, TA_ANY), msg(TA_ACTION, "y"), true),
        // --- activate / cancel style ---
        ("activate pattern matches activate command by name",
            cmd(TA_ACTIVATE, "pcbnew.InteractiveMove"),
            cmd(TA_ACTIVATE, "pcbnew.InteractiveMove"), true),
        ("cancel action matches cancel action",
            cat(TC_COMMAND, TA_CANCEL_TOOL), cat(TC_COMMAND, TA_CANCEL_TOOL), true),
        ("keyboard key pressed matches",
            cat(TC_KEYBOARD, TA_KEY_PRESSED), int_evt(TC_KEYBOARD, TA_KEY_PRESSED, b'V' as i32),
            true),
    ];

    let mut failures = Vec::new();
    for (name, pattern, incoming, expected) in &cases {
        let got = pattern.matches(incoming);
        if got != *expected {
            failures.push(format!("  '{name}': expected {expected}, got {got}"));
        }
    }

    assert!(
        failures.is_empty(),
        "Matches truth-table failures ({} of {}):\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
    assert!(cases.len() >= 30, "need >= 30 truth-table cases, have {}", cases.len());
}

// --- BUGFIX cases, called out individually --------------------------------

#[test]
fn bugfix_ta_any_matches_message_none() {
    // Without the first BUGFIX branch this would be false (TA_ANY & TA_NONE == 0).
    let pattern = cat(TC_ANY, TA_ANY);
    assert!(pattern.matches(&cat(TC_MESSAGE, TA_NONE)));
    // But a non-message TA_NONE incoming stays unmatched.
    assert!(!pattern.matches(&cat(TC_COMMAND, TA_NONE)));
}

#[test]
fn bugfix_command_check_precedes_action_check() {
    // {TC_COMMAND, TA_NONE, "cmd"} must match by string even though actions are 0.
    let pattern = cmd(TA_NONE, "the.command");
    assert!(pattern.matches(&cmd(TA_NONE, "the.command")));
    assert!(!pattern.matches(&cmd(TA_NONE, "different")));
}

// --- mouse / key predicate set --------------------------------------------

#[test]
fn is_click_predicate() {
    let e = int_evt(TC_MOUSE, TA_MOUSE_CLICK, BUT_LEFT as i32);
    assert!(e.is_click(BUT_ANY));
    assert!(e.is_click(BUT_LEFT));
    assert!(!e.is_click(BUT_RIGHT));
    assert!(!e.is_dbl_click(BUT_ANY));
    assert!(e.is_mouse_action());
}

#[test]
fn is_drag_and_motion_predicates() {
    let drag = int_evt(TC_MOUSE, TA_MOUSE_DRAG, BUT_LEFT as i32);
    assert!(drag.is_drag(BUT_ANY));
    assert!(drag.is_drag(BUT_LEFT));
    assert!(!drag.is_motion());

    let motion = cat(TC_MOUSE, TA_MOUSE_MOTION);
    assert!(motion.is_motion());
    assert!(!motion.is_drag(BUT_ANY));
}

#[test]
fn is_mouse_up_down_predicates() {
    let down = int_evt(TC_MOUSE, TA_MOUSE_DOWN, BUT_RIGHT as i32);
    assert!(down.is_mouse_down(BUT_ANY));
    assert!(down.is_mouse_down(BUT_RIGHT));
    assert!(!down.is_mouse_up(BUT_ANY));

    let up = int_evt(TC_MOUSE, TA_MOUSE_UP, BUT_MIDDLE as i32);
    assert!(up.is_mouse_up(BUT_ANY));
    assert!(!up.is_mouse_down(BUT_ANY));
}

#[test]
fn is_dbl_click_predicate() {
    let e = int_evt(TC_MOUSE, TA_MOUSE_DBLCLICK, BUT_LEFT as i32);
    assert!(e.is_dbl_click(BUT_ANY));
    assert!(e.is_dbl_click(BUT_LEFT));
    assert!(!e.is_dbl_click(BUT_RIGHT));
    assert!(!e.is_click(BUT_ANY));
}

#[test]
fn is_cancel_and_activate_predicates() {
    let cancel = cat(TC_COMMAND, TA_CANCEL_TOOL);
    assert!(cancel.is_cancel());
    assert!(cancel.is_cancel_interactive());
    assert!(!cancel.has_position(), "cancel events carry no position");

    let cancel_by_name = cmd(TA_ACTION, CANCEL_INTERACTIVE_NAME);
    assert!(cancel_by_name.is_cancel_interactive());

    let activate = cmd(TA_ACTIVATE, "pcbnew.InteractiveMove");
    assert!(activate.is_activate());
    assert!(activate.pass_event(), "activate events pass to multiple tools");
}

#[test]
fn modifiers_and_keycode() {
    let e = int_evt(TC_KEYBOARD, TA_KEY_PRESSED, (b'V' as i32) | MD_CTRL as i32);
    assert_eq!(e.key_code(), b'V' as i32);
    assert_eq!(e.modifier(MD_CTRL), MD_CTRL);
    assert!(e.disable_grid_snapping());
    assert!(e.is_key_pressed());
    // Modifiers are filtered out of the key code.
    assert_eq!(e.key_code() & MD_MODIFIER_MASK as i32, 0);
}

#[test]
fn init_pass_event_and_position_flags() {
    // Mouse events have a position and don't pass by default.
    let click = int_evt(TC_MOUSE, TA_MOUSE_CLICK, BUT_LEFT as i32);
    assert!(click.has_position());
    assert!(!click.pass_event());

    // Command events have a position.
    let command = cmd(TA_ACTION, "x");
    assert!(command.has_position());

    // Keyboard events have no position by default.
    let key = int_evt(TC_KEYBOARD, TA_KEY_PRESSED, b'A' as i32);
    assert!(!key.has_position());

    // Messages pass to multiple recipients.
    let message = msg(TA_ACTION, "note");
    assert!(message.pass_event());
}

#[test]
fn selection_and_tool_kind_predicates() {
    assert!(kicad_tool::tool_event::events::selected().is_selection_event());
    assert!(kicad_tool::tool_event::events::cleared().is_selection_event());
    assert!(kicad_tool::tool_event::events::unselected().is_selection_event());
    assert!(kicad_tool::tool_event::events::point_selected().is_selection_event());
    assert!(!cmd(TA_ACTION, "pcbnew.Foo").is_selection_event());

    assert!(cmd(TA_ACTIVATE, "pcbnew.InteractiveMove").is_move_tool());
    assert!(cmd(TA_ACTIVATE, "pcbnew.InteractiveEdit").is_editor_tool());
    assert!(cmd(TA_ACTIVATE, "pcbnew.PointEditor").is_point_editor());
    assert!(cmd(TA_ACTION, "eeschema.Simulation.run").is_simulator());
}

#[test]
fn event_list_matches_returns_first() {
    let list = cat(TC_MOUSE, TA_MOUSE_CLICK) | cat(TC_KEYBOARD, TA_KEY_PRESSED);
    assert!(list.matches(&int_evt(TC_MOUSE, TA_MOUSE_CLICK, BUT_LEFT as i32)).is_some());
    assert!(list.matches(&int_evt(TC_KEYBOARD, TA_KEY_PRESSED, b'A' as i32)).is_some());
    assert!(list.matches(&cat(TC_MOUSE, TA_MOUSE_DRAG)).is_none());
    assert_eq!(list.len(), 2);
}

#[test]
fn event_list_or_building() {
    // event | event | event, and event | list, list | event, list | list.
    let a = cat(TC_MOUSE, TA_MOUSE_CLICK);
    let b = cat(TC_MOUSE, TA_MOUSE_DRAG);
    let c = cat(TC_KEYBOARD, TA_KEY_PRESSED);
    let list = a | b | c;
    assert_eq!(list.len(), 3);

    let l2 = cat(TC_MOUSE, TA_MOUSE_UP) | (cat(TC_MOUSE, TA_MOUSE_DOWN) | cat(TC_VIEW, TA_VIEW_ZOOM));
    assert_eq!(l2.len(), 3);
}
