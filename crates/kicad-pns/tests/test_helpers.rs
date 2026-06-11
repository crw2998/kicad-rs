//! Tests for `pns_helpers.rs` (`GetSnappedStartPoint`).

use kicad_math::{Seg, ShapeArc, Vector2I};
use kicad_pns::pns_arc::Arc;
use kicad_pns::{get_snapped_start_point, NetHandle, PickedStartItem, Segment};

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

#[test]
fn snaps_to_nearest_point_on_segment() {
    let seg = Segment::new(Seg::new(v(0, 0), v(1_000_000, 0)), Some(NetHandle(1)));
    // A point above the middle snaps straight down to the segment.
    let snapped = get_snapped_start_point(PickedStartItem::Segment(&seg), v(400_000, 50_000));
    assert_eq!(snapped, v(400_000, 0));
}

#[test]
fn snaps_to_nearer_arc_anchor() {
    // Build an arc and confirm the snap picks whichever endpoint is closer.
    let shape = ShapeArc::from_three_points(v(0, 0), v(300_000, 700_000), v(1_000_000, 1_000_000), 50000);
    let arc = Arc::new(shape, Some(NetHandle(1)));
    let a0 = arc.anchor(0);
    let a1 = arc.anchor(1);

    // A query right next to anchor 0 returns anchor 0.
    let near0 = a0 + v(1000, 1000);
    assert_eq!(get_snapped_start_point(PickedStartItem::Arc(&arc), near0), a0);

    // A query right next to anchor 1 returns anchor 1.
    let near1 = a1 + v(-1000, -1000);
    assert_eq!(get_snapped_start_point(PickedStartItem::Arc(&arc), near1), a1);
}
