//! `TEARDROP_PARAMETERS` (`pcbnew/teardrop/teardrop_parameters.h`).
//!
//! Per-item teardrop settings serialized as `(teardrops ...)` on pads, vias
//! and tracks (`pcb_io_kicad_sexpr.cpp:782` `formatTeardropParameters`).

use kicad_core::base_units::PCB_IU_SCALE;

/// `TARGET_TD` (`teardrop_parameters.h:34`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i8)]
pub enum TargetTd {
    Unknown = -1,
    Round = 0,
    Rect = 1,
    Track = 2,
}

impl TargetTd {
    /// `GetTeardropTargetCanonicalName`.
    pub fn canonical_name(self) -> &'static str {
        match self {
            TargetTd::Round => "td_round_shape",
            TargetTd::Rect => "td_rect_shape",
            TargetTd::Track => "td_track_end",
            TargetTd::Unknown => "td_unknown",
        }
    }
}

/// `TEARDROP_PARAMETERS` (`teardrop_parameters.h:49`).
#[derive(Debug, Clone, PartialEq)]
pub struct TeardropParameters {
    /// `m_TdMaxLen` — max allowed length in IU; <= 0 disables the constraint.
    pub td_max_len: i32,
    /// `m_TdMaxWidth` — max allowed height in IU; <= 0 disables.
    pub td_max_width: i32,
    /// `m_BestLengthRatio`.
    pub best_length_ratio: f64,
    /// `m_BestWidthRatio`.
    pub best_width_ratio: f64,
    /// `m_WidthtoSizeFilterRatio`.
    pub width_to_size_filter_ratio: f64,
    /// `m_CurvedEdges`.
    pub curved_edges: bool,
    /// `m_Enabled`.
    pub enabled: bool,
    /// `m_AllowUseTwoTracks`.
    pub allow_use_two_tracks: bool,
    /// `m_TdOnPadsInZones` — serialized inverted as `prefer_zone_connections`.
    pub td_on_pads_in_zones: bool,
}

impl Default for TeardropParameters {
    /// `TEARDROP_PARAMETERS::TEARDROP_PARAMETERS` (`teardrop_parameters.h:49`).
    fn default() -> Self {
        TeardropParameters {
            td_max_len: PCB_IU_SCALE.mm_to_iu(1.0),
            td_max_width: PCB_IU_SCALE.mm_to_iu(2.0),
            best_length_ratio: 0.5,
            best_width_ratio: 1.0,
            width_to_size_filter_ratio: 0.9,
            curved_edges: false,
            enabled: false,
            allow_use_two_tracks: true,
            td_on_pads_in_zones: false,
        }
    }
}

impl TeardropParameters {
    /// `isDefaultTeardropParameters` (`pcb_io_kicad_sexpr.cpp:766`): the
    /// writer omits the `(teardrops ...)` section if all compared fields
    /// equal the defaults.
    pub fn is_default(&self) -> bool {
        *self == TeardropParameters::default()
    }
}

/// `TEARDROP_PARAMETERS_LIST` (`teardrop_parameters.h:130`) — board-level
/// settings (stored in the project, not the board file, but used by the
/// teardrop generators).
#[derive(Debug, Clone, PartialEq)]
pub struct TeardropParametersList {
    /// Parameters for TARGET_ROUND / TARGET_RECT / TARGET_TRACK in order.
    pub params: [TeardropParameters; 3],
    pub target_vias: bool,
    pub target_pth_pads: bool,
    pub target_smd_pads: bool,
    pub target_track_to_track: bool,
    pub use_round_shapes_only: bool,
}

impl Default for TeardropParametersList {
    /// `TEARDROP_PARAMETERS_LIST::TEARDROP_PARAMETERS_LIST`
    /// (`teardrop_parameters.h:147`).
    fn default() -> Self {
        TeardropParametersList {
            params: [
                TeardropParameters::default(),
                TeardropParameters::default(),
                TeardropParameters::default(),
            ],
            target_vias: true,
            target_pth_pads: true,
            target_smd_pads: true,
            target_track_to_track: false,
            use_round_shapes_only: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Defaults from `teardrop_parameters.h:49` ctor.
    #[test]
    fn defaults() {
        let p = TeardropParameters::default();
        assert_eq!(p.td_max_len, 1_000_000);
        assert_eq!(p.td_max_width, 2_000_000);
        assert_eq!(p.best_length_ratio, 0.5);
        assert_eq!(p.best_width_ratio, 1.0);
        assert_eq!(p.width_to_size_filter_ratio, 0.9);
        assert!(!p.curved_edges && !p.enabled && !p.td_on_pads_in_zones);
        assert!(p.allow_use_two_tracks);
        assert!(p.is_default());
    }
}
