//! Synthetic-fixture tests for the comparison library (no committed image
//! files; every fixture is generated in the test).

use image::{imageops, Rgba, RgbaImage};
use parity_compare::heatmap::{triptych_width, write_triptych};
use parity_compare::pixelmatch::pixelmatch;
use parity_compare::t1::{t1_compare, T1Options};
use parity_compare::t2::{t2_compare, ClassThresholds, T2Options};
use parity_compare::DiffClass;

const WHITE: Rgba<u8> = Rgba([255, 255, 255, 255]);
const BLACK: Rgba<u8> = Rgba([0, 0, 0, 255]);

fn solid(w: u32, h: u32, c: Rgba<u8>) -> RgbaImage {
    RgbaImage::from_pixel(w, h, c)
}

/// Draw the diagonal y = x, shifted right by `x_shift`.
fn draw_diagonal(img: &mut RgbaImage, x_shift: u32, color: Rgba<u8>) {
    let (w, h) = img.dimensions();
    for d in 0..h {
        let x = d + x_shift;
        if x < w {
            img.put_pixel(x, d, color);
        }
    }
}

/// Flat white board with a 2-px black frame: has edges (the frame) but a
/// guaranteed-flat interior, for interior-mismatch fixtures.
fn framed(w: u32, h: u32) -> RgbaImage {
    let mut img = solid(w, h, WHITE);
    for x in 0..w {
        for y in [0, 1, h - 2, h - 1] {
            img.put_pixel(x, y, BLACK);
        }
    }
    for y in 0..h {
        for x in [0, 1, w - 2, w - 1] {
            img.put_pixel(x, y, BLACK);
        }
    }
    img
}

/// A busy but deterministic test pattern (edges in many directions).
fn pattern(w: u32, h: u32) -> RgbaImage {
    let mut img = solid(w, h, WHITE);
    for y in 0..h {
        for x in 0..w {
            // Deterministic pseudo-structure: nested rectangles + stripes.
            let stripe = (x / 7 + y / 5) % 3 == 0;
            let ring = {
                let dx = i64::from(x) - i64::from(w) / 2;
                let dy = i64::from(y) - i64::from(h) / 2;
                let r2 = dx * dx + dy * dy;
                (1000..2500).contains(&r2)
            };
            if stripe {
                img.put_pixel(x, y, Rgba([40, 80, 200, 255]));
            }
            if ring {
                img.put_pixel(x, y, Rgba([200, 30, 30, 255]));
            }
        }
    }
    img
}

// ---------------------------------------------------------------- t1 tests

#[test]
fn t1_identical_images_pass() {
    let img = pattern(96, 96);
    let out = t1_compare(&img, &img, &T1Options::default());
    assert!(out.pass);
    assert_eq!(out.mismatch_count, 0);
    assert_eq!(out.interior_mismatch_count, 0);
    assert!(out.worst_clusters.is_empty());
}

/// Spec note (COVERAGE.md deviation entry): the task sheet's example was a
/// 1-px-shifted diagonal line failing at --edge-dilate 0. With the spec'd
/// edge-mask definition ("3x3 neighborhood not uniform") the UNDILATED mask
/// already includes a 1-px halo around every color boundary, so a 1-px
/// shift is edge-allowed even at dilate 0 — that halo is exactly the
/// "rasterizer boundary rounding" T1 exists to excuse. On top of that, for
/// a DIAGONAL line an axis shift of k px is only ceil(k/2) chebyshev steps
/// from the line (you can step diagonally), so the raw mask (distance <= 1)
/// covers shifts of 1 AND 2, and dilate 1 (distance <= 2) covers shifts up
/// to 4. The dilate parameter is therefore exercised by a 3-px shift
/// (distance 2): inside the 1-dilated mask, outside the raw mask.
#[test]
fn t1_shifted_diagonal_edge_dilate_discrimination() {
    let mut ref_img = solid(128, 128, WHITE);
    draw_diagonal(&mut ref_img, 0, BLACK);
    let lenient = T1Options {
        max_mismatch_pct: 100.0, // isolate the interior-mismatch criterion
        ..T1Options::default()
    };
    let shifted = |k: u32| {
        let mut img = solid(128, 128, WHITE);
        draw_diagonal(&mut img, k, BLACK);
        img
    };
    let dilate = |d: u32| T1Options {
        edge_dilate: d,
        ..lenient.clone()
    };

    // 1-px shift: passes with edge-dilate 1; at dilate 0 it is still
    // edge-allowed (inherent 1-px mask halo).
    let out = t1_compare(&ref_img, &shifted(1), &dilate(1));
    assert!(out.pass, "1-px shift must pass at edge-dilate 1");
    let out = t1_compare(&ref_img, &shifted(1), &dilate(0));
    assert!(out.pass, "1-px shift is edge-allowed even at dilate 0");

    // 2-px shift: chebyshev distance 1 from a diagonal — still in the raw
    // mask (documents the diagonal-metric quirk).
    let out = t1_compare(&ref_img, &shifted(2), &dilate(0));
    assert!(out.pass, "2-px diagonal shift is chebyshev distance 1");

    // 3-px shift (distance 2): passes at dilate 1, fails at dilate 0 with
    // interior mismatches.
    let out = t1_compare(&ref_img, &shifted(3), &dilate(1));
    assert!(out.pass, "3-px shift must pass at edge-dilate 1");
    assert_eq!(out.interior_mismatch_count, 0);
    let out = t1_compare(&ref_img, &shifted(3), &dilate(0));
    assert!(!out.pass, "3-px shift must fail at edge-dilate 0");
    assert!(out.interior_mismatch_count > 0);
}

/// Even a huge --max-mismatch-pct never excuses interior mismatches: a
/// recolored block in a flat (edge-free) region must fail on the
/// interior-mismatch counter alone.
#[test]
fn t1_recolored_interior_block_fails_regardless_of_ratio() {
    let ref_img = framed(128, 128);
    let mut test_img = ref_img.clone();
    // 20x20 block in the guaranteed-flat interior, well clear of the frame.
    let (bx, by, bs) = (54u32, 54u32, 20u32);
    for y in by..by + bs {
        for x in bx..bx + bs {
            assert_eq!(
                ref_img.get_pixel(x, y),
                &WHITE,
                "fixture invariant: block region must be flat"
            );
            test_img.put_pixel(x, y, Rgba([250, 250, 250, 255])); // subtle recolor
        }
    }
    let opts = T1Options {
        max_mismatch_pct: 100.0, // ratio can never fail this run
        edge_dilate: 1,
        channel_tol: 0,
    };
    let out = t1_compare(&ref_img, &test_img, &opts);
    assert!(!out.pass, "interior mismatch must fail regardless of ratio");
    assert_eq!(out.interior_mismatch_count, u64::from(bs * bs));
    // The worst cluster is exactly the block.
    let top = &out.worst_clusters[0];
    assert_eq!((top.x, top.y, top.w, top.h), (bx, by, bs, bs));
    assert_eq!(top.pixels, u64::from(bs * bs));
}

#[test]
fn t1_channel_tol_excuses_small_deltas() {
    let ref_img = pattern(64, 64);
    let mut test_img = ref_img.clone();
    for p in test_img.pixels_mut() {
        p[0] = p[0].saturating_add(3); // +3 on red everywhere
    }
    let out = t1_compare(&ref_img, &test_img, &T1Options::default());
    assert!(!out.pass, "delta 3 must mismatch at channel-tol 0");
    let out = t1_compare(
        &ref_img,
        &test_img,
        &T1Options {
            channel_tol: 5,
            ..T1Options::default()
        },
    );
    assert!(out.pass, "delta 3 must match at channel-tol 5");
    assert_eq!(out.mismatch_count, 0);
}

#[test]
fn t1_ratio_gate_fails_even_edge_allowed_mismatches() {
    let mut ref_img = solid(64, 64, WHITE);
    draw_diagonal(&mut ref_img, 0, BLACK);
    let mut test_img = solid(64, 64, WHITE);
    draw_diagonal(&mut test_img, 1, BLACK);
    // All mismatches are edge-allowed, but the ratio bar is 0.
    let out = t1_compare(
        &ref_img,
        &test_img,
        &T1Options {
            max_mismatch_pct: 0.0,
            ..T1Options::default()
        },
    );
    assert!(!out.pass);
    assert_eq!(out.interior_mismatch_count, 0);
    assert!(out.mismatch_count > 0);
}

// ---------------------------------------------------------------- t2 tests

#[test]
fn t2_blur_scores_lower_similarity_than_identical() {
    let ref_img = pattern(128, 128);
    let blurred: RgbaImage = imageops::blur(&ref_img, 1.5);

    let identical = t2_compare(&ref_img, &ref_img, &T2Options::default()).unwrap();
    let blurry = t2_compare(&ref_img, &blurred, &T2Options::default()).unwrap();

    assert!(identical.similarity > 0.999, "identical similarity ~1.0");
    assert_eq!(identical.aa_mismatch_count, 0);
    assert_eq!(identical.luma_diff_max, 0.0);
    assert!(
        blurry.similarity < identical.similarity,
        "blur must reduce similarity ({} !< {})",
        blurry.similarity,
        identical.similarity
    );
    assert!(blurry.luma_diff_mean > 0.0);
}

#[test]
fn t2_threshold_evaluation() {
    let ref_img = pattern(128, 128);
    let blurred: RgbaImage = imageops::blur(&ref_img, 1.5);
    let strict = ClassThresholds {
        min_similarity: 0.999,
        max_aa_mismatch_pct: 0.0,
    };

    let identical = t2_compare(&ref_img, &ref_img, &T2Options::default()).unwrap();
    assert!(identical.evaluate(&strict));

    let blurry = t2_compare(&ref_img, &blurred, &T2Options::default()).unwrap();
    assert!(!blurry.evaluate(&strict));
}

/// AA-halo pixels along a diagonal must be classified as anti-aliasing
/// (excused), per the pixelmatch detector.
#[test]
fn pixelmatch_classifies_aa_halo_as_allowed() {
    let mut img1 = solid(48, 48, WHITE);
    draw_diagonal(&mut img1, 4, BLACK);
    // img2 = same line + a gray halo hugging it (simulated anti-aliasing).
    let mut img2 = img1.clone();
    draw_diagonal(&mut img2, 5, Rgba([128, 128, 128, 255]));

    let result = pixelmatch(&img1, &img2, 0.1);
    assert!(result.aa_count > 0, "halo pixels must be flagged as AA");
    assert_eq!(
        result.mismatch_count, 0,
        "no non-AA mismatches expected for a pure AA halo"
    );
    assert!(result.classes.contains(&DiffClass::Allowed));
}

// ------------------------------------------------------------ heatmap test

#[test]
fn heatmap_triptych_has_expected_geometry_and_colors() {
    let ref_img = framed(64, 64);
    let mut test_img = ref_img.clone();
    // one interior mismatch in the guaranteed-flat center
    let (mx, my) = (32u32, 30u32);
    assert_eq!(ref_img.get_pixel(mx, my), &WHITE);
    test_img.put_pixel(mx, my, Rgba([0, 255, 0, 255]));

    let out = t1_compare(&ref_img, &test_img, &T1Options::default());
    assert!(!out.pass);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("triptych.png");
    write_triptych(&path, &ref_img, &test_img, &out.classes).unwrap();

    let trip = image::open(&path).unwrap().to_rgb8();
    assert_eq!(trip.dimensions(), (triptych_width(64), 64));
    // The interior mismatch is red in the third panel.
    let x_overlay = 2 * (64 + 4) + mx;
    assert_eq!(trip.get_pixel(x_overlay, my), &image::Rgb([255, 40, 40]));
}

// --------------------------------------------------------- property tests

mod properties {
    use super::*;
    use proptest::prelude::*;

    fn arb_image(w: u32, h: u32) -> impl Strategy<Value = RgbaImage> {
        proptest::collection::vec(any::<u8>(), (w * h * 3) as usize).prop_map(move |bytes| {
            let mut img = RgbaImage::new(w, h);
            for (i, p) in img.pixels_mut().enumerate() {
                *p = Rgba([bytes[i * 3], bytes[i * 3 + 1], bytes[i * 3 + 2], 255]);
            }
            img
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(16))]

        /// Reflexivity: every image strictly matches itself.
        #[test]
        fn t1_self_compare_always_passes(img in arb_image(24, 24)) {
            let out = t1_compare(&img, &img, &T1Options::default());
            prop_assert!(out.pass);
            prop_assert_eq!(out.mismatch_count, 0);
        }

        /// pixelmatch reflexivity: no mismatches, no AA flags.
        #[test]
        fn pixelmatch_self_compare_is_clean(img in arb_image(24, 24)) {
            let result = pixelmatch(&img, &img, 0.1);
            prop_assert_eq!(result.mismatch_count, 0);
            prop_assert_eq!(result.aa_count, 0);
        }

        /// Widening the edge dilation can only excuse more pixels.
        #[test]
        fn t1_dilation_is_monotone(img in arb_image(24, 24), other in arb_image(24, 24)) {
            let d0 = t1_compare(&img, &other, &T1Options { edge_dilate: 0, ..T1Options::default() });
            let d1 = t1_compare(&img, &other, &T1Options { edge_dilate: 1, ..T1Options::default() });
            prop_assert!(d1.interior_mismatch_count <= d0.interior_mismatch_count);
            prop_assert_eq!(d0.mismatch_count, d1.mismatch_count);
        }
    }
}
