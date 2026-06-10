//! Shared test fixtures and helpers, ported from
//! `qa/tests/libs/kimath/geometry/fixtures_geometry.h` and
//! `qa/tests/libs/kimath/geometry/geom_test_utils.h`.

#![allow(dead_code)]

use kicad_math::seg::Seg;
use kicad_math::shape_arc::ShapeArc;
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::vector2d::Vector2I;
use kicad_math::ARC_HIGH_DEF;

pub fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

/// `GEOM_TEST::IsOutlineValid`
pub fn is_outline_valid(chain: &ShapeLineChain) -> bool {
    let mut prev_arc_idx: i32 = -1;
    let mut tested_arcs: std::collections::BTreeSet<i32> = std::collections::BTreeSet::new();

    if chain.point_count() > 0 && !chain.is_closed() && chain.is_shared_pt(0) {
        return false; // can't have first point being shared on an open chain
    }

    for i in 0..chain.point_count() {
        let arc_idx = chain.arc_index(i);

        if arc_idx >= 0 {
            // Point on arc; make sure it collides with the arc shape and we
            // haven't previously seen the same arc index
            if prev_arc_idx != arc_idx && tested_arcs.contains(&arc_idx) {
                return false; // we've already seen this arc before, not contiguous
            }

            if !chain.arc(arc_idx as usize).collide_point(
                chain.cpoint(i),
                ShapeArc::default_accuracy_for_pcb(),
                None,
                None,
            ) {
                return false;
            }

            tested_arcs.insert(arc_idx);
        }

        if prev_arc_idx != arc_idx {
            // we have changed arc shapes, run a few extra tests
            if prev_arc_idx >= 0 {
                // prev point on arc, test that the last arc point on the chain
                // matches the end point of the arc
                let mut point_to_test = chain.cpoint(i);

                if !chain.is_shared_pt(i) {
                    point_to_test = chain.cpoint(i - 1);
                }

                let last_arc = chain.arc(prev_arc_idx as usize);

                if last_arc.get_p1() != point_to_test {
                    return false;
                }
            }

            if arc_idx >= 0 {
                // new arc, test that the start point of the arc matches the
                // point on the chain
                let point_to_test = chain.cpoint(i);
                let current_arc = chain.arc(arc_idx as usize);

                if current_arc.get_p0() != point_to_test {
                    return false;
                }
            }
        }

        prev_arc_idx = arc_idx;
    }

    true
}

/// `GEOM_TEST::IsPolySetValid`
pub fn is_poly_set_valid(set: &ShapePolySet) -> bool {
    for i in 0..set.outline_count() {
        if !is_outline_valid(set.outline(i)) {
            return false;
        }

        for j in 0..set.hole_count(i) {
            if !is_outline_valid(set.hole(i, j)) {
                return false;
            }
        }
    }

    true
}

/// `KI_TEST::CommonTestData` from `fixtures_geometry.h`.
pub struct CommonTestData {
    pub empty_poly_set: ShapePolySet,
    pub unique_vertex_poly_set: ShapePolySet,
    pub solid_poly_set: ShapePolySet,
    pub holey_poly_set: ShapePolySet,
    /// Causes arc wraparound when reloading from Clipper (issue 9670)
    pub curved_poly_wrap_round: ShapePolySet,
    /// Polygon with a single outline + multiple holes; holes and outline contain arcs
    pub holey_curved_poly_single: ShapePolySet,
    /// Polygon with multiple outlines + multiple holes containing arcs
    pub holey_curved_poly_multi: ShapePolySet,
    /// Intersects with the above two polysets
    pub holey_curved_poly_inter: ShapePolySet,

    pub unique_points: Vec<Vector2I>,
    pub holey_points: Vec<Vector2I>,
    pub holey_segments: Vec<Seg>,
}

impl Default for CommonTestData {
    fn default() -> Self {
        Self::new()
    }
}

impl CommonTestData {
    pub fn new() -> Self {
        let unique_points = vec![v(100, 50)];

        let holey_points = vec![
            // Square
            v(100, 100),
            v(0, 100),
            v(0, 0),
            v(100, 0),
            // Pentagon
            v(10, 10),
            v(10, 20),
            v(15, 15),
            v(20, 20),
            v(20, 10),
            // Triangle
            v(40, 10),
            v(40, 20),
            v(60, 10),
        ];

        let mut holey_segments = Vec::new();

        // Square segments
        for i in 0..4 {
            holey_segments.push(Seg::new(holey_points[i], holey_points[(i + 1) % 4]));
        }

        // Pentagon segments
        for i in 4..9 {
            holey_segments.push(Seg::new(
                holey_points[i],
                holey_points[if i + 1 == 9 { 4 } else { i + 1 }],
            ));
        }

        // Triangle segments
        for i in 9..12 {
            holey_segments.push(Seg::new(
                holey_points[i],
                holey_points[if i + 1 == 12 { 9 } else { i + 1 }],
            ));
        }

        // Create a polygon set with a unique vertex
        let mut poly_line = ShapeLineChain::new();
        poly_line.append(unique_points[0]);
        poly_line.set_closed(true);

        let mut unique_vertex_poly_set = ShapePolySet::new();
        unique_vertex_poly_set.add_outline(&poly_line);

        // Create a polygon set without holes
        let mut solid_poly_set = ShapePolySet::new();
        solid_poly_set.new_outline();
        solid_poly_set.new_outline();
        solid_poly_set.new_outline();

        // Create a polygon set with holes
        let mut poly_line = ShapeLineChain::new();

        for p in holey_points.iter().take(4) {
            poly_line.append(*p);
        }

        poly_line.set_closed(true);

        let mut holey_poly_set = ShapePolySet::new();
        holey_poly_set.add_outline(&poly_line);

        // Adds a new hole (a pentagon)
        let mut hole = ShapeLineChain::new();
        for p in holey_points.iter().take(9).skip(4) {
            hole.append(*p);
        }

        hole.set_closed(true);
        holey_poly_set.add_hole(&hole, -1);

        // Adds a new hole (a triangle)
        let mut hole = ShapeLineChain::new();
        for p in holey_points.iter().take(12).skip(9) {
            hole.append(*p);
        }

        hole.set_closed(true);
        holey_poly_set.add_hole(&hole, -1);

        // GENERATE CURVED POLYGON THAT CAUSES WRAPAROUND
        let mut wrap_line = ShapeLineChain::new();
        wrap_line.append_arc_with_accuracy(
            &ShapeArc::from_three_points(
                v(-4300000, -6950000),
                v(2000000, 0),
                v(-4300000, 6950000),
                0,
            ),
            ARC_HIGH_DEF,
        );
        wrap_line.append_arc_with_accuracy(
            &ShapeArc::from_three_points(
                v(-4300000, 2200000),
                v(-2700000, 0),
                v(-4300000, -2200000),
                0,
            ),
            ARC_HIGH_DEF,
        );
        wrap_line.set_closed(true);

        let mut curved_poly_wrap_round = ShapePolySet::new();
        curved_poly_wrap_round.add_outline(&wrap_line);

        // GENERATE CURVED POLYGON WITH HOLES
        let arc = |s: (i32, i32), m: (i32, i32), e: (i32, i32)| {
            ShapeArc::from_three_points(v(s.0, s.1), v(m.0, m.1), v(e.0, e.1), 0)
        };

        // First shape:
        let mut oline0 = ShapeLineChain::new();
        oline0.append(v(244000, 180000));
        oline0.append_arc_with_accuracy(
            &arc((582000, 232000), (614000, 354000), (450000, 436000)),
            ARC_HIGH_DEF,
        );
        oline0.append_arc_with_accuracy(
            &arc((450000, 436000), (310000, 480000), (502000, 614000)),
            ARC_HIGH_DEF,
        );
        oline0.append(v(872000, 202000));
        oline0.set_closed(true);

        let mut holey_curved_poly_single = ShapePolySet::new();
        holey_curved_poly_single.add_outline(&oline0);

        let mut o0h1 = ShapeLineChain::new();
        o0h1.append(v(370000, 482000));
        o0h1.append_arc_with_accuracy(
            &arc((342000, 576000), (436000, 552000), (474000, 622000)),
            ARC_HIGH_DEF,
        );
        o0h1.append_arc_with_accuracy(
            &arc((474000, 622000), (534000, 520000), (518000, 470000)),
            ARC_HIGH_DEF,
        );
        o0h1.set_closed(true);
        holey_curved_poly_single.add_hole(&o0h1, -1);

        let mut o0h2 = ShapeLineChain::new();
        o0h2.append_arc_with_accuracy(
            &arc((680000, 286000), (728000, 306000), (760000, 258000)),
            ARC_HIGH_DEF,
        );
        o0h2.append_arc_with_accuracy(
            &arc((760000, 258000), (746000, 222000), (686000, 260000)),
            ARC_HIGH_DEF,
        );
        o0h2.set_closed(true);
        holey_curved_poly_single.add_hole(&o0h2, -1);

        let mut holey_curved_poly_multi = holey_curved_poly_single.clone();

        // Second shape:
        let mut oline1 = ShapeLineChain::new();
        oline1.append(v(640000, 840000));
        oline1.append_arc_with_accuracy(
            &arc((829000, 959000), (990000, 736000), (951000, 461000)),
            ARC_HIGH_DEF,
        );
        oline1.append_arc_with_accuracy(
            &arc((951000, 461000), (600000, 572000), (620000, 726000)),
            ARC_HIGH_DEF,
        );
        oline1.set_closed(true);
        holey_curved_poly_multi.add_outline(&oline1);

        let mut o1h1 = ShapeLineChain::new();
        o1h1.append(v(670000, 482000));
        o1h1.append_arc_with_accuracy(
            &arc((642000, 576000), (736000, 652000), (774000, 622000)),
            ARC_HIGH_DEF,
        );
        o1h1.append_arc_with_accuracy(
            &arc((774000, 622000), (834000, 520000), (818000, 470000)),
            ARC_HIGH_DEF,
        );
        o1h1.set_closed(true);
        holey_curved_poly_multi.add_hole(&o1h1, -1);

        let mut o1h2 = ShapeLineChain::new();
        o1h2.append_arc_with_accuracy(
            &arc((680000, 286000), (728000, 306000), (760000, 258000)),
            ARC_HIGH_DEF,
        );
        o1h2.append_arc_with_accuracy(
            &arc((760000, 258000), (746000, 222000), (686000, 260000)),
            ARC_HIGH_DEF,
        );
        o1h2.set_closed(true);
        holey_curved_poly_multi.add_hole(&o1h2, -1);

        // Intersecting shape:
        let mut oline2 = ShapeLineChain::new();
        oline2.append(v(340000, 540000));
        oline2.append_arc_with_accuracy(
            &arc((629000, 659000), (790000, 436000), (751000, 161000)),
            ARC_HIGH_DEF,
        );
        oline2.append_arc_with_accuracy(
            &arc((651000, 161000), (300000, 272000), (320000, 426000)),
            ARC_HIGH_DEF,
        );
        oline2.set_closed(true);

        let mut holey_curved_poly_inter = ShapePolySet::new();
        holey_curved_poly_inter.add_outline(&oline2);

        let mut o2h2 = ShapeLineChain::new();
        o2h2.append_arc_with_accuracy(
            &arc((680000, 486000), (728000, 506000), (760000, 458000)),
            ARC_HIGH_DEF,
        );
        o2h2.append_arc_with_accuracy(
            &arc((760000, 458000), (746000, 422000), (686000, 460000)),
            ARC_HIGH_DEF,
        );
        o2h2.set_closed(true);
        holey_curved_poly_inter.add_hole(&o2h2, -1);

        CommonTestData {
            empty_poly_set: ShapePolySet::new(),
            unique_vertex_poly_set,
            solid_poly_set,
            holey_poly_set,
            curved_poly_wrap_round,
            holey_curved_poly_single,
            holey_curved_poly_multi,
            holey_curved_poly_inter,
            unique_points,
            holey_points,
            holey_segments,
        }
    }
}
