//! SEAM(jobs): the real [`JobExecutor`] dispatcher for `jobset run`.
//!
//! Translates a [`JobsetJob`]'s opaque JSON settings (the `m_job->ToJson`
//! shape, *not* the CLI arg shape) into the same `kicad-pcb-plot` / `kicad-fab`
//! entry points the `pcb export *` CLI handlers use, writing into the
//! per-destination `temp_dir`. This is what makes `jobset run` produce real
//! artifacts end-to-end.
//!
//! Wired job types: `pcb_export_gerbers`, `pcb_export_gerber`,
//! `pcb_export_drill`, `pcb_export_pos`. Other kiface jobs (DRC/ERC, sch plot,
//! BOM) report a clear "not yet wired in the jobset runner" diagnostic and fail
//! the job (so the run is not falsely reported successful). See COVERAGE.md.

use std::path::{Path, PathBuf};

use serde_json::Value;

use kicad_fab::gendrill_excellon_writer::ExcellonWriter;
use kicad_fab::gendrill_gerber_writer::GerberDrillWriter;
use kicad_fab::gendrill_writer_base::ZerosFmt;
use kicad_fab::place_file_exporter::PlaceFileExporter;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::Board;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::pcb_plot_params::PcbPlotParams;
use kicad_pcb_plot::pcb_plotter::{apply_gerber_job_to_plot_opts, plot_gerbers_job};
use kicad_pcb_plot::ColorSettings;

use crate::exit_codes;
use crate::handlers::pcb_export::{convert_layer_arg, GENERATOR_VERSION};
use crate::jobs::jobset::JobsetJob;
use crate::jobs::registry::Kiface;
use crate::jobs::runner::{JobExecutor, JobResult, ProjectContext};

/// The production executor used by the live `jobset run`.
#[derive(Default)]
pub struct CliJobExecutor;

impl JobExecutor for CliJobExecutor {
    fn run_job(
        &mut self,
        _kiface: Kiface,
        job: &JobsetJob,
        project: &ProjectContext,
        temp_dir: &Path,
        reporter: &mut dyn FnMut(&str),
    ) -> JobResult {
        match job.job_type.as_str() {
            "pcb_export_gerbers" | "pcb_export_gerber" => {
                run_gerbers(job, project, temp_dir, reporter)
            }
            "pcb_export_drill" => run_drill(job, project, temp_dir, reporter),
            "pcb_export_pos" => run_pos(job, project, temp_dir, reporter),
            other => {
                reporter(&format!(
                    "Job type '{other}' is not yet wired into the kicad-cli-rs jobset runner\n"
                ));
                JobResult(exit_codes::ERR_UNKNOWN)
            }
        }
    }
}

/// Resolve the PCB board path for the project (`<project>.kicad_pcb`).
fn project_board_path(project: &ProjectContext) -> PathBuf {
    project
        .project_path
        .join(format!("{}.kicad_pcb", project.project_name))
}

fn load_board(project: &ProjectContext) -> Option<Board> {
    let path = project_board_path(project);
    let data = std::fs::read(&path).ok()?;
    let mut board =
        kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&data, &path.to_string_lossy())
            .ok()?;
    board.file_name = path.to_string_lossy().into_owned();
    Some(board)
}

fn s_get<'a>(settings: &'a Value, key: &str) -> Option<&'a Value> {
    settings.get(key)
}
fn s_bool(settings: &Value, key: &str, default: bool) -> bool {
    s_get(settings, key).and_then(Value::as_bool).unwrap_or(default)
}
fn s_str<'a>(settings: &'a Value, key: &str, default: &'a str) -> &'a str {
    s_get(settings, key).and_then(Value::as_str).unwrap_or(default)
}
fn s_i64(settings: &Value, key: &str, default: i64) -> i64 {
    s_get(settings, key).and_then(Value::as_i64).unwrap_or(default)
}

/// The output directory for a job whose `output_filename`/`output_dir` is
/// empty: the destination temp dir; otherwise temp_dir/<configured>.
fn output_dir(temp_dir: &Path, configured: &str) -> PathBuf {
    if configured.is_empty() {
        temp_dir.to_path_buf()
    } else {
        temp_dir.join(configured)
    }
}

fn layer_seq(settings: &Value, key: &str, board: &Board) -> Vec<PcbLayerId> {
    let mut out = Vec::new();
    if let Some(arr) = s_get(settings, key).and_then(Value::as_array) {
        let joined: Vec<String> =
            arr.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect();
        let (seq, _diag) = convert_layer_arg(&joined.join(","), board);
        out = seq;
    }
    out
}

fn run_gerbers(
    job: &JobsetJob,
    project: &ProjectContext,
    temp_dir: &Path,
    reporter: &mut dyn FnMut(&str),
) -> JobResult {
    let Some(board) = load_board(project) else {
        reporter("Failed to load board\n");
        return JobResult(exit_codes::ERR_INVALID_INPUT_FILE);
    };
    let st = &job.settings;

    let precision = s_i64(st, "precision", 6) as i32;
    let mut opts = PcbPlotParams::default();
    apply_gerber_job_to_plot_opts(
        &mut opts,
        s_bool(st, "disable_aperture_macros", false),
        s_bool(st, "use_protel_file_extension", true),
        s_bool(st, "use_x2_format", true),
        s_bool(st, "include_netlist_attributes", true),
        false,
        precision,
    );
    opts.plot_value = s_bool(st, "plot_footprint_values", true);
    opts.plot_reference = s_bool(st, "plot_ref_des", true);
    opts.plot_drawing_sheet = s_bool(st, "plot_drawing_sheet", false);
    opts.subtract_mask_from_silk = s_bool(st, "subtract_solder_mask_from_silk", false);
    opts.use_aux_origin = s_bool(st, "use_drill_origin", false);

    let configured = s_str(st, "output_filename", "");
    let out_dir = output_dir(temp_dir, configured);
    if std::fs::create_dir_all(&out_dir).is_err() {
        reporter("Failed to create output directory\n");
        return JobResult(exit_codes::ERR_INVALID_OUTPUT_CONFLICT);
    }
    let out_dir_str = out_dir.to_string_lossy().into_owned();

    let mut layers = layer_seq(st, "layers", &board);
    if layers.is_empty() {
        layers = board.enabled_layers().seq_stackup_for_plotting();
    }
    let common = layer_seq(st, "layers_to_include_on_all_layers", &board);

    let colors = ColorSettings::default_theme();
    match plot_gerbers_job(
        &board, &opts, &layers, &common, &out_dir_str, &colors, GENERATOR_VERSION,
    ) {
        Ok(outputs) => {
            for o in &outputs {
                if std::fs::write(&o.path, &o.bytes).is_err() {
                    return JobResult(exit_codes::ERR_INVALID_OUTPUT_CONFLICT);
                }
                reporter(&format!("Plotted to '{}'.\n", o.path));
            }
            JobResult::SUCCESS
        }
        Err(_) => JobResult(exit_codes::ERR_INVALID_OUTPUT_CONFLICT),
    }
}

fn run_drill(
    job: &JobsetJob,
    project: &ProjectContext,
    temp_dir: &Path,
    reporter: &mut dyn FnMut(&str),
) -> JobResult {
    let Some(board) = load_board(project) else {
        reporter("Failed to load board\n");
        return JobResult(exit_codes::ERR_INVALID_INPUT_FILE);
    };
    let st = &job.settings;

    let configured = s_str(st, "output_dir", "");
    let out_dir = output_dir(temp_dir, configured);
    if std::fs::create_dir_all(&out_dir).is_err() {
        return JobResult(exit_codes::ERR_INVALID_OUTPUT_CONFLICT);
    }

    let metric = s_str(st, "units", "mm") != "in";
    let zeros = match s_str(st, "zero_format", "decimal") {
        "suppressleading" => ZerosFmt::SuppressLeading,
        "suppresstrailing" => ZerosFmt::SuppressTrailing,
        "keep" => ZerosFmt::KeepZeros,
        _ => ZerosFmt::Decimal,
    };
    let use_aux = s_str(st, "drill_origin", "abs") == "plot";
    let offset = if use_aux {
        board.design_settings.aux_origin
    } else {
        Vector2I::new(0, 0)
    };

    if s_str(st, "format", "excellon") == "gerber" {
        let mut w = GerberDrillWriter::new(&board);
        w.set_format(s_i64(st, "gerber_precision", 6) as i32);
        w.set_options(offset);
        for f in w.create_drill_files() {
            let path = out_dir.join(&f.filename);
            if std::fs::write(&path, &f.contents).is_err() {
                return JobResult(exit_codes::ERR_INVALID_OUTPUT_CONFLICT);
            }
            reporter(&format!("Created file '{}'\n", path.display()));
        }
    } else {
        let (l, r) = if metric { (3, 3) } else { (2, 4) };
        let mut w = ExcellonWriter::new(&board);
        w.set_format(metric, zeros, l, r);
        w.set_options(
            s_bool(st, "excellon.mirror_y", false),
            s_bool(st, "excellon.minimal_header", false),
            offset,
            s_bool(st, "excellon.combine_pth_npth", true),
        );
        w.set_route_mode_for_oval_holes(s_bool(st, "excellon.oval_drill_route", false));
        for f in w.create_drill_files() {
            let path = out_dir.join(&f.filename);
            if std::fs::write(&path, &f.contents).is_err() {
                return JobResult(exit_codes::ERR_INVALID_OUTPUT_CONFLICT);
            }
            reporter(&format!("Created file '{}'\n", path.display()));
        }
    }
    reporter("Done.\n");
    JobResult::SUCCESS
}

fn run_pos(
    job: &JobsetJob,
    project: &ProjectContext,
    temp_dir: &Path,
    reporter: &mut dyn FnMut(&str),
) -> JobResult {
    let Some(board) = load_board(project) else {
        return JobResult(exit_codes::ERR_INVALID_INPUT_FILE);
    };
    let st = &job.settings;
    let format = s_str(st, "format", "ascii");
    if format == "gerber" {
        reporter("Gerber position file export is not implemented in kicad-cli-rs\n");
        return JobResult(exit_codes::ERR_UNKNOWN);
    }
    let units_mm = s_str(st, "units", "in") == "mm";
    let side = s_str(st, "side", "both");
    let (front, back) = match side {
        "front" => (true, false),
        "back" => (false, true),
        _ => (true, true),
    };
    let format_csv = format == "csv";
    let exporter = PlaceFileExporter::new(
        &board,
        units_mm,
        s_bool(st, "smd_only", false),
        s_bool(st, "exclude_footprints_th", false),
        s_bool(st, "exclude_dnp", false),
        false,
        front,
        back,
        format_csv,
        s_bool(st, "use_drill_place_file_origin", false),
        s_bool(st, "negate_bottom_x", false),
    );

    let ext = if format_csv { "csv" } else { "pos" };
    let configured = s_str(st, "output_filename", "");
    let path = if configured.is_empty() {
        temp_dir.join(format!("{}.{ext}", project.project_name))
    } else {
        temp_dir.join(configured)
    };
    if std::fs::write(&path, exporter.gen_position_data()).is_err() {
        return JobResult(exit_codes::ERR_INVALID_OUTPUT_CONFLICT);
    }
    reporter(&format!("Wrote position data to '{}'.\n", path.display()));
    JobResult::SUCCESS
}
