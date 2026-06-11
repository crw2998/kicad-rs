//! Ported from `pcbnew/router/pns_helpers.h/.cpp` — `PNS::HELPERS`.
//!
//! The three helpers are start-point/segment pickers used by the routing
//! tools to snap the cursor onto board geometry:
//!
//! * [`get_snapped_start_point`] ← `GetSnappedStartPoint` — board-free
//!   (operates on a PNS [`Segment`]/[`Arc`]); ported and tested here.
//! * `PickSegment` — needs `ROUTER::QueryHoverItems` (a world query the
//!   board-iface side wires up) and is deferred with the picker layer.
//! * `SnapToNearestTrack` — operates directly on a kicad-pcb `BOARD`
//!   (`aBoard->Tracks()`); it belongs to the board adapter and is deferred
//!   with `pns_board_iface`.

use kicad_math::Vector2I;

use crate::pns_arc::Arc;
use crate::pns_segment::Segment;

/// One picked start item — either a board segment or arc the cursor landed on.
pub enum PickedStartItem<'a> {
    /// A `PNS::SEGMENT`.
    Segment(&'a Segment),
    /// A `PNS::ARC`.
    Arc(&'a Arc),
}

/// `PNS::HELPERS::GetSnappedStartPoint`.
///
/// For a segment, snap to the nearest point on the segment. For an arc, snap
/// to whichever of the two arc anchors (endpoints) is closer (`<=` ties go to
/// anchor 0, bug-for-bug with the C++ `<=`).
pub fn get_snapped_start_point(start_item: PickedStartItem<'_>, start_point: Vector2I) -> Vector2I {
    match start_item {
        PickedStartItem::Segment(seg) => seg.seg().nearest_point(start_point),
        PickedStartItem::Arc(arc) => {
            let a0 = arc.anchor(0);
            let a1 = arc.anchor(1);
            let d0 = squared_euclidean_norm(a0 - start_point);
            let d1 = squared_euclidean_norm(a1 - start_point);
            if d0 <= d1 {
                a0
            } else {
                a1
            }
        }
    }
}

/// `VECTOR2I::SquaredEuclideanNorm` in `i64`.
fn squared_euclidean_norm(v: Vector2I) -> i64 {
    let x = v.x as i64;
    let y = v.y as i64;
    x * x + y * y
}
