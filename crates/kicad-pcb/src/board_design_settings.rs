//! `BOARD_DESIGN_SETTINGS` (`include/board_design_settings.h`,
//! `pcbnew/board_design_settings.cpp`) — the subset serialized in the
//! `.kicad_pcb` `(setup ...)` section plus the board-level defaults / rule
//! values that the JSON project side mirrors.
//!
//! The JSON_SETTINGS parameter table (`m_params`, "rules.*" etc.) lives in
//! the *project* file and is handled by the kicad-settings crate; it is NOT
//! duplicated here. DRC severities/exclusions, the DRC engine, NET_SETTINGS
//! (netclasses, project-side) and the master pad dialog state are not
//! ported (see COVERAGE.md).

use std::collections::BTreeMap;

use kicad_core::base_units::{ARC_HIGH_DEF, PCB_IU_SCALE};
use kicad_core::minoptmax::MinOptMax;
use kicad_math::vector2d::Vector2I;

use crate::board_stackup::BoardStackup;
use crate::layer_ids::PcbLayerId;
use crate::lset::Lset;
use crate::pcb_dimension::{DimPrecision, DimTextPosition, DimUnitsFormat, DimUnitsMode};
use crate::pcb_track::ViaType;
use crate::teardrop_parameters::TeardropParametersList;
use crate::zone_settings::{ZoneLayerProperties, ZoneSettings};

// Default-value constants (`board_design_settings.h:41-77`), in mm.
pub const DEFAULT_SILK_LINE_WIDTH: f64 = 0.1;
pub const DEFAULT_COPPER_LINE_WIDTH: f64 = 0.2;
pub const DEFAULT_EDGE_WIDTH: f64 = 0.05;
pub const DEFAULT_COURTYARD_WIDTH: f64 = 0.05;
pub const DEFAULT_LINE_WIDTH: f64 = 0.10;
pub const DEFAULT_SILK_TEXT_SIZE: f64 = 1.0;
pub const DEFAULT_COPPER_TEXT_SIZE: f64 = 1.5;
pub const DEFAULT_TEXT_SIZE: f64 = 1.0;
pub const DEFAULT_SILK_TEXT_WIDTH: f64 = 0.1;
pub const DEFAULT_COPPER_TEXT_WIDTH: f64 = 0.30;
pub const DEFAULT_TEXT_WIDTH: f64 = 0.15;
/// Mils, for legacy purposes.
pub const DEFAULT_DIMENSION_ARROW_LENGTH: i32 = 50;
pub const DEFAULT_DIMENSION_EXTENSION_OFFSET: f64 = 0.5;
pub const DEFAULT_BOARD_THICKNESS_MM: f64 = 1.6;
pub const DEFAULT_PCB_EDGE_THICKNESS: f64 = 0.15;
pub const DEFAULT_SOLDERMASK_EXPANSION: f64 = 0.0;
pub const DEFAULT_SOLDERMASK_TO_COPPER_CLEARANCE: f64 = 0.0;
pub const DEFAULT_SOLDERMASK_MIN_WIDTH: f64 = 0.0;
pub const DEFAULT_SOLDERPASTE_CLEARANCE: f64 = 0.0;
pub const DEFAULT_SOLDERPASTE_RATIO: f64 = 0.0;
pub const DEFAULT_CUSTOMTRACKWIDTH: f64 = 0.2;
pub const DEFAULT_CUSTOMDPAIRWIDTH: f64 = 0.125;
pub const DEFAULT_CUSTOMDPAIRGAP: f64 = 0.18;
pub const DEFAULT_CUSTOMDPAIRVIAGAP: f64 = 0.18;
pub const DEFAULT_MEANDER_SPACING: f64 = 0.6;
pub const DEFAULT_DP_MEANDER_SPACING: f64 = 1.0;
pub const DEFAULT_MINCLEARANCE: f64 = 0.0;
pub const DEFAULT_MINCONNECTION: f64 = 0.0;
pub const DEFAULT_TRACKMINWIDTH: f64 = 0.2;
pub const DEFAULT_VIASMINSIZE: f64 = 0.5;
pub const DEFAULT_MINTHROUGHDRILL: f64 = 0.3;
pub const DEFAULT_MICROVIASMINSIZE: f64 = 0.2;
pub const DEFAULT_MICROVIASMINDRILL: f64 = 0.1;
pub const DEFAULT_HOLETOHOLEMIN: f64 = 0.25;
pub const DEFAULT_HOLECLEARANCE: f64 = 0.25;
pub const DEFAULT_COPPEREDGECLEARANCE: f64 = 0.5;
/// Flag value: use the legacy edge-thickness-based method.
pub const LEGACY_COPPEREDGECLEARANCE: f64 = -0.01;
pub const DEFAULT_SILKCLEARANCE: f64 = 0.0;
pub const DEFAULT_MINGROOVEWIDTH: f64 = 0.0;
pub const DEFAULT_MINRESOLVEDSPOKES: i32 = 2;

/// `VIA_DIMENSION` (`board_design_settings.h:123`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct ViaDimension {
    /// `m_Diameter`; <= 0 means use Netclass via diameter.
    pub diameter: i32,
    /// `m_Drill`; <= 0 means use Netclass via drill.
    pub drill: i32,
}

/// `DIFF_PAIR_DIMENSION` (`board_design_settings.h:161`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct DiffPairDimension {
    pub width: i32,
    pub gap: i32,
    pub via_gap: i32,
}

/// Layer classes (`board_design_settings.h:203`) indexing the default
/// line/text arrays.
pub const LAYER_CLASS_SILK: usize = 0;
pub const LAYER_CLASS_COPPER: usize = 1;
pub const LAYER_CLASS_EDGES: usize = 2;
pub const LAYER_CLASS_COURTYARD: usize = 3;
pub const LAYER_CLASS_FAB: usize = 4;
pub const LAYER_CLASS_OTHERS: usize = 5;
pub const LAYER_CLASS_COUNT: usize = 6;

/// `TEXT_ITEM_INFO` (`board_design_settings.h:216`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextItemInfo {
    pub text: String,
    pub visible: bool,
    pub layer: PcbLayerId,
}

/// Legacy `NETCLASS` data parsed from board files (`(net_class ...)`
/// sections, pre-6.0). The full NETCLASS lives in the project
/// (`NET_SETTINGS`); board files only carry these values for legacy boards
/// and the writer never re-serializes them. Values are IU; fields absent
/// from the file stay `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LegacyNetclass {
    pub name: String,
    pub description: String,
    pub clearance: Option<i32>,
    pub track_width: Option<i32>,
    pub via_diameter: Option<i32>,
    pub via_drill: Option<i32>,
    pub uvia_diameter: Option<i32>,
    pub uvia_drill: Option<i32>,
    pub diff_pair_width: Option<i32>,
    pub diff_pair_gap: Option<i32>,
}

/// `PNS::MEANDER_STYLE` (`router/pns_meander.h:53`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum MeanderStyle {
    /// Rounded (90 degree arc).
    #[default]
    Round = 1,
    /// Chamfered (45 degree segment).
    Chamfer = 2,
}

/// `PNS::MEANDER_SIDE` (`router/pns_meander.h:59`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum MeanderSide {
    Left = -1,
    #[default]
    Default = 0,
    Right = 1,
}

/// `MEANDER_SETTINGS::LENGTH_UNCONSTRAINED` (`pns_meander.cpp:31`):
/// 1e6 mm in IU.
pub const LENGTH_UNCONSTRAINED: i64 = (1_000_000.0 * PCB_IU_SCALE.iu_per_mm) as i64;
/// `MEANDER_SETTINGS::DELAY_UNCONSTRAINED` (`pns_meander.cpp:34`).
pub const DELAY_UNCONSTRAINED: i64 = (1_000_000.0 * 1e6) as i64; // 1e6 ps in IU_PER_PS
/// `MEANDER_SETTINGS::DEFAULT_LENGTH_TOLERANCE` (`pns_meander.cpp:30`).
pub const DEFAULT_LENGTH_TOLERANCE: i64 = 100_000; // 0.1 mm

/// `PNS::MEANDER_SETTINGS` (`router/pns_meander.h:69`) — tuning-pattern
/// defaults stored in the BOARD_DESIGN_SETTINGS.
#[derive(Debug, Clone, PartialEq)]
pub struct MeanderSettings {
    /// `m_minAmplitude`.
    pub min_amplitude: i32,
    /// `m_maxAmplitude`.
    pub max_amplitude: i32,
    /// `m_spacing`.
    pub spacing: i32,
    /// `m_step`.
    pub step: i32,
    /// `m_targetLength`.
    pub target_length: MinOptMax<i64>,
    /// `m_targetSkew`.
    pub target_skew: MinOptMax<i32>,
    /// `m_overrideCustomRules`.
    pub override_custom_rules: bool,
    /// `m_cornerStyle`.
    pub corner_style: MeanderStyle,
    /// `m_cornerRadiusPercentage` (0-100).
    pub corner_radius_percentage: i32,
    /// `m_singleSided`.
    pub single_sided: bool,
    /// `m_initialSide`.
    pub initial_side: MeanderSide,
    /// `m_lengthTolerance`.
    pub length_tolerance: i32,
    /// `m_keepEndpoints`.
    pub keep_endpoints: bool,
    /// `m_isTimeDomain`.
    pub is_time_domain: bool,
}

impl Default for MeanderSettings {
    /// `MEANDER_SETTINGS::MEANDER_SETTINGS` (`pns_meander.cpp:39`).
    fn default() -> Self {
        // SetTargetLength( LENGTH_UNCONSTRAINED ): opt = max = unconstrained,
        // min = 0 (pns_meander.cpp:67).
        let mut target_length = MinOptMax::new();
        target_length.set_opt(LENGTH_UNCONSTRAINED);
        target_length.set_min(0);
        target_length.set_max(LENGTH_UNCONSTRAINED);

        // SetTargetSkew( 0 ): min/max = ±DEFAULT_LENGTH_TOLERANCE.
        let mut target_skew = MinOptMax::new();
        target_skew.set_opt(0);
        target_skew.set_min(-(DEFAULT_LENGTH_TOLERANCE as i32));
        target_skew.set_max(DEFAULT_LENGTH_TOLERANCE as i32);

        MeanderSettings {
            min_amplitude: 200_000,
            max_amplitude: 1_000_000,
            spacing: 600_000,
            step: 50_000,
            target_length,
            target_skew,
            override_custom_rules: false,
            corner_style: MeanderStyle::Round,
            corner_radius_percentage: 80,
            single_sided: false,
            initial_side: MeanderSide::Left,
            length_tolerance: 0,
            keep_endpoints: false,
            is_time_domain: false,
        }
    }
}

/// `BOARD_DESIGN_SETTINGS` (`board_design_settings.h:239`) — board-file
/// relevant subset.
#[derive(Debug, Clone)]
pub struct BoardDesignSettings {
    // --- track/via/diff-pair selection lists (serialized in the project,
    //     defaults relevant to the board model) -------------------------
    /// `m_TrackWidthList`.
    pub track_width_list: Vec<i32>,
    /// `m_ViasDimensionsList`.
    pub vias_dimensions_list: Vec<ViaDimension>,
    /// `m_DiffPairDimensionsList`.
    pub diff_pair_dimensions_list: Vec<DiffPairDimension>,

    /// `m_TeardropParamsList`.
    pub teardrop_params_list: TeardropParametersList,

    /// `m_SingleTrackMeanderSettings` (spacing 0.6 mm default).
    pub single_track_meander_settings: MeanderSettings,
    /// `m_DiffPairMeanderSettings` (spacing 1.0 mm default).
    pub diff_pair_meander_settings: MeanderSettings,
    /// `m_SkewMeanderSettings` (spacing 0.6 mm default).
    pub skew_meander_settings: MeanderSettings,

    /// `m_CurrentViaType` (ctor THROUGH).
    pub current_via_type: ViaType,
    /// `m_UseConnectedTrackWidth` (ctor false).
    pub use_connected_track_width: bool,

    // --- DRC minimums (rules.* in the project JSON) --------------------
    pub min_clearance: i32,
    pub min_groove_width: i32,
    pub min_conn: i32,
    pub track_min_width: i32,
    pub vias_min_annular_width: i32,
    pub vias_min_size: i32,
    pub min_through_drill: i32,
    pub micro_vias_min_size: i32,
    pub micro_vias_min_drill: i32,
    pub copper_edge_clearance: i32,
    pub hole_clearance: i32,
    pub hole_to_hole_min: i32,
    pub silk_clearance: i32,
    pub min_resolved_spokes: i32,
    pub min_silk_text_height: i32,
    pub min_silk_text_thickness: i32,

    /// `m_ZoneKeepExternalFillets` (ctor false).
    pub zone_keep_external_fillets: bool,
    /// `m_MaxError` (ctor `ARC_HIGH_DEF`).
    pub max_error: i32,

    // --- (setup ...) section ------------------------------------------
    /// `m_SolderMaskExpansion` → `(pad_to_mask_clearance ...)`.
    pub solder_mask_expansion: i32,
    /// `m_SolderMaskMinWidth` → `(solder_mask_min_width ...)`.
    pub solder_mask_min_width: i32,
    /// `m_SolderMaskToCopperClearance`.
    pub solder_mask_to_copper_clearance: i32,
    /// `m_SolderPasteMargin` → `(pad_to_paste_clearance ...)`.
    pub solder_paste_margin: i32,
    /// `m_SolderPasteMarginRatio` → `(pad_to_paste_clearance_ratio ...)`.
    pub solder_paste_margin_ratio: f64,
    /// `m_AllowSoldermaskBridgesInFPs` →
    /// `(allow_soldermask_bridges_in_footprints ...)`.
    pub allow_soldermask_bridges_in_fps: bool,
    /// `m_TentViasFront` / `m_TentViasBack` → `(tenting ...)`.
    pub tent_vias_front: bool,
    pub tent_vias_back: bool,
    /// `m_CoverViasFront` / `m_CoverViasBack` → `(covering ...)`.
    pub cover_vias_front: bool,
    pub cover_vias_back: bool,
    /// `m_PlugViasFront` / `m_PlugViasBack` → `(plugging ...)`.
    pub plug_vias_front: bool,
    pub plug_vias_back: bool,
    /// `m_CapVias` → `(capping ...)`.
    pub cap_vias: bool,
    /// `m_FillVias` → `(filling ...)`.
    pub fill_vias: bool,

    /// `m_DefaultFPTextItems`.
    pub default_fp_text_items: Vec<TextItemInfo>,
    /// `m_UserLayerNames` (set by the board layers table on save).
    pub user_layer_names: BTreeMap<String, String>,
    /// `m_ZoneLayerProperties` → `(zone_defaults ...)`.
    pub zone_layer_properties: BTreeMap<PcbLayerId, ZoneLayerProperties>,

    // --- per-layer-class defaults --------------------------------------
    /// `m_LineThickness[LAYER_CLASS_COUNT]`.
    pub line_thickness: [i32; LAYER_CLASS_COUNT],
    /// `m_TextSize[LAYER_CLASS_COUNT]`.
    pub text_size: [Vector2I; LAYER_CLASS_COUNT],
    /// `m_TextThickness[LAYER_CLASS_COUNT]`.
    pub text_thickness: [i32; LAYER_CLASS_COUNT],
    /// `m_TextItalic[LAYER_CLASS_COUNT]`.
    pub text_italic: [bool; LAYER_CLASS_COUNT],
    /// `m_TextUpright[LAYER_CLASS_COUNT]`.
    pub text_upright: [bool; LAYER_CLASS_COUNT],

    // --- dimension defaults --------------------------------------------
    pub dimension_units_mode: DimUnitsMode,
    pub dimension_precision: DimPrecision,
    pub dimension_units_format: DimUnitsFormat,
    pub dimension_suppress_zeroes: bool,
    pub dimension_text_position: DimTextPosition,
    pub dimension_keep_text_aligned: bool,
    pub dimension_arrow_length: i32,
    pub dimension_extension_offset: i32,

    /// `m_StyleFPFields` / `m_StyleFPText` / `m_StyleFPShapes` /
    /// `m_StyleFPDimensions` / `m_StyleFPBarcodes` (ctor false).
    pub style_fp_fields: bool,
    pub style_fp_text: bool,
    pub style_fp_shapes: bool,
    pub style_fp_dimensions: bool,
    pub style_fp_barcodes: bool,

    /// `m_HasStackup` — true if the board file contains a (stackup) section.
    pub has_stackup: bool,
    /// `m_UseHeightForLengthCalcs` (ctor true).
    pub use_height_for_length_calcs: bool,

    /// `m_auxOrigin` → `(aux_axis_origin ...)`.
    pub aux_origin: Vector2I,
    /// `m_gridOrigin` → `(grid_origin ...)`.
    pub grid_origin: Vector2I,

    // --- selection state -------------------------------------------------
    pub track_width_index: usize,
    pub via_size_index: usize,
    pub diff_pair_index: usize,
    pub use_custom_track_via: bool,
    pub custom_track_width: i32,
    pub custom_via_size: ViaDimension,
    pub use_custom_diff_pair: bool,
    pub custom_diff_pair: DiffPairDimension,

    /// `m_copperLayerCount`.
    copper_layer_count: i32,
    /// `m_userDefinedLayerCount`.
    user_defined_layer_count: i32,
    /// `m_enabledLayers`.
    enabled_layers: Lset,
    /// `m_boardThickness` (3D viewer).
    pub board_thickness: i32,

    /// `m_currentNetClassName`.
    pub current_net_class_name: String,
    /// `m_PlotOptions` — the `(setup (pcbplotparams ...))` block.
    pub plot_options: crate::pcb_plot_params::PcbPlotParams,
    /// Legacy `(net_class ...)` data (the default netclass plus any others)
    /// and `add_net` pattern assignments; see [`LegacyNetclass`].
    pub legacy_default_netclass: LegacyNetclass,
    pub legacy_netclasses: Vec<LegacyNetclass>,
    pub legacy_netclass_patterns: Vec<(String, String)>,
    /// `m_stackup`.
    pub stackup: BoardStackup,
    /// `m_defaultZoneSettings`.
    pub default_zone_settings: ZoneSettings,
}

impl Default for BoardDesignSettings {
    /// `BOARD_DESIGN_SETTINGS::BOARD_DESIGN_SETTINGS`
    /// (`pcbnew/board_design_settings.cpp:48`).
    fn default() -> Self {
        let mm = |v: f64| PCB_IU_SCALE.mm_to_iu(v);

        let mut bds = BoardDesignSettings {
            track_width_list: Vec::new(),
            vias_dimensions_list: Vec::new(),
            diff_pair_dimensions_list: Vec::new(),
            teardrop_params_list: TeardropParametersList::default(),
            single_track_meander_settings: MeanderSettings {
                spacing: mm(DEFAULT_MEANDER_SPACING),
                ..MeanderSettings::default()
            },
            diff_pair_meander_settings: MeanderSettings {
                spacing: mm(DEFAULT_DP_MEANDER_SPACING),
                ..MeanderSettings::default()
            },
            skew_meander_settings: MeanderSettings {
                spacing: mm(DEFAULT_MEANDER_SPACING),
                ..MeanderSettings::default()
            },
            current_via_type: ViaType::Through,
            use_connected_track_width: false,
            min_clearance: mm(DEFAULT_MINCLEARANCE),
            min_groove_width: mm(DEFAULT_MINGROOVEWIDTH),
            min_conn: mm(DEFAULT_MINCONNECTION),
            track_min_width: mm(DEFAULT_TRACKMINWIDTH),
            vias_min_annular_width: mm(DEFAULT_VIASMINSIZE - DEFAULT_MINTHROUGHDRILL) / 2,
            vias_min_size: mm(DEFAULT_VIASMINSIZE),
            min_through_drill: mm(DEFAULT_MINTHROUGHDRILL),
            micro_vias_min_size: mm(DEFAULT_MICROVIASMINSIZE),
            micro_vias_min_drill: mm(DEFAULT_MICROVIASMINDRILL),
            copper_edge_clearance: mm(DEFAULT_COPPEREDGECLEARANCE),
            hole_clearance: mm(DEFAULT_HOLECLEARANCE),
            hole_to_hole_min: mm(DEFAULT_HOLETOHOLEMIN),
            silk_clearance: mm(DEFAULT_SILKCLEARANCE),
            min_resolved_spokes: DEFAULT_MINRESOLVEDSPOKES,
            min_silk_text_height: mm(DEFAULT_SILK_TEXT_SIZE * 0.8),
            min_silk_text_thickness: mm(DEFAULT_SILK_TEXT_WIDTH * 0.8),
            zone_keep_external_fillets: false,
            max_error: ARC_HIGH_DEF,
            solder_mask_expansion: mm(DEFAULT_SOLDERMASK_EXPANSION),
            solder_mask_min_width: mm(DEFAULT_SOLDERMASK_MIN_WIDTH),
            solder_mask_to_copper_clearance: mm(DEFAULT_SOLDERMASK_TO_COPPER_CLEARANCE),
            solder_paste_margin: mm(DEFAULT_SOLDERPASTE_CLEARANCE),
            solder_paste_margin_ratio: DEFAULT_SOLDERPASTE_RATIO,
            allow_soldermask_bridges_in_fps: false,
            tent_vias_front: true,
            tent_vias_back: true,
            cover_vias_front: false,
            cover_vias_back: false,
            plug_vias_front: false,
            plug_vias_back: false,
            cap_vias: false,
            fill_vias: false,
            default_fp_text_items: vec![
                // First is always the reference designator
                TextItemInfo {
                    text: "REF**".into(),
                    visible: true,
                    layer: PcbLayerId::FSilkS,
                },
                // Second is always the value
                TextItemInfo {
                    text: String::new(),
                    visible: true,
                    layer: PcbLayerId::FFab,
                },
                // Any following ones are freebies
                TextItemInfo {
                    text: "${REFERENCE}".into(),
                    visible: true,
                    layer: PcbLayerId::FFab,
                },
            ],
            user_layer_names: BTreeMap::new(),
            zone_layer_properties: BTreeMap::new(),
            line_thickness: [
                mm(DEFAULT_SILK_LINE_WIDTH),
                mm(DEFAULT_COPPER_LINE_WIDTH),
                mm(DEFAULT_EDGE_WIDTH),
                mm(DEFAULT_COURTYARD_WIDTH),
                mm(DEFAULT_LINE_WIDTH),
                mm(DEFAULT_LINE_WIDTH),
            ],
            text_size: [
                Vector2I::new(mm(DEFAULT_SILK_TEXT_SIZE), mm(DEFAULT_SILK_TEXT_SIZE)),
                Vector2I::new(mm(DEFAULT_COPPER_TEXT_SIZE), mm(DEFAULT_COPPER_TEXT_SIZE)),
                Vector2I::new(mm(DEFAULT_TEXT_SIZE), mm(DEFAULT_TEXT_SIZE)),
                Vector2I::new(mm(DEFAULT_TEXT_SIZE), mm(DEFAULT_TEXT_SIZE)),
                Vector2I::new(mm(DEFAULT_TEXT_SIZE), mm(DEFAULT_TEXT_SIZE)),
                Vector2I::new(mm(DEFAULT_TEXT_SIZE), mm(DEFAULT_TEXT_SIZE)),
            ],
            text_thickness: [
                mm(DEFAULT_SILK_TEXT_WIDTH),
                mm(DEFAULT_COPPER_TEXT_WIDTH),
                mm(DEFAULT_TEXT_WIDTH),
                mm(DEFAULT_TEXT_WIDTH),
                mm(DEFAULT_TEXT_WIDTH),
                mm(DEFAULT_TEXT_WIDTH),
            ],
            text_italic: [false; LAYER_CLASS_COUNT],
            text_upright: [false; LAYER_CLASS_COUNT],
            dimension_units_mode: DimUnitsMode::Automatic,
            dimension_precision: DimPrecision::XXxxx,
            dimension_units_format: DimUnitsFormat::NoSuffix,
            dimension_suppress_zeroes: true,
            dimension_text_position: DimTextPosition::Outside,
            dimension_keep_text_aligned: true,
            dimension_arrow_length: PCB_IU_SCALE.mils_to_iu(DEFAULT_DIMENSION_ARROW_LENGTH),
            dimension_extension_offset: mm(DEFAULT_DIMENSION_EXTENSION_OFFSET),
            style_fp_fields: false,
            style_fp_text: false,
            style_fp_shapes: false,
            style_fp_dimensions: false,
            style_fp_barcodes: false,
            has_stackup: false,
            use_height_for_length_calcs: true,
            aux_origin: Vector2I::new(0, 0),
            grid_origin: Vector2I::new(0, 0),
            track_width_index: 0,
            via_size_index: 0,
            diff_pair_index: 0,
            use_custom_track_via: false,
            custom_track_width: mm(DEFAULT_CUSTOMTRACKWIDTH),
            custom_via_size: ViaDimension {
                diameter: mm(DEFAULT_VIASMINSIZE),
                drill: mm(DEFAULT_MINTHROUGHDRILL),
            },
            use_custom_diff_pair: false,
            custom_diff_pair: DiffPairDimension {
                width: mm(DEFAULT_CUSTOMDPAIRWIDTH),
                gap: mm(DEFAULT_CUSTOMDPAIRGAP),
                via_gap: mm(DEFAULT_CUSTOMDPAIRVIAGAP),
            },
            copper_layer_count: 0,
            user_defined_layer_count: 0,
            // "All layers enabled at first. SetCopperLayerCount() will
            // adjust this." (board_design_settings.cpp:66)
            enabled_layers: Lset::all_layers_mask(),
            board_thickness: mm(DEFAULT_BOARD_THICKNESS_MM),
            current_net_class_name: String::new(),
            plot_options: crate::pcb_plot_params::PcbPlotParams::default(),
            legacy_default_netclass: LegacyNetclass {
                name: "Default".to_owned(),
                ..LegacyNetclass::default()
            },
            legacy_netclasses: Vec::new(),
            legacy_netclass_patterns: Vec::new(),
            stackup: BoardStackup::default(),
            default_zone_settings: ZoneSettings::default(),
        };

        // "Default design is a double layer board with 4 user defined layers"
        bds.set_copper_layer_count(2);
        bds.set_user_defined_layer_count(4);
        bds
    }
}

impl BoardDesignSettings {
    /// `GetCopperLayerCount`.
    pub fn copper_layer_count(&self) -> i32 {
        self.copper_layer_count
    }

    /// `SetCopperLayerCount` (`board_design_settings.cpp`).
    pub fn set_copper_layer_count(&mut self, count: i32) {
        self.copper_layer_count = count;
        self.enabled_layers.clear_copper_layers();
        if count > 0 {
            self.enabled_layers |= Lset::all_cu_mask(count);
        }
    }

    /// `GetUserDefinedLayerCount`.
    pub fn user_defined_layer_count(&self) -> i32 {
        self.user_defined_layer_count
    }

    /// `SetUserDefinedLayerCount`.
    pub fn set_user_defined_layer_count(&mut self, count: i32) {
        self.user_defined_layer_count = count;
        self.enabled_layers.clear_user_defined_layers();
        if count > 0 {
            self.enabled_layers |= Lset::user_defined_layers_mask(count);
        }
    }

    /// `GetEnabledLayers`.
    pub fn enabled_layers(&self) -> Lset {
        self.enabled_layers
    }

    /// `SetEnabledLayers` (`board_design_settings.cpp`): mandatory layers
    /// are forced on, and the copper / user-defined counts are recomputed.
    pub fn set_enabled_layers(&mut self, mask: Lset) {
        self.enabled_layers = mask;
        self.enabled_layers
            .set(PcbLayerId::BCu)
            .set(PcbLayerId::FCu)
            .set(PcbLayerId::BCrtYd)
            .set(PcbLayerId::FCrtYd)
            .set(PcbLayerId::EdgeCuts)
            .set(PcbLayerId::Margin);

        let mut copper_layers = mask;
        copper_layers.clear_non_copper_layers();
        self.copper_layer_count = copper_layers.count() as i32;

        let user_layers = mask & Lset::user_defined_layers_mask(crate::layer_ids::MAX_USER_DEFINED_LAYERS as i32);
        self.user_defined_layer_count = user_layers.count() as i32;
    }

    /// `IsLayerEnabled`.
    pub fn is_layer_enabled(&self, layer: PcbLayerId) -> bool {
        self.enabled_layers.test(layer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ctor defaults from `pcbnew/board_design_settings.cpp:48`.
    #[test]
    fn defaults_match_cpp() {
        let bds = BoardDesignSettings::default();

        // double layer board with 4 user defined layers
        assert_eq!(bds.copper_layer_count(), 2);
        assert_eq!(bds.user_defined_layer_count(), 4);
        assert!(bds.is_layer_enabled(PcbLayerId::FCu));
        assert!(bds.is_layer_enabled(PcbLayerId::BCu));
        assert!(!bds.is_layer_enabled(PcbLayerId::In1Cu));
        assert!(bds.is_layer_enabled(PcbLayerId::User4));
        assert!(!bds.is_layer_enabled(PcbLayerId::User5));

        assert_eq!(bds.current_via_type, ViaType::Through);
        assert!(!bds.use_connected_track_width);

        // layer class defaults
        assert_eq!(bds.line_thickness[LAYER_CLASS_SILK], 100_000);
        assert_eq!(bds.line_thickness[LAYER_CLASS_COPPER], 200_000);
        assert_eq!(bds.line_thickness[LAYER_CLASS_EDGES], 50_000);
        assert_eq!(bds.line_thickness[LAYER_CLASS_COURTYARD], 50_000);
        assert_eq!(bds.line_thickness[LAYER_CLASS_FAB], 100_000);
        assert_eq!(bds.text_size[LAYER_CLASS_COPPER], Vector2I::new(1_500_000, 1_500_000));
        assert_eq!(bds.text_size[LAYER_CLASS_SILK], Vector2I::new(1_000_000, 1_000_000));
        assert_eq!(bds.text_thickness[LAYER_CLASS_COPPER], 300_000);
        assert_eq!(bds.text_thickness[LAYER_CLASS_SILK], 100_000);

        // dimension defaults
        assert_eq!(bds.dimension_units_mode, DimUnitsMode::Automatic);
        assert_eq!(bds.dimension_precision, DimPrecision::XXxxx);
        assert_eq!(bds.dimension_units_format, DimUnitsFormat::NoSuffix);
        assert!(bds.dimension_suppress_zeroes);
        assert_eq!(bds.dimension_arrow_length, 1_270_000);
        assert_eq!(bds.dimension_extension_offset, 500_000);

        // rules
        assert_eq!(bds.track_min_width, 200_000);
        assert_eq!(bds.vias_min_size, 500_000);
        assert_eq!(bds.min_through_drill, 300_000);
        assert_eq!(bds.micro_vias_min_size, 200_000);
        assert_eq!(bds.copper_edge_clearance, 500_000);
        assert_eq!(bds.hole_to_hole_min, 250_000);
        assert_eq!(bds.vias_min_annular_width, 100_000); // (0.5-0.3)/2
        assert_eq!(bds.max_error, ARC_HIGH_DEF);

        // (setup ...) defaults
        assert_eq!(bds.solder_mask_expansion, 0);
        assert_eq!(bds.solder_mask_min_width, 0);
        assert_eq!(bds.solder_paste_margin, 0);
        assert_eq!(bds.solder_paste_margin_ratio, 0.0);
        assert!(!bds.allow_soldermask_bridges_in_fps);
        assert!(bds.tent_vias_front && bds.tent_vias_back);
        assert!(!bds.cover_vias_front && !bds.cover_vias_back);
        assert!(!bds.plug_vias_front && !bds.plug_vias_back);
        assert!(!bds.cap_vias && !bds.fill_vias);
        assert!(!bds.has_stackup);
        assert!(bds.use_height_for_length_calcs);

        // selections
        assert_eq!(bds.custom_track_width, 200_000);
        assert_eq!(bds.custom_via_size, ViaDimension { diameter: 500_000, drill: 300_000 });
        assert_eq!(
            bds.custom_diff_pair,
            DiffPairDimension { width: 125_000, gap: 180_000, via_gap: 180_000 }
        );
        assert_eq!(bds.board_thickness, 1_600_000);

        // meanders
        assert_eq!(bds.single_track_meander_settings.spacing, 600_000);
        assert_eq!(bds.diff_pair_meander_settings.spacing, 1_000_000);
        assert_eq!(bds.skew_meander_settings.spacing, 600_000);
        assert_eq!(bds.single_track_meander_settings.min_amplitude, 200_000);
        assert_eq!(bds.single_track_meander_settings.corner_radius_percentage, 80);

        // default footprint text items
        assert_eq!(bds.default_fp_text_items.len(), 3);
        assert_eq!(bds.default_fp_text_items[0].text, "REF**");
        assert_eq!(bds.default_fp_text_items[0].layer, PcbLayerId::FSilkS);
        assert_eq!(bds.default_fp_text_items[2].text, "${REFERENCE}");
    }

    /// `SetEnabledLayers` forces mandatory layers and recomputes counts.
    #[test]
    fn set_enabled_layers() {
        let mut bds = BoardDesignSettings::default();
        let mask = Lset::all_cu_mask(4) | Lset::from_layers(&[PcbLayerId::FSilkS]);
        bds.set_enabled_layers(mask);
        assert_eq!(bds.copper_layer_count(), 4);
        assert_eq!(bds.user_defined_layer_count(), 0);
        // mandatory layers forced on
        for l in [
            PcbLayerId::FCu,
            PcbLayerId::BCu,
            PcbLayerId::FCrtYd,
            PcbLayerId::BCrtYd,
            PcbLayerId::EdgeCuts,
            PcbLayerId::Margin,
        ] {
            assert!(bds.is_layer_enabled(l), "{l:?} must be enabled");
        }
    }
}
