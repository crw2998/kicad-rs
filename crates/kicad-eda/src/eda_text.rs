//! `EDA_TEXT` data model (`include/eda_text.h`, `common/eda_text.cpp`).
//!
//! Only the serialized state is ported: text, hyperlink, position,
//! visibility and `TEXT_ATTRIBUTES`. Rendering, bounding-box and effective
//! shape computation are deferred (see `COVERAGE.md`).

use kicad_core::base_units::EdaIuScale;
use kicad_font::text_attributes::TextAttributes;
use kicad_math::vector2d::Vector2I;
use kicad_settings::color4d::{Color4d, UNSPECIFIED};

/// `DEFAULT_SIZE_TEXT` (`eda_text.h`): default text height in mils (1/1000").
pub const DEFAULT_SIZE_TEXT: i32 = 50;

/// `GetPenSizeForBold( int )` (`common/gr_text.cpp:37`).
pub fn get_pen_size_for_bold(text_size: i32) -> i32 {
    kicad_core::kiround(text_size as f64 / 5.0)
}

/// `GetPenSizeForDemiBold( int )` (`common/gr_text.cpp:43`).
pub fn get_pen_size_for_demi_bold(text_size: i32) -> i32 {
    kicad_core::kiround(text_size as f64 / 6.0)
}

/// `GetPenSizeForNormal( int )` (`common/gr_text.cpp:61`).
pub fn get_pen_size_for_normal(text_size: i32) -> i32 {
    kicad_core::kiround(text_size as f64 / 8.0)
}

/// `ClampTextPenSize( int, int, bool )` (`common/gr_text.cpp:73`).
pub fn clamp_text_pen_size(pen_size: i32, size: i32, strict: bool) -> i32 {
    let scale = if strict { 0.18 } else { 0.25 };
    let max_width = kicad_core::kiround(size as f64 * scale);
    std::cmp::min(pen_size, max_width)
}

/// `ClampTextPenSize( int, const VECTOR2I&, bool )` (`common/gr_text.cpp:91`).
pub fn clamp_text_pen_size_v(pen_size: i32, size: Vector2I, strict: bool) -> i32 {
    clamp_text_pen_size(pen_size, std::cmp::min(size.x.abs(), size.y.abs()), strict)
}

/// `EDA_TEXT` — serialized state only.
#[derive(Debug, Clone, PartialEq)]
pub struct EdaText {
    /// `m_text` (the raw, escaped source text).
    pub text: String,
    /// `m_hyperlink`; empty when the text is not a hyperlink.
    pub hyperlink: String,
    /// `m_attributes`.
    pub attrs: TextAttributes,
    /// `TEXT_ATTRIBUTES::m_Color`.
    ///
    /// NOTE(kicad parity): the C++ stores the color inside `TEXT_ATTRIBUTES`;
    /// the kicad-font port omits it (rendering concern), so the EDA model
    /// carries it alongside. Default `COLOR4D::UNSPECIFIED`.
    pub color: Color4d,
    /// `m_pos`.
    pub pos: Vector2I,
    /// `m_visible` (for SCH_FIELDs and PCB_FIELDs). Constructor sets `true`.
    pub visible: bool,
}

impl EdaText {
    /// `EDA_TEXT::EDA_TEXT( const EDA_IU_SCALE&, const wxString& )`
    /// (`common/eda_text.cpp:102`): visible = true, size =
    /// `Mils2IU( aIuScale, DEFAULT_SIZE_TEXT )` square; all other attributes
    /// are `TEXT_ATTRIBUTES` defaults.
    pub fn new(iu_scale: &EdaIuScale) -> Self {
        let size = iu_scale.mils_to_iu(DEFAULT_SIZE_TEXT);

        EdaText {
            text: String::new(),
            hyperlink: String::new(),
            attrs: TextAttributes {
                size: Vector2I::new(size, size),
                ..TextAttributes::default()
            },
            color: UNSPECIFIED,
            pos: Vector2I::new(0, 0),
            visible: true,
        }
    }

    /// `EDA_TEXT::SetBold( bool )` (`common/eda_text.cpp:334`) — the
    /// "simulated bold" path for stroke fonts: boldness is achieved by
    /// changing the pen size, remembering the previous width in
    /// `m_StoredStrokeWidth` so unbolding can restore it.
    ///
    /// NOTE(kicad parity): the data model has no `KIFONT::FONT*`; the C++
    /// takes this branch whenever `!font || font->IsStroke()`, i.e. always
    /// for the default (stroke) font. Outline-font boldness (real bold via a
    /// different font face) only flips the flag, which callers can do with
    /// [`set_bold_flag`](Self::set_bold_flag).
    pub fn set_bold(&mut self, bold: bool) {
        if self.attrs.bold != bold {
            // For stroke fonts, boldness is determined by the pen size.
            let size = std::cmp::min(self.attrs.size.x, self.attrs.size.y);

            if bold {
                self.attrs.stored_stroke_width = self.attrs.stroke_width;
                self.attrs.stroke_width = get_pen_size_for_bold(size);
            } else if self.attrs.stored_stroke_width != 0 {
                // Restore the original stroke width if it was previously
                // stored, resetting the width after unbolding.
                self.attrs.stroke_width = self.attrs.stored_stroke_width;
            } else {
                // Bold was applied before this feature was implemented:
                // fall back to the normal pen size and store it.
                self.attrs.stroke_width = get_pen_size_for_normal(size);
                self.attrs.stored_stroke_width = self.attrs.stroke_width;
            }
        }

        self.set_bold_flag(bold);
    }

    /// `EDA_TEXT::SetBoldFlag( bool )` (`common/eda_text.cpp:377`) — set only
    /// the flag, without touching the stroke width (used by the parsers).
    pub fn set_bold_flag(&mut self, bold: bool) {
        self.attrs.bold = bold;
    }

    /// `EDA_TEXT::GetEffectiveTextPenWidth( int aDefaultPenWidth = 0 )`
    /// (`common/eda_text.cpp:443`).
    pub fn get_effective_text_pen_width(&self, default_pen_width: i32) -> i32 {
        let mut pen_width = self.attrs.stroke_width;

        if pen_width <= 1 {
            pen_width = default_pen_width;

            if self.attrs.bold {
                pen_width = get_pen_size_for_bold(self.attrs.size.x);
            } else if pen_width <= 1 {
                pen_width = get_pen_size_for_normal(self.attrs.size.x);
            }
        }

        // Clip pen size for small texts:
        clamp_text_pen_size_v(pen_width, self.attrs.size, false)
    }

    /// `EDA_TEXT::Compare( const EDA_TEXT* )` (`common/eda_text.cpp`):
    /// attributes, then position, then font name, then text.
    pub fn compare(&self, other: &EdaText) -> i32 {
        let val = self.attrs.compare(&other.attrs);
        if val != 0 {
            return val;
        }

        if self.pos.x != other.pos.x {
            return self.pos.x - other.pos.x;
        }

        if self.pos.y != other.pos.y {
            return self.pos.y - other.pos.y;
        }

        // font name is inside attrs in this port; attrs.compare covered it.

        match self.text.cmp(&other.text) {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
        }
    }

    /// `EDA_TEXT::Format( OUTPUTFORMATTER*, int aControlBits )`
    /// (`common/eda_text.cpp:1094`) — the `(effects (font ...) ...)` block.
    ///
    /// NOTE(kicad parity): the C++ member uses the instance `m_IuScale`; the
    /// Rust model does not store the scale, so it is a parameter.
    pub fn format(
        &self,
        f: &mut dyn kicad_sexpr::richio::OutputFormatter,
        iu_scale: &EdaIuScale,
        control_bits: i32,
    ) {
        use crate::kicad_io_utils::ctl_flags::{CTL_OMIT_COLOR, CTL_OMIT_HYPERLINK};
        use crate::kicad_io_utils::format_bool;
        use crate::units_fmt::format_internal_units;
        use kicad_font::text_attributes::{GrTextHAlign, GrTextVAlign};
        use kicad_sexpr::format_double_2_str;

        f.write_str("(effects");

        f.write_str("(font");

        // GetFont() && !GetFont()->GetName().IsEmpty(): a non-default font.
        if !self.attrs.font_name.is_empty() {
            // Quotew() always wraps in quotes.
            f.write_str(&format!("(face {})", f.quotes(&self.attrs.font_name)));
        }

        // Text size: height then width.
        f.write_str(&format!(
            "(size {} {})",
            format_internal_units(iu_scale, self.attrs.size.y),
            format_internal_units(iu_scale, self.attrs.size.x)
        ));

        if self.attrs.line_spacing != 1.0 {
            f.write_str(&format!(
                "(line_spacing {})",
                format_double_2_str(self.attrs.line_spacing)
            ));
        }

        // !GetAutoThickness(): an explicit thickness was set.
        if self.attrs.stroke_width != 0 {
            f.write_str(&format!(
                "(thickness {})",
                format_internal_units(iu_scale, self.attrs.stroke_width)
            ));
        }

        if self.attrs.bold {
            format_bool(f, "bold", true);
        }

        if self.attrs.italic {
            format_bool(f, "italic", true);
        }

        if (control_bits & CTL_OMIT_COLOR) == 0 && self.color != UNSPECIFIED {
            f.write_str(&format!(
                "(color {} {} {} {})",
                kicad_core::kiround(self.color.r * 255.0),
                kicad_core::kiround(self.color.g * 255.0),
                kicad_core::kiround(self.color.b * 255.0),
                format_double_2_str(self.color.a)
            ));
        }

        f.write_str(")"); // (font

        if self.attrs.mirrored
            || self.attrs.halign != GrTextHAlign::Center
            || self.attrs.valign != GrTextVAlign::Center
        {
            f.write_str("(justify");

            if self.attrs.halign != GrTextHAlign::Center {
                f.write_str(if self.attrs.halign == GrTextHAlign::Left {
                    " left"
                } else {
                    " right"
                });
            }

            if self.attrs.valign != GrTextVAlign::Center {
                f.write_str(if self.attrs.valign == GrTextVAlign::Top {
                    " top"
                } else {
                    " bottom"
                });
            }

            if self.attrs.mirrored {
                f.write_str(" mirror");
            }

            f.write_str(")"); // (justify
        }

        if (control_bits & CTL_OMIT_HYPERLINK) == 0 && !self.hyperlink.is_empty() {
            f.write_str(&format!("(href {})", f.quotes(&self.hyperlink)));
        }

        f.write_str(")"); // (effects
    }

    /// `EDA_TEXT::IsDefaultFormatting` (`common/eda_text.cpp:1087`).
    ///
    /// NOTE(kicad parity): the C++ requires `!IsMultilineAllowed()`, so a
    /// default-constructed `EDA_TEXT` (multiline = true) is *not* "default
    /// formatting". `GetAutoThickness()` is `GetTextThickness() == 0`.
    pub fn is_default_formatting(&self) -> bool {
        !self.attrs.mirrored
            && self.attrs.halign == kicad_font::text_attributes::GrTextHAlign::Center
            && self.attrs.valign == kicad_font::text_attributes::GrTextVAlign::Center
            && self.attrs.stroke_width == 0
            && !self.attrs.italic
            && !self.attrs.bold
            && !self.attrs.multiline
            && self.attrs.font_name.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_core::base_units::{PCB_IU_SCALE, SCH_IU_SCALE};
    use kicad_font::text_attributes::{GrTextHAlign, GrTextVAlign};
    use kicad_math::eda_angle::ANGLE_0;

    /// Constructor defaults from `eda_text.cpp:102` + `text_attributes.cpp:24`.
    #[test]
    fn pcb_defaults() {
        let t = EdaText::new(&PCB_IU_SCALE);
        // 50 mils at pcbnew scale (1e6 IU/mm) = 1.27 mm = 1_270_000 IU
        assert_eq!(t.attrs.size, Vector2I::new(1_270_000, 1_270_000));
        assert!(t.visible);
        assert!(t.hyperlink.is_empty());
        assert_eq!(t.attrs.stroke_width, 0);
        assert_eq!(t.attrs.halign, GrTextHAlign::Center);
        assert_eq!(t.attrs.valign, GrTextVAlign::Center);
        assert_eq!(t.attrs.angle, ANGLE_0);
        assert!(t.attrs.multiline);
        assert!(!t.attrs.bold && !t.attrs.italic && !t.attrs.mirrored);
        // NOTE(kicad parity): multiline defaults to true, and
        // IsDefaultFormatting requires !multiline, so a fresh EDA_TEXT is not
        // "default formatting" in the C++ either.
        assert!(!t.is_default_formatting());
    }

    #[test]
    fn sch_defaults() {
        let t = EdaText::new(&SCH_IU_SCALE);
        // 50 mils at eeschema scale (1e4 IU/mm) = 12_700 IU
        assert_eq!(t.attrs.size, Vector2I::new(12_700, 12_700));
    }

    /// `SetBold` (`eda_text.cpp:334`): simulated bold for stroke fonts swaps
    /// the pen size (size/5) and remembers the old width; unbolding restores.
    #[test]
    fn simulated_bold_round_trip() {
        let mut t = EdaText::new(&PCB_IU_SCALE);
        t.attrs.stroke_width = 200_000;

        t.set_bold(true);
        assert!(t.attrs.bold);
        // min(size.x, size.y) = 1_270_000; / 5 = 254_000
        assert_eq!(t.attrs.stroke_width, 254_000);
        assert_eq!(t.attrs.stored_stroke_width, 200_000);

        t.set_bold(false);
        assert!(!t.attrs.bold);
        assert_eq!(t.attrs.stroke_width, 200_000);

        // set_bold_flag leaves the stroke width alone (parser path).
        t.set_bold_flag(true);
        assert!(t.attrs.bold);
        assert_eq!(t.attrs.stroke_width, 200_000);
    }

    /// Legacy bold (no stored width): unbolding falls back to size/8
    /// (`eda_text.cpp:352-363`).
    #[test]
    fn unbold_without_stored_width() {
        let mut t = EdaText::new(&PCB_IU_SCALE);
        t.attrs.bold = true;
        t.attrs.stroke_width = 254_000;
        t.set_bold(false);
        assert_eq!(t.attrs.stroke_width, 1_270_000 / 8);
        assert_eq!(t.attrs.stored_stroke_width, 1_270_000 / 8);
    }

    /// Port of `qa/tests/common/test_eda_text.cpp` `Compare` (the ordering
    /// part; the C++ hash and the text-var reference tests cover unported
    /// machinery — see COVERAGE.md).
    #[test]
    fn compare_cpp_cases() {
        use kicad_core::base_units::UNITY_SCALE;

        let mut a = EdaText::new(&UNITY_SCALE);
        let mut b = EdaText::new(&UNITY_SCALE);
        assert_eq!(a.compare(&b), 0);

        a.text = "A".into();
        assert!(a.compare(&b) > 0);

        b.text = "B".into();
        assert!(a.compare(&b) < 0);

        a.text = "B".into();
        a.pos = Vector2I::new(1, 0);
        assert!(a.compare(&b) > 0);

        a.pos = Vector2I::new(-1, 0);
        assert!(a.compare(&b) < 0);

        a.pos = Vector2I::new(0, 0);
        b.pos = Vector2I::new(0, 1);
        assert!(a.compare(&b) < 0);

        b.pos = Vector2I::new(0, -1);
        assert!(a.compare(&b) > 0);
    }

    /// `GetEffectiveTextPenWidth` (`eda_text.cpp:443`) incl. the
    /// `ClampTextPenSize` cap of size/4.
    #[test]
    fn effective_pen_width() {
        let mut t = EdaText::new(&PCB_IU_SCALE);
        // explicit thickness wins
        t.attrs.stroke_width = 150_000;
        assert_eq!(t.get_effective_text_pen_width(0), 150_000);
        // auto thickness, normal: size/8
        t.attrs.stroke_width = 0;
        assert_eq!(t.get_effective_text_pen_width(0), 1_270_000 / 8);
        // auto thickness, bold: size/5
        t.attrs.bold = true;
        assert_eq!(t.get_effective_text_pen_width(0), 254_000);
        // default pen width used when set, but clamped to size/4
        t.attrs.bold = false;
        assert_eq!(t.get_effective_text_pen_width(400_000), 317_500);
    }
}
