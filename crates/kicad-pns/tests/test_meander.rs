//! Unit + property tests for `pns_meander.rs` — `MEANDER_SETTINGS` /
//! `MEANDER_SHAPE` length-tuning geometry.
//!
//! Hand-derived against the C++ formulas in `pcbnew/router/pns_meander.cpp`
//! (`spacing()`, `cornerRadius()`, `MinAmplitude()`, `genMeanderShape`). There
//! is no upstream QA suite for the meander math; values are computed by hand
//! from those functions and cited inline.

use kicad_math::{Seg, Vector2I};
use kicad_pns::pns_meander::{
    BasicMeanderConfig, MeanderShape, MeanderSettings, MeanderStyle, MeanderType, MeanderedLine,
    LENGTH_UNCONSTRAINED, DEFAULT_LENGTH_TOLERANCE,
};
use proptest::prelude::*;

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

fn cfg(spacing: i32, clearance: i32) -> BasicMeanderConfig {
    let s = MeanderSettings { spacing, ..Default::default() };
    BasicMeanderConfig { settings: s, clearance }
}

// ---------------------------------------------------------------------------
// MEANDER_SETTINGS defaults & target setters
// ---------------------------------------------------------------------------

#[test]
fn settings_defaults() {
    let s = MeanderSettings::default();
    // From MEANDER_SETTINGS::MEANDER_SETTINGS().
    assert_eq!(s.min_amplitude, 200_000);
    assert_eq!(s.max_amplitude, 1_000_000);
    assert_eq!(s.spacing, 600_000);
    assert_eq!(s.step, 50_000);
    assert_eq!(s.corner_radius_percentage, 80);
    assert_eq!(s.corner_style, MeanderStyle::Round);
}

#[test]
fn set_target_length_constrained() {
    let mut s = MeanderSettings::default();
    s.set_target_length(10_000_000);
    assert_eq!(s.target_length.opt(), 10_000_000);
    assert_eq!(s.target_length.min(), 10_000_000 - DEFAULT_LENGTH_TOLERANCE);
    assert_eq!(s.target_length.max(), 10_000_000 + DEFAULT_LENGTH_TOLERANCE);
}

#[test]
fn set_target_length_unconstrained() {
    let mut s = MeanderSettings::default();
    s.set_target_length(LENGTH_UNCONSTRAINED);
    assert_eq!(s.target_length.min(), 0);
    assert_eq!(s.target_length.max(), LENGTH_UNCONSTRAINED);
}

// ---------------------------------------------------------------------------
// spacing()
// ---------------------------------------------------------------------------

#[test]
fn spacing_single_uses_max_of_width_clearance_and_setting() {
    // spacing() = max(W + C, settings.spacing)
    // W=100000, C=200000 -> W+C=300000 < setting 600000 -> 600000.
    let c = cfg(600_000, 200_000);
    let m = MeanderShape::new(&c, 100_000, false);
    assert_eq!(m.spacing(), 600_000);

    // When W+C exceeds the setting, that wins.
    let c2 = cfg(100_000, 200_000);
    let m2 = MeanderShape::new(&c2, 100_000, false);
    assert_eq!(m2.spacing(), 300_000); // 100000 + 200000
}

#[test]
fn spacing_dual_adds_baseline_offset() {
    // dual: sp = W + C + 2*|offset|; then max with setting.
    let c = cfg(100_000, 0);
    let mut m = MeanderShape::new(&c, 100_000, true);
    m.set_baseline_offset(50_000);
    // 100000 + 0 + 2*50000 = 200000 > setting 100000.
    assert_eq!(m.spacing(), 200_000);
}

// ---------------------------------------------------------------------------
// MinAmplitude()
// ---------------------------------------------------------------------------

#[test]
fn min_amplitude_round_style() {
    // Round: minAmplitude = max(settings.minAmplitude, |offset| + width).
    let c = cfg(600_000, 0); // settings.min_amplitude = 200000 default
    let mut m = MeanderShape::new(&c, 100_000, false);
    m.set_baseline_offset(0);
    // max(200000, 0 + 100000) = 200000.
    assert_eq!(m.min_amplitude(), 200_000);

    // With a large width the width term wins.
    let m2 = MeanderShape::new(&c, 300_000, false);
    // max(200000, 0 + 300000) = 300000.
    assert_eq!(m2.min_amplitude(), 300_000);
}

// ---------------------------------------------------------------------------
// cornerRadius()
// ---------------------------------------------------------------------------

#[test]
fn corner_radius_zero_when_amplitude_zero() {
    let c = cfg(600_000, 0);
    let m = MeanderShape::new(&c, 100_000, false);
    // amplitude defaults to 0.
    assert_eq!(m.corner_radius(), 0);
}

#[test]
fn corner_radius_clamped_to_optimum() {
    // Round, offset 0, width 100000, spacing 600000, pct 80.
    //   minCr = W/2 = 50000
    //   maxCr1 = (amp + 0)/2,  maxCr2 = spacing/2 = 300000
    //   optCr = spacing*80/200 = 240000
    // Choose amplitude large enough that maxCr1 >= optCr (amp >= 480000) so the
    // clamp returns optCr.
    let c = cfg(600_000, 0);
    let mut m = MeanderShape::new(&c, 100_000, false);
    m.resize(600_000); // amplitude = max(600000, minAmpl)
    assert_eq!(m.corner_radius(), 240_000);
}

// ---------------------------------------------------------------------------
// genMeanderShape -> a fitted MT_SINGLE meander has length > baseline
// ---------------------------------------------------------------------------

#[test]
fn single_meander_lengthens_the_line() {
    // Fit a single meander on a long horizontal base; its CLine should be
    // longer than the straight baseline it spans.
    let c = cfg(600_000, 0);
    let mut m = MeanderShape::new(&c, 100_000, false);
    let base = Seg::new(v(0, 0), v(10_000_000, 0));

    let mut accept = |_: &MeanderShape| true;
    let ok = m.fit(MeanderType::Single, base, v(0, 0), false, &mut accept);
    assert!(ok, "single meander should fit on a 10mm base");

    let meander_len = m.current_length();
    let baseline_len = m.baseline_length() as i64;
    assert!(
        meander_len > baseline_len,
        "meander length {meander_len} should exceed baseline {baseline_len}"
    );
}

#[test]
fn resize_increases_length_monotonically() {
    // For an MT_SINGLE shape, larger amplitude -> longer CLine (the meander
    // "reaches" further out and back).
    let c = cfg(600_000, 0);
    let mut m = MeanderShape::new(&c, 100_000, false);
    let base = Seg::new(v(0, 0), v(10_000_000, 0));
    let mut accept = |_: &MeanderShape| true;
    assert!(m.fit(MeanderType::Single, base, v(0, 0), false, &mut accept));

    let min_ampl = m.min_amplitude();

    m.resize(min_ampl);
    let l_small = m.current_length();

    m.resize(min_ampl + 400_000);
    let l_large = m.current_length();

    assert!(
        l_large > l_small,
        "larger amplitude {l_large} should give longer line than {l_small}"
    );
}

#[test]
fn min_tunable_length_uses_min_amplitude() {
    let c = cfg(600_000, 0);
    let mut m = MeanderShape::new(&c, 100_000, false);
    let base = Seg::new(v(0, 0), v(10_000_000, 0));
    let mut accept = |_: &MeanderShape| true;
    assert!(m.fit(MeanderType::Single, base, v(0, 0), false, &mut accept));

    let min_len = m.min_tunable_length();
    // The min tunable length is positive and at least the baseline length.
    assert!(min_len > 0);
    assert!(min_len >= m.baseline_length() as i64);
}

// ---------------------------------------------------------------------------
// MEANDERED_LINE: meander_segment produces corners + meanders covering a base
// ---------------------------------------------------------------------------

#[test]
fn meandered_line_covers_base() {
    let c = cfg(600_000, 0);
    let mut line = MeanderedLine::new(&c, false);
    line.set_width(100_000);

    let base = Seg::new(v(0, 0), v(20_000_000, 0));
    let mut accept = |_: &MeanderShape| true;
    line.meander_segment(base, false, 0, &mut accept);

    // Should have at least the start corner, some meanders, and the end corner.
    assert!(line.meanders().len() >= 3, "got {} elements", line.meanders().len());

    // First and last entries are corners (MT_CORNER).
    assert_eq!(line.meanders()[0].type_, MeanderType::Corner);
    assert_eq!(line.meanders().last().unwrap().type_, MeanderType::Corner);

    // At least one real meander (non-corner, non-empty) was placed.
    assert!(line
        .meanders()
        .iter()
        .any(|m| !matches!(m.type_, MeanderType::Corner | MeanderType::Empty)));
}

// ---------------------------------------------------------------------------
// Property: meander current length is monotone non-decreasing in amplitude.
// ---------------------------------------------------------------------------

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn prop_length_monotone_in_amplitude(
        extra in 0i32..600_000,
        width in 50_000i32..200_000,
    ) {
        let c = cfg(600_000, 0);
        let mut m = MeanderShape::new(&c, width, false);
        let base = Seg::new(v(0, 0), v(15_000_000, 0));
        let mut accept = |_: &MeanderShape| true;
        prop_assume!(m.fit(MeanderType::Single, base, v(0, 0), false, &mut accept));

        let min_ampl = m.min_amplitude();

        m.resize(min_ampl);
        let l0 = m.current_length();

        m.resize(min_ampl + extra);
        let l1 = m.current_length();

        // Non-decreasing: a larger amplitude never shortens the meander.
        prop_assert!(l1 >= l0, "l1 {l1} < l0 {l0} (extra {extra})");
    }
}
