//! `EXCELLON_WRITER` (drill files + Gerber drill maps) and `IPC356D_WRITER`.

use std::path::Path;
use std::sync::Mutex;

use kicad_fab::drill_map::{create_map_files_set, DrillMapFormat};
use kicad_fab::gendrill_writer_base::ZerosFmt;
use kicad_fab::{ExcellonWriter, Ipc356dWriter};
use kicad_math::vector2d::Vector2I;
use pyo3::exceptions::{PyNotImplementedError, PyValueError};
use pyo3::prelude::*;

use crate::board::PyBoard;
use crate::state::{lock, lock_plain, SharedBoard};
use crate::version::generator_version;

#[derive(Clone)]
struct ExcellonConfig {
    mirror: bool,
    minimal_header: bool,
    offset: Vector2I,
    merge_pth_npth: bool,
    metric: bool,
    zeros: ZerosFmt,
    left_digits: i32,
    right_digits: i32,
    route_oval: bool,
    map_format: i32,
}

impl Default for ExcellonConfig {
    /// `EXCELLON_WRITER::EXCELLON_WRITER` + `GENDRILL_WRITER_BASE` ctor
    /// defaults (metric, decimal, 3:3, no mirror, separate PTH/NPTH, route
    /// mode for ovals, PDF maps).
    fn default() -> Self {
        ExcellonConfig {
            mirror: false,
            minimal_header: false,
            offset: Vector2I::new(0, 0),
            merge_pth_npth: false,
            metric: true,
            zeros: ZerosFmt::Decimal,
            left_digits: 0,
            right_digits: 0,
            route_oval: true,
            map_format: 4, // PLOT_FORMAT::PDF
        }
    }
}

fn map_format_from_i32(v: i32) -> PyResult<DrillMapFormat> {
    Ok(match v {
        0 => DrillMapFormat::Hpgl,
        1 => DrillMapFormat::Gerber,
        2 => DrillMapFormat::Post,
        3 => DrillMapFormat::Dxf,
        4 => DrillMapFormat::Pdf,
        5 => DrillMapFormat::Svg,
        _ => return Err(PyValueError::new_err(format!("invalid PLOT_FORMAT {v}"))),
    })
}

/// `EXCELLON_WRITER`.
#[pyclass(frozen, module = "pcbnew._pcbnew_rs", name = "ExcellonWriter")]
pub struct PyExcellonWriter {
    board: SharedBoard,
    cfg: Mutex<ExcellonConfig>,
}

#[pymethods]
impl PyExcellonWriter {
    #[new]
    fn py_new(board: &PyBoard) -> Self {
        PyExcellonWriter { board: board.inner.clone(), cfg: Mutex::new(ExcellonConfig::default()) }
    }

    /// `SetOptions( mirror, minimalHeader, offset, merge_PTH_NPTH )`.
    fn set_options(&self, mirror: bool, minimal_header: bool, offset_x: i32, offset_y: i32, merge: bool) -> PyResult<()> {
        let mut c = lock_plain(&self.cfg)?;
        c.mirror = mirror;
        c.minimal_header = minimal_header;
        c.offset = Vector2I::new(offset_x, offset_y);
        c.merge_pth_npth = merge;
        Ok(())
    }

    /// `SetFormat( metric, zerosFmt, left, right )` (0 digits → defaults).
    fn set_format(&self, metric: bool, zeros: i32, left: i32, right: i32) -> PyResult<()> {
        let zeros = match zeros {
            0 => ZerosFmt::Decimal,
            1 => ZerosFmt::SuppressLeading,
            2 => ZerosFmt::SuppressTrailing,
            3 => ZerosFmt::KeepZeros,
            _ => return Err(PyValueError::new_err(format!("invalid ZEROS_FMT {zeros}"))),
        };
        let mut c = lock_plain(&self.cfg)?;
        c.metric = metric;
        c.zeros = zeros;
        c.left_digits = left;
        c.right_digits = right;
        Ok(())
    }

    fn set_route_mode_for_oval_holes(&self, route: bool) -> PyResult<()> {
        lock_plain(&self.cfg)?.route_oval = route;
        Ok(())
    }

    /// `SetMapFileFormat( PLOT_FORMAT )`. Only Gerber maps are implemented;
    /// other formats are rejected when a map is actually requested.
    fn set_map_file_format(&self, format: i32) -> PyResult<()> {
        map_format_from_i32(format)?;
        lock_plain(&self.cfg)?.map_format = format;
        Ok(())
    }

    fn offset(&self) -> PyResult<(i32, i32)> {
        let c = lock_plain(&self.cfg)?;
        Ok((c.offset.x, c.offset.y))
    }

    /// `CreateDrillandMapFilesSet( dir, genDrill, genMap )` →
    /// `(drill_file_failed, failed_path, maps_ok, written)`.
    ///
    /// NOTE(kicad parity): in 9.0.2 a drill file that cannot be created stops
    /// the drill loop but only clears `success` when a REPORTER was passed
    /// (`gendrill_Excellon_writer.cpp:114`); a map that cannot be written
    /// makes `CreateMapFilesSet` return false. The Python wrapper combines
    /// these the same way.
    fn create_drill_and_map_files_set(
        &self,
        py: Python<'_>,
        directory: String,
        gen_drill: bool,
        gen_map: bool,
    ) -> PyResult<(bool, Option<String>, bool, Vec<String>)> {
        let cfg = lock_plain(&self.cfg)?.clone();
        let map_format = map_format_from_i32(cfg.map_format)?;
        if gen_map && map_format != DrillMapFormat::Gerber {
            return Err(PyNotImplementedError::new_err(format!(
                "drill map format {map_format:?} is not implemented by the kicad-rs backend (use PLOT_FORMAT_GERBER)"
            )));
        }
        let board = self.board.clone();
        py.allow_threads(move || -> PyResult<(bool, Option<String>, bool, Vec<String>)> {
            let st = lock(&board)?;
            let mut writer = ExcellonWriter::new(&st.board);
            writer.set_format(cfg.metric, cfg.zeros, cfg.left_digits, cfg.right_digits);
            writer.set_options(cfg.mirror, cfg.minimal_header, cfg.offset, cfg.merge_pth_npth);
            writer.set_route_mode_for_oval_holes(cfg.route_oval);
            writer.set_generator_version(generator_version());

            let dir = Path::new(&directory);
            let mut written = Vec::new();
            let mut drill_failed = false;
            let mut failed_path = None;
            let mut maps_ok = true;

            if gen_drill {
                for f in writer.create_drill_files() {
                    let path = dir.join(&f.filename);
                    if std::fs::write(&path, f.contents.as_bytes()).is_err() {
                        drill_failed = true;
                        failed_path = Some(path.to_string_lossy().into_owned());
                        break;
                    }
                    written.push(path.to_string_lossy().into_owned());
                }
            }

            if gen_map {
                let maps = create_map_files_set(writer.base_mut(), map_format, &generator_version())
                    .map_err(|e| PyValueError::new_err(e.to_string()))?;
                for m in maps {
                    let path = dir.join(&m.filename);
                    if std::fs::write(&path, &m.bytes).is_err() {
                        maps_ok = false;
                        failed_path.get_or_insert_with(|| path.to_string_lossy().into_owned());
                        break;
                    }
                    written.push(path.to_string_lossy().into_owned());
                }
            }

            Ok((drill_failed, failed_path, maps_ok, written))
        })
    }
}

/// `IPC356D_WRITER( board ).Write( filename )` → false if the file cannot be
/// created, like the C++.
#[pyfunction]
pub fn write_ipc356d(py: Python<'_>, board: &PyBoard, path: String) -> PyResult<bool> {
    let board = board.inner.clone();
    py.allow_threads(move || -> PyResult<bool> {
        let text = {
            let st = lock(&board)?;
            Ipc356dWriter::new(&st.board).write()
        };
        Ok(std::fs::write(&path, text).is_ok())
    })
}
