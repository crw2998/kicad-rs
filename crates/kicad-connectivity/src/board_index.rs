//! A flat, index-addressable view of the connectable items on a [`Board`].
//!
//! The C++ connectivity engine works with raw `BOARD_CONNECTED_ITEM*` pointers.
//! In Rust we instead assign every connectable item a stable `usize` id and
//! store a lightweight descriptor ([`BoardItemRef`]) that records how to reach
//! the underlying data in the immutable [`Board`].

use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pad::Pad;
use kicad_pcb::pcb_shape::PcbShape;
use kicad_pcb::pcb_track::{PcbArc, PcbTrack, PcbVia};
use kicad_pcb::zone::Zone;

/// Locator for a connectable board item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BoardItemRef {
    /// `board.tracks[i]` as a plain track.
    Track(usize),
    /// `board.tracks[i]` as an arc.
    Arc(usize),
    /// `board.tracks[i]` as a via.
    Via(usize),
    /// `board.footprints[f].pads[p]`.
    Pad(usize, usize),
    /// `board.zones[z]`.
    Zone(usize),
    /// `board.drawings[d]` as a copper shape.
    Shape(usize),
}

/// `KICAD_T`-style discriminant for connectivity decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemKind {
    Track,
    Arc,
    Via,
    Pad,
    Zone,
    Shape,
}

impl BoardItemRef {
    pub fn kind(&self) -> ItemKind {
        match self {
            BoardItemRef::Track(_) => ItemKind::Track,
            BoardItemRef::Arc(_) => ItemKind::Arc,
            BoardItemRef::Via(_) => ItemKind::Via,
            BoardItemRef::Pad(..) => ItemKind::Pad,
            BoardItemRef::Zone(_) => ItemKind::Zone,
            BoardItemRef::Shape(_) => ItemKind::Shape,
        }
    }
}

/// Accessors that resolve a [`BoardItemRef`] against a [`Board`].
pub struct BoardAccess<'b> {
    pub board: &'b Board,
}

impl<'b> BoardAccess<'b> {
    pub fn new(board: &'b Board) -> Self {
        BoardAccess { board }
    }

    pub fn track(&self, i: usize) -> &'b PcbTrack {
        match &self.board.tracks[i] {
            TrackItem::Track(t) => t,
            TrackItem::Arc(a) => &a.track,
            TrackItem::Via(v) => &v.track,
        }
    }

    pub fn plain_track(&self, i: usize) -> Option<&'b PcbTrack> {
        match &self.board.tracks[i] {
            TrackItem::Track(t) => Some(t),
            _ => None,
        }
    }

    pub fn arc(&self, i: usize) -> Option<&'b PcbArc> {
        match &self.board.tracks[i] {
            TrackItem::Arc(a) => Some(a),
            _ => None,
        }
    }

    pub fn via(&self, i: usize) -> Option<&'b PcbVia> {
        match &self.board.tracks[i] {
            TrackItem::Via(v) => Some(v),
            _ => None,
        }
    }

    pub fn pad(&self, f: usize, p: usize) -> &'b Pad {
        &self.board.footprints[f].pads[p]
    }

    pub fn zone(&self, z: usize) -> &'b Zone {
        &self.board.zones[z]
    }

    pub fn shape(&self, d: usize) -> Option<&'b PcbShape> {
        match &self.board.drawings[d] {
            BoardDrawingItem::Shape(s) => Some(s),
            _ => None,
        }
    }

    /// `BOARD_CONNECTED_ITEM::GetNetCode`.
    pub fn net_code(&self, r: BoardItemRef) -> i32 {
        match r {
            BoardItemRef::Track(i) | BoardItemRef::Arc(i) | BoardItemRef::Via(i) => {
                self.track(i).connected.net_code
            }
            BoardItemRef::Pad(f, p) => self.pad(f, p).connected.net_code,
            BoardItemRef::Zone(z) => self.zone(z).connected.net_code,
            BoardItemRef::Shape(d) => {
                self.shape(d).map(|s| s.connected.net_code).unwrap_or(0)
            }
        }
    }

    /// `BOARD_CONNECTED_ITEM::GetLayerSet`.
    pub fn layer_set(&self, r: BoardItemRef) -> Lset {
        match r {
            BoardItemRef::Track(i) | BoardItemRef::Arc(i) => {
                Lset::from_layers(&[self.track(i).item.layer])
            }
            BoardItemRef::Via(i) => {
                // Vias don't persist a padstack.layer_set; build the copper
                // span between the via's top and bottom layers (mirror
                // PCB_VIA::GetLayerSet, which spans TopLayer..BottomLayer).
                let v = self.via(i).unwrap();
                via_layer_set(v)
            }
            BoardItemRef::Pad(f, p) => self.pad(f, p).padstack.layer_set,
            BoardItemRef::Zone(z) => self.zone(z).layer_set,
            BoardItemRef::Shape(d) => {
                Lset::from_layers(&[self.shape(d).unwrap().item.layer])
            }
        }
    }

    /// `BOARD_ITEM::IsOnLayer`.
    pub fn is_on_layer(&self, r: BoardItemRef, layer: PcbLayerId) -> bool {
        self.layer_set(r).test(layer)
    }
}

/// Copper-layer span of a via between its top and bottom layers, mirroring
/// `PCB_VIA::GetLayerSet`. Through vias (F_Cu..B_Cu) yield all copper layers;
/// blind/buried vias yield the inclusive copper sub-range.
fn via_layer_set(v: &PcbVia) -> Lset {
    let (top, bot) = v.layer_pair();
    let top = top.unwrap_or(PcbLayerId::FCu);
    let bot = bot.unwrap_or(PcbLayerId::BCu);

    // Through via short-circuit: full copper mask.
    if top == PcbLayerId::FCu && bot == PcbLayerId::BCu {
        return Lset::all_cu();
    }

    // Copper layer ordinal: F_Cu first, then inner layers by id, B_Cu last.
    let ord = |l: PcbLayerId| -> i64 {
        if l == PcbLayerId::FCu {
            -1
        } else if l == PcbLayerId::BCu {
            i64::MAX
        } else {
            l.as_i32() as i64
        }
    };
    let (lo, hi) = {
        let (a, b) = (ord(top), ord(bot));
        if a <= b {
            (a, b)
        } else {
            (b, a)
        }
    };
    let mut set = Lset::new();
    for layer in Lset::all_cu().iter() {
        let o = ord(layer);
        if o >= lo && o <= hi {
            set.set(layer);
        }
    }
    set
}
