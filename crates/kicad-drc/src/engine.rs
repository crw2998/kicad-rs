//! Port of `drc_engine.cpp`/`.h`: [`DrcEngine`] (`DRC_ENGINE`) — rule loading,
//! implicit-rule synthesis from board design settings, the constraint map, and
//! `EvalRules` constraint resolution.
//!
//! The C++ engine reaches netclass/net-settings/tuning-profile data that the
//! Rust `kicad-pcb` crate doesn't model. The implicit-rule synthesis that
//! depends only on `BOARD_DESIGN_SETTINGS` numerics (board-setup constraints,
//! micro-via, barcode) is ported exactly; the netclass / tuning-profile /
//! keepout-zone families are driven by injectable descriptors
//! ([`NetClassInfo`], [`KeepoutZoneInfo`]) so the engine is testable without a
//! full board and so wave-2 / a future netclass crate can supply the real data.
//! See COVERAGE.md for the per-family mapping.

use std::collections::HashMap;
use std::rc::Rc;

use kicad_pcb::board_design_settings::BoardDesignSettings;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;

use crate::drc_rule::{
    DrcConstraint, DrcConstraintType, DrcImplicitSource, DrcRule, DRC_DISALLOW_FOOTPRINTS,
    DRC_DISALLOW_PADS, DRC_DISALLOW_TRACKS, DRC_DISALLOW_VIAS, DRC_DISALLOW_ZONES,
};
use crate::drc_rule_condition::{DrcRuleCondition, SharedItems};
use crate::item::DrcItem;
use crate::pcbexpr::GeometryProvider;

/// `MAXIMUM_CLEARANCE` (`drc_engine.h`): 10 mm in IU.
pub const MAXIMUM_CLEARANCE: i32 = 10_000_000;

/// Netclass descriptor for implicit-rule synthesis (the fields of `NETCLASS`
/// the C++ `makeNetclassRules` reads). All sizes in IU; `None` = "not set".
#[derive(Debug, Clone, Default)]
pub struct NetClassInfo {
    pub name: String,
    pub clearance: Option<i32>,
    pub track_width: Option<i32>,
    pub diff_pair_width: Option<i32>,
    pub diff_pair_gap: Option<i32>,
    pub via_diameter: Option<i32>,
    pub via_drill: Option<i32>,
    pub uvia_diameter: Option<i32>,
    pub uvia_drill: Option<i32>,
}

/// Keepout/rule-area descriptor for implicit-rule synthesis.
#[derive(Debug, Clone)]
pub struct KeepoutZoneInfo {
    pub uuid: String,
    pub name: String,
    pub parent_reference: Option<String>,
    pub layer_set: Lset,
    pub do_not_allow_tracks: bool,
    pub do_not_allow_vias: bool,
    pub do_not_allow_pads: bool,
    pub do_not_allow_zone_fills: bool,
    pub do_not_allow_footprints: bool,
}

/// Result of [`match_dp_suffix`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DpMatch {
    /// +1 / -1 for a P/N (or +/-) net, 0 for none.
    pub polarity: i32,
    pub complement_net: String,
    pub base_name: String,
}

/// Port of `DRC_ENGINE::MatchDpSuffix`.
pub fn match_dp_suffix(net_name: &str) -> DpMatch {
    let chars: Vec<char> = net_name.chars().collect();
    let mut rv = 0;
    let mut count = 0usize;
    let mut complement = String::new();

    for &ch in chars.iter().rev() {
        if rv != 0 {
            break;
        }
        if ch.is_ascii_digit() || ch == '_' {
            count += 1;
            continue;
        } else if ch == '+' {
            complement = "-".to_string();
            rv = 1;
        } else if ch == '-' {
            complement = "+".to_string();
            rv = -1;
        } else if ch == 'N' {
            complement = "P".to_string();
            rv = -1;
        } else if ch == 'P' {
            complement = "N".to_string();
            rv = 1;
        } else {
            break;
        }
        count += 1;
    }

    let mut base_name = String::new();

    if rv != 0 && count >= 1 {
        let total = chars.len();
        base_name = chars[..total - count].iter().collect();
        let right: String = chars[total - (count - 1)..].iter().collect();
        complement = format!("{base_name}{complement}{right}");
    }

    DpMatch { polarity: rv, complement_net: complement, base_name }
}

/// A compiled (constraint, parent-rule context) entry, the analogue of
/// `DRC_ENGINE_CONSTRAINT`.
struct EngineConstraint {
    layer_test: Lset,
    /// Index into [`DrcEngine::rules`] of the owning rule (for the condition,
    /// severity, name and implicit flag).
    rule_index: usize,
    constraint: DrcConstraint,
}

/// Port of `DRC_ENGINE`.
pub struct DrcEngine {
    rules: Vec<DrcRule>,
    constraint_map: HashMap<DrcConstraintType, Vec<EngineConstraint>>,
    enabled_layers: Lset,
    min_clearance: i32,
    hole_clearance: i32,
    geometry: Option<Rc<dyn GeometryProvider>>,
}

impl Default for DrcEngine {
    fn default() -> Self {
        DrcEngine::new()
    }
}

impl DrcEngine {
    pub fn new() -> Self {
        DrcEngine {
            rules: Vec::new(),
            constraint_map: HashMap::new(),
            enabled_layers: Lset::all_layers_mask(),
            min_clearance: 0,
            hole_clearance: 0,
            geometry: None,
        }
    }

    pub fn set_geometry_provider(&mut self, geometry: Rc<dyn GeometryProvider>) {
        self.geometry = Some(geometry);
    }

    pub fn set_enabled_layers(&mut self, layers: Lset) {
        self.enabled_layers = layers;
    }

    pub fn rules(&self) -> &[DrcRule] {
        &self.rules
    }

    /// `addRule()`.
    pub fn add_rule(&mut self, rule: DrcRule) {
        self.rules.push(rule);
    }

    fn create_implicit_rule(&mut self, name: &str, source: DrcImplicitSource) -> usize {
        let mut rule = DrcRule::with_name(name);
        rule.set_implicit_source(source);
        self.rules.push(rule);
        self.rules.len() - 1
    }

    /// `loadImplicitRules()`, board-setup / micro-via / barcode families
    /// (the parts that depend only on `BOARD_DESIGN_SETTINGS` numerics).
    pub fn load_implicit_rules(&mut self, bds: &BoardDesignSettings) {
        self.min_clearance = bds.min_clearance;
        self.hole_clearance = bds.hole_clearance;
        self.enabled_layers = bds.enabled_layers();

        // 1) global defaults
        let r = self.create_implicit_rule(
            "board setup constraints",
            DrcImplicitSource::BoardSetupConstraint,
        );
        self.add_min(r, DrcConstraintType::TrackWidth, bds.track_min_width);
        self.add_min(r, DrcConstraintType::ConnectionWidth, bds.min_conn);
        self.add_min(r, DrcConstraintType::HoleSize, bds.min_through_drill);
        self.add_min(r, DrcConstraintType::AnnularWidth, bds.vias_min_annular_width);
        self.add_min(r, DrcConstraintType::ViaDiameter, bds.vias_min_size);
        self.add_min(r, DrcConstraintType::HoleToHole, bds.hole_to_hole_min);

        let r = self.create_implicit_rule(
            "board setup constraints zone fill strategy",
            DrcImplicitSource::BoardSetupConstraint,
        );
        self.add_min(r, DrcConstraintType::MinResolvedSpokes, bds.min_resolved_spokes);

        let r = self.create_implicit_rule(
            "board setup constraints silk",
            DrcImplicitSource::BoardSetupConstraint,
        );
        self.rules[r].layer_condition = Lset::from_iter([PcbLayerId::FSilkS, PcbLayerId::BSilkS]);
        self.add_min(r, DrcConstraintType::SilkClearance, bds.silk_clearance);

        let r = self.create_implicit_rule(
            "board setup constraints silk text height",
            DrcImplicitSource::BoardSetupConstraint,
        );
        self.rules[r].layer_condition = Lset::from_iter([PcbLayerId::FSilkS, PcbLayerId::BSilkS]);
        self.add_min(r, DrcConstraintType::TextHeight, bds.min_silk_text_height);

        let r = self.create_implicit_rule(
            "board setup constraints silk text thickness",
            DrcImplicitSource::BoardSetupConstraint,
        );
        self.rules[r].layer_condition = Lset::from_iter([PcbLayerId::FSilkS, PcbLayerId::BSilkS]);
        self.add_min(r, DrcConstraintType::TextThickness, bds.min_silk_text_thickness);

        let r = self.create_implicit_rule(
            "board setup constraints hole",
            DrcImplicitSource::BoardSetupConstraint,
        );
        self.add_min(r, DrcConstraintType::HoleClearance, bds.hole_clearance);

        let r = self.create_implicit_rule(
            "board setup constraints edge",
            DrcImplicitSource::BoardSetupConstraint,
        );
        self.add_min(r, DrcConstraintType::EdgeClearance, bds.copper_edge_clearance);

        let r = self.create_implicit_rule(
            "board setup constraints courtyard",
            DrcImplicitSource::BoardSetupConstraint,
        );
        // NOTE(kicad parity): the C++ adds a courtyard constraint with no value
        // set (it mistakenly sets holeToHole's min to 0 here); we add the empty
        // courtyard constraint to match the resulting constraint map.
        self.rules[r].add_constraint(DrcConstraint::new(DrcConstraintType::CourtyardClearance));

        // 2a) micro-via defaults
        let r = self.create_implicit_rule(
            "board setup constraints micro-via",
            DrcImplicitSource::BoardSetupConstraint,
        );
        self.rules[r].condition = Some(DrcRuleCondition::new("A.Via_Type == 'Micro'"));
        self.add_min(r, DrcConstraintType::HoleSize, bds.micro_vias_min_drill);
        self.add_min(r, DrcConstraintType::ViaDiameter, bds.micro_vias_min_size);

        // 2b) barcode defaults
        let r = self.create_implicit_rule(
            "barcode visual separation default",
            DrcImplicitSource::BarcodeDefaults,
        );
        self.add_min(r, DrcConstraintType::PhysicalClearance, 1_000_000); // 1 mm
        self.rules[r].condition = Some(DrcRuleCondition::new("A.Type == 'Barcode'"));
    }

    /// Per-netclass implicit rules (`makeNetclassRules`). `track_min_width` /
    /// `min_clearance` / `min_through_drill` / micro-via minimums come from the
    /// board design settings; pass them via `bds`.
    pub fn load_netclass_rules(&mut self, bds: &BoardDesignSettings, netclasses: &[NetClassInfo]) {
        let mut clearance_rules: Vec<DrcRule> = Vec::new();
        let mut item_specific: Vec<DrcRule> = Vec::new();

        for nc in netclasses {
            let nc_name = nc.name.replace('\'', "\\'");

            if let Some(clearance) = nc.clearance {
                let mut rule = DrcRule::with_name(format!("netclass '{}'", nc.name));
                rule.set_implicit_source(DrcImplicitSource::NetClass);
                rule.condition =
                    Some(DrcRuleCondition::new(format!("A.hasExactNetclass('{nc_name}')")));
                let mut c = DrcConstraint::new(DrcConstraintType::Clearance);
                c.value.set_min(clearance);
                rule.add_constraint(c);
                clearance_rules.push(rule);
            }

            if let Some(track_width) = nc.track_width {
                let mut rule = DrcRule::with_name(format!("netclass '{}'", nc.name));
                rule.set_implicit_source(DrcImplicitSource::NetClass);
                rule.condition =
                    Some(DrcRuleCondition::new(format!("A.hasExactNetclass('{nc_name}')")));
                let mut c = DrcConstraint::new(DrcConstraintType::TrackWidth);
                c.value.set_min(bds.track_min_width);
                c.value.set_opt(track_width);
                rule.add_constraint(c);
                clearance_rules.push(rule);
            }

            if let Some(dp_width) = nc.diff_pair_width {
                let mut rule = DrcRule::with_name(format!("netclass '{}' (diff pair)", nc.name));
                rule.set_implicit_source(DrcImplicitSource::NetClass);
                rule.condition = Some(DrcRuleCondition::new(format!(
                    "A.hasExactNetclass('{nc_name}') && A.inDiffPair('*')"
                )));
                let mut c = DrcConstraint::new(DrcConstraintType::TrackWidth);
                c.value.set_min(bds.track_min_width);
                c.value.set_opt(dp_width);
                rule.add_constraint(c);
                item_specific.push(rule);
            }

            if let Some(dp_gap) = nc.diff_pair_gap {
                let mut rule = DrcRule::with_name(format!("netclass '{}' (diff pair)", nc.name));
                rule.set_implicit_source(DrcImplicitSource::NetClass);
                rule.condition =
                    Some(DrcRuleCondition::new(format!("A.hasExactNetclass('{nc_name}')")));
                let mut c = DrcConstraint::new(DrcConstraintType::DiffPairGap);
                c.value.set_min(bds.min_clearance);
                c.value.set_opt(dp_gap);
                rule.add_constraint(c);
                item_specific.push(rule);

                if let Some(clearance) = nc.clearance {
                    if dp_gap < clearance {
                        let mut rule2 =
                            DrcRule::with_name(format!("netclass '{}' (diff pair)", nc.name));
                        rule2.set_implicit_source(DrcImplicitSource::NetClass);
                        rule2.condition = Some(DrcRuleCondition::new(format!(
                            "A.hasExactNetclass('{nc_name}') && AB.isCoupledDiffPair()"
                        )));
                        let mut c2 = DrcConstraint::new(DrcConstraintType::Clearance);
                        c2.value.set_min(dp_gap);
                        rule2.add_constraint(c2);
                        item_specific.push(rule2);
                    }
                }
            }

            if let Some(via_dia) = nc.via_diameter {
                let mut rule = DrcRule::with_name(format!("netclass '{}'", nc.name));
                rule.set_implicit_source(DrcImplicitSource::NetClass);
                rule.condition = Some(DrcRuleCondition::new(format!(
                    "A.hasExactNetclass('{nc_name}') && A.Via_Type != 'Micro'"
                )));
                let mut c = DrcConstraint::new(DrcConstraintType::ViaDiameter);
                c.value.set_min(bds.vias_min_size);
                c.value.set_opt(via_dia);
                rule.add_constraint(c);
                item_specific.push(rule);
            }

            if let Some(via_drill) = nc.via_drill {
                let mut rule = DrcRule::with_name(format!("netclass '{}'", nc.name));
                rule.set_implicit_source(DrcImplicitSource::NetClass);
                rule.condition = Some(DrcRuleCondition::new(format!(
                    "A.hasExactNetclass('{nc_name}') && A.Via_Type != 'Micro'"
                )));
                let mut c = DrcConstraint::new(DrcConstraintType::HoleSize);
                c.value.set_min(bds.min_through_drill);
                c.value.set_opt(via_drill);
                rule.add_constraint(c);
                item_specific.push(rule);
            }

            if let Some(uvia_dia) = nc.uvia_diameter {
                let mut rule = DrcRule::with_name(format!("netclass '{}' (uvia)", nc.name));
                rule.set_implicit_source(DrcImplicitSource::NetClass);
                rule.condition = Some(DrcRuleCondition::new(format!(
                    "A.hasExactNetclass('{nc_name}') && A.Via_Type == 'Micro'"
                )));
                let mut c = DrcConstraint::new(DrcConstraintType::ViaDiameter);
                // NOTE(kicad parity): the C++ calls SetMin twice here, the
                // second overwriting the first with the uvia diameter.
                c.value.set_min(uvia_dia);
                rule.add_constraint(c);
                item_specific.push(rule);
            }

            if let Some(uvia_drill) = nc.uvia_drill {
                let mut rule = DrcRule::with_name(format!("netclass '{}' (uvia)", nc.name));
                rule.set_implicit_source(DrcImplicitSource::NetClass);
                rule.condition = Some(DrcRuleCondition::new(format!(
                    "A.hasExactNetclass('{nc_name}') && A.Via_Type == 'Micro'"
                )));
                let mut c = DrcConstraint::new(DrcConstraintType::HoleSize);
                c.value.set_min(bds.micro_vias_min_drill);
                c.value.set_opt(uvia_drill);
                rule.add_constraint(c);
                item_specific.push(rule);
            }
        }

        // Clearance rules sorted by min clearance (so the right one fires when
        // A and B belong to different netclasses).
        clearance_rules.sort_by_key(|r| {
            r.constraints.first().map(|c| c.value.min()).unwrap_or(0)
        });

        for rule in clearance_rules {
            self.add_rule(rule);
        }
        for rule in item_specific {
            self.add_rule(rule);
        }
    }

    /// Keepout-area implicit rules (`addKeepoutZoneRule`).
    pub fn load_keepout_rules(&mut self, zones: &[KeepoutZoneInfo]) {
        for zone in zones {
            let name = match (&zone.parent_reference, zone.name.is_empty()) {
                (Some(refdes), true) => format!("keepout area of {refdes}"),
                (Some(refdes), false) => {
                    format!("keepout area '{}' of {refdes}", zone.name)
                }
                (None, true) => "keepout area".to_string(),
                (None, false) => format!("keepout area '{}'", zone.name),
            };

            let r = self.create_implicit_rule(&name, DrcImplicitSource::Keepout);
            self.rules[r].implicit_item_id = zone.uuid.clone();
            self.rules[r].condition = Some(DrcRuleCondition::new(format!(
                "A.intersectsArea('{}')",
                zone.uuid
            )));
            self.rules[r].layer_condition = zone.layer_set;

            let mut flags = 0;
            if zone.do_not_allow_tracks {
                flags |= DRC_DISALLOW_TRACKS;
            }
            if zone.do_not_allow_vias {
                flags |= DRC_DISALLOW_VIAS;
            }
            if zone.do_not_allow_pads {
                flags |= DRC_DISALLOW_PADS;
            }
            if zone.do_not_allow_zone_fills {
                flags |= DRC_DISALLOW_ZONES;
            }
            if zone.do_not_allow_footprints {
                flags |= DRC_DISALLOW_FOOTPRINTS;
            }

            let mut c = DrcConstraint::new(DrcConstraintType::Disallow);
            c.disallow_flags = flags;
            self.rules[r].add_constraint(c);
        }
    }

    fn add_min(&mut self, rule_index: usize, ct: DrcConstraintType, min: i32) {
        let mut c = DrcConstraint::new(ct);
        c.value.set_min(min);
        self.rules[rule_index].add_constraint(c);
    }

    /// `compileRules()`: build the constraint map. Conditions are compiled
    /// here (so the same condition is shared by all its constraints).
    pub fn compile_rules(&mut self) -> Result<(), Vec<String>> {
        self.constraint_map.clear();
        let mut errors = Vec::new();

        for (rule_index, rule) in self.rules.iter_mut().enumerate() {
            if let Some(cond) = rule.condition.as_mut() {
                if !cond.expression().is_empty() {
                    if let Err(msgs) = cond.compile() {
                        errors.extend(msgs);
                    }
                }
            }
            for cond in rule.constraints.iter_mut().filter_map(|c| c.test.as_mut()) {
                let _ = cond.compile();
            }

            for constraint in &rule.constraints {
                let mut c = constraint.clone();
                c.parent_rule = Some(rule_index);
                self.constraint_map
                    .entry(constraint.constraint_type)
                    .or_default()
                    .push(EngineConstraint {
                        layer_test: rule.layer_condition,
                        rule_index,
                        constraint: c,
                    });
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// `InitEngine( rule )`: install a single rule and compile.
    pub fn init_engine_single(&mut self, rule: DrcRule) -> Result<(), Vec<String>> {
        self.rules.clear();
        self.rules.push(rule);
        self.compile_rules()
    }

    /// `HasRulesForConstraintType( constraintID )`: does any compiled rule
    /// (explicit or implicit) carry a constraint of this type? The providers
    /// use it to skip a whole test ("No … constraints found. Tests not run.").
    pub fn has_rules_for_constraint_type(&self, constraint_type: DrcConstraintType) -> bool {
        self.constraint_map.get(&constraint_type).is_some_and(|entries| !entries.is_empty())
    }

    /// Port of the core of `DRC_ENGINE::EvalRules`: resolve the effective
    /// constraint of `constraint_type` for the item pair `(a, b)` on `layer`.
    ///
    /// This ports the rule-driven resolution path (winner-takes-all over the
    /// constraint map, layer matching, condition evaluation, min/opt/max
    /// merge, disallow masking, clearance clamping). The local-override and
    /// net-tie fast paths — which need per-item override data the Rust model
    /// doesn't yet carry — are omitted; see COVERAGE.md.
    pub fn eval_rules(
        &self,
        constraint_type: DrcConstraintType,
        a: Option<&DrcItem>,
        b: Option<&DrcItem>,
        layer: PcbLayerId,
    ) -> DrcConstraint {
        let mut constraint = DrcConstraint::new(constraint_type);

        let a_is_non_copper = a.map(|i| !i.is_on_copper_layer()).unwrap_or(false);
        let b_is_non_copper = b.map(|i| !i.is_on_copper_layer()).unwrap_or(false);

        // Net ties zero out the clearance between a net-tie footprint's
        // items and the nets they legitimately tie (`drc_engine.cpp`, "Handle
        // Footprint net ties").
        if constraint_type == DrcConstraintType::Clearance
            && !a_is_non_copper
            && !b_is_non_copper
        {
            let a_conn = a.map(|i| i.is_connected).unwrap_or(false);
            let b_conn = b.map(|i| i.is_connected).unwrap_or(false);
            let same_fp = match (a, b) {
                (Some(a), Some(b)) => {
                    a.parent_footprint_uuid.is_some()
                        && a.parent_footprint_uuid == b.parent_footprint_uuid
                }
                _ => false,
            };

            if (a_conn != b_conn) || same_fp {
                for (child, alt) in [(a, b), (b, a)] {
                    let (Some(child), Some(alt)) = (child, alt) else { continue };
                    if child.parent_footprint_uuid.is_none() || !alt.is_connected {
                        continue;
                    }
                    if let (Some(nets), Some(alt_net)) =
                        (&child.net_tie_allowed_nets, alt.net_code)
                    {
                        if nets.contains(&alt_net) {
                            constraint.name = "net tie".to_string();
                            constraint.value.set_min(0);
                            return constraint;
                        }
                    }
                }
            }
        }

        // Local overrides take precedence over everything *except* board
        // minimum clearance.
        if matches!(
            constraint_type,
            DrcConstraintType::Clearance | DrcConstraintType::HoleClearance
        ) {
            let override_a = a
                .filter(|_| !b_is_non_copper)
                .and_then(|i| i.clearance_override.map(|v| (v, i.clearance_override_source.clone())));
            let override_b = b
                .filter(|_| !a_is_non_copper)
                .and_then(|i| i.clearance_override.map(|v| (v, i.clearance_override_source.clone())));

            if override_a.is_some() || override_b.is_some() {
                let mut override_val = 0;
                let mut msg = String::new();

                if let Some((v, src)) = override_a {
                    override_val = v;
                    msg = src;
                }
                if let Some((v, src)) = override_b {
                    if v > override_val {
                        override_val = v;
                        msg = src;
                    }
                }

                if override_val != 0 {
                    if constraint_type == DrcConstraintType::Clearance {
                        if override_val < self.min_clearance {
                            override_val = self.min_clearance;
                            msg = "board minimum".to_string();
                        }
                    } else if override_val < self.hole_clearance {
                        override_val = self.hole_clearance;
                        msg = "board minimum hole".to_string();
                    }

                    constraint.name = msg;
                    constraint.value.set_min(override_val);
                    return constraint;
                }
            }
        }

        let Some(entries) = self.constraint_map.get(&constraint_type) else {
            return constraint;
        };

        // Copied for the rule conditions on first use, then shared by all.
        let shared = std::cell::OnceCell::new();
        for entry in entries {
            self.process_constraint(
                entry,
                &mut constraint,
                (a, b, &shared),
                layer,
                a_is_non_copper,
                b_is_non_copper,
            );
        }

        // Explicit (non-implicit) winning rules are returned as-is.
        if let Some(idx) = constraint.parent_rule {
            if !self.rules[idx].is_implicit() {
                return constraint;
            }
        }

        // "Unfortunately implicit rules don't work for local clearances (such
        // as zones) because they have to be max'ed with netclass values":
        // the C++ post-pass for CLEARANCE_CONSTRAINT (drc_engine.cpp:1932).
        if constraint_type == DrcConstraintType::Clearance {
            let global = constraint.value.min();
            let mut clearance = global;

            for item in [a, b].into_iter().flatten() {
                if let Some(local) = item.local_clearance {
                    if local > clearance {
                        clearance = local;
                        constraint.parent_rule = None;
                        constraint.name = item.local_clearance_source.to_string();
                        constraint.value.set_min(clearance);
                    }
                }
            }

            if !a_is_non_copper && !b_is_non_copper && clearance < self.min_clearance {
                constraint.parent_rule = None;
                constraint.name = "board minimum".to_string();
                constraint.value.set_min(self.min_clearance);
            }

            return constraint;
        }

        // DIFF_PAIR_GAP is clamped to the board minimum clearance too.
        if constraint_type == DrcConstraintType::DiffPairGap
            && constraint.value.min() < self.min_clearance
        {
            constraint.parent_rule = None;
            constraint.name = "board minimum".to_string();
            constraint.value.set_min(self.min_clearance);
        }

        constraint
    }

    #[allow(clippy::too_many_arguments)]
    fn process_constraint(
        &self,
        entry: &EngineConstraint,
        out: &mut DrcConstraint,
        (a, b, shared): (
            Option<&DrcItem>,
            Option<&DrcItem>,
            &std::cell::OnceCell<SharedItems>,
        ),
        layer: PcbLayerId,
        a_is_non_copper: bool,
        b_is_non_copper: bool,
    ) {
        let rule = &self.rules[entry.rule_index];
        let implicit = rule.is_implicit();
        let c = &entry.constraint;

        // Clearance rules are ignored when either item is non-copper.
        if c.constraint_type == DrcConstraintType::Clearance
            && (a_is_non_copper || b_is_non_copper)
        {
            return;
        }

        // Disallow constraints: mask down to the item's type.
        if c.constraint_type == DrcConstraintType::Disallow {
            let Some(item) = a else {
                return;
            };
            let mask = disallow_mask(item);
            if c.disallow_flags & mask == 0 {
                return;
            }
            let item_layers = item.layer_set;
            if (entry.layer_test & item_layers).count() == 0 {
                return;
            }
        }

        // Layer matching.
        let pcb_layer = layer != PcbLayerId::UndefinedLayer;
        if (pcb_layer && !entry.layer_test.test(layer))
            || (self.enabled_layers & entry.layer_test).count() == 0
        {
            return;
        }

        // Hole-to-hole only applies between two holes.
        if c.constraint_type == DrcConstraintType::HoleToHole {
            let a_hole = a.map(|i| i.has_hole).unwrap_or(false);
            let b_hole = b.map(|i| i.has_hole).unwrap_or(false);
            if !a_hole || !b_hole {
                return;
            }
        }

        // Condition evaluation.
        let cond_satisfied = match &rule.condition {
            None => true,
            Some(cond) if cond.expression().is_empty() => true,
            Some(cond) => cond.evaluate_for_shared(
                shared.get_or_init(|| SharedItems::new(a, b)),
                c.constraint_type,
                layer,
                self.geometry.clone(),
            ),
        };

        if !cond_satisfied {
            return;
        }

        if c.constraint_type == DrcConstraintType::Assertion {
            // Assertions don't merge values; nothing to apply.
            out.set_parent_rule_info(entry.rule_index, rule.name.clone(), implicit, rule.severity);
            return;
        }

        self.apply_constraint(out, c, entry.rule_index, rule, implicit);
    }

    fn apply_constraint(
        &self,
        out: &mut DrcConstraint,
        c: &DrcConstraint,
        rule_index: usize,
        rule: &DrcRule,
        implicit: bool,
    ) {
        if c.value.has_min() {
            out.implicit_min = implicit;
            out.value.set_min(c.value.min());
        }
        if c.value.has_opt() {
            out.value.set_opt(c.value.opt());
        }
        if c.value.has_max() {
            out.value.set_max(c.value.max());
        }

        // Clamp clearance-family minimums to MAXIMUM_CLEARANCE.
        if matches!(
            c.constraint_type,
            DrcConstraintType::Clearance
                | DrcConstraintType::CourtyardClearance
                | DrcConstraintType::SilkClearance
                | DrcConstraintType::HoleClearance
                | DrcConstraintType::EdgeClearance
                | DrcConstraintType::PhysicalClearance
                | DrcConstraintType::PhysicalHoleClearance
        ) && out.value.min() > MAXIMUM_CLEARANCE
        {
            out.value.set_min(MAXIMUM_CLEARANCE);
        }

        out.disallow_flags = c.disallow_flags;
        out.zone_connection = c.zone_connection;
        out.set_options_from_other(c);
        out.set_parent_rule_info(rule_index, rule.name.clone(), implicit, rule.severity);
    }
}

/// `DISALLOW` type-masking from `processConstraint`.
fn disallow_mask(item: &DrcItem) -> i32 {
    use crate::drc_rule::*;
    use crate::item::{KicadT, ViaKind};

    // NOTE(kicad parity): the HOLE_PROXY flag is modeled as the explicit
    // `is_hole_proxy` field on the snapshot (the C++ flips a flag on the live
    // item); a hole-proxy snapshot masks to DRC_DISALLOW_HOLES regardless of
    // the underlying item type.
    if item.is_hole_proxy {
        return DRC_DISALLOW_HOLES;
    }

    match item.effective_type() {
        Some(KicadT::Via) => match item.via_kind {
            Some(ViaKind::Micro) => DRC_DISALLOW_MICRO_VIAS,
            Some(ViaKind::Blind) => DRC_DISALLOW_BLIND_VIAS,
            Some(ViaKind::Buried) => DRC_DISALLOW_BURIED_VIAS,
            _ => DRC_DISALLOW_THROUGH_VIAS,
        },
        Some(KicadT::Trace) | Some(KicadT::Arc) => DRC_DISALLOW_TRACKS,
        Some(KicadT::Pad) => DRC_DISALLOW_PADS,
        Some(KicadT::Footprint) => DRC_DISALLOW_FOOTPRINTS,
        Some(KicadT::Shape) | Some(KicadT::Barcode) => DRC_DISALLOW_GRAPHICS,
        Some(KicadT::Field) | Some(KicadT::Text) | Some(KicadT::TextBox) | Some(KicadT::Table) => {
            DRC_DISALLOW_TEXTS
        }
        Some(KicadT::Zone) => {
            if item.is_teardrop {
                DRC_DISALLOW_TRACKS
            } else {
                DRC_DISALLOW_ZONES
            }
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ports the numbered-suffix path of MatchDpSuffix (drc_engine.cpp:2379):
    // digits/underscores before the polarity char are part of the suffix.
    #[test]
    fn match_dp_suffix_numbered() {
        let m = match_dp_suffix("DATA_P0");
        assert_eq!(m.polarity, 1);
        assert_eq!(m.complement_net, "DATA_N0");

        let m = match_dp_suffix("DATA_N12");
        assert_eq!(m.polarity, -1);
        assert_eq!(m.complement_net, "DATA_P12");
    }

    #[test]
    fn match_dp_suffix_non_pair() {
        assert_eq!(match_dp_suffix("VCC").polarity, 0);
        assert_eq!(match_dp_suffix("").polarity, 0);
    }
}
