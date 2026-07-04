//! Port of `include/view/view_item.h` + `common/view/view_item.cpp`
//! (`KIGFX::VIEW_ITEM`).
//!
//! The C++ class carries an intrusive `VIEW_ITEM_DATA*` back-pointer into the
//! owning `VIEW`; in this port that per-item data lives in an arena inside
//! [`crate::view::View`], keyed by [`crate::view::ViewItemHandle`]. See
//! `COVERAGE.md` § "Ownership model".

use std::any::Any;

use kicad_math::Box2I;

use crate::view::View;

/// `VIEW_UPDATE_FLAGS` (view_item.h:51-60) — how severely the appearance of
/// the item has been changed.
pub mod update_flags {
    /// No updates are required.
    pub const NONE: i32 = 0x00;
    /// Visibility flag has changed.
    pub const APPEARANCE: i32 = 0x01;
    /// Color has changed.
    pub const COLOR: i32 = 0x02;
    /// Position or shape has changed.
    pub const GEOMETRY: i32 = 0x04;
    /// Layers have changed.
    pub const LAYERS: i32 = 0x08;
    /// Item is being added to the view.
    pub const INITIAL_ADD: i32 = 0x10;
    /// Item needs to be redrawn.
    pub const REPAINT: i32 = 0x20;
    /// All except INITIAL_ADD.
    pub const ALL: i32 = 0xef;
}

/// `VIEW_VISIBILITY_FLAGS` (view_item.h:65-72).
pub mod visibility_flags {
    /// Item is visible (in general).
    pub const VISIBLE: i32 = 0x01;
    /// Item is temporarily hidden (usually in favor of being drawn from an
    /// overlay, such as a selection). Overrides `VISIBLE`.
    pub const HIDDEN: i32 = 0x02;
    /// Item is temporarily hidden from being drawn on an overlay.
    pub const OVERLAY_HIDDEN: i32 = 0x04;
}

/// `VIEW_ITEM::LOD_HIDE` — return this from [`ViewItem::view_get_lod`] to
/// hide the item unconditionally (view_item.h:180).
pub const LOD_HIDE: f64 = f64::MAX;

/// `VIEW_ITEM::LOD_SHOW` — return this from [`ViewItem::view_get_lod`] to
/// show the item unconditionally (view_item.h:185).
pub const LOD_SHOW: f64 = 0.0;

/// An abstract base for objects that can be added to a [`View`]
/// (`KIGFX::VIEW_ITEM`).
///
/// Object-safe; board items implement it and are stored as
/// `Rc<dyn ViewItem>`. Nothing here is `Send`, matching the rest of kicad-rs.
pub trait ViewItem: 'static {
    /// `ViewBBox()` — bounding box of the item covering all its layers.
    fn view_bbox(&self) -> Box2I;

    /// `ViewGetLayers()` — all the VIEW layers the object is painted on.
    fn view_get_layers(&self) -> Vec<i32>;

    /// `ViewDraw( int, VIEW* )` — alternative drawing method used when there
    /// is no painter or the painter does not know how to paint this item.
    fn view_draw(&self, _layer: i32, _view: &View) {}

    /// `ViewGetLOD( int, VIEW* )` — the minimal VIEW scale that is
    /// sufficient for the item to be shown on the given layer
    /// ([`LOD_SHOW`] by default).
    fn view_get_lod(&self, _layer: i32, _view: &View) -> f64 {
        LOD_SHOW
    }

    /// `GetForcedTransparency()` — additional transparency for diff'ing
    /// items (a plain data member in C++; items supporting board-diff
    /// override this).
    fn forced_transparency(&self) -> f64 {
        0.0
    }

    /// `IsBOARD_ITEM()`.
    fn is_board_item(&self) -> bool {
        false
    }

    /// `IsSCH_ITEM()`.
    fn is_sch_item(&self) -> bool {
        false
    }

    /// Downcast support for painters (the C++ `PCB_PAINTER::Draw` casts
    /// `VIEW_ITEM*` to the concrete board types; Rust needs `Any`).
    fn as_any(&self) -> &dyn Any;
}

/// `VIEW_ITEM::lodScaleForThreshold( const VIEW*, int, int )`
/// (view_item.cpp:39-48): the scale at which `what_iu` would be drawn at the
/// same size as `threshold_iu` on screen.
///
/// NOTE(kicad parity): the C++ dereferences
/// `aView->GetPainter()->GetSettings()` unconditionally (crashing on a
/// painter-less view); we treat a missing painter as "not printing".
pub fn lod_scale_for_threshold(view: &View, what_iu: i32, threshold_iu: i32) -> f64 {
    let is_printing = view
        .painter_rc_opt()
        .map(|p| p.borrow().get_settings().is_printing())
        .unwrap_or(false);

    if is_printing {
        return LOD_SHOW;
    }

    if what_iu == 0 {
        return LOD_HIDE;
    }

    f64::from(threshold_iu) / f64::from(what_iu)
}
