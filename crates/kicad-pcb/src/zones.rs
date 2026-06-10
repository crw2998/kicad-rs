//! Shared zone enums (`pcbnew/zones.h`).

/// `ZONE_CONNECTION` (`zones.h:46`). How pads are covered by copper in zones.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i8)]
pub enum ZoneConnection {
    #[default]
    Inherited = -1,
    /// Pads are not covered.
    None = 0,
    /// Use thermal relief for pads.
    Thermal = 1,
    /// Pads are covered by copper.
    Full = 2,
    /// Thermal relief only for THT pads.
    ThtThermal = 3,
}
