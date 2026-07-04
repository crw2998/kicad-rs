//! Port of `include/view/view.h` + `common/view/view.cpp` (`KIGFX::VIEW`
//! and the private `VIEW_ITEM_DATA`).
//!
//! Ownership model (deviation, see `COVERAGE.md`): the C++ couples items to
//! the view through an intrusive `VIEW_ITEM::m_viewPrivData` pointer and the
//! `VIEW::OnDestroy` hack. Here items are `Rc<dyn ViewItem>` registered in a
//! generational arena inside the `View`; registration returns a
//! [`ViewItemHandle`], and the per-item `VIEW_ITEM_DATA` lives in the arena
//! slot. `Rc` pointer identity doubles as the C++ pointer identity
//! ([`View::handle_for`]).
//!
//! The GAL and PAINTER are shared single-threaded handles
//! (`Rc<RefCell<dyn ...>>`), mirroring the C++ raw `m_gal` / `m_painter`
//! pointers (`SetGAL` / `SetPainter`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use kicad_gal::definitions::TARGETS_NUMBER;
use kicad_gal::{Gal, RenderTarget};
use kicad_math::{Box2D, Box2I, Vector2D, Vector2I, box2::box2i_safe};

use crate::painter::SharedPainter;
use crate::view_group::ViewGroup;
use crate::view_item::{ViewItem, update_flags, visibility_flags};
use crate::view_overlay::ViewOverlay;
use crate::view_rtree::ViewRtree;

/// Shared handle to a GAL backend (the C++ `GAL*` member).
pub type SharedGal = Rc<RefCell<dyn Gal>>;

/// `VIEW::VIEW_MAX_LAYERS` — maximum number of layers that may be shown.
pub const VIEW_MAX_LAYERS: i32 = kicad_gal::definitions::MAX_LAYERS_FOR_VIEW;

/// `VIEW::TOP_LAYER_MODIFIER` — rendering order modifier for layers that are
/// marked as top layers.
pub const TOP_LAYER_MODIFIER: i32 = -kicad_gal::definitions::MAX_LAYERS_FOR_VIEW;

/// Handle identifying an item registered with a [`View`] (replaces the C++
/// `VIEW_ITEM*` identity). Generational: handles to removed items go stale
/// instead of dangling.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub struct ViewItemHandle {
    pub(crate) index: u32,
    pub(crate) generation: u32,
}

/// The `VIEW_ITEM_DATA` payload (view.cpp:56-226) stored in the arena slot.
///
/// `flags` / `required_update` use `Cell` because `VIEW::Update()` is const
/// in C++ (with a `mutable` pending flag) and is called during the draw pass.
struct ItemEntry {
    item: Rc<dyn ViewItem>,
    /// `m_flags` — visibility flags.
    flags: Cell<i32>,
    /// `m_requiredUpdate`.
    required_update: Cell<i32>,
    /// `m_drawPriority` — order to draw this item in a layer, lowest first.
    draw_priority: i32,
    /// `m_layers` — layer numbers used by the item (as saved by `saveLayers`).
    layers: Vec<i32>,
    /// `m_bbox` — cached inserted bbox for faster removals.
    bbox: Box2I,
    /// `m_groups` — layer_number:group_id pairs for each cached layer.
    groups: Vec<(i32, i32)>,
    /// Whether the item made it into `m_allItems` (C++ skips items whose
    /// `ViewGetLayers()` is empty at `Add()` time; they stay registered but
    /// are invisible to `UpdateItems`/`UpdateAllItems`).
    in_all_items: bool,
}

impl ItemEntry {
    /// `VIEW_ITEM_DATA::isRenderable()` — exact equality with VISIBLE.
    fn is_renderable(&self) -> bool {
        self.flags.get() == visibility_flags::VISIBLE
    }

    /// `VIEW_ITEM_DATA::getGroup( int )`.
    fn get_group(&self, layer: i32) -> i32 {
        for (l, g) in &self.groups {
            if *l == layer {
                return *g;
            }
        }
        -1
    }

    /// `VIEW_ITEM_DATA::setGroup( int, int )`.
    fn set_group(&mut self, layer: i32, group: i32) {
        for (l, g) in &mut self.groups {
            if *l == layer {
                *g = group;
                return;
            }
        }
        self.groups.push((layer, group));
    }

    /// `VIEW_ITEM_DATA::deleteGroups()`.
    fn delete_groups(&mut self) {
        self.groups.clear();
    }
}

struct Slot {
    generation: u32,
    entry: Option<ItemEntry>,
}

/// `VIEW::VIEW_LAYER` (view.h:781-803).
pub struct ViewLayer {
    /// Is the layer to be rendered?
    pub visible: bool,
    /// Is the layer display only (not returned by hit-test queries)?
    pub display_only: bool,
    /// Layer should be drawn differentially over lower layers.
    pub diff_layer: bool,
    /// Layer should be drawn separately to not delete lower layers.
    pub has_negatives: bool,
    /// R-tree indexing all items on this layer.
    pub items: ViewRtree,
    /// Rendering order of this layer (smaller = drawn later = on top).
    pub rendering_order: i32,
    /// Layer ID.
    pub id: i32,
    /// Where the layer should be rendered.
    pub target: RenderTarget,
    /// Layers that have to be enabled to show this layer.
    pub required_layers: std::collections::BTreeSet<i32>,
}

fn target_index(target: RenderTarget) -> usize {
    // RENDER_TARGET enum order (gal/definitions.h).
    match target {
        RenderTarget::Cached => 0,
        RenderTarget::Noncached => 1,
        RenderTarget::Overlay => 2,
        RenderTarget::Temp => 3,
    }
}

fn box2i_eq(a: &Box2I, b: &Box2I) -> bool {
    a.get_origin() == b.get_origin() && a.get_size() == b.get_size()
}

fn valid_layer(layer: i32) -> bool {
    (0..VIEW_MAX_LAYERS).contains(&layer)
}

fn rc_key(item: &Rc<dyn ViewItem>) -> usize {
    // Rc data-pointer identity, the analogue of the C++ VIEW_ITEM* identity.
    Rc::as_ptr(item) as *const () as usize
}

/// `KIGFX::VIEW` — holds a (potentially large) number of [`ViewItem`]s and
/// renders them on a graphics device provided by the GAL.
pub struct View {
    /// `m_preview` + its registration handle.
    preview: Option<(ViewItemHandle, Rc<ViewGroup>)>,
    /// `m_ownedItems`.
    owned_items: Vec<Rc<dyn ViewItem>>,
    /// `m_enableOrderModifier`.
    enable_order_modifier: bool,
    /// `m_layers` — all `VIEW_MAX_LAYERS` layers, indexed by id (the C++ map
    /// is fully pre-populated in the ctor, so a Vec is equivalent).
    layers: Vec<ViewLayer>,
    /// `m_orderedLayers` — layer ids sorted by `compareRenderingOrder`.
    ordered_layers: Vec<i32>,
    /// `m_allItems` + `VIEW_ITEM_DATA` arena.
    slots: Vec<Slot>,
    free_slots: Vec<u32>,
    /// `Rc` pointer identity → handle (C++ reaches the data through the
    /// intrusive item pointer instead).
    item_index: HashMap<usize, ViewItemHandle>,
    /// `m_topLayers`.
    top_layers: std::collections::BTreeSet<i32>,
    /// `m_center`.
    center: Vector2D,
    /// `m_scale`.
    scale: f64,
    /// `m_boundary`.
    boundary: Box2D,
    min_scale: f64,
    max_scale: f64,
    mirror_x: bool,
    mirror_y: bool,
    /// `m_layerVisibilityCache` / `m_layerCachedFlagCache`.
    layer_visibility_cache: Vec<bool>,
    layer_cached_flag_cache: Vec<bool>,
    /// `m_painter`.
    painter: Option<SharedPainter>,
    /// `m_gal`.
    gal: Option<SharedGal>,
    /// `m_dirtyTargets`.
    dirty_targets: [bool; TARGETS_NUMBER],
    /// `m_useDrawPriority`.
    use_draw_priority: bool,
    /// `m_nextDrawPriority`.
    next_draw_priority: i32,
    /// `m_reverseDrawOrder`.
    reverse_draw_order: bool,
    /// `m_hasPendingItemUpdates` (mutable in C++, set from const `Update`).
    has_pending_item_updates: Cell<bool>,
}

impl Default for View {
    fn default() -> Self {
        Self::new()
    }
}

impl View {
    /// `VIEW::VIEW()` (view.cpp:242-295).
    pub fn new() -> Self {
        // "Set m_boundary to define the max area size" — the C++ computes
        // the bounds from std::numeric_limits<int>: lowest()/2 (int division,
        // epsilon() == 0 for int) and max().
        let pos = f64::from(i32::MIN / 2);
        let size = f64::from(i32::MAX);
        let mut boundary = Box2D::default();
        boundary.set_origin(Vector2D::new(pos, pos));
        boundary.set_size(size, size);

        let mut layers = Vec::with_capacity(VIEW_MAX_LAYERS as usize);

        for id in 0..VIEW_MAX_LAYERS {
            layers.push(ViewLayer {
                visible: true,
                display_only: false,
                diff_layer: false,
                has_negatives: false,
                items: ViewRtree::new(),
                rendering_order: id,
                id,
                target: RenderTarget::Cached,
                required_layers: std::collections::BTreeSet::new(),
            });
        }

        let mut view = View {
            preview: None,
            owned_items: Vec::new(),
            enable_order_modifier: true,
            layers,
            ordered_layers: Vec::new(),
            slots: Vec::new(),
            free_slots: Vec::new(),
            item_index: HashMap::new(),
            top_layers: std::collections::BTreeSet::new(),
            center: Vector2D::new(0.0, 0.0),
            scale: 4.0,
            boundary,
            min_scale: 0.2,
            max_scale: 50000.0,
            mirror_x: false,
            mirror_y: false,
            layer_visibility_cache: vec![false; VIEW_MAX_LAYERS as usize],
            layer_cached_flag_cache: vec![false; VIEW_MAX_LAYERS as usize],
            painter: None,
            gal: None,
            dirty_targets: [false; TARGETS_NUMBER],
            use_draw_priority: false,
            next_draw_priority: 0,
            reverse_draw_order: false,
            has_pending_item_updates: Cell::new(false),
        };

        // Redraw everything at the beginning.
        view.mark_dirty();
        view.sort_ordered_layers();
        view.init_preview();
        view
    }

    // ------------------------------------------------------------------
    // Item registration (Add / AddBatch / Remove / Clear)
    // ------------------------------------------------------------------

    /// `VIEW::Add( VIEW_ITEM*, int )` with `aDrawPriority = -1`.
    pub fn add(&mut self, item: Rc<dyn ViewItem>) -> ViewItemHandle {
        self.add_with_priority(item, -1)
    }

    /// `VIEW::Add( VIEW_ITEM*, int )` — set `draw_priority` to -1 to assign
    /// sequential priorities. Panics when the item is already registered
    /// (the C++ wxASSERTs "Already in a different view!" and would corrupt
    /// its bookkeeping on a same-view double add).
    pub fn add_with_priority(&mut self, item: Rc<dyn ViewItem>, mut draw_priority: i32) -> ViewItemHandle {
        assert!(
            !self.item_index.contains_key(&rc_key(&item)),
            "VIEW::Add: item is already in the view"
        );

        if draw_priority < 0 {
            draw_priority = self.next_draw_priority;
            self.next_draw_priority += 1;
        }

        let bbox = item.view_bbox();
        let mut layers = item.view_get_layers();
        layers.retain(|layer| valid_layer(*layer));

        // Diagnostic insertion trace (`KICAD_VIEW_TRACE=1`), for parity
        // debugging against pcbnew's VIEW inputs.
        if std::env::var_os("KICAD_VIEW_TRACE").is_some() {
            eprintln!(
                "VIEWTRACE add bbox=({},{},{},{}) layers={:?}",
                bbox.get_x(),
                bbox.get_y(),
                bbox.get_right(),
                bbox.get_bottom(),
                layers
            );
        }

        let handle = self.alloc_slot(ItemEntry {
            item,
            flags: Cell::new(visibility_flags::VISIBLE),
            required_update: Cell::new(update_flags::NONE),
            draw_priority,
            layers: Vec::new(),
            bbox,
            groups: Vec::new(),
            in_all_items: false,
        });

        if layers.is_empty() {
            // C++ returns before pushing to m_allItems: the item stays
            // registered but never enters the R-trees or the update loop.
            return handle;
        }

        {
            let entry = self.entry_mut(handle).expect("fresh slot");
            entry.layers = layers.clone();
            entry.in_all_items = true;
        }

        for layer in layers {
            let l = &mut self.layers[layer as usize];
            l.items.insert(handle, &bbox);
            let target = l.target;
            self.mark_target_dirty(target);
        }

        self.set_visible(handle, true);
        self.update_with_flags(handle, update_flags::INITIAL_ADD);
        handle
    }

    /// `VIEW::AddBatch( const std::vector<VIEW_ITEM*>& )` — bulk add.
    pub fn add_batch(&mut self, items: Vec<Rc<dyn ViewItem>>) -> Vec<ViewItemHandle> {
        // Phase 1: register all items and collect per-layer data.
        let mut handles = Vec::with_capacity(items.len());
        let mut layer_bulk: HashMap<i32, Vec<(ViewItemHandle, Box2I)>> = HashMap::new();

        for item in items {
            let draw_priority = self.next_draw_priority;
            self.next_draw_priority += 1;

            let bbox = item.view_bbox();
            let mut layers = item.view_get_layers();
            layers.retain(|layer| valid_layer(*layer));

            let handle = self.alloc_slot(ItemEntry {
                item,
                flags: Cell::new(visibility_flags::VISIBLE),
                required_update: Cell::new(update_flags::NONE),
                draw_priority,
                layers: Vec::new(),
                bbox,
                groups: Vec::new(),
                in_all_items: false,
            });

            if layers.is_empty() {
                handles.push(handle);
                continue;
            }

            {
                let entry = self.entry_mut(handle).expect("fresh slot");
                entry.layers = layers.clone();
                entry.in_all_items = true;
            }

            for layer in layers {
                layer_bulk.entry(layer).or_default().push((handle, bbox));
            }

            handles.push(handle);
        }

        // Phase 2: bulk load each layer's R-tree.
        for (layer_id, bulk) in &layer_bulk {
            let l = &mut self.layers[*layer_id as usize];
            l.items.bulk_load(bulk);
            let target = l.target;
            self.mark_target_dirty(target);
        }

        // Phase 3: set visibility and queue initial invalidation.
        for handle in &handles {
            if self.entry(*handle).map(|e| e.in_all_items) != Some(true) {
                continue;
            }
            self.set_visible(*handle, true);
            self.update_with_flags(*handle, update_flags::INITIAL_ADD);
        }

        handles
    }

    /// `VIEW::Remove( VIEW_ITEM* )` — the caller keeps (or drops) its `Rc`.
    ///
    /// NOTE(kicad parity): C++ nulls the `m_allItems` slot and defragments
    /// every 4096 removals; the arena frees the slot immediately (the handle
    /// goes stale via its generation).
    pub fn remove(&mut self, handle: ViewItemHandle) {
        let Some(entry) = self.entry(handle) else {
            return;
        };

        entry.required_update.set(update_flags::NONE);
        let layers = entry.layers.clone();
        let bbox = entry.bbox;
        let key = rc_key(&entry.item);
        let groups = entry.groups.clone();

        for layer in &layers {
            let l = &mut self.layers[*layer as usize];
            l.items.remove(handle, Some(&bbox));
            let target = l.target;
            self.mark_target_dirty(target);
        }

        // Clear the GAL cache.
        if let Some(gal) = &self.gal {
            for (_, group) in groups {
                if group >= 0 {
                    gal.borrow_mut().delete_group(group);
                }
            }
        }

        self.item_index.remove(&key);
        let slot = &mut self.slots[handle.index as usize];
        slot.entry = None;
        slot.generation = slot.generation.wrapping_add(1);
        self.free_slots.push(handle.index);
    }

    /// `VIEW::Clear()` — remove all items from the view.
    ///
    /// NOTE(kicad parity): C++ leaves `m_preview` allocated but unregistered
    /// (dead until `InitPreview()`); here the preview is dropped —
    /// call [`View::init_preview`] to restore it.
    pub fn clear(&mut self) {
        for slot in &mut self.slots {
            if slot.entry.take().is_some() {
                slot.generation = slot.generation.wrapping_add(1);
            }
        }
        self.free_slots = (0..self.slots.len() as u32).rev().collect();
        self.item_index.clear();
        self.preview = None;

        for layer in &mut self.layers {
            layer.items.remove_all();
        }

        self.next_draw_priority = 0;

        if let Some(gal) = &self.gal {
            gal.borrow_mut().clear_cache();
        }
    }

    fn alloc_slot(&mut self, entry: ItemEntry) -> ViewItemHandle {
        let key = rc_key(&entry.item);
        let handle = if let Some(index) = self.free_slots.pop() {
            let slot = &mut self.slots[index as usize];
            slot.entry = Some(entry);
            ViewItemHandle {
                index,
                generation: slot.generation,
            }
        } else {
            let index = self.slots.len() as u32;
            self.slots.push(Slot {
                generation: 0,
                entry: Some(entry),
            });
            ViewItemHandle {
                index,
                generation: 0,
            }
        };
        self.item_index.insert(key, handle);
        handle
    }

    fn entry(&self, handle: ViewItemHandle) -> Option<&ItemEntry> {
        let slot = self.slots.get(handle.index as usize)?;
        if slot.generation != handle.generation {
            return None;
        }
        slot.entry.as_ref()
    }

    fn entry_mut(&mut self, handle: ViewItemHandle) -> Option<&mut ItemEntry> {
        let slot = self.slots.get_mut(handle.index as usize)?;
        if slot.generation != handle.generation {
            return None;
        }
        slot.entry.as_mut()
    }

    /// Look up the handle for a registered item by `Rc` pointer identity
    /// (the C++ reaches `VIEW_ITEM_DATA` through the item pointer).
    pub fn handle_for(&self, item: &Rc<dyn ViewItem>) -> Option<ViewItemHandle> {
        self.item_index.get(&rc_key(item)).copied()
    }

    /// Access to a registered item.
    pub fn item(&self, handle: ViewItemHandle) -> Option<Rc<dyn ViewItem>> {
        self.entry(handle).map(|e| Rc::clone(&e.item))
    }

    /// All live handles (test/tool helper; C++ iterates `m_allItems`).
    pub fn handles(&self) -> Vec<ViewItemHandle> {
        self.slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.entry.is_some())
            .map(|(i, s)| ViewItemHandle {
                index: i as u32,
                generation: s.generation,
            })
            .collect()
    }

    // ------------------------------------------------------------------
    // Queries
    // ------------------------------------------------------------------

    /// `VIEW::Query( const BOX2I&, std::vector<LAYER_ITEM_PAIR>& )` — find
    /// all visible items that touch or are within `rect`, sorted so items on
    /// top of the rendering stack come first.
    pub fn query(&self, rect: &Box2I) -> Vec<(ViewItemHandle, i32)> {
        let mut result = Vec::new();

        // Execute queries in reverse order, so that items that are on top of
        // the rendering stack are returned first.
        for layer_id in self.ordered_layers.iter().rev() {
            let layer = &self.layers[*layer_id as usize];

            // Ignore layers that do not contain actual items.
            if layer.display_only || !layer.visible {
                continue;
            }

            layer.items.query(rect, |handle| {
                result.push((handle, layer.id));
                true
            });
        }

        result
    }

    /// `VIEW::Query( const BOX2I&, const std::function<bool( VIEW_ITEM* )>& )`
    /// — run `func` on all visible items touching `rect`; return `false`
    /// from `func` to end the query (per-layer, as in C++).
    pub fn query_visitor<F>(&self, rect: &Box2I, mut func: F)
    where
        F: FnMut(ViewItemHandle) -> bool,
    {
        for layer_id in &self.ordered_layers {
            let layer = &self.layers[*layer_id as usize];

            if layer.display_only || !layer.visible {
                continue;
            }

            layer.items.query(rect, &mut func);
        }
    }

    // ------------------------------------------------------------------
    // Item visibility / update flags
    // ------------------------------------------------------------------

    /// `VIEW::SetVisible( VIEW_ITEM*, bool )`.
    pub fn set_visible(&mut self, handle: ViewItemHandle, visible: bool) {
        let Some(entry) = self.entry(handle) else {
            return;
        };

        let cur_visible = entry.flags.get() & visibility_flags::VISIBLE != 0;

        if cur_visible != visible {
            if visible {
                entry.flags.set(entry.flags.get() | visibility_flags::VISIBLE);
            } else {
                entry.flags.set(entry.flags.get() & !visibility_flags::VISIBLE);
            }

            self.update_with_flags(handle, update_flags::APPEARANCE | update_flags::COLOR);
        }
    }

    /// `VIEW::Hide( VIEW_ITEM*, bool, bool )` — temporarily hide the item
    /// (e.g. for overlaying).
    pub fn hide(&mut self, handle: ViewItemHandle, hide: bool, hide_overlay: bool) {
        let Some(entry) = self.entry(handle) else {
            return;
        };

        if entry.flags.get() & visibility_flags::VISIBLE == 0 {
            return;
        }

        if hide_overlay {
            entry.flags.set(entry.flags.get() | visibility_flags::OVERLAY_HIDDEN);
        }

        if hide {
            entry.flags.set(entry.flags.get() | visibility_flags::HIDDEN);
        } else {
            entry.flags.set(
                entry.flags.get() & !(visibility_flags::HIDDEN | visibility_flags::OVERLAY_HIDDEN),
            );
        }

        self.update_with_flags(handle, update_flags::APPEARANCE);
    }

    /// `VIEW::IsVisible( const VIEW_ITEM* )`.
    pub fn is_visible(&self, handle: ViewItemHandle) -> bool {
        self.entry(handle)
            .map(|e| e.flags.get() & visibility_flags::VISIBLE != 0)
            .unwrap_or(false)
    }

    /// `VIEW::IsHiddenOnOverlay( const VIEW_ITEM* )`.
    pub fn is_hidden_on_overlay(&self, handle: ViewItemHandle) -> bool {
        self.entry(handle)
            .map(|e| e.flags.get() & visibility_flags::OVERLAY_HIDDEN != 0)
            .unwrap_or(false)
    }

    /// Item-pointer flavor of `IsHiddenOnOverlay` (used by `VIEW_GROUP`,
    /// whose children may not be registered with the view).
    pub fn is_hidden_on_overlay_item(&self, item: &Rc<dyn ViewItem>) -> bool {
        self.handle_for(item)
            .map(|h| self.is_hidden_on_overlay(h))
            .unwrap_or(false)
    }

    /// `VIEW::HasItem( const VIEW_ITEM* )`.
    pub fn has_item(&self, handle: ViewItemHandle) -> bool {
        self.entry(handle).is_some()
    }

    /// `VIEW::Update( const VIEW_ITEM* )` — defaults to `ALL`.
    pub fn update(&self, handle: ViewItemHandle) {
        self.update_with_flags(handle, update_flags::ALL);
    }

    /// `VIEW::Update( const VIEW_ITEM*, int )` — queue a deferred item
    /// update (const in C++, hence `&self` + `Cell`s).
    pub fn update_with_flags(&self, handle: ViewItemHandle, flags: i32) {
        let Some(entry) = self.entry(handle) else {
            return;
        };

        debug_assert!(flags != update_flags::NONE);

        entry.required_update.set(entry.required_update.get() | flags);
        self.has_pending_item_updates.set(true);
    }

    // ------------------------------------------------------------------
    // Layer table
    // ------------------------------------------------------------------

    /// `VIEW::SetRequired( int, int, bool )` — mark `required_id` as
    /// required for `layer_id`.
    pub fn set_required(&mut self, layer_id: i32, required_id: i32, required: bool) {
        if !valid_layer(layer_id) || !valid_layer(required_id) {
            return; // wxCHECK
        }

        if required {
            self.layers[layer_id as usize].required_layers.insert(required_id);
        } else {
            // NOTE(kicad parity): the C++ erases `aRequired` (the bool, which
            // converts to layer id 0) instead of `aRequiredId` — view.cpp:487.
            // Ported bug-for-bug.
            self.layers[layer_id as usize].required_layers.remove(&i32::from(required));
        }
    }

    /// `VIEW::SetLayerVisible( int, bool )`.
    pub fn set_layer_visible(&mut self, layer: i32, visible: bool) {
        if !valid_layer(layer) {
            return;
        }

        let l = &mut self.layers[layer as usize];

        if l.visible != visible {
            // Target has to be redrawn after changing its visibility.
            let target = l.target;
            l.visible = visible;
            self.mark_target_dirty(target);
        }
    }

    /// `VIEW::IsLayerVisible( int )`.
    pub fn is_layer_visible(&self, layer: i32) -> bool {
        if !valid_layer(layer) {
            return false;
        }
        self.layers[layer as usize].visible
    }

    /// `VIEW::IsLayerVisibleCached( int )` — cached visibility, only valid
    /// during/after a redraw pass.
    pub fn is_layer_visible_cached(&self, layer: i32) -> bool {
        self.layer_visibility_cache[layer as usize]
    }

    /// `VIEW::SetLayerDiff( int, bool )`.
    pub fn set_layer_diff(&mut self, layer: i32, diff: bool) {
        if !valid_layer(layer) {
            return;
        }

        let l = &mut self.layers[layer as usize];

        if l.diff_layer != diff {
            let target = l.target;
            l.diff_layer = diff;
            self.mark_target_dirty(target);
        }
    }

    /// `VIEW::SetLayerHasNegatives( int, bool )`.
    pub fn set_layer_has_negatives(&mut self, layer: i32, negatives: bool) {
        if !valid_layer(layer) {
            return;
        }

        let l = &mut self.layers[layer as usize];

        if l.has_negatives != negatives {
            let target = l.target;
            l.has_negatives = negatives;
            self.mark_target_dirty(target);
        }
    }

    /// `VIEW::SetLayerDisplayOnly( int, bool )`.
    pub fn set_layer_display_only(&mut self, layer: i32, display_only: bool) {
        if !valid_layer(layer) {
            return;
        }
        self.layers[layer as usize].display_only = display_only;
    }

    /// `VIEW::SetLayerTarget( int, RENDER_TARGET )`.
    pub fn set_layer_target(&mut self, layer: i32, target: RenderTarget) {
        if !valid_layer(layer) {
            return;
        }
        self.layers[layer as usize].target = target;
    }

    /// `VIEW::SetLayerOrder( int, int, bool )`.
    ///
    /// Despite the C++ doc comment, *smaller* rendering order means drawn
    /// later, i.e. on top (`SortLayers`' own doc has it right: descending =
    /// bottom to top).
    pub fn set_layer_order(&mut self, layer: i32, rendering_order: i32, auto_sort: bool) {
        self.layers[layer as usize].rendering_order = rendering_order;

        if auto_sort {
            self.sort_ordered_layers();
        }
    }

    /// `VIEW::GetLayerOrder( int )` — panics on an unknown layer like the
    /// C++ `map::at`.
    pub fn get_layer_order(&self, layer: i32) -> i32 {
        self.layers[layer as usize].rendering_order
    }

    /// `VIEW::SortOrderedLayers()`.
    pub fn sort_ordered_layers(&mut self) {
        self.ordered_layers = (0..VIEW_MAX_LAYERS).collect();

        // compareRenderingOrder (view.h:870-873): descending renderingOrder,
        // i.e. bottom-of-stack first. C++ uses std::sort (unspecified tie
        // order); we use a stable sort, so ties keep ascending-id order —
        // the order the map iteration fed into the sort.
        let layers = &self.layers;
        self.ordered_layers
            .sort_by(|a, b| layers[*b as usize].rendering_order.cmp(&layers[*a as usize].rendering_order));

        self.mark_dirty();
    }

    /// `VIEW::SortLayers( std::vector<int>& )` — sort layer ids into
    /// descending rendering order (draw order, bottom to top).
    pub fn sort_layers(&self, layer_ids: &mut [i32]) {
        layer_ids.sort_by_key(|id| std::cmp::Reverse(self.get_layer_order(*id)));
    }

    /// `VIEW::UpdateLayerColor( int )` — apply a new coloring scheme to the
    /// cached groups of one layer.
    pub fn update_layer_color(&mut self, layer: i32) {
        // There is no point in updating non-cached layers.
        if !self.is_cached(layer) {
            return;
        }

        let mut r = Box2I::default();
        r.set_maximum();

        let painter = self.painter_rc();
        let gal = self.gal_rc();
        let l = &self.layers[layer as usize];

        l.items.query(&r, |handle| {
            if let Some(entry) = self.entry(handle) {
                let color = painter.borrow().get_color(Some(entry.item.as_ref()), layer);
                let group = entry.get_group(layer);

                if group >= 0 {
                    gal.borrow_mut().change_group_color(group, color);
                }
            }
            true
        });

        let target = self.layers[layer as usize].target;
        self.mark_target_dirty(target);
    }

    /// `VIEW::UpdateAllLayersColor()`.
    pub fn update_all_layers_color(&mut self) {
        let painter = self.painter_rc();
        let gal = self.gal_rc();

        for slot in &self.slots {
            let Some(entry) = &slot.entry else { continue };

            for layer in &entry.layers {
                let color = painter.borrow().get_color(Some(entry.item.as_ref()), *layer);
                let group = entry.get_group(*layer);

                if group >= 0 {
                    gal.borrow_mut().change_group_color(group, color);
                }
            }
        }

        self.mark_dirty();
    }

    // ------------------------------------------------------------------
    // Top layers
    // ------------------------------------------------------------------

    /// `VIEW::GetTopLayer()`.
    pub fn get_top_layer(&self) -> i32 {
        self.top_layers.iter().next().copied().unwrap_or(0)
    }

    /// `VIEW::SetTopLayer( int, bool )` — display the layer on top (the
    /// caller must run [`View::update_all_layers_order`] afterwards, as in
    /// C++).
    pub fn set_top_layer(&mut self, layer: i32, enabled: bool) {
        if enabled {
            if self.top_layers.contains(&layer) {
                return;
            }

            self.top_layers.insert(layer);

            // Move the layer closer to front.
            if self.enable_order_modifier {
                self.layers[layer as usize].rendering_order += TOP_LAYER_MODIFIER;
            }
        } else {
            if !self.top_layers.contains(&layer) {
                return;
            }

            self.top_layers.remove(&layer);

            // Restore the previous rendering order.
            if self.enable_order_modifier {
                self.layers[layer as usize].rendering_order -= TOP_LAYER_MODIFIER;
            }
        }
    }

    /// `VIEW::EnableTopLayer( bool )`.
    pub fn enable_top_layer(&mut self, enable: bool) {
        if enable == self.enable_order_modifier {
            return;
        }

        self.enable_order_modifier = enable;

        let top: Vec<i32> = self.top_layers.iter().copied().collect();

        for layer in top {
            if enable {
                self.layers[layer as usize].rendering_order += TOP_LAYER_MODIFIER;
            } else {
                self.layers[layer as usize].rendering_order -= TOP_LAYER_MODIFIER;
            }
        }

        self.update_all_layers_order();
        self.update_all_layers_color();
    }

    /// `VIEW::ClearTopLayers()`.
    pub fn clear_top_layers(&mut self) {
        if self.enable_order_modifier {
            let top: Vec<i32> = self.top_layers.iter().copied().collect();

            for layer in top {
                self.layers[layer as usize].rendering_order -= TOP_LAYER_MODIFIER;
            }
        }

        self.top_layers.clear();
    }

    /// `VIEW::UpdateAllLayersOrder()`.
    pub fn update_all_layers_order(&mut self) {
        self.sort_ordered_layers();

        if let Some(gal) = self.gal.clone() {
            for slot in &self.slots {
                let Some(entry) = &slot.entry else { continue };

                for layer in &entry.layers {
                    let group = entry.get_group(*layer);

                    if group >= 0 {
                        gal.borrow_mut()
                            .change_group_depth(group, self.layers[*layer as usize].rendering_order);
                    }
                }
            }
        }

        self.mark_dirty();
    }

    // ------------------------------------------------------------------
    // GAL / painter wiring
    // ------------------------------------------------------------------

    /// `VIEW::SetGAL( GAL* )` — assign a rendering device for the view.
    pub fn set_gal(&mut self, gal: SharedGal) {
        let recache_groups = self.gal.is_some();
        self.gal = Some(gal);

        // Clear group numbers, so everything is going to be recached.
        if recache_groups {
            self.clear_group_cache();
        }

        // Every target has to be refreshed.
        self.mark_dirty();

        // Force the new GAL to display the current viewport.
        self.set_center(self.center);
        self.set_scale(self.scale);
        self.set_mirror(self.mirror_x, self.mirror_y);
    }

    /// `VIEW::GetGAL()` — panics when no GAL is assigned (the C++ would
    /// dereference a null pointer).
    pub fn gal_rc(&self) -> SharedGal {
        match &self.gal {
            Some(gal) => Rc::clone(gal),
            None => panic!("VIEW: no GAL assigned (call set_gal first)"),
        }
    }

    /// Non-panicking GAL access.
    pub fn gal_rc_opt(&self) -> Option<SharedGal> {
        self.gal.clone()
    }

    /// `VIEW::SetPainter( PAINTER* )`.
    pub fn set_painter(&mut self, painter: SharedPainter) {
        self.painter = Some(painter);
    }

    /// `VIEW::GetPainter()` — panics when no painter is assigned.
    pub fn painter_rc(&self) -> SharedPainter {
        match &self.painter {
            Some(p) => Rc::clone(p),
            None => panic!("VIEW: no painter assigned (call set_painter first)"),
        }
    }

    /// Non-panicking painter access.
    pub fn painter_rc_opt(&self) -> Option<SharedPainter> {
        self.painter.clone()
    }

    // ------------------------------------------------------------------
    // Viewport / scale / center
    // ------------------------------------------------------------------

    /// `VIEW::GetViewport()`.
    pub fn get_viewport(&self) -> Box2D {
        let screen_size: Vector2I = self.get_screen_pixel_size();

        let mut rect = Box2D::default();
        rect.set_origin(self.to_world(Vector2D::new(0.0, 0.0), true));
        rect.set_end(self.to_world(
            Vector2D::new(f64::from(screen_size.x), f64::from(screen_size.y)),
            true,
        ));
        rect.normalize();
        rect
    }

    /// `VIEW::SetViewport( const BOX2D& )`.
    pub fn set_viewport(&mut self, viewport: &Box2D) {
        let screen_size = self.get_screen_pixel_size();
        let ssize = self.to_world(
            Vector2D::new(f64::from(screen_size.x), f64::from(screen_size.y)),
            false,
        );

        if !(ssize.x.abs() > 0.0 && ssize.y.abs() > 0.0) {
            return; // wxCHECK
        }

        let centre = viewport.centre();
        let vsize = viewport.get_size();
        let zoom = 1.0 / f64::max((vsize.x / ssize.x).abs(), (vsize.y / ssize.y).abs());

        self.set_center(centre);
        let scale = self.get_scale() * zoom;
        self.set_scale(scale);
    }

    /// `VIEW::SetMirror( bool, bool )`.
    pub fn set_mirror(&mut self, mirror_x: bool, mirror_y: bool) {
        debug_assert!(!mirror_y, "Mirroring for Y axis is not supported yet");

        self.mirror_x = mirror_x;
        self.mirror_y = mirror_y;
        self.gal_rc().borrow_mut().set_flip(mirror_x, mirror_y);

        // Redraw everything.
        self.mark_dirty();
    }

    /// `VIEW::IsMirroredX()`.
    pub fn is_mirrored_x(&self) -> bool {
        self.mirror_x
    }

    /// `VIEW::IsMirroredY()`.
    pub fn is_mirrored_y(&self) -> bool {
        self.mirror_y
    }

    /// `VIEW::SetScale( double )` — zoom around the current center.
    pub fn set_scale(&mut self, scale: f64) {
        self.set_scale_anchored(scale, Vector2D::new(0.0, 0.0));
    }

    /// `VIEW::SetScale( double, VECTOR2D )` — set the scaling factor,
    /// zooming around the given anchor point.
    ///
    /// NOTE(kicad parity): an anchor of exactly (0, 0) is the C++ default
    /// argument sentinel and means "anchor at the current center".
    pub fn set_scale_anchored(&mut self, scale: f64, mut anchor: Vector2D) {
        if anchor == Vector2D::new(0.0, 0.0) {
            anchor = self.center;
        }

        let a = self.to_screen(anchor, true);

        if scale < self.min_scale {
            self.scale = self.min_scale;
        } else if scale > self.max_scale {
            self.scale = self.max_scale;
        } else {
            self.scale = scale;
        }

        {
            let gal = self.gal_rc();
            let mut gal = gal.borrow_mut();
            gal.set_zoom_factor(self.scale);
            gal.compute_world_screen_matrix();
        }

        let delta = self.to_world(a, true) - anchor;

        self.set_center(self.center - delta);

        // Redraw everything after the viewport has changed.
        self.mark_dirty();
    }

    /// `VIEW::GetScale()`.
    pub fn get_scale(&self) -> f64 {
        self.scale
    }

    /// `VIEW::SetBoundary( const BOX2D& )`.
    pub fn set_boundary(&mut self, boundary: Box2D) {
        self.boundary = boundary;
    }

    /// `VIEW::SetBoundary( const BOX2I& )`.
    pub fn set_boundary_i(&mut self, boundary: &Box2I) {
        self.boundary.set_origin(Vector2D::new(
            f64::from(boundary.get_origin().x),
            f64::from(boundary.get_origin().y),
        ));
        self.boundary.set_end(Vector2D::new(
            f64::from(boundary.get_end().x),
            f64::from(boundary.get_end().y),
        ));
    }

    /// `VIEW::GetBoundary()`.
    pub fn get_boundary(&self) -> &Box2D {
        &self.boundary
    }

    /// `VIEW::SetScaleLimits( double, double )`.
    pub fn set_scale_limits(&mut self, maximum: f64, minimum: f64) {
        debug_assert!(maximum > minimum, "I guess you passed parameters in wrong order");

        self.min_scale = minimum;
        self.max_scale = maximum;
    }

    /// `VIEW::SetCenter( const VECTOR2D& )` — clamped to the boundary.
    pub fn set_center(&mut self, center: Vector2D) {
        self.center = center;

        if !self.boundary.contains(center) {
            if self.center.x < self.boundary.get_left() {
                self.center.x = self.boundary.get_left();
            } else if center.x > self.boundary.get_right() {
                self.center.x = self.boundary.get_right();
            }

            if self.center.y < self.boundary.get_top() {
                self.center.y = self.boundary.get_top();
            } else if self.center.y > self.boundary.get_bottom() {
                self.center.y = self.boundary.get_bottom();
            }
        }

        {
            let gal = self.gal_rc();
            let mut gal = gal.borrow_mut();
            gal.set_look_at_point(self.center);
            gal.compute_world_screen_matrix();
        }

        // Redraw everything after the viewport has changed.
        self.mark_dirty();
    }

    /// `VIEW::GetCenter()`.
    pub fn get_center(&self) -> Vector2D {
        self.center
    }

    /// `VIEW::ToWorld( const VECTOR2D&, bool )` — screen to world; when
    /// `absolute` is false the coordinate is treated as a direction vector.
    pub fn to_world(&self, coord: Vector2D, absolute: bool) -> Vector2D {
        let gal = self.gal_rc();
        let matrix = gal.borrow().get_screen_world_matrix();

        if absolute {
            matrix * coord
        } else {
            Vector2D::new(matrix.get_scale().x * coord.x, matrix.get_scale().y * coord.y)
        }
    }

    /// `VIEW::ToWorld( double )` — one dimensional size conversion.
    pub fn to_world_size(&self, size: f64) -> f64 {
        let gal = self.gal_rc();
        let matrix = gal.borrow().get_screen_world_matrix();

        (matrix.get_scale().x * size).abs()
    }

    /// `VIEW::ToScreen( const VECTOR2D&, bool )` — world to screen.
    pub fn to_screen(&self, coord: Vector2D, absolute: bool) -> Vector2D {
        let gal = self.gal_rc();
        let matrix = gal.borrow().get_world_screen_matrix();

        if absolute {
            matrix * coord
        } else {
            Vector2D::new(matrix.get_scale().x * coord.x, matrix.get_scale().y * coord.y)
        }
    }

    /// `VIEW::ToScreen( double )` — note: no `fabs`, unlike `ToWorld(double)`
    /// (ported as-is).
    pub fn to_screen_size(&self, size: f64) -> f64 {
        let gal = self.gal_rc();
        let matrix = gal.borrow().get_world_screen_matrix();

        matrix.get_scale().x * size
    }

    /// `VIEW::GetScreenPixelSize()`.
    pub fn get_screen_pixel_size(&self) -> Vector2I {
        self.gal_rc().borrow().get_screen_pixel_size()
    }

    // ------------------------------------------------------------------
    // Dirty targets
    // ------------------------------------------------------------------

    /// `VIEW::IsDirty()`.
    pub fn is_dirty(&self) -> bool {
        self.dirty_targets.iter().any(|d| *d)
    }

    /// `VIEW::IsTargetDirty( int )`.
    pub fn is_target_dirty(&self, target: RenderTarget) -> bool {
        self.dirty_targets[target_index(target)]
    }

    /// `VIEW::MarkTargetDirty( int )`.
    pub fn mark_target_dirty(&mut self, target: RenderTarget) {
        self.dirty_targets[target_index(target)] = true;
    }

    /// `VIEW::IsCached( int )` — true if the layer's target is
    /// `TARGET_CACHED`.
    pub fn is_cached(&self, layer: i32) -> bool {
        if !valid_layer(layer) {
            return false;
        }
        self.layers[layer as usize].target == RenderTarget::Cached
    }

    /// `VIEW::MarkDirty()` — force redraw of the view on the next rendering.
    pub fn mark_dirty(&mut self) {
        self.dirty_targets = [true; TARGETS_NUMBER];
    }

    /// `VIEW::MarkClean()`.
    pub fn mark_clean(&mut self) {
        self.dirty_targets = [false; TARGETS_NUMBER];
    }

    // ------------------------------------------------------------------
    // Deferred item updates
    // ------------------------------------------------------------------

    /// `VIEW::HasPendingItemUpdates()`.
    pub fn has_pending_item_updates(&self) -> bool {
        self.has_pending_item_updates.get()
    }

    /// `VIEW::UpdateItems()` — process the deferred update queue.
    pub fn update_items(&mut self) {
        // C++ bails when the GAL window is not visible/initialized; the
        // equivalent here is having no GAL at all.
        if self.gal.is_none() {
            return;
        }

        if !self.has_pending_item_updates.get() {
            return;
        }

        let mut cnt_geom_update = 0usize;
        let mut any_updated = false;

        for slot in &self.slots {
            let Some(entry) = &slot.entry else { continue };
            if !entry.in_all_items {
                continue;
            }

            let required = entry.required_update.get();

            if required != update_flags::NONE {
                any_updated = true;

                if required & (update_flags::GEOMETRY | update_flags::LAYERS) != 0 {
                    cnt_geom_update += 1;
                }
            }
        }

        // C++ counts m_allItems->size(), which includes nulled slots.
        let cnt_total = self.slots.len();
        let ratio = cnt_geom_update as f64 / cnt_total as f64;

        // At ~5% changed items a full R-tree rebuild beats incremental
        // updates (view.cpp:1606-1660).
        if ratio > 0.05 {
            for layer in &mut self.layers {
                layer.items.remove_all();
            }

            let mut layer_bulk: HashMap<i32, Vec<(ViewItemHandle, Box2I)>> = HashMap::new();
            let handles = self.all_item_handles();

            for handle in handles {
                let Some(entry) = self.entry(handle) else { continue };
                let item = Rc::clone(&entry.item);

                let bbox = item.view_bbox();
                let mut layers = item.view_get_layers();
                layers.retain(|layer| valid_layer(*layer));

                {
                    let entry = self.entry_mut(handle).expect("live handle");
                    entry.bbox = bbox;
                    entry.layers = layers.clone();

                    // The bulk rebuild handled R-tree reinsertion, so clear
                    // LAYERS|GEOMETRY (replaced by REPAINT for the GAL cache).
                    let required = entry.required_update.get();

                    if required & (update_flags::LAYERS | update_flags::GEOMETRY) != 0 {
                        entry.required_update.set(
                            (required & !(update_flags::LAYERS | update_flags::GEOMETRY))
                                | update_flags::REPAINT,
                        );
                    }
                }

                for layer in layers {
                    layer_bulk.entry(layer).or_default().push((handle, bbox));
                }
            }

            for (layer_id, bulk) in &layer_bulk {
                let l = &mut self.layers[*layer_id as usize];
                l.items.bulk_load(bulk);
                let target = l.target;
                self.mark_target_dirty(target);
            }
        }

        if any_updated {
            let handles = self.all_item_handles();

            for handle in handles {
                let Some(entry) = self.entry(handle) else { continue };
                let required = entry.required_update.get();

                if required != update_flags::NONE {
                    self.invalidate_item(handle, required);

                    if let Some(entry) = self.entry(handle) {
                        entry.required_update.set(update_flags::NONE);
                    }
                }
            }
        }

        self.has_pending_item_updates.set(false);
    }

    /// `VIEW::UpdateAllItems( int )`.
    pub fn update_all_items(&mut self, update_flags_val: i32) {
        if update_flags_val == update_flags::NONE {
            return;
        }

        for slot in &self.slots {
            let Some(entry) = &slot.entry else { continue };
            if !entry.in_all_items {
                continue;
            }

            entry.required_update.set(entry.required_update.get() | update_flags_val);
            self.has_pending_item_updates.set(true);
        }
    }

    /// `VIEW::UpdateAllItemsConditionally( int, std::function<bool(...)> )`.
    pub fn update_all_items_conditionally<F>(&mut self, update_flags_val: i32, mut condition: F)
    where
        F: FnMut(&dyn ViewItem) -> bool,
    {
        if update_flags_val == update_flags::NONE {
            return;
        }

        for slot in &self.slots {
            let Some(entry) = &slot.entry else { continue };
            if !entry.in_all_items {
                continue;
            }

            if condition(entry.item.as_ref()) {
                entry.required_update.set(entry.required_update.get() | update_flags_val);
                self.has_pending_item_updates.set(true);
            }
        }
    }

    /// `VIEW::UpdateAllItemsConditionally( std::function<int(...)> )`.
    pub fn update_all_items_with_flags_provider<F>(&mut self, mut flags_provider: F)
    where
        F: FnMut(&dyn ViewItem) -> i32,
    {
        for slot in &self.slots {
            let Some(entry) = &slot.entry else { continue };
            if !entry.in_all_items {
                continue;
            }

            let flags = flags_provider(entry.item.as_ref());
            entry.required_update.set(entry.required_update.get() | flags);

            if flags != update_flags::NONE {
                self.has_pending_item_updates.set(true);
            }
        }
    }

    fn all_item_handles(&self) -> Vec<ViewItemHandle> {
        self.slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.entry.as_ref().map(|e| e.in_all_items).unwrap_or(false))
            .map(|(i, s)| ViewItemHandle {
                index: i as u32,
                generation: s.generation,
            })
            .collect()
    }

    /// `VIEW::invalidateItem( VIEW_ITEM*, int )` — manage dirty flags and
    /// GAL cache when updating an item.
    fn invalidate_item(&mut self, handle: ViewItemHandle, mut flags: i32) {
        if flags & update_flags::INITIAL_ADD != 0 {
            // Don't update layers or bbox (done in Add()); set ALL for below.
            flags = update_flags::ALL;
        } else {
            // updateLayers updates geometry too, so not both at once.
            if flags & update_flags::LAYERS != 0 {
                self.update_layers_of(handle);
            } else if flags & update_flags::GEOMETRY != 0 {
                self.update_bbox_of(handle);
            }
        }

        let Some(entry) = self.entry(handle) else { return };
        let layers = entry.item.view_get_layers();

        for layer in layers {
            // NOTE(kicad parity): C++ `m_layers[layer]` would create a
            // phantom map entry for an out-of-range id; we skip it (the
            // phantom layer is never rendered).
            if !valid_layer(layer) {
                continue;
            }

            if self.is_cached(layer) {
                if flags & (update_flags::GEOMETRY | update_flags::LAYERS | update_flags::REPAINT) != 0 {
                    self.update_item_geometry(handle, layer);
                } else if flags & update_flags::COLOR != 0 {
                    self.update_item_color(handle, layer);
                }
            }

            // Mark the target dirty so the view refreshes.
            let target = self.layers[layer as usize].target;
            self.mark_target_dirty(target);
        }

        if let Some(entry) = self.entry(handle) {
            entry.required_update.set(update_flags::NONE); // clearUpdateFlags
        }
    }

    /// `VIEW::updateItemColor( VIEW_ITEM*, int )`.
    fn update_item_color(&mut self, handle: ViewItemHandle, layer: i32) {
        debug_assert!(self.is_cached(layer));

        let Some(entry) = self.entry(handle) else { return };

        let color = self
            .painter_rc()
            .borrow()
            .get_color(Some(entry.item.as_ref()), layer);
        let group = entry.get_group(layer);

        // Change the color, only if it has a group assigned.
        if group >= 0 {
            self.gal_rc().borrow_mut().change_group_color(group, color);
        }
    }

    /// `VIEW::updateItemGeometry( VIEW_ITEM*, int )` — recache the group.
    fn update_item_geometry(&mut self, handle: ViewItemHandle, layer: i32) {
        if !valid_layer(layer) {
            return;
        }

        let (target, rendering_order) = {
            let l = &self.layers[layer as usize];
            (l.target, l.rendering_order)
        };

        if target != RenderTarget::Cached {
            return;
        }

        let gal = self.gal_rc();

        {
            let mut g = gal.borrow_mut();
            g.set_target(target);
            g.set_layer_depth(f64::from(rendering_order));
        }

        // Redraw the item from scratch.
        let old_group = match self.entry(handle) {
            Some(e) => e.get_group(layer),
            None => return,
        };

        if old_group >= 0 {
            gal.borrow_mut().delete_group(old_group);
        }

        let group = gal.borrow_mut().begin_group();

        if let Some(entry) = self.entry_mut(handle) {
            entry.set_group(layer, group);
        }

        let Some(entry) = self.entry(handle) else { return };
        let item = Rc::clone(&entry.item);
        let painter = self.painter_rc();
        let drawn = painter
            .borrow_mut()
            .draw(item.as_ref(), layer, &mut *gal.borrow_mut());

        if !drawn {
            item.view_draw(layer, self); // Alternative drawing method.
        }

        gal.borrow_mut().end_group();
    }

    /// `VIEW::updateBbox( VIEW_ITEM* )` — reinsert under the new bbox.
    fn update_bbox_of(&mut self, handle: ViewItemHandle) {
        let Some(entry) = self.entry(handle) else { return };

        let layers = entry.item.view_get_layers();
        let new_bbox = entry.item.view_bbox();
        let old_bbox = entry.bbox;

        if box2i_eq(&new_bbox, &old_bbox) {
            return;
        }

        if let Some(entry) = self.entry_mut(handle) {
            entry.bbox = new_bbox;
        }

        for layer in layers {
            if !valid_layer(layer) {
                continue;
            }

            let l = &mut self.layers[layer as usize];
            l.items.remove(handle, Some(&old_bbox));
            l.items.insert(handle, &new_bbox);
            let target = l.target;
            self.mark_target_dirty(target);
        }
    }

    /// `VIEW::updateLayers( VIEW_ITEM* )` — refresh the layer set the item
    /// occupies.
    fn update_layers_of(&mut self, handle: ViewItemHandle) {
        let Some(entry) = self.entry(handle) else { return };

        let new_bbox = entry.item.view_bbox();
        let mut new_layers = entry.item.view_get_layers();
        new_layers.retain(|layer| valid_layer(*layer));

        // If neither the layers nor the bbox changed, skip the R-tree work.
        if new_layers == entry.layers && box2i_eq(&new_bbox, &entry.bbox) {
            return;
        }

        let old_layers = entry.layers.clone();
        let old_bbox = entry.bbox;

        // Remove the item from the previous layer set.
        for layer in old_layers {
            let l = &mut self.layers[layer as usize];
            l.items.remove(handle, Some(&old_bbox));
            let target = l.target;
            self.mark_target_dirty(target);

            if self.is_cached(layer) {
                let prev_group = self.entry(handle).map(|e| e.get_group(layer)).unwrap_or(-1);

                if prev_group >= 0 {
                    self.gal_rc().borrow_mut().delete_group(prev_group);

                    if let Some(entry) = self.entry_mut(handle) {
                        entry.set_group(layer, -1);
                    }
                }
            }
        }

        if let Some(entry) = self.entry_mut(handle) {
            entry.bbox = new_bbox;
            entry.layers = new_layers.clone();
        }

        for layer in new_layers {
            let l = &mut self.layers[layer as usize];
            l.items.insert(handle, &new_bbox);
            let target = l.target;
            self.mark_target_dirty(target);
        }
    }

    /// `VIEW::areRequiredLayersEnabled( int )` — recursive check.
    fn are_required_layers_enabled(&self, layer_id: i32) -> bool {
        if !valid_layer(layer_id) {
            return false;
        }

        for layer in &self.layers[layer_id as usize].required_layers {
            // It is enough if just one layer is not enabled.
            if !valid_layer(*layer) || !self.layers[*layer as usize].visible {
                return false;
            }

            if !self.are_required_layers_enabled(*layer) {
                return false;
            }
        }

        true
    }

    // ------------------------------------------------------------------
    // Draw priority
    // ------------------------------------------------------------------

    /// `VIEW::IsUsingDrawPriority()`.
    pub fn is_using_draw_priority(&self) -> bool {
        self.use_draw_priority
    }

    /// `VIEW::UseDrawPriority( bool )`.
    pub fn use_draw_priority(&mut self, flag: bool) {
        self.use_draw_priority = flag;
    }

    /// `VIEW::ReverseDrawOrder( bool )`.
    pub fn reverse_draw_order(&mut self, flag: bool) {
        self.reverse_draw_order = flag;
    }

    // ------------------------------------------------------------------
    // Redraw
    // ------------------------------------------------------------------

    /// `VIEW::ClearTargets()` — clear targets that are marked as dirty.
    pub fn clear_targets(&mut self) {
        let gal = self.gal_rc();

        if self.is_target_dirty(RenderTarget::Cached) || self.is_target_dirty(RenderTarget::Noncached)
        {
            // TARGET_CACHED and TARGET_NONCACHED have to be redrawn together,
            // as they contain layers that rely on each other.
            gal.borrow_mut().clear_target(RenderTarget::Noncached);
            gal.borrow_mut().clear_target(RenderTarget::Cached);

            self.mark_dirty();
        }

        if self.is_target_dirty(RenderTarget::Overlay) {
            gal.borrow_mut().clear_target(RenderTarget::Overlay);
        }
    }

    /// `VIEW::Redraw()` — immediately redraw the whole view (the visible
    /// world rectangle).
    pub fn redraw(&mut self) {
        let gal = self.gal_rc();
        let screen_size = gal.borrow().get_screen_pixel_size();
        let screen_size = Vector2D::new(f64::from(screen_size.x), f64::from(screen_size.y));

        let origin = self.to_world(Vector2D::new(0.0, 0.0), true);
        let size = self.to_world(screen_size, true) - self.to_world(Vector2D::new(0.0, 0.0), true);

        let mut rect = Box2D::default();
        rect.set_origin(origin);
        rect.set_size(size.x, size.y);
        rect.normalize();

        let recti = box2i_safe(&rect);

        self.redraw_rect(&recti);

        // All targets were redrawn, so nothing is dirty.
        self.mark_clean();
    }

    /// `VIEW::redrawRect( const BOX2I& )`.
    fn redraw_rect(&mut self, rect: &Box2I) {
        self.sync_layer_visibility_cache();
        self.draw_pass(rect);
    }

    /// The layer loop of `redrawRect` (immutable pass; item-update side
    /// effects go through `Cell`s, GAL/painter through their `RefCell`s).
    fn draw_pass(&self, rect: &Box2I) {
        let gal = self.gal_rc();

        for layer_id in &self.ordered_layers {
            let l = &self.layers[*layer_id as usize];

            if l.items.is_empty() {
                continue;
            }

            if l.visible && self.is_target_dirty(l.target) && self.are_required_layers_enabled(l.id)
            {
                {
                    let mut g = gal.borrow_mut();
                    g.set_target(l.target);
                    g.set_layer_depth(f64::from(l.rendering_order));

                    // Differential layers also work for negatives: both
                    // composite on separate layers (at least in Cairo).
                    if l.diff_layer {
                        g.start_diff_layer();
                    } else if l.has_negatives {
                        g.start_negatives_layer();
                    }
                }

                // DRAW_ITEM_VISITOR (view.cpp:1011-1080), first pass.
                let mut draw_items: Vec<ViewItemHandle> = Vec::new();
                let mut found_forced_transparent = false;

                l.items.query(rect, |handle| {
                    let Some(entry) = self.entry(handle) else {
                        return false; // wxCHECK( viewPrivData, false )
                    };

                    if entry.item.forced_transparency() > 0.0 {
                        found_forced_transparent = true;
                        return true;
                    }

                    let item_lod = entry.item.view_get_lod(l.id, self);

                    // Conditions to be fulfilled for an item to be drawn.
                    let draw_condition = entry.is_renderable() && item_lod < self.scale;

                    if !draw_condition {
                        return true;
                    }

                    if self.use_draw_priority {
                        draw_items.push(handle);
                    } else {
                        self.draw_item(handle, l.id, false);
                    }

                    true
                });

                if self.use_draw_priority {
                    // DRAW_ITEM_VISITOR::deferredDraw().
                    if self.reverse_draw_order {
                        draw_items.sort_by(|a, b| {
                            let pa = self.entry(*a).map(|e| e.draw_priority).unwrap_or(0);
                            let pb = self.entry(*b).map(|e| e.draw_priority).unwrap_or(0);
                            pb.cmp(&pa)
                        });
                    } else {
                        draw_items.sort_by(|a, b| {
                            let pa = self.entry(*a).map(|e| e.draw_priority).unwrap_or(0);
                            let pb = self.entry(*b).map(|e| e.draw_priority).unwrap_or(0);
                            pa.cmp(&pb)
                        });
                    }

                    for handle in &draw_items {
                        self.draw_item(*handle, l.id, false);
                    }
                }

                {
                    let mut g = gal.borrow_mut();

                    if l.diff_layer {
                        g.end_diff_layer();
                    } else if l.has_negatives {
                        g.end_negatives_layer();
                    }
                }

                if found_forced_transparent {
                    // Second pass with drawForcedTransparent = true.
                    //
                    // NOTE(kicad parity): C++ also calls
                    // `m_gal->EnableDepthTest( true )` here — an OpenGL-only
                    // hook absent from the `Gal` trait (base-class no-op for
                    // the Cairo/raster backend this port targets).
                    {
                        let mut g = gal.borrow_mut();
                        g.set_target(RenderTarget::Noncached);
                        g.set_layer_depth(f64::from(l.rendering_order));
                    }

                    l.items.query(rect, |handle| {
                        let Some(entry) = self.entry(handle) else {
                            return false;
                        };

                        // drawForcedTransparent = true: the transparency skip
                        // is disabled, everything renderable draws again
                        // (ported bug-for-bug; only reachable in board-diff
                        // mode).
                        let item_lod = entry.item.view_get_lod(l.id, self);

                        if !(entry.is_renderable() && item_lod < self.scale) {
                            return true;
                        }

                        if self.use_draw_priority {
                            // C++ pushes into drawItems and never draws them
                            // (deferredDraw is not re-run) — bug-for-bug.
                        } else {
                            self.draw_item(handle, l.id, false);
                        }

                        true
                    });
                }
            }
        }
    }

    /// `VIEW::draw( VIEW_ITEM*, int, bool )` — draw an item on a specific
    /// layer.
    pub fn draw_item(&self, handle: ViewItemHandle, layer: i32, immediate: bool) {
        let Some(entry) = self.entry(handle) else { return };

        let cached_layer = valid_layer(layer) && self.layer_cached_flag_cache[layer as usize];

        if cached_layer && !immediate {
            // Draw using cached information or create it.
            let group = entry.get_group(layer);

            if group >= 0 {
                self.gal_rc().borrow_mut().draw_group(group);
            } else {
                self.update(handle);
            }
        } else {
            // Immediate mode.
            let item = Rc::clone(&entry.item);
            let painter = self.painter_rc();
            let gal = self.gal_rc();
            let drawn = painter
                .borrow_mut()
                .draw(item.as_ref(), layer, &mut *gal.borrow_mut());

            if !drawn {
                item.view_draw(layer, self); // Alternative drawing method.
            }
        }
    }

    /// `VIEW::draw( VIEW_ITEM*, bool )` — draw an item on all layers it
    /// uses.
    pub fn draw_item_all_layers(&self, handle: ViewItemHandle, immediate: bool) {
        let Some(entry) = self.entry(handle) else { return };
        let mut layers = entry.item.view_get_layers();

        // Sorting is needed for drawing-order dependent GALs (like Cairo).
        let is_opengl = self
            .gal
            .as_ref()
            .map(|g| g.borrow().is_opengl_engine())
            .unwrap_or(false);

        if !is_opengl {
            self.sort_layers(&mut layers);
        }

        for layer in layers {
            if !valid_layer(layer) {
                continue;
            }

            if let Some(gal) = &self.gal {
                gal.borrow_mut()
                    .set_layer_depth(f64::from(self.layers[layer as usize].rendering_order));
            }

            self.draw_item(handle, layer, immediate);
        }
    }

    /// `VIEW::draw( VIEW_GROUP*, bool )` — draw a group's items on all
    /// layers they use.
    pub fn draw_group(&self, group: &ViewGroup, immediate: bool) {
        for item in group.items() {
            if let Some(handle) = self.handle_for(&item) {
                self.draw_item_all_layers(handle, immediate);
            }
        }
    }

    /// `VIEW::RecacheAllItems()` — rebuild GAL display lists.
    pub fn recache_all_items(&mut self) {
        let mut r = Box2I::default();
        r.set_maximum();

        let gal = self.gal_rc();

        for layer_id in 0..VIEW_MAX_LAYERS {
            if !self.is_cached(layer_id) {
                continue;
            }

            let mut handles = Vec::new();
            self.layers[layer_id as usize].items.query(&r, |handle| {
                handles.push(handle);
                true
            });

            for handle in handles {
                let Some(entry) = self.entry(handle) else { continue };

                // Remove the previously cached group.
                let group = entry.get_group(layer_id);

                if group >= 0 {
                    gal.borrow_mut().delete_group(group);
                }

                if let Some(entry) = self.entry_mut(handle) {
                    entry.set_group(layer_id, -1);
                }

                self.update_with_flags(handle, update_flags::REPAINT);
            }
        }
    }

    /// `VIEW::clearGroupCache()` — clear cached GAL group *numbers* only.
    fn clear_group_cache(&mut self) {
        // C++ visits every layer R-tree; visiting each registered item once
        // is observably identical (deleteGroups is idempotent).
        for slot in &mut self.slots {
            if let Some(entry) = &mut slot.entry {
                entry.delete_groups();
            }
        }
    }

    /// `VIEW::syncLayerVisibilityCache()`.
    fn sync_layer_visibility_cache(&mut self) {
        for layer in &self.layers {
            self.layer_visibility_cache[layer.id as usize] = layer.visible;
            self.layer_cached_flag_cache[layer.id as usize] =
                layer.target == RenderTarget::Cached;
        }
    }

    // ------------------------------------------------------------------
    // Overlays / preview
    // ------------------------------------------------------------------

    /// `VIEW::MakeOverlay()` — create an overlay and add it to the view.
    pub fn make_overlay(&mut self) -> (Rc<ViewOverlay>, ViewItemHandle) {
        let overlay = Rc::new(ViewOverlay::new());
        let handle = self.add(overlay.clone() as Rc<dyn ViewItem>);
        (overlay, handle)
    }

    /// `VIEW::InitPreview()`.
    pub fn init_preview(&mut self) {
        let group = Rc::new(ViewGroup::new());
        let handle = self.add(group.clone() as Rc<dyn ViewItem>);
        self.preview = Some((handle, group));
    }

    /// `VIEW::ClearPreview()`.
    pub fn clear_preview(&mut self) {
        let Some((handle, group)) = self.preview.clone() else {
            return;
        };

        group.clear();
        self.owned_items.clear();
        self.update(handle);
    }

    /// `VIEW::AddToPreview( VIEW_ITEM*, bool )` — the "take ownership" flag
    /// keeps an extra `Rc` alive until [`View::clear_preview`].
    pub fn add_to_preview(&mut self, item: Rc<dyn ViewItem>, take_ownership: bool) {
        if let Some(handle) = self.handle_for(&item) {
            self.hide(handle, false, false);
        }

        let Some((handle, group)) = self.preview.clone() else {
            return;
        };

        group.add(item.clone());

        if take_ownership {
            self.owned_items.push(item);
        }

        self.set_visible(handle, true);
        self.hide(handle, false, false);
        self.update(handle);
    }

    /// `VIEW::ShowPreview( bool )`.
    pub fn show_preview(&mut self, show: bool) {
        if let Some((handle, _)) = self.preview.clone() {
            self.set_visible(handle, show);
        }
    }

    /// Access the preview group (test helper).
    pub fn preview_group(&self) -> Option<Rc<ViewGroup>> {
        self.preview.as_ref().map(|(_, g)| Rc::clone(g))
    }
}
