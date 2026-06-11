//! Per-item `Plot(...)` methods (`eeschema/sch_*.cpp`).
//!
//! These mirror the C++ `SCH_ITEM::Plot` overrides.  Each takes the active
//! plotter, a flag for the background pass and the resolved render context.
//! Coordinates are schematic IU (nm/100); the plotter's viewport maps them to
//! device units.

use kicad_eda::eda_shape::{FillT, ShapeT};
use kicad_eda::stroke_params::LineStyle as EdaLineStyle;
use kicad_math::Vector2I;
use kicad_plot::types::{Color4D, FillType, LineStyle};
use kicad_plot::Plotter;
use kicad_sch::layer_ids::SchLayerId;
use kicad_sch::sch_bus_entry::SchBusEntry;
use kicad_sch::sch_junction::SchJunction;
use kicad_sch::sch_line::SchLine;
use kicad_sch::sch_no_connect::SchNoConnect;
use kicad_sch::sch_shape::SchShape;

use crate::convert::{color as to_plot_color, is_unspecified, line_style};
use crate::render_settings as rs;
use crate::theme::default_layer_color;

/// `SCH_LINE::GetEffectiveLineStyle()` — DEFAULT resolves to SOLID for
/// schematic wires/buses/graphic lines.
fn effective_line_style(s: EdaLineStyle) -> LineStyle {
    match s {
        EdaLineStyle::Default => LineStyle::Solid,
        other => line_style(other),
    }
}

/// `SCH_LINE::GetPenWidth()` — explicit stroke width else the net-class
/// default for the layer.  Headless we use the default net-class widths
/// (6 mil wire / 12 mil bus) and the schematic default line width otherwise.
fn line_pen_width(line: &SchLine) -> i32 {
    if line.stroke.width > 0 {
        return line.stroke.width;
    }

    use kicad_core::base_units::SCH_IU_SCALE;

    match line.common.layer {
        SchLayerId::Wire => SCH_IU_SCALE.mils_to_iu(rs::DEFAULT_WIRE_WIDTH_MILS),
        SchLayerId::Bus => SCH_IU_SCALE.mils_to_iu(rs::DEFAULT_BUS_WIDTH_MILS),
        _ => rs::default_pen_width(),
    }
}

/// `SCH_LINE::Plot` (`eeschema/sch_line.cpp:922`).
pub fn plot_line(plotter: &mut dyn Plotter, background: bool, line: &SchLine, color_mode: bool) {
    if background {
        return;
    }

    let pen = line_pen_width(line);

    // GetLineColor(): explicit stroke colour, else layer colour.
    let col = if is_unspecified(line.stroke.color) || !color_mode {
        default_layer_color(line.common.layer)
    } else {
        to_plot_color(line.stroke.color)
    };

    plotter.set_color(col);
    plotter.set_current_line_width(pen, None);
    plotter.set_dash(pen, effective_line_style(line.stroke.line_style));

    plotter.move_to(line.start);
    plotter.finish_to(line.end);

    plotter.set_dash(pen, LineStyle::Solid);
}

/// `SCH_JUNCTION::Plot` (`eeschema/sch_junction.cpp:295`).
pub fn plot_junction(
    plotter: &mut dyn Plotter,
    background: bool,
    junction: &SchJunction,
    color_mode: bool,
    junction_diameter: i32,
) {
    if background {
        return;
    }

    let col = if is_unspecified(junction.color) || !color_mode {
        default_layer_color(SchLayerId::Junction)
    } else {
        to_plot_color(junction.color)
    };

    let diameter = if junction.diameter != 0 { junction.diameter } else { junction_diameter };

    // The C++ screen loop calls `SetCurrentLineWidth(GetEffectivePenWidth())`
    // before every item; a junction's effective pen width is the schematic
    // default.  A FILLED_SHAPE circle still strokes its outline at the current
    // line width, so set it here to match the oracle.
    plotter.set_current_line_width(rs::default_pen_width(), None);
    plotter.set_color(col);
    plotter.circle(junction.pos, diameter, FillType::FilledShape, 0);
}

/// `SCH_NO_CONNECT::Plot` (`eeschema/sch_no_connect.cpp:216`).
pub fn plot_no_connect(plotter: &mut dyn Plotter, background: bool, nc: &SchNoConnect) {
    if background {
        return;
    }

    let delta = nc.size / 2;
    let pen = rs::default_pen_width();
    let col = default_layer_color(SchLayerId::NoConnect);
    let p = nc.pos;

    plotter.set_current_line_width(pen, None);
    plotter.set_color(col);

    plotter.move_to(Vector2I::new(p.x - delta, p.y - delta));
    plotter.finish_to(Vector2I::new(p.x + delta, p.y + delta));
    plotter.move_to(Vector2I::new(p.x + delta, p.y - delta));
    plotter.finish_to(Vector2I::new(p.x - delta, p.y + delta));
}

/// `SCH_BUS_ENTRY_BASE::Plot` (`eeschema/sch_bus_entry.cpp:534`).
pub fn plot_bus_entry(
    plotter: &mut dyn Plotter,
    background: bool,
    entry: &SchBusEntry,
    color_mode: bool,
) {
    if background {
        return;
    }

    let col = if is_unspecified(entry.stroke.color) || !color_mode {
        default_layer_color(entry.common.layer)
    } else {
        to_plot_color(entry.stroke.color)
    };

    let pen = if entry.stroke.width > 0 {
        entry.stroke.width.max(rs::min_pen_width())
    } else {
        rs::default_pen_width()
    };

    plotter.set_current_line_width(pen, None);
    plotter.set_color(col);
    plotter.set_dash(pen, effective_line_style(entry.stroke.line_style));

    plotter.move_to(entry.pos);
    plotter.finish_to(entry.end());

    plotter.set_dash(pen, LineStyle::Solid);
}

/// `SCH_SHAPE::Plot` (`eeschema/sch_shape.cpp:238`) — geometry subset
/// (line/rect/circle/arc/poly/bezier) without hatch fills.
pub fn plot_shape(
    plotter: &mut dyn Plotter,
    background: bool,
    shape: &SchShape,
    color_mode: bool,
    transform: impl Fn(Vector2I) -> Vector2I,
) {
    if shape.common.private {
        return;
    }

    let s = &shape.shape;
    let layer = shape.common.layer;

    // Resolve fill / colour for this pass.
    let (fill, pen, col) = if background {
        match s.fill {
            FillT::FilledWithColor if color_mode => {
                (FillType::FilledShape, 0, to_plot_color(s.fill_color))
            }
            FillT::FilledWithBgBodycolor if color_mode => (
                FillType::FilledShape,
                0,
                default_layer_color(SchLayerId::DeviceBackground),
            ),
            _ => return,
        }
    } else {
        let base = if is_unspecified(s.fill_color) || !color_mode {
            default_layer_color(layer)
        } else {
            to_plot_color(s.fill_color)
        };
        let fill = if s.fill == FillT::FilledShape {
            FillType::FilledShape
        } else {
            FillType::NoFill
        };
        (fill, s.stroke.width.max(rs::default_pen_width()), base)
    };

    plotter.set_color(col);
    plotter.set_current_line_width(pen, None);
    plotter.set_dash(pen, effective_line_style(s.stroke.line_style));

    plot_shape_geometry(plotter, s, fill, pen, &transform);

    plotter.set_dash(pen, LineStyle::Solid);
}

fn plot_shape_geometry(
    plotter: &mut dyn Plotter,
    s: &kicad_eda::eda_shape::EdaShape,
    fill: FillType,
    pen: i32,
    transform: &impl Fn(Vector2I) -> Vector2I,
) {
    match s.shape {
        ShapeT::Segment => {
            plotter.move_to(transform(s.start));
            plotter.finish_to(transform(s.end));
        }
        ShapeT::Rectangle => {
            plotter.rect(transform(s.start), transform(s.end), fill, pen, s.corner_radius);
        }
        ShapeT::Circle => {
            let center = transform(s.get_center());
            plotter.circle(center, s.get_radius() * 2, fill, pen);
        }
        ShapeT::Arc => {
            let start = transform(s.start);
            let mid = transform(s.get_arc_mid());
            let end = transform(s.end);
            plotter.arc_3pt(
                kicad_math::Vector2D::new(start.x as f64, start.y as f64),
                kicad_math::Vector2D::new(mid.x as f64, mid.y as f64),
                kicad_math::Vector2D::new(end.x as f64, end.y as f64),
                fill,
                pen,
            );
        }
        ShapeT::Poly => {
            let mut pts: Vec<Vector2I> = Vec::new();
            if s.poly.outline_count() > 0 {
                let outline = s.poly.outline(0);
                for i in 0..outline.point_count() {
                    pts.push(transform(outline.cpoint(i)));
                }
            }
            plotter.plot_poly(&pts, fill, pen, None);
        }
        ShapeT::Bezier => {
            if !s.bezier_points.is_empty() {
                let pts: Vec<Vector2I> = s.bezier_points.iter().map(|p| transform(*p)).collect();
                plotter.plot_poly(&pts, fill, pen, None);
            } else {
                plotter.bezier_curve(
                    transform(s.start),
                    transform(s.bezier_c1),
                    transform(s.bezier_c2),
                    transform(s.end),
                    0,
                    pen,
                );
            }
        }
        _ => {}
    }
}

/// Plain background rectangle (page background fill).  `plotter.rect` with a
/// filled shape; mirrors `SCH_PLOTTER::plotOneSheet*`'s background fill.
pub fn plot_background_rect(plotter: &mut dyn Plotter, color: Color4D, end: Vector2I) {
    plotter.set_color(color);
    plotter.rect(Vector2I::new(0, 0), end, FillType::FilledShape, 1, 0);
}

/// Identity transform (used when no symbol transform applies).
pub fn identity(p: Vector2I) -> Vector2I {
    p
}
