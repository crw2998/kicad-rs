//! Port of the small subset of `common/layer_id.cpp` (`BoardLayerFromLegacyId`),
//! `common/settings/layer_settings_utils.cpp` (GAL render-layer ↔ visibility-layer
//! name mapping) needed by the PROJECT_FILE schema migrations, plus the
//! `include/layer_ids.h` layer-ID numbering needed by [`crate::color_settings`]
//! (`PCB_LAYER_ID`, `NETNAMES_LAYER_ID`, `GAL_LAYER_ID`, `SCH_LAYER_ID`,
//! `GERBVIEW_LAYER_ID`, `LAYER_3D_ID`).  All chained values are derived with the
//! same enum arithmetic as the C++ header.

/// v9 `PCB_LAYER_ID` values used by `BoardLayerFromLegacyId` (see
/// `include/layer_ids.h`).
pub const UNDEFINED_LAYER: i32 = -1;
pub const UNSELECTED_LAYER: i32 = -2;
pub const F_CU: i32 = 0;
pub const B_CU: i32 = 2;
pub const IN1_CU: i32 = 4;

// ---------------------------------------------------------------------------
// PCB_LAYER_ID (v9 numbering; copper even, everything else odd)
// ---------------------------------------------------------------------------

pub const F_MASK: i32 = 1;
pub const B_MASK: i32 = 3;
pub const F_SILKS: i32 = 5;
pub const B_SILKS: i32 = 7;
pub const F_ADHES: i32 = 9;
pub const B_ADHES: i32 = 11;
pub const F_PASTE: i32 = 13;
pub const B_PASTE: i32 = 15;
pub const DWGS_USER: i32 = 17;
pub const CMTS_USER: i32 = 19;
pub const ECO1_USER: i32 = 21;
pub const ECO2_USER: i32 = 23;
pub const EDGE_CUTS: i32 = 25;
pub const MARGIN: i32 = 27;
pub const B_CRTYD: i32 = 29;
pub const F_CRTYD: i32 = 31;
pub const B_FAB: i32 = 33;
pub const F_FAB: i32 = 35;
pub const RESCUE: i32 = 37;
pub const USER_1: i32 = 39;
pub const PCB_LAYER_ID_COUNT: i32 = 128;

/// `InN_Cu` for N in 1..=30 (`In1_Cu = 4`, step 2).
pub const fn in_cu(n: i32) -> i32 {
    IN1_CU + (n - 1) * 2
}

/// `User_N` for N in 1..=45 (`User_1 = 39`, step 2).
pub const fn user_layer(n: i32) -> i32 {
    USER_1 + (n - 1) * 2
}

/// Port of `IsCopperLayer` (`include/layer_ids.h`): even ids below
/// `PCB_LAYER_ID_COUNT` are copper.
pub const fn is_copper_layer(layer: i32) -> bool {
    (layer & 1) == 0 && layer < PCB_LAYER_ID_COUNT && layer >= 0
}

// ---------------------------------------------------------------------------
// NETNAMES_LAYER_ID
// ---------------------------------------------------------------------------

pub const NETNAMES_LAYER_ID_START: i32 = PCB_LAYER_ID_COUNT;
pub const NETNAMES_LAYER_ID_RESERVED: i32 = NETNAMES_LAYER_ID_START + PCB_LAYER_ID_COUNT;
pub const LAYER_PAD_FR_NETNAMES: i32 = NETNAMES_LAYER_ID_RESERVED + 1;
pub const LAYER_PAD_BK_NETNAMES: i32 = LAYER_PAD_FR_NETNAMES + 1;
pub const LAYER_PAD_NETNAMES: i32 = LAYER_PAD_BK_NETNAMES + 1;
pub const LAYER_VIA_NETNAMES: i32 = LAYER_PAD_NETNAMES + 1;
pub const NETNAMES_LAYER_ID_END: i32 = LAYER_VIA_NETNAMES + 1;

// ---------------------------------------------------------------------------
// GAL_LAYER_ID (offsets from GAL_LAYER_ID_START are load-bearing: they are the
// same offsets used by `visibility_layer_name_from_render_offset` below)
// ---------------------------------------------------------------------------

pub const GAL_LAYER_ID_START: i32 = NETNAMES_LAYER_ID_END;
pub const LAYER_VIAS: i32 = GAL_LAYER_ID_START;
pub const LAYER_NON_PLATEDHOLES: i32 = GAL_LAYER_ID_START + 5;
pub const LAYER_FP_TEXT: i32 = GAL_LAYER_ID_START + 6;
pub const LAYER_ANCHOR: i32 = GAL_LAYER_ID_START + 8;
pub const LAYER_RATSNEST: i32 = GAL_LAYER_ID_START + 11;
pub const LAYER_GRID: i32 = GAL_LAYER_ID_START + 12;
pub const LAYER_GRID_AXES: i32 = GAL_LAYER_ID_START + 13;
pub const LAYER_FOOTPRINTS_FR: i32 = GAL_LAYER_ID_START + 15;
pub const LAYER_FOOTPRINTS_BK: i32 = GAL_LAYER_ID_START + 16;
pub const LAYER_FP_VALUES: i32 = GAL_LAYER_ID_START + 17;
pub const LAYER_FP_REFERENCES: i32 = GAL_LAYER_ID_START + 18;
pub const LAYER_TRACKS: i32 = GAL_LAYER_ID_START + 19;
pub const LAYER_PAD_PLATEDHOLES: i32 = GAL_LAYER_ID_START + 21;
pub const LAYER_VIA_HOLES: i32 = GAL_LAYER_ID_START + 22;
pub const LAYER_DRC_ERROR: i32 = GAL_LAYER_ID_START + 23;
pub const LAYER_DRAWINGSHEET: i32 = GAL_LAYER_ID_START + 24;
pub const LAYER_GP_OVERLAY: i32 = GAL_LAYER_ID_START + 25;
pub const LAYER_SELECT_OVERLAY: i32 = GAL_LAYER_ID_START + 26;
pub const LAYER_PCB_BACKGROUND: i32 = GAL_LAYER_ID_START + 27;
pub const LAYER_CURSOR: i32 = GAL_LAYER_ID_START + 28;
pub const LAYER_AUX_ITEMS: i32 = GAL_LAYER_ID_START + 29;
pub const LAYER_DRAW_BITMAPS: i32 = GAL_LAYER_ID_START + 30;
pub const GAL_LAYER_ID_BITMASK_END: i32 = GAL_LAYER_ID_START + 31;
pub const LAYER_PADS: i32 = GAL_LAYER_ID_START + 32;
pub const LAYER_ZONES: i32 = GAL_LAYER_ID_START + 33;
pub const LAYER_PAD_HOLEWALLS: i32 = GAL_LAYER_ID_START + 34;
pub const LAYER_VIA_HOLEWALLS: i32 = GAL_LAYER_ID_START + 35;
pub const LAYER_DRC_WARNING: i32 = GAL_LAYER_ID_START + 36;
pub const LAYER_DRC_EXCLUSION: i32 = GAL_LAYER_ID_START + 37;
pub const LAYER_MARKER_SHADOWS: i32 = GAL_LAYER_ID_START + 38;
pub const LAYER_LOCKED_ITEM_SHADOW: i32 = GAL_LAYER_ID_START + 39;
pub const LAYER_CONFLICTS_SHADOW: i32 = GAL_LAYER_ID_START + 40;
pub const LAYER_FILLED_SHAPES: i32 = GAL_LAYER_ID_START + 41;
pub const LAYER_DRC_SHAPES: i32 = GAL_LAYER_ID_START + 42;
pub const LAYER_BOARD_OUTLINE_AREA: i32 = GAL_LAYER_ID_START + 44;
pub const LAYER_POINTS: i32 = GAL_LAYER_ID_START + 45;
// The remaining GAL enumerators have no explicit values in C++; they continue
// sequentially after LAYER_POINTS.
pub const LAYER_DRAWINGSHEET_PAGE1: i32 = LAYER_POINTS + 1;
pub const LAYER_DRAWINGSHEET_PAGEN: i32 = LAYER_DRAWINGSHEET_PAGE1 + 1;
pub const LAYER_PAGE_LIMITS: i32 = LAYER_DRAWINGSHEET_PAGEN + 1;
pub const LAYER_DRC_HIGHLIGHTED: i32 = LAYER_PAGE_LIMITS + 1;
pub const LAYER_ZONE_START: i32 = LAYER_DRC_HIGHLIGHTED + 1;
pub const LAYER_ZONE_END: i32 = LAYER_ZONE_START + PCB_LAYER_ID_COUNT;
pub const LAYER_PAD_COPPER_START: i32 = LAYER_ZONE_END + 1;
pub const LAYER_PAD_COPPER_END: i32 = LAYER_PAD_COPPER_START + PCB_LAYER_ID_COUNT;
pub const LAYER_VIA_COPPER_START: i32 = LAYER_PAD_COPPER_END + 1;
pub const LAYER_VIA_COPPER_END: i32 = LAYER_VIA_COPPER_START + PCB_LAYER_ID_COUNT;
pub const LAYER_CLEARANCE_START: i32 = LAYER_VIA_COPPER_END + 1;
pub const LAYER_CLEARANCE_END: i32 = LAYER_CLEARANCE_START + PCB_LAYER_ID_COUNT;
pub const LAYER_BITMAP_START: i32 = LAYER_CLEARANCE_END + 1;
pub const LAYER_BITMAP_END: i32 = LAYER_BITMAP_START + PCB_LAYER_ID_COUNT;
pub const LAYER_POINT_START: i32 = LAYER_BITMAP_END + 1;
pub const LAYER_POINT_END: i32 = LAYER_POINT_START + PCB_LAYER_ID_COUNT;
pub const GAL_UI_LAYER_COUNT: i32 = 10;
pub const LAYER_UI_START: i32 = LAYER_POINT_END + 1;
pub const LAYER_UI_END: i32 = LAYER_UI_START + GAL_UI_LAYER_COUNT;
pub const GAL_LAYER_ID_END: i32 = LAYER_UI_END + 1;

// ---------------------------------------------------------------------------
// SCH_LAYER_ID (sequential from GAL_LAYER_ID_END)
// ---------------------------------------------------------------------------

pub const SCH_LAYER_ID_START: i32 = GAL_LAYER_ID_END;
pub const LAYER_WIRE: i32 = SCH_LAYER_ID_START;
pub const LAYER_BUS: i32 = SCH_LAYER_ID_START + 1;
pub const LAYER_JUNCTION: i32 = SCH_LAYER_ID_START + 2;
pub const LAYER_LOCLABEL: i32 = SCH_LAYER_ID_START + 3;
pub const LAYER_GLOBLABEL: i32 = SCH_LAYER_ID_START + 4;
pub const LAYER_HIERLABEL: i32 = SCH_LAYER_ID_START + 5;
pub const LAYER_PINNUM: i32 = SCH_LAYER_ID_START + 6;
pub const LAYER_PINNAM: i32 = SCH_LAYER_ID_START + 7;
pub const LAYER_REFERENCEPART: i32 = SCH_LAYER_ID_START + 8;
pub const LAYER_VALUEPART: i32 = SCH_LAYER_ID_START + 9;
pub const LAYER_FIELDS: i32 = SCH_LAYER_ID_START + 10;
pub const LAYER_INTERSHEET_REFS: i32 = SCH_LAYER_ID_START + 11;
pub const LAYER_NETCLASS_REFS: i32 = SCH_LAYER_ID_START + 12;
pub const LAYER_RULE_AREAS: i32 = SCH_LAYER_ID_START + 13;
pub const LAYER_DEVICE: i32 = SCH_LAYER_ID_START + 14;
pub const LAYER_NOTES: i32 = SCH_LAYER_ID_START + 15;
pub const LAYER_PRIVATE_NOTES: i32 = SCH_LAYER_ID_START + 16;
pub const LAYER_NOTES_BACKGROUND: i32 = SCH_LAYER_ID_START + 17;
pub const LAYER_PIN: i32 = SCH_LAYER_ID_START + 18;
pub const LAYER_SHEET: i32 = SCH_LAYER_ID_START + 19;
pub const LAYER_SHEETNAME: i32 = SCH_LAYER_ID_START + 20;
pub const LAYER_SHEETFILENAME: i32 = SCH_LAYER_ID_START + 21;
pub const LAYER_SHEETFIELDS: i32 = SCH_LAYER_ID_START + 22;
pub const LAYER_SHEETLABEL: i32 = SCH_LAYER_ID_START + 23;
pub const LAYER_NOCONNECT: i32 = SCH_LAYER_ID_START + 24;
pub const LAYER_DANGLING: i32 = SCH_LAYER_ID_START + 25;
pub const LAYER_DNP_MARKER: i32 = SCH_LAYER_ID_START + 26;
pub const LAYER_ERC_WARN: i32 = SCH_LAYER_ID_START + 27;
pub const LAYER_ERC_ERR: i32 = SCH_LAYER_ID_START + 28;
pub const LAYER_ERC_EXCLUSION: i32 = SCH_LAYER_ID_START + 29;
pub const LAYER_EXCLUDED_FROM_SIM: i32 = SCH_LAYER_ID_START + 30;
pub const LAYER_SHAPES_BACKGROUND: i32 = SCH_LAYER_ID_START + 31;
pub const LAYER_DEVICE_BACKGROUND: i32 = SCH_LAYER_ID_START + 32;
pub const LAYER_SHEET_BACKGROUND: i32 = SCH_LAYER_ID_START + 33;
pub const LAYER_SCHEMATIC_GRID: i32 = SCH_LAYER_ID_START + 34;
pub const LAYER_SCHEMATIC_GRID_AXES: i32 = SCH_LAYER_ID_START + 35;
pub const LAYER_SCHEMATIC_BACKGROUND: i32 = SCH_LAYER_ID_START + 36;
pub const LAYER_SCHEMATIC_CURSOR: i32 = SCH_LAYER_ID_START + 37;
pub const LAYER_HOVERED: i32 = SCH_LAYER_ID_START + 38;
pub const LAYER_BRIGHTENED: i32 = SCH_LAYER_ID_START + 39;
pub const LAYER_HIDDEN: i32 = SCH_LAYER_ID_START + 40;
pub const LAYER_NET_COLOR_HIGHLIGHT: i32 = SCH_LAYER_ID_START + 41;
pub const LAYER_DRAG_NET_COLLISION: i32 = SCH_LAYER_ID_START + 42;
pub const LAYER_SELECTION_SHADOWS: i32 = SCH_LAYER_ID_START + 43;
pub const LAYER_SCHEMATIC_DRAWINGSHEET: i32 = SCH_LAYER_ID_START + 44;
pub const LAYER_SCHEMATIC_PAGE_LIMITS: i32 = SCH_LAYER_ID_START + 45;
pub const LAYER_BUS_JUNCTION: i32 = SCH_LAYER_ID_START + 46;
pub const LAYER_SCHEMATIC_AUX_ITEMS: i32 = SCH_LAYER_ID_START + 47;
pub const LAYER_SCHEMATIC_ANCHOR: i32 = SCH_LAYER_ID_START + 48;
pub const LAYER_OP_VOLTAGES: i32 = SCH_LAYER_ID_START + 49;
pub const LAYER_OP_CURRENTS: i32 = SCH_LAYER_ID_START + 50;
pub const LAYER_GROUP: i32 = SCH_LAYER_ID_START + 51;
pub const SCH_LAYER_ID_END: i32 = LAYER_GROUP + 1;

// ---------------------------------------------------------------------------
// GERBVIEW_LAYER_ID
// ---------------------------------------------------------------------------

/// `GERBER_DRAWLAYERS_COUNT` = `PCB_LAYER_ID_COUNT`.
pub const GERBER_DRAWLAYERS_COUNT: i32 = PCB_LAYER_ID_COUNT;
pub const GERBVIEW_LAYER_ID_START: i32 = SCH_LAYER_ID_END;
pub const GERBVIEW_LAYER_ID_RESERVED: i32 =
    GERBVIEW_LAYER_ID_START + 2 * GERBER_DRAWLAYERS_COUNT;
pub const LAYER_DCODES: i32 = GERBVIEW_LAYER_ID_RESERVED + 1;
pub const LAYER_NEGATIVE_OBJECTS: i32 = LAYER_DCODES + 1;
pub const LAYER_GERBVIEW_GRID: i32 = LAYER_NEGATIVE_OBJECTS + 1;
pub const LAYER_GERBVIEW_AXES: i32 = LAYER_GERBVIEW_GRID + 1;
pub const LAYER_GERBVIEW_BACKGROUND: i32 = LAYER_GERBVIEW_AXES + 1;
pub const LAYER_GERBVIEW_DRAWINGSHEET: i32 = LAYER_GERBVIEW_BACKGROUND + 1;
pub const LAYER_GERBVIEW_PAGE_LIMITS: i32 = LAYER_GERBVIEW_DRAWINGSHEET + 1;
pub const GERBVIEW_LAYER_ID_END: i32 = LAYER_GERBVIEW_PAGE_LIMITS + 1;

// ---------------------------------------------------------------------------
// LAYER_3D_ID
// ---------------------------------------------------------------------------

pub const LAYER_3D_START: i32 = GERBVIEW_LAYER_ID_END;
pub const LAYER_3D_BACKGROUND_BOTTOM: i32 = LAYER_3D_START + 1;
pub const LAYER_3D_BACKGROUND_TOP: i32 = LAYER_3D_START + 2;
pub const LAYER_3D_BOARD: i32 = LAYER_3D_START + 3;
pub const LAYER_3D_COPPER_TOP: i32 = LAYER_3D_START + 4;
pub const LAYER_3D_COPPER_BOTTOM: i32 = LAYER_3D_START + 5;
pub const LAYER_3D_SILKSCREEN_BOTTOM: i32 = LAYER_3D_START + 6;
pub const LAYER_3D_SILKSCREEN_TOP: i32 = LAYER_3D_START + 7;
pub const LAYER_3D_SOLDERMASK_BOTTOM: i32 = LAYER_3D_START + 8;
pub const LAYER_3D_SOLDERMASK_TOP: i32 = LAYER_3D_START + 9;
pub const LAYER_3D_SOLDERPASTE: i32 = LAYER_3D_START + 10;
pub const LAYER_3D_ADHESIVE: i32 = LAYER_3D_START + 11;
pub const LAYER_3D_USER_COMMENTS: i32 = LAYER_3D_START + 12;
pub const LAYER_3D_USER_DRAWINGS: i32 = LAYER_3D_START + 13;
pub const LAYER_3D_USER_ECO1: i32 = LAYER_3D_START + 14;
pub const LAYER_3D_USER_ECO2: i32 = LAYER_3D_START + 15;
pub const LAYER_3D_USER_1: i32 = LAYER_3D_START + 16;
pub const LAYER_3D_USER_45: i32 = LAYER_3D_USER_1 + 44;

/// `LAYER_3D_USER_N` for N in 1..=45 (sequential, unlike the PCB `User_N` ids).
pub const fn layer_3d_user(n: i32) -> i32 {
    LAYER_3D_USER_1 + (n - 1)
}

/// Resolve a C++ layer-ID identifier (as spelled in `include/layer_ids.h` /
/// `common/settings/builtin_color_themes.h`) to its numeric value.  Used by the
/// oracle tests that scrape the C++ sources, so the mapping lives next to the
/// constants to keep them in lockstep.
pub fn layer_id_by_cpp_name(name: &str) -> Option<i32> {
    // Generated families first: InN_Cu, User_N, LAYER_3D_USER_N.
    if let Some(rest) = name.strip_prefix("LAYER_3D_USER_") {
        if let Ok(n) = rest.parse::<i32>() {
            if (1..=45).contains(&n) {
                return Some(layer_3d_user(n));
            }
        }
    }

    if let Some(rest) = name.strip_prefix("In").and_then(|r| r.strip_suffix("_Cu")) {
        if let Ok(n) = rest.parse::<i32>() {
            if (1..=30).contains(&n) {
                return Some(in_cu(n));
            }
        }
    }

    if let Some(rest) = name.strip_prefix("User_") {
        if let Ok(n) = rest.parse::<i32>() {
            if (1..=45).contains(&n) {
                return Some(user_layer(n));
            }
        }
    }

    Some(match name {
        "F_Cu" => F_CU,
        "B_Cu" => B_CU,
        "F_Mask" => F_MASK,
        "B_Mask" => B_MASK,
        "F_SilkS" => F_SILKS,
        "B_SilkS" => B_SILKS,
        "F_Adhes" => F_ADHES,
        "B_Adhes" => B_ADHES,
        "F_Paste" => F_PASTE,
        "B_Paste" => B_PASTE,
        "Dwgs_User" => DWGS_USER,
        "Cmts_User" => CMTS_USER,
        "Eco1_User" => ECO1_USER,
        "Eco2_User" => ECO2_USER,
        "Edge_Cuts" => EDGE_CUTS,
        "Margin" => MARGIN,
        "B_CrtYd" => B_CRTYD,
        "F_CrtYd" => F_CRTYD,
        "B_Fab" => B_FAB,
        "F_Fab" => F_FAB,
        "Rescue" => RESCUE,
        "NETNAMES_LAYER_ID_START" => NETNAMES_LAYER_ID_START,
        "LAYER_PAD_FR_NETNAMES" => LAYER_PAD_FR_NETNAMES,
        "LAYER_PAD_BK_NETNAMES" => LAYER_PAD_BK_NETNAMES,
        "LAYER_PAD_NETNAMES" => LAYER_PAD_NETNAMES,
        "LAYER_VIA_NETNAMES" => LAYER_VIA_NETNAMES,
        "GAL_LAYER_ID_START" => GAL_LAYER_ID_START,
        "LAYER_VIAS" => LAYER_VIAS,
        "LAYER_NON_PLATEDHOLES" => LAYER_NON_PLATEDHOLES,
        "LAYER_FP_TEXT" => LAYER_FP_TEXT,
        "LAYER_ANCHOR" => LAYER_ANCHOR,
        "LAYER_RATSNEST" => LAYER_RATSNEST,
        "LAYER_GRID" => LAYER_GRID,
        "LAYER_GRID_AXES" => LAYER_GRID_AXES,
        "LAYER_FOOTPRINTS_FR" => LAYER_FOOTPRINTS_FR,
        "LAYER_FOOTPRINTS_BK" => LAYER_FOOTPRINTS_BK,
        "LAYER_FP_VALUES" => LAYER_FP_VALUES,
        "LAYER_FP_REFERENCES" => LAYER_FP_REFERENCES,
        "LAYER_TRACKS" => LAYER_TRACKS,
        "LAYER_PAD_PLATEDHOLES" => LAYER_PAD_PLATEDHOLES,
        "LAYER_VIA_HOLES" => LAYER_VIA_HOLES,
        "LAYER_DRC_ERROR" => LAYER_DRC_ERROR,
        "LAYER_DRAWINGSHEET" => LAYER_DRAWINGSHEET,
        "LAYER_GP_OVERLAY" => LAYER_GP_OVERLAY,
        "LAYER_SELECT_OVERLAY" => LAYER_SELECT_OVERLAY,
        "LAYER_PCB_BACKGROUND" => LAYER_PCB_BACKGROUND,
        "LAYER_CURSOR" => LAYER_CURSOR,
        "LAYER_AUX_ITEMS" => LAYER_AUX_ITEMS,
        "LAYER_DRAW_BITMAPS" => LAYER_DRAW_BITMAPS,
        "LAYER_PADS" => LAYER_PADS,
        "LAYER_ZONES" => LAYER_ZONES,
        "LAYER_PAD_HOLEWALLS" => LAYER_PAD_HOLEWALLS,
        "LAYER_VIA_HOLEWALLS" => LAYER_VIA_HOLEWALLS,
        "LAYER_DRC_WARNING" => LAYER_DRC_WARNING,
        "LAYER_DRC_EXCLUSION" => LAYER_DRC_EXCLUSION,
        "LAYER_MARKER_SHADOWS" => LAYER_MARKER_SHADOWS,
        "LAYER_LOCKED_ITEM_SHADOW" => LAYER_LOCKED_ITEM_SHADOW,
        "LAYER_CONFLICTS_SHADOW" => LAYER_CONFLICTS_SHADOW,
        "LAYER_FILLED_SHAPES" => LAYER_FILLED_SHAPES,
        "LAYER_DRC_SHAPES" => LAYER_DRC_SHAPES,
        "LAYER_BOARD_OUTLINE_AREA" => LAYER_BOARD_OUTLINE_AREA,
        "LAYER_POINTS" => LAYER_POINTS,
        "LAYER_PAGE_LIMITS" => LAYER_PAGE_LIMITS,
        "LAYER_DRC_HIGHLIGHTED" => LAYER_DRC_HIGHLIGHTED,
        "LAYER_WIRE" => LAYER_WIRE,
        "LAYER_BUS" => LAYER_BUS,
        "LAYER_JUNCTION" => LAYER_JUNCTION,
        "LAYER_LOCLABEL" => LAYER_LOCLABEL,
        "LAYER_GLOBLABEL" => LAYER_GLOBLABEL,
        "LAYER_HIERLABEL" => LAYER_HIERLABEL,
        "LAYER_PINNUM" => LAYER_PINNUM,
        "LAYER_PINNAM" => LAYER_PINNAM,
        "LAYER_REFERENCEPART" => LAYER_REFERENCEPART,
        "LAYER_VALUEPART" => LAYER_VALUEPART,
        "LAYER_FIELDS" => LAYER_FIELDS,
        "LAYER_INTERSHEET_REFS" => LAYER_INTERSHEET_REFS,
        "LAYER_NETCLASS_REFS" => LAYER_NETCLASS_REFS,
        "LAYER_RULE_AREAS" => LAYER_RULE_AREAS,
        "LAYER_DEVICE" => LAYER_DEVICE,
        "LAYER_NOTES" => LAYER_NOTES,
        "LAYER_PRIVATE_NOTES" => LAYER_PRIVATE_NOTES,
        "LAYER_NOTES_BACKGROUND" => LAYER_NOTES_BACKGROUND,
        "LAYER_PIN" => LAYER_PIN,
        "LAYER_SHEET" => LAYER_SHEET,
        "LAYER_SHEETNAME" => LAYER_SHEETNAME,
        "LAYER_SHEETFILENAME" => LAYER_SHEETFILENAME,
        "LAYER_SHEETFIELDS" => LAYER_SHEETFIELDS,
        "LAYER_SHEETLABEL" => LAYER_SHEETLABEL,
        "LAYER_NOCONNECT" => LAYER_NOCONNECT,
        "LAYER_DANGLING" => LAYER_DANGLING,
        "LAYER_DNP_MARKER" => LAYER_DNP_MARKER,
        "LAYER_ERC_WARN" => LAYER_ERC_WARN,
        "LAYER_ERC_ERR" => LAYER_ERC_ERR,
        "LAYER_ERC_EXCLUSION" => LAYER_ERC_EXCLUSION,
        "LAYER_EXCLUDED_FROM_SIM" => LAYER_EXCLUDED_FROM_SIM,
        "LAYER_SHAPES_BACKGROUND" => LAYER_SHAPES_BACKGROUND,
        "LAYER_DEVICE_BACKGROUND" => LAYER_DEVICE_BACKGROUND,
        "LAYER_SHEET_BACKGROUND" => LAYER_SHEET_BACKGROUND,
        "LAYER_SCHEMATIC_GRID" => LAYER_SCHEMATIC_GRID,
        "LAYER_SCHEMATIC_GRID_AXES" => LAYER_SCHEMATIC_GRID_AXES,
        "LAYER_SCHEMATIC_BACKGROUND" => LAYER_SCHEMATIC_BACKGROUND,
        "LAYER_SCHEMATIC_CURSOR" => LAYER_SCHEMATIC_CURSOR,
        "LAYER_HOVERED" => LAYER_HOVERED,
        "LAYER_BRIGHTENED" => LAYER_BRIGHTENED,
        "LAYER_HIDDEN" => LAYER_HIDDEN,
        "LAYER_NET_COLOR_HIGHLIGHT" => LAYER_NET_COLOR_HIGHLIGHT,
        "LAYER_DRAG_NET_COLLISION" => LAYER_DRAG_NET_COLLISION,
        "LAYER_SELECTION_SHADOWS" => LAYER_SELECTION_SHADOWS,
        "LAYER_SCHEMATIC_DRAWINGSHEET" => LAYER_SCHEMATIC_DRAWINGSHEET,
        "LAYER_SCHEMATIC_PAGE_LIMITS" => LAYER_SCHEMATIC_PAGE_LIMITS,
        "LAYER_BUS_JUNCTION" => LAYER_BUS_JUNCTION,
        "LAYER_SCHEMATIC_AUX_ITEMS" => LAYER_SCHEMATIC_AUX_ITEMS,
        "LAYER_SCHEMATIC_ANCHOR" => LAYER_SCHEMATIC_ANCHOR,
        "LAYER_OP_VOLTAGES" => LAYER_OP_VOLTAGES,
        "LAYER_OP_CURRENTS" => LAYER_OP_CURRENTS,
        "LAYER_GROUP" => LAYER_GROUP,
        "GERBVIEW_LAYER_ID_START" => GERBVIEW_LAYER_ID_START,
        "LAYER_DCODES" => LAYER_DCODES,
        "LAYER_NEGATIVE_OBJECTS" => LAYER_NEGATIVE_OBJECTS,
        "LAYER_GERBVIEW_GRID" => LAYER_GERBVIEW_GRID,
        "LAYER_GERBVIEW_AXES" => LAYER_GERBVIEW_AXES,
        "LAYER_GERBVIEW_BACKGROUND" => LAYER_GERBVIEW_BACKGROUND,
        "LAYER_GERBVIEW_DRAWINGSHEET" => LAYER_GERBVIEW_DRAWINGSHEET,
        "LAYER_GERBVIEW_PAGE_LIMITS" => LAYER_GERBVIEW_PAGE_LIMITS,
        "LAYER_3D_BACKGROUND_BOTTOM" => LAYER_3D_BACKGROUND_BOTTOM,
        "LAYER_3D_BACKGROUND_TOP" => LAYER_3D_BACKGROUND_TOP,
        "LAYER_3D_BOARD" => LAYER_3D_BOARD,
        "LAYER_3D_COPPER_TOP" => LAYER_3D_COPPER_TOP,
        "LAYER_3D_COPPER_BOTTOM" => LAYER_3D_COPPER_BOTTOM,
        "LAYER_3D_SILKSCREEN_BOTTOM" => LAYER_3D_SILKSCREEN_BOTTOM,
        "LAYER_3D_SILKSCREEN_TOP" => LAYER_3D_SILKSCREEN_TOP,
        "LAYER_3D_SOLDERMASK_BOTTOM" => LAYER_3D_SOLDERMASK_BOTTOM,
        "LAYER_3D_SOLDERMASK_TOP" => LAYER_3D_SOLDERMASK_TOP,
        "LAYER_3D_SOLDERPASTE" => LAYER_3D_SOLDERPASTE,
        "LAYER_3D_ADHESIVE" => LAYER_3D_ADHESIVE,
        "LAYER_3D_USER_COMMENTS" => LAYER_3D_USER_COMMENTS,
        "LAYER_3D_USER_DRAWINGS" => LAYER_3D_USER_DRAWINGS,
        "LAYER_3D_USER_ECO1" => LAYER_3D_USER_ECO1,
        "LAYER_3D_USER_ECO2" => LAYER_3D_USER_ECO2,
        _ => return None,
    })
}

/// Port of `BoardLayerFromLegacyId` (`common/layer_id.cpp`): map a pre-v9 board layer
/// number to the v9 `PCB_LAYER_ID` numbering.
pub fn board_layer_from_legacy_id(legacy_id: i32) -> i32 {
    match legacy_id {
        0 => F_CU,
        31 => B_CU,
        id if id < 0 => {
            // magic_enum::enum_cast<PCB_LAYER_ID>: only -1 / -2 are valid enumerators.
            if id == UNDEFINED_LAYER || id == UNSELECTED_LAYER {
                id
            } else {
                UNDEFINED_LAYER
            }
        }
        id if id < 31 => IN1_CU + (id - 1) * 2,
        32 => 11, // B_Adhes
        33 => 9,  // F_Adhes
        34 => 15, // B_Paste
        35 => 13, // F_Paste
        36 => 7,  // B_SilkS
        37 => 5,  // F_SilkS
        38 => 3,  // B_Mask
        39 => 1,  // F_Mask
        40 => 17, // Dwgs_User
        41 => 19, // Cmts_User
        42 => 21, // Eco1_User
        43 => 23, // Eco2_User
        44 => 25, // Edge_Cuts
        45 => 27, // Margin
        46 => 29, // B_CrtYd
        47 => 31, // F_CrtYd
        48 => 33, // B_Fab
        49 => 35, // F_Fab
        50 => 39, // User_1
        51 => 41, // User_2
        52 => 43, // User_3
        53 => 45, // User_4
        54 => 47, // User_5
        55 => 49, // User_6
        56 => 51, // User_7
        57 => 53, // User_8
        58 => 55, // User_9
        59 => 37, // Rescue
        _ => UNDEFINED_LAYER,
    }
}

/// `VisibilityLayerFromRenderLayer` + `VisibilityLayerToString`, expressed as
/// GAL-layer offset from `GAL_LAYER_ID_START` → lowercase `VISIBILITY_LAYER` name.
/// Offsets without a visibility layer return `None` (and are dropped by the
/// migration, as in C++).
pub fn visibility_layer_name_from_render_offset(offset: i32) -> Option<&'static str> {
    Some(match offset {
        19 => "tracks",               // LAYER_TRACKS
        0 => "vias",                  // LAYER_VIAS
        32 => "pads",                 // LAYER_PADS
        33 => "zones",                // LAYER_ZONES
        41 => "shapes",               // LAYER_FILLED_SHAPES
        30 => "bitmaps",              // LAYER_DRAW_BITMAPS
        15 => "footprints_front",     // LAYER_FOOTPRINTS_FR
        16 => "footprints_back",      // LAYER_FOOTPRINTS_BK
        17 => "footprint_values",     // LAYER_FP_VALUES
        18 => "footprint_references", // LAYER_FP_REFERENCES
        6 => "footprint_text",        // LAYER_FP_TEXT
        8 => "footprint_anchors",     // LAYER_ANCHOR
        45 => "ly_points",            // LAYER_POINTS
        11 => "ratsnest",             // LAYER_RATSNEST
        36 => "drc_warnings",         // LAYER_DRC_WARNING
        23 => "drc_errors",           // LAYER_DRC_ERROR
        37 => "drc_exclusions",       // LAYER_DRC_EXCLUSION
        39 => "locked_item_shadows",  // LAYER_LOCKED_ITEM_SHADOW
        40 => "conflict_shadows",     // LAYER_CONFLICTS_SHADOW
        44 => "board_outline_area",   // LAYER_BOARD_OUTLINE_AREA
        24 => "drawing_sheet",        // LAYER_DRAWINGSHEET
        12 => "grid",                 // LAYER_GRID
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Absolute values computed by hand from include/layer_ids.h enum arithmetic;
    // this is a tripwire in case the chained definitions above are edited.
    #[test]
    fn layer_id_absolute_values() {
        assert_eq!(NETNAMES_LAYER_ID_END, 261);
        assert_eq!(GAL_LAYER_ID_START, 261);
        assert_eq!(LAYER_ANCHOR, 269);
        assert_eq!(LAYER_PCB_BACKGROUND, 288);
        assert_eq!(LAYER_POINTS, 306);
        assert_eq!(LAYER_PAGE_LIMITS, 309);
        assert_eq!(LAYER_DRC_HIGHLIGHTED, 310);
        assert_eq!(GAL_LAYER_ID_END, 1096);
        assert_eq!(LAYER_WIRE, 1096);
        assert_eq!(SCH_LAYER_ID_END, 1148);
        assert_eq!(GERBVIEW_LAYER_ID_START, 1148);
        assert_eq!(LAYER_DCODES, 1405);
        assert_eq!(GERBVIEW_LAYER_ID_END, 1412);
        assert_eq!(LAYER_3D_BACKGROUND_BOTTOM, 1413);
        assert_eq!(LAYER_3D_USER_1, 1428);
        assert_eq!(LAYER_3D_USER_45, 1472);

        // GAL offsets must agree with the visibility-name table above.
        assert_eq!(LAYER_TRACKS - GAL_LAYER_ID_START, 19);
        assert_eq!(
            visibility_layer_name_from_render_offset(LAYER_POINTS - GAL_LAYER_ID_START),
            Some("ly_points")
        );

        assert_eq!(in_cu(30), 62);
        assert_eq!(user_layer(45), 127);
        assert!(is_copper_layer(F_CU) && is_copper_layer(62) && is_copper_layer(126));
        assert!(!is_copper_layer(F_MASK) && !is_copper_layer(128) && !is_copper_layer(-2));
    }

    #[test]
    fn legacy_layer_mapping() {
        assert_eq!(board_layer_from_legacy_id(0), 0); // F_Cu
        assert_eq!(board_layer_from_legacy_id(31), 2); // B_Cu
        assert_eq!(board_layer_from_legacy_id(1), 4); // In1_Cu
        assert_eq!(board_layer_from_legacy_id(30), 62); // In30_Cu
        assert_eq!(board_layer_from_legacy_id(44), 25); // Edge_Cuts
        assert_eq!(board_layer_from_legacy_id(-2), -2); // UNSELECTED_LAYER
        assert_eq!(board_layer_from_legacy_id(-5), -1); // UNDEFINED_LAYER
        assert_eq!(board_layer_from_legacy_id(99), -1);
    }
}
