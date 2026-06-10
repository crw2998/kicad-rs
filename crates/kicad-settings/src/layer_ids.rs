//! Port of the small subset of `common/layer_id.cpp` (`BoardLayerFromLegacyId`) and
//! `common/settings/layer_settings_utils.cpp` (GAL render-layer ↔ visibility-layer
//! name mapping) needed by the PROJECT_FILE schema migrations.

/// v9 `PCB_LAYER_ID` values used by `BoardLayerFromLegacyId` (see
/// `include/layer_ids.h`).
pub const UNDEFINED_LAYER: i32 = -1;
pub const UNSELECTED_LAYER: i32 = -2;
pub const F_CU: i32 = 0;
pub const B_CU: i32 = 2;
pub const IN1_CU: i32 = 4;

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
