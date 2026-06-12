//! `kicad-cli gerber {info,diff,convert png}` handlers.
//!
//! Ports `kicad/cli/command_gerber_info.cpp`, `command_gerber_diff.cpp`,
//! `command_gerber_convert_png.cpp` plus the kiface side
//! `gerbview/gerbview_jobs_handler.cpp` (`JobGerberInfo`, `JobGerberDiff`,
//! `JobGerberExportPng`).

use std::path::Path;

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::gerbview::geometry::{
    calculate_alignment, calculate_copper_area, calculate_gerber_bounding_box,
    calculate_gerber_diff, convert_gerber_to_polyset, format_diff_result_json,
    format_diff_result_text, DiffUnits,
};
use crate::gerbview::image::GERB_IU_PER_MM;
use crate::gerbview::render::{
    load_gerber_or_excellon, parse_hex_color, render_diff_to_png, render_gerber_to_png,
    DiffRenderOptions, GerberRenderOptions,
};
use crate::handlers::Output;

use kicad_plot::types::Color4D;

/// `GetFileTypeString` (`gerbview_jobs_handler.cpp:63`).
fn file_type_string(is_excellon: bool) -> &'static str {
    if is_excellon {
        "Excellon Drill"
    } else {
        "Gerber"
    }
}

/// `checkStrictMode` (`gerbview_jobs_handler.cpp:74`): report messages, fail
/// in strict mode.
fn check_strict_mode(out: Output, messages: &[String], strict: bool) -> (Output, bool) {
    if messages.is_empty() {
        return (out, true);
    }
    let mut out = out;
    for msg in messages {
        out = out.err(format!("{msg}\n"));
    }
    (out, !strict)
}

/// `JOB_GERBER_INFO::UNITS` resolution shared by info/diff/png.
fn parse_units(units: &str) -> Option<DiffUnits> {
    match units {
        "mm" => Some(DiffUnits::Mm),
        "inch" => Some(DiffUnits::Inch),
        "mils" => Some(DiffUnits::Mils),
        _ => None,
    }
}

/// `gerber info` (`JobGerberInfo`, `gerbview_jobs_handler.cpp:89`).
pub fn run_info(args: &ParsedArgs) -> Output {
    let format = args.get_or_default("--format", "text").to_string();
    if format != "text" && format != "json" {
        return Output::code(exit_codes::ERR_ARGS)
            .err(format!("Invalid output format: {format}\n"));
    }

    let units_arg = args.get_or_default("--units", "mm").to_string();
    let Some(units) = parse_units(&units_arg) else {
        return Output::code(exit_codes::ERR_ARGS).err(format!("Invalid units: {units_arg}\n"));
    };

    let input = args.get_or_default("input", "").to_string();
    let calculate_area = args.flag("--area");
    let strict = args.flag("--strict");

    let image = match load_gerber_or_excellon(&input) {
        Ok(image) => image,
        Err(e) => {
            return Output::code(exit_codes::ERR_INVALID_INPUT_FILE).err(format!("{e}\n"));
        }
    };

    let (out, ok) = check_strict_mode(Output::code(exit_codes::OK), &image.messages, strict);
    if !ok {
        return out.code_set(exit_codes::ERR_INVALID_INPUT_FILE);
    }
    let mut out = out;

    let bbox = calculate_gerber_bounding_box(&image);

    // gerbview IU → mm (IU = 10 nm).
    let iu_to_mm = 1.0 / GERB_IU_PER_MM;

    let (length_scale, area_scale, unit_str, area_unit_str) = match units {
        DiffUnits::Mm => (1.0, 1.0, "mm", "mm²"),
        DiffUnits::Inch => (1.0 / 25.4, 1.0 / (25.4 * 25.4), "in", "in²"),
        DiffUnits::Mils => (1000.0 / 25.4, 1_000_000.0 / (25.4 * 25.4), "mils", "mils²"),
    };

    let origin_x = bbox.get_origin().x as f64 * iu_to_mm * length_scale;
    let origin_y = bbox.get_origin().y as f64 * iu_to_mm * length_scale;
    let width = bbox.get_width() as f64 * iu_to_mm * length_scale;
    let height = bbox.get_height() as f64 * iu_to_mm * length_scale;

    let aperture_count = image.dcodes_count();
    let filename = Path::new(&input)
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();

    if format == "json" {
        let mut j = serde_json::json!({
            "filename": filename,
            "type": file_type_string(image.is_excellon),
            "item_count": image.items_count(),
            "units": unit_str,
            "bounding_box": {
                "origin_x": origin_x,
                "origin_y": origin_y,
                "width": width,
                "height": height,
            },
            "aperture_count": aperture_count,
        });
        if calculate_area {
            let area_mm2 = calculate_copper_area(&image);
            j["copper_area"] = serde_json::json!(area_mm2 * area_scale);
        }
        out = out.out(format!(
            "{}\n",
            serde_json::to_string_pretty(&j).unwrap_or_default()
        ));
    } else {
        let mut text = String::new();
        text.push_str(&format!("File: {filename}\n"));
        text.push_str(&format!("Type: {}\n", file_type_string(image.is_excellon)));
        text.push_str(&format!("Item count: {}\n", image.items_count()));
        text.push('\n');
        text.push_str("Bounding box:\n");
        text.push_str(&format!("  Origin: ({origin_x:.3}, {origin_y:.3}) {unit_str}\n"));
        text.push_str(&format!("  Size: {width:.3} x {height:.3} {unit_str}\n"));
        text.push_str(&format!("\nApertures defined: {aperture_count}\n"));
        if calculate_area {
            let area_mm2 = calculate_copper_area(&image);
            text.push_str(&format!(
                "Copper area: {:.3} {area_unit_str}\n",
                area_mm2 * area_scale
            ));
        }
        out = out.out(text);
    }

    out
}

/// `gerber diff` (`JobGerberDiff`, `gerbview_jobs_handler.cpp:237`).
pub fn run_diff(args: &ParsedArgs) -> Output {
    let format = args.get_or_default("--format", "png").to_string();
    if format != "png" && format != "text" && format != "json" {
        return Output::code(exit_codes::ERR_ARGS)
            .err(format!("Invalid output format: {format}\n"));
    }

    let file_a = args.get_or_default("file1", "").to_string();
    let file_b = args.get_or_default("file2", "").to_string();
    let dpi: i32 = args.get_or_default("--dpi", "300").parse().unwrap_or(300);
    let antialias = !args.flag("--no-antialias");
    let transparent = args.flag("--transparent");
    let exit_code_only = args.flag("--exit-code-only");
    let tolerance: i32 = args.get_or_default("--tolerance", "0").parse().unwrap_or(0);
    let strict = args.flag("--strict");
    let no_align = args.flag("--no-align");
    let output = args.get_or_default("--output", "").to_string();

    let mut out = Output::code(exit_codes::OK);

    let image_a = match load_gerber_or_excellon(&file_a) {
        Ok(i) => i,
        Err(e) => return out.code_set(exit_codes::ERR_INVALID_INPUT_FILE).err(format!("{e}\n")),
    };
    let (o, ok) = check_strict_mode(out, &image_a.messages, strict);
    out = o;
    if !ok {
        return out.code_set(exit_codes::ERR_INVALID_INPUT_FILE);
    }

    let image_b = match load_gerber_or_excellon(&file_b) {
        Ok(i) => i,
        Err(e) => return out.code_set(exit_codes::ERR_INVALID_INPUT_FILE).err(format!("{e}\n")),
    };
    let (o, ok) = check_strict_mode(out, &image_b.messages, strict);
    out = o;
    if !ok {
        return out.code_set(exit_codes::ERR_INVALID_INPUT_FILE);
    }

    let poly_a = convert_gerber_to_polyset(&image_a, tolerance);
    let mut poly_b = convert_gerber_to_polyset(&image_b, tolerance);

    if !no_align {
        let align = calculate_alignment(&poly_a, &poly_b);
        poly_b.move_by(align);
    }

    let result = calculate_gerber_diff(&poly_a, &poly_b);

    // 1e-9 mm² ≈ 1 µm² — float noise floor.
    const DIFF_AREA_EPSILON_MM2: f64 = 1e-9;
    let files_identical = result.additions_area < DIFF_AREA_EPSILON_MM2
        && result.removals_area < DIFF_AREA_EPSILON_MM2;

    if exit_code_only {
        return out.code_set(if files_identical {
            exit_codes::OK
        } else {
            exit_codes::ERR_RC_VIOLATIONS
        });
    }

    let name_a = Path::new(&file_a)
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();
    let name_b = Path::new(&file_b)
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();

    let write_text_output = |mut out: Output, text: String| -> (Output, bool) {
        if !output.is_empty() {
            if std::fs::write(&output, &text).is_err() {
                out = out.err(format!("Failed to open output file: {output}\n"));
                return (out, false);
            }
            out = out.out(format!("Output written to: {output}\n"));
        } else {
            out = out.out(text);
        }
        (out, true)
    };

    match format.as_str() {
        "text" => {
            let text = format_diff_result_text(&result, &name_a, &name_b, DiffUnits::Mm);
            let (o, ok) = write_text_output(out, text);
            out = o;
            if !ok {
                return out.code_set(exit_codes::ERR_UNKNOWN);
            }
        }
        "json" => {
            let j = format_diff_result_json(&result, &name_a, &name_b, DiffUnits::Mm, 0.0);
            let text = format!(
                "{}\n",
                serde_json::to_string_pretty(&j).unwrap_or_default()
            );
            let (o, ok) = write_text_output(out, text);
            out = o;
            if !ok {
                return out.code_set(exit_codes::ERR_UNKNOWN);
            }
        }
        _ => {
            // PNG. Default output path mirrors command_gerber_diff.cpp:130.
            let png_path = if output.is_empty() {
                let p = Path::new(&file_a);
                let dir = p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
                let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                format!("{dir}/{stem}-diff.png")
            } else {
                output.clone()
            };

            let mut options = DiffRenderOptions {
                dpi,
                antialias,
                ..Default::default()
            };
            if transparent {
                options.color_background = Color4D::new(0.0, 0.0, 0.0, 0.0);
            }

            match render_diff_to_png(&result, &options) {
                Ok(bytes) => {
                    if std::fs::write(&png_path, bytes).is_err() {
                        return out
                            .code_set(exit_codes::ERR_UNKNOWN)
                            .err(format!("Failed to write PNG: {png_path}\n"));
                    }
                    out = out.out(format!("Diff PNG written to: {png_path}\n"));
                }
                Err(_) => {
                    return out
                        .code_set(exit_codes::ERR_UNKNOWN)
                        .err(format!("Failed to write PNG: {png_path}\n"));
                }
            }
        }
    }

    out
}

/// `gerber convert png` (`JobGerberExportPng`,
/// `gerbview_jobs_handler.cpp:206` + `RenderGerberToPng` job overload).
pub fn run_convert_png(args: &ParsedArgs) -> Output {
    let input = args.get_or_default("input", "").to_string();
    let output = args.get_or_default("--output", "").to_string();
    let dpi: i32 = args.get_or_default("--dpi", "300").parse().unwrap_or(300);
    let width: i32 = args.get_or_default("--width", "0").parse().unwrap_or(0);
    let height: i32 = args.get_or_default("--height", "0").parse().unwrap_or(0);
    let antialias = !args.flag("--no-antialias");
    let transparent = args.flag("--transparent");
    let strict = args.flag("--strict");

    let units_arg = args.get_or_default("--units", "mm").to_string();
    let to_mm = match units_arg.as_str() {
        "mm" => 1.0,
        "inch" => 25.4,
        "mils" => 0.0254,
        _ => {
            return Output::code(exit_codes::ERR_ARGS)
                .err(format!("Invalid units: {units_arg}\n"))
        }
    };

    let origin_x: f64 = args.get_or_default("--origin-x", "0").parse().unwrap_or(0.0);
    let origin_y: f64 = args.get_or_default("--origin-y", "0").parse().unwrap_or(0.0);
    let window_width: f64 = args.get_or_default("--window-width", "0").parse().unwrap_or(0.0);
    let window_height: f64 = args.get_or_default("--window-height", "0").parse().unwrap_or(0.0);

    if (window_width > 0.0) != (window_height > 0.0) {
        return Output::code(exit_codes::ERR_ARGS).err(
            "Error: both --window-width and --window-height must be specified together\n",
        );
    }

    let mut options = GerberRenderOptions {
        dpi,
        width,
        height,
        antialias,
        background_color: if transparent {
            Color4D::new(1.0, 1.0, 1.0, 0.0)
        } else {
            Color4D::new(1.0, 1.0, 1.0, 1.0)
        },
        origin_x_mm: origin_x * to_mm,
        origin_y_mm: origin_y * to_mm,
        window_width_mm: window_width * to_mm,
        window_height_mm: window_height * to_mm,
        ..Default::default()
    };

    if let Some(c) = parse_hex_color(args.get_or_default("--foreground", "")) {
        options.foreground_color = c;
    }
    if let Some(c) = parse_hex_color(args.get_or_default("--background", "")) {
        options.background_color = c;
    }

    // Default output path: <input dir>/<stem>.png (command_gerber_convert_png.cpp:166).
    let out_path = if output.is_empty() {
        let p = Path::new(&input);
        let dir = p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
        let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        format!("{dir}/{stem}.png")
    } else {
        output
    };

    match render_gerber_to_png(&input, &options) {
        Ok((bytes, messages)) => {
            let mut out = Output::code(exit_codes::OK);
            let (o, ok) = check_strict_mode(out, &messages, strict);
            out = o;
            if !ok {
                return out.code_set(exit_codes::ERR_INVALID_INPUT_FILE);
            }
            if std::fs::write(&out_path, bytes).is_err() {
                return out
                    .code_set(exit_codes::ERR_UNKNOWN)
                    .err(format!("Failed to save PNG file: {out_path}\n"));
            }
            out.out(format!("Exported PNG to: {out_path}\n"))
        }
        Err(e) => Output::code(exit_codes::ERR_UNKNOWN).err(format!("{e}\n")),
    }
}
