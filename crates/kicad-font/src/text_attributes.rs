//! Ported from `include/font/text_attributes.h` and
//! `common/font/text_attributes.cpp`.
//!
//! Deviations: `m_Font` (a `KIFONT::FONT*`) is represented by the font *name*
//! (which is exactly what the C++ `Compare` uses), and `m_Color`
//! (`KIGFX::COLOR4D`) is omitted — colors are a rendering concern not ported
//! in this crate.

use std::cmp::Ordering;

use kicad_math::eda_angle::{EdaAngle, ANGLE_0};
use kicad_math::vector2d::Vector2I;

/// `GR_TEXT_H_ALIGN_T`.
///
/// NB: the C++ enum values -1/0/1 are used in computations; mirrored here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i8)]
pub enum GrTextHAlign {
    Left = -1,
    Center = 0,
    Right = 1,
    Indeterminate = 2,
}

/// `GR_TEXT_V_ALIGN_T`
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i8)]
pub enum GrTextVAlign {
    Top = -1,
    Center = 0,
    Bottom = 1,
    Indeterminate = 2,
}

/// `GetFlippedAlignment( GR_TEXT_H_ALIGN_T )`
pub const fn get_flipped_h_alignment(align: GrTextHAlign) -> GrTextHAlign {
    match align {
        GrTextHAlign::Left => GrTextHAlign::Right,
        GrTextHAlign::Right => GrTextHAlign::Left,
        GrTextHAlign::Center | GrTextHAlign::Indeterminate => align,
    }
}

/// `GetFlippedAlignment( GR_TEXT_V_ALIGN_T )`
pub const fn get_flipped_v_alignment(align: GrTextVAlign) -> GrTextVAlign {
    match align {
        GrTextVAlign::Bottom => GrTextVAlign::Top,
        GrTextVAlign::Top => GrTextVAlign::Bottom,
        GrTextVAlign::Center | GrTextVAlign::Indeterminate => align,
    }
}

/// `ToHAlignment( int )`
pub const fn to_h_alignment(x: i32) -> GrTextHAlign {
    if x < 0 {
        GrTextHAlign::Left
    } else if x > 0 {
        GrTextHAlign::Right
    } else {
        GrTextHAlign::Center
    }
}

/// `TEXT_ATTRIBUTES`
#[derive(Debug, Clone)]
pub struct TextAttributes {
    /// Name of `m_Font` (empty when the C++ pointer would be null).
    pub font_name: String,
    pub halign: GrTextHAlign,
    pub valign: GrTextVAlign,
    pub angle: EdaAngle,
    pub line_spacing: f64,
    pub stroke_width: i32,
    pub italic: bool,
    pub bold: bool,
    pub underlined: bool,
    pub hover: bool,
    pub mirrored: bool,
    pub multiline: bool,
    pub size: Vector2I,
    /// If true, keep rotation angle between -90...90 degrees for readability.
    pub keep_upright: bool,
    pub stored_stroke_width: i32,
}

impl Default for TextAttributes {
    /// `TEXT_ATTRIBUTES::TEXT_ATTRIBUTES` (`common/font/text_attributes.cpp:24`).
    fn default() -> Self {
        TextAttributes {
            font_name: String::new(),
            halign: GrTextHAlign::Center,
            valign: GrTextVAlign::Center,
            angle: ANGLE_0,
            line_spacing: 1.0,
            stroke_width: 0,
            italic: false,
            bold: false,
            underlined: false,
            hover: false,
            mirrored: false,
            multiline: true,
            size: Vector2I::new(0, 0),
            keep_upright: false,
            stored_stroke_width: 0,
        }
    }
}

impl TextAttributes {
    /// `TEXT_ATTRIBUTES::Compare` (`common/font/text_attributes.cpp:44`).
    ///
    /// NOTE(kicad parity): the color comparison step is omitted (colors are
    /// not ported); all other steps are in the same order as the C++.
    pub fn compare(&self, rhs: &TextAttributes) -> i32 {
        match self.font_name.cmp(&rhs.font_name) {
            Ordering::Less => return -1,
            Ordering::Greater => return 1,
            Ordering::Equal => {}
        }

        if self.size.x != rhs.size.x {
            return self.size.x - rhs.size.x;
        }

        if self.size.y != rhs.size.y {
            return self.size.y - rhs.size.y;
        }

        if self.stroke_width != rhs.stroke_width {
            return self.stroke_width - rhs.stroke_width;
        }

        if self.angle.as_degrees() != rhs.angle.as_degrees() {
            return if self.angle.as_degrees() < rhs.angle.as_degrees() { -1 } else { 1 };
        }

        if self.line_spacing != rhs.line_spacing {
            return if self.line_spacing < rhs.line_spacing { -1 } else { 1 };
        }

        if self.halign != rhs.halign {
            return self.halign as i32 - rhs.halign as i32;
        }

        if self.valign != rhs.valign {
            return self.valign as i32 - rhs.valign as i32;
        }

        if self.italic != rhs.italic {
            return self.italic as i32 - rhs.italic as i32;
        }

        if self.bold != rhs.bold {
            return self.bold as i32 - rhs.bold as i32;
        }

        if self.underlined != rhs.underlined {
            return self.underlined as i32 - rhs.underlined as i32;
        }

        if self.mirrored != rhs.mirrored {
            return self.mirrored as i32 - rhs.mirrored as i32;
        }

        if self.multiline != rhs.multiline {
            return self.multiline as i32 - rhs.multiline as i32;
        }

        self.keep_upright as i32 - rhs.keep_upright as i32
    }
}

/// `operator==` is defined via `Compare` in the C++ (so `m_Hover` and
/// `m_StoredStrokeWidth` do not participate).
impl PartialEq for TextAttributes {
    fn eq(&self, other: &Self) -> bool {
        self.compare(other) == 0
    }
}

impl PartialOrd for TextAttributes {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.compare(other).cmp(&0))
    }
}
