//! Minimal data types from `pns_diff_pair.h` needed by
//! [`crate::pns_topology::Topology::assemble_diff_pair`].
//!
//! The full `DIFF_PAIR` class (a `LINK_HOLDER` with gateways, a coupled
//! optimizer, primitive enumeration, etc.) belongs to the diff-pair placer
//! agent. Here we port only the *result* aggregate that `AssembleDiffPair`
//! fills in: the two coupled [`crate::Line`]s plus the gap/width/layers it
//! computed. `// NOTE(kicad parity):` everything else in `pns_diff_pair.h`
//! (`DP_GATEWAY`, `DP_PRIMITIVE`, `DIFF_PAIR_PLACER`) is deferred.

use crate::pns_layerset::LayerRange;
use crate::pns_line::Line;

/// `PNS::DIFF_PAIR` — data-only port (the P/N pair of assembled lines and the
/// geometry the topology computed for them).
#[derive(Default, Clone)]
pub struct DiffPair {
    /// Positive-net line (`m_p`).
    pub p: Line,
    /// Negative-net line (`m_n`).
    pub n: Line,
    /// `m_width`
    pub width: i32,
    /// `m_gap` — edge-to-edge spacing between the coupled traces.
    pub gap: i32,
    /// `m_layers` (a `DIFF_PAIR` is on a single copper layer pair span).
    pub layers: LayerRange,
}

impl DiffPair {
    /// `DIFF_PAIR( const LINE& aP, const LINE& aN )`
    pub fn new(p: Line, n: Line) -> Self {
        DiffPair { p, n, width: 0, gap: 0, layers: LayerRange::default() }
    }

    pub fn set_width(&mut self, width: i32) {
        self.width = width;
    }

    pub fn set_gap(&mut self, gap: i32) {
        self.gap = gap;
    }

    pub fn set_layers(&mut self, layers: LayerRange) {
        self.layers = layers;
    }
}
