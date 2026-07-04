//! `RENDER_SETTINGS` base-class tests: the exact color math of
//! `RENDER_SETTINGS::update()` (common/render_settings.cpp:87-121), the
//! COLOR4D helpers and the misc accessors.

mod common;

use approx::assert_relative_eq;
use kicad_settings::color4d::Color4d;
use kicad_view::layer_ids::{
    LAYER_GLOBLABEL, LAYER_INTERSHEET_REFS, LAYER_PCB_BACKGROUND, NETNAMES_LAYER_ID_START,
    UNDEFINED_LAYER,
};
use kicad_view::painter::{
    COLOR4D_BLACK, RenderSettings, brightened, darkened, get_brightness, mix,
};

fn c(r: f64, g: f64, b: f64, a: f64) -> Color4d {
    Color4d::new(r, g, b, a)
}

#[test]
fn color_helpers_match_cpp_formulas() {
    let base = c(0.5, 0.2, 0.8, 0.7);

    let hi = brightened(base, 0.5);
    assert_relative_eq!(hi.r, 0.5 * 0.5 + 0.5);
    assert_relative_eq!(hi.g, 0.2 * 0.5 + 0.5);
    assert_relative_eq!(hi.b, 0.8 * 0.5 + 0.5);
    assert_eq!(hi.a, 0.7);

    let dark = darkened(base, 0.25);
    assert_relative_eq!(dark.r, 0.5 * 0.75);
    assert_relative_eq!(dark.g, 0.2 * 0.75);
    assert_relative_eq!(dark.b, 0.8 * 0.75);
    assert_eq!(dark.a, 0.7);

    // Mix keeps `factor` of the original color and the original alpha.
    let other = c(0.1, 0.1, 0.1, 1.0);
    let mixed = mix(base, other, 0.2);
    assert_relative_eq!(mixed.r, 0.1 * 0.8 + 0.5 * 0.2);
    assert_relative_eq!(mixed.g, 0.1 * 0.8 + 0.2 * 0.2);
    assert_relative_eq!(mixed.b, 0.1 * 0.8 + 0.8 * 0.2);
    assert_eq!(mixed.a, 0.7);

    // The 0.117 blue weight (not the W3C 0.114) — ported digit-for-digit.
    assert_relative_eq!(
        get_brightness(c(1.0, 1.0, 1.0, 1.0)),
        0.299 + 0.587 + 0.117
    );
}

#[test]
fn ctor_defaults_match_cpp() {
    let s = RenderSettings::new();
    assert_eq!(s.active_layer, 0); // F_Cu
    assert_eq!(s.highlight_factor, 0.5);
    assert_eq!(s.select_factor, 0.5);
    assert!(!s.highlight_enabled);
    assert!(!s.hi_contrast_enabled);
    assert_eq!(s.hi_contrast_factor, 0.2);
    assert_eq!(s.outline_width, 1.0);
    assert_eq!(s.drawing_sheet_line_width, 100000.0);
    assert_eq!(s.default_pen_width, 0);
    assert_eq!(s.min_pen_width, 0);
    assert!(!s.is_printing);
    assert!(!s.print_black_and_white);
    assert_eq!(s.dash_length_ratio, 12.0);
    assert_eq!(s.gap_length_ratio, 3.0);
}

#[test]
fn update_computes_all_color_variants() {
    let mut s = RenderSettings::new();
    let base = c(0.5, 0.2, 0.8, 0.7);
    let bg = c(0.1, 0.1, 0.1, 1.0);
    s.layer_colors.insert(0, base);
    s.layer_colors.insert(LAYER_PCB_BACKGROUND, bg);
    s.update();

    // Hi-contrast: color.Mix( background, m_hiContrastFactor ) — 20% of the
    // layer color over 80% background, alpha from the layer color. The C++
    // factor is a float 0.2f widened to double.
    let f = f64::from(0.2f32);
    let hc = s.hi_contrast_color[&0];
    assert_relative_eq!(hc.r, bg.r * (1.0 - f) + base.r * f);
    assert_relative_eq!(hc.g, bg.g * (1.0 - f) + base.g * f);
    assert_relative_eq!(hc.b, bg.b * (1.0 - f) + base.b * f);
    assert_eq!(hc.a, base.a);

    // Highlighted / darkened.
    let hi = s.layer_colors_hi[&0];
    assert_relative_eq!(hi.r, base.r * 0.5 + 0.5);
    let dark = s.layer_colors_dark[&0];
    assert_relative_eq!(dark.r, base.r * 0.5);

    // Selected: brightness 0.3605 ⇒ the plain brightened branch.
    let brightness = get_brightness(base);
    let mut factor = 0.5 * 0.5 + brightness.powi(3);
    factor = factor.min(1.0);
    let sel = s.layer_colors_sel[&0];
    let expected = brightened(base, factor);
    assert_relative_eq!(sel.r, expected.r);
    assert_relative_eq!(sel.g, expected.g);
    assert_relative_eq!(sel.b, expected.b);
    assert_eq!(sel.a, base.a);
}

#[test]
fn update_selection_fallback_for_near_white() {
    // Near-white colors max out on brightening; the fallback darkens and
    // pins blue to a "glow" (render_settings.cpp:111-118).
    let mut s = RenderSettings::new();
    let base = c(0.99, 0.99, 0.99, 1.0);
    s.layer_colors.insert(0, base);
    s.update();

    let factor: f64 = (0.5 * 0.5 + get_brightness(base).powi(3)).min(1.0);
    assert_eq!(factor, 1.0, "test premise: factor clamps at 1.0");

    let sel = s.layer_colors_sel[&0];
    let mut expected = darkened(base, 0.5 * 0.4);
    expected.b = base.b * (1.0 - factor) + factor;
    assert_relative_eq!(sel.r, expected.r);
    assert_relative_eq!(sel.g, expected.g);
    assert_relative_eq!(sel.b, expected.b);
}

#[test]
fn update_skips_netnames_and_near_black() {
    let mut s = RenderSettings::new();
    let netname_layer = NETNAMES_LAYER_ID_START + 5;
    let bright = c(0.9, 0.9, 0.9, 1.0);
    let near_black = c(0.02, 0.02, 0.02, 1.0);
    s.layer_colors.insert(netname_layer, bright);
    s.layer_colors.insert(1, near_black);
    s.update();

    // Netname layers keep their base color as the selected color.
    assert_eq!(s.layer_colors_sel[&netname_layer], bright);
    // Near-black (brightness < 0.05) too.
    assert_eq!(s.layer_colors_sel[&1], near_black);
}

#[test]
fn update_default_inserts_black_for_unset_layers() {
    // C++ std::map::operator[] default-inserts COLOR4D() (opaque black) for
    // every layer id in [0, LAYER_ID_COUNT).
    let mut s = RenderSettings::new();
    s.update();

    assert_eq!(s.layer_colors[&42], COLOR4D_BLACK);
    assert_eq!(s.layer_colors[&LAYER_PCB_BACKGROUND], COLOR4D_BLACK);
    assert_eq!(s.layer_colors_sel[&42], COLOR4D_BLACK); // near-black skip branch
}

#[test]
fn layer_color_accessors() {
    let mut s = RenderSettings::new();
    let color = c(0.25, 0.5, 0.75, 1.0);
    s.set_layer_color(LAYER_GLOBLABEL, color);

    // SetLayerColor triggers update() internally.
    assert!(!s.layer_colors_hi.is_empty());
    assert_eq!(s.get_layer_color(LAYER_GLOBLABEL), color);
    // Intersheet refs borrow the global-label color.
    assert_eq!(s.get_layer_color(LAYER_INTERSHEET_REFS), color);
    // Unknown layers are black.
    assert_eq!(s.get_layer_color(2000), COLOR4D_BLACK);
}

#[test]
fn high_contrast_layer_bookkeeping() {
    let mut s = RenderSettings::new();

    assert_eq!(s.get_primary_high_contrast_layer(), UNDEFINED_LAYER);

    s.set_layer_is_high_contrast(400, true); // synthetic GAL layer
    s.set_layer_is_high_contrast(3, true); // board layer
    assert!(s.get_layer_is_high_contrast(400));
    assert_eq!(s.get_primary_high_contrast_layer(), 3);

    s.set_layer_is_high_contrast(3, false);
    assert_eq!(s.get_primary_high_contrast_layer(), UNDEFINED_LAYER);

    s.clear_high_contrast_layers();
    assert!(s.get_high_contrast_layers().is_empty());
}

#[test]
fn highlight_bookkeeping() {
    let mut s = RenderSettings::new();

    s.set_highlight(true, 5, false);
    assert!(s.is_highlight_enabled());
    assert!(s.get_highlight_netcodes().contains(&5));

    s.set_highlight(true, 7, true); // multi keeps 5
    assert!(s.get_highlight_netcodes().contains(&5));
    assert!(s.get_highlight_netcodes().contains(&7));

    s.set_highlight(true, 9, false); // non-multi resets
    assert_eq!(s.get_highlight_netcodes().len(), 1);

    s.set_highlight(false, -1, false);
    assert!(!s.is_highlight_enabled());
    assert!(s.get_highlight_netcodes().is_empty());
}

#[test]
fn dash_dot_gap_lengths() {
    let s = RenderSettings::new();
    // correction = 1.0 (ISO 128-2 variant).
    assert_eq!(s.get_dash_length(10), (12.0 - 1.0) * 10.0);
    assert_eq!(s.get_dot_length(10), 0.2 * 10.0);
    assert_eq!(s.get_gap_length(10), (3.0 + 1.0) * 10.0);
}

#[test]
fn pen_width_helpers() {
    let mut s = RenderSettings::new();
    s.set_default_pen_width(1500);
    s.set_min_pen_width(200);
    assert_eq!(s.get_default_pen_width(), 1500);
    assert_eq!(s.get_min_pen_width(), 200);

    s.set_is_printing(true);
    s.set_print_black_and_white(true);
    assert!(s.print_black_and_white_req());
    s.set_is_printing(false);
    assert!(!s.print_black_and_white_req());
}
