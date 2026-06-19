//! `freeze` — mark board tracks immovable (set their `locked` flag) so the PNS
//! router routes AROUND them instead of shoving them.
//!
//! The fan-out flow routes each spatial cluster in a parallel subagent on its
//! own copy of the board. The shared spine (power/ground) threads through every
//! tile, so a cluster agent's routing could shove the spine's copper — which
//! would silently corrupt the later `merge` (the spine geometry the other
//! agents saw no longer matches). `freeze` is the lane-keeper: before handing a
//! board copy to a cluster agent, lock the spine (`--nets GND,VCC`) or any
//! copper already laid inside a neighbour's tile (`--region`), and PNS leaves it
//! untouched.
//!
//! This works because the PNS world build (`pns_board_iface::sync_track`/
//! `sync_arc`/`sync_via`) marks a locked board track `MK_LOCKED`, and the shove
//! core (`pns_shove::on_colliding_segment`/`on_colliding_arc`) returns
//! `SH_TRY_WALK` for a line with locked segments — so the router walks around it
//! rather than pushing it. Setting the board flag is therefore the whole job.
//!
//! Like the other mutating commands, an in-place write snapshots the board first
//! (so `undo` can restore); `--out` writes a fresh file.

use kicad_pcb::board::{Board, TrackItem};

use serde_json::json;

use crate::geom::Rect;
use crate::load::{die, iu_mm, load};
use crate::route::{snapshot, track_net, write_board};

/// Set a track item's `locked` flag (the field that serializes as
/// `(locked yes)` and that the PNS sync reads to mark the world item
/// `MK_LOCKED`).
pub(crate) fn set_track_locked(t: &mut TrackItem, locked: bool) {
    match t {
        TrackItem::Track(x) => x.item.is_locked = locked,
        TrackItem::Arc(x) => x.track.item.is_locked = locked,
        TrackItem::Via(x) => x.track.item.is_locked = locked,
    }
}

/// The mm endpoints of a track item: (start, end). A via has a single point, so
/// it reports `start == end` (its position twice), which keeps the region test
/// — "all endpoints in-rect" — correct for vias too.
fn track_endpoints(t: &TrackItem) -> ((f64, f64), (f64, f64)) {
    let pt = |p: kicad_math::vector2d::Vector2I| (iu_mm(p.x), iu_mm(p.y));
    match t {
        TrackItem::Track(x) => (pt(x.start), pt(x.end)),
        TrackItem::Arc(x) => (pt(x.track.start), pt(x.track.end)),
        TrackItem::Via(x) => (pt(x.track.start), pt(x.track.start)),
    }
}

/// Is a track item fully inside the (normalized) region rect — BOTH endpoints
/// in-box? Mirrors the autoroute/status edge filter, so a track is frozen only
/// when it lies wholly inside the tile (a track straddling the boundary is left
/// movable, since it is partly some other tile's concern).
fn track_in_region(t: &TrackItem, region: Rect) -> bool {
    let inside = |(x, y): (f64, f64)| region.contains(x, y);
    let (a, b) = track_endpoints(t);
    inside(a) && inside(b)
}

/// Resolve a comma-separated list of net NAMES to the set of net codes on the
/// board, erroring on any name the board does not know (so a typo can't silently
/// freeze nothing). Uses the shared `NetIndex` name→code map. [review A4]
fn net_codes_for(board: &Board, names: &str) -> Vec<i32> {
    let index = crate::netindex::NetIndex::build(board);
    names
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(|name| {
            index
                .code_of_name(name)
                .unwrap_or_else(|| die(&format!("freeze: no net named '{name}'")))
        })
        .collect()
}

/// `freeze` — set `locked = true` on the targeted tracks. Exactly one of `nets`
/// (a comma-separated list of net NAMES) or `region` (x0,y0,x1,y1 mm) selects
/// them: by net, every track carrying one of the named nets; by region, every
/// track lying wholly inside the rect. Snapshots before an in-place write;
/// `--out` redirects.
pub fn freeze(
    board_path: &str,
    nets: Option<&str>,
    region: Option<Rect>,
    thaw: bool,
    out: Option<&str>,
    as_json: bool,
) {
    let mut board = load(board_path);
    // `--thaw` inverts the verb: clear `locked` instead of setting it, so the
    // agent can release a pinned base (e.g. `autoroute`'s lock-as-you-go copper)
    // and reflow it. `lock` is the value written onto every selected track.
    let lock = !thaw;

    // Build the predicate over the chosen selector (exactly one). With `--thaw`
    // and NO selector, release EVERY track (the common "unpin the whole board").
    let (frozen, net_labels): (usize, Vec<String>) = match (nets, region) {
        (Some(names), None) => {
            let codes = net_codes_for(&board, names);
            let labels: Vec<String> =
                names.split(',').map(|n| n.trim().to_string()).collect();
            let mut n = 0;
            for t in board.tracks.iter_mut() {
                if codes.contains(&track_net(t)) {
                    set_track_locked(t, lock);
                    n += 1;
                }
            }
            (n, labels)
        }
        (None, Some(r)) => {
            let mut n = 0;
            for t in board.tracks.iter_mut() {
                if track_in_region(t, r) {
                    set_track_locked(t, lock);
                    n += 1;
                }
            }
            (n, Vec::new())
        }
        (Some(_), Some(_)) => die("freeze: give exactly one of --nets or --region"),
        (None, None) => {
            if thaw {
                let mut n = 0;
                for t in board.tracks.iter_mut() {
                    set_track_locked(t, false);
                    n += 1;
                }
                (n, vec!["<all>".to_string()])
            } else {
                die("freeze needs --nets n1,n2,... or --region x0,y0,x1,y1 (or --thaw to release all)")
            }
        }
    };

    let dest = out.unwrap_or(board_path);
    if out.is_none() {
        snapshot(board_path, "freeze");
    }
    write_board(&board, dest);

    if as_json {
        let mut doc = json!({ "frozen": frozen });
        if let Some(Rect { x0, y0, x1, y1 }) = region {
            doc["region"] = json!([x0, y0, x1, y1]);
        } else {
            doc["nets"] = json!(net_labels);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        let scope = if region.is_some() {
            "region".to_string()
        } else {
            format!("nets {}", net_labels.join(","))
        };
        let word = if frozen == 1 { "track" } else { "tracks" };
        println!("freeze: locked {frozen} {word} ({scope})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_pcb::pcb_track::PcbTrack;
    use kicad_math::vector2d::Vector2I;

    fn mm(v: f64) -> i32 {
        (v * 1_000_000.0) as i32
    }

    fn seg(x0: f64, y0: f64, x1: f64, y1: f64) -> TrackItem {
        let t = PcbTrack {
            start: Vector2I::new(mm(x0), mm(y0)),
            end: Vector2I::new(mm(x1), mm(y1)),
            ..Default::default()
        };
        TrackItem::Track(t)
    }

    /// A track is frozen by `--region` only when BOTH endpoints lie in the rect;
    /// one endpoint outside leaves it movable.
    #[test]
    fn region_freezes_only_fully_inside_tracks() {
        let r = Rect::new(10.0, 0.0, 20.0, 8.0);
        assert!(track_in_region(&seg(12.0, 2.0, 18.0, 6.0), r), "wholly inside");
        assert!(!track_in_region(&seg(8.0, 2.0, 18.0, 6.0), r), "one end x<10 outside");
        assert!(!track_in_region(&seg(12.0, 2.0, 18.0, 9.0), r), "one end y>8 outside");
        // Boundary inclusive.
        assert!(track_in_region(&seg(10.0, 0.0, 20.0, 8.0), r));
    }

    /// `set_track_locked` flips the `is_locked` flag the serializer emits as
    /// `(locked yes)` and the PNS sync reads.
    #[test]
    fn set_track_locked_toggles_flag() {
        let mut t = seg(0.0, 0.0, 1.0, 0.0);
        assert!(matches!(&t, TrackItem::Track(x) if !x.item.is_locked));
        set_track_locked(&mut t, true);
        assert!(matches!(&t, TrackItem::Track(x) if x.item.is_locked));
    }
}
