//! Tool registration: a generic [`OpTool`] wraps a family of `(TOOL_ACTION,
//! operation)` pairs and registers a transition per action on the
//! `kicad_tool::ToolManager`. `RunAction(name)` dispatches through the real
//! manager to the ported op.

use std::cell::RefCell;
use std::rc::Rc;

use kicad_tool::executor::Transitions;
use kicad_tool::tool_action::ToolAction;
use kicad_tool::tool_base::{ResetReason, Tool, ToolBaseData, ToolType};
use kicad_tool::ToolManager;

use crate::actions::{self, names};
use crate::ops::{self, AlignMode, DistributeMode, LockMode};
use crate::undo::EditorState;

type State = Rc<RefCell<EditorState>>;

/// An op bound to the shared editor state; returns the number of items it
/// staged (0 = no-op).
pub type OpFn = Rc<dyn Fn(&State) -> usize>;

/// A tool that owns a set of `(action, op)` handlers.
pub struct OpTool {
    base: ToolBaseData,
    state: State,
    handlers: Vec<(ToolAction, OpFn)>,
}

impl OpTool {
    pub fn new(name: &str, state: State, handlers: Vec<(ToolAction, OpFn)>) -> Self {
        OpTool { base: ToolBaseData::new(name, ToolType::Interactive), state, handlers }
    }
}

impl Tool for OpTool {
    fn base(&self) -> &ToolBaseData {
        &self.base
    }
    fn reset(&self, _reason: ResetReason) {}
    fn set_transitions(&self, t: &mut Transitions) {
        for (action, op) in &self.handlers {
            let state = self.state.clone();
            let op = op.clone();
            t.go(action.make_event(), move |_ctx, _ev| {
                let state = state.clone();
                let op = op.clone();
                Box::pin(async move {
                    op(&state);
                    0
                })
            });
        }
    }
}

fn find(acts: &[ToolAction], name: &str) -> ToolAction {
    acts.iter().find(|a| a.get_name() == name).cloned().expect("declared action")
}

/// Build a `ToolManager` with all Tier-A tool families registered against
/// `state`.
pub fn build_manager(state: State) -> ToolManager {
    let acts = actions::all_actions();

    let edit: Vec<(ToolAction, OpFn)> = vec![
        (find(&acts, names::ROTATE_CCW), Rc::new(|s: &State| ops::rotate(s, true))),
        (find(&acts, names::ROTATE_CW), Rc::new(|s: &State| ops::rotate(s, false))),
        (
            find(&acts, names::FLIP),
            Rc::new(|s: &State| ops::flip(s, default_flip_direction())),
        ),
        (
            find(&acts, names::MIRROR_H),
            Rc::new(|s: &State| ops::mirror(s, kicad_math::shape_arc::FlipDirection::LeftRight)),
        ),
        (
            find(&acts, names::MIRROR_V),
            Rc::new(|s: &State| ops::mirror(s, kicad_math::shape_arc::FlipDirection::TopBottom)),
        ),
        (find(&acts, names::SWAP), Rc::new(ops::swap)),
        (find(&acts, names::DELETE_FULL), Rc::new(|s: &State| ops::delete(s, true))),
        (find(&acts, names::CHANGE_TRACK_WIDTH), Rc::new(ops::change_track_width)),
    ];

    let interactive: Vec<(ToolAction, OpFn)> = vec![
        (find(&acts, names::DELETE), Rc::new(|s: &State| ops::delete(s, false))),
        (find(&acts, names::DUPLICATE), Rc::new(ops::duplicate_noop)),
    ];

    let editor_control: Vec<(ToolAction, OpFn)> = vec![
        (find(&acts, names::LOCK), Rc::new(|s: &State| ops::set_lock(s, LockMode::On))),
        (find(&acts, names::UNLOCK), Rc::new(|s: &State| ops::set_lock(s, LockMode::Off))),
        (find(&acts, names::TOGGLE_LOCK), Rc::new(|s: &State| ops::set_lock(s, LockMode::Toggle))),
        (find(&acts, names::ZONE_MERGE), Rc::new(ops::zone_merge)),
    ];

    let align: Vec<(ToolAction, OpFn)> = vec![
        (find(&acts, names::ALIGN_LEFT), Rc::new(|s: &State| ops::align(s, AlignMode::Left))),
        (find(&acts, names::ALIGN_RIGHT), Rc::new(|s: &State| ops::align(s, AlignMode::Right))),
        (find(&acts, names::ALIGN_TOP), Rc::new(|s: &State| ops::align(s, AlignMode::Top))),
        (find(&acts, names::ALIGN_BOTTOM), Rc::new(|s: &State| ops::align(s, AlignMode::Bottom))),
        (find(&acts, names::ALIGN_CENTER_X), Rc::new(|s: &State| ops::align(s, AlignMode::CenterX))),
        (find(&acts, names::ALIGN_CENTER_Y), Rc::new(|s: &State| ops::align(s, AlignMode::CenterY))),
        (
            find(&acts, names::DISTRIBUTE_H_CENTERS),
            Rc::new(|s: &State| ops::distribute(s, DistributeMode::HorizontalCenters)),
        ),
        (
            find(&acts, names::DISTRIBUTE_H_GAPS),
            Rc::new(|s: &State| ops::distribute(s, DistributeMode::HorizontalGaps)),
        ),
        (
            find(&acts, names::DISTRIBUTE_V_CENTERS),
            Rc::new(|s: &State| ops::distribute(s, DistributeMode::VerticalCenters)),
        ),
        (
            find(&acts, names::DISTRIBUTE_V_GAPS),
            Rc::new(|s: &State| ops::distribute(s, DistributeMode::VerticalGaps)),
        ),
    ];

    let zone_filler: Vec<(ToolAction, OpFn)> = vec![
        (find(&acts, names::ZONE_UNFILL_ALL), Rc::new(ops::zone_unfill_all)),
        (find(&acts, names::ZONE_FILL_ALL), Rc::new(ops::zone_fill_all)),
    ];

    let mut tm = ToolManager::new();
    for a in &acts {
        let _ = tm.register_action(a.clone());
    }
    tm.register_tool(Rc::new(OpTool::new("pcbnew.InteractiveEdit", state.clone(), edit)));
    tm.register_tool(Rc::new(OpTool::new("common.Interactive", state.clone(), interactive)));
    tm.register_tool(Rc::new(OpTool::new("pcbnew.EditorControl", state.clone(), editor_control)));
    tm.register_tool(Rc::new(OpTool::new("pcbnew.AlignAndDistribute", state.clone(), align)));
    tm.register_tool(Rc::new(OpTool::new("pcbnew.ZoneFiller", state, zone_filler)));
    tm.init_tools();
    tm
}

/// `PCBNEW_SETTINGS::m_FlipDirection` default. KiCad 9's pristine-config default
/// is LEFT_RIGHT (flip about the Y axis); `FOOTPRINT::Flip` implements it as a
/// mirror-Y followed by a 180° rotation. Verified against the oracle flip cases
/// (footprint orientation → 180, field angles preserved).
pub fn default_flip_direction() -> kicad_math::shape_arc::FlipDirection {
    kicad_math::shape_arc::FlipDirection::LeftRight
}
