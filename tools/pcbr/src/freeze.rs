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
use crate::route::{track_net, write_board};
use crate::state_tag;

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

    // §3.3 — `freeze` with NO selector and NO `--thaw` is a read-only QUERY of
    // the current lock state, not an error: report how many tracks are locked so
    // the agent can ask "what's frozen?" without mutating anything.
    if nets.is_none() && region.is_none() && !thaw {
        report_lock_state(&board, as_json);
        return;
    }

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
        // The no-selector, no-thaw case is handled above as a lock-state query;
        // here `(None, None)` can only mean `--thaw` with no selector → release
        // EVERY track (the common "unpin the whole board").
        (None, None) => {
            let mut n = 0;
            for t in board.tracks.iter_mut() {
                set_track_locked(t, false);
                n += 1;
            }
            (n, vec!["<all>".to_string()])
        }
    };

    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(board_path);
    }
    write_board(&board, dest);
    let op = if thaw { "thaw" } else { "freeze" };
    let minted = in_place.then(|| state_tag::mint(board_path, op, &format!("{frozen} track(s)")));

    // §3.1 — the verb must match the EFFECT: `--thaw` reports thaw/unlock, not
    // "locked" (the contradicting freeze verb confused the agents), and the JSON
    // keys on `thawed`, not `frozen`.
    if as_json {
        let mut doc = if thaw {
            json!({ "thawed": frozen })
        } else {
            json!({ "frozen": frozen })
        };
        if let Some(Rect { x0, y0, x1, y1 }) = region {
            doc["region"] = json!([x0, y0, x1, y1]);
        } else {
            doc["nets"] = json!(net_labels);
        }
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        let scope = if region.is_some() {
            "region".to_string()
        } else {
            format!("nets {}", net_labels.join(","))
        };
        let word = if frozen == 1 { "track" } else { "tracks" };
        let verb = if thaw { "thawed" } else { "locked" };
        println!("freeze: {verb} {frozen} {word} ({scope})");
        if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        }
    }
}

/// §3.3 — report the board's current lock state (read-only): how many tracks
/// carry `(locked yes)`, broken down by item kind. Exit 0 (it's a query).
fn report_lock_state(board: &Board, as_json: bool) {
    let mut locked = 0usize;
    let mut total = 0usize;
    for t in board.tracks.iter() {
        total += 1;
        let is_locked = match t {
            TrackItem::Track(x) => x.item.is_locked,
            TrackItem::Arc(x) => x.track.item.is_locked,
            TrackItem::Via(x) => x.track.item.is_locked,
        };
        if is_locked {
            locked += 1;
        }
    }
    if as_json {
        let doc = json!({ "locked": locked, "tracks": total });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!("freeze: {locked} of {total} track item(s) locked");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_pcb::netinfo::NetinfoItem;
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

    /// A `Track` segment on the given net code.
    fn seg_net(x0: f64, y0: f64, x1: f64, y1: f64, net: i32) -> TrackItem {
        let mut t = PcbTrack {
            start: Vector2I::new(mm(x0), mm(y0)),
            end: Vector2I::new(mm(x1), mm(y1)),
            ..Default::default()
        };
        t.connected.net_code = net;
        TrackItem::Track(t)
    }

    /// A `Via` at (x, y) on the given net code.
    fn via_net(x: f64, y: f64, net: i32) -> TrackItem {
        // A real 0.6/0.3 through via. (`PcbVia::default()` alone is size 0 with an
        // undefined drill, which the board-write guard now refuses to persist —
        // notes.md E1; these tests exercise the lock flags, not via geometry.)
        let v = crate::route::through_via(net, x, y, mm(0.6), mm(0.3));
        TrackItem::Via(Box::new(v))
    }

    /// A board carrying one named net "GND" (code 1) with a segment and a via on
    /// it, written to a temp file so the real `freeze()` (load → mutate → save)
    /// can be exercised end-to-end through serialize/parse round-trips.
    fn write_gnd_board(tag: &str) -> std::path::PathBuf {
        let mut board = Board::default();
        board.net_info.append_net(NetinfoItem::new("GND", 1));
        board.tracks.push(seg_net(1.0, 1.0, 5.0, 1.0, 1));
        board.tracks.push(via_net(5.0, 1.0, 1));
        let dir = std::env::temp_dir();
        let path = dir.join(format!(
            "pcbr_freeze_test_{}_{tag}.kicad_pcb",
            std::process::id()
        ));
        write_board(&board, path.to_str().unwrap());
        path
    }

    /// `locked` flags of the (segment, via) after a load round-trip.
    fn locked_flags(path: &std::path::Path) -> (bool, bool) {
        let b = load(path.to_str().unwrap());
        let seg = b
            .tracks
            .iter()
            .find_map(|t| match t {
                TrackItem::Track(x) => Some(x.item.is_locked),
                _ => None,
            })
            .expect("segment present");
        let via = b
            .tracks
            .iter()
            .find_map(|t| match t {
                TrackItem::Via(x) => Some(x.track.item.is_locked),
                _ => None,
            })
            .expect("via present");
        (seg, via)
    }

    /// Bug #1 regression: `freeze --nets GND` must lock BOTH the track SEGMENT
    /// and the via of the net (previously only vias were marked `(locked yes)`,
    /// so PNS kept shoving the frozen segments). End-to-end through a file so the
    /// serialize/parse round-trip is exercised exactly as the router sees it.
    #[test]
    fn freeze_nets_locks_segments_and_vias() {
        let path = write_gnd_board("freeze");
        assert_eq!(locked_flags(&path), (false, false), "unlocked before freeze");
        freeze(path.to_str().unwrap(), Some("GND"), None, false, None, false);
        assert_eq!(
            locked_flags(&path),
            (true, true),
            "both the segment AND the via must be locked"
        );
        let _ = std::fs::remove_file(&path);
    }

    /// Bug #2 regression: `freeze --thaw --nets GND` must UNLOCK the selected
    /// items (segment and via), not lock them. Previously the `--nets` path
    /// ignored `--thaw` and froze instead.
    #[test]
    fn thaw_nets_unlocks_segments_and_vias() {
        let path = write_gnd_board("thaw");
        // Pin both items first.
        freeze(path.to_str().unwrap(), Some("GND"), None, false, None, false);
        assert_eq!(locked_flags(&path), (true, true), "locked before thaw");
        // Now thaw with the same selector.
        freeze(path.to_str().unwrap(), Some("GND"), None, true, None, false);
        assert_eq!(
            locked_flags(&path),
            (false, false),
            "--thaw --nets must unlock both the segment AND the via"
        );
        let _ = std::fs::remove_file(&path);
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
