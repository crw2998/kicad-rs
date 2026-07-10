//! Item-creation ops — the headless ports of `DRAWING_TOOL` (`PlaceText`,
//! `DrawShape`, `DrawDimension`) plus board footprint placement, built on the
//! same undo-capable [`BoardCommit`] as [`crate::ops`]. Every op stages an
//! `Add` (or a `Modify`, for [`set_text_content`]) and pushes one undo level.
//!
//! C++ sources of truth (paths relative to `/root/workspace/kicad`):
//! - `pcbnew/tools/drawing_tool.cpp` — `PlaceText` (defaults at :1037-1053),
//!   `drawShape`/`drawArc` (line width from `GetLineThickness`), dimension
//!   defaults (:1954-1958) → text/shape/dimension creation.
//! - `pcbnew/board_design_settings.cpp` `GetLayerClass`/`GetLineThickness`/
//!   `GetTextSize`/`GetTextThickness`/`GetTextItalic`/`GetTextUpright` → the
//!   [`layer_class`] + `bds_*` accessors below (ported here, not in kicad-pcb,
//!   to keep that crate untouched).
//! - `include/gr_text.h` `InferBold` → [`infer_bold`].
//! - `pcbnew/pcb_dimension.cpp` `PCB_DIM_ALIGNED::updateGeometry`/`updateText`
//!   + `PCB_DIMENSION_BASE::updateText`/`GetValueText` → [`update_aligned`].
//! - `pcbnew/footprint.cpp` place → [`add_footprint`] (rigid move via
//!   [`crate::geom`], the same movers `EDIT_TOOL` uses).
//!
//! No file I/O lives here (the `wasm32` build target must stay clean): a
//! footprint is handed in already parsed by the caller.

use std::cell::RefCell;
use std::rc::Rc;

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_core::eda_units::{to_user_unit, EdaUnits};
use kicad_core::kiid::Kiid;
use kicad_core::kiround;
use kicad_eda::eda_shape::{FillT, ShapeT};
use kicad_eda::eda_text::{get_pen_size_for_bold, get_pen_size_for_normal};
use kicad_font::text_attributes::{GrTextHAlign, GrTextVAlign, TextAttributes};
use kicad_math::eda_angle::{EdaAngle, ANGLE_180, ANGLE_270, ANGLE_90, FULL_CIRCLE};
use kicad_math::shape_arc::FlipDirection;
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::trigo::rotate_point;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, BoardDrawingItem};
use kicad_pcb::board_design_settings::{
    BoardDesignSettings, LAYER_CLASS_COPPER, LAYER_CLASS_COURTYARD, LAYER_CLASS_EDGES,
    LAYER_CLASS_FAB, LAYER_CLASS_OTHERS, LAYER_CLASS_SILK,
};
use kicad_pcb::footprint::Footprint;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::pcb_dimension::{DimUnitsFormat, PcbDimAligned};
use kicad_pcb::pcb_group::PcbGroup;
use kicad_pcb::pcb_shape::PcbShape;
use kicad_pcb::pcb_text::PcbText;
use kicad_tool::commit::Commit;

use crate::commit::BoardCommit;
use crate::geom;
use crate::item::{self, BoardItemValue, ItemHandle};
use crate::undo::EditorState;

/// The shared editor state the create ops mutate (same handle `pcbui` holds via
/// [`crate::EditorSession::state`]).
pub type State = Rc<RefCell<EditorState>>;

// -------------------------------------------------------------------------
// BOARD_DESIGN_SETTINGS layer-class accessors (ported to avoid touching the
// kicad-pcb crate). `board_design_settings.cpp:1820` + :1849-1875.
// -------------------------------------------------------------------------

/// `BOARD_DESIGN_SETTINGS::GetLayerClass` (`board_design_settings.cpp:1820`).
pub fn layer_class(layer: PcbLayerId) -> usize {
    use PcbLayerId::*;
    if layer == FSilkS || layer == BSilkS {
        LAYER_CLASS_SILK
    } else if layer.is_copper() {
        LAYER_CLASS_COPPER
    } else if layer == EdgeCuts {
        LAYER_CLASS_EDGES
    } else if layer == FCrtYd || layer == BCrtYd {
        LAYER_CLASS_COURTYARD
    } else if layer == FFab || layer == BFab {
        LAYER_CLASS_FAB
    } else {
        LAYER_CLASS_OTHERS
    }
}

fn bds_line_thickness(bds: &BoardDesignSettings, layer: PcbLayerId) -> i32 {
    bds.line_thickness[layer_class(layer)]
}
fn bds_text_size(bds: &BoardDesignSettings, layer: PcbLayerId) -> Vector2I {
    bds.text_size[layer_class(layer)]
}
fn bds_text_thickness(bds: &BoardDesignSettings, layer: PcbLayerId) -> i32 {
    bds.text_thickness[layer_class(layer)]
}
fn bds_text_italic(bds: &BoardDesignSettings, layer: PcbLayerId) -> bool {
    bds.text_italic[layer_class(layer)]
}
fn bds_text_upright(bds: &BoardDesignSettings, layer: PcbLayerId) -> bool {
    bds.text_upright[layer_class(layer)]
}

/// `InferBold` (`gr_text.h:82`): bold iff the pen size is closer to the bold
/// pen size than to the normal one.
fn infer_bold(attrs: &mut TextAttributes) {
    let pen = attrs.stroke_width;
    let ts = attrs.size.x.min(attrs.size.y);
    attrs.bold = (pen - get_pen_size_for_bold(ts)).abs() < (pen - get_pen_size_for_normal(ts)).abs();
}

/// Stage a single `Add` and push it as one undo level; returns the new KIID.
fn add_one(state: &State, msg: &str, value: BoardItemValue) -> Kiid {
    let uuid = value.uuid();
    let mut host = BoardCommit::new(state.clone());
    let mut commit = Commit::<BoardCommit>::new();
    commit.add(&host, ItemHandle::new(value));
    commit.push(&mut host, msg, 0);
    uuid
}

// -------------------------------------------------------------------------
// Text  (DRAWING_TOOL::PlaceText, drawing_tool.cpp:1037-1053)
// -------------------------------------------------------------------------

/// Parameters for a new board text (`--layer` maps to the active layer).
pub struct TextSpec {
    pub layer: PcbLayerId,
    pub at: Vector2I,
    pub content: String,
    /// Square text height (IU); `None` → `bds.GetTextSize(layer)`.
    pub size: Option<i32>,
    /// Stroke thickness (IU); `None` → `bds.GetTextThickness(layer)`.
    pub thickness: Option<i32>,
    pub angle: EdaAngle,
    pub knockout: bool,
}

pub fn add_text(state: &State, spec: TextSpec) -> Kiid {
    let mut t = PcbText::new_board_text();
    {
        let st = state.borrow();
        let bds = &st.board.design_settings;
        t.item.layer = spec.layer;
        t.item.is_knockout = spec.knockout;
        t.text.pos = spec.at;
        t.text.text = spec.content.clone();
        t.text.attrs.size = spec.size.map(|s| Vector2I::new(s, s)).unwrap_or_else(|| bds_text_size(bds, spec.layer));
        t.text.attrs.stroke_width = spec.thickness.unwrap_or_else(|| bds_text_thickness(bds, spec.layer));
        infer_bold(&mut t.text.attrs);
        t.text.attrs.italic = bds_text_italic(bds, spec.layer);
        t.text.attrs.keep_upright = bds_text_upright(bds, spec.layer);
        t.text.attrs.mirrored = spec.layer.is_back();
        t.text.attrs.halign = GrTextHAlign::Left;
        t.text.attrs.valign = GrTextVAlign::Bottom;
        t.text.attrs.angle = spec.angle;
    }
    add_one(state, "Draw a text", BoardItemValue::Drawing(BoardDrawingItem::Text(t)))
}

// -------------------------------------------------------------------------
// Shapes  (DRAWING_TOOL::drawShape / drawArc)
// -------------------------------------------------------------------------

/// One graphic-shape geometry (all points in IU).
pub enum ShapeGeom {
    Line { start: Vector2I, end: Vector2I },
    Rect { start: Vector2I, end: Vector2I },
    Circle { center: Vector2I, end: Vector2I },
    Arc { start: Vector2I, mid: Vector2I, end: Vector2I },
    Poly { pts: Vec<Vector2I> },
}

pub struct ShapeSpec {
    pub layer: PcbLayerId,
    pub geom: ShapeGeom,
    /// Stroke width (IU); `None` → `bds.GetLineThickness(layer)`.
    pub width: Option<i32>,
    pub fill: bool,
}

pub fn add_shape(state: &State, spec: ShapeSpec) -> Kiid {
    let shape_t = match &spec.geom {
        ShapeGeom::Line { .. } => ShapeT::Segment,
        ShapeGeom::Rect { .. } => ShapeT::Rectangle,
        ShapeGeom::Circle { .. } => ShapeT::Circle,
        ShapeGeom::Arc { .. } => ShapeT::Arc,
        ShapeGeom::Poly { .. } => ShapeT::Poly,
    };
    let mut sh = PcbShape::new(shape_t);
    {
        let st = state.borrow();
        let bds = &st.board.design_settings;
        sh.item.layer = spec.layer;
        sh.shape.stroke.width = spec.width.unwrap_or_else(|| bds_line_thickness(bds, spec.layer));
        sh.shape.fill = if spec.fill { FillT::FilledShape } else { FillT::NoFill };
    }
    match spec.geom {
        ShapeGeom::Line { start, end } | ShapeGeom::Rect { start, end } => {
            sh.shape.start = start;
            sh.shape.end = end;
        }
        ShapeGeom::Circle { center, end } => {
            sh.shape.start = center;
            sh.shape.end = end;
        }
        ShapeGeom::Arc { start, mid, end } => {
            sh.shape.set_arc_geometry(start, mid, end);
        }
        ShapeGeom::Poly { pts } => {
            let chain = ShapeLineChain::from_points(&pts, true);
            let mut poly = ShapePolySet::new();
            poly.add_outline(&chain);
            sh.shape.poly = poly;
        }
    }
    add_one(state, "Draw a graphic", BoardItemValue::Drawing(BoardDrawingItem::Shape(sh)))
}

// -------------------------------------------------------------------------
// Aligned dimension  (DRAWING_TOOL dimension defaults + PCB_DIM_ALIGNED update)
// -------------------------------------------------------------------------

pub struct DimSpec {
    pub layer: PcbLayerId,
    pub start: Vector2I,
    pub end: Vector2I,
    pub units: EdaUnits,
    pub units_format: DimUnitsFormat,
}

pub fn add_dim_aligned(state: &State, spec: DimSpec) -> Kiid {
    let mut d = PcbDimAligned::default();
    {
        let st = state.borrow();
        let bds = &st.board.design_settings;
        let layer = spec.layer;
        d.dim.text.item.layer = layer;
        d.dim.start = spec.start;
        d.dim.end = spec.end;
        d.dim.units = spec.units;
        d.dim.units_format = spec.units_format;
        d.dim.line_thickness = bds_line_thickness(bds, layer);
        d.dim.text.text.attrs.size = bds_text_size(bds, layer);
        d.dim.text.text.attrs.stroke_width = bds_text_thickness(bds, layer);
        d.dim.text.text.attrs.italic = bds_text_italic(bds, layer);
    }
    update_aligned(&mut d);
    add_one(state, "Add a dimension", BoardItemValue::Drawing(BoardDrawingItem::DimAligned(d)))
}

/// `PCB_DIM_ALIGNED::updateGeometry` (`pcb_dimension.cpp`) for the default
/// `m_height == 0` (crossbar coincident with start→end); the rendered
/// `m_shapes` cache is not serialized, so only the serialized state (measured
/// value, crossbar, and the recomputed text) is produced here.
fn update_aligned(d: &mut PcbDimAligned) {
    let dimension = d.dim.end - d.dim.start;
    d.dim.measured_value = kiround((dimension.euclidean_norm() as f64).abs());
    // m_height == 0 → crossbar coincident with the feature points.
    d.crossbar_start = d.dim.start;
    d.crossbar_end = d.dim.end;
    update_text_aligned(d);
}

/// `PCB_DIM_ALIGNED::updateText` + `PCB_DIMENSION_BASE::updateText` — text
/// position (OUTSIDE), aligned angle, and the composed measurement string.
fn update_text_aligned(d: &mut PcbDimAligned) {
    let cb = d.crossbar_end - d.crossbar_start;
    let crossbar_center = Vector2I::new(cb.x / 2, cb.y / 2);

    // DIM_TEXT_POSITION::OUTSIDE (the ctor default).
    let eff_pen = d.dim.text.text.get_effective_text_pen_width(0);
    let text_height = d.dim.text.text.attrs.size.y;
    let text_offset_distance = eff_pen + text_height;

    let rotation = if crossbar_center.x == 0 {
        ANGLE_90 * (-crossbar_center.y).signum() as f64
    } else if crossbar_center.x < 0 {
        -ANGLE_90
    } else {
        ANGLE_90
    };

    let mut text_offset = crossbar_center;
    rotate_point(&mut text_offset, rotation);
    let text_offset = crossbar_center + text_offset.resize(text_offset_distance);
    d.dim.text.text.pos = d.crossbar_start + text_offset;

    // m_keepTextAligned == true (ctor default).
    let mut text_angle = FULL_CIRCLE - EdaAngle::from_vector(crossbar_center);
    text_angle = text_angle.normalize();
    if text_angle > ANGLE_90 && text_angle <= ANGLE_270 {
        text_angle -= ANGLE_180;
    }
    d.dim.text.text.attrs.angle = text_angle;

    d.dim.text.text.text = composed_dimension_text(&d.dim);
}

/// `PCB_DIMENSION_BASE::GetValueText` + `updateText` suffix/prefix composition.
fn composed_dimension_text(base: &kicad_pcb::pcb_dimension::PcbDimensionBase) -> String {
    let value = if base.override_text_enabled {
        base.value_string.clone()
    } else {
        value_text(base)
    };
    let suffix = match base.units_format {
        DimUnitsFormat::NoSuffix => String::new(),
        DimUnitsFormat::BareSuffix => units_label(base.units).to_string(),
        DimUnitsFormat::ParenSuffix => format!(" ({})", units_label(base.units).trim_start()),
    };
    format!("{}{}{}{}", base.prefix, value, suffix, base.suffix)
}

/// `PCB_DIMENSION_BASE::GetValueText`.
fn value_text(base: &kicad_pcb::pcb_dimension::PcbDimensionBase) -> String {
    let mut precision = base.precision as i32;
    if precision >= 6 {
        precision = match base.units {
            EdaUnits::Inch => precision - 4,
            EdaUnits::Mils => (precision - 7).max(0),
            EdaUnits::Mm => precision - 5,
            _ => precision - 4,
        };
    }
    let val = to_user_unit(&PCB_IU_SCALE, base.units, base.measured_value as f64);
    let mut text = format!("{:.*}", precision.max(0) as usize, val);
    if base.suppress_zeroes {
        while text.ends_with('0') {
            text.pop();
            if text.ends_with('.') {
                text.pop();
                break;
            }
        }
    }
    text
}

/// `EDA_UNIT_UTILS::GetText` (`common/eda_units.cpp`) for the units we expose.
fn units_label(u: EdaUnits) -> &'static str {
    match u {
        EdaUnits::Mm => " mm",
        EdaUnits::Inch => " in",
        EdaUnits::Mils => " mils",
        EdaUnits::Um => " \u{00B5}m",
        EdaUnits::Cm => " cm",
        _ => "",
    }
}

// -------------------------------------------------------------------------
// Footprint placement onto an existing board (rigid move via crate::geom)
// -------------------------------------------------------------------------

/// Place an already-parsed `Footprint` on the board with its origin at `at`
/// (IU), optional absolute orientation `rot`, and `back` = bottom side. Child
/// pads keep their (library) net codes — a fresh footprint carries none. The
/// instance is given a fresh KIID.
pub fn add_footprint(
    state: &State,
    mut fp: Footprint,
    at: Vector2I,
    rot: Option<EdaAngle>,
    back: bool,
) -> Kiid {
    fp.item.uuid = Kiid::new();

    let delta = at - fp.pos;
    geom::move_footprint(&mut fp, delta);

    let copper = state.borrow().copper_count;
    if back {
        let center = fp.pos;
        geom::flip_footprint(&mut fp, center, FlipDirection::LeftRight, copper);
    }
    if let Some(target) = rot {
        let angle = (target - fp.orientation).normalize();
        if !angle.is_zero() {
            let center = fp.pos;
            geom::rotate_footprint(&mut fp, center, angle);
        }
    }

    add_one(state, "Add Footprint", BoardItemValue::Footprint(fp))
}

// -------------------------------------------------------------------------
// Edit text content (a Modify — the CLI form of the text-properties dialog's
// text field, for board PCB_TEXT / PCB_TEXTBOX).
// -------------------------------------------------------------------------

/// Set a board text/textbox item's content, by KIID. Returns 1 if the item
/// exists and is a text/textbox, else 0.
pub fn set_text_content(state: &State, uuid: Kiid, content: &str) -> usize {
    let is_text = {
        let st = state.borrow();
        matches!(
            item::snapshot(&st.board, uuid),
            Some(BoardItemValue::Drawing(BoardDrawingItem::Text(_)))
                | Some(BoardItemValue::Drawing(BoardDrawingItem::Textbox(_)))
        )
    };
    if !is_text {
        return 0;
    }

    let mut host = BoardCommit::new(state.clone());
    let mut commit = Commit::<BoardCommit>::new();
    {
        let st = state.borrow();
        if let Some(v) = item::snapshot(&st.board, uuid) {
            commit.modify(&host, ItemHandle::new(v));
        }
    }
    {
        let mut st = state.borrow_mut();
        if let Some(mut v) = item::snapshot(&st.board, uuid) {
            match &mut v {
                BoardItemValue::Drawing(BoardDrawingItem::Text(t)) => t.text.text = content.to_string(),
                BoardItemValue::Drawing(BoardDrawingItem::Textbox(tb)) => tb.text.text = content.to_string(),
                _ => {}
            }
            item::replace(&mut st.board, &v);
        }
    }
    commit.push(&mut host, "Edit Text", 0);
    1
}

// -------------------------------------------------------------------------
// Group / ungroup  (common.Interactive.group / .ungroup)
//
// Groups live in `board.groups`, outside the BoardCommit ItemKind machinery, so
// these mutate the board directly and record a whole-board snapshot undo step
// (faithful undo without teaching the commit layer a new item kind). The member
// items' `group` back-pointer is updated to match.
// -------------------------------------------------------------------------

/// Create a group over the given member KIIDs (those present on the board),
/// returning the new group's KIID. Returns `None` if fewer than one member
/// resolves.
pub fn group(state: &State, members: &[Kiid], name: &str) -> Option<Kiid> {
    let mut st = state.borrow_mut();
    let present: Vec<Kiid> = members
        .iter()
        .copied()
        .filter(|u| item::item_kind_of_kiid(&st.board, *u).is_some())
        .collect();
    if present.is_empty() {
        return None;
    }
    let before = st.board.clone();

    let g = PcbGroup { name: name.to_string(), members: present.clone(), ..PcbGroup::default() };
    let gid = g.item.uuid;
    st.board.groups.push(g);
    for u in &present {
        set_member_group(&mut st.board, *u, Some(gid));
    }
    let after = st.board.clone();
    st.record_board_snapshot("Group Items", before, after);
    Some(gid)
}

/// Ungroup a group by its KIID: clears members' back-pointers and removes the
/// group. Returns the count of released members, or 0 if no such group.
pub fn ungroup(state: &State, group_uuid: Kiid) -> usize {
    let mut st = state.borrow_mut();
    let Some(gi) = st.board.groups.iter().position(|g| g.item.uuid == group_uuid) else {
        return 0;
    };
    let before = st.board.clone();
    let members = st.board.groups[gi].members.clone();
    for u in &members {
        set_member_group(&mut st.board, *u, None);
    }
    st.board.groups.remove(gi);
    let after = st.board.clone();
    st.record_board_snapshot("Ungroup Items", before, after);
    members.len()
}

fn set_member_group(board: &mut Board, uuid: Kiid, group: Option<Kiid>) {
    if let Some(mut v) = item::snapshot(board, uuid) {
        match &mut v {
            BoardItemValue::Footprint(f) => f.item.group = group,
            BoardItemValue::Track(t) => match t {
                kicad_pcb::board::TrackItem::Track(s) => s.item.group = group,
                kicad_pcb::board::TrackItem::Arc(a) => a.track.item.group = group,
                kicad_pcb::board::TrackItem::Via(vv) => vv.track.item.group = group,
            },
            BoardItemValue::Zone(z) => z.item.group = group,
            BoardItemValue::Drawing(d) => set_drawing_group(d, group),
        }
        item::replace(board, &v);
    }
}

fn set_drawing_group(d: &mut BoardDrawingItem, group: Option<Kiid>) {
    match d {
        BoardDrawingItem::Shape(s) => s.item.group = group,
        BoardDrawingItem::Text(t) => t.item.group = group,
        BoardDrawingItem::Textbox(tb) => tb.shape.item.group = group,
        BoardDrawingItem::DimAligned(x) => x.dim.text.item.group = group,
        BoardDrawingItem::DimOrthogonal(x) => x.aligned.dim.text.item.group = group,
        BoardDrawingItem::DimRadial(x) => x.dim.text.item.group = group,
        BoardDrawingItem::DimLeader(x) => x.dim.text.item.group = group,
        BoardDrawingItem::DimCenter(x) => x.dim.text.item.group = group,
        _ => {}
    }
}
