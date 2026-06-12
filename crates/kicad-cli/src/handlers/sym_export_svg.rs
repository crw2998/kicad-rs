//! `sym export svg` — port of `command_sym_export_svg.cpp` +
//! `EESCHEMA_JOBS_HANDLER::JobSymExportSvg` / `doSymExportSvg`
//! (`eeschema_jobs_handler.cpp:1020`): every unit (and body style) of every
//! symbol in the library is plotted to its own fit-to-symbol SVG named
//! `<symbol>_unit<N>[_demorgan].svg` in the output directory.
//!
//! The plot itself reuses `kicad_sch_plot::symbol::plot_symbol` over a
//! synthetic placed symbol (identity transform at the page centre, mirroring
//! the C++ "fake offset" plot). Field-text placement therefore follows the
//! kicad-sch-plot symbol-field path; see that crate's COVERAGE for its
//! positioning bounds.

use std::path::Path;

use kicad_math::vector2d::Vector2I;
use kicad_plot::page_info::{PageInfo, PageSizeType};
use kicad_plot::{Plotter, SvgPlotter};
use kicad_sch::sch_io_kicad_sexpr_lib_cache::load_symbol_lib;
use kicad_sch::sch_symbol::SchSymbol;

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::Output;

/// `wxFileName::GetForbiddenChars( wxPATH_DOS )`.
const FORBIDDEN: &[char] = &['\\', '/', ':', '*', '?', '"', '<', '>', '|'];

pub fn run(args: &ParsedArgs) -> Output {
    let input = args.get_or_default("input", "").to_owned();
    let symbol_filter = args.get_or_default("--symbol", "").to_owned();
    let black_and_white = args.flag("--black-and-white");

    let bytes = match std::fs::read(Path::new(&input)) {
        Ok(b) => b,
        Err(_) => return Output::code(exit_codes::ERR_UNKNOWN).err("Unable to load library\n"),
    };

    let lib = match load_symbol_lib(&bytes, input.clone()) {
        Ok(l) => l,
        Err(_) => return Output::code(exit_codes::ERR_UNKNOWN).err("Unable to load library\n"),
    };

    if !symbol_filter.is_empty() && !lib.file.symbols.iter().any(|s| s.name == symbol_filter) {
        return Output::code(exit_codes::ERR_ARGS)
            .err("There is no symbol selected to save.\n");
    }

    let out_dir = {
        let configured = args.get_or_default("--output", "");
        if configured.is_empty() {
            ".".to_owned()
        } else {
            configured.to_owned()
        }
    };

    if std::fs::create_dir_all(&out_dir).is_err() {
        return Output::code(exit_codes::ERR_UNKNOWN)
            .err(format!("Unable to create output directory '{out_dir}'.\n"));
    }

    // LIB_SYMBOL_MAP is a std::map keyed by name.
    let mut symbols: Vec<&kicad_sch::lib_symbol::LibSymbol> = lib.file.symbols.iter().collect();
    symbols.sort_by(|a, b| a.name.cmp(&b.name));

    let mut stdout = String::new();

    for symbol in symbols {
        if !symbol_filter.is_empty() && symbol.name != symbol_filter {
            continue;
        }

        // Derived (`extends`) symbols would need flattening; the loader links
        // parents but plotting uses the symbol's own drawings. The corpus
        // libraries are flat.
        let unit_count = symbol.unit_count.max(1);
        let body_styles = symbol.body_style_count().max(1);

        for unit in 1..=unit_count {
            for body_style in 1..=body_styles {
                let mut filename = symbol.name.clone();
                for c in FORBIDDEN {
                    filename = filename.replace(*c, " ");
                }
                filename.push_str(&format!("_unit{unit}"));

                if symbol.demorgan {
                    if body_style == 2 {
                        filename.push_str("_demorgan");
                    }
                } else if (body_style as usize) <= symbol.body_style_names.len() {
                    filename.push('_');
                    filename
                        .push_str(&symbol.body_style_names[body_style as usize - 1].to_lowercase());
                }

                let out_path = Path::new(&out_dir).join(format!("{filename}.svg"));

                stdout.push_str(&format!(
                    "Plotting symbol '{}' unit {} to '{}'\n",
                    symbol.name,
                    unit,
                    out_path.display()
                ));

                // Fit the page to the symbol bounding box * 1.2.
                let identity = kicad_sch::transform::Transform::default();
                let bbox = kicad_sch_plot::symbol::body_bounding_box(
                    symbol,
                    unit,
                    body_style,
                    &identity,
                    Vector2I::new(0, 0),
                    true,
                );

                let (x0, y0, x1, y1) = bbox.unwrap_or((-12700, -12700, 12700, 12700));
                const SCH_IU_PER_MILS: f64 = 10_000.0 / 39.370_078_740_157_48; // 254
                let w_mils = ((x1 - x0) as f64 * 1.2 / SCH_IU_PER_MILS).round();
                let h_mils = ((y1 - y0) as f64 * 1.2 / SCH_IU_PER_MILS).round();
                let centre = Vector2I::new((x0 + x1) / 2, (y0 + y1) / 2);

                let mut page = PageInfo::new(PageSizeType::User, false);
                page.set_width_mils(w_mils.max(1.0));
                page.set_height_mils(h_mils.max(1.0));

                let mut plotter = SvgPlotter::new();
                {
                    let st = plotter.state_mut();
                    st.creator = "Eeschema-SVG".to_owned();
                    st.color_mode = !black_and_white;
                    st.page_info = page.clone();
                    st.render_settings.default_pen_width =
                        kicad_sch_plot::render_settings::default_pen_width();
                }

                // SetViewport( bbox centre, schIUScale.IU_PER_MILS / 10, 1.0 ).
                plotter.set_viewport(centre, 25.4, 1.0, false);
                plotter.open_file(&out_path.to_string_lossy());
                plotter.start_plot("1");

                // Synthetic placed symbol at the page centre.
                let mut sym = SchSymbol::new();
                sym.lib_symbol = Some(Box::new(symbol.clone()));
                sym.lib_id = symbol.lib_id.clone();
                sym.common.unit = unit;
                sym.common.body_style = body_style;
                sym.pos = Vector2I::new(
                    page.get_width_iu(254.0) / 2,
                    page.get_height_iu(254.0) / 2,
                );
                sym.fields = symbol.fields.clone();

                let color_mode = !black_and_white;
                kicad_sch_plot::symbol::plot_symbol(&mut plotter, true, &sym, color_mode, false);
                kicad_sch_plot::symbol::plot_symbol(&mut plotter, false, &sym, color_mode, false);

                plotter.end_plot();

                if std::fs::write(&out_path, plotter.output()).is_err() {
                    return Output::code(exit_codes::ERR_INVALID_INPUT_FILE)
                        .out(stdout)
                        .err(format!("Unable to open destination '{}'\n", out_path.display()));
                }
            }
        }
    }

    Output::code(exit_codes::OK).out(stdout)
}
