//! T1 strict tier (docs/gui-plan.md §1): AA off on both sides, per-channel
//! exact compare, with an edge mask built from the REFERENCE image so
//! rasterizer boundary rounding is tolerated but interior (fill) mismatches
//! never are.

use image::RgbaImage;
use serde::Serialize;

use crate::DiffClass;

/// Options for a T1 comparison.
#[derive(Debug, Clone)]
pub struct T1Options {
    /// A pixel mismatches if any RGB channel differs by more than this
    /// (default 0 = exact). Alpha is ignored (canvas screenshots are opaque).
    pub channel_tol: u8,
    /// Pass bar for the overall mismatch ratio, in PERCENT (default 0.05,
    /// i.e. 0.05% of pixels, per the gui-plan T1 definition).
    pub max_mismatch_pct: f64,
    /// How many pixels to dilate the reference edge mask by (default 1).
    pub edge_dilate: u32,
}

impl Default for T1Options {
    fn default() -> Self {
        Self {
            channel_tol: 0,
            max_mismatch_pct: 0.05,
            edge_dilate: 1,
        }
    }
}

/// Bounding box + size of one connected mismatch cluster (8-connectivity).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Cluster {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    /// Number of mismatched pixels in the cluster.
    pub pixels: u64,
}

/// Full T1 outcome. `classes` feeds the heatmap and is not serialized.
#[derive(Debug)]
pub struct T1Outcome {
    pub width: u32,
    pub height: u32,
    pub total_pixels: u64,
    pub mismatch_count: u64,
    /// Fraction (0..1) of mismatched pixels.
    pub mismatch_ratio: f64,
    /// Mismatches outside the dilated reference edge mask — always fatal.
    pub interior_mismatch_count: u64,
    /// Mismatches inside the dilated reference edge mask (excused).
    pub edge_allowed_mismatch_count: u64,
    /// The 10 largest mismatch clusters, biggest first.
    pub worst_clusters: Vec<Cluster>,
    pub pass: bool,
    /// Per-pixel classification for the heatmap (`Allowed` = in edge mask).
    pub classes: Vec<DiffClass>,
}

/// Run the strict compare. Precondition (checked): identical dimensions —
/// the caller turns a dimension mismatch into a comparison failure first.
pub fn t1_compare(ref_img: &RgbaImage, test_img: &RgbaImage, opts: &T1Options) -> T1Outcome {
    assert_eq!(
        ref_img.dimensions(),
        test_img.dimensions(),
        "t1_compare requires same-sized images"
    );
    let (width, height) = ref_img.dimensions();
    let (w, h) = (width as usize, height as usize);
    let n = w * h;
    let rd = ref_img.as_raw();
    let td = test_img.as_raw();

    // 1. Per-channel mismatch bitmap (RGB only, exact within channel_tol).
    let mut mismatch = vec![false; n];
    let mut mismatch_count = 0u64;
    for (i, m) in mismatch.iter_mut().enumerate() {
        let p = i * 4;
        if rd[p].abs_diff(td[p]) > opts.channel_tol
            || rd[p + 1].abs_diff(td[p + 1]) > opts.channel_tol
            || rd[p + 2].abs_diff(td[p + 2]) > opts.channel_tol
        {
            *m = true;
            mismatch_count += 1;
        }
    }

    // 2. Edge mask from the REFERENCE: a pixel is "edge" if its (clipped)
    //    3x3 neighborhood is not uniform, i.e. any neighbor differs from it
    //    in RGB. Note this inherently covers a 1-px halo around color
    //    boundaries (the neighbors of a boundary pixel are non-uniform too).
    let mut edge = edge_mask(rd, w, h);

    // 3. Dilate by edge_dilate px (iterated 3x3 max filter).
    for _ in 0..opts.edge_dilate {
        edge = dilate(&edge, w, h);
    }

    // 4. Classify mismatches against the mask.
    let mut classes = vec![DiffClass::Match; n];
    let mut interior_mismatch_count = 0u64;
    let mut edge_allowed_mismatch_count = 0u64;
    for i in 0..n {
        if !mismatch[i] {
            continue;
        }
        if edge[i] {
            classes[i] = DiffClass::Allowed;
            edge_allowed_mismatch_count += 1;
        } else {
            classes[i] = DiffClass::Mismatch;
            interior_mismatch_count += 1;
        }
    }

    // 5. Worst clusters (all mismatches, allowed or not — the spatial
    //    structure is what iteration agents want to see).
    let worst_clusters = worst_clusters(&mismatch, w, h, 10);

    let total_pixels = n as u64;
    let mismatch_ratio = if n == 0 {
        0.0
    } else {
        mismatch_count as f64 / total_pixels as f64
    };
    let pass =
        mismatch_ratio * 100.0 <= opts.max_mismatch_pct && interior_mismatch_count == 0;

    T1Outcome {
        width,
        height,
        total_pixels,
        mismatch_count,
        mismatch_ratio,
        interior_mismatch_count,
        edge_allowed_mismatch_count,
        worst_clusters,
        pass,
        classes,
    }
}

/// Edge mask: true where the 3x3 neighborhood (clipped at borders) is not
/// RGB-uniform. Uniform windows are exactly the windows where every pixel
/// equals the center, so the check reduces to "any neighbor differs".
fn edge_mask(rd: &[u8], w: usize, h: usize) -> Vec<bool> {
    let mut edge = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let ci = y * w + x;
            let cp = ci * 4;
            'window: for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let np = (ny * w + nx) * 4;
                    if rd[np] != rd[cp] || rd[np + 1] != rd[cp + 1] || rd[np + 2] != rd[cp + 2]
                    {
                        edge[ci] = true;
                        break 'window;
                    }
                }
            }
        }
    }
    edge
}

/// One 8-neighbor binary dilation step.
fn dilate(mask: &[bool], w: usize, h: usize) -> Vec<bool> {
    let mut out = mask.to_vec();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if mask[i] {
                continue;
            }
            'window: for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    if mask[ny * w + nx] {
                        out[i] = true;
                        break 'window;
                    }
                }
            }
        }
    }
    out
}

/// Connected components (8-connectivity) of the mismatch bitmap; the `top`
/// largest, biggest first (ties broken by top-left position for determinism).
fn worst_clusters(mismatch: &[bool], w: usize, h: usize, top: usize) -> Vec<Cluster> {
    let mut visited = vec![false; w * h];
    let mut clusters: Vec<Cluster> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();

    for start in 0..w * h {
        if !mismatch[start] || visited[start] {
            continue;
        }
        visited[start] = true;
        stack.push(start);
        let (mut min_x, mut min_y) = (start % w, start / w);
        let (mut max_x, mut max_y) = (min_x, min_y);
        let mut pixels = 0u64;
        while let Some(i) = stack.pop() {
            pixels += 1;
            let (x, y) = (i % w, i / w);
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let ni = ny * w + nx;
                    if mismatch[ni] && !visited[ni] {
                        visited[ni] = true;
                        stack.push(ni);
                    }
                }
            }
        }
        clusters.push(Cluster {
            x: min_x as u32,
            y: min_y as u32,
            w: (max_x - min_x + 1) as u32,
            h: (max_y - min_y + 1) as u32,
            pixels,
        });
    }

    clusters.sort_by(|a, b| {
        b.pixels
            .cmp(&a.pixels)
            .then(a.y.cmp(&b.y))
            .then(a.x.cmp(&b.x))
    });
    clusters.truncate(top);
    clusters
}
