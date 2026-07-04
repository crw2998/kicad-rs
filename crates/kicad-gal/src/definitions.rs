//! Port of `include/gal/definitions.h` plus the depth-range constants from
//! `common/gal/graphics_abstraction_layer.cpp:275-282`.

/// `RENDER_TARGET` — possible rendering targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RenderTarget {
    /// `TARGET_CACHED` — main rendering target (cached).
    Cached,
    /// `TARGET_NONCACHED` — auxiliary rendering target (noncached).
    Noncached,
    /// `TARGET_OVERLAY` — items that may change while the view stays the same.
    Overlay,
    /// `TARGET_TEMP` — temporary target for drawing in a separate layer.
    Temp,
}

/// `TARGETS_NUMBER` — number of available rendering targets.
pub const TARGETS_NUMBER: usize = 4;

/// `MAX_LAYERS_FOR_VIEW` (`include/gal/definitions.h:45`).
pub const MAX_LAYERS_FOR_VIEW: i32 = 2048;

/// `GAL::MIN_DEPTH = -2*MAX_LAYERS_FOR_VIEW`
/// (`graphics_abstraction_layer.cpp:280`).
pub const MIN_DEPTH: i32 = -2 * MAX_LAYERS_FOR_VIEW;

/// `GAL::MAX_DEPTH = 2*MAX_LAYERS_FOR_VIEW - 1`
/// (`graphics_abstraction_layer.cpp:281`).
pub const MAX_DEPTH: i32 = 2 * MAX_LAYERS_FOR_VIEW - 1;

/// `GAL::GRID_DEPTH = MAX_DEPTH - 1` (`graphics_abstraction_layer.cpp:282`).
pub const GRID_DEPTH: i32 = MAX_DEPTH - 1;
