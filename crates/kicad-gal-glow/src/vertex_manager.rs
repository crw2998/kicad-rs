//! `VERTEX_MANAGER` — the recording front-end (`vertex_manager.{h,cpp}`).
//!
//! Holds the current color + shader params + a `glm::mat4` transform stack, and
//! writes fully-baked [`Vertex`]es into its container. Faithfully reproduces the
//! **`m_noTransform` gate**: `translate`/`rotate`/`scale` mutate the matrix but
//! only take effect between `push_matrix`/`pop_matrix` (the C++ `PushMatrix`
//! clears the flag, `PopMatrix` restores it when the stack empties).

use kicad_settings::color4d::Color4d;

use crate::container::{CachedContainer, ItemId, ItemRange, NoncachedContainer};
use crate::math::Mat4;
use crate::vertex::Vertex;

enum Store {
    Cached(CachedContainer),
    Noncached(NoncachedContainer),
}

/// One of the four per-target managers (`m_cachedManager`, `m_nonCachedManager`,
/// `m_overlayManager`, `m_tempManager`).
pub struct VertexManager {
    store: Store,
    cached: bool,

    no_transform: bool,
    transform: Mat4,
    transform_stack: Vec<Mat4>,

    color: [u8; 4],
    shader: [f32; 4],
}

impl VertexManager {
    /// `VERTEX_MANAGER(bool aCached)`.
    pub fn new(cached: bool) -> Self {
        let store = if cached {
            Store::Cached(CachedContainer::new(crate::container::DEFAULT_SIZE))
        } else {
            Store::Noncached(NoncachedContainer::new(4096))
        };
        VertexManager {
            store,
            cached,
            no_transform: true,
            transform: Mat4::identity(),
            transform_stack: Vec::new(),
            color: [0, 0, 0, 255],
            shader: [0.0; 4],
        }
    }

    pub fn is_cached(&self) -> bool {
        self.cached
    }

    // --- state ---

    /// `Color(const COLOR4D&)` — store as bytes (`component * 255`).
    pub fn color(&mut self, c: Color4d) {
        self.color = [
            (c.r * 255.0) as u8,
            (c.g * 255.0) as u8,
            (c.b * 255.0) as u8,
            (c.a * 255.0) as u8,
        ];
    }

    /// `Shader(type, p1, p2, p3)`.
    pub fn shader(&mut self, ty: f32, p1: f32, p2: f32, p3: f32) {
        self.shader = [ty, p1, p2, p3];
    }

    // --- transform stack (glm semantics) ---

    /// `Translate` — post-multiply (does NOT clear `no_transform`).
    pub fn translate(&mut self, x: f32, y: f32, z: f32) {
        self.transform = self.transform.translate(x, y, z);
    }
    /// `Rotate(angle, x, y, z)` — radians.
    pub fn rotate(&mut self, angle: f32, x: f32, y: f32, z: f32) {
        self.transform = self.transform.rotate(angle, x, y, z);
    }
    /// `Scale`.
    pub fn scale(&mut self, x: f32, y: f32, z: f32) {
        self.transform = self.transform.scale(x, y, z);
    }
    /// `Transform(matrix)` — post-multiply an arbitrary matrix (does NOT clear
    /// `no_transform`, like the other transform ops).
    pub fn apply_matrix(&mut self, m: Mat4) {
        self.transform = self.transform * m;
    }
    /// `PushMatrix` — save the matrix, enable transforms.
    pub fn push_matrix(&mut self) {
        self.transform_stack.push(self.transform);
        self.no_transform = false;
    }
    /// `PopMatrix` — restore; disable transforms when the stack empties.
    pub fn pop_matrix(&mut self) {
        if let Some(m) = self.transform_stack.pop() {
            self.transform = m;
        }
        if self.transform_stack.is_empty() {
            self.no_transform = true;
        }
    }

    // --- vertices ---

    /// `Vertex(x, y, z)` → `putVertex`: apply the transform (gated) and bake the
    /// current color + shader params into the stored vertex.
    pub fn vertex(&mut self, x: f32, y: f32, z: f32) {
        let (tx, ty, tz) = if self.no_transform {
            (x, y, z)
        } else {
            self.transform.transform_point(x, y, z)
        };
        let v = Vertex {
            x: tx,
            y: ty,
            z: tz,
            r: self.color[0],
            g: self.color[1],
            b: self.color[2],
            a: self.color[3],
            shader: self.shader,
        };
        match &mut self.store {
            Store::Cached(c) => c.push_vertex(v),
            Store::Noncached(n) => n.push_vertex(v),
        }
    }

    /// `Reserve(n)` — capacity hint; a no-op here (Vec grows on demand).
    pub fn reserve(&mut self, _n: u32) {}

    /// Transform a direction by the current matrix's linear part (the
    /// `GetTransformation() * vec4(x,y,0,0)` in `drawLineQuad`). Identity when
    /// not inside a push/pop, so returns `(x,y)` unchanged then.
    pub fn transform_dir(&self, x: f32, y: f32) -> (f32, f32) {
        self.transform.transform_dir(x, y)
    }

    // --- item / group lifecycle (cached only) ---

    pub fn set_item(&mut self, id: ItemId) {
        if let Store::Cached(c) = &mut self.store {
            c.set_item(id);
        }
    }
    pub fn finish_item(&mut self) {
        if let Store::Cached(c) = &mut self.store {
            c.finish_item();
        }
    }
    pub fn delete_item(&mut self, id: ItemId) {
        if let Store::Cached(c) = &mut self.store {
            c.delete(id);
        }
    }
    pub fn change_item_color(&mut self, id: ItemId, color: Color4d) {
        if let Store::Cached(c) = &mut self.store {
            c.change_color(id, color);
        }
    }
    pub fn change_item_depth(&mut self, id: ItemId, depth: f32) {
        if let Store::Cached(c) = &mut self.store {
            c.change_depth(id, depth);
        }
    }
    pub fn item_range(&self, id: ItemId) -> Option<ItemRange> {
        match &self.store {
            Store::Cached(c) => c.item_range(id),
            Store::Noncached(_) => None,
        }
    }

    /// `Clear` — reset the container (per-frame for noncached; on ClearCache for
    /// cached).
    pub fn clear(&mut self) {
        match &mut self.store {
            Store::Cached(c) => c.clear(),
            Store::Noncached(n) => n.clear(),
        }
        self.no_transform = true;
        self.transform = Mat4::identity();
        self.transform_stack.clear();
    }

    // --- accessors for the GPU manager (upload/draw) ---

    /// Vertices to upload this frame: the used prefix (cached) or the whole
    /// arena (noncached).
    pub fn upload_slice(&self) -> &[Vertex] {
        match &self.store {
            Store::Cached(c) => c.uploaded(),
            Store::Noncached(n) => n.all(),
        }
    }
    pub fn cached_container(&self) -> Option<&CachedContainer> {
        match &self.store {
            Store::Cached(c) => Some(c),
            Store::Noncached(_) => None,
        }
    }
    pub fn cached_container_mut(&mut self) -> Option<&mut CachedContainer> {
        match &mut self.store {
            Store::Cached(c) => Some(c),
            Store::Noncached(_) => None,
        }
    }
    pub fn noncached_len(&self) -> u32 {
        match &self.store {
            Store::Noncached(n) => n.len(),
            Store::Cached(c) => c.uploaded().len() as u32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_transform_by_default() {
        let mut m = VertexManager::new(false);
        m.translate(100.0, 50.0, 0.0); // no push -> ignored (m_noTransform gate)
        m.vertex(1.0, 2.0, 3.0);
        let v = m.upload_slice()[0];
        assert_eq!((v.x, v.y, v.z), (1.0, 2.0, 3.0));
    }

    #[test]
    fn transform_applies_inside_push() {
        let mut m = VertexManager::new(false);
        m.push_matrix();
        m.translate(100.0, 50.0, 0.0);
        m.vertex(1.0, 2.0, 0.0);
        m.pop_matrix();
        let v = m.upload_slice()[0];
        assert_eq!((v.x, v.y), (101.0, 52.0));
        // after pop, back to no-transform
        m.vertex(5.0, 6.0, 0.0);
        let v2 = m.upload_slice()[1];
        assert_eq!((v2.x, v2.y), (5.0, 6.0));
    }

    #[test]
    fn glm_order_translate_then_scale() {
        let mut m = VertexManager::new(false);
        m.push_matrix();
        m.translate(10.0, 20.0, 0.0);
        m.scale(2.0, 3.0, 1.0);
        m.vertex(1.0, 1.0, 0.0);
        m.pop_matrix();
        let v = m.upload_slice()[0];
        // (1,1) -> scale (2,3) -> translate (12,23)
        assert!((v.x - 12.0).abs() < 1e-4);
        assert!((v.y - 23.0).abs() < 1e-4);
    }

    #[test]
    fn color_and_shader_baked_into_vertices() {
        let mut m = VertexManager::new(false);
        m.color(Color4d::new(1.0, 0.0, 0.0, 1.0));
        m.shader(5.0, 1.5, 2.5, 3.5);
        m.vertex(0.0, 0.0, 0.0);
        let v = m.upload_slice()[0];
        assert_eq!((v.r, v.g, v.b, v.a), (255, 0, 0, 255));
        assert_eq!(v.shader, [5.0, 1.5, 2.5, 3.5]);
    }

    #[test]
    fn cached_group_lifecycle() {
        let mut m = VertexManager::new(true);
        m.set_item(7);
        m.shader(0.0, 0.0, 0.0, 0.0);
        for _ in 0..3 {
            m.vertex(1.0, 1.0, 0.0);
        }
        m.finish_item();
        let r = m.item_range(7).unwrap();
        assert_eq!(r.size, 3);
        m.change_item_color(7, Color4d::new(0.0, 1.0, 0.0, 1.0));
        assert_eq!(m.upload_slice()[r.offset as usize].g, 255);
    }

    #[test]
    fn nested_push_pop() {
        let mut m = VertexManager::new(false);
        m.push_matrix();
        m.translate(10.0, 0.0, 0.0);
        m.push_matrix();
        m.translate(5.0, 0.0, 0.0);
        m.vertex(0.0, 0.0, 0.0);
        m.pop_matrix();
        m.vertex(0.0, 0.0, 0.0);
        m.pop_matrix();
        let s = m.upload_slice();
        assert_eq!(s[0].x, 15.0); // both translates
        assert_eq!(s[1].x, 10.0); // inner popped
    }
}
