//! Ratsnest rendering: `RATSNEST_VIEW_ITEM`
//! (`pcbnew/ratsnest/ratsnest_view_item.cpp`, identical in 9.0.2 and
//! master) over `kicad-connectivity`'s `RN_NET` data.
//!
//! The C++ item draws straight from the live `CONNECTIVITY_DATA`; the
//! headless render snapshots the edge geometry once
//! ([`build_ratsnest_nets`]) because `ConnectivityData` borrows the board.
//! Everything the static draw depends on is snapshotted losslessly:
//!
//! - `CN_EDGE::IsVisible()` and the `GetNoLine()` "enable" test are
//!   per-edge constants after a connectivity build,
//! - `sourceNode->Dirty()` is false after a full build,
//! - `BOARD_CONNECTED_ITEM::GetLocalRatsnestVisible()` defaults true for
//!   every item of a freshly loaded board, so with the global ratsnest
//!   enabled `show` is always true,
//! - the "dynamic"/local ratsnest (`GetLocalRatsnest()`) and net
//!   highlighting only exist during interactive tools → `dimStatic` is
//!   false and the highlight brighten branch is dead,
//! - `RATSNEST_MODE` is runtime-only UI state (never serialized to
//!   pcbnew.json or the prl — a fresh session always zero-initializes it
//!   to `RATSNEST_MODE::ALL`), so the `VISIBLE`-mode layer filtering and
//!   its high-contrast sub-branch are unreachable on the capture rig and
//!   are not ported (COVERAGE.md).
//!
//! Colors resolve at draw time through `PCB_RENDER_SETTINGS` exactly like
//! the C++: per-net overrides, then the effective-netclass PCB color
//! (whenever the net color mode is not OFF — this is why `nc-rats`
//! scenarios color airwires while tracks stay plain), then the
//! `LAYER_RATSNEST` theme color; hidden nets are skipped.

use std::cell::RefCell;
use std::rc::Rc;

use kicad_connectivity::ConnectivityData;
use kicad_gal::Gal;
use kicad_math::{Box2I, Vector2D, Vector2I};
use kicad_pcb::board::Board;
use kicad_settings::color4d::UNSPECIFIED;
use kicad_view::view::View;
use kicad_view::view_item::ViewItem;

use crate::display_options::NetColorMode;
use crate::gal_layers::{LAYER_PCB_BACKGROUND, LAYER_RATSNEST};
use crate::painter::PcbPainter;

/// `constexpr int CROSS_SIZE = 200000` (ratsnest_view_item.cpp:70).
const CROSS_SIZE: i32 = 200_000;

/// The airwires of one net (index = netcode).
#[derive(Debug, Clone, Default)]
pub struct RnNetEdges {
    /// `(source, target)` anchor positions of every drawable edge.
    pub edges: Vec<(Vector2I, Vector2I)>,
}

/// Snapshot `CONNECTIVITY_DATA::GetRatsnestForNet` for every net of the
/// board (`CONNECTIVITY_DATA::Build` + the per-edge visibility constants —
/// see module docs).
pub fn build_ratsnest_nets(board: &Board) -> Vec<RnNetEdges> {
    let data = ConnectivityData::build(board);
    let net_count = data.net_count();
    let mut nets: Vec<RnNetEdges> = Vec::with_capacity(net_count);

    for net in 0..net_count as i32 {
        let mut edges = Vec::new();

        // for( int i = 1 /* skip "No Net" at [0] */; ... )
        if net >= 1 {
            if let Some(rn) = data.ratsnest_for_net(net) {
                for edge in &rn.rn_edges {
                    // if( !edge.IsVisible() ) continue;
                    if !edge.visible {
                        continue;
                    }

                    let source = &rn.nodes[edge.source];
                    let target = &rn.nodes[edge.target];

                    // bool enable = !sourceNode->GetNoLine() &&
                    //               !targetNode->GetNoLine();
                    if source.no_line || target.no_line {
                        continue;
                    }

                    edges.push((source.pos, target.pos));
                }
            }
        }

        nets.push(RnNetEdges { edges });
    }

    nets
}

/// `RATSNEST_VIEW_ITEM`.
pub struct RatsnestViewItem {
    /// Per-netcode airwires.
    pub nets: Vec<RnNetEdges>,
    /// `PCBNEW_SETTINGS::m_Display.m_RatsnestThickness`
    /// (`pcb_display.ratsnest_thickness`, default 0.5 px).
    pub thickness: f64,
    /// `m_Display.m_DisplayRatsnestLinesCurved`
    /// (`pcb_display.ratsnest_curved`).
    pub curved: bool,
    /// The concrete painter (the C++ downcasts the view's
    /// `RENDER_SETTINGS`; Rust needs the concrete `Rc`).
    pub painter: Rc<RefCell<PcbPainter>>,
}

impl RatsnestViewItem {
    pub fn new(
        nets: Vec<RnNetEdges>,
        thickness: f64,
        curved: bool,
        painter: Rc<RefCell<PcbPainter>>,
    ) -> Rc<RatsnestViewItem> {
        Rc::new(RatsnestViewItem {
            nets,
            thickness,
            curved,
            painter,
        })
    }
}

impl ViewItem for RatsnestViewItem {
    /// `RATSNEST_VIEW_ITEM::ViewBBox()`: always visible.
    fn view_bbox(&self) -> Box2I {
        let mut bbox = Box2I::default();
        bbox.set_maximum();
        bbox
    }

    fn view_get_layers(&self) -> Vec<i32> {
        vec![LAYER_RATSNEST]
    }

    /// `RATSNEST_VIEW_ITEM::ViewDraw` (ratsnest_view_item.cpp:63-287), the
    /// static-ratsnest arm (see module docs for the dead branches).
    fn view_draw(&self, _layer: i32, view: &View) {
        let painter = self.painter.borrow();
        let settings = &painter.settings;

        let default_color = settings.get_color(None, LAYER_RATSNEST);
        let color_by_net = settings.net_color_mode != NetColorMode::Off;

        let gal_rc = view.gal_rc();
        let mut gal = gal_rc.borrow_mut();
        let gal: &mut dyn Gal = &mut *gal;

        gal.set_is_stroke(true);
        gal.set_is_fill(false);
        gal.set_line_width((self.thickness / gal.get_world_scale()) as f32);

        for (netcode, net) in self.nets.iter().enumerate().skip(1) {
            let netcode = netcode as i32;

            if settings.hidden_nets.contains(&netcode) {
                continue;
            }

            if net.edges.is_empty() {
                continue;
            }

            // Net-color resolution: m_netColors, then the effective
            // netclass's PCB color, then the LAYER_RATSNEST default.
            let mut color = default_color;

            if color_by_net {
                if let Some(c) = settings.net_colors.get(&netcode) {
                    color = *c;
                } else if let Some(c) = settings.netclass_pcb_colors.get(&netcode) {
                    color = *c;
                }
            }

            if color == UNSPECIFIED {
                color = default_color;
            }

            // dimStatic / highlight adjustments: dead in a static render.
            gal.set_stroke_color(color);

            for (source, target) in &net.edges {
                if source == target {
                    gal.draw_line(
                        to_v2d(Vector2I::new(source.x - CROSS_SIZE, source.y - CROSS_SIZE)),
                        to_v2d(Vector2I::new(source.x + CROSS_SIZE, source.y + CROSS_SIZE)),
                    );
                    gal.draw_line(
                        to_v2d(Vector2I::new(source.x - CROSS_SIZE, source.y + CROSS_SIZE)),
                        to_v2d(Vector2I::new(source.x + CROSS_SIZE, source.y - CROSS_SIZE)),
                    );
                } else if self.curved {
                    // int dx/dy; VECTOR2I( double, double ) truncates.
                    let dx = f64::from(target.x - source.x);
                    let dy = f64::from(target.y - source.y);
                    let center = Vector2I::new(
                        (f64::from(source.x) + 0.5 * dx - 0.1 * dy) as i32,
                        (f64::from(source.y) + 0.5 * dy + 0.1 * dx) as i32,
                    );
                    gal.draw_curve(
                        to_v2d(*source),
                        to_v2d(center),
                        to_v2d(center),
                        to_v2d(*target),
                        0.0,
                    );
                } else {
                    gal.draw_line(to_v2d(*source), to_v2d(*target));
                }
            }
        }

        // Reference the background color path the C++ adjustColor lambda
        // reads (dead in the static render: dimStatic/highlight are off).
        let _ = settings.get_color(None, LAYER_PCB_BACKGROUND);
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn to_v2d(v: Vector2I) -> Vector2D {
    Vector2D::new(f64::from(v.x), f64::from(v.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two disconnected pads on one net yield exactly one airwire; net 0 is
    /// skipped.
    #[test]
    fn snapshot_two_pads_one_edge() {
        let board_text = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (general (thickness 1.6) (legacy_teardrops no))
  (paper "A4")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "N1")
  (footprint "T:P1" (layer "F.Cu") (at 10 10)
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "N1")))
  (footprint "T:P2" (layer "F.Cu") (at 20 10)
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "N1")))
)"#;
        let board =
            kicad_pcb::load_board_bytes(board_text.as_bytes(), "test.kicad_pcb").expect("board");
        let nets = build_ratsnest_nets(&board);

        assert!(nets.len() >= 2);
        assert!(nets[0].edges.is_empty(), "net 0 (<no net>) never has airwires");
        assert_eq!(nets[1].edges.len(), 1, "two clusters => one airwire");

        let (a, b) = nets[1].edges[0];
        let mut xs = [a.x, b.x];
        xs.sort();
        assert_eq!(xs, [10_000_000, 20_000_000]);
        assert_eq!(a.y, 10_000_000);
        assert_eq!(b.y, 10_000_000);
    }
}
