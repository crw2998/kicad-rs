//! `KIGFX::PCB_RENDER_SETTINGS` (`pcbnew/pcb_painter.{h,cpp}`).
//!
//! Wraps the base `kicad_view::painter::RenderSettings` data and adds the
//! PCB-specific state + the canonical color resolver `GetColor`
//! (pcb_painter.cpp:208, master structure; 9.0.2 deltas noted inline — none
//! are observable in the M1 scenario matrix).

use std::collections::{BTreeMap, BTreeSet};

use kicad_settings::color4d::Color4d;
use kicad_settings::color_settings::ColorSettings;
use kicad_view::painter::{brightened, darkened, get_brightness, mix, RenderSettings};

use crate::display_options::{HighContrastMode, NetColorMode, PcbDisplayConfig, ZoneDisplayMode};
use crate::gal_layers::*;
use crate::items::{ItemRef, PcbItem, ResolvedItem};

/// `COLOR4D::WithAlpha`.
pub fn with_alpha(c: Color4d, a: f64) -> Color4d {
    Color4d::new(c.r, c.g, c.b, a)
}

/// `COLOR4D::Inverted()`.
pub fn inverted(c: Color4d) -> Color4d {
    Color4d::new(1.0 - c.r, 1.0 - c.g, 1.0 - c.b, c.a)
}

/// `COLOR4D::CLEAR` (transparent black).
pub const COLOR_CLEAR: Color4d = Color4d {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 0.0,
};

/// `COLOR4D::WHITE`.
pub const COLOR_WHITE: Color4d = Color4d {
    r: 1.0,
    g: 1.0,
    b: 1.0,
    a: 1.0,
};

/// `PCB_RENDER_SETTINGS`.
pub struct PcbRenderSettings {
    /// The `RENDER_SETTINGS` base-class data.
    pub base: RenderSettings,

    pub zone_display_mode: ZoneDisplayMode,
    pub contrast_mode_display: HighContrastMode,
    pub net_color_mode: NetColorMode,

    pub track_opacity: f64,
    pub via_opacity: f64,
    pub pad_opacity: f64,
    pub zone_opacity: f64,
    pub image_opacity: f64,
    pub filled_shape_opacity: f64,

    pub force_pad_sketch_mode_on: bool,
    pub force_show_fields_when_fp_selected: bool,

    /// Net color overrides (netcode → color), only honored in
    /// `NetColorMode::All`.
    pub net_colors: BTreeMap<i32, Color4d>,
    /// Nets whose ratsnest is hidden.
    pub hidden_nets: BTreeSet<i32>,
}

/// `PCB_RENDER_SETTINGS::MAX_FONT_SIZE` = 10 mm.
pub const MAX_FONT_SIZE: f64 = 10.0 * 1e6;

impl Default for PcbRenderSettings {
    fn default() -> Self {
        Self::new()
    }
}

impl PcbRenderSettings {
    /// `PCB_RENDER_SETTINGS::PCB_RENDER_SETTINGS()`.
    pub fn new() -> Self {
        let mut base = RenderSettings::new();
        base.background_color = Color4d::new(0.0, 0.0, 0.0, 1.0);
        // SetDashLengthRatio( 12 ); SetGapLengthRatio( 3 ) — already the
        // base defaults.

        let mut s = PcbRenderSettings {
            base,
            zone_display_mode: ZoneDisplayMode::ShowFilled,
            contrast_mode_display: HighContrastMode::Normal,
            net_color_mode: NetColorMode::Ratsnest,
            track_opacity: 1.0,
            via_opacity: 1.0,
            pad_opacity: 1.0,
            zone_opacity: 1.0,
            image_opacity: 1.0,
            filled_shape_opacity: 1.0,
            force_pad_sketch_mode_on: false,
            force_show_fields_when_fp_selected: true,
            net_colors: BTreeMap::new(),
            hidden_nets: BTreeSet::new(),
        };
        s.base.update();
        s
    }

    /// `PCB_RENDER_SETTINGS::LoadColors( const COLOR_SETTINGS* )`.
    pub fn load_colors(&mut self, settings: &ColorSettings) {
        // SetBackgroundColor( GetColor( LAYER_PCB_BACKGROUND ) )
        let background = settings.get_color(LAYER_PCB_BACKGROUND);
        self.base
            .layer_colors
            .insert(LAYER_PCB_BACKGROUND, background);

        // Board layers, with the alpha floor.
        for i in 0..PCB_LAYER_ID_COUNT {
            let mut color = settings.get_color(i);

            // Guard: if the alpha channel is too small, the layer is not
            // visible.
            if color.a < 0.2 {
                color.a = 0.2;
            }

            self.base.layer_colors.insert(i, color);
        }

        // Specific graphic layers.
        for i in GAL_LAYER_ID_START..GAL_LAYER_ID_END {
            self.base.layer_colors.insert(i, settings.get_color(i));
        }

        // Colors for layers that aren't theme-able.
        self.base
            .layer_colors
            .insert(LAYER_PAD_PLATEDHOLES, settings.get_color(LAYER_PCB_BACKGROUND));
        self.base
            .layer_colors
            .insert(LAYER_PAD_NETNAMES, settings.get_color(NETNAMES_LAYER_ID_START));

        // Netnames for copper layers.
        let light_label = settings.get_color(NETNAMES_LAYER_ID_START);
        let dark_label = inverted(light_label);

        // LSET::AllCuMask().CuStack(): F_Cu, In1..In30, B_Cu.
        let mut cu_stack: Vec<i32> = vec![F_CU];
        for n in 1..=30 {
            cu_stack.push(in_cu(n));
        }
        cu_stack.push(B_CU);

        for layer in cu_stack {
            let color = self
                .base
                .layer_colors
                .get(&layer)
                .copied()
                .unwrap_or(Color4d::new(0.0, 0.0, 0.0, 1.0));

            let label = if get_brightness(color) > 0.5 {
                dark_label
            } else {
                light_label
            };
            self.base.layer_colors.insert(get_netname_layer(layer), label);
        }

        // m_hiContrastFactor = 1.0 - hicontrast_dimming_factor (0.8 default)
        self.base.hi_contrast_factor = 1.0 - 0.8;

        self.base.update();
    }

    /// `PCB_RENDER_SETTINGS::LoadDisplayOptions( const PCB_DISPLAY_OPTIONS& )`.
    pub fn load_display_options(&mut self, options: &PcbDisplayConfig) {
        self.base.hi_contrast_enabled = options.contrast_mode_display != HighContrastMode::Normal;
        self.zone_display_mode = options.zone_display_mode;
        self.contrast_mode_display = options.contrast_mode_display;
        self.net_color_mode = options.net_color_mode;

        self.track_opacity = options.track_opacity;
        self.via_opacity = options.via_opacity;
        self.pad_opacity = options.pad_opacity;
        self.zone_opacity = options.zone_opacity;
        self.image_opacity = options.image_opacity;
        self.filled_shape_opacity = options.filled_shape_opacity;
    }

    /// `GetBackgroundColor()`.
    pub fn background_color(&self) -> Color4d {
        self.base
            .layer_colors
            .get(&LAYER_PCB_BACKGROUND)
            .copied()
            .unwrap_or(Color4d::new(0.0, 0.0, 0.0, 1.0))
    }

    /// `GetGridColor()` / `GetCursorColor()`.
    pub fn grid_color(&self) -> Color4d {
        self.base.layer_colors.get(&LAYER_GRID).copied().unwrap_or(COLOR_CLEAR)
    }

    pub fn cursor_color(&self) -> Color4d {
        self.base
            .layer_colors
            .get(&LAYER_CURSOR)
            .copied()
            .unwrap_or(COLOR_CLEAR)
    }

    /// `PCB_RENDER_SETTINGS::GetColor( const BOARD_ITEM*, int )`
    /// (pcb_painter.cpp:208, master).
    ///
    /// Selection / brightening / net-highlight state lives on the C++ items;
    /// headless renders have none, so those paths take their "off" branch
    /// (the code is still ported so M2 can turn them on).
    pub fn get_color(&self, item: Option<&PcbItem>, layer: i32) -> Color4d {
        let mut layer = layer;
        let original_layer = layer;

        if layer == LAYER_MARKER_SHADOWS {
            return with_alpha(self.background_color(), 0.6);
        }

        // master-only: LAYER_LOCKED_ITEM_SHADOW early-out (same value the
        // normal path would produce for a plain item).
        if layer == LAYER_LOCKED_ITEM_SHADOW {
            return self
                .base
                .layer_colors
                .get(&LAYER_LOCKED_ITEM_SHADOW)
                .copied()
                .unwrap_or(COLOR_WHITE);
        }

        // SMD pads use the copper netname layer.
        if layer == LAYER_PAD_FR_NETNAMES {
            layer = get_netname_layer(F_CU);
        } else if layer == LAYER_PAD_BK_NETNAMES {
            layer = get_netname_layer(B_CU);
        }

        // (IsHoleLayer && m_isPrinting) — printing only, not ported.

        // Zones should pull from the copper layer.
        if let Some(pcb_item) = item {
            if matches!(pcb_item.resolve(), ResolvedItem::Zone(_)) && is_zone_fill_layer(layer) {
                layer -= LAYER_ZONE_START;
            }
        }

        // Points use the LAYER_POINTS color for their virtual layers.
        if is_points_layer(layer) {
            layer = LAYER_POINTS;
        }

        // Pad and via copper and clearance outlines take their color from
        // the copper layer. (m_UseViaColorForNormalTHPadstacks is default
        // false, so the master-only branch reduces to the plain remap.)
        if is_pad_copper_layer(layer) {
            layer -= LAYER_PAD_COPPER_START;
        } else if is_via_copper_layer(layer) {
            layer -= LAYER_VIA_COPPER_START;
        } else if is_clearance_layer(layer) {
            layer -= LAYER_CLEARANCE_START;
        } else if layer == LAYER_PAD_HOLEWALLS {
            // Use via "golden copper" hole color for pad hole walls.
            layer = LAYER_VIA_HOLES;
        }

        // Show via mask layers if appropriate.
        if layer == LAYER_VIA_THROUGH && !self.base.is_printing {
            if let Some(pcb_item) = item {
                if let ResolvedItem::Via(via) = pcb_item.resolve() {
                    let ctx = &pcb_item.ctx;
                    let via_layers =
                        kicad_pcb_plot::item_helpers::via_layer_set(&ctx.board, via);
                    let visible_layers = ctx.visible_layers & ctx.enabled_layers & via_layers;

                    let f_mask = kicad_pcb::layer_ids::PcbLayerId::FMask;
                    let b_mask = kicad_pcb::layer_ids::PcbLayerId::BMask;

                    if self.base.active_layer == F_MASK && visible_layers.test(f_mask) {
                        layer = F_MASK;
                    } else if self.base.active_layer == B_MASK && visible_layers.test(b_mask) {
                        layer = B_MASK;
                    } else if (visible_layers & kicad_pcb::lset::Lset::all_cu()).is_empty() {
                        if let Some(last) = visible_layers.iter().last() {
                            layer = last.as_i32();
                        }
                    }
                }
            }
        }

        // Normal path: get the layer base color.
        let mut color = self
            .base
            .layer_colors
            .get(&layer)
            .copied()
            .unwrap_or(COLOR_WHITE);

        let Some(pcb_item) = item else {
            return color;
        };

        // Selection disambiguation / normal selection / net-color
        // overrides / single-net highlight: all keyed on selection and
        // highlight state, absent in a headless frame. The highlight
        // darken-everything-else branch still applies when highlighting is
        // enabled programmatically:
        if self.base.highlight_enabled && self.net_color_mode != NetColorMode::All {
            let net_code = net_code_of(pcb_item);
            if self.base.highlight_netcodes.contains(&net_code) {
                color = self
                    .base
                    .layer_colors_hi
                    .get(&layer)
                    .copied()
                    .unwrap_or_else(|| brightened(color, f64::from(self.base.highlight_factor)));
            } else {
                color = self
                    .base
                    .layer_colors_dark
                    .get(&layer)
                    .copied()
                    .unwrap_or_else(|| darkened(color, 1.0 - f64::from(self.base.highlight_factor)));
            }
        }

        // High-contrast dimming.
        let highlighted = self.base.highlight_enabled
            && self.base.highlight_netcodes.contains(&net_code_of(pcb_item));

        if self.base.hi_contrast_enabled && !self.base.high_contrast_layers.is_empty() && !highlighted
        {
            let is_active = self.base.high_contrast_layers.contains(&layer);
            // The per-item isActive/hide adjustments (pads/vias/holes not
            // flashed on the primary layer) belong to M2 high-contrast
            // scenarios; the structural dim/hide is ported.
            let hide = false;

            if !is_active {
                let dim_factor_edge_cuts = f64::from(self.base.hi_contrast_factor).max(0.3);
                let background = self.background_color();

                if self.contrast_mode_display == HighContrastMode::Hidden
                    || is_netname_layer(layer)
                    || hide
                {
                    if original_layer == EDGE_CUTS {
                        color = mix(color, background, dim_factor_edge_cuts);
                    } else {
                        color = COLOR_CLEAR;
                    }
                } else if original_layer == EDGE_CUTS {
                    color = mix(color, background, dim_factor_edge_cuts);
                } else {
                    color = mix(color, background, f64::from(self.base.hi_contrast_factor));
                }
            }
        } else if original_layer == LAYER_VIA_BLIND
            || original_layer == LAYER_VIA_BURIED
            || original_layer == LAYER_VIA_MICROVIA
        {
            // Target graphic is visible if the via crosses a visible layer.
            if let ResolvedItem::Via(via) = pcb_item.resolve() {
                let ctx = &pcb_item.ctx;
                let visible_layers = ctx.visible_layers & ctx.enabled_layers;
                let via_layers = kicad_pcb_plot::item_helpers::via_layer_set(&ctx.board, via);

                if (via_layers & visible_layers).is_empty() {
                    color = COLOR_CLEAR;
                }
            }
        }

        // Apply per-type opacity overrides.
        match pcb_item.resolve() {
            ResolvedItem::Track(_) | ResolvedItem::TrackArc(_) => color.a *= self.track_opacity,
            ResolvedItem::Via(_) => color.a *= self.via_opacity,
            ResolvedItem::Pad(_) => color.a *= self.pad_opacity,
            ResolvedItem::Zone(z) if z.is_teardrop_area() => color.a *= self.track_opacity,
            ResolvedItem::Zone(_) => color.a *= self.zone_opacity,
            ResolvedItem::Shape(s) => {
                if s.shape.is_filled() {
                    color.a *= self.filled_shape_opacity;
                } else if s.item.layer.is_copper() {
                    color.a *= self.track_opacity;
                }
            }
            _ => {}
        }

        // GetForcedTransparency() — board-diff overlays only; always 0 here.

        color
    }
}

fn net_code_of(item: &PcbItem) -> i32 {
    // BOARD_CONNECTED_ITEM::GetNetCode for items that are connected AND on
    // a copper layer (pcb_painter.cpp:360-367).
    match item.resolve() {
        ResolvedItem::Track(t) => t.connected.net_code,
        ResolvedItem::TrackArc(a) => a.track.connected.net_code,
        ResolvedItem::Via(v) => v.track.connected.net_code,
        ResolvedItem::Pad(p) => p.connected.net_code,
        ResolvedItem::Zone(z) if z.is_on_copper_layer() => z.connected.net_code,
        ResolvedItem::Shape(s) if s.item.layer.is_copper() => s.connected.net_code,
        _ => -1,
    }
}

/// Keep ItemRef import referenced (used in doc positions).
#[allow(dead_code)]
fn _item_ref_used(r: ItemRef) -> ItemRef {
    r
}
