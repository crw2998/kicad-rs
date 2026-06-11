//! Ported from `pcbnew/router/pns_routing_settings.h/.cpp` —
//! `PNS::ROUTING_SETTINGS` (data only).
//!
//! The C++ class is a `NESTED_SETTINGS` with JSON persistence; persistence
//! belongs to the settings/interface layer, so only the data and defaults
//! are ported here (defaults match the C++ constructor).

use crate::direction45::{CornerMode, Direction, Direction45};

/// `PNS::PNS_MODE` — routing modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PnsMode {
    /// Ignore collisions, mark obstacles.
    MarkObstacles = 0,
    /// Only shove.
    Shove,
    /// Only walk around.
    #[default]
    Walkaround,
}

/// `PNS::PNS_OPTIMIZATION_EFFORT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum OptimizationEffort {
    Low = 0,
    #[default]
    Medium = 1,
    Full = 2,
}

/// `TIME_LIMIT` is just a millisecond budget here (the wall-clock methods
/// belong to the algorithm layer).
pub type TimeLimitMs = i64;

/// `PNS::ROUTING_SETTINGS`.
#[derive(Clone, Debug)]
pub struct RoutingSettings {
    pub shove_vias: bool,
    pub start_diagonal: bool,
    pub remove_loops: bool,
    pub smart_pads: bool,
    pub suggest_finish: bool,
    pub follow_mouse: bool,
    pub jump_over_obstacles: bool,
    pub smooth_dragged_segments: bool,
    pub allow_drc_violations: bool,
    pub free_angle_mode: bool,
    pub snap_to_tracks: bool,
    pub snap_to_pads: bool,
    pub optimize_entire_dragged_track: bool,
    pub auto_posture: bool,
    pub fix_all_segments: bool,

    pub corner_mode: CornerMode,

    pub routing_mode: PnsMode,
    pub optimizer_effort: OptimizationEffort,

    pub walkaround_iteration_limit: i32,
    pub shove_iteration_limit: i32,
    pub via_force_prop_iteration_limit: i32,
    pub walkaround_hug_length_threshold: f64,

    pub shove_time_limit: TimeLimitMs,
    pub walkaround_time_limit: TimeLimitMs,
}

impl Default for RoutingSettings {
    /// Defaults from the `ROUTING_SETTINGS` constructor.
    fn default() -> Self {
        RoutingSettings {
            routing_mode: PnsMode::Walkaround,
            optimizer_effort: OptimizationEffort::Medium,
            remove_loops: true,
            smart_pads: true,
            shove_vias: true,
            suggest_finish: false,
            follow_mouse: true,
            start_diagonal: false,
            shove_iteration_limit: 250,
            shove_time_limit: 1000,
            walkaround_iteration_limit: 40,
            jump_over_obstacles: false,
            smooth_dragged_segments: true,
            allow_drc_violations: false,
            free_angle_mode: false,
            snap_to_tracks: false,
            snap_to_pads: false,
            optimize_entire_dragged_track: false,
            corner_mode: CornerMode::Mitered45,
            walkaround_hug_length_threshold: 1.5,
            auto_posture: true,
            fix_all_segments: true,
            via_force_prop_iteration_limit: 40,
            walkaround_time_limit: 0,
        }
    }
}

impl RoutingSettings {
    /// `FollowMouse()`
    pub fn follow_mouse(&self) -> bool {
        self.follow_mouse && self.routing_mode != PnsMode::MarkObstacles
    }

    /// `AllowDRCViolations()`
    pub fn allow_drc_violations(&self) -> bool {
        self.routing_mode == PnsMode::MarkObstacles && self.allow_drc_violations
    }

    /// `InitialDirection()`
    pub fn initial_direction(&self) -> Direction45 {
        if self.start_diagonal {
            Direction45::new(Direction::NE)
        } else {
            Direction45::new(Direction::N)
        }
    }
}
