//! Port of `pcbnew/pcb_plotter.cpp` (`PCB_PLOTTER`): the per-layer plot
//! orchestration used by `kicad-cli pcb export svg/pdf/dxf/ps/gerber`, plus
//! the multi-file Gerber export loop of
//! `PCBNEW_JOBS_HANDLER::JobExportGerbers` (`pcbnew_jobs_handler.cpp:1451`).
//!
//! Plotters write in-memory; each produced file is returned as a
//! [`PlotOutput`].  `plot_to_files` convenience writers persist them.

use std::path::Path;

use kicad_pcb::board::Board;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pcb_plot_params::{DrillMarks, PcbPlotParams, PlotFormat as PcbPlotFormat};
use kicad_plot::plotter::get_default_plot_extension;
use kicad_plot::types::PlotFormat;
use kicad_plot::Plotter;

use crate::any_plotter::AnyPlotter;
use crate::color_settings::ColorSettings;
use crate::pcbplot::gerber_protel_extension;
use crate::plot_board_layers::{
    compute_board_bounding_box, plot_board_layers, plot_interactive_layer,
    start_plot_board, PlotSheetInfo,
};

/// One produced plot file.
#[derive(Debug, Clone)]
pub struct PlotOutput {
    /// Full path (directory + file name) the file would be written to.
    pub path: String,
    /// File name only.
    pub file_name: String,
    /// The plotted layer (primary layer of the plot sequence), when
    /// applicable.
    pub layer: Option<PcbLayerId>,
    pub bytes: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum PlotError {
    #[error("no layers selected for plotting")]
    NoLayers,
    #[error("failed to create plotter (unsupported format?)")]
    PlotterCreation,
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

/// `PCB_PLOTTER` (`pcb_plotter.h:36`).
pub struct PcbPlotter<'a> {
    pub board: &'a Board,
    pub plot_opts: PcbPlotParams,
    pub colors: ColorSettings,
    /// `GetBuildVersion()` string used in Gerber X2 headers.
    pub generator_version: String,
}

/// `PCB_PLOTTER::BuildPlotFileName` (`pcb_plotter.cpp:352`).
///
/// `base_name` is the board file base name (no path / extension).
pub fn build_plot_file_name(base_name: &str, output_dir: &str, suffix: &str, extension: &str) -> (String, String) {
    // remove leading and trailing spaces; replace illegal chars (wxFileName
    // forbidden chars for DOS paths plus '%' and '.') with '_'
    let mut suffix = suffix.trim().to_owned();

    // wxFileName::GetForbiddenChars( wxPATH_DOS ): \/:*?"<>|
    const BADCHARS: &[char] = &['\\', '/', ':', '*', '?', '"', '<', '>', '|', '%', '.'];

    for ch in BADCHARS {
        suffix = suffix.replace(*ch, "_");
    }

    let name = if suffix.is_empty() {
        format!("{base_name}.{extension}")
    } else {
        format!("{base_name}-{suffix}.{extension}")
    };

    let path = if output_dir.is_empty() {
        name.clone()
    } else if output_dir.ends_with('/') || output_dir.ends_with('\\') {
        format!("{output_dir}{name}")
    } else {
        format!("{output_dir}/{name}")
    };

    (path, name)
}

/// Board file base name (no directory, no extension).
fn board_base_name(board: &Board) -> String {
    let full = board.file_name.rsplit(['/', '\\']).next().unwrap_or("");
    match full.rfind('.') {
        Some(idx) => full[..idx].to_owned(),
        None => full.to_owned(),
    }
}

impl<'a> PcbPlotter<'a> {
    pub fn new(board: &'a Board, plot_opts: &PcbPlotParams) -> Self {
        PcbPlotter {
            board,
            plot_opts: plot_opts.clone(),
            colors: ColorSettings::default_theme(),
            generator_version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }

    /// `PCB_PLOTTER::copperLayerShouldBeSkipped` (`pcb_plotter.cpp:346`).
    fn copper_layer_should_be_skipped(&self, layer: PcbLayerId) -> bool {
        let mask = Lset::all_cu() & !self.board.enabled_layers();
        mask.test(layer)
    }

    /// `PCB_PLOTTER::getPlotSequence` (`pcb_plotter.cpp:384`).
    fn get_plot_sequence(
        layer_to_plot: PcbLayerId,
        plot_with_all_layers_seq: &[PcbLayerId],
    ) -> Vec<PcbLayerId> {
        let mut plot_sequence = vec![layer_to_plot];

        for layer in plot_with_all_layers_seq {
            if plot_sequence.contains(layer) {
                continue;
            }

            plot_sequence.push(*layer);
        }

        plot_sequence
    }

    /// `PCB_PLOTTER::Plot` (`pcb_plotter.cpp:67`).
    ///
    /// `output_path` is either a directory (multi-file mode) or the full
    /// output file path when `output_path_is_single`.
    #[allow(clippy::too_many_arguments)]
    pub fn plot(
        &mut self,
        output_path: &str,
        layers_to_plot: &[PcbLayerId],
        common_layers: &[PcbLayerId],
        use_gerber_file_extensions: bool,
        output_path_is_single: bool,
        layer_name_override: Option<String>,
        sheet_name: Option<String>,
        sheet_path: Option<String>,
    ) -> Result<Vec<PlotOutput>, PlotError> {
        if layers_to_plot.is_empty() {
            return Err(PlotError::NoLayers);
        }

        // SVG fit-page-to-board: replace page size and aux origin with the
        // board bounding box (board outline preferred).
        let mut board_storage: Option<Board> = None;

        if self.plot_opts.format == PcbPlotFormat::Svg && self.plot_opts.svg_fit_page_to_board {
            const IU_PER_MILS: f64 = 25400.0;
            let mut bbox = compute_board_bounding_box(self.board);

            let mut outlines = kicad_math::shape_poly_set::ShapePolySet::new();
            if kicad_zone_filler::board_outline::board_polygon_outlines(self.board, &mut outlines)
                && outlines.outline_count() > 0
            {
                bbox = outlines.bbox(0);
            }

            let mut board = self.board.clone();
            board
                .page_settings
                .set_width_mils(bbox.get_width() as f64 / IU_PER_MILS);
            board
                .page_settings
                .set_height_mils(bbox.get_height() as f64 / IU_PER_MILS);
            self.plot_opts.use_aux_origin = true;
            board.design_settings.aux_origin = bbox.get_origin();
            board_storage = Some(board);
        }

        let board: &Board = board_storage.as_ref().unwrap_or(self.board);

        // To reuse logic, in single plot mode, kick extra layers from the
        // main list to commonLayers.
        let is_pdf_multi_page =
            self.plot_opts.format == PcbPlotFormat::Pdf && self.plot_opts.pdf_single;

        let (layers_to_plot, common_layers): (Vec<PcbLayerId>, Vec<PcbLayerId>) =
            if output_path_is_single
                && !self.plot_opts.dxf_export_as_multi_layered_file
                && !is_pdf_multi_page
            {
                let first = vec![layers_to_plot[0]];
                let rest = layers_to_plot[1..].to_vec();
                (first, rest)
            } else {
                (layers_to_plot.to_vec(), common_layers.to_vec())
            };

        let mut final_page_count = 0;

        for layer in &layers_to_plot {
            if self.copper_layer_should_be_skipped(*layer) {
                continue;
            }

            final_page_count += 1;
        }

        let plot_format = self.plot_opts.format;
        let mut file_ext = get_default_plot_extension(map_format(plot_format)).to_owned();
        let mut outputs: Vec<PlotOutput> = Vec::new();
        let mut plotter: Option<AnyPlotter> = None;
        let mut page_num = 1;
        let mut current_path = String::new();
        let mut current_name = String::new();
        let mut current_layer: Option<PcbLayerId> = None;

        for (i, layer) in layers_to_plot.iter().enumerate() {
            let layer = *layer;

            if self.copper_layer_should_be_skipped(layer) {
                continue;
            }

            let plot_sequence = Self::get_plot_sequence(layer, &common_layers);
            let mut layer_name = board.layer_name(layer);

            let (full_path, full_name) = if output_path_is_single {
                (
                    output_path.to_owned(),
                    output_path
                        .rsplit(['/', '\\'])
                        .next()
                        .unwrap_or(output_path)
                        .to_owned(),
                )
            } else {
                if plot_format == PcbPlotFormat::Gerber && use_gerber_file_extensions {
                    file_ext = gerber_protel_extension(layer);
                }

                let ext = if plot_format == PcbPlotFormat::Pdf && self.plot_opts.pdf_single {
                    get_default_plot_extension(PlotFormat::Pdf).to_owned()
                } else if plot_format == PcbPlotFormat::Dxf
                    && self.plot_opts.dxf_export_as_multi_layered_file
                {
                    get_default_plot_extension(PlotFormat::Dxf).to_owned()
                } else {
                    file_ext.clone()
                };

                if (plot_format == PcbPlotFormat::Pdf && self.plot_opts.pdf_single)
                    || (plot_format == PcbPlotFormat::Dxf
                        && self.plot_opts.dxf_export_as_multi_layered_file)
                {
                    let base = board_base_name(board);
                    let name = format!("{base}.{ext}");
                    let path = if output_path.is_empty() {
                        name.clone()
                    } else if output_path.ends_with('/') || output_path.ends_with('\\') {
                        format!("{output_path}{name}")
                    } else {
                        format!("{output_path}/{name}")
                    };
                    (path, name)
                } else {
                    build_plot_file_name(&board_base_name(board), output_path, &layer_name, &file_ext)
                }
            };

            let open_new_file = (plot_format != PcbPlotFormat::Pdf && plot_format != PcbPlotFormat::Dxf)
                || (!self.plot_opts.pdf_single && !self.plot_opts.dxf_export_as_multi_layered_file)
                || (page_num == 1
                    && ((plot_format == PcbPlotFormat::Pdf && self.plot_opts.pdf_single)
                        || (plot_format == PcbPlotFormat::Dxf
                            && self.plot_opts.dxf_export_as_multi_layered_file)));

            if open_new_file {
                let page_number = format!("{page_num}");
                let mut page_name = layer_name.clone();
                let mut sheet_name_eff = layer_name.clone();

                if let Some(name) = &layer_name_override {
                    layer_name = name.clone();
                    page_name = name.clone();
                }

                if let Some(name) = &sheet_name {
                    sheet_name_eff = name.clone();
                }

                let info = PlotSheetInfo {
                    layer_name: layer_name.clone(),
                    sheet_name: sheet_name_eff,
                    sheet_path: sheet_path.clone().unwrap_or_default(),
                    page_name,
                    page_number,
                    page_count: final_page_count,
                };

                plotter = start_plot_board(
                    board,
                    &self.plot_opts,
                    layer,
                    &full_path,
                    &info,
                    &self.colors,
                    &self.generator_version,
                );

                current_path = full_path.clone();
                current_name = full_name.clone();
                current_layer = Some(layer);
            }

            let Some(p) = plotter.as_mut() else {
                return Err(PlotError::PlotterCreation);
            };

            p.state_mut().layer = layer as i32;

            plot_board_layers(board, p, &plot_sequence, &self.plot_opts, &self.colors);
            plot_interactive_layer(board, p, &self.plot_opts);

            if plot_format == PcbPlotFormat::Pdf
                && self.plot_opts.pdf_single
                && i != layers_to_plot.len() - 1
            {
                let page_number = format!("{}", page_num + 1);
                let mut next_i = i + 1;
                let mut next_layer = layers_to_plot[next_i];

                while self.copper_layer_should_be_skipped(next_layer)
                    && next_i < layers_to_plot.len() - 1
                {
                    next_i += 1;
                    next_layer = layers_to_plot[next_i];
                }

                let next_layer_name = board.layer_name(next_layer);

                if let Some(pdf) = p.pdf_mut() {
                    pdf.close_page();
                    pdf.start_page(&page_number, &next_layer_name, "", "");
                }

                // setupPlotterNewPDFPage
                crate::plot_board_layers::initialize_plotter(p, board, &self.plot_opts);
            }

            // last page
            if (plot_format != PcbPlotFormat::Pdf && plot_format != PcbPlotFormat::Dxf)
                || (!self.plot_opts.pdf_single && !self.plot_opts.dxf_export_as_multi_layered_file)
                || i == layers_to_plot.len() - 1
                || page_num == final_page_count
            {
                let mut done = plotter.take().unwrap_or_else(|| unreachable!());
                done.end_plot();

                outputs.push(PlotOutput {
                    path: current_path.clone(),
                    file_name: current_name.clone(),
                    layer: current_layer,
                    bytes: done.into_output(),
                });
            }

            page_num += 1;
        }

        Ok(outputs)
    }
}

fn map_format(format: PcbPlotFormat) -> PlotFormat {
    match format {
        PcbPlotFormat::Gerber => PlotFormat::Gerber,
        PcbPlotFormat::Post => PlotFormat::Post,
        PcbPlotFormat::Svg => PlotFormat::Svg,
        PcbPlotFormat::Dxf => PlotFormat::Dxf,
        PcbPlotFormat::Hpgl => PlotFormat::Hpgl,
        PcbPlotFormat::Pdf => PlotFormat::Pdf,
        PcbPlotFormat::Png => PlotFormat::Png,
        _ => PlotFormat::Png,
    }
}

/// `PCBNEW_JOBS_HANDLER::JobExportGerbers` (`pcbnew_jobs_handler.cpp:1451`):
/// the multi-file Gerber export used by `kicad-cli pcb export gerbers`.
///
/// `layers` is the requested layer sequence (already converted from the
/// `--layers` argument or defaulted to the board's enabled layers in
/// stackup-for-plotting order); `common_layers` mirrors `--common-layers`.
/// The Gerber job file (`CreateJobFile`) is NOT generated here.
pub fn plot_gerbers_job(
    board: &Board,
    plot_opts: &PcbPlotParams,
    layers: &[PcbLayerId],
    common_layers: &[PcbLayerId],
    output_path: &str,
    colors: &ColorSettings,
    generator_version: &str,
) -> Result<Vec<PlotOutput>, PlotError> {
    // Ensure layers to plot are restricted to enabled layers of the board
    let layers_to_plot = Lset::from_layers(layers) & board.enabled_layers();

    let mut outputs = Vec::new();

    for layer in layers_to_plot.ui_order() {
        let mut plot_sequence = vec![layer];

        for layer_all in common_layers {
            if !plot_sequence.contains(layer_all) {
                plot_sequence.push(*layer_all);
            }
        }

        let layer_name = board.layer_name(layer);

        let file_ext = if plot_opts.use_gerber_protel_extensions {
            gerber_protel_extension(layer)
        } else {
            "gbr".to_owned()
        };

        let (full_path, full_name) =
            build_plot_file_name(&board_base_name(board), output_path, &layer_name, &file_ext);

        let info = PlotSheetInfo {
            layer_name: layer_name.clone(),
            sheet_name: String::new(),
            sheet_path: String::new(),
            page_name: "1".to_owned(),
            page_number: String::new(),
            page_count: 1,
        };

        let Some(mut plotter) = start_plot_board(
            board,
            plot_opts,
            layer,
            &full_path,
            &info,
            colors,
            generator_version,
        ) else {
            return Err(PlotError::PlotterCreation);
        };

        plot_board_layers(board, &mut plotter, &plot_sequence, plot_opts, colors);
        plotter.end_plot();

        outputs.push(PlotOutput {
            path: full_path,
            file_name: full_name,
            layer: Some(layer),
            bytes: plotter.into_output(),
        });
    }

    Ok(outputs)
}

/// Write the produced plot outputs to disk (helper for CLI use / tests).
pub fn write_outputs(outputs: &[PlotOutput], base_dir: Option<&Path>) -> std::io::Result<()> {
    for out in outputs {
        let path = match base_dir {
            Some(dir) => dir.join(&out.file_name),
            None => Path::new(&out.path).to_path_buf(),
        };

        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        std::fs::write(path, &out.bytes)?;
    }

    Ok(())
}

/// `PCB_PLOTTER::PlotJobToPlotOpts` (`pcb_plotter.cpp:404`), Gerber-job
/// subset: applies the option mapping a `JOB_EXPORT_PCB_GERBERS` performs.
pub fn apply_gerber_job_to_plot_opts(
    opts: &mut PcbPlotParams,
    disable_aperture_macros: bool,
    use_protel_file_extension: bool,
    use_x2_format: bool,
    include_netlist_attributes: bool,
    create_jobs_file: bool,
    precision: i32,
) {
    opts.gerber_disable_apert_macros = disable_aperture_macros;
    opts.use_gerber_protel_extensions = use_protel_file_extension;
    opts.use_gerber_x2_format = use_x2_format;
    opts.include_gerber_netlist_info = include_netlist_attributes;
    opts.create_gerber_job_file = create_jobs_file;
    opts.set_gerber_precision(precision);
    // Always disable plot pad holes
    opts.drill_marks = DrillMarks::NoDrillShape;
    opts.format = PcbPlotFormat::Gerber;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `pcb_plotter.cpp:352` BuildPlotFileName suffix sanitization.
    #[test]
    fn plot_file_name() {
        let (path, name) = build_plot_file_name("board", "/tmp/out", "F.Cu", "gtl");
        assert_eq!(name, "board-F_Cu.gtl");
        assert_eq!(path, "/tmp/out/board-F_Cu.gtl");

        let (_, name) = build_plot_file_name("board", "", "  B.Silkscreen ", "gbr");
        assert_eq!(name, "board-B_Silkscreen.gbr");
    }
}
