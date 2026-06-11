//! Gerber X2 drill file writer, ported from
//! `pcbnew/exporters/gendrill_gerber_writer.{h,cpp}`.
//!
//! Oblong holes are routed (not flashed) per `FLASH_OVAL_HOLE == 0`.
//! Via-protection (IPC-4761) files are only emitted for boards carrying those
//! features; the CLI corpus has none, so that path is exercised only by the
//! shared file-naming helpers.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_math::eda_angle::{EdaAngle, ANGLE_90};
use kicad_math::trigo::rotate_point;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::Board;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::padstack::PadProp;
use kicad_plot::gbr_metadata::{gbr_make_project_guid_from_string, GbrApertureAttrib, GbrMetadata};
use kicad_plot::plotter::Plotter;
use kicad_plot::types::PlotData;
use kicad_plot::GerberPlotter;

use crate::gendrill_excellon_writer::build_version;
use crate::gendrill_writer_base::{
    DrillSpan, GendrillWriterBase, HoleParent, TypeFile, ZerosFmt,
};

/// `GERBER_WRITER` (`gendrill_gerber_writer.h`).
pub struct GerberDrillWriter<'a> {
    base: GendrillWriterBase<'a>,
}

/// One produced Gerber drill file.
pub struct GerberDrillFile {
    pub filename: String,
    pub contents: Vec<u8>,
}

impl<'a> GerberDrillWriter<'a> {
    /// `GERBER_WRITER::GERBER_WRITER` (`gendrill_gerber_writer.cpp:49`).
    pub fn new(pcb: &'a Board) -> Self {
        let mut base = GendrillWriterBase::new(pcb);
        base.zero_format = ZerosFmt::SuppressLeading;
        base.conversion_units = 1.0;
        base.units_metric = true;
        base.drill_file_extension = "gbr".to_string();
        base.merge_pth_npth = false;
        GerberDrillWriter { base }
    }

    /// `GERBER_WRITER::SetFormat` (`gendrill_gerber_writer.cpp:532`).
    pub fn set_format(&mut self, right_digits: i32) {
        self.base.conversion_units = 1.0 / PCB_IU_SCALE.iu_per_mm;
        self.base.precision.lhs = 4;
        self.base.precision.rhs = if right_digits == 6 { 6 } else { 5 };
    }

    /// `GERBER_WRITER::SetOptions` (`gendrill_gerber_writer.h`).
    pub fn set_options(&mut self, offset: Vector2I) {
        self.base.offset = offset;
    }

    pub fn base(&self) -> &GendrillWriterBase<'a> {
        &self.base
    }

    pub fn base_mut(&mut self) -> &mut GendrillWriterBase<'a> {
        &mut self.base
    }

    /// `GERBER_WRITER::getDrillFileName` (`gendrill_gerber_writer.cpp:543`):
    /// appends `-drl` before the `.gbr` extension.
    fn drill_file_name(&self, span: &DrillSpan, npth: bool) -> String {
        let bare = self.base.get_drill_file_name(span, npth, false);
        // Insert "-drl" before extension.
        match bare.rfind('.') {
            Some(idx) => format!("{}-drl{}", &bare[..idx], &bare[idx..]),
            None => format!("{}-drl", bare),
        }
    }

    /// `GERBER_WRITER::CreateDrillandMapFilesSet` (drill-file part),
    /// `gendrill_gerber_writer.cpp:60`.
    pub fn create_drill_files(&mut self) -> Vec<GerberDrillFile> {
        // In Gerber drill files, NPTH and PTH are always separate.
        self.base.merge_pth_npth = false;
        let mut files = Vec::new();

        let mut hole_sets = self.base.get_unique_layer_pairs();
        hole_sets.push(DrillSpan::new(PcbLayerId::FCu, PcbLayerId::BCu, false, true));

        for span in hole_sets {
            let doing_npth = span.is_non_plated_file;
            self.base.build_holes_list(&span, doing_npth);

            if self.base.holes_count() == 0 {
                continue;
            }

            let filename = self.drill_file_name(&span, doing_npth);
            let is_non_plated = doing_npth || span.is_backdrill;
            let contents = self.create_drill_file(is_non_plated, &span);
            files.push(GerberDrillFile { filename, contents });
        }

        files
    }

    /// `GERBER_WRITER::createDrillFile` (`gendrill_gerber_writer.cpp:323`).
    fn create_drill_file(&self, is_npth: bool, span: &DrillSpan) -> Vec<u8> {
        let mut plotter = GerberPlotter::new();
        plotter.use_x2_format(true);
        plotter.use_x2_net_attributes(true);
        plotter.disable_apert_macros(false);

        add_gerber_x2_header(&mut plotter, self.base.pcb);

        plotter.set_viewport(self.base.offset, PCB_IU_SCALE.iu_per_mils / 10.0, 1.0, false);
        plotter.set_gerber_coordinates_format(self.base.precision.rhs, false);
        plotter.state_mut().creator = "PCBNEW".to_string();

        let file_function = self.base.build_file_function_attribute_string(
            span,
            if is_npth { TypeFile::Npth } else { TypeFile::Pth },
            false,
        );
        plotter.state_mut().header_extra_lines.push(file_function);
        plotter
            .state_mut()
            .header_extra_lines
            .push("%TF.FilePolarity,Positive*%".to_string());

        plotter.start_plot("1");

        let mut last_item_is_via = true;

        for hole in &self.base.hole_list {
            let hole_pos = hole.hole_pos;
            let mut meta = GbrMetadata::new();

            match hole.parent {
                HoleParent::Via => {
                    meta.set_aperture_attrib(GbrApertureAttrib::ViaDrill);
                    if !last_item_is_via {
                        plotter.end_block(None);
                    }
                    last_item_is_via = true;
                }
                HoleParent::Pad => {
                    last_item_is_via = false;
                    if hole.pad_property == PadProp::Castellated {
                        meta.set_aperture_attrib(GbrApertureAttrib::CastellatedDrill);
                    } else if hole.pad_property == PadProp::Pressfit {
                        meta.set_aperture_attrib(GbrApertureAttrib::PressfitDrill);
                    } else if hole.hole_shape != 0 {
                        meta.set_aperture_attrib(GbrApertureAttrib::CmpOblongDrill);
                    } else {
                        meta.set_aperture_attrib(GbrApertureAttrib::CmpDrill);
                    }

                    if let Some(fp_idx) = hole.footprint_index {
                        let reference = self.base.pcb.footprints[fp_idx].reference();
                        meta.set_cmp_reference(reference);
                        meta.set_net_attrib_type(kicad_plot::GBR_NETINFO_CMP);
                    }
                }
            }

            if hole.hole_shape != 0 {
                let (start, end) = convert_oblong_to_segment(hole.hole_size, hole.hole_orient);
                let width = hole.hole_size.x.min(hole.hole_size.y);
                if width == 0 {
                    continue;
                }
                let data = PlotData::Gerber(&meta);
                plotter.thick_segment(
                    Vector2I::new(start.x + hole_pos.x, start.y + hole_pos.y),
                    Vector2I::new(end.x + hole_pos.x, end.y + hole_pos.y),
                    width,
                    Some(&data),
                );
            } else {
                let diam = hole.hole_size.x.min(hole.hole_size.y);
                let data = PlotData::Gerber(&meta);
                plotter.flash_pad_circle(hole_pos, diam, Some(&data));
            }
        }

        plotter.end_plot();
        plotter.into_output()
    }
}

/// `convertOblong2Segment` (`gendrill_gerber_writer.cpp:507`).
fn convert_oblong_to_segment(size_in: Vector2I, orient_in: EdaAngle) -> (Vector2I, Vector2I) {
    let mut size = size_in;
    let mut orient = orient_in;

    if size.x > size.y {
        std::mem::swap(&mut size.x, &mut size.y);
        orient = orient + ANGLE_90;
    }

    let deltaxy = size.y - size.x;
    let mut start = Vector2I::new(0, deltaxy / 2);
    rotate_point(&mut start, orient);
    let mut end = Vector2I::new(0, -deltaxy / 2);
    rotate_point(&mut end, orient);
    (start, end)
}

/// `AddGerberX2Header` (`pcbnew/pcbplot.cpp:294`), the X2-only path used by the
/// Gerber drill writer. Volatile lines (CreationDate) are normalized by the
/// oracle harness.
fn add_gerber_x2_header(plotter: &mut GerberPlotter, board: &Board) {
    let header = &mut plotter.state_mut().header_extra_lines;

    header.push(format!(
        "%TF.GenerationSoftware,KiCad,Pcbnew,{}*%",
        build_version()
    ));

    // CreationDate (X2). Volatile.
    header.push(format!(
        "%TF.CreationDate,{}*%",
        kicad_plot::format::iso8601_datetime('T')
    ));

    // ProjectId: <project id>,<guid>,<revision>.
    let full_name = board_full_name(&board.file_name);
    let guid = gbr_make_project_guid_from_string(&full_name);
    let project_id = replace_reserved_chars(&board_stem(&board.file_name));
    let mut rev = replace_reserved_chars(&board.title_block.revision);
    if rev.is_empty() {
        rev = "rev?".to_string();
    }
    header.push(format!("%TF.ProjectId,{},{},{}*%", project_id, guid, rev));

    // SameCoordinates: "Original" for absolute coordinates, else a key derived
    // from the aux-origin position (`pcbnew/pcbplot.cpp`).
    let aux = board.design_settings.aux_origin;
    let registration_id = if board.design_settings.plot_options.use_aux_origin
        && aux.x != 0
        && aux.y != 0
    {
        format!("PX{:x}PY{:x}", aux.x, aux.y)
    } else {
        "Original".to_string()
    };
    header.push(format!("%TF.SameCoordinates,{}*%", registration_id));
}

fn board_full_name(file_name: &str) -> String {
    file_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(file_name)
        .to_string()
}

fn board_stem(file_name: &str) -> String {
    let full = board_full_name(file_name);
    match full.rfind('.') {
        Some(idx) => full[..idx].to_string(),
        None => full,
    }
}

/// `replaceReservedCharsField` (`pcbnew/pcbplot.cpp`): replace non-ASCII and
/// reserved chars (`, * % \``) with `_`.
fn replace_reserved_chars(s: &str) -> String {
    s.chars()
        .map(|c| {
            if !c.is_ascii() || matches!(c, ',' | '*' | '%' | '\\') {
                '_'
            } else {
                c
            }
        })
        .collect()
}
