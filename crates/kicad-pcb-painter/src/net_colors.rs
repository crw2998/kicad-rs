//! Net-color plumbing: the project file's `net_settings` →
//! `PCB_RENDER_SETTINGS` net color maps.
//!
//! Real pcbnew wiring (all 9.0.2):
//! - Explicit per-net colors live in `.kicad_pro` → `net_settings.net_colors`
//!   (netname → COLOR4D string; `common/project/net_settings.cpp:218-244`).
//!   `PCB_EDIT_FRAME::LoadProjectSettings` copies them into
//!   `PCB_RENDER_SETTINGS::GetNetColorMap()` keyed by netcode, skipping
//!   `COLOR4D::UNSPECIFIED` entries (`pcbnew/pcbnew_config.cpp:95-105`).
//! - The netclass fallback of `GetColor`'s `NET_COLOR_MODE::ALL` branch is
//!   `conItem->GetEffectiveNetClass()->GetPcbColor()` where the effective
//!   netclass comes from `NET_SETTINGS::GetEffectiveNetClass`
//!   (`net_settings.cpp:649-772`): netclass label assignments + pattern
//!   assignments, aggregated by `makeEffectiveNetclass`
//!   (`net_settings.cpp:798-915`) — constituents sorted ascending by
//!   (priority, name), colors filled lowest→highest priority so the
//!   highest-priority class that defines a PCB color wins. The *Default*
//!   netclass never contributes a color (`NETCLASS::GetPcbColor` returns
//!   UNSPECIFIED for the default class, netclass.h:186-195); implicitly
//!   created classes (labels naming an unconfigured class, priority
//!   INT_MAX-1) have no color either.
//!
//! Here both maps are precomputed per netcode (`PcbItem`s are index paths,
//! not live objects with NETCLASS pointers).

use std::collections::BTreeMap;

use kicad_pcb::board::Board;
use kicad_settings::color4d::{Color4d, UNSPECIFIED};
use kicad_settings::net_settings::NetSettings;

use crate::render_settings::PcbRenderSettings;

/// Parse a `.kicad_pro` JSON document's `net_settings` section (defaults
/// when the project carries none).
pub fn net_settings_from_project(project_json: &serde_json::Value) -> NetSettings {
    let mut net_settings = NetSettings::new("net_settings");
    let mut parent = kicad_settings::json_settings::JsonSettings::new(
        "project",
        kicad_settings::SettingsLoc::Project,
        3,
    );
    parent.internals_mut().set_doc(project_json.clone());
    net_settings.load_from_parent(&parent);
    net_settings
}

/// `PCB_EDIT_FRAME::LoadProjectSettings` (pcbnew_config.cpp:95-105): the
/// explicit `net_colors` assignments, netname → netcode.
pub fn net_color_map(board: &Board, net_settings: &NetSettings) -> BTreeMap<i32, Color4d> {
    let mut out = BTreeMap::new();

    for (netname, color) in net_settings.net_colors.get().iter() {
        if *color == UNSPECIFIED {
            continue;
        }
        if let Some(net) = board.net_info.net_by_name(netname) {
            out.insert(net.net_code, *color);
        }
    }

    out
}

/// What `GetEffectiveNetClass()->HasPcbColor() / GetPcbColor()` resolves to
/// for every net of the board: netcode → PCB color, only for nets whose
/// effective netclass defines one (see module docs for the C++ trail).
pub fn netclass_color_map(board: &Board, net_settings: &NetSettings) -> BTreeMap<i32, Color4d> {
    let classes = net_settings.netclasses.get();
    let label_assignments = net_settings.netclass_label_assignments.get();
    let patterns = net_settings.netclass_patterns.get();

    let mut out = BTreeMap::new();

    for net in board.net_info.iter() {
        // <no net> is forced to be part of the default netclass (which
        // never has a PCB color).
        if net.net_name.is_empty() {
            continue;
        }

        // Constituents: (priority, name, pcb color). "Default" resolves to
        // the default netclass (GetPcbColor = UNSPECIFIED); unknown names
        // become implicit netclasses (priority INT_MAX-1, no color).
        let mut matched: Vec<(i32, String, Color4d)> = Vec::new();

        let add = |name: &str, matched: &mut Vec<(i32, String, Color4d)>| {
            // Dedup by netclass identity (C++ uses a set of shared_ptr, so
            // a class matched by both a label and a pattern appears once).
            if matched.iter().any(|(_, n, _)| n == name) {
                return;
            }
            if name == "Default" {
                matched.push((i32::MAX, name.to_owned(), UNSPECIFIED));
            } else if let Some(nc) = classes.get(name) {
                matched.push((nc.priority, name.to_owned(), nc.pcb_color));
            } else {
                // Implicit netclass (net_settings.cpp:668-684).
                matched.push((i32::MAX - 1, name.to_owned(), UNSPECIFIED));
            }
        };

        if let Some(class_names) = label_assignments.get(&net.net_name) {
            for class_name in class_names {
                add(class_name, &mut matched);
            }
        }

        for (pattern, class_name) in patterns.iter() {
            if kicad_drc::board_adapter::wildcard_match(pattern, &net.net_name) {
                add(class_name, &mut matched);
            }
        }

        if matched.is_empty() {
            continue; // default netclass — no color
        }

        // makeEffectiveNetclass sorts ascending by (priority, name) and
        // fills colors lowest→highest priority: the first sorted entry
        // with a defined color wins. (The single-constituent shortcut in
        // GetEffectiveNetClass produces the same color answer.)
        matched.sort_by(|a, b| (a.0, a.1.as_str()).cmp(&(b.0, b.1.as_str())));

        if let Some((_, _, color)) = matched.iter().find(|(_, _, c)| *c != UNSPECIFIED) {
            out.insert(net.net_code, *color);
        }
    }

    out
}

/// The full `LoadProjectSettings` net-color side: fill both maps on the
/// render settings from the (optional) project document.
pub fn load_project_net_colors(
    settings: &mut PcbRenderSettings,
    board: &Board,
    project_json: Option<&serde_json::Value>,
) {
    settings.net_colors.clear();
    settings.netclass_pcb_colors.clear();

    let Some(doc) = project_json else {
        return;
    };

    let net_settings = net_settings_from_project(doc);
    settings.net_colors = net_color_map(board, &net_settings);
    settings.netclass_pcb_colors = netclass_color_map(board, &net_settings);
}
