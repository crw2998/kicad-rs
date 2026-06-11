//! Port of the dangling-end machinery from `eeschema/sch_item.cpp`
//! (`DANGLING_END_ITEM`), `sch_line.cpp`, `sch_label.cpp` and friends, scoped
//! to exactly what ERC needs: per-screen `IsStartDangling`/`IsEndDangling` of
//! wire/bus lines and bus-wire entries, and `IsDangling` of labels.
//!
//! The connectivity build (`kicad-sch-conn`) computes net membership but does
//! not persist per-item dangling state, so ERC recomputes it the same way
//! `SCH_SCREEN::TestDanglingEnds` does.

use std::collections::HashMap;

use kicad_math::trigo::test_segment_hit;
use kicad_math::vector2d::Vector2I;
use kicad_sch_conn::connection_graph::{ConnectionGraph, ItemData, ItemKind};
use kicad_sch_conn::sch_connection::{ItemId, SheetKey};

/// `DANGLING_END_T` (`sch_item.h:77`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EndType {
    Wire,
    Bus,
    Junction,
    Pin,
    Label,
    BusEntry,
    WireEntry,
    SheetLabel,
    NoConnect,
}

/// An endpoint contributed by an item (`DANGLING_END_ITEM`).
struct EndPoint {
    pos: Vector2I,
    end_type: EndType,
    item: ItemId,
}

/// Per-sheet dangling state for the items that ERC inspects.
pub struct DanglingState {
    /// item -> (start_dangling, end_dangling) for wires / bus entries.
    line_dangling: HashMap<ItemId, (bool, bool)>,
    /// label-ish item -> dangling.
    label_dangling: HashMap<ItemId, bool>,
}

impl DanglingState {
    /// `SCH_LINE::IsStartDangling`.
    pub fn start_dangling(&self, item: ItemId) -> bool {
        self.line_dangling.get(&item).map(|d| d.0).unwrap_or(false)
    }

    /// `SCH_LINE::IsEndDangling`.
    pub fn end_dangling(&self, item: ItemId) -> bool {
        self.line_dangling.get(&item).map(|d| d.1).unwrap_or(false)
    }

    /// `SCH_LABEL_BASE::IsDangling`.
    pub fn label_is_dangling(&self, item: ItemId) -> bool {
        self.label_dangling.get(&item).copied().unwrap_or(true)
    }
}

fn line_layer_is_bus(kind: ItemKind) -> bool {
    matches!(kind, ItemKind::Bus { .. })
}

/// Collect the `DANGLING_END_ITEM`s a single item contributes, mirroring each
/// item's `GetEndPoints()`. Pins are filtered to the active unit on the sheet.
fn collect_endpoints(
    graph: &ConnectionGraph,
    sheet: SheetKey,
    item: ItemId,
    data: &ItemData,
    out: &mut Vec<EndPoint>,
) {
    match data.kind {
        ItemKind::Wire { .. } => {
            out.push(EndPoint { pos: data.points[0], end_type: EndType::Wire, item });
            out.push(EndPoint { pos: data.points[1], end_type: EndType::Wire, item });
        }
        ItemKind::Bus { .. } => {
            out.push(EndPoint { pos: data.points[0], end_type: EndType::Bus, item });
            out.push(EndPoint { pos: data.points[1], end_type: EndType::Bus, item });
        }
        ItemKind::BusWireEntry { .. } | ItemKind::BusBusEntry { .. } => {
            for &p in &data.points {
                out.push(EndPoint { pos: p, end_type: EndType::WireEntry, item });
            }
        }
        ItemKind::Junction { .. } => {
            out.push(EndPoint { pos: data.points[0], end_type: EndType::Junction, item });
        }
        ItemKind::NoConnect { .. } => {
            out.push(EndPoint { pos: data.points[0], end_type: EndType::NoConnect, item });
        }
        ItemKind::SymbolPin { .. } => {
            // SCH_SYMBOL::GetEndPoints skips pins not on the active unit.
            if graph.pin_on_sheet_pub(item, sheet) {
                out.push(EndPoint { pos: data.points[0], end_type: EndType::Pin, item });
            }
        }
        ItemKind::SheetPin { .. } => {
            out.push(EndPoint { pos: data.points[0], end_type: EndType::SheetLabel, item });
        }
        ItemKind::Label { .. }
        | ItemKind::GlobalLabel { .. }
        | ItemKind::HierLabel { .. }
        | ItemKind::DirectiveLabel { .. } => {
            out.push(EndPoint { pos: data.points[0], end_type: EndType::Label, item });
        }
    }
}

/// `SCH_SCREEN::TestDanglingEnds` restricted to ERC's needs, for one sheet.
pub fn compute(graph: &ConnectionGraph, sheet: SheetKey) -> DanglingState {
    let Some(screen_idx) = graph.screen_of_sheet_pub(sheet) else {
        return DanglingState { line_dangling: HashMap::new(), label_dangling: HashMap::new() };
    };

    // All connectable items on this screen.
    let items: Vec<ItemId> = graph
        .arena_items()
        .filter(|(_, d)| d.screen == screen_idx)
        .map(|(id, _)| id)
        .collect();

    let mut endpoints: Vec<EndPoint> = Vec::new();

    for &id in &items {
        let data = &graph.arena[id];
        collect_endpoints(graph, sheet, id, data, &mut endpoints);
    }

    let mut line_dangling = HashMap::new();
    let mut label_dangling = HashMap::new();

    for &id in &items {
        let data = &graph.arena[id];

        match data.kind {
            ItemKind::Wire { .. } | ItemKind::Bus { .. } => {
                let is_bus = line_layer_is_bus(data.kind);
                let start = data.points[0];
                let end = data.points[1];

                let start_dangling = line_endpoint_dangling(&endpoints, id, start, is_bus);
                let end_dangling = line_endpoint_dangling(&endpoints, id, end, is_bus);

                line_dangling.insert(id, (start_dangling, end_dangling));
            }
            ItemKind::BusWireEntry { .. } | ItemKind::BusBusEntry { .. } => {
                // SCH_BUS_ENTRY_BASE::UpdateDanglingState mirrors line logic:
                // each endpoint (WIRE_ENTRY) is dangling unless another
                // suitable item shares the position.
                let start = data.points[0];
                let end = *data.points.get(1).unwrap_or(&start);
                let start_dangling = bus_entry_endpoint_dangling(&endpoints, id, start);
                let end_dangling = bus_entry_endpoint_dangling(&endpoints, id, end);
                line_dangling.insert(id, (start_dangling, end_dangling));
            }
            ItemKind::Label { .. }
            | ItemKind::GlobalLabel { .. }
            | ItemKind::HierLabel { .. }
            | ItemKind::DirectiveLabel { .. }
            // SCH_SHEET_PIN extends SCH_HIERLABEL → uses the same
            // SCH_LABEL_BASE::UpdateDanglingState logic.
            | ItemKind::SheetPin { .. } => {
                let dangling = label_dangling_state(&endpoints, id, data.points[0]);
                label_dangling.insert(id, dangling);
            }
            _ => {}
        }
    }

    DanglingState { line_dangling, label_dangling }
}

/// `SCH_LINE::UpdateDanglingState` endpoint test for one end.
fn line_endpoint_dangling(
    endpoints: &[EndPoint],
    self_item: ItemId,
    pos: Vector2I,
    is_bus: bool,
) -> bool {
    let mut dangling = true;

    for ep in endpoints.iter().filter(|e| e.pos == pos) {
        if ep.item == self_item {
            continue;
        }

        // For a wire: any endpoint type except BUS_END / BUS_ENTRY_END frees it.
        // For a bus: any endpoint type except WIRE_END / PIN_END frees it.
        let frees = if is_bus {
            ep.end_type != EndType::Wire && ep.end_type != EndType::Pin
        } else {
            ep.end_type != EndType::Bus && ep.end_type != EndType::BusEntry
        };

        if frees {
            dangling = false;
            break;
        }
    }

    dangling
}

/// `SCH_BUS_ENTRY_BASE::UpdateDanglingState`: an entry endpoint is dangling
/// unless something else shares the point (any connectable endpoint frees it).
fn bus_entry_endpoint_dangling(endpoints: &[EndPoint], self_item: ItemId, pos: Vector2I) -> bool {
    !endpoints
        .iter()
        .any(|e| e.item != self_item && e.pos == pos)
}

/// `SCH_LABEL_BASE::UpdateDanglingState`: exact position match against
/// PIN/LABEL/SHEET_LABEL/NO_CONNECT, then a bus segment, then a wire segment.
fn label_dangling_state(endpoints: &[EndPoint], self_item: ItemId, pos: Vector2I) -> bool {
    for ep in endpoints.iter().filter(|e| e.pos == pos) {
        if ep.item == self_item {
            continue;
        }

        if matches!(
            ep.end_type,
            EndType::Pin | EndType::Label | EndType::SheetLabel | EndType::NoConnect
        ) {
            return false;
        }
    }

    // Bus segment pass.
    if hits_segment(endpoints, self_item, pos, EndType::Bus) {
        return false;
    }

    // Wire segment pass.
    if hits_segment(endpoints, self_item, pos, EndType::Wire) {
        return false;
    }

    true
}

/// Whether `pos` lies on a (two-endpoint) segment of the given line type.
fn hits_segment(
    endpoints: &[EndPoint],
    self_item: ItemId,
    pos: Vector2I,
    seg_type: EndType,
) -> bool {
    // Endpoints of one line are adjacent in collection order; pair them up.
    let segs: Vec<(Vector2I, Vector2I, ItemId)> = {
        let mut v = Vec::new();
        let mut iter = endpoints.iter().filter(|e| e.end_type == seg_type).peekable();
        while let Some(a) = iter.next() {
            if let Some(b) = iter.peek() {
                if b.item == a.item {
                    v.push((a.pos, b.pos, a.item));
                    iter.next();
                }
            }
        }
        v
    };

    for (start, end, item) in segs {
        if item == self_item {
            continue;
        }
        if test_segment_hit(pos, start, end, 1) {
            return true;
        }
    }

    false
}
