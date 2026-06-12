//! Board document lifecycle + query bodies.
//!
//! Backing entry points:
//!   - parse:  `kicad_pcb::parse_board_bytes(&[u8], &str) -> Result<Board, _>`
//!   - format: `kicad_pcb::pcb_io_kicad_sexpr::format_board_to_string(&Board) -> String`
//!   - nets:   `Board.net_info`
//!   - items:  the board's Vec partitions (footprints/tracks/zones/drawings)
//!   - connectivity / geometry: `kicad-connectivity` effective shapes (lazy)

use kicad_connectivity::board_index::{BoardAccess, BoardItemRef};
use kicad_connectivity::effective_shape::{
    arc_effective_shape, pad_effective_shape, pcb_shape_effective_shape, track_effective_shape,
    via_effective_shape, EffectiveShape,
};
use kicad_connectivity::ConnectivityData;
use kicad_math::box2::Box2I;
use kicad_math::shape_circle::ShapeCircle;
use kicad_math::shape_collisions::{collide_shapes, OwnedShape};
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::layer_ids::PcbLayerId;

use crate::error::{ApiError, ApiResult};
use crate::registry::{BoardDoc, DocHandle, DocSlot, Registry};
use crate::types::{BBoxMode, BoundingBox, ItemRef, ItemType, NetInfo, PointNm};
use crate::vfs::SessionVfs;

/// `OpenDocument(DOCTYPE_PCB)`: read bytes via VFS, parse, register.
pub fn open_board(reg: &Registry, vfs: &SessionVfs, path: &str) -> ApiResult<DocHandle> {
    let bytes = vfs.read(path)?;
    let mut board =
        kicad_pcb::parse_board_bytes(&bytes, path).map_err(|e| ApiError::parse(e.to_string()))?;
    // `parse_board_bytes` only uses `source` for error messages; the runtime
    // `Board.file_name` must be set by the loader (kicad-cli does the same) —
    // plot/fab default output names derive their base from it. Without this,
    // every `OutputFile.file_name` came out as ".pos"/".d356"/".svg" etc.
    board.file_name = path.to_string();
    Ok(reg.insert(DocSlot::Board(Box::new(BoardDoc { board, path: path.to_string() }))))
}

/// Open-from-buffer: parse a board from an in-memory string (no VFS read).
pub fn parse_board_string(reg: &Registry, text: &str, name: &str) -> ApiResult<DocHandle> {
    let mut board =
        kicad_pcb::parse_board_bytes(text.as_bytes(), name).map_err(|e| ApiError::parse(e.to_string()))?;
    board.file_name = name.to_string();
    Ok(reg.insert(DocSlot::Board(Box::new(BoardDoc { board, path: String::new() }))))
}

/// `SaveDocumentToString`: serialize without IO. Byte-faithful (Phase-2 writer).
pub fn board_to_string(reg: &Registry, handle: DocHandle) -> ApiResult<String> {
    reg.with_board(handle, |doc| Ok(kicad_pcb::pcb_io_kicad_sexpr::format_board_to_string(&doc.board)))
}

/// `SaveDocument` / `SaveCopyOfDocument`: serialize and write via VFS
/// (`atomic_write`). If `path` is `None`, save in place to the opened path.
pub fn save_board(reg: &Registry, vfs: &SessionVfs, handle: DocHandle, path: Option<&str>) -> ApiResult<()> {
    reg.with_board(handle, |doc| {
        let target = match path {
            Some(p) => p,
            None if !doc.path.is_empty() => doc.path.as_str(),
            None => return Err(ApiError::validation("no path: board was parsed from a string")),
        };
        let text = kicad_pcb::pcb_io_kicad_sexpr::format_board_to_string(&doc.board);
        vfs.save(target, text.as_bytes())
    })
}

// ---- queries (kiapi parallels) ------------------------------------------

/// `GetNets`: list the board's nets (code + full name).
pub fn board_get_nets(reg: &Registry, handle: DocHandle) -> ApiResult<Vec<NetInfo>> {
    reg.with_board(handle, |doc| {
        Ok(doc
            .board
            .net_info
            .iter()
            .map(|n| NetInfo { code: n.net_code, name: n.net_name.clone() })
            .collect())
    })
}

/// Whether `r` matches one of the requested item-type filters (empty = all).
fn ref_matches(kind: ItemType, filter: &[ItemType]) -> bool {
    filter.is_empty() || filter.contains(&kind)
}

/// Walk a board's connectable items, yielding `(ItemType, kiid, net)` for each
/// (tracks/arcs/vias/pads/zones/copper-shapes). Footprints are parent items
/// without a net, so they are not enumerated here (the net query is about
/// connectable items).
fn board_connectable_items(board: &Board) -> Vec<(ItemType, String, i32)> {
    let access = BoardAccess::new(board);
    let mut out = Vec::new();

    for (i, t) in board.tracks.iter().enumerate() {
        let (r, ty) = match t {
            TrackItem::Track(_) => (BoardItemRef::Track(i), ItemType::Track),
            TrackItem::Arc(_) => (BoardItemRef::Arc(i), ItemType::Arc),
            TrackItem::Via(_) => (BoardItemRef::Via(i), ItemType::Via),
        };
        out.push((ty, access.track(i).item.uuid.as_string(), access.net_code(r)));
    }
    for (f, fp) in board.footprints.iter().enumerate() {
        for (p, pad) in fp.pads.iter().enumerate() {
            let r = BoardItemRef::Pad(f, p);
            out.push((ItemType::Pad, pad.item.uuid.as_string(), access.net_code(r)));
        }
    }
    for (z, zone) in board.zones.iter().enumerate() {
        let r = BoardItemRef::Zone(z);
        out.push((ItemType::Zone, zone.item.uuid.as_string(), access.net_code(r)));
    }
    for (d, drawing) in board.drawings.iter().enumerate() {
        if let BoardDrawingItem::Shape(s) = drawing {
            let r = BoardItemRef::Shape(d);
            out.push((ItemType::Drawing, s.item.uuid.as_string(), access.net_code(r)));
        }
    }
    out
}

/// `GetItems(types[])`: list items of the requested types as `ItemRef`s.
///
/// Footprints, pads, tracks, arcs, vias, zones and copper drawings are
/// enumerated; the `Group`/`Net` filters are accepted but groups/nets are
/// surfaced through dedicated queries (`GetNets`).
pub fn board_get_items(reg: &Registry, handle: DocHandle, types: &[ItemType]) -> ApiResult<Vec<ItemRef>> {
    reg.with_board(handle, |doc| {
        let board = &doc.board;
        let mut out = Vec::new();

        // Footprints (parent items), if requested.
        if ref_matches(ItemType::Footprint, types) {
            for fp in &board.footprints {
                out.push(ItemRef {
                    kiid: Some(fp.item.uuid.as_string()),
                    item_type: ItemType::Footprint,
                    net: None,
                });
            }
        }

        let access = BoardAccess::new(board);
        // Tracks / arcs / vias.
        for (i, t) in board.tracks.iter().enumerate() {
            let (r, ty) = match t {
                TrackItem::Track(_) => (BoardItemRef::Track(i), ItemType::Track),
                TrackItem::Arc(_) => (BoardItemRef::Arc(i), ItemType::Arc),
                TrackItem::Via(_) => (BoardItemRef::Via(i), ItemType::Via),
            };
            if ref_matches(ty, types) {
                out.push(ItemRef {
                    kiid: Some(access.track(i).item.uuid.as_string()),
                    item_type: ty,
                    net: Some(access.net_code(r)),
                });
            }
        }
        // Pads.
        if ref_matches(ItemType::Pad, types) {
            for (f, fp) in board.footprints.iter().enumerate() {
                for (p, pad) in fp.pads.iter().enumerate() {
                    let r = BoardItemRef::Pad(f, p);
                    out.push(ItemRef {
                        kiid: Some(pad.item.uuid.as_string()),
                        item_type: ItemType::Pad,
                        net: Some(access.net_code(r)),
                    });
                }
            }
        }
        // Zones.
        if ref_matches(ItemType::Zone, types) {
            for (z, zone) in board.zones.iter().enumerate() {
                let r = BoardItemRef::Zone(z);
                out.push(ItemRef {
                    kiid: Some(zone.item.uuid.as_string()),
                    item_type: ItemType::Zone,
                    net: Some(access.net_code(r)),
                });
            }
        }
        // Copper drawings (shapes).
        if ref_matches(ItemType::Drawing, types) {
            for (d, drawing) in board.drawings.iter().enumerate() {
                if let BoardDrawingItem::Shape(s) = drawing {
                    let r = BoardItemRef::Shape(d);
                    out.push(ItemRef {
                        kiid: Some(s.item.uuid.as_string()),
                        item_type: ItemType::Drawing,
                        net: Some(access.net_code(r)),
                    });
                }
            }
        }
        Ok(out)
    })
}

/// `GetItemsByNet`: connectable items belonging to a given net code.
pub fn board_items_by_net(reg: &Registry, handle: DocHandle, net: i32) -> ApiResult<Vec<ItemRef>> {
    reg.with_board(handle, |doc| {
        let board = &doc.board;
        let mut out = Vec::new();
        for (ty, kiid, item_net) in board_connectable_items(board) {
            if item_net == net {
                out.push(ItemRef { kiid: Some(kiid), item_type: ty, net: Some(item_net) });
            }
        }
        Ok(out)
    })
}

/// `GetConnectedItems`: items electrically connected to the given item.
/// Builds connectivity (`kicad-connectivity`) over the board and returns the
/// cluster the addressed item belongs to.
pub fn board_connected_items(reg: &Registry, handle: DocHandle, kiid: &str) -> ApiResult<Vec<ItemRef>> {
    reg.with_board(handle, |doc| {
        let board = &doc.board;
        let (target, _ty) = find_ref_by_kiid(board, kiid)
            .ok_or_else(|| ApiError::not_found(format!("no connectable item with kiid {kiid}")))?;

        let mut conn = ConnectivityData::build(board);
        let connected = conn.connected_items(target, 0);

        let access = BoardAccess::new(board);
        let mut out = Vec::new();
        for r in connected {
            let (ty, kiid) = ref_identity(&access, r);
            out.push(ItemRef { kiid: Some(kiid), item_type: ty, net: Some(access.net_code(r)) });
        }
        Ok(out)
    })
}

/// `GetBoundingBox`: bounding boxes for the given item KIIDs (item geometry
/// only; `ItemAndChildText` is treated as `ItemOnly` for the connectable-item
/// subset, which has no child text).
pub fn board_get_bbox(
    reg: &Registry,
    handle: DocHandle,
    kiids: &[String],
    _mode: BBoxMode,
) -> ApiResult<Vec<BoundingBox>> {
    reg.with_board(handle, |doc| {
        let board = &doc.board;
        let access = BoardAccess::new(board);
        let mut out = Vec::with_capacity(kiids.len());
        for kiid in kiids {
            let (r, _ty) = find_ref_by_kiid(board, kiid)
                .ok_or_else(|| ApiError::not_found(format!("no item with kiid {kiid}")))?;
            let bb = item_bbox(&access, r).ok_or_else(|| {
                ApiError::not_found(format!("no geometry for item {kiid}"))
            })?;
            let size = bb.get_size();
            out.push(BoundingBox {
                x_nm: bb.get_origin().x,
                y_nm: bb.get_origin().y,
                w_nm: size.x as i32,
                h_nm: size.y as i32,
            });
        }
        Ok(out)
    })
}

/// `HitTest`: whether `point` (nm) falls within `tolerance` of the item's
/// effective copper shape.
pub fn board_hit_test(
    reg: &Registry,
    handle: DocHandle,
    kiid: &str,
    point: PointNm,
    tolerance: i32,
) -> ApiResult<bool> {
    reg.with_board(handle, |doc| {
        let board = &doc.board;
        let access = BoardAccess::new(board);
        let (r, _ty) = find_ref_by_kiid(board, kiid)
            .ok_or_else(|| ApiError::not_found(format!("no item with kiid {kiid}")))?;
        let shape = match item_effective_shape(&access, r) {
            Some(s) => s,
            None => return Ok(false),
        };
        // Hit = any of the item's effective sub-shapes collides with a
        // zero-radius point circle within `tolerance` clearance.
        let pt = Vector2I::new(point.x_nm, point.y_nm);
        let probe = OwnedShape::Circle(ShapeCircle::new(pt, 0));
        let probe_ref = probe.as_shape_ref();
        let hit = shape.shapes().iter().any(|s| {
            collide_shapes(&s.as_shape_ref(), &probe_ref, tolerance, None, None, None)
        });
        Ok(hit)
    })
}

// ---- helpers -------------------------------------------------------------

/// The primary copper layer to evaluate a layer-dependent effective shape on
/// (pads/vias span layers). For hit/bbox we pick the item's first copper layer.
fn item_layer(access: &BoardAccess, r: BoardItemRef) -> PcbLayerId {
    access.layer_set(r).ui_order().into_iter().next().unwrap_or(PcbLayerId::FCu)
}

/// Build the effective copper shape for a connectable item.
fn item_effective_shape(access: &BoardAccess, r: BoardItemRef) -> Option<EffectiveShape> {
    let layer = item_layer(access, r);
    let s = match r {
        BoardItemRef::Track(i) => track_effective_shape(access.track(i)),
        BoardItemRef::Arc(i) => arc_effective_shape(access.arc(i)?),
        BoardItemRef::Via(i) => via_effective_shape(access.via(i)?, layer),
        BoardItemRef::Pad(f, p) => pad_effective_shape(access.pad(f, p), layer),
        BoardItemRef::Shape(d) => pcb_shape_effective_shape(access.shape(d)?),
        // Zones have no simple effective shape here (filled polys vary per
        // layer); reported as no geometry.
        BoardItemRef::Zone(_) => return None,
    };
    Some(s)
}

/// Union bbox of an item's effective shape.
fn item_bbox(access: &BoardAccess, r: BoardItemRef) -> Option<Box2I> {
    let shape = item_effective_shape(access, r)?;
    if shape.shapes().is_empty() {
        return None;
    }
    Some(shape.to_compound().bbox(0))
}

/// `(ItemType, kiid)` for a resolved ref.
fn ref_identity(access: &BoardAccess, r: BoardItemRef) -> (ItemType, String) {
    match r {
        BoardItemRef::Track(i) => (ItemType::Track, access.track(i).item.uuid.as_string()),
        BoardItemRef::Arc(i) => (ItemType::Arc, access.track(i).item.uuid.as_string()),
        BoardItemRef::Via(i) => (ItemType::Via, access.track(i).item.uuid.as_string()),
        BoardItemRef::Pad(f, p) => (ItemType::Pad, access.pad(f, p).item.uuid.as_string()),
        BoardItemRef::Zone(z) => (ItemType::Zone, access.zone(z).item.uuid.as_string()),
        BoardItemRef::Shape(d) => (
            ItemType::Drawing,
            access.shape(d).map(|s| s.item.uuid.as_string()).unwrap_or_default(),
        ),
    }
}

/// Resolve a KIID string to its `BoardItemRef` (connectable items only).
fn find_ref_by_kiid(board: &Board, kiid: &str) -> Option<(BoardItemRef, ItemType)> {
    let access = BoardAccess::new(board);
    for i in 0..board.tracks.len() {
        if access.track(i).item.uuid.as_string() == kiid {
            let ty = match &board.tracks[i] {
                TrackItem::Track(_) => (BoardItemRef::Track(i), ItemType::Track),
                TrackItem::Arc(_) => (BoardItemRef::Arc(i), ItemType::Arc),
                TrackItem::Via(_) => (BoardItemRef::Via(i), ItemType::Via),
            };
            return Some(ty);
        }
    }
    for (f, fp) in board.footprints.iter().enumerate() {
        for (p, pad) in fp.pads.iter().enumerate() {
            if pad.item.uuid.as_string() == kiid {
                return Some((BoardItemRef::Pad(f, p), ItemType::Pad));
            }
        }
    }
    for (z, zone) in board.zones.iter().enumerate() {
        if zone.item.uuid.as_string() == kiid {
            return Some((BoardItemRef::Zone(z), ItemType::Zone));
        }
    }
    for (d, drawing) in board.drawings.iter().enumerate() {
        if let BoardDrawingItem::Shape(s) = drawing {
            if s.item.uuid.as_string() == kiid {
                return Some((BoardItemRef::Shape(d), ItemType::Drawing));
            }
        }
    }
    None
}
