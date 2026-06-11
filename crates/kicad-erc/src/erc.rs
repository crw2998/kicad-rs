//! Port of `eeschema/erc/erc.cpp` (`ERC_TESTER`) and the connection-graph ERC
//! checks (`eeschema/connection_graph.cpp` `ercCheck*` / `RunERC`).
//!
//! The checks run against a built [`ConnectionGraph`]. Each reported problem
//! becomes a [`Violation`] carrying the error code, the reporting sheet and
//! the marker position, plus the affected items (by UUID) so a report can be
//! produced and an oracle multiset compared.
//!
//! Deferred checks (documented in COVERAGE.md): everything that needs symbol
//! library tables (`TestLibSymbolIssues`, `TestFootprintLinkIssues`,
//! `TestFootprintFilters`, `TestMultiunitFootprints` footprint compare),
//! simulation models (`TestSimModelIssues`), text-variable expansion
//! (`TestTextVars`, `TestFieldNameWhitespace` resolution), rule areas, and the
//! master-only net-chain cross-net pin-to-pin phase.

use std::collections::{BTreeMap, HashMap, HashSet};

use kicad_core::kiid::Kiid;
use kicad_math::vector2d::Vector2I;
use kicad_sch::pin_type::ElectricalPinType;
use kicad_sch_conn::connection_graph::{ConnectionGraph, ItemKind, Priority, SgId};
use kicad_sch_conn::sch_connection::{ItemId, SheetKey};
use kicad_sch_conn::string_utils::{str_num_cmp, escape_string_netname};

use crate::dangling::{self, DanglingState};
use crate::erc_settings::{pin_type_display_text, pin_type_weight, ErceT, ErcSettings, PinError};

/// A single ERC violation.
#[derive(Debug, Clone)]
pub struct Violation {
    /// The ERC error code.
    pub code: ErceT,
    /// The sheet the marker is reported on (`SetSheetSpecificPath`, or the
    /// main item's sheet). Index into the graph's sheet list.
    pub sheet: SheetKey,
    /// The marker position (`SCH_MARKER` position), internal nm.
    pub pos: Vector2I,
    /// UUIDs of the affected items, in `SetItems` order (main first).
    pub item_uuids: Vec<Kiid>,
    /// The per-violation message (`SetErrorMessage`); empty for the default.
    pub message: String,
}

/// Pin types that drive ordinary input pins (`erc.cpp:117` `DrivingPinTypes`).
fn is_driving_pin_type(t: ElectricalPinType) -> bool {
    matches!(
        t,
        ElectricalPinType::Output
            | ElectricalPinType::PowerOut
            | ElectricalPinType::Passive
            | ElectricalPinType::Tristate
            | ElectricalPinType::Bidi
    )
}

/// Pin types that drive power-input pins (`erc.cpp:129`).
fn is_driving_power_pin_type(t: ElectricalPinType) -> bool {
    t == ElectricalPinType::PowerOut
}

/// Pin types that require a driver elsewhere (`erc.cpp:135` `DrivenPinTypes`).
fn is_driven_pin_type(t: ElectricalPinType) -> bool {
    matches!(t, ElectricalPinType::Input | ElectricalPinType::PowerIn)
}

/// The ERC runner: owns the violation list and a per-sheet dangling cache.
pub struct ErcRunner<'g, 'a> {
    graph: &'g ConnectionGraph<'a>,
    settings: &'g ErcSettings,
    show_all_errors: bool,
    violations: Vec<Violation>,
    dangling_cache: HashMap<SheetKey, DanglingState>,
}

impl<'g, 'a> ErcRunner<'g, 'a> {
    pub fn new(
        graph: &'g ConnectionGraph<'a>,
        settings: &'g ErcSettings,
        show_all_errors: bool,
    ) -> Self {
        ErcRunner {
            graph,
            settings,
            show_all_errors,
            violations: Vec::new(),
            dangling_cache: HashMap::new(),
        }
    }

    fn dangling(&mut self, sheet: SheetKey) -> &DanglingState {
        self.dangling_cache
            .entry(sheet)
            .or_insert_with(|| dangling::compute(self.graph, sheet))
    }

    fn uuid(&self, item: ItemId) -> Kiid {
        *self.graph.item_uuid(item)
    }

    fn push(&mut self, v: Violation) {
        self.violations.push(v);
    }

    /// Run every ported, headless check (mirrors `ERC_TESTER::RunTests` +
    /// `CONNECTION_GRAPH::RunERC`), then return the collected violations.
    pub fn run(mut self) -> Vec<Violation> {
        let s = self.settings;

        if s.is_test_enabled(ErceT::DuplicateSheetName) {
            self.test_duplicate_sheet_names();
        }

        // Connection-graph subgraph checks (CONNECTION_GRAPH::RunERC).
        self.run_connection_graph_erc();

        if s.is_test_enabled(ErceT::DifferentUnitNet) {
            self.test_mult_unit_pin_conflicts();
        }

        if s.is_test_enabled(ErceT::DuplicatePinError) {
            self.test_duplicate_pin_nets();
        }

        if s.is_test_enabled(ErceT::PinToPinError)
            || s.is_test_enabled(ErceT::PinToPinWarning)
            || s.is_test_enabled(ErceT::PowerpinNotDriven)
            || s.is_test_enabled(ErceT::PinNotDriven)
        {
            self.test_pin_to_pin();
        }

        if s.is_test_enabled(ErceT::GroundPinNotGround) {
            self.test_ground_pins();
        }

        if s.is_test_enabled(ErceT::StackedPinSyntax) {
            self.test_stacked_pin_notation();
        }

        if s.is_test_enabled(ErceT::SimilarLabels)
            || s.is_test_enabled(ErceT::SimilarPower)
            || s.is_test_enabled(ErceT::SimilarLabelAndPower)
        {
            self.test_similar_labels();
        }

        if s.is_test_enabled(ErceT::SameLocalGlobalLabel)
            || s.is_test_enabled(ErceT::SameLocalGlobalPower)
        {
            self.test_same_local_global_label();
        }

        if s.is_test_enabled(ErceT::EndpointOffGrid) {
            self.test_off_grid_endpoints();
        }

        if s.is_test_enabled(ErceT::FourWayJunction) {
            self.test_four_way_junction();
        }

        if s.is_test_enabled(ErceT::LabelMultipleWires) {
            self.test_label_multiple_wires();
        }

        if s.is_test_enabled(ErceT::DifferentUnitFp) {
            self.test_multiunit_footprints();
        }

        if s.is_test_enabled(ErceT::MissingUnit)
            || s.is_test_enabled(ErceT::MissingInputPin)
            || s.is_test_enabled(ErceT::MissingPowerInputPin)
            || s.is_test_enabled(ErceT::MissingBidiPin)
        {
            self.test_missing_units();
        }

        self.violations
    }

    // ===================================================================
    // connection_graph.cpp ERC checks (CONNECTION_GRAPH::RunERC)
    // ===================================================================

    fn run_connection_graph_erc(&mut self) {
        let graph = self.graph;
        let s = self.settings;

        // seenDriverInstances: skip duplicate driver subgraphs.
        let mut seen_drivers: HashSet<ItemId> = HashSet::new();

        let sg_count = graph.subgraphs.len();
        for sg in 0..sg_count {
            let subgraph = &graph.subgraphs[sg];
            if subgraph.absorbed {
                continue;
            }
            if let Some(d) = subgraph.driver {
                if seen_drivers.contains(&d) {
                    continue;
                }
                seen_drivers.insert(d);
            }

            if s.is_test_enabled(ErceT::DriverConflict) {
                self.erc_check_multiple_drivers(sg);
            }
            if s.is_test_enabled(ErceT::BusToNetConflict) {
                self.erc_check_bus_to_net_conflicts(sg);
            }
            if s.is_test_enabled(ErceT::BusEntryConflict) {
                self.erc_check_bus_to_bus_entry_conflicts(sg);
            }
            if s.is_test_enabled(ErceT::BusToBusConflict) {
                self.erc_check_bus_to_bus_conflicts(sg);
            }
            if s.is_test_enabled(ErceT::WireDangling) {
                self.erc_check_floating_wires(sg);
            }
            if s.is_test_enabled(ErceT::UnconnectedWireEndpoint) {
                self.erc_check_dangling_wire_endpoints(sg);
            }
            if s.is_test_enabled(ErceT::NoconnectConnected)
                || s.is_test_enabled(ErceT::NoconnectNotConnected)
                || s.is_test_enabled(ErceT::PinNotConnected)
            {
                self.erc_check_no_connects(sg);
            }
            if s.is_test_enabled(ErceT::LabelNotConnected)
                || s.is_test_enabled(ErceT::LabelSinglePin)
            {
                self.erc_check_labels(sg);
            }
        }

        if s.is_test_enabled(ErceT::LabelNotConnected) {
            self.erc_check_directive_labels();
        }
        if s.is_test_enabled(ErceT::HierachicalLabel) || s.is_test_enabled(ErceT::PinNotConnected) {
            self.erc_check_hier_sheets();
        }
        if s.is_test_enabled(ErceT::SingleGlobalLabel) {
            self.erc_check_single_global_label();
        }
    }

    /// `ercCheckMultipleDrivers` (`connection_graph.cpp:5083`).
    fn erc_check_multiple_drivers(&mut self, sg: SgId) {
        let graph = self.graph;
        let subgraph = &graph.subgraphs[sg];
        if !subgraph.multiple_drivers {
            return;
        }
        let Some(primary) = subgraph.driver else {
            return;
        };
        let sheet = subgraph.sheet;

        let drivers: Vec<ItemId> = subgraph.drivers.iter().copied().collect();
        for driver in drivers {
            if driver == primary {
                continue;
            }
            let is_conflict_kind = matches!(
                graph.item_kind(driver),
                ItemKind::GlobalLabel { .. } | ItemKind::HierLabel { .. } | ItemKind::Label { .. }
            ) || (matches!(graph.item_kind(driver), ItemKind::SymbolPin { .. })
                && graph.pin_is_power_item(driver));

            if !is_conflict_kind {
                continue;
            }

            let primary_name = graph.driver_display_name(sg, primary);
            let secondary_name = graph.driver_display_name(sg, driver);
            if primary_name == secondary_name {
                continue;
            }

            let msg = format!(
                "Both {} and {} are attached to the same items; {} will be used in the netlist",
                primary_name, secondary_name, primary_name
            );
            let pos = graph.arena[driver].points[0];
            self.push(Violation {
                code: ErceT::DriverConflict,
                sheet,
                pos,
                item_uuids: vec![self.uuid(primary), self.uuid(driver)],
                message: msg,
            });
            return;
        }
    }

    /// `ercCheckBusToNetConflicts` (`connection_graph.cpp:5127`).
    fn erc_check_bus_to_net_conflicts(&mut self, sg: SgId) {
        let graph = self.graph;
        let subgraph = &graph.subgraphs[sg];
        let sheet = subgraph.sheet;

        let mut net_item: Option<ItemId> = None;
        let mut bus_item: Option<ItemId> = None;

        for &item in &subgraph.items {
            match graph.item_kind(item) {
                ItemKind::Wire { .. } => {
                    if net_item.is_none() {
                        net_item = Some(item);
                    }
                }
                ItemKind::Bus { .. } => {
                    if bus_item.is_none() {
                        bus_item = Some(item);
                    }
                }
                ItemKind::Label { .. }
                | ItemKind::GlobalLabel { .. }
                | ItemKind::SheetPin { .. }
                | ItemKind::HierLabel { .. } => {
                    let text = escape_string_netname(&graph.label_text(item));
                    let is_bus = kicad_sch_conn::sch_connection::is_bus_label(&text);
                    if is_bus {
                        if bus_item.is_none() {
                            bus_item = Some(item);
                        }
                    } else if net_item.is_none() {
                        net_item = Some(item);
                    }
                }
                _ => {}
            }
        }

        if let (Some(net), Some(bus)) = (net_item, bus_item) {
            let pos = graph.arena[net].points[0];
            self.push(Violation {
                code: ErceT::BusToNetConflict,
                sheet,
                pos,
                item_uuids: vec![self.uuid(net), self.uuid(bus)],
                message: String::new(),
            });
        }
    }

    /// `ercCheckBusToBusConflicts` (`connection_graph.cpp:5187`).
    fn erc_check_bus_to_bus_conflicts(&mut self, sg: SgId) {
        let graph = self.graph;
        let subgraph = &graph.subgraphs[sg];
        let sheet = subgraph.sheet;

        let mut label: Option<ItemId> = None;
        let mut port: Option<ItemId> = None;

        for &item in &subgraph.items {
            match graph.item_kind(item) {
                ItemKind::GlobalLabel { .. } | ItemKind::Label { .. }
                    if label.is_none() && graph.item_connection_is_bus(item, sheet) =>
                {
                    label = Some(item);
                }
                ItemKind::SheetPin { .. } | ItemKind::HierLabel { .. }
                    if port.is_none() && graph.item_connection_is_bus(item, sheet) =>
                {
                    port = Some(item);
                }
                _ => {}
            }
        }

        if let (Some(label), Some(port)) = (label, port) {
            let lmembers = graph.connection_member_names(label, sheet);
            let pmembers = graph.connection_member_names(port, sheet);
            let mut matched = false;
            'outer: for m in &lmembers {
                for t in &pmembers {
                    if m == t {
                        matched = true;
                        break 'outer;
                    }
                }
            }

            if !matched {
                let pos = graph.arena[label].points[0];
                self.push(Violation {
                    code: ErceT::BusToBusConflict,
                    sheet,
                    pos,
                    item_uuids: vec![self.uuid(label), self.uuid(port)],
                    message: String::new(),
                });
            }
        }
    }

    /// `ercCheckBusToBusEntryConflicts` (`connection_graph.cpp:5252`).
    fn erc_check_bus_to_bus_entry_conflicts(&mut self, sg: SgId) {
        let graph = self.graph;
        let subgraph = &graph.subgraphs[sg];
        let sheet = subgraph.sheet;

        if subgraph.driver_connection.is_none() {
            return;
        }

        let mut bus_entry: Option<ItemId> = None;
        for &item in &subgraph.items {
            if matches!(graph.item_kind(item), ItemKind::BusWireEntry { .. }) && bus_entry.is_none()
            {
                bus_entry = Some(item);
            }
        }

        let Some(bus_entry) = bus_entry else {
            return;
        };
        let Some(bus_wire) = graph.bus_entry_connected_bus(bus_entry) else {
            return;
        };

        let entry_conn = graph.item_conn(bus_entry, sheet);
        let wire_conn = graph.item_conn(bus_wire, sheet);
        if entry_conn.is_none() || wire_conn.is_none() {
            return;
        }
        if !matches!(graph.item_kind(bus_wire), ItemKind::Bus { .. } | ItemKind::Wire { .. }) {
            return;
        }

        let mut conflict = true;

        let bus_name = graph.item_connection_name(bus_wire, sheet).unwrap_or_default();

        let mut test_names: HashSet<String> = HashSet::new();
        if let Some(fln) = graph.item_connection_full_local_name(bus_entry, sheet) {
            test_names.insert(fln);
        }
        let base_name = graph
            .sheets()
            .paths[sheet]
            .path_human_readable(graph.schematic(), false, false);
        for &driver in &subgraph.drivers {
            test_names.insert(format!(
                "{}{}",
                base_name,
                graph.driver_display_name(sg, driver)
            ));
        }

        for member in graph.bus_member_full_local_names(bus_wire, sheet) {
            if test_names.contains(&member) {
                conflict = false;
            }
        }

        // Suppress if overridden by a higher-priority driver.
        if conflict && graph.subgraph_driver_priority(sg) >= Priority::GlobalPowerPin {
            conflict = false;
        }

        if conflict {
            let net_name = graph
                .subgraph_driver_connection_name(sg)
                .unwrap_or_default();
            let msg = format!(
                "Net {} is graphically connected to bus {} but is not a member of that bus",
                kicad_sch_conn::string_utils::unescape_string(&net_name),
                kicad_sch_conn::string_utils::unescape_string(&bus_name),
            );
            let pos = graph.arena[bus_entry].points[0];
            self.push(Violation {
                code: ErceT::BusEntryConflict,
                sheet,
                pos,
                item_uuids: vec![self.uuid(bus_entry), self.uuid(bus_wire)],
                message: msg,
            });
        }
    }

    /// `ercCheckFloatingWires` (`connection_graph.cpp:5720`).
    fn erc_check_floating_wires(&mut self, sg: SgId) {
        let graph = self.graph;
        let subgraph = &graph.subgraphs[sg];
        if subgraph.driver.is_some() {
            return;
        }
        let sheet = subgraph.sheet;

        let mut wires: Vec<ItemId> = Vec::new();
        for &item in &subgraph.items {
            match graph.item_kind(item) {
                ItemKind::Wire { .. } | ItemKind::BusWireEntry { .. } => wires.push(item),
                _ => {}
            }
        }

        if !wires.is_empty() {
            let pos = graph.arena[wires[0]].points[0];
            let uuids: Vec<Kiid> = wires.iter().take(4).map(|&w| self.uuid(w)).collect();
            self.push(Violation {
                code: ErceT::WireDangling,
                sheet,
                pos,
                item_uuids: uuids,
                message: String::new(),
            });
        }
    }

    /// `ercCheckDanglingWireEndpoints` (`connection_graph.cpp:5652`).
    fn erc_check_dangling_wire_endpoints(&mut self, sg: SgId) {
        let graph = self.graph;
        let sheet = graph.subgraphs[sg].sheet;
        let items: Vec<ItemId> = graph.subgraphs[sg].items.iter().copied().collect();

        for item in items {
            match graph.item_kind(item) {
                ItemKind::Wire { .. } => {
                    let d = self.dangling(sheet);
                    let start_dangling = d.start_dangling(item);
                    let end_dangling = d.end_dangling(item);
                    if start_dangling {
                        let loc = graph.arena[item].points[0];
                        self.push(Violation {
                            code: ErceT::UnconnectedWireEndpoint,
                            sheet,
                            pos: loc,
                            item_uuids: vec![self.uuid(item)],
                            message: "Unconnected wire endpoint".to_string(),
                        });
                    }
                    if end_dangling {
                        let loc = graph.arena[item].points[1];
                        self.push(Violation {
                            code: ErceT::UnconnectedWireEndpoint,
                            sheet,
                            pos: loc,
                            item_uuids: vec![self.uuid(item)],
                            message: "Unconnected wire endpoint".to_string(),
                        });
                    }
                }
                ItemKind::BusWireEntry { .. } => {
                    let d = self.dangling(sheet);
                    let start_dangling = d.start_dangling(item);
                    let end_dangling = d.end_dangling(item);
                    let pts = graph.arena[item].points.clone();
                    if start_dangling {
                        self.push(Violation {
                            code: ErceT::UnconnectedWireEndpoint,
                            sheet,
                            pos: pts[0],
                            item_uuids: vec![self.uuid(item)],
                            message: "Unconnected wire to bus entry".to_string(),
                        });
                    }
                    if end_dangling {
                        if let Some(&p) = pts.get(1) {
                            self.push(Violation {
                                code: ErceT::UnconnectedWireEndpoint,
                                sheet,
                                pos: p,
                                item_uuids: vec![self.uuid(item)],
                                message: "Unconnected wire to bus entry".to_string(),
                            });
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// `ercCheckNoConnects` (`connection_graph.cpp:5356`).
    fn erc_check_no_connects(&mut self, sg: SgId) {
        let graph = self.graph;
        let s = self.settings;
        let sheet = graph.subgraphs[sg].sheet;

        let net_name = graph.resolved_subgraph_name(sg);

        // Collect unique pins/labels across this net's subgraphs.
        let mut unique_pins: Vec<ItemId> = Vec::new();
        let mut unique_labels: Vec<ItemId> = Vec::new();
        let mut pin_for_marker: Option<ItemId> = None;

        let process = |graph: &ConnectionGraph,
                       psg: SgId,
                       is_this: bool,
                       unique_pins: &mut Vec<ItemId>,
                       unique_labels: &mut Vec<ItemId>,
                       pin_for_marker: &mut Option<ItemId>| {
            for &item in &graph.subgraphs[psg].items {
                match graph.item_kind(item) {
                    ItemKind::SymbolPin { .. } => {
                        if is_this {
                            *pin_for_marker = Some(item);
                        }
                        let stacked = unique_pins
                            .iter()
                            .any(|&p| graph.pins_are_stacked(item, p));
                        if !stacked {
                            unique_pins.push(item);
                        }
                    }
                    ItemKind::Label { .. }
                    | ItemKind::GlobalLabel { .. }
                    | ItemKind::HierLabel { .. } => {
                        unique_labels.push(item);
                    }
                    _ => {}
                }
            }
        };

        let related: Vec<SgId> = graph
            .net_name_to_subgraphs()
            .get(&net_name)
            .cloned()
            .unwrap_or_else(|| vec![sg]);

        for &psg in &related {
            process(
                graph,
                psg,
                psg == sg,
                &mut unique_pins,
                &mut unique_labels,
                &mut pin_for_marker,
            );
        }

        let subgraph = &graph.subgraphs[sg];

        if let Some(nc) = subgraph.no_connect {
            // Suppress hier-only no-connect.
            if !subgraph.hier_pins.is_empty() || !subgraph.hier_ports.is_empty() {
                let mut clean = true;
                for &item in &subgraph.items {
                    if matches!(
                        graph.item_kind(item),
                        ItemKind::SymbolPin { .. }
                            | ItemKind::Label { .. }
                            | ItemKind::GlobalLabel { .. }
                            | ItemKind::DirectiveLabel { .. }
                    ) {
                        clean = false;
                        break;
                    }
                }
                if clean {
                    return;
                }
            }

            let nc_pos = graph.arena[nc].points[0];

            for &hp in &subgraph.hier_pins {
                if graph.arena[hp].points[0] == nc_pos {
                    return;
                }
            }
            for &hl in &subgraph.hier_ports {
                if graph.arena[hl].points[0] == nc_pos {
                    return;
                }
            }
            // A NC pin overlapping the no-connect: suppress.
            for (pid, pd) in graph.arena_items() {
                if pd.screen == graph.arena[nc].screen
                    && matches!(pd.kind, ItemKind::SymbolPin { .. })
                    && pd.points[0] == nc_pos
                    && graph.pin_type(pid) == Some(ElectricalPinType::Nc)
                {
                    return;
                }
            }

            if unique_pins.len() > 1 && s.is_test_enabled(ErceT::NoconnectConnected) {
                let (pos, uuids) = if let Some(pin) = pin_for_marker {
                    (
                        graph.arena[pin].points[0],
                        vec![self.uuid(pin), self.uuid(nc)],
                    )
                } else {
                    (graph.arena[nc].points[0], vec![self.uuid(nc)])
                };
                self.push(Violation {
                    code: ErceT::NoconnectConnected,
                    sheet,
                    pos,
                    item_uuids: uuids,
                    message: String::new(),
                });
            }

            if unique_pins.is_empty()
                && unique_labels.is_empty()
                && s.is_test_enabled(ErceT::NoconnectNotConnected)
            {
                self.push(Violation {
                    code: ErceT::NoconnectNotConnected,
                    sheet,
                    pos: nc_pos,
                    item_uuids: vec![self.uuid(nc)],
                    message: String::new(),
                });
            }
        } else {
            // No no-connect: check for an isolated single pin.
            let mut has_other_connections = false;
            let mut pins: Vec<ItemId> = Vec::new();

            for &item in &subgraph.items {
                match graph.item_kind(item) {
                    ItemKind::SymbolPin { .. } => {
                        if !has_other_connections
                            && !pins.is_empty()
                            && !graph.pin_symbol_is_power(item)
                        {
                            for &other in &pins {
                                if !graph.pins_are_stacked(item, other) {
                                    has_other_connections = true;
                                    break;
                                }
                            }
                        }
                        pins.push(item);
                    }
                    _ => {
                        if graph.get_driver_priority(item) != Priority::None {
                            has_other_connections = true;
                        }
                    }
                }
            }

            let mut pin = pins.first().copied();
            for &test in &pins {
                // Prefer a real component's power-in pin.
                if graph.pin_type(test) == Some(ElectricalPinType::PowerIn)
                    && !graph.pin_is_power_item(test)
                {
                    pin = Some(test);
                    break;
                }
            }

            // Power-input pins connected by net name to a global/local label.
            if let Some(p) = pin {
                let lib_parent_power = graph.pin_symbol_is_power(p);
                if !has_other_connections && !graph.pin_is_power_item(p) && !lib_parent_power {
                    let name = graph.item_connection_name(p, sheet).unwrap_or_default();
                    let local_name =
                        graph.item_connection_local_name(p, sheet).unwrap_or_default();
                    if graph.global_label_cache_contains(&name)
                        || graph.local_label_cache_contains(sheet, &local_name)
                    {
                        has_other_connections = true;
                    }
                }
            }

            if let Some(p) = pin {
                if !has_other_connections
                    && graph.pin_type(p) != Some(ElectricalPinType::Nc)
                    && graph.pin_type(p) != Some(ElectricalPinType::Nic)
                    && s.is_test_enabled(ErceT::PinNotConnected)
                {
                    let pos = graph.arena[p].points[0];
                    self.push(Violation {
                        code: ErceT::PinNotConnected,
                        sheet,
                        pos,
                        item_uuids: vec![self.uuid(p)],
                        message: String::new(),
                    });
                }
            }

            // Multiple pins: flag dangling power-symbol pins.
            if pins.len() > 1 {
                for &test in &pins {
                    if graph.pin_symbol_is_power(test)
                        && graph.connected_items_empty(test, sheet)
                        && s.is_test_enabled(ErceT::PinNotConnected)
                    {
                        let pos = graph.arena[test].points[0];
                        self.push(Violation {
                            code: ErceT::PinNotConnected,
                            sheet,
                            pos,
                            item_uuids: vec![self.uuid(test)],
                            message: String::new(),
                        });
                    }
                }
            }
        }
    }

    /// `ercCheckLabels` (`connection_graph.cpp:5781`).
    fn erc_check_labels(&mut self, sg: SgId) {
        let graph = self.graph;
        let s = self.settings;
        let subgraph = &graph.subgraphs[sg];

        if subgraph.driver_connection.is_none() {
            return;
        }
        // Buses excluded.
        if graph.subgraph_driver_is_bus(sg) {
            return;
        }
        let sheet = subgraph.sheet;
        let mut has_nc = subgraph.no_connect.is_some();

        let pin_count = subgraph
            .items
            .iter()
            .filter(|&&i| matches!(graph.item_kind(i), ItemKind::SymbolPin { .. }))
            .count();

        let mut label_items: Vec<ItemId> = Vec::new();
        let mut pending: Vec<Violation> = Vec::new();

        for &item in &subgraph.items {
            match graph.item_kind(item) {
                ItemKind::Label { .. }
                | ItemKind::GlobalLabel { .. }
                | ItemKind::HierLabel { .. } => {
                    label_items.push(item);
                    if self.dangling(sheet).label_is_dangling(item) {
                        if s.is_test_enabled(ErceT::LabelNotConnected) {
                            let pos = self.graph.arena[item].points[0];
                            self.push(Violation {
                                code: ErceT::LabelNotConnected,
                                sheet,
                                pos,
                                item_uuids: vec![self.uuid(item)],
                                message: String::new(),
                            });
                        }
                        return;
                    }
                }
                _ => {}
            }
        }

        if label_items.is_empty() {
            return;
        }

        let graph = self.graph;
        let subgraph = &graph.subgraphs[sg];

        // Bus-parent no-connect propagation.
        let mut bus_member_siblings: HashSet<SgId> = HashSet::new();
        for parents in subgraph.bus_parents.values() {
            for &bp in parents {
                if graph.subgraphs[bp].no_connect.is_some() {
                    has_nc = true;
                }
                let mut hp = graph.subgraphs[bp].hier_parent;
                while let Some(p) = hp {
                    if graph.subgraphs[p].no_connect.is_some() {
                        has_nc = true;
                    }
                    hp = graph.subgraphs[p].hier_parent;
                }
                let _ = &mut bus_member_siblings;
            }
        }

        let net_name = graph.resolved_subgraph_name(sg);

        // Labels with >1 pin are naming segments: skip.
        if pin_count > 1 {
            return;
        }

        for &text in &label_items {
            let type_is_local = matches!(graph.item_kind(text), ItemKind::Label { .. });

            let mut all_pins = pin_count;
            let mut local_pins = pin_count;
            let mut has_local_hierarchy = false;

            if !subgraph.hier_pins.is_empty() || !subgraph.hier_ports.is_empty() {
                let mut unique_ports: HashSet<String> = HashSet::new();
                for &port in &subgraph.hier_ports {
                    unique_ports.insert(graph.driver_display_name(sg, port));
                }
                if subgraph.hier_pins.len() + unique_ports.len() > 1 {
                    has_local_hierarchy = true;
                }
                for parents in subgraph.bus_parents.values() {
                    for &bp in parents {
                        if graph.subgraphs[bp].sheet == sheet
                            && (!graph.subgraphs[bp].hier_pins.is_empty()
                                || !graph.subgraphs[bp].hier_ports.is_empty())
                        {
                            has_local_hierarchy = true;
                        }
                    }
                }
            }

            let mut credited: HashSet<SgId> = HashSet::new();
            credited.insert(sg);

            let mut credit = |neighbor: SgId,
                              all_pins: &mut usize,
                              local_pins: &mut usize,
                              has_nc: &mut bool,
                              has_local_hierarchy: &mut bool| {
                if !credited.insert(neighbor) {
                    return;
                }
                if graph.subgraphs[neighbor].no_connect.is_some() {
                    *has_nc = true;
                }
                let np = graph.subgraphs[neighbor]
                    .items
                    .iter()
                    .filter(|&&i| matches!(graph.item_kind(i), ItemKind::SymbolPin { .. }))
                    .count();
                *all_pins += np;
                if graph.subgraphs[neighbor].sheet == sheet {
                    *local_pins += np;
                    if !graph.subgraphs[neighbor].hier_pins.is_empty()
                        || !graph.subgraphs[neighbor].hier_ports.is_empty()
                    {
                        *has_local_hierarchy = true;
                    }
                }
            };

            if let Some(neighbors) = graph.net_name_to_subgraphs().get(&net_name) {
                for &n in neighbors {
                    credit(
                        n,
                        &mut all_pins,
                        &mut local_pins,
                        &mut has_nc,
                        &mut has_local_hierarchy,
                    );
                }
            }

            if all_pins == 1 && !has_nc && s.is_test_enabled(ErceT::LabelSinglePin) {
                let pos = graph.arena[text].points[0];
                pending.push(Violation {
                    code: ErceT::LabelSinglePin,
                    sheet,
                    pos,
                    item_uuids: vec![self.uuid(text)],
                    message: String::new(),
                });
            }

            if (all_pins == 0
                || (type_is_local && local_pins == 0 && all_pins > 1 && !has_nc
                    && !has_local_hierarchy))
                && s.is_test_enabled(ErceT::LabelNotConnected)
            {
                let pos = graph.arena[text].points[0];
                pending.push(Violation {
                    code: ErceT::LabelNotConnected,
                    sheet,
                    pos,
                    item_uuids: vec![self.uuid(text)],
                    message: String::new(),
                });
            }
        }

        for v in pending {
            self.push(v);
        }
    }

    /// `ercCheckDirectiveLabels` (`connection_graph.cpp:6050`).
    fn erc_check_directive_labels(&mut self) {
        let graph = self.graph;
        for sheet in graph.sheet_keys() {
            let Some(screen_idx) = graph.screen_of_sheet_pub(sheet) else {
                continue;
            };
            let ids: Vec<ItemId> = graph
                .arena_items()
                .filter(|(_, d)| {
                    d.screen == screen_idx
                        && matches!(d.kind, ItemKind::DirectiveLabel { .. })
                })
                .map(|(id, _)| id)
                .collect();
            for id in ids {
                if self.dangling(sheet).label_is_dangling(id) {
                    let pos = self.graph.arena[id].points[0];
                    self.push(Violation {
                        code: ErceT::LabelNotConnected,
                        sheet,
                        pos,
                        item_uuids: vec![self.uuid(id)],
                        message: String::new(),
                    });
                }
            }
        }
    }

    /// `ercCheckSingleGlobalLabel` (`connection_graph.cpp:6000`).
    fn erc_check_single_global_label(&mut self) {
        let graph = self.graph;
        // resolved text -> (count, item, sheet)
        let mut data: BTreeMap<String, (i32, Option<ItemId>, SheetKey)> = BTreeMap::new();

        for sheet in graph.sheet_keys() {
            let Some(screen_idx) = graph.screen_of_sheet_pub(sheet) else {
                continue;
            };
            let ids: Vec<ItemId> = graph
                .arena_items()
                .filter(|(_, d)| {
                    d.screen == screen_idx && matches!(d.kind, ItemKind::GlobalLabel { .. })
                })
                .map(|(id, _)| id)
                .collect();
            for id in ids {
                let text = escape_string_netname(&graph.label_text(id));
                data.entry(text)
                    .and_modify(|e| {
                        e.0 += 1;
                        e.1 = None;
                        e.2 = sheet;
                    })
                    .or_insert((1, Some(id), sheet));
            }
        }

        for (_text, (count, item, sheet)) in data {
            if count == 1 {
                if let Some(item) = item {
                    let pos = graph.arena[item].points[0];
                    self.push(Violation {
                        code: ErceT::SingleGlobalLabel,
                        sheet,
                        pos,
                        item_uuids: vec![self.uuid(item)],
                        message: String::new(),
                    });
                }
            }
        }
    }

    /// `ercCheckHierSheets` (`connection_graph.cpp:6078`).
    fn erc_check_hier_sheets(&mut self) {
        let graph = self.graph;
        let s = self.settings;

        for sheet in graph.sheet_keys() {
            let Some(screen_idx) = graph.screen_of_sheet_pub(sheet) else {
                continue;
            };

            // Root sheet's hierarchical labels cannot connect to a parent.
            // `SCH_SHEET::IsTopLevelSheet` is true for the single ordinary root
            // (kicad-sch-conn models exactly one root → root path size == 1).
            // master emits PIN_NOT_CONNECTED here in addition to the
            // label_dangling from ercCheckLabels (this is a master-added check
            // 9.0.2 lacks; the qa tests assert master's count).
            if graph.sheets().paths[sheet].size() == 1
                && s.is_test_enabled(ErceT::PinNotConnected)
            {
                let labels: Vec<ItemId> = graph
                    .arena_items()
                    .filter(|(_, d)| {
                        d.screen == screen_idx && matches!(d.kind, ItemKind::HierLabel { .. })
                    })
                    .map(|(id, _)| id)
                    .collect();
                for id in labels {
                    let text = graph.label_text(id);
                    let pos = graph.arena[id].points[0];
                    self.push(Violation {
                        code: ErceT::PinNotConnected,
                        sheet,
                        pos,
                        item_uuids: vec![self.uuid(id)],
                        message: format!(
                            "Hierarchical label '{}' in root sheet cannot be connected \
                             to non-existent parent sheet",
                            text
                        ),
                    });
                }
            }

            // For each child sheet on this sheet, match sheet pins with the
            // child screen's hierarchical labels.
            let child_sheets: Vec<(usize, usize)> = graph.schematic().screens[screen_idx]
                .file
                .items
                .iter()
                .enumerate()
                .filter_map(|(idx, it)| match it {
                    kicad_sch::SchItem::Sheet(_) => Some((screen_idx, idx)),
                    _ => None,
                })
                .collect();

            for (owner_screen, sheet_item_idx) in child_sheets {
                self.check_hier_sheet_pins(sheet, owner_screen, sheet_item_idx);
            }
        }
    }

    /// The per-sheet portion of `ercCheckHierSheets`.
    fn check_hier_sheet_pins(&mut self, sheet: SheetKey, owner_screen: usize, sheet_item_idx: usize) {
        let graph = self.graph;
        let s = self.settings;

        // The child sheet's path key (find sheet-list entry whose last node is
        // this sheet item on this owner screen).
        let parent_path = &graph.sheets().paths[sheet];
        let child_key = graph.sheet_keys().find(|&sk| {
            let p = &graph.sheets().paths[sk];
            p.size() == parent_path.size() + 1
                && p.nodes.last().map(|n| {
                    n.owner_screen == owner_screen && n.item_idx == sheet_item_idx
                }) == Some(true)
        });

        // Sheet pins of the parent sheet item (arena items kind SheetPin).
        let pin_items: Vec<ItemId> = graph
            .arena_items()
            .filter(|(_, d)| {
                d.screen == owner_screen
                    && matches!(d.kind, ItemKind::SheetPin { sheet_item, .. } if sheet_item == sheet_item_idx)
            })
            .map(|(id, _)| id)
            .collect();

        // Collect pin names (on parent sheet path).
        let mut pins: BTreeMap<String, ItemId> = BTreeMap::new();
        for &pin in &pin_items {
            if s.is_test_enabled(ErceT::HierachicalLabel) {
                pins.insert(graph.label_text(pin), pin);
            }
            // Dangling sheet pin.
            if s.is_test_enabled(ErceT::PinNotConnected)
                && self.dangling(sheet).label_is_dangling(pin)
            {
                let pos = self.graph.arena[pin].points[0];
                self.push(Violation {
                    code: ErceT::PinNotConnected,
                    sheet,
                    pos,
                    item_uuids: vec![self.uuid(pin)],
                    message: String::new(),
                });
            }
        }

        if !s.is_test_enabled(ErceT::HierachicalLabel) {
            return;
        }

        let graph = self.graph;
        // The child screen index.
        let Some(child_screen) = graph
            .schematic()
            .sheet_target_screen(owner_screen, sheet_item_idx)
        else {
            return;
        };

        let mut labels: BTreeMap<String, ItemId> = BTreeMap::new();
        let mut matched: HashSet<String> = HashSet::new();

        let hier_label_ids: Vec<ItemId> = graph
            .arena_items()
            .filter(|(_, d)| {
                d.screen == child_screen && matches!(d.kind, ItemKind::HierLabel { .. })
            })
            .map(|(id, _)| id)
            .collect();

        for id in hier_label_ids {
            let text = graph.label_text(id);
            if pins.contains_key(&text) {
                matched.insert(text);
            } else {
                labels.insert(text, id);
            }
        }

        for m in &matched {
            pins.remove(m);
        }

        let mut pending: Vec<Violation> = Vec::new();
        for (name, pin) in &pins {
            let pos = graph.arena[*pin].points[0];
            pending.push(Violation {
                code: ErceT::HierachicalLabel,
                sheet,
                pos,
                item_uuids: vec![self.uuid(*pin)],
                message: format!(
                    "Sheet pin {} has no matching hierarchical label inside the sheet",
                    kicad_sch_conn::string_utils::unescape_string(name)
                ),
            });
        }

        // Report on the child sheet path for unmatched labels.
        let report_sheet = child_key.unwrap_or(sheet);
        for (name, label) in &labels {
            let pos = graph.arena[*label].points[0];
            pending.push(Violation {
                code: ErceT::HierachicalLabel,
                sheet: report_sheet,
                pos,
                item_uuids: vec![self.uuid(*label)],
                message: format!(
                    "Hierarchical label {} has no matching sheet pin in the parent sheet",
                    kicad_sch_conn::string_utils::unescape_string(name)
                ),
            });
        }

        for v in pending {
            self.push(v);
        }
    }

    // ===================================================================
    // erc.cpp ERC_TESTER checks
    // ===================================================================

    /// `ERC_TESTER::TestDuplicateSheetNames` (`erc.cpp:144`).
    fn test_duplicate_sheet_names(&mut self) {
        // Per screen, pairwise compare sheet child names (case-insensitive).
        let graph = self.graph;
        let sch = graph.schematic();

        // Map screen -> first sheet path that displays it (so we can report on
        // a sheet). We iterate screens directly.
        for screen_idx in 0..sch.screens.len() {
            let screen = &sch.screens[screen_idx];
            // Collect child sheets (SchItem::Sheet) with name + position.
            let mut sheets: Vec<(usize, String, Vector2I)> = Vec::new();
            for (idx, item) in screen.file.items.iter().enumerate() {
                if let kicad_sch::SchItem::Sheet(sheet) = item {
                    let name = sheet_shown_name(sheet);
                    sheets.push((idx, name, sheet.pos));
                }
            }

            for i in 0..sheets.len() {
                for j in (i + 1)..sheets.len() {
                    if sheets[i].1.eq_ignore_ascii_case(&sheets[j].1) {
                        // Report on a sheet path that uses this screen.
                        let sheet_key = self.sheet_for_screen(screen_idx).unwrap_or(0);
                        let uuid_i = sheet_item_uuid(&screen.file.items[sheets[i].0]);
                        let uuid_j = sheet_item_uuid(&screen.file.items[sheets[j].0]);
                        self.push(Violation {
                            code: ErceT::DuplicateSheetName,
                            sheet: sheet_key,
                            pos: sheets[i].2,
                            item_uuids: vec![uuid_i, uuid_j],
                            message: String::new(),
                        });
                    }
                }
            }
        }
    }

    /// Find a sheet-list index whose last screen is `screen_idx`.
    fn sheet_for_screen(&self, screen_idx: usize) -> Option<SheetKey> {
        self.graph
            .sheet_keys()
            .find(|&sk| self.graph.screen_of_sheet_pub(sk) == Some(screen_idx))
    }

    /// `ERC_TESTER::TestOffGridEndpoints` (`erc.cpp:2141`).
    fn test_off_grid_endpoints(&mut self) {
        let grid = connection_grid_size();
        let graph = self.graph;

        for screen_idx in 0..graph.schematic().screens.len() {
            let sheet_key = match self.sheet_for_screen(screen_idx) {
                Some(s) => s,
                None => continue,
            };

            let item_ids: Vec<ItemId> = graph
                .arena_items()
                .filter(|(_, d)| d.screen == screen_idx)
                .map(|(id, _)| id)
                .collect();

            for id in item_ids {
                let kind = graph.item_kind(id);
                let data = &graph.arena[id];

                match kind {
                    ItemKind::Wire { .. } | ItemKind::Bus { .. } => {
                        let start = data.points[0];
                        let end = data.points[1];
                        if off_grid(start, grid) {
                            self.push(self.simple(ErceT::EndpointOffGrid, sheet_key, start, id));
                        } else if off_grid(end, grid) {
                            self.push(self.simple(ErceT::EndpointOffGrid, sheet_key, end, id));
                        }
                    }
                    ItemKind::BusWireEntry { .. } => {
                        for &p in &data.points {
                            if off_grid(p, grid) {
                                self.push(self.simple(ErceT::EndpointOffGrid, sheet_key, p, id));
                            }
                        }
                    }
                    _ => {}
                }
            }

            // Symbol pins: report at most one off-grid pin per symbol.
            for (sym_item_idx, _entry) in graph
                .schematic()
                .screens[screen_idx]
                .symbols
                .iter()
                .enumerate()
            {
                let _ = sym_item_idx;
            }

            // Pins are arena items; iterate them grouped by symbol.
            let mut reported_symbols: HashSet<(usize, usize)> = HashSet::new();
            let pin_ids: Vec<ItemId> = graph
                .arena_items()
                .filter(|(_, d)| d.screen == screen_idx)
                .filter(|(_, d)| matches!(d.kind, ItemKind::SymbolPin { .. }))
                .map(|(id, _)| id)
                .collect();

            for id in pin_ids {
                let ItemKind::SymbolPin { symbol, .. } = graph.item_kind(id) else {
                    continue;
                };
                if reported_symbols.contains(&(screen_idx, symbol)) {
                    continue;
                }
                if graph.pin_type(id) == Some(ElectricalPinType::Nc) {
                    continue;
                }
                let pos = graph.arena[id].points[0];
                if off_grid(pos, grid) {
                    reported_symbols.insert((screen_idx, symbol));
                    self.push(self.simple(ErceT::EndpointOffGrid, sheet_key, pos, id));
                }
            }
        }
    }

    /// `ERC_TESTER::TestFourWayJunction` (`erc.cpp:814`).
    fn test_four_way_junction(&mut self) {
        let graph = self.graph;

        for sheet in graph.sheet_keys() {
            let Some(screen_idx) = graph.screen_of_sheet_pub(sheet) else {
                continue;
            };

            // pos -> items. One pin per pin-stack.
            let mut conn_map: BTreeMap<(i32, i32), Vec<ItemId>> = BTreeMap::new();

            let pin_ids: Vec<ItemId> = graph
                .arena_items()
                .filter(|(_, d)| d.screen == screen_idx)
                .filter(|(_, d)| matches!(d.kind, ItemKind::SymbolPin { .. }))
                .map(|(id, _)| id)
                .collect();

            for id in pin_ids {
                if !graph.pin_on_sheet_pub(id, sheet) {
                    continue;
                }
                let pos = graph.arena[id].points[0];
                let key = (pos.x, pos.y);
                let entry = conn_map.entry(key).or_default();

                // pinStackAlreadyRepresented: same parent symbol -> skip,
                // preferring a visible pin if present.
                let mut represented = false;
                for existing in entry.iter_mut() {
                    if matches!(graph.item_kind(*existing), ItemKind::SymbolPin { .. })
                        && same_parent_symbol(graph, *existing, id)
                    {
                        if graph.pin_is_visible(id) && !graph.pin_is_visible(*existing) {
                            *existing = id;
                        }
                        represented = true;
                        break;
                    }
                }
                if !represented {
                    entry.push(id);
                }
            }

            let line_ids: Vec<ItemId> = graph
                .arena_items()
                .filter(|(_, d)| d.screen == screen_idx)
                .filter(|(_, d)| matches!(d.kind, ItemKind::Wire { .. } | ItemKind::Bus { .. }))
                .map(|(id, _)| id)
                .collect();

            for id in line_ids {
                for &p in &graph.arena[id].points {
                    conn_map.entry((p.x, p.y)).or_default().push(id);
                }
            }

            for ((x, y), items) in conn_map {
                if items.len() >= 4 {
                    self.push(Violation {
                        code: ErceT::FourWayJunction,
                        sheet,
                        pos: Vector2I::new(x, y),
                        item_uuids: items
                            .iter()
                            .take(4)
                            .map(|&i| self.uuid(i))
                            .collect(),
                        message: format!("Four items connected at {}, {}", x, y),
                    });
                }
            }
        }
    }

    /// `ERC_TESTER::TestLabelMultipleWires` (`erc.cpp:759`). Only local labels.
    fn test_label_multiple_wires(&mut self) {
        let graph = self.graph;

        for sheet in graph.sheet_keys() {
            let Some(screen_idx) = graph.screen_of_sheet_pub(sheet) else {
                continue;
            };

            let label_ids: Vec<ItemId> = graph
                .arena_items()
                .filter(|(_, d)| d.screen == screen_idx)
                .filter(|(_, d)| matches!(d.kind, ItemKind::Label { .. }))
                .map(|(id, _)| id)
                .collect();

            let line_ids: Vec<ItemId> = graph
                .arena_items()
                .filter(|(_, d)| d.screen == screen_idx)
                .filter(|(_, d)| matches!(d.kind, ItemKind::Wire { .. } | ItemKind::Bus { .. }))
                .map(|(id, _)| id)
                .collect();

            // pos -> labels at that connection point.
            let mut conn_map: BTreeMap<(i32, i32), Vec<ItemId>> = BTreeMap::new();
            for &id in &label_ids {
                let p = graph.arena[id].points[0];
                conn_map.entry((p.x, p.y)).or_default().push(id);
            }

            for ((x, y), labels) in conn_map {
                let pt = Vector2I::new(x, y);
                // Lines overlapping pt but not at endpoint, non-graphic.
                let mut lines: Vec<ItemId> = Vec::new();
                for &lid in &line_ids {
                    let s = graph.arena[lid].points[0];
                    let e = graph.arena[lid].points[1];
                    // overlapping (on the segment) but not endpoint.
                    if pt == s || pt == e {
                        continue; // endpoint -> junction handles it
                    }
                    if kicad_math::trigo::test_segment_hit(pt, s, e, 1) {
                        lines.push(lid);
                    }
                }

                if lines.len() > 1 {
                    let mut uuids = vec![self.uuid(labels[0])];
                    for k in 0..3 {
                        if let Some(&l) = lines.get(k) {
                            uuids.push(self.uuid(l));
                        }
                    }
                    self.push(Violation {
                        code: ErceT::LabelMultipleWires,
                        sheet,
                        pos: pt,
                        item_uuids: uuids,
                        message: format!("Label connects more than one wire at {}, {}", x, y),
                    });
                }
            }
        }
    }

    /// Helper: build a one-item violation at the item's position.
    fn simple(&self, code: ErceT, sheet: SheetKey, pos: Vector2I, item: ItemId) -> Violation {
        Violation {
            code,
            sheet,
            pos,
            item_uuids: vec![self.uuid(item)],
            message: String::new(),
        }
    }

    /// `ERC_TESTER::TestMultUnitPinConflicts` (`erc.cpp:1430`).
    fn test_mult_unit_pin_conflicts(&mut self) {
        let graph = self.graph;
        // ref:pinnumber -> (net name, pin item)
        let mut pin_to_net: HashMap<String, (String, ItemId)> = HashMap::new();

        for sgs in graph.net_map().values() {
            for &sg in sgs {
                let net_name = graph.subgraph_net_name(sg);
                let sheet = graph.subgraphs[sg].sheet;

                for &item in &graph.subgraphs[sg].items {
                    if !matches!(graph.item_kind(item), ItemKind::SymbolPin { .. }) {
                        continue;
                    }
                    if !graph.pin_symbol_is_multiunit(item) {
                        continue;
                    }

                    let Some(reff) = graph.pin_symbol_ref(item, sheet) else {
                        continue;
                    };
                    let Some(num) = graph.pin_shown_number(item) else {
                        continue;
                    };
                    let name = format!("{}:{}", reff, num);

                    match pin_to_net.get(&name) {
                        None => {
                            pin_to_net.insert(name, (net_name.clone(), item));
                        }
                        Some((other_net, other_item)) if *other_net != net_name => {
                            let pos = graph.arena[item].points[0];
                            let msg = format!(
                                "Pin {} is connected to both {} and {}",
                                num, net_name, other_net
                            );
                            let v = Violation {
                                code: ErceT::DifferentUnitNet,
                                sheet,
                                pos,
                                item_uuids: vec![self.uuid(item), self.uuid(*other_item)],
                                message: msg,
                            };
                            self.push(v);
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// `ERC_TESTER::TestDuplicatePinNets` (`erc.cpp:1484`).
    fn test_duplicate_pin_nets(&mut self) {
        let graph = self.graph;

        for sheet in graph.sheet_keys() {
            let Some(screen_idx) = graph.screen_of_sheet_pub(sheet) else {
                continue;
            };

            // Group pin items by parent symbol.
            let mut by_symbol: BTreeMap<usize, Vec<ItemId>> = BTreeMap::new();
            for (id, d) in graph.arena_items() {
                if d.screen != screen_idx {
                    continue;
                }
                if let ItemKind::SymbolPin { symbol, .. } = d.kind {
                    by_symbol.entry(symbol).or_default().push(id);
                }
            }

            for (_symbol, pins) in by_symbol {
                if pins.is_empty() {
                    continue;
                }
                // jumper symbols: duplicate pins are allowed (skip).
                if graph.symbol_duplicate_pins_are_jumpers(pins[0]) {
                    continue;
                }

                // pin number -> [(pin item, net name)]
                let mut by_number: BTreeMap<String, Vec<(ItemId, String)>> = BTreeMap::new();
                for &pin in &pins {
                    let num = graph.pin_number(pin).unwrap_or_default();
                    let net = graph.item_net_name(pin, sheet).unwrap_or_default();
                    by_number.entry(num).or_default().push((pin, net));
                }

                for (num, list) in by_number {
                    if list.len() < 2 {
                        continue;
                    }
                    let first_net = &list[0].1;
                    let conflict = list[1..].iter().find(|(_, n)| n != first_net);
                    if let Some((conflict_pin, conflict_net)) = conflict {
                        let reff = graph.pin_symbol_ref(pins[0], sheet).unwrap_or_default();
                        let msg = format!(
                            "Pin {} on symbol '{}' is connected to different nets: {} and {}",
                            num,
                            reff,
                            if first_net.is_empty() { "<no net>" } else { first_net },
                            if conflict_net.is_empty() { "<no net>" } else { conflict_net },
                        );
                        let pos = graph.arena[list[0].0].points[0];
                        let v = Violation {
                            code: ErceT::DuplicatePinError,
                            sheet,
                            pos,
                            item_uuids: vec![self.uuid(list[0].0), self.uuid(*conflict_pin)],
                            message: msg,
                        };
                        self.push(v);
                    }
                }
            }
        }
    }

    /// `ERC_TESTER::TestGroundPins` (`erc.cpp:1563`).
    fn test_ground_pins(&mut self) {
        let graph = self.graph;

        for sheet in graph.sheet_keys() {
            let Some(screen_idx) = graph.screen_of_sheet_pub(sheet) else {
                continue;
            };

            // Per symbol.
            let mut by_symbol: BTreeMap<usize, Vec<ItemId>> = BTreeMap::new();
            for (id, d) in graph.arena_items() {
                if d.screen != screen_idx {
                    continue;
                }
                if let ItemKind::SymbolPin { symbol, .. } = d.kind {
                    by_symbol.entry(symbol).or_default().push(id);
                }
            }

            for (_symbol, pins) in by_symbol {
                let mut has_ground_net = false;
                let mut mismatched: Vec<ItemId> = Vec::new();

                for &pin in &pins {
                    let ty = graph.pin_type(pin);
                    if ty != Some(ElectricalPinType::PowerOut)
                        && ty != Some(ElectricalPinType::PowerIn)
                    {
                        continue;
                    }
                    let net = graph.item_net_name(pin, sheet).unwrap_or_default();
                    let net_is_ground = is_ground(&net);
                    if net_is_ground {
                        has_ground_net = true;
                    }
                    let pin_name = graph.pin_shown_name(pin).unwrap_or_default();
                    if is_ground(&pin_name) && !net_is_ground {
                        mismatched.push(pin);
                    }
                }

                if has_ground_net {
                    for pin in mismatched {
                        let name = graph.pin_shown_name(pin).unwrap_or_default();
                        let pos = graph.arena[pin].points[0];
                        let v = Violation {
                            code: ErceT::GroundPinNotGround,
                            sheet,
                            pos,
                            item_uuids: vec![self.uuid(pin)],
                            message: format!("Pin {} not connected to ground net", name),
                        };
                        self.push(v);
                    }
                }
            }
        }
    }

    /// `ERC_TESTER::TestStackedPinNotation` (`erc.cpp:1628`).
    fn test_stacked_pin_notation(&mut self) {
        let graph = self.graph;

        for sheet in graph.sheet_keys() {
            let Some(screen_idx) = graph.screen_of_sheet_pub(sheet) else {
                continue;
            };

            let pin_ids: Vec<ItemId> = graph
                .arena_items()
                .filter(|(_, d)| d.screen == screen_idx)
                .filter(|(_, d)| matches!(d.kind, ItemKind::SymbolPin { .. }))
                .map(|(id, _)| id)
                .collect();

            for pin in pin_ids {
                let num = graph.pin_shown_number(pin).unwrap_or_default();
                let (_, valid) =
                    kicad_sch_conn::string_utils::expand_stacked_pin_notation(&num);
                if !valid {
                    let pos = graph.arena[pin].points[0];
                    self.push(self.simple(ErceT::StackedPinSyntax, sheet, pos, pin));
                }
            }
        }
    }

    /// `ERC_TESTER::TestMultiunitFootprints` footprint compare is DEFERRED
    /// (needs symbol-instance footprint fields per sheet; documented in
    /// COVERAGE.md). The reference-list machinery is not modeled.
    fn test_multiunit_footprints(&mut self) {}

    /// `ERC_TESTER::TestMissingUnits` is DEFERRED (needs the multi-unit
    /// reference-list / lib unit graphical-pin enumeration; documented).
    fn test_missing_units(&mut self) {}

    /// `ERC_TESTER::TestPinToPin` (`erc.cpp:984`), net-level phase only.
    ///
    /// NOTE: the master-only net-chain cross-net pin-to-pin phase (passive
    /// chains spanning multiple nets) is DEFERRED — `kicad-sch-conn` does not
    /// model net chains (`GetCommittedNetChains`). Documented in COVERAGE.md.
    fn test_pin_to_pin(&mut self) {
        let graph = self.graph;
        let s = self.settings;

        for sgs in graph.net_map().values() {
            // Collect pins (item, sheet) for this net.
            let mut pins: Vec<(ItemId, SheetKey)> = Vec::new();
            let mut has_noconnect = false;

            for &sg in sgs {
                if graph.subgraphs[sg].no_connect.is_some() {
                    has_noconnect = true;
                }
                let sheet = graph.subgraphs[sg].sheet;
                for &item in &graph.subgraphs[sg].items {
                    if matches!(graph.item_kind(item), ItemKind::SymbolPin { .. }) {
                        pins.push((item, sheet));
                    }
                }
            }

            // Sort by ref, then pin number, then uuid (deterministic).
            pins.sort_by(|&(a, sa), &(b, sb)| {
                let ra = graph.pin_symbol_ref(a, sa).unwrap_or_default();
                let rb = graph.pin_symbol_ref(b, sb).unwrap_or_default();
                str_num_cmp(&ra, &rb)
                    .then_with(|| {
                        str_num_cmp(
                            &graph.pin_number(a).unwrap_or_default(),
                            &graph.pin_number(b).unwrap_or_default(),
                        )
                    })
                    .then_with(|| graph.item_uuid(a).cmp(graph.item_uuid(b)))
            });

            let is_power_net = pins.iter().any(|&(p, _)| {
                graph.pin_type(p) == Some(ElectricalPinType::PowerIn)
            });

            // Driver tracking + needsDriver selection.
            let mut needs_driver: Option<usize> = None; // index into pins
            let mut needs_driver_type = ElectricalPinType::Unspecified;
            let mut has_driver = false;
            let mut pins_needing_drivers: Vec<usize> = Vec::new();
            let mut nonpower_needing: Vec<usize> = Vec::new();
            let mut powerin_needing: Vec<usize> = Vec::new();

            // Pin-to-pin mismatch collection: (i, j, PinError).
            let mut mismatches: Vec<(usize, usize, PinError)> = Vec::new();
            let mut mismatch_counts: HashMap<usize, i32> = HashMap::new();

            for i in 0..pins.len() {
                let (ref_pin, _ref_sheet) = pins[i];
                let ref_type = graph.pin_type(ref_pin).unwrap_or(ElectricalPinType::Unspecified);

                if is_driven_pin_type(ref_type) {
                    pins_needing_drivers.push(i);
                    if !graph.pin_is_power_item(ref_pin) {
                        nonpower_needing.push(i);
                    }
                    if ref_type == ElectricalPinType::PowerIn {
                        powerin_needing.push(i);
                    }

                    let upgrade = match needs_driver {
                        None => true,
                        Some(nd) => {
                            let nd_pin = pins[nd].0;
                            (!graph.pin_is_visible(nd_pin) && graph.pin_is_visible(ref_pin))
                                || (is_power_net
                                    != (needs_driver_type == ElectricalPinType::PowerIn)
                                    && is_power_net
                                        == (ref_type == ElectricalPinType::PowerIn))
                        }
                    };
                    if upgrade {
                        needs_driver = Some(i);
                        needs_driver_type = ref_type;
                    }
                }

                if is_power_net {
                    has_driver |= is_driving_power_pin_type(ref_type);
                } else {
                    has_driver |= is_driving_pin_type(ref_type);
                }

                for j in (i + 1)..pins.len() {
                    let (test_pin, _test_sheet) = pins[j];

                    // Stacked pins on the same symbol/sheet: skip.
                    if pins[i].1 == pins[j].1 && graph.pins_are_stacked(ref_pin, test_pin) {
                        continue;
                    }

                    let test_type =
                        graph.pin_type(test_pin).unwrap_or(ElectricalPinType::Unspecified);

                    if is_power_net {
                        has_driver |= is_driving_power_pin_type(test_type);
                    } else {
                        has_driver |= is_driving_pin_type(test_type);
                    }

                    let erc = s.pin_map_value(ref_type, test_type);
                    let code = if erc == PinError::Warning {
                        ErceT::PinToPinWarning
                    } else {
                        ErceT::PinToPinError
                    };

                    if erc != PinError::Ok && s.is_test_enabled(code) {
                        mismatches.push((i, j, erc));
                        // SM_HEURISTICS metric (default).
                        *mismatch_counts.entry(i).or_insert(0) =
                            pin_type_weight(ref_type);
                        *mismatch_counts.entry(j).or_insert(0) =
                            pin_type_weight(test_type);
                    }
                }
            }

            // Resolve markers: process pins in descending weight order.
            let mut pins_dsc: Vec<(i32, usize)> =
                mismatch_counts.iter().map(|(&i, &w)| (w, i)).collect();
            // greater<size_t> ordering, stable on insertion for ties is not
            // guaranteed in C++ multimap; sort by weight desc then index asc.
            pins_dsc.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));

            let mut pending: Vec<Violation> = Vec::new();

            for (_amount, pin_idx) in pins_dsc {
                if mismatches.is_empty() {
                    break;
                }
                let (pin_item, pin_sheet) = pins[pin_idx];
                let position = graph.arena[pin_item].points[0];

                let mut nearest: Option<usize> = None;
                let mut smallest = f64::INFINITY;
                let mut chosen_erc = PinError::Ok;

                mismatches.retain(|&(a, b, erc)| {
                    let other = if pin_idx == a {
                        Some(b)
                    } else if pin_idx == b {
                        Some(a)
                    } else {
                        None
                    };

                    let Some(other) = other else {
                        return true; // keep
                    };

                    let other_sheet = pins[other].1;
                    if cmp_sheet(graph, pin_sheet, other_sheet) != std::cmp::Ordering::Equal {
                        if smallest.is_infinite() {
                            nearest = Some(other);
                            chosen_erc = erc;
                        }
                    } else {
                        let other_pos = graph.arena[pins[other].0].points[0];
                        let dx = (position.x - other_pos.x) as f64;
                        let dy = (position.y - other_pos.y) as f64;
                        let distance = (dx * dx + dy * dy).sqrt();
                        if smallest.is_infinite() || distance < smallest {
                            smallest = distance;
                            nearest = Some(other);
                            chosen_erc = erc;
                        }
                    }
                    false // erase
                });

                if let Some(other) = nearest {
                    let other_pin = pins[other].0;
                    let code = if chosen_erc == PinError::Warning {
                        ErceT::PinToPinWarning
                    } else {
                        ErceT::PinToPinError
                    };
                    let msg = format!(
                        "Pins of type {} and {} are connected",
                        pin_type_display_text(
                            graph.pin_type(pin_item).unwrap_or(ElectricalPinType::Unspecified)
                        ),
                        pin_type_display_text(
                            graph.pin_type(other_pin).unwrap_or(ElectricalPinType::Unspecified)
                        ),
                    );
                    pending.push(Violation {
                        code,
                        sheet: pin_sheet,
                        pos: position,
                        item_uuids: vec![self.uuid(pin_item), self.uuid(other_pin)],
                        message: msg,
                    });
                }
            }

            // Not-driven check.
            if let Some(_nd) = needs_driver {
                if !has_driver && !has_noconnect {
                    let code = if is_power_net {
                        ErceT::PowerpinNotDriven
                    } else {
                        ErceT::PinNotDriven
                    };

                    if s.is_test_enabled(code) {
                        let to_mark: Vec<usize> = if self.show_all_errors {
                            if is_power_net && !powerin_needing.is_empty() {
                                powerin_needing.clone()
                            } else if !nonpower_needing.is_empty() {
                                nonpower_needing.clone()
                            } else {
                                pins_needing_drivers.clone()
                            }
                        } else if is_power_net && !powerin_needing.is_empty() {
                            vec![powerin_needing[0]]
                        } else {
                            vec![needs_driver.unwrap()]
                        };

                        for idx in to_mark {
                            let (pin_item, pin_sheet) = pins[idx];
                            let pos = graph.arena[pin_item].points[0];
                            pending.push(Violation {
                                code,
                                sheet: pin_sheet,
                                pos,
                                item_uuids: vec![self.uuid(pin_item)],
                                message: String::new(),
                            });
                        }
                    }
                }
            }

            for v in pending {
                self.push(v);
            }
        }
    }

    /// `ERC_TESTER::TestSimilarLabels` (`erc.cpp:1748`). Iterates nets'
    /// subgraph items, grouping labels/power-pins by lowercased text.
    fn test_similar_labels(&mut self) {
        let graph = self.graph;
        let s = self.settings;

        // normalized -> [(unnormalized, item, sheet)]
        let mut general_map: HashMap<String, Vec<(String, ItemId, SheetKey)>> = HashMap::new();
        let mut pending: Vec<Violation> = Vec::new();

        for sgs in graph.net_map().values() {
            for &sg in sgs {
                let sheet = graph.subgraphs[sg].sheet;
                for &item in &graph.subgraphs[sg].items {
                    let kind = graph.item_kind(item);
                    let (unnormalized, is_pin) = match kind {
                        ItemKind::Label { .. }
                        | ItemKind::HierLabel { .. }
                        | ItemKind::GlobalLabel { .. } => (graph.label_text(item), false),
                        ItemKind::SymbolPin { .. } => {
                            if !graph.pin_is_power_item(item) {
                                continue;
                            }
                            (
                                graph.pin_symbol_value(item, sheet).unwrap_or_default(),
                                true,
                            )
                        }
                        _ => continue,
                    };

                    let normalized = unnormalized.to_lowercase();
                    let bucket = general_map.entry(normalized.clone()).or_default();
                    bucket.push((unnormalized.clone(), item, sheet));

                    // Compare against all existing entries (including the one
                    // just pushed — matches the C++ which iterates the whole
                    // vector after emplace_back).
                    let snapshot: Vec<(String, ItemId, SheetKey)> = bucket.clone();
                    for (other_text, other_item, other_sheet) in snapshot {
                        if unnormalized == other_text {
                            continue;
                        }
                        let other_is_pin =
                            matches!(graph.item_kind(other_item), ItemKind::SymbolPin { .. });

                        // Two local labels on different sheets are fine.
                        if !is_pin
                            && matches!(kind, ItemKind::Label { .. })
                            && !other_is_pin
                            && matches!(
                                graph.item_kind(other_item),
                                ItemKind::Label { .. }
                            )
                            && sheet != other_sheet
                        {
                            continue;
                        }

                        let code = if is_pin && other_is_pin {
                            ErceT::SimilarPower
                        } else if is_pin || other_is_pin {
                            ErceT::SimilarLabelAndPower
                        } else {
                            ErceT::SimilarLabels
                        };

                        if !s.is_test_enabled(code) {
                            continue;
                        }

                        let pos = graph.arena[item].points[0];
                        pending.push(Violation {
                            code,
                            sheet,
                            pos,
                            item_uuids: vec![self.uuid(item), self.uuid(other_item)],
                            message: String::new(),
                        });
                    }
                }
            }
        }

        for v in pending {
            self.push(v);
        }
    }

    /// `ERC_TESTER::TestSameLocalGlobalLabel` (`erc.cpp:1664`).
    fn test_same_local_global_label(&mut self) {
        let graph = self.graph;
        let s = self.settings;

        // text -> (item, sheet) — first wins.
        let mut global: HashMap<String, (ItemId, SheetKey)> = HashMap::new();
        let mut local: HashMap<String, (ItemId, SheetKey)> = HashMap::new();

        for sgs in graph.net_map().values() {
            for &sg in sgs {
                let sheet = graph.subgraphs[sg].sheet;
                for &item in &graph.subgraphs[sg].items {
                    match graph.item_kind(item) {
                        ItemKind::Label { .. } => {
                            let text = graph.label_text(item);
                            local.entry(text).or_insert((item, sheet));
                        }
                        ItemKind::GlobalLabel { .. } => {
                            let text = graph.label_text(item);
                            global.entry(text).or_insert((item, sheet));
                        }
                        ItemKind::SymbolPin { .. } => {
                            if !graph.pin_is_power_item(item) {
                                continue;
                            }
                            let is_global = graph.pin_is_global_power_item(item);
                            let sym_global = graph.pin_symbol_is_power(item)
                                && graph.symbol_is_global_power(item);
                            let text = if is_global && !sym_global {
                                graph.pin_shown_name(item).unwrap_or_default()
                            } else {
                                graph.pin_symbol_value(item, sheet).unwrap_or_default()
                            };
                            if is_global {
                                global.entry(text).or_insert((item, sheet));
                            } else {
                                local.entry(text).or_insert((item, sheet));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        let mut pending: Vec<Violation> = Vec::new();
        // Deterministic order over global labels.
        let mut globals: Vec<(&String, &(ItemId, SheetKey))> = global.iter().collect();
        globals.sort_by(|a, b| a.0.cmp(b.0).then(a.1 .0.cmp(&b.1 .0)));

        for (gtext, (gitem, gsheet)) in globals {
            if let Some((litem, lsheet)) = local.get(gtext) {
                let code = if matches!(graph.item_kind(*gitem), ItemKind::SymbolPin { .. })
                    && matches!(graph.item_kind(*litem), ItemKind::SymbolPin { .. })
                {
                    ErceT::SameLocalGlobalPower
                } else {
                    ErceT::SameLocalGlobalLabel
                };

                if !s.is_test_enabled(code) {
                    continue;
                }

                let pos = graph.arena[*gitem].points[0];
                pending.push(Violation {
                    code,
                    sheet: *gsheet,
                    pos,
                    item_uuids: vec![self.uuid(*gitem), self.uuid(*litem)],
                    message: String::new(),
                });
                let _ = lsheet;
            }
        }

        for v in pending {
            self.push(v);
        }
    }
}

// ----------------------------------------------------------------------
// free helpers
// ----------------------------------------------------------------------

/// `SCHEMATIC_SETTINGS::m_ConnectionGridSize` default (50 mil), in schematic
/// internal units. Schematic IU are 100 nm (`SCH_IU_PER_MM = 1e4`), and the
/// `kicad-sch` loader stores coordinates in these units, so 1 mil = 254 IU and
/// 50 mil = 12 700 IU.
fn connection_grid_size() -> i32 {
    50 * 254
}

fn off_grid(p: Vector2I, grid: i32) -> bool {
    (p.x % grid) != 0 || (p.y % grid) != 0
}

/// `TestGroundPins`' isGround: case-insensitive "GND" substring.
fn is_ground(txt: &str) -> bool {
    txt.to_uppercase().contains("GND")
}

/// `SCH_SHEET_PATH::Cmp` between two sheet-list entries.
fn cmp_sheet(graph: &ConnectionGraph, a: SheetKey, b: SheetKey) -> std::cmp::Ordering {
    let sheets = graph.sheets();
    sheets.paths[a].cmp_path(&sheets.paths[b])
}

fn same_parent_symbol(graph: &ConnectionGraph, a: ItemId, b: ItemId) -> bool {
    let (ItemKind::SymbolPin { symbol: sa, .. }, ItemKind::SymbolPin { symbol: sb, .. }) =
        (graph.item_kind(a), graph.item_kind(b))
    else {
        return false;
    };
    graph.arena[a].screen == graph.arena[b].screen && sa == sb
}

/// `SCH_SHEET::GetShownName(false)` — the sheet's name field, unescaped.
fn sheet_shown_name(sheet: &kicad_sch::SchSheet) -> String {
    kicad_sch_conn::string_utils::unescape_string(sheet.name())
}

fn sheet_item_uuid(item: &kicad_sch::SchItem) -> Kiid {
    match item {
        kicad_sch::SchItem::Sheet(s) => s.common.uuid,
        _ => Kiid::nil(),
    }
}
