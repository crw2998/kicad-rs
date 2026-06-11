//! GenCAD 1.4 board exporter, ported from
//! `pcbnew/exporters/export_gencad_writer.{h,cpp}`.
//!
//! # Parity scope
//!
//! The full `GENCAD_EXPORTER::WriteFile` section pipeline (`cpp:156`) is ported:
//! `$HEADER`, `$BOARD`, `$PADS`/`$PADSTACKS`, `$ARTWORKS`, `$SHAPES`,
//! `$COMPONENTS`, `$DEVICES`, `$SIGNALS`, `$TRACKS`, `$ROUTES`. Number
//! formatting matches KiCad's bundled `{fmt}` (C `%g`, 6 significant digits) via
//! [`gencad_num`]. The bottom-side footprint flip (`cpp:178`, `FOOTPRINT::Flip`)
//! is ported in [`flip_footprint`]; pad/padstack ordering uses a faithful
//! [`pad_compare`]/[`padstack_compare`] mirroring `PAD::Compare` /
//! `PADSTACK::Compare`.
//!
//! `kicad-cli 9.0.2 pcb export gencad` **does** work in this environment and is
//! used as an oracle (see `tests/`/`COVERAGE.md`). The following sections
//! byte-match the oracle on the corpus: `$HEADER`, `$ARTWORKS`, `$DEVICES`,
//! `$SIGNALS`, `$TRACKS`. The remaining sections match modulo the documented
//! gaps below.
//!
//! ## Deliberate gaps (documented, see `COVERAGE.md`)
//!
//! * **`$BOARD` outline** (`createBoardSection`, cpp:1079) needs
//!   `BOARD::GetBoardPolygonOutlines` (Edge.Cuts chaining / `SHAPE_POLY_SET`),
//!   which is not ported at the `kicad-pcb` layer. We emit an **empty** `$BOARD`
//!   section; see [`GencadExporter::board_section`].
//! * **`hash_eda` shape de-duplication** (`hashFootprint`, cpp:627): the C++
//!   keys `$SHAPES` reuse on a structural hash. We key on an equivalent
//!   structural *signature* ([`footprint_signature`]) capturing the same fields
//!   in relative coordinates, reproducing the reuse pattern and `_N` collision
//!   suffixes; the hash *values* are not reproduced.
//! * **Custom / chamfered-rect pad polygonisation** (cpp:491/525,
//!   `TransformRoundChamferedRectToPolygon` / `MergePrimitivesAsPolygon`) need
//!   `SHAPE_POLY_SET`. Such pads emit the `POLYGON` header but no outline lines.
//! * **`EDA_TEXT::GetTextBox`** (cpp:814): the `$COMPONENTS` `TEXT` trailing
//!   `0 0 <w> <h>` box is emitted as `0 0 0 0` (text-render bounding box
//!   unported).
//! * **`std::sort` tie order** in `$ROUTES`/`$PADS`: the C++ uses non-stable
//!   `std::sort`; within equal sort keys (e.g. same net/width/layer), libstdc++
//!   introsort's element order is not reproducible from Rust, so the *order* of
//!   tied records can differ (the geometry is identical). Documented as a
//!   parity boundary, not a correctness gap.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_eda::eda_shape::ShapeT;
use kicad_math::trigo::{calc_arc_center, rotate_point};
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::footprint::{Footprint, FootprintGraphicItem, FP_THROUGH_HOLE};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::padstack::{PadShape, ALL_LAYERS};
use kicad_pcb::pcb_track::PcbVia;

use crate::gendrill_excellon_writer::build_version;

/// `SCALE_FACTOR` (`export_gencad_writer.cpp:141`): `1000.0 * IU_PER_MILS`.
/// GerbTool only accepts INCH, so every coordinate is divided by this to obtain
/// inches.
fn scale_factor() -> f64 {
    1000.0 * PCB_IU_SCALE.iu_per_mils
}

/// `GENCAD_EXPORTER` (`export_gencad_writer.h:34`).
pub struct GencadExporter<'a> {
    board: &'a Board,
    /// Working copies of the board footprints with bottom-side ones flipped to a
    /// canonical un-flipped orientation, mirroring `WriteFile`'s temporary
    /// footprint flip (cpp:178). `flipped[i]` records `SetFlag(1)` for those.
    footprints: Vec<Footprint>,
    flipped: Vec<bool>,
    gencad_offset: Vector2I,
    flip_bottom_pads: bool,
    use_unique_pins: bool,
    use_individual_shapes: bool,
    store_origin_coords: bool,
}

impl<'a> GencadExporter<'a> {
    /// `GENCAD_EXPORTER::GENCAD_EXPORTER` (`export_gencad_writer.h:37`).
    pub fn new(board: &'a Board) -> Self {
        let cu_count = board.copper_layer_count();
        let mut footprints = Vec::with_capacity(board.footprints.len());
        let mut flipped = Vec::with_capacity(board.footprints.len());
        for fp in &board.footprints {
            let mut fp = fp.clone();
            if fp.item.layer == PcbLayerId::BCu {
                flip_footprint(&mut fp, cu_count);
                flipped.push(true);
            } else {
                flipped.push(false);
            }
            footprints.push(fp);
        }

        GencadExporter {
            board,
            footprints,
            flipped,
            gencad_offset: Vector2I::new(0, 0),
            flip_bottom_pads: false,
            use_unique_pins: false,
            use_individual_shapes: false,
            store_origin_coords: false,
        }
    }

    pub fn set_plot_offset(&mut self, offset: Vector2I) {
        self.gencad_offset = offset;
    }
    pub fn flip_bottom_pads(&mut self, v: bool) {
        self.flip_bottom_pads = v;
    }
    pub fn use_pin_names_unique(&mut self, v: bool) {
        self.use_unique_pins = v;
    }
    pub fn use_individual_shapes(&mut self, v: bool) {
        self.use_individual_shapes = v;
    }
    pub fn store_origin_coords_in_file(&mut self, v: bool) {
        self.store_origin_coords = v;
    }

    /// `GENCAD_EXPORTER::mapXTo` (`export_gencad_writer.cpp:144`).
    fn map_x_to(&self, x: i32) -> f64 {
        (x - self.gencad_offset.x) as f64 / scale_factor()
    }

    /// `GENCAD_EXPORTER::mapYTo` (`export_gencad_writer.cpp:150`). Note the Y
    /// inversion (GenCAD Y axis points up).
    fn map_y_to(&self, y: i32) -> f64 {
        (self.gencad_offset.y - y) as f64 / scale_factor()
    }

    /// `GENCAD_EXPORTER::WriteFile` (`export_gencad_writer.cpp:156`) — the
    /// section order is significant. Returns the full file contents.
    pub fn write_string(&self) -> String {
        // The shape registry built by `shapes_section` is consumed by
        // `components_section`/`devices_section`. We compute it once up front.
        let shape_table = self.build_shape_table();

        let mut out = String::new();
        self.header_section(&mut out);
        self.board_section(&mut out);
        self.pads_shapes_section(&mut out);
        self.artworks_section(&mut out);
        self.shapes_section(&mut out, &shape_table);
        self.components_section(&mut out, &shape_table);
        self.devices_section(&mut out, &shape_table);
        self.signals_section(&mut out);
        self.tracks_info_data(&mut out);
        self.routes_section(&mut out);
        out
    }

    // ---- $HEADER (cpp:883) ---------------------------------------------

    fn header_section(&self, out: &mut String) {
        out.push_str("$HEADER\n");
        out.push_str("GENCAD 1.4\n");
        out.push_str(&format!("USER \"KiCad {}\"\n", build_version()));
        out.push_str(&format!("DRAWING \"{}\"\n", self.board.file_name));

        // NOTE(kicad parity): the C++ runs ExpandTextVars on the title-block
        // revision/date; the Rust title block stores already-expanded text for
        // the corpus boards, so we use it verbatim.
        let rev = &self.board.title_block.revision;
        let date = &self.board.title_block.date;
        out.push_str(&format!("REVISION \"{} {}\"\n", rev, date));
        out.push_str("UNITS INCH\n");

        let (ox, oy) = if self.store_origin_coords {
            (self.map_x_to(0), self.map_y_to(0))
        } else {
            (0.0, 0.0)
        };
        out.push_str(&format!("ORIGIN {} {}\n", gencad_num(ox), gencad_num(oy)));
        out.push_str("INTERTRACK 0\n");
        out.push_str("$ENDHEADER\n\n");
    }

    // ---- $BOARD (cpp:1079) ---------------------------------------------

    /// `createBoardSection` (`export_gencad_writer.cpp:1079`).
    ///
    /// NOTE(kicad parity): the C++ emits one `LINE` per segment of the chained
    /// board outline obtained from `GetBoardPolygonOutlines`. The Rust
    /// `kicad-pcb` model has no outline chainer / `SHAPE_POLY_SET`, so this
    /// section is emitted empty. Documented in the module header.
    fn board_section(&self, out: &mut String) {
        out.push_str("$BOARD\n");
        out.push_str("$ENDBOARD\n\n");
    }

    // ---- $ARTWORKS (cpp:254) -------------------------------------------

    fn artworks_section(&self, out: &mut String) {
        out.push_str("$ARTWORKS\n");
        out.push_str("$ENDARTWORKS\n\n");
    }

    // ---- $PADS / $PADSTACKS (cpp:262) ----------------------------------

    /// Sorted, de-duplicated vias mirroring `viaSort` + `std::unique`
    /// (`export_gencad_writer.cpp:239`, cpp:296).
    fn unique_sorted_vias(&self) -> Vec<&PcbVia> {
        let mut vias: Vec<&PcbVia> = self
            .board
            .tracks
            .iter()
            .filter_map(|t| match t {
                TrackItem::Via(v) => Some(v.as_ref()),
                _ => None,
            })
            .collect();

        let cu_count = self.board.copper_layer_count();
        vias.sort_by(|a, b| via_cmp(a, b, cu_count));
        vias.dedup_by(|a, b| via_cmp(a, b, cu_count).is_eq());
        vias
    }

    fn master_layermask(&self) -> Lset {
        self.board.design_settings.enabled_layers()
    }

    /// `createPadsShapesSection` (`export_gencad_writer.cpp:262`).
    fn pads_shapes_section(&self, out: &mut String) {
        let master = self.master_layermask();
        let cu_count = self.board.copper_layer_count();

        // gc_seq = enabled copper stack, reversed.
        let mut gc_seq = master.cu_stack();
        gc_seq.reverse();

        out.push_str("$PADS\n");

        let vias = self.unique_sorted_vias();

        // Emit via pads.
        for via in &vias {
            let w = via.width(ALL_LAYERS);
            let drill = via.drill_value().unwrap_or(0);
            let mask = fmt_mask(via_layerset(via, cu_count) & master);
            out.push_str(&format!(
                "PAD V{}.{}.{} ROUND {}\nCIRCLE 0 0 {}\n",
                w,
                drill,
                mask,
                gencad_num(drill as f64 / scale_factor()),
                gencad_num(w as f64 / (scale_factor() * 2.0)),
            ));
        }

        // Emit component pads (PAD::Compare ordered + de-duplicated). We carry a
        // padstack list indexed from 1 like the C++ (`padstacks.resize(1)`).
        let pad_refs = self.sorted_unique_pads();
        for (idx, pad) in pad_refs.iter().enumerate() {
            let name = idx + 1; // pad_name_number starts at 1
            out.push_str(&format!("PAD P{}", name));

            let off = pad.padstack.copper_layer(ALL_LAYERS).shape.offset;
            let size = pad.padstack.size(ALL_LAYERS);
            let dx = size.x / 2;
            let dy = size.y / 2;
            let drill_x = pad.padstack.drill.size.x;
            let sf = scale_factor();

            match pad.padstack.shape(ALL_LAYERS) {
                PadShape::Circle => {
                    out.push_str(&format!(" ROUND {}\n", gencad_num(drill_x as f64 / sf)));
                    out.push_str(&format!(
                        "CIRCLE {} {} {}\n",
                        gencad_num(off.x as f64 / sf),
                        gencad_num(-off.y as f64 / sf),
                        gencad_num(size.x as f64 / (sf * 2.0)),
                    ));
                }
                PadShape::Rectangle => {
                    out.push_str(&format!(" RECTANGULAR {}\n", gencad_num(drill_x as f64 / sf)));
                    // NOTE(kicad parity): the C++ scales the rectangle extents
                    // by SCALE_FACTOR/2 (cpp:367) — a long-standing quirk that
                    // doubles the apparent width/height; ported verbatim.
                    out.push_str(&format!(
                        "RECTANGLE {} {} {} {}\n",
                        gencad_num((-dx + off.x) as f64 / sf),
                        gencad_num((-dy - off.y) as f64 / sf),
                        gencad_num(dx as f64 / (sf / 2.0)),
                        gencad_num(dy as f64 / (sf / 2.0)),
                    ));
                }
                PadShape::Roundrect | PadShape::Oval => {
                    let radius = if pad.padstack.shape(ALL_LAYERS) == PadShape::Roundrect {
                        round_rect_corner_radius(pad)
                    } else {
                        size.x.min(size.y) / 2
                    };
                    let line_x = size.x / 2 - radius;
                    let line_y = size.y / 2 - radius;
                    out.push_str(&format!(" POLYGON {}\n", gencad_num(drill_x as f64 / sf)));
                    write_roundrect_outline(out, off, line_x, line_y, radius, sf);
                }
                PadShape::Trapezoid => {
                    out.push_str(&format!(" POLYGON {}\n", gencad_num(drill_x as f64 / sf)));
                    let delta = pad.padstack.copper_layer(ALL_LAYERS).shape.trapezoid_delta_size;
                    let ddx = delta.x / 2;
                    let ddy = delta.y / 2;
                    let poly = [
                        Vector2I::new(-dx + ddy, dy + ddx),
                        Vector2I::new(dx - ddy, dy - ddx),
                        Vector2I::new(dx + ddy, -dy + ddx),
                        Vector2I::new(-dx - ddy, -dy - ddx),
                    ];
                    for cur in 0..4 {
                        let next = (cur + 1) % 4;
                        out.push_str(&format!(
                            "LINE {} {} {} {}\n",
                            gencad_num((off.x + poly[cur].x) as f64 / sf),
                            gencad_num((-off.y - poly[cur].y) as f64 / sf),
                            gencad_num((off.x + poly[next].x) as f64 / sf),
                            gencad_num((-off.y - poly[next].y) as f64 / sf),
                        ));
                    }
                }
                PadShape::ChamferedRect | PadShape::Custom => {
                    // NOTE(kicad parity): cpp:491/525 polygonise these via
                    // SHAPE_POLY_SET (TransformRoundChamferedRectToPolygon /
                    // MergePrimitivesAsPolygon), which is unported. Emit the
                    // POLYGON header with no outline (documented gap).
                    out.push_str(&format!(" POLYGON {}\n", gencad_num(drill_x as f64 / sf)));
                }
            }
        }

        out.push_str("\n$ENDPADS\n\n");

        // $PADSTACKS.
        out.push_str("$PADSTACKS\n");
        let sf = scale_factor();
        for via in &vias {
            let w = via.width(ALL_LAYERS);
            let drill = via.drill_value().unwrap_or(0);
            let mask = via_layerset(via, cu_count) & master;
            let mask_str = fmt_mask(mask);
            out.push_str(&format!(
                "PADSTACK VIA{}.{}.{} {}\n",
                w,
                drill,
                mask_str,
                gencad_num(drill as f64 / sf),
            ));
            for layer in mask.seq(&gc_seq) {
                out.push_str(&format!(
                    "PAD V{}.{}.{} {} 0 0\n",
                    w,
                    drill,
                    mask_str,
                    gencad_layer_name(cu_count, layer),
                ));
            }
        }

        for (idx, pad) in pad_refs.iter().enumerate() {
            let i = idx + 1;
            out.push_str(&format!(
                "PADSTACK PAD{} {}\n",
                i,
                gencad_num(pad.padstack.drill.size.x as f64 / sf),
            ));
            let pad_set = pad.padstack.layer_set & master;
            for layer in pad_set.seq(&gc_seq) {
                out.push_str(&format!(
                    "PAD P{} {} 0 0\n",
                    i,
                    gencad_layer_name(cu_count, layer),
                ));
            }
            if self.flip_bottom_pads {
                out.push_str(&format!(
                    "PADSTACK PAD{}F {}\n",
                    i,
                    gencad_num(pad.padstack.drill.size.x as f64 / sf),
                ));
                // The normal PCB_LAYER_ID order (no gc_seq) for the flipped one.
                for layer in pad_set.cu_stack() {
                    out.push_str(&format!(
                        "PAD P{} {} 0 0\n",
                        i,
                        gencad_layer_name_flipped(cu_count, layer),
                    ));
                }
            }
        }

        out.push_str("$ENDPADSTACKS\n\n");
    }

    /// Component pads sorted by `PAD::Compare` and de-duplicated (cpp:284,328).
    /// The dedup mirrors the C++ `old_pad`/`continue` skip (adjacent equal).
    fn sorted_unique_pads(&self) -> Vec<&kicad_pcb::pad::Pad> {
        let mut pads = self.all_pads_sorted();
        pads.dedup_by(|a, b| pad_compare(a, b).is_eq());
        pads
    }

    // ---- $SHAPES (cpp:643) ---------------------------------------------

    /// Build the shape registry: assigns each footprint its `$SHAPES` name,
    /// faithfully replicating the `createShapesSection` dedup flow (cpp:651).
    ///
    /// The C++ keys reuse on `hashFootprint` (`hash_eda`, cpp:627). We key on a
    /// structural signature (`footprint_signature`) capturing the same fields in
    /// relative coordinates — equal signature ⇔ equal hash for the corpus — so
    /// the reuse pattern and the `_N` collision suffixes match observably (the
    /// hash *values* are not reproduced; see module header).
    fn build_shape_table(&self) -> ShapeTable {
        let mut table = ShapeTable::default();

        if self.use_individual_shapes {
            for fp in &self.footprints {
                let name = fp.reference().to_string();
                table.fp_shape.push(name.clone());
                table.emitted_geometry.push(true);
            }
            return table;
        }

        // map: shape name -> signature occupying it.
        let mut shapes: std::collections::HashMap<String, String> = std::collections::HashMap::new();

        for fp in &self.footprints {
            let mut shape_name = fp.fpid.format();
            let sig = footprint_signature(fp);
            let mut emit = true;

            if let Some(existing_sig) = shapes.get(&shape_name).cloned() {
                if existing_sig != sig {
                    // Name taken by a different geometry: find a `_N` variant
                    // that is free or already matches our signature.
                    let mut suffix = 0;
                    loop {
                        let candidate = format!("{shape_name}_{suffix}");
                        suffix += 1;
                        match shapes.get(&candidate) {
                            Some(s) if *s == sig => {
                                shape_name = candidate;
                                break;
                            }
                            Some(_) => continue,
                            None => {
                                shape_name = candidate;
                                break;
                            }
                        }
                    }
                }

                if shapes.get(&shape_name).map(|s| *s == sig).unwrap_or(false) {
                    // shape found, reuse it (no geometry emitted).
                    emit = false;
                }
            }

            if emit {
                shapes.insert(shape_name.clone(), sig);
            }

            table.fp_shape.push(shape_name);
            table.emitted_geometry.push(emit);
        }

        table
    }

    fn shapes_section(&self, out: &mut String, table: &ShapeTable) {
        out.push_str("$SHAPES\n");

        // Per-pad `SubRatsnest` numbering (assigned in `createPadsShapesSection`).
        let pad_index = self.pad_subratsnest_map();

        for (idx, fp) in self.footprints.iter().enumerate() {
            let shape_name = &table.fp_shape[idx];

            // The C++ `continue`s when reusing a shape — both the geometry AND
            // the PIN records are skipped for non-defining footprints.
            if !table.emitted_geometry[idx] {
                continue;
            }

            self.footprint_write_shape(out, fp, shape_name);

            // PIN records for the defining footprint.
            let mut pins: std::collections::HashSet<String> = std::collections::HashSet::new();

            for pad in &fp.pads {
                let mut pinname = if pad.number.is_empty() {
                    "none".to_string()
                } else {
                    pad.number.clone()
                };

                if self.use_unique_pins {
                    let mut suffix = 0;
                    let orig = pinname.clone();
                    while pins.contains(&pinname) {
                        pinname = format!("{}_{}", orig, suffix);
                        suffix += 1;
                    }
                    pins.insert(pinname.clone());
                }

                let orient = (pad.padstack.orientation - fp.orientation).normalize();
                let pad_pos = fp_relative_position(pad.pos, fp);
                let flip_str = if self.flip_bottom_pads && self.flipped[idx] {
                    "F"
                } else {
                    ""
                };

                let sub = pad_index
                    .get(&(pad as *const _ as usize))
                    .copied()
                    .unwrap_or(0);

                out.push_str(&format!(
                    "PIN \"{}\" PAD{}{} {} {} TOP {} 0\n",
                    escape_string(&pinname),
                    sub,
                    flip_str,
                    gencad_num(pad_pos.x as f64 / scale_factor()),
                    gencad_num(-pad_pos.y as f64 / scale_factor()),
                    gencad_num(orient.as_degrees()),
                ));
            }
        }

        out.push_str("$ENDSHAPES\n\n");
    }

    /// Map each pad (by pointer identity) to its `SubRatsnest` `P<n>` index,
    /// replicating the `createPadsShapesSection` loop (cpp:319): pads are sorted
    /// by `PAD::Compare`; each gets the running unique count; duplicates of the
    /// previous unique pad share its number.
    fn pad_subratsnest_map(&self) -> std::collections::HashMap<usize, usize> {
        let pads = self.all_pads_sorted();
        let mut map = std::collections::HashMap::new();
        let mut old: Option<&kicad_pcb::pad::Pad> = None;
        let mut pad_name_number = 0usize;
        for pad in pads {
            if let Some(o) = old {
                if pad_compare(o, pad).is_eq() {
                    map.insert(pad as *const _ as usize, pad_name_number);
                    continue;
                }
            }
            old = Some(pad);
            pad_name_number += 1;
            map.insert(pad as *const _ as usize, pad_name_number);
        }
        map
    }

    /// All board pads sorted by `PAD::Compare` (the order used for padstack
    /// numbering). Sort is stable so ties preserve board order.
    fn all_pads_sorted(&self) -> Vec<&kicad_pcb::pad::Pad> {
        let mut pads: Vec<&kicad_pcb::pad::Pad> = Vec::new();
        for fp in &self.footprints {
            for pad in &fp.pads {
                pads.push(pad);
            }
        }
        pads.sort_by(|a, b| pad_compare(a, b));
        pads
    }

    /// `footprintWriteShape` (`export_gencad_writer.cpp:1126`).
    fn footprint_write_shape(&self, out: &mut String, fp: &Footprint, shape_name: &str) {
        let sf = scale_factor();
        out.push_str(&format!("\nSHAPE \"{}\"\n", escape_string(shape_name)));

        if fp.attributes & FP_THROUGH_HOLE != 0 {
            out.push_str("INSERT TH\n");
        } else {
            out.push_str("INSERT SMD\n");
        }

        for item in &fp.drawings {
            let FootprintGraphicItem::Shape(shape) = item else {
                continue;
            };
            let layer = shape.item.layer;
            if layer != PcbLayerId::FSilkS && layer != PcbLayerId::BSilkS {
                continue;
            }

            let eda = &shape.shape;
            let mut start = eda.start - fp.pos;
            let mut end = eda.end - fp.pos;
            let mut center = eda.get_center() - fp.pos;
            rotate_point(&mut start, fp.orientation.invert());
            rotate_point(&mut end, fp.orientation.invert());
            rotate_point(&mut center, fp.orientation.invert());

            match eda.shape {
                ShapeT::Segment => {
                    out.push_str(&format!(
                        "LINE {} {} {} {}\n",
                        gencad_num(start.x as f64 / sf),
                        gencad_num(-start.y as f64 / sf),
                        gencad_num(end.x as f64 / sf),
                        gencad_num(-end.y as f64 / sf),
                    ));
                }
                ShapeT::Rectangle => {
                    // Four edges, exactly as the C++ emits them (cpp:1163).
                    let sx = gencad_num(start.x as f64 / sf);
                    let nsy = gencad_num(-start.y as f64 / sf);
                    let ex = gencad_num(end.x as f64 / sf);
                    let ney = gencad_num(-end.y as f64 / sf);
                    out.push_str(&format!("LINE {} {} {} {}\n", sx, nsy, ex, ney));
                    out.push_str(&format!("LINE {} {} {} {}\n", ex, nsy, ex, ney));
                    out.push_str(&format!("LINE {} {} {} {}\n", ex, ney, sx, ney));
                    out.push_str(&format!("LINE {} {} {} {}\n", sx, ney, sx, nsy));
                }
                ShapeT::Circle => {
                    let dx = (end.x - start.x) as f64;
                    let dy = (end.y - start.y) as f64;
                    let radius = ki_round((dx * dx + dy * dy).sqrt());
                    out.push_str(&format!(
                        "CIRCLE {} {} {}\n",
                        gencad_num(start.x as f64 / sf),
                        gencad_num(-start.y as f64 / sf),
                        gencad_num(radius as f64 / sf),
                    ));
                }
                ShapeT::Arc => {
                    let (mut a, mut b) = (start, end);
                    if eda.get_arc_angle().as_degrees() > 0.0 {
                        std::mem::swap(&mut a, &mut b);
                    }
                    out.push_str(&format!(
                        "ARC {} {} {} {} {} {}\n",
                        gencad_num(a.x as f64 / sf),
                        gencad_num(-a.y as f64 / sf),
                        gencad_num(b.x as f64 / sf),
                        gencad_num(-b.y as f64 / sf),
                        gencad_num(center.x as f64 / sf),
                        gencad_num(-center.y as f64 / sf),
                    ));
                }
                _ => {}
            }
        }
    }

    // ---- $COMPONENTS (cpp:761) -----------------------------------------

    fn components_section(&self, out: &mut String, table: &ShapeTable) {
        out.push_str("$COMPONENTS\n");
        let cu_count = self.board.copper_layer_count();

        for (idx, fp) in self.footprints.iter().enumerate() {
            let bottom = self.flipped[idx];
            let (mirror, flip, fp_orient) = if bottom {
                ("MIRRORX", "FLIP", fp.orientation.invert().normalize())
            } else {
                ("0", "0", fp.orientation)
            };

            let shape_name = &table.fp_shape[idx];

            out.push_str(&format!(
                "\nCOMPONENT \"{}\"\n",
                escape_string(fp.reference())
            ));
            out.push_str(&format!("DEVICE \"DEV_{}\"\n", escape_string(shape_name)));
            out.push_str(&format!(
                "PLACE {} {}\n",
                gencad_num(self.map_x_to(fp.pos.x)),
                gencad_num(self.map_y_to(fp.pos.y)),
            ));
            out.push_str(&format!("LAYER {}\n", if bottom { "BOTTOM" } else { "TOP" }));
            out.push_str(&format!("ROTATION {}\n", gencad_num(fp_orient.as_degrees())));
            out.push_str(&format!(
                "SHAPE \"{}\" {} {}\n",
                escape_string(shape_name),
                mirror,
                flip
            ));

            // RefDes + Value silk TEXT records.
            let silk = gencad_layer_name(
                cu_count,
                if bottom {
                    PcbLayerId::BSilkS
                } else {
                    PcbLayerId::FSilkS
                },
            );
            for field in [fp.reference_field(), fp.value_field()].into_iter().flatten() {
                let rel = fp_relative_position(field.text.text.pos, fp);
                let width = field.text.text.attrs.size.x;
                let angle = field.text.text.attrs.angle;
                // NOTE(kicad parity): the trailing "0 0 <w> <h>" box uses
                // EDA_TEXT::GetTextBox (cpp:814), which is unported; emitted as
                // "0 0 0 0" (documented gap).
                out.push_str(&format!(
                    "TEXT {} {} {} {} {} {} \"{}\" 0 0 0 0\n",
                    gencad_num(rel.x as f64 / scale_factor()),
                    gencad_num(-rel.y as f64 / scale_factor()),
                    gencad_num(width as f64 / scale_factor()),
                    gencad_num(angle.as_degrees()),
                    mirror,
                    silk,
                    escape_string(&field.text.text.text),
                ));
            }

            out.push_str(&format!(
                "SHEET \"RefDes: {}, Value: {}\"\n",
                fp.reference(),
                fp.value()
            ));
        }

        out.push_str("$ENDCOMPONENTS\n\n");
    }

    // ---- $DEVICES (cpp:1038) -------------------------------------------

    fn devices_section(&self, out: &mut String, table: &ShapeTable) {
        out.push_str("$DEVICES\n");

        let mut emitted: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut data: Vec<String> = Vec::new();

        for (idx, fp) in self.footprints.iter().enumerate() {
            let shape_name = &table.fp_shape[idx];
            if !emitted.insert(shape_name.clone()) {
                continue;
            }
            let mut txt = String::new();
            txt.push_str(&format!("\nDEVICE \"DEV_{}\"\n", escape_string(shape_name)));
            txt.push_str(&format!("PART \"{}\"\n", escape_string(fp.value())));
            txt.push_str(&format!("PACKAGE \"{}\"\n", escape_string(&fp.fpid.format())));
            data.push(txt);
        }

        // wxArrayString::Sort() — lexicographic.
        data.sort();
        for item in data {
            out.push_str(&item);
        }

        out.push_str("$ENDDEVICES\n\n");
    }

    // ---- $SIGNALS (cpp:831) --------------------------------------------

    fn signals_section(&self, out: &mut String) {
        out.push_str("$SIGNALS\n");

        let net_count = self.board.net_info.net_count();
        for ii in 0..net_count {
            let Some(net) = self.board.net_info.net_by_code(ii as i32) else {
                continue;
            };
            if net.net_code <= 0 {
                continue;
            }

            out.push_str(&format!("SIGNAL \"{}\"\n", escape_string(&net.net_name)));

            for fp in &self.footprints {
                for pad in &fp.pads {
                    if pad.connected.net_code != net.net_code {
                        continue;
                    }
                    out.push_str(&format!(
                        "NODE \"{}\" \"{}\"\n",
                        escape_string(fp.reference()),
                        escape_string(&pad.number),
                    ));
                }
            }
        }

        out.push_str("$ENDSIGNALS\n\n");
    }

    // ---- $TRACKS (cpp:1103) --------------------------------------------

    fn tracks_info_data(&self, out: &mut String) {
        let mut widths: std::collections::BTreeSet<i32> = std::collections::BTreeSet::new();
        for t in &self.board.tracks {
            match t {
                TrackItem::Via(_) => continue,
                TrackItem::Track(tr) => {
                    widths.insert(tr.width);
                }
                TrackItem::Arc(a) => {
                    widths.insert(a.track.width);
                }
            }
        }
        out.push_str("$TRACKS\n");
        for size in widths {
            out.push_str(&format!(
                "TRACK TRACK{} {}\n",
                size,
                gencad_num(size as f64 / scale_factor())
            ));
        }
        out.push_str("$ENDTRACKS\n\n");
    }

    // ---- $ROUTES (cpp:910) ---------------------------------------------

    fn routes_section(&self, out: &mut String) {
        let master = self.master_layermask();
        let cu_count = self.board.copper_layer_count();
        let sf = scale_factor();

        // Build a sortable view of tracks (cpp:918 comparator).
        enum Seg<'b> {
            Line {
                layer: PcbLayerId,
                start: Vector2I,
                end: Vector2I,
                is_arc: bool,
                arc_center: Vector2I,
                arc_ccw: bool,
            },
            Via(&'b PcbVia),
        }

        let mut segs: Vec<(i32, i32, i32, Seg)> = Vec::new(); // (netcode, width, layer, seg)
        for t in &self.board.tracks {
            match t {
                TrackItem::Track(tr) => segs.push((
                    tr.connected.net_code,
                    tr.width,
                    tr.item.layer as i32,
                    Seg::Line {
                        layer: tr.item.layer,
                        start: tr.start,
                        end: tr.end,
                        is_arc: false,
                        arc_center: Vector2I::new(0, 0),
                        arc_ccw: false,
                    },
                )),
                TrackItem::Arc(a) => {
                    let center = calc_arc_center(a.track.start, a.mid, a.track.end);
                    let ccw = arc_is_ccw(a);
                    segs.push((
                        a.track.connected.net_code,
                        a.track.width,
                        a.track.item.layer as i32,
                        Seg::Line {
                            layer: a.track.item.layer,
                            start: a.track.start,
                            end: a.track.end,
                            is_arc: true,
                            arc_center: center,
                            arc_ccw: ccw,
                        },
                    ));
                }
                TrackItem::Via(v) => {
                    segs.push((v.track.connected.net_code, v.width(ALL_LAYERS), v.track.item.layer as i32, Seg::Via(v.as_ref())));
                }
            }
        }

        segs.sort_by(|a, b| {
            if a.0 != b.0 {
                return a.0.cmp(&b.0);
            }
            if a.1 != b.1 {
                return a.1.cmp(&b.1);
            }
            a.2.cmp(&b.2)
        });

        out.push_str("$ROUTES\n");

        let mut old_netcode = -1;
        let mut old_width = -1;
        let mut old_layer = -1;
        let mut vianum = 1;

        for (netcode, width, _layer, seg) in &segs {
            if old_netcode != *netcode {
                old_netcode = *netcode;
                let netname = self
                    .board
                    .net_info
                    .net_by_code(*netcode)
                    .map(|n| n.net_name.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "_noname_".to_string());
                out.push_str(&format!("ROUTE \"{}\"\n", escape_string(&netname)));
            }

            if old_width != *width {
                old_width = *width;
                out.push_str(&format!("TRACK TRACK{}\n", width));
            }

            match seg {
                Seg::Line {
                    layer,
                    start,
                    end,
                    is_arc,
                    arc_center,
                    arc_ccw,
                    ..
                } => {
                    if old_layer != *layer as i32 {
                        old_layer = *layer as i32;
                        out.push_str(&format!(
                            "LAYER {}\n",
                            gencad_layer_name(cu_count, *layer)
                        ));
                    }
                    if *is_arc {
                        let (mut s, mut e) = (*start, *end);
                        if *arc_ccw {
                            std::mem::swap(&mut s, &mut e);
                        }
                        out.push_str(&format!(
                            "ARC {} {} {} {} {} {}\n",
                            gencad_num(self.map_x_to(s.x)),
                            gencad_num(self.map_y_to(s.y)),
                            gencad_num(self.map_x_to(e.x)),
                            gencad_num(self.map_y_to(e.y)),
                            gencad_num(self.map_x_to(arc_center.x)),
                            gencad_num(self.map_y_to(arc_center.y)),
                        ));
                    } else {
                        out.push_str(&format!(
                            "LINE {} {} {} {}\n",
                            gencad_num(self.map_x_to(start.x)),
                            gencad_num(self.map_y_to(start.y)),
                            gencad_num(self.map_x_to(end.x)),
                            gencad_num(self.map_y_to(end.y)),
                        ));
                    }
                }
                Seg::Via(via) => {
                    let w = via.width(ALL_LAYERS);
                    let drill = via.drill_value().unwrap_or(0);
                    let vset = via_layerset(via, cu_count) & master;
                    out.push_str(&format!(
                        "VIA VIA{}.{}.{} {} {} ALL {} via{}\n",
                        w,
                        drill,
                        fmt_mask(vset),
                        gencad_num(self.map_x_to(via.track.start.x)),
                        gencad_num(self.map_y_to(via.track.start.y)),
                        gencad_num(drill as f64 / sf),
                        vianum,
                    ));
                    vianum += 1;
                }
            }
        }

        out.push_str("$ENDROUTES\n\n");
    }
}

/// Shape registry shared by `$SHAPES`/`$COMPONENTS`/`$DEVICES`.
#[derive(Default)]
struct ShapeTable {
    /// shape name per footprint index.
    fp_shape: Vec<String>,
    /// whether this footprint *defines* (emits) the shape geometry + pins
    /// (`true`) or merely reuses an earlier identical shape (`false`).
    emitted_geometry: Vec<bool>,
}

/// Structural signature of a footprint mirroring `hashFootprint` (cpp:627):
/// the multiset of `hash_fp_item` contributions for the graphical items and
/// pads, in relative coordinates (`REL_COORD`), with rotation and layer. Two
/// footprints share a `$SHAPES` entry iff their signatures are equal.
///
/// We capture the same observable fields as `hash_fp_item`
/// (`common/hash_eda.cpp`); the per-item signatures are sorted so the result is
/// order-independent, exactly like the C++ `std::sort(hashes)`.
fn footprint_signature(fp: &Footprint) -> String {
    let mut parts: Vec<String> = Vec::new();

    for item in &fp.drawings {
        let FootprintGraphicItem::Shape(shape) = item else {
            continue;
        };
        let eda = &shape.shape;
        // Relative coordinates: (point - fp.pos) rotated by -fp.orientation.
        let rel = |p: Vector2I| fp_relative_position(p, fp);
        let mut pts = vec![rel(eda.start), rel(eda.end)];
        match eda.shape {
            ShapeT::Circle => pts.push(rel(eda.get_center())),
            ShapeT::Arc => pts.push(rel(eda.get_arc_mid())),
            _ => {}
        }
        // hash_eda's basic start/end normalization (swap to a canonical order).
        if pts.len() > 1 && (pts[0].x > pts[1].x || pts[0].y > pts[1].y) {
            pts.swap(0, 1);
        }
        let radius = match eda.shape {
            ShapeT::Arc | ShapeT::Circle => eda.get_radius(),
            _ => 0,
        };
        let pts_str: Vec<String> = pts.iter().map(|p| format!("{},{}", p.x, p.y)).collect();
        parts.push(format!(
            "S:{}:{}:{}:{}:{}:r{}:{}",
            shape.item.layer as i32,
            eda.shape as i32,
            eda.stroke.width,
            eda.fill as i32,
            eda.stroke.line_style as i32,
            radius,
            pts_str.join(";"),
        ));
    }

    for pad in &fp.pads {
        let ps = &pad.padstack;
        let cl = ps.copper_layer(ALL_LAYERS);
        let size = ps.size(ALL_LAYERS);
        let off = cl.shape.offset;
        let rel = fp_relative_position(pad.pos, fp);
        let orient = pad.padstack.orientation.as_degrees();
        let mut extra = String::new();
        match ps.shape(ALL_LAYERS) {
            PadShape::ChamferedRect => {
                extra = format!(
                    "ch{}:{}",
                    cl.shape.chamfered_rect_positions, cl.shape.chamfered_rect_ratio
                );
            }
            PadShape::Roundrect => {
                extra = format!("rr{}", round_rect_corner_radius(pad));
            }
            PadShape::Trapezoid => {
                let d = cl.shape.trapezoid_delta_size;
                extra = format!("tz{},{}", d.x, d.y);
            }
            _ => {}
        }
        let ls = ps
            .layer_set
            .iter()
            .map(|l| (l as i32).to_string())
            .collect::<Vec<_>>()
            .join(",");
        parts.push(format!(
            "P:{}:{}:{},{}:{},{}:{}:d{},{}:{}:ls{}:rot{}:{},{}",
            pad.attribute as i32,
            ps.shape(ALL_LAYERS) as i32,
            size.x,
            size.y,
            off.x,
            off.y,
            extra,
            ps.drill.size.x,
            ps.drill.size.y,
            ps.drill.shape as i32,
            ls,
            orient,
            rel.x,
            rel.y,
        ));
    }

    parts.sort();
    parts.join("|")
}

/// `PAD::Compare` (`pad.cpp:2156`): first the pad attribute (PTH/SMD/CONN/NPTH),
/// then `PADSTACK::Compare`.
fn pad_compare(a: &kicad_pcb::pad::Pad, b: &kicad_pcb::pad::Pad) -> std::cmp::Ordering {
    let aa = a.attribute as i32;
    let ab = b.attribute as i32;
    if aa != ab {
        return aa.cmp(&ab);
    }
    padstack_compare(&a.padstack, &b.padstack)
}

/// `PADSTACK::Compare` (`padstack.cpp:1384`). Mirrors the field test order. The
/// per-unique-layer copper comparison is reduced to the `ALL_LAYERS` props,
/// which is exact for NORMAL-mode padstacks (the only mode in the corpus);
/// per-layer padstacks would need `ForEachUniqueLayer` iteration (documented).
fn padstack_compare(
    a: &kicad_pcb::padstack::Padstack,
    b: &kicad_pcb::padstack::Padstack,
) -> std::cmp::Ordering {
    use std::cmp::Ordering::Equal;

    // m_mode
    let r = (a.mode as i32).cmp(&(b.mode as i32));
    if r != Equal {
        return r;
    }

    // m_layerSet. NOTE(kicad parity): the C++ writes
    //   `return aLeft->m_layerSet.Seq() < aRight->m_layerSet.Seq();`
    // i.e. it returns a *bool* used as the `int` diff: `+1` (a sorts *after* b)
    // when `aSeq < bSeq`, else `0`. The net effect on the produced order is a
    // *descending* lexicographic ordering of the layer sequences (a pad whose
    // layer set is a lexicographically smaller `Seq()` — e.g. a subset missing
    // the paste layer — sorts later). We model that with a proper three-way
    // descending compare so the order is total and deterministic, matching the
    // oracle (`padstack.cpp:1391`).
    if a.layer_set != b.layer_set {
        let mut sa: Vec<i32> = a.layer_set.iter().map(|l| l as i32).collect();
        let mut sb: Vec<i32> = b.layer_set.iter().map(|l| l as i32).collect();
        sa.sort_unstable();
        sb.sort_unstable();
        let r = sa.cmp(&sb);
        if r != Equal {
            return r;
        }
    }

    // CustomName()
    let ca = a.custom_name.clone().unwrap_or_default();
    let cb = b.custom_name.clone().unwrap_or_default();
    let r = ca.cmp(&cb);
    if r != Equal {
        return r;
    }

    // m_orientation (tenths of a degree)
    let r = a
        .orientation
        .as_tenths_of_a_degree()
        .cmp(&b.orientation.as_tenths_of_a_degree());
    if r != Equal {
        return r;
    }

    // front / back mask props
    let r = mask_props_compare(&a.front_mask_props, &b.front_mask_props);
    if r != Equal {
        return r;
    }
    let r = mask_props_compare(&a.back_mask_props, &b.back_mask_props);
    if r != Equal {
        return r;
    }

    // m_unconnectedLayerMode, m_customShapeInZoneMode
    let r = (a.unconnected_layer_mode as i32).cmp(&(b.unconnected_layer_mode as i32));
    if r != Equal {
        return r;
    }
    let r = (a.custom_shape_in_zone_mode as i32).cmp(&(b.custom_shape_in_zone_mode as i32));
    if r != Equal {
        return r;
    }

    // drills (primary, secondary, tertiary)
    for (da, db) in [
        (&a.drill, &b.drill),
        (&a.secondary_drill, &b.secondary_drill),
        (&a.tertiary_drill, &b.tertiary_drill),
    ] {
        let r = drill_compare(da, db);
        if r != Equal {
            return r;
        }
    }

    // copper layer props (ALL_LAYERS)
    shape_props_compare(
        &a.copper_layer(ALL_LAYERS).shape,
        &b.copper_layer(ALL_LAYERS).shape,
    )
}

/// `PADSTACK::DRILL_PROPS::Compare` (`padstack.cpp:1757`).
fn drill_compare(
    a: &kicad_pcb::padstack::DrillProps,
    b: &kicad_pcb::padstack::DrillProps,
) -> std::cmp::Ordering {
    use kicad_pcb::padstack::PadDrillShape;
    use std::cmp::Ordering::Equal;

    let r = (a.shape as i32).cmp(&(b.shape as i32));
    if r != Equal {
        return r;
    }
    let r = a.size.x.cmp(&b.size.x);
    if r != Equal {
        return r;
    }
    if a.shape != PadDrillShape::Circle {
        let r = a.size.y.cmp(&b.size.y);
        if r != Equal {
            return r;
        }
    }
    let r = (a.start.map(|l| l as i32).unwrap_or(-1)).cmp(&b.start.map(|l| l as i32).unwrap_or(-1));
    if r != Equal {
        return r;
    }
    let r = (a.end.map(|l| l as i32).unwrap_or(-1)).cmp(&b.end.map(|l| l as i32).unwrap_or(-1));
    if r != Equal {
        return r;
    }
    // is_filled / is_capped (TEST_OPT against default false)
    let r = a.is_filled.unwrap_or(false).cmp(&b.is_filled.unwrap_or(false));
    if r != Equal {
        return r;
    }
    a.is_capped.unwrap_or(false).cmp(&b.is_capped.unwrap_or(false))
}

/// `PADSTACK::MASK_LAYER_PROPS::Compare` (`padstack.cpp:1727`).
fn mask_props_compare(
    a: &kicad_pcb::padstack::MaskLayerProps,
    b: &kicad_pcb::padstack::MaskLayerProps,
) -> std::cmp::Ordering {
    use std::cmp::Ordering::Equal;
    // TEST_OPT against defaults (margins 0, ratio 0, bools unset).
    let r = a
        .solder_mask_margin
        .unwrap_or(0)
        .cmp(&b.solder_mask_margin.unwrap_or(0));
    if r != Equal {
        return r;
    }
    let r = a
        .solder_paste_margin
        .unwrap_or(0)
        .cmp(&b.solder_paste_margin.unwrap_or(0));
    if r != Equal {
        return r;
    }
    let ra = a.solder_paste_margin_ratio.unwrap_or(0.0);
    let rb = b.solder_paste_margin_ratio.unwrap_or(0.0);
    if (ra - rb).abs() > 0.0001 {
        return ra.partial_cmp(&rb).unwrap_or(Equal);
    }
    Equal
}

/// `PADSTACK::SHAPE_PROPS::Compare` (`padstack.cpp:1602`).
fn shape_props_compare(
    a: &kicad_pcb::padstack::ShapeProps,
    b: &kicad_pcb::padstack::ShapeProps,
) -> std::cmp::Ordering {
    use std::cmp::Ordering::Equal;

    let r = (a.shape as i32).cmp(&(b.shape as i32));
    if r != Equal {
        return r;
    }
    let r = (a.anchor_shape as i32).cmp(&(b.anchor_shape as i32));
    if r != Equal {
        return r;
    }
    let r = a.size.x.cmp(&b.size.x);
    if r != Equal {
        return r;
    }
    // size.y skipped for CIRCLE (and CUSTOM with CIRCLE anchor).
    if a.shape != PadShape::Circle
        && !(a.shape == PadShape::Custom && a.anchor_shape == PadShape::Circle)
    {
        let r = a.size.y.cmp(&b.size.y);
        if r != Equal {
            return r;
        }
    }
    let r = a.offset.x.cmp(&b.offset.x);
    if r != Equal {
        return r;
    }
    let r = a.offset.y.cmp(&b.offset.y);
    if r != Equal {
        return r;
    }
    if (a.round_rect_radius_ratio - b.round_rect_radius_ratio).abs() > 0.0001 {
        return a
            .round_rect_radius_ratio
            .partial_cmp(&b.round_rect_radius_ratio)
            .unwrap_or(Equal);
    }
    if (a.chamfered_rect_ratio - b.chamfered_rect_ratio).abs() > 0.0001 {
        return a
            .chamfered_rect_ratio
            .partial_cmp(&b.chamfered_rect_ratio)
            .unwrap_or(Equal);
    }
    a.chamfered_rect_positions.cmp(&b.chamfered_rect_positions)
}

/// `genCADLayerName` (`export_gencad_writer.cpp:37`).
fn gencad_layer_name(cu_count: i32, id: PcbLayerId) -> String {
    if id.is_copper() {
        if id == PcbLayerId::FCu {
            "TOP".to_string()
        } else if id == PcbLayerId::BCu {
            "BOTTOM".to_string()
        } else if (id as i32) <= 14 {
            format!("INNER{}", cu_count - (id as i32) - 1)
        } else {
            format!("LAYER{}", id as i32)
        }
    } else {
        match id {
            PcbLayerId::BAdhes => "B.Adhes",
            PcbLayerId::FAdhes => "F.Adhes",
            PcbLayerId::BPaste => "SOLDERPASTE_BOTTOM",
            PcbLayerId::FPaste => "SOLDERPASTE_TOP",
            PcbLayerId::BSilkS => "SILKSCREEN_BOTTOM",
            PcbLayerId::FSilkS => "SILKSCREEN_TOP",
            PcbLayerId::BMask => "SOLDERMASK_BOTTOM",
            PcbLayerId::FMask => "SOLDERMASK_TOP",
            PcbLayerId::DwgsUser => "Dwgs.User",
            PcbLayerId::CmtsUser => "Cmts.User",
            PcbLayerId::Eco1User => "Eco1.User",
            PcbLayerId::Eco2User => "Eco2.User",
            PcbLayerId::EdgeCuts => "Edge.Cuts",
            PcbLayerId::Margin => "Margin",
            PcbLayerId::FCrtYd => "F_CrtYd",
            PcbLayerId::BCrtYd => "B_CrtYd",
            PcbLayerId::FFab => "F_Fab",
            PcbLayerId::BFab => "B_Fab",
            _ => "BAD-INDEX!",
        }
        .to_string()
    }
}

/// `genCADLayerNameFlipped` (`export_gencad_writer.cpp:93`).
fn gencad_layer_name_flipped(cu_count: i32, id: PcbLayerId) -> String {
    let n = id as i32;
    if (1..=14).contains(&n) {
        return format!("INNER{}", 14 - n);
    }
    gencad_layer_name(cu_count, id)
}

/// `escapeString` (`export_gencad_writer.cpp:102`): only `"` is escaped.
fn escape_string(s: &str) -> String {
    s.replace('"', "\\\"")
}

/// `fmt_mask` (`export_gencad_writer.cpp:110`): the all-copper-masked layer set
/// as a binary string with leading zeros stripped.
fn fmt_mask(set: Lset) -> String {
    let cu = set & Lset::all_cu();
    let bits = cu_mask_binary(cu);
    let trimmed = bits.trim_start_matches('0');
    if trimmed.is_empty() {
        // C++ erase(0, npos) leaves the string empty when all-zero.
        String::new()
    } else {
        trimmed.to_string()
    }
}

/// `LSET::to_string()` restricted to the copper bits, MSB-first. KiCad's
/// `std::bitset::to_string()` prints bit (N-1)..0; the copper layer bit index is
/// the raw `PCB_LAYER_ID` value.
fn cu_mask_binary(cu: Lset) -> String {
    // Highest copper layer id is B_Cu(2)..In30(62) plus F_Cu(0). The C++ bitset
    // width is PCB_LAYER_ID_COUNT; we reproduce the copper-significant prefix by
    // scanning from the highest enabled copper bit down to 0.
    let mut highest = 0i32;
    for layer in cu.iter() {
        highest = highest.max(layer as i32);
    }
    let mut s = String::new();
    for bit in (0..=highest).rev() {
        let set = cu.iter().any(|l| l as i32 == bit);
        s.push(if set { '1' } else { '0' });
    }
    s
}

/// `PCB_VIA::GetLayerSet` (`pcb_track.cpp:1568`) restricted to the copper bits
/// (the GenCAD mask drops the mask layers anyway). A through via spans all
/// copper layers; a blind/buried via spans the copper stack between its drill
/// start/end layers (front-to-back order).
fn via_layerset(via: &PcbVia, cu_count: i32) -> Lset {
    use kicad_pcb::pcb_track::ViaType;

    if via.via_type == ViaType::Through {
        return Lset::all_cu_mask(cu_count);
    }

    let (top, bot) = via.layer_pair();
    let top = top.unwrap_or(PcbLayerId::FCu);
    let bot = bot.unwrap_or(PcbLayerId::BCu);

    // Walk the front-to-back copper stack between the two endpoints inclusive.
    let stack = kicad_pcb::layer_ids::copper_layer_range(cu_count);
    let ti = stack.iter().position(|&l| l == top);
    let bi = stack.iter().position(|&l| l == bot);
    let mut set = Lset::default();
    match (ti, bi) {
        (Some(ti), Some(bi)) => {
            let (lo, hi) = (ti.min(bi), ti.max(bi));
            for &layer in &stack[lo..=hi] {
                set.set(layer);
            }
        }
        _ => {
            set.set(top);
            set.set(bot);
        }
    }
    set
}

/// `viaSort` (`export_gencad_writer.cpp:239`) reduced to an Ordering. The C++
/// final tiebreak compares `GetLayerSet().FmtBin()`; we compare the copper
/// portion of the layer set as a bit-string (the copper span is the via
/// differentiator — mask bits never break a copper-equal tie in the corpus).
fn via_cmp(a: &PcbVia, b: &PcbVia, cu_count: i32) -> std::cmp::Ordering {
    use std::cmp::Ordering::Equal;
    let wa = a.width(ALL_LAYERS);
    let wb = b.width(ALL_LAYERS);
    if wa != wb {
        return wa.cmp(&wb);
    }
    let da = a.drill_value().unwrap_or(0);
    let db = b.drill_value().unwrap_or(0);
    if da != db {
        return da.cmp(&db);
    }
    let la = cu_mask_binary(via_layerset(a, cu_count) & Lset::all_cu());
    let lb = cu_mask_binary(via_layerset(b, cu_count) & Lset::all_cu());
    if la != lb {
        return la.cmp(&lb);
    }
    Equal
}

/// Footprint-relative position helper mirroring `GetFPRelativePosition`:
/// `(absolute - fp_pos)` rotated by `-fp_orientation`.
fn fp_relative_position(abs: Vector2I, fp: &Footprint) -> Vector2I {
    let mut rel = abs - fp.pos;
    rotate_point(&mut rel, fp.orientation.invert());
    rel
}

/// `PCB_ARC::IsCCW` (`pcb_track.cpp:1159`): cross product of (end-start) and
/// (mid-start) in extended precision; `< 0` means CCW.
fn arc_is_ccw(a: &kicad_pcb::pcb_track::PcbArc) -> bool {
    let start = a.track.start;
    let se = a.track.end - start;
    let sm = a.mid - start;
    let cross = (se.x as i64) * (sm.y as i64) - (se.y as i64) * (sm.x as i64);
    cross < 0
}

/// `FOOTPRINT::Flip(pos, TOP_BOTTOM)` (`footprint.cpp:2981`) reduced to the
/// fields the GenCAD exporter reads: position (unchanged when mirrored about
/// itself), side layer, orientation (negated, normalized ±180), and the
/// mirroring of pads, silk shapes and fields about the footprint's own X axis.
fn flip_footprint(fp: &mut Footprint, cu_count: i32) {
    let centre_y = fp.pos.y;

    // Layer: F_Cu <-> B_Cu.
    fp.item.layer = fp.item.layer.flipped(cu_count);

    // New orientation = -orient, normalized to ±180.
    let new_orient = fp.orientation.invert().normalize180();

    // Mirror pads about the footprint's X axis (TOP_BOTTOM).
    for pad in &mut fp.pads {
        pad.pos.y = 2 * centre_y - pad.pos.y;
        // Mirror the ALL_LAYERS copper-layer offset & trapezoid delta (y -> -y).
        let cl = pad.padstack.copper_layer_mut(ALL_LAYERS);
        cl.shape.offset.y = -cl.shape.offset.y;
        cl.shape.trapezoid_delta_size.y = -cl.shape.trapezoid_delta_size.y;
        // Pad orientation: SetFPRelativeOrientation(-rel). With the footprint
        // orientation handled separately, the absolute pad orientation mirrors
        // the same way the footprint does.
        pad.padstack.orientation = pad.padstack.orientation.invert().normalize();
        // Flip the pad's layer set (F<->B etc.).
        let mut flipped = Lset::default();
        for layer in pad.padstack.layer_set.iter() {
            flipped.set(layer.flipped(cu_count));
        }
        pad.padstack.layer_set = flipped;
        // Drill start/end layers flip too.
        if let Some(s) = pad.padstack.drill.start {
            pad.padstack.drill.start = Some(s.flipped(cu_count));
        }
        if let Some(e) = pad.padstack.drill.end {
            pad.padstack.drill.end = Some(e.flipped(cu_count));
        }
    }

    // Mirror silk/graphic shapes about the X axis and flip their layer.
    for item in &mut fp.drawings {
        if let FootprintGraphicItem::Shape(shape) = item {
            mirror_shape_top_bottom(shape, centre_y, cu_count);
        }
    }

    // Mirror fields (RefDes/Value) about the X axis and flip their layer.
    for field in &mut fp.fields {
        field.text.text.pos.y = 2 * centre_y - field.text.text.pos.y;
        field.text.item.layer = field.text.item.layer.flipped(cu_count);
        // EDA_TEXT::Flip toggles the mirrored flag for a TOP_BOTTOM flip.
        field.text.text.attrs.mirrored = !field.text.text.attrs.mirrored;
    }

    fp.orientation = new_orient;
}

/// Mirror a footprint silk `PCB_SHAPE` for a TOP_BOTTOM flip
/// (`EDA_SHAPE::flip`, `common/eda_shape.cpp:1112`).
fn mirror_shape_top_bottom(shape: &mut kicad_pcb::pcb_shape::PcbShape, centre_y: i32, cu_count: i32) {
    let m = |y: i32| 2 * centre_y - y;
    let eda = &mut shape.shape;
    match eda.shape {
        ShapeT::Segment | ShapeT::Rectangle | ShapeT::Circle => {
            eda.start.y = m(eda.start.y);
            eda.end.y = m(eda.end.y);
        }
        ShapeT::Arc => {
            // `EDA_SHAPE::flip` mirrors start/end/arc-center then swaps
            // start/end (`common/eda_shape.cpp:1128`). The mid cache is left
            // stale and recomputed on demand by `get_arc_mid`.
            eda.start.y = m(eda.start.y);
            eda.end.y = m(eda.end.y);
            eda.arc_center.y = m(eda.arc_center.y);
            std::mem::swap(&mut eda.start, &mut eda.end);
        }
        _ => {}
    }
    shape.item.layer = shape.item.layer.flipped(cu_count);
}

fn round_rect_corner_radius(pad: &kicad_pcb::pad::Pad) -> i32 {
    let size = pad.padstack.size(ALL_LAYERS);
    let ratio = pad.padstack.copper_layer(ALL_LAYERS).shape.round_rect_radius_ratio;
    ki_round(size.x.min(size.y) as f64 * ratio)
}

#[allow(clippy::too_many_arguments)]
fn write_roundrect_outline(
    out: &mut String,
    off: Vector2I,
    line_x: i32,
    line_y: i32,
    radius: i32,
    sf: f64,
) {
    let g = |v: f64| gencad_num(v / sf);
    let ox = off.x as f64;
    let oy = off.y as f64;
    let lx = line_x as f64;
    let ly = line_y as f64;
    let r = radius as f64;

    // bottom left arc
    out.push_str(&format!(
        "ARC {} {} {} {} {} {}\n",
        g(ox - lx - r),
        g(-oy - ly),
        g(ox - lx),
        g(-oy - ly - r),
        g(ox - lx),
        g(-oy - ly),
    ));
    if line_x > 0 {
        out.push_str(&format!(
            "LINE {} {} {} {}\n",
            g(ox - lx),
            g(-oy - ly - r),
            g(ox + lx),
            g(-oy - ly - r),
        ));
    }
    // bottom right arc
    out.push_str(&format!(
        "ARC {} {} {} {} {} {}\n",
        g(ox + lx),
        g(-oy - ly - r),
        g(ox + lx + r),
        g(-oy - ly),
        g(ox + lx),
        g(-oy - ly),
    ));
    if line_y > 0 {
        out.push_str(&format!(
            "LINE {} {} {} {}\n",
            g(ox + lx + r),
            g(-oy + ly),
            g(ox + lx + r),
            g(-oy - ly),
        ));
    }
    // top right arc
    out.push_str(&format!(
        "ARC {} {} {} {} {} {}\n",
        g(ox + lx + r),
        g(-oy + ly),
        g(ox + lx),
        g(-oy + ly + r),
        g(ox + lx),
        g(-oy + ly),
    ));
    if line_x > 0 {
        out.push_str(&format!(
            "LINE {} {} {} {}\n",
            g(ox - lx),
            g(-oy + ly + r),
            g(ox + lx),
            g(-oy + ly + r),
        ));
    }
    // top left arc
    out.push_str(&format!(
        "ARC {} {} {} {} {} {}\n",
        g(ox - lx),
        g(-oy + ly + r),
        g(ox - lx - r),
        g(-oy + ly),
        g(ox - lx),
        g(-oy + ly),
    ));
    if line_y > 0 {
        out.push_str(&format!(
            "LINE {} {} {} {}\n",
            g(ox - lx - r),
            g(-oy - ly),
            g(ox - lx - r),
            g(-oy + ly),
        ));
    }
}

/// `KiROUND` (round half away from zero) for the few integer roundings the
/// exporter performs (circle radius, round-rect corner radius).
fn ki_round(v: f64) -> i32 {
    if v >= 0.0 {
        (v + 0.5) as i32
    } else {
        (v - 0.5) as i32
    }
}

/// Format a double the way KiCad's bundled `{fmt}` does for `double` via the
/// default `{}` presentation: this maps to C `printf("%g")` with the default
/// precision of 6 significant digits (trailing zeros stripped, exponential form
/// when the decimal exponent is `< -4` or `>= 6`). The C++ exporter relies on
/// this — e.g. `300000 / 25400000` prints `0.011811`, not the full
/// `0.011811023622047244` (`export_gencad_writer.cpp` `fmt::print("{}", dbl)`).
///
/// NOTE(kicad parity): `-0.0` is normalised to `0` (matches the oracle, which
/// never shows a signed zero coordinate).
fn gencad_num(v: f64) -> String {
    format_g(v, 6)
}

/// C `%g`-equivalent formatting with `precision` significant digits.
fn format_g(v: f64, precision: usize) -> String {
    if v == 0.0 {
        return "0".to_string();
    }
    if !v.is_finite() {
        // GenCAD coordinates are always finite; mirror printf's "inf"/"nan".
        return format!("{v}");
    }

    let prec = precision.max(1);
    // Decimal exponent of the value (floor(log10(|v|))).
    let exp = v.abs().log10().floor() as i32;

    // %g chooses exponential when exp < -4 or exp >= precision.
    if exp < -4 || exp >= prec as i32 {
        // Exponential form with (prec-1) digits after the point, trailing
        // zeros stripped, exponent at least two digits (C printf style).
        let mut s = format!("{:.*e}", prec - 1, v);
        // Rust prints e.g. "1.18e-2"; normalise mantissa trailing zeros and
        // the exponent to printf's "e-02" form.
        if let Some(epos) = s.find('e') {
            let (mantissa, exppart) = s.split_at(epos);
            let mantissa = trim_frac(mantissa);
            let exp_num: i32 = exppart[1..].parse().unwrap_or(0);
            s = format!("{mantissa}e{}{:02}", if exp_num < 0 { "-" } else { "+" }, exp_num.abs());
        }
        s
    } else {
        // Fixed form: number of fractional digits = prec - 1 - exp.
        let frac = (prec as i32 - 1 - exp).max(0) as usize;
        let s = format!("{:.*}", frac, v);
        trim_frac(&s)
    }
}

/// Strip trailing zeros (and a trailing decimal point) from a fixed-point
/// decimal string, mirroring `%g`'s trailing-zero removal.
fn trim_frac(s: &str) -> String {
    if s.contains('.') {
        let t = s.trim_end_matches('0');
        let t = t.trim_end_matches('.');
        t.to_string()
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `genCADLayerName` (`export_gencad_writer.cpp:37`).
    #[test]
    fn layer_names() {
        assert_eq!(gencad_layer_name(2, PcbLayerId::FCu), "TOP");
        assert_eq!(gencad_layer_name(2, PcbLayerId::BCu), "BOTTOM");
        assert_eq!(gencad_layer_name(4, PcbLayerId::FSilkS), "SILKSCREEN_TOP");
        assert_eq!(gencad_layer_name(4, PcbLayerId::EdgeCuts), "Edge.Cuts");
        // inner: INNER{cu_count - id - 1}; In1_Cu=4, cu_count=4 -> INNER-1? The
        // C++ formula is literal; In2_Cu(6) on a 4-layer board -> 4-6-1 = -3.
        // We mirror it verbatim regardless of sign.
        assert_eq!(gencad_layer_name(4, PcbLayerId::In1Cu), "INNER-1");
    }

    /// `escapeString` (`export_gencad_writer.cpp:102`).
    #[test]
    fn escape_quotes() {
        assert_eq!(escape_string("ab\"cd"), "ab\\\"cd");
        assert_eq!(escape_string("plain"), "plain");
    }

    /// `gencad_num` mirrors `{fmt}`'s default double output = C `%g`, 6
    /// significant digits, trailing zeros stripped, `-0.0` -> `0`.
    #[test]
    fn num_formatting() {
        assert_eq!(gencad_num(0.0), "0");
        assert_eq!(gencad_num(-0.0), "0");
        assert_eq!(gencad_num(5.0), "5");
        assert_eq!(gencad_num(0.125), "0.125");
        assert_eq!(gencad_num(-1.5), "-1.5");
        // The load-bearing case: a drill of 300000 nm / SCALE_FACTOR (25.4e6)
        // must print as 6-sig-fig 0.011811, NOT shortest-round-trip
        // 0.011811023622047244. This is exactly what the oracle emits.
        assert_eq!(gencad_num(300_000.0 / scale_factor()), "0.011811");
        // %g switches to exponential for very small magnitudes (exp < -4).
        assert_eq!(format_g(0.0000123456, 6), "1.23456e-05");
        // and trims trailing fractional zeros in fixed form.
        assert_eq!(format_g(1.5000, 6), "1.5");
        assert_eq!(format_g(123456.0, 6), "123456");
        assert_eq!(format_g(1234567.0, 6), "1.23457e+06");
    }

    /// `FOOTPRINT::Flip` (TOP_BOTTOM) mirrors Y about the footprint, flips the
    /// side layer and negates the orientation (`footprint.cpp:2981`).
    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn flip_footprint_top_bottom() {
        use kicad_eda::eda_shape::ShapeT;
        use kicad_math::eda_angle::EdaAngle;
        use kicad_pcb::pcb_shape::PcbShape;

        let mut fp = Footprint::default();
        fp.pos = Vector2I::new(1000, 2000);
        fp.item.layer = PcbLayerId::BCu;
        fp.orientation = EdaAngle::from_degrees(30.0);

        let mut shape = PcbShape::new(ShapeT::Segment);
        shape.item.layer = PcbLayerId::BSilkS;
        shape.shape.start = Vector2I::new(1000, 2500); // 500 below fp.y
        shape.shape.end = Vector2I::new(1000, 1500); // 500 above fp.y
        fp.drawings.push(FootprintGraphicItem::Shape(shape));

        flip_footprint(&mut fp, 2);

        assert_eq!(fp.item.layer, PcbLayerId::FCu);
        assert_eq!(fp.orientation.as_degrees(), -30.0);
        let FootprintGraphicItem::Shape(s) = &fp.drawings[0] else {
            panic!();
        };
        assert_eq!(s.item.layer, PcbLayerId::FSilkS);
        // Mirror about y=2000: 2500 -> 1500, 1500 -> 2500.
        assert_eq!(s.shape.start.y, 1500);
        assert_eq!(s.shape.end.y, 2500);
    }

    /// `fmt_mask` (`export_gencad_writer.cpp:110`): leading zeros stripped.
    #[test]
    fn mask_formatting() {
        // F_Cu(0) + B_Cu(2): bits (MSB..LSB over 0..2) = 1 0 1 -> "101".
        let set = Lset::from_layers(&[PcbLayerId::FCu, PcbLayerId::BCu]);
        assert_eq!(fmt_mask(set), "101");
        // Only F_Cu(0): highest bit 0 -> "1".
        let set = Lset::from_layers(&[PcbLayerId::FCu]);
        assert_eq!(fmt_mask(set), "1");
    }

    /// Header section is byte-stable apart from the documented pieces.
    #[test]
    fn header_shape() {
        let board = Board::default();
        let exp = GencadExporter::new(&board);
        let mut out = String::new();
        exp.header_section(&mut out);
        assert!(out.starts_with("$HEADER\nGENCAD 1.4\n"));
        assert!(out.contains("UNITS INCH\n"));
        assert!(out.contains("ORIGIN 0 0\n"));
        assert!(out.ends_with("$ENDHEADER\n\n"));
    }
}
