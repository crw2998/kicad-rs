//! Small conversions between the kicad-eda model enums/colours and the
//! kicad-plot plotter enums.

use kicad_eda::eda_shape::FillT;
use kicad_eda::stroke_params::LineStyle as EdaLineStyle;
use kicad_plot::types::{Color4D, FillType, LineStyle as PlotLineStyle};
use kicad_settings::color4d::Color4d;

/// Convert a model `Color4d` (kicad-settings) into the plotter `Color4D`.
pub fn color(c: Color4d) -> Color4D {
    Color4D::new(c.r, c.g, c.b, c.a)
}

/// `COLOR4D::UNSPECIFIED` test (rgba all zero, alpha zero).
pub fn is_unspecified(c: Color4d) -> bool {
    c.r == 0.0 && c.g == 0.0 && c.b == 0.0 && c.a == 0.0
}

/// Convert an EDA fill mode into the plotter fill mode.
pub fn fill(f: FillT) -> FillType {
    match f {
        FillT::NoFill => FillType::NoFill,
        FillT::FilledShape => FillType::FilledShape,
        FillT::FilledWithBgBodycolor => FillType::FilledWithBgBodycolor,
        FillT::FilledWithColor => FillType::FilledWithColor,
        FillT::Hatch => FillType::Hatch,
        FillT::ReverseHatch => FillType::ReverseHatch,
        FillT::CrossHatch => FillType::CrossHatch,
    }
}

/// Convert an EDA line style into the plotter line style.
pub fn line_style(s: EdaLineStyle) -> PlotLineStyle {
    match s {
        EdaLineStyle::Default => PlotLineStyle::Default,
        EdaLineStyle::Solid => PlotLineStyle::Solid,
        EdaLineStyle::Dash => PlotLineStyle::Dash,
        EdaLineStyle::Dot => PlotLineStyle::Dot,
        EdaLineStyle::DashDot => PlotLineStyle::DashDot,
        EdaLineStyle::DashDotDot => PlotLineStyle::DashDotDot,
    }
}
