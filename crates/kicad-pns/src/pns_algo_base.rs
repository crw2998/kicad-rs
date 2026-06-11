//! Port of `pns_algo_base.h/.cpp` — `ALGO_BASE`, the common base of all P&S
//! algorithms (walkaround, shove, placers, draggers).
//!
//! In C++ `ALGO_BASE` holds a `ROUTER*` (for `Settings()` and
//! `VisibleViewArea()`), a `LOGGER*` and a `DEBUG_DECORATOR*`. In this port
//! there is no `ROUTER` singleton: the algorithms operate directly on a
//! [`crate::World`] + [`crate::NodeId`], and routing settings live on the
//! `World` ([`crate::RoutingSettings`]). The logger and debug decorator were
//! pure side-channels (geometry dumping / visual debugging) — they are
//! modelled here as no-op traits so call sites can keep the same shape, but
//! nothing in the algorithm depends on them.
//!
//! `// NOTE(kicad parity):` the `Settings()`/`VisibleViewArea()` accessors that
//! forwarded to the router are dropped — settings are read from the `World`
//! and the visible view area is a UI concept with no role in the geometry.

use kicad_math::Box2I;

/// `PNS::DEBUG_DECORATOR` — visual debugging side-channel. All methods are
/// no-ops here; the C++ uses it only through the `PNS_DBG` macro for drawing.
pub trait DebugDecorator {
    /// `Message`
    fn message(&self, _msg: &str) {}
}

/// A debug decorator that does nothing (the default).
#[derive(Default, Clone, Copy)]
pub struct NullDebugDecorator;

impl DebugDecorator for NullDebugDecorator {}

/// `PNS::LOGGER` — geometry/event logging side-channel. No-op here.
pub trait Logger {}

/// A logger that does nothing (the default).
#[derive(Default, Clone, Copy)]
pub struct NullLogger;

impl Logger for NullLogger {}

/// `PNS::ALGO_BASE` — common plumbing for the P&S algorithms.
///
/// The router-backed `Settings()`/`VisibleViewArea()` are not modelled (see
/// the module docs); what remains is the optional logger/debug-decorator
/// slots, kept so algorithm structs that embed an `AlgoBase` can be configured
/// the same way as the C++.
#[derive(Default)]
pub struct AlgoBase {
    /// `m_debugDecorator`; `None` ≡ the C++ null pointer (drawing disabled).
    debug_decorator: Option<Box<dyn DebugDecorator>>,
    /// `m_logger`.
    logger: Option<Box<dyn Logger>>,
    /// `VisibleViewArea()` returns this; defaults to an empty box.
    visible_view_area: Box2I,
}

impl AlgoBase {
    pub fn new() -> Self {
        AlgoBase::default()
    }

    /// `SetDebugDecorator`
    pub fn set_debug_decorator(&mut self, dbg: Box<dyn DebugDecorator>) {
        self.debug_decorator = Some(dbg);
    }

    /// `Dbg()`
    pub fn dbg(&self) -> Option<&dyn DebugDecorator> {
        self.debug_decorator.as_deref()
    }

    /// `SetLogger`
    pub fn set_logger(&mut self, logger: Box<dyn Logger>) {
        self.logger = Some(logger);
    }

    /// `Logger()`
    pub fn logger(&self) -> Option<&dyn Logger> {
        self.logger.as_deref()
    }

    pub fn set_visible_view_area(&mut self, area: Box2I) {
        self.visible_view_area = area;
    }

    /// `VisibleViewArea()`
    pub fn visible_view_area(&self) -> &Box2I {
        &self.visible_view_area
    }
}
