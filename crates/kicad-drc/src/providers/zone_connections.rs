//! Port (documented stub) of
//! `pcbnew/drc/drc_test_provider_zone_connections.cpp`.
//!
//! Emits `DRCE_STARVED_THERMAL`: a thermal-relief pad connection with fewer
//! than the `min_resolved_spokes` constraint's required spokes.
//!
//! ## Why this is a stub
//! The C++ check is fundamentally a **filled-zone geometry** computation that
//! the Rust pcb/DRC model cannot yet drive:
//!
//! 1. It needs the pad's **thermal-relief outline polygon**
//!    (`pad->TransformShapeToPolygon(..., mid_gap, ...)` with
//!    `mid_gap = THERMAL_RELIEF_GAP_CONSTRAINT.Min()/2`) and counts spokes by
//!    intersecting that outline against **each filled-zone outline**
//!    (`zoneFill->Outline(jj).Intersect(padOutline, ...)`), pairing
//!    intersections (`unique_intersections.size() / 2`). The Rust `Zone` carries
//!    `filled_polys_list` but the engine has no thermal-relief pad polygon
//!    generator nor the `EvalZoneConnection` / `THERMAL_RELIEF_GAP` resolution
//!    needed to size it.
//! 2. It distinguishes **isolated single-connection islands**
//!    (`isolatedIslands.m_SingleConnectionOutlines`) to discount their spokes —
//!    available from `fill_isolated_islands()` but only meaningful with #1.
//! 3. It then adds **manual spokes** from connected tracks / custom-pad proxy
//!    segments, again geometric.
//!
//! Faithfully porting this requires: a thermal-relief pad polygon builder,
//! `EvalZoneConnection` (zone-connection constraint resolution that the engine
//! does not yet model — `ZONE_CONNECTION` per pad/zone), and the
//! `THERMAL_RELIEF_GAP_CONSTRAINT` resolution. None are present in the wave-1
//! engine. The provider is therefore a no-op stub that documents the missing
//! infrastructure; see COVERAGE.md.

use crate::test_provider::{DrcTestContext, DrcTestProvider};

/// `DRC_TEST_PROVIDER_ZONE_CONNECTIONS` (documented stub).
#[derive(Default)]
pub struct ZoneConnectionsProvider;

impl ZoneConnectionsProvider {
    pub fn new() -> Self {
        ZoneConnectionsProvider
    }
}

impl DrcTestProvider for ZoneConnectionsProvider {
    fn name(&self) -> &str {
        "zone connections"
    }

    fn run(&self, _ctx: &mut DrcTestContext) -> bool {
        // No-op: see module docs / COVERAGE.md for the required infrastructure
        // (thermal-relief pad polygons, EvalZoneConnection, thermal-relief gap
        // resolution). Returns success so the run continues, mirroring the C++
        // `return !IsCancelled()`.
        true
    }
}
