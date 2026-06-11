//! Minimal `COLOR_SETTINGS` (`common/settings/color_settings.cpp` +
//! `common/settings/builtin_color_themes.h`): the built-in "KiCad Default"
//! theme colors for the board layers and the few GAL layers the plot code
//! consults.
//!
//! Only the board-related entries are ported; missing entries return
//! [`COLOR4D_UNSPECIFIED`] like the C++ `COLOR_SETTINGS::GetColor` does for
//! unknown layers.

use std::collections::BTreeMap;

use kicad_pcb::layer_ids::PcbLayerId;
use kicad_plot::types::Color4D;

/// `COLOR4D::UNSPECIFIED` (`gal/color4d.h`): rgba all zero.
pub const COLOR4D_UNSPECIFIED: Color4D = Color4D { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };

/// `COLOR4D( WHITE )` from the EDA_COLOR_T palette.
pub const COLOR4D_WHITE: Color4D = Color4D { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
/// `COLOR4D( BLACK )`.
pub const COLOR4D_BLACK: Color4D = Color4D { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
/// `COLOR4D( LIGHTGRAY )` (`gal/color4d.cpp` legacy palette: 0.824).
pub const COLOR4D_LIGHTGRAY: Color4D = Color4D { r: 0.824, g: 0.824, b: 0.824, a: 1.0 };

/// Non-PCB_LAYER_ID color keys used by the plot code.  The C++ uses GAL /
/// SCH layer ids; the exact integer values are private to this port (only
/// used as map keys), kept negative so they cannot collide with
/// `PcbLayerId` values.
pub mod gal {
    /// `LAYER_DNP_MARKER` (schematic layer id, used by `PlotStandardLayer`).
    pub const LAYER_DNP_MARKER: i32 = -100;
    /// `LAYER_VIA_MICROVIA`.
    pub const LAYER_VIA_MICROVIA: i32 = -101;
    /// `LAYER_VIA_BLIND` (master) / `LAYER_VIA_BLIND_BURIED` (9.0).
    pub const LAYER_VIA_BLIND: i32 = -102;
    /// `LAYER_VIA_BURIED`.
    pub const LAYER_VIA_BURIED: i32 = -103;
    /// `LAYER_VIA_THROUGH`.
    pub const LAYER_VIA_THROUGH: i32 = -104;
    /// `LAYER_VIAS` base + VIATYPE offset (see `PlotStandardLayer`).
    pub fn layer_vias_plus(via_type: i32) -> i32 {
        match via_type {
            1 => LAYER_VIA_MICROVIA,
            2 => LAYER_VIA_BLIND,
            3 => LAYER_VIA_BURIED,
            4 => LAYER_VIA_THROUGH,
            _ => -105,
        }
    }
    /// `LAYER_PCB_BACKGROUND`.
    pub const LAYER_PCB_BACKGROUND: i32 = -106;
    /// `LAYER_DRAWINGSHEET`.
    pub const LAYER_DRAWINGSHEET: i32 = -107;
}

/// Minimal `COLOR_SETTINGS`: map of layer id → color.
#[derive(Debug, Clone)]
pub struct ColorSettings {
    colors: BTreeMap<i32, Color4D>,
}

const fn css(r: u8, g: u8, b: u8, a: f64) -> Color4D {
    Color4D { r: r as f64 / 255.0, g: g as f64 / 255.0, b: b as f64 / 255.0, a }
}

impl ColorSettings {
    /// `GetColor`: unknown ids return `COLOR4D::UNSPECIFIED`.
    pub fn color(&self, layer: i32) -> Color4D {
        self.colors.get(&layer).copied().unwrap_or(COLOR4D_UNSPECIFIED)
    }

    pub fn color_for_layer(&self, layer: PcbLayerId) -> Color4D {
        self.color(layer as i32)
    }

    pub fn set_color(&mut self, layer: i32, color: Color4D) {
        self.colors.insert(layer, color);
    }

    /// The built-in "KiCad Default" theme
    /// (`builtin_color_themes.h`, board section).
    pub fn default_theme() -> Self {
        use PcbLayerId::*;
        let mut colors: BTreeMap<i32, Color4D> = BTreeMap::new();

        let mut put = |layer: PcbLayerId, c: Color4D| {
            colors.insert(layer as i32, c);
        };

        put(FCu, css(200, 52, 52, 1.0));
        put(In1Cu, css(127, 200, 127, 1.0));
        put(In2Cu, css(206, 125, 44, 1.0));
        put(In3Cu, css(79, 203, 203, 1.0));
        put(In4Cu, css(219, 98, 139, 1.0));
        put(In5Cu, css(167, 165, 198, 1.0));
        put(In6Cu, css(40, 204, 217, 1.0));
        put(In7Cu, css(232, 178, 167, 1.0));
        put(In8Cu, css(242, 237, 161, 1.0));
        put(In9Cu, css(141, 203, 129, 1.0));
        put(In10Cu, css(237, 124, 51, 1.0));
        put(In11Cu, css(91, 195, 235, 1.0));
        put(In12Cu, css(247, 111, 142, 1.0));
        put(In13Cu, css(167, 165, 198, 1.0));
        put(In14Cu, css(40, 204, 217, 1.0));
        put(In15Cu, css(232, 178, 167, 1.0));
        put(In16Cu, css(242, 237, 161, 1.0));
        put(In17Cu, css(237, 124, 51, 1.0));
        put(In18Cu, css(91, 195, 235, 1.0));
        put(In19Cu, css(247, 111, 142, 1.0));
        put(In20Cu, css(167, 165, 198, 1.0));
        put(In21Cu, css(40, 204, 217, 1.0));
        put(In22Cu, css(232, 178, 167, 1.0));
        put(In23Cu, css(242, 237, 161, 1.0));
        put(In24Cu, css(237, 124, 51, 1.0));
        put(In25Cu, css(91, 195, 235, 1.0));
        put(In26Cu, css(247, 111, 142, 1.0));
        put(In27Cu, css(167, 165, 198, 1.0));
        put(In28Cu, css(40, 204, 217, 1.0));
        put(In29Cu, css(232, 178, 167, 1.0));
        put(In30Cu, css(242, 237, 161, 1.0));
        put(BCu, css(77, 127, 196, 1.0));

        put(BAdhes, css(0, 0, 132, 1.0));
        put(FAdhes, css(132, 0, 132, 1.0));
        put(BPaste, css(0, 194, 194, 0.9));
        put(FPaste, css(180, 160, 154, 0.9));
        put(BSilkS, css(232, 178, 167, 1.0));
        put(FSilkS, css(242, 237, 161, 1.0));
        put(BMask, css(2, 255, 238, 0.4));
        put(FMask, css(216, 100, 255, 0.4));
        put(DwgsUser, css(194, 194, 194, 1.0));
        put(CmtsUser, css(89, 148, 220, 1.0));
        put(Eco1User, css(180, 219, 210, 1.0));
        put(Eco2User, css(216, 200, 82, 1.0));
        put(EdgeCuts, css(208, 210, 205, 1.0));
        put(Margin, css(255, 38, 226, 1.0));
        put(BCrtYd, css(38, 233, 255, 1.0));
        put(FCrtYd, css(255, 38, 226, 1.0));
        put(BFab, css(88, 93, 132, 1.0));
        put(FFab, css(175, 175, 175, 1.0));

        // User_1 .. User_45 repeat a 4-color cycle in the builtin theme.
        let user_cycle = [
            css(194, 194, 194, 1.0),
            css(89, 148, 220, 1.0),
            css(180, 219, 210, 1.0),
            css(216, 200, 82, 1.0),
        ];

        for n in 1..=45 {
            if let Some(layer) = PcbLayerId::user(n) {
                // NOTE(kicad parity): the builtin theme lists User_9 as
                // css(232,178,167) breaking the cycle once; reproduce it.
                let c = if n == 9 {
                    css(232, 178, 167, 1.0)
                } else {
                    user_cycle[((n - 1) % 4) as usize]
                };
                colors.insert(layer as i32, c);
            }
        }

        colors.insert(gal::LAYER_DNP_MARKER, css(220, 9, 13, 0.85));
        colors.insert(gal::LAYER_PCB_BACKGROUND, css(0, 16, 35, 1.0));
        colors.insert(gal::LAYER_DRAWINGSHEET, css(200, 114, 171, 1.0));

        ColorSettings { colors }
    }
}

impl Default for ColorSettings {
    fn default() -> Self {
        ColorSettings::default_theme()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_theme_basics() {
        let cs = ColorSettings::default_theme();
        // builtin_color_themes.h: F.Cu = rgb(200, 52, 52)
        let fcu = cs.color_for_layer(PcbLayerId::FCu);
        assert!((fcu.r - 200.0 / 255.0).abs() < 1e-12);
        assert_eq!(cs.color(99999), COLOR4D_UNSPECIFIED);
    }
}
