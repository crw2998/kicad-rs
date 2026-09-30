//! Drill map files — port of `GENDRILL_WRITER_BASE::CreateMapFilesSet`
//! (`gendrill_file_writer_base.cpp:305`), `genDrillMapFile` and
//! `plotDrillMarks` (`gen_drill_report_files.cpp:88`, `:508`), KiCad 9.0.2.
//!
//! Only the Gerber X2 map format is ported (the format the Fabrication
//! Toolkit and JLCPCB flows request). PDF/PS/SVG/DXF maps need the A4 page
//! fitting + page-layout plotters and are reported as unsupported rather than
//! silently substituted.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_math::eda_angle::{EdaAngle, ANGLE_180, ANGLE_270, ANGLE_90};
use kicad_math::util::kiround_i32 as kiround;
use kicad_math::vector2d::{Vector2D, Vector2I};
use kicad_math::Box2I;
use kicad_pcb::board::{Board, BoardDrawingItem};
use kicad_pcb::footprint::FootprintGraphicItem;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pcb_plot_params::PcbPlotParams;
use kicad_pcb::pcb_shape::PcbShape;
use kicad_pcb_plot::any_plotter::AnyPlotter;
use kicad_pcb_plot::brditems_plotter::BrdItemsPlotter;
use kicad_pcb_plot::pcbplot::add_gerber_x2_header;
use kicad_pcb_plot::ColorSettings;
use kicad_font::{FontMetrics, GrTextHAlign, GrTextVAlign, TextAttributes};
use kicad_pcb_plot::color_settings::COLOR4D_UNSPECIFIED;
use kicad_plot::types::FillType;
use kicad_plot::{GerberPlotter, Plotter};

use crate::gendrill_writer_base::{DrillSpan, GendrillWriterBase};

/// Map file formats accepted by `SetMapFileFormat` (`PLOT_FORMAT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrillMapFormat {
    Hpgl,
    Gerber,
    Post,
    Dxf,
    Pdf,
    Svg,
}

impl DrillMapFormat {
    /// `GetDefaultPlotExtension`.
    pub fn extension(self) -> &'static str {
        match self {
            DrillMapFormat::Hpgl => "plt",
            DrillMapFormat::Gerber => "gbr",
            DrillMapFormat::Post => "ps",
            DrillMapFormat::Dxf => "dxf",
            DrillMapFormat::Pdf => "pdf",
            DrillMapFormat::Svg => "svg",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DrillMapError {
    #[error("drill map format {0:?} is not supported by kicad-rs (only Gerber maps are ported)")]
    UnsupportedFormat(DrillMapFormat),
    #[error("failed to start the drill map plot")]
    PlotterStart,
}

/// One produced drill map file (name only; the caller chooses the directory).
#[derive(Debug, Clone)]
pub struct DrillMapFile {
    pub filename: String,
    pub bytes: Vec<u8>,
}

/// `getMarkerBestPenSize` (`gen_drill_report_files.cpp:57`).
fn marker_best_pen_size(marker_diameter: i32) -> i32 {
    let bestsize = marker_diameter / 10;
    bestsize.max(PCB_IU_SCALE.mm_to_iu(0.1))
}

/// `getSketchOvalBestPenSize` (`gen_drill_report_files.cpp:69`).
fn sketch_oval_best_pen_size() -> i32 {
    PCB_IU_SCALE.mm_to_iu(0.1)
}

/// `getDefaultPenSize` (`gen_drill_report_files.cpp:77`).
fn default_pen_size() -> i32 {
    PCB_IU_SCALE.mm_to_iu(0.2)
}

fn diameter_in_inches(ius: f64) -> f64 {
    ius * 0.001 / PCB_IU_SCALE.iu_per_mils
}

fn diameter_in_mm(ius: f64) -> f64 {
    ius / PCB_IU_SCALE.iu_per_mm
}

/// `BOARD::GetBoardEdgesBoundingBox` → `ComputeBoundingBox( true )`
/// (`board.cpp:1756`): Edge.Cuts `PCB_SHAPE`s of the board and footprints.
/// `None` is the C++ uninitialized `BOX2I` (which reads as all zeros).
fn board_edges_bounding_box(board: &Board) -> Option<Box2I> {
    let mut bbox: Option<Box2I> = None;
    let mut merge = |b: Box2I| match bbox.as_mut() {
        None => bbox = Some(b),
        Some(acc) => {
            acc.merge(&b);
        }
    };

    for item in &board.drawings {
        if let BoardDrawingItem::Shape(s) = item {
            if s.item.layer == PcbLayerId::EdgeCuts {
                merge(kicad_zone_filler::item_transforms::shape_bounding_box(s));
            }
        }
    }

    for fp in &board.footprints {
        for item in &fp.drawings {
            if let FootprintGraphicItem::Shape(s) = item {
                if s.item.layer == PcbLayerId::EdgeCuts {
                    merge(kicad_zone_filler::item_transforms::shape_bounding_box(s));
                }
            }
        }
    }

    bbox
}

/// `PLOTTER::sketchOval` (`plotter.cpp:500`, 9.0.2).
fn sketch_oval(plotter: &mut AnyPlotter, pos: Vector2I, a_size: Vector2I, a_orient: EdaAngle, width: i32) {
    plotter.set_current_line_width(width, None);

    let mut orient = a_orient;
    let mut size = a_size;

    if size.x > size.y {
        std::mem::swap(&mut size.x, &mut size.y);
        orient += ANGLE_90;
    }

    let deltaxy = size.y - size.x; // distance between centers of the oval
    let radius = size.x / 2;
    let half_height = deltaxy / 2;

    let mut corners = [
        Vector2I::new(-radius, -half_height),
        Vector2I::new(-radius, half_height),
        Vector2I::new(0, half_height),
        Vector2I::new(radius, half_height),
        Vector2I::new(radius, -half_height),
        Vector2I::new(0, -half_height),
    ];

    for c in corners.iter_mut() {
        kicad_math::trigo::rotate_point(c, orient);
        *c += pos;
    }

    plotter.move_to(corners[0]);
    plotter.finish_to(corners[1]);

    // Arc( center, start, angle, radius, NO_FILL ) with the default
    // USE_DEFAULT_LINE_WIDTH (-1) width.
    plotter.arc(Vector2D::from(corners[2]), -orient, ANGLE_180, radius as f64, FillType::NoFill, -1);

    plotter.move_to(corners[3]);
    plotter.finish_to(corners[4]);

    plotter.arc(Vector2D::from(corners[5]), -orient, -ANGLE_180, radius as f64, FillType::NoFill, -1);
}

/// `GERBER_PLOTTER::FlashPadOval( ..., SKETCH, nullptr )` — the outline
/// branch (`GERBER_plotter.cpp:1373`, 9.0.2). The master-based plotter port
/// has no outline mode, so the branch lives here with its only caller.
fn gerber_sketch_pad_oval(plotter: &mut AnyPlotter, pos: Vector2I, a_size: Vector2I, a_orient: EdaAngle) {
    let mut size = a_size;
    let mut orient = a_orient.normalize();

    if size.x > size.y {
        std::mem::swap(&mut size.x, &mut size.y);

        if orient < ANGLE_270 {
            orient += ANGLE_90;
        } else {
            orient -= ANGLE_270;
        }
    }

    sketch_oval(plotter, pos, size, orient, -1);
}

/// `GENDRILL_WRITER_BASE::plotDrillMarks` (`gen_drill_report_files.cpp:508`).
fn plot_drill_marks(plotter: &mut AnyPlotter, base: &GendrillWriterBase<'_>) {
    for hole in &base.hole_list {
        let pos = hole.hole_pos;

        // Gives a good line thickness to have a good marker shape:
        plotter.set_current_line_width(marker_best_pen_size(hole.hole_diameter), None);

        // Always plot the drill symbol (for slots identifies the needed cutter!
        plotter.marker(pos, hole.hole_diameter, (hole.tool_reference - 1) as u32);

        if hole.hole_shape != 0 {
            plotter.set_current_line_width(sketch_oval_best_pen_size(), None);
            // FlashPadOval uses also the render settings default pen size.
            let curr_default_pensize = plotter.state().render_settings.default_pen_width;
            plotter.state_mut().render_settings.default_pen_width = sketch_oval_best_pen_size();
            gerber_sketch_pad_oval(plotter, pos, hole.hole_size, hole.hole_orient);
            plotter.state_mut().render_settings.default_pen_width = curr_default_pensize;
        }
    }

    plotter.set_current_line_width(-1, None);
}

/// Plot one Edge.Cuts shape as a Dwgs.User item (`genDrillMapFile`'s
/// `dummy_shape` copy with its group association removed).
fn plot_edge_shape(
    itemplotter: &mut BrdItemsPlotter<'_>,
    shape: &PcbShape,
    parent: Option<&kicad_pcb::footprint::Footprint>,
) {
    let mut dummy_shape = shape.clone();
    dummy_shape.item.layer = PcbLayerId::DwgsUser;
    itemplotter.plot_shape(&dummy_shape, parent);
}

/// `GENDRILL_WRITER_BASE::genDrillMapFile` (`gen_drill_report_files.cpp:88`)
/// for the Gerber format. The hole list must already be built for the
/// wanted hole set (`buildHolesList`).
pub fn gen_drill_map_file(
    base: &GendrillWriterBase<'_>,
    format: DrillMapFormat,
    generator_version: &str,
) -> Result<Vec<u8>, DrillMapError> {
    if format != DrillMapFormat::Gerber {
        return Err(DrillMapError::UnsupportedFormat(format));
    }

    let board = base.pcb;
    let scale = 1.0;
    let offset = base.offset;

    let bbbox = board_edges_bounding_box(board);
    let bbox_x = bbbox.as_ref().map(|b| b.get_x()).unwrap_or(0);
    let bbox_bottom = bbbox.as_ref().map(|b| b.get_bottom()).unwrap_or(0);

    let mut plotter = AnyPlotter::Gerber(GerberPlotter::new());
    plotter.set_viewport(offset, PCB_IU_SCALE.iu_per_mils / 10.0, scale, false);
    plotter.set_gerber_coordinates_format(5, false); // format x.5 unit = mm

    {
        let st = plotter.state_mut();
        st.creator = "PCBNEW".to_owned();
        st.color_mode = false;
        st.render_settings.default_pen_width = default_pen_size();
    }

    plotter.open_file("");
    plotter.clear_header_lines_list();

    // For the Gerber X2 format we need to set the "FileFunction" to Drillmap
    if let Some(gbr) = plotter.gerber_mut() {
        gbr.disable_apert_macros(false);
        gbr.use_x2_format(true); // Mandatory
        gbr.use_x2_net_attributes(false); // net attributes have no meaning here
    }

    add_gerber_x2_header(&mut plotter, board, false, generator_version);
    plotter.add_line_to_header("%TF.FileFunction,Drillmap*%".to_owned());
    plotter.add_line_to_header("%TF.FilePolarity,Positive*%".to_owned());

    if !plotter.start_plot("1") {
        return Err(DrillMapError::PlotterStart);
    }

    // Draw items on edge layer, using attributes of a drawing layer.
    let plot_opts = PcbPlotParams::default();
    let colors = ColorSettings::default_theme();
    {
        let mut itemplotter = BrdItemsPlotter::new(&mut plotter, board, &plot_opts, &colors);
        itemplotter.set_layer_set(Lset::from_layers(&[PcbLayerId::DwgsUser]));

        for item in &board.drawings {
            if let BoardDrawingItem::Shape(s) = item {
                if s.item.layer == PcbLayerId::EdgeCuts {
                    plot_edge_shape(&mut itemplotter, s, None);
                }
            }
        }

        // Plot edge cuts in footprints
        for fp in &board.footprints {
            for item in &fp.drawings {
                if let FootprintGraphicItem::Shape(s) = item {
                    if s.item.layer == PcbLayerId::EdgeCuts {
                        plot_edge_shape(&mut itemplotter, s, Some(fp));
                    }
                }
            }
        }
    }

    let textmarginaftersymbol = PCB_IU_SCALE.mm_to_iu(2.0);

    // Set Drill Symbols width
    plotter.set_current_line_width(-1, None);

    // Plot board outlines and drill map
    plot_drill_marks(&mut plotter, base);

    // Print a list of symbols used.
    let char_size = PCB_IU_SCALE.mm_to_iu(2.0); // text size in IUs
    let char_scale = (1.0f64).min(1.0 / scale);

    let text_width = kiround((char_size as f64 * char_scale) / 10.0);
    let mut intervalle = kiround(char_size as f64 * char_scale) + text_width;

    let mut plot_x = kiround(bbox_x as f64 + textmarginaftersymbol as f64 * char_scale);
    let mut plot_y = bbox_bottom + intervalle;

    let attrs = TextAttributes {
        stroke_width: text_width,
        angle: kicad_math::eda_angle::ANGLE_0,
        size: Vector2I::new(
            kiround(char_size as f64 * char_scale),
            kiround(char_size as f64 * char_scale),
        ),
        halign: GrTextHAlign::Left,
        valign: GrTextVAlign::Center,
        multiline: false,
        ..TextAttributes::default()
    };

    plotter.plot_text(
        Vector2I::new(plot_x, plot_y),
        COLOR4D_UNSPECIFIED,
        "Drill Map:",
        &attrs,
        None,
        FontMetrics::default_metrics(),
        None,
    );

    // Gerber has no page size: bottom_limit stays 0 (no column wrapping).
    let bottom_limit = 0;
    let mut max_line_len = 0;

    for (ii, tool) in base.tool_list.iter().enumerate() {
        if tool.total_count == 0 {
            continue;
        }

        plot_y += intervalle;

        if bottom_limit != 0 && plot_y + intervalle > bottom_limit {
            plot_y = bbox_bottom + intervalle;
            plot_x += max_line_len + PCB_IU_SCALE.mm_to_iu(10.0);
            max_line_len = 0;
        }

        let mut plot_diam = tool.diameter;

        // For markers plotted with the comment, keep marker size <= text height
        plot_diam = plot_diam.min(kiround(char_size as f64 * char_scale));
        let x = kiround(
            plot_x as f64 - textmarginaftersymbol as f64 * char_scale - plot_diam as f64 / 2.0,
        );
        let y = kiround(plot_y as f64 + char_size as f64 * char_scale);

        plotter.set_current_line_width(marker_best_pen_size(plot_diam), None);
        plotter.marker(Vector2I::new(x, y), plot_diam, ii as u32);
        plotter.set_current_line_width(-1, None);

        // List the diameter of each drill in mm and inches.
        let mut msg = format!(
            "{:.3}mm / {:.4}\" ",
            diameter_in_mm(tool.diameter as f64),
            diameter_in_inches(tool.diameter as f64)
        );

        // Now list how many holes and ovals are associated with each drill.
        let counts = if tool.total_count == 1 && tool.oval_count == 0 {
            "(1 hole)".to_owned()
        } else if tool.total_count == 1 {
            "(1 slot)".to_owned()
        } else if tool.oval_count == 0 {
            format!("({} holes)", tool.total_count)
        } else if tool.oval_count == 1 {
            format!("({} holes + 1 slot)", tool.total_count - 1)
        } else {
            format!(
                "({} holes + {} slots)",
                tool.total_count - tool.oval_count,
                tool.oval_count
            )
        };
        msg.push_str(&counts);

        if tool.hole_not_plated {
            msg.push_str(" (not plated)");
        }

        plotter.plot_text(
            Vector2I::new(plot_x, y),
            COLOR4D_UNSPECIFIED,
            &msg,
            &attrs,
            None,
            FontMetrics::default_metrics(),
            None,
        );

        // NOTE(kicad parity): `intervalle` is an int; the C++ adds the double
        // `1 * IU_PER_MM / scale` and truncates on assignment.
        intervalle = kiround(((char_size as f64 * char_scale) + text_width as f64) * 1.2);

        let min_interval = plot_diam as f64 + (PCB_IU_SCALE.iu_per_mm / scale) + text_width as f64;
        if (intervalle as f64) < min_interval {
            intervalle = min_interval as i32;
        }

        // Evaluate the text horizontal size, to know the maximal column size
        let text_len = (msg.chars().count() as f64
            * ((char_size as f64 * char_scale) + text_width as f64)) as i32;
        max_line_len = max_line_len.max(text_len + plot_diam);
    }

    plotter.end_plot();
    Ok(plotter.into_output())
}

/// `GENDRILL_WRITER_BASE::CreateMapFilesSet` (`gendrill_file_writer_base.cpp:305`).
///
/// Iterates the same hole sets as the drill-file writer (PTH/NPTH split when
/// `merge_pth_npth` is false) and returns one map per produced drill file,
/// named `<drill file stem>-drl_map.<ext>`.
pub fn create_map_files_set(
    base: &mut GendrillWriterBase<'_>,
    format: DrillMapFormat,
    generator_version: &str,
) -> Result<Vec<DrillMapFile>, DrillMapError> {
    if format != DrillMapFormat::Gerber {
        return Err(DrillMapError::UnsupportedFormat(format));
    }

    let f_b = (PcbLayerId::FCu, PcbLayerId::BCu);
    let mut hole_sets = base.get_unique_layer_pairs();

    // append a pair representing the NPTH set of holes, for separate drill files.
    if !base.merge_pth_npth {
        hole_sets.push(DrillSpan::new(PcbLayerId::FCu, PcbLayerId::BCu, false, true));
    }

    let mut files = Vec::new();

    for span in hole_sets {
        let doing_npth = if base.merge_pth_npth { false } else { span.is_non_plated_file };

        base.build_holes_list(&span, doing_npth);

        if base.holes_count() > 0 || doing_npth || span.pair() == f_b {
            let drill_name = base.get_drill_file_name(&span, doing_npth, base.merge_pth_npth);
            let stem = match drill_name.rfind('.') {
                Some(idx) => &drill_name[..idx],
                None => drill_name.as_str(),
            };
            let filename = format!("{stem}-drl_map.{}", format.extension());
            let bytes = gen_drill_map_file(base, format, generator_version)?;
            files.push(DrillMapFile { filename, bytes });
        }
    }

    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pen_sizes_match_cpp_constants() {
        // gen_drill_report_files.cpp:57-80
        assert_eq!(marker_best_pen_size(300_000), 100_000); // clamped to 0.1 mm
        assert_eq!(marker_best_pen_size(3_000_000), 300_000);
        assert_eq!(sketch_oval_best_pen_size(), 100_000);
        assert_eq!(default_pen_size(), 200_000);
    }

    #[test]
    fn map_extension() {
        assert_eq!(DrillMapFormat::Gerber.extension(), "gbr");
    }

    #[test]
    fn unsupported_formats_are_errors() {
        let board = Board::default();
        let mut base = GendrillWriterBase::new(&board);
        assert!(matches!(
            create_map_files_set(&mut base, DrillMapFormat::Pdf, "9.0.2"),
            Err(DrillMapError::UnsupportedFormat(DrillMapFormat::Pdf))
        ));
    }

    #[test]
    fn empty_board_produces_pth_and_npth_maps() {
        let board = Board { file_name: "/tmp/demo.kicad_pcb".to_owned(), ..Board::default() };
        let mut base = GendrillWriterBase::new(&board);
        base.drill_file_extension = "drl".to_owned();
        let files = create_map_files_set(&mut base, DrillMapFormat::Gerber, "9.0.2").unwrap();
        let names: Vec<_> = files.iter().map(|f| f.filename.as_str()).collect();
        assert_eq!(names, ["demo-PTH-drl_map.gbr", "demo-NPTH-drl_map.gbr"]);
        let text = String::from_utf8(files[0].bytes.clone()).unwrap();
        assert!(text.contains("%TF.FileFunction,Drillmap*%"));
        assert!(text.contains("%FSLAX45Y45*%"));
        assert!(text.trim_end().ends_with("M02*"));
    }
}
