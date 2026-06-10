//! `SCH_SYMBOL` (`eeschema/sch_symbol.h`, `eeschema/sch_symbol.cpp`) and
//! `SCH_SYMBOL_INSTANCE` (`eeschema/sch_sheet_path.h:104`).

use kicad_core::kiid::KiidPath;
use kicad_eda::LibId;
use kicad_math::vector2d::Vector2I;

use crate::layer_ids::SchLayerId;
use crate::lib_symbol::LibSymbol;
use crate::sch_field::{next_field_ordinal, FieldParentKind, SchField};
use crate::sch_item::{BodyStyle, SchItemCommon};
use crate::sch_pin::SchPin;
use crate::symbol::{symbol_orientation::*, SymbolCommon};
use crate::template_fieldnames::{get_canonical_field_name, FieldT};
use crate::transform::Transform;

/// `VARIANT` (`sch_sheet_path.h:54`) — common variant information shared by
/// `SCH_SYMBOL_VARIANT` and `SCH_SHEET_VARIANT` (file version 20250922+).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SchVariant {
    /// `m_Name`.
    pub name: String,
    /// `m_Description` (not currently serialized).
    pub description: String,
    /// `m_ExcludedFromSim` (ctor default false).
    pub excluded_from_sim: bool,
    /// `m_ExcludedFromBOM` (ctor default false).
    pub excluded_from_bom: bool,
    /// `m_ExcludedFromBoard` (ctor default false).
    pub excluded_from_board: bool,
    /// `m_ExcludedFromPosFiles` (ctor default false).
    pub excluded_from_pos_files: bool,
    /// `m_DNP` (ctor default false).
    pub dnp: bool,
    /// `m_Fields` — per-variant field overrides.
    pub fields: std::collections::BTreeMap<String, String>,
}

impl SchVariant {
    /// `SCH_SYMBOL_VARIANT::InitializeAttributes( const SCH_SYMBOL& )`
    /// (`sch_sheet_path.cpp:99`).
    pub fn initialize_from_symbol(&mut self, symbol: &SchSymbol) {
        self.dnp = symbol.symbol.dnp;
        self.excluded_from_bom = symbol.symbol.excluded_from_bom;
        self.excluded_from_sim = symbol.symbol.excluded_from_sim;
        self.excluded_from_board = symbol.symbol.excluded_from_board;
        self.excluded_from_pos_files = symbol.symbol.excluded_from_pos_files;
    }
}

/// `SCH_SYMBOL::PASSTHROUGH_MODE` (`sch_symbol.h:842`) — net-chain
/// passthrough behaviour (ctor default `DEFAULT`, `sch_symbol.cpp:82`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PassthroughMode {
    #[default]
    Default,
    Block,
    Force,
}

/// `SCH_SYMBOL_INSTANCE` (`sch_sheet_path.h:104`) — per-sheet-path instance
/// data (the things that can be annotated).
///
/// NOTE(kicad parity): `m_Value` / `m_Footprint` ("do not use" leftovers)
/// are omitted.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SchSymbolInstance {
    /// `m_Path`.
    pub path: KiidPath,
    /// `m_Reference`.
    pub reference: String,
    /// `m_Unit` (default 1).
    pub unit: i32,
    /// `m_ProjectName`.
    pub project_name: String,
    /// `m_DNP` (default false).
    pub dnp: bool,
    /// `m_ExcludedFromBOM` (default false).
    pub excluded_from_bom: bool,
    /// `m_ExcludedFromSim` (default false).
    pub excluded_from_sim: bool,
    /// `m_ExcludedFromBoard` (default false).
    pub excluded_from_board: bool,
    /// `m_ExcludedFromPosFiles` (default false).
    pub excluded_from_pos_files: bool,
    /// `m_Variants` — symbol variants by name (file version 20250922+).
    pub variants: std::collections::BTreeMap<String, SchVariant>,
}

impl SchSymbolInstance {
    pub fn new() -> Self {
        SchSymbolInstance {
            unit: 1,
            ..Default::default()
        }
    }
}

/// `SCH_SYMBOL` — a placed symbol instance.
#[derive(Debug, Clone)]
pub struct SchSymbol {
    /// Flattened `SCH_ITEM` state (layer `LAYER_DEVICE`,
    /// `sch_symbol.cpp:189`).
    pub common: SchItemCommon,
    /// Flattened `SYMBOL` state, including `m_transform`.
    pub symbol: SymbolCommon,
    /// `m_pos`.
    pub pos: Vector2I,
    /// `m_lib_id` — name and library the symbol was loaded from.
    pub lib_id: LibId,
    /// `m_schLibSymbolName` — the name in `SCH_SCREEN::m_libSymbols` when it
    /// differs from the LIB_ID (empty = use LIB_ID lookup).
    pub sch_lib_symbol_name: String,
    /// `m_part` — flattened copy of the library symbol from the schematic's
    /// `lib_symbols` cache (`None` when missing).
    pub lib_symbol: Option<Box<LibSymbol>>,
    /// `m_prefix` — `U`, `R`, … (ctor default `"U"`, `sch_symbol.cpp:211`).
    pub prefix: String,
    /// `m_fields`.
    pub fields: Vec<SchField>,
    /// `m_pins` — one [`SchPin`] per library pin (uuid + number + selected
    /// alternate are what the file stores).
    pub pins: Vec<SchPin>,
    /// `m_instances` — per-sheet-path instance data.
    pub instances: Vec<SchSymbolInstance>,
    /// `m_isInNetlist` (runtime, default true).
    pub is_in_netlist: bool,
    /// `m_passthroughMode` (ctor default `DEFAULT`, `sch_symbol.cpp:82`).
    pub passthrough_mode: PassthroughMode,
}

impl Default for SchSymbol {
    fn default() -> Self {
        SchSymbol::new()
    }
}

impl SchSymbol {
    /// `SCH_SYMBOL::SCH_SYMBOL()` → `Init( VECTOR2I( 0, 0 ) )`
    /// (`sch_symbol.cpp:78`, `sch_symbol.cpp:187`): layer `LAYER_DEVICE`,
    /// unit 1, body style `BASE`, identity transform, prefix "U", and the
    /// five mandatory fields positioned at the symbol position with their
    /// layers set (REFERENCE → `LAYER_REFERENCEPART`, VALUE →
    /// `LAYER_VALUEPART`, others → `LAYER_FIELDS`).
    pub fn new() -> Self {
        let pos = Vector2I::new(0, 0);

        let add_field = |id: FieldT, layer: SchLayerId| {
            let mut field =
                SchField::new(FieldParentKind::Symbol, id, &get_canonical_field_name(id));
            field.text.pos = pos;
            field.common.layer = layer;
            field
        };

        let fields = vec![
            add_field(FieldT::Reference, SchLayerId::ReferencePart),
            add_field(FieldT::Value, SchLayerId::ValuePart),
            add_field(FieldT::Footprint, SchLayerId::Fields),
            add_field(FieldT::Datasheet, SchLayerId::Fields),
            add_field(FieldT::Description, SchLayerId::Fields),
        ];

        SchSymbol {
            common: SchItemCommon::with_unit(SchLayerId::Device, 1, BodyStyle::Base as i32),
            symbol: SymbolCommon::default(),
            pos,
            lib_id: LibId::default(),
            sch_lib_symbol_name: String::new(),
            lib_symbol: None,
            prefix: "U".to_owned(),
            fields: Vec::new(),
            pins: Vec::new(),
            instances: Vec::new(),
            is_in_netlist: true,
            passthrough_mode: PassthroughMode::Default,
        }
        .with_fields(fields)
    }

    fn with_fields(mut self, fields: Vec<SchField>) -> Self {
        self.fields = fields;
        self
    }

    /// `SCH_SYMBOL::GetNextFieldOrdinal()`.
    pub fn next_field_ordinal(&self) -> i32 {
        next_field_ordinal(&self.fields)
    }

    /// Field lookup by id.
    pub fn field(&self, id: FieldT) -> Option<&SchField> {
        self.fields.iter().find(|f| f.id == id)
    }

    /// Mutable field lookup by id.
    pub fn field_mut(&mut self, id: FieldT) -> Option<&mut SchField> {
        self.fields.iter_mut().find(|f| f.id == id)
    }

    /// `SCH_SYMBOL::SetOrientation( int )` (`sch_symbol.cpp:2641`) —
    /// compose \a orientation onto the current transform.  The
    /// `SYM_ROTATE_*` / `SYM_MIRROR_*` values are incremental; the
    /// `SYM_ORIENT_*` values are absolute.
    pub fn set_orientation(&mut self, orientation: i32) {
        set_orientation(&mut self.symbol.transform, orientation);
    }

    /// `SCH_SYMBOL::GetOrientation()` (`sch_symbol.cpp:2794`) — search for
    /// the standard orientation matching the current transform; returns
    /// `SYM_NORMAL` if not found (which the C++ flags as an internal error).
    pub fn get_orientation(&self) -> i32 {
        get_orientation(&self.symbol.transform)
    }

    /// `SCH_SYMBOL::GetInstance( …, const KIID_PATH& )` — find instance
    /// data for a sheet path.
    pub fn instance(&self, path: &KiidPath) -> Option<&SchSymbolInstance> {
        self.instances.iter().find(|i| &i.path == path)
    }

    /// `SCH_SYMBOL::AddHierarchicalReference( const SCH_SYMBOL_INSTANCE& )`
    /// (`sch_symbol.cpp:859`): removes any existing instance with the same
    /// path, appends the new one, and — when it is the *first* instance —
    /// copies its reference into the REFERENCE field and its unit into
    /// `m_unit`.
    pub fn add_hierarchical_reference(&mut self, instance: SchSymbolInstance) {
        // RemoveInstance( aInstance.m_Path )
        self.instances.retain(|i| i.path != instance.path);

        let is_first = self.instances.is_empty();

        if is_first {
            let reference = instance.reference.clone();
            let unit = instance.unit;

            if let Some(field) = self.field_mut(FieldT::Reference) {
                field.set_text(&reference);
            }

            self.common.unit = unit;
        }

        self.instances.push(instance);
    }

    /// `SCH_SYMBOL::UpdatePrefix()` (`sch_symbol.cpp:1105`) — derive the
    /// reference prefix from the REFERENCE field text by stripping trailing
    /// digits / `?` / `*`.
    pub fn update_prefix(&mut self) {
        let Some(field) = self.field(FieldT::Reference) else {
            return;
        };

        let ref_designator = field.text.text.replace('~', " ");
        let mut prefix = ref_designator;

        while let Some(last) = prefix.chars().last() {
            if last.is_ascii_digit() || last == '?' || last == '*' {
                prefix.pop();
            } else {
                break;
            }
        }

        // Avoid a prefix containing trailing/leading spaces.
        let prefix = prefix.trim();

        if !prefix.is_empty() {
            self.prefix = prefix.to_owned();
        }
    }
}

/// Free-function form of `SCH_SYMBOL::SetOrientation` (`sch_symbol.cpp:2641`)
/// so the math is testable without a full symbol.
pub fn set_orientation(transform: &mut Transform, orientation: i32) {
    // Incremental transforms compose as `old_m_transform * temp`
    // (sch_symbol.cpp:2771-2789, exact products mirrored).
    let apply = |transform: &mut Transform, temp: Transform| {
        let new_x1 = transform.x1 * temp.x1 + transform.x2 * temp.y1;
        let new_y1 = transform.y1 * temp.x1 + transform.y2 * temp.y1;
        let new_x2 = transform.x1 * temp.x2 + transform.x2 * temp.y2;
        let new_y2 = transform.y1 * temp.x2 + transform.y2 * temp.y2;
        transform.x1 = new_x1;
        transform.y1 = new_y1;
        transform.x2 = new_x2;
        transform.y2 = new_y2;
    };

    match orientation {
        SYM_ORIENT_0 | SYM_NORMAL => *transform = Transform::default(),
        SYM_ROTATE_COUNTERCLOCKWISE => apply(transform, Transform::new(0, 1, -1, 0)),
        SYM_ROTATE_CLOCKWISE => apply(transform, Transform::new(0, -1, 1, 0)),
        SYM_MIRROR_Y => apply(transform, Transform::new(-1, 0, 0, 1)),
        SYM_MIRROR_X => apply(transform, Transform::new(1, 0, 0, -1)),
        SYM_ORIENT_90 => {
            set_orientation(transform, SYM_ORIENT_0);
            set_orientation(transform, SYM_ROTATE_COUNTERCLOCKWISE);
        }
        SYM_ORIENT_180 => {
            set_orientation(transform, SYM_ORIENT_0);
            set_orientation(transform, SYM_ROTATE_COUNTERCLOCKWISE);
            set_orientation(transform, SYM_ROTATE_COUNTERCLOCKWISE);
        }
        SYM_ORIENT_270 => {
            set_orientation(transform, SYM_ORIENT_0);
            set_orientation(transform, SYM_ROTATE_CLOCKWISE);
        }
        _ => {
            // Compound absolute orientations: ORIENT then mirrors
            // (sch_symbol.cpp:2701-2768).
            let mirror_x = orientation & SYM_MIRROR_X != 0;
            let mirror_y = orientation & SYM_MIRROR_Y != 0;
            let base = orientation & !(SYM_MIRROR_X | SYM_MIRROR_Y);

            if matches!(
                base,
                SYM_ORIENT_0 | SYM_ORIENT_90 | SYM_ORIENT_180 | SYM_ORIENT_270
            ) {
                set_orientation(transform, base);

                if mirror_x {
                    set_orientation(transform, SYM_MIRROR_X);
                }

                if mirror_y {
                    set_orientation(transform, SYM_MIRROR_Y);
                }
            }
            // NOTE(kicad parity): unknown orientations hit a wxFAIL in the
            // C++ default branch and leave the transform unchanged.
        }
    }
}

/// Free-function form of `SCH_SYMBOL::GetOrientation` (`sch_symbol.cpp:2794`).
pub fn get_orientation(transform: &Transform) -> i32 {
    // sch_symbol.cpp:2803-2814
    let rotate_values = [
        SYM_ORIENT_0,
        SYM_ORIENT_90,
        SYM_ORIENT_180,
        SYM_ORIENT_270,
        SYM_MIRROR_X + SYM_ORIENT_0,
        SYM_MIRROR_X + SYM_ORIENT_90,
        SYM_MIRROR_X + SYM_ORIENT_270,
        SYM_MIRROR_Y,
        SYM_MIRROR_Y + SYM_ORIENT_0,
        SYM_MIRROR_Y + SYM_ORIENT_90,
        SYM_MIRROR_Y + SYM_ORIENT_180,
        SYM_MIRROR_Y + SYM_ORIENT_270,
    ];

    for type_rotate in rotate_values {
        let mut candidate = Transform::default();
        set_orientation(&mut candidate, type_rotate);

        if candidate == *transform {
            return type_rotate;
        }
    }

    SYM_NORMAL
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Defaults from `SCH_SYMBOL::Init` (`sch_symbol.cpp:187`).
    #[test]
    fn default_symbol_state() {
        let sym = SchSymbol::new();
        assert_eq!(sym.common.layer, SchLayerId::Device);
        assert_eq!(sym.common.unit, 1);
        assert_eq!(sym.common.body_style, BodyStyle::Base as i32);
        assert_eq!(sym.symbol.transform, Transform::default());
        assert_eq!(sym.prefix, "U");
        assert!(sym.is_in_netlist);
        assert_eq!(sym.fields.len(), 5);
        assert_eq!(sym.fields[0].id, FieldT::Reference);
        assert_eq!(sym.fields[0].common.layer, SchLayerId::ReferencePart);
        assert_eq!(sym.fields[1].common.layer, SchLayerId::ValuePart);
        assert_eq!(sym.fields[2].common.layer, SchLayerId::Fields);
        // SYMBOL base ctor defaults (symbol.h:69).
        assert!(!sym.symbol.excluded_from_sim);
        assert!(!sym.symbol.excluded_from_bom);
        assert!(!sym.symbol.excluded_from_board);
        assert!(!sym.symbol.excluded_from_pos_files);
        assert!(!sym.symbol.dnp);
        assert_eq!(sym.symbol.pin_name_offset, 0);
    }

    /// TRANSFORM matrices produced by each absolute orientation
    /// (sch_symbol.cpp:2641).
    #[test]
    fn orientation_matrices() {
        let mat = |o: i32| {
            let mut t = Transform::default();
            set_orientation(&mut t, o);
            (t.x1, t.y1, t.x2, t.y2)
        };

        assert_eq!(mat(SYM_ORIENT_0), (1, 0, 0, 1));
        assert_eq!(mat(SYM_ORIENT_90), (0, 1, -1, 0));
        assert_eq!(mat(SYM_ORIENT_180), (-1, 0, 0, -1));
        assert_eq!(mat(SYM_ORIENT_270), (0, -1, 1, 0));
        assert_eq!(mat(SYM_MIRROR_Y), (-1, 0, 0, 1));
        assert_eq!(mat(SYM_ORIENT_0 + SYM_MIRROR_X), (1, 0, 0, -1));
    }

    /// Round-trip: every standard orientation must be recovered by
    /// `GetOrientation` (sch_symbol.cpp:2794).
    #[test]
    fn orientation_round_trip() {
        // The recoverable orientations from the C++ rotate_values list.
        let orientations = [
            SYM_ORIENT_0,
            SYM_ORIENT_90,
            SYM_ORIENT_180,
            SYM_ORIENT_270,
            SYM_MIRROR_X + SYM_ORIENT_0,
            SYM_MIRROR_X + SYM_ORIENT_90,
            SYM_MIRROR_X + SYM_ORIENT_270,
            SYM_MIRROR_Y + SYM_ORIENT_0,
            SYM_MIRROR_Y + SYM_ORIENT_90,
            SYM_MIRROR_Y + SYM_ORIENT_180,
            SYM_MIRROR_Y + SYM_ORIENT_270,
        ];

        for o in orientations {
            let mut t = Transform::default();
            set_orientation(&mut t, o);
            let recovered = get_orientation(&t);

            // GetOrientation returns the *first* matching entry, so compare
            // the transforms instead of the codes.
            let mut t2 = Transform::default();
            set_orientation(&mut t2, recovered);
            assert_eq!(t, t2, "orientation {o:#x} did not round-trip");
        }
    }

    /// Composition: four CCW rotations are the identity; two mirrors are
    /// the identity.
    #[test]
    fn orientation_composition() {
        let mut t = Transform::default();
        for _ in 0..4 {
            set_orientation(&mut t, SYM_ROTATE_COUNTERCLOCKWISE);
        }
        assert_eq!(t, Transform::default());

        set_orientation(&mut t, SYM_MIRROR_X);
        set_orientation(&mut t, SYM_MIRROR_X);
        assert_eq!(t, Transform::default());

        // CW then CCW cancels.
        set_orientation(&mut t, SYM_ROTATE_CLOCKWISE);
        set_orientation(&mut t, SYM_ROTATE_COUNTERCLOCKWISE);
        assert_eq!(t, Transform::default());
    }

    #[test]
    fn instance_defaults() {
        // sch_sheet_path.h:104
        let inst = SchSymbolInstance::new();
        assert_eq!(inst.unit, 1);
        assert!(!inst.dnp);
        assert!(!inst.excluded_from_bom);
    }
}
