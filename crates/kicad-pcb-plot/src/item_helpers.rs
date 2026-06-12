//! Per-item helpers the plot code needs from `pcbnew/pad.cpp` and
//! `pcbnew/pcb_track.cpp` (master): per-layer pad accessors/mutators,
//! `FlashLayer`, solder-mask / solder-paste margins, via tenting and layer
//! sets.
//!
//! `FlashLayer` for the REMOVE_* unconnected-layer modes requires board
//! connectivity in the C++ (`IsConnectedOnLayer` restricted to track / via /
//! pad types).  This port exposes the decision through [`FlashQuery`] so the
//! caller can plug a connectivity oracle; the default (no oracle) treats
//! such layers as connected (flashed), which matches boards that don't use
//! "remove unconnected layers" — see COVERAGE.md.

use kicad_core::kiround;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::Board;
use kicad_pcb::footprint::Footprint;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pad::Pad;
use kicad_pcb::padstack::{PadAttrib, PadDrillShape, PadShape, UnconnectedLayerMode};
use kicad_pcb::pcb_track::{PcbTrack, PcbVia, ViaType};
use kicad_math::trigo::rotate_point;

/// `DEFAULT_VIA_DRILL` / `DEFAULT_UVIA_DRILL` (`common/netclass.cpp:42`):
/// netclass fallbacks used by `PCB_VIA::GetDrillValue` when the via has no
/// specific drill value.
pub const DEFAULT_VIA_DRILL_IU: i32 = 300_000; // 0.3 mm
pub const DEFAULT_UVIA_DRILL_IU: i32 = 100_000; // 0.1 mm

/// Connectivity oracle for `FlashLayer` (`board->GetConnectivity()->
/// IsConnectedOnLayer( item, layer, { tracks, arcs, vias, pads } )`).
pub type FlashQuery<'a> = dyn Fn(FlashItem, PcbLayerId) -> bool + 'a;

/// Identifies the item a flash query is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlashItem {
    /// (footprint index, pad index)
    Pad(usize, usize),
    /// index into `board.tracks`
    Via(usize),
}

// ---------------------------------------------------------------------------
// Pads
// ---------------------------------------------------------------------------

/// `PAD::ShapePos( PCB_LAYER_ID )` (`pad.cpp`).
pub fn pad_shape_pos(pad: &Pad, layer: PcbLayerId) -> Vector2I {
    let offset = pad.padstack.copper_layer(layer).shape.offset;

    if offset.x == 0 && offset.y == 0 {
        return pad.pos;
    }

    let mut loc_offset = offset;
    rotate_point(&mut loc_offset, pad.padstack.orientation);
    pad.pos + loc_offset
}

/// `PADSTACK::RoundRectRadius` / `PAD::GetRoundRectCornerRadius`.
pub fn pad_round_rect_corner_radius(pad: &Pad, layer: PcbLayerId) -> i32 {
    let size = pad.padstack.size(layer);
    let ratio = pad.padstack.copper_layer(layer).shape.round_rect_radius_ratio;
    kiround(size.x.min(size.y) as f64 * ratio)
}

/// `PADSTACK::SetRoundRectRadius` / `PAD::SetRoundRectCornerRadius`:
/// stores the equivalent radius ratio.
pub fn pad_set_round_rect_corner_radius(pad: &mut Pad, layer: PcbLayerId, radius: i32) {
    let size = pad.padstack.size(layer);
    let min_r = size.x.min(size.y);

    if min_r > 0 {
        let effective = pad.padstack.effective_layer_for(layer);
        pad.padstack.copper_layer_mut(effective).shape.round_rect_radius_ratio =
            radius as f64 / min_r as f64;
    }
}

/// `PAD::IsOnLayer`: the padstack layer set.
pub fn pad_is_on_layer(pad: &Pad, layer: PcbLayerId) -> bool {
    pad.padstack.layer_set.test(layer)
}

/// `PAD::IsOnCopperLayer` (`pad.cpp:1595`).
pub fn pad_is_on_copper_layer(pad: &Pad) -> bool {
    !(pad.padstack.layer_set & Lset::all_cu()).is_empty()
}

/// `PAD::FlashLayer( int, false )` (`pad.cpp:443`).
pub fn pad_flash_layer(
    pad: &Pad,
    layer: PcbLayerId,
    item: FlashItem,
    flash_query: Option<&FlashQuery<'_>>,
) -> bool {
    if !pad_is_on_layer(pad, layer) {
        return false;
    }

    if pad.attribute == PadAttrib::Npth && layer.is_copper() {
        let shape = pad.padstack.shape(layer);
        let size = pad.padstack.size(layer);
        let offset = pad.padstack.copper_layer(layer).shape.offset;
        let drill = pad.padstack.drill.size;

        if shape == PadShape::Circle && pad.padstack.drill.shape == PadDrillShape::Circle {
            if offset == Vector2I::new(0, 0) && drill.x >= size.x {
                return false;
            }
        } else if shape == PadShape::Oval
            && pad.padstack.drill.shape == PadDrillShape::Oblong
            && offset == Vector2I::new(0, 0)
            && drill.x >= size.x
            && drill.y >= size.y
        {
            return false;
        }
    }

    // Map front/back board-tech layers onto the outer copper layers.
    let mut a_layer = layer;

    if Lset::front_board_tech_mask().test(layer) {
        a_layer = PcbLayerId::FCu;
    } else if Lset::back_board_tech_mask().test(layer) {
        a_layer = PcbLayerId::BCu;
    }

    if pad.attribute == PadAttrib::Pth && a_layer.is_copper() {
        let mode = pad.padstack.unconnected_layer_mode;

        if mode == UnconnectedLayerMode::KeepAll {
            return true;
        }

        if mode == UnconnectedLayerMode::StartEndOnly {
            return Some(a_layer) == pad.padstack.drill.start
                || Some(a_layer) == pad.padstack.drill.end;
        }

        if mode == UnconnectedLayerMode::RemoveExceptStartAndEnd && a_layer.is_external_copper() {
            return true;
        }

        // ZLO_FORCE_FLASHED override
        if pad.zone_layer_overrides.get(&layer).copied()
            == Some(kicad_pcb::pcb_track::ZoneLayerOverride::ForceFlashed)
        {
            return true;
        }

        // NOTE(kicad parity): the C++ consults
        // GetConnectivity()->IsConnectedOnLayer(); without an oracle this
        // port keeps the copper (flashes).
        return match flash_query {
            Some(q) => q(item, a_layer),
            None => true,
        };
    }

    true
}

/// `PAD::FlashLayer( const LSET& )` (`pad.cpp:431`).
pub fn pad_flash_layer_set(
    pad: &Pad,
    layers: &Lset,
    item: FlashItem,
    flash_query: Option<&FlashQuery<'_>>,
) -> bool {
    layers.iter().any(|layer| pad_flash_layer(pad, layer, item, flash_query))
}

/// `PAD::GetSolderMaskExpansion( PCB_LAYER_ID )` (`pad.cpp`).
///
/// The DRC-rule branch (`SOLDER_MASK_EXPANSION_CONSTRAINT` from custom
/// rules) is not ported — custom DRC rules are project-side data.
pub fn pad_solder_mask_expansion(
    board: &Board,
    footprint: &Footprint,
    pad: &Pad,
    a_layer: PcbLayerId,
) -> i32 {
    // Pads defined only on mask layers use the shape defined by the pad
    // settings only.
    if (pad.padstack.layer_set & Lset::all_cu()).is_empty() {
        return 0;
    }

    let layer = if a_layer.is_front() {
        PcbLayerId::FMask
    } else if a_layer.is_back() {
        PcbLayerId::BMask
    } else {
        return 0;
    };

    let pad_margin = if layer == PcbLayerId::FMask {
        pad.padstack.front_mask_props.solder_mask_margin
    } else {
        pad.padstack.back_mask_props.solder_mask_margin
    };

    let margin = pad_margin
        .or(footprint.solder_mask_margin)
        .unwrap_or(board.design_settings.solder_mask_expansion);

    let cu_layer = if layer == PcbLayerId::BMask { PcbLayerId::BCu } else { PcbLayerId::FCu };

    let mut margin_value = margin;

    // ensure mask have a size always >= 0
    if margin_value < 0 {
        let size = pad.padstack.size(cu_layer);
        let minsize = -size.x.min(size.y) / 2;

        if margin_value < minsize {
            margin_value = minsize;
        }
    }

    margin_value
}

/// `PAD::GetSolderPasteMargin( PCB_LAYER_ID )` (`pad.cpp`).
pub fn pad_solder_paste_margin(
    board: &Board,
    footprint: &Footprint,
    pad: &Pad,
    a_layer: PcbLayerId,
) -> Vector2I {
    if (pad.padstack.layer_set & Lset::all_cu()).is_empty() {
        return Vector2I::new(0, 0);
    }

    let layer = if a_layer.is_front() {
        PcbLayerId::FPaste
    } else if a_layer.is_back() {
        PcbLayerId::BPaste
    } else {
        return Vector2I::new(0, 0);
    };

    let (pad_margin, pad_ratio) = if layer == PcbLayerId::FPaste {
        (
            pad.padstack.front_mask_props.solder_paste_margin,
            pad.padstack.front_mask_props.solder_paste_margin_ratio,
        )
    } else {
        (
            pad.padstack.back_mask_props.solder_paste_margin,
            pad.padstack.back_mask_props.solder_paste_margin_ratio,
        )
    };

    let margin = pad_margin
        .or(footprint.solder_paste_margin)
        .unwrap_or(board.design_settings.solder_paste_margin);

    let mratio = pad_ratio
        .or(footprint.solder_paste_margin_ratio)
        .unwrap_or(board.design_settings.solder_paste_margin_ratio);

    let cu_layer = if layer == PcbLayerId::BPaste { PcbLayerId::BCu } else { PcbLayerId::FCu };
    let pad_size = pad.padstack.size(cu_layer);

    let mut pad_margin = Vector2I::new(
        margin + kiround(pad_size.x as f64 * mratio),
        margin + kiround(pad_size.y as f64 * mratio),
    );

    // ensure paste have a size always >= 0
    if pad.padstack.shape(layer) != PadShape::Custom {
        if pad_margin.x < -pad_size.x / 2 {
            pad_margin.x = -pad_size.x / 2;
        }

        if pad_margin.y < -pad_size.y / 2 {
            pad_margin.y = -pad_size.y / 2;
        }
    }

    pad_margin
}

/// `PAD::MergePrimitivesAsPolygon( aLayer, aMergedPolygon, aErrorLoc )`
/// (`pad.cpp:3279`) — anchor shape + custom primitives, in pad-local
/// coordinates. Mirrors the private implementation in
/// `kicad-zone-filler/src/item_transforms.rs`.
pub fn pad_merge_primitives_as_polygon(
    pad: &Pad,
    layer: PcbLayerId,
    merged: &mut kicad_math::shape_poly_set::ShapePolySet,
    error_loc: kicad_zone_filler::convert_shapes::ErrorLoc,
    max_error: i32,
) {
    use kicad_zone_filler::convert_shapes::transform_circle_to_polygon;
    use kicad_zone_filler::item_transforms::eda_shape_transform_shape_to_polygon;

    merged.remove_all_contours();

    // Add the anchor pad shape; the anchor pad is always at 0,0.
    let pad_size = pad.padstack.size(layer);

    match pad.padstack.copper_layer(layer).shape.anchor_shape {
        PadShape::Rectangle => {
            merged.new_outline();
            merged.append(Vector2I::new(-pad_size.x / 2, -pad_size.y / 2));
            merged.append(Vector2I::new(pad_size.x / 2, -pad_size.y / 2));
            merged.append(Vector2I::new(pad_size.x / 2, pad_size.y / 2));
            merged.append(Vector2I::new(-pad_size.x / 2, pad_size.y / 2));
        }
        _ => {
            transform_circle_to_polygon(
                merged,
                Vector2I::new(0, 0),
                pad_size.x / 2,
                max_error,
                error_loc,
                0,
            );
        }
    }

    let mut polyset = kicad_math::shape_poly_set::ShapePolySet::new();

    for primitive in &pad.padstack.copper_layer(layer).custom_shapes {
        if !primitive.shape.proxy_item {
            eda_shape_transform_shape_to_polygon(
                &primitive.shape,
                &mut polyset,
                0,
                max_error,
                error_loc,
                false,
                false,
            );
        }
    }

    polyset.simplify();

    if polyset.outline_count() > 0 {
        merged.boolean_add(&polyset);
        merged.fracture(true);
    }
}

// ---------------------------------------------------------------------------
// Vias
// ---------------------------------------------------------------------------

/// `PCB_VIA::IsTented( PCB_LAYER_ID )` (`pcb_track.cpp:1400`).
pub fn via_is_tented(board: &Board, via: &PcbVia, layer: PcbLayerId) -> bool {
    if !layer.is_front() && !layer.is_back() {
        return true; // wxCHECK fallback
    }

    let front = layer.is_front();

    if front {
        if let Some(v) = via.padstack.front_mask_props.has_solder_mask {
            return v;
        }
    } else if let Some(v) = via.padstack.back_mask_props.has_solder_mask {
        return v;
    }

    if front {
        board.design_settings.tent_vias_front
    } else {
        board.design_settings.tent_vias_back
    }
}

/// `PCB_VIA::GetLayerSet` (`pcb_track.cpp`).
pub fn via_layer_set(board: &Board, via: &PcbVia) -> Lset {
    let mut layermask = Lset::new();

    let Some(start) = via.padstack.drill.start else { return layermask };

    if via.via_type == ViaType::Through {
        layermask = Lset::all_cu_mask(board.copper_layer_count());
    } else {
        let end = via.padstack.drill.end.unwrap_or(PcbLayerId::BCu);
        let mut cnt = board.copper_layer_count();

        // LAYER_RANGE( start, end, copper count ) in stackup order.
        for id in layer_range(start, end, board.copper_layer_count()) {
            layermask.set(id);

            cnt -= 1;
            if cnt <= 0 {
                break;
            }
        }
    }

    if !via_is_tented(board, via, PcbLayerId::FMask) && layermask.test(PcbLayerId::FCu) {
        layermask.set(PcbLayerId::FMask);
    }

    if !via_is_tented(board, via, PcbLayerId::BMask) && layermask.test(PcbLayerId::BCu) {
        layermask.set(PcbLayerId::BMask);
    }

    layermask
}

/// `LAYER_RANGE( start, end, count )` (`include/layer_range.h`): copper
/// layers from `start` to `end` in stackup (front-to-back) order.
pub fn layer_range(start: PcbLayerId, end: PcbLayerId, copper_count: i32) -> Vec<PcbLayerId> {
    let stack = kicad_pcb::layer_ids::copper_layer_range(copper_count);

    let s = stack.iter().position(|l| *l == start);
    let e = stack.iter().position(|l| *l == end);

    match (s, e) {
        (Some(mut s), Some(mut e)) => {
            if s > e {
                std::mem::swap(&mut s, &mut e);
            }
            stack[s..=e].to_vec()
        }
        _ => Vec::new(),
    }
}

/// `PCB_VIA::IsOnLayer( PCB_LAYER_ID )` (`pcb_track.cpp:1482`).
pub fn via_is_on_layer(board: &Board, via: &PcbVia, layer: PcbLayerId) -> bool {
    let start = via.padstack.drill.start.unwrap_or(PcbLayerId::FCu);
    let end = via.padstack.drill.end.unwrap_or(PcbLayerId::BCu);

    if layer.is_copper() && layer_range(start, end, board.copper_layer_count()).contains(&layer) {
        return true;
    }

    if layer == PcbLayerId::FMask {
        return start == PcbLayerId::FCu && !via_is_tented(board, via, PcbLayerId::FMask);
    } else if layer == PcbLayerId::BMask {
        return end == PcbLayerId::BCu && !via_is_tented(board, via, PcbLayerId::BMask);
    }

    false
}

/// `PCB_VIA::FlashLayer( int )` (`pcb_track.cpp:1953`).
pub fn via_flash_layer(
    board: &Board,
    via: &PcbVia,
    layer: PcbLayerId,
    item: FlashItem,
    flash_query: Option<&FlashQuery<'_>>,
) -> bool {
    if !via_is_on_layer(board, via, layer) {
        return false;
    }

    if !layer.is_copper() {
        return true;
    }

    match via.padstack.unconnected_layer_mode {
        UnconnectedLayerMode::KeepAll => return true,
        UnconnectedLayerMode::RemoveExceptStartAndEnd => {
            if Some(layer) == via.padstack.drill.start || Some(layer) == via.padstack.drill.end {
                return true;
            }
        }
        UnconnectedLayerMode::RemoveAll => {}
        UnconnectedLayerMode::StartEndOnly => {
            return Some(layer) == via.padstack.drill.start
                || Some(layer) == via.padstack.drill.end;
        }
    }

    if via.zone_layer_overrides.get(&layer).copied()
        == Some(kicad_pcb::pcb_track::ZoneLayerOverride::ForceFlashed)
    {
        return true;
    }

    // NOTE(kicad parity): connectivity query; flash when no oracle is given.
    match flash_query {
        Some(q) => q(item, layer),
        None => true,
    }
}

/// `PCB_VIA::FlashLayer( const LSET& )` (`pcb_track.cpp:1941`).
pub fn via_flash_layer_set(
    board: &Board,
    via: &PcbVia,
    layers: &Lset,
    item: FlashItem,
    flash_query: Option<&FlashQuery<'_>>,
) -> bool {
    layers.iter().any(|layer| via_flash_layer(board, via, layer, item, flash_query))
}

/// `PCB_VIA::GetSolderMaskExpansion` (`pcb_track.cpp:1423`).
pub fn via_solder_mask_expansion(board: &Board) -> i32 {
    board.design_settings.solder_mask_expansion
}

/// `PCB_VIA::GetDrillValue` (`pcb_track.cpp:694`); the netclass fallback
/// resolves the via's effective netclass from the board's legacy netclass
/// tables (pre-v6 boards store netclasses + `add_net` membership in the board
/// file; modern boards always write an explicit `(drill …)`, so for them the
/// fallback never fires). Project-file netclasses are out of scope, so an
/// unresolved class falls back to the stock NETCLASS defaults (0.3 mm via /
/// 0.1 mm microvia).
pub fn via_drill_value(board: &Board, via: &PcbVia) -> i32 {
    if via.padstack.drill.size.x > 0 {
        return via.padstack.drill.size.x;
    }

    let micro = via.via_type == ViaType::Microvia;
    let builtin = if micro { DEFAULT_UVIA_DRILL_IU } else { DEFAULT_VIA_DRILL_IU };

    // Effective netclass: the legacy `add_net` membership for the via's net
    // name, else the legacy Default class, else the built-in defaults.
    let bds = &board.design_settings;
    let net_name = board
        .net_info
        .net_by_code(via.track.connected.net_code)
        .map(|n| n.net_name.as_str());

    let class_drill = |nc: &kicad_pcb::board_design_settings::LegacyNetclass| {
        if micro { nc.uvia_drill } else { nc.via_drill }
    };

    if let Some(name) = net_name {
        if let Some((_, class_name)) =
            bds.legacy_netclass_patterns.iter().find(|(net, _)| net == name)
        {
            if let Some(nc) = bds.legacy_netclasses.iter().find(|nc| &nc.name == class_name) {
                if let Some(drill) = class_drill(nc) {
                    return drill;
                }
            }
        }
    }

    class_drill(&bds.legacy_default_netclass).unwrap_or(builtin)
}

// ---------------------------------------------------------------------------
// Tracks
// ---------------------------------------------------------------------------

/// `PCB_TRACK::GetLayerSet` (`pcb_track.cpp`).
pub fn track_layer_set(track: &PcbTrack) -> Lset {
    let mut layermask = Lset::from_layers(&[track.item.layer]);

    if track.has_solder_mask {
        if layermask.test(PcbLayerId::FCu) {
            layermask.set(PcbLayerId::FMask);
        } else if layermask.test(PcbLayerId::BCu) {
            layermask.set(PcbLayerId::BMask);
        }
    }

    layermask
}

/// `PCB_TRACK::IsOnLayer` (`pcb_track.cpp:1465`).
pub fn track_is_on_layer(track: &PcbTrack, layer: PcbLayerId) -> bool {
    if layer == track.item.layer {
        return true;
    }

    track.has_solder_mask
        && ((layer == PcbLayerId::FMask && track.item.layer == PcbLayerId::FCu)
            || (layer == PcbLayerId::BMask && track.item.layer == PcbLayerId::BCu))
}

/// `PCB_TRACK::GetSolderMaskExpansion` (`pcb_track.cpp:1432`); the DRC-rule
/// branch is not ported (project-side custom rules).
pub fn track_solder_mask_expansion(board: &Board, track: &PcbTrack) -> i32 {
    let mut margin = track
        .solder_mask_margin
        .unwrap_or(board.design_settings.solder_mask_expansion);

    // Ensure the resulting mask opening has a non-negative size
    if margin < 0 {
        margin = margin.max(-track.width / 2);
    }

    margin
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `pcb_track.cpp` GetLayerSet for a plain track.
    #[test]
    fn track_layer_set_mask() {
        let mut t = PcbTrack::default();
        assert_eq!(track_layer_set(&t).count(), 1);
        t.has_solder_mask = true;
        assert!(track_layer_set(&t).test(PcbLayerId::FMask));
    }

    /// Default via: through, tented both sides per BDS defaults.
    #[test]
    fn via_layerset_through() {
        let board = Board::default();
        let via = PcbVia::default();
        let ls = via_layer_set(&board, &via);
        assert!(ls.test(PcbLayerId::FCu));
        assert!(ls.test(PcbLayerId::BCu));
        // tent_vias_front/back default true -> no mask layers
        assert!(!ls.test(PcbLayerId::FMask));
    }
}
