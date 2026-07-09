//! `ScriptedEvents`: the click-vs-drag threshold state machine and JSON parse.

use kicad_tool::scripted_events::{parse_script, DragThresholds, ScriptedEventSource, ScriptedInput};
use kicad_tool::tool_event::*;
use kicad_tool::Vec2;

fn actions(events: &[kicad_tool::ToolEvent]) -> Vec<u32> {
    events.iter().map(|e| e.action()).collect()
}

#[test]
fn click_produces_down_then_click() {
    let mut src = ScriptedEventSource::default();
    let events = src.run(&[ScriptedInput::Click { button: BUT_LEFT }]);
    assert_eq!(actions(&events), vec![TA_MOUSE_DOWN, TA_MOUSE_CLICK]);
    // The click is reported at the button-down position.
    assert!(events[1].is_click(BUT_LEFT));
}

#[test]
fn long_drag_produces_drag_sequence() {
    let mut src = ScriptedEventSource::default();
    let events = src.run(&[ScriptedInput::Drag { button: BUT_LEFT, to_x: 100.0, to_y: 0.0 }]);
    assert_eq!(actions(&events), vec![TA_MOUSE_DOWN, TA_MOUSE_DRAG, TA_MOUSE_UP]);
    assert!(events[1].is_drag(BUT_LEFT));
}

#[test]
fn short_drag_is_a_click() {
    // Distance below threshold (8 px) -> DOWN, MOTION, CLICK (no DRAG).
    let mut src = ScriptedEventSource::default();
    let events = src.run(&[ScriptedInput::Drag { button: BUT_LEFT, to_x: 5.0, to_y: 0.0 }]);
    assert_eq!(actions(&events), vec![TA_MOUSE_DOWN, TA_MOUSE_MOTION, TA_MOUSE_CLICK]);
}

#[test]
fn drag_threshold_boundary() {
    // Exactly 8 px is NOT a drag (the test is strictly greater-than).
    let mut at_threshold = ScriptedEventSource::default();
    let e = at_threshold.run(&[ScriptedInput::Drag { button: BUT_LEFT, to_x: 8.0, to_y: 0.0 }]);
    assert_eq!(actions(&e), vec![TA_MOUSE_DOWN, TA_MOUSE_MOTION, TA_MOUSE_CLICK]);

    // 9 px crosses the threshold.
    let mut over = ScriptedEventSource::default();
    let e = over.run(&[ScriptedInput::Drag { button: BUT_LEFT, to_x: 9.0, to_y: 0.0 }]);
    assert_eq!(actions(&e), vec![TA_MOUSE_DOWN, TA_MOUSE_DRAG, TA_MOUSE_UP]);
}

#[test]
fn custom_threshold_is_data_driven() {
    // A larger threshold turns a would-be drag into a click.
    let mut src = ScriptedEventSource::new(DragThresholds { time_ms: 300, distance_px: 50.0 });
    let e = src.run(&[ScriptedInput::Drag { button: BUT_LEFT, to_x: 40.0, to_y: 0.0 }]);
    assert_eq!(actions(&e), vec![TA_MOUSE_DOWN, TA_MOUSE_MOTION, TA_MOUSE_CLICK]);
}

#[test]
fn granular_down_move_up_drag() {
    let mut src = ScriptedEventSource::default();
    let events = src.run(&[
        ScriptedInput::Down { button: BUT_LEFT },
        ScriptedInput::Move { x: 50.0, y: 50.0 },
        ScriptedInput::Up { button: BUT_LEFT },
    ]);
    assert_eq!(actions(&events), vec![TA_MOUSE_DOWN, TA_MOUSE_DRAG, TA_MOUSE_UP]);
}

#[test]
fn motion_without_button_is_plain_motion() {
    let mut src = ScriptedEventSource::default();
    let events = src.run(&[ScriptedInput::Move { x: 10.0, y: 10.0 }]);
    assert_eq!(actions(&events), vec![TA_MOUSE_MOTION]);
}

#[test]
fn drag_reports_origin_and_delta() {
    let mut src = ScriptedEventSource::default();
    src.feed(&ScriptedInput::Down { button: BUT_LEFT }, &mut Vec::new());
    let mut events = Vec::new();
    src.feed(&ScriptedInput::Move { x: 30.0, y: 40.0 }, &mut events);
    let drag = &events[0];
    assert!(drag.is_drag(BUT_LEFT));
    assert_eq!(drag.drag_origin(), Vec2::new(0.0, 0.0));
    assert_eq!(drag.delta(), Vec2::new(30.0, 40.0));
    assert_eq!(drag.position(), Vec2::new(30.0, 40.0));
}

#[test]
fn key_and_cancel_events() {
    let mut src = ScriptedEventSource::default();
    let key = src.run(&[ScriptedInput::Key { code: b'v' as i32, mods: MD_CTRL }]);
    assert_eq!(key[0].action(), TA_KEY_PRESSED);
    assert_eq!(key[0].key_code(), b'v' as i32);
    assert_eq!(key[0].modifier(MD_CTRL), MD_CTRL);
    assert!(key[0].has_position());

    let cancel = src.run(&[ScriptedInput::Cancel]);
    assert_eq!(cancel[0].action(), TA_CANCEL_TOOL);
    assert!(cancel[0].is_cancel_interactive());
    assert!(!cancel[0].has_position());
}

#[test]
fn action_step_produces_command_event() {
    let mut src = ScriptedEventSource::default();
    let e = src.run(&[ScriptedInput::Action {
        name: "pcbnew.InteractiveEdit.move".into(),
        activate: true,
        param: kicad_tool::AnyValue::empty(),
    }]);
    assert_eq!(e[0].category(), TC_COMMAND);
    assert!(e[0].is_activate());
    assert_eq!(e[0].command_str(), "pcbnew.InteractiveEdit.move");
}

#[test]
fn json_script_round_trip() {
    let script = r#"[
        {"move": [100, 100]},
        {"click": "left"},
        {"key": "v", "mods": ["ctrl"]},
        {"drag": {"button": "left", "to": [200, 100]}}
    ]"#;
    let inputs = parse_script(script).unwrap();
    let mut src = ScriptedEventSource::default();
    let events = src.run(&inputs);

    // MOTION, DOWN, CLICK, KEY, DOWN, DRAG, UP
    assert_eq!(
        actions(&events),
        vec![
            TA_MOUSE_MOTION,
            TA_MOUSE_DOWN,
            TA_MOUSE_CLICK,
            TA_KEY_PRESSED,
            TA_MOUSE_DOWN,
            TA_MOUSE_DRAG,
            TA_MOUSE_UP,
        ]
    );
    // The key came through with Ctrl.
    let key = events.iter().find(|e| e.action() == TA_KEY_PRESSED).unwrap();
    assert_eq!(key.key_code(), b'v' as i32);
    assert_eq!(key.modifier(MD_CTRL), MD_CTRL);
}

#[test]
fn json_action_with_param() {
    let script = r#"[{"action": "app.Tool.setValue", "param": 42}]"#;
    let inputs = parse_script(script).unwrap();
    let mut src = ScriptedEventSource::default();
    let events = src.run(&inputs);
    assert_eq!(events[0].command_str(), "app.Tool.setValue");
    assert_eq!(events[0].parameter::<i64>(), Some(42));
}

#[test]
fn json_parse_errors() {
    assert!(parse_script("not json").is_err());
    assert!(parse_script(r#"{"not": "an array"}"#).is_err());
    assert!(parse_script(r#"[{"unknown": 1}]"#).is_err());
    assert!(parse_script(r#"[{"click": "purple"}]"#).is_err());
}
