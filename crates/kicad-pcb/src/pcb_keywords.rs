//! `PCB_KEYS_T` — the pcbnew s-expression keyword table, generated from
//! `common/pcb.keywords` (which CMake turns into `pcb_lexer.h`).
//!
//! The table below lists every keyword in the exact order of the
//! `.keywords` file; `tests/pcb_keywords_match_cpp.rs` asserts the list
//! matches the file in the C++ tree byte for byte.

use kicad_sexpr::Keyword;

/// One token per line of `common/pcb.keywords` (`PCB_KEYS_T::T` minus the
/// DSN syntax tokens, which [`kicad_sexpr::Token`] models separately).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(clippy::enum_variant_names)]
pub enum PcbKeyword {
    /// `add_net`
    AddNet,
    /// `addsublayer`
    Addsublayer,
    /// `aligned`
    Aligned,
    /// `allowed`
    Allowed,
    /// `allow_missing_courtyard`
    AllowMissingCourtyard,
    /// `allow_soldermask_bridges`
    AllowSoldermaskBridges,
    /// `allow_soldermask_bridges_in_footprints`
    AllowSoldermaskBridgesInFootprints,
    /// `allow_two_segments`
    AllowTwoSegments,
    /// `anchor`
    Anchor,
    /// `angle`
    Angle,
    /// `arc`
    Arc,
    /// `arc_segments`
    ArcSegments,
    /// `area`
    Area,
    /// `arrow1a`
    Arrow1a,
    /// `arrow1b`
    Arrow1b,
    /// `arrow2a`
    Arrow2a,
    /// `arrow2b`
    Arrow2b,
    /// `arrow_direction`
    ArrowDirection,
    /// `arrow_length`
    ArrowLength,
    /// `at`
    At,
    /// `attr`
    Attr,
    /// `autoplace_cost90`
    AutoplaceCost90,
    /// `autoplace_cost180`
    AutoplaceCost180,
    /// `aux_axis_origin`
    AuxAxisOrigin,
    /// `backdrill`
    Backdrill,
    /// `back`
    Back,
    /// `barcode`
    Barcode,
    /// `best_length_ratio`
    BestLengthRatio,
    /// `best_width_ratio`
    BestWidthRatio,
    /// `bevelled`
    Bevelled,
    /// `blind`
    Blind,
    /// `blind_buried_vias_allowed`
    BlindBuriedViasAllowed,
    /// `board_only`
    BoardOnly,
    /// `body_pcb_gap`
    BodyPcbGap,
    /// `bold`
    Bold,
    /// `border`
    Border,
    /// `bottom`
    Bottom,
    /// `bottom_left`
    BottomLeft,
    /// `bottom_right`
    BottomRight,
    /// `buried`
    Buried,
    /// `castellated_pads`
    CastellatedPads,
    /// `cells`
    Cells,
    /// `center`
    Center,
    /// `chamfer`
    Chamfer,
    /// `chamfer_ratio`
    ChamferRatio,
    /// `circle`
    Circle,
    /// `class`
    Class,
    /// `clearance`
    Clearance,
    /// `clearance_min`
    ClearanceMin,
    /// `color`
    Color,
    /// `cols`
    Cols,
    /// `column_count`
    ColumnCount,
    /// `column_widths`
    ColumnWidths,
    /// `comment`
    Comment,
    /// `company`
    Company,
    /// `component_class`
    ComponentClass,
    /// `component_classes`
    ComponentClasses,
    /// `connect`
    Connect,
    /// `connect_pads`
    ConnectPads,
    /// `constant`
    Constant,
    /// `copperpour`
    Copperpour,
    /// `copper_finish`
    CopperFinish,
    /// `crossbar`
    Crossbar,
    /// `cross_hatch`
    CrossHatch,
    /// `curve_points`
    CurvePoints,
    /// `curved_edges`
    CurvedEdges,
    /// `custom`
    Custom,
    /// `outline`
    Outline,
    /// `convexhull`
    Convexhull,
    /// `copper_line_width`
    CopperLineWidth,
    /// `copper_text_dims`
    CopperTextDims,
    /// `counterbore`
    Counterbore,
    /// `countersink`
    Countersink,
    /// `courtyard_line_width`
    CourtyardLineWidth,
    /// `creepage`
    Creepage,
    /// `data`
    Data,
    /// `date`
    Date,
    /// `defaults`
    Defaults,
    /// `descr`
    Descr,
    /// `description`
    Description,
    /// `die_delay`
    DieDelay,
    /// `die_length`
    DieLength,
    /// `dielectric_constraints`
    DielectricConstraints,
    /// `dielectric_model`
    DielectricModel,
    /// `dimension`
    Dimension,
    /// `diff_pair_width`
    DiffPairWidth,
    /// `diff_pair_gap`
    DiffPairGap,
    /// `dimension_precision`
    DimensionPrecision,
    /// `dimension_units`
    DimensionUnits,
    /// `djordjevic_sarkar`
    DjordjevicSarkar,
    /// `dnp`
    Dnp,
    /// `drawings`
    Drawings,
    /// `drill`
    Drill,
    /// `duplicate_pad_numbers_are_jumpers`
    DuplicatePadNumbersAreJumpers,
    /// `ecc_level`
    EccLevel,
    /// `edge`
    Edge,
    /// `edge_clearance`
    EdgeClearance,
    /// `edge_cuts_line_width`
    EdgeCutsLineWidth,
    /// `edge_connector`
    EdgeConnector,
    /// `edge_plating`
    EdgePlating,
    /// `edge_width`
    EdgeWidth,
    /// `effects`
    Effects,
    /// `embedded_fonts`
    EmbeddedFonts,
    /// `embedded_files`
    EmbeddedFiles,
    /// `enabled`
    Enabled,
    /// `end`
    End,
    /// `end_angle`
    EndAngle,
    /// `epsilon_r`
    EpsilonR,
    /// `exclude_from_pos_files`
    ExcludeFromPosFiles,
    /// `exclude_from_bom`
    ExcludeFromBom,
    /// `extension_height`
    ExtensionHeight,
    /// `extension_offset`
    ExtensionOffset,
    /// `external`
    External,
    /// `extruded`
    Extruded,
    /// `fab_layers_line_width`
    FabLayersLineWidth,
    /// `fab_layers_text_dims`
    FabLayersTextDims,
    /// `face`
    Face,
    /// `false`
    False,
    /// `feature1`
    Feature1,
    /// `feature2`
    Feature2,
    /// `field`
    Field,
    /// `fill`
    Fill,
    /// `fill_segments`
    FillSegments,
    /// `filled_polygon`
    FilledPolygon,
    /// `filled_areas_thickness`
    FilledAreasThickness,
    /// `fillet`
    Fillet,
    /// `filter_ratio`
    FilterRatio,
    /// `font`
    Font,
    /// `format`
    Format,
    /// `footprint`
    Footprint,
    /// `footprints`
    Footprints,
    /// `fp_arc`
    FpArc,
    /// `fp_circle`
    FpCircle,
    /// `fp_curve`
    FpCurve,
    /// `fp_ellipse`
    FpEllipse,
    /// `fp_ellipse_arc`
    FpEllipseArc,
    /// `fp_line`
    FpLine,
    /// `fp_poly`
    FpPoly,
    /// `fp_rect`
    FpRect,
    /// `fp_text`
    FpText,
    /// `fp_text_box`
    FpTextBox,
    /// `free`
    Free,
    /// `front`
    Front,
    /// `front_inner_back`
    FrontInnerBack,
    /// `full`
    Full,
    /// `general`
    General,
    /// `generator`
    Generator,
    /// `generator_version`
    GeneratorVersion,
    /// `generated`
    Generated,
    /// `grid_origin`
    GridOrigin,
    /// `group`
    Group,
    /// `gr_arc`
    GrArc,
    /// `gr_bbox`
    GrBbox,
    /// `gr_circle`
    GrCircle,
    /// `gr_curve`
    GrCurve,
    /// `gr_ellipse`
    GrEllipse,
    /// `gr_ellipse_arc`
    GrEllipseArc,
    /// `gr_line`
    GrLine,
    /// `gr_poly`
    GrPoly,
    /// `gr_rect`
    GrRect,
    /// `gr_text`
    GrText,
    /// `gr_text_box`
    GrTextBox,
    /// `gr_vector`
    GrVector,
    /// `hatch`
    Hatch,
    /// `hatch_thickness`
    HatchThickness,
    /// `hatch_gap`
    HatchGap,
    /// `hatch_orientation`
    HatchOrientation,
    /// `hatch_position`
    HatchPosition,
    /// `hatch_smoothing_level`
    HatchSmoothingLevel,
    /// `hatch_smoothing_value`
    HatchSmoothingValue,
    /// `hatch_border_algorithm`
    HatchBorderAlgorithm,
    /// `hatch_min_hole_area`
    HatchMinHoleArea,
    /// `header`
    Header,
    /// `height`
    Height,
    /// `hide`
    Hide,
    /// `hole_to_hole_min`
    HoleToHoleMin,
    /// `host`
    Host,
    /// `href`
    Href,
    /// `id`
    Id,
    /// `image`
    Image,
    /// `inward`
    Inward,
    /// `island`
    Island,
    /// `island_removal_mode`
    IslandRemovalMode,
    /// `island_area_min`
    IslandAreaMin,
    /// `italic`
    Italic,
    /// `jumper_pad_groups`
    JumperPadGroups,
    /// `justify`
    Justify,
    /// `keepout`
    Keepout,
    /// `keep_end_layers`
    KeepEndLayers,
    /// `keep_text_aligned`
    KeepTextAligned,
    /// `keep_upright`
    KeepUpright,
    /// `kicad_pcb`
    KicadPcb,
    /// `knockout`
    Knockout,
    /// `last_trace_width`
    LastTraceWidth,
    /// `layer`
    Layer,
    /// `layers`
    Layers,
    /// `leader`
    Leader,
    /// `leader_length`
    LeaderLength,
    /// `left`
    Left,
    /// `legacy_teardrops`
    LegacyTeardrops,
    /// `lib_id`
    LibId,
    /// `linear`
    Linear,
    /// `line_spacing`
    LineSpacing,
    /// `links`
    Links,
    /// `locked`
    Locked,
    /// `loss_tangent`
    LossTangent,
    /// `major_radius`
    MajorRadius,
    /// `margins`
    Margins,
    /// `max_error`
    MaxError,
    /// `max_length`
    MaxLength,
    /// `max_width`
    MaxWidth,
    /// `material`
    Material,
    /// `members`
    Members,
    /// `member`
    Member,
    /// `micro`
    Micro,
    /// `mid`
    Mid,
    /// `minor_radius`
    MinorRadius,
    /// `min_thickness`
    MinThickness,
    /// `mirror`
    Mirror,
    /// `mod_edge_width`
    ModEdgeWidth,
    /// `mod_text_size`
    ModTextSize,
    /// `mod_text_width`
    ModTextWidth,
    /// `mode`
    Mode,
    /// `model`
    Model,
    /// `module`
    Module,
    /// `name`
    Name,
    /// `net`
    Net,
    /// `net_class`
    NetClass,
    /// `net_name`
    NetName,
    /// `net_tie_pad_groups`
    NetTiePadGroups,
    /// `nets`
    Nets,
    /// `no`
    No,
    /// `no_connects`
    NoConnects,
    /// `none`
    None,
    /// `not_allowed`
    NotAllowed,
    /// `np_thru_hole`
    NpThruHole,
    /// `offset`
    Offset,
    /// `opacity`
    Opacity,
    /// `options`
    Options,
    /// `orientation`
    Orientation,
    /// `orthogonal`
    Orthogonal,
    /// `other_layers_line_width`
    OtherLayersLineWidth,
    /// `other_layers_text_dims`
    OtherLayersTextDims,
    /// `outward`
    Outward,
    /// `oval`
    Oval,
    /// `overall_height`
    OverallHeight,
    /// `override_value`
    OverrideValue,
    /// `pad`
    Pad,
    /// `pads`
    Pads,
    /// `pad_drill`
    PadDrill,
    /// `pad_size`
    PadSize,
    /// `pad_to_mask_clearance`
    PadToMaskClearance,
    /// `pad_to_paste_clearance`
    PadToPasteClearance,
    /// `pad_to_paste_clearance_ratio`
    PadToPasteClearanceRatio,
    /// `pad_prop_bga`
    PadPropBga,
    /// `pad_prop_fiducial_loc`
    PadPropFiducialLoc,
    /// `pad_prop_fiducial_glob`
    PadPropFiducialGlob,
    /// `pad_prop_castellated`
    PadPropCastellated,
    /// `pad_prop_testpoint`
    PadPropTestpoint,
    /// `pad_prop_heatsink`
    PadPropHeatsink,
    /// `pad_prop_mechanical`
    PadPropMechanical,
    /// `pad_prop_pressfit`
    PadPropPressfit,
    /// `padstack`
    Padstack,
    /// `padvia`
    Padvia,
    /// `prefer_zone_connections`
    PreferZoneConnections,
    /// `private_layers`
    PrivateLayers,
    /// `property`
    Property,
    /// `page`
    Page,
    /// `paper`
    Paper,
    /// `path`
    Path,
    /// `pcb_text_size`
    PcbTextSize,
    /// `pcb_text_width`
    PcbTextWidth,
    /// `pcbplotparams`
    Pcbplotparams,
    /// `pinfunction`
    Pinfunction,
    /// `pintype`
    Pintype,
    /// `placed`
    Placed,
    /// `placement`
    Placement,
    /// `plus`
    Plus,
    /// `point`
    Point,
    /// `polygon`
    Polygon,
    /// `portrait`
    Portrait,
    /// `post_machining`
    PostMachining,
    /// `front_post_machining`
    FrontPostMachining,
    /// `back_post_machining`
    BackPostMachining,
    /// `precision`
    Precision,
    /// `prefix`
    Prefix,
    /// `primitives`
    Primitives,
    /// `priority`
    Priority,
    /// `pts`
    Pts,
    /// `radial`
    Radial,
    /// `radius`
    Radius,
    /// `rev`
    Rev,
    /// `rect`
    Rect,
    /// `rect_delta`
    RectDelta,
    /// `reference`
    Reference,
    /// `remove_unused_layers`
    RemoveUnusedLayers,
    /// `render_cache`
    RenderCache,
    /// `reverse_hatch`
    ReverseHatch,
    /// `right`
    Right,
    /// `rotate`
    Rotate,
    /// `rotation_angle`
    RotationAngle,
    /// `roundrect`
    Roundrect,
    /// `roundrect_rratio`
    RoundrectRratio,
    /// `rows`
    Rows,
    /// `row_heights`
    RowHeights,
    /// `scale`
    Scale,
    /// `segment`
    Segment,
    /// `segment_width`
    SegmentWidth,
    /// `separators`
    Separators,
    /// `setup`
    Setup,
    /// `shape`
    Shape,
    /// `sheetfile`
    Sheetfile,
    /// `sheetname`
    Sheetname,
    /// `silk_line_width`
    SilkLineWidth,
    /// `silk_text_dims`
    SilkTextDims,
    /// `sim_electrical_type`
    SimElectricalType,
    /// `sink`
    Sink,
    /// `size`
    Size,
    /// `smd`
    Smd,
    /// `smoothing`
    Smoothing,
    /// `solder_mask_margin`
    SolderMaskMargin,
    /// `solder_mask_min_width`
    SolderMaskMinWidth,
    /// `solder_paste_margin`
    SolderPasteMargin,
    /// `solder_paste_margin_ratio`
    SolderPasteMarginRatio,
    /// `solder_paste_ratio`
    SolderPasteRatio,
    /// `solid`
    Solid,
    /// `source`
    Source,
    /// `span`
    Span,
    /// `spec_frequency`
    SpecFrequency,
    /// `stackup`
    Stackup,
    /// `start`
    Start,
    /// `start_angle`
    StartAngle,
    /// `start_end_only`
    StartEndOnly,
    /// `status`
    Status,
    /// `stroke`
    Stroke,
    /// `style`
    Style,
    /// `suffix`
    Suffix,
    /// `suppress_zeroes`
    SuppressZeroes,
    /// `table`
    Table,
    /// `table_cell`
    TableCell,
    /// `tags`
    Tags,
    /// `target`
    Target,
    /// `text`
    Text,
    /// `title`
    Title,
    /// `title_block`
    TitleBlock,
    /// `teardrop`
    Teardrop,
    /// `teardrops`
    Teardrops,
    /// `tedit`
    Tedit,
    /// `tenting`
    Tenting,
    /// `tertiary_drill`
    TertiaryDrill,
    /// `covering`
    Covering,
    /// `plugging`
    Plugging,
    /// `filling`
    Filling,
    /// `capping`
    Capping,
    /// `text_frame`
    TextFrame,
    /// `text_height`
    TextHeight,
    /// `text_position_mode`
    TextPositionMode,
    /// `thermal_width`
    ThermalWidth,
    /// `thermal_gap`
    ThermalGap,
    /// `thermal_bridge_angle`
    ThermalBridgeAngle,
    /// `thermal_bridge_width`
    ThermalBridgeWidth,
    /// `thickness`
    Thickness,
    /// `through_hole`
    ThroughHole,
    /// `through_hole_min`
    ThroughHoleMin,
    /// `top`
    Top,
    /// `top_left`
    TopLeft,
    /// `top_right`
    TopRight,
    /// `trace_width`
    TraceWidth,
    /// `tracks`
    Tracks,
    /// `track_end`
    TrackEnd,
    /// `trace_min`
    TraceMin,
    /// `trace_clearance`
    TraceClearance,
    /// `trapezoid`
    Trapezoid,
    /// `thru`
    Thru,
    /// `thru_hole`
    ThruHole,
    /// `thru_hole_only`
    ThruHoleOnly,
    /// `true`
    True,
    /// `tstamp`
    Tstamp,
    /// `type`
    Type,
    /// `units`
    Units,
    /// `unit`
    Unit,
    /// `pins`
    Pins,
    /// `num`
    Num,
    /// `units_format`
    UnitsFormat,
    /// `unlocked`
    Unlocked,
    /// `user`
    User,
    /// `user_diff_pair`
    UserDiffPair,
    /// `user_trace_width`
    UserTraceWidth,
    /// `user_via`
    UserVia,
    /// `uuid`
    Uuid,
    /// `uvia_dia`
    UviaDia,
    /// `uvia_drill`
    UviaDrill,
    /// `uvia_min_drill`
    UviaMinDrill,
    /// `uvia_min_size`
    UviaMinSize,
    /// `uvia_size`
    UviaSize,
    /// `uvias_allowed`
    UviasAllowed,
    /// `value`
    Value,
    /// `variant`
    Variant,
    /// `variants`
    Variants,
    /// `version`
    Version,
    /// `via`
    Via,
    /// `vias`
    Vias,
    /// `via_dia`
    ViaDia,
    /// `via_drill`
    ViaDrill,
    /// `via_min_annulus`
    ViaMinAnnulus,
    /// `via_min_drill`
    ViaMinDrill,
    /// `via_min_size`
    ViaMinSize,
    /// `via_size`
    ViaSize,
    /// `virtual`
    Virtual,
    /// `visible_elements`
    VisibleElements,
    /// `width`
    Width,
    /// `x`
    X,
    /// `xy`
    Xy,
    /// `xyz`
    Xyz,
    /// `yes`
    Yes,
    /// `zone`
    Zone,
    /// `zone_45_only`
    Zone45Only,
    /// `zone_clearance`
    ZoneClearance,
    /// `zone_connect`
    ZoneConnect,
    /// `zone_layer_connections`
    ZoneLayerConnections,
    /// `zone_type`
    ZoneType,
    /// `zone_defaults`
    ZoneDefaults,
    /// `zones`
    Zones,
    /// `depth`
    Depth,
    /// `net_chain`
    NetChain,
    /// `net_chains`
    NetChains,
    /// `terminal_pad`
    TerminalPad,
    /// `thieving`
    Thieving,
    /// `dots`
    Dots,
    /// `squares`
    Squares,
    /// `gap`
    Gap,
    /// `stagger`
    Stagger,
}

/// The keyword list in `.keywords` file order (for the parity test).
pub const ALL_KEYWORDS: &[(PcbKeyword, &str)] = &[
    (PcbKeyword::AddNet, "add_net"),
    (PcbKeyword::Addsublayer, "addsublayer"),
    (PcbKeyword::Aligned, "aligned"),
    (PcbKeyword::Allowed, "allowed"),
    (PcbKeyword::AllowMissingCourtyard, "allow_missing_courtyard"),
    (PcbKeyword::AllowSoldermaskBridges, "allow_soldermask_bridges"),
    (PcbKeyword::AllowSoldermaskBridgesInFootprints, "allow_soldermask_bridges_in_footprints"),
    (PcbKeyword::AllowTwoSegments, "allow_two_segments"),
    (PcbKeyword::Anchor, "anchor"),
    (PcbKeyword::Angle, "angle"),
    (PcbKeyword::Arc, "arc"),
    (PcbKeyword::ArcSegments, "arc_segments"),
    (PcbKeyword::Area, "area"),
    (PcbKeyword::Arrow1a, "arrow1a"),
    (PcbKeyword::Arrow1b, "arrow1b"),
    (PcbKeyword::Arrow2a, "arrow2a"),
    (PcbKeyword::Arrow2b, "arrow2b"),
    (PcbKeyword::ArrowDirection, "arrow_direction"),
    (PcbKeyword::ArrowLength, "arrow_length"),
    (PcbKeyword::At, "at"),
    (PcbKeyword::Attr, "attr"),
    (PcbKeyword::AutoplaceCost90, "autoplace_cost90"),
    (PcbKeyword::AutoplaceCost180, "autoplace_cost180"),
    (PcbKeyword::AuxAxisOrigin, "aux_axis_origin"),
    (PcbKeyword::Backdrill, "backdrill"),
    (PcbKeyword::Back, "back"),
    (PcbKeyword::Barcode, "barcode"),
    (PcbKeyword::BestLengthRatio, "best_length_ratio"),
    (PcbKeyword::BestWidthRatio, "best_width_ratio"),
    (PcbKeyword::Bevelled, "bevelled"),
    (PcbKeyword::Blind, "blind"),
    (PcbKeyword::BlindBuriedViasAllowed, "blind_buried_vias_allowed"),
    (PcbKeyword::BoardOnly, "board_only"),
    (PcbKeyword::BodyPcbGap, "body_pcb_gap"),
    (PcbKeyword::Bold, "bold"),
    (PcbKeyword::Border, "border"),
    (PcbKeyword::Bottom, "bottom"),
    (PcbKeyword::BottomLeft, "bottom_left"),
    (PcbKeyword::BottomRight, "bottom_right"),
    (PcbKeyword::Buried, "buried"),
    (PcbKeyword::CastellatedPads, "castellated_pads"),
    (PcbKeyword::Cells, "cells"),
    (PcbKeyword::Center, "center"),
    (PcbKeyword::Chamfer, "chamfer"),
    (PcbKeyword::ChamferRatio, "chamfer_ratio"),
    (PcbKeyword::Circle, "circle"),
    (PcbKeyword::Class, "class"),
    (PcbKeyword::Clearance, "clearance"),
    (PcbKeyword::ClearanceMin, "clearance_min"),
    (PcbKeyword::Color, "color"),
    (PcbKeyword::Cols, "cols"),
    (PcbKeyword::ColumnCount, "column_count"),
    (PcbKeyword::ColumnWidths, "column_widths"),
    (PcbKeyword::Comment, "comment"),
    (PcbKeyword::Company, "company"),
    (PcbKeyword::ComponentClass, "component_class"),
    (PcbKeyword::ComponentClasses, "component_classes"),
    (PcbKeyword::Connect, "connect"),
    (PcbKeyword::ConnectPads, "connect_pads"),
    (PcbKeyword::Constant, "constant"),
    (PcbKeyword::Copperpour, "copperpour"),
    (PcbKeyword::CopperFinish, "copper_finish"),
    (PcbKeyword::Crossbar, "crossbar"),
    (PcbKeyword::CrossHatch, "cross_hatch"),
    (PcbKeyword::CurvePoints, "curve_points"),
    (PcbKeyword::CurvedEdges, "curved_edges"),
    (PcbKeyword::Custom, "custom"),
    (PcbKeyword::Outline, "outline"),
    (PcbKeyword::Convexhull, "convexhull"),
    (PcbKeyword::CopperLineWidth, "copper_line_width"),
    (PcbKeyword::CopperTextDims, "copper_text_dims"),
    (PcbKeyword::Counterbore, "counterbore"),
    (PcbKeyword::Countersink, "countersink"),
    (PcbKeyword::CourtyardLineWidth, "courtyard_line_width"),
    (PcbKeyword::Creepage, "creepage"),
    (PcbKeyword::Data, "data"),
    (PcbKeyword::Date, "date"),
    (PcbKeyword::Defaults, "defaults"),
    (PcbKeyword::Descr, "descr"),
    (PcbKeyword::Description, "description"),
    (PcbKeyword::DieDelay, "die_delay"),
    (PcbKeyword::DieLength, "die_length"),
    (PcbKeyword::DielectricConstraints, "dielectric_constraints"),
    (PcbKeyword::DielectricModel, "dielectric_model"),
    (PcbKeyword::Dimension, "dimension"),
    (PcbKeyword::DiffPairWidth, "diff_pair_width"),
    (PcbKeyword::DiffPairGap, "diff_pair_gap"),
    (PcbKeyword::DimensionPrecision, "dimension_precision"),
    (PcbKeyword::DimensionUnits, "dimension_units"),
    (PcbKeyword::DjordjevicSarkar, "djordjevic_sarkar"),
    (PcbKeyword::Dnp, "dnp"),
    (PcbKeyword::Drawings, "drawings"),
    (PcbKeyword::Drill, "drill"),
    (PcbKeyword::DuplicatePadNumbersAreJumpers, "duplicate_pad_numbers_are_jumpers"),
    (PcbKeyword::EccLevel, "ecc_level"),
    (PcbKeyword::Edge, "edge"),
    (PcbKeyword::EdgeClearance, "edge_clearance"),
    (PcbKeyword::EdgeCutsLineWidth, "edge_cuts_line_width"),
    (PcbKeyword::EdgeConnector, "edge_connector"),
    (PcbKeyword::EdgePlating, "edge_plating"),
    (PcbKeyword::EdgeWidth, "edge_width"),
    (PcbKeyword::Effects, "effects"),
    (PcbKeyword::EmbeddedFonts, "embedded_fonts"),
    (PcbKeyword::EmbeddedFiles, "embedded_files"),
    (PcbKeyword::Enabled, "enabled"),
    (PcbKeyword::End, "end"),
    (PcbKeyword::EndAngle, "end_angle"),
    (PcbKeyword::EpsilonR, "epsilon_r"),
    (PcbKeyword::ExcludeFromPosFiles, "exclude_from_pos_files"),
    (PcbKeyword::ExcludeFromBom, "exclude_from_bom"),
    (PcbKeyword::ExtensionHeight, "extension_height"),
    (PcbKeyword::ExtensionOffset, "extension_offset"),
    (PcbKeyword::External, "external"),
    (PcbKeyword::Extruded, "extruded"),
    (PcbKeyword::FabLayersLineWidth, "fab_layers_line_width"),
    (PcbKeyword::FabLayersTextDims, "fab_layers_text_dims"),
    (PcbKeyword::Face, "face"),
    (PcbKeyword::False, "false"),
    (PcbKeyword::Feature1, "feature1"),
    (PcbKeyword::Feature2, "feature2"),
    (PcbKeyword::Field, "field"),
    (PcbKeyword::Fill, "fill"),
    (PcbKeyword::FillSegments, "fill_segments"),
    (PcbKeyword::FilledPolygon, "filled_polygon"),
    (PcbKeyword::FilledAreasThickness, "filled_areas_thickness"),
    (PcbKeyword::Fillet, "fillet"),
    (PcbKeyword::FilterRatio, "filter_ratio"),
    (PcbKeyword::Font, "font"),
    (PcbKeyword::Format, "format"),
    (PcbKeyword::Footprint, "footprint"),
    (PcbKeyword::Footprints, "footprints"),
    (PcbKeyword::FpArc, "fp_arc"),
    (PcbKeyword::FpCircle, "fp_circle"),
    (PcbKeyword::FpCurve, "fp_curve"),
    (PcbKeyword::FpEllipse, "fp_ellipse"),
    (PcbKeyword::FpEllipseArc, "fp_ellipse_arc"),
    (PcbKeyword::FpLine, "fp_line"),
    (PcbKeyword::FpPoly, "fp_poly"),
    (PcbKeyword::FpRect, "fp_rect"),
    (PcbKeyword::FpText, "fp_text"),
    (PcbKeyword::FpTextBox, "fp_text_box"),
    (PcbKeyword::Free, "free"),
    (PcbKeyword::Front, "front"),
    (PcbKeyword::FrontInnerBack, "front_inner_back"),
    (PcbKeyword::Full, "full"),
    (PcbKeyword::General, "general"),
    (PcbKeyword::Generator, "generator"),
    (PcbKeyword::GeneratorVersion, "generator_version"),
    (PcbKeyword::Generated, "generated"),
    (PcbKeyword::GridOrigin, "grid_origin"),
    (PcbKeyword::Group, "group"),
    (PcbKeyword::GrArc, "gr_arc"),
    (PcbKeyword::GrBbox, "gr_bbox"),
    (PcbKeyword::GrCircle, "gr_circle"),
    (PcbKeyword::GrCurve, "gr_curve"),
    (PcbKeyword::GrEllipse, "gr_ellipse"),
    (PcbKeyword::GrEllipseArc, "gr_ellipse_arc"),
    (PcbKeyword::GrLine, "gr_line"),
    (PcbKeyword::GrPoly, "gr_poly"),
    (PcbKeyword::GrRect, "gr_rect"),
    (PcbKeyword::GrText, "gr_text"),
    (PcbKeyword::GrTextBox, "gr_text_box"),
    (PcbKeyword::GrVector, "gr_vector"),
    (PcbKeyword::Hatch, "hatch"),
    (PcbKeyword::HatchThickness, "hatch_thickness"),
    (PcbKeyword::HatchGap, "hatch_gap"),
    (PcbKeyword::HatchOrientation, "hatch_orientation"),
    (PcbKeyword::HatchPosition, "hatch_position"),
    (PcbKeyword::HatchSmoothingLevel, "hatch_smoothing_level"),
    (PcbKeyword::HatchSmoothingValue, "hatch_smoothing_value"),
    (PcbKeyword::HatchBorderAlgorithm, "hatch_border_algorithm"),
    (PcbKeyword::HatchMinHoleArea, "hatch_min_hole_area"),
    (PcbKeyword::Header, "header"),
    (PcbKeyword::Height, "height"),
    (PcbKeyword::Hide, "hide"),
    (PcbKeyword::HoleToHoleMin, "hole_to_hole_min"),
    (PcbKeyword::Host, "host"),
    (PcbKeyword::Href, "href"),
    (PcbKeyword::Id, "id"),
    (PcbKeyword::Image, "image"),
    (PcbKeyword::Inward, "inward"),
    (PcbKeyword::Island, "island"),
    (PcbKeyword::IslandRemovalMode, "island_removal_mode"),
    (PcbKeyword::IslandAreaMin, "island_area_min"),
    (PcbKeyword::Italic, "italic"),
    (PcbKeyword::JumperPadGroups, "jumper_pad_groups"),
    (PcbKeyword::Justify, "justify"),
    (PcbKeyword::Keepout, "keepout"),
    (PcbKeyword::KeepEndLayers, "keep_end_layers"),
    (PcbKeyword::KeepTextAligned, "keep_text_aligned"),
    (PcbKeyword::KeepUpright, "keep_upright"),
    (PcbKeyword::KicadPcb, "kicad_pcb"),
    (PcbKeyword::Knockout, "knockout"),
    (PcbKeyword::LastTraceWidth, "last_trace_width"),
    (PcbKeyword::Layer, "layer"),
    (PcbKeyword::Layers, "layers"),
    (PcbKeyword::Leader, "leader"),
    (PcbKeyword::LeaderLength, "leader_length"),
    (PcbKeyword::Left, "left"),
    (PcbKeyword::LegacyTeardrops, "legacy_teardrops"),
    (PcbKeyword::LibId, "lib_id"),
    (PcbKeyword::Linear, "linear"),
    (PcbKeyword::LineSpacing, "line_spacing"),
    (PcbKeyword::Links, "links"),
    (PcbKeyword::Locked, "locked"),
    (PcbKeyword::LossTangent, "loss_tangent"),
    (PcbKeyword::MajorRadius, "major_radius"),
    (PcbKeyword::Margins, "margins"),
    (PcbKeyword::MaxError, "max_error"),
    (PcbKeyword::MaxLength, "max_length"),
    (PcbKeyword::MaxWidth, "max_width"),
    (PcbKeyword::Material, "material"),
    (PcbKeyword::Members, "members"),
    (PcbKeyword::Member, "member"),
    (PcbKeyword::Micro, "micro"),
    (PcbKeyword::Mid, "mid"),
    (PcbKeyword::MinorRadius, "minor_radius"),
    (PcbKeyword::MinThickness, "min_thickness"),
    (PcbKeyword::Mirror, "mirror"),
    (PcbKeyword::ModEdgeWidth, "mod_edge_width"),
    (PcbKeyword::ModTextSize, "mod_text_size"),
    (PcbKeyword::ModTextWidth, "mod_text_width"),
    (PcbKeyword::Mode, "mode"),
    (PcbKeyword::Model, "model"),
    (PcbKeyword::Module, "module"),
    (PcbKeyword::Name, "name"),
    (PcbKeyword::Net, "net"),
    (PcbKeyword::NetClass, "net_class"),
    (PcbKeyword::NetName, "net_name"),
    (PcbKeyword::NetTiePadGroups, "net_tie_pad_groups"),
    (PcbKeyword::Nets, "nets"),
    (PcbKeyword::No, "no"),
    (PcbKeyword::NoConnects, "no_connects"),
    (PcbKeyword::None, "none"),
    (PcbKeyword::NotAllowed, "not_allowed"),
    (PcbKeyword::NpThruHole, "np_thru_hole"),
    (PcbKeyword::Offset, "offset"),
    (PcbKeyword::Opacity, "opacity"),
    (PcbKeyword::Options, "options"),
    (PcbKeyword::Orientation, "orientation"),
    (PcbKeyword::Orthogonal, "orthogonal"),
    (PcbKeyword::OtherLayersLineWidth, "other_layers_line_width"),
    (PcbKeyword::OtherLayersTextDims, "other_layers_text_dims"),
    (PcbKeyword::Outward, "outward"),
    (PcbKeyword::Oval, "oval"),
    (PcbKeyword::OverallHeight, "overall_height"),
    (PcbKeyword::OverrideValue, "override_value"),
    (PcbKeyword::Pad, "pad"),
    (PcbKeyword::Pads, "pads"),
    (PcbKeyword::PadDrill, "pad_drill"),
    (PcbKeyword::PadSize, "pad_size"),
    (PcbKeyword::PadToMaskClearance, "pad_to_mask_clearance"),
    (PcbKeyword::PadToPasteClearance, "pad_to_paste_clearance"),
    (PcbKeyword::PadToPasteClearanceRatio, "pad_to_paste_clearance_ratio"),
    (PcbKeyword::PadPropBga, "pad_prop_bga"),
    (PcbKeyword::PadPropFiducialLoc, "pad_prop_fiducial_loc"),
    (PcbKeyword::PadPropFiducialGlob, "pad_prop_fiducial_glob"),
    (PcbKeyword::PadPropCastellated, "pad_prop_castellated"),
    (PcbKeyword::PadPropTestpoint, "pad_prop_testpoint"),
    (PcbKeyword::PadPropHeatsink, "pad_prop_heatsink"),
    (PcbKeyword::PadPropMechanical, "pad_prop_mechanical"),
    (PcbKeyword::PadPropPressfit, "pad_prop_pressfit"),
    (PcbKeyword::Padstack, "padstack"),
    (PcbKeyword::Padvia, "padvia"),
    (PcbKeyword::PreferZoneConnections, "prefer_zone_connections"),
    (PcbKeyword::PrivateLayers, "private_layers"),
    (PcbKeyword::Property, "property"),
    (PcbKeyword::Page, "page"),
    (PcbKeyword::Paper, "paper"),
    (PcbKeyword::Path, "path"),
    (PcbKeyword::PcbTextSize, "pcb_text_size"),
    (PcbKeyword::PcbTextWidth, "pcb_text_width"),
    (PcbKeyword::Pcbplotparams, "pcbplotparams"),
    (PcbKeyword::Pinfunction, "pinfunction"),
    (PcbKeyword::Pintype, "pintype"),
    (PcbKeyword::Placed, "placed"),
    (PcbKeyword::Placement, "placement"),
    (PcbKeyword::Plus, "plus"),
    (PcbKeyword::Point, "point"),
    (PcbKeyword::Polygon, "polygon"),
    (PcbKeyword::Portrait, "portrait"),
    (PcbKeyword::PostMachining, "post_machining"),
    (PcbKeyword::FrontPostMachining, "front_post_machining"),
    (PcbKeyword::BackPostMachining, "back_post_machining"),
    (PcbKeyword::Precision, "precision"),
    (PcbKeyword::Prefix, "prefix"),
    (PcbKeyword::Primitives, "primitives"),
    (PcbKeyword::Priority, "priority"),
    (PcbKeyword::Pts, "pts"),
    (PcbKeyword::Radial, "radial"),
    (PcbKeyword::Radius, "radius"),
    (PcbKeyword::Rev, "rev"),
    (PcbKeyword::Rect, "rect"),
    (PcbKeyword::RectDelta, "rect_delta"),
    (PcbKeyword::Reference, "reference"),
    (PcbKeyword::RemoveUnusedLayers, "remove_unused_layers"),
    (PcbKeyword::RenderCache, "render_cache"),
    (PcbKeyword::ReverseHatch, "reverse_hatch"),
    (PcbKeyword::Right, "right"),
    (PcbKeyword::Rotate, "rotate"),
    (PcbKeyword::RotationAngle, "rotation_angle"),
    (PcbKeyword::Roundrect, "roundrect"),
    (PcbKeyword::RoundrectRratio, "roundrect_rratio"),
    (PcbKeyword::Rows, "rows"),
    (PcbKeyword::RowHeights, "row_heights"),
    (PcbKeyword::Scale, "scale"),
    (PcbKeyword::Segment, "segment"),
    (PcbKeyword::SegmentWidth, "segment_width"),
    (PcbKeyword::Separators, "separators"),
    (PcbKeyword::Setup, "setup"),
    (PcbKeyword::Shape, "shape"),
    (PcbKeyword::Sheetfile, "sheetfile"),
    (PcbKeyword::Sheetname, "sheetname"),
    (PcbKeyword::SilkLineWidth, "silk_line_width"),
    (PcbKeyword::SilkTextDims, "silk_text_dims"),
    (PcbKeyword::SimElectricalType, "sim_electrical_type"),
    (PcbKeyword::Sink, "sink"),
    (PcbKeyword::Size, "size"),
    (PcbKeyword::Smd, "smd"),
    (PcbKeyword::Smoothing, "smoothing"),
    (PcbKeyword::SolderMaskMargin, "solder_mask_margin"),
    (PcbKeyword::SolderMaskMinWidth, "solder_mask_min_width"),
    (PcbKeyword::SolderPasteMargin, "solder_paste_margin"),
    (PcbKeyword::SolderPasteMarginRatio, "solder_paste_margin_ratio"),
    (PcbKeyword::SolderPasteRatio, "solder_paste_ratio"),
    (PcbKeyword::Solid, "solid"),
    (PcbKeyword::Source, "source"),
    (PcbKeyword::Span, "span"),
    (PcbKeyword::SpecFrequency, "spec_frequency"),
    (PcbKeyword::Stackup, "stackup"),
    (PcbKeyword::Start, "start"),
    (PcbKeyword::StartAngle, "start_angle"),
    (PcbKeyword::StartEndOnly, "start_end_only"),
    (PcbKeyword::Status, "status"),
    (PcbKeyword::Stroke, "stroke"),
    (PcbKeyword::Style, "style"),
    (PcbKeyword::Suffix, "suffix"),
    (PcbKeyword::SuppressZeroes, "suppress_zeroes"),
    (PcbKeyword::Table, "table"),
    (PcbKeyword::TableCell, "table_cell"),
    (PcbKeyword::Tags, "tags"),
    (PcbKeyword::Target, "target"),
    (PcbKeyword::Text, "text"),
    (PcbKeyword::Title, "title"),
    (PcbKeyword::TitleBlock, "title_block"),
    (PcbKeyword::Teardrop, "teardrop"),
    (PcbKeyword::Teardrops, "teardrops"),
    (PcbKeyword::Tedit, "tedit"),
    (PcbKeyword::Tenting, "tenting"),
    (PcbKeyword::TertiaryDrill, "tertiary_drill"),
    (PcbKeyword::Covering, "covering"),
    (PcbKeyword::Plugging, "plugging"),
    (PcbKeyword::Filling, "filling"),
    (PcbKeyword::Capping, "capping"),
    (PcbKeyword::TextFrame, "text_frame"),
    (PcbKeyword::TextHeight, "text_height"),
    (PcbKeyword::TextPositionMode, "text_position_mode"),
    (PcbKeyword::ThermalWidth, "thermal_width"),
    (PcbKeyword::ThermalGap, "thermal_gap"),
    (PcbKeyword::ThermalBridgeAngle, "thermal_bridge_angle"),
    (PcbKeyword::ThermalBridgeWidth, "thermal_bridge_width"),
    (PcbKeyword::Thickness, "thickness"),
    (PcbKeyword::ThroughHole, "through_hole"),
    (PcbKeyword::ThroughHoleMin, "through_hole_min"),
    (PcbKeyword::Top, "top"),
    (PcbKeyword::TopLeft, "top_left"),
    (PcbKeyword::TopRight, "top_right"),
    (PcbKeyword::TraceWidth, "trace_width"),
    (PcbKeyword::Tracks, "tracks"),
    (PcbKeyword::TrackEnd, "track_end"),
    (PcbKeyword::TraceMin, "trace_min"),
    (PcbKeyword::TraceClearance, "trace_clearance"),
    (PcbKeyword::Trapezoid, "trapezoid"),
    (PcbKeyword::Thru, "thru"),
    (PcbKeyword::ThruHole, "thru_hole"),
    (PcbKeyword::ThruHoleOnly, "thru_hole_only"),
    (PcbKeyword::True, "true"),
    (PcbKeyword::Tstamp, "tstamp"),
    (PcbKeyword::Type, "type"),
    (PcbKeyword::Units, "units"),
    (PcbKeyword::Unit, "unit"),
    (PcbKeyword::Pins, "pins"),
    (PcbKeyword::Num, "num"),
    (PcbKeyword::UnitsFormat, "units_format"),
    (PcbKeyword::Unlocked, "unlocked"),
    (PcbKeyword::User, "user"),
    (PcbKeyword::UserDiffPair, "user_diff_pair"),
    (PcbKeyword::UserTraceWidth, "user_trace_width"),
    (PcbKeyword::UserVia, "user_via"),
    (PcbKeyword::Uuid, "uuid"),
    (PcbKeyword::UviaDia, "uvia_dia"),
    (PcbKeyword::UviaDrill, "uvia_drill"),
    (PcbKeyword::UviaMinDrill, "uvia_min_drill"),
    (PcbKeyword::UviaMinSize, "uvia_min_size"),
    (PcbKeyword::UviaSize, "uvia_size"),
    (PcbKeyword::UviasAllowed, "uvias_allowed"),
    (PcbKeyword::Value, "value"),
    (PcbKeyword::Variant, "variant"),
    (PcbKeyword::Variants, "variants"),
    (PcbKeyword::Version, "version"),
    (PcbKeyword::Via, "via"),
    (PcbKeyword::Vias, "vias"),
    (PcbKeyword::ViaDia, "via_dia"),
    (PcbKeyword::ViaDrill, "via_drill"),
    (PcbKeyword::ViaMinAnnulus, "via_min_annulus"),
    (PcbKeyword::ViaMinDrill, "via_min_drill"),
    (PcbKeyword::ViaMinSize, "via_min_size"),
    (PcbKeyword::ViaSize, "via_size"),
    (PcbKeyword::Virtual, "virtual"),
    (PcbKeyword::VisibleElements, "visible_elements"),
    (PcbKeyword::Width, "width"),
    (PcbKeyword::X, "x"),
    (PcbKeyword::Xy, "xy"),
    (PcbKeyword::Xyz, "xyz"),
    (PcbKeyword::Yes, "yes"),
    (PcbKeyword::Zone, "zone"),
    (PcbKeyword::Zone45Only, "zone_45_only"),
    (PcbKeyword::ZoneClearance, "zone_clearance"),
    (PcbKeyword::ZoneConnect, "zone_connect"),
    (PcbKeyword::ZoneLayerConnections, "zone_layer_connections"),
    (PcbKeyword::ZoneType, "zone_type"),
    (PcbKeyword::ZoneDefaults, "zone_defaults"),
    (PcbKeyword::Zones, "zones"),
    (PcbKeyword::Depth, "depth"),
    (PcbKeyword::NetChain, "net_chain"),
    (PcbKeyword::NetChains, "net_chains"),
    (PcbKeyword::TerminalPad, "terminal_pad"),
    (PcbKeyword::Thieving, "thieving"),
    (PcbKeyword::Dots, "dots"),
    (PcbKeyword::Squares, "squares"),
    (PcbKeyword::Gap, "gap"),
    (PcbKeyword::Stagger, "stagger"),
];

impl Keyword for PcbKeyword {
    fn from_token(tok: &str) -> Option<Self> {
        Some(match tok {
            "add_net" => PcbKeyword::AddNet,
            "addsublayer" => PcbKeyword::Addsublayer,
            "aligned" => PcbKeyword::Aligned,
            "allowed" => PcbKeyword::Allowed,
            "allow_missing_courtyard" => PcbKeyword::AllowMissingCourtyard,
            "allow_soldermask_bridges" => PcbKeyword::AllowSoldermaskBridges,
            "allow_soldermask_bridges_in_footprints" => PcbKeyword::AllowSoldermaskBridgesInFootprints,
            "allow_two_segments" => PcbKeyword::AllowTwoSegments,
            "anchor" => PcbKeyword::Anchor,
            "angle" => PcbKeyword::Angle,
            "arc" => PcbKeyword::Arc,
            "arc_segments" => PcbKeyword::ArcSegments,
            "area" => PcbKeyword::Area,
            "arrow1a" => PcbKeyword::Arrow1a,
            "arrow1b" => PcbKeyword::Arrow1b,
            "arrow2a" => PcbKeyword::Arrow2a,
            "arrow2b" => PcbKeyword::Arrow2b,
            "arrow_direction" => PcbKeyword::ArrowDirection,
            "arrow_length" => PcbKeyword::ArrowLength,
            "at" => PcbKeyword::At,
            "attr" => PcbKeyword::Attr,
            "autoplace_cost90" => PcbKeyword::AutoplaceCost90,
            "autoplace_cost180" => PcbKeyword::AutoplaceCost180,
            "aux_axis_origin" => PcbKeyword::AuxAxisOrigin,
            "backdrill" => PcbKeyword::Backdrill,
            "back" => PcbKeyword::Back,
            "barcode" => PcbKeyword::Barcode,
            "best_length_ratio" => PcbKeyword::BestLengthRatio,
            "best_width_ratio" => PcbKeyword::BestWidthRatio,
            "bevelled" => PcbKeyword::Bevelled,
            "blind" => PcbKeyword::Blind,
            "blind_buried_vias_allowed" => PcbKeyword::BlindBuriedViasAllowed,
            "board_only" => PcbKeyword::BoardOnly,
            "body_pcb_gap" => PcbKeyword::BodyPcbGap,
            "bold" => PcbKeyword::Bold,
            "border" => PcbKeyword::Border,
            "bottom" => PcbKeyword::Bottom,
            "bottom_left" => PcbKeyword::BottomLeft,
            "bottom_right" => PcbKeyword::BottomRight,
            "buried" => PcbKeyword::Buried,
            "castellated_pads" => PcbKeyword::CastellatedPads,
            "cells" => PcbKeyword::Cells,
            "center" => PcbKeyword::Center,
            "chamfer" => PcbKeyword::Chamfer,
            "chamfer_ratio" => PcbKeyword::ChamferRatio,
            "circle" => PcbKeyword::Circle,
            "class" => PcbKeyword::Class,
            "clearance" => PcbKeyword::Clearance,
            "clearance_min" => PcbKeyword::ClearanceMin,
            "color" => PcbKeyword::Color,
            "cols" => PcbKeyword::Cols,
            "column_count" => PcbKeyword::ColumnCount,
            "column_widths" => PcbKeyword::ColumnWidths,
            "comment" => PcbKeyword::Comment,
            "company" => PcbKeyword::Company,
            "component_class" => PcbKeyword::ComponentClass,
            "component_classes" => PcbKeyword::ComponentClasses,
            "connect" => PcbKeyword::Connect,
            "connect_pads" => PcbKeyword::ConnectPads,
            "constant" => PcbKeyword::Constant,
            "copperpour" => PcbKeyword::Copperpour,
            "copper_finish" => PcbKeyword::CopperFinish,
            "crossbar" => PcbKeyword::Crossbar,
            "cross_hatch" => PcbKeyword::CrossHatch,
            "curve_points" => PcbKeyword::CurvePoints,
            "curved_edges" => PcbKeyword::CurvedEdges,
            "custom" => PcbKeyword::Custom,
            "outline" => PcbKeyword::Outline,
            "convexhull" => PcbKeyword::Convexhull,
            "copper_line_width" => PcbKeyword::CopperLineWidth,
            "copper_text_dims" => PcbKeyword::CopperTextDims,
            "counterbore" => PcbKeyword::Counterbore,
            "countersink" => PcbKeyword::Countersink,
            "courtyard_line_width" => PcbKeyword::CourtyardLineWidth,
            "creepage" => PcbKeyword::Creepage,
            "data" => PcbKeyword::Data,
            "date" => PcbKeyword::Date,
            "defaults" => PcbKeyword::Defaults,
            "descr" => PcbKeyword::Descr,
            "description" => PcbKeyword::Description,
            "die_delay" => PcbKeyword::DieDelay,
            "die_length" => PcbKeyword::DieLength,
            "dielectric_constraints" => PcbKeyword::DielectricConstraints,
            "dielectric_model" => PcbKeyword::DielectricModel,
            "dimension" => PcbKeyword::Dimension,
            "diff_pair_width" => PcbKeyword::DiffPairWidth,
            "diff_pair_gap" => PcbKeyword::DiffPairGap,
            "dimension_precision" => PcbKeyword::DimensionPrecision,
            "dimension_units" => PcbKeyword::DimensionUnits,
            "djordjevic_sarkar" => PcbKeyword::DjordjevicSarkar,
            "dnp" => PcbKeyword::Dnp,
            "drawings" => PcbKeyword::Drawings,
            "drill" => PcbKeyword::Drill,
            "duplicate_pad_numbers_are_jumpers" => PcbKeyword::DuplicatePadNumbersAreJumpers,
            "ecc_level" => PcbKeyword::EccLevel,
            "edge" => PcbKeyword::Edge,
            "edge_clearance" => PcbKeyword::EdgeClearance,
            "edge_cuts_line_width" => PcbKeyword::EdgeCutsLineWidth,
            "edge_connector" => PcbKeyword::EdgeConnector,
            "edge_plating" => PcbKeyword::EdgePlating,
            "edge_width" => PcbKeyword::EdgeWidth,
            "effects" => PcbKeyword::Effects,
            "embedded_fonts" => PcbKeyword::EmbeddedFonts,
            "embedded_files" => PcbKeyword::EmbeddedFiles,
            "enabled" => PcbKeyword::Enabled,
            "end" => PcbKeyword::End,
            "end_angle" => PcbKeyword::EndAngle,
            "epsilon_r" => PcbKeyword::EpsilonR,
            "exclude_from_pos_files" => PcbKeyword::ExcludeFromPosFiles,
            "exclude_from_bom" => PcbKeyword::ExcludeFromBom,
            "extension_height" => PcbKeyword::ExtensionHeight,
            "extension_offset" => PcbKeyword::ExtensionOffset,
            "external" => PcbKeyword::External,
            "extruded" => PcbKeyword::Extruded,
            "fab_layers_line_width" => PcbKeyword::FabLayersLineWidth,
            "fab_layers_text_dims" => PcbKeyword::FabLayersTextDims,
            "face" => PcbKeyword::Face,
            "false" => PcbKeyword::False,
            "feature1" => PcbKeyword::Feature1,
            "feature2" => PcbKeyword::Feature2,
            "field" => PcbKeyword::Field,
            "fill" => PcbKeyword::Fill,
            "fill_segments" => PcbKeyword::FillSegments,
            "filled_polygon" => PcbKeyword::FilledPolygon,
            "filled_areas_thickness" => PcbKeyword::FilledAreasThickness,
            "fillet" => PcbKeyword::Fillet,
            "filter_ratio" => PcbKeyword::FilterRatio,
            "font" => PcbKeyword::Font,
            "format" => PcbKeyword::Format,
            "footprint" => PcbKeyword::Footprint,
            "footprints" => PcbKeyword::Footprints,
            "fp_arc" => PcbKeyword::FpArc,
            "fp_circle" => PcbKeyword::FpCircle,
            "fp_curve" => PcbKeyword::FpCurve,
            "fp_ellipse" => PcbKeyword::FpEllipse,
            "fp_ellipse_arc" => PcbKeyword::FpEllipseArc,
            "fp_line" => PcbKeyword::FpLine,
            "fp_poly" => PcbKeyword::FpPoly,
            "fp_rect" => PcbKeyword::FpRect,
            "fp_text" => PcbKeyword::FpText,
            "fp_text_box" => PcbKeyword::FpTextBox,
            "free" => PcbKeyword::Free,
            "front" => PcbKeyword::Front,
            "front_inner_back" => PcbKeyword::FrontInnerBack,
            "full" => PcbKeyword::Full,
            "general" => PcbKeyword::General,
            "generator" => PcbKeyword::Generator,
            "generator_version" => PcbKeyword::GeneratorVersion,
            "generated" => PcbKeyword::Generated,
            "grid_origin" => PcbKeyword::GridOrigin,
            "group" => PcbKeyword::Group,
            "gr_arc" => PcbKeyword::GrArc,
            "gr_bbox" => PcbKeyword::GrBbox,
            "gr_circle" => PcbKeyword::GrCircle,
            "gr_curve" => PcbKeyword::GrCurve,
            "gr_ellipse" => PcbKeyword::GrEllipse,
            "gr_ellipse_arc" => PcbKeyword::GrEllipseArc,
            "gr_line" => PcbKeyword::GrLine,
            "gr_poly" => PcbKeyword::GrPoly,
            "gr_rect" => PcbKeyword::GrRect,
            "gr_text" => PcbKeyword::GrText,
            "gr_text_box" => PcbKeyword::GrTextBox,
            "gr_vector" => PcbKeyword::GrVector,
            "hatch" => PcbKeyword::Hatch,
            "hatch_thickness" => PcbKeyword::HatchThickness,
            "hatch_gap" => PcbKeyword::HatchGap,
            "hatch_orientation" => PcbKeyword::HatchOrientation,
            "hatch_position" => PcbKeyword::HatchPosition,
            "hatch_smoothing_level" => PcbKeyword::HatchSmoothingLevel,
            "hatch_smoothing_value" => PcbKeyword::HatchSmoothingValue,
            "hatch_border_algorithm" => PcbKeyword::HatchBorderAlgorithm,
            "hatch_min_hole_area" => PcbKeyword::HatchMinHoleArea,
            "header" => PcbKeyword::Header,
            "height" => PcbKeyword::Height,
            "hide" => PcbKeyword::Hide,
            "hole_to_hole_min" => PcbKeyword::HoleToHoleMin,
            "host" => PcbKeyword::Host,
            "href" => PcbKeyword::Href,
            "id" => PcbKeyword::Id,
            "image" => PcbKeyword::Image,
            "inward" => PcbKeyword::Inward,
            "island" => PcbKeyword::Island,
            "island_removal_mode" => PcbKeyword::IslandRemovalMode,
            "island_area_min" => PcbKeyword::IslandAreaMin,
            "italic" => PcbKeyword::Italic,
            "jumper_pad_groups" => PcbKeyword::JumperPadGroups,
            "justify" => PcbKeyword::Justify,
            "keepout" => PcbKeyword::Keepout,
            "keep_end_layers" => PcbKeyword::KeepEndLayers,
            "keep_text_aligned" => PcbKeyword::KeepTextAligned,
            "keep_upright" => PcbKeyword::KeepUpright,
            "kicad_pcb" => PcbKeyword::KicadPcb,
            "knockout" => PcbKeyword::Knockout,
            "last_trace_width" => PcbKeyword::LastTraceWidth,
            "layer" => PcbKeyword::Layer,
            "layers" => PcbKeyword::Layers,
            "leader" => PcbKeyword::Leader,
            "leader_length" => PcbKeyword::LeaderLength,
            "left" => PcbKeyword::Left,
            "legacy_teardrops" => PcbKeyword::LegacyTeardrops,
            "lib_id" => PcbKeyword::LibId,
            "linear" => PcbKeyword::Linear,
            "line_spacing" => PcbKeyword::LineSpacing,
            "links" => PcbKeyword::Links,
            "locked" => PcbKeyword::Locked,
            "loss_tangent" => PcbKeyword::LossTangent,
            "major_radius" => PcbKeyword::MajorRadius,
            "margins" => PcbKeyword::Margins,
            "max_error" => PcbKeyword::MaxError,
            "max_length" => PcbKeyword::MaxLength,
            "max_width" => PcbKeyword::MaxWidth,
            "material" => PcbKeyword::Material,
            "members" => PcbKeyword::Members,
            "member" => PcbKeyword::Member,
            "micro" => PcbKeyword::Micro,
            "mid" => PcbKeyword::Mid,
            "minor_radius" => PcbKeyword::MinorRadius,
            "min_thickness" => PcbKeyword::MinThickness,
            "mirror" => PcbKeyword::Mirror,
            "mod_edge_width" => PcbKeyword::ModEdgeWidth,
            "mod_text_size" => PcbKeyword::ModTextSize,
            "mod_text_width" => PcbKeyword::ModTextWidth,
            "mode" => PcbKeyword::Mode,
            "model" => PcbKeyword::Model,
            "module" => PcbKeyword::Module,
            "name" => PcbKeyword::Name,
            "net" => PcbKeyword::Net,
            "net_class" => PcbKeyword::NetClass,
            "net_name" => PcbKeyword::NetName,
            "net_tie_pad_groups" => PcbKeyword::NetTiePadGroups,
            "nets" => PcbKeyword::Nets,
            "no" => PcbKeyword::No,
            "no_connects" => PcbKeyword::NoConnects,
            "none" => PcbKeyword::None,
            "not_allowed" => PcbKeyword::NotAllowed,
            "np_thru_hole" => PcbKeyword::NpThruHole,
            "offset" => PcbKeyword::Offset,
            "opacity" => PcbKeyword::Opacity,
            "options" => PcbKeyword::Options,
            "orientation" => PcbKeyword::Orientation,
            "orthogonal" => PcbKeyword::Orthogonal,
            "other_layers_line_width" => PcbKeyword::OtherLayersLineWidth,
            "other_layers_text_dims" => PcbKeyword::OtherLayersTextDims,
            "outward" => PcbKeyword::Outward,
            "oval" => PcbKeyword::Oval,
            "overall_height" => PcbKeyword::OverallHeight,
            "override_value" => PcbKeyword::OverrideValue,
            "pad" => PcbKeyword::Pad,
            "pads" => PcbKeyword::Pads,
            "pad_drill" => PcbKeyword::PadDrill,
            "pad_size" => PcbKeyword::PadSize,
            "pad_to_mask_clearance" => PcbKeyword::PadToMaskClearance,
            "pad_to_paste_clearance" => PcbKeyword::PadToPasteClearance,
            "pad_to_paste_clearance_ratio" => PcbKeyword::PadToPasteClearanceRatio,
            "pad_prop_bga" => PcbKeyword::PadPropBga,
            "pad_prop_fiducial_loc" => PcbKeyword::PadPropFiducialLoc,
            "pad_prop_fiducial_glob" => PcbKeyword::PadPropFiducialGlob,
            "pad_prop_castellated" => PcbKeyword::PadPropCastellated,
            "pad_prop_testpoint" => PcbKeyword::PadPropTestpoint,
            "pad_prop_heatsink" => PcbKeyword::PadPropHeatsink,
            "pad_prop_mechanical" => PcbKeyword::PadPropMechanical,
            "pad_prop_pressfit" => PcbKeyword::PadPropPressfit,
            "padstack" => PcbKeyword::Padstack,
            "padvia" => PcbKeyword::Padvia,
            "prefer_zone_connections" => PcbKeyword::PreferZoneConnections,
            "private_layers" => PcbKeyword::PrivateLayers,
            "property" => PcbKeyword::Property,
            "page" => PcbKeyword::Page,
            "paper" => PcbKeyword::Paper,
            "path" => PcbKeyword::Path,
            "pcb_text_size" => PcbKeyword::PcbTextSize,
            "pcb_text_width" => PcbKeyword::PcbTextWidth,
            "pcbplotparams" => PcbKeyword::Pcbplotparams,
            "pinfunction" => PcbKeyword::Pinfunction,
            "pintype" => PcbKeyword::Pintype,
            "placed" => PcbKeyword::Placed,
            "placement" => PcbKeyword::Placement,
            "plus" => PcbKeyword::Plus,
            "point" => PcbKeyword::Point,
            "polygon" => PcbKeyword::Polygon,
            "portrait" => PcbKeyword::Portrait,
            "post_machining" => PcbKeyword::PostMachining,
            "front_post_machining" => PcbKeyword::FrontPostMachining,
            "back_post_machining" => PcbKeyword::BackPostMachining,
            "precision" => PcbKeyword::Precision,
            "prefix" => PcbKeyword::Prefix,
            "primitives" => PcbKeyword::Primitives,
            "priority" => PcbKeyword::Priority,
            "pts" => PcbKeyword::Pts,
            "radial" => PcbKeyword::Radial,
            "radius" => PcbKeyword::Radius,
            "rev" => PcbKeyword::Rev,
            "rect" => PcbKeyword::Rect,
            "rect_delta" => PcbKeyword::RectDelta,
            "reference" => PcbKeyword::Reference,
            "remove_unused_layers" => PcbKeyword::RemoveUnusedLayers,
            "render_cache" => PcbKeyword::RenderCache,
            "reverse_hatch" => PcbKeyword::ReverseHatch,
            "right" => PcbKeyword::Right,
            "rotate" => PcbKeyword::Rotate,
            "rotation_angle" => PcbKeyword::RotationAngle,
            "roundrect" => PcbKeyword::Roundrect,
            "roundrect_rratio" => PcbKeyword::RoundrectRratio,
            "rows" => PcbKeyword::Rows,
            "row_heights" => PcbKeyword::RowHeights,
            "scale" => PcbKeyword::Scale,
            "segment" => PcbKeyword::Segment,
            "segment_width" => PcbKeyword::SegmentWidth,
            "separators" => PcbKeyword::Separators,
            "setup" => PcbKeyword::Setup,
            "shape" => PcbKeyword::Shape,
            "sheetfile" => PcbKeyword::Sheetfile,
            "sheetname" => PcbKeyword::Sheetname,
            "silk_line_width" => PcbKeyword::SilkLineWidth,
            "silk_text_dims" => PcbKeyword::SilkTextDims,
            "sim_electrical_type" => PcbKeyword::SimElectricalType,
            "sink" => PcbKeyword::Sink,
            "size" => PcbKeyword::Size,
            "smd" => PcbKeyword::Smd,
            "smoothing" => PcbKeyword::Smoothing,
            "solder_mask_margin" => PcbKeyword::SolderMaskMargin,
            "solder_mask_min_width" => PcbKeyword::SolderMaskMinWidth,
            "solder_paste_margin" => PcbKeyword::SolderPasteMargin,
            "solder_paste_margin_ratio" => PcbKeyword::SolderPasteMarginRatio,
            "solder_paste_ratio" => PcbKeyword::SolderPasteRatio,
            "solid" => PcbKeyword::Solid,
            "source" => PcbKeyword::Source,
            "span" => PcbKeyword::Span,
            "spec_frequency" => PcbKeyword::SpecFrequency,
            "stackup" => PcbKeyword::Stackup,
            "start" => PcbKeyword::Start,
            "start_angle" => PcbKeyword::StartAngle,
            "start_end_only" => PcbKeyword::StartEndOnly,
            "status" => PcbKeyword::Status,
            "stroke" => PcbKeyword::Stroke,
            "style" => PcbKeyword::Style,
            "suffix" => PcbKeyword::Suffix,
            "suppress_zeroes" => PcbKeyword::SuppressZeroes,
            "table" => PcbKeyword::Table,
            "table_cell" => PcbKeyword::TableCell,
            "tags" => PcbKeyword::Tags,
            "target" => PcbKeyword::Target,
            "text" => PcbKeyword::Text,
            "title" => PcbKeyword::Title,
            "title_block" => PcbKeyword::TitleBlock,
            "teardrop" => PcbKeyword::Teardrop,
            "teardrops" => PcbKeyword::Teardrops,
            "tedit" => PcbKeyword::Tedit,
            "tenting" => PcbKeyword::Tenting,
            "tertiary_drill" => PcbKeyword::TertiaryDrill,
            "covering" => PcbKeyword::Covering,
            "plugging" => PcbKeyword::Plugging,
            "filling" => PcbKeyword::Filling,
            "capping" => PcbKeyword::Capping,
            "text_frame" => PcbKeyword::TextFrame,
            "text_height" => PcbKeyword::TextHeight,
            "text_position_mode" => PcbKeyword::TextPositionMode,
            "thermal_width" => PcbKeyword::ThermalWidth,
            "thermal_gap" => PcbKeyword::ThermalGap,
            "thermal_bridge_angle" => PcbKeyword::ThermalBridgeAngle,
            "thermal_bridge_width" => PcbKeyword::ThermalBridgeWidth,
            "thickness" => PcbKeyword::Thickness,
            "through_hole" => PcbKeyword::ThroughHole,
            "through_hole_min" => PcbKeyword::ThroughHoleMin,
            "top" => PcbKeyword::Top,
            "top_left" => PcbKeyword::TopLeft,
            "top_right" => PcbKeyword::TopRight,
            "trace_width" => PcbKeyword::TraceWidth,
            "tracks" => PcbKeyword::Tracks,
            "track_end" => PcbKeyword::TrackEnd,
            "trace_min" => PcbKeyword::TraceMin,
            "trace_clearance" => PcbKeyword::TraceClearance,
            "trapezoid" => PcbKeyword::Trapezoid,
            "thru" => PcbKeyword::Thru,
            "thru_hole" => PcbKeyword::ThruHole,
            "thru_hole_only" => PcbKeyword::ThruHoleOnly,
            "true" => PcbKeyword::True,
            "tstamp" => PcbKeyword::Tstamp,
            "type" => PcbKeyword::Type,
            "units" => PcbKeyword::Units,
            "unit" => PcbKeyword::Unit,
            "pins" => PcbKeyword::Pins,
            "num" => PcbKeyword::Num,
            "units_format" => PcbKeyword::UnitsFormat,
            "unlocked" => PcbKeyword::Unlocked,
            "user" => PcbKeyword::User,
            "user_diff_pair" => PcbKeyword::UserDiffPair,
            "user_trace_width" => PcbKeyword::UserTraceWidth,
            "user_via" => PcbKeyword::UserVia,
            "uuid" => PcbKeyword::Uuid,
            "uvia_dia" => PcbKeyword::UviaDia,
            "uvia_drill" => PcbKeyword::UviaDrill,
            "uvia_min_drill" => PcbKeyword::UviaMinDrill,
            "uvia_min_size" => PcbKeyword::UviaMinSize,
            "uvia_size" => PcbKeyword::UviaSize,
            "uvias_allowed" => PcbKeyword::UviasAllowed,
            "value" => PcbKeyword::Value,
            "variant" => PcbKeyword::Variant,
            "variants" => PcbKeyword::Variants,
            "version" => PcbKeyword::Version,
            "via" => PcbKeyword::Via,
            "vias" => PcbKeyword::Vias,
            "via_dia" => PcbKeyword::ViaDia,
            "via_drill" => PcbKeyword::ViaDrill,
            "via_min_annulus" => PcbKeyword::ViaMinAnnulus,
            "via_min_drill" => PcbKeyword::ViaMinDrill,
            "via_min_size" => PcbKeyword::ViaMinSize,
            "via_size" => PcbKeyword::ViaSize,
            "virtual" => PcbKeyword::Virtual,
            "visible_elements" => PcbKeyword::VisibleElements,
            "width" => PcbKeyword::Width,
            "x" => PcbKeyword::X,
            "xy" => PcbKeyword::Xy,
            "xyz" => PcbKeyword::Xyz,
            "yes" => PcbKeyword::Yes,
            "zone" => PcbKeyword::Zone,
            "zone_45_only" => PcbKeyword::Zone45Only,
            "zone_clearance" => PcbKeyword::ZoneClearance,
            "zone_connect" => PcbKeyword::ZoneConnect,
            "zone_layer_connections" => PcbKeyword::ZoneLayerConnections,
            "zone_type" => PcbKeyword::ZoneType,
            "zone_defaults" => PcbKeyword::ZoneDefaults,
            "zones" => PcbKeyword::Zones,
            "depth" => PcbKeyword::Depth,
            "net_chain" => PcbKeyword::NetChain,
            "net_chains" => PcbKeyword::NetChains,
            "terminal_pad" => PcbKeyword::TerminalPad,
            "thieving" => PcbKeyword::Thieving,
            "dots" => PcbKeyword::Dots,
            "squares" => PcbKeyword::Squares,
            "gap" => PcbKeyword::Gap,
            "stagger" => PcbKeyword::Stagger,
            _ => return None,
        })
    }

    fn name(&self) -> &'static str {
        match self {
            PcbKeyword::AddNet => "add_net",
            PcbKeyword::Addsublayer => "addsublayer",
            PcbKeyword::Aligned => "aligned",
            PcbKeyword::Allowed => "allowed",
            PcbKeyword::AllowMissingCourtyard => "allow_missing_courtyard",
            PcbKeyword::AllowSoldermaskBridges => "allow_soldermask_bridges",
            PcbKeyword::AllowSoldermaskBridgesInFootprints => "allow_soldermask_bridges_in_footprints",
            PcbKeyword::AllowTwoSegments => "allow_two_segments",
            PcbKeyword::Anchor => "anchor",
            PcbKeyword::Angle => "angle",
            PcbKeyword::Arc => "arc",
            PcbKeyword::ArcSegments => "arc_segments",
            PcbKeyword::Area => "area",
            PcbKeyword::Arrow1a => "arrow1a",
            PcbKeyword::Arrow1b => "arrow1b",
            PcbKeyword::Arrow2a => "arrow2a",
            PcbKeyword::Arrow2b => "arrow2b",
            PcbKeyword::ArrowDirection => "arrow_direction",
            PcbKeyword::ArrowLength => "arrow_length",
            PcbKeyword::At => "at",
            PcbKeyword::Attr => "attr",
            PcbKeyword::AutoplaceCost90 => "autoplace_cost90",
            PcbKeyword::AutoplaceCost180 => "autoplace_cost180",
            PcbKeyword::AuxAxisOrigin => "aux_axis_origin",
            PcbKeyword::Backdrill => "backdrill",
            PcbKeyword::Back => "back",
            PcbKeyword::Barcode => "barcode",
            PcbKeyword::BestLengthRatio => "best_length_ratio",
            PcbKeyword::BestWidthRatio => "best_width_ratio",
            PcbKeyword::Bevelled => "bevelled",
            PcbKeyword::Blind => "blind",
            PcbKeyword::BlindBuriedViasAllowed => "blind_buried_vias_allowed",
            PcbKeyword::BoardOnly => "board_only",
            PcbKeyword::BodyPcbGap => "body_pcb_gap",
            PcbKeyword::Bold => "bold",
            PcbKeyword::Border => "border",
            PcbKeyword::Bottom => "bottom",
            PcbKeyword::BottomLeft => "bottom_left",
            PcbKeyword::BottomRight => "bottom_right",
            PcbKeyword::Buried => "buried",
            PcbKeyword::CastellatedPads => "castellated_pads",
            PcbKeyword::Cells => "cells",
            PcbKeyword::Center => "center",
            PcbKeyword::Chamfer => "chamfer",
            PcbKeyword::ChamferRatio => "chamfer_ratio",
            PcbKeyword::Circle => "circle",
            PcbKeyword::Class => "class",
            PcbKeyword::Clearance => "clearance",
            PcbKeyword::ClearanceMin => "clearance_min",
            PcbKeyword::Color => "color",
            PcbKeyword::Cols => "cols",
            PcbKeyword::ColumnCount => "column_count",
            PcbKeyword::ColumnWidths => "column_widths",
            PcbKeyword::Comment => "comment",
            PcbKeyword::Company => "company",
            PcbKeyword::ComponentClass => "component_class",
            PcbKeyword::ComponentClasses => "component_classes",
            PcbKeyword::Connect => "connect",
            PcbKeyword::ConnectPads => "connect_pads",
            PcbKeyword::Constant => "constant",
            PcbKeyword::Copperpour => "copperpour",
            PcbKeyword::CopperFinish => "copper_finish",
            PcbKeyword::Crossbar => "crossbar",
            PcbKeyword::CrossHatch => "cross_hatch",
            PcbKeyword::CurvePoints => "curve_points",
            PcbKeyword::CurvedEdges => "curved_edges",
            PcbKeyword::Custom => "custom",
            PcbKeyword::Outline => "outline",
            PcbKeyword::Convexhull => "convexhull",
            PcbKeyword::CopperLineWidth => "copper_line_width",
            PcbKeyword::CopperTextDims => "copper_text_dims",
            PcbKeyword::Counterbore => "counterbore",
            PcbKeyword::Countersink => "countersink",
            PcbKeyword::CourtyardLineWidth => "courtyard_line_width",
            PcbKeyword::Creepage => "creepage",
            PcbKeyword::Data => "data",
            PcbKeyword::Date => "date",
            PcbKeyword::Defaults => "defaults",
            PcbKeyword::Descr => "descr",
            PcbKeyword::Description => "description",
            PcbKeyword::DieDelay => "die_delay",
            PcbKeyword::DieLength => "die_length",
            PcbKeyword::DielectricConstraints => "dielectric_constraints",
            PcbKeyword::DielectricModel => "dielectric_model",
            PcbKeyword::Dimension => "dimension",
            PcbKeyword::DiffPairWidth => "diff_pair_width",
            PcbKeyword::DiffPairGap => "diff_pair_gap",
            PcbKeyword::DimensionPrecision => "dimension_precision",
            PcbKeyword::DimensionUnits => "dimension_units",
            PcbKeyword::DjordjevicSarkar => "djordjevic_sarkar",
            PcbKeyword::Dnp => "dnp",
            PcbKeyword::Drawings => "drawings",
            PcbKeyword::Drill => "drill",
            PcbKeyword::DuplicatePadNumbersAreJumpers => "duplicate_pad_numbers_are_jumpers",
            PcbKeyword::EccLevel => "ecc_level",
            PcbKeyword::Edge => "edge",
            PcbKeyword::EdgeClearance => "edge_clearance",
            PcbKeyword::EdgeCutsLineWidth => "edge_cuts_line_width",
            PcbKeyword::EdgeConnector => "edge_connector",
            PcbKeyword::EdgePlating => "edge_plating",
            PcbKeyword::EdgeWidth => "edge_width",
            PcbKeyword::Effects => "effects",
            PcbKeyword::EmbeddedFonts => "embedded_fonts",
            PcbKeyword::EmbeddedFiles => "embedded_files",
            PcbKeyword::Enabled => "enabled",
            PcbKeyword::End => "end",
            PcbKeyword::EndAngle => "end_angle",
            PcbKeyword::EpsilonR => "epsilon_r",
            PcbKeyword::ExcludeFromPosFiles => "exclude_from_pos_files",
            PcbKeyword::ExcludeFromBom => "exclude_from_bom",
            PcbKeyword::ExtensionHeight => "extension_height",
            PcbKeyword::ExtensionOffset => "extension_offset",
            PcbKeyword::External => "external",
            PcbKeyword::Extruded => "extruded",
            PcbKeyword::FabLayersLineWidth => "fab_layers_line_width",
            PcbKeyword::FabLayersTextDims => "fab_layers_text_dims",
            PcbKeyword::Face => "face",
            PcbKeyword::False => "false",
            PcbKeyword::Feature1 => "feature1",
            PcbKeyword::Feature2 => "feature2",
            PcbKeyword::Field => "field",
            PcbKeyword::Fill => "fill",
            PcbKeyword::FillSegments => "fill_segments",
            PcbKeyword::FilledPolygon => "filled_polygon",
            PcbKeyword::FilledAreasThickness => "filled_areas_thickness",
            PcbKeyword::Fillet => "fillet",
            PcbKeyword::FilterRatio => "filter_ratio",
            PcbKeyword::Font => "font",
            PcbKeyword::Format => "format",
            PcbKeyword::Footprint => "footprint",
            PcbKeyword::Footprints => "footprints",
            PcbKeyword::FpArc => "fp_arc",
            PcbKeyword::FpCircle => "fp_circle",
            PcbKeyword::FpCurve => "fp_curve",
            PcbKeyword::FpEllipse => "fp_ellipse",
            PcbKeyword::FpEllipseArc => "fp_ellipse_arc",
            PcbKeyword::FpLine => "fp_line",
            PcbKeyword::FpPoly => "fp_poly",
            PcbKeyword::FpRect => "fp_rect",
            PcbKeyword::FpText => "fp_text",
            PcbKeyword::FpTextBox => "fp_text_box",
            PcbKeyword::Free => "free",
            PcbKeyword::Front => "front",
            PcbKeyword::FrontInnerBack => "front_inner_back",
            PcbKeyword::Full => "full",
            PcbKeyword::General => "general",
            PcbKeyword::Generator => "generator",
            PcbKeyword::GeneratorVersion => "generator_version",
            PcbKeyword::Generated => "generated",
            PcbKeyword::GridOrigin => "grid_origin",
            PcbKeyword::Group => "group",
            PcbKeyword::GrArc => "gr_arc",
            PcbKeyword::GrBbox => "gr_bbox",
            PcbKeyword::GrCircle => "gr_circle",
            PcbKeyword::GrCurve => "gr_curve",
            PcbKeyword::GrEllipse => "gr_ellipse",
            PcbKeyword::GrEllipseArc => "gr_ellipse_arc",
            PcbKeyword::GrLine => "gr_line",
            PcbKeyword::GrPoly => "gr_poly",
            PcbKeyword::GrRect => "gr_rect",
            PcbKeyword::GrText => "gr_text",
            PcbKeyword::GrTextBox => "gr_text_box",
            PcbKeyword::GrVector => "gr_vector",
            PcbKeyword::Hatch => "hatch",
            PcbKeyword::HatchThickness => "hatch_thickness",
            PcbKeyword::HatchGap => "hatch_gap",
            PcbKeyword::HatchOrientation => "hatch_orientation",
            PcbKeyword::HatchPosition => "hatch_position",
            PcbKeyword::HatchSmoothingLevel => "hatch_smoothing_level",
            PcbKeyword::HatchSmoothingValue => "hatch_smoothing_value",
            PcbKeyword::HatchBorderAlgorithm => "hatch_border_algorithm",
            PcbKeyword::HatchMinHoleArea => "hatch_min_hole_area",
            PcbKeyword::Header => "header",
            PcbKeyword::Height => "height",
            PcbKeyword::Hide => "hide",
            PcbKeyword::HoleToHoleMin => "hole_to_hole_min",
            PcbKeyword::Host => "host",
            PcbKeyword::Href => "href",
            PcbKeyword::Id => "id",
            PcbKeyword::Image => "image",
            PcbKeyword::Inward => "inward",
            PcbKeyword::Island => "island",
            PcbKeyword::IslandRemovalMode => "island_removal_mode",
            PcbKeyword::IslandAreaMin => "island_area_min",
            PcbKeyword::Italic => "italic",
            PcbKeyword::JumperPadGroups => "jumper_pad_groups",
            PcbKeyword::Justify => "justify",
            PcbKeyword::Keepout => "keepout",
            PcbKeyword::KeepEndLayers => "keep_end_layers",
            PcbKeyword::KeepTextAligned => "keep_text_aligned",
            PcbKeyword::KeepUpright => "keep_upright",
            PcbKeyword::KicadPcb => "kicad_pcb",
            PcbKeyword::Knockout => "knockout",
            PcbKeyword::LastTraceWidth => "last_trace_width",
            PcbKeyword::Layer => "layer",
            PcbKeyword::Layers => "layers",
            PcbKeyword::Leader => "leader",
            PcbKeyword::LeaderLength => "leader_length",
            PcbKeyword::Left => "left",
            PcbKeyword::LegacyTeardrops => "legacy_teardrops",
            PcbKeyword::LibId => "lib_id",
            PcbKeyword::Linear => "linear",
            PcbKeyword::LineSpacing => "line_spacing",
            PcbKeyword::Links => "links",
            PcbKeyword::Locked => "locked",
            PcbKeyword::LossTangent => "loss_tangent",
            PcbKeyword::MajorRadius => "major_radius",
            PcbKeyword::Margins => "margins",
            PcbKeyword::MaxError => "max_error",
            PcbKeyword::MaxLength => "max_length",
            PcbKeyword::MaxWidth => "max_width",
            PcbKeyword::Material => "material",
            PcbKeyword::Members => "members",
            PcbKeyword::Member => "member",
            PcbKeyword::Micro => "micro",
            PcbKeyword::Mid => "mid",
            PcbKeyword::MinorRadius => "minor_radius",
            PcbKeyword::MinThickness => "min_thickness",
            PcbKeyword::Mirror => "mirror",
            PcbKeyword::ModEdgeWidth => "mod_edge_width",
            PcbKeyword::ModTextSize => "mod_text_size",
            PcbKeyword::ModTextWidth => "mod_text_width",
            PcbKeyword::Mode => "mode",
            PcbKeyword::Model => "model",
            PcbKeyword::Module => "module",
            PcbKeyword::Name => "name",
            PcbKeyword::Net => "net",
            PcbKeyword::NetClass => "net_class",
            PcbKeyword::NetName => "net_name",
            PcbKeyword::NetTiePadGroups => "net_tie_pad_groups",
            PcbKeyword::Nets => "nets",
            PcbKeyword::No => "no",
            PcbKeyword::NoConnects => "no_connects",
            PcbKeyword::None => "none",
            PcbKeyword::NotAllowed => "not_allowed",
            PcbKeyword::NpThruHole => "np_thru_hole",
            PcbKeyword::Offset => "offset",
            PcbKeyword::Opacity => "opacity",
            PcbKeyword::Options => "options",
            PcbKeyword::Orientation => "orientation",
            PcbKeyword::Orthogonal => "orthogonal",
            PcbKeyword::OtherLayersLineWidth => "other_layers_line_width",
            PcbKeyword::OtherLayersTextDims => "other_layers_text_dims",
            PcbKeyword::Outward => "outward",
            PcbKeyword::Oval => "oval",
            PcbKeyword::OverallHeight => "overall_height",
            PcbKeyword::OverrideValue => "override_value",
            PcbKeyword::Pad => "pad",
            PcbKeyword::Pads => "pads",
            PcbKeyword::PadDrill => "pad_drill",
            PcbKeyword::PadSize => "pad_size",
            PcbKeyword::PadToMaskClearance => "pad_to_mask_clearance",
            PcbKeyword::PadToPasteClearance => "pad_to_paste_clearance",
            PcbKeyword::PadToPasteClearanceRatio => "pad_to_paste_clearance_ratio",
            PcbKeyword::PadPropBga => "pad_prop_bga",
            PcbKeyword::PadPropFiducialLoc => "pad_prop_fiducial_loc",
            PcbKeyword::PadPropFiducialGlob => "pad_prop_fiducial_glob",
            PcbKeyword::PadPropCastellated => "pad_prop_castellated",
            PcbKeyword::PadPropTestpoint => "pad_prop_testpoint",
            PcbKeyword::PadPropHeatsink => "pad_prop_heatsink",
            PcbKeyword::PadPropMechanical => "pad_prop_mechanical",
            PcbKeyword::PadPropPressfit => "pad_prop_pressfit",
            PcbKeyword::Padstack => "padstack",
            PcbKeyword::Padvia => "padvia",
            PcbKeyword::PreferZoneConnections => "prefer_zone_connections",
            PcbKeyword::PrivateLayers => "private_layers",
            PcbKeyword::Property => "property",
            PcbKeyword::Page => "page",
            PcbKeyword::Paper => "paper",
            PcbKeyword::Path => "path",
            PcbKeyword::PcbTextSize => "pcb_text_size",
            PcbKeyword::PcbTextWidth => "pcb_text_width",
            PcbKeyword::Pcbplotparams => "pcbplotparams",
            PcbKeyword::Pinfunction => "pinfunction",
            PcbKeyword::Pintype => "pintype",
            PcbKeyword::Placed => "placed",
            PcbKeyword::Placement => "placement",
            PcbKeyword::Plus => "plus",
            PcbKeyword::Point => "point",
            PcbKeyword::Polygon => "polygon",
            PcbKeyword::Portrait => "portrait",
            PcbKeyword::PostMachining => "post_machining",
            PcbKeyword::FrontPostMachining => "front_post_machining",
            PcbKeyword::BackPostMachining => "back_post_machining",
            PcbKeyword::Precision => "precision",
            PcbKeyword::Prefix => "prefix",
            PcbKeyword::Primitives => "primitives",
            PcbKeyword::Priority => "priority",
            PcbKeyword::Pts => "pts",
            PcbKeyword::Radial => "radial",
            PcbKeyword::Radius => "radius",
            PcbKeyword::Rev => "rev",
            PcbKeyword::Rect => "rect",
            PcbKeyword::RectDelta => "rect_delta",
            PcbKeyword::Reference => "reference",
            PcbKeyword::RemoveUnusedLayers => "remove_unused_layers",
            PcbKeyword::RenderCache => "render_cache",
            PcbKeyword::ReverseHatch => "reverse_hatch",
            PcbKeyword::Right => "right",
            PcbKeyword::Rotate => "rotate",
            PcbKeyword::RotationAngle => "rotation_angle",
            PcbKeyword::Roundrect => "roundrect",
            PcbKeyword::RoundrectRratio => "roundrect_rratio",
            PcbKeyword::Rows => "rows",
            PcbKeyword::RowHeights => "row_heights",
            PcbKeyword::Scale => "scale",
            PcbKeyword::Segment => "segment",
            PcbKeyword::SegmentWidth => "segment_width",
            PcbKeyword::Separators => "separators",
            PcbKeyword::Setup => "setup",
            PcbKeyword::Shape => "shape",
            PcbKeyword::Sheetfile => "sheetfile",
            PcbKeyword::Sheetname => "sheetname",
            PcbKeyword::SilkLineWidth => "silk_line_width",
            PcbKeyword::SilkTextDims => "silk_text_dims",
            PcbKeyword::SimElectricalType => "sim_electrical_type",
            PcbKeyword::Sink => "sink",
            PcbKeyword::Size => "size",
            PcbKeyword::Smd => "smd",
            PcbKeyword::Smoothing => "smoothing",
            PcbKeyword::SolderMaskMargin => "solder_mask_margin",
            PcbKeyword::SolderMaskMinWidth => "solder_mask_min_width",
            PcbKeyword::SolderPasteMargin => "solder_paste_margin",
            PcbKeyword::SolderPasteMarginRatio => "solder_paste_margin_ratio",
            PcbKeyword::SolderPasteRatio => "solder_paste_ratio",
            PcbKeyword::Solid => "solid",
            PcbKeyword::Source => "source",
            PcbKeyword::Span => "span",
            PcbKeyword::SpecFrequency => "spec_frequency",
            PcbKeyword::Stackup => "stackup",
            PcbKeyword::Start => "start",
            PcbKeyword::StartAngle => "start_angle",
            PcbKeyword::StartEndOnly => "start_end_only",
            PcbKeyword::Status => "status",
            PcbKeyword::Stroke => "stroke",
            PcbKeyword::Style => "style",
            PcbKeyword::Suffix => "suffix",
            PcbKeyword::SuppressZeroes => "suppress_zeroes",
            PcbKeyword::Table => "table",
            PcbKeyword::TableCell => "table_cell",
            PcbKeyword::Tags => "tags",
            PcbKeyword::Target => "target",
            PcbKeyword::Text => "text",
            PcbKeyword::Title => "title",
            PcbKeyword::TitleBlock => "title_block",
            PcbKeyword::Teardrop => "teardrop",
            PcbKeyword::Teardrops => "teardrops",
            PcbKeyword::Tedit => "tedit",
            PcbKeyword::Tenting => "tenting",
            PcbKeyword::TertiaryDrill => "tertiary_drill",
            PcbKeyword::Covering => "covering",
            PcbKeyword::Plugging => "plugging",
            PcbKeyword::Filling => "filling",
            PcbKeyword::Capping => "capping",
            PcbKeyword::TextFrame => "text_frame",
            PcbKeyword::TextHeight => "text_height",
            PcbKeyword::TextPositionMode => "text_position_mode",
            PcbKeyword::ThermalWidth => "thermal_width",
            PcbKeyword::ThermalGap => "thermal_gap",
            PcbKeyword::ThermalBridgeAngle => "thermal_bridge_angle",
            PcbKeyword::ThermalBridgeWidth => "thermal_bridge_width",
            PcbKeyword::Thickness => "thickness",
            PcbKeyword::ThroughHole => "through_hole",
            PcbKeyword::ThroughHoleMin => "through_hole_min",
            PcbKeyword::Top => "top",
            PcbKeyword::TopLeft => "top_left",
            PcbKeyword::TopRight => "top_right",
            PcbKeyword::TraceWidth => "trace_width",
            PcbKeyword::Tracks => "tracks",
            PcbKeyword::TrackEnd => "track_end",
            PcbKeyword::TraceMin => "trace_min",
            PcbKeyword::TraceClearance => "trace_clearance",
            PcbKeyword::Trapezoid => "trapezoid",
            PcbKeyword::Thru => "thru",
            PcbKeyword::ThruHole => "thru_hole",
            PcbKeyword::ThruHoleOnly => "thru_hole_only",
            PcbKeyword::True => "true",
            PcbKeyword::Tstamp => "tstamp",
            PcbKeyword::Type => "type",
            PcbKeyword::Units => "units",
            PcbKeyword::Unit => "unit",
            PcbKeyword::Pins => "pins",
            PcbKeyword::Num => "num",
            PcbKeyword::UnitsFormat => "units_format",
            PcbKeyword::Unlocked => "unlocked",
            PcbKeyword::User => "user",
            PcbKeyword::UserDiffPair => "user_diff_pair",
            PcbKeyword::UserTraceWidth => "user_trace_width",
            PcbKeyword::UserVia => "user_via",
            PcbKeyword::Uuid => "uuid",
            PcbKeyword::UviaDia => "uvia_dia",
            PcbKeyword::UviaDrill => "uvia_drill",
            PcbKeyword::UviaMinDrill => "uvia_min_drill",
            PcbKeyword::UviaMinSize => "uvia_min_size",
            PcbKeyword::UviaSize => "uvia_size",
            PcbKeyword::UviasAllowed => "uvias_allowed",
            PcbKeyword::Value => "value",
            PcbKeyword::Variant => "variant",
            PcbKeyword::Variants => "variants",
            PcbKeyword::Version => "version",
            PcbKeyword::Via => "via",
            PcbKeyword::Vias => "vias",
            PcbKeyword::ViaDia => "via_dia",
            PcbKeyword::ViaDrill => "via_drill",
            PcbKeyword::ViaMinAnnulus => "via_min_annulus",
            PcbKeyword::ViaMinDrill => "via_min_drill",
            PcbKeyword::ViaMinSize => "via_min_size",
            PcbKeyword::ViaSize => "via_size",
            PcbKeyword::Virtual => "virtual",
            PcbKeyword::VisibleElements => "visible_elements",
            PcbKeyword::Width => "width",
            PcbKeyword::X => "x",
            PcbKeyword::Xy => "xy",
            PcbKeyword::Xyz => "xyz",
            PcbKeyword::Yes => "yes",
            PcbKeyword::Zone => "zone",
            PcbKeyword::Zone45Only => "zone_45_only",
            PcbKeyword::ZoneClearance => "zone_clearance",
            PcbKeyword::ZoneConnect => "zone_connect",
            PcbKeyword::ZoneLayerConnections => "zone_layer_connections",
            PcbKeyword::ZoneType => "zone_type",
            PcbKeyword::ZoneDefaults => "zone_defaults",
            PcbKeyword::Zones => "zones",
            PcbKeyword::Depth => "depth",
            PcbKeyword::NetChain => "net_chain",
            PcbKeyword::NetChains => "net_chains",
            PcbKeyword::TerminalPad => "terminal_pad",
            PcbKeyword::Thieving => "thieving",
            PcbKeyword::Dots => "dots",
            PcbKeyword::Squares => "squares",
            PcbKeyword::Gap => "gap",
            PcbKeyword::Stagger => "stagger",
        }
    }
}
