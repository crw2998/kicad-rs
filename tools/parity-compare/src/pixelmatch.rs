//! Hand-port of Mapbox `pixelmatch` — the anti-aliasing-aware pixel diff.
//!
//! Provenance: <https://github.com/mapbox/pixelmatch> `index.js` @ v5.3.0
//! (ISC license). The same algorithm underlies the `dify` crate; we port it
//! here instead of depending on `dify` because dify's library target pulls
//! in its CLI dependencies (anyhow, colored, getopts). The anti-aliasing
//! detector implements V. Vysniauskas, "Anti-aliased pixel and intensity
//! slope detector" (2009); the color metric is the YIQ distance from
//! Y. Kotsarenko & F. Ramos, "Measuring perceived color difference using
//! YIQ NTSC transmission color space in mobile applications" (2010).
//!
//! The port keeps the JS control flow 1:1 (including the `else if` min/max
//! update chain and the image-border "free zero sibling" bonus) so results
//! stay comparable with pixelmatch/dify output.

use image::RgbaImage;

use crate::DiffClass;

/// pixelmatch's default `threshold` option.
pub const DEFAULT_THRESHOLD: f64 = 0.1;

/// Maximum possible YIQ delta (pixelmatch: `35215`), used to scale the
/// user-facing 0..1 threshold.
const MAX_YIQ_DELTA: f64 = 35215.0;

/// Result of an AA-aware diff. `classes` is row-major, `width * height`.
#[derive(Debug)]
pub struct PixelmatchResult {
    /// Pixels that differ beyond the threshold and are NOT anti-aliasing.
    pub mismatch_count: u64,
    /// Pixels that differ beyond the threshold but were classified as
    /// anti-aliasing artifacts (excused, like pixelmatch `includeAA: false`).
    pub aa_count: u64,
    /// Per-pixel classification (`Allowed` = anti-aliased).
    pub classes: Vec<DiffClass>,
}

/// AA-aware diff of two same-sized RGBA images.
///
/// Precondition (checked): identical dimensions. Callers in this crate
/// validate dimensions on load and report a comparison failure first.
pub fn pixelmatch(img1: &RgbaImage, img2: &RgbaImage, threshold: f64) -> PixelmatchResult {
    assert_eq!(
        img1.dimensions(),
        img2.dimensions(),
        "pixelmatch requires same-sized images"
    );
    let (w, h) = img1.dimensions();
    let (w, h) = (w as usize, h as usize);
    let a = img1.as_raw();
    let b = img2.as_raw();

    let max_delta = MAX_YIQ_DELTA * threshold * threshold;
    let mut classes = vec![DiffClass::Match; w * h];
    let mut mismatch_count = 0u64;
    let mut aa_count = 0u64;

    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let pos = i * 4;
            // squared YIQ distance between the pixel pair
            let delta = color_delta(a, b, pos, pos, false);
            if delta.abs() > max_delta {
                // check it's not anti-aliasing in either image
                if antialiased(a, x, y, w, h, b) || antialiased(b, x, y, w, h, a) {
                    classes[i] = DiffClass::Allowed;
                    aa_count += 1;
                } else {
                    classes[i] = DiffClass::Mismatch;
                    mismatch_count += 1;
                }
            }
        }
    }

    PixelmatchResult {
        mismatch_count,
        aa_count,
        classes,
    }
}

/// Blend a channel onto a white background (pixelmatch `blend`).
fn blend(c: f64, alpha: f64) -> f64 {
    255.0 + (c - 255.0) * alpha
}

fn rgb2y(r: f64, g: f64, b: f64) -> f64 {
    r * 0.298_895_31 + g * 0.586_622_47 + b * 0.114_482_23
}
fn rgb2i(r: f64, g: f64, b: f64) -> f64 {
    r * 0.595_977_99 - g * 0.274_176_10 - b * 0.321_801_89
}
fn rgb2q(r: f64, g: f64, b: f64) -> f64 {
    r * 0.211_470_17 - g * 0.522_617_11 + b * 0.311_146_94
}

/// Perceived luma (0..255) of the RGBA pixel at byte offset `pos`, alpha
/// blended onto white exactly like pixelmatch's `colorDelta` does.
pub fn luma_at(data: &[u8], pos: usize) -> f64 {
    let (mut r, mut g, mut b, a) = (
        f64::from(data[pos]),
        f64::from(data[pos + 1]),
        f64::from(data[pos + 2]),
        f64::from(data[pos + 3]),
    );
    if a < 255.0 {
        let alpha = a / 255.0;
        r = blend(r, alpha);
        g = blend(g, alpha);
        b = blend(b, alpha);
    }
    rgb2y(r, g, b)
}

/// Squared YIQ color distance between pixel `pos1` of `img1` and pixel
/// `pos2` of `img2`, negative if the first pixel is lighter (pixelmatch
/// `colorDelta`). With `y_only`, returns the plain brightness delta.
fn color_delta(img1: &[u8], img2: &[u8], pos1: usize, pos2: usize, y_only: bool) -> f64 {
    let (mut r1, mut g1, mut b1, mut a1) = (
        f64::from(img1[pos1]),
        f64::from(img1[pos1 + 1]),
        f64::from(img1[pos1 + 2]),
        f64::from(img1[pos1 + 3]),
    );
    let (mut r2, mut g2, mut b2, mut a2) = (
        f64::from(img2[pos2]),
        f64::from(img2[pos2 + 1]),
        f64::from(img2[pos2 + 2]),
        f64::from(img2[pos2 + 3]),
    );

    if a1 == a2 && r1 == r2 && g1 == g2 && b1 == b2 {
        return 0.0;
    }

    if a1 < 255.0 {
        a1 /= 255.0;
        r1 = blend(r1, a1);
        g1 = blend(g1, a1);
        b1 = blend(b1, a1);
    }
    if a2 < 255.0 {
        a2 /= 255.0;
        r2 = blend(r2, a2);
        g2 = blend(g2, a2);
        b2 = blend(b2, a2);
    }

    let y1 = rgb2y(r1, g1, b1);
    let y2 = rgb2y(r2, g2, b2);
    let y = y1 - y2;

    if y_only {
        return y; // brightness difference only
    }

    let i = rgb2i(r1, g1, b1) - rgb2i(r2, g2, b2);
    let q = rgb2q(r1, g1, b1) - rgb2q(r2, g2, b2);
    let delta = 0.5053 * y * y + 0.299 * i * i + 0.1957 * q * q;

    // encode whether the pixel lightens or darkens in the sign
    if y1 > y2 {
        -delta
    } else {
        delta
    }
}

/// Check if a pixel is likely a part of anti-aliasing (pixelmatch
/// `antialiased`).
fn antialiased(img: &[u8], x1: usize, y1: usize, w: usize, h: usize, img2: &[u8]) -> bool {
    let x0 = x1.saturating_sub(1);
    let y0 = y1.saturating_sub(1);
    let x2 = (x1 + 1).min(w - 1);
    let y2 = (y1 + 1).min(h - 1);
    let pos = (y1 * w + x1) * 4;
    let mut zeroes: u32 = u32::from(x1 == x0 || x1 == x2 || y1 == y0 || y1 == y2);
    let mut min = 0.0f64;
    let mut max = 0.0f64;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (0usize, 0usize, 0usize, 0usize);

    // go through 8 adjacent pixels
    for x in x0..=x2 {
        for y in y0..=y2 {
            if x == x1 && y == y1 {
                continue;
            }

            // brightness delta between the center pixel and adjacent one
            let delta = color_delta(img, img, pos, (y * w + x) * 4, true);

            if delta == 0.0 {
                // count the number of equal siblings; more than 2 means
                // it's definitely not anti-aliasing
                zeroes += 1;
                if zeroes > 2 {
                    return false;
                }
            } else if delta < min {
                // remember the darkest pixel
                min = delta;
                min_x = x;
                min_y = y;
            } else if delta > max {
                // remember the brightest pixel
                max = delta;
                max_x = x;
                max_y = y;
            }
        }
    }

    // if there are no both darker and brighter pixels among siblings, it's
    // not anti-aliasing
    if min == 0.0 || max == 0.0 {
        return false;
    }

    // if either the darkest or the brightest pixel has 3+ equal siblings in
    // both images (definitely not anti-aliased), it's anti-aliasing
    (has_many_siblings(img, min_x, min_y, w, h) && has_many_siblings(img2, min_x, min_y, w, h))
        || (has_many_siblings(img, max_x, max_y, w, h)
            && has_many_siblings(img2, max_x, max_y, w, h))
}

/// Check if a pixel has 3+ adjacent pixels of the same color (pixelmatch
/// `hasManySiblings`).
fn has_many_siblings(img: &[u8], x1: usize, y1: usize, w: usize, h: usize) -> bool {
    let x0 = x1.saturating_sub(1);
    let y0 = y1.saturating_sub(1);
    let x2 = (x1 + 1).min(w - 1);
    let y2 = (y1 + 1).min(h - 1);
    let pos = (y1 * w + x1) * 4;
    let mut zeroes: u32 = u32::from(x1 == x0 || x1 == x2 || y1 == y0 || y1 == y2);

    // go through 8 adjacent pixels
    for x in x0..=x2 {
        for y in y0..=y2 {
            if x == x1 && y == y1 {
                continue;
            }
            let pos2 = (y * w + x) * 4;
            if img[pos] == img[pos2]
                && img[pos + 1] == img[pos2 + 1]
                && img[pos + 2] == img[pos2 + 2]
                && img[pos + 3] == img[pos2 + 3]
            {
                zeroes += 1;
            }
            if zeroes > 2 {
                return true;
            }
        }
    }

    false
}
