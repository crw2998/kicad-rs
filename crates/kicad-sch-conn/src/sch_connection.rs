//! `SCH_CONNECTION` (`eeschema/sch_connection.cpp`).
//!
//! The C++ hangs `SCH_CONNECTION` objects off schematic items and shares
//! bus members through `shared_ptr`; this port keeps every connection in an
//! arena owned by the [`crate::connection_graph::ConnectionGraph`] and uses
//! [`ConnId`] indices for the pointer-identity semantics the algorithm
//! relies on.  Operations that need graph context (name caching, bus alias
//! lookups, member expansion) are implemented on `ConnectionGraph` in
//! `connection_graph.rs`.

use crate::net_settings::{parse_bus_group, parse_bus_vector};
use crate::string_utils::unescape_string;

/// Index of a connection in the graph's arena.
pub type ConnId = usize;

/// Index of a connectivity item in the graph's arena.
pub type ItemId = usize;

/// Index of a sheet path in the graph's sheet list.
pub type SheetKey = usize;

/// `CONNECTION_TYPE` (`sch_connection.h:39`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectionType {
    /// No connection to this item.
    #[default]
    None,
    /// This item represents a net.
    Net,
    /// This item represents a bus vector.
    Bus,
    /// This item represents a bus group.
    BusGroup,
}

/// `SCH_CONNECTION` data.  Field names mirror the C++ members.
#[derive(Debug, Clone, Default)]
pub struct SchConnection {
    /// `m_sheet` — the hierarchical sheet this connection is on.
    pub sheet: SheetKey,
    /// `m_parent` — the item this connection is owned by (None for the
    /// graph-owned dummies).
    pub parent: Option<ItemId>,
    /// `m_driver`.
    pub driver: Option<ItemId>,
    /// `m_type`.
    pub conn_type: ConnectionType,
    /// `m_name`.
    pub name: String,
    /// `m_cached_name` — full name including prefix and suffix.
    pub cached_name: String,
    /// `m_cached_name_with_path`.
    pub cached_name_with_path: String,
    /// `m_local_name`.
    pub local_name: String,
    /// `m_prefix`.
    pub prefix: String,
    /// `m_local_prefix`.
    pub local_prefix: String,
    /// `m_bus_prefix`.
    pub bus_prefix: String,
    /// `m_suffix`.
    pub suffix: String,
    /// `m_net_code`.
    pub net_code: i32,
    /// `m_bus_code`.
    pub bus_code: i32,
    /// `m_subgraph_code`.
    pub subgraph_code: i64,
    /// `m_vector_index`.
    pub vector_index: i64,
    /// `m_vector_start` / `m_vector_end`.
    pub vector_start: i64,
    pub vector_end: i64,
    /// `m_vector_prefix`.
    pub vector_prefix: String,
    /// `m_members` (shared via the arena, like the C++ `shared_ptr`s).
    pub members: Vec<ConnId>,
    /// `m_dirty`.
    pub dirty: bool,
}

impl SchConnection {
    /// `SCH_CONNECTION( SCH_ITEM*, const SCH_SHEET_PATH& )` — ctor +
    /// `Reset()`.
    pub fn new(parent: Option<ItemId>, sheet: SheetKey) -> SchConnection {
        SchConnection {
            sheet,
            parent,
            driver: None,
            conn_type: ConnectionType::None,
            dirty: true,
            ..Default::default()
        }
    }

    /// `Reset()` (`sch_connection.cpp:216`) — keeps parent / sheet.
    pub fn reset(&mut self) {
        self.conn_type = ConnectionType::None;
        self.name.clear();
        self.local_name.clear();
        self.local_prefix.clear();
        self.cached_name.clear();
        self.cached_name_with_path.clear();
        self.prefix.clear();
        self.bus_prefix.clear();
        self.suffix.clear();
        self.driver = None;
        self.members.clear();
        self.dirty = true;
        self.net_code = 0;
        self.bus_code = 0;
        self.subgraph_code = 0;
        self.vector_start = 0;
        self.vector_end = 0;
        self.vector_index = 0;
        self.vector_prefix.clear();
    }

    /// `IsBus()`.
    pub fn is_bus(&self) -> bool {
        matches!(self.conn_type, ConnectionType::Bus | ConnectionType::BusGroup)
    }

    /// `IsNet()`.
    pub fn is_net(&self) -> bool {
        self.conn_type == ConnectionType::Net
    }

    /// `IsUnconnected()`.
    pub fn is_unconnected(&self) -> bool {
        self.conn_type == ConnectionType::None
    }

    /// `FullLocalName()` (`sch_connection.h:147`).
    pub fn full_local_name(&self) -> String {
        format!("{}{}{}", self.local_prefix, self.local_name, self.suffix)
    }

    /// `Name( aIgnoreSheet )` (`sch_connection.cpp:393`).
    pub fn name(&self, ignore_sheet: bool) -> &str {
        if ignore_sheet {
            &self.cached_name
        } else {
            &self.cached_name_with_path
        }
    }
}

/// `SCH_CONNECTION::IsBusLabel( const wxString& )`
/// (`sch_connection.cpp:526`).
pub fn is_bus_label(label: &str) -> bool {
    let unescaped = unescape_string(label);

    parse_bus_vector(&unescaped).is_some() || parse_bus_group(&unescaped).is_some()
}

/// `SCH_CONNECTION::MightBeBusLabel( const wxString& )`
/// (`sch_connection.cpp:535`) — cheap heuristic.
pub fn might_be_bus_label(label: &str) -> bool {
    let unescaped = unescape_string(label);

    unescaped.contains('[') || unescaped.contains('{')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bus_label_detection() {
        assert!(is_bus_label("A[3..0]"));
        assert!(is_bus_label("{A B}"));
        assert!(is_bus_label("MEM{A[1..0] RW}"));
        assert!(!is_bus_label("SIGNAL"));
        assert!(!is_bus_label("A[1..1]"));

        assert!(might_be_bus_label("A[3..0]"));
        assert!(might_be_bus_label("{X}"));
        assert!(!might_be_bus_label("PLAIN"));
    }

    #[test]
    fn full_local_name_concatenation() {
        let mut c = SchConnection::new(None, 0);
        c.local_prefix = "MEM.".to_owned();
        c.local_name = "A0".to_owned();
        c.suffix = "_1".to_owned();
        assert_eq!(c.full_local_name(), "MEM.A0_1");
    }
}
