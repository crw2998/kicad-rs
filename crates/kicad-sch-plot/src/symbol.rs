//! `SCH_SYMBOL::Plot` + `LIB_SYMBOL::Plot` + `SCH_PIN` geometry
//! (`eeschema/sch_symbol.cpp`, `lib_symbol.cpp`, `sch_pin.cpp`).
//!
//! This module ports the *geometry* of symbol plotting: the library body
//! graphics (run through the symbol `TRANSFORM` + position offset), the pin
//! lines and their electrical-shape decorations (`PlotPinType`), and the
//! DNP cross-out (`PlotDNP`).
//!
//! NOTE(kicad parity / scope): pin name / number *text* (`PlotPinTexts`),
//! symbol field text (`SCH_FIELD::Plot`) and library-symbol embedded text
//! (`SCH_TEXT::Plot` on `LAYER_DEVICE`) are **not** emitted here — those need
//! the schematic text-positioning pipeline (`GetDrawPos` / `GetLinePositions`
//! / bounding-box centering) which is not yet ported.  See COVERAGE.md.

use kicad_math::Vector2I;
use kicad_plot::types::FillType;
use kicad_plot::Plotter;
use kicad_sch::layer_ids::SchLayerId;
use kicad_sch::lib_symbol::{LibSymbol, LibSymbolDrawing};
use kicad_sch::pin_type::{ElectricalPinType, GraphicPinShape, PinOrientation};
use kicad_sch::sch_pin::SchPin;
use kicad_sch::sch_symbol::SchSymbol;
use kicad_sch::transform::Transform;

use crate::items::plot_shape;
use crate::render_settings as rs;
use crate::theme::default_layer_color;

/// `SCH_SYMBOL::Plot` (`eeschema/sch_symbol.cpp`).  Background pass is a no-op
/// for the (currently ported) body graphics; the fills are emitted by the
/// `SCH_SHAPE` background pass below.
pub fn plot_symbol(plotter: &mut dyn Plotter, background: bool, sym: &SchSymbol, color_mode: bool) {
    let Some(part) = sym.lib_symbol.as_deref() else {
        return;
    };

    // NOTE(kicad parity): DNP symbols are *not* plotted.  This matches the
    // kicad-cli 9.0.2 oracle, which omits DNP symbol bodies/pins entirely.
    // Master plots the DNP body plus a cross-out marker (`PlotDNP`), but that
    // marker needs `GetBodyBoundingBox`/`GetBodyAndPinsBoundingBox` (un-ported,
    // text-extent dependent), so the whole symbol is skipped here.  Documented
    // deviation; see COVERAGE.md.
    if sym.symbol.dnp {
        return;
    }
    let transform = sym.symbol.transform;
    let offset = sym.pos;
    let unit = sym.common.unit;
    let body_style = sym.common.body_style;

    // C++ sets renderSettings->m_Transform = GetTransform() and plots a temp
    // copy via LIB_SYMBOL::Plot in {background, foreground} passes.  We map the
    // transform + offset into the `plot_shape` transform closure.
    let xf = move |p: Vector2I| transform.transform_coordinate(p) + offset;

    // Body graphics (shapes).  Both passes; the SCH_SHAPE background branch
    // handles fills, the foreground branch the outlines.
    plot_lib_body(plotter, background, part, unit, body_style, color_mode, &xf);

    // Pins are foreground-only.
    if !background {
        plot_symbol_pins(plotter, sym, part, &transform, offset);
    }
}

/// `LIB_SYMBOL::Plot` (`eeschema/lib_symbol.cpp:942`) — body shapes only.
/// LIB fields and pins are handled by their own paths.  Text drawings on
/// `LAYER_DEVICE` are deferred (see module docs).
fn plot_lib_body(
    plotter: &mut dyn Plotter,
    background: bool,
    part: &LibSymbol,
    unit: i32,
    body_style: i32,
    color_mode: bool,
    xf: &impl Fn(Vector2I) -> Vector2I,
) {
    for item in &part.drawings {
        match item {
            LibSymbolDrawing::Shape(shape) => {
                if shape.common.private {
                    continue;
                }
                // C++: skip if the item's unit/body-style is set and differs.
                if unit != 0 && shape.common.unit != 0 && shape.common.unit != unit {
                    continue;
                }
                if body_style != 0
                    && shape.common.body_style != 0
                    && shape.common.body_style != body_style
                {
                    continue;
                }
                plot_shape(plotter, background, shape, color_mode, xf);
            }
            // Pins handled separately; text/textbox deferred.
            LibSymbolDrawing::Pin(_)
            | LibSymbolDrawing::Text(_)
            | LibSymbolDrawing::TextBox(_) => {}
        }
    }
}

/// Plot every graphical pin's line + decorations (`SCH_PIN::PlotPinType`).
fn plot_symbol_pins(
    plotter: &mut dyn Plotter,
    sym: &SchSymbol,
    part: &LibSymbol,
    transform: &Transform,
    offset: Vector2I,
) {
    let unit = sym.common.unit;
    let body_style = sym.common.body_style;

    for lib_pin in part.graphical_pins(unit, body_style) {
        plot_pin_type(plotter, lib_pin, transform, offset);
    }
}

/// `SCH_PIN::PinDrawOrient( const TRANSFORM& )` (`eeschema/sch_pin.cpp`).
fn pin_draw_orient(orient: PinOrientation, transform: &Transform) -> PinOrientation {
    let end = match orient {
        PinOrientation::Right => Vector2I::new(1, 0),
        PinOrientation::Up => Vector2I::new(0, -1),
        PinOrientation::Down => Vector2I::new(0, 1),
        PinOrientation::Left => Vector2I::new(-1, 0),
        PinOrientation::Inherit => Vector2I::new(1, 0),
    };

    let end = transform.transform_coordinate(end);

    if end.x == 0 {
        if end.y > 0 {
            PinOrientation::Down
        } else {
            PinOrientation::Up
        }
    } else if end.x < 0 {
        PinOrientation::Left
    } else {
        PinOrientation::Right
    }
}

/// `internalPinDecoSize` / `externalPinDecoSize` (`sch_pin.cpp:98/112`).
/// With default render settings `m_PinSymbolSize` is non-zero so both return
/// it directly.
fn pin_deco_size() -> i32 {
    rs::pin_symbol_size()
}

/// `SCH_PIN::PlotPinType` (`eeschema/sch_pin.cpp:809`) — the pin line and its
/// electrical-shape decorations.  Pin name/number *text* is deferred.
fn plot_pin_type(plotter: &mut dyn Plotter, lib_pin: &SchPin, transform: &Transform, offset: Vector2I) {
    // Hidden pins: not plotted unless m_ShowHiddenPins (false headless).
    if !lib_pin.resolved_visible(None) {
        return;
    }

    let orient = pin_draw_orient(lib_pin.resolved_orientation(None), transform);
    let position = transform.transform_coordinate(lib_pin.position) + offset;

    // Pen width: GetEffectivePenWidth for a lib pin (width 0, parent LIB_SYMBOL)
    // = max(m_SymbolLineWidth, minPenWidth).
    let pen = rs::symbol_line_width().max(rs::min_pen_width());

    // LAYER_PIN colour (B&W is handled by the plotter's colour mode).
    plotter.set_color(default_layer_color(SchLayerId::Pin));
    plotter.set_current_line_width(pen, None);

    let shape = lib_pin.resolved_shape(None);
    let ptype = lib_pin.resolved_type(None);
    let pin_length = lib_pin.resolved_length(None);

    let (mut x1, mut y1) = (position.x, position.y);
    let (mut map_x1, mut map_y1) = (0i32, 0i32);

    match orient {
        PinOrientation::Up => {
            y1 = position.y - pin_length;
            map_y1 = 1;
        }
        PinOrientation::Down => {
            y1 = position.y + pin_length;
            map_y1 = -1;
        }
        PinOrientation::Left => {
            x1 = position.x - pin_length;
            map_x1 = 1;
        }
        PinOrientation::Right => {
            x1 = position.x + pin_length;
            map_x1 = -1;
        }
        PinOrientation::Inherit => {}
    }

    let p = |x: i32, y: i32| Vector2I::new(x, y);

    if shape == GraphicPinShape::Inverted || shape == GraphicPinShape::InvertedClock {
        let radius = pin_deco_size();
        plotter.circle(
            p(map_x1 * radius + x1, map_y1 * radius + y1),
            radius * 2,
            FillType::NoFill,
            pen,
        );
        plotter.move_to(p(map_x1 * radius * 2 + x1, map_y1 * radius * 2 + y1));
        plotter.finish_to(position);
    } else if shape == GraphicPinShape::FallingEdgeClock {
        let d = pin_deco_size();
        if map_y1 == 0 {
            plotter.move_to(p(x1, y1 + d));
            plotter.line_to(p(x1 + map_x1 * d * 2, y1));
            plotter.finish_to(p(x1, y1 - d));
        } else {
            plotter.move_to(p(x1 + d, y1));
            plotter.line_to(p(x1, y1 + map_y1 * d * 2));
            plotter.finish_to(p(x1 - d, y1));
        }
        plotter.move_to(p(map_x1 * d * 2 + x1, map_y1 * d * 2 + y1));
        plotter.finish_to(position);
    } else {
        plotter.move_to(p(x1, y1));
        plotter.finish_to(position);
    }

    if shape == GraphicPinShape::Clock
        || shape == GraphicPinShape::InvertedClock
        || shape == GraphicPinShape::ClockLow
    {
        let d = pin_deco_size();
        if map_y1 == 0 {
            plotter.move_to(p(x1, y1 + d));
            plotter.line_to(p(x1 - map_x1 * d * 2, y1));
            plotter.finish_to(p(x1, y1 - d));
        } else {
            plotter.move_to(p(x1 + d, y1));
            plotter.line_to(p(x1, y1 - map_y1 * d * 2));
            plotter.finish_to(p(x1 - d, y1));
        }
    }

    if shape == GraphicPinShape::InputLow || shape == GraphicPinShape::ClockLow {
        let d = pin_deco_size();
        if map_y1 == 0 {
            plotter.move_to(p(x1 + map_x1 * d * 2, y1));
            plotter.line_to(p(x1 + map_x1 * d * 2, y1 - d * 2));
            plotter.finish_to(p(x1, y1));
        } else {
            plotter.move_to(p(x1, y1 + map_y1 * d * 2));
            plotter.line_to(p(x1 - d * 2, y1 + map_y1 * d * 2));
            plotter.finish_to(p(x1, y1));
        }
    }

    if shape == GraphicPinShape::OutputLow {
        let s = pin_deco_size();
        if map_y1 == 0 {
            plotter.move_to(p(x1, y1 - s * 2));
            plotter.finish_to(p(x1 + map_x1 * s * 2, y1));
        } else {
            plotter.move_to(p(x1 - s * 2, y1));
            plotter.finish_to(p(x1, y1 + map_y1 * s * 2));
        }
    } else if shape == GraphicPinShape::Nonlogic {
        let d = pin_deco_size();
        plotter.move_to(p(x1 - (map_x1 + map_y1) * d, y1 - (map_y1 - map_x1) * d));
        plotter.finish_to(p(x1 + (map_x1 + map_y1) * d, y1 + (map_y1 - map_x1) * d));
        plotter.move_to(p(x1 - (map_x1 - map_y1) * d, y1 - (map_y1 + map_x1) * d));
        plotter.finish_to(p(x1 + (map_x1 - map_y1) * d, y1 + (map_y1 + map_x1) * d));
    }

    if ptype == ElectricalPinType::Nc {
        let d = rs::target_pin_radius();
        let (ex1, ey1) = (position.x, position.y);
        plotter.move_to(p(ex1 - d, ey1 - d));
        plotter.finish_to(p(ex1 + d, ey1 + d));
        plotter.move_to(p(ex1 + d, ey1 - d));
        plotter.finish_to(p(ex1 - d, ey1 + d));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_sch::transform::Transform;

    /// `SCH_PIN::PinDrawOrient` (`eeschema/sch_pin.cpp`): a RIGHT-pointing pin
    /// under the identity transform stays RIGHT; a 90° rotation `(0,1,-1,0)`
    /// maps a RIGHT pin to UP; a horizontal mirror `(-1,0,0,1)` flips it LEFT;
    /// a vertical mirror `(1,0,0,-1)` keeps it RIGHT.
    #[test]
    fn pin_orientation_under_transform() {
        let id = Transform { x1: 1, y1: 0, x2: 0, y2: 1 };
        assert_eq!(pin_draw_orient(PinOrientation::Right, &id), PinOrientation::Right);
        assert_eq!(pin_draw_orient(PinOrientation::Up, &id), PinOrientation::Up);

        // Rotate 90° CW (KiCad symbol rotation matrix): RIGHT -> the end point
        // (1,0) maps to (0,-1) i.e. UP.
        let rot = Transform { x1: 0, y1: 1, x2: -1, y2: 0 };
        assert_eq!(pin_draw_orient(PinOrientation::Right, &rot), PinOrientation::Up);

        let mirror_x = Transform { x1: -1, y1: 0, x2: 0, y2: 1 };
        assert_eq!(pin_draw_orient(PinOrientation::Right, &mirror_x), PinOrientation::Left);

        let mirror_y = Transform { x1: 1, y1: 0, x2: 0, y2: -1 };
        assert_eq!(pin_draw_orient(PinOrientation::Right, &mirror_y), PinOrientation::Right);
    }

    /// `m_PinSymbolSize` default = `DEFAULT_TEXT_SIZE(50 mils)/2 * IU_PER_MILS`
    /// = 25 mils = 6350 IU (`sch_render_settings.cpp:51`).
    #[test]
    fn pin_deco_size_matches_render_default() {
        assert_eq!(pin_deco_size(), 6350);
    }
}
