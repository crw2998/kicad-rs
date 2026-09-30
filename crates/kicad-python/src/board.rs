//! `BOARD`, `ZONE`, design settings, title block and connectivity — the
//! board-level native half of the `pcbnew` compatibility package.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kicad_pcb::board::Board;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_math::vector2d::Vector2I;
use pyo3::exceptions::{PyIOError, PyKeyError, PyTypeError, PyValueError};
use pyo3::prelude::*;

use crate::footprint::{FpOwner, PyFootprint};
use crate::state::{deleted, lock, BoardState, ConnectivitySummary, SharedBoard};

/// Map a Python layer number to the Rust layer id.
pub fn layer_from_i32(layer: i32) -> PyResult<PcbLayerId> {
    PcbLayerId::from_i32(layer)
        .ok_or_else(|| PyValueError::new_err(format!("invalid PCB_LAYER_ID {layer}")))
}

/// Load the `.kicad_pro` / `.kicad_dru` pair next to a board the way
/// `LoadBoard` associates a project with the board it opens.
fn load_project(board_path: &Path) -> (Option<serde_json::Value>, Option<String>, Option<String>) {
    let abs = if board_path.is_absolute() {
        board_path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|d| d.join(board_path))
            .unwrap_or_else(|_| board_path.to_path_buf())
    };
    let pro_path = abs.with_extension("kicad_pro");
    let project = std::fs::read_to_string(&pro_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    let dru = std::fs::read_to_string(abs.with_extension("kicad_dru")).ok();
    (project, dru, Some(pro_path.to_string_lossy().into_owned()))
}

/// Project `text_variables` (`PROJECT::GetTextVars`).
fn project_text_vars(project: Option<&serde_json::Value>) -> Vec<(String, String)> {
    project
        .and_then(|p| p.get("text_variables"))
        .and_then(|v| v.as_object())
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_owned()))
                .collect()
        })
        .unwrap_or_default()
}

/// `BOARD` (native half).
#[pyclass(frozen, module = "pcbnew._pcbnew_rs", name = "Board")]
pub struct PyBoard {
    pub inner: SharedBoard,
}

impl PyBoard {
    pub fn from_shared(inner: SharedBoard) -> Self {
        PyBoard { inner }
    }
}

#[pymethods]
impl PyBoard {
    /// `LoadBoard( filename )`: parse the file (GIL released) and associate
    /// the sibling project/rules files.
    #[staticmethod]
    fn load(py: Python<'_>, path: String) -> PyResult<PyBoard> {
        let state = py.allow_threads(|| -> Result<BoardState, String> {
            let data = std::fs::read(&path).map_err(|e| format!("Failed to read '{path}': {e}"))?;
            let mut board = kicad_pcb::load_board_bytes(&data, &path)
                .map_err(|e| format!("Failed to load board '{path}': {e}"))?;
            board.file_name = path.clone();
            let (project, dru, pro_file) = load_project(Path::new(&path));
            // LoadBoard() always associates a PROJECT (a default one when no
            // .kicad_pro exists), named after the project file.
            board.project = pro_file.as_ref().map(|pro| kicad_pcb::board::BoardProject {
                name: Path::new(pro)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                text_vars: project_text_vars(project.as_ref()).into_iter().collect(),
            });
            Ok(BoardState::new(board, project, dru, pro_file))
        });
        match state {
            Ok(s) => Ok(PyBoard::from_shared(s.shared())),
            Err(msg) => Err(PyIOError::new_err(msg)),
        }
    }

    /// `BOARD()` / `CreateEmptyBoard()`.
    #[staticmethod]
    fn new_empty() -> PyBoard {
        PyBoard::from_shared(BoardState::new(Board::default(), None, None, None).shared())
    }

    /// Stable identity of the underlying Rust board (for `==` / `hash`).
    fn identity(&self) -> usize {
        Arc::as_ptr(&self.inner) as usize
    }

    fn file_name(&self) -> PyResult<String> {
        Ok(lock(&self.inner)?.board.file_name.clone())
    }

    fn set_file_name(&self, name: String) -> PyResult<()> {
        lock(&self.inner)?.board.file_name = name;
        Ok(())
    }

    fn footprints(&self) -> PyResult<Vec<PyFootprint>> {
        let st = lock(&self.inner)?;
        Ok(st
            .footprint_ids()
            .iter()
            .map(|&id| PyFootprint::new(FpOwner::Board { board: self.inner.clone(), id }))
            .collect())
    }

    fn zones(&self) -> PyResult<Vec<PyZone>> {
        let st = lock(&self.inner)?;
        Ok(st
            .zone_ids()
            .iter()
            .map(|&id| PyZone { board: self.inner.clone(), id })
            .collect())
    }

    /// `BOARD::IsLayerEnabled` (any integer; invalid ids are simply disabled).
    fn is_layer_enabled(&self, layer: i32) -> PyResult<bool> {
        let st = lock(&self.inner)?;
        Ok(PcbLayerId::from_i32(layer).is_some_and(|l| st.board.enabled_layers().test(l)))
    }

    fn enabled_layers(&self) -> PyResult<Vec<i32>> {
        let st = lock(&self.inner)?;
        Ok(st.board.enabled_layers().iter().map(|l| l as i32).collect())
    }

    fn copper_layer_count(&self) -> PyResult<i32> {
        Ok(lock(&self.inner)?.board.copper_layer_count())
    }

    /// `BOARD::GetLayerName` — user name if set, else the standard name.
    fn layer_name(&self, layer: i32) -> PyResult<String> {
        let l = layer_from_i32(layer)?;
        Ok(lock(&self.inner)?.board.layer_name(l))
    }

    fn set_layer_name(&self, layer: i32, name: String) -> PyResult<bool> {
        let l = layer_from_i32(layer)?;
        let mut st = lock(&self.inner)?;
        let ok = st.board.set_layer_name(l, name);
        st.mark_modified();
        Ok(ok)
    }

    /// `BOARD::GetStandardLayerName` → `LayerName( int )`.
    #[staticmethod]
    fn standard_layer_name(layer: i32) -> PyResult<String> {
        kicad_pcb::board::standard_layer_name_raw(layer).ok_or_else(|| {
            PyValueError::new_err(format!("GetStandardLayerName({layer}): not a board layer number"))
        })
    }

    // --- title block (live view) --------------------------------------

    fn title_block_get(&self, key: &str) -> PyResult<String> {
        let st = lock(&self.inner)?;
        let tb = &st.board.title_block;
        Ok(match key {
            "title" => tb.title.clone(),
            "date" => tb.date.clone(),
            "revision" => tb.revision.clone(),
            "company" => tb.company.clone(),
            _ => return Err(PyKeyError::new_err(key.to_owned())),
        })
    }

    fn title_block_set(&self, key: &str, value: String) -> PyResult<()> {
        let mut st = lock(&self.inner)?;
        let tb = &mut st.board.title_block;
        match key {
            "title" => tb.title = value,
            "date" => tb.date = value,
            "revision" => tb.revision = value,
            "company" => tb.company = value,
            _ => return Err(PyKeyError::new_err(key.to_owned())),
        }
        Ok(())
    }

    /// `TITLE_BLOCK::GetComment( idx )` — out-of-range indices read as empty,
    /// like the C++ (`comment()` bounds-checks).
    fn title_block_comment(&self, idx: i64) -> PyResult<String> {
        let st = lock(&self.inner)?;
        if idx < 0 || idx as usize >= kicad_eda::title_block::TITLE_BLOCK_COMMENT_COUNT {
            return Ok(String::new());
        }
        Ok(st.board.title_block.comment(idx as usize).to_owned())
    }

    fn title_block_set_comment(&self, idx: i64, value: String) -> PyResult<()> {
        let mut st = lock(&self.inner)?;
        if idx < 0 || idx as usize >= kicad_eda::title_block::TITLE_BLOCK_COMMENT_COUNT {
            return Ok(());
        }
        st.board.title_block.set_comment(idx as usize, value);
        Ok(())
    }

    // --- design settings (live view) ----------------------------------

    /// Integer (IU) design-setting members, by SWIG attribute name.
    fn ds_get_int(&self, name: &str) -> PyResult<i64> {
        let st = lock(&self.inner)?;
        let ds = &st.board.design_settings;
        Ok(match name {
            "m_SolderMaskExpansion" => ds.solder_mask_expansion as i64,
            "m_SolderMaskMinWidth" => ds.solder_mask_min_width as i64,
            "m_SolderMaskToCopperClearance" => ds.solder_mask_to_copper_clearance as i64,
            "m_SolderPasteMargin" => ds.solder_paste_margin as i64,
            "board_thickness" => ds.board_thickness as i64,
            _ => return Err(PyKeyError::new_err(name.to_owned())),
        })
    }

    fn ds_set_int(&self, name: &str, value: i64) -> PyResult<()> {
        let v = i32::try_from(value).map_err(|_| {
            PyValueError::new_err(format!("{name} = {value} is outside the 32-bit IU range"))
        })?;
        let mut st = lock(&self.inner)?;
        {
            let ds = &mut st.board.design_settings;
            match name {
                "m_SolderMaskExpansion" => ds.solder_mask_expansion = v,
                "m_SolderMaskMinWidth" => ds.solder_mask_min_width = v,
                "m_SolderMaskToCopperClearance" => ds.solder_mask_to_copper_clearance = v,
                "m_SolderPasteMargin" => ds.solder_paste_margin = v,
                "board_thickness" => ds.board_thickness = v,
                _ => return Err(PyKeyError::new_err(name.to_owned())),
            }
        }
        st.mark_modified();
        Ok(())
    }

    fn ds_get_float(&self, name: &str) -> PyResult<f64> {
        let st = lock(&self.inner)?;
        match name {
            "m_SolderPasteMarginRatio" => Ok(st.board.design_settings.solder_paste_margin_ratio),
            _ => Err(PyKeyError::new_err(name.to_owned())),
        }
    }

    fn ds_set_float(&self, name: &str, value: f64) -> PyResult<()> {
        let mut st = lock(&self.inner)?;
        match name {
            "m_SolderPasteMarginRatio" => st.board.design_settings.solder_paste_margin_ratio = value,
            _ => return Err(PyKeyError::new_err(name.to_owned())),
        }
        st.mark_modified();
        Ok(())
    }

    fn aux_origin(&self) -> PyResult<(i32, i32)> {
        let st = lock(&self.inner)?;
        let o = st.board.design_settings.aux_origin;
        Ok((o.x, o.y))
    }

    fn set_aux_origin(&self, x: i32, y: i32) -> PyResult<()> {
        let mut st = lock(&self.inner)?;
        st.board.design_settings.aux_origin = Vector2I::new(x, y);
        st.mark_modified();
        Ok(())
    }

    fn grid_origin(&self) -> PyResult<(i32, i32)> {
        let st = lock(&self.inner)?;
        let o = st.board.design_settings.grid_origin;
        Ok((o.x, o.y))
    }

    // --- structure -------------------------------------------------------

    /// `BOARD::Remove( footprint )`: the wrapper (and its pads/fields)
    /// becomes invalid; later access raises `ReferenceError`.
    fn remove_footprint(&self, fp: &PyFootprint) -> PyResult<bool> {
        let owner = fp.owner_snapshot()?;
        match owner {
            FpOwner::Board { board, id } if Arc::ptr_eq(&board, &self.inner) => {
                let removed = lock(&self.inner)?.remove_footprint(id);
                if removed {
                    fp.mark_removed()?;
                }
                Ok(removed)
            }
            _ => Ok(false),
        }
    }

    /// `BOARD::Add( footprint )` for a detached footprint (e.g. from
    /// `Duplicate()`): the board takes ownership and the same Python wrapper
    /// now refers to the board item.
    fn add_footprint(&self, fp: &PyFootprint) -> PyResult<()> {
        match fp.owner_snapshot()? {
            FpOwner::Detached { fp: cell, .. } => {
                let copy = crate::state::lock_plain(&cell)?.clone();
                let id = lock(&self.inner)?.add_footprint(copy);
                fp.rebind(FpOwner::Board { board: self.inner.clone(), id })
            }
            FpOwner::Board { .. } => Err(PyValueError::new_err(
                "footprint already belongs to a BOARD; Remove() it or Duplicate() it first",
            )),
            FpOwner::Removed => Err(deleted("FOOTPRINT")),
        }
    }

    /// `BOARD::BuildConnectivity` — runs the kicad-connectivity build and
    /// caches the unconnected-item counts until the next mutation.
    fn build_connectivity(&self, py: Python<'_>) -> PyResult<()> {
        let inner = self.inner.clone();
        py.allow_threads(move || -> PyResult<()> {
            let mut st = lock(&inner)?;
            let summary = {
                let data = kicad_connectivity::connectivity_data::ConnectivityData::build(&st.board);
                ConnectivitySummary {
                    unconnected_all: data.unconnected_count(false),
                    unconnected_visible: data.unconnected_count(true),
                }
            };
            st.connectivity = Some(summary);
            Ok(())
        })
    }

    /// Cached `GetUnconnectedCount( visibleOnly )`; `None` if connectivity
    /// has not been built since the last mutation.
    fn unconnected_count(&self, visible_only: bool) -> PyResult<Option<usize>> {
        let st = lock(&self.inner)?;
        Ok(st
            .connectivity
            .map(|c| if visible_only { c.unconnected_visible } else { c.unconnected_all }))
    }

    /// `ZONE_FILLER( board ).Fill( zones, check )` with the real Rust filler.
    /// Rule areas are skipped like the C++ filler.
    fn fill_zones(&self, py: Python<'_>, zones: Vec<PyRef<'_, PyZone>>, check: bool) -> PyResult<bool> {
        let mut ids = Vec::with_capacity(zones.len());
        for z in &zones {
            if !Arc::ptr_eq(&z.board, &self.inner) {
                return Err(PyValueError::new_err("ZONE_FILLER.Fill() got a ZONE from another BOARD"));
            }
            ids.push(z.id);
        }
        let inner = self.inner.clone();
        py.allow_threads(move || -> PyResult<bool> {
            let mut st = lock(&inner)?;
            let mut idx = Vec::with_capacity(ids.len());
            for id in ids {
                idx.push(st.zone_index(id).ok_or_else(|| deleted("ZONE"))?);
            }
            let project = st.project_json.clone();
            let dru = st.dru_text.clone();
            let prepared = kicad_drc::board_adapter::prepare_drc(&st.board, project.as_ref(), dru.as_deref(), true)
                .map_err(|errs| PyValueError::new_err(format!("zone fill: design rules could not be prepared: {}", errs.join("; "))))?;
            let snapshot = prepared.snapshot.clone();
            // NOTE(kicad parity): KiCad 9.0.2 has no iterative refill pass
            // (ADVANCED_CFG::m_ZoneFillIterativeRefill is a later addition).
            let options = kicad_zone_filler::zone_filler::FillOptions { iterative_refill: false };
            let result = {
                let mut filler = kicad_zone_filler::ZoneFiller::new(&mut st.board, &prepared.engine, snapshot, options);
                filler.fill(&idx, check)
            };
            st.mark_modified();
            Ok(result)
        })
    }

    /// Serialize the board (`PCB_IO_KICAD_SEXPR::SaveBoard`).
    fn save(&self, py: Python<'_>, path: String) -> PyResult<()> {
        let inner = self.inner.clone();
        py.allow_threads(move || -> PyResult<()> {
            let text = {
                let st = lock(&inner)?;
                kicad_pcb::pcb_io_kicad_sexpr::save_board_to_string(&st.board)
            };
            std::fs::write(&path, text).map_err(|e| PyIOError::new_err(format!("Failed to save '{path}': {e}")))
        })
    }

    // --- project ---------------------------------------------------------

    fn has_project(&self) -> PyResult<bool> {
        Ok(lock(&self.inner)?.board.project.is_some())
    }

    fn project_file(&self) -> PyResult<Option<String>> {
        Ok(lock(&self.inner)?.project_file.clone())
    }

    fn project_text_vars(&self) -> PyResult<Vec<(String, String)>> {
        let st = lock(&self.inner)?;
        Ok(st
            .board
            .project
            .as_ref()
            .map(|p| p.text_vars.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default())
    }
}

/// `ZONE` (native half).
#[pyclass(frozen, module = "pcbnew._pcbnew_rs", name = "Zone")]
pub struct PyZone {
    pub board: SharedBoard,
    pub id: u64,
}

impl PyZone {
    fn with<R>(&self, f: impl FnOnce(&kicad_pcb::zone::Zone, &Board) -> R) -> PyResult<R> {
        let st = lock(&self.board)?;
        let i = st.zone_index(self.id).ok_or_else(|| deleted("ZONE"))?;
        Ok(f(&st.board.zones[i], &st.board))
    }
}

#[pymethods]
impl PyZone {
    fn identity(&self) -> (usize, u64) {
        (Arc::as_ptr(&self.board) as usize, self.id)
    }

    fn board(&self) -> PyBoard {
        PyBoard::from_shared(self.board.clone())
    }

    fn net_code(&self) -> PyResult<i32> {
        self.with(|z, _| z.connected.net_code)
    }

    fn net_name(&self) -> PyResult<String> {
        self.with(|z, b| {
            b.net_info
                .net_by_code(z.connected.net_code)
                .map(|n| n.net_name.clone())
                .unwrap_or_default()
        })
    }

    fn zone_name(&self) -> PyResult<String> {
        self.with(|z, _| z.zone_name.clone())
    }

    fn layers(&self) -> PyResult<Vec<i32>> {
        self.with(|z, _| z.layer_set.iter().map(|l| l as i32).collect())
    }

    fn is_rule_area(&self) -> PyResult<bool> {
        self.with(|z, _| z.is_rule_area)
    }

    fn is_filled(&self) -> PyResult<bool> {
        self.with(|z, _| z.is_filled)
    }

    fn priority(&self) -> PyResult<u32> {
        self.with(|z, _| z.priority)
    }

    /// Total filled area over all layers, in IU² (for fill verification).
    fn filled_area(&self) -> PyResult<f64> {
        self.with(|z, _| z.filled_polys_list.values().map(|polys| polys.area()).sum())
    }

    /// Number of filled outlines on `layer`.
    fn filled_outline_count(&self, layer: i32) -> PyResult<usize> {
        let l = layer_from_i32(layer)?;
        self.with(|z, _| z.filled_polys_list.get(&l).map(|polys| polys.outline_count() as usize).unwrap_or(0))
    }

    /// Drop the fill on every layer (`ZONE::UnFill`), mainly for tests that
    /// must prove a refill really recomputed the copper.
    fn unfill(&self) -> PyResult<()> {
        let mut st = lock(&self.board)?;
        let i = st.zone_index(self.id).ok_or_else(|| deleted("ZONE"))?;
        {
            let z = &mut st.board.zones[i];
            z.filled_polys_list.clear();
            z.fill_flags = kicad_pcb::lset::Lset::new();
            z.is_filled = false;
        }
        st.mark_modified();
        Ok(())
    }
}

/// Resolve a Python-supplied output path against the board directory, the
/// way `EnsureFileDirectoryExists( dir, boardFilename )` treats relative
/// plot directories.
pub fn resolve_against_board(board_file: &str, dir: &str) -> PathBuf {
    let p = PathBuf::from(dir);
    if p.is_absolute() {
        return p;
    }
    let base = Path::new(board_file)
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    base.join(p)
}

pub fn type_error(expected: &str) -> PyErr {
    PyTypeError::new_err(format!("expected {expected}"))
}
