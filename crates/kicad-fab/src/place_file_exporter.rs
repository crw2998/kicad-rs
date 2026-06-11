//! Footprint position (placement) file writer, ported from
//! `pcbnew/exporters/place_file_exporter.{h,cpp}`.
//!
//! Only `GenPositionData` (ASCII + CSV flavours) is ported — that is what the
//! `kicad-cli pcb export pos` ascii/csv path calls. The Gerber flavour
//! (`PLACEFILE_GERBER_WRITER`) is documented as deferred in COVERAGE.md.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_pcb::board::Board;
use kicad_pcb::footprint::{Footprint, FP_SMD};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::padstack::PadAttrib;

use crate::gendrill_excellon_writer::build_version;

const CONV_UNIT_INCH: f64 = 0.001; // multiplied by 1/IU_PER_MILS below
const CONV_UNIT_MM: f64 = 1.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectSide {
    NoSide,
    BackSide,
    FrontSide,
    BothSides,
}

struct ListMod<'a> {
    footprint: &'a Footprint,
    reference: String,
    value: String,
    layer: PcbLayerId,
}

/// `PLACE_FILE_EXPORTER` (`place_file_exporter.h`).
pub struct PlaceFileExporter<'a> {
    board: &'a Board,
    units_mm: bool,
    only_smd: bool,
    exclude_all_th: bool,
    exclude_dnp: bool,
    exclude_bom: bool,
    side: SelectSide,
    format_csv: bool,
    place_offset: kicad_math::vector2d::Vector2I,
    negate_bottom_x: bool,
}

impl<'a> PlaceFileExporter<'a> {
    /// `PLACE_FILE_EXPORTER::PLACE_FILE_EXPORTER` (`place_file_exporter.cpp:79`).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        board: &'a Board,
        units_mm: bool,
        only_smd: bool,
        exclude_all_th: bool,
        exclude_dnp: bool,
        exclude_bom: bool,
        top_side: bool,
        bottom_side: bool,
        format_csv: bool,
        use_aux_origin: bool,
        negate_bottom_x: bool,
    ) -> Self {
        let side = if top_side && bottom_side {
            SelectSide::BothSides
        } else if top_side {
            SelectSide::FrontSide
        } else if bottom_side {
            SelectSide::BackSide
        } else {
            SelectSide::NoSide
        };

        let place_offset = if use_aux_origin {
            board.design_settings.aux_origin
        } else {
            kicad_math::vector2d::Vector2I::new(0, 0)
        };

        PlaceFileExporter {
            board,
            units_mm,
            only_smd,
            exclude_all_th,
            exclude_dnp,
            exclude_bom,
            side,
            format_csv,
            place_offset,
            negate_bottom_x,
        }
    }

    fn conv_unit(&self) -> f64 {
        if self.units_mm {
            CONV_UNIT_MM / PCB_IU_SCALE.iu_per_mm
        } else {
            CONV_UNIT_INCH / PCB_IU_SCALE.iu_per_mils
        }
    }

    /// `PLACE_FILE_EXPORTER::GenPositionData` (`place_file_exporter.cpp:111`).
    pub fn gen_position_data(&self) -> String {
        let mut buffer = String::new();

        let mut len_ref_text = 8usize;
        let mut len_val_text = 8usize;
        let mut len_pkg_text = 16usize;

        let conv_unit = self.conv_unit();
        let unit_text = if self.units_mm {
            "## Unit = mm, Angle = deg.\n"
        } else {
            "## Unit = inches, Angle = deg.\n"
        };

        let mut list: Vec<ListMod> = Vec::new();

        for footprint in &self.board.footprints {
            if self.side != SelectSide::BothSides {
                if footprint.item.layer == PcbLayerId::BCu && self.side != SelectSide::BackSide {
                    continue;
                }
                if footprint.item.layer == PcbLayerId::FCu && self.side != SelectSide::FrontSide {
                    continue;
                }
            }

            if footprint.is_excluded_from_pos_files() {
                continue;
            }
            if self.only_smd && (footprint.attributes & FP_SMD) == 0 {
                continue;
            }
            if self.exclude_all_th && has_through_hole_pads(footprint) {
                continue;
            }
            if self.exclude_dnp && footprint.is_dnp() {
                continue;
            }
            if self.exclude_bom && footprint.is_excluded_from_bom() {
                continue;
            }

            let reference = footprint.reference().to_string();
            let value = unescape_string(footprint.value());
            let package = footprint.fpid.item_name.to_string();

            len_ref_text = len_ref_text.max(reference.chars().count());
            len_val_text = len_val_text.max(value.chars().count());
            len_pkg_text = len_pkg_text.max(package.chars().count());

            list.push(ListMod {
                footprint,
                reference,
                value,
                layer: footprint.item.layer,
            });
        }

        // sortFPlist: by side (top layer first => higher layer id first), then
        // reference (StrNumCmp natural order).
        if list.len() > 1 {
            list.sort_by(|a, b| {
                if a.layer == b.layer {
                    str_num_cmp(&a.reference, &b.reference)
                } else {
                    (b.layer as i32).cmp(&(a.layer as i32))
                }
            });
        }

        if self.format_csv {
            buffer.push_str("Ref,Val,Package,PosX,PosY,Rot,Side\n");

            for item in &list {
                let mut pos = item.footprint.pos;
                pos.x -= self.place_offset.x;
                pos.y -= self.place_offset.y;

                if item.layer == PcbLayerId::BCu && self.negate_bottom_x {
                    pos.x = -pos.x;
                }

                let side_name = if item.layer == PcbLayerId::FCu {
                    front_side_name()
                } else {
                    back_side_name()
                };

                buffer.push_str(&format!(
                    "\"{}\",\"{}\",\"{}\",{},{},{},{}\n",
                    item.reference,
                    item.value,
                    item.footprint.fpid.item_name,
                    fmt_f(pos.x as f64 * conv_unit),
                    fmt_f(-pos.y as f64 * conv_unit),
                    fmt_f(item.footprint.orientation.as_degrees()),
                    side_name
                ));
            }
        } else {
            buffer.push_str(&format!(
                "### Footprint positions - created on {} ###\n",
                kicad_plot::format::iso8601_datetime('T')
            ));
            buffer.push_str(&format!("### Printed by KiCad version {}\n", build_version()));
            buffer.push_str(unit_text);
            buffer.push_str("## Side : ");
            buffer.push_str(match self.side {
                SelectSide::BackSide => back_side_name(),
                SelectSide::FrontSide => front_side_name(),
                SelectSide::BothSides => "All",
                SelectSide::NoSide => "---",
            });
            buffer.push('\n');

            buffer.push_str(&format!(
                "{}  {}  {}  {:>9.9}  {:>9.9}  {:>8.8}  {}\n",
                pad_left_bytes("# Ref", len_ref_text),
                pad_left_bytes("Val", len_val_text),
                pad_left_bytes("Package", len_pkg_text),
                "PosX",
                "PosY",
                "Rot",
                "Side",
            ));

            for item in &list {
                let mut pos = item.footprint.pos;
                pos.x -= self.place_offset.x;
                pos.y -= self.place_offset.y;

                if item.layer == PcbLayerId::BCu && self.negate_bottom_x {
                    pos.x = -pos.x;
                }

                let reference = item.reference.replace(' ', "_");
                let value = item.value.replace(' ', "_");
                let package = item.footprint.fpid.item_name.replace(' ', "_");

                let side_name = if item.layer == PcbLayerId::FCu {
                    front_side_name()
                } else {
                    back_side_name()
                };

                buffer.push_str(&format!(
                    "{}  {}  {}  {:>9.4}  {:>9.4}  {:>8.4}  {}\n",
                    pad_left_bytes(&reference, len_ref_text),
                    pad_left_bytes(&value, len_val_text),
                    pad_left_bytes(&package, len_pkg_text),
                    pos.x as f64 * conv_unit,
                    -pos.y as f64 * conv_unit,
                    item.footprint.orientation.as_degrees(),
                    side_name,
                ));
            }

            buffer.push_str("## End\n");
        }

        buffer
    }

    /// `PLACE_FILE_EXPORTER::DecorateFilename` (`place_file_exporter.cpp:439`).
    pub fn decorate_filename(base_name: &str, front: bool, back: bool) -> String {
        if front && back {
            format!("{}-all", base_name)
        } else if front {
            format!("{}-{}", base_name, front_side_name())
        } else if back {
            format!("{}-{}", base_name, back_side_name())
        } else {
            base_name.to_string()
        }
    }
}

/// `%-*s` left-justify: the C/`printf` field width counts **bytes**, while the
/// width itself was computed from `wxString::length()` (character count).
/// Mirror both: pad with trailing spaces until the byte length reaches `width`.
fn pad_left_bytes(s: &str, width: usize) -> String {
    let mut out = s.to_string();
    while out.len() < width {
        out.push(' ');
    }
    out
}

fn front_side_name() -> &'static str {
    "top"
}

fn back_side_name() -> &'static str {
    "bottom"
}

fn has_through_hole_pads(footprint: &Footprint) -> bool {
    footprint
        .pads
        .iter()
        .any(|p| p.attribute == PadAttrib::Pth || p.attribute == PadAttrib::Npth)
}

/// `wxString::Format("%f", v)` — C `printf %f` is 6 decimal places.
fn fmt_f(v: f64) -> String {
    format!("{:.6}", v)
}

/// Minimal `UnescapeString` for the subset of escapes the value field can
/// carry. The board model already stores unescaped text for typical values, so
/// this is mostly a pass-through.
fn unescape_string(s: &str) -> String {
    s.to_string()
}

/// `StrNumCmp` natural-ish comparison used by `sortFPlist`. Mirrors the
/// case-sensitive numeric compare KiCad uses for references like `R10` > `R9`.
fn str_num_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(ca), Some(cb)) => {
                if ca.is_ascii_digit() && cb.is_ascii_digit() {
                    let mut na = String::new();
                    while let Some(c) = ai.peek().copied() {
                        if c.is_ascii_digit() {
                            na.push(c);
                            ai.next();
                        } else {
                            break;
                        }
                    }
                    let mut nb = String::new();
                    while let Some(c) = bi.peek().copied() {
                        if c.is_ascii_digit() {
                            nb.push(c);
                            bi.next();
                        } else {
                            break;
                        }
                    }
                    let va: u128 = na.parse().unwrap_or(0);
                    let vb: u128 = nb.parse().unwrap_or(0);
                    match va.cmp(&vb) {
                        std::cmp::Ordering::Equal => {}
                        ord => return ord,
                    }
                } else {
                    match ca.cmp(&cb) {
                        std::cmp::Ordering::Equal => {}
                        ord => return ord,
                    }
                    ai.next();
                    bi.next();
                }
            }
        }
    }
}
