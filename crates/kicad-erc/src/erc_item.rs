//! Port of `eeschema/erc/erc_item.cpp`: per-code item metadata (default
//! title / error message and the settings key used in reports and the project
//! file), plus the `GetItemsWithSeverities()` ordering used by the report
//! writers' "Ignored checks" section.

use crate::erc_settings::ErceT;

/// Static metadata for an ERC item type (`ERC_ITEM`): the default error
/// message and the settings key.
#[derive(Debug, Clone, Copy)]
pub struct ErcItemInfo {
    pub code: ErceT,
    /// `GetErrorMessage(false)` — the untranslated default message.
    pub message: &'static str,
    /// `GetSettingsKey()` — stable key used in the JSON report `type` field
    /// and the project-file severity map.
    pub settings_key: &'static str,
}

/// `ERC_ITEM::Create` metadata, keyed by code (`erc_item.cpp:46`).
pub fn item_info(code: ErceT) -> ErcItemInfo {
    use ErceT::*;

    let (message, key): (&str, &str) = match code {
        DuplicateSheetName => ("Duplicate sheet names within a given sheet", "duplicate_sheet_names"),
        EndpointOffGrid => ("Symbol pin or wire end off connection grid", "endpoint_off_grid"),
        PinNotConnected => ("Pin not connected", "pin_not_connected"),
        PinNotDriven => ("Input pin not driven by any Output pins", "pin_not_driven"),
        PowerpinNotDriven => {
            ("Input Power pin not driven by any Output Power pins", "power_pin_not_driven")
        }
        DuplicatePinError => ("Duplicate pins with different nets", "duplicate_pins"),
        PinToPinWarning => ("Conflict problem between pins", "pin_to_pin"),
        PinToPinError => ("Conflict problem between pins", "pin_to_pin"),
        GenericWarning => ("Warning", "generic-warning"),
        GenericError => ("Error", "generic-error"),
        HierachicalLabel => {
            ("Mismatch between hierarchical labels and sheet pins", "hier_label_mismatch")
        }
        FourWayJunction => ("Four connection points are joined together", "four_way_junction"),
        LabelMultipleWires => ("Label connects more than one wire", "label_multiple_wires"),
        NoconnectConnected => {
            ("A pin with a \"no connection\" flag is connected", "no_connect_connected")
        }
        NoconnectNotConnected => ("Unconnected \"no connection\" flag", "no_connect_dangling"),
        LabelNotConnected => ("Label not connected", "label_dangling"),
        LabelSinglePin => ("Label connected to only one pin", "isolated_pin_label"),
        SimilarLabels => {
            ("Labels are similar (lower/upper case difference only)", "similar_labels")
        }
        SimilarPower => {
            ("Power pins are similar (lower/upper case difference only)", "similar_power")
        }
        SimilarLabelAndPower => (
            "Power pin and label are similar (lower/upper case difference only)",
            "similar_label_and_power",
        ),
        SingleGlobalLabel => {
            ("Global label only appears once in the schematic", "single_global_label")
        }
        SameLocalGlobalLabel => {
            ("Local and global labels have same name", "same_local_global_label")
        }
        SameLocalGlobalPower => {
            ("Local and global power symbols have same name", "same_local_global_power")
        }
        DifferentUnitFp => (
            "Different footprint assigned in another unit of the symbol",
            "different_unit_footprint",
        ),
        DifferentUnitNet => (
            "Different net assigned to a shared pin in another unit of the symbol",
            "different_unit_net",
        ),
        BusAliasConflict => (
            "Conflict between bus alias definitions across schematic sheets",
            "bus_definition_conflict",
        ),
        DriverConflict => ("More than one name given to this bus or net", "multiple_net_names"),
        BusEntryConflict => (
            "Net is graphically connected to a bus but not a bus member",
            "net_not_bus_member",
        ),
        BusToBusConflict => (
            "Buses are graphically connected but share no bus members",
            "bus_to_bus_conflict",
        ),
        BusToNetConflict => {
            ("Invalid connection between bus and net items", "bus_to_net_conflict")
        }
        GroundPinNotGround => ("Ground pin not connected to ground net", "ground_pin_not_ground"),
        StackedPinSyntax => ("Pin name resembles stacked pin", "stacked_pin_name"),
        FieldNameWhitespace => {
            ("Field name has leading or trailing whitespace", "field_name_whitespace")
        }
        UnresolvedVariable => ("Unresolved text variable", "unresolved_variable"),
        UndefinedNetclass => ("Undefined netclass", "undefined_netclass"),
        SimulationModel => ("SPICE model issue", "simulation_model_issue"),
        WireDangling => ("Wires not connected to anything", "wire_dangling"),
        LibSymbolIssues => ("Library symbol issue", "lib_symbol_issues"),
        LibSymbolMismatch => ("Symbol doesn't match copy in library", "lib_symbol_mismatch"),
        FootprintLinkIssues => ("Footprint link issue", "footprint_link_issues"),
        FootprintFilters => {
            ("Assigned footprint doesn't match footprint filters", "footprint_filter")
        }
        Unannotated => ("Symbol is not annotated", "unannotated"),
        ExtraUnits => ("Symbol has more units than are defined", "extra_units"),
        MissingUnit => ("Symbol has units that are not placed", "missing_unit"),
        MissingInputPin => ("Symbol has input pins that are not placed", "missing_input_pin"),
        MissingBidiPin => {
            ("Symbol has bidirectional pins that are not placed", "missing_bidi_pin")
        }
        MissingPowerInputPin => {
            ("Symbol has power input pins that are not placed", "missing_power_pin")
        }
        DifferentUnitValue => {
            ("Units of same symbol have different values", "unit_value_mismatch")
        }
        DuplicateReference => ("Duplicate reference designators", "duplicate_reference"),
        BusEntryNeeded => ("Bus Entry needed", "bus_entry_needed"),
        UnconnectedWireEndpoint => ("Unconnected wire endpoint", "unconnected_wire_endpoint"),
        Unspecified | AnnotationAction => ("", ""),
    };

    ErcItemInfo { code, message, settings_key: key }
}

/// `ERC_ITEM::GetItemsWithSeverities()` — the codes that carry a user-editable
/// severity, in the order they appear in `allItemTypes` (used by the report
/// writers to list ignored checks). Heading entries (empty key) are skipped.
pub const ITEMS_WITH_SEVERITIES: [ErceT; 47] = {
    use ErceT::*;
    [
        // heading: Connections
        PinNotConnected,
        PinNotDriven,
        PowerpinNotDriven,
        NoconnectConnected,
        NoconnectNotConnected,
        LabelNotConnected,
        LabelSinglePin,
        SingleGlobalLabel,
        SameLocalGlobalLabel,
        SameLocalGlobalPower,
        WireDangling,
        BusEntryNeeded,
        EndpointOffGrid,
        FourWayJunction,
        LabelMultipleWires,
        UnconnectedWireEndpoint,
        // heading: Conflicts
        DuplicateReference,
        PinToPinWarning,
        DifferentUnitValue,
        DifferentUnitFp,
        DifferentUnitNet,
        DuplicateSheetName,
        HierachicalLabel,
        DriverConflict,
        BusAliasConflict,
        BusToBusConflict,
        BusToNetConflict,
        BusEntryConflict,
        GroundPinNotGround,
        // heading: Miscellaneous
        StackedPinSyntax,
        FieldNameWhitespace,
        Unannotated,
        UnresolvedVariable,
        UndefinedNetclass,
        SimulationModel,
        SimilarLabels,
        SimilarPower,
        SimilarLabelAndPower,
        LibSymbolIssues,
        LibSymbolMismatch,
        FootprintLinkIssues,
        FootprintFilters,
        ExtraUnits,
        MissingUnit,
        MissingInputPin,
        MissingBidiPin,
        MissingPowerInputPin,
    ]
};
