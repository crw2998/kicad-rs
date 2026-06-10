//! Shared plot types ported from `include/plotters/plotter.h`,
//! `include/eda_shape.h` (`FILL_T`), `include/stroke_params.h`
//! (`LINE_STYLE`), `include/gal/color4d.h` (minimal `COLOR4D`) and
//! `include/render_settings.h` (the small subset the plotters use).

use crate::gbr_metadata::GbrMetadata;

/// `PLOTTER::DO_NOT_SET_LINE_WIDTH` — skip pen selection.
pub const DO_NOT_SET_LINE_WIDTH: i32 = -2;
/// `PLOTTER::USE_DEFAULT_LINE_WIDTH` — use the default pen.
pub const USE_DEFAULT_LINE_WIDTH: i32 = -1;

/// `PLOT_FORMAT` (`plotter.h:63`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlotFormat {
    Hpgl,
    Gerber,
    Post,
    Dxf,
    Pdf,
    Svg,
    Png,
}

/// `DXF_OUTLINE_MODE` (`plotter.h:80`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DxfOutlineMode {
    Sketch,
    Filled,
}

/// `PLOT_TEXT_MODE` (`plotter.h:99`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlotTextMode {
    Stroke,
    Native,
    Phantom,
    Default,
}

/// `FILL_T` (`eda_shape.h:62`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillType {
    NoFill,
    FilledShape,
    FilledWithBgBodycolor,
    FilledWithColor,
    Hatch,
    ReverseHatch,
    CrossHatch,
}

impl FillType {
    /// True for any fill other than `NO_FILL`.
    pub fn is_filled(self) -> bool {
        self != FillType::NoFill
    }
}

/// `LINE_STYLE` (`stroke_params.h:45`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineStyle {
    Default,
    Solid,
    Dash,
    Dot,
    DashDot,
    DashDotDot,
}

/// Minimal `KIGFX::COLOR4D` (`gal/color4d.h`): rgba in 0.0..=1.0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color4D {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Color4D {
    pub const BLACK: Color4D = Color4D { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
    pub const WHITE: Color4D = Color4D { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };

    pub const fn new(r: f64, g: f64, b: f64, a: f64) -> Self {
        Color4D { r, g, b, a }
    }
}

impl Default for Color4D {
    fn default() -> Self {
        Color4D::BLACK
    }
}

/// The subset of `KIGFX::RENDER_SETTINGS` (`render_settings.h` /
/// `common/render_settings.cpp`) that the plotters consult.
#[derive(Debug, Clone)]
pub struct RenderSettings {
    /// `m_defaultPenWidth`.
    pub default_pen_width: i32,
    /// `m_minPenWidth`.
    pub min_pen_width: i32,
    /// `m_dashLengthRatio` (12 from ISO 128-2).
    pub dash_length_ratio: f64,
    /// `m_gapLengthRatio` (3 from ISO 128-2).
    pub gap_length_ratio: f64,
    /// `m_defaultFont` name (empty selects the stroke font).
    pub default_font: String,
    /// `GetLayerColor()` substitute: (layer id, color) pairs.
    pub layer_colors: Vec<(i32, Color4D)>,
    /// `GetBackgroundColor()`.
    pub background_color: Color4D,
}

impl Default for RenderSettings {
    fn default() -> Self {
        RenderSettings {
            default_pen_width: 0,
            min_pen_width: 0,
            dash_length_ratio: 12.0,
            gap_length_ratio: 3.0,
            default_font: String::new(),
            layer_colors: Vec::new(),
            background_color: Color4D::WHITE,
        }
    }
}

// `correction` from common/render_settings.cpp (the `#else` branch is active).
const DASH_CORRECTION: f64 = 1.0;

impl RenderSettings {
    /// `RENDER_SETTINGS::GetDashLength` (`render_settings.cpp:65`).
    pub fn get_dash_length(&self, line_width: i32) -> f64 {
        (self.dash_length_ratio - DASH_CORRECTION).max(1.0) * line_width as f64
    }

    /// `RENDER_SETTINGS::GetDotLength` (`render_settings.cpp:73`).
    pub fn get_dot_length(&self, line_width: i32) -> f64 {
        (1.0 - DASH_CORRECTION).max(0.2) * line_width as f64
    }

    /// `RENDER_SETTINGS::GetGapLength` (`render_settings.cpp:81`).
    pub fn get_gap_length(&self, line_width: i32) -> f64 {
        (self.gap_length_ratio + DASH_CORRECTION).max(1.0) * line_width as f64
    }

    /// `RENDER_SETTINGS::GetLayerColor` substitute.
    pub fn get_layer_color(&self, layer: i32) -> Color4D {
        self.layer_colors
            .iter()
            .find(|(id, _)| *id == layer)
            .map(|(_, c)| *c)
            .unwrap_or(Color4D::BLACK)
    }
}

/// Auxiliary data passed through the `void* aData` parameter of the C++
/// plot primitives.
///
/// The C++ code passes either a `GBR_METADATA*` (Gerber plotter) or a
/// `PLOT_PARAMS*` (DXF plotter); this enum makes the variant explicit.
#[derive(Debug, Clone)]
pub enum PlotData<'a> {
    /// `GBR_METADATA` for the Gerber plotter.
    Gerber(&'a GbrMetadata),
    /// `PLOT_PARAMS::GetDXFPlotMode()` for the DXF plotter.
    Dxf(DxfOutlineMode),
}

impl<'a> PlotData<'a> {
    pub fn gerber(&self) -> Option<&'a GbrMetadata> {
        match self {
            PlotData::Gerber(m) => Some(m),
            _ => None,
        }
    }

    pub fn dxf_mode(&self) -> Option<DxfOutlineMode> {
        match self {
            PlotData::Dxf(m) => Some(*m),
            _ => None,
        }
    }
}
