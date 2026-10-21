//! Ported from `qa/tests/libs/kimath/geometry/test_shape_poly_set.cpp` and
//! `test_shape_poly_set_iterator.cpp`.

mod geom_fixtures;

use geom_fixtures::{v, CommonTestData};
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_poly_set::ShapePolySet;

#[test]
fn remove_null_segments() {
    let mut base_set = ShapePolySet::new();

    base_set.new_outline();
    base_set.append_xy(0, 0, -1, -1, true);
    base_set.append_xy(0, 10, -1, -1, true);
    base_set.append_xy(10, 10, -1, -1, true);
    base_set.append_xy(10, 10, -1, -1, true);
    base_set.append_xy(10, 10, -1, -1, true);
    base_set.append_xy(10, 10, -1, -1, true);
    base_set.append_xy(10, 0, -1, -1, true);

    let removed = base_set.remove_null_segments();

    assert_eq!(removed, 3);
    assert_eq!(base_set.vertex_count(-1, -1), 4);

    base_set.delete_polygon(0);

    base_set.new_outline();
    base_set.append_xy(0, 0, -1, -1, true);
    base_set.append_xy(0, 10, -1, -1, true);
    base_set.append_xy(0, 10, -1, -1, true);
    base_set.append_xy(10, 10, -1, -1, true);
    base_set.append_xy(10, 10, -1, -1, true);
    base_set.append_xy(10, 0, -1, -1, true);
    base_set.append_xy(10, 0, -1, -1, true);
    base_set.append_xy(0, 0, -1, -1, true);

    let removed = base_set.remove_null_segments();

    assert_eq!(removed, 4);
    assert_eq!(base_set.vertex_count(-1, -1), 4);
}

#[test]
fn get_neighbour_indexes() {
    let mut base_set = ShapePolySet::new();

    base_set.new_outline();
    base_set.append_xy(0, 0, -1, -1, true);
    base_set.append_xy(0, 10, -1, -1, true);
    base_set.append_xy(10, 10, -1, -1, true);
    base_set.append_xy(10, 0, -1, -1, true);

    // Check we're testing what we think
    assert_eq!(base_set.outline_count(), 1);
    assert_eq!(base_set.full_point_count(), 4);

    assert_eq!(base_set.get_neighbour_indexes(0), Some((3, 1)));
    assert_eq!(base_set.get_neighbour_indexes(1), Some((0, 2)));
    assert_eq!(base_set.get_neighbour_indexes(2), Some((1, 3)));
    assert_eq!(base_set.get_neighbour_indexes(3), Some((2, 0)));
    assert_eq!(base_set.get_neighbour_indexes(4), None);
    assert_eq!(base_set.get_neighbour_indexes(-1), None);
}

#[test]
fn get_neighbour_indexes_multi_outline() {
    let mut base_set = ShapePolySet::new();

    base_set.new_outline();
    base_set.append_xy(0, 0, -1, -1, true);
    base_set.append_xy(0, 10, -1, -1, true);
    base_set.append_xy(10, 10, -1, -1, true);
    base_set.append_xy(10, 0, -1, -1, true);

    base_set.new_outline();
    base_set.append_xy(20, 0, -1, -1, true);
    base_set.append_xy(20, 10, -1, -1, true);
    base_set.append_xy(30, 10, -1, -1, true);
    base_set.append_xy(30, 0, -1, -1, true);

    assert_eq!(base_set.outline_count(), 2);
    assert_eq!(base_set.full_point_count(), 8);

    // Can we still get outline 0?
    assert_eq!(base_set.get_neighbour_indexes(0), Some((3, 1)));
    // End of outline 0
    assert_eq!(base_set.get_neighbour_indexes(3), Some((2, 0)));
    // Check outline 1
    assert_eq!(base_set.get_neighbour_indexes(4), Some((7, 5)));
    // End of outline 1
    assert_eq!(base_set.get_neighbour_indexes(7), Some((6, 4)));
    // Bad indexes
    assert_eq!(base_set.get_neighbour_indexes(8), None);
    assert_eq!(base_set.get_neighbour_indexes(-1), None);
}

// ---------------------------------------------------------------------
// Iterator tests (test_shape_poly_set_iterator.cpp)
// ---------------------------------------------------------------------

struct IteratorFixture {
    common: CommonTestData,
    last_null_segment_poly_set: ShapePolySet,
    first_null_segment_poly_set: ShapePolySet,
    inside_null_segment_poly_set: ShapePolySet,
    null_points: Vec<kicad_math::Vector2I>,
}

impl IteratorFixture {
    fn new() -> Self {
        let null_points = vec![v(100, 100), v(0, 100), v(0, 0)];

        // Create a polygon with its last segment null
        let mut poly_line = ShapeLineChain::new();
        poly_line.append(null_points[0]);
        poly_line.append(null_points[1]);
        poly_line.append(null_points[2]);
        poly_line.append_with_duplication(null_points[2], true);
        poly_line.set_closed(true);

        let mut last_null_segment_poly_set = ShapePolySet::new();
        last_null_segment_poly_set.add_outline(&poly_line);

        // Create a polygon with its first segment null
        let mut poly_line = ShapeLineChain::new();
        poly_line.append(null_points[0]);
        poly_line.append_with_duplication(null_points[0], true);
        poly_line.append(null_points[1]);
        poly_line.append(null_points[2]);
        poly_line.set_closed(true);

        let mut first_null_segment_poly_set = ShapePolySet::new();
        first_null_segment_poly_set.add_outline(&poly_line);

        // Create a polygon with an inside segment null
        let mut poly_line = ShapeLineChain::new();
        poly_line.append(null_points[0]);
        poly_line.append(null_points[1]);
        poly_line.append_with_duplication(null_points[1], true);
        poly_line.append(null_points[2]);
        poly_line.set_closed(true);

        let mut inside_null_segment_poly_set = ShapePolySet::new();
        inside_null_segment_poly_set.add_outline(&poly_line);

        IteratorFixture {
            common: CommonTestData::new(),
            last_null_segment_poly_set,
            first_null_segment_poly_set,
            inside_null_segment_poly_set,
            null_points,
        }
    }
}

#[test]
fn vertex_iterator() {
    let f = IteratorFixture::new();
    let mut vertex_index = 0;

    let mut it = f.common.holey_poly_set.iterate_with_holes();
    while it.valid() {
        assert_eq!(f.common.holey_points[vertex_index], it.get());
        vertex_index += 1;
        it.advance();
    }

    assert_eq!(vertex_index, f.common.holey_points.len());
}

#[test]
fn segment_iterator() {
    let f = IteratorFixture::new();
    let mut segment_index = 0;

    let mut it = f.common.holey_poly_set.iterate_segments_with_holes();
    while let Some((segment, _)) = it.next_seg() {
        assert_eq!(f.common.holey_segments[segment_index].a, segment.a);
        assert_eq!(f.common.holey_segments[segment_index].b, segment.b);
        segment_index += 1;
    }

    assert_eq!(segment_index, f.common.holey_segments.len());
}

#[test]
fn empty_polygon() {
    let f = IteratorFixture::new();

    let mut it = f.common.empty_poly_set.iterate_segments_with_holes();
    assert!(it.next_seg().is_none(), "Empty set is being iterated!");
}

#[test]
fn unique_vertex() {
    let f = IteratorFixture::new();

    let mut it = f.common.unique_vertex_poly_set.iterate_segments_with_holes();

    let (segment, _) = it.next_seg().unwrap();
    assert_eq!(segment.a, f.common.unique_points[0]);
    assert_eq!(segment.b, f.common.unique_points[0]);

    assert!(it.next_seg().is_none());
}

#[test]
fn total_vertices() {
    let f = IteratorFixture::new();

    assert_eq!(f.common.empty_poly_set.total_vertices(), 0);
    assert_eq!(f.common.unique_vertex_poly_set.total_vertices(), 1);
    assert_eq!(f.common.solid_poly_set.total_vertices(), 0);
    assert_eq!(f.common.holey_poly_set.total_vertices(), 12);
}

#[test]
fn iterator_remove_null_segments() {
    let f = IteratorFixture::new();

    let polygon_sets = [
        f.last_null_segment_poly_set.clone(),
        f.first_null_segment_poly_set.clone(),
        f.inside_null_segment_poly_set.clone(),
    ];

    for mut polygon_set in polygon_sets {
        assert_eq!(polygon_set.total_vertices(), 4);
        assert_eq!(polygon_set.remove_null_segments(), 1);
        assert_eq!(polygon_set.total_vertices(), 3);

        assert_eq!(polygon_set.vertex_global(0), f.null_points[0]);
        assert_eq!(polygon_set.vertex_global(1), f.null_points[1]);
        assert_eq!(polygon_set.vertex_global(2), f.null_points[2]);
    }
}

/// A fractured outline of three near-collinear points (a zero-area sliver,
/// stored as a zone fill on the powerbank power board) unfractures to a
/// polygon with no outline at all. `Simplify` used to index that polygon's
/// first outline and panic; it must instead drop it.
#[test]
fn unfracture_zero_area_sliver_does_not_panic() {
    let sliver = || {
        let mut set = ShapePolySet::new();
        set.new_outline();
        set.append_xy(86_437_682, 81_389_310, -1, -1, true);
        set.append_xy(86_426_247, 81_374_972, -1, -1, true);
        set.append_xy(86_426_243, 81_374_966, -1, -1, true);
        set
    };

    let mut set = sliver();
    set.unfracture();
    assert_eq!(set.outline_count(), 0);

    // The zone filler reaches it through the knockout inflate.
    let mut set = sliver();
    set.inflate_with_linked_holes(
        2_500_500,
        kicad_math::shape_poly_set::CornerStrategy::RoundAllCorners,
        5_000,
    );
    assert_eq!(set.outline_count(), 0);

    // A sliver next to a real polygon leaves the real one untouched.
    let mut set = sliver();
    set.new_outline();
    set.append_xy(0, 0, -1, -1, true);
    set.append_xy(1_000_000, 0, -1, -1, true);
    set.append_xy(1_000_000, 1_000_000, -1, -1, true);
    set.append_xy(0, 1_000_000, -1, -1, true);
    set.unfracture();
    assert_eq!(set.outline_count(), 1);
    assert_eq!(set.full_point_count(), 4);
}
