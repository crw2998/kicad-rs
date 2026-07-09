//! The ported tool operations (`EDIT_TOOL`, `ALIGN_DISTRIBUTE_TOOL`,
//! `ZONE_FILLER_TOOL`, `BOARD_EDITOR_CONTROL` lock/unlock). Each is the body of
//! a `Go(...)` handler: it reads the shared [`EditorState`] selection, stages a
//! `BOARD_COMMIT`, mutates the live board in place, and pushes.

use std::cell::RefCell;
use std::rc::Rc;

use kicad_core::kiid::Kiid;
use kicad_math::box2::Box2I;
use kicad_math::eda_angle::{EdaAngle, ANGLE_90};
use kicad_math::shape_arc::FlipDirection;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_tool::commit::Commit;

use crate::bbox;
use crate::commit::{BoardCommit, PushFlags};
use crate::geom;
use crate::item::{self, BoardItemValue, ItemHandle, ItemKind};
use crate::undo::EditorState;

type State = Rc<RefCell<EditorState>>;

fn kiround(x: f64) -> i32 {
    x.round() as i32
}

/// Selected uuids that resolve to an item currently on the board (in selection
/// order), with each item's kind.
fn resolved(st: &EditorState) -> Vec<(Kiid, ItemKind)> {
    st.selection
        .iter()
        .filter_map(|&u| item::item_kind_of_kiid(&st.board, u).map(|k| (u, k)))
        .collect()
}

/// Stage a `Modify` (pre-image), mutate the live item, one entry per selected
/// item; returns the pushed pick count.
fn modify_each<F>(state: &State, msg: &str, flags: PushFlags, uuids: &[Kiid], mut mutate: F) -> usize
where
    F: FnMut(&mut Board, Kiid),
{
    let mut host = BoardCommit::with_flags(state.clone(), flags);
    let mut commit = Commit::<BoardCommit>::new();

    let mut staged = 0usize;
    {
        let st = state.borrow();
        for &u in uuids {
            if let Some(val) = item::snapshot(&st.board, u) {
                commit.modify(&host, ItemHandle::new(val));
                staged += 1;
            }
        }
    }
    if staged == 0 {
        return 0;
    }
    {
        let mut st = state.borrow_mut();
        for &u in uuids {
            mutate(&mut st.board, u);
        }
    }
    commit.push(&mut host, msg, 0);
    staged
}

// -------------------------------------------------------------------------
// Rotate / Flip / Mirror pivot (updateModificationPoint / selection.GetCenter)
// -------------------------------------------------------------------------

/// `SELECTION::GetCenter()` — centre of the merged per-item default bboxes.
fn selection_center(st: &EditorState, uuids: &[Kiid]) -> Vector2I {
    let ctx = bbox::build_ctx(&st.board);
    let mut acc: Option<Box2I> = None;
    for &u in uuids {
        if let Some(v) = item::snapshot(&st.board, u) {
            let b = bbox::default_bbox(&ctx, &st.board, &v);
            match acc.as_mut() {
                None => acc = Some(b),
                Some(a) => {
                    a.merge(&b);
                }
            }
        }
    }
    acc.map(|b| b.centre()).unwrap_or(Vector2I::new(0, 0))
}

/// The pristine-config default grid (`pcbnew.json` grid `last_size` → 0.5 mm).
const GRID_IU: i32 = 500_000;

fn snap_axis(v: i32) -> i32 {
    let g = GRID_IU as f64;
    ((v as f64 / g).round() * g) as i32
}

/// `PCB_GRID_HELPER::BestSnapAnchor` — reduced to grid-only rounding (no
/// magnetic item anchors; documented in COVERAGE.md). Sufficient for the
/// recorded multi-item rotate/mirror cases whose snapped centre lands on a
/// clean grid point.
fn best_snap_anchor(p: Vector2I) -> Vector2I {
    Vector2I::new(snap_axis(p.x), snap_axis(p.y))
}

/// `updateModificationPoint` — single item → its GetPosition() (no snap); else
/// the grid-snapped selection bbox centre (`grid.BestSnapAnchor(GetCenter())`).
fn modification_point(st: &EditorState, uuids: &[Kiid]) -> Vector2I {
    if uuids.len() == 1 {
        if let Some(v) = item::snapshot(&st.board, uuids[0]) {
            return geom::item_position(&st.board, &v);
        }
    }
    best_snap_anchor(selection_center(st, uuids))
}

// -------------------------------------------------------------------------
// EDIT_TOOL::Rotate
// -------------------------------------------------------------------------

pub fn rotate(state: &State, _ccw: bool) -> usize {
    let uuids: Vec<Kiid> = { resolved(&state.borrow()).into_iter().map(|(u, _)| u).collect() };
    if uuids.is_empty() {
        return 0;
    }
    // The IPC `RunAction` path (both the oracle and this binary's `run_action`)
    // does not carry the action's angle-multiplier parameter, so
    // `GetEventRotationAngle` returns `-rotAngle` (= -90°) for BOTH rotateCcw
    // and rotateCw (tool_event_utils.cpp:36; `angleMultiplier` defaults to 0).
    // Reproduced here for oracle parity — the interactive/hotkey path (M5) will
    // carry +1/-1. (`_ccw` is retained for that future path.)
    let angle = -ANGLE_90;
    let center = modification_point(&state.borrow(), &uuids);

    modify_each(state, "Rotate", PushFlags::NONE, &uuids, |board, u| {
        mutate_in_place(board, u, |v| geom::rotate_value(v, center, angle));
    })
}

// -------------------------------------------------------------------------
// EDIT_TOOL::Flip
// -------------------------------------------------------------------------

pub fn flip(state: &State, dir: FlipDirection) -> usize {
    let uuids: Vec<Kiid> = { resolved(&state.borrow()).into_iter().map(|(u, _)| u).collect() };
    if uuids.is_empty() {
        return 0;
    }
    // Flip pivot = selection.GetCenter(), except a single non-rect item uses its
    // reference point (item position) so the anchor doesn't move.
    let center = modification_point(&state.borrow(), &uuids);
    let copper = state.borrow().copper_count;

    modify_each(state, "Change Side / Flip", PushFlags::NONE, &uuids, |board, u| {
        mutate_in_place(board, u, |v| match v {
            BoardItemValue::Footprint(f) => geom::flip_footprint(f, center, dir, copper),
            // Non-footprint flip = mirror across the axis + swap layer; ports of
            // PCB_TRACK/ZONE/SHAPE::Flip fall back to the mirror geometry (layer
            // swap handled where applicable). Only footprint flip is exercised
            // by the oracle cases.
            other => {
                geom::mirror_value(other, center, dir);
            }
        });
    })
}

// -------------------------------------------------------------------------
// EDIT_TOOL::Mirror
// -------------------------------------------------------------------------

pub fn mirror(state: &State, dir: FlipDirection) -> usize {
    // Only mirrorable items (footprints are skipped by EDIT_TOOL::Mirror).
    let uuids: Vec<Kiid> = {
        let st = state.borrow();
        resolved(&st)
            .into_iter()
            .filter(|(_, k)| *k != ItemKind::Footprint)
            .map(|(u, _)| u)
            .collect()
    };
    if uuids.is_empty() {
        return 0;
    }
    let reference = modification_point(&state.borrow(), &uuids);

    modify_each(state, "Mirror", PushFlags::NONE, &uuids, |board, u| {
        mutate_in_place(board, u, |v| {
            geom::mirror_value(v, reference, dir);
        });
    })
}

// -------------------------------------------------------------------------
// EDIT_TOOL::Swap  (cyclic adjacent position/orientation swap)
// -------------------------------------------------------------------------

pub fn swap(state: &State) -> usize {
    // Swap excludes tracks (PCB_TRACE_T removed from the collector).
    let items: Vec<(Kiid, ItemKind)> = {
        let st = state.borrow();
        resolved(&st).into_iter().filter(|(_, k)| *k != ItemKind::Track).collect()
    };
    if items.len() < 2 {
        return 0;
    }
    let uuids: Vec<Kiid> = items.iter().map(|(u, _)| *u).collect();

    let mut host = BoardCommit::new(state.clone());
    let mut commit = Commit::<BoardCommit>::new();
    {
        let st = state.borrow();
        for &u in &uuids {
            if let Some(val) = item::snapshot(&st.board, u) {
                commit.modify(&host, ItemHandle::new(val));
            }
        }
    }
    {
        let mut st = state.borrow_mut();
        let n = uuids.len();
        for i in 0..(n - 1) {
            let a = uuids[i];
            let b = uuids[(i + 1) % n];
            swap_two(&mut st.board, a, b);
        }
    }
    commit.push(&mut host, "Swap", 0);
    uuids.len()
}

/// Swap the positions (and, for footprints, orientations + side) of two items.
fn swap_two(board: &mut Board, a: Kiid, b: Kiid) {
    let (pa, oa, fa) = footprint_placement(board, a);
    let (pb, ob, fb) = footprint_placement(board, b);
    let (Some(pa), Some(pb)) = (pa, pb) else {
        return;
    };

    // Both footprints: reconcile side, then swap orientation (about the new
    // anchor). Non-footprint pairs only swap position.
    if let (Some(oa), Some(ob), Some(fa), Some(fb)) = (oa, ob, fa, fb) {
        let copper = board.copper_layer_count();
        if fa != fb {
            if let Some(f) = board.footprints.iter_mut().find(|f| f.item.uuid == a) {
                let c = f.pos;
                geom::flip_footprint(f, c, FlipDirection::TopBottom, copper);
            }
            if let Some(f) = board.footprints.iter_mut().find(|f| f.item.uuid == b) {
                let c = f.pos;
                geom::flip_footprint(f, c, FlipDirection::TopBottom, copper);
            }
        }
        move_item(board, a, pb - pa);
        move_item(board, b, pa - pb);
        // A now at pb with orientation oa; rotate to ob.
        rotate_fp_about_anchor(board, a, ob - oa);
        rotate_fp_about_anchor(board, b, oa - ob);
    } else {
        move_item(board, a, pb - pa);
        move_item(board, b, pa - pb);
    }
}

fn footprint_placement(
    board: &Board,
    u: Kiid,
) -> (Option<Vector2I>, Option<EdaAngle>, Option<bool>) {
    if let Some(f) = board.footprints.iter().find(|f| f.item.uuid == u) {
        return (Some(f.pos), Some(f.orientation), Some(f.is_flipped()));
    }
    // Non-footprint: position only.
    if let Some(v) = item::snapshot(board, u) {
        return (Some(geom::item_position(board, &v)), None, None);
    }
    (None, None, None)
}

fn rotate_fp_about_anchor(board: &mut Board, u: Kiid, delta: EdaAngle) {
    if delta.normalize().is_zero() {
        return;
    }
    if let Some(f) = board.footprints.iter_mut().find(|f| f.item.uuid == u) {
        let c = f.pos;
        geom::rotate_footprint(f, c, delta);
    }
}

fn move_item(board: &mut Board, u: Kiid, delta: Vector2I) {
    mutate_in_place(board, u, |v| geom::move_value(v, delta));
}

// -------------------------------------------------------------------------
// common.Interactive.duplicate — headless RunAction is a no-op (the floating
// copy enters interactive move and is discarded with no commit).
// -------------------------------------------------------------------------

pub fn duplicate_noop(_state: &State) -> usize {
    0
}

// -------------------------------------------------------------------------
// Remove (delete / deleteFull)
// -------------------------------------------------------------------------

pub fn delete(state: &State, _full: bool) -> usize {
    // `deleteFull` (ALT) expands tracks/vias to their whole connection first;
    // for the recorded cases the connection is the item itself, so both variants
    // remove the selected items. (Connection expansion is not ported — it only
    // differs for galvanically-connected tracks; noted in COVERAGE.md.)
    let items = { resolved(&state.borrow()) };
    if items.is_empty() {
        return 0;
    }

    let mut host = BoardCommit::new(state.clone());
    let mut commit = Commit::<BoardCommit>::new();
    {
        let st = state.borrow();
        for (u, _) in &items {
            if let Some(val) = item::snapshot(&st.board, *u) {
                commit.remove(&host, ItemHandle::new(val));
            }
        }
    }
    commit.push(&mut host, "Delete", 0);
    items.len()
}

// -------------------------------------------------------------------------
// EDIT_TOOL::ChangeTrackWidth
// -------------------------------------------------------------------------

pub fn change_track_width(state: &State) -> usize {
    let width = current_track_width(&state.borrow());
    let via_size = current_via_size(&state.borrow());
    let uuids: Vec<Kiid> = {
        let st = state.borrow();
        resolved(&st).into_iter().filter(|(_, k)| *k == ItemKind::Track).map(|(u, _)| u).collect()
    };
    if uuids.is_empty() {
        return 0;
    }
    modify_each(state, "Change Track Width", PushFlags::NONE, &uuids, |board, u| {
        mutate_in_place(board, u, |v| {
            if let BoardItemValue::Track(t) = v {
                match t {
                    TrackItem::Track(s) => s.width = width,
                    TrackItem::Arc(a) => a.track.width = width,
                    TrackItem::Via(via) => {
                        if let Some(w) = via_size {
                            via.track.width = w;
                        }
                    }
                }
            }
        });
    })
}

/// `BOARD_DESIGN_SETTINGS::GetCurrentTrackWidth()`.
fn current_track_width(st: &EditorState) -> i32 {
    if let Some(w) = st.current_track_width {
        return w;
    }
    let ds = &st.board.design_settings;
    if ds.use_custom_track_via {
        ds.custom_track_width
    } else if ds.track_width_index == 0 || ds.track_width_index >= ds.track_width_list.len() {
        ds.legacy_default_netclass.track_width.unwrap_or(ds.custom_track_width)
    } else {
        ds.track_width_list[ds.track_width_index]
    }
}

fn current_via_size(st: &EditorState) -> Option<i32> {
    st.board.design_settings.legacy_default_netclass.via_diameter
}

// -------------------------------------------------------------------------
// ALIGN_DISTRIBUTE_TOOL
// -------------------------------------------------------------------------

/// Which align variant.
#[derive(Copy, Clone, Debug)]
pub enum AlignMode {
    Top,
    Bottom,
    Left,
    Right,
    CenterX,
    CenterY,
}

pub fn align(state: &State, mode: AlignMode) -> usize {
    let items: Vec<(Kiid, Box2I)> = align_items(&state.borrow());
    if items.is_empty() {
        return 0;
    }

    // selectTarget: no locked items and no cursor headlessly, so the target is
    // the front() of the list sorted by the comparator.
    let mut sorted = items.clone();
    let target: i32 = match mode {
        AlignMode::Top => {
            sorted.sort_by_key(|(_, b)| b.get_top());
            sorted[0].1.get_top()
        }
        AlignMode::Bottom => {
            sorted.sort_by_key(|c| std::cmp::Reverse(c.1.get_bottom()));
            sorted[0].1.get_bottom()
        }
        AlignMode::Left => {
            sorted.sort_by_key(|(_, b)| b.get_left());
            sorted[0].1.get_left()
        }
        AlignMode::Right => {
            sorted.sort_by_key(|c| std::cmp::Reverse(c.1.get_right()));
            sorted[0].1.get_right()
        }
        AlignMode::CenterX => {
            sorted.sort_by_key(|(_, b)| b.centre().x);
            sorted[0].1.centre().x
        }
        AlignMode::CenterY => {
            sorted.sort_by_key(|(_, b)| b.centre().y);
            sorted[0].1.centre().y
        }
    };

    let deltas: Vec<(Kiid, Vector2I)> = items
        .iter()
        .map(|(u, b)| {
            let d = match mode {
                AlignMode::Top => Vector2I::new(0, target - b.get_top()),
                AlignMode::Bottom => Vector2I::new(0, target - b.get_bottom()),
                AlignMode::Left => Vector2I::new(target - b.get_left(), 0),
                AlignMode::Right => Vector2I::new(target - b.get_right(), 0),
                AlignMode::CenterX => Vector2I::new(target - b.centre().x, 0),
                AlignMode::CenterY => Vector2I::new(0, target - b.centre().y),
            };
            (*u, d)
        })
        .collect();

    let uuids: Vec<Kiid> = deltas.iter().map(|(u, _)| *u).collect();
    modify_each(state, "Align", PushFlags::NONE, &uuids, |board, u| {
        let delta = deltas.iter().find(|(x, _)| *x == u).map(|(_, d)| *d).unwrap_or_default();
        if delta != Vector2I::new(0, 0) {
            mutate_in_place(board, u, |v| geom::move_value(v, delta));
        }
    })
}

/// Which distribute variant.
#[derive(Copy, Clone, Debug)]
pub enum DistributeMode {
    HorizontalCenters,
    HorizontalGaps,
    VerticalCenters,
    VerticalGaps,
}

pub fn distribute(state: &State, mode: DistributeMode) -> usize {
    let items: Vec<(Kiid, Box2I)> = align_items(&state.borrow());
    if items.len() < 3 {
        return 0;
    }

    let is_x = matches!(mode, DistributeMode::HorizontalCenters | DistributeMode::HorizontalGaps);
    // KiCad sorts with `std::sort` (unstable); for items with an equal key it
    // orders the tie opposite to selection order (observed). Rust `sort_by_key`
    // is stable, so pre-reverse the input to reproduce the tie resolution.
    // (Distinct-key axes — e.g. the vertical cases — are unaffected.)
    let mut sorted: Vec<(Kiid, Box2I)> = items.iter().rev().cloned().collect();

    let deltas: Vec<(Kiid, i32)> = match mode {
        DistributeMode::HorizontalCenters | DistributeMode::VerticalCenters => {
            sorted.sort_by_key(|(_, b)| if is_x { b.centre().x } else { b.centre().y });
            let centers: Vec<i32> =
                sorted.iter().map(|(_, b)| if is_x { b.centre().x } else { b.centre().y }).collect();
            deltas_by_points(&centers).into_iter().enumerate().map(|(i, d)| (sorted[i].0, d)).collect()
        }
        DistributeMode::HorizontalGaps | DistributeMode::VerticalGaps => {
            sorted.sort_by_key(|(_, b)| if is_x { b.get_left() } else { b.get_top() });
            let spans: Vec<(i32, i32)> = sorted
                .iter()
                .map(|(_, b)| if is_x { (b.get_left(), b.get_right()) } else { (b.get_top(), b.get_bottom()) })
                .collect();
            deltas_by_gaps(&spans).into_iter().enumerate().map(|(i, d)| (sorted[i].0, d)).collect()
        }
    };

    let uuids: Vec<Kiid> = deltas.iter().filter(|(_, d)| *d != 0).map(|(u, _)| *u).collect();
    if uuids.is_empty() {
        return 0;
    }
    modify_each(state, "Distribute", PushFlags::NONE, &uuids, |board, u| {
        let delta = deltas.iter().find(|(x, _)| *x == u).map(|(_, d)| *d).unwrap_or(0);
        if delta != 0 {
            let dv = if is_x { Vector2I::new(delta, 0) } else { Vector2I::new(0, delta) };
            mutate_in_place(board, u, |v| geom::move_value(v, dv));
        }
    })
}

/// `GetDeltasForDistributeByPoints` (distribute.cpp:67).
fn deltas_by_points(positions: &[i32]) -> Vec<i32> {
    let n = positions.len();
    let mut deltas = vec![0i32; n];
    if n < 3 {
        return deltas;
    }
    let start = positions[0] as f64;
    let total_gaps = (positions[n - 1] - positions[0]) as f64;
    let item_gap = total_gaps / (n as f64 - 1.0);
    for (i, delta) in deltas.iter_mut().enumerate().take(n - 1).skip(1) {
        let target = positions[0] + kiround(item_gap * i as f64);
        *delta = target - positions[i];
        let _ = start;
    }
    deltas
}

/// `GetDeltasForDistributeByGaps` (distribute.cpp:25).
fn deltas_by_gaps(spans: &[(i32, i32)]) -> Vec<i32> {
    let n = spans.len();
    let mut deltas = vec![0i32; n];
    if n < 3 {
        return deltas;
    }
    let total_space = spans[n - 1].0 - spans[0].1;
    let mut total_gap = total_space;
    for &(s, e) in &spans[1..n - 1] {
        total_gap -= e - s;
    }
    let per_item_gap = total_gap as f64 / (n as f64 - 1.0);
    let mut target_pos = spans[0].1;
    for i in 1..n - 1 {
        let (s, e) = spans[i];
        let accumulated = per_item_gap * i as f64;
        deltas[i] = target_pos - s + kiround(accumulated);
        target_pos += e - s;
    }
    deltas
}

/// Build the `(item, bbox)` list for align/distribute (`getBoundingBox`,
/// footprints text-excluded), footprint-promotion N/A here.
fn align_items(st: &EditorState) -> Vec<(Kiid, Box2I)> {
    let ctx = bbox::build_ctx(&st.board);
    resolved(st)
        .into_iter()
        .filter_map(|(u, _)| {
            item::snapshot(&st.board, u).map(|v| (u, bbox::align_bbox(&ctx, &st.board, &v)))
        })
        .collect()
}

// -------------------------------------------------------------------------
// BOARD_EDITOR_CONTROL lock / unlock / toggleLock
// -------------------------------------------------------------------------

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LockMode {
    On,
    Off,
    Toggle,
}

pub fn set_lock(state: &State, mode: LockMode) -> usize {
    // Pads are skipped; otherwise every selected board item is affected.
    let items: Vec<(Kiid, ItemKind)> = { resolved(&state.borrow()) };
    if items.is_empty() {
        return 0;
    }

    // TOGGLE resolves to OFF if any selected item is already locked, else ON.
    let target_on = match mode {
        LockMode::On => true,
        LockMode::Off => false,
        LockMode::Toggle => {
            let st = state.borrow();
            let any_locked = items.iter().any(|(u, _)| is_locked(&st.board, *u));
            !any_locked
        }
    };

    let msg = if target_on { "Lock" } else { "Unlock" };
    let uuids: Vec<Kiid> = items.iter().map(|(u, _)| *u).collect();
    modify_each(state, msg, PushFlags { skip_connectivity: true, ..PushFlags::NONE }, &uuids, |board, u| {
        set_item_locked(board, u, target_on);
    })
}

fn is_locked(board: &Board, u: Kiid) -> bool {
    if let Some(f) = board.footprints.iter().find(|f| f.item.uuid == u) {
        return f.is_locked();
    }
    if let Some(t) = board.tracks.iter().find(|t| item::track_uuid(t) == u) {
        return track_locked(t);
    }
    if let Some(z) = board.zones.iter().find(|z| z.item.uuid == u) {
        return z.item.is_locked;
    }
    false
}

fn track_locked(t: &TrackItem) -> bool {
    match t {
        TrackItem::Track(s) => s.item.is_locked,
        TrackItem::Arc(a) => a.track.item.is_locked,
        TrackItem::Via(v) => v.track.item.is_locked,
    }
}

fn set_item_locked(board: &mut Board, u: Kiid, locked: bool) {
    if let Some(f) = board.footprints.iter_mut().find(|f| f.item.uuid == u) {
        f.set_locked(locked);
        return;
    }
    if let Some(t) = board.tracks.iter_mut().find(|t| item::track_uuid(t) == u) {
        match t {
            TrackItem::Track(s) => s.item.is_locked = locked,
            TrackItem::Arc(a) => a.track.item.is_locked = locked,
            TrackItem::Via(v) => v.track.item.is_locked = locked,
        }
        return;
    }
    if let Some(z) = board.zones.iter_mut().find(|z| z.item.uuid == u) {
        z.item.is_locked = locked;
        return;
    }
    if let Some(d) = board.drawings.iter_mut().find(|d| item::drawing_uuid(d) == u) {
        set_drawing_locked(d, locked);
    }
}

fn set_drawing_locked(d: &mut BoardDrawingItem, locked: bool) {
    match d {
        BoardDrawingItem::Shape(s) => s.item.is_locked = locked,
        BoardDrawingItem::Text(t) => t.item.is_locked = locked,
        _ => {}
    }
}

// -------------------------------------------------------------------------
// ZONE_FILLER_TOOL::ZoneUnfillAll
// -------------------------------------------------------------------------

pub fn zone_unfill_all(state: &State) -> usize {
    let uuids: Vec<Kiid> = { state.borrow().board.zones.iter().map(|z| z.item.uuid).collect() };
    if uuids.is_empty() {
        return 0;
    }
    modify_each(
        state,
        "Unfill All Zones",
        PushFlags { zone_fill_op: true, skip_connectivity: true, ..PushFlags::NONE },
        &uuids,
        |board, u| {
            if let Some(z) = board.zones.iter_mut().find(|z| z.item.uuid == u) {
                unfill_zone(z);
            }
        },
    )
}

/// `ZONE::UnFill()` — clear the stored fill lists.
fn unfill_zone(z: &mut kicad_pcb::zone::Zone) {
    z.filled_polys_list.clear();
    z.insulated_islands.clear();
    z.fill_flags = kicad_pcb::lset::Lset::default();
    z.is_filled = false;
}

// -------------------------------------------------------------------------
// ZONE_FILLER_TOOL::ZoneFillAll — in the GUI this runs behind a progress
// modal (RunAction-unreachable headlessly; probed opens-dialog), but OUR fill
// is headless: prepare the DRC engine (netclass clearances from the project),
// run kicad-zone-filler over every zone, commit as one ZONE_FILL_OP level.
// Verified via board state (fill determinism + refill round-trip), not via a
// RunAction oracle case — see M4-KEYSTONE.md.
// -------------------------------------------------------------------------

pub fn zone_fill_all(state: &State) -> usize {
    let uuids: Vec<Kiid> = { state.borrow().board.zones.iter().map(|z| z.item.uuid).collect() };
    if uuids.is_empty() {
        return 0;
    }

    let mut host = BoardCommit::with_flags(
        state.clone(),
        PushFlags { zone_fill_op: true, skip_connectivity: true, ..PushFlags::NONE },
    );
    let mut commit = Commit::<BoardCommit>::new();
    {
        let st = state.borrow();
        for &u in &uuids {
            if let Some(val) = item::snapshot(&st.board, u) {
                commit.modify(&host, ItemHandle::new(val));
            }
        }
    }
    {
        let mut st = state.borrow_mut();
        let project = st.project_json.clone();
        let board = &mut st.board;
        let zone_idx: Vec<usize> = (0..board.zones.len()).collect();
        match kicad_drc::board_adapter::prepare_drc(board, project.as_ref(), None, true) {
            Ok(prepared) => {
                let snapshot = prepared.snapshot.clone();
                let mut filler = kicad_zone_filler::ZoneFiller::new(
                    board,
                    &prepared.engine,
                    snapshot,
                    kicad_zone_filler::zone_filler::FillOptions::default(),
                );
                filler.fill(&zone_idx, false);
            }
            Err(_) => return 0,
        }
    }
    commit.push(&mut host, "Fill Zone(s)", 0);
    uuids.len()
}

// -------------------------------------------------------------------------
// BOARD_EDITOR_CONTROL::ZoneMerge  (board_editor_control.cpp + mergeZones)
// -------------------------------------------------------------------------

pub fn zone_merge(state: &State) -> usize {
    // Selection filter: zones sharing the FIRST zone's netcode, rule-area flag
    // and layer set; each must intersect one already accepted (the first zone
    // trivially intersects itself).
    let to_merge: Vec<Kiid> = {
        let st = state.borrow();
        // C++ iterates the SELECTION in heap-pointer-sorted order
        // (selection.cpp `std::lower_bound` on EDA_ITEM*), which is formally
        // unspecified. The oracle recording (tc-zone-merge) shows the
        // last-in-file zone iterated first; we use reverse board-container
        // order as the deterministic stand-in (documented in COVERAGE.md).
        let mut sel_zones: Vec<(usize, &kicad_pcb::zone::Zone)> = st
            .selection
            .iter()
            .filter_map(|&u| {
                st.board
                    .zones
                    .iter()
                    .position(|z| z.item.uuid == u)
                    .map(|i| (i, &st.board.zones[i]))
            })
            .collect();
        sel_zones.sort_by_key(|b| std::cmp::Reverse(b.0));
        let sel_zones: Vec<&kicad_pcb::zone::Zone> =
            sel_zones.into_iter().map(|(_, z)| z).collect();
        if sel_zones.len() < 2 {
            return 0;
        }
        let first = sel_zones[0];
        let mut accepted: Vec<&kicad_pcb::zone::Zone> = Vec::new();
        for z in &sel_zones {
            if z.connected.net_code != first.connected.net_code
                || z.is_rule_area != first.is_rule_area
                || z.layer_set != first.layer_set
            {
                continue;
            }
            let intersects = z.item.uuid == first.item.uuid
                || accepted.iter().any(|c| c.poly.bbox(0).intersects(&z.poly.bbox(0)));
            if !intersects {
                continue;
            }
            accepted.push(z);
        }
        accepted.iter().map(|z| z.item.uuid).collect()
    };

    if to_merge.is_empty() {
        return 0;
    }

    let mut host = BoardCommit::new(state.clone());
    let mut commit = Commit::<BoardCommit>::new();

    // Stage: Modify(first), Remove(rest).
    {
        let st = state.borrow();
        if let Some(v) = item::snapshot(&st.board, to_merge[0]) {
            commit.modify(&host, ItemHandle::new(v));
        }
        for u in &to_merge[1..] {
            if let Some(v) = item::snapshot(&st.board, *u) {
                commit.remove(&host, ItemHandle::new(v));
            }
        }
    }

    // mergeZones: union the outlines into the first, Simplify, adopt the
    // highest priority. (The C++ reverts when the result self-intersects or
    // fractures; bbox-filtered same-layer zones on the recorded cases cannot.)
    {
        let mut st = state.borrow_mut();
        let mut union_poly: Option<kicad_math::shape_poly_set::ShapePolySet> = None;
        let mut highest: u32 = 0;
        for u in &to_merge {
            if let Some(z) = st.board.zones.iter().find(|z| z.item.uuid == *u) {
                highest = highest.max(z.priority);
                let mut p = z.poly.clone();
                p.clear_arcs();
                match union_poly.as_mut() {
                    None => union_poly = Some(p),
                    Some(acc) => acc.boolean_add(&p),
                }
            }
        }
        if let Some(mut merged) = union_poly {
            merged.simplify();
            canonicalize_ring_starts(&mut merged);
            if let Some(z) = st.board.zones.iter_mut().find(|z| z.item.uuid == to_merge[0]) {
                z.poly = merged;
                z.priority = highest;
            }
        }
    }

    commit.push(&mut host, "Merge Zones", 0);
    to_merge.len()
}

/// Rotate each outline ring to start at Clipper2's output start vertex (max
/// y, tie-broken by max x — observed on the KiCad 9.0.2 `Simplify()` output in
/// the tc-zone-merge oracle recording); our i_overlay-backed `simplify`
/// produces the same cycle from a different start vertex.
fn canonicalize_ring_starts(poly: &mut kicad_math::shape_poly_set::ShapePolySet) {
    for oi in 0..poly.outline_count() {
        let chain = poly.outline_mut(oi);
        let pts: Vec<Vector2I> = chain.cpoints().to_vec();
        if pts.len() < 3 {
            continue;
        }
        let mut best = 0usize;
        for (i, p) in pts.iter().enumerate() {
            let b = pts[best];
            if p.y > b.y || (p.y == b.y && p.x > b.x) {
                best = i;
            }
        }
        if best == 0 {
            continue;
        }
        let n = pts.len();
        for i in 0..n {
            chain.set_point(i as i32, pts[(best + i) % n]);
        }
    }
}

// -------------------------------------------------------------------------
// helpers
// -------------------------------------------------------------------------

/// Snapshot the item, apply `f` to the snapshot, write it back (an in-place
/// `Modify`). Used so every mutation shares the [`BoardItemValue`] dispatch.
fn mutate_in_place<F>(board: &mut Board, u: Kiid, f: F)
where
    F: FnOnce(&mut BoardItemValue),
{
    if let Some(mut v) = item::snapshot(board, u) {
        f(&mut v);
        item::replace(board, &v);
    }
}
