//! `geom` — the one mm rectangle the whole binary shares. [review A1, A2]
//!
//! Before this module, the same 4-field `{x0,y0,x1,y1}` rectangle was reinvented
//! five times (`Bbox` in render/suggest/partition/place, `Rect` in zone) and the
//! "region" filter was passed around as a bare `(f64,f64,f64,f64)` tuple through
//! main/metrics/autoroute/freeze/zone — with "normalize the corners, then test
//! point-in-rect" hand-written four times. `Rect` unifies all of it:
//!
//!   * `union_point` is the old `Bbox::add` (grow to include a point).
//!   * `contains` is the old hand-rolled, corner-normalized, inclusive
//!     point-in-rect test (regions may be given with flipped corners).
//!   * `overlap_area` is `place`'s axis-aligned intersection area.
//!   * `parse` is `main::parse_area` (the `--area`/`--region x0,y0,x1,y1` form).
//!   * `from_edge_cuts` folds the 3–4 near-identical "Edge.Cuts bbox, fall back
//!     to pads/tracks" board-bbox functions into one shape sweep that handles the
//!     SUPERSET of shapes (crucially keeping `Poly`, which only `place`'s copy
//!     had — so no caller's bbox silently shrinks). [review A2]
//!
//! Coordinates are mm (f64), matching every former rectangle. The fields are
//! public because callers read `x0/y0/x1/y1` directly (viewBox math, grid
//! origin, zone outline, off-board test).

use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};

use crate::load::{die, iu_mm, pad_pos};

/// An axis-aligned mm rectangle. As a *bbox* it is grown from
/// `Rect::empty()` via `union_point`; as a *region* it is parsed/constructed
/// directly and may have flipped corners (`contains` normalizes).
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Rect {
    /// An empty (invalid) bbox: min at +∞, max at −∞, so the first
    /// `union_point` snaps it to that point. Was `Bbox::new`/`Bbox::empty`.
    pub fn empty() -> Self {
        Rect {
            x0: f64::INFINITY,
            y0: f64::INFINITY,
            x1: f64::NEG_INFINITY,
            y1: f64::NEG_INFINITY,
        }
    }

    /// Construct directly from corners (no normalization). Used where the caller
    /// already holds an ordered or to-be-normalized-on-use rectangle.
    pub fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Self {
        Rect { x0, y0, x1, y1 }
    }

    /// Grow the bbox to include `(x,y)`. Was `Bbox::add`.
    pub fn union_point(&mut self, x: f64, y: f64) {
        self.x0 = self.x0.min(x);
        self.y0 = self.y0.min(y);
        self.x1 = self.x1.max(x);
        self.y1 = self.y1.max(y);
    }

    /// Has the bbox seen at least one point (max ≥ min on both axes)? Was
    /// `Bbox::valid`.
    pub fn valid(&self) -> bool {
        self.x1 >= self.x0 && self.y1 >= self.y0
    }

    pub fn width(&self) -> f64 {
        (self.x1 - self.x0).max(0.0)
    }

    pub fn height(&self) -> f64 {
        (self.y1 - self.y0).max(0.0)
    }

    /// A copy with corners sorted so `x0≤x1` and `y0≤y1`. Regions arrive in any
    /// corner order (e.g. `--region 20,8,10,0`); normalize before geometry.
    pub fn normalized(&self) -> Rect {
        Rect {
            x0: self.x0.min(self.x1),
            y0: self.y0.min(self.y1),
            x1: self.x0.max(self.x1),
            y1: self.y0.max(self.y1),
        }
    }

    /// Inclusive point-in-rect, normalizing corners first (regions may be given
    /// flipped). This is the exact predicate the old `pad_in_region`/
    /// `violation_in_region`/`edge_in_region`/`track_in_region` helpers spelled
    /// out by hand. [review A1]
    pub fn contains(&self, x: f64, y: f64) -> bool {
        let n = self.normalized();
        x >= n.x0 && x <= n.x1 && y >= n.y0 && y <= n.y1
    }

    /// Axis-aligned overlap area (mm²) with another rect, 0 if disjoint. Was
    /// `place::Bbox::overlap_area`.
    pub fn overlap_area(&self, o: &Rect) -> f64 {
        let ix = (self.x1.min(o.x1) - self.x0.max(o.x0)).max(0.0);
        let iy = (self.y1.min(o.y1) - self.y0.max(o.y0)).max(0.0);
        ix * iy
    }

    /// Parse `"x0,y0,x1,y1"` (mm) — the `--area`/`--region` argument form. Was
    /// `main::parse_area`; `die`s on the wrong count or a non-number.
    pub fn parse(s: &str) -> Rect {
        let parts: Vec<f64> = s
            .split(',')
            .map(|p| {
                p.trim()
                    .parse::<f64>()
                    .unwrap_or_else(|_| die(&format!("bad rect number: {p} (want x0,y0,x1,y1)")))
            })
            .collect();
        if parts.len() != 4 {
            die("rect needs x0,y0,x1,y1");
        }
        Rect::new(parts[0], parts[1], parts[2], parts[3])
    }

    /// The board's Edge.Cuts bounding box (mm), or `None` when the board carries
    /// no Edge.Cuts drawings (so the caller can apply its own fallback — pads,
    /// tracks, a unit box, or a `die`). Sweeps every Edge.Cuts shape's bounding
    /// points, handling the SUPERSET of shape kinds so no bbox silently shrinks:
    /// segment/rect endpoints, a circle's center±radius, an arc's center + mid,
    /// and — crucially — every `Poly` vertex (only `place`'s old copy did this).
    /// [review A2]
    pub fn from_edge_cuts(board: &Board) -> Option<Rect> {
        use kicad_pcb::PcbLayerId;
        let mut b = Rect::empty();
        let mut found = false;
        for d in &board.drawings {
            if let BoardDrawingItem::Shape(sh) = d {
                if sh.item.layer == PcbLayerId::EdgeCuts {
                    found = true;
                    b.add_shape(&sh.shape);
                }
            }
        }
        if found && b.valid() {
            Some(b)
        } else {
            None
        }
    }

    /// Grow this bbox to include `shape`'s extent. The unified
    /// `add_shape_to_bbox` (formerly copied in suggest/partition/place, with
    /// only `place`'s copy covering `Poly`). [review A2]
    pub fn add_shape(&mut self, s: &kicad_eda::eda_shape::EdaShape) {
        use kicad_eda::eda_shape::ShapeT;
        // `start`/`end` are the geometry for segments/rects/circles/arcs/beziers,
        // but for a POLYGON they are unused sentinels left at (0,0) — the polygon's
        // real extent is its vertices. Unioning them unconditionally dragged every
        // poly-bearing footprint's bbox to board origin (0,0), which `place-check`
        // then read as a huge phantom overlap (an `fp_poly` pin-1 marker on an IC
        // made it appear to collide with everything between it and the origin). So
        // only fold in `start`/`end` for the shapes that actually use them.
        if !matches!(s.shape, ShapeT::Poly) {
            self.union_point(iu_mm(s.start.x), iu_mm(s.start.y));
            self.union_point(iu_mm(s.end.x), iu_mm(s.end.y));
        }
        match s.shape {
            ShapeT::Circle => {
                // start = center, end = a point on the circle → radius.
                let r = ((iu_mm(s.end.x) - iu_mm(s.start.x)).powi(2)
                    + (iu_mm(s.end.y) - iu_mm(s.start.y)).powi(2))
                .sqrt();
                let (cx, cy) = (iu_mm(s.start.x), iu_mm(s.start.y));
                self.union_point(cx - r, cy - r);
                self.union_point(cx + r, cy + r);
            }
            ShapeT::Arc => {
                self.union_point(iu_mm(s.arc_center.x), iu_mm(s.arc_center.y));
                self.union_point(iu_mm(s.arc_mid_data.mid.x), iu_mm(s.arc_mid_data.mid.y));
            }
            ShapeT::Poly => {
                for p in s.poly.iterate_with_holes() {
                    self.union_point(iu_mm(p.x), iu_mm(p.y));
                }
            }
            _ => {}
        }
    }

    /// Grow this bbox to include every pad's CENTER (mm). Shared fallback for the
    /// board-bbox functions that bound bare pad positions (partition/zone) when
    /// there is no Edge.Cuts outline.
    pub fn union_pad_centers(&mut self, board: &Board) {
        for (f, fp) in board.footprints.iter().enumerate() {
            for (p, _) in fp.pads.iter().enumerate() {
                let pos = pad_pos(board, f, p);
                self.union_point(iu_mm(pos.x), iu_mm(pos.y));
            }
        }
    }

    /// Grow this bbox to include every routed track segment's endpoints (mm),
    /// ignoring vias/arcs-as-vias. Shared fallback tail for render/suggest/
    /// partition (which bound pads + tracks when there is no outline).
    pub fn union_track_segments(&mut self, board: &Board) {
        for t in &board.tracks {
            if let TrackItem::Track(tr) = t {
                self.union_point(iu_mm(tr.start.x), iu_mm(tr.start.y));
                self.union_point(iu_mm(tr.end.x), iu_mm(tr.end.y));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_eda::eda_shape::{EdaShape, FillT, ShapeT};
    use kicad_math::vector2d::Vector2I;

    use crate::route::mm_to_iu;

    /// A polygon's bbox must bound its VERTICES only. The parser leaves an
    /// `fp_poly`'s `start`/`end` at the (0,0) sentinel, so unioning them (the old
    /// bug) dragged any poly-bearing footprint's box to board origin — `place-check`
    /// then saw a huge phantom overlap with everything between it and (0,0). The fix
    /// skips `start`/`end` for `Poly`; this pins that the box stays on the polygon.
    #[test]
    fn add_shape_poly_ignores_unused_start_end_sentinel() {
        let mut s = EdaShape::new(ShapeT::Poly, 0, FillT::FilledShape);
        // The unused sentinels the parser leaves on a polygon.
        s.start = Vector2I::new(0, 0);
        s.end = Vector2I::new(0, 0);
        // A small square far from the origin (e.g. an IC's pin-1 marker at (45,50)).
        s.poly.new_outline();
        for (x, y) in [(45.0, 50.0), (47.0, 50.0), (47.0, 52.0), (45.0, 52.0)] {
            s.poly.append(Vector2I::new(mm_to_iu(x), mm_to_iu(y)));
        }

        let mut b = Rect::empty();
        b.add_shape(&s);

        // The box is the polygon, NOT dragged to (0,0).
        assert!(b.x0 >= 44.9 && b.y0 >= 49.9, "bbox {:?} dragged toward origin", b);
        assert!(b.x1 <= 47.1 && b.y1 <= 52.1, "bbox {:?} overshoots polygon", b);
    }

    /// A segment, by contrast, IS defined by `start`/`end`; those must still count.
    #[test]
    fn add_shape_segment_uses_start_end() {
        let mut s = EdaShape::new(ShapeT::Segment, 0, FillT::NoFill);
        s.start = Vector2I::new(mm_to_iu(10.0), mm_to_iu(20.0));
        s.end = Vector2I::new(mm_to_iu(30.0), mm_to_iu(5.0));
        let mut b = Rect::empty();
        b.add_shape(&s);
        assert!((b.x0 - 10.0).abs() < 1e-6 && (b.y0 - 5.0).abs() < 1e-6);
        assert!((b.x1 - 30.0).abs() < 1e-6 && (b.y1 - 20.0).abs() < 1e-6);
    }
}
