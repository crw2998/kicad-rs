//! Port of `common/settings/builtin_color_themes.h` (`s_defaultTheme`,
//! `s_classicTheme`, `s_copperColors`, `s_userColors`) plus the named-color table
//! from `common/gal/color4d.cpp` (`colorRefs()`) that the classic theme is written
//! in terms of.
//!
//! Every value here is oracle-checked against the C++ sources by
//! `tests/color_settings_oracle.rs`, which scrapes the header at test time.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use crate::color4d::{self, Color4d};
use crate::layer_ids::*;

/// `CSS_COLOR( r, g, b, a )` = `COLOR4D().FromCSSRGBA( r, g, b, a )`:
/// integer channels clamped to 0..255, alpha clamped to 0..1.
pub const fn css(r: i32, g: i32, b: i32, a: f64) -> Color4d {
    const fn chan(v: i32) -> f64 {
        let v = if v < 0 {
            0
        } else if v > 255 {
            255
        } else {
            v
        };
        v as f64 / 255.0
    }

    let a = if a < 0.0 {
        0.0
    } else if a > 1.0 {
        1.0
    } else {
        a
    };

    Color4d::new(chan(r), chan(g), chan(b), a)
}

/// `COLOR4D::WithAlpha`.
pub const fn with_alpha(c: Color4d, a: f64) -> Color4d {
    Color4d::new(c.r, c.g, c.b, a)
}

// EDA_COLOR_T named colors from colorRefs() in common/gal/color4d.cpp.
// NOTE(kicad parity): the C++ StructColors initializers are in *BGR* order
// ({ m_Blue, m_Green, m_Red, ... }); the values below are the resulting RGB.
pub const BLACK: Color4d = css(0, 0, 0, 1.0);
pub const DARKDARKGRAY: Color4d = css(72, 72, 72, 1.0);
pub const DARKGRAY: Color4d = css(132, 132, 132, 1.0);
pub const LIGHTGRAY: Color4d = css(194, 194, 194, 1.0);
pub const WHITE: Color4d = css(255, 255, 255, 1.0);
pub const LIGHTYELLOW: Color4d = css(255, 255, 194, 1.0);
pub const LIGHTERORANGE: Color4d = css(255, 229, 191, 1.0);
pub const DARKBLUE: Color4d = css(0, 0, 72, 1.0);
pub const DARKGREEN: Color4d = css(0, 72, 0, 1.0);
pub const DARKCYAN: Color4d = css(0, 72, 72, 1.0);
pub const DARKRED: Color4d = css(72, 0, 0, 1.0);
pub const DARKMAGENTA: Color4d = css(72, 0, 72, 1.0);
pub const DARKBROWN: Color4d = css(72, 72, 0, 1.0);
pub const DARKORANGE: Color4d = css(128, 77, 0, 1.0);
pub const BLUE: Color4d = css(0, 0, 132, 1.0);
pub const GREEN: Color4d = css(0, 132, 0, 1.0);
pub const CYAN: Color4d = css(0, 132, 132, 1.0);
pub const RED: Color4d = css(132, 0, 0, 1.0);
pub const MAGENTA: Color4d = css(132, 0, 132, 1.0);
pub const BROWN: Color4d = css(132, 132, 0, 1.0);
pub const ORANGE: Color4d = css(204, 102, 0, 1.0);
pub const LIGHTBLUE: Color4d = css(0, 0, 194, 1.0);
pub const LIGHTGREEN: Color4d = css(0, 194, 0, 1.0);
pub const LIGHTCYAN: Color4d = css(0, 194, 194, 1.0);
pub const LIGHTRED: Color4d = css(194, 0, 0, 1.0);
pub const LIGHTMAGENTA: Color4d = css(194, 0, 194, 1.0);
pub const YELLOW: Color4d = css(194, 194, 0, 1.0);
pub const LIGHTORANGE: Color4d = css(221, 133, 0, 1.0);
pub const PUREBLUE: Color4d = css(0, 0, 255, 1.0);
pub const PUREGREEN: Color4d = css(0, 255, 0, 1.0);
pub const PURECYAN: Color4d = css(0, 255, 255, 1.0);
pub const PURERED: Color4d = css(255, 0, 0, 1.0);
pub const PUREMAGENTA: Color4d = css(255, 0, 255, 1.0);
pub const PUREYELLOW: Color4d = css(255, 255, 0, 1.0);
pub const PUREORANGE: Color4d = css(255, 153, 0, 1.0);

/// Resolve an `EDA_COLOR_T` enumerator name as spelled in the C++ sources
/// (`COLOR4D( BLACK )` etc).  `UNSPECIFIED_COLOR` maps to `COLOR4D::UNSPECIFIED`.
pub fn named_color(name: &str) -> Option<Color4d> {
    Some(match name {
        "BLACK" => BLACK,
        "DARKDARKGRAY" => DARKDARKGRAY,
        "DARKGRAY" => DARKGRAY,
        "LIGHTGRAY" => LIGHTGRAY,
        "WHITE" => WHITE,
        "LIGHTYELLOW" => LIGHTYELLOW,
        "LIGHTERORANGE" => LIGHTERORANGE,
        "DARKBLUE" => DARKBLUE,
        "DARKGREEN" => DARKGREEN,
        "DARKCYAN" => DARKCYAN,
        "DARKRED" => DARKRED,
        "DARKMAGENTA" => DARKMAGENTA,
        "DARKBROWN" => DARKBROWN,
        "DARKORANGE" => DARKORANGE,
        "BLUE" => BLUE,
        "GREEN" => GREEN,
        "CYAN" => CYAN,
        "RED" => RED,
        "MAGENTA" => MAGENTA,
        "BROWN" => BROWN,
        "ORANGE" => ORANGE,
        "LIGHTBLUE" => LIGHTBLUE,
        "LIGHTGREEN" => LIGHTGREEN,
        "LIGHTCYAN" => LIGHTCYAN,
        "LIGHTRED" => LIGHTRED,
        "LIGHTMAGENTA" => LIGHTMAGENTA,
        "YELLOW" => YELLOW,
        "LIGHTORANGE" => LIGHTORANGE,
        "PUREBLUE" => PUREBLUE,
        "PUREGREEN" => PUREGREEN,
        "PURECYAN" => PURECYAN,
        "PURERED" => PURERED,
        "PUREMAGENTA" => PUREMAGENTA,
        "PUREYELLOW" => PUREYELLOW,
        "PUREORANGE" => PUREORANGE,
        "UNSPECIFIED_COLOR" => color4d::UNSPECIFIED,
        _ => return None,
    })
}

/// `s_copperColors`: looping colors for higher-order copper layers.
pub const S_COPPER_COLORS: [Color4d; 7] = [
    css(237, 124, 51, 1.0),
    css(91, 195, 235, 1.0),
    css(247, 111, 142, 1.0),
    css(167, 165, 198, 1.0),
    css(40, 204, 217, 1.0),
    css(232, 178, 167, 1.0),
    css(242, 237, 161, 1.0),
];

/// `s_userColors`: looping colors for user layers.
pub const S_USER_COLORS: [Color4d; 4] = [
    css(89, 148, 220, 1.0),
    css(180, 219, 210, 1.0),
    css(216, 200, 82, 1.0),
    css(194, 194, 194, 1.0),
];

/// The 14-color cycle behind the `GERBVIEW_LAYER_ID_START + 0..63` entries of
/// `s_defaultTheme` (the header lists all 64 explicitly; they repeat with
/// period 14, which the oracle scrape test verifies entry by entry).
const GERBVIEW_DEFAULT_CYCLE: [Color4d; 14] = [
    css(200, 52, 52, 1.0),
    css(127, 200, 127, 1.0),
    css(206, 125, 44, 1.0),
    css(79, 203, 203, 1.0),
    css(219, 98, 139, 1.0),
    css(167, 165, 198, 1.0),
    css(40, 204, 217, 1.0),
    css(232, 178, 167, 1.0),
    css(242, 237, 161, 1.0),
    css(141, 203, 129, 1.0),
    css(237, 124, 51, 1.0),
    css(91, 195, 235, 1.0),
    css(247, 111, 142, 1.0),
    css(77, 127, 196, 1.0),
];

/// The 16-color cycle behind the classic gerbview draw layers and the classic
/// copper stack (verified entry by entry by the oracle scrape test).
const CLASSIC_LAYER_CYCLE: [Color4d; 16] = [
    RED,
    YELLOW,
    LIGHTMAGENTA,
    LIGHTRED,
    CYAN,
    GREEN,
    BLUE,
    DARKGRAY,
    MAGENTA,
    LIGHTGRAY,
    MAGENTA,
    RED,
    BROWN,
    LIGHTGRAY,
    BLUE,
    GREEN,
];

/// The 32 copper layers in stacking order (`F_Cu`, `In1_Cu`..`In30_Cu`, `B_Cu`).
fn copper_stack() -> impl Iterator<Item = i32> {
    std::iter::once(F_CU)
        .chain((1..=30).map(in_cu))
        .chain(std::iter::once(B_CU))
}

/// `s_defaultTheme`.
pub fn default_theme() -> &'static BTreeMap<i32, Color4d> {
    static THEME: OnceLock<BTreeMap<i32, Color4d>> = OnceLock::new();

    THEME.get_or_init(|| {
        let mut m = BTreeMap::new();

        let entries: &[(i32, Color4d)] = &[
            (LAYER_SCHEMATIC_ANCHOR, css(0, 0, 255, 1.0)),
            (LAYER_SCHEMATIC_AUX_ITEMS, css(0, 0, 0, 1.0)),
            (LAYER_SCHEMATIC_BACKGROUND, css(245, 244, 239, 1.0)),
            (LAYER_HOVERED, css(0, 0, 255, 1.0)),
            (LAYER_BRIGHTENED, css(255, 0, 255, 1.0)),
            (LAYER_BUS, css(0, 0, 132, 1.0)),
            (LAYER_BUS_JUNCTION, css(0, 0, 132, 1.0)),
            (LAYER_DEVICE_BACKGROUND, css(255, 255, 194, 1.0)),
            (LAYER_DEVICE, css(132, 0, 0, 1.0)),
            (LAYER_SCHEMATIC_CURSOR, css(15, 15, 15, 1.0)),
            (LAYER_DNP_MARKER, css(220, 9, 13, 0.85)),
            (LAYER_EXCLUDED_FROM_SIM, css(194, 194, 194, 0.95)),
            (LAYER_ERC_ERR, css(230, 9, 13, 0.8)),
            (LAYER_ERC_WARN, css(209, 146, 0, 0.8)),
            (LAYER_ERC_EXCLUSION, css(194, 194, 194, 0.8)),
            (LAYER_FIELDS, css(132, 0, 132, 1.0)),
            (LAYER_SCHEMATIC_GRID, css(181, 181, 181, 1.0)),
            (LAYER_SCHEMATIC_GRID_AXES, css(0, 0, 132, 1.0)),
            (LAYER_HIDDEN, css(194, 194, 194, 1.0)),
            (LAYER_JUNCTION, css(0, 150, 0, 1.0)),
            (LAYER_GLOBLABEL, css(132, 0, 0, 1.0)),
            (LAYER_HIERLABEL, css(114, 86, 0, 1.0)),
            (LAYER_LOCLABEL, css(15, 15, 15, 1.0)),
            (LAYER_NETCLASS_REFS, css(72, 72, 72, 1.0)),
            (LAYER_DRAG_NET_COLLISION, css(230, 9, 13, 0.8)),
            (LAYER_RULE_AREAS, css(255, 0, 0, 1.0)),
            (LAYER_NOCONNECT, css(0, 0, 132, 1.0)),
            (LAYER_NOTES, css(0, 0, 194, 1.0)),
            (LAYER_PRIVATE_NOTES, css(72, 72, 255, 1.0)),
            (LAYER_NOTES_BACKGROUND, css(0, 0, 0, 0.0)),
            (LAYER_PIN, css(132, 0, 0, 1.0)),
            (LAYER_PINNAM, css(0, 100, 100, 1.0)),
            (LAYER_PINNUM, css(169, 0, 0, 1.0)),
            (LAYER_REFERENCEPART, css(0, 100, 100, 1.0)),
            // NOTE(kicad parity): non-__WXMAC__ branch.
            (LAYER_SELECTION_SHADOWS, Color4d::new(0.4, 0.7, 1.0, 0.8)),
            (LAYER_SHEET, css(132, 0, 0, 1.0)),
            (LAYER_SHEET_BACKGROUND, css(255, 255, 255, 0.0)),
            (LAYER_SHEETFILENAME, css(114, 86, 0, 1.0)),
            (LAYER_SHEETFIELDS, css(132, 0, 132, 1.0)),
            (LAYER_SHEETLABEL, css(0, 100, 100, 1.0)),
            (LAYER_SHEETNAME, css(0, 100, 100, 1.0)),
            (LAYER_VALUEPART, css(0, 100, 100, 1.0)),
            (LAYER_WIRE, css(0, 150, 0, 1.0)),
            (LAYER_SCHEMATIC_DRAWINGSHEET, css(132, 0, 0, 1.0)),
            (LAYER_SCHEMATIC_PAGE_LIMITS, css(181, 181, 181, 1.0)),
            (LAYER_OP_VOLTAGES, css(132, 0, 50, 1.0)),
            (LAYER_OP_CURRENTS, css(224, 0, 12, 1.0)),
            (LAYER_GERBVIEW_AXES, css(0, 0, 132, 1.0)),
            (LAYER_GERBVIEW_BACKGROUND, css(0, 0, 0, 1.0)),
            (LAYER_DCODES, css(255, 255, 255, 1.0)),
            (LAYER_GERBVIEW_GRID, css(132, 132, 132, 1.0)),
            (LAYER_NEGATIVE_OBJECTS, css(132, 132, 132, 1.0)),
            (LAYER_GERBVIEW_DRAWINGSHEET, css(0, 0, 132, 1.0)),
            (LAYER_GERBVIEW_PAGE_LIMITS, css(132, 132, 132, 1.0)),
            (LAYER_ANCHOR, css(255, 38, 226, 1.0)),
            (LAYER_LOCKED_ITEM_SHADOW, css(255, 38, 226, 0.5)),
            (LAYER_CONFLICTS_SHADOW, css(255, 0, 5, 0.5)),
            (LAYER_AUX_ITEMS, css(255, 255, 255, 1.0)),
            (LAYER_PCB_BACKGROUND, css(0, 16, 35, 1.0)),
            (LAYER_CURSOR, css(255, 255, 255, 1.0)),
            (LAYER_DRC_ERROR, css(215, 91, 107, 0.8)),
            (LAYER_DRC_WARNING, css(255, 208, 66, 0.8)),
            (LAYER_DRC_EXCLUSION, css(255, 255, 255, 0.8)),
            (LAYER_DRC_HIGHLIGHTED, css(255, 0, 255, 1.0)),
            (LAYER_GRID, css(132, 132, 132, 1.0)),
            (LAYER_GRID_AXES, css(194, 194, 194, 1.0)),
            (LAYER_PAD_PLATEDHOLES, css(194, 194, 0, 1.0)),
            (LAYER_NON_PLATEDHOLES, css(26, 196, 210, 1.0)),
            (LAYER_RATSNEST, css(0, 248, 255, 0.35)),
            (LAYER_SELECT_OVERLAY, css(4, 255, 67, 1.0)),
            (LAYER_VIA_HOLES, css(227, 183, 46, 1.0)),
            (LAYER_VIA_HOLEWALLS, css(236, 236, 236, 1.0)),
            (LAYER_DRAWINGSHEET, css(200, 114, 171, 1.0)),
            (LAYER_PAGE_LIMITS, css(132, 132, 132, 1.0)),
            (LAYER_BOARD_OUTLINE_AREA, css(100, 100, 100, 0.35)),
            (NETNAMES_LAYER_ID_START, css(255, 255, 255, 0.7)),
            (LAYER_PAD_NETNAMES, css(255, 255, 255, 0.9)),
            (LAYER_VIA_NETNAMES, css(50, 50, 50, 0.9)),
            (LAYER_POINTS, css(255, 38, 226, 1.0)),
            (F_CU, css(200, 52, 52, 1.0)),
            (in_cu(1), css(127, 200, 127, 1.0)),
            (in_cu(2), css(206, 125, 44, 1.0)),
            (in_cu(3), css(79, 203, 203, 1.0)),
            (in_cu(4), css(219, 98, 139, 1.0)),
            (in_cu(5), css(167, 165, 198, 1.0)),
            (in_cu(6), css(40, 204, 217, 1.0)),
            (in_cu(7), css(232, 178, 167, 1.0)),
            (in_cu(8), css(242, 237, 161, 1.0)),
            (in_cu(9), css(141, 203, 129, 1.0)),
            (in_cu(10), css(237, 124, 51, 1.0)),
            (in_cu(11), css(91, 195, 235, 1.0)),
            (in_cu(12), css(247, 111, 142, 1.0)),
            (in_cu(13), css(167, 165, 198, 1.0)),
            (in_cu(14), css(40, 204, 217, 1.0)),
            (in_cu(15), css(232, 178, 167, 1.0)),
            (in_cu(16), css(242, 237, 161, 1.0)),
            (in_cu(17), css(237, 124, 51, 1.0)),
            (in_cu(18), css(91, 195, 235, 1.0)),
            (in_cu(19), css(247, 111, 142, 1.0)),
            (in_cu(20), css(167, 165, 198, 1.0)),
            (in_cu(21), css(40, 204, 217, 1.0)),
            (in_cu(22), css(232, 178, 167, 1.0)),
            (in_cu(23), css(242, 237, 161, 1.0)),
            (in_cu(24), css(237, 124, 51, 1.0)),
            (in_cu(25), css(91, 195, 235, 1.0)),
            (in_cu(26), css(247, 111, 142, 1.0)),
            (in_cu(27), css(167, 165, 198, 1.0)),
            (in_cu(28), css(40, 204, 217, 1.0)),
            (in_cu(29), css(232, 178, 167, 1.0)),
            (in_cu(30), css(242, 237, 161, 1.0)),
            (B_CU, css(77, 127, 196, 1.0)),
            (B_ADHES, css(0, 0, 132, 1.0)),
            (F_ADHES, css(132, 0, 132, 1.0)),
            (B_PASTE, css(0, 194, 194, 0.9)),
            (F_PASTE, css(180, 160, 154, 0.9)),
            (B_SILKS, css(232, 178, 167, 1.0)),
            (F_SILKS, css(242, 237, 161, 1.0)),
            (B_MASK, css(2, 255, 238, 0.4)),
            (F_MASK, css(216, 100, 255, 0.4)),
            (DWGS_USER, css(194, 194, 194, 1.0)),
            (CMTS_USER, css(89, 148, 220, 1.0)),
            (ECO1_USER, css(180, 219, 210, 1.0)),
            (ECO2_USER, css(216, 200, 82, 1.0)),
            (EDGE_CUTS, css(208, 210, 205, 1.0)),
            (MARGIN, css(255, 38, 226, 1.0)),
            (B_CRTYD, css(38, 233, 255, 1.0)),
            (F_CRTYD, css(255, 38, 226, 1.0)),
            (B_FAB, css(88, 93, 132, 1.0)),
            (F_FAB, css(175, 175, 175, 1.0)),
            (user_layer(1), css(194, 194, 194, 1.0)),
            (user_layer(2), css(89, 148, 220, 1.0)),
            (user_layer(3), css(180, 219, 210, 1.0)),
            (user_layer(4), css(216, 200, 82, 1.0)),
            (user_layer(5), css(194, 194, 194, 1.0)),
            (user_layer(6), css(89, 148, 220, 1.0)),
            (user_layer(7), css(180, 219, 210, 1.0)),
            (user_layer(8), css(216, 200, 82, 1.0)),
            // NOTE(kicad parity): User_9 breaks the 4-color cycle in the header.
            (user_layer(9), css(232, 178, 167, 1.0)),
            (user_layer(10), css(89, 148, 220, 1.0)),
            (user_layer(11), css(180, 219, 210, 1.0)),
            (user_layer(12), css(216, 200, 82, 1.0)),
            (user_layer(13), css(194, 194, 194, 1.0)),
            (user_layer(14), css(89, 148, 220, 1.0)),
            (user_layer(15), css(180, 219, 210, 1.0)),
            (user_layer(16), css(216, 200, 82, 1.0)),
            (user_layer(17), css(194, 194, 194, 1.0)),
            (user_layer(18), css(89, 148, 220, 1.0)),
            (user_layer(19), css(180, 219, 210, 1.0)),
            (user_layer(20), css(216, 200, 82, 1.0)),
            (user_layer(21), css(194, 194, 194, 1.0)),
            (user_layer(22), css(89, 148, 220, 1.0)),
            (user_layer(23), css(180, 219, 210, 1.0)),
            (user_layer(24), css(216, 200, 82, 1.0)),
            (user_layer(25), css(194, 194, 194, 1.0)),
            (user_layer(26), css(89, 148, 220, 1.0)),
            (user_layer(27), css(180, 219, 210, 1.0)),
            (user_layer(28), css(216, 200, 82, 1.0)),
            (user_layer(29), css(194, 194, 194, 1.0)),
            (user_layer(30), css(89, 148, 220, 1.0)),
            (user_layer(31), css(180, 219, 210, 1.0)),
            (user_layer(32), css(216, 200, 82, 1.0)),
            (user_layer(33), css(194, 194, 194, 1.0)),
            (user_layer(34), css(89, 148, 220, 1.0)),
            (user_layer(35), css(180, 219, 210, 1.0)),
            (user_layer(36), css(216, 200, 82, 1.0)),
            (user_layer(37), css(194, 194, 194, 1.0)),
            (user_layer(38), css(89, 148, 220, 1.0)),
            (user_layer(39), css(180, 219, 210, 1.0)),
            (user_layer(40), css(216, 200, 82, 1.0)),
            (user_layer(41), css(194, 194, 194, 1.0)),
            (user_layer(42), css(89, 148, 220, 1.0)),
            (user_layer(43), css(180, 219, 210, 1.0)),
            (user_layer(44), css(216, 200, 82, 1.0)),
            (user_layer(45), css(194, 194, 194, 1.0)),
            (LAYER_3D_BACKGROUND_BOTTOM, Color4d::new(0.4, 0.4, 0.5, 1.0)),
            (LAYER_3D_BACKGROUND_TOP, Color4d::new(0.8, 0.8, 0.9, 1.0)),
            (LAYER_3D_BOARD, Color4d::new(0.2, 0.17, 0.09, 0.9)),
            (LAYER_3D_COPPER_TOP, Color4d::new(0.7, 0.61, 0.0, 1.0)),
            (LAYER_3D_SILKSCREEN_BOTTOM, Color4d::new(0.9, 0.9, 0.9, 1.0)),
            (LAYER_3D_SILKSCREEN_TOP, Color4d::new(0.9, 0.9, 0.9, 1.0)),
            (
                LAYER_3D_SOLDERMASK_BOTTOM,
                Color4d::new(0.08, 0.2, 0.14, 0.83),
            ),
            (LAYER_3D_SOLDERMASK_TOP, Color4d::new(0.08, 0.2, 0.14, 0.83)),
            (LAYER_3D_SOLDERPASTE, Color4d::new(0.5, 0.5, 0.5, 1.0)),
        ];

        for (id, c) in entries {
            m.insert(*id, *c);
        }

        // GERBVIEW_LAYER_ID_START + 0 .. + 63.
        for i in 0..64 {
            m.insert(
                GERBVIEW_LAYER_ID_START + i,
                GERBVIEW_DEFAULT_CYCLE[(i % 14) as usize],
            );
        }

        m
    })
}

/// `s_classicTheme`.
pub fn classic_theme() -> &'static BTreeMap<i32, Color4d> {
    static THEME: OnceLock<BTreeMap<i32, Color4d>> = OnceLock::new();

    THEME.get_or_init(|| {
        let mut m = BTreeMap::new();

        let entries: &[(i32, Color4d)] = &[
            (LAYER_SCHEMATIC_ANCHOR, css(0, 0, 255, 1.0)),
            (LAYER_SCHEMATIC_AUX_ITEMS, BLACK),
            (LAYER_SCHEMATIC_BACKGROUND, WHITE),
            (LAYER_HOVERED, BLUE),
            (LAYER_BRIGHTENED, PUREMAGENTA),
            (LAYER_BUS, BLUE),
            (LAYER_BUS_JUNCTION, BLUE),
            (LAYER_DEVICE_BACKGROUND, LIGHTYELLOW),
            (LAYER_DEVICE, RED),
            (LAYER_SCHEMATIC_CURSOR, BLACK),
            (LAYER_DNP_MARKER, with_alpha(PURERED, 0.85)),
            (LAYER_EXCLUDED_FROM_SIM, with_alpha(LIGHTGRAY, 0.95)),
            (LAYER_ERC_ERR, with_alpha(PURERED, 0.8)),
            (LAYER_ERC_WARN, with_alpha(PUREGREEN, 0.8)),
            (LAYER_ERC_EXCLUSION, LIGHTGRAY),
            (LAYER_FIELDS, MAGENTA),
            (LAYER_SCHEMATIC_GRID, DARKGRAY),
            (LAYER_SCHEMATIC_GRID_AXES, BLUE),
            (LAYER_HIDDEN, LIGHTGRAY),
            (LAYER_JUNCTION, GREEN),
            (LAYER_GLOBLABEL, RED),
            (LAYER_HIERLABEL, BROWN),
            (LAYER_LOCLABEL, BLACK),
            (LAYER_NETCLASS_REFS, BLACK),
            (LAYER_DRAG_NET_COLLISION, with_alpha(PURERED, 0.8)),
            (LAYER_RULE_AREAS, RED),
            (LAYER_NOCONNECT, BLUE),
            (LAYER_NOTES, LIGHTBLUE),
            (LAYER_PRIVATE_NOTES, LIGHTBLUE),
            (LAYER_NOTES_BACKGROUND, color4d::UNSPECIFIED),
            (LAYER_PIN, RED),
            (LAYER_PINNAM, CYAN),
            (LAYER_PINNUM, RED),
            (LAYER_REFERENCEPART, CYAN),
            // NOTE(kicad parity): non-__WXMAC__ branch.
            (LAYER_SELECTION_SHADOWS, Color4d::new(0.4, 0.7, 1.0, 0.8)),
            (LAYER_SHEET, MAGENTA),
            (LAYER_SHEET_BACKGROUND, with_alpha(WHITE, 0.0)),
            (LAYER_SHEETFILENAME, BROWN),
            (LAYER_SHEETFIELDS, MAGENTA),
            (LAYER_SHEETLABEL, CYAN),
            (LAYER_SHEETNAME, CYAN),
            (LAYER_VALUEPART, CYAN),
            (LAYER_WIRE, GREEN),
            (LAYER_SCHEMATIC_DRAWINGSHEET, RED),
            (LAYER_OP_VOLTAGES, DARKMAGENTA),
            (LAYER_OP_CURRENTS, RED),
            (LAYER_GERBVIEW_AXES, BLUE),
            (LAYER_GERBVIEW_BACKGROUND, BLACK),
            (LAYER_DCODES, WHITE),
            (LAYER_GERBVIEW_GRID, MAGENTA),
            (LAYER_NEGATIVE_OBJECTS, DARKGRAY),
            (LAYER_GERBVIEW_DRAWINGSHEET, DARKRED),
            (LAYER_GERBVIEW_PAGE_LIMITS, MAGENTA),
            (LAYER_ANCHOR, BLUE),
            (LAYER_LOCKED_ITEM_SHADOW, with_alpha(BLUE, 0.6)),
            (LAYER_CONFLICTS_SHADOW, with_alpha(RED, 0.5)),
            (LAYER_AUX_ITEMS, WHITE),
            (LAYER_PCB_BACKGROUND, BLACK),
            (LAYER_CURSOR, WHITE),
            (LAYER_DRC_ERROR, with_alpha(PURERED, 0.8)),
            (LAYER_DRC_WARNING, with_alpha(PUREGREEN, 0.8)),
            (LAYER_DRC_EXCLUSION, WHITE),
            (LAYER_DRC_HIGHLIGHTED, PUREMAGENTA),
            (LAYER_GRID, DARKGRAY),
            (LAYER_GRID_AXES, BLUE),
            (LAYER_PAD_PLATEDHOLES, YELLOW),
            (LAYER_NON_PLATEDHOLES, YELLOW),
            (LAYER_RATSNEST, WHITE),
            (LAYER_SELECT_OVERLAY, PUREGREEN),
            (LAYER_VIA_HOLES, Color4d::new(0.5, 0.4, 0.0, 0.8)),
            (LAYER_VIA_HOLEWALLS, WHITE),
            (LAYER_DRAWINGSHEET, DARKRED),
            (LAYER_PAGE_LIMITS, DARKGRAY),
            (LAYER_BOARD_OUTLINE_AREA, css(100, 100, 100, 0.35)),
            (NETNAMES_LAYER_ID_START, css(255, 255, 255, 0.7)),
            (LAYER_PAD_NETNAMES, css(255, 255, 255, 0.9)),
            (LAYER_VIA_NETNAMES, css(50, 50, 50, 0.9)),
            (LAYER_POINTS, BLUE),
            (B_ADHES, BLUE),
            (F_ADHES, MAGENTA),
            (B_PASTE, LIGHTCYAN),
            (F_PASTE, RED),
            (B_SILKS, MAGENTA),
            (F_SILKS, CYAN),
            (B_MASK, BROWN),
            (F_MASK, MAGENTA),
            (DWGS_USER, LIGHTGRAY),
            (CMTS_USER, BLUE),
            (ECO1_USER, GREEN),
            (ECO2_USER, YELLOW),
            (EDGE_CUTS, YELLOW),
            (MARGIN, LIGHTMAGENTA),
            (B_CRTYD, DARKGRAY),
            (F_CRTYD, LIGHTGRAY),
            (B_FAB, BLUE),
            (F_FAB, DARKGRAY),
            (LAYER_3D_BACKGROUND_BOTTOM, Color4d::new(0.4, 0.4, 0.5, 1.0)),
            (LAYER_3D_BACKGROUND_TOP, Color4d::new(0.8, 0.8, 0.9, 1.0)),
            (LAYER_3D_BOARD, Color4d::new(0.2, 0.17, 0.09, 0.9)),
            (LAYER_3D_COPPER_TOP, Color4d::new(0.7, 0.61, 0.0, 1.0)),
            (LAYER_3D_SILKSCREEN_BOTTOM, Color4d::new(0.9, 0.9, 0.9, 1.0)),
            (LAYER_3D_SILKSCREEN_TOP, Color4d::new(0.9, 0.9, 0.9, 1.0)),
            (
                LAYER_3D_SOLDERMASK_BOTTOM,
                Color4d::new(0.08, 0.2, 0.14, 0.83),
            ),
            (LAYER_3D_SOLDERMASK_TOP, Color4d::new(0.08, 0.2, 0.14, 0.83)),
            (LAYER_3D_SOLDERPASTE, Color4d::new(0.5, 0.5, 0.5, 1.0)),
        ];

        for (id, c) in entries {
            m.insert(*id, *c);
        }

        // GERBVIEW_LAYER_ID_START + 0 .. + 59 (the classic theme stops at +59).
        for i in 0..60 {
            m.insert(
                GERBVIEW_LAYER_ID_START + i,
                CLASSIC_LAYER_CYCLE[(i % 16) as usize],
            );
        }

        // Copper stack: the same 16-color cycle over F_Cu, In1..In30, B_Cu.
        for (i, id) in copper_stack().enumerate() {
            m.insert(id, CLASSIC_LAYER_CYCLE[i % 16]);
        }

        // User_1..User_45 are all BLUE in the classic theme.
        for n in 1..=45 {
            m.insert(user_layer(n), BLUE);
        }

        m
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_sizes_and_spot_values() {
        // s_defaultTheme: 47 sch + 7 gerbview named + 64 gerbview draw + 25 board
        // GAL/netnames (incl. LAYER_SELECT_OVERLAY which has no param) + 32 copper
        // + 63 other board + 9 named 3d = 247 entries.
        assert_eq!(default_theme().len(), 247);
        assert_eq!(
            default_theme().get(&F_CU).copied(),
            Some(css(200, 52, 52, 1.0))
        );
        assert_eq!(
            default_theme().get(&LAYER_PCB_BACKGROUND).copied(),
            Some(css(0, 16, 35, 1.0))
        );

        // Classic: no LAYER_SCHEMATIC_PAGE_LIMITS entry (parity with the header).
        assert!(!classic_theme().contains_key(&LAYER_SCHEMATIC_PAGE_LIMITS));
        assert_eq!(classic_theme().get(&F_CU).copied(), Some(RED));
        assert_eq!(classic_theme().get(&B_CU).copied(), Some(GREEN));
        assert_eq!(classic_theme().get(&user_layer(45)).copied(), Some(BLUE));
    }
}
