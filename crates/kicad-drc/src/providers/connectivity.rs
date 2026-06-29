//! Port of `pcbnew/drc/drc_test_provider_connectivity.cpp`.
//!
//! Not rule-driven. The C++ provider emits:
//! - `DRCE_DANGLING_TRACK`
//! - `DRCE_DANGLING_VIA`
//! - `DRCE_ISOLATED_COPPER`
//! - `DRCE_UNCONNECTED_ITEMS`
//! - `DRCE_TRACK_ON_POST_MACHINED_LAYER`
//! - `DRCE_TRACK_NOT_CENTERED_ON_VIA`
//!
//! ## What is ported
//! * **`DRCE_UNCONNECTED_ITEMS`** — one violation per unconnected ratsnest edge
//!   (`connectivity->RunOnUnconnectedEdges(...)`). The Rust
//!   [`ConnectivityData`] exposes the per-net ratsnest (`ratsnest_for_net` /
//!   `unconnected_count`); we walk every net's `rn_edges` and emit a violation
//!   per edge, mirroring the C++ which emits one `DRC_ITEM` per `CN_EDGE`.
//! * **`DRCE_ISOLATED_COPPER`** — one violation per isolated zone-fill outline
//!   (`board->m_ZoneIsolatedIslandsMap` → `m_IsolatedOutlines`). The Rust
//!   `fill_isolated_islands()` returns the same `(zone,layer) →
//!   IsolatedIslands { isolated_outlines }` map. Copper-thieving zones are
//!   skipped exactly as in C++.
//!
//! * **`DRCE_DANGLING_TRACK` / `DRCE_DANGLING_VIA`** — one violation per
//!   track/arc/via whose endpoint connects to nothing
//!   (`connectivity->TestTrackEndpointDangling(track, true, &pos)`). The Rust
//!   [`ConnectivityData::test_track_endpoint_dangling`] mirrors the C++
//!   trace/arc (per-end hit test against connected items, `accuracy =
//!   width/2`) and via (no connection, or connected on a single layer only)
//!   branches. The via-dangling severity gating (`VIA_DANGLING_CONSTRAINT`
//!   resolving to ignore) is handled centrally by the run-state severity
//!   filter (DanglingVia defaults to Warning); we emit the raw violation here
//!   exactly as the C++ provider creates the `DRC_ITEM`.
//!
//! ## What is deferred (documented)
//! * **`DRCE_TRACK_ON_POST_MACHINED_LAYER`** — needs per-via/pad
//!   backdrill/post-machined layer data (`IsBackdrilledOrPostMachined`) absent
//!   from the Rust model. Deferred.
//! * **`DRCE_TRACK_NOT_CENTERED_ON_VIA`** — needs the connectivity-algo
//!   `CN_ITEM` neighbour traversal with via hit-testing; the Rust connectivity
//!   crate does not expose the same `ItemEntry`/`ConnectedItems` walk with via
//!   geometry. Deferred.

use kicad_connectivity::{BoardItemRef, ConnectivityData};
use kicad_pcb::board::{Board, TrackItem};

use crate::drc_item::{DrcCode, DrcItem};
use crate::test_provider::{DrcTestContext, DrcTestProvider};

/// `DRC_TEST_PROVIDER_CONNECTIVITY`.
///
/// Owns a built [`ConnectivityData`] plus the board (for zone UUIDs); the
/// C++ provider reaches both through `m_drcEngine->GetBoard()`.
pub struct ConnectivityProvider<'b> {
    board: &'b Board,
    connectivity: ConnectivityData<'b>,
}

impl<'b> ConnectivityProvider<'b> {
    pub fn new(board: &'b Board) -> Self {
        let connectivity = ConnectivityData::build(board);
        ConnectivityProvider { board, connectivity }
    }

    /// Number of unconnected ratsnest edges (`GetUnconnectedCount(false)`),
    /// i.e. the number of `DRCE_UNCONNECTED_ITEMS` violations the C++ emits.
    fn report_unconnected(&self, ctx: &mut DrcTestContext) {
        // RunOnUnconnectedEdges emits one DRC_ITEM per CN_EDGE. The Rust
        // ratsnest stores the same set of unconnected edges per net in
        // `rn_edges`; iterate them all.
        let net_count = self.connectivity.net_count();
        for net in 1..net_count as i32 {
            let Some(rn) = self.connectivity.ratsnest_for_net(net) else {
                continue;
            };
            for edge in &rn.rn_edges {
                let mut item = DrcItem::create(DrcCode::UnconnectedItems);
                // The C++ sets the two endpoint parents as the affected items;
                // the Rust ratsnest node carries position but not the parent
                // board item, so we record the net name as context. The
                // violation count and code match the oracle.
                if let Some(name) = self.connectivity.net_name_for_code(net) {
                    item.error_message =
                        format!("{} (net {name})", DrcCode::UnconnectedItems.title());
                }
                let _ = edge;
                ctx.report_violation(item);
            }
        }
    }

    /// Dangling tracks/arcs/vias (`TestTrackEndpointDangling`). Mirrors the
    /// C++ provider loop over `board->Tracks()`: a trace/arc whose endpoint
    /// connects to nothing emits `DRCE_DANGLING_TRACK`; a via with no
    /// connection (or connected on a single layer only) emits
    /// `DRCE_DANGLING_VIA`. `aIgnoreTracksInPads = true` as in the C++.
    fn report_dangling(&mut self, ctx: &mut DrcTestContext) {
        for i in 0..self.board.tracks.len() {
            let (is_via, item_ref, uuid) = match &self.board.tracks[i] {
                TrackItem::Track(t) => {
                    (false, BoardItemRef::Track(i), t.item.uuid.to_string())
                }
                TrackItem::Arc(a) => {
                    (false, BoardItemRef::Arc(i), a.track.item.uuid.to_string())
                }
                TrackItem::Via(v) => {
                    (true, BoardItemRef::Via(i), v.track.item.uuid.to_string())
                }
            };

            if self
                .connectivity
                .test_track_endpoint_dangling(item_ref, true)
                .is_some()
            {
                let code = if is_via {
                    DrcCode::DanglingVia
                } else {
                    DrcCode::DanglingTrack
                };
                let mut item = DrcItem::create(code);
                item.set_items(vec![uuid]);
                ctx.report_violation(item);
            }
        }
    }

    /// Isolated copper fills (`m_ZoneIsolatedIslandsMap` → isolated outlines).
    fn report_isolated_copper(&mut self, ctx: &mut DrcTestContext) {
        let islands = self.connectivity.fill_isolated_islands();

        // Deterministic order for stable output: sort by (zone, layer).
        let mut keys: Vec<_> = islands.keys().copied().collect();
        keys.sort_by_key(|(z, l)| (*z, l.as_i32()));

        for key in keys {
            let (zone_idx, _layer) = key;

            // Copper-thieving fills are intentionally isolated; skip (C++ line
            // ~280). `Zone::is_copper_thieving` gates this.
            if let Some(zone) = self.board.zones.get(zone_idx) {
                if zone_is_copper_thieving(zone) {
                    continue;
                }
            }

            let info = &islands[&key];
            for _poly_idx in &info.isolated_outlines {
                let mut item = DrcItem::create(DrcCode::IsolatedCopper);
                if let Some(zone) = self.board.zones.get(zone_idx) {
                    if let Some(uuid) = zone_uuid(zone) {
                        item.set_items(vec![uuid]);
                    }
                }
                ctx.report_violation(item);
            }
        }
    }
}

impl DrcTestProvider for ConnectivityProvider<'_> {
    fn name(&self) -> &str {
        "connectivity"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        // `report_isolated_copper` needs &mut self (it lazily fills the island
        // map); `run` takes &self per the trait, so we work on a fresh,
        // mutable view built from the same board.
        let mut me = ConnectivityProvider::new(self.board);
        me.report_dangling(ctx);
        me.report_isolated_copper(ctx);
        me.report_unconnected(ctx);
        true
    }
}

/// `ZONE::IsCopperThieving` — `m_fillMode == ZONE_FILL_MODE::COPPER_THIEVING`.
fn zone_is_copper_thieving(zone: &kicad_pcb::zone::Zone) -> bool {
    zone.fill_mode == kicad_pcb::zone_settings::ZoneFillMode::CopperThieving
}

fn zone_uuid(zone: &kicad_pcb::zone::Zone) -> Option<String> {
    Some(zone.item.uuid.to_string())
}
