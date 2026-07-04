//! Display options consumed by the painter.
//!
//! Flattens the C++ option sources into one value struct:
//! - `PCB_DISPLAY_OPTIONS` (`include/pcb_display_options.h`) — zone display
//!   mode, high-contrast mode, net color mode, per-class opacities (loaded
//!   from the project's `.kicad_prl` in real pcbnew).
//! - `PCBNEW_SETTINGS::m_Display` (`pcbnew/pcbnew_settings.h`) — the
//!   `pcbnew.json` `pcb_display` section (fill modes, net names, clearance
//!   display).
//! - `PCB_VIEWERS_SETTINGS_BASE::m_ViewersDisplay` — pad/graphics/text fill
//!   and pad numbers.

/// `ZONE_DISPLAY_MODE` (pcb_display_options.h).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoneDisplayMode {
    ShowFilled,
    ShowZoneOutline,
    /// Debug modes: filled areas are drawn without the fill (fracture
    /// borders / triangulation).
    ShowFractureBorders,
    ShowTriangulation,
}

impl ZoneDisplayMode {
    /// The `.kicad_prl` integer encoding (`board.zone_display_mode`).
    pub fn from_prl(v: i64) -> ZoneDisplayMode {
        match v {
            1 => ZoneDisplayMode::ShowZoneOutline,
            2 => ZoneDisplayMode::ShowFractureBorders,
            3 => ZoneDisplayMode::ShowTriangulation,
            _ => ZoneDisplayMode::ShowFilled,
        }
    }
}

/// `HIGH_CONTRAST_MODE` (pcb_display_options.h).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HighContrastMode {
    Normal,
    Dimmed,
    Hidden,
}

impl HighContrastMode {
    /// The `.kicad_prl` integer encoding (`board.high_contrast_mode`).
    pub fn from_prl(v: i64) -> HighContrastMode {
        match v {
            1 => HighContrastMode::Dimmed,
            2 => HighContrastMode::Hidden,
            _ => HighContrastMode::Normal,
        }
    }
}

/// `NET_COLOR_MODE` (pcb_display_options.h).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetColorMode {
    Off,
    Ratsnest,
    All,
}

impl NetColorMode {
    /// The `.kicad_prl` integer encoding (`board.net_color_mode`).
    pub fn from_prl(v: i64) -> NetColorMode {
        match v {
            0 => NetColorMode::Off,
            2 => NetColorMode::All,
            _ => NetColorMode::Ratsnest,
        }
    }
}

/// `TRACK_CLEARANCE_MODE` (pcbnew_settings.h) — the `pcbnew.json`
/// `pcb_display.track_clearance_mode` integer.
pub const SHOW_WITH_VIA_ALWAYS: i32 = 4;

/// All display options the painter reads, with the KiCad shipped defaults.
#[derive(Debug, Clone)]
pub struct PcbDisplayConfig {
    // PCB_DISPLAY_OPTIONS (project-local, .kicad_prl)
    pub zone_display_mode: ZoneDisplayMode,
    pub contrast_mode_display: HighContrastMode,
    pub net_color_mode: NetColorMode,
    pub track_opacity: f64,
    pub via_opacity: f64,
    pub pad_opacity: f64,
    pub zone_opacity: f64,
    pub image_opacity: f64,
    pub filled_shape_opacity: f64,

    // PCBNEW_SETTINGS::m_Display (pcbnew.json pcb_display)
    /// `m_NetNames`: 0 none / 1 pads / 2 tracks / 3 both.
    pub net_names_mode: i32,
    /// `m_DisplayPcbTrackFill` (`track_fill`).
    pub track_fill: bool,
    /// `m_DisplayViaFill` (`via_fill`).
    pub via_fill: bool,
    /// `m_TrackClearance` (`track_clearance_mode`).
    pub track_clearance_mode: i32,
    /// `m_PadClearance` (`pad_clearance`).
    pub pad_clearance: bool,
    /// master-only `m_UseViaColorForNormalTHPadstacks` (default false).
    pub use_via_color_for_normal_th_padstacks: bool,

    // PCB_VIEWERS_SETTINGS_BASE::m_ViewersDisplay
    /// `m_DisplayPadFill` (`pad_fill`).
    pub pad_fill: bool,
    /// `m_DisplayGraphicsFill` (`graphics_fill`).
    pub graphics_fill: bool,
    /// `m_DisplayTextFill` (`text_fill`).
    pub text_fill: bool,
    /// `m_DisplayPadNumbers` (`pad_numbers`).
    pub pad_numbers: bool,
}

impl Default for PcbDisplayConfig {
    fn default() -> Self {
        PcbDisplayConfig {
            zone_display_mode: ZoneDisplayMode::ShowFilled,
            contrast_mode_display: HighContrastMode::Normal,
            net_color_mode: NetColorMode::Ratsnest,
            track_opacity: 1.0,
            via_opacity: 1.0,
            pad_opacity: 1.0,
            // PROJECT_LOCAL_SETTINGS defaults (project_local_settings.cpp):
            // zones 0.6, images 0.6, everything else 1.0.
            zone_opacity: 0.6,
            image_opacity: 0.6,
            filled_shape_opacity: 1.0,
            net_names_mode: 3,
            track_fill: true,
            via_fill: true,
            track_clearance_mode: 2,
            pad_clearance: true,
            use_via_color_for_normal_th_padstacks: false,
            pad_fill: true,
            graphics_fill: true,
            text_fill: true,
            pad_numbers: true,
        }
    }
}
