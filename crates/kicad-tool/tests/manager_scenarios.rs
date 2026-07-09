//! `TOOL_MANAGER` dispatch scenarios driven by mock tools.

mod common;
use common::*;

use kicad_tool::tool_event::*;
use kicad_tool::{
    commit_slot, Commit, CommitHost, CommitLine, SyncState, ToolActionScope, ToolEvent,
    ToolManager, ToolType, Transitions,
};

fn click() -> ToolEvent {
    ToolEvent::with_param_int(TC_MOUSE, TA_MOUSE_CLICK, BUT_LEFT as i32, ToolActionScope::Global)
}
fn cancel() -> ToolEvent {
    ToolEvent::category_action(TC_COMMAND, TA_CANCEL_TOOL)
}
fn motion() -> ToolEvent {
    ToolEvent::category_action(TC_MOUSE, TA_MOUSE_MOTION)
}
fn cmd_action(name: &str) -> ToolEvent {
    ToolEvent::with_command(TC_COMMAND, TA_ACTION, name, ToolActionScope::Global)
}
fn message(name: &str) -> ToolEvent {
    ToolEvent::with_command(TC_MESSAGE, TA_ACTION, name, ToolActionScope::Global)
}

/// A one-shot tool: registers a transition on `cond` that just logs `label`.
fn once_tool(name: &str, log: Log, cond: ToolEvent, label: &str) -> std::rc::Rc<MockTool> {
    let label = label.to_string();
    MockTool::new(name, ToolType::Interactive, move |t: &mut Transitions| {
        let log = log.clone();
        let label = label.clone();
        t.go(cond.clone(), move |_ctx, _ev| {
            let log = log.clone();
            let label = label.clone();
            Box::pin(async move {
                push(&log, label.clone());
                0
            })
        });
    })
}

#[test]
fn register_and_init_tools() {
    let log = new_log();
    let a = looping_tool("app.A", log.clone(), click() | cancel());
    let b = looping_tool("app.B", log.clone(), click() | cancel());
    let mut mgr = ToolManager::new();
    mgr.register_tool(a.clone());
    mgr.register_tool(b.clone());
    mgr.init_tools();

    assert_eq!(a.inits.get(), 1);
    assert_eq!(b.inits.get(), 1);
    assert_eq!(a.resets.get(), 1, "reset_tools(RUN) resets each tool once");
    assert_eq!(b.resets.get(), 1);
    assert!(mgr.find_tool_by_name("app.A").is_some());
    assert!(mgr.find_tool_by_name("app.B").is_some());
}

#[test]
fn failing_tool_is_unregistered() {
    let mut mgr = ToolManager::new();
    let good = looping_tool("app.Good", new_log(), click() | cancel());
    let bad = MockTool::new_failing("app.Bad", ToolType::Interactive, |_t| {});
    mgr.register_tool(good);
    mgr.register_tool(bad);
    mgr.init_tools();

    assert!(mgr.find_tool_by_name("app.Good").is_some());
    assert!(mgr.find_tool_by_name("app.Bad").is_none(), "failed init unregisters the tool");
}

#[test]
fn invoke_activates_and_parks() {
    let log = new_log();
    let tool = looping_tool("app.T", log.clone(), click() | cancel());
    let mut mgr = ToolManager::new();
    let id = { mgr.register_tool(tool); mgr.find_tool_by_name("app.T").unwrap() };
    mgr.init_tools();

    assert!(!mgr.is_tool_active(id));
    mgr.invoke_tool_by_name("app.T");
    assert!(mgr.is_tool_active(id));
    assert_eq!(mgr.get_current_tool_id(), id);
    assert_eq!(dump(&log), vec!["app.T:start"]);
}

#[test]
fn activation_stack_and_priority() {
    let log = new_log();
    let mut mgr = ToolManager::new();
    mgr.register_tool(looping_tool("app.A", log.clone(), click() | cancel()));
    mgr.register_tool(looping_tool("app.B", log.clone(), click() | cancel()));
    mgr.init_tools();

    let a = mgr.find_tool_by_name("app.A").unwrap();
    let b = mgr.find_tool_by_name("app.B").unwrap();

    mgr.invoke_tool_by_name("app.A");
    mgr.invoke_tool_by_name("app.B");

    // B was invoked last, so it is on top of the active stack.
    assert_eq!(mgr.get_current_tool_id(), b);
    assert_eq!(mgr.get_priority(b), 0);
    assert_eq!(mgr.get_priority(a), 1);
}

#[test]
fn transition_only_first_tool_for_command() {
    let log = new_log();
    let shared = cmd_action("app.Shared.act");
    let mut mgr = ToolManager::new();
    // Registration order decides which single tool handles a command.
    mgr.register_tool(once_tool("app.First", log.clone(), shared.clone(), "first"));
    mgr.register_tool(once_tool("app.Second", log.clone(), shared.clone(), "second"));
    mgr.init_tools();

    mgr.process_event(&shared);
    assert_eq!(dump(&log), vec!["first"], "only the first tool handles a command event");
}

#[test]
fn message_broadcasts_to_all_tools() {
    let log = new_log();
    let sig = message("app.Sig.msg");
    let mut mgr = ToolManager::new();
    mgr.register_tool(once_tool("app.A", log.clone(), sig.clone(), "a"));
    mgr.register_tool(once_tool("app.B", log.clone(), sig.clone(), "b"));
    mgr.init_tools();

    mgr.process_event(&sig);
    assert_eq!(dump(&log), vec!["a", "b"], "a message reaches every matching tool");
}

#[test]
fn pendingwait_wake_beats_transition() {
    let log = new_log();
    let special = cmd_action("app.T.special");
    let mut mgr = ToolManager::new();

    let tool = MockTool::new("app.T", ToolType::Interactive, {
        let log = log.clone();
        let special = special.clone();
        move |t: &mut Transitions| {
            let log = log.clone();
            let special = special.clone();
            // Main: park waiting for anything.
            t.go(activate_event("app.T"), {
                let log = log.clone();
                move |ctx, _ev| {
                    let log = log.clone();
                    Box::pin(async move {
                        push(&log, "main:start");
                        loop {
                            match ctx.wait(ToolEvent::category_action(TC_ANY, TA_ANY).into()).await {
                                Some(e) if e.is_cancel_interactive() => break,
                                Some(_) => push(&log, "main:woke"),
                                None => break,
                            }
                        }
                        0
                    })
                }
            });
            // A second transition on the special event that must NOT fire while
            // Main is parked-and-waked.
            t.go(special, move |_ctx, _ev| {
                let log = log.clone();
                Box::pin(async move {
                    push(&log, "special-transition");
                    0
                })
            });
        }
    });
    mgr.register_tool(tool);
    mgr.init_tools();
    mgr.invoke_tool_by_name("app.T");

    mgr.process_event(&special);
    assert_eq!(
        dump(&log),
        vec!["main:start", "main:woke"],
        "the pendingWait wake consumes the event; the transition does not fire"
    );
}

#[test]
fn passevent_broadcasts_message_to_stack() {
    let log = new_log();
    let wait_on = ToolEvent::category_action(TC_MESSAGE, TA_ANY) | cancel();
    let mut mgr = ToolManager::new();
    mgr.register_tool(looping_tool("app.A", log.clone(), wait_on.clone()));
    mgr.register_tool(looping_tool("app.B", log.clone(), wait_on.clone()));
    mgr.init_tools();

    mgr.invoke_tool_by_name("app.A");
    mgr.invoke_tool_by_name("app.B");
    log.borrow_mut().clear();

    mgr.process_event(&message("app.Sig.msg"));
    // B is on top; the message passes to both because messages pass_event.
    assert_eq!(
        dump(&log),
        vec![format!("app.B:evt:{TA_ACTION}"), format!("app.A:evt:{TA_ACTION}")]
    );
}

#[test]
fn nested_invoke_and_state_stack() {
    let log = new_log();
    let sub_event = cmd_action("app.Nest.sub");
    let mut mgr = ToolManager::new();

    let tool = MockTool::new("app.Nest", ToolType::Interactive, {
        let log = log.clone();
        let sub_event = sub_event.clone();
        move |t: &mut Transitions| {
            let log = log.clone();
            let sub_event = sub_event.clone();
            t.go(activate_event("app.Nest"), {
                let log = log.clone();
                move |ctx, _ev| {
                    let log = log.clone();
                    Box::pin(async move {
                        push(&log, "main:start");
                        loop {
                            match ctx.wait(click() | cancel()).await {
                                Some(e) if e.is_cancel_interactive() => break,
                                Some(_) => push(&log, "main:click"),
                                None => break,
                            }
                        }
                        push(&log, "main:end");
                        0
                    })
                }
            });
            t.go(sub_event, move |ctx, _ev| {
                let log = log.clone();
                Box::pin(async move {
                    push(&log, "sub:start");
                    ctx.wait(click() | cancel()).await;
                    push(&log, "sub:done");
                    0
                })
            });
        }
    });
    mgr.register_tool(tool);
    mgr.init_tools();
    mgr.invoke_tool_by_name("app.Nest");

    mgr.process_event(&sub_event); // nested sub pushes main's state
    mgr.process_event(&click()); // wakes sub -> finishes -> restores main
    mgr.process_event(&click()); // now wakes the restored main
    mgr.process_event(&cancel()); // main ends

    assert_eq!(
        dump(&log),
        vec!["main:start", "sub:start", "sub:done", "main:click", "main:end"]
    );
}

// ---- synchronous action with a commit slot -------------------------------

struct TestHost;
impl CommitHost for TestHost {
    type Item = i32;
    fn make_image(&self, item: &i32) -> i32 {
        *item
    }
    fn push_changes(&mut self, _entries: &[CommitLine<i32>], _message: &str, _flags: i32) {}
    fn revert_changes(&mut self, _entries: &[CommitLine<i32>]) {}
}

#[test]
fn synchronous_action_with_commit_slot() {
    let log = new_log();
    let mut mgr = ToolManager::new();

    let edit = ToolEvent::with_command(
        TC_COMMAND,
        TA_ACTION,
        "app.Edit.doEdit",
        ToolActionScope::Global,
    );

    let tool = MockTool::new("app.Edit", ToolType::Interactive, {
        let log = log.clone();
        let edit = edit.clone();
        move |t: &mut Transitions| {
            let log = log.clone();
            t.go(edit.clone(), move |_ctx, ev| {
                let log = log.clone();
                Box::pin(async move {
                    push(&log, "edit:ran");
                    if let Some(slot) = ev.commit() {
                        if let Ok(mut b) = slot.try_borrow_mut() {
                            if let Some(c) = b.downcast_mut::<Commit<TestHost>>() {
                                c.add(&TestHost, 100);
                            }
                        }
                    }
                    // Report completion via the synchronous-state slot.
                    ev.set_synchronous_result(SyncState::Finished);
                    0
                })
            });
        }
    });
    mgr.register_tool(tool);
    mgr.init_tools();

    // Build the action + a commit, then run it synchronously with the commit.
    let action = kicad_tool::ToolActionArgs::new().name("app.Edit.doEdit").finish();
    let slot = commit_slot(Commit::<TestHost>::new());

    let ok = mgr.run_synchronous_action(&action, slot.clone(), kicad_tool::AnyValue::empty());
    assert!(ok, "synchronous action reports success (not cancelled)");
    assert_eq!(dump(&log), vec!["edit:ran"]);

    let b = slot.borrow();
    let c = b.downcast_ref::<Commit<TestHost>>().unwrap();
    assert!(!c.is_empty(), "the tool staged an item into the commit");
    assert_eq!(c.get_first(), Some(&100));
}

#[test]
fn synchronous_action_cancelled_reports_false() {
    let mut mgr = ToolManager::new();
    let edit = ToolEvent::with_command(
        TC_COMMAND,
        TA_ACTION,
        "app.Edit.cancelable",
        ToolActionScope::Global,
    );
    let tool = MockTool::new("app.Edit", ToolType::Interactive, move |t: &mut Transitions| {
        t.go(edit.clone(), move |_ctx, ev| {
            Box::pin(async move {
                ev.set_synchronous_result(SyncState::Cancelled);
                0
            })
        });
    });
    mgr.register_tool(tool);
    mgr.init_tools();

    let action = kicad_tool::ToolActionArgs::new().name("app.Edit.cancelable").finish();
    let slot = commit_slot(Commit::<TestHost>::new());
    let ok = mgr.run_synchronous_action(&action, slot, kicad_tool::AnyValue::empty());
    assert!(!ok, "a cancelled synchronous action reports false");
}

#[test]
fn queue_draining_processes_posted_events() {
    let log = new_log();
    let wait_on = ToolEvent::category_action(TC_COMMAND, TA_ACTION) | cancel();
    let mut mgr = ToolManager::new();
    mgr.register_tool(looping_tool("app.T", log.clone(), wait_on));
    mgr.init_tools();
    mgr.invoke_tool_by_name("app.T");
    log.borrow_mut().clear();

    // Queue two events, then a trigger drains them in order.
    mgr.post_event(cmd_action("a.b.c"));
    mgr.post_event(cmd_action("a.b.d"));
    mgr.process_event(&motion());

    assert_eq!(
        dump(&log),
        vec![format!("app.T:evt:{TA_ACTION}"), format!("app.T:evt:{TA_ACTION}")]
    );
}

#[test]
fn deactivate_tool_sends_cancel() {
    let log = new_log();
    let tool = looping_tool("app.T", log.clone(), click() | cancel());
    let mut mgr = ToolManager::new();
    let id = { mgr.register_tool(tool); mgr.find_tool_by_name("app.T").unwrap() };
    mgr.init_tools();
    mgr.invoke_tool_by_name("app.T");
    assert!(mgr.is_tool_active(id));

    mgr.deactivate_tool();
    assert!(!mgr.is_tool_active(id));
    assert_eq!(dump(&log), vec!["app.T:start", "app.T:cancel", "app.T:end"]);
}
