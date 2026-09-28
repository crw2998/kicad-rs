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
use kicad_sch::sch_label::{LabelFlagShape, SchHierLabel, SpinStyle};
use kicad_sch::sch_line::SchLine;
use kicad_sch::sch_no_connect::SchNoConnect;
use kicad_sch::sch_shape::SchShape;
use kicad_sch::sch_sheet::SchSheet;
use kicad_sch::sch_sheet_pin::SchSheetPin;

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

// NOTE(kicad parity): a SOLID shape can still *render* dashed in SVG, and the
// bug is upstream's, not this function's.  `SVG_PLOTTER::setSVGPlotStyle`
// writes `stroke-dasharray` only for the non-solid styles (`//do nothing` in
// the `LINE_STYLE::SOLID` arm, `common/plotters/SVG_plotter.cpp:284-289`), and
// `SVG_PLOTTER::PlotPoly` (`SVG_plotter.cpp:622-646`) is the one primitive that
// emits an inline `style=` without re-opening the `<g>` — so a POLY/BEZIER
// plotted after any dashed rect/line/arc inherits that group's dash.  Reported
// from the field as "Notes-layer polylines plot with inconsistent dash style".
// Pinned by `tests/notes_poly_dash.rs`; fixing it means deviating from
// `kicad-cli`'s byte output in `kicad-plot`.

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

/// `SCH_TEXTBOX::GetDrawPos()` (`eeschema/sch_textbox.cpp:298`): the text
/// anchor inside the box, per justification + margins.
fn textbox_draw_pos(tb: &kicad_sch::sch_textbox::SchTextBox) -> Vector2I {
    use kicad_font::{GrTextHAlign, GrTextVAlign};

    let s = &tb.shape.shape;
    let left = s.start.x.min(s.end.x);
    let right = s.start.x.max(s.end.x);
    let top = s.start.y.min(s.end.y);
    let bottom = s.start.y.max(s.end.y);

    let mut pos = Vector2I::new(left + tb.margin_left, bottom - tb.margin_bottom);

    if tb.text.attrs.angle.is_vertical() {
        match tb.text.attrs.halign {
            GrTextHAlign::Left => pos.y = bottom - tb.margin_bottom,
            GrTextHAlign::Center => pos.y = (top + bottom) / 2,
            GrTextHAlign::Right => pos.y = top + tb.margin_top,
            GrTextHAlign::Indeterminate => {}
        }
        match tb.text.attrs.valign {
            GrTextVAlign::Top => pos.x = left + tb.margin_left,
            GrTextVAlign::Center => pos.x = (left + right) / 2,
            GrTextVAlign::Bottom => pos.x = right - tb.margin_right,
            GrTextVAlign::Indeterminate => {}
        }
    } else {
        match tb.text.attrs.halign {
            GrTextHAlign::Left => pos.x = left + tb.margin_left,
            GrTextHAlign::Center => pos.x = (left + right) / 2,
            GrTextHAlign::Right => pos.x = right - tb.margin_right,
            GrTextHAlign::Indeterminate => {}
        }
        match tb.text.attrs.valign {
            GrTextVAlign::Top => pos.y = top + tb.margin_top,
            GrTextVAlign::Center => pos.y = (top + bottom) / 2,
            GrTextVAlign::Bottom => pos.y = bottom - tb.margin_bottom,
            GrTextVAlign::Indeterminate => {}
        }
    }

    pos
}

/// `SCH_TEXTBOX::GetShownText` (`eeschema/sch_textbox.cpp:409`): resolved text
/// re-wrapped to the box column width with `FONT::LinebreakText`.
fn textbox_shown_text(tb: &kicad_sch::sch_textbox::SchTextBox) -> String {
    use kicad_font::Font;

    let mut text = crate::text::get_shown_text(&tb.text.text);

    let s = &tb.shape.shape;
    let size = s.end - s.start;
    let col_width = if tb.text.attrs.angle.is_vertical() {
        size.y.abs() - (tb.margin_top + tb.margin_bottom)
    } else {
        size.x.abs() - (tb.margin_left + tb.margin_right)
    };

    crate::text::stroke_font().linebreak_text(
        &mut text,
        col_width,
        tb.text.attrs.size,
        tb.text.get_effective_text_pen_width(0),
        tb.text.attrs.bold,
        tb.text.attrs.italic,
    );

    text
}

/// `SCH_TEXTBOX::Plot` (`eeschema/sch_textbox.cpp:520`): the border/fill via
/// `SCH_SHAPE::Plot`, then the wrapped text on the foreground pass.
pub fn plot_textbox(
    plotter: &mut dyn Plotter,
    background: bool,
    tb: &kicad_sch::sch_textbox::SchTextBox,
    color_mode: bool,
) {
    if tb.shape.common.private {
        return;
    }

    plot_shape(plotter, background, &tb.shape, color_mode, identity);

    if background {
        return;
    }

    let color = if color_mode && !is_unspecified(tb.text.color) {
        to_plot_color(tb.text.color)
    } else {
        default_layer_color(tb.shape.common.layer)
    };

    let pen = crate::text::eff_pen_width(&tb.text);
    plotter.set_current_line_width(pen, None);

    let shown = textbox_shown_text(tb);
    let lines = crate::text::split_lines(&shown);
    let line_count = lines.len() as i32;

    let draw_pos = textbox_draw_pos(tb);
    let positions = crate::text::line_positions(
        draw_pos,
        tb.text.attrs.angle,
        tb.text.attrs.valign,
        tb.text.attrs.size.y,
        line_count,
    );

    let attrs = crate::text::attrs_single(
        tb.text.attrs.size,
        tb.text.attrs.angle,
        tb.text.attrs.halign,
        tb.text.attrs.valign,
        pen,
        tb.text.attrs.bold,
        tb.text.attrs.italic,
        tb.text.attrs.mirrored,
    );

    for (i, line) in lines.iter().enumerate() {
        crate::text::plot_one_text(plotter, positions[i], color, line, &attrs);
    }
}

/// `SCH_RULE_AREA::Plot` (`eeschema/sch_rule_area.cpp:118`).  Unlike a generic
/// `SCH_SHAPE` poly, the rule-area outline is *explicitly closed* (the first
/// point is re-appended) and uses `LAYER_RULE_AREAS` for its colour.
pub fn plot_rule_area(
    plotter: &mut dyn Plotter,
    background: bool,
    ra: &kicad_sch::sch_rule_area::SchRuleArea,
    color_mode: bool,
) {
    let shape = &ra.shape;
    if shape.common.private {
        return;
    }

    let s = &shape.shape;
    if s.shape != ShapeT::Poly || s.poly.outline_count() == 0 {
        // Non-poly rule areas fall back to the generic shape path.
        plot_shape(plotter, background, shape, color_mode, identity);
        return;
    }

    // Closed point list: outline points + the first point again.
    let outline = s.poly.outline(0);
    let mut pts: Vec<Vector2I> = (0..outline.point_count()).map(|i| outline.cpoint(i)).collect();
    if let Some(first) = pts.first().copied() {
        pts.push(first);
    }

    let layer = shape.common.layer;

    let (fill, pen, col) = if background {
        if !color_mode {
            return;
        }
        match s.fill {
            FillT::FilledWithColor => {
                (FillType::FilledShape, 0, if is_unspecified(s.fill_color) {
                    default_layer_color(layer)
                } else {
                    to_plot_color(s.fill_color)
                })
            }
            FillT::FilledWithBgBodycolor => (
                FillType::FilledShape,
                0,
                default_layer_color(SchLayerId::DeviceBackground),
            ),
            _ => return,
        }
    } else {
        let base = if is_unspecified(s.stroke.color) || !color_mode {
            default_layer_color(layer)
        } else {
            to_plot_color(s.stroke.color)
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
    plotter.plot_poly(&pts, fill, pen, None);
    plotter.set_dash(pen, LineStyle::Solid);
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

/// `SCH_SHEET::GetPenWidth()` (`eeschema/sch_sheet.cpp:889`) run through
/// `SCH_ITEM::GetEffectivePenWidth()` (`eeschema/sch_item.cpp:794`).
///
/// `GetPenWidth()` returns the explicit border width when it is > 0, else the
/// schematic's `m_DefaultLineWidth` (headless: `MilsToIU( DEFAULT_LINE_WIDTH_MILS )`,
/// the same 6 mils the C++ falls back to when the item has no `SCHEMATIC`).
/// It is therefore never <= 0, so `GetEffectivePenWidth` takes the
/// `max( penWidth, minPenWidth )` branch.
fn sheet_pen_width(sheet: &SchSheet) -> i32 {
    let pen = if sheet.border_width > 0 { sheet.border_width } else { rs::default_pen_width() };

    pen.max(rs::min_pen_width())
}

/// `SCH_SHEET::Plot` (`eeschema/sch_sheet.cpp:1512`) — the sheet body only.
///
/// The C++ method also plots the sheet pins and the sheet fields
/// (`sch_sheet.cpp:1583-1589`); those are driven by the caller here so the
/// per-item helpers keep their existing signatures.
///
/// NOTE(kicad parity): `sch_sheet.cpp:1550-1561` guards the *fill* with
/// `aBackground && backgroundColor.a > 0.0` and lets **every other**
/// combination fall into the `else`, which strokes the border.  With the
/// default theme `LAYER_SHEET_BACKGROUND` is fully transparent
/// (`builtin_color_themes.h`, CSS 255,255,255,0.0), so the background pass
/// takes the `else` too and the border is stroked once per pass — twice in
/// total.  KiCad does this; it is reproduced verbatim (the duplicate stroke is
/// invisible in the rendered output).
///
/// NOTE(kicad parity / scope): the DNP cross-out (`sch_sheet.cpp:1591-1611`)
/// and master's `aDimmed || dnp` colour desaturation (`sch_sheet.cpp:1543-1547`,
/// master-only — 9.0.2 has no desaturation) are not ported; they need
/// `SCH_SHEET::GetBoundingBox()`, i.e. field text measurement.  No corpus
/// schematic has a DNP sheet.
pub fn plot_sheet_body(
    plotter: &mut dyn Plotter,
    background: bool,
    sheet: &SchSheet,
    color_mode: bool,
) {
    // sch_sheet.cpp:1515 — the background pass is a no-op in black & white.
    if background && !color_mode {
        return;
    }

    // sch_sheet.cpp:1531-1535: an UNSPECIFIED item colour resolves to the
    // layer colour.  `m_OverrideItemColors` is false headless.
    let border_color = if is_unspecified(sheet.border_color) {
        default_layer_color(SchLayerId::Sheet)
    } else {
        to_plot_color(sheet.border_color)
    };

    let background_color = if is_unspecified(sheet.background_color) {
        default_layer_color(SchLayerId::SheetBackground)
    } else {
        to_plot_color(sheet.background_color)
    };

    let end = sheet.pos + sheet.size;

    if background && background_color.a > 0.0 {
        plotter.set_color(background_color);
        plotter.rect(sheet.pos, end, FillType::FilledShape, 1, 0);
    } else {
        plotter.set_color(border_color);

        let pen = sheet_pen_width(sheet);
        plotter.set_current_line_width(pen, None);
        plotter.rect(sheet.pos, end, FillType::NoFill, pen, 0);
    }
}

// ---------------------------------------------------------------------------
// Hierarchical-label / sheet-pin graphic shapes
// ---------------------------------------------------------------------------
//
// `SCH_HIERLABEL::CreateGraphicShape` (`eeschema/sch_label.cpp:2432`).  The
// outline is a static integer template scaled by `GetTextHeight() / 2` and
// offset to the label position.  This is *pure geometry* — it has no font /
// text-measurement dependency (unlike `SCH_GLOBALLABEL`, whose body length is
// `GetTextBox().GetWidth()`), so it is reproduced byte-for-byte against the
// oracle.

/// `TemplateShape[5][4]` (`eeschema/sch_label.cpp:65-92`): for each
/// [`LabelFlagShape`] (INPUT/OUTPUT/BIDI/TRISTATE/UNSPECIFIED) and each
/// [`SpinStyle`] (LEFT/UP/RIGHT/BOTTOM), the point count followed by the
/// `(x, y)` template offsets in units of `halfSize`.
///
/// NOTE(kicad parity): the C++ outer index order is INPUT, OUTPUT, BIDI,
/// TRISTATE, UNSPECIFIED; the inner order is HN(LEFT), UP, HI(RIGHT), BOTTOM —
/// i.e. indexed directly by the `SPIN_STYLE` enum value.
const TEMPLATE_SHAPE: [[&[i32]; 4]; 5] = [
    // INPUT: TemplateIN_{HN,UP,HI,BOTTOM}
    [
        &[6, 0, 0, -1, -1, -2, -1, -2, 1, -1, 1, 0, 0],
        &[6, 0, 0, 1, -1, 1, -2, -1, -2, -1, -1, 0, 0],
        &[6, 0, 0, 1, 1, 2, 1, 2, -1, 1, -1, 0, 0],
        &[6, 0, 0, 1, 1, 1, 2, -1, 2, -1, 1, 0, 0],
    ],
    // OUTPUT: TemplateOUT_{HN,UP,HI,BOTTOM}
    [
        &[6, -2, 0, -1, 1, 0, 1, 0, -1, -1, -1, -2, 0],
        &[6, 0, -2, 1, -1, 1, 0, -1, 0, -1, -1, 0, -2],
        &[6, 2, 0, 1, -1, 0, -1, 0, 1, 1, 1, 2, 0],
        &[6, 0, 2, 1, 1, 1, 0, -1, 0, -1, 1, 0, 2],
    ],
    // BIDI: TemplateBIDI_{HN,UP,HI,BOTTOM}
    [
        &[5, 0, 0, -1, -1, -2, 0, -1, 1, 0, 0],
        &[5, 0, 0, -1, -1, 0, -2, 1, -1, 0, 0],
        &[5, 0, 0, 1, -1, 2, 0, 1, 1, 0, 0],
        &[5, 0, 0, -1, 1, 0, 2, 1, 1, 0, 0],
    ],
    // TRISTATE: Template3STATE_{HN,UP,HI,BOTTOM}
    [
        &[5, 0, 0, -1, -1, -2, 0, -1, 1, 0, 0],
        &[5, 0, 0, -1, -1, 0, -2, 1, -1, 0, 0],
        &[5, 0, 0, 1, -1, 2, 0, 1, 1, 0, 0],
        &[5, 0, 0, -1, 1, 0, 2, 1, 1, 0, 0],
    ],
    // UNSPECIFIED: TemplateUNSPC_{HN,UP,HI,BOTTOM}
    [
        &[5, 0, -1, -2, -1, -2, 1, 0, 1, 0, -1],
        &[5, 1, 0, 1, -2, -1, -2, -1, 0, 1, 0],
        &[5, 0, -1, 2, -1, 2, 1, 0, 1, 0, -1],
        &[5, 1, 0, 1, 2, -1, 2, -1, 0, 1, 0],
    ],
];

/// Map a directive-/electrical-label [`LabelFlagShape`] to the
/// `TEMPLATE_SHAPE` outer index.  Flag shapes (F_DOT/…)—which are directive
/// labels, not hierarchical labels—have no hierarchical template; they map to
/// INPUT and are never reached for hier labels / sheet pins.
fn template_index(shape: LabelFlagShape) -> usize {
    match shape {
        LabelFlagShape::Input => 0,
        LabelFlagShape::Output => 1,
        LabelFlagShape::Bidi => 2,
        LabelFlagShape::Tristate => 3,
        LabelFlagShape::Unspecified => 4,
        // Flag shapes never index the hierarchical template.
        _ => 0,
    }
}

/// `SCH_HIERLABEL::CreateGraphicShape` (`eeschema/sch_label.cpp:2432`) — build
/// the outline points for `shape`/`spin`, scaled by `half_size`
/// (= `GetTextHeight() / 2`) and offset to `pos`.
fn hierlabel_graphic_shape(
    shape: LabelFlagShape,
    spin: SpinStyle,
    half_size: i32,
    pos: Vector2I,
) -> Vec<Vector2I> {
    let template = TEMPLATE_SHAPE[template_index(shape)][spin as usize];
    let imax = template[0] as usize;

    let mut points = Vec::with_capacity(imax);
    for ii in 0..imax {
        let tx = template[1 + ii * 2];
        let ty = template[1 + ii * 2 + 1];
        points.push(Vector2I::new(half_size * tx + pos.x, half_size * ty + pos.y));
    }
    points
}

/// Pen width for a label graphic shape: `max(GetEffectiveTextPenWidth(default),
/// minPenWidth)` (`SCH_LABEL_BASE::Plot`, `eeschema/sch_label.cpp:1453`).
fn label_pen_width(label: &kicad_sch::sch_label::SchLabelBase) -> i32 {
    let eff = label
        .text
        .text
        .get_effective_text_pen_width(rs::default_pen_width());
    eff.max(rs::min_pen_width())
}

/// `SCH_HIERLABEL::Plot` graphic-shape branch (`eeschema/sch_label.cpp:1487`,
/// the `else` arm: `PlotPoly( s_poly, NO_FILL, penWidth )`).  Only the
/// non-filled electrical-shape outline is plotted here; the label *text* is a
/// separate (deferred) pass.  Bus-vs-net colour resolution is a documented gap
/// — hierarchical labels carry their own layer colour, never the bus colour,
/// so the colour is exact regardless of connectivity.
pub fn plot_hier_label_shape(
    plotter: &mut dyn Plotter,
    background: bool,
    hier: &SchHierLabel,
    color_mode: bool,
) {
    if background {
        return;
    }

    let label = &hier.label;
    let pen = label_pen_width(label);
    let half_size = label.text.text.attrs.size.y / 2;
    let spin = label.get_spin_style();

    // "For the graphic shape use the override color or the layer color, but
    // not the net/netclass color." (`SCH_LABEL_BASE::Plot`, sch_label.cpp).
    let col = if color_mode && !is_unspecified(label.text.text.color) {
        to_plot_color(label.text.text.color)
    } else {
        default_layer_color(label.text.common.layer)
    };

    let pts = hierlabel_graphic_shape(label.shape, spin, half_size, label.text.text.pos);

    plotter.set_current_line_width(pen, None);
    plotter.set_color(col);
    plotter.plot_poly(&pts, FillType::NoFill, pen, None);
}

// ---------------------------------------------------------------------------
// Global-label body outline
// ---------------------------------------------------------------------------

/// `SCH_LABEL_BASE::GetLabelBoxExpansion` (`eeschema/sch_label.cpp:1096`):
/// `KiROUND( ratio * GetTextSize().y )`, where the headless `nullptr` path
/// takes `DEFAULT_LABEL_SIZE_RATIO` = 0.375.  Kept in one place so the *text*
/// offset ([`global_label_text_offset`]) and the body outline agree.
fn label_box_expansion(size_y: i32) -> i32 {
    (0.375 * size_y as f64).round() as i32
}

/// `SCH_GLOBALLABEL::CreateGraphicShape` (`eeschema/sch_label.cpp:2305`) — the
/// six-point flag outline (closed, so seven points) around the label text.
///
/// NOTE(kicad parity): transcribed from the pinned corpus revision
/// `87de73b20bb971b71dcf7f67d54867249acbeb98`.  **Tag `9.0.2` — our plot oracle
/// — is character-identical here** apart from `GetTextBox()` gaining a
/// render-settings argument (`sch_label.cpp:1947` there), which resolves the
/// same way on the headless `nullptr` path.  No version gap.
///
/// Cross-checked against KiCad's own stored output as well: see
/// `tests/items.rs::global_label_body_length_matches_kicad_autoplace`, which
/// reproduces every autoplaced intersheet-ref field offset in the corpus
/// **exactly**.
///
/// Unlike the hierarchical-label template this is **not** pure geometry: the
/// body length is `GetTextBox().GetWidth()`, so it depends on font metrics.
pub fn global_label_graphic_shape(
    label: &kicad_sch::sch_label::SchLabelBase,
    pos: Vector2I,
) -> Vec<Vector2I> {
    use kicad_math::eda_angle::{ANGLE_180, ANGLE_90};
    use kicad_math::trigo::rotate_point;

    let eda = &label.text.text;
    let size_y = eda.attrs.size.y;

    let margin = label_box_expansion(size_y);
    let half_size = size_y / 2 + margin;
    // `GetPenWidth()` = `GetEffectiveTextPenWidth()` (default pen 0).
    let linewidth = eda.get_effective_text_pen_width(0);
    let symb_len = global_label_text_box_width(label) + 2 * margin;

    let x = symb_len + linewidth + 3;
    let y = half_size + linewidth + 3;

    // Outline shape: 6 points, drawn around the origin with the connection
    // point at (0, 0) and the body running in -x.
    let mut pts = vec![
        Vector2I::new(0, 0),
        Vector2I::new(0, -y),
        Vector2I::new(-x, -y),
        Vector2I::new(-x, 0),
        Vector2I::new(-x, y),
        Vector2I::new(0, y),
    ];

    let mut x_offset = 0;

    match label.shape {
        LabelFlagShape::Input => {
            x_offset = -half_size;
            pts[0].x += half_size;
        }
        LabelFlagShape::Output => {
            pts[3].x -= half_size;
        }
        LabelFlagShape::Bidi | LabelFlagShape::Tristate => {
            x_offset = -half_size;
            pts[0].x += half_size;
            pts[3].x -= half_size;
        }
        // L_UNSPECIFIED and the directive flag shapes: plain rectangle.
        _ => {}
    }

    let spin = label.get_spin_style();

    for p in pts.iter_mut() {
        p.x += x_offset;

        match spin {
            SpinStyle::Left => {}
            SpinStyle::Up => rotate_point(p, -ANGLE_90),
            SpinStyle::Right => rotate_point(p, ANGLE_180),
            SpinStyle::Bottom => rotate_point(p, ANGLE_90),
        }

        *p += pos;
    }

    let first = pts[0];
    pts.push(first); // closing point
    pts
}

/// `GetTextBox( aSettings ).GetWidth()` for a label's own text
/// (`common/eda_text.cpp:775`: `thickness = GetEffectiveTextPenWidth()`, i.e.
/// the default-0 overload, and `IsMultilineAllowed()` is false for labels).
pub fn global_label_text_box_width(label: &kicad_sch::sch_label::SchLabelBase) -> i32 {
    let eda = &label.text.text;
    let shown = crate::text::get_shown_text(&eda.text);
    // `GetTextBox( nullptr )` → `GetEffectiveTextPenWidth()` with default pen 0.
    let thickness = eda.get_effective_text_pen_width(0);

    let bbox = crate::text::get_text_box(
        &shown,
        Vector2I::new(0, 0),
        eda.attrs.size,
        thickness,
        eda.attrs.bold,
        eda.attrs.italic,
        eda.attrs.halign,
        eda.attrs.valign,
        eda.attrs.mirrored,
        false, // SCH_LABEL_BASE is not multiline
        -1,
    );

    bbox.get_width() as i32
}

/// `SCH_LABEL_BASE::Plot` graphic-shape branch for `SCH_GLOBALLABEL`
/// (`eeschema/sch_label.cpp:1533`): the `else` arm,
/// `PlotPoly( s_poly, FILL_T::NO_FILL, penWidth, nullptr )`, reached by every
/// label kind whose shape is not `F_DOT`/`F_ROUND`.  Colour is the override
/// else the layer colour, never the net/netclass colour (`sch_label.cpp:1494`).
/// The label *text* is plotted separately by [`plot_label_text_kind`] with
/// [`LabelKind::Global`].
pub fn plot_global_label_shape(
    plotter: &mut dyn Plotter,
    background: bool,
    global: &kicad_sch::sch_label::SchGlobalLabel,
    color_mode: bool,
) {
    if background {
        return;
    }

    let label = &global.label;
    let pen = label_pen_width(label);

    // "For the graphic shape use the override color or the layer color, but
    // not the net/netclass color." (`SCH_LABEL_BASE::Plot`, sch_label.cpp).
    let col = if color_mode && !is_unspecified(label.text.text.color) {
        to_plot_color(label.text.text.color)
    } else {
        default_layer_color(label.text.common.layer)
    };

    let pts = global_label_graphic_shape(label, label.text.text.pos);

    plotter.set_current_line_width(pen, None);
    plotter.set_color(col);
    plotter.plot_poly(&pts, FillType::NoFill, pen, None);
}

/// `SCH_TEXT::Plot` (schematic branch) — free notes/text on the sheet.
/// (`eeschema/sch_text.cpp:643`).  Uses the `(0, -2500)` KiCad-6 fudge offset
/// plus the multiline `GetLinePositions` layout.
pub fn plot_text_item(
    plotter: &mut dyn Plotter,
    text: &kicad_sch::sch_text::SchText,
    color_mode: bool,
) {
    if text.common.private {
        return;
    }

    // GetTextColor(): override colour, else layer colour (bus colour requires
    // connectivity — a documented gap; notes/text never carry the bus colour).
    let col = if color_mode && !is_unspecified(text.text.color) {
        to_plot_color(text.text.color)
    } else {
        default_layer_color(text.common.layer)
    };

    // GetSchematicTextOffset for a plain SCH_TEXT is the (0, -2500) fudge.
    let offset = Vector2I::new(0, crate::text::SCH_TEXT_FUDGE_Y);
    crate::text::plot_sch_text(plotter, false, &text.text, col, offset);
}

/// `SCH_LABEL_BASE::Plot` text portion (`eeschema/sch_label.cpp:1490`).  The
/// graphic shape is plotted separately (hier-label / sheet-pin); here we emit
/// the label *text* at `GetTextPos() + GetSchematicTextOffset()`.
/// Which label kind owns the `GetSchematicTextOffset` override.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LabelKind {
    /// `SCH_LABEL` / base — `dist = GetTextOffset() + GetPenWidth()` on the
    /// perpendicular axis.
    Local,
    /// `SCH_HIERLABEL` / `SCH_SHEET_PIN` — `dist = GetTextOffset() +
    /// GetTextWidth()` along the spin axis.
    Hier,
    /// `SCH_GLOBALLABEL` — body-length offset (font-measured); see
    /// [`global_label_text_offset`].
    Global,
}

pub fn plot_label_text(
    plotter: &mut dyn Plotter,
    label: &kicad_sch::sch_label::SchLabelBase,
    color_mode: bool,
    is_bus: bool,
) {
    plot_label_text_kind(plotter, label, color_mode, LabelKind::Local, is_bus);
}

/// `SCH_LABEL_BASE::Plot` layer choice (`eeschema/sch_label.cpp:1452`).
fn label_layer(label: &kicad_sch::sch_label::SchLabelBase, is_bus: bool) -> SchLayerId {
    if is_bus {
        SchLayerId::Bus
    } else {
        label.text.common.layer
    }
}

/// `SCH_LABEL_BASE::Plot` text portion with the kind-specific
/// `GetSchematicTextOffset`.
pub fn plot_label_text_kind(
    plotter: &mut dyn Plotter,
    label: &kicad_sch::sch_label::SchLabelBase,
    color_mode: bool,
    kind: LabelKind,
    is_bus: bool,
) {
    let eda = &label.text.text;
    let shown = crate::text::get_shown_text(&eda.text);
    if shown.is_empty() {
        return;
    }

    // `layer = connection->IsBus() ? LAYER_BUS : m_layer`; override wins.
    let col = if color_mode && !is_unspecified(eda.color) {
        to_plot_color(eda.color)
    } else {
        default_layer_color(label_layer(label, is_bus))
    };

    let pen = crate::text::eff_pen_width(eda);
    let offset = match kind {
        LabelKind::Local => label_schematic_text_offset(label),
        LabelKind::Hier => hier_label_schematic_text_offset(label),
        LabelKind::Global => global_label_text_offset(label),
    };
    let textpos = eda.pos + offset;

    let attrs = crate::text::attrs_single(
        eda.attrs.size,
        eda.attrs.angle,
        eda.attrs.halign,
        eda.attrs.valign,
        pen,
        eda.attrs.bold,
        eda.attrs.italic,
        eda.attrs.mirrored,
    );

    crate::text::plot_one_text(plotter, textpos, col, &shown, &attrs);
}

/// `SCH_LABEL_BASE::GetSchematicTextOffset` (`eeschema/sch_label.cpp:448`).
/// `dist = GetTextOffset() + GetPenWidth()`, offset on x (vertical spin) or y
/// (horizontal spin).  `GetTextOffset` = `round(0.15 * size.y)`.
fn label_schematic_text_offset(label: &kicad_sch::sch_label::SchLabelBase) -> Vector2I {
    use kicad_sch::sch_label::SpinStyle;

    let eda = &label.text.text;
    let size_y = eda.attrs.size.y;
    let text_offset = (0.15 * size_y as f64).round() as i32;
    // GetPenWidth() = GetEffectiveTextPenWidth() (default pen width 0, unclamped).
    let dist = text_offset + eda.get_effective_text_pen_width(0);

    match label.get_spin_style() {
        SpinStyle::Up | SpinStyle::Bottom => Vector2I::new(-dist, 0),
        _ => Vector2I::new(0, -dist),
    }
}

/// `SCH_HIERLABEL::GetSchematicTextOffset` (`eeschema/sch_label.cpp:2509`):
/// `dist = GetTextOffset() + GetTextWidth()` along the spin axis (no pen).
fn hier_label_schematic_text_offset(label: &kicad_sch::sch_label::SchLabelBase) -> Vector2I {
    use kicad_sch::sch_label::SpinStyle;

    let eda = &label.text.text;
    let text_offset = (0.15 * eda.attrs.size.y as f64).round() as i32;
    let dist = text_offset + eda.attrs.size.x; // GetTextWidth() = size.x

    match label.get_spin_style() {
        SpinStyle::Up => Vector2I::new(0, -dist),
        SpinStyle::Right => Vector2I::new(dist, 0),
        SpinStyle::Bottom => Vector2I::new(0, dist),
        SpinStyle::Left => Vector2I::new(-dist, 0),
    }
}

/// `SCH_GLOBALLABEL::GetSchematicTextOffset` (`eeschema/sch_label.cpp:2203`).
fn global_label_text_offset(label: &kicad_sch::sch_label::SchLabelBase) -> Vector2I {
    use kicad_sch::sch_label::{LabelFlagShape, SpinStyle};

    let eda = &label.text.text;
    let size_y = eda.attrs.size.y;
    // GetLabelBoxExpansion = round(0.375 * size.y).
    let mut horiz = label_box_expansion(size_y);
    // vert = size.y * 0.0715  (truncates: int = double).
    let vert = (size_y as f64 * 0.0715) as i32;

    match label.shape {
        LabelFlagShape::Input | LabelFlagShape::Bidi | LabelFlagShape::Tristate => {
            horiz += size_y * 3 / 4;
        }
        _ => {}
    }

    match label.get_spin_style() {
        SpinStyle::Up => Vector2I::new(vert, -horiz),
        SpinStyle::Right => Vector2I::new(horiz, vert),
        SpinStyle::Bottom => Vector2I::new(vert, horiz),
        SpinStyle::Left => Vector2I::new(-horiz, vert),
    }
}

/// `SCH_SHEET_PIN::Plot` graphic-shape branch
/// (`eeschema/sch_sheet_pin.cpp:355` `CreateGraphicShape`): identical to
/// `SCH_HIERLABEL` but with the INPUT/OUTPUT icon swapped.
pub fn plot_sheet_pin_shape(
    plotter: &mut dyn Plotter,
    background: bool,
    pin: &SchSheetPin,
    color_mode: bool,
) {
    if background {
        return;
    }

    let label = &pin.label;
    let pen = label_pen_width(label);
    let half_size = label.text.text.attrs.size.y / 2;
    let spin = label.get_spin_style();

    // Sheet pins swap INPUT <-> OUTPUT for the icon (sch_sheet_pin.cpp:366).
    let shape = match label.shape {
        LabelFlagShape::Input => LabelFlagShape::Output,
        LabelFlagShape::Output => LabelFlagShape::Input,
        other => other,
    };

    // Shape colour: override or layer colour, never the net/bus colour.
    let col = if color_mode && !is_unspecified(label.text.text.color) {
        to_plot_color(label.text.text.color)
    } else {
        default_layer_color(label.text.common.layer)
    };

    let pts = hierlabel_graphic_shape(shape, spin, half_size, label.text.text.pos);

    plotter.set_current_line_width(pen, None);
    plotter.set_color(col);
    plotter.plot_poly(&pts, FillType::NoFill, pen, None);
}
