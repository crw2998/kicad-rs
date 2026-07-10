//! Cheap KIID diff between two board snapshots — the follow viewer's
//! changed-item highlight (wave-2 supervision).
//!
//! For every top-level board item we key on its KIID and record (a) a
//! representative center point in world internal units (from the painter's
//! per-item bbox, so it matches where the item is drawn) and (b) a structural
//! hash of its serialized `Debug` form (a full-fidelity "did anything change?"
//! probe with no bespoke per-field comparison). Diffing two indexes yields the
//! added / modified / removed items with positions; `pcbui serve` ships them in
//! the meta frame so the browser can flash the change.
//!
//! Cost: one `Debug`-format + hash per item per push, plus two hash-map walks.
//! Bounded and off the WebSocket push path (it runs in the watcher thread), so
//! it is cheap enough for interactive boards.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb_painter::bbox;

/// One indexed board item: representative center (world IU) + structural hash.
#[derive(Clone, Copy)]
struct Entry {
    x: i32,
    y: i32,
    hash: u64,
}

/// A changed item in the diff: its KIID + representative center (world IU).
pub struct Changed {
    pub kiid: String,
    pub x: i32,
    pub y: i32,
}

/// The three diff sections.
#[derive(Default)]
pub struct Diff {
    pub added: Vec<Changed>,
    pub modified: Vec<Changed>,
    pub removed: Vec<Changed>,
}

impl Diff {
    #[allow(dead_code)] // used by tests + external callers
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.modified.is_empty() && self.removed.is_empty()
    }
}

/// A KIID → (center, structural-hash) index of every top-level board item.
pub struct BoardIndex(HashMap<String, Entry>);

fn hash_debug<T: std::fmt::Debug>(item: &T) -> u64 {
    let mut h = DefaultHasher::new();
    format!("{item:?}").hash(&mut h);
    h.finish()
}

/// KIID of a board drawing (variant-specific: dimensions carry theirs on the
/// embedded PCB_TEXT base, everything else directly on `item`).
fn drawing_uuid(d: &BoardDrawingItem) -> String {
    match d {
        BoardDrawingItem::Shape(s) => s.item.uuid.to_string(),
        BoardDrawingItem::Text(t) => t.item.uuid.to_string(),
        BoardDrawingItem::Textbox(tb) => tb.shape.item.uuid.to_string(),
        BoardDrawingItem::Table(t) => t.item.uuid.to_string(),
        BoardDrawingItem::DimAligned(x) => x.dim.text.item.uuid.to_string(),
        BoardDrawingItem::DimOrthogonal(x) => x.aligned.dim.text.item.uuid.to_string(),
        BoardDrawingItem::DimRadial(x) => x.dim.text.item.uuid.to_string(),
        BoardDrawingItem::DimLeader(x) => x.dim.text.item.uuid.to_string(),
        BoardDrawingItem::DimCenter(x) => x.dim.text.item.uuid.to_string(),
        BoardDrawingItem::Target(t) => t.item.uuid.to_string(),
        BoardDrawingItem::ReferenceImage(r) => r.item.uuid.to_string(),
        BoardDrawingItem::Barcode(b) => b.item.uuid.to_string(),
        BoardDrawingItem::Point(p) => p.item.uuid.to_string(),
    }
}

/// Index every top-level board item (footprints, tracks/arcs/vias, zones,
/// drawings, groups) by KIID.
pub fn index(board: &Board) -> BoardIndex {
    let mut map: HashMap<String, Entry> = HashMap::new();

    for fp in &board.footprints {
        // Footprint anchor (fp.pos) — where the footprint sits; adequate for a
        // flash box without the (ctx-dependent) full footprint bbox.
        map.insert(fp.item.uuid.to_string(), Entry { x: fp.pos.x, y: fp.pos.y, hash: hash_debug(fp) });
    }

    for t in &board.tracks {
        let (uuid, center) = match t {
            TrackItem::Track(tr) => (tr.item.uuid.to_string(), bbox::track_bounding_box(tr).get_center()),
            TrackItem::Arc(a) => (a.track.item.uuid.to_string(), bbox::arc_bounding_box(a).get_center()),
            TrackItem::Via(v) => (v.track.item.uuid.to_string(), bbox::via_bounding_box(v).get_center()),
        };
        map.insert(uuid, Entry { x: center.x, y: center.y, hash: hash_debug(t) });
    }

    for z in &board.zones {
        let c = bbox::zone_bounding_box(z).get_center();
        map.insert(z.item.uuid.to_string(), Entry { x: c.x, y: c.y, hash: hash_debug(z) });
    }

    for d in &board.drawings {
        // Painter bbox gives the center for the common variants; exotic ones
        // (reference image / barcode / point) fall back to (0,0) but are still
        // diffed (the highlight box is then just skipped by the client).
        let (x, y) = bbox::drawing_bounding_box(board, d)
            .map(|b| (b.get_center().x, b.get_center().y))
            .unwrap_or((0, 0));
        map.insert(drawing_uuid(d), Entry { x, y, hash: hash_debug(d) });
    }

    for g in &board.groups {
        map.insert(g.item.uuid.to_string(), Entry { x: 0, y: 0, hash: hash_debug(g) });
    }

    BoardIndex(map)
}

/// Diff `new` against `prev`: added (new KIID), removed (gone KIID), modified
/// (same KIID, different structural hash). Positions come from the board the
/// item lives in (`new` for added/modified, `prev` for removed).
pub fn diff(prev: &BoardIndex, new: &BoardIndex) -> Diff {
    let mut out = Diff::default();
    for (kiid, e) in &new.0 {
        match prev.0.get(kiid) {
            None => out.added.push(Changed { kiid: kiid.clone(), x: e.x, y: e.y }),
            Some(p) if p.hash != e.hash => {
                out.modified.push(Changed { kiid: kiid.clone(), x: e.x, y: e.y })
            }
            Some(_) => {}
        }
    }
    for (kiid, e) in &prev.0 {
        if !new.0.contains_key(kiid) {
            out.removed.push(Changed { kiid: kiid.clone(), x: e.x, y: e.y });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEMO: &str = "/usr/share/kicad/demos/interf_u/interf_u.kicad_pcb";

    fn demo() -> Option<Board> {
        let data = std::fs::read(DEMO).ok()?;
        kicad_pcb::load_board_bytes(&data, DEMO).ok()
    }

    #[test]
    fn identical_boards_have_empty_diff() {
        let Some(board) = demo() else {
            eprintln!("skip: {DEMO} absent");
            return;
        };
        let a = index(&board);
        let b = index(&board);
        assert!(diff(&a, &b).is_empty(), "a board vs itself must be an empty diff");
    }

    #[test]
    fn moving_a_footprint_reports_it_modified() {
        let Some(mut board) = demo() else { return };
        let before = index(&board);
        // Nudge the first footprint; its structural hash must change.
        let uuid = board.footprints[0].item.uuid.to_string();
        board.footprints[0].pos.x += 1_000_000;
        let after = index(&board);
        let d = diff(&before, &after);
        assert!(d.added.is_empty() && d.removed.is_empty());
        assert!(
            d.modified.iter().any(|c| c.kiid == uuid),
            "the moved footprint must be reported modified"
        );
    }

    #[test]
    fn removing_an_item_is_detected() {
        let Some(mut board) = demo() else { return };
        let before = index(&board);
        let uuid = board.footprints[0].item.uuid.to_string();
        board.footprints.remove(0);
        let after = index(&board);
        let d = diff(&before, &after);
        assert!(d.removed.iter().any(|c| c.kiid == uuid), "removed footprint must be detected");
    }
}
