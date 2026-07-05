//! Port of `PCB_DRAW_PANEL_GAL` (`pcbnew/pcb_draw_panel_gal.cpp`) — the
//! board→VIEW glue: default layer z-order/targets/dependencies, board item
//! population, layer-visibility sync and the top-layer promotion.
//!
//! Master structure; 9.0.2 deltas are enum-name updates only
//! (`LAYER_VIA_BBLIND` → BLIND/BURIED, `DRC_SHAPE1/2` → `DRC_SHAPES`) plus
//! master's extra POINT/BOARD_OUTLINE layers — the relative order of every
//! layer that exists in both is identical.

use std::collections::BTreeSet;
use std::rc::Rc;

use kicad_gal::RenderTarget;
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::lset::Lset;
use kicad_settings::layer_ids::visibility_layer_name_from_render_offset;
use kicad_view::view::View;

use crate::gal_layers::*;
use crate::items::{BoardCtx, ItemRef, PcbItem};

/// `GAL_SET::DefaultVisible()` (common/lset.cpp), master ids.
pub fn gal_set_default_visible() -> BTreeSet<i32> {
    [
        LAYER_VIAS,
        LAYER_VIA_MICROVIA,
        LAYER_VIA_BLIND,
        LAYER_VIA_BURIED,
        LAYER_VIA_THROUGH,
        LAYER_ANCHOR,
        LAYER_RATSNEST,
        LAYER_GRID,
        LAYER_GRID_AXES,
        LAYER_FOOTPRINTS_FR,
        LAYER_FOOTPRINTS_BK,
        LAYER_FP_TEXT,
        LAYER_FP_VALUES,
        LAYER_FP_REFERENCES,
        LAYER_TRACKS,
        LAYER_PAD_PLATEDHOLES,
        LAYER_NON_PLATEDHOLES,
        LAYER_PAD_HOLEWALLS,
        LAYER_VIA_HOLES,
        LAYER_VIA_HOLEWALLS,
        LAYER_DRC_ERROR,
        LAYER_DRC_WARNING,
        LAYER_DRC_SHAPES,
        // LAYER_DRC_EXCLUSION hidden by default
        LAYER_DRAWINGSHEET,
        LAYER_GP_OVERLAY,
        LAYER_SELECT_OVERLAY,
        LAYER_PCB_BACKGROUND,
        LAYER_CURSOR,
        LAYER_AUX_ITEMS,
        LAYER_DRAW_BITMAPS,
        LAYER_PADS,
        LAYER_ZONES,
        LAYER_FILLED_SHAPES,
        LAYER_LOCKED_ITEM_SHADOW,
        LAYER_CONFLICTS_SHADOW,
    ]
    .into_iter()
    .collect()
}

/// The set of GAL layers that have a `.kicad_prl` visibility name
/// (`UserVisbilityLayers()` in C++).
fn user_visibility_layers() -> Vec<(i32, &'static str)> {
    let mut out = Vec::new();
    for offset in 0..(GAL_LAYER_ID_END - GAL_LAYER_ID_START) {
        if let Some(name) = visibility_layer_name_from_render_offset(offset) {
            out.push((GAL_LAYER_ID_START + offset, name));
        }
    }
    out
}

/// `PROJECT_LOCAL_SETTINGS` `board.visible_items` load semantics
/// (project_local_settings.cpp): start from `GAL_SET::DefaultVisible()`,
/// clear the named (user-visibility) layers, then set the ones named in
/// the prl list.
pub fn visible_elements_from_prl(visible_items: &[String]) -> BTreeSet<i32> {
    let mut set = gal_set_default_visible();

    let named = user_visibility_layers();

    for (layer, _) in &named {
        set.remove(layer);
    }

    let mut any = false;
    let mut none = false;

    for entry in visible_items {
        if entry == "none" {
            none = true;
            continue;
        }
        for (layer, name) in &named {
            if entry == name {
                set.insert(*layer);
                any = true;
            }
        }
    }

    // "Restore corrupted state": nothing matched and no explicit "none" →
    // all user layers visible.
    if !any && !none {
        for (layer, _) in &named {
            set.insert(*layer);
        }
    }

    set
}

/// `PCB_DRAW_PANEL_GAL::setDefaultLayerOrder()`.
pub fn set_default_layer_order(view: &mut View) {
    let order = gal_layer_order();

    for (i, layer) in order.iter().enumerate() {
        let i = i as i32;

        // Gross hack (sic): bitmap layers order above TOP_LAYER_MODIFIER so
        // SetTopLayer brings the right bitmap layer up.
        if *layer >= LAYER_BITMAP_START && *layer < LAYER_BITMAP_END {
            view.set_layer_order(*layer, i - kicad_view::view::TOP_LAYER_MODIFIER, false);
        } else {
            view.set_layer_order(*layer, i, false);
        }
    }

    view.sort_ordered_layers();
}

/// `PCB_DRAW_PANEL_GAL::setDefaultLayerDeps()` — Cairo-equivalent backend:
/// everything NONCACHED except overlays.
pub fn set_default_layer_deps(view: &mut View) {
    // caching makes no sense for Cairo and other software renderers
    let target = RenderTarget::Noncached;

    for i in 0..kicad_view::view::VIEW_MAX_LAYERS {
        view.set_layer_target(i, target);
    }

    for layer in gal_layer_order() {
        if is_copper_layer(layer) {
            view.set_required(zone_layer_for(layer), layer, true);
            view.set_required(pad_copper_layer_for(layer), layer, true);
            view.set_required(via_copper_layer_for(layer), layer, true);
            view.set_required(clearance_layer_for(layer), layer, true);
            view.set_required(point_layer_for(layer), layer, true);

            view.set_required(bitmap_layer_for(layer), layer, true);
            view.set_layer_target(bitmap_layer_for(layer), RenderTarget::Noncached);
            view.set_required(get_netname_layer(layer), layer, true);
        } else if is_non_copper_layer(layer) {
            view.set_required(zone_layer_for(layer), layer, true);
            view.set_required(point_layer_for(layer), layer, true);
            view.set_layer_target(bitmap_layer_for(layer), RenderTarget::Noncached);
            view.set_required(bitmap_layer_for(layer), layer, true);
        } else if is_netname_layer(layer) {
            view.set_layer_display_only(layer, true);
        }
    }

    view.set_layer_target(LAYER_ANCHOR, RenderTarget::Noncached);
    view.set_layer_display_only(LAYER_ANCHOR, true);

    view.set_layer_target(LAYER_CONFLICTS_SHADOW, RenderTarget::Overlay);
    view.set_layer_display_only(LAYER_LOCKED_ITEM_SHADOW, true);
    view.set_layer_display_only(LAYER_CONFLICTS_SHADOW, true);

    view.set_layer_display_only(LAYER_BOARD_OUTLINE_AREA, true);

    view.set_required(LAYER_PAD_NETNAMES, LAYER_PADS, true);

    view.set_required(LAYER_VIA_HOLES, LAYER_VIAS, true);
    view.set_required(LAYER_VIA_HOLEWALLS, LAYER_VIAS, true);
    view.set_required(LAYER_PAD_PLATEDHOLES, LAYER_PADS, true);
    view.set_required(LAYER_PAD_HOLEWALLS, LAYER_PADS, true);
    view.set_required(LAYER_NON_PLATEDHOLES, LAYER_PADS, true);

    view.set_required(LAYER_VIA_MICROVIA, LAYER_VIAS, true);
    view.set_required(LAYER_VIA_BLIND, LAYER_VIAS, true);
    view.set_required(LAYER_VIA_BURIED, LAYER_VIAS, true);
    view.set_required(LAYER_VIA_THROUGH, LAYER_VIAS, true);
    view.set_required(LAYER_VIA_NETNAMES, LAYER_VIAS, true);

    view.set_layer_target(LAYER_SELECT_OVERLAY, RenderTarget::Overlay);
    view.set_layer_display_only(LAYER_SELECT_OVERLAY, true);
    view.set_layer_target(LAYER_GP_OVERLAY, RenderTarget::Overlay);
    view.set_layer_display_only(LAYER_GP_OVERLAY, true);
    view.set_layer_target(LAYER_RATSNEST, RenderTarget::Overlay);
    view.set_layer_display_only(LAYER_RATSNEST, true);

    view.set_layer_target(LAYER_DRC_ERROR, RenderTarget::Overlay);
    view.set_layer_target(LAYER_DRC_WARNING, RenderTarget::Overlay);
    view.set_layer_target(LAYER_DRC_EXCLUSION, RenderTarget::Overlay);
    view.set_layer_target(LAYER_MARKER_SHADOWS, RenderTarget::Overlay);
    view.set_layer_display_only(LAYER_MARKER_SHADOWS, true);
    view.set_layer_target(LAYER_DRC_SHAPES, RenderTarget::Overlay);
    view.set_layer_display_only(LAYER_DRC_SHAPES, true);

    view.set_layer_target(LAYER_DRAWINGSHEET, RenderTarget::Noncached);
    view.set_layer_display_only(LAYER_DRAWINGSHEET, true);
    view.set_layer_display_only(LAYER_GRID, true);

    for i in LAYER_UI_START..LAYER_UI_END {
        view.set_layer_target(i, RenderTarget::Overlay);
        view.set_layer_display_only(i, true);
    }
}

/// `PCB_VIEW::Add` + `PCB_DRAW_PANEL_GAL::DisplayBoard`: register every
/// board item (footprint children become separate view items via
/// `FOOTPRINT::RunOnChildren`, in the C++ child order: fields, pads,
/// zones, groups, drawings).
pub fn display_board(view: &mut View, ctx: &Rc<BoardCtx>) {
    let board: &Board = &ctx.board;

    let mut add = |item_ref: ItemRef| {
        view.add(PcbItem::new(ctx.clone(), item_ref));
    };

    // Load drawings.
    for i in 0..board.drawings.len() {
        add(ItemRef::BoardDrawing(i));
    }

    // Load tracks.
    for i in 0..board.tracks.len() {
        add(ItemRef::BoardTrack(i));
    }

    // Load footprints and their children.
    for (f, fp) in board.footprints.iter().enumerate() {
        for i in 0..fp.fields.len() {
            add(ItemRef::FpField(f, i));
        }
        for i in 0..fp.pads.len() {
            add(ItemRef::FpPad(f, i));
        }
        for i in 0..fp.zones.len() {
            add(ItemRef::FpZone(f, i));
        }
        for i in 0..fp.groups.len() {
            add(ItemRef::FpGroup(f, i));
        }
        for i in 0..fp.drawings.len() {
            add(ItemRef::FpDrawing(f, i));
        }
        add(ItemRef::Footprint(f));
    }

    // DRC markers: kicad-pcb never materializes them from files.

    // Load zones.
    for i in 0..board.zones.len() {
        add(ItemRef::BoardZone(i));
    }

    // Groups.
    for i in 0..board.groups.len() {
        add(ItemRef::BoardGroup(i));
    }

    // Generators / ratsnest: M2.
}

/// `PCB_DRAW_PANEL_GAL::SyncLayersVisibility( const BOARD* )`.
pub fn sync_layers_visibility(view: &mut View, ctx: &BoardCtx) {
    // Board layers.
    for i in 0..PCB_LAYER_ID_COUNT {
        let visible = kicad_pcb::layer_ids::PcbLayerId::from_i32(i)
            .map(|l| ctx.is_layer_visible(l))
            .unwrap_or(false);
        view.set_layer_visible(i, visible);
    }

    // GAL layers from the element-visibility set.
    for i in GAL_LAYER_ID_START..GAL_LAYER_ID_END {
        view.set_layer_visible(i, ctx.is_element_visible(i));
    }

    // Via layers controlled by dependencies.
    view.set_layer_visible(LAYER_VIA_MICROVIA, true);
    view.set_layer_visible(LAYER_VIA_BLIND, true);
    view.set_layer_visible(LAYER_VIA_BURIED, true);
    view.set_layer_visible(LAYER_VIA_THROUGH, true);

    for i in NETNAMES_LAYER_ID_START..NETNAMES_LAYER_ID_END {
        view.set_layer_visible(i, true);
    }

    for i in LAYER_ZONE_START..LAYER_ZONE_END {
        view.set_layer_visible(i, true);
    }

    for i in LAYER_PAD_COPPER_START..LAYER_PAD_COPPER_END {
        view.set_layer_visible(i, true);
    }

    for i in LAYER_VIA_COPPER_START..LAYER_VIA_COPPER_END {
        view.set_layer_visible(i, true);
    }

    for i in LAYER_CLEARANCE_START..LAYER_CLEARANCE_END {
        view.set_layer_visible(i, false);
    }

    for i in LAYER_POINT_START..LAYER_POINT_END {
        view.set_layer_visible(i, true);
    }

    for i in LAYER_BITMAP_START..LAYER_BITMAP_END {
        view.set_layer_visible(i, true);
    }

    for i in LAYER_UI_START..LAYER_UI_END {
        view.set_layer_visible(i, true);
    }

    view.set_layer_visible(LAYER_PAD_PLATEDHOLES, true);
    view.set_layer_visible(LAYER_NON_PLATEDHOLES, true);
    view.set_layer_visible(LAYER_PAD_HOLEWALLS, true);
    view.set_layer_visible(LAYER_VIA_HOLES, true);
    view.set_layer_visible(LAYER_VIA_HOLEWALLS, true);
    view.set_layer_visible(LAYER_GP_OVERLAY, true);
    view.set_layer_visible(LAYER_SELECT_OVERLAY, true);
    // NOTE(kicad parity, rig deviation): C++ SyncLayersVisibility force-shows
    // LAYER_RATSNEST and relies on RATSNEST_VIEW_ITEM::ViewDraw's per-edge
    // m_ShowGlobalRatsnest / GetLocalRatsnestVisible logic + the fact that a
    // fully-routed net yields no MST airwires at all. The capture rig never
    // exercises the local (interactive) ratsnest, so the board element
    // visibility (`SetElementVisibility(LAYER_RATSNEST, m_ShowGlobalRatsnest)`,
    // pcb_edit_frame.cpp:1643) is the sole gate here — honoring it keeps the
    // ratsnest-off scenarios (all m1-basic cells) from drawing airwires even
    // if the connectivity snapshot mis-classifies an edge as visible.
    // See harness/gui-parity/TREE-NOTES.md (ratsnest correctness = the
    // sheet-ratsnest agent's build_ratsnest_nets).
    view.set_layer_visible(LAYER_RATSNEST, ctx.is_element_visible(LAYER_RATSNEST));
    view.set_layer_visible(LAYER_MARKER_SHADOWS, true);
    view.set_layer_visible(LAYER_DRC_SHAPES, true);
}

/// `PCB_DRAW_PANEL_GAL::SetHighContrastLayer( PCB_LAYER_ID )`
/// (pcb_draw_panel_gal.cpp, 9.0.2) — the high-contrast *layer set*
/// population half (the `SetTopLayer` half is [`set_top_layer`], called
/// separately by the host). Fills `RENDER_SETTINGS::m_highContrastLayers`
/// with the active layer plus, for a copper active layer, the dependent
/// GAL layers that must stay un-dimmed (its pad/via/zone/netname layers,
/// hole layers, DRC/overlay layers, and the matching footprint side). Every
/// board/GAL layer NOT in this set is dimmed / hidden by
/// `PcbRenderSettings::get_color` when high-contrast mode is on.
pub fn set_high_contrast_layer(settings: &mut kicad_view::painter::RenderSettings, layer: i32) {
    settings.clear_high_contrast_layers();
    settings.set_layer_is_high_contrast(layer, true);

    if is_copper_layer(layer) {
        let layers = [
            LAYER_CONFLICTS_SHADOW,
            get_netname_layer(layer),
            LAYER_PAD_FR_NETNAMES,
            LAYER_PAD_BK_NETNAMES,
            LAYER_PAD_NETNAMES,
            LAYER_VIA_NETNAMES,
            pad_copper_layer_for(layer),
            via_copper_layer_for(layer),
            zone_layer_for(layer),
            bitmap_layer_for(layer),
            LAYER_PAD_PLATEDHOLES,
            LAYER_PAD_HOLEWALLS,
            LAYER_NON_PLATEDHOLES,
            LAYER_VIA_THROUGH,
            LAYER_VIA_BLIND,
            LAYER_VIA_BURIED,
            LAYER_VIA_MICROVIA,
            LAYER_VIA_HOLES,
            LAYER_VIA_HOLEWALLS,
            LAYER_DRC_ERROR,
            LAYER_DRC_WARNING,
            LAYER_DRC_EXCLUSION,
            LAYER_MARKER_SHADOWS,
            LAYER_DRC_SHAPES,
            LAYER_SELECT_OVERLAY,
            LAYER_GP_OVERLAY,
            LAYER_RATSNEST,
            LAYER_CURSOR,
            LAYER_ANCHOR,
            LAYER_LOCKED_ITEM_SHADOW,
        ];

        for i in layers {
            settings.set_layer_is_high_contrast(i, true);
        }

        for i in LAYER_UI_START..LAYER_UI_END {
            settings.set_layer_is_high_contrast(i, true);
        }

        // Pads should be shown too.
        if layer == B_CU {
            settings.set_layer_is_high_contrast(LAYER_FOOTPRINTS_BK, true);
        } else if layer == F_CU {
            settings.set_layer_is_high_contrast(LAYER_FOOTPRINTS_FR, true);
        }
    }
}

/// `PCB_DRAW_PANEL_GAL::SetTopLayer( PCB_LAYER_ID )`.
pub fn set_top_layer(view: &mut View, layer: i32) {
    view.clear_top_layers();
    set_default_layer_order(view);
    view.set_top_layer(layer, true);

    // Layers that should always have the on-top attribute (9.0.2 list;
    // master additionally promotes LAYER_ANCHOR + LAYER_DRC_HIGHLIGHTED).
    let always = [
        LAYER_VIA_THROUGH,
        LAYER_VIA_BLIND,
        LAYER_VIA_BURIED,
        LAYER_VIA_MICROVIA,
        LAYER_VIA_HOLES,
        LAYER_VIA_HOLEWALLS,
        LAYER_PAD_PLATEDHOLES,
        LAYER_PAD_HOLEWALLS,
        LAYER_NON_PLATEDHOLES,
        LAYER_PAD_NETNAMES,
        LAYER_VIA_NETNAMES,
        LAYER_SELECT_OVERLAY,
        LAYER_GP_OVERLAY,
        LAYER_RATSNEST,
        LAYER_DRC_ERROR,
        LAYER_DRC_WARNING,
        LAYER_DRC_EXCLUSION,
        LAYER_MARKER_SHADOWS,
        LAYER_DRC_SHAPES,
        LAYER_CONFLICTS_SHADOW,
    ];

    for l in &always {
        view.set_top_layer(*l, true);
    }

    for i in LAYER_UI_START..LAYER_UI_END {
        view.set_top_layer(i, true);
    }

    // Extra layers brought to the top when a F.* / B.* layer is selected.
    let front_layers = [
        F_CU,
        F_ADHES,
        F_PASTE,
        F_SILKS,
        F_MASK,
        F_FAB,
        F_CRTYD,
        LAYER_PAD_FR_NETNAMES,
        netnames_layer_index(F_CU),
    ];

    let back_layers = [
        B_CU,
        B_ADHES,
        B_PASTE,
        B_SILKS,
        B_MASK,
        B_FAB,
        B_CRTYD,
        LAYER_PAD_BK_NETNAMES,
        netnames_layer_index(B_CU),
    ];

    let extra_layers: Option<&[i32; 9]> = if is_front_layer(layer) {
        Some(&front_layers)
    } else if is_back_layer(layer) {
        Some(&back_layers)
    } else {
        None
    };

    if let Some(extra) = extra_layers {
        for l in extra {
            view.set_top_layer(*l, true);

            if *l < PCB_LAYER_ID_COUNT {
                view.set_top_layer(zone_layer_for(*l), true);
                view.set_top_layer(pad_copper_layer_for(*l), true);
                view.set_top_layer(via_copper_layer_for(*l), true);
                view.set_top_layer(clearance_layer_for(*l), true);
            }
        }

        // Move a non-copper active layer above the markers.
        if !is_copper_layer(layer) {
            let base = view.get_layer_order(LAYER_MARKER_SHADOWS);
            view.set_layer_order(layer, base + 1, false);
            view.set_layer_order(zone_layer_for(layer), base + 2, false);
            view.set_layer_order(LAYER_PAD_NETNAMES, base + 3, false);
            view.set_layer_order(LAYER_VIA_NETNAMES, base + 4, false);
        }
    }

    if is_copper_layer(layer) {
        view.set_top_layer(zone_layer_for(layer), true);
        view.set_top_layer(pad_copper_layer_for(layer), true);
        view.set_top_layer(via_copper_layer_for(layer), true);
        view.set_top_layer(clearance_layer_for(layer), true);

        // Display labels for copper layers on the top.
        view.set_top_layer(get_netname_layer(layer), true);
    }

    view.set_top_layer(bitmap_layer_for(layer), true);
    view.enable_top_layer(true);
    view.update_all_layers_order();
}

/// keep the unused Lset / TrackItem imports referenced
#[allow(dead_code)]
fn _used(_l: Lset, _t: &TrackItem) {}
