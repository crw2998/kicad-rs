//! Regression test for the i_overlay 7.0.0 fragmentation-split defect that
//! made `ShapePolySet::boolean_subtract` hang/OOM (and, once termination was
//! guarded, produce a wrong difference) on issue7325 zone-fill operands.
//!
//! The fixture is the exact operand pair of the fatal op, captured from
//! refilling `qa/data/pcbnew/issue7325.kicad_pcb` zone 3 on B.Cu (the
//! in-progress fill minus its clearance knockouts; 347 contours, ~18.5k
//! vertices). The operand size matters: i_overlay only takes the buggy
//! fragmentation path for inputs above 16,000 segments, which is why this
//! test keeps the full operands instead of a reduced version (a 16-point
//! reduction lives in `third_party/i_overlay/tests/fragment_tests.rs`, where
//! the `Frag` strategy can be forced explicitly).
//!
//! Root cause (fixed in the vendored `third_party/i_overlay`, see the
//! workspace `[patch.crates-io]` and `crates/kicad-math/COVERAGE.md` for the
//! upstreamable diff):
//! 1. the fragment split solver dropped the split marks of *partial collinear
//!    overlaps* whose endpoints fall in different grid columns, leaving
//!    exactly-coincident unsplit segments;
//! 2. the inconsistent winding counts computed from those segments made the
//!    boolean-rule filter select open "whisker" chains ending in degree-1
//!    nodes;
//! 3. the contour walk entered a whisker, got stranded, and
//!    `GraphUtil::find_nearest_link_to`'s fallback returned link index 0 — an
//!    arbitrary, unrelated link — so the walk bounced between two nodes
//!    forever, growing the contour `Vec` to ~2 GB.
//!
//! The vendored patch fixes the fragment split (1) and, as defence in depth,
//! prunes dangling links before extraction and aborts stranded walks instead
//! of looping (3).
//!
//! Expected result values come from KiCad 9.0.2's Clipper2 (`pcbnew` python
//! bindings) on the same operands, which i_overlay's (correct) list and tree
//! strategies reproduce exactly.
//!
//! The fixture format is one `RULE <op>` line, then `S <n>` / `C <n>` contour
//! headers (subject / clip) followed by `n` lines of `x y` vertices — exactly
//! the contours `boolean_op_binary` feeds to i_overlay (outlines CCW-oriented,
//! holes CW, as produced by `convert_to_clipper2`).

use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::vector2d::Vector2I;

fn load_operands(text: &str) -> (ShapePolySet, ShapePolySet) {
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("RULE Difference"), "fixture header");

    let mut subject = ShapePolySet::new();
    let mut clip = ShapePolySet::new();

    while let Some(header) = lines.next() {
        let header = header.trim();
        if header.is_empty() {
            continue;
        }
        let mut it = header.split_whitespace();
        let tag = it.next().expect("contour tag");
        let count: usize = it.next().expect("point count").parse().expect("point count");

        let mut points = Vec::with_capacity(count);
        for _ in 0..count {
            let line = lines.next().expect("point line");
            let mut c = line.split_whitespace();
            let x: i32 = c.next().expect("x").parse().expect("x");
            let y: i32 = c.next().expect("y").parse().expect("y");
            points.push(Vector2I::new(x, y));
        }

        let chain = ShapeLineChain::from_points(&points, true);
        let set = match tag {
            "S" => &mut subject,
            "C" => &mut clip,
            other => panic!("bad contour tag {other:?}"),
        };

        // The dump stores contours already oriented the way
        // `convert_to_clipper2` emits them: outlines with non-negative signed
        // area, holes negative. Re-adding them under the same classification
        // round-trips the exact vertex sequences into the boolean backend.
        if chain.area(false) >= 0.0 {
            set.add_outline(&chain);
        } else {
            set.add_hole(&chain, -1);
        }
    }

    (subject, clip)
}

/// Before the fix this test never terminated (it OOM-aborted once the contour
/// Vec hit the container's memory limit); with only a termination guard it
/// produced a 12%-too-large difference (missing clearance knockouts). With the
/// full fix the subtraction must complete and match the Clipper2 reference.
#[test]
fn issue7325_zone3_bcu_subtract_matches_clipper2() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/geom_fixtures/issue7325_zone3_bcu_subtract.txt"
    ))
    .expect("fixture file");

    let (subject, clip) = load_operands(&text);
    let subject_area = subject.area();
    assert!(subject_area > 0.0);

    let mut result = ShapePolySet::new();
    result.boolean_subtract_of(&subject, &clip);

    // Clipper2 reference (pcbnew 9.0.2 python, same operands):
    //   net area 6.195451e15 nm², 113 contours (outlines + holes).
    // i_overlay's list/tree strategies and the fixed fragmentation strategy
    // all reproduce this exactly. The buggy fragmentation path returned
    // 6.941325e15 nm² over 1307 shattered contours instead.
    let area = result.area();
    assert!(
        (6.19e15..6.20e15).contains(&area),
        "difference area {area:.6e} differs from the Clipper2 reference 6.195451e15"
    );

    let mut contours = 0i64;
    let mut total_points = 0i64;
    for oi in 0..result.outline_count() {
        contours += 1 + i64::from(result.hole_count(oi));
        total_points += i64::from(result.outline(oi).point_count());
        for hi in 0..result.hole_count(oi) {
            total_points += i64::from(result.hole(oi, hi).point_count());
        }
    }
    assert_eq!(contours, 113, "contour count differs from the Clipper2 reference");
    // The defect grew a single contour past 10^8 points.
    let input_points: i64 = text.lines().count() as i64;
    assert!(
        total_points < 4 * input_points,
        "result complexity exploded: {total_points} points from {input_points} input lines"
    );

    // Determinism: re-running the same op yields the identical result.
    let mut again = ShapePolySet::new();
    again.boolean_subtract_of(&subject, &clip);
    assert_eq!(again.outline_count(), result.outline_count());
    assert_eq!(again.area(), result.area());
}
