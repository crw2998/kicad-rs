//! Port of `pcbnew/drc/drc_rule.h` and `drc_rule.cpp`:
//! [`DrcConstraintType`] (`DRC_CONSTRAINT_T`), [`DrcConstraint`]
//! (`DRC_CONSTRAINT`) and [`DrcRule`] (`DRC_RULE`) plus the disallow flags,
//! severities, layer conditions and implicit-rule flagging.
//!
//! The protobuf-dependent `FormatRuleFromProto`/`ToProto` members are
//! deliberately omitted (kiapi is out of scope for the port); see COVERAGE.md.

use kicad_core::minoptmax::MinOptMax;
use kicad_pcb::lset::Lset;

use crate::drc_rule_condition::DrcRuleCondition;

/// `DRC_CONSTRAINT_T`. Discriminants are kept identical to the C++ enum so the
/// numeric ordering used for e.g. constraint maps is preserved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(clippy::upper_case_acronyms)]
pub enum DrcConstraintType {
    Null = 0,
    Clearance,
    Creepage,
    HoleClearance,
    HoleToHole,
    EdgeClearance,
    HoleSize,
    CourtyardClearance,
    SilkClearance,
    TextHeight,
    TextThickness,
    TrackWidth,
    TrackSegmentLength,
    AnnularWidth,
    ZoneConnection,
    ThermalReliefGap,
    ThermalSpokeWidth,
    MinResolvedSpokes,
    SolderMaskExpansion,
    SolderPasteAbsMargin,
    SolderPasteRelMargin,
    Disallow,
    ViaDiameter,
    Length,
    NetChainLength,
    NetChainStubLength,
    NetChainReturnPath,
    Skew,
    DiffPairGap,
    MaxUncoupled,
    DiffPairIntraSkew,
    ViaCount,
    PhysicalClearance,
    PhysicalHoleClearance,
    Assertion,
    ConnectionWidth,
    TrackAngle,
    ViaDangling,
    BridgedMask,
    SolderMaskSliver,
}

/// `DRC_DISALLOW_T` bit flags.
pub const DRC_DISALLOW_THROUGH_VIAS: i32 = 1 << 0;
pub const DRC_DISALLOW_MICRO_VIAS: i32 = 1 << 1;
pub const DRC_DISALLOW_BLIND_VIAS: i32 = 1 << 2;
pub const DRC_DISALLOW_BURIED_VIAS: i32 = 1 << 3;
pub const DRC_DISALLOW_TRACKS: i32 = 1 << 4;
pub const DRC_DISALLOW_PADS: i32 = 1 << 5;
pub const DRC_DISALLOW_ZONES: i32 = 1 << 6;
pub const DRC_DISALLOW_TEXTS: i32 = 1 << 7;
pub const DRC_DISALLOW_GRAPHICS: i32 = 1 << 8;
pub const DRC_DISALLOW_HOLES: i32 = 1 << 9;
pub const DRC_DISALLOW_FOOTPRINTS: i32 = 1 << 10;

pub const DRC_DISALLOW_VIAS: i32 = DRC_DISALLOW_THROUGH_VIAS;
pub const DRC_DISALLOW_BB_VIAS: i32 = DRC_DISALLOW_BLIND_VIAS | DRC_DISALLOW_BURIED_VIAS;

/// `SEVERITY` (`include/widgets/report_severity.h`). Values are the bit flags
/// used in the C++.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::upper_case_acronyms)]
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

/// `ZONE_CONNECTION` (`include/zones.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoneConnection {
    Inherited = -1,
    None = 0,
    Thermal = 1,
    Full = 2,
    ThermalReliefWithNoSpokes = 3,
}

/// `DRC_IMPLICIT_SOURCE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrcImplicitSource {
    None,
    BoardSetupConstraint,
    BarcodeDefaults,
    Keepout,
    NetClass,
    TuningProfile,
}

/// `DRC_CONSTRAINT::OPTIONS` bitset positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConstraintOption {
    SkewWithinDiffPairs = 0,
    SpaceDomain,
    TimeDomain,
}

/// Port of `DRC_CONSTRAINT`.
#[derive(Debug, Clone)]
pub struct DrcConstraint {
    pub constraint_type: DrcConstraintType,
    pub value: MinOptMax<i32>,
    pub disallow_flags: i32,
    pub zone_connection: ZoneConnection,
    /// Assertion expression (`ASSERTION_CONSTRAINT`).
    pub test: Option<DrcRuleCondition>,
    pub implicit_min: bool,
    /// Reference layer for `NET_CHAIN_RETURN_PATH_CONSTRAINT` (user-visible
    /// layer name; empty means "no reference layer specified").
    pub reference_layer: String,
    /// Optional reference-zone net for `NET_CHAIN_RETURN_PATH_CONSTRAINT`.
    pub reference_net: String,
    /// For just-in-time constraints (`m_name`).
    pub name: String,
    /// Index of the parent rule in the engine's rule list, or `None` for a
    /// JIT/synthetic constraint. (The C++ uses a `DRC_RULE*` back-pointer; we
    /// store the rule's index plus a cached copy of the parent's severity/name
    /// /implicit flag so a [`DrcConstraint`] is self-describing.)
    pub parent_rule: Option<usize>,
    /// Cached parent-rule name (`m_parentRule->m_Name`).
    pub parent_rule_name: String,
    /// Cached `m_parentRule->IsImplicit()`.
    pub parent_rule_implicit: bool,
    /// Cached `m_parentRule->m_Severity`.
    pub parent_severity: Severity,
    options: u8,
}

impl Default for DrcConstraint {
    fn default() -> Self {
        DrcConstraint::new(DrcConstraintType::Null)
    }
}

impl DrcConstraint {
    pub fn new(constraint_type: DrcConstraintType) -> Self {
        DrcConstraint {
            constraint_type,
            value: MinOptMax::new(),
            disallow_flags: 0,
            zone_connection: ZoneConnection::Inherited,
            test: None,
            implicit_min: false,
            reference_layer: String::new(),
            reference_net: String::new(),
            name: String::new(),
            parent_rule: None,
            parent_rule_name: String::new(),
            parent_rule_implicit: false,
            parent_severity: Severity::Undefined,
            options: 0,
        }
    }

    /// Record the resolved parent-rule context (mirrors
    /// `DRC_CONSTRAINT::SetParentRule` plus the cached getters).
    pub fn set_parent_rule_info(
        &mut self,
        rule_index: usize,
        name: String,
        implicit: bool,
        severity: Severity,
    ) {
        self.parent_rule = Some(rule_index);
        self.parent_rule_name = name;
        self.parent_rule_implicit = implicit;
        self.parent_severity = severity;
    }

    /// `GetName()`: for a parent rule, `"rule '<name>'"` (or the implicit
    /// rule's bare name), else the JIT name.
    pub fn name(&self) -> String {
        if self.parent_rule.is_some() {
            if self.parent_rule_implicit {
                self.parent_rule_name.clone()
            } else {
                format!("rule '{}'", self.parent_rule_name)
            }
        } else {
            self.name.clone()
        }
    }

    /// `GetSeverity()`.
    pub fn severity(&self) -> Severity {
        if self.parent_rule.is_some() {
            self.parent_severity
        } else {
            Severity::Undefined
        }
    }

    /// `IsNull()`.
    pub fn is_null(&self) -> bool {
        self.constraint_type == DrcConstraintType::Null
    }

    /// `Value()` / `GetValue()`.
    pub fn value(&self) -> &MinOptMax<i32> {
        &self.value
    }

    pub fn value_mut(&mut self) -> &mut MinOptMax<i32> {
        &mut self.value
    }

    /// `SetOption()`.
    pub fn set_option(&mut self, option: ConstraintOption) {
        self.options |= 1 << (option as u8);
    }

    /// `ClearOption()`.
    pub fn clear_option(&mut self, option: ConstraintOption) {
        self.options &= !(1 << (option as u8));
    }

    /// `GetOption()`.
    pub fn get_option(&self, option: ConstraintOption) -> bool {
        self.options & (1 << (option as u8)) != 0
    }

    /// `SetOptionsFromOther()`.
    pub fn set_options_from_other(&mut self, other: &DrcConstraint) {
        self.options = other.options;
    }
}

/// Port of `DRC_RULE`.
#[derive(Debug)]
pub struct DrcRule {
    pub unary: bool,
    /// `m_ImplicitItemId`: UUID string of the implicit item (keepout zone),
    /// empty for non-implicit rules.
    pub implicit_item_id: String,
    pub name: String,
    pub layer_source: String,
    pub layer_condition: Lset,
    pub condition: Option<DrcRuleCondition>,
    pub constraints: Vec<DrcConstraint>,
    pub severity: Severity,
    implicit_source: DrcImplicitSource,
}

impl Default for DrcRule {
    fn default() -> Self {
        DrcRule::new()
    }
}

impl DrcRule {
    /// `DRC_RULE()`.
    pub fn new() -> Self {
        DrcRule {
            unary: false,
            implicit_item_id: String::new(),
            name: String::new(),
            layer_source: String::new(),
            layer_condition: Lset::all_layers_mask(),
            condition: None,
            constraints: Vec::new(),
            severity: Severity::Undefined,
            implicit_source: DrcImplicitSource::None,
        }
    }

    /// `DRC_RULE( const wxString& aName )`.
    pub fn with_name(name: impl Into<String>) -> Self {
        let mut rule = DrcRule::new();
        rule.name = name.into();
        rule
    }

    /// `AddConstraint()`. The parent-rule back-pointer is wired up by the
    /// engine when rules are compiled (we don't have a stable address here).
    pub fn add_constraint(&mut self, constraint: DrcConstraint) {
        self.constraints.push(constraint);
    }

    /// `FindConstraint()`.
    pub fn find_constraint(&self, constraint_type: DrcConstraintType) -> Option<&DrcConstraint> {
        self.constraints.iter().find(|c| c.constraint_type == constraint_type)
    }

    /// `IsImplicit()`.
    pub fn is_implicit(&self) -> bool {
        self.implicit_source != DrcImplicitSource::None
    }

    /// `SetImplicitSource()`.
    pub fn set_implicit_source(&mut self, source: DrcImplicitSource) {
        self.implicit_source = source;
    }

    /// `GetImplicitSource()`.
    pub fn implicit_source(&self) -> DrcImplicitSource {
        self.implicit_source
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constraint_options_bitset() {
        let mut c = DrcConstraint::new(DrcConstraintType::Skew);
        assert!(!c.get_option(ConstraintOption::TimeDomain));
        c.set_option(ConstraintOption::TimeDomain);
        assert!(c.get_option(ConstraintOption::TimeDomain));
        c.clear_option(ConstraintOption::TimeDomain);
        assert!(!c.get_option(ConstraintOption::TimeDomain));
    }

    #[test]
    fn constraint_name_and_severity_track_parent() {
        let mut c = DrcConstraint::new(DrcConstraintType::Clearance);
        // JIT (no parent): GetName() is the bare name, GetSeverity() undefined.
        c.name = "net tie".into();
        assert_eq!(c.name(), "net tie");
        assert_eq!(c.severity(), Severity::Undefined);

        // Explicit parent rule: "rule '<name>'".
        c.set_parent_rule_info(0, "my rule".into(), false, Severity::Warning);
        assert_eq!(c.name(), "rule 'my rule'");
        assert_eq!(c.severity(), Severity::Warning);

        // Implicit parent rule: bare name.
        c.set_parent_rule_info(0, "board setup constraints".into(), true, Severity::Error);
        assert_eq!(c.name(), "board setup constraints");
    }

    #[test]
    fn rule_find_constraint_and_implicit_flag() {
        let mut rule = DrcRule::with_name("r");
        assert!(!rule.is_implicit());
        rule.add_constraint(DrcConstraint::new(DrcConstraintType::Clearance));
        assert!(rule.find_constraint(DrcConstraintType::Clearance).is_some());
        assert!(rule.find_constraint(DrcConstraintType::HoleSize).is_none());
        rule.set_implicit_source(DrcImplicitSource::NetClass);
        assert!(rule.is_implicit());
    }
}
