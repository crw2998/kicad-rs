//! Port of `drc_item.cpp`/`.h`: the `PCB_DRC_CODE` (`DRCE_*`) violation
//! codes, their human-readable titles and settings keys, and the [`DrcItem`]
//! (`DRC_ITEM` / `RC_ITEM`) violation record.
//!
//! The static `DRC_ITEM` prototypes of the C++ become the [`DRCE_TABLE`] of
//! `(code, title, settings_key)` triples. [`DrcItemKind::create`] and
//! [`DrcItemKind::from_settings_key`] reproduce `DRC_ITEM::Create()`.

/// `PCB_DRC_CODE`. Discriminants match the C++ enum (`DRCE_FIRST = 1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(non_camel_case_types)]
#[repr(i32)]
pub enum DrcCode {
    UnconnectedItems = 1,
    ShortingItems,
    AllowedItems,
    TextOnEdgecuts,
    Clearance,
    Creepage,
    TracksCrossing,
    EdgeClearance,
    ZonesIntersect,
    IsolatedCopper,
    StarvedThermal,
    DanglingVia,
    DanglingTrack,
    DrilledHolesTooClose,
    DrilledHolesColocated,
    HoleClearance,
    TrackWidth,
    TrackAngle,
    TrackSegmentLength,
    AnnularWidth,
    ConnectionWidth,
    DrillOutOfRange,
    ViaDiameter,
    Padstack,
    PadstackInvalid,
    MicroviaDrillOutOfRange,
    OverlappingFootprints,
    MissingCourtyard,
    MalformedCourtyard,
    PthInCourtyard,
    NpthInCourtyard,
    DisabledLayerItem,
    InvalidOutline,
    MissingFootprint,
    DuplicateFootprint,
    ExtraFootprint,
    NetConflict,
    SchematicParity,
    FootprintFilters,
    FootprintTypeMismatch,
    LibFootprintIssues,
    LibFootprintMismatch,
    PadThWithNoHole,
    Footprint,
    UnresolvedVariable,
    AssertionFailure,
    GenericWarning,
    GenericError,
    CopperSliver,
    SoldermaskBridge,
    SilkMaskClearance,
    SilkEdgeClearance,
    SilkClearance,
    TextHeight,
    TextThickness,
    LengthOutOfRange,
    NetChainStubTooLong,
    NetChainReturnPathBreak,
    SkewOutOfRange,
    ViaCountOutOfRange,
    DiffPairGapOutOfRange,
    DiffPairUncoupledLengthTooLong,
    MirroredTextOnFrontLayer,
    NonmirroredTextOnBackLayer,
    MissingTuningProfile,
    TuningProfileImplicitRules,
    TrackOnPostMachinedLayer,
    TrackNotCenteredOnVia,
    SchematicFieldsParity,
}

/// `(code, error_title, settings_key)` — taken verbatim from `drc_item.cpp`'s
/// static `DRC_ITEM` definitions.
pub const DRCE_TABLE: &[(DrcCode, &str, &str)] = &[
    (DrcCode::UnconnectedItems, "Missing connection between items", "unconnected_items"),
    (DrcCode::ShortingItems, "Items shorting two nets", "shorting_items"),
    (DrcCode::AllowedItems, "Items not allowed", "items_not_allowed"),
    (DrcCode::TextOnEdgecuts, "Text or graphic on Edge.Cuts layer", "text_on_edge_cuts"),
    (DrcCode::Clearance, "Clearance violation", "clearance"),
    (DrcCode::Creepage, "Creepage violation", "creepage"),
    (DrcCode::TracksCrossing, "Tracks crossing", "tracks_crossing"),
    (DrcCode::EdgeClearance, "Board edge clearance violation", "copper_edge_clearance"),
    (DrcCode::ZonesIntersect, "Copper zones intersect", "zones_intersect"),
    (DrcCode::IsolatedCopper, "Isolated copper fill", "isolated_copper"),
    (DrcCode::StarvedThermal, "Thermal relief connection to zone incomplete", "starved_thermal"),
    (DrcCode::DanglingVia, "Via is not connected or connected on only one layer", "via_dangling"),
    (DrcCode::DanglingTrack, "Track has unconnected end", "track_dangling"),
    (DrcCode::HoleClearance, "Hole clearance violation", "hole_clearance"),
    (DrcCode::DrilledHolesTooClose, "Drilled hole too close to other hole", "hole_to_hole"),
    (DrcCode::DrilledHolesColocated, "Drilled holes co-located", "holes_co_located"),
    (DrcCode::ConnectionWidth, "Copper connection too narrow", "connection_width"),
    (DrcCode::TrackWidth, "Track width", "track_width"),
    (DrcCode::TrackAngle, "Track angle", "track_angle"),
    (DrcCode::TrackSegmentLength, "Track segment length", "track_segment_length"),
    (DrcCode::AnnularWidth, "Annular width", "annular_width"),
    (DrcCode::DrillOutOfRange, "Hole size out of range", "drill_out_of_range"),
    (DrcCode::ViaDiameter, "Via diameter", "via_diameter"),
    (DrcCode::Padstack, "Padstack is questionable", "padstack"),
    (DrcCode::PadstackInvalid, "Padstack is not valid", "padstack_invalid"),
    (DrcCode::MicroviaDrillOutOfRange, "Micro via hole size out of range", "microvia_drill_out_of_range"),
    (DrcCode::OverlappingFootprints, "Courtyards overlap", "courtyards_overlap"),
    (DrcCode::MissingCourtyard, "Footprint has no courtyard defined", "missing_courtyard"),
    (DrcCode::MalformedCourtyard, "Footprint has malformed courtyard", "malformed_courtyard"),
    (DrcCode::PthInCourtyard, "PTH inside courtyard", "pth_inside_courtyard"),
    (DrcCode::NpthInCourtyard, "NPTH inside courtyard", "npth_inside_courtyard"),
    (DrcCode::DisabledLayerItem, "Item on a disabled copper layer", "item_on_disabled_layer"),
    (DrcCode::InvalidOutline, "Board has malformed outline", "invalid_outline"),
    (DrcCode::DuplicateFootprint, "Duplicate footprints", "duplicate_footprints"),
    (DrcCode::MissingFootprint, "Missing footprint", "missing_footprint"),
    (DrcCode::ExtraFootprint, "Extra footprint", "extra_footprint"),
    (DrcCode::NetConflict, "Pad net doesn't match schematic", "net_conflict"),
    (DrcCode::SchematicParity, "Footprint attributes don't match symbol", "footprint_symbol_mismatch"),
    (DrcCode::FootprintFilters, "Footprint doesn't match symbol's footprint filters", "footprint_filters_mismatch"),
    (DrcCode::SchematicFieldsParity, "Footprint field does not match symbol field", "footprint_symbol_field_mismatch"),
    (DrcCode::LibFootprintIssues, "Footprint not found in libraries", "lib_footprint_issues"),
    (DrcCode::LibFootprintMismatch, "Footprint doesn't match copy in library", "lib_footprint_mismatch"),
    (DrcCode::UnresolvedVariable, "Unresolved text variable", "unresolved_variable"),
    (DrcCode::AssertionFailure, "Assertion failure", "assertion_failure"),
    (DrcCode::GenericWarning, "Warning", "generic_warning"),
    (DrcCode::GenericError, "Error", "generic_error"),
    (DrcCode::CopperSliver, "Copper sliver", "copper_sliver"),
    (DrcCode::SoldermaskBridge, "Solder mask aperture bridges items with different nets", "solder_mask_bridge"),
    (DrcCode::SilkMaskClearance, "Silkscreen clipped by solder mask", "silk_over_copper"),
    (DrcCode::SilkEdgeClearance, "Silkscreen clipped by board edge", "silk_edge_clearance"),
    (DrcCode::SilkClearance, "Silkscreen clearance", "silk_overlap"),
    (DrcCode::TextHeight, "Text height out of range", "text_height"),
    (DrcCode::TextThickness, "Text thickness out of range", "text_thickness"),
    (DrcCode::LengthOutOfRange, "Track length out of range", "length_out_of_range"),
    (DrcCode::NetChainStubTooLong, "Net chain stub length out of range", "net_chain_stub_length"),
    (DrcCode::NetChainReturnPathBreak, "Net chain routed without continuous copper on the required reference layer", "net_chain_return_path"),
    (DrcCode::SkewOutOfRange, "Skew between tracks out of range", "skew_out_of_range"),
    (DrcCode::ViaCountOutOfRange, "Too many or too few vias on a connection", "too_many_vias"),
    (DrcCode::DiffPairGapOutOfRange, "Differential pair gap out of range", "diff_pair_gap_out_of_range"),
    (DrcCode::DiffPairUncoupledLengthTooLong, "Differential uncoupled length too long", "diff_pair_uncoupled_length_too_long"),
    (DrcCode::Footprint, "Footprint is not valid", "footprint"),
    (DrcCode::FootprintTypeMismatch, "Footprint component type doesn't match footprint pads", "footprint_type_mismatch"),
    (DrcCode::PadThWithNoHole, "Through hole pad has no hole", "through_hole_pad_without_hole"),
    (DrcCode::MirroredTextOnFrontLayer, "Mirrored text on front layer", "mirrored_text_on_front_layer"),
    (DrcCode::NonmirroredTextOnBackLayer, "Non-Mirrored text on back layer", "nonmirrored_text_on_back_layer"),
    (DrcCode::MissingTuningProfile, "Missing tuning profile", "missing_tuning_profile"),
    (DrcCode::TuningProfileImplicitRules, "Tuning profile track geometries", "tuning_profile_track_geometries"),
    (DrcCode::TrackOnPostMachinedLayer, "Track connected to post-machined or backdrilled layer", "track_on_post_machined_layer"),
    (DrcCode::TrackNotCenteredOnVia, "Track endpoint not centered on via", "track_not_centered_on_via"),
];

impl DrcCode {
    /// `DRC_ITEM::Create( int )` — title and settings key for the code.
    pub fn info(self) -> Option<(&'static str, &'static str)> {
        DRCE_TABLE.iter().find(|(c, _, _)| *c == self).map(|(_, t, k)| (*t, *k))
    }

    /// The error title (`GetErrorMessage`).
    pub fn title(self) -> &'static str {
        self.info().map(|(t, _)| t).unwrap_or("")
    }

    /// The settings key (`GetSettingsKey`).
    pub fn settings_key(self) -> &'static str {
        self.info().map(|(_, k)| k).unwrap_or("")
    }

    /// `DRC_ITEM::Create( const wxString& aErrorKey )`.
    pub fn from_settings_key(key: &str) -> Option<DrcCode> {
        DRCE_TABLE.iter().find(|(_, _, k)| *k == key).map(|(c, _, _)| *c)
    }
}

/// A constructed DRC violation record (`DRC_ITEM`). Holds the affected item
/// UUIDs and the violating rule name; the report writer pairs it with item
/// positions from the board's item map.
#[derive(Debug, Clone)]
pub struct DrcItem {
    pub code: DrcCode,
    /// Custom error message override (empty → use the code title).
    pub error_message: String,
    /// Affected item UUIDs (`m_ids`): main, aux, aux2, aux3.
    pub ids: Vec<String>,
    /// `m_violatingRule->m_Name`, or empty for a local override.
    pub violating_rule: Option<String>,
}

impl DrcItem {
    /// `DRC_ITEM::Create( int aErrorCode )`.
    pub fn create(code: DrcCode) -> Self {
        DrcItem {
            code,
            error_message: String::new(),
            ids: Vec::new(),
            violating_rule: None,
        }
    }

    pub fn set_items(&mut self, ids: Vec<String>) {
        self.ids = ids;
    }

    pub fn set_violating_rule(&mut self, name: impl Into<String>) {
        self.violating_rule = Some(name.into());
    }

    /// `GetErrorMessage()`.
    pub fn error_message(&self) -> String {
        if self.error_message.is_empty() {
            self.code.title().to_string()
        } else {
            self.error_message.clone()
        }
    }

    /// `GetSettingsKey()`.
    pub fn settings_key(&self) -> &'static str {
        self.code.settings_key()
    }

    /// `GetViolatingRuleDesc()`.
    pub fn violating_rule_desc(&self) -> String {
        match &self.violating_rule {
            Some(name) => format!("Rule: {name}"),
            None => "Local override".to_string(),
        }
    }

    pub fn main_item_id(&self) -> Option<&str> {
        self.ids.first().map(|s| s.as_str())
    }

    pub fn aux_item_id(&self) -> Option<&str> {
        self.ids.get(1).map(|s| s.as_str())
    }
}
