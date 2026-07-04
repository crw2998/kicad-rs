//! Port of `include/gal/painter.h` (`KIGFX::PAINTER`) and
//! `include/render_settings.h` + `common/render_settings.cpp`
//! (`KIGFX::RENDER_SETTINGS`).
//!
//! Placement deviation: in C++ these live in the GAL library; the frozen
//! `kicad-gal` crate must not change, so they are ported here (the VIEW is
//! their only consumer inside this crate anyway).
//!
//! Shape deviation (documented): C++ `PAINTER` holds an `m_gal` pointer and
//! `RENDER_SETTINGS` is an abstract class with virtual `GetColor`. Here
//! [`Painter::draw`] receives the GAL as an argument (no shared mutable
//! pointer), and the virtual `GetColor` lives on the [`Painter`] trait —
//! [`RenderSettings`] is the concrete base *data* (field-for-field) that the
//! `kicad-pcb-painter` crate wraps and extends.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use kicad_gal::Gal;
use kicad_settings::color4d::Color4d;

use crate::layer_ids::{
    F_CU, LAYER_GLOBLABEL, LAYER_ID_COUNT, LAYER_INTERSHEET_REFS, LAYER_PCB_BACKGROUND,
    PCB_LAYER_ID_COUNT, UNDEFINED_LAYER, is_netname_layer,
};
use crate::view_item::ViewItem;

/// Shared handle to a painter (the C++ `PAINTER*` member of `VIEW`).
pub type SharedPainter = Rc<RefCell<dyn Painter>>;

/// `COLOR4D()` — the C++ default constructor is opaque black
/// (gal/color4d.h:108-114).
pub const COLOR4D_BLACK: Color4d = Color4d {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 1.0,
};

// ---------------------------------------------------------------------
// COLOR4D math (gal/color4d.h) — the pieces RENDER_SETTINGS::update() needs.
// kicad-settings' Color4d deliberately omits the GAL color math, so the
// exact C++ formulas are ported here as free functions.
// ---------------------------------------------------------------------

/// `COLOR4D::Brightened( double )` (color4d.h:269-276).
pub fn brightened(c: Color4d, factor: f64) -> Color4d {
    Color4d::new(
        c.r * (1.0 - factor) + factor,
        c.g * (1.0 - factor) + factor,
        c.b * (1.0 - factor) + factor,
        c.a,
    )
}

/// `COLOR4D::Darkened( double )` (color4d.h:283-288).
pub fn darkened(c: Color4d, factor: f64) -> Color4d {
    Color4d::new(
        c.r * (1.0 - factor),
        c.g * (1.0 - factor),
        c.b * (1.0 - factor),
        c.a,
    )
}

/// `COLOR4D::Mix( const COLOR4D&, double )` (color4d.h:296-304) — `factor`
/// is how much of the *original* color `c` to keep; the alpha stays `c.a`.
pub fn mix(c: Color4d, other: Color4d, factor: f64) -> Color4d {
    Color4d::new(
        other.r * (1.0 - factor) + c.r * factor,
        other.g * (1.0 - factor) + c.g * factor,
        other.b * (1.0 - factor) + c.b * factor,
        c.a,
    )
}

/// `COLOR4D::GetBrightness()` (color4d.h:334-338).
///
/// NOTE(kicad parity): the C++ comments this as the "Weighted W3C formula"
/// but uses 0.117 for blue where W3C says 0.114 — ported digit-for-digit.
pub fn get_brightness(c: Color4d) -> f64 {
    c.r * 0.299 + c.g * 0.587 + c.b * 0.117
}

// ---------------------------------------------------------------------
// RENDER_SETTINGS
// ---------------------------------------------------------------------

/// `KIGFX::RENDER_SETTINGS` — the base container for how graphical objects
/// are drawn. Field-for-field port of the C++ base class; PCB-specific
/// behavior (virtual `GetColor`, grid/cursor colors, `LoadColors`,
/// `IsBackgroundDark`) belongs to the wrapper in `kicad-pcb-painter`.
///
/// Omitted C++ members: `m_printDC` (wxDC printing artifact) and the `LSET`
/// type of `m_printLayers` (stored as a plain ordered set of layer ids
/// here, to avoid a dependency on `kicad-pcb`).
pub struct RenderSettings {
    /// `m_activeLayer` — the active layer (as shown by the appearance
    /// manager).
    pub active_layer: i32,
    /// `m_layerName`.
    pub layer_name: String,
    /// `m_highContrastLayers` — high-contrast layers (both board layers and
    /// synthetic GAL layers).
    pub high_contrast_layers: BTreeSet<i32>,
    /// `m_layerColors`.
    pub layer_colors: BTreeMap<i32, Color4d>,
    /// `m_layerColorsHi` — layer colors for highlighted objects.
    pub layer_colors_hi: BTreeMap<i32, Color4d>,
    /// `m_layerColorsSel` — layer colors for selected objects.
    pub layer_colors_sel: BTreeMap<i32, Color4d>,
    /// `m_hiContrastColor` — high-contrast mode layer colors.
    pub hi_contrast_color: BTreeMap<i32, Color4d>,
    /// `m_layerColorsDark` — darkened layer colors (for high-contrast mode).
    pub layer_colors_dark: BTreeMap<i32, Color4d>,
    /// `m_backgroundColor`.
    pub background_color: Color4d,
    /// `m_hiContrastEnabled`.
    pub hi_contrast_enabled: bool,
    /// `m_hiContrastFactor` (float in C++).
    pub hi_contrast_factor: f32,
    /// `m_highlightEnabled`.
    pub highlight_enabled: bool,
    /// `m_highlightNetcodes`.
    pub highlight_netcodes: BTreeSet<i32>,
    /// `m_highlightFactor` (float in C++).
    pub highlight_factor: f32,
    /// `m_drawBoundingBoxes`.
    pub draw_bounding_boxes: bool,
    /// `m_selectFactor` (float in C++).
    pub select_factor: f32,
    /// `m_outlineWidth` — line width used when drawing outlines.
    pub outline_width: f32,
    /// `m_drawingSheetLineWidth` — for borders and titleblock.
    pub drawing_sheet_line_width: f32,
    /// `m_defaultPenWidth`.
    pub default_pen_width: i32,
    /// `m_minPenWidth`.
    pub min_pen_width: i32,
    /// `m_dashLengthRatio`.
    pub dash_length_ratio: f64,
    /// `m_gapLengthRatio`.
    pub gap_length_ratio: f64,
    /// `m_defaultFont`.
    pub default_font: String,
    /// `m_isPrinting`.
    pub is_printing: bool,
    /// `m_printBlackAndWite` (sic).
    pub print_black_and_white: bool,
    /// `m_printLayers` (`LSET` in C++; plain layer-id set here).
    pub print_layers: BTreeSet<i32>,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderSettings {
    /// `RENDER_SETTINGS::RENDER_SETTINGS()` (render_settings.cpp:29-49).
    pub fn new() -> Self {
        RenderSettings {
            active_layer: F_CU,
            layer_name: String::new(),
            high_contrast_layers: BTreeSet::new(),
            layer_colors: BTreeMap::new(),
            layer_colors_hi: BTreeMap::new(),
            layer_colors_sel: BTreeMap::new(),
            hi_contrast_color: BTreeMap::new(),
            layer_colors_dark: BTreeMap::new(),
            background_color: COLOR4D_BLACK,
            hi_contrast_enabled: false,
            hi_contrast_factor: 0.2,
            highlight_enabled: false,
            highlight_netcodes: BTreeSet::new(),
            highlight_factor: 0.5,
            draw_bounding_boxes: false,
            select_factor: 0.5,
            outline_width: 1.0,
            drawing_sheet_line_width: 100000.0,
            default_pen_width: 0,
            min_pen_width: 0,
            dash_length_ratio: 12.0, // From ISO 128-2
            gap_length_ratio: 3.0,   // From ISO 128-2
            default_font: String::new(),
            is_printing: false,
            print_black_and_white: false,
            print_layers: BTreeSet::new(),
        }
    }

    /// `SetLayerIsHighContrast( int, bool )`.
    pub fn set_layer_is_high_contrast(&mut self, layer_id: i32, enabled: bool) {
        if enabled {
            self.high_contrast_layers.insert(layer_id);
        } else {
            self.high_contrast_layers.remove(&layer_id);
        }
    }

    /// `GetLayerIsHighContrast( int )`.
    pub fn get_layer_is_high_contrast(&self, layer_id: i32) -> bool {
        self.high_contrast_layers.contains(&layer_id)
    }

    /// `GetHighContrastLayers()`.
    pub fn get_high_contrast_layers(&self) -> &BTreeSet<i32> {
        &self.high_contrast_layers
    }

    /// `GetPrimaryHighContrastLayer()` — the board layer in high-contrast
    /// mode ([`UNDEFINED_LAYER`] when none).
    pub fn get_primary_high_contrast_layer(&self) -> i32 {
        for layer in &self.high_contrast_layers {
            if *layer >= F_CU && *layer < PCB_LAYER_ID_COUNT {
                return *layer;
            }
        }

        UNDEFINED_LAYER
    }

    /// `ClearHighContrastLayers()`.
    pub fn clear_high_contrast_layers(&mut self) {
        self.high_contrast_layers.clear();
    }

    /// `IsHighlightEnabled()`.
    pub fn is_highlight_enabled(&self) -> bool {
        self.highlight_enabled
    }

    /// `GetHighlightNetCodes()`.
    pub fn get_highlight_netcodes(&self) -> &BTreeSet<i32> {
        &self.highlight_netcodes
    }

    /// `SetHighlight( bool, int, bool )`.
    pub fn set_highlight(&mut self, enabled: bool, netcode: i32, multi: bool) {
        self.highlight_enabled = enabled;

        if enabled {
            if !multi {
                self.highlight_netcodes.clear();
            }

            self.highlight_netcodes.insert(netcode);
        } else {
            self.highlight_netcodes.clear();
        }
    }

    /// `SetHighlight( std::set<int>&, bool )`.
    pub fn set_highlight_set(&mut self, highlight: &BTreeSet<i32>, enabled: bool) {
        self.highlight_enabled = enabled;

        if enabled {
            self.highlight_netcodes = highlight.clone();
        } else {
            self.highlight_netcodes.clear();
        }
    }

    /// `SetHighContrast( bool )` / `GetHighContrast()`.
    pub fn set_high_contrast(&mut self, enabled: bool) {
        self.hi_contrast_enabled = enabled;
    }

    pub fn get_high_contrast(&self) -> bool {
        self.hi_contrast_enabled
    }

    /// `GetDrawingSheetLineWidth()`.
    pub fn get_drawing_sheet_line_width(&self) -> f32 {
        self.drawing_sheet_line_width
    }

    /// `GetDefaultPenWidth()` / `SetDefaultPenWidth( int )`.
    pub fn get_default_pen_width(&self) -> i32 {
        self.default_pen_width
    }

    pub fn set_default_pen_width(&mut self, width: i32) {
        self.default_pen_width = width;
    }

    /// `GetMinPenWidth()` / `SetMinPenWidth( int )`.
    pub fn get_min_pen_width(&self) -> i32 {
        self.min_pen_width
    }

    pub fn set_min_pen_width(&mut self, width: i32) {
        self.min_pen_width = width;
    }

    /// `GetDashLength( int )` (render_settings.cpp:67-70; `correction = 1.0`
    /// — the ISO 128-2 variant compiled into master).
    pub fn get_dash_length(&self, line_width: i32) -> f64 {
        f64::max(self.dash_length_ratio - 1.0, 1.0) * f64::from(line_width)
    }

    /// `GetDotLength( int )` (render_settings.cpp:73-78) — with the
    /// compiled-in `correction = 1.0`, `max( 1.0 - correction, 0.2 )` is
    /// always the arbitrary minimum length scale 0.2.
    pub fn get_dot_length(&self, line_width: i32) -> f64 {
        0.2 * f64::from(line_width)
    }

    /// `GetGapLength( int )` (render_settings.cpp:81-84).
    pub fn get_gap_length(&self, line_width: i32) -> f64 {
        f64::max(self.gap_length_ratio + 1.0, 1.0) * f64::from(line_width)
    }

    /// `IsPrinting()`.
    pub fn is_printing(&self) -> bool {
        self.is_printing
    }

    /// `SetIsPrinting( bool )`.
    pub fn set_is_printing(&mut self, is_printing: bool) {
        self.is_printing = is_printing;
    }

    /// `IsPrintBlackAndWhite()` / `SetPrintBlackAndWhite( bool )`.
    pub fn is_print_black_and_white(&self) -> bool {
        self.print_black_and_white
    }

    pub fn set_print_black_and_white(&mut self, value: bool) {
        self.print_black_and_white = value;
    }

    /// `PrintBlackAndWhiteReq()`.
    pub fn print_black_and_white_req(&self) -> bool {
        self.print_black_and_white && self.is_printing
    }

    /// `GetBackgroundColor()` (pure virtual in C++; plain field access on
    /// the base data here — PCB settings resolve it from the theme).
    pub fn get_background_color(&self) -> Color4d {
        self.background_color
    }

    /// `SetBackgroundColor( const COLOR4D& )`.
    pub fn set_background_color(&mut self, color: Color4d) {
        self.background_color = color;
    }

    /// `GetLayerColor( int )` — with the `LAYER_INTERSHEET_REFS` →
    /// `LAYER_GLOBLABEL` remap; missing layers are `COLOR4D::BLACK`.
    pub fn get_layer_color(&self, layer: i32) -> Color4d {
        // We don't (yet?) have a separate color for intersheet refs.
        let layer = if layer == LAYER_INTERSHEET_REFS {
            LAYER_GLOBLABEL
        } else {
            layer
        };

        self.layer_colors.get(&layer).copied().unwrap_or(COLOR4D_BLACK)
    }

    /// `SetLayerColor( int, const COLOR4D& )` — recomputes the shade tables.
    pub fn set_layer_color(&mut self, layer: i32, color: Color4d) {
        self.layer_colors.insert(layer, color);
        self.update(); // recompute other shades of the color
    }

    /// `SetOutlineWidth( float )` / `GetOutlineWidth()`.
    pub fn set_outline_width(&mut self, width: f32) {
        self.outline_width = width;
    }

    pub fn get_outline_width(&self) -> f32 {
        self.outline_width
    }

    /// `SetHighlightFactor( float )` / `SetSelectFactor( float )`.
    pub fn set_highlight_factor(&mut self, factor: f32) {
        self.highlight_factor = factor;
    }

    pub fn set_select_factor(&mut self, factor: f32) {
        self.select_factor = factor;
    }

    /// `SetDefaultFont` / `GetDefaultFont`.
    pub fn set_default_font(&mut self, font: &str) {
        self.default_font = font.to_owned();
    }

    pub fn get_default_font(&self) -> &str {
        &self.default_font
    }

    /// `GetActiveLayer` / `SetActiveLayer`.
    pub fn get_active_layer(&self) -> i32 {
        self.active_layer
    }

    pub fn set_active_layer(&mut self, layer: i32) {
        self.active_layer = layer;
    }

    /// `RENDER_SETTINGS::update()` (render_settings.cpp:87-121) —
    /// precalculate the highlighted / selected / darkened / high-contrast
    /// variants of every layer color.
    ///
    /// NOTE(kicad parity): the loop indexes `m_layerColors[i]` with
    /// `std::map::operator[]`, default-inserting `COLOR4D()` (opaque black)
    /// for layers without a color — including `LAYER_PCB_BACKGROUND` itself.
    /// Ported with the same insertion side effect.
    pub fn update(&mut self) {
        let background = *self
            .layer_colors
            .entry(LAYER_PCB_BACKGROUND)
            .or_insert(COLOR4D_BLACK);

        for i in 0..LAYER_ID_COUNT {
            let color = *self.layer_colors.entry(i).or_insert(COLOR4D_BLACK);

            self.hi_contrast_color
                .insert(i, mix(color, background, f64::from(self.hi_contrast_factor)));

            self.layer_colors_hi
                .insert(i, brightened(color, f64::from(self.highlight_factor)));
            self.layer_colors_dark
                .insert(i, darkened(color, 1.0 - f64::from(self.highlight_factor)));

            // Skip selection brightening for things close to black, and
            // netname text.
            if is_netname_layer(i) || get_brightness(color) < 0.05 {
                self.layer_colors_sel.insert(i, color);
                continue;
            }

            // Linear brightening doesn't work well for colors near white.
            let mut factor =
                f64::from(self.select_factor) * 0.5 + get_brightness(color).powi(3);
            factor = factor.min(1.0);

            let mut sel = brightened(color, factor);

            // If we are maxed out on brightening as a highlight, fall back
            // to darkening but keep the blue that acts as a "glowing" color.
            if (get_brightness(sel) - get_brightness(color)).abs() < 0.05 {
                sel = darkened(color, f64::from(self.select_factor) * 0.4);
                sel.b = color.b * (1.0 - factor) + factor;
            }

            self.layer_colors_sel.insert(i, sel);
        }
    }
}

// ---------------------------------------------------------------------
// PAINTER
// ---------------------------------------------------------------------

/// `KIGFX::PAINTER` — all the knowledge about how to draw graphical objects
/// onto a particular output device.
///
/// Deviations from the C++ shape (documented in `COVERAGE.md`):
/// - `Draw( const VIEW_ITEM*, int )` becomes
///   [`Painter::draw`]`(item, layer, gal)` — the GAL is an argument instead
///   of a stored `m_gal` pointer (`SetGAL` disappears).
/// - the pure-virtual `RENDER_SETTINGS::GetColor` lives here as
///   [`Painter::get_color`], since [`RenderSettings`] is plain data.
pub trait Painter {
    /// `GetSettings()` — the base render-settings data.
    fn get_settings(&self) -> &RenderSettings;

    /// Mutable access to the base render-settings data.
    fn get_settings_mut(&mut self) -> &mut RenderSettings;

    /// `RENDER_SETTINGS::GetColor( const VIEW_ITEM*, int )` — the color for
    /// drawing `item` (which may be absent) on `layer`.
    fn get_color(&self, item: Option<&dyn ViewItem>, layer: i32) -> Color4d;

    /// `PAINTER::Draw( const VIEW_ITEM*, int )` — returns false if the
    /// painter does not know how to paint this item (the caller then falls
    /// back to `ViewItem::view_draw`).
    fn draw(&mut self, item: &dyn ViewItem, layer: i32, gal: &mut dyn Gal) -> bool;
}
