//! `FOOTPRINT`, `PAD` and `PCB_FIELD` wrappers.
//!
//! A footprint wrapper resolves its item through an [`FpOwner`] cell shared
//! with the pads and fields it hands out, so all of them follow the item
//! when it is removed (`ReferenceError` afterwards) or when a detached
//! duplicate is added to a board.

use std::sync::{Arc, Mutex};

use kicad_core::kiid::Kiid;
use kicad_math::eda_angle::{EdaAngle, EdaAngleUnit};
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::Board;
use kicad_pcb::footprint::{Footprint, FootprintGraphicItem};
use kicad_pcb::pad::Pad;
use kicad_pcb::padstack::{PadAttrib, PadDrillShape};
use kicad_pcb::pcb_field::PcbField;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

use crate::board::PyBoard;
use crate::state::{deleted, lock, lock_plain, SharedBoard};

/// Where a footprint wrapper's item lives.
#[derive(Clone)]
pub enum FpOwner {
    /// On a board, identified by its stable board-item id.
    Board { board: SharedBoard, id: u64 },
    /// A `Duplicate()` copy with independent storage. `parent` is the board
    /// the original belonged to (`BOARD_ITEM::Duplicate` keeps `m_parent`),
    /// but the copy is *not* in that board's footprint list.
    Detached { fp: Arc<Mutex<Footprint>>, parent: Option<SharedBoard> },
    /// Removed from its board; every access raises `ReferenceError`.
    Removed,
}

pub type OwnerCell = Arc<Mutex<FpOwner>>;

fn snapshot(cell: &OwnerCell) -> PyResult<FpOwner> {
    Ok(lock_plain(cell)?.clone())
}

/// Identity of the footprint item a cell resolves to — the same for every
/// wrapper of that item (`(board, footprint id)`, or the detached copy's
/// storage), so footprints, pads and fields compare like SWIG proxies of the
/// same C++ object. A removed footprint falls back to its wrapper cell.
fn owner_key(cell: &OwnerCell) -> PyResult<(usize, u64)> {
    Ok(match snapshot(cell)? {
        FpOwner::Board { board, id } => (Arc::as_ptr(&board) as usize, id),
        FpOwner::Detached { fp, .. } => (Arc::as_ptr(&fp) as usize, 0),
        FpOwner::Removed => (Arc::as_ptr(cell) as usize, u64::MAX),
    })
}

/// Read-only access to the footprint a cell resolves to.
pub fn with_fp<R>(cell: &OwnerCell, f: impl FnOnce(&Footprint, Option<&Board>) -> R) -> PyResult<R> {
    match snapshot(cell)? {
        FpOwner::Board { board, id } => {
            let st = lock(&board)?;
            let i = st.footprint_index(id).ok_or_else(|| deleted("FOOTPRINT"))?;
            Ok(f(&st.board.footprints[i], Some(&st.board)))
        }
        FpOwner::Detached { fp, parent } => {
            // Lock order: footprint copy first, then (briefly) nothing else —
            // the parent board is only consulted through its own lock and
            // never while the copy's lock is held by another path.
            let guard = lock_plain(&fp)?;
            match parent {
                Some(p) => {
                    let st = lock(&p)?;
                    Ok(f(&guard, Some(&st.board)))
                }
                None => Ok(f(&guard, None)),
            }
        }
        FpOwner::Removed => Err(deleted("FOOTPRINT")),
    }
}

/// Mutable access; marks the owning board modified.
pub fn with_fp_mut<R>(cell: &OwnerCell, f: impl FnOnce(&mut Footprint) -> R) -> PyResult<R> {
    match snapshot(cell)? {
        FpOwner::Board { board, id } => {
            let mut st = lock(&board)?;
            let i = st.footprint_index(id).ok_or_else(|| deleted("FOOTPRINT"))?;
            let r = f(&mut st.board.footprints[i]);
            st.mark_modified();
            Ok(r)
        }
        FpOwner::Detached { fp, .. } => {
            let mut guard = lock_plain(&fp)?;
            Ok(f(&mut guard))
        }
        FpOwner::Removed => Err(deleted("FOOTPRINT")),
    }
}

/// Give a copied footprint and all its descendants fresh KIIDs
/// (`FOOTPRINT::Duplicate` → `RunOnDescendants( m_Uuid = KIID() )`).
fn regenerate_uuids(fp: &mut Footprint) {
    fp.item.uuid = Kiid::new();
    for f in fp.fields.iter_mut() {
        f.text.item.uuid = Kiid::new();
    }
    for p in fp.pads.iter_mut() {
        p.item.uuid = Kiid::new();
    }
    for z in fp.zones.iter_mut() {
        z.item.uuid = Kiid::new();
    }
    for g in fp.drawings.iter_mut() {
        match g {
            FootprintGraphicItem::Shape(s) => s.item.uuid = Kiid::new(),
            FootprintGraphicItem::Text(t) => t.item.uuid = Kiid::new(),
            FootprintGraphicItem::Textbox(t) => t.shape.item.uuid = Kiid::new(),
            // NOTE: other graphic kinds keep their KIIDs; nothing in the
            // binding resolves them by identity.
            _ => {}
        }
    }
}

/// `FOOTPRINT` (native half).
#[pyclass(frozen, module = "pcbnew._pcbnew_rs", name = "Footprint")]
pub struct PyFootprint {
    cell: OwnerCell,
}

impl PyFootprint {
    pub fn new(owner: FpOwner) -> Self {
        PyFootprint { cell: Arc::new(Mutex::new(owner)) }
    }

    pub fn owner_snapshot(&self) -> PyResult<FpOwner> {
        snapshot(&self.cell)
    }

    pub fn rebind(&self, owner: FpOwner) -> PyResult<()> {
        *lock_plain(&self.cell)? = owner;
        Ok(())
    }

    pub fn mark_removed(&self) -> PyResult<()> {
        self.rebind(FpOwner::Removed)
    }

    fn read<R>(&self, f: impl FnOnce(&Footprint) -> R) -> PyResult<R> {
        with_fp(&self.cell, |fp, _| f(fp))
    }

    fn write<R>(&self, f: impl FnOnce(&mut Footprint) -> R) -> PyResult<R> {
        with_fp_mut(&self.cell, f)
    }
}

#[pymethods]
impl PyFootprint {
    /// Identity used for Python `==` / `hash`: `(owner pointer, item id)`.
    fn identity(&self) -> PyResult<(usize, u64)> {
        owner_key(&self.cell)
    }

    fn is_valid(&self) -> PyResult<bool> {
        Ok(!matches!(self.owner_snapshot()?, FpOwner::Removed))
    }

    fn is_detached(&self) -> PyResult<bool> {
        Ok(matches!(self.owner_snapshot()?, FpOwner::Detached { .. }))
    }

    /// `GetBoard()` — the owning board (the original's board for a
    /// duplicate, like `BOARD_ITEM::Duplicate` keeps `m_parent`).
    fn board(&self) -> PyResult<Option<PyBoard>> {
        Ok(match self.owner_snapshot()? {
            FpOwner::Board { board, .. } => Some(PyBoard::from_shared(board)),
            FpOwner::Detached { parent, .. } => parent.map(PyBoard::from_shared),
            FpOwner::Removed => return Err(deleted("FOOTPRINT")),
        })
    }

    fn uuid(&self) -> PyResult<String> {
        self.read(|fp| fp.item.uuid.as_string())
    }

    fn reference(&self) -> PyResult<String> {
        self.read(|fp| fp.reference().to_owned())
    }

    fn set_reference(&self, text: String) -> PyResult<()> {
        self.write(|fp| {
            if let Some(f) = fp.fields.iter_mut().find(|f| f.is_reference()) {
                f.text.text.text = text;
            }
        })
    }

    fn value(&self) -> PyResult<String> {
        self.read(|fp| fp.value().to_owned())
    }

    fn set_value(&self, text: String) -> PyResult<()> {
        self.write(|fp| {
            if let Some(f) = fp.fields.iter_mut().find(|f| f.is_value()) {
                f.text.text.text = text;
            }
        })
    }

    /// `GetFPID()` → `(library nickname, item name)`.
    fn fpid(&self) -> PyResult<(String, String)> {
        self.read(|fp| (fp.fpid.library_name.clone(), fp.fpid.item_name.clone()))
    }

    fn set_fpid(&self, lib: String, item: String) -> PyResult<()> {
        self.write(|fp| {
            fp.fpid.library_name = lib;
            fp.fpid.item_name = item;
        })
    }

    /// `GetAttributes()` — `FOOTPRINT_ATTR_T` bits (KiCad 9 values).
    fn attributes(&self) -> PyResult<i32> {
        self.read(|fp| fp.attributes)
    }

    fn set_attributes(&self, v: i32) -> PyResult<()> {
        self.write(|fp| fp.attributes = v)
    }

    fn is_dnp(&self) -> PyResult<bool> {
        self.read(|fp| fp.is_dnp())
    }

    fn layer(&self) -> PyResult<i32> {
        self.read(|fp| fp.item.layer as i32)
    }

    fn is_flipped(&self) -> PyResult<bool> {
        self.read(|fp| fp.is_flipped())
    }

    fn position(&self) -> PyResult<(i32, i32)> {
        self.read(|fp| (fp.pos.x, fp.pos.y))
    }

    /// `SetPosition` — moves the footprint and all its children.
    fn set_position(&self, x: i32, y: i32) -> PyResult<()> {
        self.write(|fp| kicad_pcb_tools::geom::set_footprint_position(fp, Vector2I::new(x, y)))
    }

    fn orientation_degrees(&self) -> PyResult<f64> {
        self.read(|fp| fp.orientation.as_degrees())
    }

    /// `SetOrientationDegrees` / `SetOrientation( EDA_ANGLE )`.
    fn set_orientation_degrees(&self, degrees: f64) -> PyResult<()> {
        if !degrees.is_finite() {
            return Err(PyValueError::new_err("orientation must be a finite number of degrees"));
        }
        self.write(|fp| {
            kicad_pcb_tools::geom::set_footprint_orientation(fp, EdaAngle::new(degrees, EdaAngleUnit::Degrees))
        })
    }

    fn pads(&self) -> PyResult<Vec<PyPad>> {
        let cell = self.cell.clone();
        self.read(|fp| {
            fp.pads
                .iter()
                .enumerate()
                .map(|(i, p)| PyPad { cell: cell.clone(), uuid: p.item.uuid, hint: i })
                .collect()
        })
    }

    fn fields(&self) -> PyResult<Vec<PyField>> {
        let cell = self.cell.clone();
        self.read(|fp| {
            fp.fields
                .iter()
                .enumerate()
                .map(|(i, f)| PyField { cell: cell.clone(), name: field_name(f), hint: i })
                .collect()
        })
    }

    /// `FOOTPRINT::HasFieldByName` (`footprint.cpp:617`): compares against
    /// each field's *canonical* name, case-sensitively.
    fn has_field_by_name(&self, name: &str) -> PyResult<bool> {
        self.read(|fp| fp.fields.iter().any(|f| f.canonical_name() == name))
    }

    /// `FOOTPRINT::GetFieldByName` (`footprint.cpp:628`): `GetName()` match;
    /// empty names and absent fields give `None` (a null `PCB_FIELD*`).
    fn field_by_name(&self, name: &str) -> PyResult<Option<PyField>> {
        if name.is_empty() {
            return Ok(None);
        }
        let cell = self.cell.clone();
        self.read(|fp| {
            fp.fields
                .iter()
                .enumerate()
                .find(|(_, f)| field_name(f) == name)
                .map(|(i, f)| PyField { cell: cell.clone(), name: field_name(f), hint: i })
        })
    }

    /// `FOOTPRINT::GetFieldText` (`footprint.cpp:643`).
    fn field_text(&self, name: &str) -> PyResult<String> {
        self.read(|fp| {
            fp.fields
                .iter()
                .find(|f| field_name(f) == name || f.canonical_name() == name)
                .map(|f| f.text.text.text.clone())
                .unwrap_or_default()
        })
    }

    /// `FOOTPRINT::Duplicate()` — an independent copy (new KIIDs) that does
    /// not belong to the board's footprint list.
    fn duplicate(&self) -> PyResult<PyFootprint> {
        let parent = match self.owner_snapshot()? {
            FpOwner::Board { board, .. } => Some(board),
            FpOwner::Detached { parent, .. } => parent,
            FpOwner::Removed => return Err(deleted("FOOTPRINT")),
        };
        let mut copy = self.read(Clone::clone)?;
        regenerate_uuids(&mut copy);
        Ok(PyFootprint::new(FpOwner::Detached { fp: Arc::new(Mutex::new(copy)), parent }))
    }
}

/// `PCB_FIELD::GetName()` — the canonical name for mandatory fields.
fn field_name(f: &PcbField) -> String {
    f.canonical_name().to_owned()
}

/// `PAD` (native half).
#[pyclass(frozen, module = "pcbnew._pcbnew_rs", name = "Pad")]
pub struct PyPad {
    cell: OwnerCell,
    uuid: Kiid,
    /// Index at creation; validated against the KIID on every access.
    hint: usize,
}

impl PyPad {
    fn read<R>(&self, f: impl FnOnce(&Pad, &Footprint) -> R) -> PyResult<R> {
        let uuid = &self.uuid;
        let hint = self.hint;
        with_fp(&self.cell, |fp, _| {
            let pad = fp
                .pads
                .get(hint)
                .filter(|p| &p.item.uuid == uuid)
                .or_else(|| fp.pads.iter().find(|p| &p.item.uuid == uuid));
            pad.map(|p| f(p, fp))
        })?
        .ok_or_else(|| deleted("PAD"))
    }
}

#[pymethods]
impl PyPad {
    /// `(footprint identity, pad KIID)`.
    fn identity(&self) -> PyResult<((usize, u64), String)> {
        Ok((owner_key(&self.cell)?, self.uuid.as_string()))
    }

    fn parent_footprint(&self) -> PyFootprint {
        PyFootprint { cell: self.cell.clone() }
    }

    fn number(&self) -> PyResult<String> {
        self.read(|p, _| p.number.clone())
    }

    fn position(&self) -> PyResult<(i32, i32)> {
        self.read(|p, _| (p.pos.x, p.pos.y))
    }

    fn orientation_degrees(&self) -> PyResult<f64> {
        self.read(|p, _| p.padstack.orientation.as_degrees())
    }

    /// `PAD::GetBoundingBox()` → `(x, y, width, height)`: the effective pad
    /// shapes on every unique padstack layer plus the hole
    /// (`BuildEffectiveShapes`, pad.cpp:598-643), via the exact
    /// kicad-pcb-painter port.
    fn bounding_box(&self) -> PyResult<(i32, i32, i64, i64)> {
        self.read(|p, _| {
            let b = kicad_pcb_painter::bbox::pad_bounding_box(p);
            (b.get_x(), b.get_y(), b.get_width() as i64, b.get_height() as i64)
        })
    }

    /// `PAD_ATTRIB` (PTH=0, SMD=1, CONN=2, NPTH=3).
    fn attribute(&self) -> PyResult<i32> {
        self.read(|p, _| match p.attribute {
            PadAttrib::Pth => 0,
            PadAttrib::Smd => 1,
            PadAttrib::Conn => 2,
            PadAttrib::Npth => 3,
        })
    }

    fn drill_size(&self) -> PyResult<(i32, i32)> {
        self.read(|p, _| (p.padstack.drill.size.x, p.padstack.drill.size.y))
    }

    /// `PAD_DRILL_SHAPE`: CIRCLE=1, OBLONG=2 (UNDEFINED=0) in 9.0.2.
    fn drill_shape(&self) -> PyResult<i32> {
        self.read(|p, _| match p.padstack.drill.shape {
            PadDrillShape::Circle => 1,
            PadDrillShape::Oblong => 2,
            _ => 0,
        })
    }

    fn net_code(&self) -> PyResult<i32> {
        self.read(|p, _| p.connected.net_code)
    }

    fn layers(&self) -> PyResult<Vec<i32>> {
        self.read(|p, _| p.padstack.layer_set.iter().map(|l| l as i32).collect())
    }
}

/// `PCB_FIELD` (native half).
#[pyclass(frozen, module = "pcbnew._pcbnew_rs", name = "Field")]
pub struct PyField {
    cell: OwnerCell,
    name: String,
    hint: usize,
}

impl PyField {
    fn locate(fp: &Footprint, name: &str, hint: usize) -> Option<usize> {
        if fp.fields.get(hint).is_some_and(|f| field_name(f) == name) {
            Some(hint)
        } else {
            fp.fields.iter().position(|f| field_name(f) == name)
        }
    }

    fn read<R>(&self, f: impl FnOnce(&PcbField) -> R) -> PyResult<R> {
        let (name, hint) = (self.name.as_str(), self.hint);
        with_fp(&self.cell, |fp, _| Self::locate(fp, name, hint).map(|i| f(&fp.fields[i])))?
            .ok_or_else(|| deleted("PCB_FIELD"))
    }
}

#[pymethods]
impl PyField {
    /// `(footprint identity, field name)`.
    fn identity(&self) -> PyResult<((usize, u64), String)> {
        Ok((owner_key(&self.cell)?, self.name.clone()))
    }

    fn parent_footprint(&self) -> PyFootprint {
        PyFootprint { cell: self.cell.clone() }
    }

    fn name(&self) -> PyResult<String> {
        self.read(field_name)
    }

    fn canonical_name(&self) -> PyResult<String> {
        self.read(|f| f.canonical_name().to_owned())
    }

    fn text(&self) -> PyResult<String> {
        self.read(|f| f.text.text.text.clone())
    }

    fn set_text(&self, text: String) -> PyResult<()> {
        let (name, hint) = (self.name.clone(), self.hint);
        with_fp_mut(&self.cell, |fp| {
            Self::locate(fp, &name, hint).map(|i| fp.fields[i].text.text.text = text)
        })?
        .ok_or_else(|| deleted("PCB_FIELD"))
    }

    fn is_visible(&self) -> PyResult<bool> {
        self.read(|f| f.text.text.visible)
    }

    fn is_mandatory(&self) -> PyResult<bool> {
        self.read(|f| f.is_mandatory())
    }

    fn layer(&self) -> PyResult<i32> {
        self.read(|f| f.text.item.layer as i32)
    }
}
