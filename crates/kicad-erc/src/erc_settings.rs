//! Port of `eeschema/erc/erc_settings.{h,cpp}`: the ERC error-code enum
//! (`ERCE_T`), the default severities map, the pin-type conflict matrix and
//! the minimal-drive matrix.
//!
//! The project-side severity storage in the C++ lives in `ERC_SETTINGS`
//! (a `NESTED_SETTINGS`). `kicad-settings` does not currently model ERC
//! severities, so this module owns the default severity table and the pin
//! matrix exactly as the C++ initializes them.

use kicad_sch::pin_type::ElectricalPinType;

/// `ELECTRICAL_PINTYPES_TOTAL` (`pin_type.h`).
pub const ELECTRICAL_PINTYPES_TOTAL: usize = 12;

/// Report severity, mirroring `SEVERITY` (`widgets/report_severity.h`) — a
/// bit flag so it can be combined into a severity mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum Severity {
    Undefined = 0x01,
    Info = 0x02,
    Exclusion = 0x04,
    Action = 0x08,
    Warning = 0x10,
    Error = 0x20,
    Ignore = 0x40,
    Debug = 0x80,
}

impl Severity {
    /// `SeverityToString`.
    pub fn to_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Action => "action",
            Severity::Info => "info",
            Severity::Exclusion => "exclusion",
            Severity::Ignore => "ignore",
            Severity::Debug => "debug",
            Severity::Undefined => "",
        }
    }
}

/// `ERCE_T` — ERC error codes (`erc_settings.h:38`).
///
/// Discriminants mirror the C++ enum exactly (`ERCE_UNSPECIFIED = 0`,
/// `ERCE_FIRST = ERCE_DUPLICATE_SHEET_NAME = 1`, …) so that
/// `ERCE_FIRST..=ERCE_LAST` iteration and the JSON severity-key ordering match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(i32)]
pub enum ErceT {
    Unspecified = 0,
    DuplicateSheetName, // = ERCE_FIRST = 1
    EndpointOffGrid,
    PinNotConnected,
    PinNotDriven,
    PowerpinNotDriven,
    HierachicalLabel,
    NoconnectConnected,
    NoconnectNotConnected,
    LabelNotConnected,
    SimilarLabels,
    SimilarPower,
    SimilarLabelAndPower,
    SingleGlobalLabel,
    SameLocalGlobalLabel,
    SameLocalGlobalPower,
    DifferentUnitFp,
    MissingPowerInputPin,
    MissingInputPin,
    MissingBidiPin,
    MissingUnit,
    DifferentUnitNet,
    BusAliasConflict,
    DriverConflict,
    BusEntryConflict,
    BusToBusConflict,
    BusToNetConflict,
    GroundPinNotGround,
    LabelSinglePin,
    UnresolvedVariable,
    UndefinedNetclass,
    SimulationModel,
    WireDangling,
    LibSymbolIssues,
    LibSymbolMismatch,
    FootprintLinkIssues,
    FootprintFilters,
    Unannotated,
    ExtraUnits,
    DifferentUnitValue,
    DuplicateReference,
    BusEntryNeeded,
    FourWayJunction,
    LabelMultipleWires,
    UnconnectedWireEndpoint,
    StackedPinSyntax,
    FieldNameWhitespace, // = ERCE_LAST

    // Codes after ERCE_LAST (no user-editable severity slot in the rule map).
    DuplicatePinError,
    PinToPinWarning,
    PinToPinError,
    AnnotationAction,
    GenericWarning,
    GenericError,
}

/// `ERCE_FIRST`.
pub const ERCE_FIRST: ErceT = ErceT::DuplicateSheetName;
/// `ERCE_LAST`.
pub const ERCE_LAST: ErceT = ErceT::FieldNameWhitespace;

/// `PIN_ERROR` — values a pin-to-pin matrix entry can take (`erc_settings.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum PinError {
    Ok = 0,
    Warning = 1,
    PpError = 2,
    Unconnected = 3,
}

// Drive levels (`erc_settings.h`).
pub const NPI: i32 = 4;
pub const DRV: i32 = 3;
pub const NET_NC: i32 = 2;
pub const NOD: i32 = 1;
pub const NOC: i32 = 0;

// Matrix index order: I, O, Bi, 3S, Pas, NIC, UnS, PwrI, PwrO, OC, OE, NC.
fn pin_index(t: ElectricalPinType) -> usize {
    match t {
        ElectricalPinType::Input => 0,
        ElectricalPinType::Output => 1,
        ElectricalPinType::Bidi => 2,
        ElectricalPinType::Tristate => 3,
        ElectricalPinType::Passive => 4,
        ElectricalPinType::Nic => 5, // PT_NIC
        // PT_INHERIT resolves to Unspecified (`InitTables` display table).
        ElectricalPinType::Unspecified | ElectricalPinType::Inherit => 6,
        ElectricalPinType::PowerIn => 7,
        ElectricalPinType::PowerOut => 8,
        ElectricalPinType::OpenCollector => 9,
        ElectricalPinType::OpenEmitter => 10,
        ElectricalPinType::Nc => 11,
    }
}

use PinError::Ok as OK;
use PinError::PpError as ERR;
use PinError::Warning as WAR;

/// `ERC_SETTINGS::m_defaultPinMap` (`erc_settings.cpp:43`) — the default
/// pin-to-pin conflict matrix, copied row-for-row.
#[rustfmt::skip]
pub const DEFAULT_PIN_MAP: [[PinError; ELECTRICAL_PINTYPES_TOTAL]; ELECTRICAL_PINTYPES_TOTAL] = [
/*         I,   O,    Bi,   3S,   Pas,  NIC,  UnS,  PwrI, PwrO, OC,   OE,   NC */
/* I  */ [ OK,  OK,   OK,   OK,   OK,   OK,   WAR,  OK,   OK,   OK,   OK,   ERR ],
/* O  */ [ OK,  ERR,  OK,   WAR,  OK,   OK,   WAR,  OK,   ERR,  ERR,  ERR,  ERR ],
/* Bi */ [ OK,  OK,   OK,   OK,   OK,   OK,   WAR,  OK,   WAR,  OK,   WAR,  ERR ],
/* 3S */ [ OK,  WAR,  OK,   OK,   OK,   OK,   WAR,  WAR,  ERR,  WAR,  WAR,  ERR ],
/*Pas */ [ OK,  OK,   OK,   OK,   OK,   OK,   WAR,  OK,   OK,   OK,   OK,   ERR ],
/*NIC */ [ OK,  OK,   OK,   OK,   OK,   OK,   OK,   OK,   OK,   OK,   OK,   ERR ],
/*UnS */ [ WAR, WAR,  WAR,  WAR,  WAR,  OK,   WAR,  WAR,  WAR,  WAR,  WAR,  ERR ],
/*PwrI*/ [ OK,  OK,   OK,   WAR,  OK,   OK,   WAR,  OK,   OK,   OK,   OK,   ERR ],
/*PwrO*/ [ OK,  ERR,  WAR,  ERR,  OK,   OK,   WAR,  OK,   ERR,  ERR,  ERR,  ERR ],
/* OC */ [ OK,  ERR,  OK,   WAR,  OK,   OK,   WAR,  OK,   ERR,  OK,   OK,   ERR ],
/* OE */ [ OK,  ERR,  WAR,  WAR,  OK,   OK,   WAR,  OK,   ERR,  OK,   OK,   ERR ],
/* NC */ [ ERR, ERR,  ERR,  ERR,  ERR,  ERR,  ERR,  ERR,  ERR,  ERR,  ERR,  ERR ],
];

/// `ERC_SETTINGS::m_PinMinDrive` (`erc_settings.cpp:71`) — minimal drive.
#[rustfmt::skip]
pub const PIN_MIN_DRIVE: [[i32; ELECTRICAL_PINTYPES_TOTAL]; ELECTRICAL_PINTYPES_TOTAL] = [
/*         I,    O,    Bi,   3S,   Pas,  NIC,  UnS,  PwrI, PwrO, OC,   OE,   NC */
/* I  */ [ NOD,  DRV,  DRV,  DRV,  DRV,  NOD,  DRV,  NOD,  DRV,  DRV,  DRV,  NPI ],
/* O  */ [ DRV,  DRV,  DRV,  DRV,  DRV,  NOD,  DRV,  DRV,  DRV,  DRV,  DRV,  NPI ],
/* Bi */ [ DRV,  DRV,  DRV,  DRV,  DRV,  NOD,  DRV,  NOD,  DRV,  DRV,  DRV,  NPI ],
/* 3S */ [ DRV,  DRV,  DRV,  DRV,  DRV,  NOD,  DRV,  NOD,  DRV,  DRV,  DRV,  NPI ],
/*Pas */ [ DRV,  DRV,  DRV,  DRV,  DRV,  NOD,  DRV,  NOD,  DRV,  DRV,  DRV,  NPI ],
/*NIC */ [ NOD,  NOD,  NOD,  NOD,  NOD,  NOD,  NOD,  NOD,  NOD,  NOD,  NOD,  NPI ],
/*UnS */ [ DRV,  DRV,  DRV,  DRV,  DRV,  NOD,  DRV,  NOD,  DRV,  DRV,  DRV,  NPI ],
/*PwrI*/ [ NOD,  DRV,  NOD,  NOD,  NOD,  NOD,  NOD,  NOD,  DRV,  NOD,  NOD,  NPI ],
/*PwrO*/ [ DRV,  DRV,  DRV,  DRV,  DRV,  NOD,  DRV,  DRV,  DRV,  DRV,  DRV,  NPI ],
/* OC */ [ DRV,  DRV,  DRV,  DRV,  DRV,  NOD,  DRV,  NOD,  DRV,  DRV,  DRV,  NPI ],
/* OE */ [ DRV,  DRV,  DRV,  DRV,  DRV,  NOD,  DRV,  NOD,  DRV,  DRV,  DRV,  NPI ],
/* NC */ [ NPI,  NPI,  NPI,  NPI,  NPI,  NPI,  NPI,  NPI,  NPI,  NPI,  NPI,  NPI ],
];

/// Pin-type sort weight (`ERC_SETTINGS` ctor, `erc_settings.cpp:244`).
/// Used to pick which pin in a multi-pin pin-to-pin conflict gets the marker.
pub fn pin_type_weight(t: ElectricalPinType) -> i32 {
    match t {
        ElectricalPinType::Nic => 11, // PT_NIC
        ElectricalPinType::Unspecified | ElectricalPinType::Inherit => 10,
        ElectricalPinType::Passive => 9,
        ElectricalPinType::OpenCollector => 8,
        ElectricalPinType::OpenEmitter => 7,
        ElectricalPinType::Input => 6,
        ElectricalPinType::Tristate => 5,
        ElectricalPinType::Bidi => 4,
        ElectricalPinType::Output => 3,
        ElectricalPinType::PowerIn => 2,
        ElectricalPinType::PowerOut => 1,
        ElectricalPinType::Nc => 0,
    }
}

/// `ElectricalPinTypeGetText` (`pin_type.cpp` display table) — the user-facing
/// pin-type name used in pin-to-pin and missing-pin error messages.
pub fn pin_type_display_text(t: ElectricalPinType) -> &'static str {
    match t {
        ElectricalPinType::Input => "Input",
        ElectricalPinType::Output => "Output",
        ElectricalPinType::Bidi => "Bidirectional",
        ElectricalPinType::Tristate => "Tri-state",
        ElectricalPinType::Passive => "Passive",
        ElectricalPinType::Nic => "Free",
        ElectricalPinType::Unspecified | ElectricalPinType::Inherit => "Unspecified",
        ElectricalPinType::PowerIn => "Power input",
        ElectricalPinType::PowerOut => "Power output",
        ElectricalPinType::OpenCollector => "Open collector",
        ElectricalPinType::OpenEmitter => "Open emitter",
        ElectricalPinType::Nc => "Unconnected",
    }
}

/// The ERC settings: severity per error code, plus the (mutable) pin matrix.
#[derive(Debug, Clone)]
pub struct ErcSettings {
    severities: std::collections::HashMap<ErceT, Severity>,
    pin_map: [[PinError; ELECTRICAL_PINTYPES_TOTAL]; ELECTRICAL_PINTYPES_TOTAL],
}

impl Default for ErcSettings {
    fn default() -> Self {
        Self::new()
    }
}

impl ErcSettings {
    /// `ERC_SETTINGS::ERC_SETTINGS` — default-initialize severities.
    pub fn new() -> ErcSettings {
        use ErceT::*;
        use Severity::*;

        let mut s = std::collections::HashMap::new();

        // for( i = ERCE_FIRST; i <= ERCE_LAST; ++i ) m_ERCSeverities[i] = ERROR
        for code in ALL_CODES.iter().copied() {
            if (code as i32) >= (ERCE_FIRST as i32) && (code as i32) <= (ERCE_LAST as i32) {
                s.insert(code, Error);
            }
        }

        // Non-error defaults (erc_settings.cpp:97-126, pinned corpus commit
        // 87de73b20bb971b71dcf7f67d54867249acbeb98).  This block is a
        // line-for-line mirror of the C++ list, in the same order.
        s.insert(Unspecified, Undefined);
        s.insert(EndpointOffGrid, Warning);
        s.insert(PinToPinWarning, Warning);
        s.insert(PinToPinError, Error);
        s.insert(SimilarLabels, Warning);
        s.insert(SimilarPower, Warning);
        s.insert(SimilarLabelAndPower, Warning);
        // NOTE(kicad parity): `single_global_label` is IGNORE by default —
        // `erc_settings.cpp:105`,
        // `m_ERCSeverities[ERCE_SINGLE_GLOBAL_LABEL] = RPT_SEVERITY_IGNORE;`
        // (read at the pinned commit; an earlier note here inferred this from
        // corpus `.kicad_pro` files instead).  So
        // `run_erc` skips `ercCheckSingleGlobalLabel` unless a project's
        // `erc.rule_severities` raises it. A global label used exactly once is
        // still reported by default as `isolated_pin_label` (LabelSinglePin,
        // below) whenever its net reaches a single pin. See COVERAGE.md,
        // "Global label used exactly once".
        s.insert(SingleGlobalLabel, Ignore);
        s.insert(SameLocalGlobalLabel, Warning);
        s.insert(SameLocalGlobalPower, Warning);
        s.insert(GroundPinNotGround, Warning);
        s.insert(LabelSinglePin, Warning);
        s.insert(DriverConflict, Warning);
        s.insert(BusEntryConflict, Warning);
        s.insert(LibSymbolIssues, Warning);
        s.insert(LibSymbolMismatch, Warning);
        s.insert(FootprintLinkIssues, Warning);
        s.insert(FootprintFilters, Ignore);
        s.insert(NoconnectConnected, Warning);
        s.insert(NoconnectNotConnected, Warning);
        s.insert(MissingUnit, Warning);
        s.insert(MissingInputPin, Warning);
        s.insert(MissingBidiPin, Warning);
        s.insert(SimulationModel, Ignore);
        s.insert(FourWayJunction, Ignore);
        s.insert(LabelMultipleWires, Warning);
        s.insert(UnconnectedWireEndpoint, Warning);
        s.insert(StackedPinSyntax, Warning);
        s.insert(FieldNameWhitespace, Warning);

        ErcSettings {
            severities: s,
            pin_map: DEFAULT_PIN_MAP,
        }
    }

    /// `ERC_SETTINGS::GetSeverity` (`erc_settings.cpp:271`).
    pub fn severity(&self, code: ErceT) -> Severity {
        use ErceT::*;

        match code {
            // Multiple pins with same number on different nets is always error.
            DuplicatePinError => Severity::Error,
            PinToPinError => {
                if self.severities.get(&PinToPinError) == Some(&Severity::Ignore) {
                    Severity::Ignore
                } else {
                    Severity::Error
                }
            }
            PinToPinWarning => {
                if self.severities.get(&PinToPinWarning) == Some(&Severity::Ignore) {
                    Severity::Ignore
                } else {
                    Severity::Warning
                }
            }
            GenericWarning => Severity::Warning,
            GenericError => Severity::Error,
            _ => self.severities.get(&code).copied().unwrap_or(Severity::Ignore),
        }
    }

    /// `ERC_SETTINGS::SetSeverity`.
    pub fn set_severity(&mut self, code: ErceT, sev: Severity) {
        self.severities.insert(code, sev);
    }

    /// `ERC_SETTINGS::IsTestEnabled`.
    pub fn is_test_enabled(&self, code: ErceT) -> bool {
        self.severity(code) != Severity::Ignore
    }

    /// `ERC_SETTINGS::GetPinMapValue`.
    pub fn pin_map_value(&self, a: ElectricalPinType, b: ElectricalPinType) -> PinError {
        self.pin_map[pin_index(a)][pin_index(b)]
    }

    /// `ERC_SETTINGS::SetPinMapValue`.
    pub fn set_pin_map_value(&mut self, a: ElectricalPinType, b: ElectricalPinType, v: PinError) {
        self.pin_map[pin_index(a)][pin_index(b)] = v;
    }

    /// Apply a `.kicad_pro` `erc` block onto the settings: the
    /// `rule_severities` map and `pin_map` matrix (the `PARAM_LAMBDA`
    /// loaders in `erc_settings.cpp:128/197`). `erc_exclusions` are returned
    /// separately by [`erc_exclusions`].
    ///
    /// The `erc` object is the value at `/erc` in the parsed project document.
    pub fn apply_project_json(&mut self, erc: &serde_json::Value) {
        // rule_severities: keyed by settings_key (ERC_ITEM::GetSettingsKey).
        if let Some(map) = erc.get("rule_severities").and_then(|v| v.as_object()) {
            for code in crate::erc_item::ITEMS_WITH_SEVERITIES.iter().copied() {
                let key = crate::erc_item::item_info(code).settings_key;
                if key.is_empty() {
                    continue;
                }
                if let Some(val) = map.get(key).and_then(|v| v.as_str()) {
                    if let Some(sev) = severity_from_string(val) {
                        self.severities.insert(code, sev);
                    }
                }
            }
        }

        // pin_map: ELECTRICAL_PINTYPES_TOTAL² matrix of PIN_ERROR ints.
        if let Some(rows) = erc.get("pin_map").and_then(|v| v.as_array()) {
            if rows.len() == ELECTRICAL_PINTYPES_TOTAL {
                let mut new_map = self.pin_map;
                let mut ok = true;
                for (i, row) in rows.iter().enumerate() {
                    let Some(inner) = row.as_array() else {
                        ok = false;
                        break;
                    };
                    if inner.len() != ELECTRICAL_PINTYPES_TOTAL {
                        ok = false;
                        break;
                    }
                    for (j, cell) in inner.iter().enumerate() {
                        if let Some(val) = cell.as_i64() {
                            new_map[i][j] = match val {
                                0 => PinError::Ok,
                                1 => PinError::Warning,
                                2 => PinError::PpError,
                                3 => PinError::Unconnected,
                                _ => new_map[i][j],
                            };
                        }
                    }
                }
                if ok {
                    self.pin_map = new_map;
                }
            }
        }
    }
}

/// `SeverityFromString` (`widgets/report_severity.cpp`).
fn severity_from_string(s: &str) -> Option<Severity> {
    match s {
        "error" => Some(Severity::Error),
        "warning" => Some(Severity::Warning),
        "ignore" => Some(Severity::Ignore),
        "exclusion" => Some(Severity::Exclusion),
        "info" => Some(Severity::Info),
        "action" => Some(Severity::Action),
        _ => None,
    }
}

/// Parse the `erc.erc_exclusions` array from a `.kicad_pro` `erc` block.
/// Each entry is either a serialized-marker string or a `[string, comment]`
/// pair. Returns the set of serialized exclusion strings.
pub fn erc_exclusions(erc: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(arr) = erc.get("erc_exclusions").and_then(|v| v.as_array()) {
        for entry in arr {
            if let Some(s) = entry.as_str() {
                out.push(s.to_string());
            } else if let Some(a) = entry.as_array() {
                if let Some(s) = a.first().and_then(|v| v.as_str()) {
                    out.push(s.to_string());
                }
            }
        }
    }
    out
}

/// All `ERCE_T` codes in enum order (for severity-key iteration / report).
pub const ALL_CODES: [ErceT; 52] = {
    use ErceT::*;
    [
        Unspecified,
        DuplicateSheetName,
        EndpointOffGrid,
        PinNotConnected,
        PinNotDriven,
        PowerpinNotDriven,
        HierachicalLabel,
        NoconnectConnected,
        NoconnectNotConnected,
        LabelNotConnected,
        SimilarLabels,
        SimilarPower,
        SimilarLabelAndPower,
        SingleGlobalLabel,
        SameLocalGlobalLabel,
        SameLocalGlobalPower,
        DifferentUnitFp,
        MissingPowerInputPin,
        MissingInputPin,
        MissingBidiPin,
        MissingUnit,
        DifferentUnitNet,
        BusAliasConflict,
        DriverConflict,
        BusEntryConflict,
        BusToBusConflict,
        BusToNetConflict,
        GroundPinNotGround,
        LabelSinglePin,
        UnresolvedVariable,
        UndefinedNetclass,
        SimulationModel,
        WireDangling,
        LibSymbolIssues,
        LibSymbolMismatch,
        FootprintLinkIssues,
        FootprintFilters,
        Unannotated,
        ExtraUnits,
        DifferentUnitValue,
        DuplicateReference,
        BusEntryNeeded,
        FourWayJunction,
        LabelMultipleWires,
        UnconnectedWireEndpoint,
        StackedPinSyntax,
        FieldNameWhitespace,
        DuplicatePinError,
        PinToPinWarning,
        PinToPinError,
        GenericWarning,
        GenericError,
    ]
};

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_sch::pin_type::ElectricalPinType as E;

    #[test]
    fn default_severities_match_cpp() {
        let s = ErcSettings::new();
        // erc_settings.cpp default initializers.
        assert_eq!(s.severity(ErceT::EndpointOffGrid), Severity::Warning);
        assert_eq!(s.severity(ErceT::SingleGlobalLabel), Severity::Ignore);
        assert_eq!(s.severity(ErceT::FourWayJunction), Severity::Ignore);
        assert_eq!(s.severity(ErceT::SimulationModel), Severity::Ignore);
        assert_eq!(s.severity(ErceT::FootprintFilters), Severity::Ignore);
        assert_eq!(s.severity(ErceT::PinNotConnected), Severity::Error);
        assert_eq!(s.severity(ErceT::DriverConflict), Severity::Warning);
        // Pin-to-pin codes carry fixed reported severity.
        assert_eq!(s.severity(ErceT::PinToPinWarning), Severity::Warning);
        assert_eq!(s.severity(ErceT::PinToPinError), Severity::Error);
        assert_eq!(s.severity(ErceT::DuplicatePinError), Severity::Error);
        assert_eq!(s.severity(ErceT::GenericWarning), Severity::Warning);
        assert_eq!(s.severity(ErceT::GenericError), Severity::Error);
    }

    #[test]
    fn pin_to_pin_ignore_state() {
        let mut s = ErcSettings::new();
        s.set_severity(ErceT::PinToPinError, Severity::Ignore);
        assert_eq!(s.severity(ErceT::PinToPinError), Severity::Ignore);
        assert!(!s.is_test_enabled(ErceT::PinToPinError));
    }

    #[test]
    fn default_pin_matrix_diagonal_and_corners() {
        let s = ErcSettings::new();
        // Output vs Output is an error; Output vs Power-out is an error.
        assert_eq!(s.pin_map_value(E::Output, E::Output), PinError::PpError);
        assert_eq!(s.pin_map_value(E::Output, E::PowerOut), PinError::PpError);
        // Anything vs NC is an error.
        assert_eq!(s.pin_map_value(E::Input, E::Nc), PinError::PpError);
        // Input vs Output is OK.
        assert_eq!(s.pin_map_value(E::Input, E::Output), PinError::Ok);
        // Unspecified pairs are warnings.
        assert_eq!(s.pin_map_value(E::Input, E::Unspecified), PinError::Warning);
        // Power-out vs Tri-state is an error.
        assert_eq!(s.pin_map_value(E::PowerOut, E::Tristate), PinError::PpError);
    }

    #[test]
    fn pin_min_drive_table() {
        // Input alone (Input vs Input) is Not-Driven; Output drives Input.
        assert_eq!(PIN_MIN_DRIVE[0][0], NOD);
        assert_eq!(PIN_MIN_DRIVE[0][1], DRV);
        // NC row/col are all NPI.
        assert_eq!(PIN_MIN_DRIVE[11][0], NPI);
        assert_eq!(PIN_MIN_DRIVE[0][11], NPI);
    }

    #[test]
    fn project_json_overrides_severity_and_pinmap() {
        let mut s = ErcSettings::new();
        // pin_not_connected is Error by default.
        assert_eq!(s.severity(ErceT::PinNotConnected), Severity::Error);

        let erc = serde_json::json!({
            "rule_severities": {
                "pin_not_connected": "ignore",
                "wire_dangling": "error"
            },
            "pin_map": {}  // not an array -> ignored
        });
        s.apply_project_json(&erc);

        assert_eq!(s.severity(ErceT::PinNotConnected), Severity::Ignore);
        assert!(!s.is_test_enabled(ErceT::PinNotConnected));
        assert_eq!(s.severity(ErceT::WireDangling), Severity::Error);
    }

    #[test]
    fn project_json_pin_map_override() {
        let mut s = ErcSettings::new();
        // Input vs Output is OK (index [0][1]); flip the whole matrix to all
        // OK and verify a normally-error cell changes.
        assert_eq!(s.pin_map_value(E::Output, E::Output), PinError::PpError);

        let row = vec![0; ELECTRICAL_PINTYPES_TOTAL];
        let rows: Vec<Vec<i32>> = (0..ELECTRICAL_PINTYPES_TOTAL).map(|_| row.clone()).collect();
        let erc = serde_json::json!({ "pin_map": rows });
        s.apply_project_json(&erc);

        assert_eq!(s.pin_map_value(E::Output, E::Output), PinError::Ok);
    }

    #[test]
    fn erc_exclusions_parse() {
        let erc = serde_json::json!({
            "erc_exclusions": [
                "pin_not_connected|123|456|uuid-a",
                ["wire_dangling|0|0|uuid-b", "a comment"]
            ]
        });
        let ex = super::erc_exclusions(&erc);
        assert_eq!(ex.len(), 2);
        assert!(ex[0].contains("pin_not_connected"));
        assert!(ex[1].contains("wire_dangling"));
    }

    #[test]
    fn pin_type_weight_ordering() {
        // Descending weights: NIC highest, NC lowest.
        assert!(pin_type_weight(E::Nic) > pin_type_weight(E::Unspecified));
        assert!(pin_type_weight(E::PowerOut) > pin_type_weight(E::Nc));
        assert_eq!(pin_type_weight(E::Nc), 0);
    }
}
