//! The async executor that replaces KiCad's libcontext stackful coroutines
//! (`include/tool/coroutine.h`) with `async`/`await`.
//!
//! # Coroutine → async mapping
//!
//! In C++ each interactive tool handler is `int (T::*)(const TOOL_EVENT&)` run
//! on its own `COROUTINE` stack.  Inside, the handler calls `Wait(list)`, which
//! (via `TOOL_MANAGER::ScheduleWait`) sets `pendingWait`/`waitEvents` and then
//! `KiYield()`s back to the dispatcher.  When a matching event arrives, the
//! dispatcher `Resume()`s the coroutine, and `Wait()` returns the woken event.
//!
//! Here, each handler is an `async fn(ToolCtx, TOOL_EVENT) -> i32`.  A
//! [`Coroutine`] owns the boxed handler future plus a shared [`CoState`] cell.
//! [`ToolCtx::wait`] returns a [`WaitFuture`] which, on its first `poll`,
//! records the wait list into `CoState` and returns `Poll::Pending` (== the
//! `KiYield`); the executor treats a `Pending` poll exactly like a coroutine
//! that yielded.  To wake a parked tool the manager stores the incoming event
//! into `CoState` and polls again; the `WaitFuture` then resolves to that event
//! (== `Wait()` returning).  A top-level `Poll::Ready(i32)` means the handler
//! returned (== `Running() == false`).  Handler state lives across `await`s
//! inside the future exactly as it lived across `KiYield` on the coroutine
//! stack.  See COVERAGE.md for the line-by-line map.
//!
//! The executor is single-threaded and hand-rolled (no tokio); it is stepped
//! only by the manager's dispatch, and uses [`std::task::Waker::noop`] — no
//! real wakers, no threads, wasm-clean.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

use crate::any::AnyValue;
use crate::tool_base::ToolId;
use crate::tool_event::{EventList, ToolEvent, TA_ANY, TC_ANY};

/// A boxed, `'static` handler future returning the handler's `int` result.
pub type BoxFuture = Pin<Box<dyn Future<Output = i32>>>;

/// A handler factory: builds the future for one invocation from the tool
/// context and the initial (triggering) event.  Mirrors the `TOOL_STATE_FUNC`
/// that `Go()` registers, but produces a fresh async state machine per call.
pub type HandlerFactory = Rc<dyn Fn(ToolCtx, ToolEvent) -> BoxFuture>;

/// Requests a parked/running handler emits back to the manager, drained after
/// each poll (this is how in-handler manager calls are marshalled without
/// re-entering the borrowed manager — see COVERAGE.md "Deviations").
pub enum Outbound {
    /// `TOOL_MANAGER::PostEvent` — enqueue an event for end-of-cycle dispatch.
    PostEvent(ToolEvent),
    /// `TOOL_MANAGER::PostAction` — run a named action after the current one.
    PostAction { name: String, param: AnyValue },
}

/// Shared channel between a running handler future and the executor/manager.
#[derive(Default)]
pub(crate) struct CoState {
    /// Set by a [`WaitFuture`] on first poll: the events the tool now waits for.
    wait_request: Option<EventList>,
    /// Set by the manager before resuming: the event to hand to the pending
    /// `wait()`.  Consumed by the `WaitFuture` on its next poll.
    resume_event: Option<ToolEvent>,
    /// Set by the manager to break the wait loop with a null event (shutdown).
    shutdown: bool,
    /// Deferred manager requests emitted by the handler via [`ToolCtx`].
    outbox: Vec<Outbound>,
}

/// The handler-facing context (`&mut ToolCtx` in the spec's conceptual
/// signature; owned by the future in practice).  Provides `wait()` plus the
/// deferred post-event / post-action seams.
pub struct ToolCtx {
    state: Rc<RefCell<CoState>>,
    tool_id: ToolId,
}

impl ToolCtx {
    pub(crate) fn new(state: Rc<RefCell<CoState>>, tool_id: ToolId) -> Self {
        ToolCtx { state, tool_id }
    }

    /// The id of the tool this handler belongs to.
    pub fn tool_id(&self) -> ToolId {
        self.tool_id
    }

    /// `Wait( list )` — park the tool until an event matching `list` arrives.
    /// Resolves to `Some(event)` with the woken event, or `None` if the tool is
    /// being shut down (the C++ `Wait` returns a null pointer in that case).
    pub fn wait(&self, list: EventList) -> WaitFuture {
        WaitFuture { state: self.state.clone(), list: Some(list) }
    }

    /// `Wait()` with no conditions — waits for any event.
    pub fn wait_any(&self) -> WaitFuture {
        self.wait(EventList::from(ToolEvent::category_action(TC_ANY, TA_ANY)))
    }

    /// `TOOL_MANAGER::PostEvent` (deferred).
    pub fn post_event(&self, event: ToolEvent) {
        self.state.borrow_mut().outbox.push(Outbound::PostEvent(event));
    }

    /// `TOOL_MANAGER::PostAction` (deferred — runs after the current handler).
    pub fn post_action(&self, name: impl Into<String>, param: AnyValue) {
        self.state
            .borrow_mut()
            .outbox
            .push(Outbound::PostAction { name: name.into(), param });
    }
}

/// The future returned by [`ToolCtx::wait`].
pub struct WaitFuture {
    state: Rc<RefCell<CoState>>,
    list: Option<EventList>,
}

impl Future for WaitFuture {
    type Output = Option<ToolEvent>;

    fn poll(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Self::Output> {
        let me = self.get_mut();

        // First poll of THIS wait: register the wait list and yield (== KiYield).
        if let Some(list) = me.list.take() {
            me.state.borrow_mut().wait_request = Some(list);
            return Poll::Pending;
        }

        // Subsequent poll: the manager either resumed us with an event or asked
        // us to shut down.
        let mut s = me.state.borrow_mut();
        if s.shutdown {
            return Poll::Ready(None);
        }
        if let Some(event) = s.resume_event.take() {
            return Poll::Ready(Some(event));
        }
        Poll::Pending
    }
}

/// One running interactive-tool invocation (`TOOL_STATE::cofunc`, a
/// `COROUTINE<int, const TOOL_EVENT&>`).
pub(crate) struct Coroutine {
    future: Option<BoxFuture>,
    state: Rc<RefCell<CoState>>,
    running: bool,
    /// The handler's final `int` result (the C++ `COROUTINE::m_retVal`).  The
    /// framework dispatch discards it (as C++ `dispatchInternal` does), so it is
    /// retained only for parity/inspection.
    #[allow(dead_code)]
    ret_val: i32,
}

impl Coroutine {
    /// Build a coroutine for `factory`, capturing the initial event
    /// (== `COROUTINE( func )` + the upcoming `Call( initialEvent )`).
    pub(crate) fn new(factory: &HandlerFactory, tool_id: ToolId, initial: ToolEvent) -> Self {
        let state = Rc::new(RefCell::new(CoState::default()));
        let ctx = ToolCtx::new(state.clone(), tool_id);
        let future = factory(ctx, initial);
        Coroutine { future: Some(future), state, running: false, ret_val: 0 }
    }

    fn poll_once(&mut self) {
        let Some(fut) = self.future.as_mut() else {
            return;
        };
        let waker = std::task::Waker::noop();
        let mut cx = Context::from_waker(waker);
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(v) => {
                self.ret_val = v;
                self.running = false;
                self.future = None;
            }
            Poll::Pending => {}
        }
    }

    /// `Call( arg )` — start the handler; returns `true` if it yielded (is still
    /// running), `false` if it returned immediately.
    pub(crate) fn call(&mut self) -> bool {
        self.running = true;
        self.poll_once();
        self.running
    }

    /// `Resume()` — feed `event` to the pending `wait()` (or `None` to shut the
    /// loop down) and continue; returns `true` if it yielded again.
    pub(crate) fn resume(&mut self, event: Option<ToolEvent>) -> bool {
        {
            let mut s = self.state.borrow_mut();
            match event {
                Some(e) => {
                    s.resume_event = Some(e);
                    s.shutdown = false;
                }
                None => {
                    s.shutdown = true;
                }
            }
        }
        self.poll_once();
        self.running
    }

    /// Read (and clear) the wait list registered during the last poll, if the
    /// handler parked on a `wait()`.
    pub(crate) fn take_wait_request(&self) -> Option<EventList> {
        self.state.borrow_mut().wait_request.take()
    }

    /// Drain the deferred manager requests emitted during the last poll.
    pub(crate) fn drain_outbox(&self) -> Vec<Outbound> {
        std::mem::take(&mut self.state.borrow_mut().outbox)
    }
}

/// `REENTRANCY_GUARD` (`include/tool/tool_interactive.h`) — an RAII bool flag
/// set on construction and cleared on drop.  Tools use it at the top of a
/// handler to refuse re-entry while a previous invocation is parked.
pub struct ReentrancyGuard<'a> {
    flag: &'a Cell<bool>,
}

impl<'a> ReentrancyGuard<'a> {
    pub fn new(flag: &'a Cell<bool>) -> Self {
        flag.set(true);
        ReentrancyGuard { flag }
    }
}

impl Drop for ReentrancyGuard<'_> {
    fn drop(&mut self) {
        self.flag.set(false);
    }
}

/// The transition table built by [`crate::tool_base::Tool::set_transitions`].
///
/// `Transitions::go` is the analogue of `TOOL_INTERACTIVE::Go( handler,
/// conditions )`: it associates an event condition list with the async handler
/// factory to run when a matching event arrives.
#[derive(Default)]
pub struct Transitions {
    pub(crate) entries: Vec<(EventList, HandlerFactory)>,
}

impl Transitions {
    pub fn new() -> Self {
        Transitions { entries: Vec::new() }
    }

    /// `Go( handler, conditions )` — register an async handler for `conditions`.
    ///
    /// `handler` is called as `handler(ctx, initial_event)` and must return the
    /// handler future, e.g.:
    /// ```ignore
    /// t.go(ACTIVATE_EVENT.into(), move |ctx, ev| Box::pin(async move {
    ///     while let Some(e) = ctx.wait(WAIT_LIST.clone()).await { /* ... */ }
    ///     0
    /// }));
    /// ```
    pub fn go<C, F>(&mut self, conditions: C, handler: F)
    where
        C: Into<EventList>,
        F: Fn(ToolCtx, ToolEvent) -> BoxFuture + 'static,
    {
        self.entries.push((conditions.into(), Rc::new(handler)));
    }
}
