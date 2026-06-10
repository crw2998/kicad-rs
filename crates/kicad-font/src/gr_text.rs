//! Ported from `include/gr_text.h` / `common/gr_text.cpp` — the pen-width
//! helpers for bold/normal text (DRC-relevant; the drawing functions
//! `GRPrintText`/`GRTextWidth` are GAL/wxDC rendering and are not ported).

use kicad_math::util::kiround_i32;
use kicad_math::vector2d::Vector2I;

use crate::text_attributes::TextAttributes;

/// `GetPenSizeForBold( int )` — the "best" pen size to draw/plot bold text.
pub fn get_pen_size_for_bold(text_size: i32) -> i32 {
    kiround_i32(text_size as f64 / 5.0)
}

/// `GetPenSizeForBold( const wxSize& )`
pub fn get_pen_size_for_bold_size(text_size: Vector2I) -> i32 {
    get_pen_size_for_bold(text_size.x.min(text_size.y))
}

/// `GetPenSizeForDemiBold( int )`
pub fn get_pen_size_for_demi_bold(text_size: i32) -> i32 {
    kiround_i32(text_size as f64 / 6.0)
}

/// `GetPenSizeForDemiBold( const wxSize& )`
pub fn get_pen_size_for_demi_bold_size(text_size: Vector2I) -> i32 {
    get_pen_size_for_demi_bold(text_size.x.min(text_size.y))
}

/// `GetPenSizeForNormal( int )`
pub fn get_pen_size_for_normal(text_size: i32) -> i32 {
    kiround_i32(text_size as f64 / 8.0)
}

/// `GetPenSizeForNormal( const wxSize& )`
pub fn get_pen_size_for_normal_size(text_size: Vector2I) -> i32 {
    get_pen_size_for_normal(text_size.x.min(text_size.y))
}

/// `ClampTextPenSize( int, int, bool )` — pen width should not allow
/// characters to become cluttered up in their own fatness: hard limit at 25%
/// of the font size, 18% for non-decorative ("strict") text.
pub fn clamp_text_pen_size(pen_size: i32, size: i32, strict: bool) -> i32 {
    let scale = if strict { 0.18 } else { 0.25 };
    let max_width = kiround_i32(size as f64 * scale);

    pen_size.min(max_width)
}

/// `ClampTextPenSize( float, int, bool )`
pub fn clamp_text_pen_size_f(pen_size: f32, size: i32, strict: bool) -> f32 {
    let scale: f64 = if strict { 0.18 } else { 0.25 };
    // NOTE(kicad parity): the C++ casts aSize to float *before* the double
    // multiply, then narrows the result back to float.
    let max_width = (size as f32 as f64 * scale) as f32;

    pen_size.min(max_width)
}

/// `ClampTextPenSize( int, const VECTOR2I&, bool )`
pub fn clamp_text_pen_size_v(pen_size: i32, size: Vector2I, strict: bool) -> i32 {
    clamp_text_pen_size(pen_size, size.x.abs().min(size.y.abs()), strict)
}

/// `InferBold( TEXT_ATTRIBUTES* )` (gr_text.h:82).
pub fn infer_bold(attrs: &mut TextAttributes) {
    let pen_size = attrs.stroke_width;
    let text_size = Vector2I::new(attrs.size.x, attrs.size.y);

    attrs.bold = (pen_size - get_pen_size_for_bold_size(text_size)).abs()
        < (pen_size - get_pen_size_for_normal_size(text_size)).abs();
}

/// `GetKnockoutTextMargin( const VECTOR2I&, int )` (gr_text.h:95).
pub fn get_knockout_text_margin(size: Vector2I, thickness: i32) -> i32 {
    kiround_i32(thickness as f64 / 2.0).max(kiround_i32(size.y as f64 / 9.0))
}
