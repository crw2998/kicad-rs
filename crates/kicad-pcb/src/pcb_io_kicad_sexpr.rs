//! Port of the *writer* half of
//! `pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp` (`PCB_IO_KICAD_SEXPR`
//! `Format`/`format` methods plus the `SaveBoard` / `FootprintSave` string
//! pipelines).
//!
//! The C++ saves through a `PRETTIFIED_FILE_OUTPUTFORMATTER`: the format
//! methods emit a compact token stream and `KICAD_FORMAT::Prettify`
//! (`kicad_eda::kicad_io_utils::prettify`) lays it out on `Finish()`.
//! [`save_board_to_string`] / [`save_footprint_to_string`] reproduce the
//! exact bytes the C++ writes to disk (minus the file/rename plumbing).
//!
//! Deliberately not ported (see COVERAGE.md): `FP_CACHE` (footprint-library
//! directory cache), the GUI confirmation in `SaveBoard`
//! (`GroupsSanityCheck` prompt), font embedding (`EmbedFonts`) and
//! `formatRenderCache` (requires glyph rendering).

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_core::eda_units::EdaDataType;
use kicad_core::kiid::Kiid;
use kicad_eda::eda_shape::{EdaShape, FillT, ShapeT};
use kicad_eda::kicad_io_utils::ctl_flags::*;
use kicad_eda::kicad_io_utils::{format_bool, format_opt_bool, format_uuid, prettify, FormatMode};
use kicad_eda::units_fmt::{format_angle, format_g, format_g10, format_internal_units_typed};
use kicad_math::eda_angle::{ANGLE_45, ANGLE_90};
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::vector2d::Vector2I;
use kicad_sexpr::richio::OutputFormatter;
use kicad_sexpr::{format_double_2_str, StringFormatter};

use crate::board::{
    Board, BoardDrawingItem, TrackItem, FILLED_AREAS_THICKNESS_DROPPED_VERSION,
    SEXPR_BOARD_FILE_VERSION,
};
use crate::board_design_settings::BoardDesignSettings;
use crate::footprint::{
    Footprint, FootprintGraphicItem, FootprintStackup, FP_BOARD_ONLY, FP_DNP, FP_EXCLUDE_FROM_BOM,
    FP_EXCLUDE_FROM_POS_FILES, FP_IS_PLACED, FP_SMD, FP_THROUGH_HOLE,
};
use crate::layer_ids::{PcbLayerId, MAX_CU_LAYERS, PCB_LAYER_ID_COUNT};
use crate::lset::Lset;
use crate::netinfo::NetinfoItem;
use crate::pad::{
    Pad, PadSimElectricalType, RECT_CHAMFER_BOTTOM_LEFT, RECT_CHAMFER_BOTTOM_RIGHT,
    RECT_CHAMFER_TOP_LEFT, RECT_CHAMFER_TOP_RIGHT,
};
use crate::padstack::{
    CustomShapeZoneMode, PadAttrib, PadDrillPostMachiningMode, PadDrillShape, PadProp, PadShape,
    Padstack, PadstackMode, PostMachiningProps, UnconnectedLayerMode, ALL_LAYERS, INNER_LAYERS,
};
use crate::pcb_barcode::{BarcodeEccT, BarcodeT, PcbBarcode};
use crate::pcb_dimension::{
    DimArrowDirection, PcbDimAligned, PcbDimCenter, PcbDimLeader, PcbDimOrthogonal, PcbDimRadial,
    PcbDimensionBase,
};
use crate::pcb_field::PcbField;
use crate::pcb_generator::{GeneratorPropValue, PcbGenerator};
use crate::pcb_group::PcbGroup;
use crate::pcb_point::PcbPoint;
use crate::pcb_reference_image::PcbReferenceImage;
use crate::pcb_shape::PcbShape;
use crate::pcb_table::PcbTable;
use crate::pcb_target::PcbTarget;
use crate::pcb_text::{PcbText, TextRenderCache};
use crate::pcb_textbox::PcbTextbox;
use crate::pcb_track::{PcbArc, PcbTrack, PcbVia, ViaType, ZoneLayerOverride};
use crate::teardrop_parameters::TeardropParameters;
use crate::zone::Zone;
use crate::zone_settings::{
    IslandRemovalMode, PlacementSourceT, TeardropType, ThievingPattern, ZoneBorderDisplayStyle,
    ZoneFillMode, ZoneLayerProperties, SMOOTHING_CHAMFER, SMOOTHING_FILLET, SMOOTHING_NONE,
};
use crate::zones::ZoneConnection;

/// `GetMajorMinorVersion()` (`common/build_version.cpp:121`) —
/// `KICAD_MAJOR_MINOR_VERSION` of the pinned master tree (file version
/// 20260603 ⇒ KiCad 10.99 development builds).
pub const GENERATOR_VERSION: &str = "10.99";

/// `CTL_FOR_LIBRARY` (`pcb_io_kicad_sexpr.h:225`).
pub const CTL_FOR_LIBRARY: i32 =
    CTL_OMIT_PAD_NETS | CTL_OMIT_UUIDS | CTL_OMIT_PATH | CTL_OMIT_AT | CTL_OMIT_LIBNAME;

/// `CTL_FOR_BOARD` (`pcb_io_kicad_sexpr.h:230`).
pub const CTL_FOR_BOARD: i32 = CTL_OMIT_INITIAL_COMMENTS | CTL_OMIT_FOOTPRINT_VERSION;

// -------------------------------------------------------------------------
// formatInternalUnits helpers (`pcb_io_kicad_sexpr.cpp:456-478`)
// -------------------------------------------------------------------------

/// `formatInternalUnits( int, EDA_DATA_TYPE = DISTANCE )`.
fn fmt_iu(v: i32) -> String {
    format_internal_units_typed(&PCB_IU_SCALE, v, EdaDataType::Distance)
}

fn fmt_iu_typed(v: i32, data_type: EdaDataType) -> String {
    format_internal_units_typed(&PCB_IU_SCALE, v, data_type)
}

/// `formatInternalUnits( const VECTOR2I& )`.
fn fmt_iu_pt(v: Vector2I) -> String {
    format!("{} {}", fmt_iu(v.x), fmt_iu(v.y))
}

/// `formatInternalUnits( const VECTOR2I&, const FOOTPRINT* )`.
fn fmt_iu_pt_fp(v: Vector2I, parent: Option<&Footprint>) -> String {
    match parent {
        Some(fp) => {
            let mut coord = v - fp.pos;
            kicad_math::trigo::rotate_point(&mut coord, -fp.orientation);
            fmt_iu_pt(coord)
        }
        None => fmt_iu_pt(v),
    }
}

/// `OUTPUTFORMATTER::Quotew` — always wraps in quotes, escaping specials.
fn quoted(s: &str) -> String {
    kicad_sexpr::quotes(s)
}

/// `aText->GetFont() && aText->GetFont()->IsOutline()`: `EDA_TEXT`'s font
/// pointer is non-null iff the file carried `(font (face ...))`, and
/// `FONT::GetFont` resolves every face to an *outline* font unless the
/// name is empty or starts with the stroke-font name (font.cpp:170,
/// `KICAD_FONT_NAME` = "KiCad Font"; missing system fonts substitute to
/// another outline font, never back to stroke).
fn uses_outline_font(text: &kicad_eda::eda_text::EdaText) -> bool {
    let face = &text.attrs.font_name;
    !face.is_empty() && !face.starts_with(kicad_font::font::KICAD_FONT_NAME)
}

// -------------------------------------------------------------------------
// `isDefaultTeardropParameters` (`pcb_io_kicad_sexpr.cpp:766`)
// -------------------------------------------------------------------------

fn is_default_teardrop_parameters(td: &TeardropParameters) -> bool {
    let defaults = TeardropParameters::default();

    td.enabled == defaults.enabled
        && td.best_length_ratio == defaults.best_length_ratio
        && td.td_max_len == defaults.td_max_len
        && td.best_width_ratio == defaults.best_width_ratio
        && td.td_max_width == defaults.td_max_width
        && td.curved_edges == defaults.curved_edges
        && td.width_to_size_filter_ratio == defaults.width_to_size_filter_ratio
        && td.allow_use_two_tracks == defaults.allow_use_two_tracks
        && td.td_on_pads_in_zones == defaults.td_on_pads_in_zones
}

// -------------------------------------------------------------------------
// Dimension dispatch view (the C++ uses dynamic_cast chains)
// -------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum DimRef<'a> {
    Aligned(&'a PcbDimAligned),
    Orthogonal(&'a PcbDimOrthogonal),
    Radial(&'a PcbDimRadial),
    Leader(&'a PcbDimLeader),
    Center(&'a PcbDimCenter),
}

impl<'a> DimRef<'a> {
    fn base(&self) -> &'a PcbDimensionBase {
        match self {
            DimRef::Aligned(d) => &d.dim,
            DimRef::Orthogonal(d) => &d.aligned.dim,
            DimRef::Radial(d) => &d.dim,
            DimRef::Leader(d) => &d.dim,
            DimRef::Center(d) => &d.dim,
        }
    }

    /// The `PCB_DIM_ALIGNED` part (aligned or orthogonal), like the C++
    /// `dynamic_cast<const PCB_DIM_ALIGNED*>`.
    fn aligned(&self) -> Option<&'a PcbDimAligned> {
        match self {
            DimRef::Aligned(d) => Some(d),
            DimRef::Orthogonal(d) => Some(&d.aligned),
            _ => None,
        }
    }
}

// -------------------------------------------------------------------------
// The writer
// -------------------------------------------------------------------------

/// KiCad 9's board file format version ("Expand User layers to arbitrary
/// count") — the newest version a stock KiCad 9.0.x can open, and therefore
/// the version a compat-targeted save writes (see
/// [`save_board_to_string_preserving_version`]).
pub const V9_BOARD_FILE_VERSION: i32 = 20241229;

/// 20251028 "Stop writing netcodes": at/after this version items carry net
/// *names* only; before it the file needs the numbered `(net N "NAME")` table
/// after the header plus contextual numbered references (pad `(net N "NAME")`,
/// zone `(net N) (net_name "NAME")`, track/via/shape `(net N)`).
const NETCODES_DROPPED_VERSION: i32 = 20251028;

/// 20250228 "ipc-4761 via protection features": at/after this version the
/// setup + padstacks carry `(tenting (front yes)…)` / `(covering …)` /
/// `(plugging …)` / `(capping …)` / `(filling …)`. Before it, only the bare
/// tenting form exists (`(tenting front back)` / `(tenting none)`).
const IPC4761_VIA_PROTECTION_VERSION: i32 = 20250228;

/// 20250324 "Jumper pads": `duplicate_pad_numbers_are_jumpers` +
/// `jumper_pad_groups` footprint tokens.
const JUMPER_PADS_VERSION: i32 = 20250324;

/// 20250801 "(island) -> (island yes/no)".
const ISLAND_BOOL_VERSION: i32 = 20250801;

/// The writer half of `PCB_IO_KICAD_SEXPR`.
pub struct PcbIoKicadSexpr<'b> {
    out: StringFormatter,
    /// `m_board` — set while formatting a `BOARD` (board context for layer
    /// counts, enabled layers and net names).
    board: Option<&'b Board>,
    /// `m_ctl`.
    ctl: i32,
    /// The board file format version this writer targets. Defaults to the
    /// native [`SEXPR_BOARD_FILE_VERSION`]; a downgraded save (for an older
    /// KiCad) lowers it, which gates version-sensitive tokens such as
    /// `(filled_areas_thickness no)` (see `format_zone`).
    target_version: i32,
}

impl<'b> PcbIoKicadSexpr<'b> {
    /// `PCB_IO_KICAD_SEXPR( int aControlFlags = CTL_FOR_BOARD )`.
    pub fn new(ctl: i32) -> Self {
        PcbIoKicadSexpr {
            out: StringFormatter::new(),
            board: None,
            ctl,
            target_version: SEXPR_BOARD_FILE_VERSION,
        }
    }

    pub fn into_string(self) -> String {
        self.out.into_string()
    }

    fn print(&mut self, s: &str) {
        self.out.write_str(s);
    }

    /// Board copper layer count, `MAX_CU_LAYERS` outside a board.
    fn board_copper_count(&self) -> i32 {
        self.board
            .map(|b| b.copper_layer_count())
            .unwrap_or(MAX_CU_LAYERS as i32)
    }

    /// `BOARD_CONNECTED_ITEM::GetNetname()` — net name by code through the
    /// board's net list ("" when there is no board / net).
    fn net_name(&self, net_code: i32) -> String {
        self.board
            .and_then(|b| b.net_info.net_by_code(net_code))
            .map(|n| n.net_name.clone())
            .unwrap_or_default()
    }

    /// Pre-20251028 target: write numbered net references (and the header
    /// net table) instead of the modern name-only form.
    fn old_net_format(&self) -> bool {
        self.target_version < NETCODES_DROPPED_VERSION
    }

    /// Pre-20250228 target: bare `(tenting front back)` form; no
    /// covering/plugging/capping/filling tokens.
    fn old_via_protection_format(&self) -> bool {
        self.target_version < IPC4761_VIA_PROTECTION_VERSION
    }

    /// The KiCad-9 bare tenting form: `(tenting front back)` / `(tenting
    /// front)` / `(tenting back)` / `(tenting none)`
    /// (`pcb_io_kicad_sexpr.cpp` 9.0.2:590-599).
    fn print_tenting_v9(&mut self, front: bool, back: bool) {
        match (front, back) {
            (true, true) => self.print("(tenting front back)"),
            (true, false) => self.print("(tenting front)"),
            (false, true) => self.print("(tenting back)"),
            (false, false) => self.print("(tenting none)"),
        }
    }

    // ---------------------------------------------------------------------
    // `formatLayer` (`pcb_io_kicad_sexpr.cpp:481`)
    // ---------------------------------------------------------------------

    fn format_layer(&mut self, layer: PcbLayerId, is_knockout: bool) {
        self.print(&format!(
            "(layer {} {})",
            quoted(&Lset::name(layer)),
            if is_knockout { "knockout" } else { "" }
        ));
    }

    // ---------------------------------------------------------------------
    // `formatPolyPts` (`pcb_io_kicad_sexpr.cpp:489`)
    // ---------------------------------------------------------------------

    fn format_poly_pts(&mut self, outline: &ShapeLineChain, parent: Option<&Footprint>) {
        self.print("(pts");

        let mut ii = 0i32;

        while ii < outline.point_count() {
            let ind = outline.arc_index(ii);

            if ind < 0 {
                self.print(&format!(
                    "(xy {})",
                    fmt_iu_pt_fp(outline.cpoint(ii), parent)
                ));
            } else {
                let arc = outline.arc(ind as usize);
                self.print(&format!(
                    "(arc (start {}) (mid {}) (end {}))",
                    fmt_iu_pt_fp(arc.get_p0(), parent),
                    fmt_iu_pt_fp(arc.get_arc_mid(), parent),
                    fmt_iu_pt_fp(arc.get_p1(), parent)
                ));

                loop {
                    ii += 1;
                    if !(ii < outline.point_count() && outline.arc_index(ii) == ind) {
                        break;
                    }
                }

                ii -= 1;
            }

            ii += 1;
        }

        self.print(")");
    }

    // ---------------------------------------------------------------------
    // `formatRenderCache` (`pcb_io_kicad_sexpr.cpp:525`)
    // ---------------------------------------------------------------------

    /// `formatRenderCache( const EDA_TEXT* )`: the stored cache written
    /// back through the `CALLBACK_GAL` outline path (callback_gal.cpp:61):
    /// glyphs with holes are fractured, then every outline becomes its own
    /// `(polygon (pts ...))`.
    ///
    /// NOTE(kicad parity): the C++ header prints `GetShownText( true )` and
    /// `GetDrawRotation()` after *revalidating* the cache through the font
    /// engine (`GetRenderCache` regenerates stale glyphs via FreeType).
    /// Without a FreeType port the stored cache is written verbatim — for
    /// load→save round trips (all corpus flows) the stored text/angle *are*
    /// the shown text / draw rotation, so the bytes are identical; a model
    /// whose text was mutated after load would keep the stale cache instead
    /// of regenerating it.
    fn format_render_cache(&mut self, cache: &TextRenderCache) {
        self.print(&format!(
            "(render_cache {} {}",
            quoted(&cache.text),
            format_angle(cache.angle)
        ));

        for glyph in &cache.glyphs {
            if glyph.len() > 1 {
                // OUTLINE_GLYPH with holes → Fracture(), then one polygon
                // per resulting outline (callback_gal.cpp:73-78).
                let mut poly = kicad_math::shape_poly_set::ShapePolySet::new();
                for (i, chain) in glyph.iter().enumerate() {
                    let lc = ShapeLineChain::from_points(chain, true);
                    if i == 0 {
                        poly.add_outline(&lc);
                    } else {
                        poly.add_hole(&lc, -1);
                    }
                }
                poly.fracture(false);

                for i in 0..poly.outline_count() {
                    self.print("(polygon");
                    let outline = poly.outline(i).clone();
                    self.format_poly_pts(&outline, None);
                    self.print(")");
                }
            } else if let Some(chain) = glyph.first() {
                let lc = ShapeLineChain::from_points(chain, true);
                self.print("(polygon");
                self.format_poly_pts(&lc, None);
                self.print(")");
            }
        }

        self.print(")");
    }

    // ---------------------------------------------------------------------
    // `formatSetup` (`pcb_io_kicad_sexpr.cpp:552`)
    // ---------------------------------------------------------------------

    fn format_setup(&mut self, board: &Board) {
        let dsn: &BoardDesignSettings = &board.design_settings;

        // Setup
        self.print("(setup");

        // Save the board physical stackup structure
        if dsn.has_stackup {
            let mut sf = StringFormatter::new();
            dsn.stackup
                .format_board_stackup_as_version(&mut sf, self.target_version);
            self.print(sf.get_string());
        }

        self.print(&format!(
            "(pad_to_mask_clearance {})",
            fmt_iu(dsn.solder_mask_expansion)
        ));

        if dsn.solder_mask_min_width != 0 {
            self.print(&format!(
                "(solder_mask_min_width {})",
                fmt_iu(dsn.solder_mask_min_width)
            ));
        }

        if dsn.solder_paste_margin != 0 {
            self.print(&format!(
                "(pad_to_paste_clearance {})",
                fmt_iu(dsn.solder_paste_margin)
            ));
        }

        if dsn.solder_paste_margin_ratio != 0.0 {
            self.print(&format!(
                "(pad_to_paste_clearance_ratio {})",
                format_double_2_str(dsn.solder_paste_margin_ratio)
            ));
        }

        format_bool(
            &mut self.out,
            "allow_soldermask_bridges_in_footprints",
            dsn.allow_soldermask_bridges_in_fps,
        );

        if self.old_via_protection_format() {
            // KiCad 9 form (9.0.2 formatSetup:590-599); covering/plugging/
            // capping/filling did not exist before IPC-4761 support.
            self.print(" ");
            self.print_tenting_v9(dsn.tent_vias_front, dsn.tent_vias_back);
        } else {
            self.print(" (tenting ");
            format_bool(&mut self.out, "front", dsn.tent_vias_front);
            format_bool(&mut self.out, "back", dsn.tent_vias_back);
            self.print(")");

            self.print(" (covering ");
            format_bool(&mut self.out, "front", dsn.cover_vias_front);
            format_bool(&mut self.out, "back", dsn.cover_vias_back);
            self.print(")");

            self.print(" (plugging ");
            format_bool(&mut self.out, "front", dsn.plug_vias_front);
            format_bool(&mut self.out, "back", dsn.plug_vias_back);
            self.print(")");

            format_bool(&mut self.out, "capping", dsn.cap_vias);
            format_bool(&mut self.out, "filling", dsn.fill_vias);
        }

        if !dsn.zone_layer_properties.is_empty() {
            self.print(" (zone_defaults");

            for (layer, properties) in &dsn.zone_layer_properties {
                self.format_zone_layer_properties(properties, *layer);
            }

            self.print(")\n");
        }

        let origin = dsn.aux_origin;

        if origin != Vector2I::new(0, 0) {
            self.print(&format!(
                "(aux_axis_origin {} {})",
                fmt_iu(origin.x),
                fmt_iu(origin.y)
            ));
        }

        let origin = dsn.grid_origin;

        if origin != Vector2I::new(0, 0) {
            self.print(&format!(
                "(grid_origin {} {})",
                fmt_iu(origin.x),
                fmt_iu(origin.y)
            ));
        }

        dsn.plot_options.format(&mut self.out);

        self.print(")");
    }

    // ---------------------------------------------------------------------
    // `formatGeneral` (`pcb_io_kicad_sexpr.cpp:642`)
    // ---------------------------------------------------------------------

    fn format_general(&mut self, board: &Board) {
        self.print("(general");

        self.print(&format!(
            "(thickness {})",
            fmt_iu(board.design_settings.board_thickness)
        ));

        format_bool(&mut self.out, "legacy_teardrops", board.legacy_teardrops);

        self.print(")");

        board.page_settings.format(&mut self.out);
        board.title_block.format(&mut self.out);
    }

    // ---------------------------------------------------------------------
    // `formatBoardLayers` (`pcb_io_kicad_sexpr.cpp:660`)
    // ---------------------------------------------------------------------

    fn format_board_layers(&mut self, board: &Board) {
        self.print("(layers");

        // Save only the used copper layers from front to back.
        for layer in board.enabled_layers().cu_stack() {
            let canonical = Lset::name(layer);
            let user = board.layer_name(layer);

            self.print(&format!(
                "({} {} {} {})",
                layer as i32,
                quoted(&canonical),
                board.layer_type(layer).show_type(),
                if canonical == user { String::new() } else { quoted(&user) }
            ));
        }

        // Save used non-copper layers in the order they are defined.
        for layer in board.enabled_layers().tech_and_user_ui_order() {
            let mut print_type = false;

            // User layers (layer id >= User_1) have a qualifier; default is
            // "user", but other qualifiers exist.
            if (layer as i32) >= (PcbLayerId::User1 as i32) {
                if layer.is_copper() {
                    print_type = true;
                }

                if board.layer_type(layer) == crate::layer_ids::LayerType::Front
                    || board.layer_type(layer) == crate::layer_ids::LayerType::Back
                {
                    print_type = true;
                }
            }

            let canonical = Lset::name(layer);
            let user = board.layer_name(layer);

            self.print(&format!(
                "({} {} {} {})",
                layer as i32,
                quoted(&canonical),
                if print_type {
                    board.layer_type(layer).show_type()
                } else {
                    "user"
                },
                if user == canonical { String::new() } else { quoted(&user) }
            ));
        }

        self.print(")");
    }

    // ---------------------------------------------------------------------
    // `formatProperties` / `formatVariants` (`pcb_io_kicad_sexpr.cpp:712`)
    // ---------------------------------------------------------------------

    fn format_properties(&mut self, board: &Board) {
        for (key, value) in &board.properties {
            self.print(&format!("(property {} {})", quoted(key), quoted(value)));
        }
    }

    fn format_variants(&mut self, board: &Board) {
        // NOTE(kicad parity): the C++ iterates `m_variantNames` in insertion
        // order; the model stores variants in a name-sorted map.
        if board.variants.is_empty() {
            return;
        }

        self.print("(variants");

        for (name, description) in &board.variants {
            self.print(&format!("(variant (name {})", quoted(name)));

            if !description.is_empty() {
                self.print(&format!("(description {})", quoted(description)));
            }

            self.print(")");
        }

        self.print(")");
    }

    // ---------------------------------------------------------------------
    // `formatHeader` (`pcb_io_kicad_sexpr.cpp:748`)
    // ---------------------------------------------------------------------

    fn format_header(&mut self, board: &Board) {
        self.format_general(board);
        self.format_board_layers(board);
        self.format_setup(board);
        self.format_properties(board);
        // Pre-20251028 targets carry the numbered net table
        // (`formatNetInformation`, 9.0.2:681-691) — one `(net N "NAME")` per
        // net, in net-code order. Codes come straight from `net_info` (the
        // loader assigns/keeps them consecutive).
        if self.old_net_format() {
            let mut nets: Vec<(i32, String)> = board
                .net_info
                .iter()
                .map(|n| (n.net_code, n.net_name.clone()))
                .collect();
            nets.sort_by_key(|(code, _)| *code);
            for (code, name) in nets {
                self.print(&format!("(net {} {})", code, quoted(&name)));
            }
        }
        self.format_variants(board);
    }

    // ---------------------------------------------------------------------
    // `formatTeardropParameters` (`pcb_io_kicad_sexpr.cpp:782`)
    // ---------------------------------------------------------------------

    fn format_teardrop_parameters(&mut self, td: &TeardropParameters) {
        self.print(&format!(
            "(teardrops (best_length_ratio {}) (max_length {}) (best_width_ratio {}) (max_width {})",
            format_double_2_str(td.best_length_ratio),
            fmt_iu(td.td_max_len),
            format_double_2_str(td.best_width_ratio),
            fmt_iu(td.td_max_width)
        ));

        format_bool(&mut self.out, "curved_edges", td.curved_edges);

        self.print(&format!(
            "(filter_ratio {})",
            format_double_2_str(td.width_to_size_filter_ratio)
        ));

        format_bool(&mut self.out, "enabled", td.enabled);
        format_bool(&mut self.out, "allow_two_segments", td.allow_use_two_tracks);
        format_bool(&mut self.out, "prefer_zone_connections", !td.td_on_pads_in_zones);
        self.print(")");
    }

    // ---------------------------------------------------------------------
    // `format( const BOARD* )` (`pcb_io_kicad_sexpr.cpp:803`)
    // ---------------------------------------------------------------------

    fn format_board(&mut self, board: &Board) {
        let layer_set_index = if board.groups.len() + board.generators.len() > 1 {
            cmp::board_layer_set_index(board)
        } else {
            std::collections::HashMap::new()
        };
        let sorted_footprints = cmp::sorted_footprints(board);
        let sorted_drawings = cmp::sorted_board_drawings(board);
        let sorted_tracks = cmp::sorted_tracks(board);
        let sorted_zones = cmp::sorted_board_zones(&board.zones);
        let sorted_groups = cmp::sorted_groups_with_index(&board.groups, &layer_set_index);
        let sorted_generators: Vec<&PcbGenerator> = {
            // BOARD_ITEM::ptr_cmp over PCB_GENERATOR (a PCB_GROUP): member
            // union layer set, then UUID.
            let mut v: Vec<&PcbGenerator> = board.generators.iter().collect();
            v.sort_by(|a, b| {
                let sa = cmp::group_layer_set(&a.group, &layer_set_index);
                let sb = cmp::group_layer_set(&b.group, &layer_set_index);
                let ka: Vec<i32> = sa.iter().map(|l| l as i32).collect();
                let kb: Vec<i32> = sb.iter().map(|l| l as i32).collect();
                ka.cmp(&kb)
                    .then_with(|| a.group.item.uuid.cmp(&b.group.item.uuid))
            });
            v
        };

        self.format_header(board);

        // Save the footprints.
        for fp in &sorted_footprints {
            self.format_footprint(fp);
        }

        // Save the graphical items on the board (not owned by a footprint).
        // PCB_POINTs are not modeled separately on BOARD (the parser stores
        // them among the drawings); cmp::sorted_board_drawings splits them
        // out in PCB_POINT order after the other drawings, matching the C++
        // separate `sorted_points` set.
        for item in &sorted_drawings.drawings {
            self.format_board_drawing(item);
        }

        for point in &sorted_drawings.points {
            self.format_point(point);
        }

        // Do not save PCB_MARKERs, they can be regenerated easily.

        // Save the tracks and vias.
        for track in &sorted_tracks {
            self.format_track_item(track);
        }

        // Save the polygon (which are the newer technology) zones.
        for zone in &sorted_zones {
            self.format_zone(zone);
        }

        // Save the groups.
        for group in &sorted_groups {
            self.format_group(group);
        }

        // Save the generators.
        for generator in &sorted_generators {
            self.format_generator(generator);
        }

        // After writing all items, write the aggregated net chains section
        // (a 20260512 construct — never emitted for older targets).
        if self.target_version >= 20260512 {
            self.format_net_chains(board);
        }

        // Save any embedded files. Consolidate the embedded models in
        // footprints into a single map to avoid duplicating the same model
        // in the board file (std::map::insert: first file with a name wins).
        let mut files_to_write = kicad_eda::embedded_files::EmbeddedFiles::default();

        for file in &board.embedded_files.files {
            if !files_to_write.has_file(&file.name) {
                files_to_write.files.push(file.clone());
            }
        }

        for fp in &sorted_footprints {
            for file in &fp.embedded_files.files {
                if !files_to_write.has_file(&file.name) {
                    files_to_write.files.push(file.clone());
                }
            }
        }

        self.print(&format!(
            "(embedded_fonts {})",
            if board.embedded_files.embed_fonts { "yes" } else { "no" }
        ));

        if !files_to_write.is_empty() {
            files_to_write.write_embedded_files(&mut self.out, (self.ctl & CTL_FOR_BOARD) != 0);
        }
    }

    /// The net-chain aggregation block of `format( const BOARD* )`
    /// (`pcb_io_kicad_sexpr.cpp:851-927`).
    fn format_net_chains(&mut self, board: &Board) {
        struct ChainInfo<'a> {
            nets: Vec<&'a NetinfoItem>,
            pads: [Option<&'a Kiid>; 2],
        }

        // std::map ordered with ValueStringCompare.
        let mut chains: Vec<(String, ChainInfo)> = Vec::new();

        let mut nets: Vec<&NetinfoItem> = board.net_info.iter().collect();
        nets.sort_by_key(|n| n.net_code);

        for net in nets {
            if net.net_chain.is_empty()
                && net.terminal_pad_uuids[0].is_none()
                && net.terminal_pad_uuids[1].is_none()
            {
                continue; // nothing to aggregate
            }

            let mut chain_name = net.net_chain.clone();

            if chain_name.is_empty() {
                chain_name = net.net_name.clone(); // synthetic name
            }

            let pos = match chains.iter().position(|(k, _)| *k == chain_name) {
                Some(p) => p,
                None => {
                    let insert_at = chains
                        .iter()
                        .position(|(k, _)| cmp::value_string_compare(&chain_name, k) < 0)
                        .unwrap_or(chains.len());
                    chains.insert(
                        insert_at,
                        (chain_name.clone(), ChainInfo { nets: Vec::new(), pads: [None, None] }),
                    );
                    chains.iter().position(|(k, _)| *k == chain_name).unwrap_or(insert_at)
                }
            };

            let info = &mut chains[pos].1;
            info.nets.push(net);

            for i in 0..2 {
                if let Some(pad) = &net.terminal_pad_uuids[i] {
                    if info.pads[i].is_none() {
                        info.pads[i] = Some(pad);
                    }
                }
            }
        }

        let count = chains
            .iter()
            .filter(|(name, si)| {
                si.nets.len() > 1 || si.pads[0].is_some() || si.pads[1].is_some() || !name.is_empty()
            })
            .count();

        if count > 0 {
            self.print("(net_chains");

            for (name, si) in &chains {
                if si.nets.len() == 1
                    && si.pads[0].is_none()
                    && si.pads[1].is_none()
                    && name.is_empty()
                {
                    continue;
                }

                self.print(&format!(" (net_chain (name {})", quoted(name)));
                self.print(" (members");

                for n in &si.nets {
                    self.print(&format!(" (net {})", quoted(&n.net_name)));
                }

                self.print(")");

                for pad in si.pads.iter().flatten() {
                    self.print(&format!(" (terminal_pad {})", quoted(&pad.as_string())));
                }

                self.print(")");
            }

            self.print(")");
        }
    }

    // ---------------------------------------------------------------------
    // `format( const PCB_DIMENSION_BASE* )` (`pcb_io_kicad_sexpr.cpp:956`)
    // ---------------------------------------------------------------------

    fn format_dimension(&mut self, dim: DimRef<'_>) {
        let base = dim.base();
        let aligned = dim.aligned();
        let ortho = matches!(dim, DimRef::Orthogonal(_));
        let center = matches!(dim, DimRef::Center(_));
        let radial = matches!(dim, DimRef::Radial(_));
        let leader = matches!(dim, DimRef::Leader(_));

        self.print("(dimension");

        // ortho must be tested before aligned (it derives from aligned)
        if ortho {
            self.print("(type orthogonal)");
        } else if aligned.is_some() {
            self.print("(type aligned)");
        } else if leader {
            self.print("(type leader)");
        } else if center {
            self.print("(type center)");
        } else if radial {
            self.print("(type radial)");
        }

        if base.text.item.is_locked {
            format_bool(&mut self.out, "locked", true);
        }

        self.format_layer(base.text.item.layer, false);

        format_uuid(&mut self.out, &base.text.item.uuid);

        self.print(&format!(
            "(pts (xy {} {}) (xy {} {}))",
            fmt_iu(base.start.x),
            fmt_iu(base.start.y),
            fmt_iu(base.end.x),
            fmt_iu(base.end.y)
        ));

        if let Some(a) = aligned {
            self.print(&format!("(height {})", fmt_iu(a.height)));
        }

        if let DimRef::Radial(r) = dim {
            self.print(&format!("(leader_length {})", fmt_iu(r.leader_length)));
        }

        if let DimRef::Orthogonal(o) = dim {
            self.print(&format!("(orientation {})", o.orientation as i32));
        }

        if !center {
            self.print(&format!(
                "(format (prefix {}) (suffix {}) (units {}) (units_format {}) (precision {})",
                quoted(&base.prefix),
                quoted(&base.suffix),
                dim_units_mode_int(base),
                base.units_format as i32,
                base.precision as i32
            ));

            if base.override_text_enabled {
                self.print(&format!("(override_value {})", quoted(&base.value_string)));
            }

            if base.suppress_zeroes {
                format_bool(&mut self.out, "suppress_zeroes", true);
            }

            self.print(")");
        }

        self.print(&format!(
            "(style (thickness {}) (arrow_length {}) (text_position_mode {})",
            fmt_iu(base.line_thickness),
            fmt_iu(base.arrow_length),
            base.text_position as i32
        ));

        if ortho || aligned.is_some() {
            match base.arrow_direction {
                DimArrowDirection::Outward => self.print("(arrow_direction outward)"),
                DimArrowDirection::Inward => self.print("(arrow_direction inward)"),
            }
        }

        if let Some(a) = aligned {
            self.print(&format!("(extension_height {})", fmt_iu(a.extension_height)));
        }

        if let DimRef::Leader(l) = dim {
            self.print(&format!("(text_frame {})", l.text_border as i32));
        }

        self.print(&format!("(extension_offset {})", fmt_iu(base.extension_offset)));

        if base.keep_text_aligned {
            format_bool(&mut self.out, "keep_text_aligned", true);
        }

        self.print(")");

        // Write dimension text after all other options to be sure the text
        // options are known when reading the file.
        if !center {
            self.format_text(&base.text, None, None, true);
        }

        self.print(")");
    }

    // ---------------------------------------------------------------------
    // `format( const PCB_SHAPE* )` (`pcb_io_kicad_sexpr.cpp:1071`)
    // ---------------------------------------------------------------------

    fn format_shape(&mut self, shape: &PcbShape, parent: Option<&Footprint>) {
        let prefix = if parent.is_some() { "fp" } else { "gr" };
        let s: &EdaShape = &shape.shape;

        match s.shape {
            ShapeT::Segment => {
                self.print(&format!(
                    "({}_line (start {}) (end {})",
                    prefix,
                    fmt_iu_pt_fp(s.start, parent),
                    fmt_iu_pt_fp(s.end, parent)
                ));
            }

            ShapeT::Rectangle => {
                self.print(&format!(
                    "({}_rect (start {}) (end {})",
                    prefix,
                    fmt_iu_pt_fp(s.start, parent),
                    fmt_iu_pt_fp(s.end, parent)
                ));

                if s.corner_radius > 0 {
                    self.print(&format!(" (radius {})", fmt_iu(s.corner_radius)));
                }
            }

            ShapeT::Circle => {
                self.print(&format!(
                    "({}_circle (center {}) (end {})",
                    prefix,
                    fmt_iu_pt_fp(s.start, parent),
                    fmt_iu_pt_fp(s.end, parent)
                ));
            }

            ShapeT::Arc => {
                self.print(&format!(
                    "({}_arc (start {}) (mid {}) (end {})",
                    prefix,
                    fmt_iu_pt_fp(s.start, parent),
                    fmt_iu_pt_fp(s.get_arc_mid(), parent),
                    fmt_iu_pt_fp(s.end, parent)
                ));
            }

            ShapeT::Poly => {
                // IsPolyShapeValid(): at least one outline with points.
                if s.poly.outline_count() > 0 && s.poly.outline(0).point_count() > 0 {
                    let outline = s.poly.outline(0).clone();
                    self.print(&format!("({prefix}_poly"));
                    self.format_poly_pts(&outline, parent);
                } else {
                    return;
                }
            }

            ShapeT::Bezier => {
                self.print(&format!(
                    "({}_curve (pts (xy {}) (xy {}) (xy {}) (xy {}))",
                    prefix,
                    fmt_iu_pt_fp(s.start, parent),
                    fmt_iu_pt_fp(s.bezier_c1, parent),
                    fmt_iu_pt_fp(s.bezier_c2, parent),
                    fmt_iu_pt_fp(s.end, parent)
                ));
            }

            // NOTE(kicad parity): ELLIPSE / ELLIPSE_ARC parameters have no
            // storage in the EdaShape model (no released format serializes
            // them; the parser validates and drops them) — UNIMPLEMENTED_FOR
            // in the C++ corresponds to this early return.
            ShapeT::Ellipse | ShapeT::EllipseArc | ShapeT::Undefined => return,
        }

        s.stroke.format(&mut self.out, &PCB_IU_SCALE);

        // The filled flag represents if a solid fill is present on circles,
        // rectangles and polygons.
        if matches!(
            s.shape,
            ShapeT::Poly | ShapeT::Rectangle | ShapeT::Circle | ShapeT::Ellipse
        ) {
            match s.fill {
                FillT::Hatch => self.print("(fill hatch)"),
                FillT::ReverseHatch => self.print("(fill reverse_hatch)"),
                FillT::CrossHatch => self.print("(fill cross_hatch)"),
                FillT::FilledShape => format_bool(&mut self.out, "fill", true),
                _ => format_bool(&mut self.out, "fill", false),
            }
        }

        if shape.item.is_locked {
            format_bool(&mut self.out, "locked", true);
        }

        let layer_set = cmp::shape_layer_set(shape);

        if layer_set.count() > 1 {
            self.format_layers(layer_set, false, false);
        } else {
            self.format_layer(shape.item.layer, false);
        }

        if shape.has_solder_mask
            && shape.solder_mask_margin.is_some()
            && matches!(shape.item.layer, PcbLayerId::FCu | PcbLayerId::BCu)
        {
            self.print(&format!(
                "(solder_mask_margin {})",
                fmt_iu(shape.solder_mask_margin.unwrap_or(0))
            ));
        }

        if (self.ctl & CTL_OMIT_PAD_NETS) == 0 && shape.connected.net_code > 0 {
            if self.old_net_format() {
                // 9.0.2 format(PCB_SHAPE):1038-1039.
                self.print(&format!("(net {})", shape.connected.net_code));
            } else {
                let name = self.net_name(shape.connected.net_code);
                self.print(&format!("(net {})", quoted(&name)));
            }
        }

        format_uuid(&mut self.out, &shape.item.uuid);
        self.print(")");
    }

    // ---------------------------------------------------------------------
    // `format( const PCB_REFERENCE_IMAGE* )` (`pcb_io_kicad_sexpr.cpp:1214`)
    // ---------------------------------------------------------------------

    fn format_reference_image(&mut self, bitmap: &PcbReferenceImage) {
        let ref_image = &bitmap.reference_image;

        self.print(&format!(
            "(image (at {} {})",
            fmt_iu(ref_image.pos.x),
            fmt_iu(ref_image.pos.y)
        ));

        self.format_layer(bitmap.item.layer, false);

        if ref_image.bitmap.scale != 1.0 {
            self.print(&format!("(scale {})", format_g(ref_image.bitmap.scale, 6)));
        }

        if bitmap.item.is_locked {
            format_bool(&mut self.out, "locked", true);
        }

        // NOTE(kicad parity): the C++ re-encodes the wxImage to PNG
        // (`SaveImageData`); the model stores the raw (PNG) bytes from the
        // file and writes them back verbatim.
        kicad_eda::kicad_io_utils::format_stream_data(&mut self.out, &ref_image.bitmap.image_data);

        format_uuid(&mut self.out, &bitmap.item.uuid);
        self.print(")"); // Closes image token.
    }

    // ---------------------------------------------------------------------
    // `format( const PCB_POINT* )` (`pcb_io_kicad_sexpr.cpp:1246`)
    // ---------------------------------------------------------------------

    fn format_point(&mut self, point: &PcbPoint) {
        self.print(&format!(
            "(point (at {}) (size {})",
            fmt_iu_pt(point.pos),
            fmt_iu(point.size)
        ));

        self.format_layer(point.item.layer, false);

        format_uuid(&mut self.out, &point.item.uuid);
        self.print(")");
    }

    // ---------------------------------------------------------------------
    // `format( const PCB_TARGET* )` (`pcb_io_kicad_sexpr.cpp:1260`)
    // ---------------------------------------------------------------------

    fn format_target(&mut self, target: &PcbTarget) {
        self.print(&format!(
            "(target {} (at {}) (size {})",
            if target.shape != 0 { "x" } else { "plus" },
            fmt_iu_pt(target.pos),
            fmt_iu(target.size)
        ));

        if target.line_width != 0 {
            self.print(&format!("(width {})", fmt_iu(target.line_width)));
        }

        self.format_layer(target.item.layer, false);
        format_uuid(&mut self.out, &target.item.uuid);
        self.print(")");
    }

    // ---------------------------------------------------------------------
    // `format( const FOOTPRINT* )` (`pcb_io_kicad_sexpr.cpp:1276`)
    // ---------------------------------------------------------------------

    fn format_footprint(&mut self, fp: &Footprint) {
        // NOTE(kicad parity): initial comments (`GetInitialComments`) have no
        // model storage (parser limitation); CTL_OMIT_INITIAL_COMMENTS is the
        // board-save default anyway.

        if (self.ctl & CTL_OMIT_LIBNAME) != 0 {
            self.print(&format!(
                "(footprint {}",
                quoted(&fp.fpid.item_name)
            ));
        } else {
            self.print(&format!("(footprint {}", quoted(&fp.fpid.format())));
        }

        if (self.ctl & CTL_OMIT_FOOTPRINT_VERSION) == 0 {
            self.print(&format!(
                "(version {}) (generator \"pcbnew\") (generator_version {})",
                SEXPR_BOARD_FILE_VERSION,
                quoted(GENERATOR_VERSION)
            ));
        }

        if fp.is_locked() {
            format_bool(&mut self.out, "locked", true);
        }

        if (fp.fp_status & FP_IS_PLACED) != 0 {
            format_bool(&mut self.out, "placed", true);
        }

        self.format_layer(fp.item.layer, false);

        if (self.ctl & CTL_OMIT_UUIDS) == 0 {
            format_uuid(&mut self.out, &fp.item.uuid);
        }

        if (self.ctl & CTL_OMIT_AT) == 0 {
            self.print(&format!(
                "(at {} {})",
                fmt_iu_pt(fp.pos),
                if fp.orientation.is_zero() {
                    String::new()
                } else {
                    format_angle(fp.orientation)
                }
            ));
        }

        if !fp.lib_description.is_empty() {
            self.print(&format!("(descr {})", quoted(&fp.lib_description)));
        }

        if !fp.keywords.is_empty() {
            self.print(&format!("(tags {})", quoted(&fp.keywords)));
        }

        for field in &fp.fields {
            self.print(&format!(
                "(property {} {}",
                quoted(field.canonical_name()),
                quoted(&field.text.text.text)
            ));

            self.format_text(&field.text, Some(fp), Some(field), false);

            self.print(")");
        }

        // NOTE(kicad parity): `component_classes` come from the static
        // component-class manager, which is not ported (the parser drops the
        // names); nothing is written here.

        if !fp.filters.is_empty() {
            self.print(&format!("(property ki_fp_filters {})", quoted(&fp.filters)));
        }

        if (self.ctl & CTL_OMIT_PATH) == 0 && !fp.path.0.is_empty() {
            self.print(&format!("(path {})", quoted(&fp.path.as_string())));
        }

        if !fp.sheetname.is_empty() {
            self.print(&format!("(sheetname {})", quoted(&fp.sheetname)));
        }

        if !fp.sheetfile.is_empty() {
            self.print(&format!("(sheetfile {})", quoted(&fp.sheetfile)));
        }

        // Emit unit info for gate swapping metadata (flat pin list form).
        if !fp.unit_infos.is_empty() {
            self.print("(units");

            for u in &fp.unit_infos {
                self.print(&format!("(unit (name {})", quoted(&u.unit_name)));
                self.print("(pins");

                for n in &u.pins {
                    self.print(&format!(" {}", quoted(n)));
                }

                self.print(")"); // </pins>
                self.print(")"); // </unit>
            }

            self.print(")"); // </units>
        }

        if let Some(v) = fp.solder_mask_margin {
            self.print(&format!("(solder_mask_margin {})", fmt_iu(v)));
        }

        if let Some(v) = fp.solder_paste_margin {
            self.print(&format!("(solder_paste_margin {})", fmt_iu(v)));
        }

        if let Some(v) = fp.solder_paste_margin_ratio {
            self.print(&format!(
                "(solder_paste_margin_ratio {})",
                format_double_2_str(v)
            ));
        }

        if let Some(v) = fp.clearance {
            self.print(&format!("(clearance {})", fmt_iu(v)));
        }

        if fp.zone_connection != ZoneConnection::Inherited {
            self.print(&format!("(zone_connect {})", fp.zone_connection as i32));
        }

        // Attributes
        if fp.attributes != 0 || fp.allow_missing_courtyard || fp.allow_solder_mask_bridges {
            self.print("(attr");

            if (fp.attributes & FP_SMD) != 0 {
                self.print(" smd");
            }

            if (fp.attributes & FP_THROUGH_HOLE) != 0 {
                self.print(" through_hole");
            }

            if (fp.attributes & FP_BOARD_ONLY) != 0 {
                self.print(" board_only");
            }

            if (fp.attributes & FP_EXCLUDE_FROM_POS_FILES) != 0 {
                self.print(" exclude_from_pos_files");
            }

            if (fp.attributes & FP_EXCLUDE_FROM_BOM) != 0 {
                self.print(" exclude_from_bom");
            }

            if fp.allow_missing_courtyard {
                self.print(" allow_missing_courtyard");
            }

            if (fp.attributes & FP_DNP) != 0 {
                self.print(" dnp");
            }

            if fp.allow_solder_mask_bridges {
                self.print(" allow_soldermask_bridges");
            }

            self.print(")");
        }

        // Expand inner layers is the default stackup mode.
        if fp.stackup_mode != FootprintStackup::ExpandInnerLayers {
            self.print("(stackup");

            for layer in fp.stackup_layers.iter() {
                self.print(&format!("(layer {})", quoted(&Lset::name(layer))));
            }

            self.print(")");
        }

        if !fp.private_layers.is_empty() {
            self.print("(private_layers");

            for layer in fp.private_layers.iter() {
                self.print(&format!(" {}", quoted(&Lset::name(layer))));
            }

            self.print(")");
        }

        // IsNetTie(): has net-tie pad groups.
        if !fp.net_tie_pad_groups.is_empty() {
            self.print("(net_tie_pad_groups");

            for group in &fp.net_tie_pad_groups {
                self.print(&format!(" {}", quoted(group)));
            }

            self.print(")");
        }

        // Jumper-pad tokens exist only from 20250324 on.
        if self.target_version >= JUMPER_PADS_VERSION {
            format_bool(
                &mut self.out,
                "duplicate_pad_numbers_are_jumpers",
                fp.duplicate_pad_numbers_are_jumpers,
            );

            if !fp.jumper_pad_groups.is_empty() {
                self.print("(jumper_pad_groups");

                for group in &fp.jumper_pad_groups {
                    self.print("(");

                    // C++ std::set<wxString>: sorted member names.
                    let mut names: Vec<&String> = group.iter().collect();
                    names.sort();

                    for pad_name in names {
                        self.print(&format!("{} ", quoted(pad_name)));
                    }

                    self.print(")");
                }

                self.print(")");
            }
        }

        // Format( &Reference() ) / Format( &Value() ) dispatch to the
        // PCB_FIELD_T case, which does nothing (fields were written above).

        let sorted_pads = cmp::sorted_pads(fp);
        let sorted_drawings = cmp::sorted_fp_drawings(fp);
        let sorted_zones = cmp::sorted_fp_zones(&fp.zones);
        let sorted_groups = if fp.groups.len() > 1 {
            // PCB_GROUP::ptr_cmp == BOARD_ITEM::ptr_cmp; build the member
            // layer-set index from the board when available, else from this
            // footprint's children (library save).
            let index = match self.board {
                Some(board) => cmp::board_layer_set_index(board),
                None => cmp::footprint_layer_set_index(fp),
            };
            cmp::sorted_groups_with_index(&fp.groups, &index)
        } else {
            fp.groups.iter().collect()
        };

        // Save drawing elements.
        for item in &sorted_drawings.drawings {
            self.format_fp_drawing(item, fp);
        }

        for point in &sorted_drawings.points {
            self.format_point(point);
        }

        // Save pads.
        for pad in &sorted_pads {
            self.format_pad(pad, Some(fp));
        }

        // Save zones.
        for zone in &sorted_zones {
            self.format_zone(zone);
        }

        // Save groups.
        for group in &sorted_groups {
            self.format_group(group);
        }

        // Save variants.
        let base_dnp = fp.is_dnp();
        let base_excluded_from_bom = fp.is_excluded_from_bom();
        let base_excluded_from_pos = fp.is_excluded_from_pos_files();

        for (variant_name, variant) in &fp.variants {
            self.print(&format!("(variant (name {})", quoted(variant_name)));

            if variant.dnp != base_dnp {
                format_bool(&mut self.out, "dnp", variant.dnp);
            }

            if variant.excluded_from_bom != base_excluded_from_bom {
                format_bool(&mut self.out, "exclude_from_bom", variant.excluded_from_bom);
            }

            if variant.excluded_from_pos_files != base_excluded_from_pos {
                format_bool(
                    &mut self.out,
                    "exclude_from_pos_files",
                    variant.excluded_from_pos_files,
                );
            }

            for (field_name, field_value) in &variant.fields {
                let base_value = fp
                    .fields
                    .iter()
                    .find(|f| f.canonical_name() == field_name)
                    .map(|f| f.text.text.text.as_str())
                    .unwrap_or("");

                if field_value == base_value {
                    continue;
                }

                self.print(&format!(
                    "(field (name {}) (value {}))",
                    quoted(field_name),
                    quoted(field_value)
                ));
            }

            self.print(")");
        }

        format_bool(&mut self.out, "embedded_fonts", fp.embedded_files.embed_fonts);

        if !fp.embedded_files.is_empty() {
            fp.embedded_files
                .write_embedded_files(&mut self.out, (self.ctl & CTL_FOR_BOARD) == 0);
        }

        // NOTE(kicad parity): `(model (type extruded) ...)` —
        // EXTRUDED_3D_BODY is not in the data model (the parser validates
        // and drops it); nothing is written here.

        // Save 3D info.
        for model in &fp.models_3d {
            if model.filename.is_empty() {
                continue;
            }

            self.print(&format!("(model {}", quoted(&model.filename)));

            if !model.show {
                format_bool(&mut self.out, "hide", true);
            }

            if model.opacity != 1.0 {
                self.print(&format!("(opacity {:.4})", model.opacity));
            }

            self.print(&format!(
                "(offset (xyz {} {} {}))",
                format_double_2_str(model.offset.x),
                format_double_2_str(model.offset.y),
                format_double_2_str(model.offset.z)
            ));

            self.print(&format!(
                "(scale (xyz {} {} {}))",
                format_double_2_str(model.scale.x),
                format_double_2_str(model.scale.y),
                format_double_2_str(model.scale.z)
            ));

            self.print(&format!(
                "(rotate (xyz {} {} {}))",
                format_double_2_str(model.rotation.x),
                format_double_2_str(model.rotation.y),
                format_double_2_str(model.rotation.z)
            ));

            self.print(")");
        }

        self.print(")");
    }

    // ---------------------------------------------------------------------
    // `formatLayers` (`pcb_io_kicad_sexpr.cpp:1683`)
    // ---------------------------------------------------------------------

    fn format_layers(&mut self, mut layer_mask: Lset, enumerate_layers: bool, is_zone: bool) {
        let cu_all = Lset::all_cu();
        let fr_bk = Lset::from_layers(&[PcbLayerId::BCu, PcbLayerId::FCu]);
        let adhes = Lset::from_layers(&[PcbLayerId::BAdhes, PcbLayerId::FAdhes]);
        let paste = Lset::from_layers(&[PcbLayerId::BPaste, PcbLayerId::FPaste]);
        let silks = Lset::from_layers(&[PcbLayerId::BSilkS, PcbLayerId::FSilkS]);
        let mask = Lset::from_layers(&[PcbLayerId::BMask, PcbLayerId::FMask]);
        let crt_yd = Lset::from_layers(&[PcbLayerId::BCrtYd, PcbLayerId::FCrtYd]);
        let fab = Lset::from_layers(&[PcbLayerId::BFab, PcbLayerId::FFab]);

        let cu_board_mask = Lset::all_cu_mask(self.board_copper_count());

        let mut output = String::new();

        if !enumerate_layers {
            if (layer_mask & cu_board_mask) == cu_board_mask {
                // If all copper layers present on the board are enabled,
                // output the wildcard.
                output.push(' ');
                output.push_str(&quoted("*.Cu"));

                // Clear all copper bits: pads might have internal layers
                // that aren't part of the board enabled.
                layer_mask &= !cu_all;
            } else if (layer_mask & cu_board_mask) == fr_bk {
                if is_zone {
                    output.push(' ');
                    output.push_str(&quoted("F&B.Cu"));
                } else {
                    output.push(' ');
                    output.push_str(&quoted("*.Cu"));
                }

                layer_mask &= !fr_bk;
            }

            for (combo, name) in [
                (adhes, "*.Adhes"),
                (paste, "*.Paste"),
                (silks, "*.SilkS"),
                (mask, "*.Mask"),
                (crt_yd, "*.CrtYd"),
                (fab, "*.Fab"),
            ] {
                if (layer_mask & combo) == combo {
                    output.push(' ');
                    output.push_str(&quoted(name));
                    layer_mask &= !combo;
                }
            }
        }

        // Output any individual layers not handled in wildcard combos above.
        for layer in 0..PCB_LAYER_ID_COUNT {
            if let Some(id) = PcbLayerId::from_i32(layer) {
                if layer_mask.test(id) {
                    output.push(' ');
                    output.push_str(&quoted(&Lset::name(id)));
                }
            }
        }

        self.print(&format!("(layers {output})"));
    }

    // ---------------------------------------------------------------------
    // `format( const PAD* )` (`pcb_io_kicad_sexpr.cpp:1768`)
    // ---------------------------------------------------------------------

    fn format_pad(&mut self, pad: &Pad, parent: Option<&Footprint>) {
        let shape_name = |layer: PcbLayerId| -> &'static str {
            match pad.padstack.shape(layer) {
                PadShape::Circle => "circle",
                PadShape::Rectangle => "rect",
                PadShape::Oval => "oval",
                PadShape::Trapezoid => "trapezoid",
                PadShape::ChamferedRect | PadShape::Roundrect => "roundrect",
                PadShape::Custom => "custom",
            }
        };

        let type_str = match pad.attribute {
            PadAttrib::Pth => "thru_hole",
            PadAttrib::Smd => "smd",
            PadAttrib::Conn => "connect",
            PadAttrib::Npth => "np_thru_hole",
        };

        let property = match pad.property {
            PadProp::None => None,
            PadProp::Bga => Some("pad_prop_bga"),
            PadProp::FiducialGlbl => Some("pad_prop_fiducial_glob"),
            PadProp::FiducialLocal => Some("pad_prop_fiducial_loc"),
            PadProp::Testpoint => Some("pad_prop_testpoint"),
            PadProp::Heatsink => Some("pad_prop_heatsink"),
            PadProp::Castellated => Some("pad_prop_castellated"),
            PadProp::Mechanical => Some("pad_prop_mechanical"),
            PadProp::Pressfit => Some("pad_prop_pressfit"),
        };

        let sim_electrical_type = match pad.sim_electrical_type {
            PadSimElectricalType::Source => Some("source"),
            PadSimElectricalType::Sink => Some("sink"),
            PadSimElectricalType::None => None,
        };

        self.print(&format!(
            "(pad {} {} {}",
            quoted(&pad.number),
            type_str,
            shape_name(ALL_LAYERS)
        ));

        // GetFPRelativePosition().
        let rel_pos = match parent {
            Some(fp) => {
                let mut p = pad.pos - fp.pos;
                kicad_math::trigo::rotate_point(&mut p, -fp.orientation);
                p
            }
            None => pad.pos,
        };

        self.print(&format!(
            "(at {} {})",
            fmt_iu_pt(rel_pos),
            if pad.padstack.orientation.is_zero() {
                String::new()
            } else {
                format_angle(pad.padstack.orientation)
            }
        ));

        self.print(&format!("(size {})", fmt_iu_pt(pad.padstack.size(ALL_LAYERS))));

        let delta = pad.padstack.copper_layer(ALL_LAYERS).shape.trapezoid_delta_size;

        if delta.x != 0 || delta.y != 0 {
            self.print(&format!("(rect_delta {})", fmt_iu_pt(delta)));
        }

        let drill = pad.padstack.drill.size;
        let shapeoffset = pad.padstack.copper_layer(ALL_LAYERS).shape.offset;
        let mut force_shape_offset_output = false;

        for layer in pad.padstack.unique_layers() {
            if pad.padstack.copper_layer(layer).shape.offset != shapeoffset {
                force_shape_offset_output = true;
            }
        }

        if drill.x > 0 || drill.y > 0 || shapeoffset.x != 0 || shapeoffset.y != 0
            || force_shape_offset_output
        {
            self.print("(drill");

            if pad.padstack.drill.shape == PadDrillShape::Oblong {
                self.print(" oval");
            }

            if drill.x > 0 {
                self.print(&format!(" {}", fmt_iu(drill.x)));
            }

            if drill.y > 0 && drill.x != drill.y {
                self.print(&format!(" {}", fmt_iu(drill.y)));
            }

            // NOTE: shape offset is a property of the copper shape, but it
            // is stored in the drill section for file-format compatibility.
            if shapeoffset.x != 0 || shapeoffset.y != 0 || force_shape_offset_output {
                self.print(&format!("(offset {})", fmt_iu_pt(shapeoffset)));
            }

            self.print(")");
        }

        self.format_secondary_drills(&pad.padstack);

        let front_pm = pad.padstack.front_post_machining.clone();
        let back_pm = pad.padstack.back_post_machining.clone();
        self.format_post_machining("front_post_machining", &front_pm);
        self.format_post_machining("back_post_machining", &back_pm);

        // Add pad property, if exists.
        if let Some(p) = property {
            self.print(&format!("(property {p})"));
        }

        if let Some(t) = sim_electrical_type {
            self.print(&format!("(sim_electrical_type {t})"));
        }

        self.format_layers(pad.padstack.layer_set, false, false);

        if pad.attribute == PadAttrib::Pth {
            // GetRemoveUnconnected(): mode != KEEP_ALL.
            let remove_unconnected =
                pad.padstack.unconnected_layer_mode != UnconnectedLayerMode::KeepAll;
            format_bool(&mut self.out, "remove_unused_layers", remove_unconnected);

            if remove_unconnected {
                // GetKeepTopBottom(): mode == REMOVE_EXCEPT_START_AND_END.
                let keep_top_bottom = pad.padstack.unconnected_layer_mode
                    == UnconnectedLayerMode::RemoveExceptStartAndEnd;
                format_bool(&mut self.out, "keep_end_layers", keep_top_bottom);

                if let Some(board) = self.board {
                    // Will be nullptr in footprint library.
                    self.print("(zone_layer_connections");

                    for layer in board.enabled_layers().cu_stack() {
                        if pad.zone_layer_overrides.get(&layer)
                            == Some(&ZoneLayerOverride::ForceFlashed)
                        {
                            self.print(&format!(" {}", quoted(&Lset::name(layer))));
                        }
                    }

                    self.print(")");
                }
            }
        }

        // For normal padstacks, this is the one and only set of properties.
        self.format_pad_corner_properties(pad, ALL_LAYERS);

        // Unconnected pad is default net so don't save it.
        if (self.ctl & CTL_OMIT_PAD_NETS) == 0 && pad.connected.net_code > 0 {
            let name = self.net_name(pad.connected.net_code);
            if self.old_net_format() {
                // 9.0.2 format(PAD):1616-1619: `(net N "NAME")`.
                self.print(&format!("(net {} {})", pad.connected.net_code, quoted(&name)));
            } else {
                self.print(&format!("(net {})", quoted(&name)));
            }
        }

        // Pin functions and types are closely related to nets.
        if (self.ctl & CTL_OMIT_PAD_NETS) == 0 {
            if !pad.pin_function.is_empty() {
                self.print(&format!("(pinfunction {})", quoted(&pad.pin_function)));
            }

            if !pad.pin_type.is_empty() {
                self.print(&format!("(pintype {})", quoted(&pad.pin_type)));
            }
        }

        if pad.length_pad_to_die != 0 {
            self.print(&format!("(die_length {})", fmt_iu(pad.length_pad_to_die)));
        }

        if pad.delay_pad_to_die != 0 {
            self.print(&format!(
                "(die_delay {})",
                fmt_iu_typed(pad.delay_pad_to_die, EdaDataType::Time)
            ));
        }

        if let Some(v) = pad.padstack.front_mask_props.solder_mask_margin {
            self.print(&format!("(solder_mask_margin {})", fmt_iu(v)));
        }

        if let Some(v) = pad.padstack.front_mask_props.solder_paste_margin {
            self.print(&format!("(solder_paste_margin {})", fmt_iu(v)));
        }

        if let Some(v) = pad.padstack.front_mask_props.solder_paste_margin_ratio {
            self.print(&format!(
                "(solder_paste_margin_ratio {})",
                format_double_2_str(v)
            ));
        }

        if let Some(v) = pad.padstack.copper_layer(ALL_LAYERS).clearance {
            self.print(&format!("(clearance {})", fmt_iu(v)));
        }

        // GetLocalZoneConnection().
        let local_zone_connection = pad
            .padstack
            .copper_layer(ALL_LAYERS)
            .zone_connection
            .unwrap_or(ZoneConnection::Inherited);

        if local_zone_connection != ZoneConnection::Inherited {
            self.print(&format!("(zone_connect {})", local_zone_connection as i32));
        }

        if let Some(v) = pad.padstack.copper_layer(ALL_LAYERS).thermal_spoke_width {
            self.print(&format!("(thermal_bridge_width {})", fmt_iu(v)));
        }

        let mut default_thermal_spoke_angle = ANGLE_90;

        if pad.padstack.shape(ALL_LAYERS) == PadShape::Circle
            || (pad.padstack.shape(ALL_LAYERS) == PadShape::Custom
                && pad.padstack.copper_layer(ALL_LAYERS).shape.anchor_shape == PadShape::Circle)
        {
            default_thermal_spoke_angle = ANGLE_45;
        }

        if pad.padstack.thermal_spoke_angle(ALL_LAYERS) != default_thermal_spoke_angle {
            self.print(&format!(
                "(thermal_bridge_angle {})",
                format_angle(pad.padstack.thermal_spoke_angle(ALL_LAYERS))
            ));
        }

        if let Some(v) = pad.padstack.copper_layer(ALL_LAYERS).thermal_gap {
            self.print(&format!("(thermal_gap {})", fmt_iu(v)));
        }

        if pad.padstack.shape(ALL_LAYERS) == PadShape::Custom {
            self.print("(options");

            if pad.padstack.custom_shape_in_zone_mode == CustomShapeZoneMode::ConvexHull {
                self.print("(clearance convexhull)");
            } else {
                self.print("(clearance outline)");
            }

            // Output the anchor pad shape (circle/rect).
            self.print(&format!("(anchor {})", anchor_shape_name(pad, ALL_LAYERS)));

            self.print(")"); // end of (options ...

            // Output graphic primitive of the pad shape.
            self.format_pad_primitives(pad, ALL_LAYERS);
        }

        if !is_default_teardrop_parameters(&pad.connected.teardrop_params) {
            let td = pad.connected.teardrop_params.clone();
            self.format_teardrop_parameters(&td);
        }

        if pad.padstack.front_mask_props.has_solder_mask.is_some()
            || pad.padstack.back_mask_props.has_solder_mask.is_some()
        {
            if self.old_via_protection_format() {
                // 9.0.2 formatTenting:1946-1956 (bare-token form).
                let f = pad.padstack.front_mask_props.has_solder_mask.unwrap_or(false);
                let b = pad.padstack.back_mask_props.has_solder_mask.unwrap_or(false);
                self.print(" ");
                self.print_tenting_v9(f, b);
            } else {
                self.print(" (tenting ");
                format_opt_bool(&mut self.out, "front", pad.padstack.front_mask_props.has_solder_mask);
                format_opt_bool(&mut self.out, "back", pad.padstack.back_mask_props.has_solder_mask);
                self.print(")");
            }
        }

        format_uuid(&mut self.out, &pad.item.uuid);

        if pad.padstack.mode != PadstackMode::Normal {
            if pad.padstack.mode == PadstackMode::FrontInnerBack {
                self.print("(padstack (mode front_inner_back)");

                self.print("(layer \"Inner\"");
                self.format_pad_layer(pad, INNER_LAYERS);
                self.print(")");
                self.print("(layer \"B.Cu\"");
                self.format_pad_layer(pad, PcbLayerId::BCu);
                self.print(")");
            } else {
                self.print("(padstack (mode custom)");

                let layer_count = self.board_copper_count();

                for layer in crate::layer_ids::copper_layer_range(layer_count) {
                    if layer == PcbLayerId::FCu {
                        continue;
                    }

                    self.print(&format!("(layer {}", quoted(&Lset::name(layer))));
                    self.format_pad_layer(pad, layer);
                    self.print(")");
                }
            }

            self.print(")");
        }

        self.print(")");
    }

    /// The `formatCornerProperties` lambda in `format( const PAD* )`.
    fn format_pad_corner_properties(&mut self, pad: &Pad, layer: PcbLayerId) {
        let shape = pad.padstack.shape(layer);

        // Output the radius ratio for rounded and chamfered rect pads.
        if shape == PadShape::Roundrect || shape == PadShape::ChamferedRect {
            self.print(&format!(
                "(roundrect_rratio {})",
                format_double_2_str(pad.padstack.copper_layer(layer).shape.round_rect_radius_ratio)
            ));
        }

        // Output the chamfer corners for chamfered rect pads.
        if shape == PadShape::ChamferedRect {
            self.print(&format!(
                "(chamfer_ratio {})",
                format_double_2_str(pad.padstack.copper_layer(layer).shape.chamfered_rect_ratio)
            ));

            self.print("(chamfer");

            let positions = pad.padstack.copper_layer(layer).shape.chamfered_rect_positions;

            if (positions & RECT_CHAMFER_TOP_LEFT) != 0 {
                self.print(" top_left");
            }

            if (positions & RECT_CHAMFER_TOP_RIGHT) != 0 {
                self.print(" top_right");
            }

            if (positions & RECT_CHAMFER_BOTTOM_LEFT) != 0 {
                self.print(" bottom_left");
            }

            if (positions & RECT_CHAMFER_BOTTOM_RIGHT) != 0 {
                self.print(" bottom_right");
            }

            self.print(")");
        }
    }

    /// The `formatPrimitives` lambda in `format( const PAD* )`.
    fn format_pad_primitives(&mut self, pad: &Pad, layer: PcbLayerId) {
        self.print("(primitives");

        // Clone to release the borrow on pad while printing.
        let primitives: Vec<PcbShape> = pad.padstack.copper_layer(layer).custom_shapes.clone();

        // Output all basic shapes.
        for primitive in &primitives {
            let s = &primitive.shape;

            match s.shape {
                ShapeT::Segment => {
                    if s.proxy_item {
                        self.print(&format!(
                            "(gr_vector (start {}) (end {})",
                            fmt_iu_pt(s.start),
                            fmt_iu_pt(s.end)
                        ));
                    } else {
                        self.print(&format!(
                            "(gr_line (start {}) (end {})",
                            fmt_iu_pt(s.start),
                            fmt_iu_pt(s.end)
                        ));
                    }
                }

                ShapeT::Rectangle => {
                    if s.proxy_item {
                        self.print(&format!(
                            "(gr_bbox (start {}) (end {})",
                            fmt_iu_pt(s.start),
                            fmt_iu_pt(s.end)
                        ));
                    } else {
                        self.print(&format!(
                            "(gr_rect (start {}) (end {})",
                            fmt_iu_pt(s.start),
                            fmt_iu_pt(s.end)
                        ));

                        if s.corner_radius > 0 {
                            self.print(&format!(" (radius {})", fmt_iu(s.corner_radius)));
                        }
                    }
                }

                ShapeT::Arc => {
                    self.print(&format!(
                        "(gr_arc (start {}) (mid {}) (end {})",
                        fmt_iu_pt(s.start),
                        fmt_iu_pt(s.get_arc_mid()),
                        fmt_iu_pt(s.end)
                    ));
                }

                ShapeT::Circle => {
                    self.print(&format!(
                        "(gr_circle (center {}) (end {})",
                        fmt_iu_pt(s.start),
                        fmt_iu_pt(s.end)
                    ));
                }

                ShapeT::Bezier => {
                    self.print(&format!(
                        "(gr_curve (pts (xy {}) (xy {}) (xy {}) (xy {}))",
                        fmt_iu_pt(s.start),
                        fmt_iu_pt(s.bezier_c1),
                        fmt_iu_pt(s.bezier_c2),
                        fmt_iu_pt(s.end)
                    ));
                }

                ShapeT::Poly if s.poly.outline_count() > 0 && s.poly.outline(0).point_count() > 0 => {
                    let outline = s.poly.outline(0).clone();
                    self.print("(gr_poly");
                    self.format_poly_pts(&outline, None);
                }

                _ => {}
            }

            if !s.proxy_item {
                self.print(&format!("(width {})", fmt_iu(s.stroke.width)));
            }

            // The filled flag represents if a solid fill is present on
            // circles, rectangles and polygons.
            if matches!(s.shape, ShapeT::Poly | ShapeT::Rectangle | ShapeT::Circle) {
                let solid = matches!(
                    s.fill,
                    FillT::FilledShape | FillT::FilledWithColor | FillT::FilledWithBgBodycolor
                );
                format_bool(&mut self.out, "fill", solid);
            }

            self.print(")");
        }

        self.print(")"); // end of (primitives
    }

    /// The `formatPadLayer` lambda in `format( const PAD* )`.
    fn format_pad_layer(&mut self, pad: &Pad, layer: PcbLayerId) {
        let padstack = &pad.padstack;

        let shape = padstack.shape(layer);
        let shape_token = match shape {
            PadShape::Circle => "circle",
            PadShape::Rectangle => "rect",
            PadShape::Oval => "oval",
            PadShape::Trapezoid => "trapezoid",
            PadShape::ChamferedRect | PadShape::Roundrect => "roundrect",
            PadShape::Custom => "custom",
        };

        self.print(&format!("(shape {shape_token})"));
        self.print(&format!("(size {})", fmt_iu_pt(padstack.size(layer))));

        let delta = padstack.copper_layer(layer).shape.trapezoid_delta_size;

        if delta.x != 0 || delta.y != 0 {
            self.print(&format!("(rect_delta {})", fmt_iu_pt(delta)));
        }

        let shapeoffset = padstack.copper_layer(layer).shape.offset;

        if shapeoffset.x != 0 || shapeoffset.y != 0 {
            self.print(&format!("(offset {})", fmt_iu_pt(shapeoffset)));
        }

        self.format_pad_corner_properties(pad, layer);

        if shape == PadShape::Custom {
            self.print("(options");

            // Output the anchor pad shape (circle/rect).
            self.print(&format!("(anchor {})", anchor_shape_name(pad, layer)));

            self.print(")"); // end of (options ...

            // Output graphic primitive of the pad shape.
            self.format_pad_primitives(pad, layer);
        }

        let mut default_layer_angle = ANGLE_90;

        if shape == PadShape::Circle
            || (shape == PadShape::Custom
                && pad.padstack.copper_layer(layer).shape.anchor_shape == PadShape::Circle)
        {
            default_layer_angle = ANGLE_45;
        }

        let layer_spoke_angle = pad.padstack.thermal_spoke_angle(layer);

        if layer_spoke_angle != default_layer_angle {
            self.print(&format!(
                "(thermal_bridge_angle {})",
                format_angle(layer_spoke_angle)
            ));
        }

        if let Some(v) = pad.padstack.copper_layer(layer).thermal_gap {
            self.print(&format!("(thermal_gap {})", fmt_iu(v)));
        }

        if let Some(v) = pad.padstack.copper_layer(layer).thermal_spoke_width {
            self.print(&format!("(thermal_bridge_width {})", fmt_iu(v)));
        }

        if let Some(v) = pad.padstack.copper_layer(layer).clearance {
            self.print(&format!("(clearance {})", fmt_iu(v)));
        }

        if let Some(v) = pad.padstack.copper_layer(layer).zone_connection {
            self.print(&format!("(zone_connect {})", v as i32));
        }
    }

    /// Backdrill / tertiary drill blocks shared by pads and vias.
    fn format_secondary_drills(&mut self, padstack: &Padstack) {
        if padstack.secondary_drill.size.x > 0 {
            self.print(&format!(
                "(backdrill (size {}) (layers {} {}))",
                fmt_iu(padstack.secondary_drill.size.x),
                quoted(&layer_name_opt(padstack.secondary_drill.start)),
                quoted(&layer_name_opt(padstack.secondary_drill.end))
            ));
        }

        if padstack.tertiary_drill.size.x > 0 {
            self.print(&format!(
                "(tertiary_drill (size {}) (layers {} {}))",
                fmt_iu(padstack.tertiary_drill.size.x),
                quoted(&layer_name_opt(padstack.tertiary_drill.start)),
                quoted(&layer_name_opt(padstack.tertiary_drill.end))
            ));
        }
    }

    /// The `formatPostMachining` lambda (pads and vias).
    fn format_post_machining(&mut self, name: &str, props: &PostMachiningProps) {
        let Some(mode) = props.mode else { return };

        if mode == PadDrillPostMachiningMode::NotPostMachined {
            return;
        }

        self.print(&format!(
            "({} {}",
            name,
            if mode == PadDrillPostMachiningMode::Counterbore {
                "counterbore"
            } else {
                "countersink"
            }
        ));

        if props.size > 0 {
            self.print(&format!(" (size {})", fmt_iu(props.size)));
        }

        if props.depth > 0 {
            self.print(&format!(" (depth {})", fmt_iu(props.depth)));
        }

        if props.angle > 0 {
            self.print(&format!(
                " (angle {})",
                format_double_2_str(props.angle as f64 / 10.0)
            ));
        }

        self.print(")");
    }

    // ---------------------------------------------------------------------
    // `format( const PCB_BARCODE* )` (`pcb_io_kicad_sexpr.cpp:2344`)
    // ---------------------------------------------------------------------

    fn format_barcode(&mut self, barcode: &PcbBarcode) {
        self.print("(barcode");

        if barcode.item.is_locked {
            format_bool(&mut self.out, "locked", true);
        }

        self.print(&format!(
            "(at {} {})",
            fmt_iu_pt(barcode.pos),
            format_angle(barcode.angle)
        ));

        self.format_layer(barcode.item.layer, false);

        self.print(&format!(
            "(size {} {})",
            fmt_iu(barcode.width),
            fmt_iu(barcode.height)
        ));

        self.print(&format!("(text {})", quoted(&barcode.text.text.text)));

        self.print(&format!(
            "(text_height {})",
            fmt_iu(barcode.text.text.attrs.size.y)
        ));

        let type_str = match barcode.kind {
            BarcodeT::Code39 => "code39",
            BarcodeT::Code128 => "code128",
            BarcodeT::DataMatrix => "datamatrix",
            BarcodeT::QrCode => "qr",
            BarcodeT::MicroQrCode => "microqr",
        };

        self.print(&format!("(type {type_str})"));

        if barcode.kind == BarcodeT::QrCode || barcode.kind == BarcodeT::MicroQrCode {
            let ecc_str = match barcode.error_correction {
                BarcodeEccT::L => "L",
                BarcodeEccT::M => "M",
                BarcodeEccT::Q => "Q",
                BarcodeEccT::H => "H",
            };

            self.print(&format!("(ecc_level {ecc_str})"));
        }

        format_bool(&mut self.out, "hide", !barcode.text.text.visible);
        format_bool(&mut self.out, "knockout", barcode.item.is_knockout);

        if barcode.margin.x != 0 || barcode.margin.y != 0 {
            self.print(&format!(
                "(margins {} {})",
                fmt_iu(barcode.margin.x),
                fmt_iu(barcode.margin.y)
            ));
        }

        format_uuid(&mut self.out, &barcode.item.uuid);

        self.print(")");
    }

    // ---------------------------------------------------------------------
    // `format( const PCB_TEXT* )` (`pcb_io_kicad_sexpr.cpp:2410`)
    // ---------------------------------------------------------------------

    fn format_text(
        &mut self,
        text: &PcbText,
        parent: Option<&Footprint>,
        field: Option<&PcbField>,
        is_dimension: bool,
    ) {
        // Always format dimension text as gr_text.
        let parent = if is_dimension { None } else { parent };

        let mut pos = text.text.pos;

        let prefix;
        let type_str;

        if let Some(fp) = parent {
            prefix = "fp";
            type_str = "user";

            pos -= fp.pos;
            kicad_math::trigo::rotate_point(&mut pos, -fp.orientation);
        } else {
            prefix = "gr";
            type_str = "";
        }

        if field.is_none() {
            self.print(&format!(
                "({}_text {} {}",
                prefix,
                type_str,
                quoted(&text.text.text)
            ));

            if text.item.is_locked {
                format_bool(&mut self.out, "locked", true);
            }
        }

        self.print(&format!(
            "(at {} {})",
            fmt_iu_pt(pos),
            format_angle(text.text.attrs.angle)
        ));

        if parent.is_some() && !text.text.attrs.keep_upright {
            format_bool(&mut self.out, "unlocked", true);
        }

        self.format_layer(text.item.layer, text.item.is_knockout);

        if let Some(f) = field {
            if !f.text.text.visible {
                format_bool(&mut self.out, "hide", true);
            }
        }

        format_uuid(&mut self.out, &text.item.uuid);

        // Texts have no specific color and no hyperlink in kicad_pcb files.
        let ctl_flags = CTL_OMIT_COLOR | CTL_OMIT_HYPERLINK;

        text.text.format(&mut self.out, &PCB_IU_SCALE, ctl_flags);

        // `if( aText->GetFont() && aText->GetFont()->IsOutline() )
        //      formatRenderCache( aText );` (pcb_io_kicad_sexpr.cpp:2017).
        // A text with an outline face but no stored cache stays cache-less
        // (the C++ would generate one through FreeType — see the
        // format_render_cache NOTE).
        if uses_outline_font(&text.text) {
            if let Some(cache) = &text.render_cache {
                self.format_render_cache(cache);
            }
        }

        if field.is_none() {
            self.print(")");
        }
    }

    // ---------------------------------------------------------------------
    // `format( const PCB_TEXTBOX* )` (`pcb_io_kicad_sexpr.cpp:2474`)
    // ---------------------------------------------------------------------

    fn format_textbox(
        &mut self,
        textbox: &PcbTextbox,
        span: Option<(i32, i32)>,
        parent: Option<&Footprint>,
    ) {
        let is_cell = span.is_some();

        self.print(&format!(
            "({} {}",
            if is_cell {
                "table_cell"
            } else if parent.is_some() {
                "fp_text_box"
            } else {
                "gr_text_box"
            },
            quoted(&textbox.text.text)
        ));

        if textbox.shape.item.is_locked {
            format_bool(&mut self.out, "locked", true);
        }

        let s = &textbox.shape.shape;

        if s.shape == ShapeT::Rectangle {
            self.print(&format!(
                "(start {}) (end {})",
                fmt_iu_pt_fp(s.start, parent),
                fmt_iu_pt_fp(s.end, parent)
            ));
        } else if s.shape == ShapeT::Poly && s.poly.outline_count() > 0 {
            let outline = s.poly.outline(0).clone();
            self.format_poly_pts(&outline, parent);
        }

        self.print(&format!(
            "(margins {} {} {} {})",
            fmt_iu(textbox.margin_left),
            fmt_iu(textbox.margin_top),
            fmt_iu(textbox.margin_right),
            fmt_iu(textbox.margin_bottom)
        ));

        if let Some((col_span, row_span)) = span {
            self.print(&format!("(span {col_span} {row_span})"));
        }

        let mut angle = textbox.text.attrs.angle;

        if let Some(fp) = parent {
            angle = (angle - fp.orientation).normalize720();
        }

        if !angle.is_zero() {
            self.print(&format!("(angle {})", format_angle(angle)));
        }

        self.format_layer(textbox.shape.item.layer, false);

        format_uuid(&mut self.out, &textbox.shape.item.uuid);

        textbox.text.format(&mut self.out, &PCB_IU_SCALE, 0);

        if !is_cell {
            format_bool(&mut self.out, "border", textbox.border_enabled);
            textbox.shape.shape.stroke.format(&mut self.out, &PCB_IU_SCALE);
        }

        format_bool(&mut self.out, "knockout", textbox.shape.item.is_knockout);

        // `if( aTextBox->GetFont() && aTextBox->GetFont()->IsOutline() )
        //      formatRenderCache( aTextBox );` (pcb_io_kicad_sexpr.cpp:2088).
        if uses_outline_font(&textbox.text) {
            if let Some(cache) = &textbox.render_cache {
                self.format_render_cache(cache);
            }
        }

        self.print(")");
    }

    // ---------------------------------------------------------------------
    // `format( const PCB_TABLE* )` (`pcb_io_kicad_sexpr.cpp:2546`)
    // ---------------------------------------------------------------------

    fn format_table(&mut self, table: &PcbTable, parent: Option<&Footprint>) {
        self.print(&format!("(table (column_count {})", table.col_count));

        format_uuid(&mut self.out, &table.item.uuid);

        if table.item.is_locked {
            format_bool(&mut self.out, "locked", true);
        }

        self.format_layer(table.item.layer, false);

        self.print("(border");
        format_bool(&mut self.out, "external", table.stroke_external);
        format_bool(&mut self.out, "header", table.stroke_header_separator);

        if table.stroke_external || table.stroke_header_separator {
            table.border_stroke.format(&mut self.out, &PCB_IU_SCALE);
        }

        self.print(")"); // Close `border` token.

        self.print("(separators");
        format_bool(&mut self.out, "rows", table.stroke_rows);
        format_bool(&mut self.out, "cols", table.stroke_columns);

        if table.stroke_rows || table.stroke_columns {
            table.separators_stroke.format(&mut self.out, &PCB_IU_SCALE);
        }

        self.print(")"); // Close `separators` token.

        self.print("(column_widths");

        for col in 0..table.col_count {
            self.print(&format!(
                " {}",
                fmt_iu(table.col_widths.get(&col).copied().unwrap_or(0))
            ));
        }

        self.print(")");

        self.print("(row_heights");

        for row in 0..table.row_count() {
            self.print(&format!(
                " {}",
                fmt_iu(table.row_heights.get(&row).copied().unwrap_or(0))
            ));
        }

        self.print(")");

        self.print("(cells");

        for cell in &table.cells {
            self.format_textbox(&cell.textbox, Some((cell.col_span, cell.row_span)), parent);
        }

        self.print(")"); // Close `cells` token.
        self.print(")"); // Close `table` token.
    }

    // ---------------------------------------------------------------------
    // `format( const PCB_GROUP* )` (`pcb_io_kicad_sexpr.cpp:2601`)
    // ---------------------------------------------------------------------

    fn format_group(&mut self, group: &PcbGroup) {
        // NOTE(kicad parity): the dangling-pointer validation against the
        // board item cache does not apply — the model stores member UUIDs
        // (the parser already filtered unresolved members).
        let mut member_ids: Vec<String> = group.members.iter().map(|m| m.as_string()).collect();

        if member_ids.is_empty() {
            return;
        }

        self.print(&format!("(group {}", quoted(&group.name)));

        format_uuid(&mut self.out, &group.item.uuid);

        if group.item.is_locked {
            format_bool(&mut self.out, "locked", true);
        }

        if group.has_design_block_link() {
            self.print(&format!("(lib_id \"{}\")", group.design_block_lib_id.format()));
        }

        member_ids.sort();

        self.print("(members");

        for member_id in &member_ids {
            self.print(&format!(" {}", quoted(member_id)));
        }

        self.print(")"); // Close `members` token.
        self.print(")"); // Close `group` token.
    }

    // ---------------------------------------------------------------------
    // `format( const PCB_GENERATOR* )` (`pcb_io_kicad_sexpr.cpp:2662`)
    // ---------------------------------------------------------------------

    fn format_generator(&mut self, generator: &PcbGenerator) {
        // Some conditions appear to still be creating ghost tuning patterns.
        if generator.generator_type == "tuning_pattern" && generator.group.members.is_empty() {
            return;
        }

        self.print("(generated");

        format_uuid(&mut self.out, &generator.group.item.uuid);

        self.print(&format!(
            "(type {}) (name {}) (layer {})",
            generator.generator_type,
            quoted(&generator.group.name),
            quoted(&Lset::name(generator.group.item.layer))
        ));

        if generator.group.item.is_locked {
            format_bool(&mut self.out, "locked", true);
        }

        for (key, value) in &generator.properties {
            match value {
                GeneratorPropValue::Number(val) => {
                    // Don't quote numbers.
                    self.print(&format!("({} {})", key, format_g10(*val)));
                }
                GeneratorPropValue::Bool(val) => {
                    format_bool(&mut self.out, key, *val);
                }
                GeneratorPropValue::Point(val) => {
                    self.print(&format!("({} (xy {}))", key, fmt_iu_pt(*val)));
                }
                GeneratorPropValue::Chain(val) => {
                    self.print(&format!("({key} "));
                    let chain = val.clone();
                    self.format_poly_pts(&chain, None);
                    self.print(")");
                }
                GeneratorPropValue::String(val) => {
                    self.print(&format!("({} {})", key, quoted(val)));
                }
            }
        }

        let mut member_ids: Vec<String> =
            generator.group.members.iter().map(|m| m.as_string()).collect();
        member_ids.sort();

        self.print("(members");

        for member_id in &member_ids {
            self.print(&format!(" {}", quoted(member_id)));
        }

        self.print(")"); // Close `members` token.
        self.print(")"); // Close `generated` token.
    }

    // ---------------------------------------------------------------------
    // `format( const PCB_TRACK* )` (`pcb_io_kicad_sexpr.cpp:2760`)
    // ---------------------------------------------------------------------

    fn format_track_item(&mut self, item: &TrackItem) {
        match item {
            TrackItem::Via(via) => self.format_via(via),
            TrackItem::Arc(arc) => self.format_arc_or_segment(Some(arc), &arc.track),
            TrackItem::Track(track) => self.format_arc_or_segment(None, track),
        }
    }

    fn format_via(&mut self, via: &PcbVia) {
        // wxCHECK_RET( board != nullptr, "Via has no parent." )
        let Some(board) = self.board else { return };

        self.print("(via");

        let (layer1, layer2) = via_layer_pair(via);

        match via.via_type {
            ViaType::Through => {} // Default shape not saved.
            ViaType::Blind => self.print(" blind "),
            ViaType::Buried => self.print(" buried "),
            ViaType::Microvia => self.print(" micro "),
            // THROW_IO_ERROR in C++; NotDefined never survives the parser.
            ViaType::NotDefined => {}
        }

        self.print(&format!(
            "(at {}) (size {})",
            fmt_iu_pt(via.track.start),
            fmt_iu(via.width(PcbLayerId::FCu))
        ));

        // Old boards used UNDEFINED_DRILL_DIAMETER when the drill was the
        // netclass value; always store the actual value now.
        if via.padstack.drill.size.x != crate::pcb_track::UNDEFINED_DRILL_DIAMETER {
            self.print(&format!("(drill {})", fmt_iu(via.padstack.drill.size.x)));
        } else {
            self.print(&format!("(drill {})", fmt_iu(self.via_drill_value(via))));
        }

        self.format_secondary_drills(&via.padstack);

        let front_pm = via.padstack.front_post_machining.clone();
        let back_pm = via.padstack.back_post_machining.clone();
        self.format_post_machining("front_post_machining", &front_pm);
        self.format_post_machining("back_post_machining", &back_pm);

        self.print(&format!(
            "(layers {} {})",
            quoted(&Lset::name(layer1)),
            quoted(&Lset::name(layer2))
        ));

        match via.padstack.unconnected_layer_mode {
            UnconnectedLayerMode::RemoveAll => {
                format_bool(&mut self.out, "remove_unused_layers", true);
                format_bool(&mut self.out, "keep_end_layers", false);
            }
            UnconnectedLayerMode::RemoveExceptStartAndEnd => {
                format_bool(&mut self.out, "remove_unused_layers", true);
                format_bool(&mut self.out, "keep_end_layers", true);
            }
            UnconnectedLayerMode::StartEndOnly => {
                format_bool(&mut self.out, "start_end_only", true);
            }
            UnconnectedLayerMode::KeepAll => {}
        }

        if via.track.item.is_locked {
            format_bool(&mut self.out, "locked", true);
        }

        if via.is_free {
            format_bool(&mut self.out, "free", true);
        }

        // GetRemoveUnconnected(): mode != KEEP_ALL.
        if via.padstack.unconnected_layer_mode != UnconnectedLayerMode::KeepAll {
            self.print("(zone_layer_connections");

            for layer in board.enabled_layers().cu_stack() {
                if via.zone_layer_overrides.get(&layer) == Some(&ZoneLayerOverride::ForceFlashed) {
                    self.print(&format!(" {}", quoted(&Lset::name(layer))));
                }
            }

            self.print(")");
        }

        let padstack = &via.padstack;

        if padstack.front_mask_props.has_solder_mask.is_some()
            || padstack.back_mask_props.has_solder_mask.is_some()
        {
            if self.old_via_protection_format() {
                // 9.0.2 formatTenting:1946-1956 (bare-token form).
                let f = padstack.front_mask_props.has_solder_mask.unwrap_or(false);
                let b = padstack.back_mask_props.has_solder_mask.unwrap_or(false);
                self.print(" ");
                self.print_tenting_v9(f, b);
            } else {
                self.print(" (tenting ");
                format_opt_bool(&mut self.out, "front", padstack.front_mask_props.has_solder_mask);
                format_opt_bool(&mut self.out, "back", padstack.back_mask_props.has_solder_mask);
                self.print(")");
            }
        }

        // covering / plugging / capping / filling exist only from 20250228 on.
        if !self.old_via_protection_format() {
            if padstack.drill.is_capped.is_some() {
                format_opt_bool(&mut self.out, "capping", padstack.drill.is_capped);
            }

            if padstack.front_mask_props.has_covering.is_some()
                || padstack.back_mask_props.has_covering.is_some()
            {
                self.print(" (covering ");
                format_opt_bool(&mut self.out, "front", padstack.front_mask_props.has_covering);
                format_opt_bool(&mut self.out, "back", padstack.back_mask_props.has_covering);
                self.print(")");
            }

            if padstack.front_mask_props.has_plugging.is_some()
                || padstack.back_mask_props.has_plugging.is_some()
            {
                self.print(" (plugging ");
                format_opt_bool(&mut self.out, "front", padstack.front_mask_props.has_plugging);
                format_opt_bool(&mut self.out, "back", padstack.back_mask_props.has_plugging);
                self.print(")");
            }

            if padstack.drill.is_filled.is_some() {
                format_opt_bool(&mut self.out, "filling", padstack.drill.is_filled);
            }
        }

        if padstack.mode != PadstackMode::Normal {
            self.print("(padstack");

            if padstack.mode == PadstackMode::FrontInnerBack {
                self.print("(mode front_inner_back)");

                self.print("(layer \"Inner\"");
                self.print(&format!("(size {})", fmt_iu(padstack.size(INNER_LAYERS).x)));
                self.print(")");
                self.print("(layer \"B.Cu\"");
                self.print(&format!("(size {})", fmt_iu(padstack.size(PcbLayerId::BCu).x)));
                self.print(")");
            } else {
                self.print("(mode custom)");

                for layer in crate::layer_ids::copper_layer_range(board.copper_layer_count()) {
                    if layer == PcbLayerId::FCu {
                        continue;
                    }

                    self.print(&format!("(layer {}", quoted(&Lset::name(layer))));
                    self.print(&format!("(size {})", fmt_iu(padstack.size(layer).x)));
                    self.print(")");
                }
            }

            self.print(")");
        }

        if !is_default_teardrop_parameters(&via.track.connected.teardrop_params) {
            let td = via.track.connected.teardrop_params.clone();
            self.format_teardrop_parameters(&td);
        }

        if (self.ctl & CTL_OMIT_PAD_NETS) == 0 {
            if self.old_net_format() {
                // 9.0.2 format(PCB_TRACK):2441: `(net N)`.
                self.print(&format!("(net {})", via.track.connected.net_code));
            } else {
                let name = self.net_name(via.track.connected.net_code);
                self.print(&format!("(net {})", quoted(&name)));
            }
        }

        format_uuid(&mut self.out, &via.track.item.uuid);
        self.print(")");
    }

    /// `PCB_VIA::GetDrillValue()` (`pcb_track.cpp:694`) — explicit drill or
    /// the net's (legacy) netclass via drill, defaulting to
    /// `NETCLASS DEFAULT_VIA_DRILL` (0.3 mm, `common/netclass.cpp:42`).
    fn via_drill_value(&self, via: &PcbVia) -> i32 {
        if via.padstack.drill.size.x > 0 {
            return via.padstack.drill.size.x;
        }

        const DEFAULT_VIA_DRILL: i32 = 300_000; // 0.3 mm

        let Some(board) = self.board else {
            return DEFAULT_VIA_DRILL;
        };

        let net_name = self.net_name(via.track.connected.net_code);
        let bds = &board.design_settings;

        // Net → legacy netclass mapping through the `(add_net ...)` lists.
        let netclass_name = bds
            .legacy_netclass_patterns
            .iter()
            .find(|(_, net)| *net == net_name)
            .map(|(class, _)| class.as_str());

        if let Some(class_name) = netclass_name {
            if let Some(nc) = bds.legacy_netclasses.iter().find(|nc| nc.name == class_name) {
                if let Some(drill) = nc.via_drill {
                    return drill;
                }
            }
        }

        bds.legacy_default_netclass
            .via_drill
            .unwrap_or(DEFAULT_VIA_DRILL)
    }

    fn format_arc_or_segment(&mut self, arc: Option<&PcbArc>, track: &PcbTrack) {
        if let Some(arc) = arc {
            self.print(&format!(
                "(arc (start {}) (mid {}) (end {}) (width {})",
                fmt_iu_pt(track.start),
                fmt_iu_pt(arc.mid),
                fmt_iu_pt(track.end),
                fmt_iu(track.width)
            ));
        } else {
            self.print(&format!(
                "(segment (start {}) (end {}) (width {})",
                fmt_iu_pt(track.start),
                fmt_iu_pt(track.end),
                fmt_iu(track.width)
            ));
        }

        if track.item.is_locked {
            format_bool(&mut self.out, "locked", true);
        }

        let layer_set = cmp::track_layer_set(track);

        if layer_set.count() > 1 {
            self.format_layers(layer_set, false, false);
        } else {
            self.format_layer(track.item.layer, false);
        }

        if track.has_solder_mask
            && track.solder_mask_margin.is_some()
            && matches!(track.item.layer, PcbLayerId::FCu | PcbLayerId::BCu)
        {
            self.print(&format!(
                "(solder_mask_margin {})",
                fmt_iu(track.solder_mask_margin.unwrap_or(0))
            ));
        }

        if (self.ctl & CTL_OMIT_PAD_NETS) == 0 {
            if self.old_net_format() {
                // 9.0.2 format(PCB_TRACK):2441: `(net N)`.
                self.print(&format!("(net {})", track.connected.net_code));
            } else {
                let name = self.net_name(track.connected.net_code);
                self.print(&format!("(net {})", quoted(&name)));
            }
        }

        format_uuid(&mut self.out, &track.item.uuid);
        self.print(")");
    }

    // ---------------------------------------------------------------------
    // `format( const ZONE* )` (`pcb_io_kicad_sexpr.cpp:3017`)
    // ---------------------------------------------------------------------

    fn format_zone(&mut self, zone: &Zone) {
        self.print("(zone");

        if self.old_net_format() {
            // 9.0.2 format(ZONE):2455-2459: ALWAYS `(net N) (net_name "X")`,
            // with a dummy 0/"" for rule areas and non-copper zones.
            let has_no_net = zone.is_rule_area || !zone.is_on_copper_layer();
            let (code, name) = if has_no_net {
                (0, String::new())
            } else {
                (zone.connected.net_code.max(0), self.net_name(zone.connected.net_code))
            };
            self.print(&format!("(net {}) (net_name {})", code, quoted(&name)));
        } else if (self.ctl & CTL_OMIT_PAD_NETS) == 0
            && zone.is_on_copper_layer()
            && !zone.is_rule_area
            && zone.connected.net_code > 0
        {
            let name = self.net_name(zone.connected.net_code);
            self.print(&format!("(net {})", quoted(&name)));
        }

        if zone.item.is_locked {
            format_bool(&mut self.out, "locked", true);
        }

        // If a zone exists on multiple layers, format accordingly.
        let mut layers = zone.layer_set;

        if let Some(board) = self.board {
            layers &= board.enabled_layers();
        }

        // Always enumerate every layer for a zone on a copper layer.
        if layers.count() > 1 {
            self.format_layers(layers, zone.is_on_copper_layer(), true);
        } else {
            // GetFirstLayer().
            let first = zone
                .layer_set
                .ui_order()
                .first()
                .copied()
                .or_else(|| zone.layer_set.iter().next())
                .unwrap_or(PcbLayerId::UndefinedLayer);
            self.format_layer(first, false);
        }

        if !zone.is_teardrop_area() {
            format_uuid(&mut self.out, &zone.item.uuid);
        }

        if !zone.zone_name.is_empty() && !zone.is_teardrop_area() {
            self.print(&format!("(name {})", quoted(&zone.zone_name)));
        }

        // Save the outline aux info.
        let hatch = match zone.border_style {
            ZoneBorderDisplayStyle::DiagonalEdge => "edge",
            ZoneBorderDisplayStyle::DiagonalFull => "full",
            _ => "none",
        };

        self.print(&format!("(hatch {} {})", hatch, fmt_iu(zone.border_hatch_pitch)));

        if zone.priority > 0 {
            self.print(&format!("(priority {})", zone.priority));
        }

        if zone.is_teardrop_area() {
            self.print(&format!(
                "(attr (teardrop (type {})))",
                if zone.teardrop_type == TeardropType::TdViapad {
                    "padvia"
                } else {
                    "track_end"
                }
            ));
        }

        self.print("(connect_pads");

        match zone.pad_connection {
            ZoneConnection::ThtThermal => self.print(" thru_hole_only"),
            ZoneConnection::Full => self.print(" yes"),
            ZoneConnection::None => self.print(" no"),
            // Default option not saved or loaded.
            _ => {}
        }

        self.print(&format!("(clearance {})", fmt_iu(zone.zone_clearance)));

        self.print(")");

        self.print(&format!("(min_thickness {})", fmt_iu(zone.zone_min_thickness)));

        // `(filled_areas_thickness no)` — the filled polygons are the EXACT
        // copper outline, not a skeleton to be stroked by `min_thickness`.
        // KiCad's parser (`pcb_io_kicad_sexpr_parser/zone.rs`: `is_stroked_fill`)
        // treats a non-rule zone as the legacy stroked fill — re-inflating the
        // pour by `min_thickness / 2`, silently eating half the clearance — for
        // any file whose version predates `FILLED_AREAS_THICKNESS_DROPPED`
        // UNLESS this token is present. KiCad wrote it for every non-rule zone
        // through V9 and only dropped it once the non-stroked default was keyed
        // off the file version (V10). We mirror that: emit it iff we are writing
        // a pre-V10 version (a downgraded save targeting KiCad <= 9), and omit it
        // for our native V10 stamp where the version default already means
        // non-stroked. See `STROKED_FILL_LAST_VERSION` in the parser.
        if !zone.is_rule_area && self.target_version < FILLED_AREAS_THICKNESS_DROPPED_VERSION {
            self.print("(filled_areas_thickness no)");
        }

        if zone.is_rule_area {
            // Keepout settings.
            let allowed = |not_allowed: bool| if not_allowed { "not_allowed" } else { "allowed" };

            self.print(&format!(
                "(keepout (tracks {}) (vias {}) (pads {}) (copperpour {}) (footprints {}))",
                allowed(zone.do_not_allow_tracks),
                allowed(zone.do_not_allow_vias),
                allowed(zone.do_not_allow_pads),
                allowed(zone.do_not_allow_zone_fills),
                allowed(zone.do_not_allow_footprints)
            ));

            // Multichannel settings.
            self.print("(placement");
            format_bool(&mut self.out, "enabled", zone.placement_area_enabled);

            match zone.placement_area_source_type {
                PlacementSourceT::Sheetname => {
                    self.print(&format!("(sheetname {})", quoted(&zone.placement_area_source)));
                }
                PlacementSourceT::ComponentClass => {
                    self.print(&format!(
                        "(component_class {})",
                        quoted(&zone.placement_area_source)
                    ));
                }
                PlacementSourceT::GroupPlacement => {
                    self.print(&format!("(group {})", quoted(&zone.placement_area_source)));
                }
                // Transitory; should not be saved.
                PlacementSourceT::DesignBlock => {}
            }

            self.print(")");
        }

        self.print("(fill");

        // Default is not filled.
        if zone.is_filled {
            self.print(" yes");
        }

        // Default is polygon filled.
        if zone.fill_mode == ZoneFillMode::HatchPattern {
            self.print("(mode hatch)");
        } else if zone.fill_mode == ZoneFillMode::CopperThieving {
            self.print("(mode thieving)");
        }

        if !zone.is_teardrop_area() {
            self.print(&format!(
                "(thermal_gap {}) (thermal_bridge_width {})",
                fmt_iu(zone.thermal_relief_gap),
                fmt_iu(zone.thermal_relief_spoke_width)
            ));
        }

        if zone.corner_smoothing_type != SMOOTHING_NONE {
            match zone.corner_smoothing_type {
                SMOOTHING_CHAMFER => self.print("(smoothing chamfer)"),
                SMOOTHING_FILLET => self.print("(smoothing fillet)"),
                // THROW_IO_ERROR in the C++; unreachable through the parser.
                _ => {}
            }

            if zone.corner_radius != 0 {
                self.print(&format!("(radius {})", fmt_iu(zone.corner_radius as i32)));
            }
        }

        self.print(&format!(
            "(island_removal_mode {})",
            zone.island_removal_mode as i32
        ));

        if zone.island_removal_mode == IslandRemovalMode::Area {
            self.print(&format!(
                "(island_area_min {})",
                fmt_iu((zone.min_island_area as f64 / PCB_IU_SCALE.iu_per_mm) as i32)
            ));
        }

        if zone.fill_mode == ZoneFillMode::HatchPattern {
            self.print(&format!(
                "(hatch_thickness {}) (hatch_gap {}) (hatch_orientation {})",
                fmt_iu(zone.hatch_thickness),
                fmt_iu(zone.hatch_gap),
                format_double_2_str(zone.hatch_orientation.as_degrees())
            ));

            if zone.hatch_smoothing_level > 0 {
                self.print(&format!(
                    "(hatch_smoothing_level {}) (hatch_smoothing_value {})",
                    zone.hatch_smoothing_level,
                    format_double_2_str(zone.hatch_smoothing_value)
                ));
            }

            self.print(&format!(
                "(hatch_border_algorithm {}) (hatch_min_hole_area {})",
                if zone.hatch_border_algorithm != 0 {
                    "hatch_thickness"
                } else {
                    "min_thickness"
                },
                format_double_2_str(zone.hatch_hole_min_area)
            ));
        } else if zone.fill_mode == ZoneFillMode::CopperThieving {
            let thieving = &zone.thieving_settings;
            let pattern_str = match thieving.pattern {
                ThievingPattern::Squares => "squares",
                ThievingPattern::Hatch => "hatch",
                ThievingPattern::Dots => "dots",
            };

            self.print(&format!(
                "(thieving (type {}) (size {}) (gap {}) (width {}) (stagger {}) (orientation {}))",
                pattern_str,
                fmt_iu(thieving.element_size),
                fmt_iu(thieving.gap),
                fmt_iu(thieving.line_width),
                if thieving.stagger { "yes" } else { "no" },
                format_double_2_str(thieving.orientation.as_degrees())
            ));
        }

        self.print(")");

        for (layer, properties) in &zone.layer_properties {
            self.format_zone_layer_properties(properties, *layer);
        }

        // GetNumCorners().
        if zone.poly.total_vertices() > 0 && zone.poly.outline_count() > 0 {
            let polygon = zone.poly.polygon(0).clone();

            for chain in &polygon {
                if chain.point_count() == 0 {
                    continue;
                }

                self.print("(polygon");
                self.format_poly_pts(chain, None);
                self.print(")");
            }
        }

        // Save the PolysList (filled areas).
        for layer in zone.layer_set.iter() {
            let Some(fv) = zone.filled_polys_list.get(&layer) else {
                continue;
            };

            for ii in 0..fv.outline_count() {
                self.print("(filled_polygon");
                self.print(&format!("(layer {})", quoted(&Lset::name(layer))));

                // ZONE::IsIsland().
                let is_island = if zone.connected.net_code < 1 {
                    true
                } else {
                    zone.insulated_islands
                        .get(&layer)
                        .map(|s| s.contains(&ii))
                        .unwrap_or(false)
                };

                if is_island {
                    if self.target_version < ISLAND_BOOL_VERSION {
                        // Pre-20250801 bare form (9.0.2 format(ZONE):2656).
                        self.print("(island)");
                    } else {
                        format_bool(&mut self.out, "island", true);
                    }
                }

                let chain = fv.outline(ii).clone();
                self.format_poly_pts(&chain, None);
                self.print(")");
            }
        }

        self.print(")");
    }

    // ---------------------------------------------------------------------
    // `format( const ZONE_LAYER_PROPERTIES&, int, PCB_LAYER_ID )`
    // (`pcb_io_kicad_sexpr.cpp:3273`)
    // ---------------------------------------------------------------------

    fn format_zone_layer_properties(&mut self, properties: &ZoneLayerProperties, layer: PcbLayerId) {
        // Do not store the layer properties if no value is actually set.
        let Some(offset) = properties.hatching_offset else {
            return;
        };

        self.print("(property\n");
        self.print(&format!("(layer {})\n", quoted(&Lset::name(layer))));
        self.print(&format!("(hatch_position (xy {}))", fmt_iu_pt(offset)));
        self.print(")\n");
    }

    // ---------------------------------------------------------------------
    // Drawing-item dispatch (`PCB_IO_KICAD_SEXPR::Format`, cpp:372)
    // ---------------------------------------------------------------------

    fn format_board_drawing(&mut self, item: &BoardDrawingItem) {
        match item {
            BoardDrawingItem::Shape(s) => self.format_shape(s, None),
            BoardDrawingItem::Text(t) => self.format_text(t, None, None, false),
            BoardDrawingItem::Textbox(t) => self.format_textbox(t, None, None),
            BoardDrawingItem::Table(t) => self.format_table(t, None),
            BoardDrawingItem::DimAligned(d) => self.format_dimension(DimRef::Aligned(d)),
            BoardDrawingItem::DimOrthogonal(d) => self.format_dimension(DimRef::Orthogonal(d)),
            BoardDrawingItem::DimRadial(d) => self.format_dimension(DimRef::Radial(d)),
            BoardDrawingItem::DimLeader(d) => self.format_dimension(DimRef::Leader(d)),
            BoardDrawingItem::DimCenter(d) => self.format_dimension(DimRef::Center(d)),
            BoardDrawingItem::Target(t) => self.format_target(t),
            BoardDrawingItem::ReferenceImage(i) => self.format_reference_image(i),
            BoardDrawingItem::Barcode(b) => self.format_barcode(b),
            BoardDrawingItem::Point(p) => self.format_point(p),
        }
    }

    fn format_fp_drawing(&mut self, item: &FootprintGraphicItem, fp: &Footprint) {
        match item {
            FootprintGraphicItem::Shape(s) => self.format_shape(s, Some(fp)),
            FootprintGraphicItem::Text(t) => self.format_text(t, Some(fp), None, false),
            FootprintGraphicItem::Textbox(t) => self.format_textbox(t, None, Some(fp)),
            FootprintGraphicItem::Table(t) => self.format_table(t, Some(fp)),
            FootprintGraphicItem::DimAligned(d) => self.format_dimension(DimRef::Aligned(d)),
            FootprintGraphicItem::DimOrthogonal(d) => {
                self.format_dimension(DimRef::Orthogonal(d))
            }
            FootprintGraphicItem::DimRadial(d) => self.format_dimension(DimRef::Radial(d)),
            FootprintGraphicItem::DimLeader(d) => self.format_dimension(DimRef::Leader(d)),
            FootprintGraphicItem::DimCenter(d) => self.format_dimension(DimRef::Center(d)),
            FootprintGraphicItem::ReferenceImage(i) => self.format_reference_image(i),
            FootprintGraphicItem::Barcode(b) => self.format_barcode(b),
            FootprintGraphicItem::Point(p) => self.format_point(p),
        }
    }
}

/// `PCB_DIMENSION_BASE::GetUnitsMode()` — `m_units` + `m_autoUnits` back to
/// the `DIM_UNITS_MODE` int (`pcb_dimension.cpp` `GetUnitsMode`).
fn dim_units_mode_int(base: &PcbDimensionBase) -> i32 {
    use kicad_core::eda_units::EdaUnits;

    if base.auto_units {
        3 // DIM_UNITS_MODE::AUTOMATIC
    } else {
        match base.units {
            EdaUnits::Inch => 0,
            EdaUnits::Mils => 1,
            _ => 2, // MM
        }
    }
}

/// The `anchorShape` lambda in `format( const PAD* )`.
fn anchor_shape_name(pad: &Pad, layer: PcbLayerId) -> &'static str {
    match pad.padstack.copper_layer(layer).shape.anchor_shape {
        PadShape::Rectangle => "rect",
        _ => "circle",
    }
}

fn layer_name_opt(layer: Option<PcbLayerId>) -> String {
    match layer {
        Some(l) => Lset::name(l),
        // LSET::Name( UNDEFINED_LAYER ) — never reached for valid drills.
        None => String::new(),
    }
}

/// `PCB_VIA::LayerPair` (`pcb_track.cpp:1694`).
fn via_layer_pair(via: &PcbVia) -> (PcbLayerId, PcbLayerId) {
    let mut t_layer = PcbLayerId::FCu;
    let mut b_layer = PcbLayerId::BCu;

    if via.via_type != ViaType::Through {
        b_layer = via.padstack.drill.end.unwrap_or(PcbLayerId::BCu);
        t_layer = via.padstack.drill.start.unwrap_or(PcbLayerId::FCu);

        if !is_copper_layer_lower_than(b_layer, t_layer) {
            std::mem::swap(&mut b_layer, &mut t_layer);
        }
    }

    (t_layer, b_layer)
}

/// `IsCopperLayerLowerThan` (`layer_ids.h:826`).
fn is_copper_layer_lower_than(layer_a: PcbLayerId, layer_b: PcbLayerId) -> bool {
    if layer_a == layer_b {
        return false;
    }

    if layer_a == PcbLayerId::BCu {
        return true;
    }

    if layer_b == PcbLayerId::BCu {
        return false;
    }

    (layer_a as i32) > (layer_b as i32)
}

pub mod cmp;

// -------------------------------------------------------------------------
// Public save pipelines
// -------------------------------------------------------------------------

/// `PCB_IO_KICAD_SEXPR::FormatBoardToFormatter` (`pcb_io_kicad_sexpr.cpp:323`)
/// — the raw (unprettified) token stream.
pub fn format_board_to_string(board: &Board) -> String {
    format_board_to_string_as_version(board, SEXPR_BOARD_FILE_VERSION)
}

/// Like [`format_board_to_string`] but stamps `target_version` as the board
/// file format version and gates version-sensitive serialization on it. Use a
/// pre-V10 version (e.g. `20241229` for KiCad 9) to emit a downgraded board
/// that a stock KiCad 9.0.x `LoadBoard` opens: the `(version ...)` header is
/// lowered; the numbered net table + contextual numbered net references
/// replace the modern name-only form; setup/pad/via tenting regains the bare
/// KiCad-9 form (and the IPC-4761 covering/plugging/capping/filling tokens are
/// omitted); jumper-pad tokens and net chains are omitted; filled-polygon
/// islands regain the bare `(island)` token; and non-rule zones regain their
/// `(filled_areas_thickness no)` token so the pour is read at its true
/// clearance instead of being re-inflated.
pub fn format_board_to_string_as_version(board: &Board, target_version: i32) -> String {
    let mut io = PcbIoKicadSexpr::new(CTL_FOR_BOARD);
    io.board = Some(board);
    io.target_version = target_version;

    io.print(&format!(
        "(kicad_pcb (version {}) (generator \"pcbnew\") (generator_version {})",
        target_version,
        quoted(GENERATOR_VERSION)
    ));

    io.format_board(board);

    io.print(")");

    io.into_string()
}

/// `PCB_IO_KICAD_SEXPR::SaveBoard` (`pcb_io_kicad_sexpr.cpp:300`) — the
/// exact bytes written to the `.kicad_pcb` file
/// (`PRETTIFIED_FILE_OUTPUTFORMATTER` with `FORMAT_MODE::NORMAL`).
pub fn save_board_to_string(board: &Board) -> String {
    prettify(&format_board_to_string(board), FormatMode::Normal)
}

/// [`save_board_to_string`] targeting a specific board file format version
/// (see [`format_board_to_string_as_version`]).
pub fn save_board_to_string_as_version(board: &Board, target_version: i32) -> String {
    prettify(
        &format_board_to_string_as_version(board, target_version),
        FormatMode::Normal,
    )
}

/// [`save_board_to_string`] targeting the format version the board was
/// PARSED at, raised to [`V9_BOARD_FILE_VERSION`] when older — the mutating
/// CLI save policy (`pcbui act` / `pcbui create`):
///
/// - A board loaded from a KiCad 9 file (version <= 20241229) is written back
///   at 20241229, so the installed KiCad 9.0.2 can re-open it.
/// - A board OLDER than 20241229 is upgraded to 20241229 — exactly what KiCad
///   9.0.2 itself does on save (it always writes ITS OWN version).
/// - A board already at a NEWER version (e.g. a master-format file written by
///   this workspace's own tools) keeps that version; it was never readable by
///   KiCad 9 and preserving it loses nothing.
pub fn save_board_to_string_preserving_version(board: &Board) -> String {
    let target = board.file_format_version_at_load.max(V9_BOARD_FILE_VERSION);
    save_board_to_string_as_version(board, target)
}

/// `PCB_IO_KICAD_SEXPR::Format( FOOTPRINT )` with explicit control flags —
/// the raw (unprettified) token stream.
pub fn format_footprint_to_string(footprint: &Footprint, ctl: i32) -> String {
    let mut io = PcbIoKicadSexpr::new(ctl);
    io.format_footprint(footprint);
    io.into_string()
}

/// `PCB_IO_KICAD_SEXPR::FootprintSave` → `FP_CACHE::Save`
/// (`pcb_io_kicad_sexpr.cpp:3537/95`) — the exact bytes of the
/// `.kicad_mod` file written with `CTL_FOR_LIBRARY`.
///
/// NOTE(kicad parity): the C++ clones the footprint, zeroes its orientation
/// (`SetOrientation( ANGLE_0 )`, which physically rotates children) and
/// flips back-side footprints to the front. Library footprints are always
/// front-side with orientation 0, so the writer requires that normal form
/// instead of porting FOOTPRINT::Flip/Rotate.
pub fn save_footprint_to_string(footprint: &Footprint) -> String {
    prettify(
        &format_footprint_to_string(footprint, CTL_FOR_LIBRARY),
        FormatMode::Normal,
    )
}
