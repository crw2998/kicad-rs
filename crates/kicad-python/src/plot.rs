//! `PCB_PLOT_PARAMS` and `PLOT_CONTROLLER` (`pcbplot.cpp:387`, KiCad 9.0.2).
//!
//! The controller owns its own `PCB_PLOT_PARAMS` (default-constructed, not
//! the board's saved plot settings) and `GetPlotOptions()` hands out a live
//! view of it, exactly like the C++ reference return.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::pcb_plot_params::{DrillMarks, PcbPlotParams, PlotFormat};
use kicad_pcb_plot::any_plotter::AnyPlotter;
use kicad_pcb_plot::pcb_plotter::build_plot_file_name;
use kicad_pcb_plot::pcbplot::gerber_protel_extension;
use kicad_pcb_plot::plot_board_layers::{
    plot_board_layers, plot_interactive_layer, plot_one_board_layer, start_plot_board, PlotSheetInfo,
};
use kicad_pcb_plot::ColorSettings;
use kicad_plot::Plotter;
use pyo3::exceptions::{PyIOError, PyKeyError, PyNotImplementedError, PyValueError};
use pyo3::prelude::*;

use crate::board::{layer_from_i32, resolve_against_board, PyBoard};
use crate::state::{lock, lock_plain, SharedBoard};
use crate::version::generator_version;

/// `PLOT_FORMAT` integer (9.0.2 SWIG values) → Rust format.
pub fn plot_format_from_i32(v: i32) -> PyResult<PlotFormat> {
    Ok(match v {
        0 => PlotFormat::Hpgl,
        1 => PlotFormat::Gerber,
        2 => PlotFormat::Post,
        3 => PlotFormat::Dxf,
        4 => PlotFormat::Pdf,
        5 => PlotFormat::Svg,
        _ => return Err(PyValueError::new_err(format!("invalid PLOT_FORMAT {v}"))),
    })
}

fn plot_format_to_i32(f: PlotFormat) -> i32 {
    match f {
        PlotFormat::Undefined => -1,
        PlotFormat::Hpgl => 0,
        PlotFormat::Gerber => 1,
        PlotFormat::Post => 2,
        PlotFormat::Dxf => 3,
        PlotFormat::Pdf => 4,
        PlotFormat::Svg => 5,
        PlotFormat::Png => 6,
    }
}

/// `GetDefaultPlotExtension( PLOT_FORMAT )`.
fn default_plot_extension(f: PlotFormat) -> &'static str {
    match f {
        PlotFormat::Hpgl => "plt",
        PlotFormat::Gerber => "gbr",
        PlotFormat::Post => "ps",
        PlotFormat::Dxf => "dxf",
        PlotFormat::Pdf => "pdf",
        PlotFormat::Svg => "svg",
        PlotFormat::Png => "png",
        PlotFormat::Undefined => "",
    }
}

/// `PCB_PLOT_PARAMS` — either the controller's live options or a standalone
/// instance created from Python.
#[pyclass(frozen, module = "pcbnew._pcbnew_rs", name = "PlotParams")]
pub struct PyPlotParams {
    pub inner: Arc<Mutex<PcbPlotParams>>,
}

#[pymethods]
impl PyPlotParams {
    #[new]
    fn py_new() -> Self {
        PyPlotParams { inner: Arc::new(Mutex::new(PcbPlotParams::default())) }
    }

    fn identity(&self) -> usize {
        Arc::as_ptr(&self.inner) as usize
    }

    /// Boolean members by their `Set*`/`Get*` stem.
    fn get_bool(&self, name: &str) -> PyResult<bool> {
        let o = lock_plain(&self.inner)?;
        Ok(match name {
            "PlotFrameRef" => o.plot_drawing_sheet,
            "AutoScale" => o.auto_scale,
            "Mirror" => o.mirror,
            "UseGerberProtelExtensions" => o.use_gerber_protel_extensions,
            "UseGerberX2format" => o.use_gerber_x2_format,
            "IncludeGerberNetlistInfo" => o.include_gerber_netlist_info,
            "CreateGerberJobFile" => o.create_gerber_job_file,
            "DisableGerberMacros" => o.gerber_disable_apert_macros,
            "UseAuxOrigin" => o.use_aux_origin,
            "SubtractMaskFromSilk" => o.subtract_mask_from_silk,
            "PlotReference" => o.plot_reference,
            "PlotValue" => o.plot_value,
            "PlotFPText" => o.plot_fp_text,
            "Negative" => o.negative,
            "SkipPlotNPTH_Pads" => o.skip_npth_pads,
            "SketchPadsOnFabLayers" => o.sketch_pads_on_fab_layers,
            "PlotPadNumbers" => o.plot_pad_numbers,
            "HideDNPFPsOnFabLayers" => o.hide_dnp_fps_on_fab_layers,
            "SketchDNPFPsOnFabLayers" => o.sketch_dnp_fps_on_fab_layers,
            "CrossoutDNPFPsOnFabLayers" => o.crossout_dnp_fps_on_fab_layers,
            "BlackAndWhite" => o.black_and_white,
            "DXFPlotPolygonMode" => o.dxf_polygon_mode,
            "A4Output" => o.a4_output,
            _ => return Err(PyKeyError::new_err(name.to_owned())),
        })
    }

    fn set_bool(&self, name: &str, v: bool) -> PyResult<()> {
        let mut o = lock_plain(&self.inner)?;
        match name {
            "PlotFrameRef" => o.plot_drawing_sheet = v,
            "AutoScale" => o.auto_scale = v,
            "Mirror" => o.mirror = v,
            "UseGerberProtelExtensions" => o.use_gerber_protel_extensions = v,
            "UseGerberX2format" => o.use_gerber_x2_format = v,
            "IncludeGerberNetlistInfo" => o.include_gerber_netlist_info = v,
            "CreateGerberJobFile" => o.create_gerber_job_file = v,
            "DisableGerberMacros" => o.gerber_disable_apert_macros = v,
            "UseAuxOrigin" => o.use_aux_origin = v,
            "SubtractMaskFromSilk" => o.subtract_mask_from_silk = v,
            "PlotReference" => o.plot_reference = v,
            "PlotValue" => o.plot_value = v,
            "PlotFPText" => o.plot_fp_text = v,
            "Negative" => o.negative = v,
            "SkipPlotNPTH_Pads" => o.skip_npth_pads = v,
            "SketchPadsOnFabLayers" => o.sketch_pads_on_fab_layers = v,
            "PlotPadNumbers" => o.plot_pad_numbers = v,
            "HideDNPFPsOnFabLayers" => o.hide_dnp_fps_on_fab_layers = v,
            "SketchDNPFPsOnFabLayers" => o.sketch_dnp_fps_on_fab_layers = v,
            "CrossoutDNPFPsOnFabLayers" => o.crossout_dnp_fps_on_fab_layers = v,
            "BlackAndWhite" => o.black_and_white = v,
            "DXFPlotPolygonMode" => o.dxf_polygon_mode = v,
            "A4Output" => o.a4_output = v,
            _ => return Err(PyKeyError::new_err(name.to_owned())),
        }
        Ok(())
    }

    fn output_directory(&self) -> PyResult<String> {
        Ok(lock_plain(&self.inner)?.output_directory.clone())
    }

    fn set_output_directory(&self, dir: String) -> PyResult<()> {
        lock_plain(&self.inner)?.output_directory = dir;
        Ok(())
    }

    fn sketch_pad_line_width(&self) -> PyResult<i32> {
        Ok(lock_plain(&self.inner)?.sketch_pad_line_width)
    }

    fn set_sketch_pad_line_width(&self, w: i32) -> PyResult<()> {
        lock_plain(&self.inner)?.sketch_pad_line_width = w;
        Ok(())
    }

    fn scale(&self) -> PyResult<f64> {
        Ok(lock_plain(&self.inner)?.scale)
    }

    fn set_scale(&self, v: f64) -> PyResult<()> {
        lock_plain(&self.inner)?.scale = v;
        Ok(())
    }

    fn drill_marks(&self) -> PyResult<i32> {
        Ok(lock_plain(&self.inner)?.drill_marks as i32)
    }

    fn set_drill_marks(&self, v: i32) -> PyResult<()> {
        let marks = DrillMarks::from_i32(v)
            .ok_or_else(|| PyValueError::new_err(format!("invalid DRILL_MARKS {v}")))?;
        lock_plain(&self.inner)?.drill_marks = marks;
        Ok(())
    }

    fn format(&self) -> PyResult<i32> {
        Ok(plot_format_to_i32(lock_plain(&self.inner)?.format))
    }

    fn set_format(&self, v: i32) -> PyResult<()> {
        lock_plain(&self.inner)?.format = plot_format_from_i32(v)?;
        Ok(())
    }

    fn gerber_precision(&self) -> PyResult<i32> {
        Ok(lock_plain(&self.inner)?.gerber_precision)
    }

    /// `SetGerberPrecision` (5 or 6; anything else becomes 6).
    fn set_gerber_precision(&self, v: i32) -> PyResult<()> {
        lock_plain(&self.inner)?.set_gerber_precision(v);
        Ok(())
    }

    fn svg_precision(&self) -> PyResult<u32> {
        Ok(lock_plain(&self.inner)?.svg_precision)
    }

    fn set_svg_precision(&self, v: u32) -> PyResult<()> {
        lock_plain(&self.inner)?.set_svg_precision(v);
        Ok(())
    }

    fn width_adjust(&self) -> PyResult<f64> {
        Ok(lock_plain(&self.inner)?.width_adjust)
    }

    fn set_width_adjust(&self, v: f64) -> PyResult<()> {
        lock_plain(&self.inner)?.width_adjust = v;
        Ok(())
    }
}

struct ControllerState {
    layer: i32,
    plotter: Option<AnyPlotter>,
    plot_file: Option<PathBuf>,
}

/// `PLOT_CONTROLLER`.
#[pyclass(frozen, module = "pcbnew._pcbnew_rs", name = "PlotController")]
pub struct PyPlotController {
    board: SharedBoard,
    opts: Arc<Mutex<PcbPlotParams>>,
    state: Mutex<ControllerState>,
}

/// `ClosePlot` body: end the plot and write it (no-op without a plot).
fn close_plot_locked(state: &mut ControllerState) -> PyResult<()> {
    if let Some(mut plotter) = state.plotter.take() {
        plotter.end_plot();
        let bytes = plotter.into_output();
        if let Some(path) = state.plot_file.as_ref() {
            std::fs::write(path, bytes).map_err(|e| {
                PyIOError::new_err(format!("Failed to write plot file '{}': {e}", path.display()))
            })?;
        }
    }
    Ok(())
}

impl Drop for PyPlotController {
    /// `~PLOT_CONTROLLER()` calls `ClosePlot()`.
    fn drop(&mut self) {
        if let Ok(mut st) = self.state.lock() {
            let _ = close_plot_locked(&mut st);
        }
    }
}

#[pymethods]
impl PyPlotController {
    #[new]
    fn py_new(board: &PyBoard) -> Self {
        PyPlotController {
            board: board.inner.clone(),
            opts: Arc::new(Mutex::new(PcbPlotParams::default())),
            state: Mutex::new(ControllerState { layer: -1, plotter: None, plot_file: None }),
        }
    }

    fn board(&self) -> PyBoard {
        PyBoard::from_shared(self.board.clone())
    }

    /// `GetPlotOptions()` — a live view of the controller's options.
    fn plot_options(&self) -> PyPlotParams {
        PyPlotParams { inner: self.opts.clone() }
    }

    fn set_layer(&self, layer: i32) -> PyResult<()> {
        lock_plain(&self.state)?.layer = layer;
        Ok(())
    }

    fn layer(&self) -> PyResult<i32> {
        Ok(lock_plain(&self.state)?.layer)
    }

    fn is_plot_open(&self) -> PyResult<bool> {
        Ok(lock_plain(&self.state)?.plotter.is_some())
    }

    fn plot_file_name(&self) -> PyResult<String> {
        Ok(lock_plain(&self.state)?
            .plot_file
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default())
    }

    /// `OpenPlotfile( suffix, format, sheetName, sheetPath )`.
    #[pyo3(signature = (suffix, format, sheet_name = String::new(), sheet_path = String::new()))]
    fn open_plotfile(
        &self,
        py: Python<'_>,
        suffix: String,
        format: i32,
        sheet_name: String,
        sheet_path: String,
    ) -> PyResult<bool> {
        let fmt = plot_format_from_i32(format)?;
        if fmt == PlotFormat::Hpgl {
            return Err(PyNotImplementedError::new_err(
                "HPGL plotting is not implemented by the kicad-rs backend",
            ));
        }

        let board = self.board.clone();
        let opts_cell = self.opts.clone();
        py.allow_threads(move || -> PyResult<bool> {
            let mut st = lock_plain(&self.state)?;
            let mut opts = lock_plain(&opts_cell)?;

            // Save the current format (StartPlot dispatches on it).
            opts.format = fmt;

            // Ensure that the previous plot is closed
            close_plot_locked(&mut st)?;

            let bs = lock(&board)?;
            let board_ref = &bs.board;

            let output_dir_name = kicad_pcb_plot::text_resolver::expand_text_vars(
                &opts.output_directory,
                &|token: &str, depth: i32| kicad_pcb_plot::text_resolver::board_resolve_text_var(board_ref, token, depth),
                0,
            );
            let output_dir = resolve_against_board(&board_ref.file_name, &output_dir_name);

            // EnsureFileDirectoryExists
            if std::fs::create_dir_all(&output_dir).is_err() {
                return Ok(false);
            }

            let layer = layer_from_i32(st.layer).ok();
            let mut file_ext = default_plot_extension(fmt).to_owned();

            if fmt == PlotFormat::Gerber && opts.use_gerber_protel_extensions {
                if let Some(l) = layer {
                    file_ext = gerber_protel_extension(l);
                }
            }

            let base = std::path::Path::new(&board_ref.file_name)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let (full_path, _) =
                build_plot_file_name(&base, &output_dir.to_string_lossy(), &suffix, &file_ext);

            // The C++ opens the output file here; failing to create it makes
            // OpenPlotfile() return false.
            if std::fs::File::create(&full_path).is_err() {
                return Ok(false);
            }

            let layer_name = layer.map(|l| board_ref.layer_name(l)).unwrap_or_default();
            let info = PlotSheetInfo {
                layer_name,
                sheet_name,
                sheet_path,
                page_name: "1".to_owned(),
                page_number: String::new(),
                page_count: 1,
            };
            let colors = ColorSettings::default_theme();

            let plotter = start_plot_board(
                board_ref,
                &opts,
                layer.unwrap_or(PcbLayerId::FCu),
                &full_path,
                &info,
                &colors,
                &generator_version(),
            );

            match plotter {
                Some(mut p) => {
                    if layer.is_none() {
                        // UNDEFINED_LAYER: StartPlotBoard stores it verbatim.
                        p.state_mut().layer = st.layer;
                    }
                    st.plotter = Some(p);
                    st.plot_file = Some(PathBuf::from(full_path));
                    Ok(true)
                }
                None => {
                    st.plot_file = None;
                    Ok(false)
                }
            }
        })
    }

    /// `PlotLayer()` → `PlotOneBoardLayer( layer, primary )` +
    /// `PlotInteractiveLayer`. False when no plot is open.
    fn plot_layer(&self, py: Python<'_>) -> PyResult<bool> {
        let board = self.board.clone();
        let opts_cell = self.opts.clone();
        py.allow_threads(move || -> PyResult<bool> {
            let mut st = lock_plain(&self.state)?;
            let layer = st.layer;
            let Some(plotter) = st.plotter.as_mut() else {
                return Ok(false);
            };
            let layer = layer_from_i32(layer)?;
            let opts = lock_plain(&opts_cell)?.clone();
            let bs = lock(&board)?;
            let colors = ColorSettings::default_theme();
            plot_one_board_layer(&bs.board, plotter, layer, &opts, &colors, true);
            plot_interactive_layer(&bs.board, plotter, &opts);
            Ok(true)
        })
    }

    /// `PlotLayers( LSEQ )` → `PlotBoardLayers` + `PlotInteractiveLayer`.
    fn plot_layers(&self, py: Python<'_>, layers: Vec<i32>) -> PyResult<bool> {
        let seq = layers
            .into_iter()
            .map(layer_from_i32)
            .collect::<PyResult<Vec<PcbLayerId>>>()?;
        let board = self.board.clone();
        let opts_cell = self.opts.clone();
        py.allow_threads(move || -> PyResult<bool> {
            let mut st = lock_plain(&self.state)?;
            let Some(plotter) = st.plotter.as_mut() else {
                return Ok(false);
            };
            let opts = lock_plain(&opts_cell)?.clone();
            let bs = lock(&board)?;
            let colors = ColorSettings::default_theme();
            plot_board_layers(&bs.board, plotter, &seq, &opts, &colors);
            plot_interactive_layer(&bs.board, plotter, &opts);
            Ok(true)
        })
    }

    /// `ClosePlot()`: finish and write the open plot file.
    fn close_plot(&self, py: Python<'_>) -> PyResult<()> {
        py.allow_threads(|| -> PyResult<()> {
            let mut st = lock_plain(&self.state)?;
            close_plot_locked(&mut st)
        })
    }

    /// `SetColorMode` (no-op without an open plot, like the C++).
    fn set_color_mode(&self, color: bool) -> PyResult<()> {
        let mut st = lock_plain(&self.state)?;
        if let Some(p) = st.plotter.as_mut() {
            p.state_mut().color_mode = color;
        }
        Ok(())
    }

    fn color_mode(&self) -> PyResult<bool> {
        let st = lock_plain(&self.state)?;
        Ok(st.plotter.as_ref().map(|p| p.state().color_mode).unwrap_or(false))
    }
}
