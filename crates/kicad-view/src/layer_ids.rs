//! The subset of `include/layer_ids.h` that the VIEW / render-settings code
//! references.
//!
//! Only constants actually used by the ported code are transcribed; the full
//! GAL layer table is the `kicad-pcb-painter` crate's job. Every numeric
//! value below was computed by evaluating the C++ enum chain of
//! `include/layer_ids.h` (PCB → NETNAMES → GAL → SCH → GERBVIEW → 3D) and
//! spot-checked against the explicit `GAL_LAYER_ID_START + n` offsets in the
//! header.

/// `UNDEFINED_LAYER` (layer_ids.h).
pub const UNDEFINED_LAYER: i32 = -1;

/// `F_Cu` — also `PCBNEW_LAYER_ID_START` (layer_ids.h:174).
pub const F_CU: i32 = 0;

/// `PCB_LAYER_ID_COUNT` (layer_ids.h:171).
pub const PCB_LAYER_ID_COUNT: i32 = 128;

/// `NETNAMES_LAYER_ID_START` = `PCB_LAYER_ID_COUNT`.
pub const NETNAMES_LAYER_ID_START: i32 = 128;

/// `NETNAMES_LAYER_ID_END` (after the reserved block + 4 extra layers).
pub const NETNAMES_LAYER_ID_END: i32 = 261;

/// `GAL_LAYER_ID_START` = `NETNAMES_LAYER_ID_END`.
pub const GAL_LAYER_ID_START: i32 = 261;

/// `LAYER_PAD_PLATEDHOLES` = `GAL_LAYER_ID_START + 21`.
pub const LAYER_PAD_PLATEDHOLES: i32 = GAL_LAYER_ID_START + 21;

/// `LAYER_DRAWINGSHEET` = `GAL_LAYER_ID_START + 24`.
pub const LAYER_DRAWINGSHEET: i32 = GAL_LAYER_ID_START + 24;

/// `LAYER_GP_OVERLAY` = `GAL_LAYER_ID_START + 25`.
pub const LAYER_GP_OVERLAY: i32 = GAL_LAYER_ID_START + 25;

/// `LAYER_SELECT_OVERLAY` = `GAL_LAYER_ID_START + 26`.
pub const LAYER_SELECT_OVERLAY: i32 = GAL_LAYER_ID_START + 26;

/// `LAYER_PCB_BACKGROUND` = `GAL_LAYER_ID_START + 27`.
pub const LAYER_PCB_BACKGROUND: i32 = GAL_LAYER_ID_START + 27;

/// `LAYER_PAD_HOLEWALLS` = `GAL_LAYER_ID_START + 34`.
pub const LAYER_PAD_HOLEWALLS: i32 = GAL_LAYER_ID_START + 34;

/// `LAYER_ZONE_START` / `LAYER_ZONE_END` (virtual per-copper-layer zone fills).
pub const LAYER_ZONE_START: i32 = 311;
/// `LAYER_ZONE_END = LAYER_ZONE_START + PCB_LAYER_ID_COUNT`.
pub const LAYER_ZONE_END: i32 = LAYER_ZONE_START + PCB_LAYER_ID_COUNT;

/// `LAYER_PAD_COPPER_START` / `..._END`.
pub const LAYER_PAD_COPPER_START: i32 = 440;
pub const LAYER_PAD_COPPER_END: i32 = LAYER_PAD_COPPER_START + PCB_LAYER_ID_COUNT;

/// `LAYER_VIA_COPPER_START` / `..._END`.
pub const LAYER_VIA_COPPER_START: i32 = 569;
pub const LAYER_VIA_COPPER_END: i32 = LAYER_VIA_COPPER_START + PCB_LAYER_ID_COUNT;

/// `LAYER_CLEARANCE_START` / `..._END`.
pub const LAYER_CLEARANCE_START: i32 = 698;
pub const LAYER_CLEARANCE_END: i32 = LAYER_CLEARANCE_START + PCB_LAYER_ID_COUNT;

/// `LAYER_POINT_START` / `..._END`.
pub const LAYER_POINT_START: i32 = 956;
pub const LAYER_POINT_END: i32 = LAYER_POINT_START + PCB_LAYER_ID_COUNT;

/// `GAL_LAYER_ID_END`.
pub const GAL_LAYER_ID_END: i32 = 1096;

/// `LAYER_GLOBLABEL` (SCH_LAYER_ID section; `SCH_LAYER_ID_START = 1096`).
pub const LAYER_GLOBLABEL: i32 = 1100;

/// `LAYER_INTERSHEET_REFS` (SCH_LAYER_ID section).
pub const LAYER_INTERSHEET_REFS: i32 = 1107;

/// `LAYER_ID_COUNT` = `LAYER_3D_END` (layer_ids.h:628) — the loop bound of
/// `RENDER_SETTINGS::update()`.
pub const LAYER_ID_COUNT: i32 = 1482;

/// `IsNetnameLayer( int )` (layer_ids.h:871-874):
/// `aLayer >= NETNAMES_LAYER_INDEX( F_Cu ) && aLayer < NETNAMES_LAYER_ID_END`.
pub fn is_netname_layer(layer: i32) -> bool {
    ((NETNAMES_LAYER_ID_START + F_CU)..NETNAMES_LAYER_ID_END).contains(&layer)
}

/// `IsZoneFillLayer( int )` (layer_ids.h:877-880).
pub fn is_zone_fill_layer(layer: i32) -> bool {
    (LAYER_ZONE_START..=LAYER_ZONE_END).contains(&layer)
}

/// `IsPadCopperLayer( int )` (layer_ids.h:883-886).
pub fn is_pad_copper_layer(layer: i32) -> bool {
    (LAYER_PAD_COPPER_START..=LAYER_PAD_COPPER_END).contains(&layer)
}

/// `IsViaCopperLayer( int )` (layer_ids.h:889-892).
pub fn is_via_copper_layer(layer: i32) -> bool {
    (LAYER_VIA_COPPER_START..=LAYER_VIA_COPPER_END).contains(&layer)
}

/// `IsClearanceLayer( int )` (layer_ids.h:895-898).
pub fn is_clearance_layer(layer: i32) -> bool {
    (LAYER_CLEARANCE_START..=LAYER_CLEARANCE_END).contains(&layer)
}

/// `IsPointsLayer( int )` (layer_ids.h:901-904).
pub fn is_points_layer(layer: i32) -> bool {
    (LAYER_POINT_START..=LAYER_POINT_END).contains(&layer)
}
