//! `PSLIKE_PLOTTER` shared helpers — port of the common parts of
//! `common/plotters/PS_plotter.cpp` (`PSLIKE_PLOTTER` methods).
//!
//! The C++ intermediate class maps to free functions shared by the PS, PDF
//! and SVG plotters.  `computeTextParameters` and the Helvetica AFM width
//! tables are only needed for native (non-stroked) text output, which is not
//! ported (all text is stroked); see COVERAGE.md.

use kicad_math::trigo::rotate_point;
use kicad_math::{EdaAngle, ShapePolySet, Vector2I, ANGLE_90};

use crate::convert_shapes::{transform_round_chamfered_rect_to_polygon, ErrorLoc};
use crate::plotter::Plotter;
use crate::types::{Color4D, FillType, PlotData};

/// `postscriptTextAscent`: height of the postscript font (from the AFM).
pub const POSTSCRIPT_TEXT_ASCENT: f64 = 0.718;

/// `getFillId` (`PS_plotter.cpp:53`): id used to select a ps macro from a
/// fill mode for arc, rect, circle and poly draw primitives.
pub fn get_fill_id(fill: FillType) -> i32 {
    if fill == FillType::NoFill {
        return 0;
    }

    if fill == FillType::FilledShape {
        return 1;
    }

    2
}

/// `PSLIKE_PLOTTER::SetColor` (`PS_plotter.cpp:65`): computes the effective
/// rgba values; the plotter-specific emit operator is left to the caller.
pub fn pslike_color_args(color: Color4D, color_mode: bool, negative_mode: bool) -> (f64, f64, f64, f64) {
    if color_mode {
        if negative_mode {
            (1.0 - color.r, 1.0 - color.g, 1.0 - color.b, color.a)
        } else {
            (color.r, color.g, color.b, color.a)
        }
    } else {
        // B/W Mode - use BLACK or WHITE for all items.  Note the 2 colors
        // are used in B&W mode, mainly by Pcbnew to draw holes in white on
        // pads in black.
        let k = if color == Color4D::WHITE { 1.0 } else { 0.0 };

        if negative_mode {
            (1.0 - k, 1.0 - k, 1.0 - k, 1.0)
        } else {
            (k, k, k, 1.0)
        }
    }
}

/// `PSLIKE_PLOTTER::FlashPadCircle` (`PS_plotter.cpp:119`).
pub fn flash_pad_circle(plotter: &mut dyn Plotter, pad_pos: Vector2I, diameter: i32) {
    plotter.circle(pad_pos, diameter, FillType::FilledShape, 0);
}

/// `PSLIKE_PLOTTER::FlashPadOval` (`PS_plotter.cpp:93`).
pub fn flash_pad_oval(
    plotter: &mut dyn Plotter,
    pad_pos: Vector2I,
    a_size: Vector2I,
    pad_orient: EdaAngle,
    data: Option<&PlotData>,
) {
    let mut size = a_size;
    let mut orient = pad_orient;

    // The pad is reduced to an oval by dy > dx
    if size.x > size.y {
        std::mem::swap(&mut size.x, &mut size.y);
        orient += ANGLE_90;
    }

    let delta = size.y - size.x;
    let mut a = Vector2I::new(0, -delta / 2);
    let mut b = Vector2I::new(0, delta / 2);

    rotate_point(&mut a, orient);
    rotate_point(&mut b, orient);

    plotter.thick_segment(a + pad_pos, b + pad_pos, size.x, data);
}

/// `PSLIKE_PLOTTER::FlashPadRect` (`PS_plotter.cpp:125`).
pub fn flash_pad_rect(
    plotter: &mut dyn Plotter,
    pad_pos: Vector2I,
    size: Vector2I,
    pad_orient: EdaAngle,
    data: Option<&PlotData>,
) {
    let dx = size.x / 2;
    let dy = size.y / 2;

    let mut corner_list = vec![
        Vector2I::new(pad_pos.x - dx, pad_pos.y + dy),
        Vector2I::new(pad_pos.x - dx, pad_pos.y - dy),
        Vector2I::new(pad_pos.x + dx, pad_pos.y - dy),
        Vector2I::new(pad_pos.x + dx, pad_pos.y + dy),
    ];

    for corner in corner_list.iter_mut() {
        let mut c = *corner;
        kicad_math::trigo::rotate_point_about(&mut c, pad_pos, pad_orient);
        *corner = c;
    }

    corner_list.push(corner_list[0]);

    plotter.plot_poly(&corner_list, FillType::FilledShape, 0, data);
}

/// `PSLIKE_PLOTTER::FlashPadRoundRect` (`PS_plotter.cpp:158`).
pub fn flash_pad_round_rect(
    plotter: &mut dyn Plotter,
    pad_pos: Vector2I,
    size: Vector2I,
    corner_radius: i32,
    orient: EdaAngle,
    data: Option<&PlotData>,
) {
    let mut outline = ShapePolySet::new();
    let max_error = plotter.get_plotter_arc_high_def();
    transform_round_chamfered_rect_to_polygon(
        &mut outline,
        pad_pos,
        size,
        orient,
        corner_radius,
        0.0,
        0,
        0,
        max_error,
        ErrorLoc::Inside,
    );

    // TransformRoundRectToPolygon creates only one convex polygon
    let poly = outline.outline(0);
    let mut corner_list: Vec<Vector2I> = Vec::with_capacity(poly.point_count() as usize + 1);

    for ii in 0..poly.point_count() {
        corner_list.push(poly.cpoint(ii));
    }

    // Close polygon
    corner_list.push(corner_list[0]);

    plotter.plot_poly(&corner_list, FillType::FilledShape, 0, data);
}

/// `PSLIKE_PLOTTER::FlashPadCustom` (`PS_plotter.cpp:181`).
pub fn flash_pad_custom(
    plotter: &mut dyn Plotter,
    polygons: &ShapePolySet,
    data: Option<&PlotData>,
) {
    for cnt in 0..polygons.outline_count() {
        let poly = polygons.outline(cnt);

        let mut corner_list: Vec<Vector2I> = Vec::with_capacity(poly.point_count() as usize + 1);

        for ii in 0..poly.point_count() {
            corner_list.push(poly.cpoint(ii));
        }

        // Close polygon
        corner_list.push(corner_list[0]);

        plotter.plot_poly(&corner_list, FillType::FilledShape, 0, data);
    }
}

/// `PSLIKE_PLOTTER::FlashPadTrapez` (`PS_plotter.cpp:203`).
pub fn flash_pad_trapez(
    plotter: &mut dyn Plotter,
    pad_pos: Vector2I,
    corners: &[Vector2I; 4],
    pad_orient: EdaAngle,
    data: Option<&PlotData>,
) {
    let mut corner_list: Vec<Vector2I> = corners.to_vec();

    for corner in corner_list.iter_mut() {
        rotate_point(corner, pad_orient);
        *corner += pad_pos;
    }

    corner_list.push(corner_list[0]);
    plotter.plot_poly(&corner_list, FillType::FilledShape, 0, data);
}

/// `PSLIKE_PLOTTER::encodeStringForPlotter` (`PS_plotter.cpp:231`):
/// escape a string for postscript output (Latin-1 subset only).
pub fn encode_string_for_plotter(unicode: &str) -> String {
    let mut converted = String::with_capacity(unicode.len() + 2);

    converted.push('(');

    for ch in unicode.chars() {
        if (ch as u32) < 256 {
            match ch {
                // These characters must be escaped
                '(' | ')' | '\\' => {
                    converted.push('\\');
                    converted.push(ch);
                }
                _ => converted.push(ch),
            }
        }
    }

    converted.push(')');

    converted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_ps_string() {
        assert_eq!(encode_string_for_plotter("hello"), "(hello)");
        assert_eq!(encode_string_for_plotter("a(b)c\\"), "(a\\(b\\)c\\\\)");
        // > 255 chars are dropped
        assert_eq!(encode_string_for_plotter("aé☃b"), "(aéb)");
    }

    #[test]
    fn fill_ids() {
        assert_eq!(get_fill_id(FillType::NoFill), 0);
        assert_eq!(get_fill_id(FillType::FilledShape), 1);
        assert_eq!(get_fill_id(FillType::FilledWithBgBodycolor), 2);
    }

    #[test]
    fn bw_color() {
        assert_eq!(pslike_color_args(Color4D::WHITE, false, false), (1.0, 1.0, 1.0, 1.0));
        assert_eq!(pslike_color_args(Color4D::BLACK, false, false), (0.0, 0.0, 0.0, 1.0));
        assert_eq!(
            pslike_color_args(Color4D::new(1.0, 0.0, 0.0, 1.0), false, false),
            (0.0, 0.0, 0.0, 1.0)
        );
        // negative mode inverts
        assert_eq!(pslike_color_args(Color4D::BLACK, false, true), (1.0, 1.0, 1.0, 1.0));
    }
}
