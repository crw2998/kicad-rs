//! Shared drill-file generation helpers, ported from
//! `pcbnew/exporters/gendrill_writer_base.{h,cpp}`.
//!
//! Provides the hole-list / tool-list build (`buildHolesList`), the layer-pair
//! enumeration (`getUniqueLayerPairs`), file-name and `.FileFunction` attribute
//! construction shared by the Excellon and Gerber drill writers, and the drill
//! report (`GenDrillReportFile`).
//!
//! The drill *map* (`genDrillMapFile`) lives in `drill_map.rs`.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_math::eda_angle::{EdaAngle, ANGLE_0};
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::padstack::{PadAttrib, PadDrillShape, PadProp};

/// `HOLE_ATTRIBUTE` (`gendrill_writer_base.h:55`). Discriminants pinned so the
/// `<` ordering used by `cmpHoleSorting` matches the C++ enum order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum HoleAttribute {
    HoleUnknown = 0,
    HoleViaThrough = 1,
    HoleViaBuried = 2,
    HoleViaBackdrill = 3,
    HolePad = 4,
    HolePadCastellated = 5,
    HolePadPressfit = 6,
    HoleMechanical = 7,
}

/// Which item produced a hole (used by the Gerber writer to pick aperture
/// attributes and component references).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoleParent {
    Via,
    Pad,
}

/// `HOLE_INFO` (`gendrill_writer_base.h:116`). Only the fields exercised by the
/// CLI drill exporters are carried over (backdrill / post-machining / via
/// protection features are tracked where the board model exposes them).
#[derive(Debug, Clone)]
pub struct HoleInfo {
    pub parent: HoleParent,
    /// Index of the parent footprint (for pads), used to fetch the reference.
    pub footprint_index: Option<usize>,
    pub hole_diameter: i32,
    pub tool_reference: i32,
    pub hole_size: Vector2I,
    pub hole_orient: EdaAngle,
    /// 0 = round, 1 = oval/oblong.
    pub hole_shape: i32,
    pub hole_pos: Vector2I,
    pub hole_bottom_layer: PcbLayerId,
    pub hole_top_layer: PcbLayerId,
    pub hole_not_plated: bool,
    pub hole_attribute: HoleAttribute,
    pub hole_filled: bool,
    pub hole_capped: bool,
    pub hole_top_covered: bool,
    pub hole_bot_covered: bool,
    pub hole_top_plugged: bool,
    pub hole_bot_plugged: bool,
    pub hole_top_tented: bool,
    pub hole_bot_tented: bool,
    pub pad_property: PadProp,
}

/// `DRILL_TOOL` (`gendrill_writer_base.h:81`).
#[derive(Debug, Clone)]
pub struct DrillTool {
    pub diameter: i32,
    pub total_count: i32,
    pub oval_count: i32,
    pub hole_not_plated: bool,
    pub hole_attribute: HoleAttribute,
}

pub type DrillLayerPair = (PcbLayerId, PcbLayerId);

/// `DRILL_SPAN` (`gendrill_writer_base.h:196`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrillSpan {
    pub start_layer: PcbLayerId,
    pub end_layer: PcbLayerId,
    pub is_backdrill: bool,
    pub is_non_plated_file: bool,
}

impl DrillSpan {
    pub fn new(
        start_layer: PcbLayerId,
        end_layer: PcbLayerId,
        is_backdrill: bool,
        is_non_plated: bool,
    ) -> Self {
        DrillSpan {
            start_layer,
            end_layer,
            is_backdrill,
            is_non_plated_file: is_non_plated,
        }
    }

    pub fn top_layer(&self) -> PcbLayerId {
        if (self.start_layer as i32) < (self.end_layer as i32) {
            self.start_layer
        } else {
            self.end_layer
        }
    }

    pub fn bottom_layer(&self) -> PcbLayerId {
        if (self.start_layer as i32) < (self.end_layer as i32) {
            self.end_layer
        } else {
            self.start_layer
        }
    }

    pub fn pair(&self) -> DrillLayerPair {
        (self.top_layer(), self.bottom_layer())
    }
}

impl PartialOrd for DrillSpan {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for DrillSpan {
    /// `DRILL_SPAN::operator<` (`gendrill_writer_base.h:240`).
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering::*;
        let a_top = self.top_layer() as i32;
        let b_top = other.top_layer() as i32;
        if a_top != b_top {
            return a_top.cmp(&b_top);
        }
        let a_bot = self.bottom_layer() as i32;
        let b_bot = other.bottom_layer() as i32;
        if a_bot != b_bot {
            return a_bot.cmp(&b_bot);
        }
        if self.is_backdrill != other.is_backdrill {
            // is_backdrill && !other => Less
            return if self.is_backdrill { Less } else { Greater };
        }
        if self.is_non_plated_file != other.is_non_plated_file {
            return if self.is_non_plated_file { Less } else { Greater };
        }
        if self.start_layer as i32 != other.start_layer as i32 {
            return (self.start_layer as i32).cmp(&(other.start_layer as i32));
        }
        (self.end_layer as i32).cmp(&(other.end_layer as i32))
    }
}

/// `ZEROS_FMT` (`gendrill_writer_base.h:300`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZerosFmt {
    Decimal = 0,
    SuppressLeading = 1,
    SuppressTrailing = 2,
    KeepZeros = 3,
}

/// `TYPE_FILE` (`gendrill_writer_base.h:307`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeFile {
    Pth,
    Npth,
    Mixed,
}

/// `DRILL_PRECISION` (`gendrill_writer_base.h:270`).
#[derive(Debug, Clone, Copy)]
pub struct DrillPrecision {
    pub lhs: i32,
    pub rhs: i32,
}

impl DrillPrecision {
    pub fn new(lhs: i32, rhs: i32) -> Self {
        DrillPrecision { lhs, rhs }
    }

    pub fn precision_string(&self) -> String {
        format!("{}:{}", self.lhs, self.rhs)
    }
}

impl Default for DrillPrecision {
    fn default() -> Self {
        DrillPrecision { lhs: 2, rhs: 4 }
    }
}

/// Common state shared by the Excellon and Gerber drill writers, mirroring the
/// protected members of `GENDRILL_WRITER_BASE`.
pub struct GendrillWriterBase<'a> {
    pub pcb: &'a Board,
    pub units_metric: bool,
    pub zero_format: ZerosFmt,
    pub precision: DrillPrecision,
    pub conversion_units: f64,
    pub offset: Vector2I,
    pub merge_pth_npth: bool,
    pub hole_list: Vec<HoleInfo>,
    pub tool_list: Vec<DrillTool>,
    pub drill_file_extension: String,
}

/// `cmpHoleSorting` (`gendrill_writer_base.cpp:57`).
fn cmp_hole_sorting(a: &HoleInfo, b: &HoleInfo) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    if a.hole_not_plated != b.hole_not_plated {
        // return b.m_Hole_NotPlated  => true means a<b
        return if b.hole_not_plated { Less } else { Greater };
    }
    if a.hole_diameter != b.hole_diameter {
        return a.hole_diameter.cmp(&b.hole_diameter);
    }
    if a.hole_attribute != b.hole_attribute {
        return a.hole_attribute.cmp(&b.hole_attribute);
    }
    if a.hole_pos.x != b.hole_pos.x {
        return a.hole_pos.x.cmp(&b.hole_pos.x);
    }
    a.hole_pos.y.cmp(&b.hole_pos.y)
}

impl<'a> GendrillWriterBase<'a> {
    pub fn new(pcb: &'a Board) -> Self {
        GendrillWriterBase {
            pcb,
            units_metric: true,
            zero_format: ZerosFmt::Decimal,
            precision: DrillPrecision::default(),
            conversion_units: 1.0,
            offset: Vector2I::new(0, 0),
            merge_pth_npth: false,
            hole_list: Vec::new(),
            tool_list: Vec::new(),
            drill_file_extension: String::new(),
        }
    }

    fn iter_vias(&self) -> impl Iterator<Item = &kicad_pcb::pcb_track::PcbVia> {
        self.pcb.tracks.iter().filter_map(|t| match t {
            TrackItem::Via(v) => Some(v.as_ref()),
            _ => None,
        })
    }

    /// `GENDRILL_WRITER_BASE::buildHolesList` (`gendrill_writer_base.cpp:80`).
    ///
    /// Backdrill spans are not produced by the CLI corpus (the board model
    /// exposes no secondary/tertiary drill props), so the backdrill branch is
    /// intentionally omitted; through/blind/buried via holes and pad holes are
    /// ported faithfully.
    pub fn build_holes_list(&mut self, span: &DrillSpan, generate_npth: bool) {
        self.hole_list.clear();
        self.tool_list.clear();

        // Copy the board reference so the field borrows below are disjoint from
        // the `self.hole_list` mutation.
        let pcb: &Board = self.pcb;

        let f_b = (PcbLayerId::FCu, PcbLayerId::BCu);

        if !generate_npth && !span.is_backdrill {
            let via_holes: Vec<HoleInfo> = pcb
                .tracks
                .iter()
                .filter_map(|t| match t {
                    TrackItem::Via(v) => Some(v.as_ref()),
                    _ => None,
                })
                .filter_map(|via| {
                    let hole_sz = match via.drill_value() {
                        Some(v) if v != 0 => v,
                        _ => return None,
                    };

                    let (top, bottom) = via.layer_pair();
                    let top = top.unwrap_or(PcbLayerId::FCu);
                    let bottom = bottom.unwrap_or(PcbLayerId::BCu);

                    // Skip vias not on the current layer pair (order independent).
                    if (top, bottom) != span.pair() && (bottom, top) != span.pair() {
                        return None;
                    }

                    let attr = if span.pair() == f_b {
                        HoleAttribute::HoleViaThrough
                    } else {
                        HoleAttribute::HoleViaBuried
                    };

                    Some(HoleInfo {
                    parent: HoleParent::Via,
                    footprint_index: None,
                    hole_diameter: hole_sz,
                    tool_reference: -1,
                    hole_size: Vector2I::new(hole_sz, hole_sz),
                    hole_orient: ANGLE_0,
                    hole_shape: 0,
                    hole_pos: via.track.start,
                    hole_bottom_layer: bottom,
                    hole_top_layer: top,
                    hole_not_plated: false,
                    hole_attribute: attr,
                    hole_filled: via.padstack.drill.is_filled.unwrap_or(false),
                    hole_capped: via.padstack.drill.is_capped.unwrap_or(false),
                    hole_top_covered: false,
                    hole_bot_covered: false,
                    hole_top_plugged: false,
                    hole_bot_plugged: false,
                    hole_top_tented: false,
                    hole_bot_tented: false,
                    pad_property: PadProp::None,
                    })
                })
                .collect();
            self.hole_list.extend(via_holes);
        }

        if !span.is_backdrill && span.pair() == f_b {
            for (fp_idx, footprint) in pcb.footprints.iter().enumerate() {
                for pad in &footprint.pads {
                    if !self.merge_pth_npth {
                        let is_npth = pad.attribute == PadAttrib::Npth;
                        if !generate_npth && is_npth {
                            continue;
                        }
                        if generate_npth && !is_npth {
                            continue;
                        }
                    }

                    if pad.padstack.drill.size.x == 0 {
                        continue;
                    }

                    let not_plated = pad.attribute == PadAttrib::Npth;
                    let attribute = if not_plated {
                        HoleAttribute::HoleMechanical
                    } else if pad.property == PadProp::Castellated {
                        HoleAttribute::HolePadCastellated
                    } else if pad.property == PadProp::Pressfit {
                        HoleAttribute::HolePadPressfit
                    } else {
                        HoleAttribute::HolePad
                    };

                    let drill = pad.padstack.drill.size;
                    let diameter = drill.x.min(drill.y);
                    let mut shape = 0;
                    if pad.padstack.drill.shape != PadDrillShape::Circle && drill.x != drill.y {
                        shape = 1;
                    }

                    self.hole_list.push(HoleInfo {
                        parent: HoleParent::Pad,
                        footprint_index: Some(fp_idx),
                        hole_diameter: diameter,
                        tool_reference: -1,
                        hole_size: drill,
                        hole_orient: pad.padstack.orientation,
                        hole_shape: shape,
                        hole_pos: pad.pos,
                        hole_bottom_layer: PcbLayerId::BCu,
                        hole_top_layer: PcbLayerId::FCu,
                        hole_not_plated: not_plated,
                        hole_attribute: attribute,
                        hole_filled: false,
                        hole_capped: false,
                        hole_top_covered: false,
                        hole_bot_covered: false,
                        hole_top_plugged: false,
                        hole_bot_plugged: false,
                        hole_top_tented: false,
                        hole_bot_tented: false,
                        pad_property: pad.property,
                    });
                }
            }
        }

        self.hole_list.sort_by(cmp_hole_sorting);

        // Build the tool list.
        let mut last_hole: i32 = -1;
        let mut last_notplated = false;
        let mut last_attribute = HoleAttribute::HoleUnknown;

        for ii in 0..self.hole_list.len() {
            let (diameter, not_plated, attribute, shape) = {
                let h = &self.hole_list[ii];
                (h.hole_diameter, h.hole_not_plated, h.hole_attribute, h.hole_shape)
            };

            if diameter != last_hole || not_plated != last_notplated || attribute != last_attribute {
                self.tool_list.push(DrillTool {
                    diameter,
                    total_count: 0,
                    oval_count: 0,
                    hole_not_plated: not_plated,
                    hole_attribute: attribute,
                });
                last_hole = diameter;
                last_notplated = not_plated;
                last_attribute = attribute;
            }

            let jj = self.tool_list.len();
            if jj == 0 {
                continue;
            }
            self.hole_list[ii].tool_reference = jj as i32;
            let tool = self.tool_list.last_mut().unwrap();
            tool.total_count += 1;
            if shape != 0 {
                tool.oval_count += 1;
            }
        }
    }

    pub fn holes_count(&self) -> usize {
        self.hole_list.len()
    }

    /// `GENDRILL_WRITER_BASE::getUniqueLayerPairs` (`gendrill_writer_base.cpp:381`).
    pub fn get_unique_layer_pairs(&self) -> Vec<DrillSpan> {
        use std::collections::BTreeSet;
        let f_b = (PcbLayerId::FCu, PcbLayerId::BCu);
        let mut unique: BTreeSet<DrillSpan> = BTreeSet::new();

        for via in self.iter_vias() {
            let (top, bottom) = via.layer_pair();
            let top = top.unwrap_or(PcbLayerId::FCu);
            let bottom = bottom.unwrap_or(PcbLayerId::BCu);
            if (top, bottom) != f_b {
                unique.insert(DrillSpan::new(top, bottom, false, false));
            }
        }

        let mut ret = vec![DrillSpan::new(PcbLayerId::FCu, PcbLayerId::BCu, false, false)];
        for span in unique {
            if span.is_backdrill || span.pair() != f_b {
                ret.push(span);
            }
        }
        ret
    }

    /// `GENDRILL_WRITER_BASE::layerName` (`gendrill_writer_base.cpp:431`).
    pub fn layer_name(layer: PcbLayerId) -> String {
        match layer {
            PcbLayerId::FCu => "front".to_string(),
            PcbLayerId::BCu => "back".to_string(),
            _ => {
                let ly_id = (layer as i32 - PcbLayerId::BCu as i32) / 2;
                format!("in{}", ly_id)
            }
        }
    }

    /// `GENDRILL_WRITER_BASE::layerPairName` (`gendrill_writer_base.cpp:450`).
    pub fn layer_pair_name(pair: DrillLayerPair) -> String {
        format!("{}-{}", Self::layer_name(pair.0), Self::layer_name(pair.1))
    }

    /// Board file base name (without directory or extension), used for output
    /// file-name composition.
    pub fn board_base_name(&self) -> String {
        let full = &self.pcb.file_name;
        let stem = full.rsplit(['/', '\\']).next().unwrap_or(full);
        match stem.rfind('.') {
            Some(idx) => stem[..idx].to_string(),
            None => stem.to_string(),
        }
    }

    /// `GENDRILL_WRITER_BASE::getDrillFileName` (`gendrill_writer_base.cpp:460`),
    /// returning the bare filename (`<base><extend>.<ext>`).
    pub fn get_drill_file_name(&self, span: &DrillSpan, npth: bool, merge: bool) -> String {
        let f_b = (PcbLayerId::FCu, PcbLayerId::BCu);
        let extend = if npth {
            "-NPTH".to_string()
        } else if span.pair() == f_b {
            if !merge {
                "-PTH".to_string()
            } else {
                String::new()
            }
        } else {
            format!("-{}", Self::layer_pair_name(span.pair()))
        };

        format!("{}{}.{}", self.board_base_name(), extend, self.drill_file_extension)
    }

    /// `GENDRILL_WRITER_BASE::BuildFileFunctionAttributeString`
    /// (`gendrill_writer_base.cpp:622`).
    pub fn build_file_function_attribute_string(
        &self,
        span: &DrillSpan,
        hole_type: TypeFile,
        compat_nc_drill: bool,
    ) -> String {
        let mut text = String::new();
        if compat_nc_drill {
            text.push_str("; #@! ");
        } else {
            text.push('%');
        }
        text.push_str("TF.FileFunction,");

        if span.is_backdrill || hole_type == TypeFile::Npth {
            text.push_str("NonPlated,");
        } else if hole_type == TypeFile::Mixed {
            text.push_str("MixedPlating,");
        } else {
            text.push_str("Plated,");
        }

        let cu_count = self.pcb.copper_layer_count();
        let to_gerber = |layer: PcbLayerId| -> i32 {
            if layer == PcbLayerId::FCu {
                1
            } else if layer == PcbLayerId::BCu {
                cu_count
            } else {
                ((layer as i32 - PcbLayerId::BCu as i32) / 2) + 1
            }
        };

        let mut layer1 = to_gerber(span.pair().0);
        let mut layer2 = to_gerber(span.pair().1);
        if layer1 > layer2 {
            std::mem::swap(&mut layer1, &mut layer2);
        }
        text.push_str(&format!("{},{}", layer1, layer2));

        let toplayer = 1;
        let bottomlayer = cu_count;
        if span.is_backdrill {
            text.push_str(",Blind");
        } else if hole_type == TypeFile::Npth {
            text.push_str(",NPTH");
        } else if hole_type == TypeFile::Mixed {
            // write nothing
        } else if layer1 == toplayer && layer2 == bottomlayer {
            text.push_str(",PTH");
        } else if layer1 == toplayer || layer2 == bottomlayer {
            text.push_str(",Blind");
        } else {
            text.push_str(",Buried");
        }

        if compat_nc_drill {
            return text;
        }

        let mut has_oblong = false;
        let mut has_drill = false;
        for hole in &self.hole_list {
            if hole.hole_shape != 0 {
                has_oblong = true;
            } else {
                has_drill = true;
            }
        }

        if has_oblong && has_drill {
            text.push_str(",Mixed");
        } else if has_drill {
            text.push_str(",Drill");
        } else if has_oblong {
            text.push_str(",Rout");
        }

        text.push_str("*%");
        text
    }

    /// `diameter_in_mm` (`gendrill_writer_base.cpp:735`).
    pub fn diameter_in_mm(ius: f64) -> f64 {
        ius / PCB_IU_SCALE.iu_per_mm
    }

    /// `diameter_in_inches` (`gendrill_writer_base.cpp:729`).
    pub fn diameter_in_inches(ius: f64) -> f64 {
        ius * 0.001 / PCB_IU_SCALE.iu_per_mils
    }

    /// `GENDRILL_WRITER_BASE::printToolSummary` (`gendrill_writer_base.cpp:1285`).
    fn print_tool_summary(&self, out: &mut String, summary_npth: bool) -> u32 {
        let mut total: u32 = 0;
        for (ii, tool) in self.tool_list.iter().enumerate() {
            if summary_npth && !tool.hole_not_plated {
                continue;
            }
            if !summary_npth && tool.hole_not_plated {
                continue;
            }

            let tool_number = ii + 1;
            out.push_str(&format!(
                "    T{}  {:.3}mm  {:.4}\"  ",
                tool_number,
                Self::diameter_in_mm(tool.diameter as f64),
                Self::diameter_in_inches(tool.diameter as f64)
            ));

            if tool.total_count == 1 && tool.oval_count == 0 {
                out.push_str("(1 hole");
            } else if tool.total_count == 1 {
                out.push_str("(1 hole)  (with 1 slot");
            } else if tool.oval_count == 0 {
                out.push_str(&format!("({} holes)", tool.total_count));
            } else if tool.oval_count == 1 {
                out.push_str(&format!("({} holes)  (with 1 slot", tool.total_count));
            } else {
                out.push_str(&format!(
                    "({} holes)  (with {} slots",
                    tool.total_count, tool.oval_count
                ));
            }

            if tool.hole_attribute == HoleAttribute::HolePadCastellated {
                out.push_str(", castellated");
            }
            if tool.hole_attribute == HoleAttribute::HolePadPressfit {
                out.push_str(", press-fit");
            }

            out.push_str(")\n");
            total += tool.total_count as u32;
        }
        out.push('\n');
        total
    }

    /// `GENDRILL_WRITER_BASE::GenDrillReportFile` (`gendrill_writer_base.cpp:1113`).
    ///
    /// Returns the report body as a string (the caller persists it).
    pub fn gen_drill_report(&mut self) -> String {
        let mut out = String::new();
        let separator =
            "    =============================================================\n";

        let base = self.board_base_name();
        let full = format!("{}.{}", base, board_ext(&self.pcb.file_name));

        out.push_str(&format!("Drill report for {}\n", full));
        out.push_str(&format!(
            "Created on {}\n\n",
            kicad_plot::format::iso8601_datetime('T')
        ));

        out.push_str("Copper Layer Stackup:\n");
        out.push_str(separator);

        let cu_count = self.pcb.copper_layer_count();
        for (conventional, layer) in (1..).zip(Lset::all_cu_mask(cu_count).ui_order()) {
            out.push_str(&format!(
                "    L{:<2}:  {:<25} {}\n",
                conventional,
                self.pcb.layer_name(layer),
                Self::layer_name(layer)
            ));
        }
        out.push_str("\n\n");

        let hole_sets = self.get_unique_layer_pairs();
        let f_b = (PcbLayerId::FCu, PcbLayerId::BCu);
        let merge = self.merge_pth_npth;

        for span in &hole_sets {
            self.build_holes_list(span, false);

            let file = self.get_drill_file_name(span, false, merge);
            if span.pair() == f_b && !span.is_backdrill {
                out.push_str(&format!("Drill file '{}' contains\n", file));
                out.push_str("    plated through holes:\n");
                out.push_str(separator);
                let total = self.print_tool_summary(&mut out, false);
                out.push_str(&format!("    Total plated holes count {}\n", total));
            } else {
                out.push_str(&format!("Drill file '{}' contains\n", file));
                let kind = if span.pair().0 == PcbLayerId::FCu || span.pair().1 == PcbLayerId::BCu {
                    "blind"
                } else {
                    "buried"
                };
                out.push_str(&format!(
                    "    holes connecting layer pair: '{} and {}' ({} vias):\n",
                    self.pcb.layer_name(span.pair().0),
                    self.pcb.layer_name(span.pair().1),
                    kind
                ));
                out.push_str(separator);
                let total = self.print_tool_summary(&mut out, false);
                out.push_str(&format!("    Total plated holes count {}\n", total));
            }
            out.push_str("\n\n");
        }

        let build_npth = !merge;
        let npth_span = DrillSpan::new(PcbLayerId::FCu, PcbLayerId::BCu, false, build_npth);
        self.build_holes_list(&npth_span, build_npth);

        if merge {
            out.push_str("Not plated through holes are merged with plated holes\n");
        } else {
            let file = self.get_drill_file_name(&npth_span, true, merge);
            out.push_str(&format!("Drill file '{}' contains\n", file));
        }
        out.push_str("    unplated through holes:\n");
        out.push_str(separator);
        let total = self.print_tool_summary(&mut out, true);
        out.push_str(&format!("    Total unplated holes count {}\n", total));

        out
    }
}

fn board_ext(file_name: &str) -> String {
    let stem = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
    match stem.rfind('.') {
        Some(idx) => stem[idx + 1..].to_string(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_pcb::board::Board;

    /// `layerName` / `layerPairName` (`gendrill_writer_base.cpp:431`).
    #[test]
    fn layer_names() {
        assert_eq!(GendrillWriterBase::layer_name(PcbLayerId::FCu), "front");
        assert_eq!(GendrillWriterBase::layer_name(PcbLayerId::BCu), "back");
        assert_eq!(GendrillWriterBase::layer_name(PcbLayerId::In1Cu), "in1");
        assert_eq!(
            GendrillWriterBase::layer_pair_name((PcbLayerId::FCu, PcbLayerId::In2Cu)),
            "front-in2"
        );
    }

    /// `DRILL_SPAN::operator<` (`gendrill_writer_base.h:240`).
    ///
    /// NOTE(kicad parity): layer IDs are F_Cu=0, B_Cu=2, In1_Cu=4
    /// (`include/layer_ids.h:64`), so B_Cu numerically PRECEDES the inner
    /// layers. The compare is on these raw IDs, not on a logical stackup order.
    #[test]
    fn drill_span_ordering() {
        let through = DrillSpan::new(PcbLayerId::FCu, PcbLayerId::BCu, false, false);
        let blind = DrillSpan::new(PcbLayerId::FCu, PcbLayerId::In1Cu, false, false);
        // Same top (F_Cu=0). BottomLayer: through=B_Cu(2), blind=In1_Cu(4).
        // 2 < 4 => the through pair sorts BEFORE the blind span.
        assert!(through < blind);
        assert!(blind >= through);

        // Backdrill sorts before a non-backdrill span with identical layers.
        let bd = DrillSpan::new(PcbLayerId::FCu, PcbLayerId::BCu, true, false);
        assert!(bd < through);
    }

    /// `BuildFileFunctionAttributeString` (`gendrill_writer_base.cpp:622`) for a
    /// 2-layer through PTH NC-drill file.
    #[test]
    fn file_function_pth_through() {
        let mut board = Board::default();
        board.design_settings.set_copper_layer_count(2);
        let base = GendrillWriterBase::new(&board);
        let span = DrillSpan::new(PcbLayerId::FCu, PcbLayerId::BCu, false, false);
        // NC drill (compat) form, no hole-shape suffix.
        let s = base.build_file_function_attribute_string(&span, TypeFile::Pth, true);
        assert_eq!(s, "; #@! TF.FileFunction,Plated,1,2,PTH");

        // X2 form on an empty hole list -> no Drill/Rout/Mixed suffix.
        let s = base.build_file_function_attribute_string(&span, TypeFile::Npth, false);
        assert_eq!(s, "%TF.FileFunction,NonPlated,1,2,NPTH*%");
    }

    /// Mixed-plating (merged PTH+NPTH) file function for Excellon.
    #[test]
    fn file_function_mixed() {
        let mut board = Board::default();
        board.design_settings.set_copper_layer_count(4);
        let base = GendrillWriterBase::new(&board);
        let span = DrillSpan::new(PcbLayerId::FCu, PcbLayerId::BCu, false, false);
        let s = base.build_file_function_attribute_string(&span, TypeFile::Mixed, true);
        // 4-layer board -> layers 1..4; mixed -> no PTH/NPTH token.
        assert_eq!(s, "; #@! TF.FileFunction,MixedPlating,1,4");
    }
}
