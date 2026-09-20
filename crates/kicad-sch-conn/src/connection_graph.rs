//! `CONNECTION_SUBGRAPH` / `CONNECTION_GRAPH`
//! (`eeschema/connection_graph.cpp`) — full-rebuild connectivity.
//!
//! Pointer identity in the C++ maps onto arena indices here: [`ItemId`]
//! (connectable items), [`ConnId`] (`SCH_CONNECTION`s) and [`SgId`]
//! (subgraphs).  Incremental recalculation, ERC checks and net chains are
//! deliberately not ported (see COVERAGE.md).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use kicad_core::kiid::{Kiid, KiidPath};
use kicad_math::trigo::{is_point_on_segment, test_segment_hit};
use kicad_math::vector2d::Vector2I;
use kicad_sch::pin_type::ElectricalPinType;
use kicad_sch::sch_screen::SchItem;
use kicad_sch::SchSymbol;

use crate::sch_connection::{
    is_bus_label, ConnId, ConnectionType, ItemId, SchConnection, SheetKey,
};
use crate::schematic::{
    lib_symbol_is_global_power, lib_symbol_is_local_power, EffectivePin, Schematic, SymbolEntry,
};
use crate::sch_sheet_path::SheetList;
use crate::string_utils::{escape_string_netname, unescape_string};

/// Subgraph arena index.
pub type SgId = usize;

/// `CONNECTION_SUBGRAPH::PRIORITY` (`connection_graph.h:73`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(i32)]
pub enum Priority {
    Invalid = -1,
    None = 0,
    Pin,
    SheetPin,
    HierLabel,
    LocalLabel,
    LocalPowerPin,
    GlobalPowerPin,
    Global,
}

/// What kind of connectivity item this is (the `KICAD_T` analog).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    /// A pin of a placed symbol: indexes into `Screen::symbols` /
    /// `SymbolEntry::pins`.
    SymbolPin { symbol: usize, pin: usize },
    /// A sheet pin: `sheet_item` is the sheet's index in `file.items`.
    SheetPin { sheet_item: usize, pin: usize },
    Label { item: usize },
    GlobalLabel { item: usize },
    HierLabel { item: usize },
    DirectiveLabel { item: usize },
    Wire { item: usize },
    Bus { item: usize },
    BusWireEntry { item: usize },
    BusBusEntry { item: usize },
    Junction { item: usize },
    NoConnect { item: usize },
}

impl ItemKind {
    fn is_label_kind(&self) -> bool {
        matches!(
            self,
            ItemKind::Label { .. }
                | ItemKind::GlobalLabel { .. }
                | ItemKind::HierLabel { .. }
                | ItemKind::DirectiveLabel { .. }
        )
    }
}

/// One connectable item (the `SCH_ITEM` runtime state connectivity needs).
#[derive(Debug)]
pub struct ItemData {
    pub screen: usize,
    pub kind: ItemKind,
    pub uuid: Kiid,
    /// `GetConnectionPoints()`.
    pub points: Vec<Vector2I>,
    /// `m_connection_map`.
    pub connections: HashMap<SheetKey, ConnId>,
    /// `m_connected_items` (sorted by item id, mirroring the C++
    /// pointer-sorted vectors).
    pub connected: HashMap<SheetKey, BTreeSet<ItemId>>,
    /// Junction layer switch (`LAYER_BUS_JUNCTION`).
    pub junction_is_bus: bool,
    /// `SCH_BUS_WIRE_ENTRY::m_connected_bus_item`.
    pub bus_entry_connected_bus: Option<ItemId>,
    /// `SCH_BUS_BUS_ENTRY::m_connected_bus_items`.
    pub bus_bus_entry_connected: [Option<ItemId>; 2],
}

/// `CONNECTION_SUBGRAPH`.
#[derive(Debug, Default)]
pub struct Subgraph {
    pub code: i64,
    pub sheet: SheetKey,
    pub dirty: bool,
    pub absorbed: bool,
    pub is_bus_member: bool,
    pub absorbed_by: Option<SgId>,
    pub absorbed_subgraphs: BTreeSet<SgId>,
    pub multiple_drivers: bool,
    pub strong_driver: bool,
    pub local_driver: bool,
    pub bus_entry: Option<ItemId>,
    pub no_connect: Option<ItemId>,
    pub drivers: BTreeSet<ItemId>,
    pub items: BTreeSet<ItemId>,
    pub bus_neighbors: BTreeMap<ConnId, BTreeSet<SgId>>,
    pub bus_parents: BTreeMap<ConnId, BTreeSet<SgId>>,
    pub hier_pins: BTreeSet<ItemId>,
    pub hier_ports: BTreeSet<ItemId>,
    pub hier_parent: Option<SgId>,
    pub hier_children: BTreeSet<SgId>,
    pub driver: Option<ItemId>,
    pub driver_connection: Option<ConnId>,
    driver_name_cache: HashMap<ItemId, String>,
}

/// `CONNECTION_GRAPH`.
pub struct ConnectionGraph<'a> {
    pub sch: &'a Schematic,
    pub sheet_list: SheetList,
    sheet_lookup: HashMap<KiidPath, SheetKey>,
    /// All connectable items, arena-allocated per screen in file order.
    pub arena: Vec<ItemData>,
    /// Per screen: arena ids in file order.
    screen_items: Vec<Vec<ItemId>>,
    /// `m_items` (with one entry per (sheet, item) like the C++).
    pub items: Vec<ItemId>,
    conns: Vec<SchConnection>,
    /// `m_subgraphs` (the arena index is the identity).
    pub subgraphs: Vec<Subgraph>,
    pub driver_subgraphs: Vec<SgId>,
    sheet_to_subgraphs_map: HashMap<SheetKey, Vec<SgId>>,
    global_power_pins: Vec<(SheetKey, ItemId)>,
    bus_alias_cache: HashMap<String, kicad_sch::BusAlias>,
    net_name_to_code_map: HashMap<String, i32>,
    bus_name_to_code_map: HashMap<String, i32>,
    global_label_cache: HashMap<String, Vec<SgId>>,
    local_label_cache: HashMap<(SheetKey, String), Vec<SgId>>,
    net_name_to_subgraphs_map: HashMap<String, Vec<SgId>>,
    pub item_to_subgraph_map: HashMap<ItemId, SgId>,
    /// `m_net_code_to_subgraphs_map` (`NET_MAP`), sorted for determinism.
    pub net_code_to_subgraphs_map: BTreeMap<(String, i32), Vec<SgId>>,
    last_net_code: i32,
    last_bus_code: i32,
    last_subgraph_code: i64,
}

impl<'a> ConnectionGraph<'a> {
    pub fn new(sch: &'a Schematic) -> ConnectionGraph<'a> {
        ConnectionGraph {
            sch,
            sheet_list: SheetList::default(),
            sheet_lookup: HashMap::new(),
            arena: Vec::new(),
            screen_items: Vec::new(),
            items: Vec::new(),
            conns: Vec::new(),
            subgraphs: Vec::new(),
            driver_subgraphs: Vec::new(),
            sheet_to_subgraphs_map: HashMap::new(),
            global_power_pins: Vec::new(),
            bus_alias_cache: HashMap::new(),
            net_name_to_code_map: HashMap::new(),
            bus_name_to_code_map: HashMap::new(),
            global_label_cache: HashMap::new(),
            local_label_cache: HashMap::new(),
            net_name_to_subgraphs_map: HashMap::new(),
            item_to_subgraph_map: HashMap::new(),
            net_code_to_subgraphs_map: BTreeMap::new(),
            last_net_code: 1,
            last_bus_code: 1,
            last_subgraph_code: 1,
        }
    }

    /// Build the graph for the whole hierarchy
    /// (`CONNECTION_GRAPH::Recalculate( sheetList, true )`).
    pub fn calculate(sch: &'a Schematic) -> ConnectionGraph<'a> {
        let sheet_list = sch.build_sheet_list_sorted_by_page_numbers();
        let mut graph = ConnectionGraph::new(sch);
        graph.recalculate(sheet_list);
        graph
    }

    /// `CONNECTION_GRAPH::Recalculate` (unconditional / full rebuild only).
    pub fn recalculate(&mut self, sheet_list: SheetList) {
        self.sheet_list = sheet_list;
        self.sheet_lookup = self
            .sheet_list
            .paths
            .iter()
            .enumerate()
            .map(|(i, p)| (p.kiid_path(), i))
            .collect();

        self.build_arena();

        for sheet in 0..self.sheet_list.paths.len() {
            self.update_item_connectivity(sheet);

            // SCH_SCREEN::TestDanglingEnds side effect: labels overlapping a
            // bus/wire segment midpoint get explicit connections
            // (`sch_label.cpp:1245`).
            self.test_dangling_ends(sheet);
        }

        self.build_connection_graph();
    }

    // =====================================================================
    // arena construction
    // =====================================================================

    fn build_arena(&mut self) {
        self.screen_items = Vec::with_capacity(self.sch.screens.len());

        for (screen_idx, screen) in self.sch.screens.iter().enumerate() {
            let mut ids: Vec<ItemId> = Vec::new();

            for (item_idx, item) in screen.file.items.iter().enumerate() {
                match item {
                    SchItem::Symbol(symbol) => {
                        let entry_idx = screen.item_to_symbol[&item_idx];
                        let entry = &screen.symbols[entry_idx];

                        for (pin_idx, pin) in entry.pins.iter().enumerate() {
                            let pos = symbol_pin_position(symbol, pin);
                            ids.push(self.push_item(ItemData {
                                screen: screen_idx,
                                kind: ItemKind::SymbolPin {
                                    symbol: entry_idx,
                                    pin: pin_idx,
                                },
                                uuid: pin.uuid,
                                points: vec![pos],
                                connections: HashMap::new(),
                                connected: HashMap::new(),
                                junction_is_bus: false,
                                bus_entry_connected_bus: None,
                                bus_bus_entry_connected: [None, None],
                            }));
                        }
                    }
                    SchItem::Sheet(sheet) => {
                        for (pin_idx, pin) in sheet.pins.iter().enumerate() {
                            ids.push(self.push_item(ItemData {
                                screen: screen_idx,
                                kind: ItemKind::SheetPin {
                                    sheet_item: item_idx,
                                    pin: pin_idx,
                                },
                                uuid: pin.label.text.common.uuid,
                                points: vec![pin.label.text.text.pos],
                                connections: HashMap::new(),
                                connected: HashMap::new(),
                                junction_is_bus: false,
                                bus_entry_connected_bus: None,
                                bus_bus_entry_connected: [None, None],
                            }));
                        }
                    }
                    SchItem::Label(l) => {
                        ids.push(self.push_simple(
                            screen_idx,
                            ItemKind::Label { item: item_idx },
                            l.label.text.common.uuid,
                            vec![l.label.text.text.pos],
                        ));
                    }
                    SchItem::GlobalLabel(l) => {
                        ids.push(self.push_simple(
                            screen_idx,
                            ItemKind::GlobalLabel { item: item_idx },
                            l.label.text.common.uuid,
                            vec![l.label.text.text.pos],
                        ));
                    }
                    SchItem::HierLabel(l) => {
                        ids.push(self.push_simple(
                            screen_idx,
                            ItemKind::HierLabel { item: item_idx },
                            l.label.text.common.uuid,
                            vec![l.label.text.text.pos],
                        ));
                    }
                    SchItem::DirectiveLabel(l) => {
                        ids.push(self.push_simple(
                            screen_idx,
                            ItemKind::DirectiveLabel { item: item_idx },
                            l.label.text.common.uuid,
                            vec![l.label.text.text.pos],
                        ));
                    }
                    SchItem::Line(line) => {
                        // Only wires and buses are connectable.
                        let kind = if line.is_wire() {
                            ItemKind::Wire { item: item_idx }
                        } else if line.is_bus() {
                            ItemKind::Bus { item: item_idx }
                        } else {
                            continue;
                        };

                        ids.push(self.push_simple(
                            screen_idx,
                            kind,
                            line.common.uuid,
                            vec![line.start, line.end],
                        ));
                    }
                    SchItem::Junction(j) => {
                        ids.push(self.push_simple(
                            screen_idx,
                            ItemKind::Junction { item: item_idx },
                            j.common.uuid,
                            vec![j.pos],
                        ));
                    }
                    SchItem::NoConnect(nc) => {
                        ids.push(self.push_simple(
                            screen_idx,
                            ItemKind::NoConnect { item: item_idx },
                            nc.common.uuid,
                            vec![nc.pos],
                        ));
                    }
                    SchItem::BusEntry(entry) => {
                        let kind = match entry.kind {
                            kicad_sch::BusEntryKind::WireToBus => {
                                ItemKind::BusWireEntry { item: item_idx }
                            }
                            kicad_sch::BusEntryKind::BusToBus => {
                                ItemKind::BusBusEntry { item: item_idx }
                            }
                        };

                        ids.push(self.push_simple(
                            screen_idx,
                            kind,
                            entry.common.uuid,
                            vec![entry.pos, entry.end()],
                        ));
                    }
                    _ => {}
                }
            }

            self.screen_items.push(ids);
        }
    }

    fn push_item(&mut self, data: ItemData) -> ItemId {
        self.arena.push(data);
        self.arena.len() - 1
    }

    fn push_simple(
        &mut self,
        screen: usize,
        kind: ItemKind,
        uuid: Kiid,
        points: Vec<Vector2I>,
    ) -> ItemId {
        self.push_item(ItemData {
            screen,
            kind,
            uuid,
            points,
            connections: HashMap::new(),
            connected: HashMap::new(),
            junction_is_bus: false,
            bus_entry_connected_bus: None,
            bus_bus_entry_connected: [None, None],
        })
    }

    // =====================================================================
    // item helpers
    // =====================================================================

    fn screen_of_sheet(&self, sheet: SheetKey) -> Option<usize> {
        self.sheet_list.paths[sheet].last_screen()
    }

    fn pin_parts(&self, item: ItemId) -> (&'a SymbolEntry, &'a EffectivePin, &'a SchSymbol) {
        let data = &self.arena[item];
        let ItemKind::SymbolPin { symbol, pin } = data.kind else {
            unreachable!("pin_parts on non-pin");
        };

        let screen: &'a crate::schematic::Screen = &self.sch.screens[data.screen];
        let entry = &screen.symbols[symbol];
        let SchItem::Symbol(sym) = &screen.file.items[entry.item_idx] else {
            unreachable!("symbol entry points at non-symbol");
        };

        (entry, &entry.pins[pin], sym)
    }

    /// `SCH_PIN::IsGlobalPower()` (`sch_pin.cpp:439`).
    fn pin_is_global_power(&self, item: ItemId) -> bool {
        let (entry, pin, _) = self.pin_parts(item);

        if pin.pin_type() != ElectricalPinType::PowerIn {
            return false;
        }

        match &entry.lib_symbol {
            Some(lib) if lib_symbol_is_global_power(lib) => true,
            Some(lib) if lib_symbol_is_local_power(lib) => false,
            // Legacy support: invisible power-in pins on non-power symbols
            // act as global power.
            _ => !pin.is_visible(),
        }
    }

    /// `SCH_PIN::IsLocalPower()` (`sch_pin.cpp:458`).
    fn pin_is_local_power(&self, item: ItemId) -> bool {
        let (entry, pin, _) = self.pin_parts(item);

        pin.pin_type() == ElectricalPinType::PowerIn
            && entry
                .lib_symbol
                .as_ref()
                .is_some_and(lib_symbol_is_local_power)
    }

    /// `SCH_PIN::IsPower()`.
    fn pin_is_power(&self, item: ItemId) -> bool {
        self.pin_is_local_power(item) || self.pin_is_global_power(item)
    }

    /// The raw text of a label-ish item (`EDA_TEXT::GetText()`).
    fn label_raw_text(&self, item: ItemId) -> &'a str {
        let data = &self.arena[item];
        let screen: &'a crate::schematic::Screen = &self.sch.screens[data.screen];

        match data.kind {
            ItemKind::Label { item } => match &screen.file.items[item] {
                SchItem::Label(l) => &l.label.text.text.text,
                _ => "",
            },
            ItemKind::GlobalLabel { item } => match &screen.file.items[item] {
                SchItem::GlobalLabel(l) => &l.label.text.text.text,
                _ => "",
            },
            ItemKind::HierLabel { item } => match &screen.file.items[item] {
                SchItem::HierLabel(l) => &l.label.text.text.text,
                _ => "",
            },
            ItemKind::DirectiveLabel { item } => match &screen.file.items[item] {
                SchItem::DirectiveLabel(l) => &l.label.text.text.text,
                _ => "",
            },
            ItemKind::SheetPin { sheet_item, pin } => match &screen.file.items[sheet_item] {
                SchItem::Sheet(sheet) => &sheet.pins[pin].label.text.text.text,
                _ => "",
            },
            _ => "",
        }
    }

    /// `SCH_LABEL_BASE::GetShownText( &sheet, false )`: unescape; text-var
    /// expansion is not ported (NOTE(kicad parity), see COVERAGE.md).
    fn label_shown_text(&self, item: ItemId) -> String {
        unescape_string(self.label_raw_text(item))
    }

    /// Whether a symbol pin participates on the given sheet
    /// (`SCH_SYMBOL::GetPins( &sheet )` unit filter).
    fn pin_on_sheet(&self, item: ItemId, sheet: SheetKey) -> bool {
        let data = &self.arena[item];
        let ItemKind::SymbolPin { symbol, pin } = data.kind else {
            return false;
        };

        let screen = &self.sch.screens[data.screen];
        let entry = &screen.symbols[symbol];
        let unit = self
            .sch
            .symbol_unit_selection(data.screen, entry, &self.sheet_list.paths[sheet]);
        let pin_unit = entry.pins[pin].lib_pin.common.unit;

        unit == 0 || pin_unit == 0 || pin_unit == unit
    }

    /// `SCH_ITEM::ConnectionPropagatesTo` for the kinds we model.
    fn connection_propagates_to(&self, from: ItemId, to: ItemId) -> bool {
        let from_data = &self.arena[from];
        let to_data = &self.arena[to];

        match from_data.kind {
            // SCH_PIN: NC pins do not propagate (`sch_pin.cpp:1714`).
            ItemKind::SymbolPin { .. } => {
                let (_, pin, _) = self.pin_parts(from);
                pin.pin_type() != ElectricalPinType::Nc
            }

            // SCH_LINE: wire/bus lines only connect to like lines
            // (`sch_line.cpp:765`).
            ItemKind::Wire { .. } => !matches!(to_data.kind, ItemKind::Bus { .. }),
            ItemKind::Bus { .. } => !matches!(to_data.kind, ItemKind::Wire { .. }),

            // SCH_BUS_WIRE_ENTRY (`sch_bus_entry.cpp:615`).
            ItemKind::BusWireEntry { .. } => {
                if matches!(to_data.kind, ItemKind::Bus { .. }) {
                    return false;
                }

                if matches!(to_data.kind, ItemKind::Junction { .. }) && to_data.junction_is_bus {
                    return false;
                }

                if matches!(to_data.kind, ItemKind::Label { .. })
                    && is_bus_label(self.label_raw_text(to))
                {
                    return false;
                }

                !matches!(to_data.kind, ItemKind::BusWireEntry { .. })
            }

            _ => true,
        }
    }

    // =====================================================================
    // connection arena ops (SCH_CONNECTION methods needing graph context)
    // =====================================================================

    pub fn conn(&self, id: ConnId) -> &SchConnection {
        &self.conns[id]
    }

    fn new_conn(&mut self, parent: Option<ItemId>, sheet: SheetKey) -> ConnId {
        self.conns.push(SchConnection::new(parent, sheet));
        self.conns.len() - 1
    }

    /// `SCH_ITEM::Connection( &sheet )`.
    pub fn item_conn(&self, item: ItemId, sheet: SheetKey) -> Option<ConnId> {
        self.arena[item].connections.get(&sheet).copied()
    }

    /// `SCH_ITEM::InitializeConnection`.
    fn init_item_conn(&mut self, item: ItemId, sheet: SheetKey) -> ConnId {
        if let Some(&conn) = self.arena[item].connections.get(&sheet) {
            self.conns[conn].reset();
            // SetSheet
            self.conns[conn].sheet = sheet;
            self.conn_recache_name(conn);
            conn
        } else {
            let conn = self.new_conn(Some(item), sheet);
            self.conn_recache_name(conn);
            self.arena[item].connections.insert(sheet, conn);
            conn
        }
    }

    /// `SCH_ITEM::GetOrInitConnection`.
    fn get_or_init_item_conn(&mut self, item: ItemId, sheet: SheetKey) -> ConnId {
        match self.item_conn(item, sheet) {
            Some(conn) => conn,
            None => self.init_item_conn(item, sheet),
        }
    }

    /// `SCH_CONNECTION::recacheName()` (`sch_connection.cpp:416`).
    fn conn_recache_name(&mut self, id: ConnId) {
        let conn = &self.conns[id];

        let cached_name = if conn.name.is_empty() {
            "<NO NET>".to_owned()
        } else {
            format!("{}{}{}", conn.prefix, conn.name, conn.suffix)
        };

        let mut prepend_path = true;

        if conn.parent.is_none() || conn.conn_type == ConnectionType::None {
            prepend_path = false;
        }

        if let Some(driver) = conn.driver {
            match self.arena[driver].kind {
                ItemKind::GlobalLabel { .. } => prepend_path = false,
                ItemKind::SymbolPin { .. } => {
                    // Normal pins and global power pins do not need a path,
                    // but local power pins do.
                    prepend_path = self.pin_is_local_power(driver);
                }
                _ => {}
            }
        }

        let sheet = self.conns[id].sheet;

        let cached_name_with_path = if prepend_path {
            let mut s =
                self.sheet_list.paths[sheet].path_human_readable(self.sch, false, true);
            s.push_str(&cached_name);
            s
        } else {
            cached_name.clone()
        };

        let conn = &mut self.conns[id];
        conn.cached_name = cached_name;
        conn.cached_name_with_path = cached_name_with_path;
    }

    /// `SCH_CONNECTION::SetDriver` (recursive into members).
    fn conn_set_driver(&mut self, id: ConnId, driver: Option<ItemId>) {
        self.conns[id].driver = driver;
        self.conn_recache_name(id);

        let members = self.conns[id].members.clone();

        for member in members {
            self.conn_set_driver(member, driver);
        }
    }

    /// `SCH_CONNECTION::SetPrefix` (recursive).
    fn conn_set_prefix(&mut self, id: ConnId, prefix: &str) {
        self.conns[id].prefix = prefix.to_owned();
        self.conn_recache_name(id);

        let members = self.conns[id].members.clone();

        for member in members {
            self.conn_set_prefix(member, prefix);
        }
    }

    /// `SCH_CONNECTION::SetSuffix` (recursive).
    fn conn_set_suffix(&mut self, id: ConnId, suffix: &str) {
        self.conns[id].suffix = suffix.to_owned();
        self.conn_recache_name(id);

        let members = self.conns[id].members.clone();

        for member in members {
            self.conn_set_suffix(member, suffix);
        }
    }

    fn conn_set_name(&mut self, id: ConnId, name: &str) {
        self.conns[id].name = name.to_owned();
        self.conn_recache_name(id);
    }

    fn conn_set_type(&mut self, id: ConnId, conn_type: ConnectionType) {
        self.conns[id].conn_type = conn_type;
        self.conn_recache_name(id);
    }

    /// `SCH_CONNECTION::ConfigureFromLabel` (`sch_connection.cpp:140`).
    fn conn_configure_from_label(&mut self, id: ConnId, label: &str) {
        self.conns[id].members.clear();
        self.conns[id].name = label.to_owned();
        self.conns[id].local_name = label.to_owned();
        self.conns[id].local_prefix = self.conns[id].prefix.clone();

        let unescaped = unescape_string(label);

        if let Some((prefix, members)) = crate::net_settings::parse_bus_vector(&unescaped) {
            self.conns[id].conn_type = ConnectionType::Bus;
            self.conns[id].vector_prefix = prefix;

            let parent = self.conns[id].parent;
            let sheet = self.conns[id].sheet;
            let conn_prefix = self.conns[id].prefix.clone();

            for (i, vector_member) in members.iter().enumerate() {
                let member = self.new_conn(parent, sheet);
                self.conns[member].conn_type = ConnectionType::Net;
                self.conns[member].prefix = conn_prefix.clone();
                self.conns[member].local_name = vector_member.clone();
                self.conns[member].local_prefix = conn_prefix.clone();
                self.conns[member].vector_index = i as i64;
                self.conn_set_name(member, vector_member);
                self.conns[id].members.push(member);
            }
        } else if let Some((prefix, members)) = crate::net_settings::parse_bus_group(&unescaped) {
            self.conns[id].conn_type = ConnectionType::BusGroup;
            self.conns[id].bus_prefix = prefix.clone();

            // Named bus groups generate a net prefix, unnamed ones don't.
            let prefix = if prefix.is_empty() {
                prefix
            } else {
                format!("{prefix}.")
            };

            let parent = self.conns[id].parent;
            let sheet = self.conns[id].sheet;

            for group_member in &members {
                // Handle alias inside bus group member list.
                if let Some(alias) = self.bus_alias_cache.get(group_member).cloned() {
                    for alias_member in &alias.members {
                        let member = self.new_conn(parent, sheet);
                        self.conn_set_prefix(member, &prefix);
                        self.conn_configure_from_label(
                            member,
                            &escape_string_netname(alias_member),
                        );
                        self.conns[id].members.push(member);
                    }
                } else {
                    let member = self.new_conn(parent, sheet);
                    self.conn_set_prefix(member, &prefix);
                    self.conn_configure_from_label(member, group_member);
                    self.conns[id].members.push(member);
                }
            }
        } else {
            self.conns[id].conn_type = ConnectionType::Net;
        }

        self.conn_recache_name(id);
    }

    /// `SCH_CONNECTION::Clone` (`sch_connection.cpp:241`).
    fn conn_clone_from(&mut self, dst: ConnId, src: ConnId) {
        if dst == src {
            return;
        }

        let orig_type = self.conns[dst].conn_type;

        {
            let (src_vals, dst_conn) = {
                let s = &self.conns[src];
                (
                    (
                        s.driver,
                        s.sheet,
                        s.name.clone(),
                        s.conn_type,
                        s.local_name.clone(),
                        s.prefix.clone(),
                        s.suffix.clone(),
                        s.net_code,
                        s.bus_code,
                        s.vector_start,
                        s.vector_end,
                        s.vector_prefix.clone(),
                    ),
                    dst,
                )
            };

            let (
                driver,
                sheet,
                name,
                conn_type,
                src_local_name,
                src_prefix,
                suffix,
                net_code,
                bus_code,
                vector_start,
                vector_end,
                vector_prefix,
            ) = src_vals;

            let d = &mut self.conns[dst_conn];
            d.driver = driver;
            d.sheet = sheet;
            d.name = name;
            d.conn_type = conn_type;

            // m_local_name is only cloned if not set yet.
            if d.local_name.is_empty() {
                d.local_name = src_local_name;
                d.local_prefix = src_prefix.clone();
            }

            d.prefix = src_prefix;
            // m_bus_prefix is not cloned.
            d.suffix = suffix;
            d.net_code = net_code;
            d.bus_code = bus_code;
            d.vector_start = vector_start;
            d.vector_end = vector_end;
            // m_vector_index is not cloned.
            d.vector_prefix = vector_prefix;
            // subgraph code is not cloned.
        }

        let other_members = self.conns[src].members.clone();
        let src_type = self.conns[src].conn_type;
        let src_is_bus = matches!(src_type, ConnectionType::Bus | ConnectionType::BusGroup);

        // cloneMember helper: fresh connection cloned from the source
        // member, preserving the member's vector index.
        let dst_parent = self.conns[dst].parent;
        let dst_sheet = self.conns[dst].sheet;

        if orig_type == ConnectionType::Bus && src_type == ConnectionType::Bus {
            if self.conns[dst].members.is_empty() {
                for src_member in other_members {
                    let copy = self.clone_member(dst_parent, dst_sheet, src_member);
                    self.conns[dst].members.push(copy);
                }
            } else {
                let dst_members = self.conns[dst].members.clone();
                let clone_limit = dst_members.len().min(other_members.len());

                for i in 0..clone_limit {
                    self.conn_clone_from(dst_members[i], other_members[i]);
                }
            }
        } else if orig_type == ConnectionType::BusGroup && src_type == ConnectionType::BusGroup {
            if self.conns[dst].members.is_empty() {
                for src_member in other_members {
                    let copy = self.clone_member(dst_parent, dst_sheet, src_member);
                    self.conns[dst].members.push(copy);
                }
            } else {
                let dst_members = self.conns[dst].members.clone();

                for member in dst_members {
                    let local = self.conns[member].local_name.clone();

                    if let Some(&other) = other_members
                        .iter()
                        .find(|&&m| self.conns[m].local_name == local)
                    {
                        self.conn_clone_from(member, other);
                    }
                }
            }
        } else if src_is_bus {
            self.conns[dst].members.clear();

            for src_member in other_members {
                let copy = self.clone_member(dst_parent, dst_sheet, src_member);
                self.conns[dst].members.push(copy);
            }
        }

        self.conns[dst].conn_type = src_type;
        self.conn_recache_name(dst);
    }

    fn clone_member(&mut self, parent: Option<ItemId>, sheet: SheetKey, src: ConnId) -> ConnId {
        let copy = self.new_conn(parent, sheet);
        self.conn_clone_from(copy, src);
        self.conns[copy].vector_index = self.conns[src].vector_index;
        copy
    }

    /// `SCH_CONNECTION::IsSubsetOf` (`sch_connection.cpp:641`).
    fn conn_is_subset_of(&self, id: ConnId, other: ConnId) -> bool {
        if !self.conns[other].is_bus() {
            return false;
        }

        if !self.conns[id].is_bus() {
            return self.conns[other]
                .members
                .iter()
                .any(|&m| self.conns[m].full_local_name() == self.conns[id].full_local_name());
        }

        for &member in &self.conns[id].members {
            let name = self.conns[member].full_local_name();

            if !self.conns[other]
                .members
                .iter()
                .any(|&m| self.conns[m].full_local_name() == name)
            {
                return false;
            }
        }

        true
    }

    /// `SCH_CONNECTION::IsDriver` (`sch_connection.cpp:348`) — keyed off the
    /// owning item.
    fn item_is_driver(&self, item: ItemId, sheet: SheetKey) -> bool {
        match self.arena[item].kind {
            ItemKind::Label { .. }
            | ItemKind::GlobalLabel { .. }
            | ItemKind::HierLabel { .. }
            | ItemKind::SheetPin { .. } => true,

            ItemKind::SymbolPin { .. } => {
                let data = &self.arena[item];
                let (entry, _, sym) = self.pin_parts(item);

                if !sym.is_in_netlist {
                    // NOTE(kicad parity): the C++ checks IsPower() ||
                    // IsAnnotated() only when the parent is a SCH_SYMBOL —
                    // it always is here.
                    let _ = entry;
                }

                // Only annotated symbols should drive nets.
                self.pin_is_power(item)
                    || self.sch.symbol_is_annotated(
                        data.screen,
                        entry,
                        &self.sheet_list.paths[sheet],
                    )
            }

            _ => false,
        }
    }

    // =====================================================================
    // pin net names
    // =====================================================================

    /// `SCH_PIN::GetDefaultNetName( aPath, aForceNoConnect )`
    /// (`sch_pin.cpp:1517`).
    fn pin_default_net_name(&self, item: ItemId, sheet: SheetKey, force_no_connect: bool) -> String {
        let data = &self.arena[item];
        let (entry, pin, symbol) = self.pin_parts(item);
        let path = &self.sheet_list.paths[sheet];

        if self.pin_is_global_power(item) || self.pin_is_local_power(item) {
            let parent_is_power = entry
                .lib_symbol
                .as_ref()
                .is_some_and(|l| lib_symbol_is_global_power(l) || lib_symbol_is_local_power(l));

            if parent_is_power {
                return escape_string_netname(&self.sch.symbol_value(data.screen, entry, path));
            } else {
                return escape_string_netname(&pin.lib_pin.name);
            }
        }

        let mut name;
        let unconnected;

        if force_no_connect || pin.pin_type() == ElectricalPinType::Nc {
            unconnected = true;
            name = String::from("unconnected-(");
        } else {
            unconnected = false;
            name = String::from("Net-(");
        }

        // has_multiple: another pin on this sheet's unit with the same shown
        // name but different shown number (and matching NC-ness).
        let unit = self.sch.symbol_unit_selection(data.screen, entry, path);
        let mut has_multiple = false;

        for other in &entry.pins {
            if unit != 0 && other.lib_pin.common.unit != 0 && other.lib_pin.common.unit != unit {
                continue;
            }

            if other.shown_name() == pin.shown_name()
                && other.number != pin.number
                && unconnected == (other.pin_type() == ElectricalPinType::Nc)
            {
                has_multiple = true;
                break;
            }
        }

        let lib_pin_shown_name = pin.lib_pin.name.clone();
        let lib_pin_shown_number = pin.lib_pin.number.clone();
        let effective_pad_number =
            crate::string_utils::effective_pad_number(&lib_pin_shown_number);

        // Use timestamp for unannotated symbols.
        let ref_no_unit = self.sch.symbol_ref(data.screen, entry, path, false);

        if ref_no_unit.ends_with('?') {
            name.push_str(&symbol.common.uuid.as_string());

            let mut lib_pin_number = pin.lib_pin.number.clone();

            if effective_pad_number != lib_pin_shown_number && !effective_pad_number.is_empty() {
                lib_pin_number = effective_pad_number.clone();
            }

            name.push_str("-Pad");
            name.push_str(&lib_pin_number);
            name.push(')');
        } else if !lib_pin_shown_name.is_empty() && lib_pin_shown_name != lib_pin_shown_number {
            // Pin names might not be unique between different units, so the
            // unit token is included in the reference designator.
            name.push_str(&self.sch.symbol_ref(data.screen, entry, path, true));
            name.push('-');
            name.push_str(&escape_string_netname(&lib_pin_shown_name));

            if unconnected || has_multiple {
                name.push_str("-Pad");
                name.push_str(&escape_string_netname(&effective_pad_number));
            }

            name.push(')');
        } else {
            name.push_str(&ref_no_unit);
            name.push_str("-Pad");
            name.push_str(&escape_string_netname(&effective_pad_number));
            name.push(')');
        }

        name
    }

    // =====================================================================
    // driver names / priorities (CONNECTION_SUBGRAPH statics)
    // =====================================================================

    /// `CONNECTION_SUBGRAPH::GetDriverPriority` (`connection_graph.cpp:650`).
    pub fn get_driver_priority(&self, driver: ItemId) -> Priority {
        match self.arena[driver].kind {
            ItemKind::SheetPin { .. } => Priority::SheetPin,
            ItemKind::HierLabel { .. } => Priority::HierLabel,
            ItemKind::Label { .. } => Priority::LocalLabel,
            ItemKind::GlobalLabel { .. } => Priority::Global,
            ItemKind::SymbolPin { .. } => {
                let (entry, _, sym) = self.pin_parts(driver);

                if self.pin_is_global_power(driver) {
                    Priority::GlobalPowerPin
                } else if self.pin_is_local_power(driver) {
                    Priority::LocalPowerPin
                } else {
                    let lib_ref = entry
                        .lib_symbol
                        .as_ref()
                        .and_then(|l| l.field(kicad_sch::FieldT::Reference))
                        .map(|f| f.text.text.clone())
                        .unwrap_or_default();

                    if sym.symbol.excluded_from_board || lib_ref.starts_with('#') {
                        Priority::None
                    } else {
                        Priority::Pin
                    }
                }
            }
            _ => Priority::None,
        }
    }

    /// `CONNECTION_SUBGRAPH::driverName` (`connection_graph.cpp:468`).
    fn driver_name(&self, sg: SgId, item: ItemId) -> String {
        let subgraph = &self.subgraphs[sg];

        match self.arena[item].kind {
            ItemKind::SymbolPin { .. } => {
                let force_no_connect = subgraph.no_connect.is_some();
                self.pin_default_net_name(item, subgraph.sheet, force_no_connect)
            }

            ItemKind::Label { .. }
            | ItemKind::GlobalLabel { .. }
            | ItemKind::HierLabel { .. } => {
                escape_string_netname(&self.label_shown_text(item))
            }

            ItemKind::SheetPin { .. } => {
                // Sheet pins resolve variables against their parent sheet's
                // path; without var expansion the text is path-independent.
                escape_string_netname(&self.label_shown_text(item))
            }

            _ => String::new(),
        }
    }

    /// `CONNECTION_SUBGRAPH::GetNameForDriver` (cached).
    fn name_for_driver(&mut self, sg: SgId, item: ItemId) -> String {
        if let Some(name) = self.subgraphs[sg].driver_name_cache.get(&item) {
            return name.clone();
        }

        let name = self.driver_name(sg, item);
        self.subgraphs[sg]
            .driver_name_cache
            .insert(item, name.clone());
        name
    }

    // =====================================================================
    // subgraph ops
    // =====================================================================

    fn new_subgraph(&mut self, sheet: SheetKey) -> SgId {
        self.subgraphs.push(Subgraph {
            code: -1,
            sheet,
            ..Default::default()
        });
        self.subgraphs.len() - 1
    }

    /// `CONNECTION_SUBGRAPH::AddItem` (`connection_graph.cpp:612`).
    fn subgraph_add_item(&mut self, sg: SgId, item: ItemId) {
        self.subgraphs[sg].items.insert(item);

        let sheet = self.subgraphs[sg].sheet;

        if self.item_is_driver(item, sheet) {
            self.subgraphs[sg].drivers.insert(item);
        }

        match self.arena[item].kind {
            ItemKind::SheetPin { .. } => {
                self.subgraphs[sg].hier_pins.insert(item);
            }
            ItemKind::HierLabel { .. } => {
                self.subgraphs[sg].hier_ports.insert(item);
            }
            _ => {}
        }
    }

    /// `CONNECTION_SUBGRAPH::Absorb` (`connection_graph.cpp:575`).
    fn subgraph_absorb(&mut self, sg: SgId, other: SgId) {
        let code = self.subgraphs[sg].code;
        let sheet = self.subgraphs[sg].sheet;
        let other_items: Vec<ItemId> = self.subgraphs[other].items.iter().copied().collect();

        for item in other_items {
            if let Some(conn) = self.item_conn(item, sheet) {
                self.conns[conn].subgraph_code = code;
            }

            self.subgraph_add_item(sg, item);
        }

        let other_absorbed: BTreeSet<SgId> = self.subgraphs[other].absorbed_subgraphs.clone();
        self.subgraphs[sg].absorbed_subgraphs.insert(other);
        self.subgraphs[sg]
            .absorbed_subgraphs
            .extend(other_absorbed.iter().copied());

        // unordered_map::insert keeps existing keys.
        let other_bus_neighbors = self.subgraphs[other].bus_neighbors.clone();

        for (k, v) in other_bus_neighbors {
            self.subgraphs[sg].bus_neighbors.entry(k).or_insert(v);
        }

        let other_bus_parents = self.subgraphs[other].bus_parents.clone();

        for (k, v) in other_bus_parents {
            self.subgraphs[sg].bus_parents.entry(k).or_insert(v);
        }

        let other_multiple = self.subgraphs[other].multiple_drivers;
        self.subgraphs[sg].multiple_drivers |= other_multiple;

        // set_absorbed_by recursively.
        fn set_absorbed_by(subgraphs: &mut Vec<Subgraph>, child: SgId, by: SgId) {
            subgraphs[child].absorbed_by = Some(by);
            let children: Vec<SgId> = subgraphs[child].absorbed_subgraphs.iter().copied().collect();

            for sub in children {
                set_absorbed_by(subgraphs, sub, by);
            }
        }

        self.subgraphs[other].absorbed = true;
        self.subgraphs[other].dirty = false;
        self.subgraphs[other].driver = None;
        self.subgraphs[other].driver_connection = None;

        set_absorbed_by(&mut self.subgraphs, other, sg);
    }

    /// `CONNECTION_SUBGRAPH::ResolveDrivers` (`connection_graph.cpp:268`).
    fn resolve_drivers(&mut self, sg: SgId, _check_multiple: bool) -> bool {
        let mut highest_priority = Priority::Invalid;
        let mut candidates: Vec<ItemId> = Vec::new();
        let mut strong_drivers: BTreeSet<ItemId> = BTreeSet::new();

        self.subgraphs[sg].driver = None;

        let drivers: Vec<ItemId> = self.subgraphs[sg].drivers.iter().copied().collect();

        for item in drivers {
            let item_priority = self.get_driver_priority(item);

            if item_priority == Priority::Pin {
                let (_, _, sym) = self.pin_parts(item);

                if !sym.is_in_netlist {
                    continue;
                }
            }

            if item_priority >= Priority::HierLabel {
                strong_drivers.insert(item);
            }

            if item_priority > highest_priority {
                candidates.clear();
                candidates.push(item);
                highest_priority = item_priority;
            } else if !candidates.is_empty() && item_priority == highest_priority {
                candidates.push(item);
            }
        }

        if highest_priority >= Priority::HierLabel {
            self.subgraphs[sg].strong_driver = true;
        }

        // Power pins are 5, global labels are 6.
        self.subgraphs[sg].local_driver = highest_priority < Priority::GlobalPowerPin;

        if !candidates.is_empty() {
            // Pre-compute names for the comparator (cached).
            let mut names: HashMap<ItemId, String> = HashMap::new();

            for &c in &candidates {
                let name = self.name_for_driver(sg, c);
                names.insert(c, name);
            }

            let sheet = self.subgraphs[sg].sheet;
            let mut sorted = candidates.clone();
            sorted.sort_by(|&a, &b| {
                let a_conn = self.item_conn(a, sheet);
                let b_conn = self.item_conn(b, sheet);
                let c = self.compare_drivers(a, a_conn, &names[&a], b, b_conn, &names[&b]);

                c.cmp(&0)
            });

            self.subgraphs[sg].driver = sorted.first().copied();
        }

        if strong_drivers.len() > 1 {
            self.subgraphs[sg].multiple_drivers = true;
        }

        // Drop weak drivers.
        if self.subgraphs[sg].strong_driver {
            self.subgraphs[sg].drivers = strong_drivers;
        }

        // Cache driver connection.
        if let Some(driver) = self.subgraphs[sg].driver {
            let sheet = self.subgraphs[sg].sheet;
            let conn = self
                .item_conn(driver, sheet)
                .expect("driver items always have a connection");

            self.subgraphs[sg].driver_connection = Some(conn);

            let name = self.name_for_driver(sg, driver);
            self.conn_configure_from_label(conn, &name);
            self.conn_set_driver(conn, Some(driver));
            self.conns[conn].dirty = false;
        } else if !self.subgraphs[sg].is_bus_member {
            self.subgraphs[sg].driver_connection = None;
        }

        self.subgraphs[sg].driver.is_some()
    }

    /// `compareDrivers` (`connection_graph.cpp:195`).  Returns -1 / 0 / 1.
    fn compare_drivers(
        &self,
        a: ItemId,
        a_conn: Option<ConnId>,
        a_name: &str,
        b: ItemId,
        b_conn: Option<ConnId>,
        b_name: &str,
    ) -> i32 {
        let pa = self.get_driver_priority(a);
        let pb = self.get_driver_priority(b);

        if pa != pb {
            return if pa > pb { -1 } else { 1 };
        }

        if let (Some(ac), Some(bc)) = (a_conn, b_conn) {
            if self.conns[ac].is_bus() && self.conns[bc].is_bus() {
                let a_in_b = self.conn_is_subset_of(ac, bc);
                let b_in_a = self.conn_is_subset_of(bc, ac);

                if b_in_a && !a_in_b {
                    return -1;
                }

                if a_in_b && !b_in_a {
                    return 1;
                }
            }
        }

        if matches!(self.arena[a].kind, ItemKind::SymbolPin { .. })
            && matches!(self.arena[b].kind, ItemKind::SymbolPin { .. })
        {
            let (entry_a, _, _) = self.pin_parts(a);
            let (entry_b, _, _) = self.pin_parts(b);

            let a_global = entry_a
                .lib_symbol
                .as_ref()
                .is_some_and(lib_symbol_is_global_power);
            let b_global = entry_b
                .lib_symbol
                .as_ref()
                .is_some_and(lib_symbol_is_global_power);

            if a_global != b_global {
                return if a_global { -1 } else { 1 };
            }

            let a_local = entry_a
                .lib_symbol
                .as_ref()
                .is_some_and(lib_symbol_is_local_power);
            let b_local = entry_b
                .lib_symbol
                .as_ref()
                .is_some_and(lib_symbol_is_local_power);

            if a_local != b_local {
                return if a_local { -1 } else { 1 };
            }
        }

        if let (
            ItemKind::SheetPin {
                sheet_item: sa,
                pin: pina,
            },
            ItemKind::SheetPin {
                sheet_item: sb,
                pin: pinb,
            },
        ) = (self.arena[a].kind, self.arena[b].kind)
        {
            let shape_a = self.sheet_pin_shape(self.arena[a].screen, sa, pina);
            let shape_b = self.sheet_pin_shape(self.arena[b].screen, sb, pinb);

            if shape_a != shape_b {
                if shape_a == kicad_sch::LabelFlagShape::Output {
                    return -1;
                }

                if shape_b == kicad_sch::LabelFlagShape::Output {
                    return 1;
                }
            }
        }

        let a_low_quality = a_name.contains("-Pad");
        let b_low_quality = b_name.contains("-Pad");

        if a_low_quality != b_low_quality {
            return if a_low_quality { 1 } else { -1 };
        }

        match a_name.cmp(b_name) {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Greater => 1,
            std::cmp::Ordering::Equal => 0,
        }
    }

    fn sheet_pin_shape(
        &self,
        screen: usize,
        sheet_item: usize,
        pin: usize,
    ) -> kicad_sch::LabelFlagShape {
        match &self.sch.screens[screen].file.items[sheet_item] {
            SchItem::Sheet(sheet) => sheet.pins[pin].label.shape,
            _ => kicad_sch::LabelFlagShape::Unspecified,
        }
    }

    /// `CONNECTION_SUBGRAPH::GetNetName` (`connection_graph.cpp:390`).
    pub fn subgraph_net_name(&self, sg: SgId) -> String {
        let subgraph = &self.subgraphs[sg];

        let Some(driver) = subgraph.driver else {
            return String::new();
        };

        if subgraph.dirty {
            return String::new();
        }

        match self.item_conn(driver, subgraph.sheet) {
            Some(conn) => self.conns[conn].name(false).to_owned(),
            None => String::new(),
        }
    }

    /// `CONNECTION_SUBGRAPH::GetAllBusLabels` (`connection_graph.cpp:408`).
    fn subgraph_all_bus_labels(&self, sg: SgId) -> Vec<ItemId> {
        let subgraph = &self.subgraphs[sg];
        let mut labels = Vec::new();

        for &item in &subgraph.drivers {
            if matches!(
                self.arena[item].kind,
                ItemKind::Label { .. } | ItemKind::GlobalLabel { .. } | ItemKind::HierLabel { .. }
            ) {
                if let Some(conn) = self.item_conn(item, subgraph.sheet) {
                    if matches!(
                        self.conns[conn].conn_type,
                        ConnectionType::Bus | ConnectionType::BusGroup
                    ) {
                        labels.push(item);
                    }
                }
            }
        }

        labels
    }

    /// `CONNECTION_SUBGRAPH::UpdateItemConnections`
    /// (`connection_graph.cpp:626`).
    fn subgraph_update_item_connections(&mut self, sg: SgId) {
        let Some(driver_conn) = self.subgraphs[sg].driver_connection else {
            return;
        };

        let sheet = self.subgraphs[sg].sheet;
        let items: Vec<ItemId> = self.subgraphs[sg].items.iter().copied().collect();

        for item in items {
            let item_conn = self.get_or_init_item_conn(item, sheet);

            let driver_is_bus = self.conns[driver_conn].is_bus();
            let driver_is_net = self.conns[driver_conn].is_net();
            let item_is_bus = self.conns[item_conn].is_bus();
            let item_is_net = self.conns[item_conn].is_net();

            if (driver_is_bus && item_is_net) || (driver_is_net && item_is_bus) {
                continue;
            }

            self.conn_clone_from(item_conn, driver_conn);
            self.conns[item_conn].dirty = false;
        }
    }

    // =====================================================================
    // updateItemConnectivity (`connection_graph.cpp:1433`)
    // =====================================================================

    fn update_item_connectivity(&mut self, sheet: SheetKey) {
        let Some(screen_idx) = self.screen_of_sheet(sheet) else {
            return;
        };

        let mut connection_map: BTreeMap<(i32, i32), Vec<ItemId>> = BTreeMap::new();
        let item_ids: Vec<ItemId> = self.screen_items[screen_idx].clone();

        // Group symbol pins per symbol for the jumper handling.
        let mut symbol_pins: HashMap<usize, Vec<ItemId>> = HashMap::new();

        for &item in &item_ids {
            match self.arena[item].kind {
                ItemKind::SheetPin { .. } => {
                    self.init_item_conn(item, sheet);
                    self.arena[item].connected.remove(&sheet);
                    let pos = self.arena[item].points[0];
                    connection_map.entry((pos.x, pos.y)).or_default().push(item);
                    self.items.push(item);
                }

                ItemKind::SymbolPin { symbol, .. } => {
                    if !self.pin_on_sheet(item, sheet) {
                        continue;
                    }

                    self.items.push(item);
                    let conn = self.init_item_conn(item, sheet);
                    self.conn_set_type(conn, ConnectionType::Net);

                    let name = self.pin_default_net_name(item, sheet, false);
                    self.arena[item].connected.remove(&sheet);

                    if self.pin_is_global_power(item) {
                        self.conn_set_name(conn, &name);
                        self.global_power_pins.push((sheet, item));
                    }

                    let pos = self.arena[item].points[0];
                    connection_map.entry((pos.x, pos.y)).or_default().push(item);
                    symbol_pins.entry(symbol).or_default().push(item);
                }

                _ => {
                    // updateGenericItemConnectivity.
                    let points = self.arena[item].points.clone();
                    self.arena[item].connected.remove(&sheet);
                    self.items.push(item);
                    let conn = self.init_item_conn(item, sheet);

                    match self.arena[item].kind {
                        ItemKind::Bus { .. } => self.conn_set_type(conn, ConnectionType::Bus),
                        ItemKind::Wire { .. } => self.conn_set_type(conn, ConnectionType::Net),
                        ItemKind::BusBusEntry { .. } => {
                            self.conn_set_type(conn, ConnectionType::Bus);
                            self.arena[item].bus_bus_entry_connected = [None, None];
                        }
                        ItemKind::BusWireEntry { .. } => {
                            self.conn_set_type(conn, ConnectionType::Net);
                            self.arena[item].bus_entry_connected_bus = None;
                        }
                        _ => {}
                    }

                    for point in &points {
                        connection_map
                            .entry((point.x, point.y))
                            .or_default()
                            .push(item);
                    }

                    // Special case for labels that overlap wires: enforce
                    // connectivity for all lines under the label position.
                    if self.arena[item].kind.is_label_kind() {
                        let point = self.arena[item].points[0];
                        let mut overlapping: Vec<ItemId> = Vec::new();

                        for &line in &self.screen_items[screen_idx] {
                            if !matches!(
                                self.arena[line].kind,
                                ItemKind::Wire { .. } | ItemKind::Bus { .. }
                            ) {
                                continue;
                            }

                            // SCH_LINE::HitTest( point, -1 ).
                            let start = self.arena[line].points[0];
                            let end = self.arena[line].points[1];

                            if point == start
                                || point == end
                                || test_segment_hit(point, start, end, 1)
                            {
                                overlapping.push(line);
                            }
                        }

                        // NOTE(kicad parity): the C++ counts every SCH_LINE
                        // (including graphic lines) toward the >= 2 check;
                        // graphic lines never form connections, so only
                        // wire/bus lines are considered here.
                        if overlapping.len() >= 2 {
                            for line in overlapping {
                                connection_map
                                    .entry((point.x, point.y))
                                    .or_default()
                                    .push(line);
                            }
                        }
                    }

                    // Junctions connect wires that pass through their
                    // position as midpoints.  This handles schematics where
                    // a wire was not split at a junction point, which can
                    // happen when a wire is placed over an existing junction
                    // without the schematic topology being updated.
                    //
                    // NOTE(kicad parity / version gap): this rule is
                    // **master-only**.  Upstream added it in
                    // `6b8479c967c8709ff34a5e7a8e7154e56e7dc275`
                    // ("Fix pin connectivity when junction is at wire
                    // midpoint", fixes kicad issue 23143), which is in the
                    // pinned corpus revision `87de73b` but is *not* in the
                    // 9.0 branch.  Consequently `kicad-cli` 9.0.2 leaves
                    // such a tee OPEN where we (correctly, for master)
                    // report one net.  This is a deliberate, known oracle
                    // divergence; do not "fix" it towards 9.0.2.  No corpus
                    // schematic exercises it, so no oracle test covers it —
                    // `tests/connectivity.rs::junction_at_wire_midpoint_*`
                    // pins the behaviour instead.  See COVERAGE.md.
                    if matches!(self.arena[item].kind, ItemKind::Junction { .. }) {
                        let point = self.arena[item].points[0];

                        for &line in &self.screen_items[screen_idx] {
                            if !matches!(
                                self.arena[line].kind,
                                ItemKind::Wire { .. } | ItemKind::Bus { .. }
                            ) {
                                continue;
                            }

                            let start = self.arena[line].points[0];
                            let end = self.arena[line].points[1];

                            // GetBusesAndWires( point, aIgnoreEndpoints =
                            // true ).
                            if point == start || point == end {
                                continue;
                            }

                            if is_point_on_segment(start, end, point) {
                                connection_map
                                    .entry((point.x, point.y))
                                    .or_default()
                                    .push(line);
                            }
                        }
                    }
                }
            }
        }

        // Jumper pin groups (updateSymbolConnectivity tail).
        let sch = self.sch;

        for (symbol_entry_idx, pins) in &symbol_pins {
            let entry = &sch.screens[screen_idx].symbols[*symbol_entry_idx];
            let Some(lib) = &entry.lib_symbol else { continue };

            let mut linked_groups: Vec<Vec<ItemId>> = Vec::new();

            if lib.duplicate_pin_numbers_are_jumpers {
                let mut by_number: BTreeMap<&str, Vec<ItemId>> = BTreeMap::new();

                for &pin in pins {
                    let (_, eff_pin, _) = self.pin_parts(pin);
                    by_number
                        .entry(eff_pin.number.as_str())
                        .or_default()
                        .push(pin);
                }

                linked_groups.extend(by_number.into_values());
            }

            // NOTE(kicad parity): the C++ SCH_SYMBOL::GetPin( number )
            // search spans all units; this port only considers the pins on
            // this sheet's unit.
            for group in &lib.jumper_pin_groups {
                let mut group_pins: Vec<ItemId> = Vec::new();

                for pin_number in group {
                    if let Some(&pin) = pins.iter().find(|&&p| {
                        let (_, eff_pin, _) = self.pin_parts(p);
                        eff_pin.number == *pin_number
                    }) {
                        group_pins.push(pin);
                    }
                }

                linked_groups.push(group_pins);
            }

            for group in linked_groups {
                for i in 0..group.len() {
                    for j in i + 1..group.len() {
                        self.add_connection_to(sheet, group[i], group[j]);
                        self.add_connection_to(sheet, group[j], group[i]);
                    }
                }
            }
        }

        // Second phase: per-point processing.
        let keys: Vec<(i32, i32)> = connection_map.keys().copied().collect();

        for key in keys {
            let mut connection_vec = connection_map.remove(&key).unwrap_or_default();
            connection_vec.sort_unstable();
            connection_vec.dedup();

            let point = Vector2I::new(key.0, key.1);

            // Pre-scan: bus at this location (SCH_SCREEN::GetBus, accuracy
            // 1).
            let bus_line = self.find_bus_line(screen_idx, point);

            for idx in 0..connection_vec.len() {
                let connected_item = connection_vec[idx];

                match self.arena[connected_item].kind {
                    ItemKind::BusWireEntry { .. } => {
                        if connection_vec.len() == 1 {
                            if let Some(bus) = bus_line {
                                self.arena[connected_item].bus_entry_connected_bus = Some(bus);
                            }
                        }
                    }
                    ItemKind::BusBusEntry { .. } => {
                        if let Some(bus) = bus_line {
                            let entry_pos = self.arena[connected_item].points[0];

                            if point == entry_pos {
                                self.arena[connected_item].bus_bus_entry_connected[0] = Some(bus);
                            } else {
                                self.arena[connected_item].bus_bus_entry_connected[1] = Some(bus);
                            }

                            self.add_connection_to(sheet, connected_item, bus);
                            self.add_connection_to(sheet, bus, connected_item);
                            continue;
                        }
                    }
                    ItemKind::Junction { .. } => {
                        self.arena[connected_item].junction_is_bus = bus_line.is_some();
                    }
                    _ => {}
                }

                for &test_item in &connection_vec {
                    if test_item == connected_item {
                        continue;
                    }

                    // Set up the link between the bus entry net and the bus.
                    if matches!(self.arena[connected_item].kind, ItemKind::BusWireEntry { .. })
                        && matches!(self.arena[test_item].kind, ItemKind::Bus { .. })
                    {
                        self.arena[connected_item].bus_entry_connected_bus = Some(test_item);
                    }

                    // Bus entries only connect to bus lines on the end that
                    // touches a bus.
                    let bus_connection_ok = if matches!(
                        self.arena[connected_item].kind,
                        ItemKind::BusWireEntry { .. }
                    ) {
                        bus_line.is_none()
                            || matches!(self.arena[test_item].kind, ItemKind::Bus { .. })
                    } else if matches!(self.arena[test_item].kind, ItemKind::BusWireEntry { .. }) {
                        bus_line.is_none()
                            || matches!(self.arena[connected_item].kind, ItemKind::Bus { .. })
                    } else {
                        true
                    };

                    if self.connection_propagates_to(connected_item, test_item)
                        && self.connection_propagates_to(test_item, connected_item)
                        && bus_connection_ok
                    {
                        self.add_connection_to(sheet, connected_item, test_item);
                    }
                }

                // Manual scan for a bus item missed earlier.
                if matches!(self.arena[connected_item].kind, ItemKind::BusWireEntry { .. })
                    && self.arena[connected_item].bus_entry_connected_bus.is_none()
                {
                    if let Some(bus) = self.find_bus_line(screen_idx, point) {
                        self.arena[connected_item].bus_entry_connected_bus = Some(bus);
                    }
                }
            }
        }
    }

    fn add_connection_to(&mut self, sheet: SheetKey, item: ItemId, other: ItemId) {
        self.arena[item]
            .connected
            .entry(sheet)
            .or_default()
            .insert(other);
    }

    /// `SCH_SCREEN::GetBus( point )` — first bus line hit within accuracy 1.
    fn find_bus_line(&self, screen_idx: usize, point: Vector2I) -> Option<ItemId> {
        for &line in &self.screen_items[screen_idx] {
            if !matches!(self.arena[line].kind, ItemKind::Bus { .. }) {
                continue;
            }

            let start = self.arena[line].points[0];
            let end = self.arena[line].points[1];

            if point == start || point == end || test_segment_hit(point, start, end, 1) {
                return Some(line);
            }
        }

        None
    }

    /// The label part of `SCH_SCREEN::TestDanglingEnds` /
    /// `SCH_LABEL_BASE::UpdateDanglingState` (`sch_label.cpp:1245`): labels
    /// that land on a bus/wire segment midpoint get explicit connections.
    fn test_dangling_ends(&mut self, sheet: SheetKey) {
        let Some(screen_idx) = self.screen_of_sheet(sheet) else {
            return;
        };

        let item_ids: Vec<ItemId> = self.screen_items[screen_idx].clone();

        for &label in &item_ids {
            if !self.arena[label].kind.is_label_kind() {
                continue;
            }

            let text_pos = self.arena[label].points[0];

            // Exact-position pass: a pin / label / sheet pin / no-connect at
            // the label position means the label is not dangling (those
            // connections are already in the connection map).
            let mut dangling = true;

            for &other in &item_ids {
                if other == label {
                    continue;
                }

                let matches_kind = match self.arena[other].kind {
                    ItemKind::SymbolPin { .. } => self.pin_on_sheet(other, sheet),
                    k if k.is_label_kind() => true,
                    ItemKind::SheetPin { .. } => true,
                    ItemKind::NoConnect { .. } => true,
                    _ => false,
                };

                if matches_kind && self.arena[other].points[0] == text_pos {
                    dangling = false;
                    break;
                }
            }

            if !dangling {
                continue;
            }

            // Bus pass, then wire pass: first segment hit wins.
            let mut hit = None;

            for &line in &item_ids {
                if !matches!(self.arena[line].kind, ItemKind::Bus { .. }) {
                    continue;
                }

                let start = self.arena[line].points[0];
                let end = self.arena[line].points[1];

                if test_segment_hit(text_pos, start, end, 1) {
                    hit = Some(line);
                    break;
                }
            }

            if hit.is_none() {
                for &line in &item_ids {
                    if !matches!(self.arena[line].kind, ItemKind::Wire { .. }) {
                        continue;
                    }

                    let start = self.arena[line].points[0];
                    let end = self.arena[line].points[1];

                    if test_segment_hit(text_pos, start, end, 1) {
                        hit = Some(line);
                        break;
                    }
                }
            }

            if let Some(line) = hit {
                self.add_connection_to(sheet, label, line);
                self.add_connection_to(sheet, line, label);
            }
        }
    }

    // =====================================================================
    // buildConnectionGraph phases
    // =====================================================================

    /// `CONNECTION_GRAPH::buildItemSubGraphs` (`connection_graph.cpp:1616`).
    fn build_item_sub_graphs(&mut self) {
        // Recache all bus aliases.
        self.bus_alias_cache.clear();

        for alias in &self.sch.bus_aliases {
            self.bus_alias_cache
                .insert(alias.name.clone(), alias.clone());
        }

        // Build subgraphs from items, ordered by sheet rank (the SheetKey
        // *is* the sheet's index in the sorted sheet list).
        let item_list = self.items.clone();

        for item in item_list {
            let mut sheets: Vec<SheetKey> =
                self.arena[item].connections.keys().copied().collect();
            sheets.sort_unstable();

            for sheet in sheets {
                let connection = self.arena[item].connections[&sheet];

                if self.conns[connection].subgraph_code != 0 {
                    continue;
                }

                let sg = self.new_subgraph(sheet);
                let code = self.last_subgraph_code;
                self.last_subgraph_code += 1;
                self.subgraphs[sg].code = code;

                self.subgraph_add_item(sg, item);
                self.conns[connection].subgraph_code = code;
                self.item_to_subgraph_map.insert(item, sg);

                let mut memberlist: Vec<ItemId> = Vec::new();
                let mut candidates: HashSet<ItemId> = HashSet::new();

                // get_items filter.
                let consider = |graph: &mut ConnectionGraph<'a>,
                                    candidates: &mut HashSet<ItemId>,
                                    candidate: ItemId|
                 -> bool {
                    let conn = graph.get_or_init_item_conn(candidate, sheet);
                    let unique = !candidates.contains(&candidate);

                    if graph.conns[conn].subgraph_code == 0 {
                        candidates.insert(candidate);
                    }

                    unique && graph.conns[conn].subgraph_code == 0
                };

                let connected: Vec<ItemId> = self.arena[item]
                    .connected
                    .get(&sheet)
                    .map(|s| s.iter().copied().collect())
                    .unwrap_or_default();

                for citem in connected {
                    if consider(self, &mut candidates, citem) {
                        memberlist.push(citem);
                    }
                }

                let mut i = 0;

                while i < memberlist.len() {
                    let connected_item = memberlist[i];
                    i += 1;

                    if matches!(self.arena[connected_item].kind, ItemKind::NoConnect { .. }) {
                        self.subgraphs[sg].no_connect = Some(connected_item);
                    }

                    let connected_conn = match self.item_conn(connected_item, sheet) {
                        Some(c) => c,
                        None => continue,
                    };

                    if self.conns[connected_conn].subgraph_code == 0 {
                        self.conns[connected_conn].subgraph_code = code;
                        self.item_to_subgraph_map.insert(connected_item, sg);
                        self.subgraph_add_item(sg, connected_item);

                        let next: Vec<ItemId> = self.arena[connected_item]
                            .connected
                            .get(&sheet)
                            .map(|s| s.iter().copied().collect())
                            .unwrap_or_default();

                        for citem in next {
                            if candidates.contains(&citem) {
                                continue;
                            }

                            if consider(self, &mut candidates, citem) {
                                memberlist.push(citem);
                            }
                        }
                    }
                }

                self.subgraphs[sg].dirty = true;
            }
        }
    }

    /// `CONNECTION_GRAPH::resolveAllDrivers` (`connection_graph.cpp:1736`).
    fn resolve_all_drivers(&mut self) {
        let dirty_graphs: Vec<SgId> = (0..self.subgraphs.len())
            .filter(|&sg| self.subgraphs[sg].dirty)
            .collect();

        for sg in dirty_graphs {
            if !self.subgraphs[sg].dirty {
                continue;
            }

            // Special processing for some items.
            let items: Vec<ItemId> = self.subgraphs[sg].items.iter().copied().collect();

            for item in items {
                match self.arena[item].kind {
                    ItemKind::NoConnect { .. } => {
                        self.subgraphs[sg].no_connect = Some(item);
                    }
                    ItemKind::BusWireEntry { .. } => {
                        self.subgraphs[sg].bus_entry = Some(item);
                    }
                    ItemKind::SymbolPin { .. } => {
                        let (_, pin, _) = self.pin_parts(item);

                        if pin.pin_type() == ElectricalPinType::Nc {
                            self.subgraphs[sg].no_connect = Some(item);
                        }
                    }
                    _ => {}
                }
            }

            self.resolve_drivers(sg, true);
            self.subgraphs[sg].dirty = false;
        }

        // Now discard any non-driven subgraphs from further consideration.
        self.driver_subgraphs = (0..self.subgraphs.len())
            .filter(|&sg| self.subgraphs[sg].driver.is_some())
            .collect();
    }

    /// `CONNECTION_GRAPH::collectAllDriverValues`
    /// (`connection_graph.cpp:1810`).
    fn collect_all_driver_values(&mut self) {
        let driver_subgraphs = self.driver_subgraphs.clone();

        for sg in driver_subgraphs {
            let conn = self.subgraphs[sg]
                .driver_connection
                .expect("driver subgraphs have driver connections");
            let full_name = self.conns[conn].name(false).to_owned();
            let name = self.conns[conn].name(true).to_owned();

            self.net_name_to_subgraphs_map
                .entry(full_name.clone())
                .or_default()
                .push(sg);

            if self.conns[conn].conn_type == ConnectionType::Bus {
                let prefix_only = format!(
                    "{}[]",
                    full_name.split('[').next().unwrap_or(&full_name)
                );
                self.net_name_to_subgraphs_map
                    .entry(prefix_only)
                    .or_default()
                    .push(sg);
            }

            self.subgraphs[sg].dirty = true;

            if self.subgraphs[sg].strong_driver {
                let driver = self.subgraphs[sg].driver.expect("checked above");
                let sheet = self.subgraphs[sg].sheet;

                match self.arena[driver].kind {
                    ItemKind::Label { .. } | ItemKind::HierLabel { .. } => {
                        self.local_label_cache
                            .entry((sheet, name.clone()))
                            .or_default()
                            .push(sg);
                    }
                    ItemKind::GlobalLabel { .. } => {
                        self.global_label_cache
                            .entry(name.clone())
                            .or_default()
                            .push(sg);
                    }
                    ItemKind::SymbolPin { .. } => {
                        if self.pin_is_global_power(driver) {
                            self.global_label_cache
                                .entry(name.clone())
                                .or_default()
                                .push(sg);
                        } else if self.pin_is_local_power(driver) {
                            self.local_label_cache
                                .entry((sheet, name.clone()))
                                .or_default()
                                .push(sg);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// `CONNECTION_GRAPH::generateGlobalPowerPinSubGraphs`
    /// (`connection_graph.cpp:1948`).
    fn generate_global_power_pin_subgraphs(&mut self) {
        // Sort power pins for deterministic processing order.
        let mut power_pins = self.global_power_pins.clone();

        power_pins.sort_by(|a, b| {
            let path_cmp = self.sheet_list.paths[a.0].cmp_path(&self.sheet_list.paths[b.0]);

            if path_cmp != std::cmp::Ordering::Equal {
                return path_cmp;
            }

            let ref_a = {
                let data = &self.arena[a.1];
                let (entry, _, _) = self.pin_parts(a.1);
                self.sch
                    .symbol_ref(data.screen, entry, &self.sheet_list.paths[a.0], false)
            };
            let ref_b = {
                let data = &self.arena[b.1];
                let (entry, _, _) = self.pin_parts(b.1);
                self.sch
                    .symbol_ref(data.screen, entry, &self.sheet_list.paths[b.0], false)
            };

            ref_a.cmp(&ref_b).then_with(|| {
                let num_a = {
                    let (_, pin, _) = self.pin_parts(a.1);
                    pin.number.clone()
                };
                let num_b = {
                    let (_, pin, _) = self.pin_parts(b.1);
                    pin.number.clone()
                };
                num_a.cmp(&num_b)
            })
        });

        let mut global_power_pin_subgraphs: HashMap<i32, SgId> = HashMap::new();

        for (sheet, pin) in power_pins {
            let (entry, _, _) = self.pin_parts(pin);
            let lib_is_global_power = entry
                .lib_symbol
                .as_ref()
                .is_some_and(lib_symbol_is_global_power);

            let has_connections = self.arena[pin]
                .connected
                .get(&sheet)
                .map(|s| !s.is_empty())
                .unwrap_or(false);

            if has_connections && !lib_is_global_power {
                // ERC will warn about this: user has wired up an invisible
                // pin.
                continue;
            }

            let connection = self.get_or_init_item_conn(pin, sheet);

            // If this pin already has a subgraph, don't process it.
            if self.conns[connection].subgraph_code > 0 {
                continue;
            }

            let name = {
                let data = &self.arena[pin];
                let (entry, eff_pin, _) = self.pin_parts(pin);

                if lib_is_global_power {
                    escape_string_netname(&self.sch.symbol_value(
                        data.screen,
                        entry,
                        &self.sheet_list.paths[sheet],
                    ))
                } else {
                    eff_pin.shown_name().to_owned()
                }
            };

            // NOTE(kicad parity): legacy invisible power pins use the raw
            // shown name (no netname escaping), exactly like the C++.
            self.conn_set_name(connection, &name);

            let code = self.assign_new_net_code(connection);
            self.conns[connection].net_code = code;

            let sg = match global_power_pin_subgraphs.get(&code) {
                Some(&sg) => {
                    self.subgraph_add_item(sg, pin);
                    sg
                }
                None => {
                    let sg = self.new_subgraph(sheet);
                    let sg_code = self.last_subgraph_code;
                    self.last_subgraph_code += 1;
                    self.subgraphs[sg].code = sg_code;

                    self.subgraph_add_item(sg, pin);
                    self.resolve_drivers(sg, false);

                    // The C++ inserts into the net-code map here; the map is
                    // rebuilt from scratch at the end of
                    // buildConnectionGraph, so this entry is transient.
                    self.driver_subgraphs.push(sg);

                    global_power_pin_subgraphs.insert(code, sg);
                    sg
                }
            };

            let sg_code = self.subgraphs[sg].code;
            self.conns[connection].subgraph_code = sg_code;
        }
    }

    /// `CONNECTION_GRAPH::generateBusAliasMembers`
    /// (`connection_graph.cpp:1886`).
    fn generate_bus_alias_members(&mut self) {
        let mut new_subgraphs: Vec<SgId> = Vec::new();
        let driver_subgraphs = self.driver_subgraphs.clone();

        for sg in driver_subgraphs {
            for label in self.subgraph_all_bus_labels(sg) {
                let sheet = self.subgraphs[sg].sheet;
                let dummy = self.new_conn(Some(label), sheet);
                let shown = self.label_shown_text(label);
                self.conn_configure_from_label(dummy, &shown);

                let members = self.conns[dummy].members.clone();

                for member in members {
                    // Only create subgraphs for NET members, not nested
                    // buses.
                    if !self.conns[member].is_net() {
                        continue;
                    }

                    let name = self.conns[member].full_local_name();

                    let new_sg = self.new_subgraph(sheet);

                    let new_conn = self.new_conn(Some(label), sheet);
                    self.conn_set_name(new_conn, &name);
                    self.conn_set_type(new_conn, ConnectionType::Net);

                    let code = self.assign_new_net_code(new_conn);

                    self.subgraphs[new_sg].driver_connection = Some(new_conn);
                    let sg_code = self.last_subgraph_code;
                    self.last_subgraph_code += 1;
                    self.subgraphs[new_sg].code = sg_code;
                    self.subgraphs[new_sg].is_bus_member = true;
                    self.subgraphs[new_sg].strong_driver = true;

                    let _ = code;
                    self.net_name_to_subgraphs_map
                        .entry(name)
                        .or_default()
                        .push(new_sg);
                    new_subgraphs.push(new_sg);
                }
            }
        }

        self.driver_subgraphs.extend(new_subgraphs);
    }

    /// `CONNECTION_GRAPH::processSubGraphs` (`connection_graph.cpp:2043`).
    fn process_sub_graphs(&mut self) {
        // Cache remaining valid subgraphs by sheet path.
        let driver_subgraphs = self.driver_subgraphs.clone();

        for &sg in &driver_subgraphs {
            let sheet = self.subgraphs[sg].sheet;
            self.sheet_to_subgraphs_map.entry(sheet).or_default().push(sg);
        }

        let mut invalidated_subgraphs: BTreeSet<SgId> = BTreeSet::new();

        for &sg in &driver_subgraphs {
            if self.subgraphs[sg].absorbed {
                continue;
            }

            let connection = self.subgraphs[sg]
                .driver_connection
                .expect("driver subgraph");
            let sheet = self.subgraphs[sg].sheet;
            let mut name = self.conns[connection].name(false).to_owned();

            // Test subgraphs with weak drivers for net name conflicts and
            // fix them.
            let mut suffix: u32 = 1;

            if !self.subgraphs[sg].strong_driver {
                let vec_key: Option<String> = {
                    if self
                        .net_name_to_subgraphs_map
                        .get(&name)
                        .map(|v| v.len())
                        .unwrap_or(0)
                        > 1
                    {
                        Some(name.clone())
                    } else if self.conns[connection].conn_type == ConnectionType::Bus {
                        let prefix_only =
                            format!("{}[]", name.split('[').next().unwrap_or(&name));

                        if self
                            .net_name_to_subgraphs_map
                            .get(&prefix_only)
                            .map(|v| v.len())
                            .unwrap_or(0)
                            > 1
                        {
                            Some(prefix_only)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                };

                if let Some(key) = vec_key {
                    // create_new_name until unique.
                    let mut new_name = self.create_new_name(connection, &mut suffix);

                    while self.net_name_to_subgraphs_map.contains_key(&new_name) {
                        new_name = self.create_new_name(connection, &mut suffix);
                    }

                    if let Some(vec) = self.net_name_to_subgraphs_map.get_mut(&key) {
                        vec.retain(|&s| s != sg);
                    }

                    self.net_name_to_subgraphs_map
                        .entry(new_name.clone())
                        .or_default()
                        .push(sg);

                    name = new_name;
                } else if let Some(driver) = self.subgraphs[sg].driver {
                    // Promote unique sheet pins to strong drivers.
                    if matches!(self.arena[driver].kind, ItemKind::SheetPin { .. }) {
                        let global_name = self.conns[connection].name(true).to_owned();
                        let mut conflict = false;

                        if let Some(candidates) =
                            self.net_name_to_subgraphs_map.get(&global_name)
                        {
                            for &candidate in candidates {
                                if self.subgraphs[candidate].sheet == sheet {
                                    conflict = true;
                                }
                            }
                        }

                        if !conflict {
                            self.subgraphs[sg].strong_driver = true;
                        }
                    }
                }
            }

            let _ = name;

            // Assign net codes.
            if self.conns[connection].is_bus() {
                let bus_name = self.conns[connection].name(false).to_owned();
                let code = match self.bus_name_to_code_map.get(&bus_name) {
                    Some(&code) => code,
                    None => {
                        let code = self.last_bus_code;
                        self.last_bus_code += 1;
                        self.bus_name_to_code_map.insert(bus_name, code);
                        code
                    }
                };

                self.conns[connection].bus_code = code;
                self.assign_net_codes_to_bus(connection);
            } else {
                self.assign_new_net_code(connection);
            }

            // Reset the flag for the next loop below.
            self.subgraphs[sg].dirty = true;

            if !self.subgraphs[sg].strong_driver {
                continue;
            }

            // candidate_subgraphs: valid same-sheet strong-driver subgraphs.
            let candidate_subgraphs: Vec<SgId> = self
                .sheet_to_subgraphs_map
                .get(&sheet)
                .map(|v| {
                    v.iter()
                        .copied()
                        .filter(|&candidate| {
                            !self.subgraphs[candidate].absorbed
                                && self.subgraphs[candidate].strong_driver
                                && candidate != sg
                        })
                        .collect()
                })
                .unwrap_or_default();

            // Connections to check, starting with a copy of the driver
            // connection (the copy constructor resets the parent).
            let mut connections_to_check: Vec<ConnId> = Vec::new();
            let copy = self.new_conn(None, sheet);
            self.conn_clone_from(copy, connection);
            connections_to_check.push(copy);

            self.add_connections_to_check(sg, &mut connections_to_check);

            let mut checked_connections: HashSet<ConnId> = HashSet::new();
            let mut i = 0;

            while i < connections_to_check.len() {
                let member = connections_to_check[i];
                i += 1;

                if !checked_connections.insert(member) {
                    continue;
                }

                if self.conns[member].is_bus() {
                    connections_to_check.extend(self.conns[member].members.iter().copied());
                }

                let test_name = self.conns[member].name(true).to_owned();

                for &candidate in &candidate_subgraphs {
                    if self.subgraphs[candidate].absorbed || candidate == sg {
                        continue;
                    }

                    let candidate_conn = self.subgraphs[candidate]
                        .driver_connection
                        .expect("candidates are driver subgraphs");

                    let mut matched =
                        self.conns[candidate_conn].name(true) == test_name;

                    if !matched {
                        if !self.subgraphs[candidate].multiple_drivers {
                            continue;
                        }

                        let candidate_drivers: Vec<ItemId> =
                            self.subgraphs[candidate].drivers.iter().copied().collect();

                        for driver in candidate_drivers {
                            if Some(driver) == self.subgraphs[candidate].driver {
                                continue;
                            }

                            // Sheet pins are not candidates for merging.
                            if matches!(self.arena[driver].kind, ItemKind::SheetPin { .. }) {
                                continue;
                            }

                            if matches!(self.arena[driver].kind, ItemKind::SymbolPin { .. }) {
                                if self.pin_is_power(driver)
                                    && self.pin_default_net_name(driver, sheet, false)
                                        == test_name
                                {
                                    matched = true;
                                    break;
                                }
                            } else if self.name_for_driver(sg, driver) == test_name {
                                matched = true;
                                break;
                            }
                        }
                    }

                    if matched {
                        let conn_is_bus = self.conns[connection].is_bus();
                        let candidate_is_net = self.conns[candidate_conn].is_net();
                        let candidate_is_bus = self.conns[candidate_conn].is_bus();

                        if conn_is_bus && candidate_is_net {
                            self.subgraphs[sg]
                                .bus_neighbors
                                .entry(member)
                                .or_default()
                                .insert(candidate);
                            self.subgraphs[candidate]
                                .bus_parents
                                .entry(member)
                                .or_default()
                                .insert(sg);
                        } else if (!conn_is_bus && !candidate_is_bus)
                            || self.conns[connection].conn_type
                                == self.conns[candidate_conn].conn_type
                        {
                            // Candidate may have other non-chosen drivers we
                            // need to follow.
                            self.add_connections_to_check(candidate, &mut connections_to_check);

                            self.subgraph_absorb(sg, candidate);
                            invalidated_subgraphs.insert(sg);
                        }
                    }
                }
            }
        }

        // Update any subgraph that was invalidated above.
        for sg in invalidated_subgraphs {
            if self.subgraphs[sg].absorbed {
                continue;
            }

            if !self.resolve_drivers(sg, false) {
                continue;
            }

            let conn = self.subgraphs[sg].driver_connection.expect("resolved");

            if self.conns[conn].is_bus() {
                self.assign_net_codes_to_bus(conn);
            } else {
                self.assign_new_net_code(conn);
            }
        }
    }

    /// `create_new_name` closure inside `processSubGraphs`.
    fn create_new_name(&mut self, conn: ConnId, suffix: &mut u32) -> String {
        let suffix_str = suffix.to_string();
        let new_name;

        if self.conns[conn].conn_type == ConnectionType::BusGroup {
            let mut prefix = self.conns[conn].bus_prefix.clone();
            let bus_prefix_len = prefix.chars().count();

            if prefix.is_empty() {
                prefix = "BUS".to_owned();
            }

            let full = self.conns[conn].name(false).to_owned();
            let members: String = full.chars().skip(bus_prefix_len).collect();

            new_name = format!("{prefix}_{suffix_str}{members}");
            self.conn_configure_from_label(conn, &new_name);
        } else {
            new_name = format!("{}_{}", self.conns[conn].name(false), suffix_str);
            self.conn_set_suffix(conn, &format!("_{suffix_str}"));
        }

        *suffix += 1;
        new_name
    }

    /// `add_connections_to_check` closure inside `processSubGraphs`.
    fn add_connections_to_check(&mut self, sg: SgId, list: &mut Vec<ConnId>) {
        let items: Vec<ItemId> = self.subgraphs[sg].items.iter().copied().collect();
        let driver = self.subgraphs[sg].driver;
        let driver_conn = self.subgraphs[sg].driver_connection;

        for possible_driver in items {
            if Some(possible_driver) == driver {
                continue;
            }

            if let Some(c) = self.get_default_connection(possible_driver, sg) {
                if let Some(driver_conn) = driver_conn {
                    if self.conns[c].conn_type != self.conns[driver_conn].conn_type {
                        continue;
                    }

                    if self.conns[c].name(true) == self.conns[driver_conn].name(true) {
                        continue;
                    }
                }

                list.push(c);
            }
        }
    }

    /// `CONNECTION_GRAPH::getDefaultConnection`
    /// (`connection_graph.cpp:4685`).
    fn get_default_connection(&mut self, item: ItemId, sg: SgId) -> Option<ConnId> {
        let make = match self.arena[item].kind {
            ItemKind::SymbolPin { .. } => self.pin_is_power(item),
            ItemKind::GlobalLabel { .. }
            | ItemKind::HierLabel { .. }
            | ItemKind::Label { .. } => true,
            _ => false,
        };

        if !make {
            return None;
        }

        let sheet = self.subgraphs[sg].sheet;
        let c = self.new_conn(Some(item), sheet);
        let name = self.name_for_driver(sg, item);
        self.conn_configure_from_label(c, &name);

        Some(c)
    }

    /// `CONNECTION_GRAPH::getOrCreateNetCode`.
    fn get_or_create_net_code(&mut self, net_name: &str) -> i32 {
        match self.net_name_to_code_map.get(net_name) {
            Some(&code) => code,
            None => {
                let code = self.last_net_code;
                self.last_net_code += 1;
                self.net_name_to_code_map.insert(net_name.to_owned(), code);
                code
            }
        }
    }

    /// `CONNECTION_GRAPH::assignNewNetCode`.
    fn assign_new_net_code(&mut self, conn: ConnId) -> i32 {
        let name = self.conns[conn].name(false).to_owned();
        let code = self.get_or_create_net_code(&name);
        self.conns[conn].net_code = code;
        code
    }

    /// `CONNECTION_GRAPH::assignNetCodesToBus`.
    fn assign_net_codes_to_bus(&mut self, conn: ConnId) {
        let mut to_check: Vec<ConnId> = self.conns[conn].members.clone();
        let mut i = 0;

        while i < to_check.len() {
            let member = to_check[i];
            i += 1;

            if self.conns[member].is_bus() {
                to_check.extend(self.conns[member].members.iter().copied());
                continue;
            }

            self.assign_new_net_code(member);
        }
    }

    /// `CONNECTION_GRAPH::matchBusMember` (`connection_graph.cpp:4718`).
    fn match_bus_member(&self, bus_conn: ConnId, search: ConnId) -> Option<ConnId> {
        if !self.conns[bus_conn].is_bus() {
            return None;
        }

        let mut matched: Option<ConnId> = None;

        if self.conns[bus_conn].conn_type == ConnectionType::Bus {
            // Vector bus: compare against index.
            for &bus_member in &self.conns[bus_conn].members {
                if self.conns[bus_member].vector_index == self.conns[search].vector_index {
                    matched = Some(bus_member);
                    break;
                }
            }
        } else {
            // Group bus.
            for &c in &self.conns[bus_conn].members {
                if self.conns[c].conn_type == ConnectionType::Bus {
                    for &bus_member in &self.conns[c].members {
                        if self.conns[bus_member].local_name == self.conns[search].local_name {
                            matched = Some(bus_member);
                            break;
                        }
                    }
                } else if self.conns[c].local_name == self.conns[search].local_name {
                    matched = Some(c);
                    break;
                }

                if matched.is_some() {
                    break;
                }
            }

            if matched.is_none() && self.conns[search].vector_index >= 0 {
                let mut flat_idx: i64 = 0;

                'outer: for &c in &self.conns[bus_conn].members {
                    if self.conns[c].conn_type == ConnectionType::Bus {
                        for &bus_member in &self.conns[c].members {
                            if flat_idx == self.conns[search].vector_index {
                                matched = Some(bus_member);
                                break 'outer;
                            }

                            flat_idx += 1;
                        }
                    } else {
                        if flat_idx == self.conns[search].vector_index {
                            matched = Some(c);
                            break 'outer;
                        }

                        flat_idx += 1;
                    }
                }
            }
        }

        matched
    }

    /// `CONNECTION_GRAPH::recacheSubgraphName`.
    fn recache_subgraph_name(&mut self, sg: SgId, old_name: &str) {
        if let Some(vec) = self.net_name_to_subgraphs_map.get_mut(old_name) {
            vec.retain(|&s| s != sg);
        }

        let conn = self.subgraphs[sg].driver_connection.expect("driver conn");
        let new_name = self.conns[conn].name(false).to_owned();

        self.net_name_to_subgraphs_map
            .entry(new_name)
            .or_default()
            .push(sg);
    }

    /// `CONNECTION_GRAPH::propagateToNeighbors`
    /// (`connection_graph.cpp:4299`).
    fn propagate_to_neighbors(&mut self, sg: SgId, force: bool) {
        let conn = self.subgraphs[sg]
            .driver_connection
            .expect("propagate requires a driver connection");
        let mut search_list: Vec<SgId> = Vec::new();
        let mut visited: BTreeSet<SgId> = BTreeSet::new();
        let mut stale_bus_members: BTreeSet<ConnId> = BTreeSet::new();

        // If we are a bus, we must propagate to local neighbors first.
        if self.conns[conn].is_bus() {
            self.propagate_bus_neighbors(sg, force, &mut stale_bus_members);
        }

        // If we have both ports and pins, skip processing (a parent or
        // child will visit us).
        if !force
            && !self.subgraphs[sg].hier_ports.is_empty()
            && !self.subgraphs[sg].hier_pins.is_empty()
        {
            return;
        } else if self.subgraphs[sg].hier_ports.is_empty()
            && self.subgraphs[sg].hier_pins.is_empty()
        {
            self.subgraphs[sg].dirty = false;
            return;
        }

        visited.insert(sg);
        self.propagate_visit(sg, &mut search_list, &visited);

        let mut i = 0;

        while i < search_list.len() {
            let child = search_list[i];
            i += 1;

            if visited.insert(child) {
                self.propagate_visit(child, &mut search_list, &visited);
            }

            self.subgraphs[child].dirty = false;
        }

        // Now find the best driver for this chain of subgraphs.
        let mut best_driver = sg;
        let mut highest = self
            .subgraphs[sg]
            .driver
            .map(|d| self.get_driver_priority(d))
            .unwrap_or(Priority::None);
        let mut best_is_strong = highest >= Priority::HierLabel;
        let mut best_name = {
            let c = self.subgraphs[sg].driver_connection.expect("driver conn");
            self.conns[c].name(false).to_owned()
        };

        if highest < Priority::GlobalPowerPin {
            for &subgraph in &visited {
                if subgraph == sg {
                    continue;
                }

                let priority = self
                    .subgraphs[subgraph]
                    .driver
                    .map(|d| self.get_driver_priority(d))
                    .unwrap_or(Priority::None);
                let candidate_strong = priority >= Priority::HierLabel;
                let candidate_name = {
                    let c = self.subgraphs[subgraph]
                        .driver_connection
                        .expect("visited subgraphs are drivers");
                    self.conns[c].name(false).to_owned()
                };
                let shorter_path = self.sheet_list.paths[self.subgraphs[subgraph].sheet].size()
                    < self.sheet_list.paths[self.subgraphs[best_driver].sheet].size();
                let as_good_path = self.sheet_list.paths[self.subgraphs[subgraph].sheet].size()
                    <= self.sheet_list.paths[self.subgraphs[best_driver].sheet].size();

                if (priority >= Priority::GlobalPowerPin)
                    || (!best_is_strong && candidate_strong)
                    || (priority > highest && candidate_strong)
                    || (priority == highest && candidate_strong && shorter_path)
                    || ((best_is_strong == candidate_strong)
                        && as_good_path
                        && (priority == highest)
                        && (candidate_name < best_name))
                {
                    best_driver = subgraph;
                    highest = priority;
                    best_is_strong = candidate_strong;
                    best_name = candidate_name;
                }
            }
        }

        let best_conn = self.subgraphs[best_driver]
            .driver_connection
            .expect("best driver has connection");

        for &subgraph in &visited {
            let sub_conn = self.subgraphs[subgraph]
                .driver_connection
                .expect("visited subgraphs are drivers");
            let old_name = self.conns[sub_conn].name(false).to_owned();

            if sub_conn != best_conn {
                self.conn_clone_from(sub_conn, best_conn);
            }

            let new_name = self.conns[best_conn].name(false).to_owned();

            if old_name != new_name {
                self.recache_subgraph_name(subgraph, &old_name);
            }

            if self.conns[best_conn].is_bus() {
                self.propagate_bus_neighbors(subgraph, force, &mut stale_bus_members);
            }
        }

        // Second pass for bus members that were upgraded along the way.
        if self.conns[best_conn].is_bus() && !stale_bus_members.is_empty() {
            let cached_members: Vec<ConnId> = stale_bus_members.iter().copied().collect();

            for stale_member in cached_members {
                for &subgraph in &visited {
                    let sub_conn = self.subgraphs[subgraph]
                        .driver_connection
                        .expect("visited subgraphs are drivers");

                    let Some(member) = self.match_bus_member(sub_conn, stale_member) else {
                        continue;
                    };

                    if member != stale_member {
                        self.conn_clone_from(member, stale_member);
                    }

                    self.propagate_bus_neighbors(subgraph, force, &mut stale_bus_members);
                }
            }
        }

        self.subgraphs[sg].dirty = false;
    }

    /// The `visit` lambda inside `propagateToNeighbors`.
    fn propagate_visit(
        &mut self,
        parent: SgId,
        search_list: &mut Vec<SgId>,
        visited: &BTreeSet<SgId>,
    ) {
        // Descend into child sheets via sheet pins.
        let hier_pins: Vec<ItemId> = self.subgraphs[parent].hier_pins.iter().copied().collect();
        let parent_sheet = self.subgraphs[parent].sheet;

        for pin in hier_pins {
            let ItemKind::SheetPin { sheet_item, .. } = self.arena[pin].kind else {
                continue;
            };

            // path = parent sheet + the pin's parent sheet.
            let mut path = self.sheet_list.paths[parent_sheet].kiid_path();
            let sheet_uuid = match &self.sch.screens[self.arena[pin].screen].file.items
                [sheet_item]
            {
                SchItem::Sheet(sheet) => sheet.common.uuid,
                _ => continue,
            };
            path.0.push(sheet_uuid);

            let Some(&child_sheet) = self.sheet_lookup.get(&path) else {
                continue;
            };

            let candidates: Vec<SgId> = self
                .sheet_to_subgraphs_map
                .get(&child_sheet)
                .cloned()
                .unwrap_or_default();

            let pin_name = self.name_for_driver(parent, pin);

            for candidate in candidates {
                if !self.subgraphs[candidate].strong_driver
                    || self.subgraphs[candidate].hier_ports.is_empty()
                    || visited.contains(&candidate)
                {
                    continue;
                }

                let labels: Vec<ItemId> =
                    self.subgraphs[candidate].hier_ports.iter().copied().collect();

                for label in labels {
                    if self.name_for_driver(candidate, label) == pin_name {
                        self.subgraphs[candidate].hier_parent = Some(parent);
                        self.subgraphs[parent].hier_children.insert(candidate);
                        search_list.push(candidate);
                        break;
                    }
                }
            }
        }

        // Ascend to the parent sheet via hier labels.
        let hier_ports: Vec<ItemId> = self.subgraphs[parent].hier_ports.iter().copied().collect();

        for label in hier_ports {
            let mut path = self.sheet_list.paths[parent_sheet].kiid_path();

            if path.0.is_empty() {
                continue;
            }

            path.0.pop();

            let Some(&up_sheet) = self.sheet_lookup.get(&path) else {
                continue;
            };

            let candidates: Vec<SgId> = self
                .sheet_to_subgraphs_map
                .get(&up_sheet)
                .cloned()
                .unwrap_or_default();

            let parent_conn = self.subgraphs[parent]
                .driver_connection
                .expect("parent has driver connection");
            let parent_type = self.conns[parent_conn].conn_type;

            let last_parent_uuid = self.sheet_list.paths[parent_sheet]
                .last()
                .map(|n| n.uuid)
                .unwrap_or_else(Kiid::nil);

            for candidate in candidates {
                if self.subgraphs[candidate].hier_pins.is_empty()
                    || visited.contains(&candidate)
                    || {
                        let c = self.subgraphs[candidate]
                            .driver_connection
                            .expect("candidates are driver subgraphs");
                        self.conns[c].conn_type != parent_type
                    }
                {
                    continue;
                }

                let pins: Vec<ItemId> =
                    self.subgraphs[candidate].hier_pins.iter().copied().collect();

                for pin in pins {
                    let ItemKind::SheetPin { sheet_item, .. } = self.arena[pin].kind else {
                        continue;
                    };

                    let pin_sheet_uuid = match &self.sch.screens[self.arena[pin].screen]
                        .file
                        .items[sheet_item]
                    {
                        SchItem::Sheet(sheet) => sheet.common.uuid,
                        _ => continue,
                    };

                    // If the last sheet UUIDs don't match, skip.
                    if pin_sheet_uuid != last_parent_uuid {
                        continue;
                    }

                    let mut pin_path = path.clone();
                    pin_path.0.push(pin_sheet_uuid);

                    if pin_path != self.sheet_list.paths[parent_sheet].kiid_path() {
                        continue;
                    }

                    if self.name_for_driver(parent, label)
                        == self.name_for_driver(candidate, pin)
                    {
                        self.subgraphs[parent].hier_children.insert(candidate);
                        search_list.push(candidate);
                        break;
                    }
                }
            }
        }
    }

    /// The `propagate_bus_neighbors` lambda inside `propagateToNeighbors`.
    fn propagate_bus_neighbors(
        &mut self,
        parent_graph: SgId,
        force: bool,
        stale_bus_members: &mut BTreeSet<ConnId>,
    ) {
        // Sort bus neighbors by name for deterministic processing order.
        let mut sorted_members: Vec<ConnId> = self.subgraphs[parent_graph]
            .bus_neighbors
            .keys()
            .copied()
            .collect();

        sorted_members.sort_by(|&a, &b| {
            self.conns[a]
                .name(false)
                .cmp(self.conns[b].name(false))
        });

        for member_conn in sorted_members {
            let neighbors: Vec<SgId> = match self.subgraphs[parent_graph]
                .bus_neighbors
                .get(&member_conn)
            {
                Some(set) => set.iter().copied().collect(),
                None => continue,
            };

            for mut neighbor in neighbors {
                // May have been absorbed but won't have been deleted.
                while self.subgraphs[neighbor].absorbed {
                    neighbor = self.subgraphs[neighbor]
                        .absorbed_by
                        .expect("absorbed subgraphs have absorbers");
                }

                let parent = self.subgraphs[parent_graph]
                    .driver_connection
                    .expect("bus parents are driver subgraphs");

                // Find the actual current member connection.
                let mut member = self.match_bus_member(parent, member_conn);

                if member.is_none() {
                    // Try harder: we might match on a secondary driver.
                    let candidates: Vec<SgId> = self.subgraphs[parent_graph]
                        .bus_neighbors
                        .get(&member_conn)
                        .map(|s| s.iter().copied().collect())
                        .unwrap_or_default();

                    'outer: for sg2 in candidates {
                        if self.subgraphs[sg2].multiple_drivers {
                            let drivers: Vec<ItemId> =
                                self.subgraphs[sg2].drivers.iter().copied().collect();

                            for driver in drivers {
                                if let Some(c) = self.get_default_connection(driver, sg2) {
                                    member = self.match_bus_member(parent, c);

                                    if member.is_some() {
                                        break 'outer;
                                    }
                                }
                            }
                        }
                    }
                }

                let Some(member) = member else {
                    // Probably an ERC error.
                    continue;
                };

                let Some(neighbor_conn) = self.subgraphs[neighbor].driver_connection else {
                    continue;
                };

                let neighbor_name = self.conns[neighbor_conn].name(false).to_owned();
                let member_name = self.conns[member].name(false).to_owned();

                if neighbor_name == member_name {
                    continue;
                }

                // Was this neighbor already updated from a different sheet?
                let neighbor_sheet = self.subgraphs[neighbor].sheet;

                if self.conns[neighbor_conn].sheet != neighbor_sheet {
                    if self.conns[neighbor_conn].sheet != self.conns[parent].sheet {
                        continue;
                    }

                    let mut already_updated_by_bus_member = false;

                    for &m in &self.conns[parent].members {
                        if self.conns[m].name(false) == neighbor_name {
                            already_updated_by_bus_member = true;
                            break;
                        }
                    }

                    if already_updated_by_bus_member {
                        continue;
                    }
                }

                // Safety check against infinite recursion.
                if !self.conns[neighbor_conn].is_net() {
                    continue;
                }

                // Take whichever name is higher priority.
                let neighbor_priority = self
                    .subgraphs[neighbor]
                    .driver
                    .map(|d| self.get_driver_priority(d))
                    .unwrap_or(Priority::None);

                if neighbor_priority >= Priority::GlobalPowerPin {
                    self.conn_clone_from(member, neighbor_conn);
                    stale_bus_members.insert(member);
                } else {
                    self.conn_clone_from(neighbor_conn, member);
                    self.recache_subgraph_name(neighbor, &neighbor_name);

                    // Recurse onto this neighbor.
                    self.subgraphs[neighbor].dirty = true;
                    self.propagate_to_neighbors(neighbor, force);

                    // The neighbor may have been updated to a higher
                    // priority driver during propagation.
                    if self.conns[neighbor_conn].name(false) != self.conns[member].name(false) {
                        self.conn_clone_from(member, neighbor_conn);
                        stale_bus_members.insert(member);
                    }
                }
            }
        }
    }

    /// `CONNECTION_GRAPH::buildConnectionGraph` (full-rebuild parts;
    /// netclass assignment and net chains are not ported).
    fn build_connection_graph(&mut self) {
        // Recache all bus aliases (done again in buildItemSubGraphs).
        self.build_item_sub_graphs();
        self.resolve_all_drivers();
        self.collect_all_driver_values();
        self.generate_global_power_pin_subgraphs();
        self.generate_bus_alias_members();
        self.process_sub_graphs();

        // Absorbed subgraphs should no longer be considered.
        let subgraphs = &self.subgraphs;
        self.driver_subgraphs.retain(|&sg| !subgraphs[sg].absorbed);

        // Store global subgraphs for later reference.
        let global_subgraphs: Vec<SgId> = self
            .driver_subgraphs
            .iter()
            .copied()
            .filter(|&sg| !self.subgraphs[sg].local_driver)
            .collect();

        // Recache remaining valid subgraphs by sheet path.
        self.sheet_to_subgraphs_map.clear();

        let driver_subgraphs = self.driver_subgraphs.clone();

        for &sg in &driver_subgraphs {
            let sheet = self.subgraphs[sg].sheet;
            self.sheet_to_subgraphs_map.entry(sheet).or_default().push(sg);
        }

        for &sg in &driver_subgraphs {
            self.subgraph_update_item_connections(sg);
        }

        // Equivalence classes over global subgraphs linked by shared global
        // label names (transitive closure, issue 23719).
        if !global_subgraphs.is_empty() {
            let mut sg_root: HashMap<SgId, SgId> = HashMap::new();

            fn find_sg_root(sg_root: &mut HashMap<SgId, SgId>, sg: SgId) -> SgId {
                let mut cur = sg;

                loop {
                    let Some(&parent) = sg_root.get(&cur) else {
                        return cur;
                    };

                    if parent == cur {
                        return cur;
                    }

                    // Path compression: hop the current node to its
                    // grandparent on the way up.
                    if let Some(&grandparent) = sg_root.get(&parent) {
                        if grandparent != parent {
                            sg_root.insert(cur, grandparent);
                            cur = grandparent;
                            continue;
                        }
                    }

                    cur = parent;
                }
            }

            // Collect global driver names (BTreeMap for deterministic union
            // order; the result is order-independent because compareDrivers
            // imposes a total preference order).
            let mut name_to_sgs: BTreeMap<String, Vec<SgId>> = BTreeMap::new();

            for &sg in &global_subgraphs {
                let drivers: Vec<ItemId> = self.subgraphs[sg].drivers.iter().copied().collect();

                for driver in drivers {
                    if self.get_driver_priority(driver) < Priority::GlobalPowerPin {
                        continue;
                    }

                    let name = self.name_for_driver(sg, driver);
                    name_to_sgs.entry(name).or_default().push(sg);
                }
            }

            let prefer = |graph: &ConnectionGraph<'a>, a: SgId, b: SgId| -> bool {
                let a_driver = graph.subgraphs[a].driver.expect("global driver");
                let b_driver = graph.subgraphs[b].driver.expect("global driver");
                let a_conn = graph.subgraphs[a].driver_connection.expect("conn");
                let b_conn = graph.subgraphs[b].driver_connection.expect("conn");
                let a_name = graph.conns[a_conn].name(false).to_owned();
                let b_name = graph.conns[b_conn].name(false).to_owned();

                graph.compare_drivers(a_driver, Some(a_conn), &a_name, b_driver, Some(b_conn), &b_name)
                    < 0
            };

            for sgs in name_to_sgs.values() {
                if sgs.len() < 2 {
                    continue;
                }

                for ii in 1..sgs.len() {
                    let a = sgs[0];
                    let b = sgs[ii];

                    sg_root.entry(a).or_insert(a);
                    sg_root.entry(b).or_insert(b);

                    let root_a = find_sg_root(&mut sg_root, a);
                    let root_b = find_sg_root(&mut sg_root, b);

                    if root_a == root_b {
                        continue;
                    }

                    if prefer(self, root_a, root_b) {
                        sg_root.insert(root_b, root_a);
                    } else {
                        sg_root.insert(root_a, root_b);
                    }
                }
            }

            let entries: Vec<SgId> = {
                let mut v: Vec<SgId> = sg_root.keys().copied().collect();
                v.sort_unstable();
                v
            };

            for sg in entries {
                let root = find_sg_root(&mut sg_root, sg);

                if sg == root {
                    continue;
                }

                let sg_conn = self.subgraphs[sg].driver_connection.expect("conn");
                let root_conn = self.subgraphs[root].driver_connection.expect("conn");

                if self.conns[sg_conn].name(false) == self.conns[root_conn].name(false) {
                    continue;
                }

                self.conn_clone_from(sg_conn, root_conn);
            }
        }

        // Next, propagate connections through the hierarchy.
        for &sg in &driver_subgraphs {
            if !self.subgraphs[sg].dirty {
                continue;
            }

            // For subgraphs that are driven by a global (power port or
            // label) and have more than one global driver, seek out other
            // subgraphs driven by the same name as the non-chosen driver
            // and update them to match the chosen one.
            if !self.subgraphs[sg].local_driver && self.subgraphs[sg].multiple_drivers {
                let drivers: Vec<ItemId> = self.subgraphs[sg].drivers.iter().copied().collect();

                for driver in drivers {
                    if Some(driver) == self.subgraphs[sg].driver {
                        continue;
                    }

                    let secondary_name = self.name_for_driver(sg, driver);
                    let sg_conn = self.subgraphs[sg].driver_connection.expect("conn");

                    if secondary_name == self.conns[sg_conn].name(false) {
                        continue;
                    }

                    let secondary_is_global =
                        self.get_driver_priority(driver) >= Priority::GlobalPowerPin;

                    for &candidate in &global_subgraphs {
                        if candidate == sg {
                            continue;
                        }

                        if !secondary_is_global
                            && self.subgraphs[candidate].sheet != self.subgraphs[sg].sheet
                        {
                            continue;
                        }

                        let candidate_drivers: Vec<ItemId> =
                            self.subgraphs[candidate].drivers.iter().copied().collect();

                        for candidate_driver in candidate_drivers {
                            if self.name_for_driver(candidate, candidate_driver)
                                == secondary_name
                            {
                                let candidate_conn = self.subgraphs[candidate]
                                    .driver_connection
                                    .expect("conn");
                                let sg_conn =
                                    self.subgraphs[sg].driver_connection.expect("conn");

                                self.conn_clone_from(candidate_conn, sg_conn);
                                self.subgraphs[candidate].dirty = false;
                                self.propagate_to_neighbors(candidate, false);
                            }
                        }
                    }
                }
            }

            self.propagate_to_neighbors(sg, false);
        }

        // Handle subgraphs that have not been processed (no off-sheet
        // connections, or both ports and pins).
        for &sg in &driver_subgraphs {
            if self.subgraphs[sg].dirty {
                self.propagate_to_neighbors(sg, true);
            }
        }

        // Handle buses that have been linked together somewhere by member
        // (net) connections.
        for &sg in &driver_subgraphs {
            if self.subgraphs[sg].bus_parents.len() < 2 {
                continue;
            }

            let conn = self.subgraphs[sg].driver_connection.expect("conn");

            if !self.conns[conn].is_net() {
                continue;
            }

            let bus_parents: Vec<(ConnId, Vec<SgId>)> = self.subgraphs[sg]
                .bus_parents
                .iter()
                .map(|(&k, v)| (k, v.iter().copied().collect()))
                .collect();

            for (link_member, parents) in bus_parents {
                for mut parent in parents {
                    while self.subgraphs[parent].absorbed {
                        parent = self.subgraphs[parent]
                            .absorbed_by
                            .expect("absorbed subgraphs have absorbers");
                    }

                    let parent_conn = self.subgraphs[parent]
                        .driver_connection
                        .expect("bus parents are driver subgraphs");

                    let Some(matched) = self.match_bus_member(parent_conn, link_member) else {
                        continue;
                    };

                    let conn_name = self.conns[conn].name(false).to_owned();
                    let match_name = self.conns[matched].name(false).to_owned();

                    if conn_name != match_name {
                        let old_name = match_name;

                        self.conn_clone_from(matched, conn);

                        let Some(old_subgraphs) =
                            self.net_name_to_subgraphs_map.get(&old_name).cloned()
                        else {
                            continue;
                        };

                        for mut old_sg in old_subgraphs {
                            while self.subgraphs[old_sg].absorbed {
                                old_sg = self.subgraphs[old_sg]
                                    .absorbed_by
                                    .expect("absorbed subgraphs have absorbers");
                            }

                            let old_sg_conn = match self.subgraphs[old_sg].driver_connection {
                                Some(c) => c,
                                None => continue,
                            };

                            let old_sg_name = self.conns[old_sg_conn].name(false).to_owned();
                            self.conn_clone_from(old_sg_conn, conn);

                            if old_sg_name != self.conns[old_sg_conn].name(false) {
                                self.recache_subgraph_name(old_sg, &old_sg_name);
                            }
                        }
                    }
                }
            }
        }

        // Phase 1: write each subgraph's items' connections.
        for &sg in &driver_subgraphs {
            // Make sure weakly-driven single-pin nets get the unconnected_
            // prefix.
            if !self.subgraphs[sg].strong_driver
                && self.subgraphs[sg].drivers.len() == 1
                && self.subgraphs[sg]
                    .driver
                    .map(|d| matches!(self.arena[d].kind, ItemKind::SymbolPin { .. }))
                    .unwrap_or(false)
            {
                let driver = self.subgraphs[sg].driver.expect("checked");
                let sheet = self.subgraphs[sg].sheet;
                let name = self.pin_default_net_name(driver, sheet, true);
                let conn = self.subgraphs[sg].driver_connection.expect("conn");

                self.conn_configure_from_label(conn, &name);
            }

            self.subgraphs[sg].dirty = false;
            self.subgraph_update_item_connections(sg);
        }

        // Phase 2: promote sheet-pin subgraphs to buses based on the
        // matching child-sheet hier label.
        for &sg in &driver_subgraphs {
            let conn = self.subgraphs[sg].driver_connection.expect("conn");

            if self.conns[conn].is_bus() {
                continue;
            }

            let Some(driver) = self.subgraphs[sg].driver else {
                continue;
            };

            let ItemKind::SheetPin { sheet_item, .. } = self.arena[driver].kind else {
                continue;
            };

            let pin_screen = self.arena[driver].screen;

            let Some(child_screen) = self.sch.sheet_target_screen(pin_screen, sheet_item) else {
                continue;
            };

            let pin_text = self.label_shown_text(driver);

            // The child path: subgraph sheet + the pin's sheet.
            let sheet_uuid = match &self.sch.screens[pin_screen].file.items[sheet_item] {
                SchItem::Sheet(sheet) => sheet.common.uuid,
                _ => continue,
            };

            let mut child_path = self.sheet_list.paths[self.subgraphs[sg].sheet].kiid_path();
            child_path.0.push(sheet_uuid);

            let Some(&child_sheet) = self.sheet_lookup.get(&child_path) else {
                continue;
            };

            let hier_labels: Vec<ItemId> = self.screen_items[child_screen]
                .iter()
                .copied()
                .filter(|&i| matches!(self.arena[i].kind, ItemKind::HierLabel { .. }))
                .collect();

            for label in hier_labels {
                if self.label_shown_text(label) == pin_text {
                    if let Some(parent_conn) = self.item_conn(label, child_sheet) {
                        if self.conns[parent_conn].is_bus() {
                            self.conn_set_type(conn, ConnectionType::Bus);
                        }
                    }

                    break;
                }
            }
        }

        // Rebuild the net maps.
        self.net_code_to_subgraphs_map.clear();
        self.net_name_to_subgraphs_map.clear();

        for &sg in &driver_subgraphs {
            let net_name = self.subgraph_net_name(sg);
            let conn = self.subgraphs[sg].driver_connection.expect("conn");
            let net_code = self.conns[conn].net_code;

            self.net_code_to_subgraphs_map
                .entry((net_name, net_code))
                .or_default()
                .push(sg);

            let conn_name = self.conns[conn].name(false).to_owned();
            self.net_name_to_subgraphs_map
                .entry(conn_name)
                .or_default()
                .push(sg);
        }

        // NOTE(kicad parity): netclass label assignment, RebuildNetChains
        // and ApplyNetChainNetclasses are deliberately not ported (see
        // COVERAGE.md).
    }

    // =====================================================================
    // public accessors
    // =====================================================================

    /// `CONNECTION_GRAPH::GetNetMap()` — (net name, net code) → subgraphs.
    pub fn net_map(&self) -> &BTreeMap<(String, i32), Vec<SgId>> {
        &self.net_code_to_subgraphs_map
    }

    /// `CONNECTION_GRAPH::GetSubgraphForItem`.
    pub fn subgraph_for_item(&self, item: ItemId) -> Option<SgId> {
        let mut sg = self.item_to_subgraph_map.get(&item).copied()?;

        while self.subgraphs[sg].absorbed {
            sg = self.subgraphs[sg].absorbed_by?;
        }

        Some(sg)
    }

    /// `CONNECTION_GRAPH::FindFirstSubgraphByName`.
    pub fn find_first_subgraph_by_name(&self, net_name: &str) -> Option<SgId> {
        self.net_name_to_subgraphs_map
            .get(net_name)
            .and_then(|v| v.first())
            .copied()
    }

    /// Resolve an item's connection name on a sheet (testing helper).
    pub fn item_net_name(&self, item: ItemId, sheet: SheetKey) -> Option<String> {
        let conn = self.item_conn(item, sheet)?;
        Some(self.conns[conn].name(false).to_owned())
    }

    /// All sheet keys, in sorted sheet-list order.
    pub fn sheet_keys(&self) -> impl Iterator<Item = SheetKey> {
        0..self.sheet_list.paths.len()
    }

    /// Find arena items (for tests / the netlist comparator).
    pub fn arena_items(&self) -> impl Iterator<Item = (ItemId, &ItemData)> {
        self.arena.iter().enumerate()
    }

    // =====================================================================
    // ERC support accessors (additive; consumed by the `kicad-erc` crate).
    //
    // These expose read-only introspection that the ERC checks in
    // `connection_graph.cpp` (`ercCheck*`) and `erc.cpp` (`ERC_TESTER`) rely
    // on but that is otherwise private to the connectivity build.
    // =====================================================================

    /// The full driver-keyed net map: `name -> [subgraphs]`
    /// (`CONNECTION_GRAPH::m_net_name_to_subgraphs_map`).
    pub fn net_name_to_subgraphs(&self) -> &HashMap<String, Vec<SgId>> {
        &self.net_name_to_subgraphs_map
    }

    /// `CONNECTION_GRAPH::m_global_label_cache` keys (global label net names).
    pub fn global_label_cache_contains(&self, name: &str) -> bool {
        self.global_label_cache.contains_key(name)
    }

    /// `CONNECTION_GRAPH::m_local_label_cache` membership for `(sheet, name)`.
    pub fn local_label_cache_contains(&self, sheet: SheetKey, name: &str) -> bool {
        self.local_label_cache
            .contains_key(&(sheet, name.to_owned()))
    }

    /// `CONNECTION_GRAPH::GetResolvedSubgraphName` (`connection_graph.cpp:4880`).
    pub fn resolved_subgraph_name(&self, sg: SgId) -> String {
        let net_name = self.subgraph_net_name(sg);

        for (name, sgs) in &self.net_name_to_subgraphs_map {
            if sgs.contains(&sg) {
                return name.clone();
            }
        }

        net_name
    }

    /// `CONNECTION_SUBGRAPH::GetNameForDriver` (computed; uncached variant).
    pub fn driver_display_name(&self, sg: SgId, item: ItemId) -> String {
        self.driver_name(sg, item)
    }

    /// `CONNECTION_SUBGRAPH::GetNetName` for the subgraph's resolved driver
    /// connection (used to mirror `m_driver_connection->Name()`).
    pub fn subgraph_driver_connection_name(&self, sg: SgId) -> Option<String> {
        let conn = self.subgraphs[sg].driver_connection?;
        Some(self.conns[conn].name(false).to_owned())
    }

    /// Whether the subgraph's driver connection is a bus.
    pub fn subgraph_driver_is_bus(&self, sg: SgId) -> bool {
        self.subgraphs[sg]
            .driver_connection
            .map(|c| self.conns[c].is_bus())
            .unwrap_or(false)
    }

    /// `SCH_PIN::IsPower()` for a symbol-pin item.
    pub fn pin_is_power_item(&self, item: ItemId) -> bool {
        matches!(self.arena[item].kind, ItemKind::SymbolPin { .. }) && self.pin_is_power(item)
    }

    /// `SCH_PIN::IsGlobalPower()` for a symbol-pin item.
    pub fn pin_is_global_power_item(&self, item: ItemId) -> bool {
        matches!(self.arena[item].kind, ItemKind::SymbolPin { .. })
            && self.pin_is_global_power(item)
    }

    /// `SCH_PIN::GetType()` for a symbol-pin item.
    pub fn pin_type(&self, item: ItemId) -> Option<ElectricalPinType> {
        match self.arena[item].kind {
            ItemKind::SymbolPin { .. } => {
                let (_, pin, _) = self.pin_parts(item);
                Some(pin.pin_type())
            }
            _ => None,
        }
    }

    /// `SCH_PIN::GetShownName()` for a symbol-pin item.
    pub fn pin_shown_name(&self, item: ItemId) -> Option<String> {
        match self.arena[item].kind {
            ItemKind::SymbolPin { .. } => {
                let (_, pin, _) = self.pin_parts(item);
                Some(pin.shown_name().to_owned())
            }
            _ => None,
        }
    }

    /// `SCH_PIN::GetNumber()` (the raw pin number) for a symbol-pin item.
    pub fn pin_number(&self, item: ItemId) -> Option<String> {
        match self.arena[item].kind {
            ItemKind::SymbolPin { .. } => {
                let (_, pin, _) = self.pin_parts(item);
                Some(pin.number.clone())
            }
            _ => None,
        }
    }

    /// `SCH_PIN::GetShownNumber()` — the displayed pin number (here equal to
    /// the raw number, like `GetNumber()` for non-alt pins).
    pub fn pin_shown_number(&self, item: ItemId) -> Option<String> {
        self.pin_number(item)
    }

    /// `SCH_PIN::IsVisible()` for a symbol-pin item.
    pub fn pin_is_visible(&self, item: ItemId) -> bool {
        match self.arena[item].kind {
            ItemKind::SymbolPin { .. } => {
                let (_, pin, _) = self.pin_parts(item);
                pin.is_visible()
            }
            _ => false,
        }
    }

    /// `SCH_PIN::IsStacked` (`sch_pin.cpp`): same parent symbol, same position,
    /// same name, and compatible type (equal, or either is passive/NIC). The
    /// pin *number* is intentionally NOT compared.
    pub fn pins_are_stacked(&self, a: ItemId, b: ItemId) -> bool {
        let (ItemKind::SymbolPin { symbol: sa, .. }, ItemKind::SymbolPin { symbol: sb, .. }) =
            (self.arena[a].kind, self.arena[b].kind)
        else {
            return false;
        };

        // Same parent symbol (same screen, same symbol entry).
        if self.arena[a].screen != self.arena[b].screen || sa != sb {
            return false;
        }

        let (_, pina, _) = self.pin_parts(a);
        let (_, pinb, _) = self.pin_parts(b);

        let passive_or_nic = |t: ElectricalPinType| {
            matches!(t, ElectricalPinType::Passive | ElectricalPinType::Nic)
        };
        let type_compat = pina.pin_type() == pinb.pin_type()
            || passive_or_nic(pina.pin_type())
            || passive_or_nic(pinb.pin_type());

        self.arena[a].points.first() == self.arena[b].points.first()
            && pina.shown_name() == pinb.shown_name()
            && type_compat
    }

    /// The parent symbol's reference designator for a symbol-pin item on the
    /// given sheet (`SCH_SYMBOL::GetRef(&sheet)`).
    pub fn pin_symbol_ref(&self, item: ItemId, sheet: SheetKey) -> Option<String> {
        let data = &self.arena[item];
        let ItemKind::SymbolPin { symbol, .. } = data.kind else {
            return None;
        };
        let screen = &self.sch.screens[data.screen];
        let entry = &screen.symbols[symbol];
        Some(
            self.sch
                .symbol_ref(data.screen, entry, &self.sheet_list.paths[sheet], false),
        )
    }

    /// Whether the parent symbol's lib symbol marks duplicate pin numbers as
    /// jumpers (`LIB_SYMBOL::GetDuplicatePinNumbersAreJumpers`).
    pub fn symbol_duplicate_pins_are_jumpers(&self, item: ItemId) -> bool {
        let data = &self.arena[item];
        let ItemKind::SymbolPin { symbol, .. } = data.kind else {
            return false;
        };
        let screen = &self.sch.screens[data.screen];
        let entry = &screen.symbols[symbol];
        entry
            .lib_symbol
            .as_ref()
            .map(|l| l.duplicate_pin_numbers_are_jumpers)
            .unwrap_or(false)
    }

    /// Whether the parent symbol of a symbol-pin item is multi-unit.
    pub fn pin_symbol_is_multiunit(&self, item: ItemId) -> bool {
        let data = &self.arena[item];
        let ItemKind::SymbolPin { symbol, .. } = data.kind else {
            return false;
        };
        let screen = &self.sch.screens[data.screen];
        let entry = &screen.symbols[symbol];
        entry
            .lib_symbol
            .as_ref()
            .map(|l| l.unit_count > 1)
            .unwrap_or(false)
    }

    /// `SCH_SYMBOL::IsGlobalPower()` for a symbol-pin item's parent symbol.
    pub fn symbol_is_global_power(&self, item: ItemId) -> bool {
        let data = &self.arena[item];
        let ItemKind::SymbolPin { symbol, .. } = data.kind else {
            return false;
        };
        let screen = &self.sch.screens[data.screen];
        let entry = &screen.symbols[symbol];
        entry
            .lib_symbol
            .as_ref()
            .map(lib_symbol_is_global_power)
            .unwrap_or(false)
    }

    /// Whether the parent symbol of a symbol-pin item is a power symbol.
    pub fn pin_symbol_is_power(&self, item: ItemId) -> bool {
        let data = &self.arena[item];
        let ItemKind::SymbolPin { symbol, .. } = data.kind else {
            return false;
        };
        let screen = &self.sch.screens[data.screen];
        let entry = &screen.symbols[symbol];
        entry
            .lib_symbol
            .as_ref()
            .map(|l| lib_symbol_is_global_power(l) || lib_symbol_is_local_power(l))
            .unwrap_or(false)
    }

    /// The parent symbol's value for a symbol-pin item
    /// (`SCH_SYMBOL::GetValue(&sheet)`).
    pub fn pin_symbol_value(&self, item: ItemId, sheet: SheetKey) -> Option<String> {
        let data = &self.arena[item];
        let ItemKind::SymbolPin { symbol, .. } = data.kind else {
            return None;
        };
        let screen = &self.sch.screens[data.screen];
        let entry = &screen.symbols[symbol];
        Some(
            self.sch
                .symbol_value(data.screen, entry, &self.sheet_list.paths[sheet]),
        )
    }

    /// `SCH_LABEL_BASE::GetShownText(&sheet, false)` for a label-ish item.
    pub fn label_text(&self, item: ItemId) -> String {
        self.label_shown_text(item)
    }

    /// The item's primary position (`SCH_ITEM::GetPosition()`), i.e. the
    /// first connection point.
    pub fn item_position(&self, item: ItemId) -> Option<Vector2I> {
        self.arena[item].points.first().copied()
    }

    /// The kind of an arena item.
    pub fn item_kind(&self, item: ItemId) -> ItemKind {
        self.arena[item].kind
    }

    /// The UUID of an arena item.
    pub fn item_uuid(&self, item: ItemId) -> &Kiid {
        &self.arena[item].uuid
    }

    /// `SCH_CONNECTION` name for an item on a sheet (driver-resolved).
    pub fn item_connection_name(&self, item: ItemId, sheet: SheetKey) -> Option<String> {
        let conn = self.item_conn(item, sheet)?;
        Some(self.conns[conn].name(false).to_owned())
    }

    /// `SCH_CONNECTION::Name(true)` (local, sheet-stripped) for an item.
    pub fn item_connection_local_name(&self, item: ItemId, sheet: SheetKey) -> Option<String> {
        let conn = self.item_conn(item, sheet)?;
        Some(self.conns[conn].name(true).to_owned())
    }

    /// Whether an item's connection on a sheet is a bus.
    pub fn item_connection_is_bus(&self, item: ItemId, sheet: SheetKey) -> bool {
        self.item_conn(item, sheet)
            .map(|c| self.conns[c].is_bus())
            .unwrap_or(false)
    }

    /// The (recursively flattened) member net names of an item's bus
    /// connection on a sheet (`SCH_CONNECTION::Members()` names, one level
    /// plus nested bus members), as `(name, is_bus)` pairs in order.
    pub fn connection_member_names(&self, item: ItemId, sheet: SheetKey) -> Vec<String> {
        let Some(conn) = self.item_conn(item, sheet) else {
            return Vec::new();
        };
        self.conns[conn]
            .members
            .iter()
            .map(|&m| self.conns[m].name(false).to_owned())
            .collect()
    }

    /// `SCH_CONNECTION::FullLocalName()` for an item's connection.
    pub fn item_connection_full_local_name(&self, item: ItemId, sheet: SheetKey) -> Option<String> {
        let conn = self.item_conn(item, sheet)?;
        Some(self.conns[conn].full_local_name())
    }

    /// The bus-wire-entry's connected bus item, if any.
    pub fn bus_entry_connected_bus(&self, item: ItemId) -> Option<ItemId> {
        self.arena[item].bus_entry_connected_bus
    }

    /// Whether an item has no connected items on the given sheet
    /// (`SCH_ITEM::ConnectedItems(sheet).empty()`).
    pub fn connected_items_empty(&self, item: ItemId, sheet: SheetKey) -> bool {
        self.arena[item]
            .connected
            .get(&sheet)
            .map(|s| s.is_empty())
            .unwrap_or(true)
    }

    /// The number of distinct `(name)` members of an item's bus connection,
    /// recursively descending one level into nested bus members. Returns the
    /// flat set of `FullLocalName`s of leaf members (mirroring the
    /// `ercCheckBusToBusEntryConflicts` member walk).
    pub fn bus_member_full_local_names(&self, item: ItemId, sheet: SheetKey) -> Vec<String> {
        let Some(conn) = self.item_conn(item, sheet) else {
            return Vec::new();
        };

        let mut out = Vec::new();

        for &member in &self.conns[conn].members {
            if matches!(self.conns[member].conn_type, ConnectionType::Bus) {
                for &sub in &self.conns[member].members {
                    out.push(self.conns[sub].full_local_name());
                }
            } else {
                out.push(self.conns[member].full_local_name());
            }
        }

        out
    }

    /// The driver-priority of a subgraph's resolved driver.
    pub fn subgraph_driver_priority(&self, sg: SgId) -> Priority {
        match self.subgraphs[sg].driver {
            Some(d) => self.get_driver_priority(d),
            None => Priority::Invalid,
        }
    }

    /// Read access to the sheet list this graph was built over.
    pub fn sheets(&self) -> &SheetList {
        &self.sheet_list
    }

    /// The schematic the graph was built over.
    pub fn schematic(&self) -> &Schematic {
        self.sch
    }

    /// The screen index a sheet path displays (`SCH_SHEET_PATH::LastScreen`).
    pub fn screen_of_sheet_pub(&self, sheet: SheetKey) -> Option<usize> {
        self.screen_of_sheet(sheet)
    }

    /// Whether a symbol-pin item is on the active unit for the given sheet
    /// (`SCH_SYMBOL::GetPins(&sheet)` unit filter). False for non-pin items.
    pub fn pin_on_sheet_pub(&self, item: ItemId, sheet: SheetKey) -> bool {
        self.pin_on_sheet(item, sheet)
    }
}

/// `SCH_PIN::GetPosition()` for a placed symbol's pin (`sch_pin.cpp:336`):
/// the symbol transform applied to the library pin position, plus the symbol
/// position.
pub fn symbol_pin_position(symbol: &SchSymbol, pin: &EffectivePin) -> Vector2I {
    let transformed = symbol
        .symbol
        .transform
        .transform_coordinate(pin.lib_pin.position);

    Vector2I::new(transformed.x + symbol.pos.x, transformed.y + symbol.pos.y)
}
