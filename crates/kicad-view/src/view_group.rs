//! Port of `include/view/view_group.h` + `common/view/view_group.cpp`
//! (`KIGFX::VIEW_GROUP`) — extends [`ViewItem`] with the possibility of
//! grouping items into a single object drawn on one layer (in particular the
//! selection overlay).
//!
//! The group does not own its items in C++; here it holds `Rc` clones
//! (shared ownership), which is the closest non-dangling equivalent.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use kicad_math::Box2I;

use crate::layer_ids::{
    LAYER_ID_COUNT, LAYER_PAD_COPPER_START, LAYER_PAD_HOLEWALLS, LAYER_PAD_PLATEDHOLES,
    LAYER_POINT_START, LAYER_SELECT_OVERLAY, LAYER_VIA_COPPER_START, LAYER_ZONE_START,
    LAYER_CLEARANCE_START, is_clearance_layer, is_pad_copper_layer, is_points_layer,
    is_via_copper_layer, is_zone_fill_layer,
};
use crate::view::View;
use crate::view_item::{LOD_HIDE, ViewItem};

/// `KIGFX::VIEW_GROUP`.
pub struct ViewGroup {
    /// `m_layer` — the single VIEW layer everything is displayed on.
    layer: Cell<i32>,
    /// `m_groupItems`.
    items: RefCell<Vec<Rc<dyn ViewItem>>>,
}

impl Default for ViewGroup {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewGroup {
    /// `VIEW_GROUP::VIEW_GROUP( VIEW* )` — defaults to
    /// `LAYER_SELECT_OVERLAY`.
    pub fn new() -> Self {
        ViewGroup {
            layer: Cell::new(LAYER_SELECT_OVERLAY),
            items: RefCell::new(Vec::new()),
        }
    }

    /// `VIEW_GROUP::SetLayer( int )`.
    pub fn set_layer(&self, layer: i32) {
        self.layer.set(layer);
    }

    /// Current group layer.
    pub fn layer(&self) -> i32 {
        self.layer.get()
    }

    /// `VIEW_GROUP::Add( VIEW_ITEM* )`.
    pub fn add(&self, item: Rc<dyn ViewItem>) {
        self.items.borrow_mut().push(item);
    }

    /// `VIEW_GROUP::Remove( VIEW_ITEM* )` — pointer-identity removal.
    pub fn remove(&self, item: &Rc<dyn ViewItem>) {
        self.items
            .borrow_mut()
            .retain(|i| !Rc::ptr_eq(i, item));
    }

    /// `VIEW_GROUP::Clear()`.
    pub fn clear(&self) {
        self.items.borrow_mut().clear();
    }

    /// `VIEW_GROUP::GetSize()`.
    pub fn size(&self) -> usize {
        self.items.borrow().len()
    }

    /// `VIEW_GROUP::GetItem( unsigned int )`.
    pub fn item(&self, idx: usize) -> Option<Rc<dyn ViewItem>> {
        self.items.borrow().get(idx).cloned()
    }

    /// Snapshot of the member list (`updateDrawList()` in C++, which just
    /// returns `m_groupItems` in the base class).
    pub fn items(&self) -> Vec<Rc<dyn ViewItem>> {
        self.items.borrow().clone()
    }

    /// `VIEW_GROUP::FreeItems()` — in C++ this deletes the raw pointers;
    /// with `Rc` ownership it reduces to `Clear()`.
    pub fn free_items(&self) {
        self.clear();
    }
}

impl ViewItem for ViewGroup {
    /// `VIEW_GROUP::ViewBBox()` — merged bbox of the members, or the maximum
    /// box when empty.
    fn view_bbox(&self) -> Box2I {
        let items = self.items.borrow();
        let mut bb = Box2I::default();

        if items.is_empty() {
            bb.set_maximum();
        } else {
            bb = items[0].view_bbox();

            for item in items.iter() {
                let other = item.view_bbox();
                bb.merge(&other);
            }
        }

        bb
    }

    /// `VIEW_GROUP::ViewGetLayers()` — everything is displayed on a single
    /// layer.
    fn view_get_layers(&self) -> Vec<i32> {
        vec![self.layer.get()]
    }

    /// `VIEW_GROUP::ViewDraw( int, VIEW* )` (view_group.cpp:115-212).
    fn view_draw(&self, _layer: i32, view: &View) {
        let gal = view.gal_rc();
        let painter = view.painter_rc();
        let is_selection = self.layer.get() == LAYER_SELECT_OVERLAY;

        let draw_list = self.items();

        // Build a list of layers used by the items in the group
        // (std::map ⇒ ordered keys).
        let mut layer_item_map: BTreeMap<i32, Vec<Rc<dyn ViewItem>>> = BTreeMap::new();

        for item in &draw_list {
            if view.is_hidden_on_overlay_item(item) {
                continue;
            }

            for layer in item.view_get_layers() {
                // NOTE(kicad parity): the C++ check is `layer <= LAYER_ID_COUNT`
                // — no lower bound, and `<=` not `<` (view_group.cpp:135).
                if layer > LAYER_ID_COUNT {
                    continue; // wxCHECK2_MSG "Invalid item layer"
                }
                layer_item_map.entry(layer).or_default().push(Rc::clone(item));
            }
        }

        if layer_item_map.is_empty() {
            return;
        }

        let mut layers: Vec<i32> = layer_item_map.keys().copied().collect();
        view.sort_layers(&mut layers);

        // Now draw the layers in sorted order.
        // GAL_SCOPED_ATTRS( LAYER_DEPTH ): restore the depth afterwards.
        let saved_depth = gal.borrow().state().layer_depth;

        for layer in layers {
            let mut draw = view.is_layer_visible(layer);

            if is_zone_fill_layer(layer) {
                // Solid-area visibility must follow the zone layer.
                draw = view.is_layer_visible(layer - LAYER_ZONE_START);
            } else if is_pad_copper_layer(layer) {
                draw = view.is_layer_visible(layer - LAYER_PAD_COPPER_START);
            } else if is_via_copper_layer(layer) {
                draw = view.is_layer_visible(layer - LAYER_VIA_COPPER_START);
            } else if is_clearance_layer(layer) {
                draw = view.is_layer_visible(layer - LAYER_CLEARANCE_START);
            } else if is_points_layer(layer) {
                draw = view.is_layer_visible(layer - LAYER_POINT_START);
            }

            if is_selection && (layer == LAYER_PAD_PLATEDHOLES || layer == LAYER_PAD_HOLEWALLS) {
                draw = true;
            }

            if draw {
                gal.borrow_mut().advance_depth();

                for item in &layer_item_map[&layer] {
                    // Ignore the LOD scale for selected items, but don't
                    // ignore things explicitly hidden.
                    if item.view_get_lod(layer, view) == LOD_HIDE {
                        continue;
                    }

                    let drawn = painter
                        .borrow_mut()
                        .draw(item.as_ref(), layer, &mut *gal.borrow_mut());

                    if !drawn {
                        item.view_draw(layer, view); // Alternative drawing method.
                    }
                }
            }
        }

        gal.borrow_mut().set_layer_depth(saved_depth);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
