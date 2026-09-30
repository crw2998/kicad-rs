//! Excellon (NC) drill file writer, ported from
//! `pcbnew/exporters/gendrill_excellon_writer.{h,cpp}`.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_math::trigo::rotate_point_about;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::Board;
use kicad_pcb::layer_ids::PcbLayerId;

use crate::gendrill_writer_base::{
    DrillSpan, GendrillWriterBase, HoleAttribute, HoleInfo, TypeFile, ZerosFmt,
};

/// `EXCELLON_WRITER` (`gendrill_excellon_writer.h`).
pub struct ExcellonWriter<'a> {
    base: GendrillWriterBase<'a>,
    mirror: bool,
    minimal_header: bool,
    use_route_mode_for_oval: bool,
    mantissa_length: usize,
    /// `GetBuildVersion()` override for the header lines (`None` keeps
    /// [`build_version`]); lets embedding hosts report their own build.
    generator_version: Option<String>,
}

/// Output of a single drill file: the destination filename (bare) and its bytes.
pub struct DrillFile {
    pub filename: String,
    pub contents: String,
}

impl<'a> ExcellonWriter<'a> {
    /// `EXCELLON_WRITER::EXCELLON_WRITER` (`gendrill_excellon_writer.cpp:63`).
    pub fn new(pcb: &'a Board) -> Self {
        let mut base = GendrillWriterBase::new(pcb);
        base.zero_format = ZerosFmt::Decimal;
        base.conversion_units = 0.0001;
        base.merge_pth_npth = false;
        base.drill_file_extension = "drl".to_string();
        ExcellonWriter {
            base,
            mirror: false,
            minimal_header: false,
            use_route_mode_for_oval: true,
            mantissa_length: 3,
            generator_version: None,
        }
    }

    /// `EXCELLON_WRITER::SetFormat` (`gendrill_excellon_writer.cpp:432`).
    pub fn set_format(&mut self, metric: bool, zeros: ZerosFmt, left_digits: i32, right_digits: i32) {
        self.base.units_metric = metric;
        self.base.zero_format = zeros;
        if metric {
            self.base.conversion_units = 1.0 / PCB_IU_SCALE.iu_per_mm;
        } else {
            self.base.conversion_units = 0.001 / PCB_IU_SCALE.iu_per_mils;
        }

        let left = if left_digits <= 0 {
            if metric {
                3
            } else {
                2
            }
        } else {
            left_digits
        };
        let right = if right_digits <= 0 {
            if metric {
                3
            } else {
                4
            }
        } else {
            right_digits
        };
        self.base.precision.lhs = left;
        self.base.precision.rhs = right;
    }

    /// `EXCELLON_WRITER::SetOptions` (`gendrill_excellon_writer.h`).
    pub fn set_options(&mut self, mirror: bool, minimal_header: bool, offset: Vector2I, merge: bool) {
        self.mirror = mirror;
        self.minimal_header = minimal_header;
        self.base.offset = offset;
        self.base.merge_pth_npth = merge;
    }

    /// Report `version` instead of [`build_version`] in the file header.
    pub fn set_generator_version(&mut self, version: impl Into<String>) {
        self.generator_version = Some(version.into());
    }

    fn generator_version(&self) -> String {
        self.generator_version.clone().unwrap_or_else(build_version)
    }

    pub fn set_route_mode_for_oval_holes(&mut self, use_route: bool) {
        self.use_route_mode_for_oval = use_route;
    }

    pub fn base_mut(&mut self) -> &mut GendrillWriterBase<'a> {
        &mut self.base
    }

    pub fn base(&self) -> &GendrillWriterBase<'a> {
        &self.base
    }

    /// `EXCELLON_WRITER::CreateDrillandMapFilesSet` (drill-file part),
    /// `gendrill_excellon_writer.cpp:78`. Returns the produced drill files.
    pub fn create_drill_files(&mut self) -> Vec<DrillFile> {
        let mut files = Vec::new();
        let f_b = (PcbLayerId::FCu, PcbLayerId::BCu);

        let mut hole_sets = self.base.get_unique_layer_pairs();
        if !self.base.merge_pth_npth {
            hole_sets.push(DrillSpan::new(PcbLayerId::FCu, PcbLayerId::BCu, false, true));
        }

        for span in hole_sets {
            let doing_npth = if self.base.merge_pth_npth {
                false
            } else {
                span.is_non_plated_file
            };

            self.base.build_holes_list(&span, doing_npth);

            if self.base.holes_count() > 0 || doing_npth || span.pair() == f_b {
                let filename = self.base.get_drill_file_name(&span, doing_npth, self.base.merge_pth_npth);

                let mut file_type = TypeFile::Pth;
                if span.pair() == f_b && !span.is_backdrill {
                    if self.base.merge_pth_npth {
                        file_type = TypeFile::Mixed;
                    } else if doing_npth {
                        file_type = TypeFile::Npth;
                    }
                }

                let contents = self.create_drill_file(&span, file_type);
                files.push(DrillFile { filename, contents });
            }
        }
        files
    }

    /// `EXCELLON_WRITER::createDrillFile` (`gendrill_excellon_writer.cpp:231`).
    fn create_drill_file(&mut self, span: &DrillSpan, holes_type: TypeFile) -> String {
        self.mantissa_length = if self.base.units_metric { 3 } else { 4 };

        let mut out = String::new();
        self.write_excellon_header(&mut out, span, holes_type);

        // Tool list.
        for (ii, tool) in self.base.tool_list.iter().enumerate() {
            if !self.minimal_header {
                write_hole_attribute(&mut out, tool.hole_attribute);
            }
            out.push_str(&format!(
                "T{}C{:.*}\n",
                ii + 1,
                self.mantissa_length,
                tool.diameter as f64 * self.base.conversion_units
            ));
        }

        out.push_str("%\n");
        out.push_str("G90\n");
        out.push_str("G05\n");

        // Round holes.
        let mut tool_reference = -2;
        for hole in &self.base.hole_list {
            if hole.hole_shape != 0 {
                continue;
            }
            if tool_reference != hole.tool_reference {
                tool_reference = hole.tool_reference;
                out.push_str(&format!("T{}\n", tool_reference));
            }

            let mut x0 = hole.hole_pos.x - self.base.offset.x;
            let mut y0 = hole.hole_pos.y - self.base.offset.y;
            // NOTE(kicad parity): drill coords use i64 intermediates implicitly
            // via the f64 scale; C++ stores into int and then scales.
            let _ = &mut x0;
            if !self.mirror {
                y0 = -y0;
            }
            let xt = x0 as f64 * self.base.conversion_units;
            let yt = y0 as f64 * self.base.conversion_units;
            out.push_str(&self.write_coordinates(xt, yt));
        }

        // Oblong holes.
        let mut tool_reference = -2;
        for hole in &self.base.hole_list {
            if hole.hole_shape == 0 {
                continue;
            }
            if tool_reference != hole.tool_reference {
                tool_reference = hole.tool_reference;
                out.push_str(&format!("T{}\n", tool_reference));
            }

            let diam = hole.hole_size.x.min(hole.hole_size.y);
            if diam == 0 {
                continue;
            }

            let (line0, linef) = self.oval_endpoints(hole);
            let xt = line0.x as f64 * self.base.conversion_units;
            let yt = line0.y as f64 * self.base.conversion_units;

            if self.use_route_mode_for_oval {
                out.push_str("G00");
            }
            let coord = self.write_coordinates(xt, yt);

            if !self.use_route_mode_for_oval {
                // Strip the trailing newline and append G85.
                let trimmed = coord.trim_end_matches(['\n', '\r']);
                out.push_str(trimmed);
                out.push_str("G85");
            } else {
                out.push_str(&coord);
                out.push_str("M15\nG01");
            }

            let xt = linef.x as f64 * self.base.conversion_units;
            let yt = linef.y as f64 * self.base.conversion_units;
            out.push_str(&self.write_coordinates(xt, yt));

            if self.use_route_mode_for_oval {
                out.push_str("M16\n");
            }
            out.push_str("G05\n");
        }

        out.push_str("M30\n");
        out
    }

    /// Compute the rotated start/end of an oblong hole, including the Y mirror,
    /// mirroring `gendrill_excellon_writer.cpp:359`.
    fn oval_endpoints(&self, hole: &HoleInfo) -> (Vector2I, Vector2I) {
        let xc = hole.hole_pos.x - self.base.offset.x;
        let yc = hole.hole_pos.y - self.base.offset.y;
        let mut p0 = Vector2I::new(xc, yc);
        let mut pf = Vector2I::new(xc, yc);

        if hole.hole_size.x < hole.hole_size.y {
            let delta = (hole.hole_size.y - hole.hole_size.x) / 2;
            p0.y -= delta;
            pf.y += delta;
        } else {
            let delta = (hole.hole_size.x - hole.hole_size.y) / 2;
            p0.x -= delta;
            pf.x += delta;
        }

        let centre = Vector2I::new(xc, yc);
        rotate_point_about(&mut p0, centre, hole.hole_orient);
        rotate_point_about(&mut pf, centre, hole.hole_orient);

        if !self.mirror {
            p0.y = -p0.y;
            pf.y = -pf.y;
        }
        (p0, pf)
    }

    /// `EXCELLON_WRITER::writeCoordinates` (`gendrill_excellon_writer.cpp:457`).
    fn write_coordinates(&self, mut x: f64, mut y: f64) -> String {
        let mut xpad = self.base.precision.lhs + self.base.precision.rhs;
        let mut ypad = xpad;

        match self.base.zero_format {
            ZerosFmt::Decimal => {
                let mut xs = format!("{:.*}", self.mantissa_length, x);
                let mut ys = format!("{:.*}", self.mantissa_length, y);
                trim_trailing_zeros(&mut xs);
                trim_trailing_zeros(&mut ys);
                format!("X{}Y{}\n", xs, ys)
            }
            ZerosFmt::SuppressLeading => {
                for _ in 0..self.base.precision.rhs {
                    x *= 10.0;
                    y *= 10.0;
                }
                format!("X{}Y{}\n", ki_round(x), ki_round(y))
            }
            ZerosFmt::SuppressTrailing => {
                for _ in 0..self.base.precision.rhs {
                    x *= 10.0;
                    y *= 10.0;
                }
                if x < 0.0 {
                    xpad += 1;
                }
                if y < 0.0 {
                    ypad += 1;
                }
                let mut xs = format!("{:0width$}", ki_round(x), width = xpad as usize);
                let mut ys = format!("{:0width$}", ki_round(y), width = ypad as usize);
                trim_trailing_int_zeros(&mut xs);
                trim_trailing_int_zeros(&mut ys);
                format!("X{}Y{}\n", xs, ys)
            }
            ZerosFmt::KeepZeros => {
                for _ in 0..self.base.precision.rhs {
                    x *= 10.0;
                    y *= 10.0;
                }
                if x < 0.0 {
                    xpad += 1;
                }
                if y < 0.0 {
                    ypad += 1;
                }
                let xs = format!("{:0width$}", ki_round(x), width = xpad as usize);
                let ys = format!("{:0width$}", ki_round(y), width = ypad as usize);
                format!("X{}Y{}\n", xs, ys)
            }
        }
    }

    /// `EXCELLON_WRITER::writeEXCELLONHeader` (`gendrill_excellon_writer.cpp:558`).
    fn write_excellon_header(&self, out: &mut String, span: &DrillSpan, holes_type: TypeFile) {
        out.push_str("M48\n");

        if !self.minimal_header {
            out.push_str(&format!(
                "; DRILL file {{KiCad {}}} date {}\n",
                self.generator_version(),
                kicad_plot::format::iso8601_datetime('T')
            ));

            let mut msg = String::from("; FORMAT={");
            if self.base.zero_format != ZerosFmt::Decimal {
                msg.push_str(&self.base.precision.precision_string());
            } else {
                msg.push_str("-:-");
            }
            msg.push_str("/ absolute / ");
            msg.push_str(if self.base.units_metric { "metric" } else { "inch" });
            msg.push_str(" / ");
            let zero_fmt = match self.base.zero_format {
                ZerosFmt::Decimal => "decimal",
                ZerosFmt::SuppressLeading => "suppress leading zeros",
                ZerosFmt::SuppressTrailing => "suppress trailing zeros",
                ZerosFmt::KeepZeros => "keep zeros",
            };
            msg.push_str(zero_fmt);
            msg.push_str("}\n");
            out.push_str(&msg);

            // TF.CreationDate (NC drill flavour). Volatile (normalized).
            out.push_str(&format!(
                "; #@! TF.CreationDate,{}\n",
                kicad_plot::format::iso8601_datetime('T')
            ));

            out.push_str(&format!(
                "; #@! TF.GenerationSoftware,Kicad,Pcbnew,{}\n",
                self.generator_version()
            ));

            out.push_str(&self.base.build_file_function_attribute_string(span, holes_type, true));
            out.push('\n');

            out.push_str("FMAT,2\n");
        }

        out.push_str(if self.base.units_metric { "METRIC" } else { "INCH" });
        match self.base.zero_format {
            ZerosFmt::Decimal => out.push('\n'),
            ZerosFmt::SuppressLeading => out.push_str(",TZ\n"),
            ZerosFmt::SuppressTrailing => out.push_str(",LZ\n"),
            ZerosFmt::KeepZeros => out.push('\n'),
        }
    }
}

/// `EXCELLON_WRITER::writeHoleAttribute` (`gendrill_excellon_writer.cpp:185`).
fn write_hole_attribute(out: &mut String, attribute: HoleAttribute) {
    let line = match attribute {
        HoleAttribute::HoleViaThrough => "; #@! TA.AperFunction,Plated,PTH,ViaDrill\n",
        HoleAttribute::HoleViaBuried => "; #@! TA.AperFunction,Plated,Buried,ViaDrill\n",
        HoleAttribute::HoleViaBackdrill => "; #@! TA.AperFunction,NonPlated,BackDrill\n",
        HoleAttribute::HolePad => "; #@! TA.AperFunction,Plated,PTH,ComponentDrill\n",
        HoleAttribute::HolePadCastellated => {
            "; #@! TA.AperFunction,Plated,PTH,CastelletedDrill\n"
        }
        HoleAttribute::HolePadPressfit => {
            "; #@! TA.AperFunction,Plated,PTH,ComponentDrill,PressFit\n"
        }
        HoleAttribute::HoleMechanical => "; #@! TA.AperFunction,NonPlated,NPTH,ComponentDrill\n",
        HoleAttribute::HoleUnknown => "; #@! TD\n",
    };
    out.push_str(line);
}

/// Remove useless trailing zeros (decimal format), keeping one digit after the
/// decimal separator (`gendrill_excellon_writer.cpp:482`).
fn trim_trailing_zeros(s: &mut String) {
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.push('0');
    }
}

/// Remove trailing zeros from an all-integer field, never emptying it
/// (suppress-trailing format, `gendrill_excellon_writer.cpp:524`).
fn trim_trailing_int_zeros(s: &mut String) {
    while s.len() > 1 && s.ends_with('0') {
        s.pop();
    }
}

/// `KiROUND` for the drill coordinate rounding (round half away from zero).
fn ki_round(v: f64) -> i64 {
    if v >= 0.0 {
        (v + 0.5) as i64
    } else {
        (v - 0.5) as i64
    }
}

/// `GetBuildVersion()`. Pinned to the system oracle's reported version so the
/// non-volatile header lines byte-match `kicad-cli`. Overridable for hosts that
/// report a different package suffix.
pub fn build_version() -> String {
    std::env::var("KICAD_FAB_VERSION").unwrap_or_else(|_| "9.0.2".to_string())
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::gendrill_writer_base::ZerosFmt;
    use kicad_pcb::board::Board;

    #[test]
    fn round_half_away_from_zero() {
        assert_eq!(ki_round(1.5), 2);
        assert_eq!(ki_round(-1.5), -2);
        assert_eq!(ki_round(2.4), 2);
        assert_eq!(ki_round(-2.4), -2);
    }

    #[test]
    fn decimal_trailing_zero_trim() {
        let mut s = String::from("1.230");
        trim_trailing_zeros(&mut s);
        assert_eq!(s, "1.23");
        let mut s = String::from("5.000");
        trim_trailing_zeros(&mut s);
        assert_eq!(s, "5.0"); // keep one digit after the separator
    }

    /// `writeCoordinates` decimal / keep-zeros / suppress-leading / trailing
    /// (`gendrill_excellon_writer.cpp:457`). Mirrors a positive X and a
    /// negative Y as the writer would after the Y mirror.
    #[test]
    fn write_coordinates_formats() {
        let board = Board::default();
        let mut w = ExcellonWriter::new(&board);

        // mm metric, decimal
        w.set_format(true, ZerosFmt::Decimal, 3, 3);
        w.mantissa_length = 3;
        assert_eq!(w.write_coordinates(124.669, -74.831), "X124.669Y-74.831\n");
        assert_eq!(w.write_coordinates(127.46, -70.0), "X127.46Y-70.0\n");

        // keep-zeros: lhs=3 rhs=3 -> 6 digit fields, sign-aware padding
        w.set_format(true, ZerosFmt::KeepZeros, 3, 3);
        assert_eq!(w.write_coordinates(124.669, -74.831), "X124669Y-074831\n");

        // suppress-leading
        w.set_format(true, ZerosFmt::SuppressLeading, 3, 3);
        assert_eq!(w.write_coordinates(124.669, -74.831), "X124669Y-74831\n");

        // suppress-trailing (gendrill_excellon_writer.cpp:505).
        // x: 127.46*10^3=127460 -> "%06d"="127460" -> trim trailing 0s -> "12746".
        // y: -70.0*10^3=-70000; ypad=lhs+rhs+1(sign)=7 -> "%07d"="-070000";
        // trailing-0 truncate stops at the first non-'0' ('7'), leaving the
        // padding leading zero after the sign: "-07".
        w.set_format(true, ZerosFmt::SuppressTrailing, 3, 3);
        assert_eq!(w.write_coordinates(127.46, -70.0), "X12746Y-07\n");
    }
}
