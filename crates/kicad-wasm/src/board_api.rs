//! Board document lifecycle + query bodies (skeleton).
//!
//! These take the session [`Registry`] and a VFS handle; method bodies are
//! filled by the bindings-implementation agent (agent 4). The skeleton wires
//! real signatures and returns structured [`ApiError`]s (never panics/todo!()).
//!
//! Backing entry points (verified to exist):
//!   - parse:  `kicad_pcb::parse_board_bytes(&[u8], &str) -> Result<Board, _>`
//!   - format: `kicad_pcb::pcb_io_kicad_sexpr::format_board_to_string(&Board) -> String`

use crate::error::{ApiError, ApiResult};
use crate::registry::{BoardDoc, DocHandle, DocSlot, Registry};
use crate::types::{BBoxMode, BoundingBox, ItemRef, ItemType, NetInfo, PointNm};
use crate::vfs::VfsHandle;

/// `OpenDocument(DOCTYPE_PCB)`: read bytes via VFS, parse, register.
pub fn open_board(reg: &Registry, vfs: &VfsHandle, path: &str) -> ApiResult<DocHandle> {
    let bytes = vfs.read(path)?;
    let board = kicad_pcb::parse_board_bytes(&bytes, path).map_err(|e| ApiError::parse(e.to_string()))?;
    Ok(reg.insert(DocSlot::Board(Box::new(BoardDoc { board, path: path.to_string() }))))
}

/// Open-from-buffer: parse a board from an in-memory string (no VFS read).
pub fn parse_board_string(reg: &Registry, text: &str, name: &str) -> ApiResult<DocHandle> {
    let board =
        kicad_pcb::parse_board_bytes(text.as_bytes(), name).map_err(|e| ApiError::parse(e.to_string()))?;
    Ok(reg.insert(DocSlot::Board(Box::new(BoardDoc { board, path: String::new() }))))
}

/// `SaveDocumentToString`: serialize without IO. Byte-faithful (Phase-2 writer).
pub fn board_to_string(reg: &Registry, handle: DocHandle) -> ApiResult<String> {
    reg.with_board(handle, |doc| Ok(kicad_pcb::pcb_io_kicad_sexpr::format_board_to_string(&doc.board)))
}

/// `SaveDocument` / `SaveCopyOfDocument`: serialize and write via VFS. If
/// `path` is `None`, save in place to the path the board was opened from.
pub fn save_board(reg: &Registry, vfs: &VfsHandle, handle: DocHandle, path: Option<&str>) -> ApiResult<()> {
    reg.with_board(handle, |doc| {
        let target = match path {
            Some(p) => p,
            None if !doc.path.is_empty() => doc.path.as_str(),
            None => return Err(ApiError::validation("no path: board was parsed from a string")),
        };
        let text = kicad_pcb::pcb_io_kicad_sexpr::format_board_to_string(&doc.board);
        vfs.write(target, text.as_bytes())
    })
}

// ---- queries (kiapi parallels) ------------------------------------------

/// `GetNets`: list the board's nets.
pub fn board_get_nets(reg: &Registry, handle: DocHandle) -> ApiResult<Vec<NetInfo>> {
    reg.with_board(handle, |_doc| {
        // SKELETON: agent 4 walks `doc.board.net_info` into NetInfo records.
        Err(ApiError::unimplemented("board_get_nets"))
    })
}

/// `GetItems(types[])`: list items of the requested types as `ItemRef`s.
pub fn board_get_items(reg: &Registry, handle: DocHandle, _types: &[ItemType]) -> ApiResult<Vec<ItemRef>> {
    reg.with_board(handle, |_doc| {
        // SKELETON: partition `doc.board.{footprints,tracks,zones,drawings,…}`
        // by the requested ItemTypes, emitting kiid + net per item.
        Err(ApiError::unimplemented("board_get_items"))
    })
}

/// `GetItemsByNet`: items belonging to a given net code.
pub fn board_items_by_net(reg: &Registry, handle: DocHandle, _net: i32) -> ApiResult<Vec<ItemRef>> {
    reg.with_board(handle, |_doc| Err(ApiError::unimplemented("board_items_by_net")))
}

/// `GetConnectedItems`: items electrically connected to the given item. Lazily
/// builds connectivity (`kicad-connectivity`) borrowing the board.
pub fn board_connected_items(reg: &Registry, handle: DocHandle, _kiid: &str) -> ApiResult<Vec<ItemRef>> {
    reg.with_board(handle, |_doc| Err(ApiError::unimplemented("board_connected_items")))
}

/// `GetBoundingBox`: bounding boxes for the given item KIIDs.
pub fn board_get_bbox(
    reg: &Registry,
    handle: DocHandle,
    _kiids: &[String],
    _mode: BBoxMode,
) -> ApiResult<Vec<BoundingBox>> {
    reg.with_board(handle, |_doc| Err(ApiError::unimplemented("board_get_bbox")))
}

/// `HitTest`: whether `point` (nm) falls within `tolerance` of the item.
pub fn board_hit_test(
    reg: &Registry,
    handle: DocHandle,
    _kiid: &str,
    _point: PointNm,
    _tolerance: i32,
) -> ApiResult<bool> {
    reg.with_board(handle, |_doc| Err(ApiError::unimplemented("board_hit_test")))
}
