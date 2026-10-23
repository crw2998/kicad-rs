//! `pcbr clean --dangling` — sweep up orphaned copper (R3-08).
//!
//! `place --rip-copper`, `rip`, and backed-out routes can leave vias and track
//! stubs that connect to nothing. `status` and `conflicts` do not see them (they
//! are not unrouted connections and not inter-net collisions); only a full `drc`
//! reports them, as `via_dangling` / `track_dangling` warnings. Agents then had
//! to find and delete each one by hand.
//!
//! **Definition = DRC's.** An item is dangling exactly when the DRC
//! connectivity provider would report it
//! (`kicad_drc::providers::connectivity::report_dangling`), i.e.
//! `ConnectivityData::test_track_endpoint_dangling(item, /*ignore_tracks_in_pads=*/true)`
//! (a port of `CONNECTIVITY_DATA::TestTrackEndpointDangling`): a track/arc with
//! an endpoint touching nothing, or a via connected to nothing or on one layer
//! only. The sweep calls that same function, so `clean --dry-run` and `drc`
//! list the same first-pass items.
//!
//! **Chains.** Removing a dangling tip can leave the segment behind it
//! dangling (a dead-end chain of several segments). The sweep repeats the same
//! test until nothing dangles, and records the pass in which each item went.
//! Copper that is part of a live connection never dangles, so it is never
//! removed, whatever the pass.
//!
//! **Guards (kept, and listed under `kept` with the reason):**
//! * a via or track end that lies inside a SAME-net copper pour outline. A
//!   stitching via is connected only through the pour's fill, and on a board
//!   that has not been `fill`ed (or whose fill was knocked out) the DRC calls it
//!   dangling. Removing it would destroy a deliberate stitch, so it is kept and
//!   the agent is told to `fill` and re-check.
//! * a locked (`freeze`d) item — frozen copper is the agent's explicit "do not
//!   touch"; it is reported, not removed.
//!
//! **In-pad stubs** (`--pad-stubs`, opt-in). A backed-out route can leave a
//! tiny segment lying wholly inside one pad (a 0.026 mm F.Cu stub on a pad in
//! the field report). The DRC does NOT call it dangling (both ends touch the
//! pad), so `--dangling` leaves it; but it makes `place` refuse the part as
//! "carrying copper". `--pad-stubs` also removes a track/arc whose ONLY
//! connection is one pad and whose both ends lie inside that pad. It is
//! reported under its own kind (`pad_stub`), and counted even when not removed.

use serde_json::{json, Value};

use kicad_connectivity::{BoardItemRef, ConnectivityData, ItemKind};
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::lset::Lset;
use kicad_pcb::PcbLayerId;

use crate::load::{die, iu_mm, load};
use crate::netindex::NetIndex;
use crate::route::write_board;
use crate::state_tag;

/// The `clean` CLI parameters.
pub struct CleanCmd<'a> {
    pub board_path: &'a str,
    /// `--dangling`: the DRC-dangling sweep (required: the only sweep today).
    pub dangling: bool,
    /// `--pad-stubs`: also remove in-pad stubs (see the module doc).
    pub pad_stubs: bool,
    /// `--net NAME|CODE`: only sweep this net.
    pub net: Option<&'a str>,
    /// `--dry-run`: list exactly what would be removed; write nothing.
    pub dry_run: bool,
    pub out: Option<&'a str>,
    pub as_json: bool,
}

/// One swept (or kept) item.
#[derive(Debug, Clone)]
pub(crate) struct Swept {
    /// `via` / `track` / `arc` / `pad_stub`.
    pub kind: &'static str,
    pub net: String,
    pub layer: String,
    pub start: (f64, f64),
    pub end: (f64, f64),
    pub length_mm: f64,
    /// The sweep pass that found it (1 = what `drc` lists today).
    pub pass: usize,
    /// Why it was KEPT (empty for a removed item).
    pub reason: String,
}

impl Swept {
    fn to_json(&self) -> Value {
        let r = |v: f64| (v * 10_000.0).round() / 10_000.0;
        let mut o = json!({
            "kind": self.kind,
            "net": self.net,
            "layer": self.layer,
            "start": [r(self.start.0), r(self.start.1)],
            "end": [r(self.end.0), r(self.end.1)],
            "length_mm": r(self.length_mm),
            "pass": self.pass,
        });
        if !self.reason.is_empty() {
            o["reason"] = json!(self.reason);
        }
        o
    }

    fn describe(&self) -> String {
        let at = if self.kind == "via" {
            format!("at ({:.4}, {:.4})", self.start.0, self.start.1)
        } else {
            format!(
                "({:.4}, {:.4}) -> ({:.4}, {:.4}) {:.4} mm",
                self.start.0, self.start.1, self.end.0, self.end.1, self.length_mm
            )
        };
        format!("{} {} net={} {at} [pass {}]", self.kind, self.layer, self.net, self.pass)
    }
}

/// The sweep result.
#[derive(Debug, Default)]
pub(crate) struct SweepResult {
    pub removed: Vec<Swept>,
    pub kept: Vec<Swept>,
    /// In-pad stubs seen but not removed (no `--pad-stubs`).
    pub pad_stubs_found: usize,
}

fn track_net(t: &TrackItem) -> i32 {
    crate::route::track_net(t)
}

fn is_locked(t: &TrackItem) -> bool {
    match t {
        TrackItem::Track(x) => x.item.is_locked,
        TrackItem::Arc(x) => x.track.item.is_locked,
        TrackItem::Via(x) => x.track.item.is_locked,
    }
}

fn item_ref(i: usize, t: &TrackItem) -> BoardItemRef {
    match t {
        TrackItem::Track(_) => BoardItemRef::Track(i),
        TrackItem::Arc(_) => BoardItemRef::Arc(i),
        TrackItem::Via(_) => BoardItemRef::Via(i),
    }
}

/// Describe a track item as a [`Swept`] row.
fn describe(idx: &NetIndex, t: &TrackItem, kind: &'static str, pass: usize) -> Swept {
    let pt = |p: Vector2I| (iu_mm(p.x), iu_mm(p.y));
    let (start, end, layer) = match t {
        TrackItem::Track(x) => (pt(x.start), pt(x.end), Lset::name(x.item.layer)),
        TrackItem::Arc(x) => (pt(x.track.start), pt(x.track.end), Lset::name(x.track.item.layer)),
        TrackItem::Via(x) => {
            let (a, b) = x.layer_pair();
            let name = |l: Option<PcbLayerId>| l.map(Lset::name).unwrap_or_else(|| "?".into());
            (pt(x.track.start), pt(x.track.start), format!("{}-{}", name(a), name(b)))
        }
    };
    let length_mm = (end.0 - start.0).hypot(end.1 - start.1);
    Swept {
        kind,
        net: idx.code_name(track_net(t)),
        layer,
        start,
        end,
        length_mm,
        pass,
        reason: String::new(),
    }
}

/// Is `p` (with `radius`) inside a copper pour of net `code` on a layer the item
/// is on? (`layer = None` = any copper layer: a via.)
fn in_same_net_pour(board: &Board, code: i32, p: Vector2I, radius: i32, layer: Option<PcbLayerId>) -> bool {
    board.zones.iter().any(|z| {
        !z.is_rule_area
            && z.connected.net_code == code
            && z.is_on_copper_layer()
            && layer.is_none_or(|l| z.layer_set.test(l))
            && z.poly.collide_point(p, radius.max(0), None, None)
    })
}

/// Why a DRC-dangling item must be KEPT, if it must.
fn keep_reason(board: &Board, t: &TrackItem, dangling_at: Vector2I) -> Option<String> {
    if is_locked(t) {
        // R4-08 — a locked track has TWO possible owners and the KiCad file
        // format records neither: `(locked yes)` is a bare bool on BOARD_ITEM
        // (`m_isLocked`), with no owner field, so this message cannot say which
        // one it was. It can at least name both, because a field agent was told
        // to thaw copper it had never frozen: `autoroute` LOCKS every piece of
        // copper it commits (lock-as-you-go, so a later connection in the same
        // pass walks around it instead of shoving it apart), and that is by far
        // the likelier source on a board that has been autorouted.
        return Some(
            "locked — either you froze it (`pcbr freeze`) or `autoroute` locked it when it \
             committed it (it locks ALL the copper it lays; its report's `locked` count says how \
             much, and `autoroute --no-lock` skips it). The board file records no owner. \
             `pcbr freeze --thaw` releases every lock, or `--net N` just this net's, if it really \
             is scrap"
                .into(),
        );
    }
    let code = track_net(t);
    let hit = match t {
        TrackItem::Via(v) => in_same_net_pour(board, code, v.track.start, v.track.width / 2, None),
        TrackItem::Track(x) => in_same_net_pour(board, code, dangling_at, x.width / 2, Some(x.item.layer)),
        TrackItem::Arc(x) => {
            in_same_net_pour(board, code, dangling_at, x.track.width / 2, Some(x.track.item.layer))
        }
    };
    hit.then(|| {
        "inside a same-net pour: a stitch connects through the pour's fill, and the DRC calls it \
         dangling when that pour is unfilled or knocked out here — run `pcbr fill` and re-check. \
         If it is still dangling after a fill it touches that net on one layer only and stitches \
         nothing; clean never removes copper inside a same-net pour, so delete it by hand \
         (`pcbr via --at X,Y --remove` / `pcbr remove-track --at X,Y`) if it is scrap"
            .into()
    })
}

/// An in-pad stub: a track/arc whose only live neighbour is ONE pad and whose
/// both ends lie inside that pad.
fn is_pad_stub(conn: &ConnectivityData, board: &Board, i: usize) -> bool {
    let t = &board.tracks[i];
    let (start, end, layer) = match t {
        TrackItem::Track(x) => (x.start, x.end, x.item.layer),
        TrackItem::Arc(x) => (x.track.start, x.track.end, x.track.item.layer),
        TrackItem::Via(_) => return false,
    };
    let algo = conn.algo();
    let Some(ids) = algo.item_map.get(&item_ref(i, t)) else { return false };
    let mut pads = Vec::new();
    for &id in ids {
        for &c in &algo.list.items[id].connected {
            let it = &algo.list.items[c];
            if !it.valid {
                continue;
            }
            if it.kind != ItemKind::Pad {
                return false; // touches a track, via or pour: not a lone stub
            }
            if !pads.contains(&it.parent) {
                pads.push(it.parent);
            }
        }
    }
    let [BoardItemRef::Pad(f, p)] = pads.as_slice() else { return false };
    let pad = &board.footprints[*f].pads[*p];
    let shape = kicad_connectivity::effective_shape::pad_effective_shape(pad, layer);
    shape.collide_point(start, 0) && shape.collide_point(end, 0)
}

/// Run the sweep on `board` in place (a clone for `--dry-run`).
pub(crate) fn sweep(board: &mut Board, net: Option<i32>, pad_stubs: bool) -> SweepResult {
    let idx = NetIndex::build(board);
    let mut res = SweepResult::default();
    // Items already classified as KEPT (by uuid), so later passes skip them.
    let mut kept_uuids: Vec<String> = Vec::new();
    let uuid_of = |t: &TrackItem| match t {
        TrackItem::Track(x) => x.item.uuid.to_string(),
        TrackItem::Arc(x) => x.track.item.uuid.to_string(),
        TrackItem::Via(x) => x.track.item.uuid.to_string(),
    };
    for pass in 1..=10_000 {
        let mut remove: Vec<usize> = Vec::new();
        {
            let snapshot = board.clone();
            let mut conn = ConnectivityData::build_without_ratsnest(&snapshot);
            for (i, t) in snapshot.tracks.iter().enumerate() {
                if net.is_some_and(|c| c != track_net(t)) {
                    continue;
                }
                let u = uuid_of(t);
                if kept_uuids.contains(&u) {
                    continue;
                }
                // The DRC's own test (`report_dangling`: ignore_tracks_in_pads = true).
                if let Some(at) = conn.test_track_endpoint_dangling(item_ref(i, t), true) {
                    let kind = match t {
                        TrackItem::Track(_) => "track",
                        TrackItem::Arc(_) => "arc",
                        TrackItem::Via(_) => "via",
                    };
                    let mut row = describe(&idx, t, kind, pass);
                    match keep_reason(&snapshot, t, at) {
                        Some(r) => {
                            row.reason = r;
                            res.kept.push(row);
                            kept_uuids.push(u);
                        }
                        None => {
                            res.removed.push(row);
                            remove.push(i);
                        }
                    }
                    continue;
                }
                if pass == 1 && is_pad_stub(&conn, &snapshot, i) {
                    if pad_stubs && !is_locked(t) {
                        res.removed.push(describe(&idx, t, "pad_stub", pass));
                        remove.push(i);
                    } else {
                        res.pad_stubs_found += 1;
                    }
                }
            }
        }
        if remove.is_empty() {
            break;
        }
        remove.sort_unstable();
        for i in remove.into_iter().rev() {
            board.tracks.remove(i);
        }
    }
    res
}

pub fn clean(cmd: CleanCmd) {
    if !cmd.dangling {
        die("clean: choose a sweep: --dangling (remove copper the DRC reports as via_dangling / track_dangling)");
    }
    let mut board = load(cmd.board_path);
    let net = cmd.net.map(|n| NetIndex::build(&board).resolve(n));
    let res = sweep(&mut board, net, cmd.pad_stubs);

    let dest = cmd.out.unwrap_or(cmd.board_path);
    let in_place = cmd.out.is_none();
    let write = !cmd.dry_run && !res.removed.is_empty();
    let minted = if write {
        if in_place {
            state_tag::seed_baseline(cmd.board_path);
        }
        write_board(&board, dest);
        in_place.then(|| {
            state_tag::mint(cmd.board_path, "clean", &format!("{} dangling item(s)", res.removed.len()))
        })
    } else {
        None
    };

    let by_kind = {
        let mut m = serde_json::Map::new();
        for s in &res.removed {
            let e = m.entry(s.kind.to_string()).or_insert(json!(0));
            *e = json!(e.as_i64().unwrap_or(0) + 1);
        }
        Value::Object(m)
    };
    let hint = if res.pad_stubs_found > 0 && !cmd.pad_stubs {
        format!(
            "{} in-pad stub(s) (a track lying wholly inside one pad, touching nothing else) were \
             NOT removed: `drc` does not call them dangling. Add --pad-stubs to remove them too.",
            res.pad_stubs_found
        )
    } else {
        String::new()
    };

    if cmd.as_json {
        let mut doc = json!({
            "dry_run": cmd.dry_run,
            "removed": res.removed.len(),
            "by_kind": by_kind,
            "items": res.removed.iter().map(Swept::to_json).collect::<Vec<_>>(),
            "kept": res.kept.iter().map(Swept::to_json).collect::<Vec<_>>(),
            "pad_stubs_not_removed": if cmd.pad_stubs { 0 } else { res.pad_stubs_found },
            "written": write,
            "out": if write { json!(dest) } else { Value::Null },
        });
        if !hint.is_empty() {
            doc["hint"] = json!(hint);
        }
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
        return;
    }
    let verb = if cmd.dry_run { "would remove" } else { "removed" };
    println!("clean --dangling: {verb} {} item(s){}", res.removed.len(), if write { format!(" -> {dest}") } else { String::new() });
    for s in &res.removed {
        println!("  - {}", s.describe());
    }
    if !res.kept.is_empty() {
        println!("  kept {} DRC-dangling item(s):", res.kept.len());
        for s in &res.kept {
            println!("  = {} — {}", s.describe(), s.reason);
        }
    }
    if !hint.is_empty() {
        println!("  note: {hint}");
    }
    if write {
        println!("  run `pcbr fill` to re-pour where the removed copper was");
    }
    if let Some(m) = &minted {
        println!("{}", state_tag::line(m));
    }
}
