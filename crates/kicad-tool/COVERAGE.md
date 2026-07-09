# kicad-tool — COVERAGE

Faithful port of KiCad's `common/tool/` framework core, with the libcontext
stackful coroutines replaced by a hand-rolled single-threaded `async`/`await`
executor. C++ paths are relative to `/root/workspace/kicad`.

## C++ → Rust module map

| C++ source | Rust module | Status |
|---|---|---|
| `include/tool/tool_action.h`, `common/tool/tool_action.cpp` | `tool_action.rs` | Ported: `TOOL_ACTION`, `TOOL_ACTION_ARGS` (fluent builder), `TOOL_ACTION_GROUP`, scopes, `AF_*` flags, `TOOLBAR_STATE(_FLAGS)`, `MakeEvent`, `GetToolName`, UI-id logic, typed `GetParam`. |
| `include/tool/action_manager.h`, `common/tool/action_manager.cpp` | `action_manager.rs` | Ported: registry (unique dotted names + monotonic ids), UI-id index, `ACTION_CONDITIONS`, hotkey index/`UpdateHotKeys`/`processHotKey`, `RunHotKey` key normalisation + Shift fall-back (`actions_for_hotkey`). |
| `include/tool/selection_conditions.h` | `action_manager.rs` | Ported subset: `SELECTION_CONDITION` functor, `SELECTION_CONDITIONS::{ShowAlways,ShowNever,NotEmpty,Empty,Count,MoreThan,HasType}`, `&&`/`\|\|`/`!` combinators, a reduced `SELECTION` (item type tags). |
| `include/tool/tool_event.h`, `common/tool/tool_event.cpp` | `tool_event.rs` | Ported: `TC_/TA_/BUT_/MD_` enums, three constructors, `init`, `Matches` (both BUGFIX branches), full predicate set, `Parameter<T>`, commit + synchronous-state slots, `TOOL_EVENT_LIST` + `\|\|` (as `\|`), `EVENTS::{Selected,Unselected,Cleared,PointSelected}`, `Format`. |
| `include/tool/tool_base.h`, `include/tool/tool_interactive.h` | `tool_base.rs` | Ported as traits: `Tool` (`TOOL_BASE`) + `InteractiveTool`, `ToolBaseData` (name/type/id), `TOOL_TYPE`, `RESET_REASON`. |
| `include/tool/coroutine.h`; `TOOL_INTERACTIVE::Wait/Go` (`common/tool/tool_interactive.cpp`) | `executor.rs` | Reimplemented as async: `Coroutine` (Call/Resume/Running/KiYield), `ToolCtx::wait` (`Wait`), `Transitions::go` (`Go`), `WaitFuture`, `ReentrancyGuard`, deferred `Outbound` post-event/post-action. |
| `include/tool/tool_manager.h`, `common/tool/tool_manager.cpp` | `tool_manager.rs` | Ported: registration, `TOOL_STATE` (+Push/Pop/stack), `InvokeTool`, `RunAction`/`PostAction`/`RunSynchronousAction`, `ProcessEvent`/`PostEvent`, `dispatchInternal`/`dispatchActivation`/`processEvent`, `DispatchHotKey`/`RunHotKey`, `finishTool`, `setActiveState` (VC snapshot), shutdown, priorities, queue draining. |
| `common/tool/tool_dispatcher.cpp` (`handleMouseButton`, thresholds) | `scripted_events.rs` | Ported the click/drag conditioning as a data-driven synthesized event source + JSON script parser. |
| `include/commit.h`, `common/commit.cpp` | `commit.rs` | Ported: `CHANGE_TYPE`, `COMMIT_LINE`, `Stage`/`Add`/`Remove`/`Modify`/`Modified`/`Unstage`, dedup sets, pre-image clones, `GetStatus`, `convert`, `Push`/`Revert` as `CommitHost` trait hooks. |
| `include/ki_any.h` | `any.rs` | `AnyValue` — cloneable type-erased box + fallible typed accessor. |
| `math/vector2d.h` (`VECTOR2D`) | `vec2.rs` | Minimal double `Vec2` (see Deviations). |

## Coroutine → async mapping (with file:line cites)

The C++ tool loop is a stackful coroutine (`COROUTINE<int, const TOOL_EVENT&>`,
`coroutine.h`) whose handler yields at `Wait()` and is resumed by the
dispatcher. We keep the *exact same control flow* but drive it with a boxed
`Future` polled by a noop-waker, single-threaded executor.

| C++ concept | C++ site | Rust equivalent |
|---|---|---|
| Handler `int (T::*)(const TOOL_EVENT&)` run on a coroutine stack | `tool_manager.cpp:846` (`new COROUTINE(func_copy)`), `:857` (`Call`) | `async fn(ToolCtx, ToolEvent) -> i32` future built by a `HandlerFactory` (`executor.rs`), first-polled by `Coroutine::call`. |
| `COROUTINE::Call(arg)` returns `Running()` | `coroutine.h:286`, `:381` | `Coroutine::call` polls once; `Poll::Pending` ⇒ still running, `Poll::Ready` ⇒ finished. |
| `Wait(list)` → `ScheduleWait` sets `pendingWait`/`waitEvents`, then `KiYield()` | `tool_interactive.cpp:71`, `tool_manager.cpp:727-741`, `coroutine.h:249` | `ToolCtx::wait(list).await`: `WaitFuture` first poll records the list into `CoState.wait_request` and returns `Poll::Pending` (== KiYield). Manager copies it into `TOOL_STATE.pending_wait`/`wait_events` in `after_step`. |
| Dispatcher wakes a parked tool: match `waitEvents`, set `wakeupEvent`, clear `pendingWait`, `Resume()` | `tool_manager.cpp:780-795` | `dispatch_internal` wake loop: match `wait_events`, set `wakeup_event`, clear `pending_wait`, `Coroutine::resume(Some(event))`. |
| `ScheduleWait` returns `&wakeupEvent` after resume (or `nullptr` if `shutdown`) | `tool_manager.cpp:744-747` | `WaitFuture` second poll resolves to `Some(event)` from `CoState.resume_event`, or `None` if `CoState.shutdown`. |
| Handler state persists across `KiYield` on the coroutine stack | `coroutine.h` (own stack) | Handler locals persist inside the `Future`'s state machine across `.await`. |
| Coroutine finished ⇒ `!Running()` ⇒ `finishTool` | `tool_manager.cpp:797-801`, `:860-861` | `call`/`resume` return `false` ⇒ `finish_tool`. |
| `TOOL_STATE::Push/Pop` for nested `Go` while a coroutine runs | `tool_manager.cpp:162-188`, `:839-846` | `ToolState::push/pop` moves the coroutine + runtime fields onto `state_stack`; nested handler runs; `pop` restores. |
| `PassEvent` early-out after a wake | `tool_manager.cpp:804-812` | after wake, `if !st.wakeup_event.pass_event() { return true; }`. |
| `REENTRANCY_GUARD` | `tool_interactive.h:38-53` | `executor::ReentrancyGuard` (RAII `Cell<bool>`). |
| `ShutdownTool`: wake with null event to break loops | `tool_manager.cpp:564-599` | `shutdown_tool` sets `CoState.shutdown` via `Coroutine::resume(None)`. |

The executor uses `std::task::Waker::noop()` — no real wakers, no threads, no
`unsafe`. It is stepped **only** by `dispatch_internal`; a `Poll::Pending`
return is treated exactly as a coroutine that `KiYield`ed.

## Deliberate deviations (documented)

1. **Coroutines → async.** Stackful libcontext coroutines become boxed futures
   polled by a noop-waker executor. Control flow, ordering and reentrancy are
   preserved; the mechanism differs (see mapping). No `unsafe`, wasm-clean.
2. **In-handler manager calls are deferred.** A handler cannot re-enter the
   borrowed `ToolManager` mid-poll, so `ctx.post_event`/`ctx.post_action` queue
   requests into `CoState.outbox`, drained by `after_step` after the poll. This
   is `PostEvent`/`PostAction` semantics. C++ also supports a synchronous
   in-handler `RunAction(now=true)` (recursive `processEvent`); that specific
   *nested-synchronous* form is not offered — app-level `RunAction`/
   `RunSynchronousAction` remain synchronous. The action/gesture oracles (M4)
   are the safety net for this, per `docs/gui-plan.md §7`.
3. **No global static action list.** C++ `TOOL_ACTION`s self-register into a
   process-global `ACTION_MANAGER::GetActionList()` at construction. We register
   explicitly via `ActionManager::register_action` (thread-safe, no global
   mutable state). `MakeActionId`/`MakeToolId` are per-manager monotonic.
4. **Deterministic transition ordering.** `dispatchInternal`'s transition loop
   iterates `std::map<TOOL_BASE*, TOOL_STATE*>` — pointer-keyed, unspecified
   order. We iterate **registration order** (`tool_order`) so "only the first
   tool gets a command event" is deterministic. (Real tools use disjoint event
   lists, so the observable behaviour matches; determinism matters per the
   `kicad-ground-stitching` memory note.)
5. **Default alt hotkey is applied.** C++ `processHotKey` resets only `m_hotKey`,
   leaving `m_hotKeyAlt` at 0 unless the user config overrides it (so
   `DefaultHotkeyAlt` is a latent no-op). `reset_hotkey_to_default` also restores
   the alt default so both default hotkeys register.
6. **`IsCancelInteractive` matches by name + `TA_CANCEL_TOOL` only.** The C++
   also compares `command_id == cancelInteractive.GetId()`; that id only exists
   after registration, so the free-standing `ToolEvent` predicate uses the
   command string constant + `TA_CANCEL_TOOL` (covers the dispatcher's cancel
   events). Likewise `IsPointEditor` matches by the `"PointEditor"` substring
   only (drops the id comparison).
7. **UI-only surface omitted.** Context menus (`DispatchContextMenu`,
   `ACTION_MENU`, `CMENU_*` beyond the `ContextMenuTrigger` enum), wx status-bar
   `UpdateUI`, `WarpAfterContextMenu`, mouse warping, `GetTool<T>()` by C++ RTTI,
   and the wx/GTK glue in `TOOL_DISPATCHER` (`wxEvent` translation, keyboard
   quirks) are not ported — no GUI in this crate. The `TOOL_DISPATCHER`
   *conditioning logic* (drag/click thresholds) is ported into `scripted_events`.
8. **`VC_SETTINGS` reduced.** `setActiveState`'s per-tool view-controls snapshot
   is modelled with a minimal `VcSettings` (force-cursor/forced-position/
   auto-pan) sufficient to exercise save/restore across tool switches; the
   context-menu cursor-override branch of `saveViewControls` is omitted with the
   menus.
9. **`COMMIT` is generic + `BASE_SCREEN` omitted.** The abstract base is
   `Commit<H: CommitHost>` (the concrete `BOARD_COMMIT` lands in
   `kicad-pcb-tools`). `EDA_ITEM*` identity → `PartialEq` on the host item type;
   the multi-sheet `BASE_SCREEN` argument is dropped (single-model commit). The
   `TOOL_EVENT` commit slot is a type-erased `Rc<RefCell<dyn Any>>` the consuming
   tool downcasts — this is the seam `kicad-pcb-tools` plugs `BOARD_COMMIT` into.
10. **`Vec2` local type.** `VECTOR2D` is a dependency-free local `Vec2` rather
    than `kicad-math::Vector2<f64>`, to keep this crate off the heavy geometry
    dependency tree (i_overlay/i_triangle/kurbo/rstar) for fast, RAM-light
    builds. Only a pair of doubles is needed for event positions.

## Verification

Hand-written suite (no C++ unit tests exist for this subsystem), 79 tests:

| File | Tests | Area |
|---|---|---|
| `tests/matches_truth_table.rs` | 13 (incl. a 32-case truth table) | `Matches` semantics + BUGFIX branches + predicate set + `\|\|` list building |
| `tests/action_registry.rs` | 18 | registration, name/id/dup collisions, hotkeys/overrides, conditions, groups, params, UI ids |
| `tests/manager_scenarios.rs` | 13 | activation stack + priority, transition order, message broadcast, pendingWait-vs-transition, PassEvent, nested invoke + state stack, synchronous action w/ commit slot, queue draining |
| `tests/executor_async.rs` | 8 | wait receives matching events in order, filtering, cancel/shutdown unwind, state across awaits, reentrancy guard, deferred post-event |
| `tests/scripted_events.rs` | 13 | click vs drag threshold (incl. boundary), granular/convenience inputs, drag origin/delta, keys/cancel/action, JSON round-trip + errors |
| `tests/commit.rs` | 14 | Add/Remove/Modify staging, dedup, pre-image clones, undo-level remap, Push/Revert hooks, conversions, stage-picked, unstage |

`cargo test -p kicad-tool -j1 -- --test-threads=1` → all green.
`cargo clippy -p kicad-tool --all-targets -- -D warnings` → clean.
`cargo check --target wasm32-unknown-unknown -p kicad-tool` → clean (in
`scripts/check-wasm.sh`).

## What `kicad-pcb-tools` (next wave) must know

- Implement `CommitHost` for `BOARD_COMMIT`: `Item = BOARD_ITEM` handle,
  `undo_level_item` = pad→footprint remap etc., `make_image` = deep clone,
  `push_changes` = the view/connectivity/undo-list/zone-refill train,
  `revert_changes` = restore. Wrap it with `commit_slot()` to pass through the
  `TOOL_EVENT` commit slot; retrieve via `ev.commit()` + downcast.
- Interactive tools implement `Tool` + register handlers in `set_transitions`
  via `Transitions::go(cond, |ctx, ev| Box::pin(async move { ... }))`. The
  activation action's name must equal the tool name (as in KiCad) so
  `invoke_tool` reaches it. Park with `ctx.wait(list).await`; `None` = shutdown.
- In-handler action invocation is **deferred** (`ctx.post_action`); if a tool
  needs a truly synchronous sub-action, drive it from the app side via
  `run_synchronous_action` (commit + synchronous-state slot) rather than
  re-entering the manager from inside a handler.
- Selection/snapping (`PCB_SELECTION_TOOL`, `PCB_GRID_HELPER`) supply the
  `Selection` fed to `ActionManager` conditions and the world positions used to
  build events; `ScriptedEventSource` is the headless driver (`pcbui act`).
- Ports needing UI (context menus, status bar, mouse warp) have no seam here by
  design — route them through the binary/GUI layer.
