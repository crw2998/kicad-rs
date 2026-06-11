//! The DRC item model: a lightweight, self-describing view of a board item
//! that the expression evaluator and constraint resolver operate on.
//!
//! The C++ DRC engine works directly on `BOARD_ITEM*` and reaches properties
//! through the `PROPERTY_MANAGER` reflection system and `BOARD_CONNECTED_ITEM`.
//! The Rust `kicad-pcb` crate has neither a unified board-item type nor a
//! property manager nor a netclass concept, so this module defines the
//! abstraction the DRC layer needs:
//!
//! * [`KicadT`] mirrors the subset of `KICAD_T` the engine switches on.
//! * [`DrcItem`] is a borrowed, type-tagged snapshot of a board item exposing
//!   exactly the properties referenced by `.kicad_dru` rule conditions
//!   (`A.Type`, `A.NetClass`, `A.Width`, `A.Layer`, ...), the via/pad/zone
//!   predicates used by the function library, and the geometry the constraint
//!   resolver inspects (layer set, hole presence).
//!
//! `DrcItem` is deliberately decoupled from `kicad-pcb`'s concrete structs so
//! it can be constructed in unit tests without a full board, and so the
//! netclass/component-class data — which lives outside `kicad-pcb` in the real
//! product — can be injected. Conversion helpers from the concrete pcb structs
//! live in [`crate::board_adapter`].

use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;

/// The subset of `KICAD_T` the DRC engine and expression `A.Type` operand use.
/// `to_string()` produces the canonical `ENUM_MAP<KICAD_T>` name expected by
/// rule conditions (e.g. `A.Type == 'Track'`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KicadT {
    Footprint,
    Pad,
    Shape,
    ReferenceImage,
    Field,
    Text,
    TextBox,
    Table,
    Trace,
    Via,
    Arc,
    Marker,
    Dimension,
    Barcode,
    Target,
    Zone,
    Group,
}

impl KicadT {
    /// `ENUM_MAP<KICAD_T>::ToString()` — the names used in `A.Type == '...'`
    /// comparisons. Taken from `pcbnew/board_item.cpp`'s type enum strings.
    pub fn type_name(self) -> &'static str {
        match self {
            KicadT::Footprint => "Footprint",
            KicadT::Pad => "Pad",
            KicadT::Shape => "Graphic",
            KicadT::ReferenceImage => "Reference Image",
            KicadT::Field => "Field",
            KicadT::Text => "Text",
            KicadT::TextBox => "Text Box",
            KicadT::Table => "Table",
            KicadT::Trace => "Track",
            KicadT::Via => "Via",
            KicadT::Arc => "Track",
            KicadT::Marker => "Marker",
            KicadT::Dimension => "Dimension",
            KicadT::Barcode => "Barcode",
            KicadT::Target => "Target",
            KicadT::Zone => "Zone",
            KicadT::Group => "Group",
        }
    }
}

/// `VIATYPE`-derived classification (only meaningful for [`KicadT::Via`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViaKind {
    Through,
    Buried,
    Blind,
    Micro,
}

impl ViaKind {
    /// `A.Via_Type == '...'` string (used by implicit micro/non-micro rules).
    pub fn name(self) -> &'static str {
        match self {
            ViaKind::Through => "Through",
            ViaKind::Buried => "Buried",
            ViaKind::Blind => "Blind",
            ViaKind::Micro => "Micro",
        }
    }
}

/// Pad attribute classification (`PAD_ATTRIB`); drives `isPlated()` and
/// `A.Pad_Type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadKind {
    Pth,
    Smd,
    Conn,
    Npth,
}

impl PadKind {
    pub fn pad_type_name(self) -> &'static str {
        match self {
            PadKind::Pth => "Through-hole",
            PadKind::Smd => "SMD",
            PadKind::Conn => "Edge connector",
            PadKind::Npth => "NPTH, mechanical",
        }
    }
}

/// An owned, type-tagged snapshot of a board item for DRC evaluation.
///
/// Numeric properties are stored in internal units (nm). Optional properties
/// that don't apply to the item are `None` and resolve to an undefined
/// expression value (matching the C++ "return undefined when the property
/// doesn't appear on this object" behaviour).
///
/// Strings are owned so the snapshot can be stashed in a `Box<dyn Any>`
/// evaluation context (the C++ keeps `BOARD_ITEM*`; we copy the small set of
/// fields the expression language needs). Building one is cheap relative to a
/// full DRC run.
#[derive(Debug, Clone, Default)]
pub struct DrcItem {
    pub kicad_type: Option<KicadT>,
    /// `m_typeOverrides`: teardrop zones report as `Trace` for rule matching.
    pub type_override: Option<KicadT>,
    /// Set when the underlying item is a teardrop zone (drives the override).
    pub is_teardrop: bool,
    pub layer: Option<PcbLayerId>,
    pub layer_set: Lset,
    pub net_code: Option<i32>,
    pub net_name: Option<String>,
    /// Effective netclass name, or constituent names for a composite netclass.
    /// Empty when the item is unconnected / has no netclass.
    pub netclass_names: Vec<String>,
    pub component_class_names: Vec<String>,
    pub width: Option<i32>,
    pub reference: Option<String>,
    pub name: Option<String>,
    /// `Position X` / `Position Y` (IU). Present on every board item.
    pub position: Option<(i32, i32)>,
    /// `Orientation` (degrees). Footprints/pads only.
    pub orientation: Option<f64>,
    /// `Layer Bottom` / `Layer Top` (for vias / multi-layer items).
    pub layer_bottom: Option<PcbLayerId>,
    pub layer_top: Option<PcbLayerId>,
    pub via_kind: Option<ViaKind>,
    pub pad_kind: Option<PadKind>,
    pub net_chain: Option<String>,
    /// `BOARD_CONNECTED_ITEM::GetLocalClearance()`: pads (padstack override)
    /// and copper zones (`m_ZoneClearance`). Used by the `EvalRules`
    /// clearance local-override post-pass.
    pub local_clearance: Option<i32>,
    /// The `aSource` string of the local clearance ("pad" / "zone").
    pub local_clearance_source: &'static str,
    /// `BOARD_CONNECTED_ITEM::GetClearanceOverrides()`: the classic pre-rule
    /// clearance override (pad padstack override, else parent-footprint
    /// override). Takes precedence over rules in `EvalRules`.
    pub clearance_override: Option<i32>,
    /// The override's `aSource` string ("pad" / "footprint <ref>").
    pub clearance_override_source: String,
    /// Parent footprint UUID (for the net-tie zero-clearance fast path).
    pub parent_footprint_uuid: Option<String>,
    /// `FOOTPRINT::GetNetTieCache( item )`: net codes this item may
    /// legitimately short against inside its net-tie footprint.
    pub net_tie_allowed_nets: Option<Vec<i32>>,
    pub has_hole: bool,
    /// `HOLE_PROXY` flag: this snapshot represents the item's *hole* for
    /// disallow-constraint evaluation (`drc_test_provider_disallow.cpp` sets
    /// the flag temporarily on the item; here it's a field on the snapshot).
    pub is_hole_proxy: bool,
    pub is_connected: bool,
    pub on_copper_layer: bool,
    /// Item UUID string (used by `intersectsArea('<uuid>')`).
    pub uuid: Option<String>,
}

impl DrcItem {
    /// The effective `KICAD_T`, honouring any type override.
    pub fn effective_type(&self) -> Option<KicadT> {
        self.type_override.or(self.kicad_type)
    }

    /// Whether the item is a (non-keepout) copper item (`IsOnCopperLayer()`).
    pub fn is_on_copper_layer(&self) -> bool {
        self.on_copper_layer
    }

    /// Whether the teardrop-zone type override should apply.
    pub fn is_teardrop_for_override(&self) -> bool {
        self.kicad_type == Some(KicadT::Zone) && self.is_teardrop
    }
}
