//! `SCH_SYMBOL::Plot` + `LIB_SYMBOL::Plot` + `SCH_PIN` geometry
//! (`eeschema/sch_symbol.cpp`, `lib_symbol.cpp`, `sch_pin.cpp`).
//!
//! This module ports symbol plotting: the library body graphics (run through
//! the symbol `TRANSFORM` + position offset), the pin lines and their
//! electrical-shape decorations (`PlotPinType`), pin name/number *text*
//! (`PlotPinTexts`), instance field text (`SCH_FIELD::Plot`), and the DNP
//! cross-out (`PlotDNP`, behind the `plot_dnp_master` deviation switch).
//!
//! NOTE(kicad parity / scope): library-symbol embedded text (`SCH_TEXT::Plot`
//! on `LAYER_DEVICE`) is not yet emitted.  Field bbox-centring on rotated /
//! mirrored symbols carries a known anchor offset (see COVERAGE.md).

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
pub fn plot_symbol(
    plotter: &mut dyn Plotter,
    background: bool,
    sym: &SchSymbol,
    color_mode: bool,
    plot_dnp_master: bool,
) {
    plot_symbol_on_sheet(plotter, background, sym, color_mode, plot_dnp_master, None)
}

/// `plot_symbol` with the current sheet's `KIID_PATH`, mirroring
/// `SCH_SHEET_PATH::UpdateAllScreenReferences` (`sch_sheet_path.cpp`): the
/// plotted unit and reference come from the symbol *instance* matching the
/// sheet path (multi-instance hierarchies select different units/references
/// per path), falling back to the symbol's own unit/reference field.
pub fn plot_symbol_on_sheet(
    plotter: &mut dyn Plotter,
    background: bool,
    sym: &SchSymbol,
    color_mode: bool,
    plot_dnp_master: bool,
    sheet_path: Option<&kicad_core::kiid::KiidPath>,
) {
    let Some(part) = sym.lib_symbol.as_deref() else {
        return;
    };

    // NOTE(kicad parity / deviation switch): DNP symbols.  `kicad-cli` 9.0.2
    // (our oracle) omits DNP symbol bodies/pins entirely; that is the default
    // (`plot_dnp_master == false`).  KiCad *master* plots the DNP body plus a
    // cross-out marker (`PlotDNP`); enable that with `plot_dnp_master`.  See
    // COVERAGE.md.
    if sym.symbol.dnp && !plot_dnp_master {
        return;
    }
    let transform = sym.symbol.transform;
    let offset = sym.pos;

    // `SCH_SYMBOL::GetUnitSelection( aSheet )` / `GetRef( aSheet, true )`.
    let instance = sheet_path.and_then(|p| sym.instance(p));
    let unit = instance.map(|i| i.unit).unwrap_or(sym.common.unit);
    let body_style = sym.common.body_style;

    // Reference display text: instance reference (per sheet path) else the
    // reference field text; multi-unit symbols get the sub-reference letter
    // (`LIB_SYMBOL::SubReference`, default 'A' + no separator).
    let base_ref = match instance {
        Some(i) if !i.reference.is_empty() => i.reference.clone(),
        _ => sym
            .field(kicad_sch::FieldT::Reference)
            .map(|f| f.text.text.clone())
            .unwrap_or_default(),
    };
    let ref_override = if part.unit_count > 1 {
        Some(format!("{base_ref}{}", LibSymbol::letter_sub_reference(unit, 'A')))
    } else {
        Some(base_ref)
    };

    // C++ sets renderSettings->m_Transform = GetTransform() and plots a temp
    // copy via LIB_SYMBOL::Plot in {background, foreground} passes.  We map the
    // transform + offset into the `plot_shape` transform closure.
    let xf = move |p: Vector2I| transform.transform_coordinate(p) + offset;

    // Body graphics (shapes).  Both passes; the SCH_SHAPE background branch
    // handles fills, the foreground branch the outlines.
    plot_lib_body(plotter, background, part, unit, body_style, color_mode, &xf);

    // Pins are foreground-only.
    if !background {
        plot_symbol_pins(plotter, sym, part, &transform, offset, unit);
    }

    // Symbol field text (reference / value / user) — both passes (the field
    // plot is a no-op on the background pass).
    plot_symbol_fields(plotter, background, sym, &transform, ref_override.as_deref());

    // DNP cross-out marker (master behaviour) — foreground-only.
    if sym.symbol.dnp && plot_dnp_master && !background {
        plot_dnp(plotter, sym, part, &transform, offset, unit);
    }
}

/// `SCH_SYMBOL::PlotDNP` (`eeschema/sch_symbol.cpp`).  Draws the DNP cross-out
/// over the inflated body bounding box.  Master-only (see the deviation switch).
fn plot_dnp(
    plotter: &mut dyn Plotter,
    sym: &SchSymbol,
    part: &LibSymbol,
    transform: &Transform,
    offset: Vector2I,
    unit: i32,
) {
    use kicad_core::base_units::SCH_IU_SCALE;

    let body_style = sym.common.body_style;

    let Some(bbox) = body_bounding_box(part, unit, body_style, transform, offset, false) else {
        return;
    };
    let pins = body_bounding_box(part, unit, body_style, transform, offset, true).unwrap_or(bbox);

    let (bx0, by0, bx1, by1) = bbox;
    let (px0, py0, px1, py1) = pins;

    let mut margin_x = (bx0 - px0).max(px1 - bx1) as f64;
    let mut margin_y = (by0 - py0).max(py1 - by1) as f64;

    let stroke_width = 3 * SCH_IU_SCALE.mils_to_iu(rs::DEFAULT_LINE_WIDTH_MILS);

    margin_x = (margin_x * 0.6).max(margin_y * 0.3);
    margin_y = (margin_y * 0.6).max(margin_x * 0.3);

    let inf_x = margin_x.round() as i32;
    let inf_y = margin_y.round() as i32;

    let o = Vector2I::new(bx0 - inf_x, by0 - inf_y);
    let e = Vector2I::new(bx1 + inf_x, by1 + inf_y);
    let w = e.x - o.x;
    let h = e.y - o.y;

    plotter.set_color(default_layer_color(SchLayerId::DnpMarker));
    plotter.set_current_line_width(stroke_width, None);
    // Two diagonals of the (inflated) bbox — ThickSegment.
    plotter.move_to(o);
    plotter.finish_to(e);
    plotter.move_to(Vector2I::new(o.x + w, o.y));
    plotter.finish_to(Vector2I::new(o.x, o.y + h));
}

/// `SCH_SYMBOL::GetBodyBoundingBox` / `GetBodyAndPinsBoundingBox`
/// (geometry-only): the min/max of the library body shapes (and, when
/// `with_pins`, the pin endpoints) mapped through the symbol transform +
/// offset.  Text drawings are excluded (matching `GetBodyBoundingBox`, which
/// excludes fields).  Returns `(x0, y0, x1, y1)` or `None` if empty.
pub fn body_bounding_box(
    part: &LibSymbol,
    unit: i32,
    body_style: i32,
    transform: &Transform,
    offset: Vector2I,
    with_pins: bool,
) -> Option<(i32, i32, i32, i32)> {
    let xf = |p: Vector2I| transform.transform_coordinate(p) + offset;

    let mut min = Vector2I::new(i32::MAX, i32::MAX);
    let mut max = Vector2I::new(i32::MIN, i32::MIN);
    let mut seen = false;

    let mut acc = |p: Vector2I| {
        min.x = min.x.min(p.x);
        min.y = min.y.min(p.y);
        max.x = max.x.max(p.x);
        max.y = max.y.max(p.y);
    };

    for item in &part.drawings {
        match item {
            LibSymbolDrawing::Shape(shape) => {
                if shape.common.private {
                    continue;
                }
                if unit != 0 && shape.common.unit != 0 && shape.common.unit != unit {
                    continue;
                }
                if body_style != 0
                    && shape.common.body_style != 0
                    && shape.common.body_style != body_style
                {
                    continue;
                }
                for p in shape_extent_points(&shape.shape) {
                    seen = true;
                    acc(xf(p));
                }
            }
            LibSymbolDrawing::Pin(pin) if with_pins => {
                if unit != 0 && pin.common.unit != 0 && pin.common.unit != unit {
                    continue;
                }
                // The pin's connection point + the far end of the drawn pin
                // line — `SCH_PIN::GetPinRoot` (`sch_pin.cpp:791`), which is
                // what `LIB_SYMBOL::GetBodyAndPinsBoundingBox` merges in.
                let root = pin.position;
                let len = pin.resolved_length(None);
                let dir = pin_unit_direction(pin.resolved_orientation(None));
                let end = Vector2I::new(root.x + dir.x * len, root.y + dir.y * len);
                seen = true;
                acc(xf(root));
                acc(xf(end));
            }
            _ => {}
        }
    }

    if seen {
        Some((min.x, min.y, max.x, max.y))
    } else {
        None
    }
}

/// Corner / extreme points of a library body shape, in lib coordinates.
fn shape_extent_points(s: &kicad_eda::eda_shape::EdaShape) -> Vec<Vector2I> {
    use kicad_eda::eda_shape::ShapeT;
    match s.shape {
        ShapeT::Segment | ShapeT::Bezier => vec![s.start, s.end],
        ShapeT::Rectangle => vec![s.start, s.end],
        ShapeT::Circle => {
            let c = s.get_center();
            let r = s.get_radius();
            vec![
                Vector2I::new(c.x - r, c.y - r),
                Vector2I::new(c.x + r, c.y + r),
            ]
        }
        ShapeT::Arc => vec![s.start, s.get_arc_mid(), s.end],
        ShapeT::Poly => {
            let mut pts = Vec::new();
            if s.poly.outline_count() > 0 {
                let o = s.poly.outline(0);
                for i in 0..o.point_count() {
                    pts.push(o.cpoint(i));
                }
            }
            pts
        }
        _ => Vec::new(),
    }
}

/// Plot the symbol's instance fields (`SCH_FIELD::Plot` with a SCH_SYMBOL
/// parent: forced CENTER/CENTER on the bbox centre).
fn plot_symbol_fields(
    plotter: &mut dyn Plotter,
    background: bool,
    sym: &SchSymbol,
    transform: &Transform,
    reference_override: Option<&str>,
) {
    use crate::convert::{color as to_plot_color, is_unspecified};
    use crate::text::plot_symbol_field;

    let parent_pos = sym.pos;
    let transform_y1 = transform.y1;

    for field in &sym.fields {
        // GetLayerColor(GetLayer()) with text-colour override.
        let color = if !is_unspecified(field.text.color) {
            to_plot_color(field.text.color)
        } else {
            default_layer_color(field.default_layer())
        };

        // `SCH_FIELD::GetShownText` resolves the REFERENCE field through
        // `SCH_SYMBOL::GetRef( sheet, true )` (instance + sub-unit letter).
        let is_reference = field.id == kicad_sch::FieldT::Reference;
        let text;
        let eda: &kicad_eda::EdaText = match reference_override {
            Some(reference) if is_reference => {
                let mut t = field.text.clone();
                t.text = reference.to_string();
                text = t;
                &text
            }
            _ => &field.text,
        };

        plot_symbol_field(
            plotter,
            background,
            eda,
            field.text.visible,
            color,
            transform_y1,
            parent_pos,
            transform,
        );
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

/// Plot every graphical pin's line + decorations (`SCH_PIN::PlotPinType`) and
/// its name/number text (`SCH_PIN::PlotPinTexts`).
fn plot_symbol_pins(
    plotter: &mut dyn Plotter,
    sym: &SchSymbol,
    part: &LibSymbol,
    transform: &Transform,
    offset: Vector2I,
    unit: i32,
) {
    let body_style = sym.common.body_style;
    let text_inside = part.symbol.pin_name_offset;
    let show_names = part.symbol.show_pin_names;
    let show_numbers = part.symbol.show_pin_numbers;

    for lib_pin in part.graphical_pins(unit, body_style) {
        plot_pin_type(plotter, lib_pin, transform, offset);
        plot_pin_text(
            plotter,
            lib_pin,
            transform,
            offset,
            text_inside,
            show_names,
            show_numbers,
        );
    }
}

/// `SCH_PIN::PlotPinTexts` wiring (`sch_pin.cpp:1454`).
fn plot_pin_text(
    plotter: &mut dyn Plotter,
    lib_pin: &SchPin,
    transform: &Transform,
    offset: Vector2I,
    text_inside: i32,
    show_names: bool,
    show_numbers: bool,
) {
    use crate::text::{plot_pin_texts, PinTextOrient};

    if !lib_pin.resolved_visible(None) {
        return;
    }

    let orient = match pin_draw_orient(lib_pin.resolved_orientation(None), transform) {
        PinOrientation::Left => PinTextOrient::Left,
        PinOrientation::Up => PinTextOrient::Up,
        PinOrientation::Down => PinTextOrient::Down,
        _ => PinTextOrient::Right,
    };
    let pos = transform.transform_coordinate(lib_pin.position) + offset;
    let length = lib_pin.resolved_length(None);

    let name = lib_pin.resolved_name(None);
    let number = &lib_pin.number;
    let name_size = lib_pin.name_text_size.unwrap_or(0);
    let num_size = lib_pin.num_text_size.unwrap_or(0);

    plot_pin_texts(
        plotter,
        pos,
        orient,
        length,
        text_inside,
        show_numbers,
        show_names,
        name,
        number,
        name_size,
        num_size,
        default_layer_color(SchLayerId::PinNam),
        default_layer_color(SchLayerId::PinNum),
    );
}

/// The unit vector a pin is drawn along, in the (Y-down, post-`parseXY( true )`)
/// library frame both KiCad and this port hold library geometry in.
///
/// NOTE(kicad parity): `SCH_PIN::PinDrawOrient` (`eeschema/sch_pin.cpp:1282`)
/// builds exactly this vector — `PIN_UP => end.y = -1`,
/// `PIN_DOWN => end.y = 1` — and `SCH_PIN::GetPinRoot` (`sch_pin.cpp:791`)
/// scales the same signs by `GetLength()` to get the far end of the pin line:
/// `PIN_UP => m_position + (0, -len)`.  Both at pinned commit `87de73b`.
///
/// This helper is the single source of those signs: `pin_draw_orient` (which
/// classifies the drawn orientation) and `body_bounding_box` (which must bound
/// the drawn pin) both go through it, so the bounding box cannot disagree with
/// the geometry it bounds.
fn pin_unit_direction(orient: PinOrientation) -> Vector2I {
    match orient {
        PinOrientation::Right => Vector2I::new(1, 0),
        PinOrientation::Up => Vector2I::new(0, -1),
        PinOrientation::Down => Vector2I::new(0, 1),
        PinOrientation::Left => Vector2I::new(-1, 0),
        PinOrientation::Inherit => Vector2I::new(1, 0),
    }
}

/// `SCH_PIN::PinDrawOrient( const TRANSFORM& )` (`eeschema/sch_pin.cpp`).
fn pin_draw_orient(orient: PinOrientation, transform: &Transform) -> PinOrientation {
    let end = transform.transform_coordinate(pin_unit_direction(orient));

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

    use kicad_eda::eda_shape::{FillT, ShapeT};
    use kicad_plot::page_info::{PageInfo, PageSizeType};
    use kicad_plot::SvgPlotter;
    use kicad_sch::lib_symbol::LibSymbol;
    use kicad_sch::sch_shape::SchShape;

    /// Build a 1-symbol SVG and return the document text.  The symbol carries a
    /// single rectangular body and the `dnp` flag.
    fn render_dnp_symbol(plot_dnp_master: bool) -> String {
        use kicad_core::base_units::SCH_IU_SCALE;

        let mut p = SvgPlotter::new();
        p.state_mut().color_mode = true;
        p.state_mut().page_info = PageInfo::new(PageSizeType::A4, false);
        p.state_mut().render_settings.default_pen_width = SCH_IU_SCALE.mils_to_iu(6);
        p.set_viewport(Vector2I::new(0, 0), SCH_IU_SCALE.iu_per_mils / 10.0, 1.0, false);
        p.start_plot("1");

        // Library symbol with one rectangle body (10 mm square around origin).
        let mut part = LibSymbol::new("DNP_TEST");
        let mut shape = SchShape::new(ShapeT::Rectangle, SchLayerId::Device, 0, FillT::NoFill);
        shape.shape.start = Vector2I::new(-SCH_IU_SCALE.mils_to_iu(200), -SCH_IU_SCALE.mils_to_iu(200));
        shape.shape.end = Vector2I::new(SCH_IU_SCALE.mils_to_iu(200), SCH_IU_SCALE.mils_to_iu(200));
        part.drawings.push(LibSymbolDrawing::Shape(shape));

        let mut sym = SchSymbol::new();
        sym.pos = Vector2I::new(SCH_IU_SCALE.mils_to_iu(2000), SCH_IU_SCALE.mils_to_iu(2000));
        sym.symbol.dnp = true;
        sym.lib_symbol = Some(Box::new(part));

        plot_symbol(&mut p, false, &sym, true, plot_dnp_master);

        p.end_plot();
        String::from_utf8(p.into_output()).unwrap()
    }

    /// DNP cross-out: with the master deviation switch *off* (oracle/9.0.2
    /// behaviour) the symbol — body and marker — is omitted entirely.  With the
    /// switch *on*, the `LAYER_DNP_MARKER` cross (css 220,9,13 → `#DC090D`) is
    /// plotted.
    #[test]
    fn dnp_cross_only_with_master_switch() {
        let off = render_dnp_symbol(false);
        assert!(
            !off.contains("#DC090D"),
            "DNP marker should be absent when plot_dnp_master is false"
        );

        let on = render_dnp_symbol(true);
        assert!(
            on.contains("#DC090D"),
            "DNP marker (#DC090D) should be plotted when plot_dnp_master is true"
        );
    }

    // -----------------------------------------------------------------------
    // Vertical-pin bounding box vs the pin geometry actually drawn
    // -----------------------------------------------------------------------

    /// A symbol with a square body and one `Up` + one `Down` pin whose roots
    /// sit outside the body, so the vertical pin extent is load-bearing.
    ///
    /// Geometry (schematic IU, library frame — Y **down**, post-`parseXY`):
    /// body `y ∈ [-50800, 50800]`; pin roots at `y = ±127000`, length 76200, so
    /// the drawn pin lines are `[50800, 127000]` and `[-127000, -50800]` — they
    /// run *inwards*, back to the body edge.
    fn vertical_pin_part() -> LibSymbol {
        use kicad_core::base_units::SCH_IU_SCALE;
        use kicad_sch::sch_pin::SchPin;

        let mut part = LibSymbol::new("VPIN_TEST");
        part.symbol.show_pin_names = false;
        part.symbol.show_pin_numbers = false;

        let mut shape = SchShape::new(ShapeT::Rectangle, SchLayerId::Device, 0, FillT::NoFill);
        shape.shape.start =
            Vector2I::new(-SCH_IU_SCALE.mils_to_iu(200), -SCH_IU_SCALE.mils_to_iu(200));
        shape.shape.end = Vector2I::new(SCH_IU_SCALE.mils_to_iu(200), SCH_IU_SCALE.mils_to_iu(200));
        part.drawings.push(LibSymbolDrawing::Shape(shape));

        for (orient, sign) in [(PinOrientation::Up, 1), (PinOrientation::Down, -1)] {
            let mut pin = SchPin::new_lib_pin();
            pin.position = Vector2I::new(0, sign * SCH_IU_SCALE.mils_to_iu(500));
            pin.length = Some(SCH_IU_SCALE.mils_to_iu(300));
            pin.orientation = orient;
            part.drawings.push(LibSymbolDrawing::Pin(pin));
        }

        part
    }

    /// Min/max y of every coordinate the SVG draws in `color`, in schematic IU.
    ///
    /// The plotter puts the stroke colour on a wrapping `<g>` and emits both
    /// `<rect>` and `<path>` children, with coordinates in millimetres; 1 IU is
    /// 1e-4 mm, so the conversion is lossless at the 4 decimals emitted.
    fn svg_y_extent(svg: &str, color: &str) -> (i32, i32) {
        let mut lo = i32::MAX;
        let mut hi = i32::MIN;

        let mut push = |mm: f64| {
            let iu = (mm * 10_000.0).round() as i32;
            lo = lo.min(iu);
            hi = hi.max(iu);
        };

        let attr = |tag: &str, name: &str| -> Option<f64> {
            tag.split(&format!("{name}=\""))
                .nth(1)?
                .split('"')
                .next()?
                .parse::<f64>()
                .ok()
        };

        for group in svg.split("<g ").skip(1) {
            let body = group.split("</g>").next().unwrap_or("");
            let header = body.split('>').next().unwrap_or("");
            if !header.contains(color) {
                continue;
            }

            for tag in body.split("<rect").skip(1) {
                let tag = tag.split('>').next().unwrap_or("");
                if let (Some(y), Some(h)) = (attr(tag, "y"), attr(tag, "height")) {
                    push(y);
                    push(y + h);
                }
            }

            for chunk in body.split("d=\"").skip(1) {
                let Some(d) = chunk.split('"').next() else { continue };
                // Commands and separators → whitespace; the remainder is a flat
                // x, y, x, y, … list.
                let flat: String =
                    d.chars().map(|c| if c.is_ascii_digit() || c == '.' || c == '-' { c } else { ' ' }).collect();
                for (i, tok) in flat.split_whitespace().enumerate() {
                    if i % 2 == 1 {
                        if let Ok(v) = tok.parse::<f64>() {
                            push(v);
                        }
                    }
                }
            }
        }

        assert!(lo <= hi, "no {color} geometry found in:\n{svg}");
        (lo, hi)
    }

    fn render_vertical_pin_symbol() -> (String, SchSymbol) {
        use kicad_core::base_units::SCH_IU_SCALE;

        let mut p = SvgPlotter::new();
        p.state_mut().color_mode = true;
        p.state_mut().page_info = PageInfo::new(PageSizeType::A4, false);
        p.state_mut().render_settings.default_pen_width = SCH_IU_SCALE.mils_to_iu(6);
        p.set_viewport(Vector2I::new(0, 0), SCH_IU_SCALE.iu_per_mils / 10.0, 1.0, false);
        p.start_plot("1");

        let mut sym = SchSymbol::new();
        sym.pos = Vector2I::new(SCH_IU_SCALE.mils_to_iu(2000), SCH_IU_SCALE.mils_to_iu(2000));
        sym.symbol.dnp = true;
        sym.lib_symbol = Some(Box::new(vertical_pin_part()));

        plot_symbol(&mut p, false, &sym, true, true);
        p.end_plot();

        (String::from_utf8(p.into_output()).unwrap(), sym)
    }

    /// `body_bounding_box( with_pins = true )` must bound the pin geometry that
    /// `plot_pin_type` actually draws.
    ///
    /// Regression test for a sign inversion in the `Up`/`Down` arms: the box
    /// took the pin far end as `root.y + len` for `Up` and `root.y - len` for
    /// `Down`, the opposite of `SCH_PIN::GetPinRoot` (`sch_pin.cpp:791`:
    /// `PIN_UP => m_position + (0, -len)`) and of the line `plot_pin_type`
    /// draws.  It therefore projected each vertical pin to the wrong side of
    /// its connection point, overstating the vertical pin overhang by
    /// `2 × length`.  `Left`/`Right` were unaffected, and a symmetric two-pin
    /// part (a resistor, a capacitor) hid it because both errors cancelled in
    /// the min/max — only the *size* was wrong.
    #[test]
    fn pins_bounding_box_matches_drawn_pin_geometry() {
        let (svg, sym) = render_vertical_pin_symbol();
        let part = sym.lib_symbol.as_deref().unwrap();

        let pins = body_bounding_box(part, 1, 1, &sym.symbol.transform, sym.pos, true)
            .expect("pins bbox");

        // Everything on LAYER_DEVICE / LAYER_PIN (both #840000): the body
        // rectangle plus the two drawn pin lines.
        let (drawn_lo, drawn_hi) = svg_y_extent(&svg, "#840000");

        assert_eq!(
            (pins.1, pins.3),
            (drawn_lo, drawn_hi),
            "pins bounding box must equal the drawn body+pin extent"
        );
    }

    /// The DNP cross-out is sized from that bounding box, so the inversion made
    /// the red X spill past the part it is marking.  Pin the invariant.
    #[test]
    fn dnp_crossout_stays_within_the_drawn_symbol() {
        let (svg, _sym) = render_vertical_pin_symbol();

        let (drawn_lo, drawn_hi) = svg_y_extent(&svg, "#840000");
        let (cross_lo, cross_hi) = svg_y_extent(&svg, "#DC090D");

        assert!(
            cross_lo >= drawn_lo && cross_hi <= drawn_hi,
            "DNP cross y-extent [{cross_lo}, {cross_hi}] must stay within the drawn \
             symbol [{drawn_lo}, {drawn_hi}]"
        );
    }
}
