//! Property tests for teardrop outline generation.
//!
//! Builds a synthetic board with a single round via and a track entering it,
//! then asserts algebraic invariants over randomized parameters:
//!
//! - the outline is a non-degenerate polygon anchored on the track,
//! - it stays within the configured max-length / max-width envelope,
//! - regeneration is deterministic.
//!
//! A symmetric configuration (track through the via centre) yields a
//! left/right-symmetric outline.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_math::Vector2I;
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::padstack::{PadShape, ALL_LAYERS};
use kicad_pcb::pcb_track::{PcbTrack, PcbVia};
use kicad_teardrop::{GeneratedTeardrop, TeardropManager};
use proptest::prelude::*;

const NET: i32 = 1;

/// Build a board with one through via at the origin and a horizontal track
/// entering it from the right along the +x axis.
#[allow(clippy::too_many_arguments, clippy::field_reassign_with_default)]
fn build_board(
    via_diameter: i32,
    track_width: i32,
    track_len: i32,
    curved: bool,
    max_len: i32,
    max_width: i32,
    best_len_ratio: f64,
    best_width_ratio: f64,
) -> Board {
    let mut board = Board::default();

    // Via at origin.
    let mut via = PcbVia::default();
    via.track.connected.net_code = NET;
    via.padstack.copper_layer_mut(ALL_LAYERS).shape.shape = PadShape::Circle;
    via.padstack.copper_layer_mut(ALL_LAYERS).shape.size = Vector2I::new(via_diameter, via_diameter);

    let mut tdp = via.track.connected.teardrop_params.clone();
    tdp.enabled = true;
    tdp.curved_edges = curved;
    tdp.td_max_len = max_len;
    tdp.td_max_width = max_width;
    tdp.best_length_ratio = best_len_ratio;
    tdp.best_width_ratio = best_width_ratio;
    tdp.allow_use_two_tracks = false;
    tdp.td_on_pads_in_zones = true; // skip the zone check
    via.track.connected.teardrop_params = tdp;

    // Track from inside the via outward along +x. (start defaults to (0,0),
    // which is inside the via.)
    let mut track = PcbTrack::default();
    track.end = Vector2I::new(track_len, 0); // outside the via
    track.width = track_width;
    track.item.layer = PcbLayerId::FCu;
    track.connected.net_code = NET;

    board.tracks.push(TrackItem::Via(Box::new(via)));
    board.tracks.push(TrackItem::Track(track));
    board
}

fn gen(board: &Board) -> Vec<GeneratedTeardrop> {
    TeardropManager::new(board).generate_all()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Outline is a valid polygon, anchored on the track, within the length /
    /// width envelope of the via and the max constraints.
    #[test]
    fn outline_bounded_and_anchored(
        via_mm in 0.6f64..3.0,
        track_ratio in 0.1f64..0.7,
        curved in any::<bool>(),
    ) {
        let via_d = PCB_IU_SCALE.mm_to_iu(via_mm);
        let track_w = ((via_d as f64) * track_ratio) as i32;
        let track_len = via_d * 3;
        let max_len = PCB_IU_SCALE.mm_to_iu(1.0);
        let max_width = PCB_IU_SCALE.mm_to_iu(2.0);

        let board = build_board(via_d, track_w, track_len, curved, max_len, max_width, 0.5, 1.0);
        let tds = gen(&board);

        // The track entering the via must yield exactly one teardrop.
        prop_assert_eq!(tds.len(), 1);
        let td = &tds[0];
        prop_assert!(td.outline.len() >= 3);

        // All vertices lie between the via centre (x≈0) and the track end,
        // with a small tolerance for the offset/rounding.
        let tol = PCB_IU_SCALE.mm_to_iu(0.01);
        let min_x = -via_d / 2 - tol;
        let max_x = track_len + tol;
        for p in &td.outline {
            prop_assert!(p.x >= min_x, "vertex x={} below {}", p.x, min_x);
            prop_assert!(p.x <= max_x, "vertex x={} above {}", p.x, max_x);
        }

        // Width envelope: the y-extent cannot exceed max_width (plus tolerance).
        let (mut ymin, mut ymax) = (i32::MAX, i32::MIN);
        for p in &td.outline {
            ymin = ymin.min(p.y);
            ymax = ymax.max(p.y);
        }
        let height = ymax - ymin;
        prop_assert!(
            height <= max_width + tol,
            "teardrop height {} exceeds max_width {}",
            height, max_width
        );

        // Length envelope: x-extent of the teardrop body cannot exceed max_len
        // plus the via radius (the body reaches behind the via centre).
        let (mut xmin, mut xmax) = (i32::MAX, i32::MIN);
        for p in &td.outline {
            xmin = xmin.min(p.x);
            xmax = xmax.max(p.x);
        }
        let length = xmax - xmin;
        prop_assert!(
            length <= max_len + via_d + tol,
            "teardrop length {} exceeds max_len+via {}",
            length, max_len + via_d
        );
    }

    /// Regeneration is deterministic.
    #[test]
    fn deterministic(
        via_mm in 0.6f64..3.0,
        curved in any::<bool>(),
    ) {
        let via_d = PCB_IU_SCALE.mm_to_iu(via_mm);
        let track_w = via_d / 4;
        let board = build_board(
            via_d, track_w, via_d * 3, curved,
            PCB_IU_SCALE.mm_to_iu(1.0), PCB_IU_SCALE.mm_to_iu(2.0), 0.5, 1.0,
        );
        let a = gen(&board);
        let b = gen(&board);
        prop_assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(b.iter()) {
            prop_assert_eq!(&x.outline, &y.outline);
            prop_assert_eq!(x.uuid, y.uuid);
        }
    }
}

/// A track passing through the via centre along the x-axis produces an outline
/// that is symmetric about the x-axis (y -> -y maps the vertex set to itself,
/// within rounding tolerance).
#[test]
fn symmetric_config_is_symmetric() {
    let via_d = PCB_IU_SCALE.mm_to_iu(2.0);
    let track_w = via_d / 4;
    // Straight teardrop: the 5-point A,B,C,D,E outline is exactly symmetric
    // about the track axis. (Curved teardrops flatten each side's Bezier
    // independently and so are only symmetric up to the flattening, which the
    // corpus differential covers.)
    let board = build_board(
        via_d,
        track_w,
        via_d * 3,
        false,
        PCB_IU_SCALE.mm_to_iu(1.0),
        PCB_IU_SCALE.mm_to_iu(2.0),
        0.5,
        1.0,
    );
    let tds = gen(&board);
    assert_eq!(tds.len(), 1);
    let outline = &tds[0].outline;

    // For each vertex, there is a mirrored (x, -y) vertex within tolerance.
    let tol2 = (PCB_IU_SCALE.mm_to_iu(0.002) as i64).pow(2);
    for p in outline {
        let mirror = Vector2I::new(p.x, -p.y);
        let found = outline.iter().any(|q| {
            let dx = (q.x - mirror.x) as i64;
            let dy = (q.y - mirror.y) as i64;
            dx * dx + dy * dy <= tol2
        });
        assert!(found, "no mirror for vertex ({}, {})", p.x, p.y);
    }
}
