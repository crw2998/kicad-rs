//! Antialiasing parameters — the CPU-testable half of `antialiasing.cpp`'s
//! three presentors (the GL passes live in [`crate::compositor`]).
//!
//! - `None` — pass-through (internal buffer = screen size).
//! - `Supersampling` (`AA_HIGHQUALITY`) — 2× internal buffer, linear downsample,
//!   with the half-pixel `u_antialiasingOffset` jitter `(0.5, -0.5)`.
//! - `Smaa` (`AA_FAST`) — 3-pass post-process at screen size.

use kicad_gal::GalAntialiasingMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AaMode {
    None,
    Smaa,
    Supersampling,
}

impl AaMode {
    /// Map `GAL_DISPLAY_OPTIONS::antialiasing_mode` as the compositor does
    /// (`opengl_compositor.cpp:105`): `AA_FAST → SMAA`, `AA_HIGHQUALITY →
    /// SUPERSAMPLING`, else NONE.
    pub fn from_option(m: GalAntialiasingMode) -> AaMode {
        match m {
            GalAntialiasingMode::Fast => AaMode::Smaa,
            GalAntialiasingMode::HighQuality => AaMode::Supersampling,
            GalAntialiasingMode::None => AaMode::None,
        }
    }

    /// `GetAntialiasSupersamplingFactor()` — `u_pixelSizeMultiplier`.
    pub fn supersampling_factor(self) -> f64 {
        match self {
            AaMode::Supersampling => 2.0,
            _ => 1.0,
        }
    }

    /// `GetAntialiasRenderingOffset()` — in pixels (later scaled by
    /// `screenPixelSize` before it hits `u_antialiasingOffset`).
    pub fn rendering_offset(self) -> (f64, f64) {
        match self {
            AaMode::Supersampling => (0.5, -0.5),
            _ => (0.0, 0.0),
        }
    }

    /// `GetInternalBufferSize()` — the offscreen render-target size for a given
    /// screen size (2× for supersampling, 1× otherwise).
    pub fn internal_buffer_size(self, screen_w: i32, screen_h: i32) -> (i32, i32) {
        match self {
            AaMode::Supersampling => (screen_w * 2, screen_h * 2),
            _ => (screen_w, screen_h),
        }
    }

    /// Number of extra AA-internal compositor buffers created before the GAL's
    /// main/temp/overlay (SSAA: 1 accumulation buffer; SMAA: base+edges+blend).
    pub fn extra_buffers(self) -> usize {
        match self {
            AaMode::None => 0,
            AaMode::Supersampling => 1,
            AaMode::Smaa => 3,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_mapping() {
        assert_eq!(AaMode::from_option(GalAntialiasingMode::None), AaMode::None);
        assert_eq!(AaMode::from_option(GalAntialiasingMode::Fast), AaMode::Smaa);
        assert_eq!(AaMode::from_option(GalAntialiasingMode::HighQuality), AaMode::Supersampling);
    }

    #[test]
    fn supersampling_params() {
        let s = AaMode::Supersampling;
        assert_eq!(s.supersampling_factor(), 2.0);
        assert_eq!(s.rendering_offset(), (0.5, -0.5));
        assert_eq!(s.internal_buffer_size(800, 600), (1600, 1200));
        assert_eq!(s.extra_buffers(), 1);
    }

    #[test]
    fn none_and_smaa_params() {
        assert_eq!(AaMode::None.supersampling_factor(), 1.0);
        assert_eq!(AaMode::None.rendering_offset(), (0.0, 0.0));
        assert_eq!(AaMode::None.internal_buffer_size(800, 600), (800, 600));
        assert_eq!(AaMode::None.extra_buffers(), 0);
        assert_eq!(AaMode::Smaa.internal_buffer_size(800, 600), (800, 600));
        assert_eq!(AaMode::Smaa.extra_buffers(), 3);
        assert_eq!(AaMode::Smaa.supersampling_factor(), 1.0);
    }
}
