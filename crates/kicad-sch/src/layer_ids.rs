//! `SCH_LAYER_ID` (`include/layer_ids.h:450`).
//!
//! NOTE(kicad parity): in the C++ the enumerators are offset by
//! `GAL_LAYER_ID_END` because all layer ids share one numeric space with the
//! board layers.  The schematic file format never stores the numeric value
//! (items map to layers structurally), so the Rust enum starts at 0 and only
//! the *ordering* of the variants matters (it matches the C++ order exactly).

/// `SCH_LAYER_ID` — the "home" layer of a schematic item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SchLayerId {
    /// `LAYER_WIRE`
    Wire,
    /// `LAYER_BUS`
    Bus,
    /// `LAYER_JUNCTION`
    Junction,
    /// `LAYER_LOCLABEL`
    LocLabel,
    /// `LAYER_GLOBLABEL`
    GlobLabel,
    /// `LAYER_HIERLABEL`
    HierLabel,
    /// `LAYER_PINNUM`
    PinNum,
    /// `LAYER_PINNAM`
    PinNam,
    /// `LAYER_REFERENCEPART`
    ReferencePart,
    /// `LAYER_VALUEPART`
    ValuePart,
    /// `LAYER_FIELDS`
    Fields,
    /// `LAYER_INTERSHEET_REFS`
    IntersheetRefs,
    /// `LAYER_NETCLASS_REFS`
    NetclassRefs,
    /// `LAYER_RULE_AREAS`
    RuleAreas,
    /// `LAYER_DEVICE`
    Device,
    /// `LAYER_NOTES`
    Notes,
    /// `LAYER_PRIVATE_NOTES`
    PrivateNotes,
    /// `LAYER_NOTES_BACKGROUND`
    NotesBackground,
    /// `LAYER_PIN`
    Pin,
    /// `LAYER_SHEET`
    Sheet,
    /// `LAYER_SHEETNAME`
    SheetName,
    /// `LAYER_SHEETFILENAME`
    SheetFilename,
    /// `LAYER_SHEETFIELDS`
    SheetFields,
    /// `LAYER_SHEETLABEL`
    SheetLabel,
    /// `LAYER_NOCONNECT`
    NoConnect,
    /// `LAYER_DANGLING`
    Dangling,
    /// `LAYER_DNP_MARKER`
    DnpMarker,
    /// `LAYER_ERC_WARN`
    ErcWarn,
    /// `LAYER_ERC_ERR`
    ErcErr,
    /// `LAYER_ERC_EXCLUSION`
    ErcExclusion,
    /// `LAYER_EXCLUDED_FROM_SIM`
    ExcludedFromSim,
    /// `LAYER_SHAPES_BACKGROUND`
    ShapesBackground,
    /// `LAYER_DEVICE_BACKGROUND`
    DeviceBackground,
    /// `LAYER_SHEET_BACKGROUND`
    SheetBackground,
    /// `LAYER_SCHEMATIC_GRID`
    SchematicGrid,
    /// `LAYER_SCHEMATIC_GRID_AXES`
    SchematicGridAxes,
    /// `LAYER_SCHEMATIC_BACKGROUND`
    SchematicBackground,
    /// `LAYER_SCHEMATIC_CURSOR`
    SchematicCursor,
    /// `LAYER_HOVERED`
    Hovered,
    /// `LAYER_BRIGHTENED`
    Brightened,
    /// `LAYER_HIDDEN`
    Hidden,
    /// `LAYER_NET_COLOR_HIGHLIGHT`
    NetColorHighlight,
    /// `LAYER_DRAG_NET_COLLISION`
    DragNetCollision,
    /// `LAYER_SELECTION_SHADOWS`
    SelectionShadows,
    /// `LAYER_SCHEMATIC_DRAWINGSHEET`
    SchematicDrawingsheet,
    /// `LAYER_SCHEMATIC_PAGE_LIMITS`
    SchematicPageLimits,
    /// `LAYER_BUS_JUNCTION`
    BusJunction,
    /// `LAYER_SCHEMATIC_AUX_ITEMS`
    SchematicAuxItems,
    /// `LAYER_SCHEMATIC_ANCHOR`
    SchematicAnchor,
    /// `LAYER_OP_VOLTAGES`
    OpVoltages,
    /// `LAYER_OP_CURRENTS`
    OpCurrents,
    /// `LAYER_GROUP`
    Group,
}
