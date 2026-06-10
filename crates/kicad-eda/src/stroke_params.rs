//! `STROKE_PARAMS` / `LINE_STYLE` (`include/stroke_params.h`,
//! `common/stroke_params.cpp`).
//!
//! Data model plus the token/name mappings used by the s-expression file
//! formats and `STROKE_PARAMS::Format`. The GAL stroking helper
//! (`STROKE_PARAMS::Stroke`) and message panel code are not ported, and
//! `STROKE_PARAMS_PARSER::ParseStroke` is deferred to the format crates
//! (it operates on each format's DSNLEXER keyword table; the token mapping it
//! needs is [`LineStyle::from_token`]).

use kicad_core::base_units::EdaIuScale;
use kicad_core::kiround;
use kicad_sexpr::format_double_2_str;
use kicad_settings::color4d::{Color4d, UNSPECIFIED};

/// `LINE_STYLE` (`stroke_params.h:45`). Values mirror the C++ enum
/// (`DEFAULT = -1`, `SOLID = 0`, ...).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i8)]
pub enum LineStyle {
    #[default]
    Default = -1,
    Solid = 0,
    Dash = 1,
    Dot = 2,
    DashDot = 3,
    DashDotDot = 4,
}

impl LineStyle {
    /// All concrete styles (`FIRST_TYPE..=LAST_TYPE`), excluding `Default`.
    pub const CONCRETE: [LineStyle; 5] = [
        LineStyle::Solid,
        LineStyle::Dash,
        LineStyle::Dot,
        LineStyle::DashDot,
        LineStyle::DashDotDot,
    ];

    /// `STROKE_PARAMS::GetLineStyleToken` (`common/stroke_params.cpp:364`) —
    /// the s-expression token for this style.
    pub fn token(self) -> &'static str {
        match self {
            LineStyle::Dash => "dash",
            LineStyle::Dot => "dot",
            LineStyle::DashDot => "dash_dot",
            LineStyle::DashDotDot => "dash_dot_dot",
            LineStyle::Solid => "solid",
            LineStyle::Default => "default",
        }
    }

    /// Inverse of [`token`](Self::token) — the mapping the s-expression
    /// parser (`STROKE_PARAMS_PARSER::ParseStroke`) implements via the
    /// stroke_params.keywords table.
    pub fn from_token(token: &str) -> Option<LineStyle> {
        match token {
            "dash" => Some(LineStyle::Dash),
            "dot" => Some(LineStyle::Dot),
            "dash_dot" => Some(LineStyle::DashDot),
            "dash_dot_dot" => Some(LineStyle::DashDotDot),
            "solid" => Some(LineStyle::Solid),
            "default" => Some(LineStyle::Default),
            _ => None,
        }
    }

    /// UI display name from the `lineTypeNames` map
    /// (`common/stroke_params.cpp:40`); `Default` has no entry there (the
    /// dialogs use `DEFAULT_LINE_STYLE_LABEL`, i.e. "Solid").
    pub fn name(self) -> &'static str {
        match self {
            LineStyle::Solid => "Solid",
            LineStyle::Dash => "Dashed",
            LineStyle::Dot => "Dotted",
            LineStyle::DashDot => "Dash-Dot",
            LineStyle::DashDotDot => "Dash-Dot-Dot",
            // NOTE(kicad parity): not in lineTypeNames; label used by dialogs.
            LineStyle::Default => "Solid",
        }
    }
}

/// `STROKE_PARAMS` — line width / style / color container.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrokeParams {
    pub width: i32,
    pub line_style: LineStyle,
    pub color: Color4d,
}

impl Default for StrokeParams {
    /// `STROKE_PARAMS( int aWidth = 0, LINE_STYLE aLineStyle = DEFAULT,
    /// COLOR4D aColor = UNSPECIFIED )` (`stroke_params.h:95`).
    fn default() -> Self {
        StrokeParams {
            width: 0,
            line_style: LineStyle::Default,
            color: UNSPECIFIED,
        }
    }
}

impl StrokeParams {
    pub fn new(width: i32, line_style: LineStyle, color: Color4d) -> Self {
        StrokeParams { width, line_style, color }
    }

    /// `STROKE_PARAMS::Format( OUTPUTFORMATTER*, const EDA_IU_SCALE& )`
    /// (`common/stroke_params.cpp:407`).
    pub fn format(&self, f: &mut dyn kicad_sexpr::richio::OutputFormatter, iu_scale: &EdaIuScale) {
        let width = crate::units_fmt::format_internal_units(iu_scale, self.width);
        let style = self.line_style.token();

        if self.color == UNSPECIFIED {
            f.write_str(&format!("(stroke (width {width}) (type {style}))"));
        } else {
            f.write_str(&format!(
                "(stroke (width {width}) (type {style}) (color {} {} {} {}))",
                kiround(self.color.r * 255.0),
                kiround(self.color.g * 255.0),
                kiround(self.color.b * 255.0),
                format_double_2_str(self.color.a),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_round_trip() {
        for style in LineStyle::CONCRETE.iter().chain([LineStyle::Default].iter()) {
            assert_eq!(LineStyle::from_token(style.token()), Some(*style));
        }
        assert_eq!(LineStyle::from_token("bogus"), None);
    }

    #[test]
    fn defaults() {
        let s = StrokeParams::default();
        assert_eq!(s.width, 0);
        assert_eq!(s.line_style, LineStyle::Default);
        assert_eq!(s.color, UNSPECIFIED);
    }

    /// Output shape from `stroke_params.cpp:407` (pcbnew IU scale).
    #[test]
    fn format_output() {
        use kicad_core::base_units::PCB_IU_SCALE;
        use kicad_sexpr::richio::StringFormatter;

        let mut f = StringFormatter::new();
        StrokeParams::new(254_000, LineStyle::Dash, UNSPECIFIED).format(&mut f, &PCB_IU_SCALE);
        assert_eq!(f.get_string(), "(stroke (width 0.254) (type dash))");

        let mut f = StringFormatter::new();
        let color = Color4d { r: 1.0, g: 0.5, b: 0.0, a: 0.6 };
        StrokeParams::new(0, LineStyle::Solid, color).format(&mut f, &PCB_IU_SCALE);
        assert_eq!(
            f.get_string(),
            "(stroke (width 0) (type solid) (color 255 128 0 0.6))"
        );
    }
}
