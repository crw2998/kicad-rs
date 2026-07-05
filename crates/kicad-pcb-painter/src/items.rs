//! `VIEW_ITEM` wrappers for `kicad-pcb` board items.
//!
//! kicad-pcb is a data-only model (items are plain structs owned by
//! `Board`'s vectors, no vtables, no parent pointers), so the painter crate
//! wraps them: a shared [`BoardCtx`] owns the `Board` plus the derived
//! render state (visible layers/elements, flash-layer answers), and each
//! registered view item is a [`PcbItem`] holding an [`ItemRef`] index path
//! into the board. `ViewGetLayers` / `ViewGetLOD` / `ViewBBox` are ported
//! from **KiCad 9.0.2** (the rendering oracle; master deltas are noted
//! inline) — see `pcbnew/pcb_track.cpp`, `pad.cpp`, `footprint.cpp`,
//! `zone.cpp`, `pcb_text.cpp`, `pcb_field.cpp`, `pcb_textbox.cpp`,
//! `pcb_shape.cpp`, `pcb_group.cpp`, `board_item.cpp`.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use kicad_connectivity::board_index::BoardItemRef;
use kicad_connectivity::connectivity_data::ConnectivityData;
use kicad_math::Box2I;
use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::footprint::{Footprint, FootprintGraphicItem};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pad::Pad;
use kicad_pcb::padstack::{PadAttrib, UnconnectedLayerMode};
use kicad_pcb::pcb_dimension::{
    PcbDimAligned, PcbDimCenter, PcbDimLeader, PcbDimOrthogonal, PcbDimRadial,
};
use kicad_pcb::pcb_field::PcbField;
use kicad_pcb::pcb_group::PcbGroup;
use kicad_pcb::pcb_shape::PcbShape;
use kicad_pcb::pcb_table::PcbTable;
use kicad_pcb::pcb_target::PcbTarget;
use kicad_pcb::pcb_text::PcbText;
use kicad_pcb::pcb_textbox::PcbTextbox;
use kicad_pcb::pcb_track::{PcbArc, PcbTrack, PcbVia, ViaType};
use kicad_pcb::zone::Zone;
use kicad_pcb_plot::item_helpers::{
    layer_range, pad_flash_layer, pad_flash_layer_set, via_flash_layer,
    via_is_on_layer, via_layer_set, FlashItem,
};
use kicad_view::view::View;
use kicad_view::view_item::{ViewItem, LOD_HIDE, LOD_SHOW};

use crate::bbox;
use crate::gal_layers::*;

/// mm → IU (nanometres).
pub fn mm_to_iu(mm: f64) -> i32 {
    (mm * 1e6).round() as i32
}

/// `ADVANCED_CFG::m_HoleWallThickness` = 0.020 mm (advanced_config.cpp).
pub fn hole_plating_thickness() -> i32 {
    mm_to_iu(0.020)
}

/// `ADVANCED_CFG::m_HoleWallPaintingMultiplier` = 1.5.
pub const HOLE_WALL_PAINTING_MULTIPLIER: f64 = 1.5;

/// Key for the precomputed flash-layer table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FlashKey {
    /// (footprint index, pad index)
    Pad(usize, usize),
    /// board.tracks index of the via
    Via(usize),
}

/// Shared render context: the board plus the visibility state real pcbnew
/// derives from the project's `.kicad_prl`.
pub struct BoardCtx {
    pub board: Board,
    /// `BOARD::GetVisibleLayers()` (prl `board.visible_layers`).
    pub visible_layers: Lset,
    /// `BOARD::GetEnabledLayers()`.
    pub enabled_layers: Lset,
    /// `BOARD::IsElementVisible( GAL_LAYER_ID )` — the visible set derived
    /// from prl `board.visible_items` + `GAL_SET::DefaultVisible()`.
    pub visible_elements: BTreeSet<i32>,
    /// `BOARD_DESIGN_SETTINGS::m_MaxError`.
    pub max_error: i32,
    /// Pre-answered `IsConnectedOnLayer` queries for pads/vias whose
    /// padstack removes unconnected copper (the connectivity engine cannot
    /// be queried lazily from `&self`): (item, copper layer) → connected.
    pub connected_on_layer: BTreeMap<(FlashKey, i32), bool>,
    /// `BOARD_CONNECTED_ITEM::GetOwnClearance( layer )` for every pad ×
    /// enabled copper layer, evaluated through the DRC engine (netclass /
    /// board-minimum clearances) exactly like real pcbnew resolves the
    /// pad-clearance display rings.
    pub pad_clearance: BTreeMap<(usize, usize, i32), i32>,
    /// `BOARD_DESIGN_SETTINGS::GetLineThickness( F_SilkS ) * 4` — the
    /// locked-item shadow margin. The silk line-width default lives in the
    /// project file (`board.design_settings.defaults.silk_line_width`).
    pub locked_shadow_margin: i32,
    /// `BOARD_DESIGN_SETTINGS::GetBiggestClearanceValue()`
    /// (board_design_settings.cpp:1278, 9.0.2) evaluated against the
    /// compiled DRC engine: max of the BDS minima (`m_MinClearance`,
    /// `m_HoleClearance`, `m_HoleToHoleMin`, `m_CopperEdgeClearance`) and
    /// the worst CLEARANCE / PHYSICAL_CLEARANCE / HOLE_CLEARANCE /
    /// EDGE_CLEARANCE / HOLE_TO_HOLE constraints (implicit netclass rules
    /// included). Feeds `PCB_TRACK::ViewBBox`.
    pub biggest_clearance: i32,
    /// `BOARD::GetMaxClearanceValue()` (board.cpp:957, 9.0.2):
    /// `GetBiggestClearanceValue()` + zone local clearances (rule areas
    /// contribute 0) + pad clearance overrides. Feeds `PAD::ViewBBox` /
    /// `FOOTPRINT::ViewBBox`.
    pub max_clearance: i32,
    /// `PCBNEW_SETTINGS::m_Display.m_PadClearance` — `PAD::ViewBBox` reads
    /// it through `Kiface().KifaceSettings()` (pad.cpp:2482, 9.0.2).
    /// Default true (pcbnew_settings.cpp / rig config template). A `Cell`
    /// so the host can set it after `BoardCtx::new` returns the `Rc`.
    pub pad_clearance_display: std::cell::Cell<bool>,
}

impl BoardCtx {
    pub fn new(
        board: Board,
        visible_layers: Lset,
        visible_elements: BTreeSet<i32>,
        project_json: Option<&serde_json::Value>,
    ) -> Rc<BoardCtx> {
        let enabled_layers = board.enabled_layers();
        let max_error = board.design_settings.max_error;

        // m_lockedShadowMargin = GetLineThickness( F_SilkS ) * 4; the silk
        // line width comes from the project file's defaults (fallback: the
        // BDS default 0.1 mm).
        let silk_line_width = project_json
            .and_then(|doc| {
                doc.pointer("/board/design_settings/defaults/silk_line_width")
                    .and_then(serde_json::Value::as_f64)
            })
            .map(mm_to_iu)
            .unwrap_or(board.design_settings.line_thickness[kicad_pcb::board_design_settings::LAYER_CLASS_SILK]);
        let locked_shadow_margin = silk_line_width * 4;

        // GetOwnClearance for pads (the pad-clearance display rings): the
        // real resolver is the DRC engine (implicit board rules + project
        // netclasses).
        let mut pad_clearance: BTreeMap<(usize, usize, i32), i32> = BTreeMap::new();

        // BOARD_DESIGN_SETTINGS::GetBiggestClearanceValue() — the BDS
        // minima seed (the project file's `rules.*` overrides the model
        // defaults exactly like the C++ NESTED_SETTINGS load). The worst
        // DRC-engine constraints are folded in below once the engine is
        // compiled; without an engine the C++ returns just the seed.
        let mut biggest_clearance = {
            let mut bds = board.design_settings.clone();
            if let Some(doc) = project_json {
                kicad_drc::board_adapter::apply_project_design_settings(&mut bds, doc);
            }
            bds.min_clearance
                .max(bds.hole_clearance)
                .max(bds.hole_to_hole_min)
                .max(bds.copper_edge_clearance)
        };

        if let Ok(prepared) =
            kicad_drc::board_adapter::prepare_drc(&board, project_json, None, false)
        {
            // QueryWorstConstraint over the five clearance families —
            // only positive minima raise the value (the C++ query starts
            // its `worst` at 0), which `.max()` reproduces.
            {
                use kicad_drc::board_adapter::worst_constraint_min;
                use kicad_drc::drc_rule::DrcConstraintType as Ct;
                for ct in [
                    Ct::Clearance,
                    Ct::PhysicalClearance,
                    Ct::HoleClearance,
                    Ct::EdgeClearance,
                    Ct::HoleToHole,
                ] {
                    biggest_clearance = biggest_clearance
                        .max(worst_constraint_min(&prepared.engine, ct, false).unwrap_or(0));
                }
            }
            // Map snapshot items back to (footprint, pad) indices by uuid.
            let mut pad_index: BTreeMap<String, (usize, usize)> = BTreeMap::new();
            for (fp_idx, fp) in board.footprints.iter().enumerate() {
                for (pad_idx, pad) in fp.pads.iter().enumerate() {
                    pad_index.insert(pad.item.uuid.as_string(), (fp_idx, pad_idx));
                }
            }

            let copper = Lset::all_cu_mask(board.copper_layer_count()) & enabled_layers;

            for item in &prepared.snapshot.items {
                if item.kind != kicad_drc::item::KicadT::Pad {
                    continue;
                }
                let Some(&(fp_idx, pad_idx)) = pad_index.get(&item.uuid) else {
                    continue;
                };

                // PAD::GetOwnClearance: NPTH pads evaluate the *hole*
                // clearance instead of the copper clearance.
                let is_npth = board.footprints[fp_idx].pads[pad_idx].attribute == PadAttrib::Npth;
                let ctype = if is_npth {
                    kicad_drc::drc_rule::DrcConstraintType::HoleClearance
                } else {
                    kicad_drc::drc_rule::DrcConstraintType::Clearance
                };

                for layer in copper.iter() {
                    let constraint = prepared.engine.eval_rules(
                        ctype,
                        Some(&item.drc),
                        None,
                        layer,
                    );
                    let v = constraint.value();
                    let clearance = if v.has_min() { v.min() } else { 0 };
                    pad_clearance.insert((fp_idx, pad_idx, layer.as_i32()), clearance);
                }
            }
        }

        // Precompute connectivity-dependent flash answers.
        let mut connected_on_layer = BTreeMap::new();
        let mut need_connectivity = false;

        for (fp_idx, fp) in board.footprints.iter().enumerate() {
            for (pad_idx, pad) in fp.pads.iter().enumerate() {
                if pad.attribute == PadAttrib::Pth
                    && pad.padstack.unconnected_layer_mode != UnconnectedLayerMode::KeepAll
                {
                    need_connectivity = true;
                    let _ = (fp_idx, pad_idx);
                }
            }
        }

        for item in &board.tracks {
            if let TrackItem::Via(via) = item {
                if via.padstack.unconnected_layer_mode != UnconnectedLayerMode::KeepAll {
                    need_connectivity = true;
                }
            }
        }

        if need_connectivity {
            let conn = ConnectivityData::build(&board);
            let copper = Lset::all_cu_mask(board.copper_layer_count());

            for (fp_idx, fp) in board.footprints.iter().enumerate() {
                for (pad_idx, pad) in fp.pads.iter().enumerate() {
                    if pad.attribute != PadAttrib::Pth
                        || pad.padstack.unconnected_layer_mode == UnconnectedLayerMode::KeepAll
                    {
                        continue;
                    }

                    for layer in copper.iter() {
                        let connected = conn.is_connected_on_layer(
                            BoardItemRef::Pad(fp_idx, pad_idx),
                            layer,
                        );
                        connected_on_layer
                            .insert((FlashKey::Pad(fp_idx, pad_idx), layer.as_i32()), connected);
                    }
                }
            }

            for (t_idx, item) in board.tracks.iter().enumerate() {
                if let TrackItem::Via(via) = item {
                    if via.padstack.unconnected_layer_mode == UnconnectedLayerMode::KeepAll {
                        continue;
                    }

                    for layer in copper.iter() {
                        let connected =
                            conn.is_connected_on_layer(BoardItemRef::Track(t_idx), layer);
                        connected_on_layer.insert((FlashKey::Via(t_idx), layer.as_i32()), connected);
                    }
                }
            }
        }

        // BOARD::GetMaxClearanceValue() (board.cpp:957, 9.0.2): fold in the
        // zone local clearances (ZONE::GetLocalClearance — rule areas
        // return 0) and the pad clearance overrides
        // (PAD::GetClearanceOverrides — pad-local, else footprint-local).
        let mut max_clearance = biggest_clearance;

        for zone in &board.zones {
            if !zone.is_rule_area {
                max_clearance = max_clearance.max(zone.zone_clearance);
            }
        }

        for fp in &board.footprints {
            for pad in &fp.pads {
                if let Some(override_v) = pad.local_clearance().or(fp.clearance) {
                    max_clearance = max_clearance.max(override_v);
                }
            }

            for zone in &fp.zones {
                if !zone.is_rule_area {
                    max_clearance = max_clearance.max(zone.zone_clearance);
                }
            }
        }

        Rc::new(BoardCtx {
            board,
            visible_layers,
            enabled_layers,
            visible_elements,
            max_error,
            connected_on_layer,
            pad_clearance,
            locked_shadow_margin,
            biggest_clearance,
            max_clearance,
            pad_clearance_display: std::cell::Cell::new(true),
        })
    }

    /// `BOARD_CONNECTED_ITEM::GetOwnClearance( layer )` for a pad.
    pub fn pad_own_clearance(&self, key: (usize, usize), layer: PcbLayerId) -> i32 {
        self.pad_clearance
            .get(&(key.0, key.1, layer.as_i32()))
            .copied()
            .unwrap_or(0)
    }

    /// `BOARD::IsLayerVisible( PCB_LAYER_ID )`.
    pub fn is_layer_visible(&self, layer: PcbLayerId) -> bool {
        self.visible_layers.test(layer)
    }

    /// `BOARD::IsElementVisible( GAL_LAYER_ID )`.
    pub fn is_element_visible(&self, gal_layer: i32) -> bool {
        self.visible_elements.contains(&gal_layer)
    }

    /// `PAD::FlashLayer( int )` — with the precomputed connectivity answers.
    pub fn pad_flash_layer(&self, key: (usize, usize), pad: &Pad, layer: PcbLayerId) -> bool {
        let map = &self.connected_on_layer;
        let query = move |_item: FlashItem, l: PcbLayerId| -> bool {
            map.get(&(FlashKey::Pad(key.0, key.1), l.as_i32()))
                .copied()
                .unwrap_or(true)
        };
        pad_flash_layer(pad, layer, FlashItem::Pad(key.0, key.1), Some(&query))
    }

    /// `PAD::FlashLayer( const LSET& )`.
    pub fn pad_flash_layer_set(&self, key: (usize, usize), pad: &Pad, layers: &Lset) -> bool {
        let map = &self.connected_on_layer;
        let query = move |_item: FlashItem, l: PcbLayerId| -> bool {
            map.get(&(FlashKey::Pad(key.0, key.1), l.as_i32()))
                .copied()
                .unwrap_or(true)
        };
        pad_flash_layer_set(pad, layers, FlashItem::Pad(key.0, key.1), Some(&query))
    }

    /// `PCB_VIA::FlashLayer( int )`.
    pub fn via_flash_layer(&self, track_idx: usize, via: &PcbVia, layer: PcbLayerId) -> bool {
        let map = &self.connected_on_layer;
        let query = move |_item: FlashItem, l: PcbLayerId| -> bool {
            map.get(&(FlashKey::Via(track_idx), l.as_i32()))
                .copied()
                .unwrap_or(true)
        };
        via_flash_layer(&self.board, via, layer, FlashItem::Via(track_idx), Some(&query))
    }

    /// `PCB_VIA::FlashLayer( LSET )`.
    pub fn via_flash_layer_set(&self, track_idx: usize, via: &PcbVia, layers: &Lset) -> bool {
        layers.iter().any(|l| self.via_flash_layer(track_idx, via, l))
    }
}

/// Index path of a board item inside [`BoardCtx::board`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemRef {
    BoardDrawing(usize),
    BoardTrack(usize),
    BoardZone(usize),
    BoardGroup(usize),
    Footprint(usize),
    FpField(usize, usize),
    FpPad(usize, usize),
    FpZone(usize, usize),
    FpGroup(usize, usize),
    FpDrawing(usize, usize),
}

/// A resolved borrow of the underlying item.
pub enum ResolvedItem<'a> {
    Track(&'a PcbTrack),
    TrackArc(&'a PcbArc),
    Via(&'a PcbVia),
    Pad(&'a Pad),
    Shape(&'a PcbShape),
    Text(&'a PcbText),
    Field(&'a PcbField),
    Textbox(&'a PcbTextbox),
    Table(&'a PcbTable),
    Zone(&'a Zone),
    Footprint(&'a Footprint),
    DimAligned(&'a PcbDimAligned),
    DimOrthogonal(&'a PcbDimOrthogonal),
    DimRadial(&'a PcbDimRadial),
    DimLeader(&'a PcbDimLeader),
    DimCenter(&'a PcbDimCenter),
    Target(&'a PcbTarget),
    Group(&'a PcbGroup),
    /// Reference images / barcodes / points — not rendered in M1.
    Unsupported,
}

/// One registered view item.
pub struct PcbItem {
    pub ctx: Rc<BoardCtx>,
    pub item_ref: ItemRef,
    /// `EDA_ITEM::IsSelected()` (`m_flags & SELECTED`). Selection lives on
    /// the C++ items; here it is plain settable state so the `GetColor`
    /// selection branches are complete for M4 (no live session renders a
    /// selection in M2 — not rig-testable yet, unit-tested only).
    pub selected: std::cell::Cell<bool>,
    /// `EDA_ITEM::IsBrightened()` (`m_flags & BRIGHTENED`) — the selection
    /// disambiguation ("clarify") state. Same M4 seam as `selected`.
    pub brightened: std::cell::Cell<bool>,
}

/// `LSET::test` over a raw i32 layer id (out-of-range ids test false).
pub fn lset_test_i32(set: &Lset, layer: i32) -> bool {
    PcbLayerId::from_i32(layer).map(|l| set.test(l)).unwrap_or(false)
}

fn resolve_drawing(item: &BoardDrawingItem) -> ResolvedItem<'_> {
    match item {
        BoardDrawingItem::Shape(s) => ResolvedItem::Shape(s),
        BoardDrawingItem::Text(t) => ResolvedItem::Text(t),
        BoardDrawingItem::Textbox(tb) => ResolvedItem::Textbox(tb),
        BoardDrawingItem::Table(t) => ResolvedItem::Table(t),
        BoardDrawingItem::DimAligned(d) => ResolvedItem::DimAligned(d),
        BoardDrawingItem::DimOrthogonal(d) => ResolvedItem::DimOrthogonal(d),
        BoardDrawingItem::DimRadial(d) => ResolvedItem::DimRadial(d),
        BoardDrawingItem::DimLeader(d) => ResolvedItem::DimLeader(d),
        BoardDrawingItem::DimCenter(d) => ResolvedItem::DimCenter(d),
        BoardDrawingItem::Target(t) => ResolvedItem::Target(t),
        BoardDrawingItem::ReferenceImage(_)
        | BoardDrawingItem::Barcode(_)
        | BoardDrawingItem::Point(_) => ResolvedItem::Unsupported,
    }
}

fn resolve_fp_drawing(item: &FootprintGraphicItem) -> ResolvedItem<'_> {
    match item {
        FootprintGraphicItem::Shape(s) => ResolvedItem::Shape(s),
        FootprintGraphicItem::Text(t) => ResolvedItem::Text(t),
        FootprintGraphicItem::Textbox(tb) => ResolvedItem::Textbox(tb),
        FootprintGraphicItem::Table(t) => ResolvedItem::Table(t),
        FootprintGraphicItem::DimAligned(d) => ResolvedItem::DimAligned(d),
        FootprintGraphicItem::DimOrthogonal(d) => ResolvedItem::DimOrthogonal(d),
        FootprintGraphicItem::DimRadial(d) => ResolvedItem::DimRadial(d),
        FootprintGraphicItem::DimLeader(d) => ResolvedItem::DimLeader(d),
        FootprintGraphicItem::DimCenter(d) => ResolvedItem::DimCenter(d),
        FootprintGraphicItem::ReferenceImage(_)
        | FootprintGraphicItem::Barcode(_)
        | FootprintGraphicItem::Point(_) => ResolvedItem::Unsupported,
    }
}

impl PcbItem {
    pub fn new(ctx: Rc<BoardCtx>, item_ref: ItemRef) -> Rc<PcbItem> {
        Rc::new(PcbItem {
            ctx,
            item_ref,
            selected: std::cell::Cell::new(false),
            brightened: std::cell::Cell::new(false),
        })
    }

    /// `EDA_ITEM::IsSelected()`.
    pub fn is_selected(&self) -> bool {
        self.selected.get()
    }

    /// `EDA_ITEM::IsBrightened()`.
    pub fn is_brightened(&self) -> bool {
        self.brightened.get()
    }

    /// Borrow the underlying item.
    pub fn resolve(&self) -> ResolvedItem<'_> {
        let b = &self.ctx.board;
        match self.item_ref {
            ItemRef::BoardDrawing(i) => resolve_drawing(&b.drawings[i]),
            ItemRef::BoardTrack(i) => match &b.tracks[i] {
                TrackItem::Track(t) => ResolvedItem::Track(t),
                TrackItem::Arc(a) => ResolvedItem::TrackArc(a),
                TrackItem::Via(v) => ResolvedItem::Via(v),
            },
            ItemRef::BoardZone(i) => ResolvedItem::Zone(&b.zones[i]),
            ItemRef::BoardGroup(i) => ResolvedItem::Group(&b.groups[i]),
            ItemRef::Footprint(i) => ResolvedItem::Footprint(&b.footprints[i]),
            ItemRef::FpField(f, i) => ResolvedItem::Field(&b.footprints[f].fields[i]),
            ItemRef::FpPad(f, i) => ResolvedItem::Pad(&b.footprints[f].pads[i]),
            ItemRef::FpZone(f, i) => ResolvedItem::Zone(&b.footprints[f].zones[i]),
            ItemRef::FpGroup(f, i) => ResolvedItem::Group(&b.footprints[f].groups[i]),
            ItemRef::FpDrawing(f, i) => resolve_fp_drawing(&b.footprints[f].drawings[i]),
        }
    }

    /// The parent footprint, if this item is a footprint child.
    pub fn parent_footprint(&self) -> Option<&Footprint> {
        match self.item_ref {
            ItemRef::FpField(f, _)
            | ItemRef::FpPad(f, _)
            | ItemRef::FpZone(f, _)
            | ItemRef::FpGroup(f, _)
            | ItemRef::FpDrawing(f, _) => Some(&self.ctx.board.footprints[f]),
            _ => None,
        }
    }

    /// `BOARD_ITEM::IsLocked()` — an item is locked if its own flag is set;
    /// footprint children inherit the parent's lock for the shadow layers
    /// only in master (9.0.2 does not) so only the own flag is used here.
    fn is_locked(&self) -> bool {
        match self.resolve() {
            ResolvedItem::Track(t) => t.item.is_locked,
            ResolvedItem::TrackArc(a) => a.track.item.is_locked,
            ResolvedItem::Via(v) => v.track.item.is_locked,
            ResolvedItem::Pad(p) => p.item.is_locked,
            ResolvedItem::Shape(s) => s.item.is_locked,
            ResolvedItem::Text(t) => t.item.is_locked,
            ResolvedItem::Field(f) => f.text.item.is_locked,
            ResolvedItem::Textbox(tb) => tb.shape.item.is_locked,
            ResolvedItem::Table(t) => t.item.is_locked,
            ResolvedItem::Zone(z) => z.item.is_locked,
            ResolvedItem::Footprint(f) => f.is_locked(),
            ResolvedItem::DimAligned(d) => d.dim.text.item.is_locked,
            ResolvedItem::DimOrthogonal(d) => d.aligned.dim.text.item.is_locked,
            ResolvedItem::DimRadial(d) => d.dim.text.item.is_locked,
            ResolvedItem::DimLeader(d) => d.dim.text.item.is_locked,
            ResolvedItem::DimCenter(d) => d.dim.text.item.is_locked,
            ResolvedItem::Target(t) => t.item.is_locked,
            ResolvedItem::Group(g) => g.item.is_locked,
            ResolvedItem::Unsupported => false,
        }
    }

    /// The single `BOARD_ITEM::GetLayer()` for default-layer items.
    fn layer(&self) -> i32 {
        match self.resolve() {
            ResolvedItem::Track(t) => t.item.layer.as_i32(),
            ResolvedItem::TrackArc(a) => a.track.item.layer.as_i32(),
            ResolvedItem::Via(v) => v.track.item.layer.as_i32(),
            ResolvedItem::Pad(p) => p.item.layer.as_i32(),
            ResolvedItem::Shape(s) => s.item.layer.as_i32(),
            ResolvedItem::Text(t) => t.item.layer.as_i32(),
            ResolvedItem::Field(f) => f.text.item.layer.as_i32(),
            ResolvedItem::Textbox(tb) => tb.shape.item.layer.as_i32(),
            ResolvedItem::Table(t) => t.item.layer.as_i32(),
            ResolvedItem::Zone(z) => z.item.layer.as_i32(),
            ResolvedItem::Footprint(f) => f.item.layer.as_i32(),
            ResolvedItem::DimAligned(d) => d.dim.text.item.layer.as_i32(),
            ResolvedItem::DimOrthogonal(d) => d.aligned.dim.text.item.layer.as_i32(),
            ResolvedItem::DimRadial(d) => d.dim.text.item.layer.as_i32(),
            ResolvedItem::DimLeader(d) => d.dim.text.item.layer.as_i32(),
            ResolvedItem::DimCenter(d) => d.dim.text.item.layer.as_i32(),
            ResolvedItem::Target(t) => t.item.layer.as_i32(),
            ResolvedItem::Group(g) => g.item.layer.as_i32(),
            ResolvedItem::Unsupported => UNDEFINED_LAYER,
        }
    }

    /// `BOARD_ITEM::ViewGetLayers` default: `{ layer }` + locked shadow.
    fn default_layers(&self) -> Vec<i32> {
        if self.is_locked() {
            vec![self.layer(), LAYER_LOCKED_ITEM_SHADOW]
        } else {
            vec![self.layer()]
        }
    }

    fn track_layers(&self, track: &PcbTrack) -> Vec<i32> {
        // PCB_TRACK::ViewGetLayers (9.0.2 pcb_track.cpp)
        let layer = track.item.layer.as_i32();
        let mut layers = vec![layer, get_netname_layer(layer), LAYER_CLEARANCE_START + layer];

        if track.has_solder_mask {
            if layer == F_CU {
                layers.push(F_MASK);
            } else if layer == B_CU {
                layers.push(B_MASK);
            }
        }

        if track.item.is_locked {
            layers.push(LAYER_LOCKED_ITEM_SHADOW);
        }

        layers
    }

    fn via_layers(&self, via: &PcbVia) -> Vec<i32> {
        // PCB_VIA::ViewGetLayers (9.0.2 pcb_track.cpp)
        let mut layers = vec![LAYER_VIA_HOLES, LAYER_VIA_HOLEWALLS, LAYER_VIA_NETNAMES];

        let start = via.padstack.drill.start.unwrap_or(PcbLayerId::FCu);
        let end = via.padstack.drill.end.unwrap_or(PcbLayerId::BCu);
        // LAYER_RANGE( start, end, MAX_CU_LAYERS )
        let range = layer_range(start, end, 32);

        let cu_mask = self.ctx.enabled_layers;

        for layer in range {
            if !cu_mask.test(layer) {
                continue;
            }
            layers.push(LAYER_VIA_COPPER_START + layer.as_i32());
            layers.push(LAYER_CLEARANCE_START + layer.as_i32());
        }

        if via.track.item.is_locked {
            layers.push(LAYER_LOCKED_ITEM_SHADOW);
        }

        if via_is_on_layer(&self.ctx.board, via, PcbLayerId::FMask) {
            layers.push(F_MASK);
        }

        if via_is_on_layer(&self.ctx.board, via, PcbLayerId::BMask) {
            layers.push(B_MASK);
        }

        layers
    }

    fn pad_layers(&self, pad: &Pad) -> Vec<i32> {
        // PAD::ViewGetLayers (9.0.2 pad.cpp). NOTE(kicad parity): master
        // additionally emits LAYER_LOCKED_ITEM_SHADOW for locked pads;
        // 9.0.2 (the oracle) does not.

        let mut layers: Vec<i32> = Vec::with_capacity(64);

        if pad.attribute == PadAttrib::Pth {
            layers.push(LAYER_PAD_PLATEDHOLES);
            layers.push(LAYER_PAD_HOLEWALLS);
        }

        if pad.attribute == PadAttrib::Npth {
            layers.push(LAYER_NON_PLATEDHOLES);
        }

        let mut cu_layers = pad.padstack.layer_set & Lset::all_cu();
        cu_layers &= self.ctx.enabled_layers;

        if cu_layers.count() > 1 {
            for layer in cu_layers.iter() {
                layers.push(LAYER_PAD_COPPER_START + layer.as_i32());
                layers.push(LAYER_CLEARANCE_START + layer.as_i32());
            }
            layers.push(LAYER_PAD_NETNAMES);
        } else if pad.padstack.layer_set.test(PcbLayerId::FCu) {
            layers.push(LAYER_PAD_COPPER_START);
            layers.push(LAYER_CLEARANCE_START);
            if pad.attribute == PadAttrib::Pth {
                layers.push(LAYER_PAD_NETNAMES);
            } else {
                layers.push(LAYER_PAD_FR_NETNAMES);
            }
        } else if pad.padstack.layer_set.test(PcbLayerId::BCu) {
            layers.push(LAYER_PAD_COPPER_START + B_CU);
            layers.push(LAYER_CLEARANCE_START + B_CU);
            if pad.attribute == PadAttrib::Pth {
                layers.push(LAYER_PAD_NETNAMES);
            } else {
                layers.push(LAYER_PAD_BK_NETNAMES);
            }
        }

        const LAYERS_MECH: [PcbLayerId; 11] = [
            PcbLayerId::FMask,
            PcbLayerId::BMask,
            PcbLayerId::FPaste,
            PcbLayerId::BPaste,
            PcbLayerId::FAdhes,
            PcbLayerId::BAdhes,
            PcbLayerId::FSilkS,
            PcbLayerId::BSilkS,
            PcbLayerId::DwgsUser,
            PcbLayerId::Eco1User,
            PcbLayerId::Eco2User,
        ];

        for layer in LAYERS_MECH {
            if pad.padstack.layer_set.test(layer) {
                layers.push(layer.as_i32());
            }
        }

        layers
    }

    fn footprint_layers(&self, fp: &Footprint) -> Vec<i32> {
        // FOOTPRINT::ViewGetLayers (9.0.2 footprint.cpp)
        let mut layers = vec![LAYER_ANCHOR];

        if fp.item.layer == PcbLayerId::BCu {
            layers.push(LAYER_FOOTPRINTS_BK);
        } else {
            // F_Cu and the illegal-layer assert both land here.
            layers.push(LAYER_FOOTPRINTS_FR);
        }

        if fp.is_locked() {
            layers.push(LAYER_LOCKED_ITEM_SHADOW);
        }

        // IsConflicting() — courtyard-conflict flag; never set in a
        // headless render (no drag in progress).

        let mut f_silk = false;
        let mut b_silk = false;
        let mut non_silk = false;

        for item in &fp.drawings {
            let layer = kicad_pcb_plot::brditems_plotter::footprint_graphic_layer(item);
            if layer == PcbLayerId::FSilkS {
                f_silk = true;
            } else if layer == PcbLayerId::BSilkS {
                b_silk = true;
            } else {
                non_silk = true;
            }
        }

        if (f_silk || b_silk) && !non_silk && fp.pads.is_empty() {
            if f_silk {
                layers.push(F_SILKS);
            }
            if b_silk {
                layers.push(B_SILKS);
            }
        }

        layers
    }

    fn zone_layers(&self, zone: &Zone) -> Vec<i32> {
        // ZONE::ViewGetLayers (9.0.2 zone.cpp); RunOnLayers iterates the
        // LSET in ascending layer order.
        let mut layers = Vec::with_capacity(2 * zone.layer_set.count() as usize + 1);

        for layer in zone.layer_set.iter() {
            layers.push(layer.as_i32());
            layers.push(LAYER_ZONE_START + layer.as_i32());
        }

        layers
    }

    fn shape_layers(&self, shape: &PcbShape) -> Vec<i32> {
        // PCB_SHAPE::ViewGetLayers (9.0.2 pcb_shape.cpp)
        let layer = shape.item.layer.as_i32();
        let mut layers = vec![layer];

        if shape.item.layer.is_copper() {
            layers.push(get_netname_layer(layer));

            if shape.has_solder_mask {
                if layer == F_CU {
                    layers.push(F_MASK);
                } else if layer == B_CU {
                    layers.push(B_MASK);
                }
            }
        }

        if shape.item.is_locked {
            layers.push(LAYER_LOCKED_ITEM_SHADOW);
        }

        layers
    }

    // ------------------------------------------------------------------
    // LOD helpers
    // ------------------------------------------------------------------

    fn render_settings_high_contrast(&self, view: &View) -> (bool, i32) {
        match view.painter_rc_opt() {
            Some(p) => {
                let p = p.borrow();
                let s = p.get_settings();
                (s.get_high_contrast(), s.get_primary_high_contrast_layer())
            }
            None => (false, UNDEFINED_LAYER),
        }
    }

    fn track_lod(&self, track: &PcbTrack, layer: i32, view: &View) -> f64 {
        // PCB_TRACK::ViewGetLOD (9.0.2)
        let (high_contrast, primary) = self.render_settings_high_contrast(view);
        let own_layer = track.item.layer.as_i32();

        if !view.is_layer_visible(LAYER_TRACKS) {
            return LOD_HIDE;
        }

        if is_netname_layer(layer) {
            if track.connected.net_code <= 0 {
                return LOD_HIDE;
            }

            if high_contrast && own_layer != primary {
                return LOD_HIDE;
            }

            // SEG::ecoord nameSize = GetDisplayNetname().size() * GetWidth()
            // (GetDisplayNetname = the *unescaped* short netname,
            // netinfo.h:148).
            let netname_len = self
                .ctx
                .board
                .net_info
                .net_by_code(track.connected.net_code)
                .map(|n| {
                    kicad_pcb_plot::text_resolver::unescape_string(n.short_netname())
                        .chars()
                        .count() as i64
                })
                .unwrap_or(0);
            let name_size = netname_len * i64::from(track.width);
            let d = track.end - track.start;
            let len_sq = i64::from(d.x) * i64::from(d.x) + i64::from(d.y) * i64::from(d.y);

            if len_sq < name_size * name_size {
                return LOD_HIDE;
            }

            // BOX2I clipBox = BOX2ISafe( aView->GetViewport() );
            // ClipLine( &clipBox, ... ); hide when the visible part is empty.
            let clip_box = kicad_math::box2::box2i_safe(&view.get_viewport());
            let (mut x1, mut y1) = (track.start.x, track.start.y);
            let (mut x2, mut y2) = (track.end.x, track.end.y);
            kicad_math::geometry_utils::clip_line(&clip_box, &mut x1, &mut y1, &mut x2, &mut y2);

            let cd_x = i64::from(x2 - x1);
            let cd_y = i64::from(y2 - y1);
            if cd_x * cd_x + cd_y * cd_y == 0 {
                return LOD_HIDE;
            }

            return kicad_view::view_item::lod_scale_for_threshold(
                view,
                track.width,
                mm_to_iu(4.0),
            );
        }

        if layer == LAYER_LOCKED_ITEM_SHADOW {
            if !view.is_layer_visible(own_layer) {
                return LOD_HIDE;
            }
            if high_contrast && own_layer != primary {
                return LOD_HIDE;
            }
        }

        LOD_SHOW
    }

    fn via_lod(&self, track_idx: usize, via: &PcbVia, layer: i32, view: &View) -> f64 {
        // PCB_VIA::ViewGetLOD (9.0.2)
        let (high_contrast, primary) = self.render_settings_high_contrast(view);

        if !view.is_layer_visible(LAYER_VIAS) {
            return LOD_HIDE;
        }

        if high_contrast {
            let mut hc_layer = primary;
            if lset_test_i32(&Lset::front_tech_mask(), hc_layer) {
                hc_layer = F_CU;
            } else if lset_test_i32(&Lset::back_tech_mask(), hc_layer) {
                hc_layer = B_CU;
            }

            if is_copper_layer(hc_layer) && via.via_type != ViaType::Through {
                let span = via_layer_set(&self.ctx.board, via);
                if !lset_test_i32(&span, hc_layer) {
                    return LOD_HIDE;
                }
            }
        }

        if is_hole_layer(layer) {
            let mut visible = self.ctx.visible_layers & self.ctx.enabled_layers;

            if via.via_type == ViaType::Through {
                visible &= Lset::physical_layers_mask();
            } else {
                visible &= via_layer_set(&self.ctx.board, via);
            }

            if visible.is_empty() {
                return LOD_HIDE;
            }

            let drill = kicad_pcb_plot::item_helpers::via_drill_value(&self.ctx.board, via);
            return kicad_view::view_item::lod_scale_for_threshold(view, drill, mm_to_iu(0.25));
        } else if is_netname_layer(layer) {
            if high_contrast {
                if primary < 0
                    || !self.ctx.via_flash_layer(
                        track_idx,
                        via,
                        PcbLayerId::from_i32(primary).unwrap_or(PcbLayerId::UndefinedLayer),
                    )
                {
                    return LOD_HIDE;
                }
            } else {
                let visible = self.ctx.visible_layers & self.ctx.enabled_layers;
                if !self.ctx.via_flash_layer_set(track_idx, via, &visible) {
                    return LOD_HIDE;
                }
            }

            let width = via.width(PcbLayerId::FCu);
            return kicad_view::view_item::lod_scale_for_threshold(view, width, mm_to_iu(10.0));
        }

        if !is_copper_layer(layer) {
            // GetWidth( ToLAYER_ID( aLayer ) ) — non-board GAL layers use
            // the max/representative width; the padstack width accessor
            // handles the mapping for board layers.
            let width = via.width(PcbLayerId::from_i32(layer).unwrap_or(PcbLayerId::FCu));
            return kicad_view::view_item::lod_scale_for_threshold(view, width, mm_to_iu(0.6));
        }

        LOD_SHOW
    }

    fn pad_lod(&self, key: (usize, usize), pad: &Pad, layer: i32, view: &View) -> f64 {
        // PAD::ViewGetLOD (9.0.2)
        let (high_contrast, primary) = self.render_settings_high_contrast(view);

        if !view.is_layer_visible(LAYER_PADS) {
            return LOD_HIDE;
        }

        let flipped = pad.item.layer == PcbLayerId::BCu;

        if !flipped && !view.is_layer_visible(LAYER_FOOTPRINTS_FR) {
            return LOD_HIDE;
        }
        if flipped && !view.is_layer_visible(LAYER_FOOTPRINTS_BK) {
            return LOD_HIDE;
        }

        if is_hole_layer(layer) {
            let visible_physical =
                self.ctx.visible_layers & self.ctx.enabled_layers & Lset::physical_layers_mask();
            if visible_physical.is_empty() {
                return LOD_HIDE;
            }
        } else if is_netname_layer(layer) {
            if high_contrast {
                if primary < 0
                    || !self.ctx.pad_flash_layer(
                        key,
                        pad,
                        PcbLayerId::from_i32(primary).unwrap_or(PcbLayerId::UndefinedLayer),
                    )
                {
                    return LOD_HIDE;
                }
            } else {
                let visible = self.ctx.visible_layers & self.ctx.enabled_layers;
                if !self.ctx.pad_flash_layer_set(key, pad, &visible) {
                    return LOD_HIDE;
                }
            }

            let bb = bbox::pad_bounding_box(pad);
            let min_size = bb.get_width().min(bb.get_height()) as i32;
            return kicad_view::view_item::lod_scale_for_threshold(
                view,
                min_size,
                mm_to_iu(0.5),
            );
        }

        // (The 9.0.2 LAYER_PAD_HOLEWALLS zoom-level repaint side effect is
        // dropped: a headless render draws exactly one frame.)

        let pad_size = bbox::pad_bounding_box(pad).get_size();
        let min_side = pad_size.x.min(pad_size.y);

        if min_side > 0 {
            return f64::min(
                kicad_view::view_item::lod_scale_for_threshold(
                    view,
                    min_side as i32,
                    mm_to_iu(0.2),
                ),
                3.5,
            );
        }

        LOD_SHOW
    }

    fn footprint_lod(&self, fp: &Footprint, layer: i32, view: &View) -> f64 {
        // FOOTPRINT::ViewGetLOD (9.0.2)
        if layer == LAYER_LOCKED_ITEM_SHADOW {
            if fp.item.layer == PcbLayerId::FCu && view.is_layer_visible(LAYER_FOOTPRINTS_FR) {
                return LOD_SHOW;
            }
            if fp.item.layer == PcbLayerId::BCu && view.is_layer_visible(LAYER_FOOTPRINTS_BK) {
                return LOD_SHOW;
            }
            return LOD_HIDE;
        }

        if layer == LAYER_CONFLICTS_SHADOW {
            // IsConflicting() is always false headless.
            return LOD_HIDE;
        }

        let vis_layer = if fp.item.layer == PcbLayerId::FCu {
            LAYER_FOOTPRINTS_FR
        } else if fp.item.layer == PcbLayerId::BCu {
            LAYER_FOOTPRINTS_BK
        } else {
            LAYER_ANCHOR
        };

        const MINIMAL_ZOOM_LEVEL_FOR_VISIBILITY: f64 = 1.5;

        if view.is_layer_visible(vis_layer) {
            return MINIMAL_ZOOM_LEVEL_FOR_VISIBILITY;
        }

        LOD_HIDE
    }

    fn zone_lod(&self, view: &View) -> f64 {
        // ZONE::ViewGetLOD (9.0.2)
        if !view.is_layer_visible(LAYER_ZONES) {
            return LOD_HIDE;
        }

        if let Some(parent) = self.parent_footprint() {
            let flipped = parent.item.layer == PcbLayerId::BCu;
            if !flipped && !view.is_layer_visible(LAYER_FOOTPRINTS_FR) {
                return LOD_HIDE;
            }
            if flipped && !view.is_layer_visible(LAYER_FOOTPRINTS_BK) {
                return LOD_HIDE;
            }
        }

        LOD_SHOW
    }

    fn text_lod(&self, text: &PcbText, layer: i32, view: &View) -> f64 {
        // PCB_TEXT::ViewGetLOD (9.0.2)
        let (high_contrast, primary) = self.render_settings_high_contrast(view);
        let own_layer = text.item.layer.as_i32();

        if !view.is_layer_visible(own_layer) {
            return LOD_HIDE;
        }

        if layer == LAYER_LOCKED_ITEM_SHADOW && high_contrast && own_layer != primary {
            return LOD_HIDE;
        }

        if let Some(parent) = self.parent_footprint() {
            if text.text.text == "${VALUE}" && !view.is_layer_visible(LAYER_FP_VALUES) {
                return LOD_HIDE;
            }
            if text.text.text == "${REFERENCE}" && !view.is_layer_visible(LAYER_FP_REFERENCES) {
                return LOD_HIDE;
            }
            if parent.item.layer == PcbLayerId::FCu && !view.is_layer_visible(LAYER_FOOTPRINTS_FR)
            {
                return LOD_HIDE;
            }
            if parent.item.layer == PcbLayerId::BCu && !view.is_layer_visible(LAYER_FOOTPRINTS_BK)
            {
                return LOD_HIDE;
            }
            if !view.is_layer_visible(LAYER_FP_TEXT) {
                return LOD_HIDE;
            }
        }

        LOD_SHOW
    }

    fn field_lod(&self, field: &PcbField, layer: i32, view: &View) -> f64 {
        // PCB_FIELD::ViewGetLOD (9.0.2). The ForceShowFieldsWhenFPSelected
        // branch requires a selected parent footprint — never in a headless
        // render.
        if field.is_value() && !view.is_layer_visible(LAYER_FP_VALUES) {
            return LOD_HIDE;
        }
        if field.is_reference() && !view.is_layer_visible(LAYER_FP_REFERENCES) {
            return LOD_HIDE;
        }

        self.text_lod(&field.text, layer, view)
    }

    fn textbox_or_shape_lod(&self, own_layer: i32, layer: i32, view: &View) -> f64 {
        // PCB_TEXTBOX::ViewGetLOD / the shared part of PCB_SHAPE::ViewGetLOD
        let (high_contrast, primary) = self.render_settings_high_contrast(view);

        if layer == LAYER_LOCKED_ITEM_SHADOW {
            if !view.is_layer_visible(own_layer) {
                return LOD_HIDE;
            }
            if high_contrast && own_layer != primary {
                return LOD_HIDE;
            }
        }

        LOD_SHOW
    }

    fn shape_lod(&self, shape: &PcbShape, layer: i32, view: &View) -> f64 {
        // PCB_SHAPE::ViewGetLOD (9.0.2)
        let base = self.textbox_or_shape_lod(shape.item.layer.as_i32(), layer, view);
        if base == LOD_HIDE {
            return LOD_HIDE;
        }

        if let Some(parent) = self.parent_footprint() {
            if parent.item.layer == PcbLayerId::FCu && !view.is_layer_visible(LAYER_FOOTPRINTS_FR)
            {
                return LOD_HIDE;
            }
            if parent.item.layer == PcbLayerId::BCu && !view.is_layer_visible(LAYER_FOOTPRINTS_BK)
            {
                return LOD_HIDE;
            }
        }

        LOD_SHOW
    }
}

impl ViewItem for PcbItem {
    fn view_bbox(&self) -> Box2I {
        bbox::view_bbox(self)
    }

    fn view_get_layers(&self) -> Vec<i32> {
        match self.resolve() {
            ResolvedItem::Track(t) => self.track_layers(t),
            ResolvedItem::TrackArc(a) => self.track_layers(&a.track),
            ResolvedItem::Via(v) => self.via_layers(v),
            ResolvedItem::Pad(p) => self.pad_layers(p),
            ResolvedItem::Shape(s) => self.shape_layers(s),
            ResolvedItem::Footprint(f) => self.footprint_layers(f),
            ResolvedItem::Zone(z) => self.zone_layers(z),
            ResolvedItem::Group(_) => vec![LAYER_ANCHOR],
            ResolvedItem::Unsupported => vec![],
            // PCB_TEXT / PCB_FIELD / PCB_TEXTBOX / PCB_TABLE /
            // PCB_DIMENSION_* / PCB_TARGET all use the BOARD_ITEM default.
            _ => self.default_layers(),
        }
    }

    fn view_get_lod(&self, layer: i32, view: &View) -> f64 {
        match self.resolve() {
            ResolvedItem::Track(t) => self.track_lod(t, layer, view),
            ResolvedItem::TrackArc(a) => self.track_lod(&a.track, layer, view),
            ResolvedItem::Via(v) => {
                let ItemRef::BoardTrack(idx) = self.item_ref else {
                    return LOD_SHOW;
                };
                self.via_lod(idx, v, layer, view)
            }
            ResolvedItem::Pad(p) => {
                let ItemRef::FpPad(f, i) = self.item_ref else {
                    return LOD_SHOW;
                };
                self.pad_lod((f, i), p, layer, view)
            }
            ResolvedItem::Footprint(f) => self.footprint_lod(f, layer, view),
            ResolvedItem::Zone(_) => self.zone_lod(view),
            ResolvedItem::Field(f) => self.field_lod(f, layer, view),
            ResolvedItem::Text(t) => self.text_lod(t, layer, view),
            ResolvedItem::Textbox(tb) => {
                self.textbox_or_shape_lod(tb.shape.item.layer.as_i32(), layer, view)
            }
            ResolvedItem::Shape(s) => self.shape_lod(s, layer, view),
            ResolvedItem::Group(_) => {
                // PCB_GROUP::ViewGetLOD (9.0.2)
                if view.is_layer_visible(LAYER_ANCHOR) {
                    LOD_SHOW
                } else {
                    LOD_HIDE
                }
            }
            // Dimensions inherit PCB_TEXT::ViewGetLOD.
            ResolvedItem::DimAligned(d) => self.text_lod(&d.dim.text, layer, view),
            ResolvedItem::DimOrthogonal(d) => self.text_lod(&d.aligned.dim.text, layer, view),
            ResolvedItem::DimRadial(d) => self.text_lod(&d.dim.text, layer, view),
            ResolvedItem::DimLeader(d) => self.text_lod(&d.dim.text, layer, view),
            ResolvedItem::DimCenter(d) => self.text_lod(&d.dim.text, layer, view),
            _ => LOD_SHOW,
        }
    }

    fn is_board_item(&self) -> bool {
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
