//! Default schematic color theme and layer → colour resolution.
//!
//! Port of the schematic subset of `s_defaultTheme`
//! (`common/settings/builtin_color_themes.h`) — the "KiCad Default" theme used
//! headless by `kicad-cli` when no `--theme` is supplied.  Each `CSS_COLOR( r,
//! g, b, a )` is an 0..255 sRGB triple with a 0..1 alpha.

use kicad_plot::types::Color4D;
use kicad_sch::layer_ids::SchLayerId;

/// `COLOR4D().FromCSSRGBA( r, g, b, a )` (0..255 channels, 0..1 alpha).
const fn css(r: u32, g: u32, b: u32, a: f64) -> Color4D {
    Color4D::new(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0, a)
}

/// The background colour of a schematic page in the default theme
/// (`LAYER_SCHEMATIC_BACKGROUND`, CSS 245,244,239).
pub const SCHEMATIC_BACKGROUND: Color4D = css(245, 244, 239, 1.0);

/// `LAYER_SCHEMATIC_DRAWINGSHEET` (CSS 132,0,0).
pub const DRAWINGSHEET: Color4D = css(132, 0, 0, 1.0);

/// Resolve the default-theme colour for a schematic layer.
///
/// Mirrors `COLOR_SETTINGS::GetColor` against `s_defaultTheme` for the
/// schematic layers (`include/layer_ids.h` `SCH_LAYER_ID`).  Layers without a
/// schematic meaning fall back to black.
pub fn default_layer_color(layer: SchLayerId) -> Color4D {
    use SchLayerId::*;

    match layer {
        Wire => css(0, 150, 0, 1.0),
        Bus => css(0, 0, 132, 1.0),
        BusJunction => css(0, 0, 132, 1.0),
        Junction => css(0, 150, 0, 1.0),
        LocLabel => css(15, 15, 15, 1.0),
        GlobLabel => css(132, 0, 0, 1.0),
        HierLabel => css(114, 86, 0, 1.0),
        NetclassRefs => css(72, 72, 72, 1.0),
        RuleAreas => css(255, 0, 0, 1.0),
        Device => css(132, 0, 0, 1.0),
        DeviceBackground => css(255, 255, 194, 1.0),
        Notes => css(0, 0, 194, 1.0),
        PrivateNotes => css(72, 72, 255, 1.0),
        NotesBackground => css(0, 0, 0, 0.0),
        ShapesBackground => css(255, 255, 194, 1.0),
        Pin => css(132, 0, 0, 1.0),
        PinNam => css(0, 100, 100, 1.0),
        PinNum => css(169, 0, 0, 1.0),
        ReferencePart => css(0, 100, 100, 1.0),
        ValuePart => css(0, 100, 100, 1.0),
        Fields => css(132, 0, 132, 1.0),
        IntersheetRefs => css(132, 0, 132, 1.0),
        Sheet => css(132, 0, 0, 1.0),
        SheetBackground => css(255, 255, 255, 0.0),
        SheetName => css(0, 100, 100, 1.0),
        SheetFilename => css(114, 86, 0, 1.0),
        SheetFields => css(132, 0, 132, 1.0),
        SheetLabel => css(0, 100, 100, 1.0),
        NoConnect => css(0, 0, 132, 1.0),
        DnpMarker => css(220, 9, 13, 0.85),
        ExcludedFromSim => css(194, 194, 194, 0.95),
        ErcWarn => css(209, 146, 0, 0.8),
        ErcErr => css(230, 9, 13, 0.8),
        ErcExclusion => css(194, 194, 194, 0.8),
        Hidden => css(194, 194, 194, 1.0),
        SchematicBackground => SCHEMATIC_BACKGROUND,
        SchematicDrawingsheet => DRAWINGSHEET,
        SchematicAuxItems => css(0, 0, 0, 1.0),
        SchematicAnchor => css(0, 0, 255, 1.0),
        OpVoltages => css(132, 0, 50, 1.0),
        OpCurrents => css(224, 0, 12, 1.0),
        // Layers that never carry plotted geometry default to black.
        _ => Color4D::BLACK,
    }
}
