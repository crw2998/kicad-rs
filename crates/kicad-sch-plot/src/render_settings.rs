//! `SCH_RENDER_SETTINGS` defaults relevant to plotting
//! (`eeschema/sch_render_settings.cpp`).

use kicad_core::base_units::SCH_IU_SCALE;

/// `DEFAULT_LINE_WIDTH_MILS` (6 mils) in schematic IU — the schematic default
/// pen width and `SCH_RENDER_SETTINGS::GetDefaultPenWidth()`.
pub const DEFAULT_LINE_WIDTH_MILS: i32 = 6;

/// Default net-class wire width (6 mils) used when a wire carries no explicit
/// stroke width (`NETCLASS::GetWireWidth()` default).
pub const DEFAULT_WIRE_WIDTH_MILS: i32 = 6;

/// Default net-class bus width (12 mils) (`NETCLASS::GetBusWidth()` default).
pub const DEFAULT_BUS_WIDTH_MILS: i32 = 12;

/// Schematic IU per mil = 254.  `schIUScale.IU_PER_MILS`.
pub fn iu_per_mils() -> f64 {
    SCH_IU_SCALE.iu_per_mils
}

/// `SCH_RENDER_SETTINGS::GetDefaultPenWidth()` — 6 mils.
pub fn default_pen_width() -> i32 {
    SCH_IU_SCALE.mils_to_iu(DEFAULT_LINE_WIDTH_MILS)
}

/// `SCH_RENDER_SETTINGS::m_minPenWidth` — `ADVANCED_CFG MinPlotPenWidth`
/// (0.0212 mm) × `schIUScale.IU_PER_MM` (1e4) = 212 IU.
pub fn min_pen_width() -> i32 {
    (0.0212 * SCH_IU_SCALE.iu_per_mm).round() as i32
}
