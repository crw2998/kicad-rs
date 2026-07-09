//! The async executor: a parked tool receives exactly the matching events in
//! order; cancel/shutdown unwind the loop; state lives across awaits; the
//! reentrancy guard blocks re-entry; deferred post-event drains.

mod common;
use common::*;

use std::cell::Cell;

use kicad_tool::tool_event::*;
use kicad_tool::{
    ReentrancyGuard, ToolActionScope, ToolEvent, ToolManager, ToolType, Transitions,
};

fn click() -> ToolEvent {
    ToolEvent::with_param_int(TC_MOUSE, TA_MOUSE_CLICK, BUT_LEFT as i32, ToolActionScope::Global)
}
fn motion() -> ToolEvent {
    ToolEvent::category_action(TC_MOUSE, TA_MOUSE_MOTION)
}
fn cancel() -> ToolEvent {
    ToolEvent::category_action(TC_COMMAND, TA_CANCEL_TOOL)
}
fn wait_click_or_cancel() -> kicad_tool::EventList {
    click() | cancel()
}

#[test]
fn wait_receives_matching_events_in_order() {
    let log = new_log();
    let mut mgr = ToolManager::new();
    mgr.register_tool(looping_tool("app.Loop", log.clone(), wait_click_or_cancel()));
    mgr.init_tools();

    assert!(mgr.invoke_tool_by_name("app.Loop"));
    mgr.process_event(&click());
    mgr.process_event(&click());
    mgr.process_event(&click());
    mgr.process_event(&cancel());

    assert_eq!(
        dump(&log),
        vec![
            "app.Loop:start",
            "app.Loop:evt:1", // TA_MOUSE_CLICK == 1
            "app.Loop:evt:1",
            "app.Loop:evt:1",
            "app.Loop:cancel",
            "app.Loop:end",
        ]
    );
}

#[test]
fn cancel_unwinds_and_deactivates_tool() {
    let log = new_log();
    let mut mgr = ToolManager::new();
    let tool = looping_tool("app.Loop", log.clone(), wait_click_or_cancel());
    let id = { mgr.register_tool(tool); mgr.find_tool_by_name("app.Loop").unwrap() };
    mgr.init_tools();

    mgr.invoke_tool_by_name("app.Loop");
    assert!(mgr.is_tool_active(id));
    mgr.process_event(&cancel());
    assert!(!mgr.is_tool_active(id), "cancel should finish and deactivate the tool");
}

#[test]
fn wait_filters_non_matching_events() {
    let log = new_log();
    let mut mgr = ToolManager::new();
    // Tool only waits on clicks (+cancel); motion must NOT wake it.
    mgr.register_tool(looping_tool("app.Loop", log.clone(), wait_click_or_cancel()));
    mgr.init_tools();
    mgr.invoke_tool_by_name("app.Loop");

    mgr.process_event(&motion());
    assert_eq!(dump(&log), vec!["app.Loop:start"], "motion should be filtered out");

    mgr.process_event(&click());
    assert_eq!(dump(&log), vec!["app.Loop:start", "app.Loop:evt:1"]);
}

#[test]
fn shutdown_wakes_parked_tool_with_null() {
    let log = new_log();
    let mut mgr = ToolManager::new();
    mgr.register_tool(looping_tool("app.Loop", log.clone(), wait_click_or_cancel()));
    mgr.init_tools();
    mgr.invoke_tool_by_name("app.Loop");

    mgr.shutdown_all_tools();
    assert_eq!(dump(&log), vec!["app.Loop:start", "app.Loop:shutdown", "app.Loop:end"]);
}

#[test]
fn state_lives_across_awaits() {
    let log = new_log();
    let mut mgr = ToolManager::new();
    let tool = MockTool::new("app.Counter", ToolType::Interactive, {
        let log = log.clone();
        move |t: &mut Transitions| {
            let log = log.clone();
            t.go(activate_event("app.Counter"), move |ctx, _ev| {
                let log = log.clone();
                Box::pin(async move {
                    // `count` is handler-local state living across every await.
                    let mut count = 0i32;
                    loop {
                        match ctx.wait(click() | cancel()).await {
                            Some(e) if e.is_cancel_interactive() => break,
                            Some(_) => {
                                count += 1;
                                push(&log, format!("count={count}"));
                            }
                            None => break,
                        }
                    }
                    push(&log, format!("total={count}"));
                    0
                })
            });
        }
    });
    mgr.register_tool(tool);
    mgr.init_tools();
    mgr.invoke_tool_by_name("app.Counter");

    mgr.process_event(&click());
    mgr.process_event(&click());
    mgr.process_event(&click());
    mgr.process_event(&cancel());

    assert_eq!(dump(&log), vec!["count=1", "count=2", "count=3", "total=3"]);
}

#[test]
fn reentrancy_guard_blocks_reentry() {
    // Mirrors REENTRANCY_GUARD: a handler bails if its flag is already set.
    fn guarded(flag: &Cell<bool>, depth: i32, entries: &Cell<i32>) {
        if flag.get() {
            return; // refuse re-entry
        }
        let _g = ReentrancyGuard::new(flag);
        entries.set(entries.get() + 1);
        if depth > 0 {
            guarded(flag, depth - 1, entries); // attempted re-entry
        }
    }

    let flag = Cell::new(false);
    let entries = Cell::new(0);
    guarded(&flag, 5, &entries);

    assert_eq!(entries.get(), 1, "only the outermost entry runs");
    assert!(!flag.get(), "guard clears the flag on drop");
}

#[test]
fn reentrancy_guard_sets_and_clears() {
    let flag = Cell::new(false);
    {
        let _g = ReentrancyGuard::new(&flag);
        assert!(flag.get());
    }
    assert!(!flag.get());
}

#[test]
fn handler_post_event_is_delivered() {
    // Tool A, on a click, posts a message that Tool B reacts to (via its
    // transition).  Exercises the deferred outbox + queue draining.
    let log = new_log();
    let mut mgr = ToolManager::new();

    let tool_a = MockTool::new("app.A", ToolType::Interactive, {
        let log = log.clone();
        move |t: &mut Transitions| {
            let log = log.clone();
            t.go(activate_event("app.A"), move |ctx, _ev| {
                let log = log.clone();
                Box::pin(async move {
                    push(&log, "A:start");
                    if ctx.wait(click() | cancel()).await.is_some() {
                        push(&log, "A:posting");
                        ctx.post_event(ToolEvent::with_command(
                            TC_MESSAGE,
                            TA_ACTION,
                            "app.Signal.ping",
                            ToolActionScope::Global,
                        ));
                    }
                    0
                })
            });
        }
    });

    let tool_b = MockTool::new("app.B", ToolType::Interactive, {
        let log = log.clone();
        move |t: &mut Transitions| {
            let log = log.clone();
            let ping = ToolEvent::with_command(
                TC_MESSAGE,
                TA_ACTION,
                "app.Signal.ping",
                ToolActionScope::Global,
            );
            t.go(ping, move |_ctx, _ev| {
                let log = log.clone();
                Box::pin(async move {
                    push(&log, "B:got-ping");
                    0
                })
            });
        }
    });

    mgr.register_tool(tool_a);
    mgr.register_tool(tool_b);
    mgr.init_tools();
    mgr.invoke_tool_by_name("app.A");
    mgr.process_event(&click());

    assert_eq!(dump(&log), vec!["A:start", "A:posting", "B:got-ping"]);
}
