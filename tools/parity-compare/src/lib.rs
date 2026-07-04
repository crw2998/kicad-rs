//! M0 image-comparison library for the GUI-parity rig.
//!
//! Spec: `docs/gui-plan.md` §1 "Parity metric tiers". The binary
//! (`src/main.rs`) exposes three subcommands (`t1`, `t2`, `batch`); the
//! comparison logic lives here so it is unit-testable.

#![forbid(unsafe_code)]

pub mod batch;
pub mod heatmap;
pub mod pixelmatch;
pub mod report;
pub mod t1;
pub mod t2;

use std::path::Path;

use image::RgbaImage;

/// Per-pixel classification shared by both tiers, consumed by the heatmap.
///
/// - `t1`: `Allowed` = mismatch inside the dilated reference edge mask,
///   `Mismatch` = interior mismatch (always fatal).
/// - `t2`: `Allowed` = pixel classified as anti-aliasing by the pixelmatch
///   detector (not counted), `Mismatch` = AA-aware mismatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffClass {
    /// Pixel matches within tolerance.
    Match,
    /// Pixel differs but is excused (edge mask / anti-aliasing).
    Allowed,
    /// Pixel differs and counts against the comparison.
    Mismatch,
}

/// Errors from the comparison tool. Kept deliberately flat: the binary maps
/// every `ToolError` to exit code 2 (usage / IO / bad input), while
/// comparison *failures* are ordinary results mapped to exit code 1.
#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("failed to read image '{path}': {source}")]
    ImageRead {
        path: String,
        #[source]
        source: image::ImageError,
    },
    #[error("failed to write image '{path}': {source}")]
    ImageWrite {
        path: String,
        #[source]
        source: image::ImageError,
    },
    #[error("failed to read '{path}': {source}")]
    FileRead {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to write '{path}': {source}")]
    FileWrite {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse JSON in '{path}': {source}")]
    Json {
        path: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("scenario class '{class}' not found in thresholds file '{path}'")]
    UnknownClass { class: String, path: String },
    #[error("image-compare error: {0}")]
    Compare(String),
    #[error("{0}")]
    Usage(String),
}

/// Load a PNG (any color type) as RGBA8.
pub fn load_rgba(path: &Path) -> Result<RgbaImage, ToolError> {
    let img = image::open(path).map_err(|source| ToolError::ImageRead {
        path: path.display().to_string(),
        source,
    })?;
    Ok(img.to_rgba8())
}
