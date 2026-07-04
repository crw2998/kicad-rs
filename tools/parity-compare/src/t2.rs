//! T2 perceptual tier (docs/gui-plan.md §1): AA on. Reports
//! (a) `image-compare` hybrid RGB similarity (MSSIM on the structure channel
//!     + RMS on color, see image-compare's hybrid mode),
//! (b) the AA-aware mismatch ratio (pixelmatch algorithm, src/pixelmatch.rs),
//! (c) mean/max per-pixel perceived-luma delta (pixelmatch YIQ luma, 0..255).
//!
//! There is no built-in pass bar: thresholds come from the noise-floor study
//! via a thresholds JSON file (`--thresholds` + `--class`).

use std::collections::BTreeMap;
use std::path::Path;

use image::{DynamicImage, RgbaImage};
use serde::{Deserialize, Serialize};

use crate::pixelmatch::{luma_at, pixelmatch};
use crate::{DiffClass, ToolError};

/// Options for a T2 comparison.
#[derive(Debug, Clone)]
pub struct T2Options {
    /// pixelmatch YIQ threshold (0..1), default 0.1 (pixelmatch default).
    pub pm_threshold: f64,
}

impl Default for T2Options {
    fn default() -> Self {
        Self {
            pm_threshold: crate::pixelmatch::DEFAULT_THRESHOLD,
        }
    }
}

/// Pass bar for one scenario class, derived from the M0 noise-floor study.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ClassThresholds {
    /// Minimum acceptable hybrid RGB similarity (0..1).
    pub min_similarity: f64,
    /// Maximum acceptable AA-aware mismatch, in PERCENT of pixels.
    pub max_aa_mismatch_pct: f64,
}

/// thresholds.json: a flat map of scenario class -> pass bar.
pub type ThresholdsFile = BTreeMap<String, ClassThresholds>;

/// Load and parse a thresholds JSON file.
pub fn load_thresholds(path: &Path) -> Result<ThresholdsFile, ToolError> {
    let text = std::fs::read_to_string(path).map_err(|source| ToolError::FileRead {
        path: path.display().to_string(),
        source,
    })?;
    serde_json::from_str(&text).map_err(|source| ToolError::Json {
        path: path.display().to_string(),
        source,
    })
}

/// Full T2 outcome. `classes` feeds the heatmap and is not serialized.
#[derive(Debug)]
pub struct T2Outcome {
    pub width: u32,
    pub height: u32,
    pub total_pixels: u64,
    /// image-compare `rgb_hybrid_compare` score (1.0 = identical).
    pub similarity: f64,
    /// AA-aware mismatching pixels (pixelmatch, AA excluded).
    pub aa_mismatch_count: u64,
    /// Fraction (0..1) of AA-aware mismatching pixels.
    pub aa_mismatch_ratio: f64,
    /// Pixels that differed but were classified as anti-aliasing (excused).
    pub aa_flagged_count: u64,
    /// Mean per-pixel |luma delta| (0..255 scale).
    pub luma_diff_mean: f64,
    /// Max per-pixel |luma delta| (0..255 scale).
    pub luma_diff_max: f64,
    /// Per-pixel classification for the heatmap (`Allowed` = anti-aliased).
    pub classes: Vec<DiffClass>,
}

impl T2Outcome {
    /// AA-aware mismatch as a percentage, the unit thresholds are stated in.
    pub fn aa_mismatch_pct(&self) -> f64 {
        self.aa_mismatch_ratio * 100.0
    }

    /// Evaluate against a class pass bar.
    pub fn evaluate(&self, thresholds: &ClassThresholds) -> bool {
        self.similarity >= thresholds.min_similarity
            && self.aa_mismatch_pct() <= thresholds.max_aa_mismatch_pct
    }
}

/// Run the perceptual compare. Precondition (checked): identical dimensions.
pub fn t2_compare(
    ref_img: &RgbaImage,
    test_img: &RgbaImage,
    opts: &T2Options,
) -> Result<T2Outcome, ToolError> {
    assert_eq!(
        ref_img.dimensions(),
        test_img.dimensions(),
        "t2_compare requires same-sized images"
    );
    let (width, height) = ref_img.dimensions();
    let n = (width as usize) * (height as usize);

    // (a) hybrid RGB similarity (MSSIM-based; image-compare hybrid mode).
    let ref_rgb = DynamicImage::ImageRgba8(ref_img.clone()).to_rgb8();
    let test_rgb = DynamicImage::ImageRgba8(test_img.clone()).to_rgb8();
    let similarity = image_compare::rgb_hybrid_compare(&ref_rgb, &test_rgb)
        .map_err(|e| ToolError::Compare(e.to_string()))?
        .score;

    // (b) AA-aware mismatch ratio (pixelmatch).
    let pm = pixelmatch(ref_img, test_img, opts.pm_threshold);

    // (c) mean/max perceived-luma delta.
    let rd = ref_img.as_raw();
    let td = test_img.as_raw();
    let mut sum = 0.0f64;
    let mut max = 0.0f64;
    for i in 0..n {
        let d = (luma_at(rd, i * 4) - luma_at(td, i * 4)).abs();
        sum += d;
        if d > max {
            max = d;
        }
    }
    let luma_diff_mean = if n == 0 { 0.0 } else { sum / n as f64 };

    Ok(T2Outcome {
        width,
        height,
        total_pixels: n as u64,
        similarity,
        aa_mismatch_count: pm.mismatch_count,
        aa_mismatch_ratio: if n == 0 {
            0.0
        } else {
            pm.mismatch_count as f64 / n as f64
        },
        aa_flagged_count: pm.aa_count,
        luma_diff_mean,
        luma_diff_max: max,
        classes: pm.classes,
    })
}
