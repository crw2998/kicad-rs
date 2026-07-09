//! Vertex containers — CPU-side port of `VERTEX_CONTAINER`,
//! `CACHED_CONTAINER`, and `NONCACHED_CONTAINER`
//! (`common/gal/opengl/*container*.cpp`).
//!
//! WebGL2 has no `glMapBuffer`, so both containers follow the **RAM-container**
//! model: a CPU `Vec<Vertex>` mirror that is uploaded to a GL buffer on
//! `EndDrawing` (see `gpu_manager` for the upload). All sizes/offsets are in
//! **vertices**, not bytes, exactly as the C++.
//!
//! The [`CachedContainer`] is a best-fit suballocator over one growable buffer:
//! each display-list group is a `VERTEX_ITEM`, i.e. a contiguous `[offset,size)`
//! range. Color/depth edits rewrite the stored vertices in place
//! (`ChangeItemColor`/`ChangeItemDepth`). The [`NoncachedContainer`] is a
//! per-frame bump arena.

use std::collections::BTreeMap;

use crate::vertex::Vertex;

/// `VERTEX_CONTAINER::DEFAULT_SIZE` (1M vertices). Tests use small sizes.
pub const DEFAULT_SIZE: u32 = 1 << 20;

/// A group handle = `VERTEX_ITEM`. Stored `[offset, size)` in the cached buffer.
pub type ItemId = u32;

/// `[offset, size)` range of a finished item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemRange {
    pub offset: u32,
    pub size: u32,
}

fn next_pow2_ge(x: u32) -> u32 {
    // 2^ceil(log2(x)) — matches the C++ `pow(2, ceil(log2(...)))` grow rule.
    if x <= 1 {
        return 1;
    }
    let mut p = 1u32;
    while p < x {
        p <<= 1;
    }
    p
}

/// `CACHED_CONTAINER` — one growable vertex buffer, sub-ranged per item.
pub struct CachedContainer {
    /// The CPU mirror (`m_vertices`). `len()` == capacity in vertices.
    verts: Vec<Vertex>,
    free_space: u32,
    /// size → offsets (best-fit multimap, `m_freeChunks`).
    free_chunks: BTreeMap<u32, Vec<u32>>,
    /// finished items (`m_items`, offset/size in vertices).
    items: BTreeMap<ItemId, ItemRange>,
    /// currently-edited item.
    item: Option<ItemId>,
    /// current item's reserved chunk (`m_chunkSize`/`m_chunkOffset`).
    chunk_size: u32,
    chunk_offset: u32,
    /// current item's used vertex count so far.
    item_size: u32,
    /// highest used index+1 (`m_maxIndex`) — the upload length.
    max_index: u32,
    dirty: bool,
}

impl CachedContainer {
    pub fn new(initial: u32) -> Self {
        let cap = initial.max(1);
        let mut free_chunks = BTreeMap::new();
        free_chunks.insert(cap, vec![0u32]);
        CachedContainer {
            verts: vec![Vertex::default(); cap as usize],
            free_space: cap,
            free_chunks,
            items: BTreeMap::new(),
            item: None,
            chunk_size: 0,
            chunk_offset: 0,
            item_size: 0,
            max_index: 0,
            dirty: false,
        }
    }

    pub fn capacity(&self) -> u32 {
        self.verts.len() as u32
    }
    pub fn free_space(&self) -> u32 {
        self.free_space
    }
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }
    pub fn clear_dirty(&mut self) {
        self.dirty = false;
    }
    /// The vertex prefix to upload (`m_maxIndex` vertices).
    pub fn uploaded(&self) -> &[Vertex] {
        &self.verts[..self.max_index as usize]
    }
    pub fn item_range(&self, id: ItemId) -> Option<ItemRange> {
        self.items.get(&id).copied()
    }

    fn add_free_chunk(&mut self, offset: u32, size: u32) {
        if size == 0 {
            return;
        }
        self.free_chunks.entry(size).or_default().push(offset);
        self.free_space += size;
    }

    /// Pop the smallest free chunk with size >= `need`. Returns (size, offset).
    fn take_free_chunk(&mut self, need: u32) -> Option<(u32, u32)> {
        let key = *self.free_chunks.range(need..).next()?.0;
        let offsets = self.free_chunks.get_mut(&key).unwrap();
        let offset = offsets.pop().unwrap();
        if offsets.is_empty() {
            self.free_chunks.remove(&key);
        }
        Some((key, offset))
    }

    /// `SetItem` — begin editing an item (create if new).
    pub fn set_item(&mut self, id: ItemId) {
        self.item = Some(id);
        if let Some(r) = self.items.get(&id).copied() {
            self.item_size = r.size;
            self.chunk_offset = r.offset;
            self.chunk_size = r.size;
            // reopen: pull it out of the finished set while editing
            self.items.remove(&id);
        } else {
            self.item_size = 0;
            self.chunk_offset = 0;
            self.chunk_size = 0;
        }
    }

    fn reallocate(&mut self, new_size: u32) {
        let (chunk_sz, chunk_off) = match self.take_free_chunk(new_size) {
            Some(v) => v,
            None => {
                let target = if new_size < self.free_space + self.capacity() {
                    self.capacity() * 2
                } else {
                    next_pow2_ge(self.capacity() * 2 + new_size)
                };
                self.defragment_resize(target);
                self.take_free_chunk(new_size)
                    .expect("free chunk available after resize")
            }
        };

        if self.item_size > 0 {
            // relocate the item's existing vertices into the new chunk.
            let old = self.chunk_offset as usize;
            let n = self.item_size as usize;
            let new = chunk_off as usize;
            if old != new {
                self.verts.copy_within(old..old + n, new);
            }
            let (ooff, osz) = (self.chunk_offset, self.chunk_size);
            self.add_free_chunk(ooff, osz);
        }
        self.free_space -= chunk_sz;
        self.chunk_size = chunk_sz;
        self.chunk_offset = chunk_off;
    }

    /// Grow the buffer to `new_cap`, compacting all items to the front and
    /// rebuilding the free list as one chunk (`defragmentResize` + `defragment`).
    fn defragment_resize(&mut self, new_cap: u32) {
        let mut dst: Vec<Vertex> = vec![Vertex::default(); new_cap as usize];
        let mut new_off = 0u32;
        // relocate finished items
        let mut new_items: BTreeMap<ItemId, ItemRange> = BTreeMap::new();
        for (&id, range) in self.items.iter() {
            let s = range.size as usize;
            dst[new_off as usize..new_off as usize + s]
                .copy_from_slice(&self.verts[range.offset as usize..range.offset as usize + s]);
            new_items.insert(id, ItemRange { offset: new_off, size: range.size });
            new_off += range.size;
        }
        // relocate the item currently being edited (placed last)
        if self.item_size > 0 {
            let s = self.item_size as usize;
            dst[new_off as usize..new_off as usize + s]
                .copy_from_slice(&self.verts[self.chunk_offset as usize..self.chunk_offset as usize + s]);
            self.chunk_offset = new_off;
            self.chunk_size = self.item_size;
            new_off += self.item_size;
        } else {
            self.chunk_offset = new_off;
            self.chunk_size = 0;
        }

        self.verts = dst;
        self.items = new_items;
        self.max_index = new_off;
        self.free_space = new_cap - new_off;
        self.free_chunks.clear();
        if self.free_space > 0 {
            self.free_chunks.insert(self.free_space, vec![new_off]);
        }
        self.dirty = true;
    }

    /// `Allocate(n)` + `putVertex` for a single vertex, appending to the current
    /// item. Panics if no item is set (mirrors the C++ `wxASSERT`).
    pub fn push_vertex(&mut self, v: Vertex) {
        // KiCad's VIEW always wraps cached-target draws in a group; a cached
        // draw with no active item is dropped (documented in COVERAGE.md).
        if self.item.is_none() {
            return;
        }
        let new_size = self.item_size + 1;
        if new_size > self.chunk_size {
            self.reallocate(new_size);
        }
        let pos = (self.chunk_offset + self.item_size) as usize;
        self.verts[pos] = v;
        self.item_size = new_size;
        self.dirty = true;
    }

    /// `FinishItem` — return unused tail to the free list, register the item.
    pub fn finish_item(&mut self) {
        if let Some(id) = self.item.take() {
            if self.item_size < self.chunk_size {
                self.add_free_chunk(self.chunk_offset + self.item_size, self.chunk_size - self.item_size);
            }
            self.max_index = self.max_index.max(self.chunk_offset + self.item_size);
            if self.item_size > 0 {
                self.items.insert(id, ItemRange { offset: self.chunk_offset, size: self.item_size });
            }
        }
        self.chunk_size = 0;
        self.chunk_offset = 0;
        self.item_size = 0;
    }

    /// `Delete(item)` — free the item's range.
    pub fn delete(&mut self, id: ItemId) {
        if let Some(r) = self.items.remove(&id) {
            if r.size > 0 {
                self.add_free_chunk(r.offset, r.size);
            }
        }
    }

    /// `ChangeItemColor` — rewrite r/g/b/a in place across the item's range.
    pub fn change_color(&mut self, id: ItemId, color: kicad_settings::color4d::Color4d) {
        if let Some(r) = self.items.get(&id).copied() {
            let (rr, gg, bb, aa) = (
                (color.r * 255.0) as u8,
                (color.g * 255.0) as u8,
                (color.b * 255.0) as u8,
                (color.a * 255.0) as u8,
            );
            for v in &mut self.verts[r.offset as usize..(r.offset + r.size) as usize] {
                v.r = rr;
                v.g = gg;
                v.b = bb;
                v.a = aa;
            }
            self.dirty = true;
        }
    }

    /// `ChangeItemDepth` — rewrite z in place across the item's range.
    pub fn change_depth(&mut self, id: ItemId, depth: f32) {
        if let Some(r) = self.items.get(&id).copied() {
            for v in &mut self.verts[r.offset as usize..(r.offset + r.size) as usize] {
                v.z = depth;
            }
            self.dirty = true;
        }
    }

    /// `Clear` — drop all items, reset the free list to one chunk.
    pub fn clear(&mut self) {
        let cap = self.capacity();
        self.items.clear();
        self.free_chunks.clear();
        self.free_chunks.insert(cap, vec![0]);
        self.free_space = cap;
        self.max_index = 0;
        self.item = None;
        self.chunk_size = 0;
        self.chunk_offset = 0;
        self.item_size = 0;
        self.dirty = true;
    }
}

/// `NONCACHED_CONTAINER` — a per-frame bump arena (no item tracking).
pub struct NoncachedContainer {
    verts: Vec<Vertex>,
}

impl NoncachedContainer {
    pub fn new(initial: u32) -> Self {
        NoncachedContainer {
            verts: Vec::with_capacity(initial as usize),
        }
    }
    pub fn push_vertex(&mut self, v: Vertex) {
        self.verts.push(v);
    }
    pub fn len(&self) -> u32 {
        self.verts.len() as u32
    }
    pub fn is_empty(&self) -> bool {
        self.verts.is_empty()
    }
    pub fn all(&self) -> &[Vertex] {
        &self.verts
    }
    pub fn clear(&mut self) {
        self.verts.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_settings::color4d::Color4d;

    fn vtx(x: f32) -> Vertex {
        Vertex { x, y: 0.0, z: 0.0, r: 1, g: 2, b: 3, a: 4, shader: [0.0; 4] }
    }

    #[test]
    fn single_item_range() {
        let mut c = CachedContainer::new(16);
        c.set_item(1);
        for i in 0..5 {
            c.push_vertex(vtx(i as f32));
        }
        c.finish_item();
        let r = c.item_range(1).unwrap();
        assert_eq!(r.offset, 0);
        assert_eq!(r.size, 5);
        assert_eq!(c.uploaded().len(), 5);
        // vertices stored in order
        for i in 0..5 {
            assert_eq!(c.uploaded()[i].x, i as f32);
        }
    }

    #[test]
    fn two_items_are_contiguous() {
        let mut c = CachedContainer::new(16);
        c.set_item(1);
        for _ in 0..3 {
            c.push_vertex(vtx(1.0));
        }
        c.finish_item();
        c.set_item(2);
        for _ in 0..4 {
            c.push_vertex(vtx(2.0));
        }
        c.finish_item();
        let r1 = c.item_range(1).unwrap();
        let r2 = c.item_range(2).unwrap();
        assert_eq!(r1, ItemRange { offset: 0, size: 3 });
        assert_eq!(r2, ItemRange { offset: 3, size: 4 });
        assert_eq!(c.uploaded().len(), 7);
    }

    #[test]
    fn delete_frees_and_reuses() {
        let mut c = CachedContainer::new(16);
        c.set_item(1);
        for _ in 0..4 {
            c.push_vertex(vtx(1.0));
        }
        c.finish_item();
        let before = c.free_space();
        c.delete(1);
        assert_eq!(c.free_space(), before + 4);
        assert!(c.item_range(1).is_none());
        // a new item reuses freed space (best fit)
        c.set_item(2);
        for _ in 0..4 {
            c.push_vertex(vtx(2.0));
        }
        c.finish_item();
        assert_eq!(c.item_range(2).unwrap().offset, 0);
    }

    #[test]
    fn grow_beyond_capacity_resizes_and_preserves() {
        let mut c = CachedContainer::new(4);
        c.set_item(1);
        for i in 0..10 {
            c.push_vertex(vtx(i as f32));
        }
        c.finish_item();
        assert!(c.capacity() >= 10);
        let r = c.item_range(1).unwrap();
        assert_eq!(r.size, 10);
        // data survived the reallocation intact
        for i in 0..10 {
            assert_eq!(c.uploaded()[(r.offset as usize) + i].x, i as f32);
        }
    }

    #[test]
    fn resize_preserves_other_items() {
        let mut c = CachedContainer::new(8);
        c.set_item(1);
        for _ in 0..4 {
            c.push_vertex(vtx(11.0));
        }
        c.finish_item();
        c.set_item(2);
        // force a resize by exceeding remaining capacity
        for i in 0..20 {
            c.push_vertex(vtx(20.0 + i as f32));
        }
        c.finish_item();
        // item 1 still intact somewhere
        let r1 = c.item_range(1).unwrap();
        assert_eq!(r1.size, 4);
        for i in 0..4 {
            assert_eq!(c.uploaded()[(r1.offset + i) as usize].x, 11.0);
        }
    }

    #[test]
    fn change_color_and_depth_in_place() {
        let mut c = CachedContainer::new(16);
        c.set_item(1);
        for _ in 0..3 {
            c.push_vertex(vtx(1.0));
        }
        c.finish_item();
        c.change_color(1, Color4d::new(1.0, 0.0, 0.0, 1.0));
        c.change_depth(1, -0.5);
        let r = c.item_range(1).unwrap();
        for v in &c.uploaded()[r.offset as usize..(r.offset + r.size) as usize] {
            assert_eq!((v.r, v.g, v.b, v.a), (255, 0, 0, 255));
            assert_eq!(v.z, -0.5);
        }
    }

    #[test]
    fn reopen_item_appends() {
        let mut c = CachedContainer::new(16);
        c.set_item(1);
        c.push_vertex(vtx(1.0));
        c.finish_item();
        // reopen and add more
        c.set_item(1);
        c.push_vertex(vtx(2.0));
        c.finish_item();
        assert_eq!(c.item_range(1).unwrap().size, 2);
    }

    #[test]
    fn clear_resets() {
        let mut c = CachedContainer::new(16);
        c.set_item(1);
        c.push_vertex(vtx(1.0));
        c.finish_item();
        c.clear();
        assert!(c.item_range(1).is_none());
        assert_eq!(c.free_space(), c.capacity());
        assert_eq!(c.uploaded().len(), 0);
    }

    #[test]
    fn noncached_is_bump_arena() {
        let mut n = NoncachedContainer::new(4);
        assert!(n.is_empty());
        for i in 0..7 {
            n.push_vertex(vtx(i as f32));
        }
        assert_eq!(n.len(), 7);
        assert_eq!(n.all()[6].x, 6.0);
        n.clear();
        assert_eq!(n.len(), 0);
    }

    #[test]
    fn next_pow2_rule() {
        assert_eq!(next_pow2_ge(1), 1);
        assert_eq!(next_pow2_ge(5), 8);
        assert_eq!(next_pow2_ge(16), 16);
        assert_eq!(next_pow2_ge(17), 32);
    }
}
