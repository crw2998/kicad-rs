//! GAL layer ids, predicates and the canonical z-order table.
//!
//! Sources (C++ = KiCad master at `/root/workspace/kicad`, 02d3e8e6):
//! - `include/layer_ids.h` — the `GAL_LAYER_ID` enum (the color-bearing
//!   subset already lives in `kicad_settings::layer_ids`; the handful of
//!   painter-only enumerators are defined here) and the layer predicates.
//! - `pcbnew/pcb_draw_panel_gal.cpp:66-160` — `GAL_LAYER_ORDER[]`, ported
//!   verbatim as data by [`gal_layer_order`] and locked by a scrape-diff
//!   test against the C++ source text (`tests/layer_order_scrape.rs`).
//!
//! NOTE(kicad parity): the *numeric* GAL layer values follow master, not the
//! 9.0.2 oracle (9.0.2 has `LAYER_VIA_BBLIND` where master has
//! `LAYER_VIA_BLIND`/`LAYER_VIA_BURIED`, and lacks the POINTS/DRC_HIGHLIGHTED
//! blocks, shifting every later value). The ids are internal — nothing in the
//! board file or theme JSON stores them numerically — so consistency with
//! `kicad-settings` (which ports master) is what matters. Behavioral
//! master-vs-9.0.2 differences are handled at the use sites.

pub use kicad_settings::layer_ids::{
    B_ADHES, B_CRTYD, B_CU, B_FAB, B_MASK, B_PASTE, B_SILKS, CMTS_USER, DWGS_USER, ECO1_USER,
    ECO2_USER, EDGE_CUTS, F_ADHES, F_CRTYD, F_CU, F_FAB, F_MASK, F_PASTE, F_SILKS,
    GAL_LAYER_ID_START, GAL_LAYER_ID_END, LAYER_ANCHOR, LAYER_AUX_ITEMS, LAYER_BITMAP_END,
    LAYER_BITMAP_START, LAYER_BOARD_OUTLINE_AREA, LAYER_CLEARANCE_END, LAYER_CLEARANCE_START,
    LAYER_CONFLICTS_SHADOW, LAYER_CURSOR, LAYER_DRAWINGSHEET, LAYER_DRAW_BITMAPS,
    LAYER_DRC_ERROR, LAYER_DRC_EXCLUSION, LAYER_DRC_HIGHLIGHTED, LAYER_DRC_SHAPES,
    LAYER_DRC_WARNING, LAYER_FILLED_SHAPES, LAYER_FOOTPRINTS_BK, LAYER_FOOTPRINTS_FR,
    LAYER_FP_REFERENCES, LAYER_FP_TEXT, LAYER_FP_VALUES, LAYER_GP_OVERLAY, LAYER_GRID,
    LAYER_GRID_AXES, LAYER_LOCKED_ITEM_SHADOW, LAYER_MARKER_SHADOWS, LAYER_NON_PLATEDHOLES,
    LAYER_PADS, LAYER_PAD_BK_NETNAMES, LAYER_PAD_COPPER_END, LAYER_PAD_COPPER_START,
    LAYER_PAD_FR_NETNAMES, LAYER_PAD_HOLEWALLS, LAYER_PAD_NETNAMES, LAYER_PAD_PLATEDHOLES,
    LAYER_PAGE_LIMITS, LAYER_PCB_BACKGROUND, LAYER_POINTS, LAYER_POINT_END, LAYER_POINT_START,
    LAYER_RATSNEST, LAYER_SELECT_OVERLAY, LAYER_TRACKS, LAYER_UI_END, LAYER_UI_START,
    LAYER_VIAS, LAYER_VIA_COPPER_END, LAYER_VIA_COPPER_START, LAYER_VIA_HOLES,
    LAYER_VIA_HOLEWALLS, LAYER_VIA_NETNAMES, LAYER_ZONES, LAYER_ZONE_END, LAYER_ZONE_START,
    MARGIN, NETNAMES_LAYER_ID_END, NETNAMES_LAYER_ID_START, PCB_LAYER_ID_COUNT, RESCUE,
    UNDEFINED_LAYER, USER_1, in_cu, is_copper_layer, user_layer,
};

// GAL_LAYER_ID enumerators absent from kicad-settings (not color-bearing).
// include/layer_ids.h (master):
/// `LAYER_VIA_MICROVIA`
pub const LAYER_VIA_MICROVIA: i32 = GAL_LAYER_ID_START + 1;
/// `LAYER_VIA_BLIND` (9.0.2: half of `LAYER_VIA_BBLIND`)
pub const LAYER_VIA_BLIND: i32 = GAL_LAYER_ID_START + 2;
/// `LAYER_VIA_BURIED` (9.0.2: half of `LAYER_VIA_BBLIND`)
pub const LAYER_VIA_BURIED: i32 = GAL_LAYER_ID_START + 3;
/// `LAYER_VIA_THROUGH`
pub const LAYER_VIA_THROUGH: i32 = GAL_LAYER_ID_START + 4;

// ---------------------------------------------------------------------
// Virtual-layer macros (include/layer_ids.h)
// ---------------------------------------------------------------------

/// `NETNAMES_LAYER_INDEX( layer )`
pub const fn netnames_layer_index(layer: i32) -> i32 {
    NETNAMES_LAYER_ID_START + layer
}

/// `ZONE_LAYER_FOR( boardLayer )`
pub const fn zone_layer_for(board_layer: i32) -> i32 {
    LAYER_ZONE_START + board_layer
}

/// `PAD_COPPER_LAYER_FOR( boardLayer )`
pub const fn pad_copper_layer_for(board_layer: i32) -> i32 {
    LAYER_PAD_COPPER_START + board_layer
}

/// `VIA_COPPER_LAYER_FOR( boardLayer )`
pub const fn via_copper_layer_for(board_layer: i32) -> i32 {
    LAYER_VIA_COPPER_START + board_layer
}

/// `CLEARANCE_LAYER_FOR( boardLayer )`
pub const fn clearance_layer_for(board_layer: i32) -> i32 {
    LAYER_CLEARANCE_START + board_layer
}

/// `BITMAP_LAYER_FOR( boardLayer )`
pub const fn bitmap_layer_for(board_layer: i32) -> i32 {
    LAYER_BITMAP_START + board_layer
}

/// `POINT_LAYER_FOR( boardLayer )`
pub const fn point_layer_for(board_layer: i32) -> i32 {
    LAYER_POINT_START + board_layer
}

// ---------------------------------------------------------------------
// Predicates (include/layer_ids.h)
// ---------------------------------------------------------------------

/// `IsPcbLayer( int )`
pub const fn is_pcb_layer(layer: i32) -> bool {
    layer >= F_CU && layer < PCB_LAYER_ID_COUNT
}

/// `IsNonCopperLayer( int )` — note the C++ `<=` (includes the count
/// sentinel), ported as-is.
pub const fn is_non_copper_layer(layer: i32) -> bool {
    (layer & 1) != 0 && layer <= PCB_LAYER_ID_COUNT
}

/// `IsExternalCopperLayer( int )`
pub const fn is_external_copper_layer(layer: i32) -> bool {
    layer == F_CU || layer == B_CU
}

/// `IsViaPadLayer( int )`
pub const fn is_via_pad_layer(layer: i32) -> bool {
    layer == LAYER_VIA_THROUGH
        || layer == LAYER_VIA_MICROVIA
        || layer == LAYER_VIA_BLIND
        || layer == LAYER_VIA_BURIED
}

/// `IsSolderMaskLayer( int )`
pub const fn is_solder_mask_layer(layer: i32) -> bool {
    layer == F_MASK || layer == B_MASK
}

/// `IsHoleLayer( int )`
pub const fn is_hole_layer(layer: i32) -> bool {
    layer == LAYER_VIA_HOLES
        || layer == LAYER_VIA_HOLEWALLS
        || layer == LAYER_PAD_PLATEDHOLES
        || layer == LAYER_PAD_HOLEWALLS
        || layer == LAYER_NON_PLATEDHOLES
}

/// `IsNetnameLayer( int )`
pub const fn is_netname_layer(layer: i32) -> bool {
    layer >= netnames_layer_index(F_CU) && layer < NETNAMES_LAYER_ID_END
}

/// `IsZoneFillLayer( int )` — note the C++ inclusive upper bound.
pub const fn is_zone_fill_layer(layer: i32) -> bool {
    layer >= LAYER_ZONE_START && layer <= LAYER_ZONE_END
}

/// `IsPadCopperLayer( int )`
pub const fn is_pad_copper_layer(layer: i32) -> bool {
    layer >= LAYER_PAD_COPPER_START && layer <= LAYER_PAD_COPPER_END
}

/// `IsViaCopperLayer( int )`
pub const fn is_via_copper_layer(layer: i32) -> bool {
    layer >= LAYER_VIA_COPPER_START && layer <= LAYER_VIA_COPPER_END
}

/// `IsClearanceLayer( int )`
pub const fn is_clearance_layer(layer: i32) -> bool {
    layer >= LAYER_CLEARANCE_START && layer <= LAYER_CLEARANCE_END
}

/// `IsPointsLayer( int )` (master only)
pub const fn is_points_layer(layer: i32) -> bool {
    layer >= LAYER_POINT_START && layer <= LAYER_POINT_END
}

/// `GetNetnameLayer( int )`
pub const fn get_netname_layer(layer: i32) -> i32 {
    if is_copper_layer(layer) || is_via_pad_layer(layer) {
        netnames_layer_index(layer)
    } else {
        CMTS_USER
    }
}

/// `IsFrontLayer( PCB_LAYER_ID )` (layer_ids.h) — the front board layers.
pub const fn is_front_layer(layer: i32) -> bool {
    matches!(layer, F_CU | F_MASK | F_SILKS | F_ADHES | F_PASTE | F_CRTYD | F_FAB)
}

/// `IsBackLayer( PCB_LAYER_ID )`
pub const fn is_back_layer(layer: i32) -> bool {
    matches!(layer, B_CU | B_MASK | B_SILKS | B_ADHES | B_PASTE | B_CRTYD | B_FAB)
}

// ---------------------------------------------------------------------
// GAL_LAYER_ORDER (pcbnew/pcb_draw_panel_gal.cpp:66-160, master) — layers
// are ordered from front (top) to back (bottom).
// ---------------------------------------------------------------------

/// The canonical z-order table `GAL_LAYER_ORDER[]`, front to back.
///
/// Ported entry-for-entry; the per-copper-layer runs are generated with
/// loops but the resulting sequence is identical to the C++ initializer
/// (locked by the scrape-diff test).
pub fn gal_layer_order() -> Vec<i32> {
    let mut o: Vec<i32> = Vec::with_capacity(512);

    for i in (0..=9).rev() {
        o.push(LAYER_UI_START + i);
    }

    o.extend([LAYER_GP_OVERLAY, LAYER_SELECT_OVERLAY, LAYER_CONFLICTS_SHADOW]);

    o.extend([
        LAYER_DRC_HIGHLIGHTED,
        LAYER_DRC_ERROR,
        LAYER_DRC_WARNING,
        LAYER_DRC_EXCLUSION,
        LAYER_MARKER_SHADOWS,
        LAYER_DRC_SHAPES,
        LAYER_PAD_NETNAMES,
        LAYER_VIA_NETNAMES,
    ]);

    // Non-copper documentation layers: layer, zone layer, point layer.
    for l in [DWGS_USER, CMTS_USER, ECO1_USER, ECO2_USER, EDGE_CUTS, MARGIN] {
        o.extend([l, zone_layer_for(l), point_layer_for(l)]);
    }

    for n in 1..=45 {
        let l = user_layer(n);
        o.extend([l, zone_layer_for(l), point_layer_for(l)]);
    }

    o.push(point_layer_for(F_CU));

    o.extend([LAYER_FP_TEXT, LAYER_FP_REFERENCES, LAYER_FP_VALUES]);

    o.extend([
        LAYER_RATSNEST,
        LAYER_ANCHOR,
        LAYER_POINTS,
        LAYER_LOCKED_ITEM_SHADOW,
        LAYER_VIA_HOLES,
        LAYER_VIA_HOLEWALLS,
        LAYER_PAD_PLATEDHOLES,
        LAYER_PAD_HOLEWALLS,
        LAYER_NON_PLATEDHOLES,
        LAYER_VIA_THROUGH,
        LAYER_VIA_BLIND,
        LAYER_VIA_BURIED,
        LAYER_VIA_MICROVIA,
    ]);

    o.extend([
        LAYER_PAD_FR_NETNAMES,
        netnames_layer_index(F_CU),
        pad_copper_layer_for(F_CU),
        via_copper_layer_for(F_CU),
        clearance_layer_for(F_CU),
        // POINT_LAYER_FOR( F_Cu ) is commented out in the C++ table.
    ]);

    for l in [F_CU, F_MASK, F_SILKS, F_PASTE, F_ADHES, F_CRTYD, F_FAB] {
        o.extend([l, zone_layer_for(l)]);
    }

    for n in 1..=30 {
        let l = in_cu(n);
        o.extend([
            netnames_layer_index(l),
            pad_copper_layer_for(l),
            via_copper_layer_for(l),
            clearance_layer_for(l),
            point_layer_for(l),
            l,
            zone_layer_for(l),
        ]);
    }

    o.extend([
        LAYER_PAD_BK_NETNAMES,
        netnames_layer_index(B_CU),
        pad_copper_layer_for(B_CU),
        via_copper_layer_for(B_CU),
        clearance_layer_for(B_CU),
        point_layer_for(B_CU),
    ]);

    for l in [B_CU, B_MASK, B_SILKS, B_PASTE, B_ADHES, B_CRTYD, B_FAB] {
        o.extend([l, zone_layer_for(l)]);
    }

    for l in [DWGS_USER, CMTS_USER, ECO1_USER, ECO2_USER, EDGE_CUTS, MARGIN] {
        o.push(bitmap_layer_for(l));
    }

    for n in 1..=45 {
        o.push(bitmap_layer_for(user_layer(n)));
    }

    for l in [F_CU, F_MASK, F_SILKS, F_PASTE, F_ADHES, F_CRTYD, F_FAB] {
        o.push(bitmap_layer_for(l));
    }

    for n in 1..=30 {
        o.push(bitmap_layer_for(in_cu(n)));
    }

    for l in [B_CU, B_MASK, B_SILKS, B_PASTE, B_ADHES, B_CRTYD, B_FAB] {
        o.push(bitmap_layer_for(l));
    }

    o.push(LAYER_BOARD_OUTLINE_AREA);
    o.push(LAYER_DRAWINGSHEET);

    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn via_layer_values() {
        // master enum: MICROVIA +1, BLIND +2, BURIED +3, THROUGH +4
        assert_eq!(LAYER_VIA_MICROVIA, GAL_LAYER_ID_START + 1);
        assert_eq!(LAYER_VIA_THROUGH, GAL_LAYER_ID_START + 4);
        assert_eq!(LAYER_NON_PLATEDHOLES, GAL_LAYER_ID_START + 5);
    }

    #[test]
    fn netname_layer_mapping() {
        assert_eq!(get_netname_layer(F_CU), NETNAMES_LAYER_ID_START);
        assert_eq!(get_netname_layer(B_CU), NETNAMES_LAYER_ID_START + 2);
        assert_eq!(get_netname_layer(F_SILKS), CMTS_USER);
        assert!(is_netname_layer(netnames_layer_index(F_CU)));
        assert!(!is_netname_layer(NETNAMES_LAYER_ID_END));
    }

    #[test]
    fn order_has_no_duplicates() {
        let order = gal_layer_order();
        let mut seen = std::collections::BTreeSet::new();
        for l in &order {
            assert!(seen.insert(*l), "duplicate layer {l} in GAL_LAYER_ORDER");
        }
    }
}
