//! Port of KiCad's VIEW system (`KIGFX::VIEW` and friends).
//!
//! C++ sources of truth (KiCad master at `/root/workspace/kicad`):
//!
//! | Rust module       | C++ source                                                        |
//! |-------------------|-------------------------------------------------------------------|
//! | [`view_item`]     | `include/view/view_item.h`, `common/view/view_item.cpp`          |
//! | [`view`]          | `include/view/view.h`, `common/view/view.cpp` (incl. `VIEW_ITEM_DATA`) |
//! | [`view_rtree`]    | `include/view/view_rtree.h` (over `rstar` instead of `KIRTREE`)   |
//! | [`view_group`]    | `include/view/view_group.h`, `common/view/view_group.cpp`        |
//! | [`view_overlay`]  | `include/view/view_overlay.h`, `common/view/view_overlay.cpp`    |
//! | [`painter`]       | `include/gal/painter.h`, `include/render_settings.h`, `common/render_settings.cpp` |
//! | [`layer_ids`]     | `include/layer_ids.h` (the subset the VIEW/render-settings code touches) |
//! | [`zoom_fit`]      | `common/tool/common_tools.cpp` (`COMMON_TOOLS::doZoomFit`)        |
//!
//! Placement deviation (documented in `COVERAGE.md`): `PAINTER` and
//! `RENDER_SETTINGS` live in KiCad's GAL library (`include/gal/painter.h`,
//! `common/render_settings.cpp`), but the already-frozen `kicad-gal` crate
//! must not change, so their port lives here in [`painter`].
//!
//! Ownership model (deviation from the C++ intrusive
//! `VIEW_ITEM::m_viewPrivData` pointer): items are registered with a [`view::View`]
//! as `Rc<dyn ViewItem>` and identified by a generational
//! [`view::ViewItemHandle`]; the per-item `VIEW_ITEM_DATA` lives in an arena
//! inside the `View`. See `COVERAGE.md` § "Ownership model".
//!
//! The whole crate is single-threaded (`Rc`/`RefCell`/`Cell`), i.e. `!Send`
//! tolerant like the rest of kicad-rs.

#![forbid(unsafe_code)]

pub mod layer_ids;
pub mod painter;
pub mod view;
pub mod view_group;
pub mod view_item;
pub mod view_overlay;
pub mod view_rtree;
pub mod zoom_fit;

pub use painter::{Painter, RenderSettings, SharedPainter};
pub use view::{SharedGal, View, ViewItemHandle};
pub use view_group::ViewGroup;
pub use view_item::{LOD_HIDE, LOD_SHOW, ViewItem, lod_scale_for_threshold};
pub use view_overlay::ViewOverlay;
pub use view_rtree::ViewRtree;
pub use zoom_fit::zoom_fit_screen;

// Re-export the GAL-side types that appear in this crate's public API.
pub use kicad_gal::{Gal, RenderTarget};
pub use kicad_settings::color4d::Color4d;
