//! Failure-artifact triptych: `ref | test | diff-overlay`, side by side.
//!
//! The overlay panel is the reference image collapsed to dim grayscale so
//! that the classified pixels pop: fatal mismatches are RED, excused
//! mismatches (inside the dilated edge mask for t1, anti-aliasing for t2)
//! are ORANGE. This is the artifact iteration agents look at (gui-plan §1:
//! "every failure artifact (diff heatmap triptych) is written for agent
//! inspection").

use std::path::Path;

use image::{Rgb, RgbImage, RgbaImage};

use crate::pixelmatch::luma_at;
use crate::{DiffClass, ToolError};

/// Width of the separator bars between the three panels.
const SEP: u32 = 4;
const SEP_COLOR: Rgb<u8> = Rgb([90, 90, 90]);
const RED: Rgb<u8> = Rgb([255, 40, 40]);
const ORANGE: Rgb<u8> = Rgb([255, 165, 0]);

/// Compose and write the triptych PNG. `classes` is row-major `w*h` (from
/// [`crate::t1::t1_compare`] or [`crate::t2::t2_compare`]).
pub fn write_triptych(
    path: &Path,
    ref_img: &RgbaImage,
    test_img: &RgbaImage,
    classes: &[DiffClass],
) -> Result<(), ToolError> {
    let (w, h) = ref_img.dimensions();
    let mut out = RgbImage::from_pixel(w * 3 + SEP * 2, h, SEP_COLOR);

    blit_rgb(&mut out, ref_img, 0);
    blit_rgb(&mut out, test_img, w + SEP);

    // Overlay panel: dim grayscale reference + classified pixels.
    let x_off = (w + SEP) * 2;
    let rd = ref_img.as_raw();
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            let px = match classes[i] {
                DiffClass::Match => {
                    // compress luma into 30..=170 so red/orange always pops
                    let g = (30.0 + luma_at(rd, i * 4) * 0.55) as u8;
                    Rgb([g, g, g])
                }
                DiffClass::Allowed => ORANGE,
                DiffClass::Mismatch => RED,
            };
            out.put_pixel(x_off + x, y, px);
        }
    }

    out.save(path).map_err(|source| ToolError::ImageWrite {
        path: path.display().to_string(),
        source,
    })
}

/// Expected triptych width for a `w`-wide input (exposed for tests).
pub fn triptych_width(w: u32) -> u32 {
    w * 3 + SEP * 2
}

fn blit_rgb(out: &mut RgbImage, src: &RgbaImage, x_off: u32) {
    for (x, y, p) in src.enumerate_pixels() {
        out.put_pixel(x_off + x, y, Rgb([p[0], p[1], p[2]]));
    }
}
