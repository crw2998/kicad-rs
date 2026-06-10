//! Ported from `include/font/font_metrics.h` (class `KIFONT::METRICS`).

/// `KIFONT::METRICS` — font layout metric ratios.
///
/// These constants are DRC-relevant; they must match the C++ exactly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FontMetrics {
    /// `m_InterlinePitch`
    pub interline_pitch: f64,
    /// `m_OverbarHeight`
    pub overbar_height: f64,
    /// `m_UnderlineOffset`
    pub underline_offset: f64,
}

impl Default for FontMetrics {
    fn default() -> Self {
        // include/font/font_metrics.h:62-64
        FontMetrics {
            interline_pitch: 1.68,
            overbar_height: 1.23,
            underline_offset: -0.16,
        }
    }
}

pub const DEFAULT_FONT_METRICS: FontMetrics = FontMetrics {
    interline_pitch: 1.68,
    overbar_height: 1.23,
    underline_offset: -0.16,
};

impl FontMetrics {
    /// `METRICS::Default()`
    pub fn default_metrics() -> &'static FontMetrics {
        &DEFAULT_FONT_METRICS
    }

    /// `METRICS::GetOverbarVerticalPosition` — distance between text baseline
    /// and the overbar.
    pub fn get_overbar_vertical_position(&self, glyph_height: f64) -> f64 {
        glyph_height * self.overbar_height
    }

    /// `METRICS::GetUnderlineVerticalPosition` — distance between text
    /// baseline and the underline.
    pub fn get_underline_vertical_position(&self, glyph_height: f64) -> f64 {
        glyph_height * self.underline_offset
    }

    /// `METRICS::GetInterline`
    pub fn get_interline(&self, font_height: f64) -> f64 {
        font_height * self.interline_pitch
    }
}
