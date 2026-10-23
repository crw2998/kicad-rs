//! Ported from `pcbnew/router/pns_kicad_iface.cpp` — the **headless** board
//! adapter: the parts of `PNS_KICAD_IFACE_BASE` / `PNS_PCBNEW_RULE_RESOLVER`
//! that have no GUI/view dependency.
//!
//! Three pieces, mirroring the C++:
//!
//! * [`BoardWorld`] — `SyncWorld`: walks a [`kicad_pcb::Board`] and populates a
//!   [`World`] with `SOLID`/`SEGMENT`/`ARC`/`VIA` items (`syncPad`/`syncTrack`/
//!   `syncArc`/`syncVia`) and rule-area keepout solids (`syncZone`). It records
//!   the PNS-item ↔ board-item mapping the resolver needs.
//! * [`BoardRuleResolver`] — `PNS_PCBNEW_RULE_RESOLVER`: implements
//!   [`RuleResolver`] on top of kicad-drc's `DrcEngine`
//!   (`Clearance`/`QueryConstraint`/`DpCoupledNet`/`NetName`) with the same
//!   clearance aggregation + cache as C++.
//! * [`BoardIface`] — `PNS_KICAD_IFACE_BASE`: the layer/net mapping half of
//!   [`BoardRouterIface`]. Plus [`commit_routing`] — `CommitRouting`.
//!
//! ## Layer mapping (`GetPNSLayerFromBoardLayer`, C++ lines 3018-3045)
//!
//! Board copper layer ids are `F_Cu = 0`, `B_Cu = 2`, `In{n}_Cu = (n+1)*2`.
//! PNS layers are a dense `0..copper_layer_count`:
//! `F_Cu -> 0`, `B_Cu -> copper_layer_count-1`, `In{n}_Cu -> board_layer/2-1`;
//! inverse: `0 -> F_Cu`, `last -> B_Cu`, `k -> (k+1)*2`.
//!
//! ## Deviations (`NOTE(kicad parity)` in code)
//!
//! * Text/dimension sync is not ported — the regression fixtures are
//!   copper-routing cases. **Graphic shapes on `Edge.Cuts`/`Margin` ARE synced**
//!   since R4 (see [`sync_board_edges`] and [`crate::pns_board_edges`]); copper
//!   graphics on copper layers still are not.
//! * `Clearance`/`QueryConstraint` delegate to `DrcEngine::eval_rules`; the
//!   same-net / free-pad short-circuit, hole/copper double query and
//!   clearance-epsilon are ported exactly. A pair in which exactly one side is
//!   a board edge resolves through `EDGE_CLEARANCE` instead of `CLEARANCE`,
//!   matching `PNS_PCBNEW_RULE_RESOLVER::Clearance`
//!   (`pns_kicad_iface.cpp:938`); four narrow differences in *how* that query
//!   is shaped (argument order, layer argument, hole+edge aggregation, free
//!   pads) are enumerated at the call site and in COVERAGE.md. The physical
//!   variants still resolve to "no extra constraint" headless.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use kicad_math::{OwnedShape, Seg, ShapeArc, ShapeSegment, ShapeSimple, Vector2I};

use kicad_connectivity::effective_shape::{pad_effective_shape, pad_shape_pos};
use kicad_drc::board_adapter::PreparedDrc;
use kicad_drc::drc_rule::{DrcConstraintType, Severity};
use kicad_drc::engine::match_dp_suffix;
use kicad_drc::item::{DrcItem, KicadT, PadKind, ViaKind};

use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pad::Pad;
use kicad_pcb::padstack::{PadAttrib, PadstackMode};
use kicad_pcb::pcb_track::{PcbArc, PcbTrack, PcbVia};
use kicad_pcb::zone::Zone;

use crate::pns_arc::Arc as PnsArc;
use crate::pns_hole::Hole;
use crate::pns_item::{BoardItemRef, ItemId, ItemView, NetHandle, PnsShape, MK_LOCKED};
use crate::pns_layerset::LayerRange;
use crate::pns_node::{Constraint, ConstraintType, NodeId, RuleResolver, World};
use crate::pns_router::BoardRouterIface;
use crate::pns_segment::Segment;
use crate::pns_sizes_settings::SizesSettings;
use crate::pns_solid::Solid;
use crate::pns_via::{StackMode, UnconnectedLayerMode, Via, ViaType};

const F_CU: i32 = PcbLayerId::FCu as i32; // 0
const B_CU: i32 = PcbLayerId::BCu as i32; // 2

/// A snapshot of the per-board-item data the resolver needs to build a
/// [`DrcItem`] for a PNS item.
#[derive(Clone)]
pub struct BoardItemRecord {
    pub drc: DrcItem,
    pub net_code: i32,
    pub uuid: String,
}

/// `PNS::NET_HANDLE` encoding: `net_code + 1` so genuine net code 0
/// (unconnected) maps to `None` while routed nets get a non-null handle.
fn net_handle_for(net_code: i32) -> Option<NetHandle> {
    if net_code <= 0 {
        None
    } else {
        Some(NetHandle((net_code as u64) + 1))
    }
}

fn net_code_of_handle(h: Option<NetHandle>) -> i32 {
    match h {
        Some(NetHandle(v)) if v != 0 => (v - 1) as i32,
        _ => -1,
    }
}

/// The synced world plus the board-item bookkeeping the resolver consumes.
pub struct BoardWorld {
    pub world: World,
    pub records: Rc<HashMap<u64, BoardItemRecord>>,
    pub net_names: Rc<HashMap<i32, String>>,
    pub copper_layer_count: i32,
    pub synced_ids: Vec<ItemId>,
    /// Board KIID string -> the (first) arena id synced for it. Used by the
    /// replay harness to resolve `FindItemByParent(uuid)`.
    pub uuid_to_item: HashMap<String, ItemId>,
}

/// `GetPNSLayerFromBoardLayer` (C++ pns_kicad_iface.cpp:3033).
pub fn pns_layer_from_board_layer(board_layer: i32, copper_layer_count: i32) -> i32 {
    if board_layer < 0 {
        return -1;
    }
    if board_layer == F_CU {
        return 0;
    }
    if board_layer == B_CU {
        return copper_layer_count - 1;
    }
    (board_layer / 2) - 1
}

/// `GetBoardLayerFromPNSLayer` (C++ pns_kicad_iface.cpp:3018).
pub fn board_layer_from_pns_layer(pns_layer: i32, copper_layer_count: i32) -> i32 {
    if pns_layer < 0 || pns_layer >= copper_layer_count {
        return PcbLayerId::UndefinedLayer as i32;
    }
    if pns_layer == 0 {
        return F_CU;
    }
    if pns_layer == copper_layer_count - 1 {
        return B_CU;
    }
    (pns_layer + 1) * 2
}

fn layers_from_board(start: i32, end: i32, ccount: i32) -> LayerRange {
    LayerRange::new(
        pns_layer_from_board_layer(start, ccount),
        pns_layer_from_board_layer(end, ccount),
    )
}

fn pad_copper_layers(pad: &Pad) -> Vec<PcbLayerId> {
    pad.padstack.layer_set.iter().filter(|l| l.is_copper()).collect()
}

impl BoardWorld {
    /// `ROUTER::SyncWorld` — build a fresh `World` from the board with the given
    /// resolver already installed.
    pub fn sync(board: &Board, resolver: Rc<dyn RuleResolver>) -> BoardWorld {
        let ccount = board.copper_layer_count();
        let mut world = World::new();
        world.set_rule_resolver(resolver);
        let root = world.root();

        let mut records: HashMap<u64, BoardItemRecord> = HashMap::new();
        let mut net_names: HashMap<i32, String> = HashMap::new();
        for net in board.net_info.iter() {
            net_names.insert(net.net_code, net.net_name.clone());
        }

        let mut synced_ids = Vec::new();
        let mut next_key: u64 = 1;

        // R3-24 — the board outline FIRST, so every later collision query sees
        // it. Without this the router routed straight off the edge of the board.
        sync_board_edges(
            &mut world,
            root,
            board,
            ccount,
            &mut next_key,
            &mut records,
            &mut synced_ids,
        );

        for zone in &board.zones {
            sync_zone(&mut world, root, zone, ccount, &mut next_key, &mut records, &mut synced_ids);
        }

        for fp in &board.footprints {
            for pad in &fp.pads {
                sync_pad(&mut world, root, pad, ccount, &mut next_key, &mut records, &mut synced_ids);
            }
            for zone in &fp.zones {
                sync_zone(&mut world, root, zone, ccount, &mut next_key, &mut records, &mut synced_ids);
            }
        }

        for item in &board.tracks {
            match item {
                TrackItem::Track(t) => {
                    sync_track(&mut world, root, t, ccount, &mut next_key, &mut records, &mut synced_ids)
                }
                TrackItem::Arc(a) => {
                    sync_arc(&mut world, root, a, ccount, &mut next_key, &mut records, &mut synced_ids)
                }
                TrackItem::Via(v) => {
                    sync_via(&mut world, root, v, ccount, &mut next_key, &mut records, &mut synced_ids)
                }
            }
        }

        // Build the UUID -> arena id map (first item synced for each board
        // KIID; matches the C++ FindItemByParent lookup target).
        let mut uuid_to_item: HashMap<String, ItemId> = HashMap::new();
        for &id in &synced_ids {
            let view = world.arena().view(id);
            if let Some(p) = view.base().parent {
                if let Some(rec) = records.get(&p.id) {
                    uuid_to_item.entry(rec.uuid.clone()).or_insert(id);
                }
            }
        }

        BoardWorld {
            world,
            records: Rc::new(records),
            net_names: Rc::new(net_names),
            copper_layer_count: ccount,
            synced_ids,
            uuid_to_item,
        }
    }
}

fn make_board_ref(key: u64) -> BoardItemRef {
    BoardItemRef { id: key, on_edge_cuts: false }
}

fn alloc_record(
    next_key: &mut u64,
    records: &mut HashMap<u64, BoardItemRecord>,
    drc: DrcItem,
    net_code: i32,
    uuid: String,
) -> u64 {
    let key = *next_key;
    *next_key += 1;
    records.insert(key, BoardItemRecord { drc, net_code, uuid });
    key
}

/// `syncTrack`.
fn sync_track(
    world: &mut World,
    root: NodeId,
    track: &PcbTrack,
    ccount: i32,
    next_key: &mut u64,
    records: &mut HashMap<u64, BoardItemRecord>,
    synced_ids: &mut Vec<ItemId>,
) {
    if track.start == track.end {
        return;
    }
    let net_code = track.connected.net_code;
    let mut seg = Segment::new(Seg::new(track.start, track.end), net_handle_for(net_code));
    seg.set_width(track.width);
    seg.base.set_layer(pns_layer_from_board_layer(track.item.layer as i32, ccount));
    if track.item.is_locked {
        seg.base.marker |= MK_LOCKED;
    }
    let key = alloc_record(next_key, records, drc_for_track(track), net_code, track.item.uuid.as_string());
    seg.base.set_parent(Some(make_board_ref(key)));
    if let Some(id) = world.add_segment(root, seg, true) {
        synced_ids.push(id);
    }
}

/// `syncArc`.
fn sync_arc(
    world: &mut World,
    root: NodeId,
    arc: &PcbArc,
    ccount: i32,
    next_key: &mut u64,
    records: &mut HashMap<u64, BoardItemRecord>,
    synced_ids: &mut Vec<ItemId>,
) {
    let net_code = arc.track.connected.net_code;
    let shape = ShapeArc::from_three_points(arc.track.start, arc.mid, arc.track.end, arc.track.width);
    let mut a = PnsArc::new(shape, net_handle_for(net_code));
    a.base.set_layer(pns_layer_from_board_layer(arc.track.item.layer as i32, ccount));
    if arc.track.item.is_locked {
        a.base.marker |= MK_LOCKED;
    }
    let key = alloc_record(next_key, records, drc_for_track(&arc.track), net_code, arc.track.item.uuid.as_string());
    a.base.set_parent(Some(make_board_ref(key)));
    if let Some(id) = world.add_arc(root, a, true) {
        synced_ids.push(id);
    }
}

/// `syncVia`.
fn sync_via(
    world: &mut World,
    root: NodeId,
    via: &PcbVia,
    ccount: i32,
    next_key: &mut u64,
    records: &mut HashMap<u64, BoardItemRecord>,
    synced_ids: &mut Vec<ItemId>,
) {
    let net_code = via.track.connected.net_code;
    let (top, bottom) = via.layer_pair();
    let top = top.map(|l| l as i32).unwrap_or(F_CU);
    let bottom = bottom.map(|l| l as i32).unwrap_or(B_CU);
    let drill = via.drill_value().unwrap_or(0);

    let mut v = Via::new(
        via.track.start,
        layers_from_board(top, bottom, ccount),
        0,
        drill,
        net_handle_for(net_code),
        pcb_via_type(via),
    );
    v.set_unconnected_layer_mode(pcb_unconnected_mode(via));
    // Mirror syncTrack/syncArc (and upstream `syncVia`'s
    // `via->Mark( IsLocked() ? MK_LOCKED : 0 )`): a locked board via must not be
    // shoved. `SHOVE::pushOrShoveVia` bails (`MK_LOCKED` -> TryWalk) on it, so
    // `freeze`-ing a net also pins its vias, not just its segments.
    if via.track.item.is_locked {
        v.base.marker |= MK_LOCKED;
    }

    match via.padstack.mode {
        PadstackMode::Normal => {
            v.set_diameter(0, via.width(PcbLayerId::FCu));
        }
        PadstackMode::FrontInnerBack => {
            if matches!(pcb_via_type(via), ViaType::Blind | ViaType::Buried) {
                v.set_diameter(0, via.width(PcbLayerId::In1Cu));
            } else {
                v.set_stack_mode(StackMode::FrontInnerBack);
                for layer in via.padstack.unique_layers() {
                    v.set_diameter(pns_layer_from_board_layer(layer as i32, ccount), via.width(layer));
                }
            }
        }
        PadstackMode::Custom => {
            v.set_stack_mode(StackMode::FrontInnerBack);
            for layer in via.padstack.unique_layers() {
                v.set_diameter(pns_layer_from_board_layer(layer as i32, ccount), via.width(layer));
            }
        }
    }

    let key = alloc_record(next_key, records, drc_for_via(via, ccount), net_code, via.track.item.uuid.as_string());
    v.base.set_parent(Some(make_board_ref(key)));
    let id = world.add_via(root, v);
    synced_ids.push(id);
}

/// `syncPad`.
fn sync_pad(
    world: &mut World,
    root: NodeId,
    pad: &Pad,
    ccount: i32,
    next_key: &mut u64,
    records: &mut HashMap<u64, BoardItemRecord>,
    synced_ids: &mut Vec<ItemId>,
) {
    let drill = pad.padstack.drill.size.x;
    let cu_layers = pad_copper_layers(pad);

    if cu_layers.is_empty() && drill == 0 {
        return;
    }

    let routable = !matches!(pad.attribute, PadAttrib::Npth);
    match pad.attribute {
        PadAttrib::Pth | PadAttrib::Npth => {}
        PadAttrib::Conn | PadAttrib::Smd => {
            if cu_layers.is_empty() {
                return;
            }
        }
    }

    let net_code = pad.connected.net_code;
    let net = net_handle_for(net_code);
    let key = alloc_record(next_key, records, drc_for_pad(pad), net_code, pad.item.uuid.as_string());

    let through = matches!(pad.attribute, PadAttrib::Pth | PadAttrib::Npth);
    let span_layers = LayerRange::new(0, ccount - 1);

    for &layer in &cu_layers {
        let eff = pad_effective_shape(pad, layer);
        let shapes = eff.shapes();
        if shapes.is_empty() {
            continue;
        }

        let mut solid = Solid::new();
        solid.base.routable = routable;
        solid.base.net = net;
        if pad.padstack.mode == PadstackMode::Custom {
            solid.base.set_layer(pns_layer_from_board_layer(layer as i32, ccount));
        } else if through {
            solid.base.layers = span_layers;
        } else {
            solid.base.set_layer(pns_layer_from_board_layer(layer as i32, ccount));
        }
        solid.orientation = pad.padstack.orientation;
        if pad.length_pad_to_die != 0 {
            solid.pad_to_die = pad.length_pad_to_die;
        }
        solid.set_pos(pad_shape_pos(pad, layer));

        if shapes.len() == 1 {
            solid.set_shape(PnsShape::Primitive(shapes[0].clone()));
        } else {
            solid.set_shape(PnsShape::Compound(eff.to_compound()));
        }

        if drill > 0 {
            if let Some(h) = make_pad_hole(pad, ccount) {
                solid.set_hole(h);
            }
        }

        solid.base.set_parent(Some(make_board_ref(key)));
        let id = world.add_solid(root, solid);
        synced_ids.push(id);

        // Non-custom through pads emit a single full-span SOLID, matching the
        // C++ "one SOLID per pad" for normal/FIB padstacks.
        if through && pad.padstack.mode != PadstackMode::Custom {
            break;
        }
    }
}

fn make_pad_hole(pad: &Pad, ccount: i32) -> Option<Hole> {
    let d = pad.padstack.drill.size;
    if d.x <= 0 {
        return None;
    }
    let layers = LayerRange::new(0, ccount - 1);
    if d.x == d.y || d.y <= 0 {
        Some(Hole::make_circular_hole(pad.pos, d.x / 2, layers))
    } else {
        let half = d.x.min(d.y) / 2;
        let (a, b) = if d.x > d.y {
            (
                Vector2I::new(pad.pos.x - (d.x - d.y) / 2, pad.pos.y),
                Vector2I::new(pad.pos.x + (d.x - d.y) / 2, pad.pos.y),
            )
        } else {
            (
                Vector2I::new(pad.pos.x, pad.pos.y - (d.y - d.x) / 2),
                Vector2I::new(pad.pos.x, pad.pos.y + (d.y - d.x) / 2),
            )
        };
        let seg = ShapeSegment::from_seg(Seg::new(a, b), half * 2);
        let mut h = Hole::new(PnsShape::Primitive(OwnedShape::Segment(seg)));
        h.base.layers = layers;
        Some(h)
    }
}

/// `syncZone` — only rule-area keepouts blocking copper become obstacles.
fn sync_zone(
    world: &mut World,
    root: NodeId,
    zone: &Zone,
    ccount: i32,
    next_key: &mut u64,
    records: &mut HashMap<u64, BoardItemRecord>,
    synced_ids: &mut Vec<ItemId>,
) {
    if !zone.is_rule_area {
        return;
    }
    if !zone.do_not_allow_tracks && !zone.do_not_allow_vias && !zone.do_not_allow_pads {
        return;
    }
    let cu_layers: Vec<PcbLayerId> = zone.layer_set.iter().filter(|l| l.is_copper()).collect();
    if cu_layers.is_empty() {
        return;
    }

    let key = alloc_record(next_key, records, drc_for_zone(zone), -1, zone.item.uuid.as_string());

    for outline_idx in 0..zone.poly.outline_count() {
        let outline = zone.poly.outline(outline_idx);
        if outline.point_count() < 3 {
            continue;
        }
        let simple = ShapeSimple::from_chain(outline);
        for &layer in &cu_layers {
            let mut solid = Solid::new();
            solid.base.routable = false;
            solid.base.net = None;
            solid.base.set_layer(pns_layer_from_board_layer(layer as i32, ccount));
            solid.set_shape(PnsShape::Primitive(OwnedShape::Simple(simple.clone())));
            solid.base.set_parent(Some(make_board_ref(key)));
            let id = world.add_solid(root, solid);
            synced_ids.push(id);
        }
    }
}

/// `syncGraphicalItem` restricted to the board OUTLINE — R3-24.
///
/// Every `Edge.Cuts`/`Margin` primitive (see [`crate::pns_board_edges`], the
/// decomposition shared with kicad-drc's `copper_edge_clearance` test) becomes a
/// `SOLID` that
///
/// * spans **all** copper layers (a milled edge cuts the whole stack), matching
///   `solid->SetLayers( PNS_LAYER_RANGE( 0, m_board->GetCopperLayerCount() - 1 ) )`
///   at `pns_kicad_iface.cpp:2035` for an `Edge_Cuts`/`Margin` graphic;
/// * carries **no net**, so the same-net short-circuit in `collideSimple` can
///   never wave it through. NOTE(kicad parity / deviation): the C++ writes
///   `solid->SetNet( aItem->GetNet() )` (`pns_kicad_iface.cpp:2056`), which for
///   an outline shape is the board's net-0 `NETINFO_ITEM` — a non-null handle.
///   This port maps net code 0 to `None` everywhere (see the net-handle mapping
///   in COVERAGE.md), so the outline ends up net-less. The two agree except for
///   copper that is *itself* on net 0, which the C++ would treat as same-net
///   with the outline and wave through;
/// * is **not routable** (`solid->SetRoutable( false )`,
///   `pns_kicad_iface.cpp:2036`), so it never links into a joint and can never
///   be picked as a routing anchor or shoved;
/// * has a parent whose `on_edge_cuts` flag is **true**, which is what makes
///   the resolver reach for `EDGE_CLEARANCE` (rather than copper `CLEARANCE`)
///   and what arms the castellation short-circuit in `ITEM::collideSimple`
///   (`pns_item.cpp:229`, `:251`).
///
/// Castellated pads' holes are registered as `NODE::AddEdgeExclusion` shapes
/// (`pns_kicad_iface.cpp:2342-2346`, `pns_node.cpp:791`) so the one legal way
/// to cross the outline keeps working.
///
/// NOTE(kicad parity / deviation): `on_edge_cuts` carries *two* C++ predicates
/// that are not the same predicate upstream, and we set it for both `Edge.Cuts`
/// and `Margin` shapes plus slotted-NPTH milled edges:
///
/// * the resolver's `isEdge()` (`pns_kicad_iface.cpp:453-461`) is
///   `Edge_Cuts || Margin` — we match it;
/// * `checkCastellation` in `ITEM::collideSimple` (`pns_item.cpp:229-230`) is
///   `m_parent->GetLayer() == Edge_Cuts || IsNonPlatedSlot( this )` —
///   **`Margin` is excluded there**. So for a `Margin` graphic overlapping a
///   castellated pad's hole, upstream PNS still collides while we wave the
///   track through.
///
/// We deliberately keep the wider (DRC-shaped) predicate: upstream PNS and
/// upstream DRC genuinely disagree on this case — the DRC's exemption does not
/// look at the edge's layer at all
/// (`drc_test_provider_edge_clearance.cpp:217-225`, reached for `Margin` edges
/// via `:513`) — and this crate's contract is that the router avoids exactly
/// what `pcbr drc` will flag. Narrowing to `Edge_Cuts` would make the router
/// refuse routes the DRC accepts. Recorded in COVERAGE.md.
fn sync_board_edges(
    world: &mut World,
    root: NodeId,
    board: &Board,
    ccount: i32,
    next_key: &mut u64,
    records: &mut HashMap<u64, BoardItemRecord>,
    synced_ids: &mut Vec<ItemId>,
) {
    let model = crate::pns_board_edges::board_edge_model(board);
    let span = LayerRange::new(0, (ccount - 1).max(0));

    for item in &model.items {
        if item.shapes.is_empty() {
            continue;
        }
        // ONE record (and therefore one clearance-cache key, one reported
        // identity) per outline shape, however many primitives it decomposes
        // into — the DRC likewise reports per (item, edge source, position).
        let key = alloc_record(next_key, records, item.drc.clone(), -1, item.uuid.clone());
        for shape in &item.shapes {
            let mut solid = Solid::new();
            solid.base.routable = false;
            solid.base.net = None;
            solid.base.layers = span;
            solid.set_shape(PnsShape::Primitive(shape.clone()));
            solid.base.set_parent(Some(BoardItemRef { id: key, on_edge_cuts: true }));
            let id = world.add_solid(root, solid);
            synced_ids.push(id);
        }
    }

    for hole in &model.castellation_holes {
        world.add_edge_exclusion(root, PnsShape::Primitive(hole.clone()));
    }
}

// ---- DrcItem builders ----

fn lset_single(layer: PcbLayerId) -> Lset {
    let mut s = Lset::new();
    s.set(layer);
    s
}

fn drc_for_track(track: &PcbTrack) -> DrcItem {
    DrcItem {
        kicad_type: Some(KicadT::Trace),
        layer: Some(track.item.layer),
        layer_set: lset_single(track.item.layer),
        net_code: Some(track.connected.net_code),
        width: Some(track.width),
        // H3.6 — `BOARD_CONNECTED_ITEM`-ness, matching the DRC snapshot
        // (`board_adapter` sets this true for every track/arc/via/pad); a
        // net-0 item that is not `is_connected` fails `hasExactNetclass()` and
        // silently drops the router to the board-minimum clearance.
        is_connected: true,
        on_copper_layer: true,
        ..Default::default()
    }
}

fn drc_for_via(via: &PcbVia, ccount: i32) -> DrcItem {
    let (top, bottom) = via.layer_pair();
    let mut set = Lset::new();
    if let (Some(t), Some(b)) = (top, bottom) {
        for l in kicad_pcb::layer_ids::copper_layer_range(ccount) {
            let li = l as i32;
            if li >= (t as i32).min(b as i32) && li <= (t as i32).max(b as i32) {
                set.set(l);
            }
        }
    }
    DrcItem {
        kicad_type: Some(KicadT::Via),
        layer: top,
        layer_top: top,
        layer_bottom: bottom,
        layer_set: set,
        net_code: Some(via.track.connected.net_code),
        via_kind: Some(pcb_via_kind(via)),
        has_hole: true,
        // H3.6 — see `drc_for_track`.
        is_connected: true,
        on_copper_layer: true,
        ..Default::default()
    }
}

fn drc_for_pad(pad: &Pad) -> DrcItem {
    let pad_kind = match pad.attribute {
        PadAttrib::Pth => PadKind::Pth,
        PadAttrib::Npth => PadKind::Npth,
        PadAttrib::Smd => PadKind::Smd,
        PadAttrib::Conn => PadKind::Conn,
    };
    DrcItem {
        kicad_type: Some(KicadT::Pad),
        layer: Some(pad.item.layer),
        layer_set: pad.padstack.layer_set,
        net_code: Some(pad.connected.net_code),
        pad_kind: Some(pad_kind),
        has_hole: pad.padstack.drill.size.x > 0,
        local_clearance: pad.local_clearance(),
        // H3.6 — see `drc_for_track`.
        is_connected: true,
        on_copper_layer: true,
        ..Default::default()
    }
}

fn drc_for_zone(zone: &Zone) -> DrcItem {
    DrcItem {
        kicad_type: Some(KicadT::Zone),
        layer: Some(zone.item.layer),
        layer_set: zone.layer_set,
        net_code: Some(zone.connected.net_code),
        on_copper_layer: zone.is_on_copper_layer(),
        ..Default::default()
    }
}

fn pcb_via_type(via: &PcbVia) -> ViaType {
    use kicad_pcb::pcb_track::ViaType as PVT;
    match via.via_type {
        PVT::Through => ViaType::Through,
        PVT::Buried => ViaType::Buried,
        PVT::Blind => ViaType::Blind,
        PVT::Microvia => ViaType::MicroVia,
        _ => ViaType::Through,
    }
}

fn pcb_via_kind(via: &PcbVia) -> ViaKind {
    use kicad_pcb::pcb_track::ViaType as PVT;
    match via.via_type {
        PVT::Buried => ViaKind::Buried,
        PVT::Blind => ViaKind::Blind,
        PVT::Microvia => ViaKind::Micro,
        _ => ViaKind::Through,
    }
}

fn pcb_unconnected_mode(via: &PcbVia) -> UnconnectedLayerMode {
    use kicad_pcb::padstack::UnconnectedLayerMode as PM;
    match via.padstack.unconnected_layer_mode {
        PM::KeepAll => UnconnectedLayerMode::KeepAll,
        PM::RemoveAll => UnconnectedLayerMode::RemoveAll,
        PM::RemoveExceptStartAndEnd | PM::StartEndOnly => {
            UnconnectedLayerMode::RemoveExceptStartAndEnd
        }
    }
}

// ============================ rule resolver ============================

/// `PNS_PCBNEW_RULE_RESOLVER` over kicad-drc's `DrcEngine`.
pub struct BoardRuleResolver {
    prepared: PreparedDrc,
    records: Rc<HashMap<u64, BoardItemRecord>>,
    net_names: Rc<HashMap<i32, String>>,
    /// H3.6 — board net code → the effective netclass names the DRC snapshot
    /// resolved for that net (`["Default"]`, or a composite class's
    /// constituents). Router-CREATED items (the head line being placed, every
    /// assembled `LINE` — `World::assemble_line` clears the parent — and
    /// router-made vias) have no board record to read a class off, so without
    /// this they evaluated with EMPTY `netclass_names` and the engine fell back
    /// to the board minimum.
    netclass_by_code: Rc<HashMap<i32, Vec<String>>>,
    copper_layer_count: i32,
    clearance_epsilon: i32,
    clearance_cache: RefCell<HashMap<(u64, u64, bool), i32>>,
    /// Memo for pairs with a parentless side, keyed on everything the
    /// clearance evaluation reads off each item (see `clearance`).
    side_clearance_cache: RefCell<HashMap<SideClearanceKey, i32>>,
}

/// `(a, b, use_epsilon)` for [`BoardRuleResolver`]'s side-keyed memo.
type SideClearanceKey = (ClearanceSideKey, Option<ClearanceSideKey>, bool);

/// One side of a clearance query, reduced to exactly the inputs
/// `BoardRuleResolver::clearance_uncached` reads from it: the board parent
/// (record + edge flag), whether the view is a hole / a via / anything else
/// (`transient_drc` and the hole branches distinguish only those), its layer
/// range, its (hole-delegated) net and its free-pad flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ClearanceSideKey {
    parent: Option<BoardItemRef>,
    kind: u8,
    layers: LayerRange,
    net: Option<NetHandle>,
    free_pad: bool,
}

impl ClearanceSideKey {
    fn of(item: &ItemView<'_>) -> ClearanceSideKey {
        ClearanceSideKey {
            parent: item.base().parent,
            kind: match item {
                ItemView::Hole { .. } => 0,
                ItemView::Via(_) => 1,
                _ => 2,
            },
            layers: item.base().layers,
            net: item.net(),
            free_pad: item.is_free_pad(),
        }
    }
}

impl BoardRuleResolver {
    pub fn new(
        prepared: PreparedDrc,
        records: Rc<HashMap<u64, BoardItemRecord>>,
        net_names: Rc<HashMap<i32, String>>,
        netclass_by_code: Rc<HashMap<i32, Vec<String>>>,
        copper_layer_count: i32,
    ) -> BoardRuleResolver {
        BoardRuleResolver {
            prepared,
            records,
            net_names,
            netclass_by_code,
            copper_layer_count,
            clearance_epsilon: 0,
            clearance_cache: RefCell::new(HashMap::new()),
            side_clearance_cache: RefCell::new(HashMap::new()),
        }
    }

    fn record_of(&self, item: &ItemView<'_>) -> Option<&BoardItemRecord> {
        let parent = item.base().parent?;
        self.records.get(&parent.id)
    }

    /// The netclass names a net code resolves to, falling back to the class the
    /// DRC snapshot gives an item whose net name it does not know (`Default`) —
    /// see `BoardSnapshot::build`'s netclass fixup, which classes EVERY
    /// connected item, net 0 included.
    fn netclass_names_for(&self, net_code: i32) -> Vec<String> {
        self.netclass_by_code
            .get(&net_code)
            .cloned()
            .or_else(|| self.netclass_by_code.get(&0).cloned())
            .unwrap_or_else(|| vec!["Default".to_string()])
    }

    fn drc_item_for(&self, item: &ItemView<'_>) -> DrcItem {
        match self.record_of(item) {
            Some(r) => r.drc.clone(),
            None => {
                // H3.6 — attribute the transient item from its NET, exactly as
                // the DRC snapshot attributes the committed copper, so the
                // routed net's own class clearance binds while the line is
                // being placed instead of only after it is committed.
                let mut drc = transient_drc(item, self.copper_layer_count);
                let code = net_code_of_handle(item.net());
                drc.is_connected = true;
                drc.net_name = Some(self.net_names.get(&code).cloned().unwrap_or_default());
                drc.netclass_names = self.netclass_names_for(code);
                drc
            }
        }
    }
}

fn transient_drc(item: &ItemView<'_>, ccount: i32) -> DrcItem {
    let net_code = net_code_of_handle(item.net());
    let start_pns = item.base().layers.start();
    let board_layer = PcbLayerId::from_i32(board_layer_from_pns_layer(start_pns, ccount))
        .unwrap_or(PcbLayerId::FCu);
    match item {
        ItemView::Via(_) | ItemView::Hole { .. } => DrcItem {
            kicad_type: Some(KicadT::Via),
            layer: Some(board_layer),
            layer_set: lset_single(board_layer),
            net_code: Some(net_code),
            via_kind: Some(ViaKind::Through),
            has_hole: true,
            is_connected: net_code > 0,
            on_copper_layer: true,
            ..Default::default()
        },
        _ => DrcItem {
            kicad_type: Some(KicadT::Trace),
            layer: Some(board_layer),
            layer_set: lset_single(board_layer),
            net_code: Some(net_code),
            is_connected: net_code > 0,
            on_copper_layer: true,
            ..Default::default()
        },
    }
}

/// Is this item one of the board-outline solids [`sync_board_edges`] planted?
fn is_board_edge(item: &ItemView<'_>) -> bool {
    item.base().parent.map(|p| p.on_edge_cuts).unwrap_or(false)
}

impl BoardRuleResolver {
    /// The body of [`RuleResolver::clearance`]: the rule-engine evaluation,
    /// with the memo lookups/inserts left to the caller.
    fn clearance_uncached(&self, a: &ItemView, b: Option<&ItemView>, use_epsilon: bool) -> i32 {
        // R3-24 — BOARD EDGE. A pair with exactly one board-outline side is
        // governed by `EDGE_CLEARANCE` — NOT by copper `CLEARANCE`, which would
        // silently resolve to the board-minimum copper clearance and let the
        // router shave the outline.
        //
        // Verified against `PNS_PCBNEW_RULE_RESOLVER::Clearance`
        // (`pns_kicad_iface.cpp:865`, pinned commit
        // 87de73b20bb971b71dcf7f67d54867249acbeb98; the same code at tag 9.0.2,
        // `pns_kicad_iface.cpp:494`, so this is NOT a version gap): line 938
        // queries `CT_EDGE_CLEARANCE` whenever `isEdge( aA ) ||
        // IsNonPlatedSlot( aA ) || isEdge( aB ) || IsNonPlatedSlot( aB )`
        // (9.0.2: `:557`), and copper `CT_CLEARANCE` at line 928 is gated on
        // `isCopper( aA ) && ( !aB || isCopper( aB ) )` — which an
        // `Edge_Cuts`/`Margin` parent fails (`isCopper`,
        // `pns_kicad_iface.cpp:433-441`: `!parent || parent->IsOnCopperLayer()`).
        // So an edge/copper pair really does get EDGE_CLEARANCE and never
        // copper CLEARANCE. The finding is confirmed.
        //
        // NOTE(kicad parity / deviation): the *shape* of the query differs
        // from upstream PNS in four ways, all of them deliberate and all of
        // them in the direction of agreeing with kicad-drc's
        // `copper_edge_clearance` provider, which is what `pcbr drc` runs
        // against the committed copper:
        //
        //  1. ARGUMENT ORDER. Upstream PNS passes the pair in its natural
        //     order (`QueryConstraint( …, aA, aB, layer, … )`,
        //     `pns_kicad_iface.cpp:940` → `EvalRules( hostType, parentA,
        //     parentB, board_layer )`, `:749`), so which side a custom rule
        //     sees as `A.` depends on the caller. The DRC provider always puts
        //     the edge first (`drc_test_provider_edge_clearance.cpp:208`,
        //     `EvalRules( aConstraintType, edge, item, UNDEFINED_LAYER )`). We
        //     follow the DRC.
        //  2. LAYER. Upstream PNS loops the non-edge item's copper layers
        //     (`pns_kicad_iface.cpp:893-896` picks `aB->Layers()` when `aA` is
        //     the edge) and takes the max. The DRC uses `UNDEFINED_LAYER` and
        //     says why (`drc_test_provider_edge_clearance.cpp:92-96`: the
        //     constraint is layer-agnostic). We follow the DRC. Observable
        //     only with a layer-conditional `edge_clearance` rule.
        //  3. HOLE + EDGE. When the copper side is a drilled hole, upstream
        //     PNS takes `max( CT_HOLE_CLEARANCE, CT_EDGE_CLEARANCE )` — the
        //     hole branch at `:918-925` has no `else` before `:938`, as its own
        //     comment at `:937` says. We return EDGE_CLEARANCE alone. Upstream
        //     is stricter here than its own DRC, which never tests a plated via
        //     hole against an edge.
        //  4. FREE PAD. Upstream suppresses EDGE_CLEARANCE entirely when
        //     either side is a free pad (`freePad` at `:904` gating the whole
        //     block at `:908`); we do not.
        //
        // Two edges never collide with each other (both are static,
        // non-routable geometry and PNS only ever tests world-vs-head), so
        // that pair is -1; upstream would fall into the `isEdge( aA ) ||
        // isEdge( aB )` branch, but the call cannot arise.
        //
        // Physical-clearance constraints are not folded in either — see the
        // crate-level deviation list.
        let a_edge = is_board_edge(a);
        let b_edge = b.map(is_board_edge).unwrap_or(false);
        if a_edge || b_edge {
            let rv = if a_edge && b_edge {
                -1
            } else {
                let (edge, other) = if a_edge { (a, b) } else { (b.unwrap(), Some(a)) };
                let drc_edge = self.drc_item_for(edge);
                let drc_other = other.map(|v| self.drc_item_for(v));
                let c = self.prepared.engine.eval_rules(
                    DrcConstraintType::EdgeClearance,
                    Some(&drc_edge),
                    drc_other.as_ref(),
                    PcbLayerId::UndefinedLayer,
                );
                // Mirrors the DRC provider's own skip: an ignored severity or a
                // negative minimum means "no edge rule here".
                if c.severity() == Severity::Ignore || c.value().min() < 0 {
                    -1
                } else {
                    let mut v = c.value().min();
                    if use_epsilon && v > 0 {
                        v = (v - self.clearance_epsilon).max(0);
                    }
                    v
                }
            };
            return rv;
        }

        let ccount = self.copper_layer_count;
        let drc_a = self.drc_item_for(a);
        let drc_b = b.map(|v| self.drc_item_for(v));

        let net_a = a.net();
        let net_b = b.and_then(|x| x.net());
        let same_net = net_a.is_some() && net_a == net_b;
        let free_pad = a.is_free_pad() || b.map(|x| x.is_free_pad()).unwrap_or(false);

        let layers = match b {
            None => a.base().layers,
            Some(bv) => a.base().layers.intersection(&bv.base().layers),
        };

        let is_hole_a = matches!(a, ItemView::Hole { .. });
        let is_hole_b = matches!(b, Some(ItemView::Hole { .. }));
        let drilled_a = is_hole_a || drc_a.has_hole;
        let drilled_b = is_hole_b || drc_b.as_ref().map(|d| d.has_hole).unwrap_or(false);

        let mut rv = 0;
        let start = layers.start().max(0);
        let end = layers.end();
        for pns_layer in start..=end {
            let board_layer = PcbLayerId::from_i32(board_layer_from_pns_layer(pns_layer, ccount))
                .unwrap_or(PcbLayerId::FCu);

            if !same_net && !free_pad {
                if drilled_a && drilled_b {
                    let c = self.prepared.engine.eval_rules(
                        DrcConstraintType::HoleToHole,
                        Some(&drc_a),
                        drc_b.as_ref(),
                        board_layer,
                    );
                    rv = rv.max(c.value.min());
                } else if is_hole_a || is_hole_b {
                    let c = self.prepared.engine.eval_rules(
                        DrcConstraintType::HoleClearance,
                        Some(&drc_a),
                        drc_b.as_ref(),
                        board_layer,
                    );
                    rv = rv.max(c.value.min());
                }
                let c = self.prepared.engine.eval_rules(
                    DrcConstraintType::Clearance,
                    Some(&drc_a),
                    drc_b.as_ref(),
                    board_layer,
                );
                rv = rv.max(c.value.min());
            }
        }

        if (same_net || free_pad) && rv == 0 {
            rv = -1;
        }

        if use_epsilon && rv > 0 {
            rv = (rv - self.clearance_epsilon).max(0);
        }
        rv
    }
}

impl RuleResolver for BoardRuleResolver {
    fn clearance(&self, a: &ItemView, b: Option<&ItemView>, use_epsilon: bool) -> i32 {
        let ka = a.base().parent.map(|p| p.id);
        let kb = b.and_then(|x| x.base().parent).map(|p| p.id);
        if let (Some(ka), Some(kb)) = (ka, kb) {
            let key = (ka.min(kb), ka.max(kb), use_epsilon);
            if let Some(&v) = self.clearance_cache.borrow().get(&key) {
                return v;
            }
            let rv = self.clearance_uncached(a, b, use_epsilon);
            self.clearance_cache.borrow_mut().insert(key, rv);
            return rv;
        }

        // A pair with a router-created side (the head being placed, an
        // assembled/shoved LINE, a router-made via — none has a board parent).
        // NOTE(kicad parity): `PNS_PCBNEW_RULE_RESOLVER::Clearance` keys its
        // cache on the two PNS item pointers, so every new head segment misses
        // and re-runs `EvalRules`. The result is a pure function of what
        // `clearance_uncached` reads off each side — parent record, view kind
        // (hole / via / other), layer range, net and free-pad flag (a parentless
        // item resolves through `transient_drc`, which reads nothing else) — so
        // memoizing on exactly that returns the identical value and only skips
        // the repeated rule evaluation (the dominant cost of a route on a board
        // with a large custom rule file).
        let key = (ClearanceSideKey::of(a), b.map(ClearanceSideKey::of), use_epsilon);
        if let Some(&v) = self.side_clearance_cache.borrow().get(&key) {
            return v;
        }
        let rv = self.clearance_uncached(a, b, use_epsilon);
        self.side_clearance_cache.borrow_mut().insert(key, rv);
        rv
    }

    fn query_constraint(
        &self,
        constraint_type: ConstraintType,
        a: &ItemView,
        b: Option<&ItemView>,
        layer: i32,
        constraint: &mut Constraint,
    ) -> bool {
        let ccount = self.copper_layer_count;
        let drc_a = self.drc_item_for(a);
        let drc_b = b.map(|v| self.drc_item_for(v));
        let board_layer = PcbLayerId::from_i32(board_layer_from_pns_layer(layer, ccount))
            .unwrap_or(PcbLayerId::FCu);

        let drc_type = match constraint_type {
            ConstraintType::Clearance => DrcConstraintType::Clearance,
            ConstraintType::HoleClearance => DrcConstraintType::HoleClearance,
            ConstraintType::HoleToHole => DrcConstraintType::HoleToHole,
            ConstraintType::DiffPairGap => DrcConstraintType::DiffPairGap,
            ConstraintType::Width => DrcConstraintType::TrackWidth,
            ConstraintType::Length => DrcConstraintType::Length,
            // R3-24 — the board-edge constraint now resolves for real (it used
            // to fall into the "no extra constraint headless" bucket below).
            ConstraintType::EdgeClearance => DrcConstraintType::EdgeClearance,
            _ => return false,
        };

        let c = self.prepared.engine.eval_rules(drc_type, Some(&drc_a), drc_b.as_ref(), board_layer);
        if c.is_null() {
            return false;
        }
        constraint.constraint_type = constraint_type;
        constraint.value.set_min(c.value.min());
        if c.value.has_opt() {
            constraint.value.opt = Some(c.value.opt());
        }
        if c.value.has_max() {
            constraint.value.max = Some(c.value.max());
        }
        true
    }

    fn net_name(&self, net: Option<NetHandle>) -> String {
        let code = net_code_of_handle(net);
        self.net_names.get(&code).cloned().unwrap_or_default()
    }

    fn net_code(&self, net: Option<NetHandle>) -> i32 {
        net_code_of_handle(net)
    }

    fn dp_coupled_net(&self, net: Option<NetHandle>) -> Option<NetHandle> {
        let code = net_code_of_handle(net);
        let name = self.net_names.get(&code)?;
        let m = match_dp_suffix(name);
        if m.polarity == 0 {
            return None;
        }
        for (c, n) in self.net_names.iter() {
            if n == &m.complement_net {
                return net_handle_for(*c);
            }
        }
        None
    }

    fn dp_net_polarity(&self, net: Option<NetHandle>) -> i32 {
        let code = net_code_of_handle(net);
        self.net_names.get(&code).map(|n| match_dp_suffix(n).polarity).unwrap_or(0)
    }
}

// ============================ board iface ============================

/// `PNS_KICAD_IFACE_BASE` — the layer/net mapping half used by the router.
pub struct BoardIface {
    resolver: Rc<dyn RuleResolver>,
    net_names: Rc<HashMap<i32, String>>,
    copper_layer_count: i32,
}

impl BoardIface {
    pub fn new(
        resolver: Rc<dyn RuleResolver>,
        net_names: Rc<HashMap<i32, String>>,
        copper_layer_count: i32,
    ) -> BoardIface {
        BoardIface { resolver, net_names, copper_layer_count }
    }
}

impl BoardRouterIface for BoardIface {
    fn pns_layer_from_board_layer(&self, board_layer: i32) -> i32 {
        pns_layer_from_board_layer(board_layer, self.copper_layer_count)
    }
    fn board_layer_from_pns_layer(&self, pns_layer: i32) -> i32 {
        board_layer_from_pns_layer(pns_layer, self.copper_layer_count)
    }
    fn net_code(&self, net: NetHandle) -> i32 {
        net_code_of_handle(Some(net))
    }
    fn net_name(&self, net: NetHandle) -> String {
        let code = net_code_of_handle(Some(net));
        self.net_names.get(&code).cloned().unwrap_or_default()
    }
    fn rule_resolver(&self) -> Rc<dyn RuleResolver> {
        self.resolver.clone()
    }
    fn is_pns_copper_layer(&self, pns_layer: i32) -> bool {
        pns_layer >= 0 && pns_layer < self.copper_layer_count
    }
}

/// Import `SizesSettings` from a board's design settings (headless subset).
pub fn import_sizes(board: &Board) -> SizesSettings {
    let bds = &board.design_settings;
    let mut s = SizesSettings::default();
    if bds.custom_track_width > 0 {
        s.track_width = bds.custom_track_width;
    }
    if bds.custom_via_size.diameter > 0 {
        s.via_diameter = bds.custom_via_size.diameter;
    }
    if bds.custom_via_size.drill > 0 {
        s.via_drill = bds.custom_via_size.drill;
    }
    s
}

/// Build a fully-wired router world + iface from a board and a prepared DRC
/// engine. Syncs once with a stub resolver to harvest the board-item records,
/// then re-syncs with the real DRC-backed resolver.
pub fn build_from_board(board: &Board, prepared: PreparedDrc) -> (BoardWorld, BoardIface) {
    let ccount = board.copper_layer_count();
    let mut net_names: HashMap<i32, String> = HashMap::new();
    for net in board.net_info.iter() {
        net_names.insert(net.net_code, net.net_name.clone());
    }
    let net_names = Rc::new(net_names);

    let stub: Rc<dyn RuleResolver> = Rc::new(StubResolver);
    let probe = BoardWorld::sync(board, stub);

    // Net-class attribution backfill (B2). The per-item `DrcItem`s built by
    // `sync_*`/`drc_for_*` carry EMPTY `netclass_names`, but the prepared DRC
    // snapshot resolves each board item's effective net class (project
    // `.kicad_pro` → `NetSettings` → `resolve_netclasses`) into
    // `AdapterItem::drc.netclass_names`, keyed by board UUID. Copy those names
    // onto the matching record so the router's clearance resolver evaluates the
    // per-class rules the same way the DRC engine does. This is PURE
    // ATTRIBUTION — it changes only which clearance the resolver reports for an
    // item, never any geometry — so with no project JSON (the default) every
    // item stays "Default" and the parity-locked replays are unaffected.
    let mut records: HashMap<u64, BoardItemRecord> = (*probe.records).clone();
    let snapshot = &prepared.snapshot;
    // H3.6 — the attribution the class rules are matched on is `netclass_names`
    // AND `is_connected`: `A.hasExactNetclass('X')` returns false for an item
    // that is not `is_connected`, whatever its class names say (pcbexpr's
    // `hasExactNetclass`). PNS's own `drc_for_*` set `is_connected =
    // net_code > 0`, while the DRC snapshot sets it TRUE for every connected-item
    // class (track/arc/via/pad) regardless of net — so a NO-NET pad was
    // `Default`-classed for `drc`/`conflicts` and classless for the router,
    // which then fell through to the board minimum (0.127 mm on a JLCPCB board)
    // where the net class says 0.200 mm. Copy the snapshot's full attribution,
    // not just the names, so the router enforces the clearance the DRC that
    // judges its output will demand. The pad/footprint clearance OVERRIDES come
    // along for the same reason (`eval_rules`' local-override fast path).
    for record in records.values_mut() {
        if let Some(&idx) = snapshot.item_by_uuid.get(&record.uuid) {
            let src = &snapshot.items[idx].drc;
            record.drc.netclass_names = src.netclass_names.clone();
            record.drc.is_connected = src.is_connected;
            record.drc.net_name = src.net_name.clone();
            record.drc.clearance_override = src.clearance_override;
            record.drc.clearance_override_source = src.clearance_override_source.clone();
        }
    }
    let records = Rc::new(records);

    // Net code → effective netclass names, harvested from the SAME snapshot
    // attribution, for items the router creates (which have no board record).
    let mut netclass_by_code: HashMap<i32, Vec<String>> = HashMap::new();
    for item in &snapshot.items {
        if !item.drc.is_connected || item.drc.netclass_names.is_empty() {
            continue;
        }
        netclass_by_code
            .entry(item.net_code)
            .or_insert_with(|| item.drc.netclass_names.clone());
    }
    let netclass_by_code = Rc::new(netclass_by_code);

    // `SyncWorld`'s `worstClearance`: `BOARD::GetMaxClearanceValue()` (the
    // snapshot's `m_DRCMaxClearance`, which folds in the custom rules) maxed
    // with every pad/footprint clearance override.
    let worst_clearance = snapshot
        .items
        .iter()
        .filter_map(|i| i.drc.clearance_override)
        .fold(snapshot.drc_max_clearance, i32::max);
    let drc_epsilon = snapshot.drc_epsilon;

    let resolver: Rc<dyn RuleResolver> = Rc::new(BoardRuleResolver::new(
        prepared,
        records.clone(),
        net_names.clone(),
        netclass_by_code,
        ccount,
    ));

    let mut bw = BoardWorld::sync(board, resolver.clone());
    // `aWorld->SetMaxClearance( worstClearance + ClearanceEpsilon() )`. The
    // node's collision queries only look this far around an item, so leaving
    // the 0.8 mm constructor default let the optimizer pull a line to just
    // past 0.8 mm from an obstacle whose rule clearance was larger (a 4 mm
    // `.kicad_dru` rule routed at 1.04 mm). NOTE(kicad parity): never set
    // BELOW that default — a wider query only costs time, results are exact.
    let root = bw.world.root();
    let max_clearance = (worst_clearance.max(0) + drc_epsilon).max(bw.world.max_clearance(root));
    bw.world.set_max_clearance(root, max_clearance);
    let iface = BoardIface::new(resolver, net_names, ccount);
    (bw, iface)
}

/// A no-rule resolver used only for the records-harvesting probe sync.
struct StubResolver;
impl RuleResolver for StubResolver {
    fn clearance(&self, _a: &ItemView, _b: Option<&ItemView>, _e: bool) -> i32 {
        0
    }
    fn query_constraint(
        &self,
        _t: ConstraintType,
        _a: &ItemView,
        _b: Option<&ItemView>,
        _l: i32,
        _c: &mut Constraint,
    ) -> bool {
        false
    }
}

/// The board uuid of a track-list item, for matching removals.
fn track_item_uuid(t: &TrackItem) -> String {
    match t {
        TrackItem::Track(x) => x.item.uuid.as_string(),
        TrackItem::Arc(x) => x.track.item.uuid.as_string(),
        TrackItem::Via(x) => x.track.item.uuid.as_string(),
    }
}

/// The board via for a PNS via landing in [`commit_routing`] — the inverse of
/// [`sync_via`] (the `PNS_KICAD_IFACE::createBoardItem` VIA branch). It carries
/// the PNS via's OWN geometry: type, layer span, drill, unconnected-layer mode
/// and padstack diameter(s).
///
/// This matters because a via can reach the commit as an "addition" without
/// being new copper: PNS shove relocates an existing via by cloning it at the
/// pushed position (`SHOVE::pushOrShoveVia`), so the clone is absent from the
/// pre-route baseline. Materializing additions as a bare `PcbVia::default()`
/// (undefined drill, zero diameter) — the previous behaviour — turned every
/// shoved via into a `(size 0)` via on the saved board.
fn board_via_from_pns(v: &Via, net: i32, ccount: i32) -> Box<PcbVia> {
    use kicad_pcb::padstack::UnconnectedLayerMode as PM;
    use kicad_pcb::pcb_track::ViaType as PVT;

    let via_type = match v.via_type() {
        ViaType::Blind => PVT::Blind,
        ViaType::Buried => PVT::Buried,
        ViaType::MicroVia => PVT::Microvia,
        ViaType::Through | ViaType::NotDefined => PVT::Through,
    };
    let mut via = Box::new(PcbVia { via_type, ..Default::default() });
    via.track.start = v.pos();
    via.track.end = v.pos();
    via.track.connected.net_code = net;

    let layers = v.base.layers;
    let top = PcbLayerId::from_i32(board_layer_from_pns_layer(layers.start(), ccount))
        .unwrap_or(PcbLayerId::FCu);
    let bottom = PcbLayerId::from_i32(board_layer_from_pns_layer(layers.end(), ccount))
        .unwrap_or(PcbLayerId::BCu);
    via.padstack.drill.start = Some(top);
    via.padstack.drill.end = Some(bottom);
    via.padstack.drill.size = Vector2I::new(v.drill(), v.drill());
    via.padstack.unconnected_layer_mode = match v.unconnected_layer_mode() {
        UnconnectedLayerMode::KeepAll => PM::KeepAll,
        UnconnectedLayerMode::RemoveAll => PM::RemoveAll,
        UnconnectedLayerMode::RemoveExceptStartAndEnd => PM::RemoveExceptStartAndEnd,
        UnconnectedLayerMode::StartEndOnly => PM::StartEndOnly,
    };

    let d_top = v.diameter(layers.start());
    via.track.width = d_top;
    match v.stack_mode() {
        StackMode::Normal => {
            via.padstack.copper_layer_mut(PcbLayerId::FCu).shape.size = Vector2I::new(d_top, d_top);
        }
        StackMode::FrontInnerBack => {
            via.padstack.mode = PadstackMode::FrontInnerBack;
            let inner = if ccount > 2 { v.diameter(1) } else { d_top };
            let d_bot = v.diameter(ccount - 1);
            via.padstack.copper_layer_mut(PcbLayerId::FCu).shape.size = Vector2I::new(d_top, d_top);
            via.padstack.copper_layer_mut(PcbLayerId::In1Cu).shape.size = Vector2I::new(inner, inner);
            via.padstack.copper_layer_mut(PcbLayerId::BCu).shape.size = Vector2I::new(d_bot, d_bot);
        }
        StackMode::Custom => {
            via.padstack.mode = PadstackMode::Custom;
            for pl in layers.start()..=layers.end() {
                if let Some(bl) = PcbLayerId::from_i32(board_layer_from_pns_layer(pl, ccount)) {
                    let d = v.diameter(pl);
                    via.padstack.copper_layer_mut(bl).shape.size = Vector2I::new(d, d);
                }
            }
        }
    }
    via
}

/// `CommitRouting` — reconcile a completed route into the board.
///
/// The router merges the placer's geometry into the world ROOT on a successful
/// `fix_route` (so `get_updated_items(root)` is empty by design). We therefore
/// diff the post-route root against the pre-route `synced` baseline:
/// items now present that weren't synced are the **additions** (new copper);
/// synced items now absent were **shoved/replaced** and their board
/// counterparts (matched by uuid via `uuid_to_item`) are **removed** — without
/// which a shoved track is duplicated and the persisted board diverges from the
/// world the router validated. Returns the count of board items added.
pub fn commit_routing(
    board: &mut Board,
    world: &World,
    synced: &[ItemId],
    uuid_to_item: &HashMap<String, ItemId>,
    ccount: i32,
) -> usize {
    let root = world.root();
    let baseline: std::collections::HashSet<ItemId> = synced.iter().copied().collect();
    let now: Vec<ItemId> = world.index_items(root);
    let now_set: std::collections::HashSet<ItemId> = now.iter().copied().collect();

    // --- removals: synced board items the router shoved/replaced -------------
    let item_to_uuid: HashMap<ItemId, &String> =
        uuid_to_item.iter().map(|(u, i)| (*i, u)).collect();
    let drop_uuids: std::collections::HashSet<String> = baseline
        .iter()
        .filter(|id| !now_set.contains(id))
        .filter_map(|id| item_to_uuid.get(id).map(|u| (*u).clone()))
        .collect();
    if !drop_uuids.is_empty() {
        board
            .tracks
            .retain(|t| !drop_uuids.contains(&track_item_uuid(t)));
    }

    // --- additions: copper now in the root that wasn't in the baseline -------
    let mut count = 0;
    for id in now.iter().filter(|id| !baseline.contains(id)).copied() {
        let view = world.arena().view(id);
        match view {
            ItemView::Segment(s) => {
                let seg = s.seg();
                let net = net_code_of_handle(s.base.net).max(0);
                let layer = PcbLayerId::from_i32(board_layer_from_pns_layer(s.base.layers.start(), ccount))
                    .unwrap_or(PcbLayerId::FCu);
                let mut t = PcbTrack { start: seg.a, end: seg.b, width: s.width(), ..Default::default() };
                t.item.layer = layer;
                t.connected.net_code = net;
                board.tracks.push(TrackItem::Track(t));
                count += 1;
            }
            ItemView::Arc(a) => {
                let net = net_code_of_handle(a.base.net).max(0);
                let layer = PcbLayerId::from_i32(board_layer_from_pns_layer(a.base.layers.start(), ccount))
                    .unwrap_or(PcbLayerId::FCu);
                let sa = a.carc();
                let mut t = PcbTrack {
                    start: sa.get_p0(),
                    end: sa.get_p1(),
                    width: a.width(),
                    ..Default::default()
                };
                t.item.layer = layer;
                t.connected.net_code = net;
                let arc = PcbArc { track: t, mid: sa.get_arc_mid() };
                board.tracks.push(TrackItem::Arc(arc));
                count += 1;
            }
            ItemView::Via(v) => {
                let net = net_code_of_handle(v.base.net).max(0);
                board.tracks.push(TrackItem::Via(board_via_from_pns(v, net, ccount)));
                count += 1;
            }
            _ => {}
        }
    }
    count
}

#[cfg(test)]
mod side_clearance_cache_tests {
    use super::*;

    /// The memo `clearance` keeps for pairs with a router-created (parentless)
    /// side must return exactly what the uncached rule evaluation returns for
    /// EVERY such pair — i.e. `ClearanceSideKey` captures every input the
    /// evaluation reads. A rule file that discriminates on net, layer and item
    /// type makes the values differ across keys; every board item and a spread
    /// of transient segments/vias (nets, layers, free-pad flag) are paired, the
    /// memo is filled in one order and then checked, hit by hit, against a
    /// direct evaluation in the other order.
    #[test]
    fn transient_clearance_memo_matches_uncached_evaluation() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/edge_escape.kicad_pcb");
        let bytes = std::fs::read(&path).expect("read board");
        let board = kicad_pcb::parse_board_bytes(&bytes, "edge_escape.kicad_pcb").expect("parse");
        let rules = r#"(version 1)
(rule "vbus wide"
  (constraint clearance (min 0.4mm))
  (condition "A.NetName == 'VBUS' || B.NetName == 'VBUS'"))
(rule "back layer"
  (layer B.Cu)
  (constraint clearance (min 0.33mm)))
(rule "via to anything"
  (constraint clearance (min 0.27mm))
  (condition "A.Type == 'Via'"))
(rule "hole"
  (constraint hole_clearance (min 0.31mm)))
"#;
        let prep = || {
            kicad_drc::board_adapter::prepare_drc(&board, None, Some(rules), false)
                .expect("prepare drc")
        };
        let (bw, _iface) = build_from_board(&board, prep());
        let ccount = bw.copper_layer_count;
        let resolver = BoardRuleResolver::new(
            prep(),
            bw.records.clone(),
            bw.net_names.clone(),
            Rc::new(HashMap::new()),
            ccount,
        );

        // Transient items: a segment per (layer, net, free-pad) and a through
        // via per net. Handles encode `net_code + 1`; `None` is no net.
        let nets = [None, Some(NetHandle(1)), Some(NetHandle(2)), Some(NetHandle(3))];
        let mut segs = Vec::new();
        for layer in 0..ccount {
            for net in nets {
                for free in [false, true] {
                    let mut s = Segment::new(
                        Seg::new(Vector2I::new(0, 0), Vector2I::new(1_000_000, 0)),
                        net,
                    );
                    s.base.layers = LayerRange::single(layer);
                    s.base.is_free_pad = free;
                    segs.push(s);
                }
            }
        }
        let vias: Vec<Via> = nets
            .iter()
            .map(|&net| {
                Via::new(
                    Vector2I::new(0, 0),
                    LayerRange::new(0, ccount - 1),
                    600_000,
                    300_000,
                    net,
                    ViaType::Through,
                )
            })
            .collect();

        let arena = bw.world.arena();
        let mut views: Vec<ItemView> = bw.synced_ids.iter().map(|&id| arena.view(id)).collect();
        views.extend(segs.iter().map(ItemView::Segment));
        views.extend(vias.iter().map(ItemView::Via));
        let transient = |v: &ItemView| v.base().parent.is_none();

        let mut pairs = Vec::new();
        for (i, a) in views.iter().enumerate() {
            for b in views.iter().map(Some).chain([None]) {
                if transient(a) || b.map(transient).unwrap_or(false) || b.is_none() {
                    pairs.push((i, b));
                }
            }
        }
        let mut distinct = std::collections::HashSet::new();
        for use_epsilon in [false, true] {
            // Fill the memo …
            for &(i, b) in &pairs {
                resolver.clearance(&views[i], b, use_epsilon);
            }
            // … then every (now cached) answer must equal a fresh evaluation.
            for &(i, b) in pairs.iter().rev() {
                let memo = resolver.clearance(&views[i], b, use_epsilon);
                let direct = resolver.clearance_uncached(&views[i], b, use_epsilon);
                assert_eq!(memo, direct, "memo diverged for pair ({i}, {:?})", b.map(|v| v.kind()));
                distinct.insert(direct);
            }
        }
        // The rule file really does make the answers differ (else the test
        // could not catch a key that drops an input).
        assert!(distinct.len() >= 4, "too few distinct clearances: {distinct:?}");
    }
}
