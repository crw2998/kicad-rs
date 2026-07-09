//! `TOOL_ACTION` declarations, names/scopes verbatim from
//! `pcbnew/tools/pcb_actions.cpp` + `common/tool/actions.cpp`. Only the
//! Tier-A mutating actions the tool layer implements are declared here; the
//! full 562-action inventory lives in `docs/ACTIONS-PARITY.md`.
//!
//! Note the KiCad name `mirrorHoriontally` is misspelled in the C++ and is
//! reproduced verbatim (the IPC `RunAction` string must match exactly).

use kicad_tool::tool_action::{ToolAction, ToolActionArgs, ToolActionScope};
use kicad_tool::tool_event::{MD_ALT, MD_CTRL, MD_SHIFT};

/// `WXK_DELETE` (wx/defs.h).
const WXK_DELETE: i32 = 127;

/// The action name each op is bound to.
pub mod names {
    // EDIT_TOOL family (pcbnew.InteractiveEdit.*)
    pub const ROTATE_CCW: &str = "pcbnew.InteractiveEdit.rotateCcw";
    pub const ROTATE_CW: &str = "pcbnew.InteractiveEdit.rotateCw";
    pub const FLIP: &str = "pcbnew.InteractiveEdit.flip";
    pub const MIRROR_H: &str = "pcbnew.InteractiveEdit.mirrorHoriontally";
    pub const MIRROR_V: &str = "pcbnew.InteractiveEdit.mirrorVertically";
    pub const SWAP: &str = "pcbnew.InteractiveEdit.swap";
    pub const DELETE_FULL: &str = "pcbnew.InteractiveEdit.deleteFull";
    pub const CHANGE_TRACK_WIDTH: &str = "pcbnew.InteractiveEdit.changeTrackWidth";

    // common.Interactive.*
    pub const DELETE: &str = "common.Interactive.delete";
    pub const DUPLICATE: &str = "common.Interactive.duplicate";

    // BOARD_EDITOR_CONTROL (pcbnew.EditorControl.*)
    pub const LOCK: &str = "pcbnew.EditorControl.lock";
    pub const UNLOCK: &str = "pcbnew.EditorControl.unlock";
    pub const TOGGLE_LOCK: &str = "pcbnew.EditorControl.toggleLock";
    pub const ZONE_MERGE: &str = "pcbnew.EditorControl.zoneMerge";

    // ALIGN_DISTRIBUTE_TOOL (pcbnew.AlignAndDistribute.*)
    pub const ALIGN_LEFT: &str = "pcbnew.AlignAndDistribute.alignLeft";
    pub const ALIGN_RIGHT: &str = "pcbnew.AlignAndDistribute.alignRight";
    pub const ALIGN_TOP: &str = "pcbnew.AlignAndDistribute.alignTop";
    pub const ALIGN_BOTTOM: &str = "pcbnew.AlignAndDistribute.alignBottom";
    pub const ALIGN_CENTER_X: &str = "pcbnew.AlignAndDistribute.alignCenterX";
    pub const ALIGN_CENTER_Y: &str = "pcbnew.AlignAndDistribute.alignCenterY";
    pub const DISTRIBUTE_H_CENTERS: &str = "pcbnew.AlignAndDistribute.distributeHorizontallyCenters";
    pub const DISTRIBUTE_H_GAPS: &str = "pcbnew.AlignAndDistribute.distributeHorizontallyGaps";
    pub const DISTRIBUTE_V_CENTERS: &str = "pcbnew.AlignAndDistribute.distributeVerticallyCenters";
    pub const DISTRIBUTE_V_GAPS: &str = "pcbnew.AlignAndDistribute.distributeVerticallyGaps";

    // ZONE_FILLER_TOOL (pcbnew.ZoneFiller.*)
    pub const ZONE_UNFILL_ALL: &str = "pcbnew.ZoneFiller.zoneUnfillAll";
    pub const ZONE_FILL_ALL: &str = "pcbnew.ZoneFiller.zoneFillAll";
}

/// `(name, friendly-name, default-hotkey)` for every declared action, in a
/// stable order. Hotkeys verbatim from `pcb_actions.cpp` / `actions.cpp`
/// (0 = none declared).
pub const DECLARED: &[(&str, &str, i32)] = &[
    (names::ROTATE_CCW, "Rotate Counterclockwise", 'R' as i32),
    (names::ROTATE_CW, "Rotate Clockwise", MD_SHIFT as i32 | 'R' as i32),
    (names::FLIP, "Change Side / Flip", 'F' as i32),
    (names::MIRROR_H, "Mirror Horizontally", 0),
    (names::MIRROR_V, "Mirror Vertically", 0),
    (names::SWAP, "Swap", MD_ALT as i32 | 'S' as i32),
    (names::DELETE_FULL, "Delete Full Track", MD_SHIFT as i32 | WXK_DELETE),
    (names::CHANGE_TRACK_WIDTH, "Change Track Width", 0),
    (names::DELETE, "Delete", WXK_DELETE),
    (names::DUPLICATE, "Duplicate", MD_CTRL as i32 | 'D' as i32),
    (names::LOCK, "Lock", 0),
    (names::UNLOCK, "Unlock", 0),
    (names::TOGGLE_LOCK, "Toggle Lock", 'L' as i32),
    (names::ZONE_MERGE, "Merge Zones", 0),
    (names::ALIGN_LEFT, "Align to Left", 0),
    (names::ALIGN_RIGHT, "Align to Right", 0),
    (names::ALIGN_TOP, "Align to Top", 0),
    (names::ALIGN_BOTTOM, "Align to Bottom", 0),
    (names::ALIGN_CENTER_X, "Align to Horizontal Center", 0),
    (names::ALIGN_CENTER_Y, "Align to Vertical Center", 0),
    (names::DISTRIBUTE_H_CENTERS, "Distribute Horizontally by Centers", 0),
    (names::DISTRIBUTE_H_GAPS, "Distribute Horizontally by Gaps", 0),
    (names::DISTRIBUTE_V_CENTERS, "Distribute Vertically by Centers", 0),
    (names::DISTRIBUTE_V_GAPS, "Distribute Vertically by Gaps", 0),
    (names::ZONE_UNFILL_ALL, "Unfill All Zones", MD_CTRL as i32 | 'B' as i32),
    (names::ZONE_FILL_ALL, "Fill All Zones", 'B' as i32),
];

/// Build a `TOOL_ACTION` for one declared action.
pub fn make_action(name: &str, friendly: &str, hotkey: i32) -> ToolAction {
    ToolActionArgs::new()
        .name(name)
        .friendly_name(friendly)
        .scope(ToolActionScope::Global)
        .default_hotkey(hotkey)
        .finish()
}

/// All declared actions as `TOOL_ACTION`s (unregistered).
pub fn all_actions() -> Vec<ToolAction> {
    DECLARED.iter().map(|(n, f, hk)| make_action(n, f, *hk)).collect()
}
