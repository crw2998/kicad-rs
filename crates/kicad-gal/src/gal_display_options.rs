//! Port of `include/gal/gal_display_options.h` and
//! `common/gal/gal_display_options.cpp`.
//!
//! The C++ class is an observable that GAL subscribes to; in Rust the options
//! are a plain value struct passed to [`crate::Gal::update_display_options`]
//! (the equivalent of `OnGalDisplayOptionsChanged`).

/// `GRID_STYLE`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridStyle {
    /// Use dots for the grid.
    Dots,
    /// Use lines for the grid.
    Lines,
    /// Use small crosses instead of dots for the grid.
    SmallCross,
}

/// `GAL_ANTIALIASING_MODE`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GalAntialiasingMode {
    /// `AA_NONE` — the T1 parity mode.
    None,
    /// `AA_FAST` (Cairo: `CAIRO_ANTIALIAS_FAST`).
    Fast,
    /// `AA_HIGHQUALITY` (Cairo: `CAIRO_ANTIALIAS_GOOD`).
    HighQuality,
}

/// `GRID_SNAPPING`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridSnapping {
    Always,
    WithGrid,
    Never,
}

/// `CROSS_HAIR_MODE`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrossHairMode {
    SmallCross,
    FullscreenCross,
    FullscreenDiagonal,
}

/// `GAL_DISPLAY_OPTIONS`
#[derive(Debug, Clone, PartialEq)]
pub struct GalDisplayOptions {
    pub antialiasing_mode: GalAntialiasingMode,
    /// `m_gridStyle` — the grid style to draw the grid in.
    pub grid_style: GridStyle,
    /// `m_gridSnapping` — snapping options for the grid.
    pub grid_snapping: GridSnapping,
    /// `m_gridLineWidth` — thickness to render grid lines/dots.
    pub grid_line_width: f64,
    /// `m_gridMinSpacing` — minimum pixel distance between displayed grid
    /// lines.
    pub grid_min_spacing: f64,
    /// `m_axesEnabled` — whether or not to draw the coordinate system axes.
    pub axes_enabled: bool,
    /// `m_crossHairMode` — crosshair drawing mode.
    pub cross_hair_mode: CrossHairMode,
    /// `m_forceDisplayCursor` — force cursor display.
    pub force_display_cursor: bool,
    /// `m_scaleFactor` — the pixel scale factor (>1 for hi-DPI displays).
    /// `DPI_SCALING::GetDefaultScaleFactor()` is 1.0.
    pub scale_factor: f64,
}

impl Default for GalDisplayOptions {
    /// `GAL_DISPLAY_OPTIONS::GAL_DISPLAY_OPTIONS()`
    /// (`common/gal/gal_display_options.cpp:47-57`).
    fn default() -> Self {
        GalDisplayOptions {
            antialiasing_mode: GalAntialiasingMode::None,
            grid_style: GridStyle::Dots,
            grid_snapping: GridSnapping::Always,
            grid_line_width: 1.0,
            grid_min_spacing: 10.0,
            axes_enabled: false,
            cross_hair_mode: CrossHairMode::SmallCross,
            force_display_cursor: false,
            scale_factor: 1.0,
        }
    }
}
