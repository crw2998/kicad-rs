//! Ported from `pcbnew/router/pns_layerset.h` — `PNS_LAYER_RANGE`.

/// `PNS_LAYER_RANGE`: a contiguous set of PCB layers.
///
/// Layer ids are PNS-internal (0-based, remapped from board copper layers by
/// the KiCad interface). `-1` means "undefined".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LayerRange {
    start: i32,
    end: i32,
}

impl Default for LayerRange {
    fn default() -> Self {
        LayerRange { start: -1, end: -1 }
    }
}

impl LayerRange {
    pub fn new(start: i32, end: i32) -> Self {
        // C++ swaps if aStart > aEnd.
        if start > end {
            LayerRange { start: end, end: start }
        } else {
            LayerRange { start, end }
        }
    }

    pub fn single(layer: i32) -> Self {
        LayerRange { start: layer, end: layer }
    }

    pub fn overlaps(&self, other: &LayerRange) -> bool {
        if self.start < 0 || self.end < 0 || other.start < 0 || other.end < 0 {
            return false;
        }
        self.end >= other.start && self.start <= other.end
    }

    pub fn overlaps_layer(&self, layer: i32) -> bool {
        if self.start < 0 || self.end < 0 || layer < 0 {
            return false;
        }
        layer >= self.start && layer <= self.end
    }

    pub fn is_multilayer(&self) -> bool {
        self.start != self.end
    }

    pub fn start(&self) -> i32 {
        self.start
    }

    pub fn end(&self) -> i32 {
        self.end
    }

    pub fn merge(&mut self, other: &LayerRange) {
        if self.start < 0 || self.end < 0 {
            self.start = other.start;
            self.end = other.end;
            return;
        }

        if other.start < self.start {
            self.start = other.start;
        }

        if other.end > self.end {
            self.end = other.end;
        }
    }

    pub fn intersection(&self, other: &LayerRange) -> LayerRange {
        // NOTE(kicad parity): ported verbatim, including the asymmetric
        // handling of negative ends; the result is NOT normalized through the
        // swapping constructor.
        let start = self.start.max(other.start);
        let end = if self.end < 0 {
            other.end
        } else if other.end < 0 {
            self.end
        } else {
            self.end.min(other.end)
        };
        LayerRange { start, end }
    }

    /// Shortcut for comparisons/overlap tests.
    pub fn all() -> LayerRange {
        // C++: fixme: use layer IDs header
        LayerRange { start: 0, end: 256 }
    }
}
