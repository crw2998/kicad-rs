//! Differential semantics checks for the i_overlay boolean/offsetting backend
//! (orientation conventions, hole handling, inflate/deflate directions,
//! fracture round-trip, triangulation coverage).

use kicad_math::*;

fn rect_chain(x: i32, y: i32, w: i32, h: i32) -> ShapeLineChain {
    let pts = [
        Vector2I::new(x, y),
        Vector2I::new(x + w, y),
        Vector2I::new(x + w, y + h),
        Vector2I::new(x, y + h),
    ];
    ShapeLineChain::from_points(&pts, true)
}

#[test]
fn union_basic() {
    let mut a = ShapePolySet::from_outline(&rect_chain(0, 0, 100, 100));
    let b = ShapePolySet::from_outline(&rect_chain(50, 0, 100, 100));
    a.boolean_add(&b);
    assert_eq!(a.outline_count(), 1);
    assert_eq!(a.area(), 15000.0);
    // outline orientation: positive shoelace
    assert!(a.outline(0).area(false) > 0.0);
}

#[test]
fn subtract_makes_hole() {
    let mut a = ShapePolySet::from_outline(&rect_chain(0, 0, 100, 100));
    let b = ShapePolySet::from_outline(&rect_chain(25, 25, 50, 50));
    a.boolean_subtract(&b);
    assert_eq!(a.outline_count(), 1);
    assert_eq!(a.hole_count(0), 1);
    assert_eq!(a.area(), 10000.0 - 2500.0);
    assert!(a.outline(0).area(false) > 0.0);
    assert!(a.hole(0, 0).area(false) < 0.0);
}

#[test]
fn island_in_hole() {
    let mut a = ShapePolySet::from_outline(&rect_chain(0, 0, 100, 100));
    let b = ShapePolySet::from_outline(&rect_chain(20, 20, 60, 60));
    a.boolean_subtract(&b);
    let c = ShapePolySet::from_outline(&rect_chain(40, 40, 20, 20));
    a.boolean_add(&c);
    assert_eq!(a.outline_count(), 2);
    assert_eq!(a.area(), 10000.0 - 3600.0 + 400.0);
}

#[test]
fn inflate_grows_shrinks_hole() {
    let mut a = ShapePolySet::from_outline(&rect_chain(0, 0, 1000, 1000));
    a.add_hole(&rect_chain(400, 400, 200, 200).reverse(), -1);
    let area0 = a.area();
    a.inflate(10, CornerStrategy::AllowAcuteCorners, 5, false);
    assert_eq!(a.outline_count(), 1, "outline count after inflate");
    assert_eq!(a.hole_count(0), 1, "hole count after inflate");
    let bb = a.bbox(0);
    eprintln!("bbox after inflate: {:?} area {} -> {}", bb, area0, a.area());
    assert!(a.area() > area0);
    assert_eq!(bb.get_width(), 1020);
    // hole should have shrunk: hole area 200x200 -> 180x180
    assert!((a.hole(0, 0).area(true) - 180.0 * 180.0).abs() < 1.0, "hole area {}", a.hole(0,0).area(true));
}

#[test]
fn deflate_shrinks() {
    let mut a = ShapePolySet::from_outline(&rect_chain(0, 0, 1000, 1000));
    a.deflate(10, CornerStrategy::AllowAcuteCorners, 5);
    assert_eq!(a.outline_count(), 1);
    let bb = a.bbox(0);
    eprintln!("bbox after deflate: {:?}", bb);
    assert_eq!(bb.get_width(), 980);
}

#[test]
fn fracture_unfracture_roundtrip() {
    let mut a = ShapePolySet::from_outline(&rect_chain(0, 0, 100, 100));
    let b = ShapePolySet::from_outline(&rect_chain(25, 25, 50, 50));
    a.boolean_subtract(&b);
    let area0 = a.area();
    a.fracture(true);
    assert_eq!(a.outline_count(), 1);
    assert_eq!(a.hole_count(0), 0);
    assert!((a.area() - area0).abs() < 1e-6);
    a.unfracture();
    assert_eq!(a.outline_count(), 1);
    assert_eq!(a.hole_count(0), 1);
    assert!((a.area() - area0).abs() < 1e-6);
}

#[test]
fn triangulation_covers() {
    let mut a = ShapePolySet::from_outline(&rect_chain(0, 0, 100, 100));
    let b = ShapePolySet::from_outline(&rect_chain(25, 25, 50, 50));
    a.boolean_subtract(&b);
    a.cache_triangulation(false);
    assert!(a.is_triangulation_up_to_date());
    let mut tri_area = 0.0;
    for i in 0..a.triangulated_poly_count() {
        let t = a.triangulated_polygon(i);
        for j in 0..t.get_triangle_count() {
            tri_area += t.triangle_area(j);
        }
    }
    assert!((tri_area - a.area()).abs() < 1e-6, "tri {} vs {}", tri_area, a.area());
}
