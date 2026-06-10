//! The save-order comparators used by the writer:
//!
//! - `BOARD_ITEM::ptr_cmp` (`pcbnew/board_item.cpp:351`)
//! - `BOARD::cmp_drawings` (`pcbnew/board.cpp:3685`)
//! - `PCB_TRACK::cmp_tracks` (`pcbnew/pcb_track.cpp:2729`)
//! - `PCB_POINT::cmp_points` (`pcbnew/pcb_point.cpp:62`)
//! - `FOOTPRINT::cmp_drawings` / `cmp_pads` / `cmp_zones`
//!   (`pcbnew/footprint.cpp:4398/4534/4635`)
//! - the `EDA_SHAPE::Compare` / `PCB_TABLE::Compare` / `PCB_BARCODE::Compare`
//!   functions they delegate to
//! - `ValueStringCompare` (`common/string_utils.cpp:1158`, net-chain order)
//!
//! C++ uses `std::set`s: ties broken by pointer identity keep insertion
//! order in practice (sequential allocation); the Rust port uses stable
//! sorts, which preserve insertion order for ties exactly. The one
//! comparator *without* a pointer tie-break (`BOARD::cmp_drawings`) makes
//! `std::set` drop later duplicates — mirrored by an explicit dedup.

use std::cmp::Ordering;
use std::collections::HashMap;

use kicad_core::kiid::Kiid;
use kicad_core::string_utils::str_num_cmp;
use kicad_math::vector2d::Vector2I;

use crate::board::{Board, BoardDrawingItem, TrackItem};
use crate::footprint::{Footprint, FootprintGraphicItem};
use crate::layer_ids::PcbLayerId;
use crate::lset::Lset;
use crate::pad::Pad;
use crate::padstack::PadstackMode;
use crate::pcb_group::PcbGroup;
use crate::pcb_point::PcbPoint;
use crate::pcb_shape::PcbShape;
use crate::pcb_table::PcbTable;
use crate::pcb_track::{PcbTrack, PcbVia};
use crate::zone::Zone;

// Relative `KICAD_T` ordinals (`include/core/typeinfo.h:83-110`); only the
// ordering matters for the comparators. The full table is kept (even
// entries no comparator currently reaches, e.g. MARKER/PAD) so the gaps
// between ordinals match the C++ enum exactly.
#[allow(dead_code)]
pub(crate) mod kicad_t {
    pub const FOOTPRINT: i32 = 83;
    pub const PAD: i32 = 84;
    pub const SHAPE: i32 = 85;
    pub const REFERENCE_IMAGE: i32 = 86;
    pub const FIELD: i32 = 87;
    pub const GENERATOR: i32 = 88;
    pub const TEXT: i32 = 89;
    pub const TEXTBOX: i32 = 90;
    pub const TABLE: i32 = 91;
    pub const TABLECELL: i32 = 92;
    pub const TRACE: i32 = 93;
    pub const VIA: i32 = 94;
    pub const ARC: i32 = 95;
    pub const MARKER: i32 = 96;
    pub const DIMENSION: i32 = 97;
    pub const BARCODE: i32 = 98;
    pub const DIM_ALIGNED: i32 = 99;
    pub const DIM_LEADER: i32 = 100;
    pub const DIM_CENTER: i32 = 101;
    pub const DIM_RADIAL: i32 = 102;
    pub const DIM_ORTHOGONAL: i32 = 103;
    pub const TARGET: i32 = 104;
    pub const ZONE: i32 = 105;
    pub const GROUP: i32 = 108;
    pub const POINT: i32 = 110;
}

fn drawing_type(item: &BoardDrawingItem) -> i32 {
    match item {
        BoardDrawingItem::Shape(_) => kicad_t::SHAPE,
        BoardDrawingItem::Text(_) => kicad_t::TEXT,
        BoardDrawingItem::Textbox(_) => kicad_t::TEXTBOX,
        BoardDrawingItem::Table(_) => kicad_t::TABLE,
        BoardDrawingItem::DimAligned(_) => kicad_t::DIM_ALIGNED,
        BoardDrawingItem::DimOrthogonal(_) => kicad_t::DIM_ORTHOGONAL,
        BoardDrawingItem::DimRadial(_) => kicad_t::DIM_RADIAL,
        BoardDrawingItem::DimLeader(_) => kicad_t::DIM_LEADER,
        BoardDrawingItem::DimCenter(_) => kicad_t::DIM_CENTER,
        BoardDrawingItem::Target(_) => kicad_t::TARGET,
        BoardDrawingItem::ReferenceImage(_) => kicad_t::REFERENCE_IMAGE,
        BoardDrawingItem::Barcode(_) => kicad_t::BARCODE,
        BoardDrawingItem::Point(_) => kicad_t::POINT,
    }
}

fn fp_drawing_type(item: &FootprintGraphicItem) -> i32 {
    match item {
        FootprintGraphicItem::Shape(_) => kicad_t::SHAPE,
        FootprintGraphicItem::Text(_) => kicad_t::TEXT,
        FootprintGraphicItem::Textbox(_) => kicad_t::TEXTBOX,
        FootprintGraphicItem::Table(_) => kicad_t::TABLE,
        FootprintGraphicItem::DimAligned(_) => kicad_t::DIM_ALIGNED,
        FootprintGraphicItem::DimOrthogonal(_) => kicad_t::DIM_ORTHOGONAL,
        FootprintGraphicItem::DimRadial(_) => kicad_t::DIM_RADIAL,
        FootprintGraphicItem::DimLeader(_) => kicad_t::DIM_LEADER,
        FootprintGraphicItem::DimCenter(_) => kicad_t::DIM_CENTER,
        FootprintGraphicItem::ReferenceImage(_) => kicad_t::REFERENCE_IMAGE,
        FootprintGraphicItem::Barcode(_) => kicad_t::BARCODE,
        FootprintGraphicItem::Point(_) => kicad_t::POINT,
    }
}

fn drawing_layer(item: &BoardDrawingItem) -> PcbLayerId {
    match item {
        BoardDrawingItem::Shape(s) => s.item.layer,
        BoardDrawingItem::Text(t) => t.item.layer,
        BoardDrawingItem::Textbox(t) => t.shape.item.layer,
        BoardDrawingItem::Table(t) => t.item.layer,
        BoardDrawingItem::DimAligned(d) => d.dim.text.item.layer,
        BoardDrawingItem::DimOrthogonal(d) => d.aligned.dim.text.item.layer,
        BoardDrawingItem::DimRadial(d) => d.dim.text.item.layer,
        BoardDrawingItem::DimLeader(d) => d.dim.text.item.layer,
        BoardDrawingItem::DimCenter(d) => d.dim.text.item.layer,
        BoardDrawingItem::Target(t) => t.item.layer,
        BoardDrawingItem::ReferenceImage(i) => i.item.layer,
        BoardDrawingItem::Barcode(b) => b.item.layer,
        BoardDrawingItem::Point(p) => p.item.layer,
    }
}

fn fp_drawing_layer(item: &FootprintGraphicItem) -> PcbLayerId {
    match item {
        FootprintGraphicItem::Shape(s) => s.item.layer,
        FootprintGraphicItem::Text(t) => t.item.layer,
        FootprintGraphicItem::Textbox(t) => t.shape.item.layer,
        FootprintGraphicItem::Table(t) => t.item.layer,
        FootprintGraphicItem::DimAligned(d) => d.dim.text.item.layer,
        FootprintGraphicItem::DimOrthogonal(d) => d.aligned.dim.text.item.layer,
        FootprintGraphicItem::DimRadial(d) => d.dim.text.item.layer,
        FootprintGraphicItem::DimLeader(d) => d.dim.text.item.layer,
        FootprintGraphicItem::DimCenter(d) => d.dim.text.item.layer,
        FootprintGraphicItem::ReferenceImage(i) => i.item.layer,
        FootprintGraphicItem::Barcode(b) => b.item.layer,
        FootprintGraphicItem::Point(p) => p.item.layer,
    }
}

fn drawing_uuid(item: &BoardDrawingItem) -> &Kiid {
    match item {
        BoardDrawingItem::Shape(s) => &s.item.uuid,
        BoardDrawingItem::Text(t) => &t.item.uuid,
        BoardDrawingItem::Textbox(t) => &t.shape.item.uuid,
        BoardDrawingItem::Table(t) => &t.item.uuid,
        BoardDrawingItem::DimAligned(d) => &d.dim.text.item.uuid,
        BoardDrawingItem::DimOrthogonal(d) => &d.aligned.dim.text.item.uuid,
        BoardDrawingItem::DimRadial(d) => &d.dim.text.item.uuid,
        BoardDrawingItem::DimLeader(d) => &d.dim.text.item.uuid,
        BoardDrawingItem::DimCenter(d) => &d.dim.text.item.uuid,
        BoardDrawingItem::Target(t) => &t.item.uuid,
        BoardDrawingItem::ReferenceImage(i) => &i.item.uuid,
        BoardDrawingItem::Barcode(b) => &b.item.uuid,
        BoardDrawingItem::Point(p) => &p.item.uuid,
    }
}

fn fp_drawing_uuid(item: &FootprintGraphicItem) -> &Kiid {
    match item {
        FootprintGraphicItem::Shape(s) => &s.item.uuid,
        FootprintGraphicItem::Text(t) => &t.item.uuid,
        FootprintGraphicItem::Textbox(t) => &t.shape.item.uuid,
        FootprintGraphicItem::Table(t) => &t.item.uuid,
        FootprintGraphicItem::DimAligned(d) => &d.dim.text.item.uuid,
        FootprintGraphicItem::DimOrthogonal(d) => &d.aligned.dim.text.item.uuid,
        FootprintGraphicItem::DimRadial(d) => &d.dim.text.item.uuid,
        FootprintGraphicItem::DimLeader(d) => &d.dim.text.item.uuid,
        FootprintGraphicItem::DimCenter(d) => &d.dim.text.item.uuid,
        FootprintGraphicItem::ReferenceImage(i) => &i.item.uuid,
        FootprintGraphicItem::Barcode(b) => &b.item.uuid,
        FootprintGraphicItem::Point(p) => &p.item.uuid,
    }
}

// -------------------------------------------------------------------------
// Per-item layer sets (the virtual `GetLayerSet()` overrides)
// -------------------------------------------------------------------------

/// `PCB_SHAPE::GetLayerSet()` (`pcb_shape.cpp:243`).
pub fn shape_layer_set(shape: &PcbShape) -> Lset {
    let mut mask = Lset::from_layers(&[shape.item.layer]);

    if shape.has_solder_mask {
        if mask.test(PcbLayerId::FCu) {
            mask.set(PcbLayerId::FMask);
        }

        if mask.test(PcbLayerId::BCu) {
            mask.set(PcbLayerId::BMask);
        }
    }

    mask
}

/// `PCB_TRACK::GetLayerSet()` (`pcb_track.cpp:1552`).
pub fn track_layer_set(track: &PcbTrack) -> Lset {
    let mut mask = Lset::from_layers(&[track.item.layer]);

    if track.has_solder_mask {
        if mask.test(PcbLayerId::FCu) {
            mask.set(PcbLayerId::FMask);
        } else if mask.test(PcbLayerId::BCu) {
            mask.set(PcbLayerId::BMask);
        }
    }

    mask
}

/// `PCB_VIA::GetLayerSet()` (`pcb_track.cpp:1568`): copper span plus the
/// mask layers for untented ends. Tenting falls back to the board defaults.
pub fn via_layer_set(via: &PcbVia, board: Option<&Board>) -> Lset {
    let copper_count = board
        .map(|b| b.copper_layer_count())
        .unwrap_or(crate::layer_ids::MAX_CU_LAYERS as i32);

    let mut mask =
        crate::pcb_io_kicad_sexpr_parser::tracks::via_copper_layer_set(via, copper_count);

    // PCB_VIA::IsTented( side ): padstack override or board default.
    let tented_front = via.padstack.front_mask_props.has_solder_mask.unwrap_or_else(|| {
        board.map(|b| b.design_settings.tent_vias_front).unwrap_or(true)
    });
    let tented_back = via.padstack.back_mask_props.has_solder_mask.unwrap_or_else(|| {
        board.map(|b| b.design_settings.tent_vias_back).unwrap_or(true)
    });

    if !tented_front && mask.test(PcbLayerId::FCu) {
        mask.set(PcbLayerId::FMask);
    }

    if !tented_back && mask.test(PcbLayerId::BCu) {
        mask.set(PcbLayerId::BMask);
    }

    mask
}

fn drawing_layer_set(item: &BoardDrawingItem) -> Lset {
    match item {
        BoardDrawingItem::Shape(s) => shape_layer_set(s),
        other => Lset::from_layers(&[drawing_layer(other)]),
    }
}

// -------------------------------------------------------------------------
// `EDA_SHAPE::Compare` (`common/eda_shape.cpp:2878`)
// -------------------------------------------------------------------------

/// `EDA_SHAPE::Compare`'s EPSILON: "should be enough for rounding errors on
/// calculated items".
const EPSILON: i32 = 2;

fn test(a: i32, b: i32) -> Option<Ordering> {
    if a != b {
        Some(a.cmp(&b))
    } else {
        None
    }
}

fn test_e(a: i32, b: i32) -> Option<Ordering> {
    if (a as i64 - b as i64).abs() > EPSILON as i64 {
        Some(a.cmp(&b))
    } else {
        None
    }
}

fn test_pt(a: Vector2I, b: Vector2I) -> Option<Ordering> {
    test_e(a.x, b.x).or_else(|| test_e(a.y, b.y))
}

/// `EDA_SHAPE::Compare( const EDA_SHAPE* )`.
pub fn eda_shape_compare(a: &kicad_eda::eda_shape::EdaShape, b: &kicad_eda::eda_shape::EdaShape) -> Ordering {
    use kicad_eda::eda_shape::ShapeT;

    if let Some(ord) = test_pt(a.start, b.start) {
        return ord;
    }

    if let Some(ord) = test_pt(a.end, b.end) {
        return ord;
    }

    if let Some(ord) = test(a.shape as i32, b.shape as i32) {
        return ord;
    }

    if a.shape == ShapeT::Rectangle {
        if let Some(ord) = test(a.corner_radius, b.corner_radius) {
            return ord;
        }
    } else if a.shape == ShapeT::Arc {
        if let Some(ord) = test_pt(a.get_arc_mid(), b.get_arc_mid()) {
            return ord;
        }
    } else if a.shape == ShapeT::Bezier {
        if let Some(ord) = test_pt(a.bezier_c1, b.bezier_c1) {
            return ord;
        }

        if let Some(ord) = test_pt(a.bezier_c2, b.bezier_c2) {
            return ord;
        }
    } else if a.shape == ShapeT::Poly {
        if let Some(ord) = test(a.poly.total_vertices(), b.poly.total_vertices()) {
            return ord;
        }
    }

    // (ELLIPSE comparisons skipped: ellipse parameters have no model
    // storage; such shapes never reach the writer.)

    for (pa, pb) in a.bezier_points.iter().zip(b.bezier_points.iter()) {
        if let Some(ord) = test_pt(*pa, *pb) {
            return ord;
        }
    }

    for ii in 0..a.poly.total_vertices() {
        if let Some(ord) = test_pt(a.poly.vertex_global(ii), b.poly.vertex_global(ii)) {
            return ord;
        }
    }

    if let Some(ord) = test_e(a.stroke.width, b.stroke.width) {
        return ord;
    }

    if let Some(ord) = test(a.stroke.line_style as i32, b.stroke.line_style as i32) {
        return ord;
    }

    if let Some(ord) = test(a.fill as i32, b.fill as i32) {
        return ord;
    }

    Ordering::Equal
}

/// `PCB_TABLE::Compare` (`pcb_table.cpp:719`).
fn table_compare(a: &PcbTable, b: &PcbTable) -> Ordering {
    if let Some(ord) = test(a.cells.len() as i32, b.cells.len() as i32) {
        return ord;
    }

    if let Some(ord) = test(a.col_count, b.col_count) {
        return ord;
    }

    for col in 0..a.col_count {
        let wa = a.col_widths.get(&col).copied().unwrap_or(0);
        let wb = b.col_widths.get(&col).copied().unwrap_or(0);

        if let Some(ord) = test(wa, wb) {
            return ord;
        }
    }

    for row in 0..a.row_count() {
        let ha = a.row_heights.get(&row).copied().unwrap_or(0);
        let hb = b.row_heights.get(&row).copied().unwrap_or(0);

        if let Some(ord) = test(ha, hb) {
            return ord;
        }
    }

    for (ca, cb) in a.cells.iter().zip(b.cells.iter()) {
        let ord = eda_shape_compare(&ca.textbox.shape.shape, &cb.textbox.shape.shape);

        if ord != Ordering::Equal {
            return ord;
        }

        let ord = ca.textbox.text.compare(&cb.textbox.text).cmp(&0);

        if ord != Ordering::Equal {
            return ord;
        }
    }

    Ordering::Equal
}

/// `PCB_BARCODE::Compare` (`pcb_barcode.cpp:848`).
fn barcode_compare(a: &crate::pcb_barcode::PcbBarcode, b: &crate::pcb_barcode::PcbBarcode) -> Ordering {
    if let Some(ord) = test(a.pos.x, b.pos.x) {
        return ord;
    }

    if let Some(ord) = test(a.pos.y, b.pos.y) {
        return ord;
    }

    let ord = a.text.text.text.cmp(&b.text.text.text);

    if ord != Ordering::Equal {
        return ord;
    }

    if let Some(ord) = test(a.width, b.width) {
        return ord;
    }

    if let Some(ord) = test(a.height, b.height) {
        return ord;
    }

    if let Some(ord) = test(a.text.text.attrs.size.y, b.text.text.attrs.size.y) {
        return ord;
    }

    if let Some(ord) = test(a.kind as i32, b.kind as i32) {
        return ord;
    }

    if let Some(ord) = test(
        a.angle.as_tenths_of_a_degree(),
        b.angle.as_tenths_of_a_degree(),
    ) {
        return ord;
    }

    if let Some(ord) = test(a.error_correction as i32, b.error_correction as i32) {
        return ord;
    }

    Ordering::Equal
}

// -------------------------------------------------------------------------
// `BOARD::cmp_drawings` (`board.cpp:3685`)
// -------------------------------------------------------------------------

fn board_cmp_drawings(a: &BoardDrawingItem, b: &BoardDrawingItem) -> Ordering {
    let ord = drawing_type(a).cmp(&drawing_type(b));

    if ord != Ordering::Equal {
        return ord;
    }

    let ord = (drawing_layer(a) as i32).cmp(&(drawing_layer(b) as i32));

    if ord != Ordering::Equal {
        return ord;
    }

    match (a, b) {
        (BoardDrawingItem::Shape(sa), BoardDrawingItem::Shape(sb)) => {
            let ord = eda_shape_compare(&sa.shape, &sb.shape);

            if ord != Ordering::Equal {
                return ord;
            }
        }
        (BoardDrawingItem::Text(ta), BoardDrawingItem::Text(tb)) => {
            let ord = ta.text.compare(&tb.text).cmp(&0);

            if ord != Ordering::Equal {
                return ord;
            }
        }
        (BoardDrawingItem::Textbox(ta), BoardDrawingItem::Textbox(tb)) => {
            let ord = eda_shape_compare(&ta.shape.shape, &tb.shape.shape);

            if ord != Ordering::Equal {
                return ord;
            }

            let ord = ta.text.compare(&tb.text).cmp(&0);

            if ord != Ordering::Equal {
                return ord;
            }
        }
        (BoardDrawingItem::Table(ta), BoardDrawingItem::Table(tb)) => {
            let ord = table_compare(ta, tb);

            if ord != Ordering::Equal {
                return ord;
            }
        }
        (BoardDrawingItem::Barcode(ba), BoardDrawingItem::Barcode(bb)) => {
            let ord = barcode_compare(ba, bb);

            if ord != Ordering::Equal {
                return ord;
            }
        }
        _ => {}
    }

    drawing_uuid(a).cmp(drawing_uuid(b))
}

/// The board drawings split into general drawings and `PCB_POINT`s (the
/// board model keeps points among the drawings; the C++ has a separate
/// container written after the drawings).
pub struct SplitDrawings<'a> {
    pub drawings: Vec<&'a BoardDrawingItem>,
    pub points: Vec<&'a PcbPoint>,
}

pub fn sorted_board_drawings(board: &Board) -> SplitDrawings<'_> {
    let mut drawings: Vec<&BoardDrawingItem> = Vec::new();
    let mut points: Vec<&PcbPoint> = Vec::new();

    for item in &board.drawings {
        match item {
            BoardDrawingItem::Point(p) => points.push(p),
            other => drawings.push(other),
        }
    }

    drawings.sort_by(|a, b| board_cmp_drawings(a, b));

    // std::set semantics: BOARD::cmp_drawings has no pointer tie-break, so
    // a later-inserted duplicate is silently dropped.
    drawings.dedup_by(|a, b| board_cmp_drawings(a, b) == Ordering::Equal);

    points.sort_by(|a, b| cmp_points(a, b));

    SplitDrawings { drawings, points }
}

/// `PCB_POINT::cmp_points` (`pcb_point.cpp:62`).
fn cmp_points(a: &PcbPoint, b: &PcbPoint) -> Ordering {
    (a.item.layer as i32)
        .cmp(&(b.item.layer as i32))
        .then_with(|| a.pos.x.cmp(&b.pos.x))
        .then_with(|| a.pos.y.cmp(&b.pos.y))
        .then_with(|| a.size.cmp(&b.size))
        .then_with(|| a.item.uuid.cmp(&b.item.uuid))
}

// -------------------------------------------------------------------------
// `BOARD_ITEM::ptr_cmp` users (`board_item.cpp:351`)
// -------------------------------------------------------------------------

/// `BOARD_ITEM::ptr_cmp` for footprints: same type; layer set is
/// `{ m_layer }` (no FOOTPRINT override); then UUID.
pub fn sorted_footprints(board: &Board) -> Vec<&Footprint> {
    let mut v: Vec<&Footprint> = board.footprints.iter().collect();

    v.sort_by(|a, b| {
        (a.item.layer as i32)
            .cmp(&(b.item.layer as i32))
            .then_with(|| a.item.uuid.cmp(&b.item.uuid))
    });

    v
}

fn lseq_cmp(a: &[PcbLayerId], b: &[PcbLayerId]) -> Ordering {
    let ka: Vec<i32> = a.iter().map(|l| *l as i32).collect();
    let kb: Vec<i32> = b.iter().map(|l| *l as i32).collect();
    ka.cmp(&kb)
}

/// `BOARD_ITEM::ptr_cmp` for board zones: layer-set sequence, then UUID.
pub fn sorted_board_zones(zones: &[Zone]) -> Vec<&Zone> {
    let mut v: Vec<&Zone> = zones.iter().collect();

    v.sort_by(|a, b| {
        lseq_cmp(&a.layer_set.iter().collect::<Vec<_>>(), &b.layer_set.iter().collect::<Vec<_>>())
            .then_with(|| a.item.uuid.cmp(&b.item.uuid))
    });

    v
}

/// `FOOTPRINT::cmp_zones` (`footprint.cpp:4635`).
pub fn sorted_fp_zones(zones: &[Zone]) -> Vec<&Zone> {
    let mut v: Vec<&Zone> = zones.iter().collect();

    v.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| {
                lseq_cmp(
                    &a.layer_set.iter().collect::<Vec<_>>(),
                    &b.layer_set.iter().collect::<Vec<_>>(),
                )
            })
            .then_with(|| a.poly.total_vertices().cmp(&b.poly.total_vertices()))
            .then_with(|| {
                for ii in 0..a.poly.total_vertices() {
                    let pa = a.poly.vertex_global(ii);
                    let pb = b.poly.vertex_global(ii);

                    if let Some(ord) = cmp_points_opt(pa, pb) {
                        return ord;
                    }
                }

                Ordering::Equal
            })
            .then_with(|| a.item.uuid.cmp(&b.item.uuid))
    });

    v
}

/// `cmp_points_opt` (`footprint.cpp:4388`): x then y, `None` when equal.
fn cmp_points_opt(a: Vector2I, b: Vector2I) -> Option<Ordering> {
    if a.x != b.x {
        return Some(a.x.cmp(&b.x));
    }

    if a.y != b.y {
        return Some(a.y.cmp(&b.y));
    }

    None
}

/// `BOARD_ITEM::ptr_cmp` for groups: layer set is the union of the member
/// layer sets (`PCB_GROUP::GetLayerSet`, `pcb_group.cpp:329`), resolved
/// through a UUID → layer-set index over the whole board.
pub fn sorted_groups_with_index<'a>(
    groups: &'a [PcbGroup],
    index: &HashMap<Kiid, Lset>,
) -> Vec<&'a PcbGroup> {
    let mut v: Vec<&PcbGroup> = groups.iter().collect();

    v.sort_by(|a, b| {
        let sa = group_layer_set(a, index);
        let sb = group_layer_set(b, index);

        lseq_cmp(&sa.iter().collect::<Vec<_>>(), &sb.iter().collect::<Vec<_>>())
            .then_with(|| a.item.uuid.cmp(&b.item.uuid))
    });

    v
}

pub fn group_layer_set(group: &PcbGroup, index: &HashMap<Kiid, Lset>) -> Lset {
    let mut set = Lset::new();

    for member in &group.members {
        if let Some(s) = index.get(member) {
            set |= *s;
        }
    }

    set
}

/// Build the UUID → `GetLayerSet()` index over the board items (for group
/// ordering). Nested groups are resolved iteratively.
pub fn board_layer_set_index(board: &Board) -> HashMap<Kiid, Lset> {
    let mut index: HashMap<Kiid, Lset> = HashMap::new();

    for fp in &board.footprints {
        index.insert(fp.item.uuid, Lset::from_layers(&[fp.item.layer]));

        for pad in &fp.pads {
            index.insert(pad.item.uuid, pad.padstack.layer_set);
        }

        for zone in &fp.zones {
            index.insert(zone.item.uuid, zone.layer_set);
        }

        for item in &fp.drawings {
            let set = match item {
                FootprintGraphicItem::Shape(s) => shape_layer_set(s),
                other => Lset::from_layers(&[fp_drawing_layer(other)]),
            };
            index.insert(*fp_drawing_uuid(item), set);
        }

        for field in &fp.fields {
            index.insert(field.text.item.uuid, Lset::from_layers(&[field.text.item.layer]));
        }
    }

    for item in &board.drawings {
        index.insert(*drawing_uuid(item), drawing_layer_set(item));
    }

    for track in &board.tracks {
        match track {
            TrackItem::Track(t) | TrackItem::Arc(crate::pcb_track::PcbArc { track: t, .. }) => {
                index.insert(t.item.uuid, track_layer_set(t));
            }
            TrackItem::Via(v) => {
                index.insert(v.track.item.uuid, via_layer_set(v, Some(board)));
            }
        }
    }

    for zone in &board.zones {
        index.insert(zone.item.uuid, zone.layer_set);
    }

    // Nested groups: iterate to a fixpoint (bounded by group count).
    let all_groups: Vec<&PcbGroup> = board
        .groups
        .iter()
        .chain(board.generators.iter().map(|g| &g.group))
        .chain(board.footprints.iter().flat_map(|fp| fp.groups.iter()))
        .collect();

    for _ in 0..=all_groups.len() {
        let mut changed = false;

        for group in &all_groups {
            let set = group_layer_set(group, &index);

            if index.get(&group.item.uuid) != Some(&set) {
                index.insert(group.item.uuid, set);
                changed = true;
            }
        }

        if !changed {
            break;
        }
    }

    index
}

/// UUID → `GetLayerSet()` index over a single footprint's children (group
/// ordering during library saves).
pub fn footprint_layer_set_index(fp: &Footprint) -> HashMap<Kiid, Lset> {
    let mut index: HashMap<Kiid, Lset> = HashMap::new();

    for pad in &fp.pads {
        index.insert(pad.item.uuid, pad.padstack.layer_set);
    }

    for zone in &fp.zones {
        index.insert(zone.item.uuid, zone.layer_set);
    }

    for item in &fp.drawings {
        let set = match item {
            FootprintGraphicItem::Shape(s) => shape_layer_set(s),
            other => Lset::from_layers(&[fp_drawing_layer(other)]),
        };
        index.insert(*fp_drawing_uuid(item), set);
    }

    for field in &fp.fields {
        index.insert(field.text.item.uuid, Lset::from_layers(&[field.text.item.layer]));
    }

    for _ in 0..=fp.groups.len() {
        let mut changed = false;

        for group in &fp.groups {
            let set = group_layer_set(group, &index);

            if index.get(&group.item.uuid) != Some(&set) {
                index.insert(group.item.uuid, set);
                changed = true;
            }
        }

        if !changed {
            break;
        }
    }

    index
}

// -------------------------------------------------------------------------
// `PCB_TRACK::cmp_tracks` (`pcb_track.cpp:2729`)
// -------------------------------------------------------------------------

fn track_net_code(item: &TrackItem) -> i32 {
    match item {
        TrackItem::Track(t) => t.connected.net_code,
        TrackItem::Arc(a) => a.track.connected.net_code,
        TrackItem::Via(v) => v.track.connected.net_code,
    }
}

fn track_layer(item: &TrackItem) -> i32 {
    match item {
        TrackItem::Track(t) => t.item.layer as i32,
        TrackItem::Arc(a) => a.track.item.layer as i32,
        // PCB_VIA::GetLayer() returns Padstack().Drill().start.
        TrackItem::Via(v) => v.padstack.drill.start.unwrap_or(PcbLayerId::FCu) as i32,
    }
}

fn track_type(item: &TrackItem) -> i32 {
    match item {
        TrackItem::Track(_) => kicad_t::TRACE,
        TrackItem::Via(_) => kicad_t::VIA,
        TrackItem::Arc(_) => kicad_t::ARC,
    }
}

fn track_uuid(item: &TrackItem) -> &Kiid {
    match item {
        TrackItem::Track(t) => &t.item.uuid,
        TrackItem::Arc(a) => &a.track.item.uuid,
        TrackItem::Via(v) => &v.track.item.uuid,
    }
}

pub fn sorted_tracks(board: &Board) -> Vec<&TrackItem> {
    let mut v: Vec<&TrackItem> = board.tracks.iter().collect();

    v.sort_by(|a, b| {
        track_net_code(a)
            .cmp(&track_net_code(b))
            .then_with(|| track_layer(a).cmp(&track_layer(b)))
            .then_with(|| track_type(a).cmp(&track_type(b)))
            .then_with(|| track_uuid(a).cmp(track_uuid(b)))
    });

    v
}

// -------------------------------------------------------------------------
// `FOOTPRINT::cmp_drawings` (`footprint.cpp:4398`)
// -------------------------------------------------------------------------

fn fp_cmp_drawings(a: &FootprintGraphicItem, b: &FootprintGraphicItem) -> Ordering {
    use kicad_eda::eda_shape::ShapeT;

    let ord = fp_drawing_type(a).cmp(&fp_drawing_type(b));

    if ord != Ordering::Equal {
        return ord;
    }

    let ord = fp_drawing_layer(a).cmp(&fp_drawing_layer(b));

    if ord != Ordering::Equal {
        return ord;
    }

    match (a, b) {
        (FootprintGraphicItem::Shape(sa), FootprintGraphicItem::Shape(sb)) => {
            let dwg_a = &sa.shape;
            let dwg_b = &sb.shape;

            if dwg_a.shape != dwg_b.shape {
                return (dwg_a.shape as i32).cmp(&(dwg_b.shape as i32));
            }

            // GetStart()/GetEnd() have no meaning for polygons.
            if dwg_a.shape != ShapeT::Poly {
                if let Some(ord) = cmp_points_opt(dwg_a.start, dwg_b.start) {
                    return ord;
                }

                if let Some(ord) = cmp_points_opt(dwg_a.end, dwg_b.end) {
                    return ord;
                }
            }

            if dwg_a.shape == ShapeT::Arc {
                if let Some(ord) = cmp_points_opt(dwg_a.get_center(), dwg_b.get_center()) {
                    return ord;
                }
            } else if dwg_a.shape == ShapeT::Bezier {
                if let Some(ord) = cmp_points_opt(dwg_a.bezier_c1, dwg_b.bezier_c1) {
                    return ord;
                }

                if let Some(ord) = cmp_points_opt(dwg_a.bezier_c2, dwg_b.bezier_c2) {
                    return ord;
                }
            } else if dwg_a.shape == ShapeT::Poly {
                if dwg_a.poly.total_vertices() != dwg_b.poly.total_vertices() {
                    return dwg_a.poly.total_vertices().cmp(&dwg_b.poly.total_vertices());
                }

                for ii in 0..dwg_a.poly.total_vertices() {
                    if let Some(ord) =
                        cmp_points_opt(dwg_a.poly.vertex_global(ii), dwg_b.poly.vertex_global(ii))
                    {
                        return ord;
                    }
                }
            }

            if dwg_a.stroke.width != dwg_b.stroke.width {
                return dwg_a.stroke.width.cmp(&dwg_b.stroke.width);
            }
        }
        (FootprintGraphicItem::Text(ta), FootprintGraphicItem::Text(tb)) => {
            let text_a = &ta.text;
            let text_b = &tb.text;

            if let Some(ord) = cmp_points_opt(text_a.pos, text_b.pos) {
                return ord;
            }

            if text_a.attrs.angle != text_b.attrs.angle {
                return text_a
                    .attrs
                    .angle
                    .as_degrees()
                    .partial_cmp(&text_b.attrs.angle.as_degrees())
                    .unwrap_or(Ordering::Equal);
            }

            if let Some(ord) = cmp_points_opt(text_a.attrs.size, text_b.attrs.size) {
                return ord;
            }

            if text_a.attrs.stroke_width != text_b.attrs.stroke_width {
                return text_a.attrs.stroke_width.cmp(&text_b.attrs.stroke_width);
            }

            if text_a.attrs.bold != text_b.attrs.bold {
                return text_a.attrs.bold.cmp(&text_b.attrs.bold);
            }

            if text_a.attrs.italic != text_b.attrs.italic {
                return text_a.attrs.italic.cmp(&text_b.attrs.italic);
            }

            if text_a.attrs.mirrored != text_b.attrs.mirrored {
                return text_a.attrs.mirrored.cmp(&text_b.attrs.mirrored);
            }

            if text_a.attrs.line_spacing != text_b.attrs.line_spacing {
                return text_a
                    .attrs
                    .line_spacing
                    .partial_cmp(&text_b.attrs.line_spacing)
                    .unwrap_or(Ordering::Equal);
            }

            if text_a.text != text_b.text {
                return text_a.text.cmp(&text_b.text);
            }
        }
        _ => {
            // These items don't have their own specific sorting criteria.
        }
    }

    fp_drawing_uuid(a).cmp(fp_drawing_uuid(b))
}

pub struct SplitFpDrawings<'a> {
    pub drawings: Vec<&'a FootprintGraphicItem>,
    pub points: Vec<&'a PcbPoint>,
}

pub fn sorted_fp_drawings(fp: &Footprint) -> SplitFpDrawings<'_> {
    let mut drawings: Vec<&FootprintGraphicItem> = Vec::new();
    let mut points: Vec<&PcbPoint> = Vec::new();

    for item in &fp.drawings {
        match item {
            FootprintGraphicItem::Point(p) => points.push(p),
            other => drawings.push(other),
        }
    }

    drawings.sort_by(|a, b| fp_cmp_drawings(a, b));
    points.sort_by(|a, b| cmp_points(a, b));

    SplitFpDrawings { drawings, points }
}

// -------------------------------------------------------------------------
// `FOOTPRINT::cmp_pads` (`footprint.cpp:4534`)
// -------------------------------------------------------------------------

pub fn sorted_pads(fp: &Footprint) -> Vec<&Pad> {
    let fp_relative = |pad: &Pad| -> Vector2I {
        let mut p = pad.pos - fp.pos;
        kicad_math::trigo::rotate_point(&mut p, -fp.orientation);
        p
    };

    let mut v: Vec<&Pad> = fp.pads.iter().collect();

    v.sort_by(|a, b| {
        if a.number != b.number {
            let c = str_num_cmp(&a.number, &b.number, false);

            if c != 0 {
                return c.cmp(&0);
            }
        }

        if let Some(ord) = cmp_points_opt(fp_relative(a), fp_relative(b)) {
            return ord;
        }

        // Pick the "most complex" padstack to iterate.
        let mut check_pad: &Pad = a;

        if b.padstack.mode == PadstackMode::Custom
            || (b.padstack.mode == PadstackMode::FrontInnerBack
                && a.padstack.mode == PadstackMode::Normal)
        {
            check_pad = b;
        }

        let mut pad_copper_matches: Option<Ordering> = None;

        for layer in check_pad.padstack.unique_layers() {
            let sa = a.padstack.size(layer);
            let sb = b.padstack.size(layer);

            if sa.x != sb.x {
                pad_copper_matches = Some(sa.x.cmp(&sb.x));
            } else if sa.y != sb.y {
                pad_copper_matches = Some(sa.y.cmp(&sb.y));
            } else if a.padstack.shape(layer) != b.padstack.shape(layer) {
                pad_copper_matches =
                    Some((a.padstack.shape(layer) as i32).cmp(&(b.padstack.shape(layer) as i32)));
            }
        }

        if let Some(ord) = pad_copper_matches {
            return ord;
        }

        if a.padstack.layer_set != b.padstack.layer_set {
            let ord = lseq_cmp(
                &a.padstack.layer_set.iter().collect::<Vec<_>>(),
                &b.padstack.layer_set.iter().collect::<Vec<_>>(),
            );

            if ord != Ordering::Equal {
                return ord;
            }
        }

        a.item.uuid.cmp(&b.item.uuid)
    });

    v
}

// -------------------------------------------------------------------------
// `ValueStringCompare` (`common/string_utils.cpp:1158`) — net-chain order
// -------------------------------------------------------------------------

/// `ValueStringCompare`.
///
/// NOTE(kicad parity): the C++ first runs `UnescapeString` (KiCad `{token}`
/// markup) and normalizes locale thousands/decimal separators
/// (`convertSeparators`); both are skipped here — net-chain names with
/// markup or locale-formatted numbers would order differently.
pub fn value_string_compare(a: &str, b: &str) -> i32 {
    let (a_beg, a_mid, a_end) = split_string(a);
    let (b_beg, b_mid, b_end) = split_string(b);

    let is_equal = icase_cmp(&a_beg, &b_beg);

    match is_equal {
        Ordering::Greater => 1,
        Ordering::Less => -1,
        Ordering::Equal => {
            let mut first: f64 = a_mid.parse().unwrap_or(0.0);
            let mut second: f64 = b_mid.parse().unwrap_or(0.0);

            let mut ending_is_modifier = false;
            ending_is_modifier |= apply_modifier(&mut first, &a_end);
            ending_is_modifier |= apply_modifier(&mut second, &b_end);

            if first > second {
                1
            } else if first < second {
                -1
            } else if !ending_is_modifier {
                match icase_cmp(&a_end, &b_end) {
                    Ordering::Greater => 1,
                    Ordering::Less => -1,
                    Ordering::Equal => 0,
                }
            } else {
                0
            }
        }
    }
}

fn icase_cmp(a: &str, b: &str) -> Ordering {
    a.to_lowercase().cmp(&b.to_lowercase())
}

/// `SplitString` (`common/string_utils.cpp:1213`).
fn split_string(s: &str) -> (String, String, String) {
    let chars: Vec<char> = s.chars().collect();

    if chars.is_empty() {
        return (String::new(), String::new(), String::new());
    }

    // Starting at the end of the string look for the first digit.
    let mut ii: i64 = chars.len() as i64 - 1;

    while ii >= 0 && !chars[ii as usize].is_ascii_digit() {
        ii -= 1;
    }

    if ii < 0 {
        return (s.to_owned(), String::new(), String::new());
    }

    let mut end: String = chars[(ii as usize + 1)..].iter().collect();
    let position = ii + 1;
    let mut infix: Option<char> = None;

    while ii >= 0 {
        let c = chars[ii as usize];

        if c.is_ascii_digit() {
            ii -= 1;
            continue;
        }

        if infix.is_none() && is_old_school_decimal_separator(c) {
            infix = Some(c);
            ii -= 1;
            continue;
        } else if c == '.' || c == ',' {
            ii -= 1;
            continue;
        }

        break;
    }

    let (mut digits, beginning);

    if ii < 0 {
        digits = chars[..position as usize].iter().collect::<String>();
        beginning = String::new();
    } else {
        digits = chars[(ii as usize + 1)..position as usize].iter().collect::<String>();
        beginning = chars[..=(ii as usize)].iter().collect::<String>();
    }

    if let Some(infix) = infix {
        digits = digits.replace(infix, ".");
        end = format!("{infix}{end}");
    }

    (beginning, digits, end)
}

/// `NUMERIC_EVALUATOR::IsOldSchoolDecimalSeparator`
/// (`common/libeval/numeric_evaluator.cpp:196`) — separator detection only.
fn is_old_school_decimal_separator(c: char) -> bool {
    matches!(c, 'p' | 'n' | 'µ' | 'μ' | 'u' | 'm' | 'L' | 'R' | 'F' | 'k' | 'K' | 'M' | 'G' | 'T')
}

/// `ApplyModifier` (`common/string_utils.cpp:974`).
fn apply_modifier(value: &mut f64, s: &str) -> bool {
    const MODIFIERS: &str = "afpnuµμmLRFkKMGTPE";

    if s.is_empty() {
        return false;
    }

    let first = s.chars().next().unwrap_or(' ');
    let (modifier, units) = if MODIFIERS.contains(first) {
        (first, s[first.len_utf8()..].trim().to_owned())
    } else {
        (' ', s.trim().to_owned())
    };

    if !units.is_empty()
        && !units.eq_ignore_ascii_case("F")
        && !units.eq_ignore_ascii_case("hz")
        && !units.eq_ignore_ascii_case("W")
        && !units.eq_ignore_ascii_case("V")
        && !units.eq_ignore_ascii_case("A")
        && !units.eq_ignore_ascii_case("H")
    {
        return false;
    }

    // Note the C++ has an `if`/`else if` quirk: 'a' and 'f' fall through to
    // a fresh `if( modifier == 'p' )` chain — port verbatim.
    if modifier == 'a' {
        *value *= 1.0e-18;
    } else if modifier == 'f' {
        *value *= 1.0e-15;
    }

    if modifier == 'p' {
        *value *= 1.0e-12;
    }

    if modifier == 'n' {
        *value *= 1.0e-9;
    } else if modifier == 'u' || modifier == 'µ' || modifier == 'μ' {
        *value *= 1.0e-6;
    } else if modifier == 'm' || modifier == 'L' {
        *value *= 1.0e-3;
    } else if modifier == 'R' || modifier == 'F' {
        // unity scalar
    } else if modifier == 'k' || modifier == 'K' {
        *value *= 1.0e3;
    } else if modifier == 'M' {
        *value *= 1.0e6;
    } else if modifier == 'G' {
        *value *= 1.0e9;
    } else if modifier == 'T' {
        *value *= 1.0e12;
    } else if modifier == 'P' {
        *value *= 1.0e15;
    } else if modifier == 'E' {
        *value *= 1.0e18;
    }

    true
}
